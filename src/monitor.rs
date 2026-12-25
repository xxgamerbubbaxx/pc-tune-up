//! Live numbers for the Home page: RAM, CPU, temperatures, and what every app is using.
//! It works on its own threads, so the window stays smooth, and rests while nobody is looking.
use crate::win::{narrow, wide};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::core::GUID;
use windows_sys::Wdk::{Graphics::Direct3D::*, System::SystemInformation::NtQuerySystemInformation};
use windows_sys::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, Storage::FileSystem::*, System::{LibraryLoader::*, SystemInformation::*, Threading::*}, UI::WindowsAndMessaging::*};

/// How much history the RAM graph shows
pub const GRAPH: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(100);

/// One app, with all of its processes added up
#[derive(Clone)]
pub struct Row { pub name: String, pub count: usize, pub icon: Option<TextureHandle>, pub ram: u64, pub cpu: f32 }

#[derive(Clone, Copy, PartialEq)]
pub enum Heat { Cpu(f32), Board(f32) }

#[derive(Clone, Default)]
pub struct Live {
    pub trail: VecDeque<(Instant, f32)>, pub ram: (u64, u64), pub cpu: Option<f32>,
    pub heat: Option<Heat>, pub gpu_heat: Option<f32>,
    pub apps: Arc<Vec<Row>>, pub background: Arc<Vec<Row>>, // both sorted, most RAM first
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look { Away, OtherPage, Home }

pub struct Monitor { live: Arc<Mutex<Live>>, look: Arc<AtomicU8> }

impl Monitor {
    pub fn start(ctx: &Context) -> Self {
        let m = Monitor { live: Arc::default(), look: Arc::new(AtomicU8::new(Look::Home as u8)) };
        let run = |work: Box<dyn FnOnce(&Mutex<Live>, &AtomicU8) + Send>| { let (live, look) = (m.live.clone(), m.look.clone()); std::thread::spawn(move || work(&live, &look)); };
        run(Box::new(totals));
        run(Box::new(heat));
        let ctx = ctx.clone();
        run(Box::new(move |live, look| apps(live, look, ctx)));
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

/// RAM in use and in total, in bytes
pub fn memory() -> (u64, u64) {
    unsafe {
        let mut s: MEMORYSTATUSEX = std::mem::zeroed();
        s.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut s) == 0 { return (0, 0) }
        (s.ullTotalPhys - s.ullAvailPhys, s.ullTotalPhys)
    }
}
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

// ---------- Apps ----------
struct Process { pid: u32, started: i64, name: String, ram: u64, cpu: u64 }

/// Every running process, read in one go. RAM is the private kind Task Manager shows, so shared memory is not counted twice.
fn processes() -> Vec<Process> {
    #[repr(C)]
    struct Raw { next: u32, threads: u32, private: i64, faults: u32, high: u32, cycles: u64, started: i64, user: i64, kernel: i64, name: UNICODE_STRING, priority: i32, pid: usize }
    let (mut buf, mut need, mut out) = (vec![0u64; 1 << 16], 0, Vec::new());
    unsafe {
        loop {
            match NtQuerySystemInformation(5, buf.as_mut_ptr() as _, (buf.len() * 8) as u32, &mut need) {
                0 => break,
                STATUS_INFO_LENGTH_MISMATCH => buf = vec![0; need as usize / 8 + (1 << 13)],
                _ => return out,
            }
        }
        let mut at = buf.as_ptr() as *const u8;
        loop {
            let p = &*(at as *const Raw);
            if p.pid != 0 {
                let name = if p.name.Buffer.is_null() { "System".into() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p.name.Buffer, p.name.Length as usize / 2)) };
                out.push(Process { pid: p.pid as u32, started: p.started, name, ram: p.private.max(0) as u64, cpu: (p.user + p.kernel) as u64 });
            }
            if p.next == 0 { return out }
            at = at.add(p.next as usize);
        }
    }
}

fn exe(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return None }
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(h);
        (ok != 0).then(|| String::from_utf16_lossy(&b[..n as usize]))
    }
}

/// Processes with a window of their own, which is what makes something an app rather than a background process
fn with_windows() -> HashSet<u32> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h) == 0 || GetWindowTextLengthW(h) == 0 || !GetWindow(h, GW_OWNER).is_null() || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 { return 1 }
            let (mut class, mut hidden, mut pid) = ([0u16; 64], 0u32, 0);
            GetClassNameW(h, class.as_mut_ptr(), 64);
            let class = narrow(&class);
            const INNER: &str = "Windows.UI.Core.CoreWindow";
            let frame = class == "ApplicationFrameWindow"; // Store apps sit inside a window that Windows owns
            if class == "Progman" { return 1 } // the desktop
            // Store apps that were closed stay around as hidden windows
            DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut hidden as *mut _ as _, 4);
            if (frame || class == INNER) && hidden != 0 { return 1 }
            let owner = if frame { FindWindowExW(h, null_mut(), wide(INNER).as_ptr(), null()) } else { h };
            if !owner.is_null() && GetWindowThreadProcessId(owner, &mut pid) != 0 { (*(out as *mut HashSet<u32>)).insert(pid); }
            1
        }
    }
    let mut out = HashSet::new();
    unsafe { EnumWindows(Some(each), &mut out as *mut _ as LPARAM); }
    out
}

#[derive(Default)]
struct Sampler { cpu: HashMap<(u32, i64), u64>, at: Option<Instant>, exes: HashMap<(u32, i64), String>, looks: HashMap<String, (String, Option<TextureHandle>)> }

impl Sampler {
    /// Apps, then background processes
    fn sample(&mut self, ctx: Option<&Context>) -> [Vec<Row>; 2] {
        struct Sum { ram: u64, cpu: u64, count: usize, window: bool }
        let (list, windows, now) = (processes(), with_windows(), Instant::now());
        let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1) as u64;
        let passed = self.at.map_or(0, |t| (now - t).as_nanos() as u64 / 100 * cores);
        let (mut sums, mut cpu, mut exes) = (HashMap::<String, Sum>::new(), HashMap::new(), HashMap::new());
        for p in list {
            let id = (p.pid, p.started); // Windows reuses numbers, so the start time is needed too
            let exe = self.exes.remove(&id).unwrap_or_else(|| exe(p.pid).unwrap_or(p.name));
            // Windows runs dozens of these, from two folders, and hides where some of them are
            let app = if is_service(&exe) { "svchost.exe".into() } else { exe.clone() };
            let s = sums.entry(app).or_insert(Sum { ram: 0, cpu: 0, count: 0, window: false });
            s.ram += p.ram;
            s.cpu += self.cpu.get(&id).map_or(0, |old| p.cpu.saturating_sub(*old));
            s.count += 1;
            s.window |= windows.contains(&p.pid);
            cpu.insert(id, p.cpu);
            exes.insert(id, exe);
        }
        (self.cpu, self.exes, self.at) = (cpu, exes, Some(now));
        let mut out = [Vec::new(), Vec::new()];
        for (exe, s) in sums {
            let (name, icon) = self.looks.entry(exe).or_insert_with_key(|exe| {
                let icon = ctx.and_then(|c| icon(exe, (ICON * c.pixels_per_point()).round() as i32).map(|i| c.load_texture(exe, i, TextureOptions::LINEAR)));
                (title(exe), icon)
            }).clone();
            out[!s.window as usize].push(Row { name, count: s.count, icon, ram: s.ram, cpu: percent(s.cpu, passed) });
        }
        for o in &mut out { o.sort_by(|a, b| b.ram.cmp(&a.ram).then_with(|| a.name.cmp(&b.name))) }
        out
    }
}

fn apps(live: &Mutex<Live>, look: &AtomicU8, ctx: Context) {
    let mut s = Sampler::default();
    loop {
        if look.load(Relaxed) == Look::Home as u8 {
            let first = s.at.is_none();
            let [apps, background] = s.sample(Some(&ctx));
            { let mut l = live.lock().unwrap(); (l.apps, l.background) = (Arc::new(apps), Arc::new(background)); }
            ctx.request_repaint();
            if first { sleep(TICK * 3); continue } // CPU use needs two readings
        }
        rest(look, Duration::from_secs(1));
    }
}

fn is_service(exe: &str) -> bool { exe.rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case("svchost.exe")) }

/// The name an app gives itself, such as "Google Chrome" for chrome.exe
fn title(exe: &str) -> String {
    if is_service(exe) { return "Windows services".into() }
    let file = Path::new(exe).file_stem().map_or(exe.into(), |s| s.to_string_lossy().into_owned());
    unsafe {
        let path = wide(exe);
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        let mut data = vec![0u32; size as usize / 4 + 1];
        if size == 0 || GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr() as _) == 0 { return file }
        let get = |key: &str| {
            let (mut p, mut n) = (null_mut(), 0);
            (VerQueryValueW(data.as_ptr() as _, wide(key).as_ptr(), &mut p, &mut n) != 0 && n > 0).then_some((p as *const u16, n as usize))
        };
        let Some((lang, _)) = get("\\VarFileInfo\\Translation") else { return file };
        let key = format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", *lang, *lang.add(1));
        let name = get(&key).map(|(p, n)| narrow(std::slice::from_raw_parts(p, n)).trim().to_string()).unwrap_or_default();
        if name.is_empty() { file } else { name }
    }
}

// ---------- Icons ----------
pub const ICON: f32 = 20.0;

fn icon(exe: &str, px: i32) -> Option<ColorImage> {
    if !exe.contains('\\') { return None }
    unsafe {
        let (mut h, mut id) = (null_mut(), 0);
        let n = PrivateExtractIconsW(wide(exe).as_ptr(), 0, px, px, &mut h, &mut id, 1, 0);
        if n == 0 || n == u32::MAX || h.is_null() { return store_icon(Path::new(exe), px) }
        let image = pixels(h);
        DestroyIcon(h);
        image
    }
}
unsafe fn pixels(h: HICON) -> Option<ColorImage> {
    unsafe {
        let mut i: ICONINFO = std::mem::zeroed();
        if GetIconInfo(h, &mut i) == 0 { return None }
        let mut b: BITMAP = std::mem::zeroed();
        GetObjectW(i.hbmColor, size_of::<BITMAP>() as i32, &mut b as *mut _ as _);
        let (w, ht) = (b.bmWidth, b.bmHeight);
        let dc = GetDC(null_mut());
        let read = |bitmap: HBITMAP| {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -ht, biPlanes: 1, biBitCount: 32, ..info.bmiHeader };
            let mut out = vec![0u8; (w * ht * 4) as usize];
            (GetDIBits(dc, bitmap, 0, ht as u32, out.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS) != 0).then_some(out)
        };
        let color = if w > 0 && ht > 0 { read(i.hbmColor) } else { None };
        let mask = color.as_ref().and_then(|_| read(i.hbmMask));
        ReleaseDC(null_mut(), dc);
        DeleteObject(i.hbmColor);
        DeleteObject(i.hbmMask);
        let mut c = color?;
        // Old icons keep what is see-through in a separate black and white picture
        let old = c.chunks(4).all(|p| p[3] == 0);
        for (n, p) in c.chunks_mut(4).enumerate() {
            p.swap(0, 2);
            if old { p[3] = if mask.as_ref().is_some_and(|m| m[n * 4] != 0) { 0 } else { 255 } }
        }
        Some(ColorImage::from_rgba_unmultiplied([w as usize, ht as usize], &c))
    }
}
/// Store apps often keep their icon in a picture file next to the app instead
fn store_icon(exe: &Path, px: i32) -> Option<ColorImage> {
    let home = exe.ancestors().skip(1).take(3).find(|d| d.join("AppxManifest.xml").is_file())?;
    let text = std::fs::read_to_string(home.join("AppxManifest.xml")).ok()?;
    let logo = home.join(text.split_once("Square44x44Logo=")?.1.split(['"', '\'']).nth(1)?);
    let stem = logo.file_stem()?.to_string_lossy().to_lowercase();
    // The file is named for its size, like AppList.targetsize-32.png or AppList.scale-200.png
    let size = |name: &str| -> Option<i32> {
        let rest = name.to_lowercase().strip_prefix(&stem)?.strip_suffix(".png")?.to_string();
        if rest.contains("contrast") { return None }
        let after = |key: &str| rest.split_once(key).and_then(|x| x.1.split(|c: char| !c.is_ascii_digit()).next()?.parse::<i32>().ok());
        Some(after("targetsize-").or_else(|| after("scale-").map(|s| s * 44 / 100)).unwrap_or(44))
    };
    let (_, file) = std::fs::read_dir(logo.parent()?).ok()?.flatten()
        .filter_map(|f| Some((size(&f.file_name().to_string_lossy())?, f.path())))
        .min_by_key(|(s, _)| if *s >= px { *s - px } else { 1000 + px - *s })?; // the smallest that is big enough
    let i = eframe::icon_data::from_png_bytes(&std::fs::read(file).ok()?).ok()?;
    Some(ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba))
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
    // These only read, so unlike the test in win.rs they are fine to run on a normal PC: cargo test monitor::
    #[test]
    fn lists_apps_most_ram_first() {
        let mut s = Sampler::default();
        s.sample(None);
        let end = Instant::now() + Duration::from_millis(600);
        while Instant::now() < end { std::hint::black_box(0); } // keep one core busy
        let [apps, background] = s.sample(None);
        for list in [&apps, &background] { assert!(list.windows(2).all(|w| w[0].ram >= w[1].ram)) }
        assert_eq!(background.iter().filter(|r| r.name == "Windows services" && r.count > 1).count(), 1);
        let sum: u64 = apps.iter().chain(&background).map(|r| r.ram).sum();
        assert!(sum > 0 && sum < memory().1, "apps use more RAM than the PC has");
        let cpu: f32 = apps.iter().chain(&background).map(|r| r.cpu).sum();
        let one_core = 100.0 / std::thread::available_parallelism().unwrap().get() as f32;
        assert!(cpu > one_core * 0.7 && cpu <= 101.0, "CPU adds up to {cpu}");
    }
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
}
