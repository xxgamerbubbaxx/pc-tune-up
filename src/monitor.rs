//! Live numbers for the Home page: RAM, CPU and temperatures. The apps on it come from tasks.rs.
//! It works on its own threads, so the window stays smooth, and rests while nobody is looking.
use crate::win::{memory, wide};
use std::collections::VecDeque;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Wdk::Graphics::Direct3D::*;
use windows_sys::Win32::{Foundation::*, System::{LibraryLoader::*, Threading::*}};

/// How much history the RAM graph shows
pub const GRAPH: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq)]
pub enum Heat { Cpu(f32), Board(f32) }

#[derive(Clone, Default)]
pub struct Live {
    pub trail: VecDeque<(Instant, f32)>, pub ram: (u64, u64), pub cpu: Option<f32>,
    pub heat: Option<Heat>, pub gpu_heat: Option<f32>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look { Away, OtherPage, Home }

pub struct Monitor { live: Arc<Mutex<Live>>, look: Arc<AtomicU8> }

impl Monitor {
    pub fn start() -> Self {
        let m = Monitor { live: Arc::default(), look: Arc::new(AtomicU8::new(Look::Home as u8)) };
        let run = |work: Box<dyn FnOnce(&Mutex<Live>, &AtomicU8) + Send>| { let (live, look) = (m.live.clone(), m.look.clone()); std::thread::spawn(move || work(&live, &look)); };
        run(Box::new(totals));
        run(Box::new(heat));
        m
    }
    pub fn read(&self) -> Live { self.live.lock().unwrap().clone() }
    pub fn look(&self, l: Look) { self.look.store(l as u8, Relaxed) }
}

/// Waits, but wakes early when the Home page opens
fn rest(look: &AtomicU8, time: Duration) {
    let (from, until) = (look.load(Relaxed), Instant::now() + time);
    while Instant::now() < until && (look.load(Relaxed) == from || look.load(Relaxed) != Look::Home as u8) { sleep(TICK) }
}

// ---------- RAM and CPU totals ----------
fn totals(live: &Mutex<Live>, look: &AtomicU8) {
    let mut busy = cpu_time();
    let mut ticks = 0;
    loop {
        if look.load(Relaxed) != Look::Away as u8 {
            let (now, ram) = (Instant::now(), memory());
            // CPU over the last second, like Task Manager. Shorter than that is too jumpy to read.
            let cpu = (ticks % 10 == 9).then(|| { let old = std::mem::replace(&mut busy, cpu_time()); percent(busy.0 - old.0, busy.1 - old.1) });
            let mut l = live.lock().unwrap();
            l.ram = ram;
            if cpu.is_some() { l.cpu = cpu }
            if ram.1 > 0 { l.trail.push_back((now, ram.0 as f32 / ram.1 as f32)) }
            while l.trail.front().is_some_and(|p| now - p.0 > GRAPH + TICK * 2) { l.trail.pop_front(); }
            ticks += 1;
        }
        sleep(TICK);
    }
}
fn percent(part: u64, whole: u64) -> f32 { if whole == 0 { 0.0 } else { (part as f64 / whole as f64 * 100.0).clamp(0.0, 100.0) as f32 } }

/// Time all cores spent working, and time that passed, since Windows started
fn cpu_time() -> (u64, u64) {
    unsafe {
        let mut t: [FILETIME; 3] = std::mem::zeroed();
        let [idle, kernel, user] = &mut t;
        GetSystemTimes(idle, kernel, user);
        let [idle, kernel, user] = t.map(|f| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64);
        (kernel + user - idle, kernel + user) // Windows counts idle time as kernel time
    }
}

// ---------- Temperatures ----------
/// Only sources that are already part of Windows or a driver the PC came with. Reading the CPU directly needs a
/// hardware driver of our own, which is the kind of thing anti-cheat software blocks.
fn heat(live: &Mutex<Live>, look: &AtomicU8) {
    let (intel, board) = (Block::open(INTEL), Block::open(ACPI));
    let (mut first, mut moves) = (None, false);
    loop {
        if look.load(Relaxed) == Look::Home as u8 {
            let cpu = intel.as_ref().and_then(|b| intel_cpu(&b.read())).map(Heat::Cpu).or_else(|| {
                let t = board.as_ref().and_then(|b| hottest_zone(&b.read()))?;
                // Many boards report one made-up number forever, so wait until it has changed once
                moves |= *first.get_or_insert(t) != t;
                moves.then_some(Heat::Board(t))
            });
            let gpu = gpu_heat();
            let mut l = live.lock().unwrap();
            (l.heat, l.gpu_heat) = (cpu, gpu);
        }
        rest(look, Duration::from_secs(2));
    }
}
fn sane(c: f32) -> Option<f32> { (5.0..=125.0).contains(&c).then_some(c) }

const INTEL: GUID = GUID::from_u128(0xAB27DB29_DB25_42E6_A3E7_28BD46BDB999); // Intel Dynamic Tuning, on most Intel laptops
const ACPI: GUID = GUID::from_u128(0xA1BC18C0_A7C8_11D1_BF3C_00A0C9062910); // thermal zones from the PC's firmware, any brand

/// Each sensor starts with its temperature and power use. The CPU is the one that reports power.
fn intel_cpu(sensors: &[Vec<u32>]) -> Option<f32> {
    let s = sensors.iter().filter(|s| s.len() > 1 && s[1] > 0).max_by_key(|s| (s[1], s[0]))?;
    sane(if s[0] > 1000 { s[0] as f32 / 10.0 - 273.15 } else { s[0] as f32 }) // some versions use tenths of a kelvin
}
fn hottest_zone(zones: &[Vec<u32>]) -> Option<f32> {
    zones.iter().filter_map(|z| sane(*z.get(5)? as f32 / 10.0 - 273.15)).max_by(f32::total_cmp)
}

/// A block of numbers that a driver shares through Windows. Needs admin rights, which this app has.
struct Block { handle: HANDLE, query: Query }
type Query = unsafe extern "system" fn(HANDLE, *mut u32, *mut core::ffi::c_void) -> u32;
impl Block {
    fn open(id: GUID) -> Option<Self> {
        type Open = unsafe extern "system" fn(*const GUID, u32, *mut HANDLE) -> u32;
        unsafe {
            let lib = LoadLibraryExW(wide("advapi32.dll").as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            let open: Open = std::mem::transmute(GetProcAddress(lib, c"WmiOpenBlock".as_ptr() as _)?);
            let query: Query = std::mem::transmute(GetProcAddress(lib, c"WmiQueryAllDataW".as_ptr() as _)?);
            let mut handle = null_mut();
            (open(&id, 1, &mut handle) == 0).then_some(Block { handle, query })
        }
    }
    fn read(&self) -> Vec<Vec<u32>> {
        let mut size = 0;
        unsafe {
            (self.query)(self.handle, &mut size, null_mut());
            let mut buf = vec![0u64; size as usize / 8 + 1];
            size = (buf.len() * 8) as u32;
            if (self.query)(self.handle, &mut size, buf.as_mut_ptr() as _) != 0 { return Vec::new() }
            instances(&buf.iter().flat_map(|n| [*n as u32, (*n >> 32) as u32]).collect::<Vec<_>>())
        }
    }
}
/// Splits Windows' WNODE_ALL_DATA answer into one list of numbers per sensor
fn instances(b: &[u32]) -> Vec<Vec<u32>> {
    let (mut out, mut node) = (Vec::new(), 0usize);
    let at = |byte: usize| b.get(byte / 4).copied().unwrap_or(0) as usize;
    loop {
        for i in 0..at(node + 52).min(256) {
            let (start, len) = if at(node + 44) & 0x10 != 0 { (at(node + 48) + i * at(node + 60), at(node + 60)) } else { (at(node + 60 + i * 8), at(node + 64 + i * 8)) };
            let from = (node + start) / 4;
            if let Some(s) = b.get(from..from + len / 4) { out.push(s.to_vec()) }
        }
        let next = at(node + 12);
        if next == 0 || node + next >= b.len() * 4 { return out }
        node += next;
    }
}

/// The hottest graphics chip, from the same place Task Manager reads it, so any brand works
fn gpu_heat() -> Option<f32> {
    if cfg!(feature = "demo") { return None } // Wine, where test builds run, does not have this
    unsafe {
        let mut list: [D3DKMT_ADAPTERINFO; 16] = std::mem::zeroed();
        let mut all = D3DKMT_ENUMADAPTERS2 { NumAdapters: 16, pAdapters: list.as_mut_ptr() };
        if D3DKMTEnumAdapters2(&mut all) != 0 { return None }
        list[..all.NumAdapters as usize].iter().filter_map(|a| {
            let mut d: D3DKMT_ADAPTER_PERFDATA = std::mem::zeroed();
            let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: a.hAdapter, Type: KMTQAITYPE_ADAPTERPERFDATA, pPrivateDriverData: &mut d as *mut _ as _, PrivateDriverDataSize: size_of_val(&d) as u32 };
            let ok = D3DKMTQueryAdapterInfo(&mut q) == 0;
            D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter });
            if ok { sane(d.Temperature as f32 / 10.0) } else { None }
        }).max_by(f32::total_cmp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // These only read, so they are fine to run on a normal PC: cargo test monitor::
    #[test]
    fn picks_the_cpu_sensor() {
        // Real readings from a Dell laptop: skin sensors have no power, the CPU does
        let s = |t, p| vec![t, p, 0];
        assert_eq!(intel_cpu(&[s(57, 0), s(61, 0), s(0, 0), s(99, 657), s(99, 597)]), Some(99.0));
        assert_eq!(intel_cpu(&[s(57, 0)]), None);
        assert_eq!(intel_cpu(&[s(3232, 10)]).map(f32::round), Some(50.0));
        assert_eq!(hottest_zone(&[vec![0, 0, 0, 0, 0, 3032], vec![0, 0, 0, 0, 0, 0], vec![1]]).map(f32::round), Some(30.0));
    }
    #[test]
    fn reads_sensor_blocks() {
        let mut b = vec![0u32; 40];
        (b[12], b[13]) = (80, 2); // data start, sensor count
        (b[15], b[16], b[17], b[18]) = (80, 8, 96, 8); // where each one is, and how long
        (b[20], b[21], b[24], b[25]) = (50, 0, 70, 5);
        assert_eq!(instances(&b), [[50, 0], [70, 5]]);
        (b[11], b[15]) = (0x10, 16); // same thing, but evenly spaced
        assert_eq!(instances(&b), [[50, 0, 0, 0], [70, 5, 0, 0]]);
        b[15] = 100_000; // nonsense must not crash it
        assert!(instances(&b).len() <= 1);
    }
    #[test]
    #[ignore = "needs real Windows"]
    fn live_sensors() {
        let read = |id| Block::open(id).map(|b| b.read().len());
        println!("Intel sensors {:?}, board sensors {:?}, graphics card {:?}, RAM {:?}", read(INTEL), read(ACPI), gpu_heat(), memory());
        let a = cpu_time();
        sleep(Duration::from_millis(300));
        let b = cpu_time();
        assert!(b.1 > a.1 && b.0 >= a.0);
    }
}
