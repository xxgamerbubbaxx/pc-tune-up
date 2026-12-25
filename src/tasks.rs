//! The Tasks page's numbers: what is running, what it uses, and what is safe to end.
use crate::win::*;
use eframe::egui::ColorImage;
use std::path::Path;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, Storage::FileSystem::*, System::{Performance::*, Threading::*}, UI::WindowsAndMessaging::*};

pub type Pid = (u32, i64); // process number and start time, because Windows uses numbers again

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Group { Apps, Background, Windows }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Safety { Safe, SaveFirst, Unsure, Keep, Protected }

#[derive(Clone, Copy, Default)]
pub struct Use { pub cpu: f32, pub memory: u64, pub io: f32, pub gpu: f32 }

/// A running app, with all of its processes together
#[derive(Clone)]
pub struct Task { pub name: String, pub exe: String, pub path: Option<String>, pub group: Group, pub safety: Safety, pub why: &'static str, pub total: Use, pub parts: Vec<(Pid, Use)> }
impl Task {
    pub fn ids(&self) -> Vec<Pid> { self.parts.iter().map(|p| p.0).collect() }
    pub fn key(&self) -> (String, bool) { (self.exe.to_lowercase(), self.group == Group::Windows) }
}

#[derive(Default)]
pub struct Tasks { pub list: Vec<Task>, pub total: Use, pub gpu: bool }

/// What each process had used so far, to compare with next time
#[derive(Default)]
pub struct Before { at: Option<Instant>, used: HashMap<Pid, (i64, i64)>, paths: HashMap<Pid, Option<String>>, gpu: Option<Gpu> }

pub fn read(before: &mut Before) -> Tasks {
    let look = |list: &[Process]| list.iter().map(|p| ((p.pid, p.started), (p.cpu, p.io))).collect::<HashMap<_, _>>();
    // CPU use is a change over time, so the first look needs two readings
    if before.at.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
        before.at = Some(Instant::now());
        before.used = look(&processes());
        if before.gpu.is_none() { before.gpu = Gpu::open() }
        if let Some(g) = &before.gpu { g.read(); }
        std::thread::sleep(Duration::from_millis(500));
    }
    let list = processes();
    let now = Instant::now();
    let time = before.at.map_or(1.0, |t| (now - t).as_secs_f32().max(0.01));
    let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1) as f32; // big CPUs have more than one group
    let gpu = before.gpu.as_ref().and_then(|g| g.read());
    let windows = open_windows();
    let me = std::process::id();
    let mut paths = HashMap::new();
    let mut groups: HashMap<(String, bool), Task> = HashMap::new();
    let mut out = Tasks { gpu: gpu.is_some(), ..Default::default() };
    for p in &list {
        let id = (p.pid, p.started);
        let (cpu, io) = before.used.get(&id).map_or((0, 0), |old| ((p.cpu - old.0).max(0), (p.io - old.1).max(0)));
        let u = Use {
            cpu: cpu as f32 / 1e7 / time / cores * 100.0, // CPU time is counted in steps of 100 ns
            memory: p.memory, io: io as f32 / time,
            gpu: gpu.as_ref().and_then(|g| g.0.get(&p.pid)).copied().unwrap_or(0.0),
        };
        let path = before.paths.remove(&id).unwrap_or_else(|| image_path(p.pid));
        paths.insert(id, path.clone());
        let system = p.service || path.as_ref().is_none_or(|p| part_of_windows(p));
        let t = groups.entry((p.exe.to_lowercase(), system)).or_insert_with(|| Task {
            name: path.as_ref().and_then(|p| description(p)).filter(|_| !p.exe.eq_ignore_ascii_case("svchost.exe")).unwrap_or_else(|| label(&p.exe)),
            exe: p.exe.clone(), path, group: if system { Group::Windows } else { Group::Background }, safety: Safety::Unsure, why: "", total: Use::default(), parts: vec![],
        });
        if !system && windows.contains(&p.pid) { t.group = Group::Apps }
        for sum in [&mut t.total, &mut out.total] { sum.cpu += u.cpu; sum.memory += u.memory; sum.io += u.io; sum.gpu += u.gpu }
        if p.pid == me { t.why = "This app. Close it with the X." }
        t.parts.push((id, u));
    }
    before.at = Some(now);
    before.used = look(&list);
    before.paths = paths;
    out.total.cpu = out.total.cpu.min(100.0);
    out.total.gpu = gpu.map_or(0.0, |g| g.1);
    out.list = groups.into_values().map(|mut t| {
        t.total.gpu = t.total.gpu.min(100.0);
        t.parts.sort_by(|a, b| b.1.memory.cmp(&a.1.memory));
        (t.safety, t.why) = if !t.why.is_empty() { (Safety::Protected, t.why) } else { judge(&t.exe, t.group) };
        t
    }).collect();
    out
}

/// How safe it is to end something, and why
pub fn judge(exe: &str, group: Group) -> (Safety, &'static str) {
    if group == Group::Windows { return (Safety::Protected, "Part of Windows, a driver or a service. Ending it can crash or lock you out of your PC.") }
    let low = exe.to_lowercase();
    let is = |names: &[&str]| names.iter().any(|n| low.starts_with(n));
    if is(&["fancontrol", "msiafterburner", "rtss", "msi center", "msi.", "msi_", "msicenter", "icue", "corsair", "nzxt", "armoury", "asus", "lghub", "logi", "razer", "steelseries", "synapse", "rzs", "openrgb",
        "signalrgb", "nvcontainer", "nvidia", "nvsphelper", "radeonsoftware", "amdrs", "rtkaud", "rtkuwp", "nahimic", "throttlestop", "ryzen"]) {
        return (Safety::Keep, "Runs your fans, graphics, sound, lights or mouse. They can stop working right until you open it again.")
    }
    if is(&["avast", "avg", "mbam", "malwarebytes", "norton", "mcafee", "bdagent", "bitdefender", "avp", "eset", "egui.exe", "ekrn", "securityhealth", "protonvpn", "nordvpn", "expressvpn", "1password", "bitwarden"]) {
        return (Safety::Keep, "Helps protect your PC or your connection.")
    }
    if is(&["onedrive", "googledrivefs", "dropbox", "icloud"]) { return (Safety::Keep, "Syncs your files. Syncing stops until you open it again.") }
    if is(&["discord", "steam", "epicgames", "epicweb", "spotify", "eadesktop", "ealauncher", "ealocal", "riotclient", "battle.net", "ubisoft", "upc.exe", "uplay", "galaxy", "gog", "rockstar", "launcher.exe", "overwolf", "medal",
        "teams", "ms-teams", "skype", "zoom", "slack", "whatsapp", "telegram", "adobe", "acrotray", "creative cloud", "ccleaner", "ccxprocess", "coresync", "itunes", "altserver", "fdm", "utorrent", "bittorrent", "qbittorrent",
        "googleplaygames", "playgames", "phoneexperience", "yourphone", "crossdevice", "mobiledevice", "widgets", "gamebar", "xboxapp", "xboxpcapp", "copilot", "googleupdate", "jusched", "opera_autoupdate", "browser_assistant"]) {
        return (Safety::Safe, "Nothing breaks. Calls and downloads in it stop, and you can open it again any time.")
    }
    if group == Group::Apps { return (Safety::SaveFirst, "Safe if your work is saved. Anything not saved in it is lost.") }
    (Safety::Unsure, "This app doesn't know this one. Leave it unless you know what it is.")
}

/// Windows itself, apart from the few tools people open by hand
fn part_of_windows(path: &str) -> bool {
    const TOOLS: [&str; 7] = ["notepad.exe", "cmd.exe", "powershell.exe", "taskmgr.exe", "regedit.exe", "mmc.exe", "mspaint.exe"];
    let low = path.to_lowercase();
    let dir = windows_dir().to_string_lossy().to_lowercase() + "\\";
    low.starts_with(&dir) && !TOOLS.contains(&low.rsplit('\\').next().unwrap_or(""))
}

fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return None }
        let (mut buf, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        ok.then(|| narrow(&buf))
    }
}

/// Processes with a window of their own, which is what makes something an app rather than a background process
fn open_windows() -> HashSet<u32> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        if IsWindowVisible(h) == 0 || GetWindowTextLengthW(h) == 0 || !GetWindow(h, GW_OWNER).is_null() || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 { return 1 }
        let (mut class, mut hidden, mut pid) = ([0u16; 64], 0u32, 0);
        GetClassNameW(h, class.as_mut_ptr(), 64);
        let class = narrow(&class);
        const INNER: &str = "Windows.UI.Core.CoreWindow";
        let frame = class == "ApplicationFrameWindow"; // Store apps sit inside a window that Windows owns
        if class == "Progman" { return 1 } // the desktop
        // Store apps that were closed stay around as hidden windows
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&mut hidden as *mut u32).cast(), 4);
        if (frame || class == INNER) && hidden != 0 { return 1 }
        let owner = if frame { FindWindowExW(h, std::ptr::null_mut(), wide(INNER).as_ptr(), std::ptr::null()) } else { h };
        if !owner.is_null() && GetWindowThreadProcessId(owner, &mut pid) != 0 { (*(out as *mut HashSet<u32>)).insert(pid); }
        1
    }
    let mut set = HashSet::new();
    unsafe { EnumWindows(Some(each), &mut set as *mut _ as LPARAM); }
    set
}

/// The name an app gives itself, such as "Google Chrome" for chrome.exe
fn description(path: &str) -> Option<String> {
    static KNOWN: Mutex<BTreeMap<String, Option<String>>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().ok()?;
    if let Some(d) = known.get(path) { return d.clone() }
    let read = || unsafe {
        let file = wide(path);
        let size = GetFileVersionInfoSizeW(file.as_ptr(), std::ptr::null_mut());
        if size == 0 { return None }
        let mut data = vec![0u32; size as usize / 4 + 1];
        if GetFileVersionInfoW(file.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 { return None }
        let value = |key: &str| {
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            (VerQueryValueW(data.as_ptr().cast(), wide(key).as_ptr(), &mut p, &mut n) != 0 && !p.is_null() && n > 0).then_some((p, n as usize))
        };
        let (lang, _) = value("\\VarFileInfo\\Translation").filter(|v| v.1 >= 4)?;
        let (lang, page) = (*lang.cast::<u16>(), *lang.cast::<u16>().add(1));
        let (text, n) = value(&format!("\\StringFileInfo\\{lang:04x}{page:04x}\\FileDescription"))?;
        let s = narrow(std::slice::from_raw_parts(text.cast::<u16>(), n)).trim().to_string();
        (!s.is_empty() && s.chars().count() < 60).then_some(s)
    };
    let d = read();
    known.insert(path.into(), d.clone());
    d
}

const ICON: usize = 32;
/// An app's own icon
pub fn icon(path: &str) -> Option<ColorImage> { file_icon(path).or_else(|| store_icon(Path::new(path), ICON as i32)) }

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

fn file_icon(path: &str) -> Option<ColorImage> {
    unsafe {
        let (mut icon, mut id) = (std::ptr::null_mut(), 0);
        let n = PrivateExtractIconsW(wide(path).as_ptr(), 0, ICON as i32, ICON as i32, &mut icon, &mut id, 1, 0);
        if n == 0 || n == u32::MAX || icon.is_null() { return None }
        let mut info: ICONINFO = std::mem::zeroed();
        let mut px = vec![0u8; ICON * ICON * 4];
        let mut ok = false;
        if GetIconInfo(icon, &mut info) != 0 {
            let mut b: BITMAPINFO = std::mem::zeroed();
            b.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: ICON as i32, biHeight: -(ICON as i32), biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let dc = GetDC(std::ptr::null_mut());
            ok = !info.hbmColor.is_null() && GetDIBits(dc, info.hbmColor, 0, ICON as u32, px.as_mut_ptr().cast(), &mut b, DIB_RGB_COLORS) != 0;
            if ok && px.chunks(4).all(|p| p[3] == 0) {
                // An old icon without see-through parts in its colors keeps them in a mask
                let mut mask = vec![0u8; px.len()];
                GetDIBits(dc, info.hbmMask, 0, ICON as u32, mask.as_mut_ptr().cast(), &mut b, DIB_RGB_COLORS);
                for (p, m) in px.chunks_mut(4).zip(mask.chunks(4)) { p[3] = if m[0] == 0 { 255 } else { 0 } }
            }
            for p in px.chunks_mut(4) { p.swap(0, 2) }
            ReleaseDC(std::ptr::null_mut(), dc);
            DeleteObject(info.hbmColor);
            DeleteObject(info.hbmMask);
        }
        DestroyIcon(icon);
        ok.then(|| ColorImage::from_rgba_unmultiplied([ICON; 2], &px))
    }
}

/// Graphics card use, from the same counters as Task Manager. Not every PC has them.
struct Gpu { query: isize, counter: isize }
impl Gpu {
    fn open() -> Option<Gpu> {
        unsafe {
            let mut g = Gpu { query: 0, counter: 0 };
            if PdhOpenQueryW(std::ptr::null(), 0, &mut g.query) != 0 { return None }
            (PdhAddEnglishCounterW(g.query, wide("\\GPU Engine(*)\\Utilization Percentage").as_ptr(), 0, &mut g.counter) == 0).then_some(g)
        }
    }
    /// Percent for each process, and for the whole card. Like Task Manager, the busiest part of the card is what counts.
    fn read(&self) -> Option<(HashMap<u32, f32>, f32)> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 { return None }
            let (mut size, mut n) = (0, 0);
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut n, std::ptr::null_mut());
            if size == 0 { return None }
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut n, items) != 0 { return None }
            let (mut each, mut all): (HashMap<(u32, String), f32>, HashMap<String, f32>) = Default::default();
            for i in std::slice::from_raw_parts(items, n as usize) {
                if i.FmtValue.CStatus > 1 { continue }
                let len = (0..512).find(|&k| *i.szName.add(k) == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(i.szName, len));
                let Some((pid, engine)) = engine(&name) else { continue };
                let v = i.FmtValue.Anonymous.doubleValue as f32;
                *each.entry((pid, engine.into())).or_default() += v;
                *all.entry(engine.into()).or_default() += v;
            }
            let mut out: HashMap<u32, f32> = HashMap::new();
            for ((pid, _), v) in each { let o = out.entry(pid).or_default(); *o = o.max(v) }
            Some((out, all.into_values().fold(0.0, f32::max).min(100.0)))
        }
    }
}
impl Drop for Gpu { fn drop(&mut self) { unsafe { PdhCloseQuery(self.query); } } }
/// "pid_1234_luid_0x0_0xD1F2_phys_0_eng_0_engtype_3D" is process 1234 on one part of one card
fn engine(name: &str) -> Option<(u32, &str)> {
    let (pid, rest) = name.strip_prefix("pid_")?.split_once('_')?;
    Some((pid.parse().ok()?, rest))
}

/// Ends processes. Each one is checked first, because Windows can give an old process number to something new.
pub fn end(ids: &[Pid]) -> Res<()> {
    #[link(name = "ntdll")]
    extern "system" { fn NtQueryInformationProcess(h: HANDLE, class: i32, out: *mut u32, len: u32, need: *mut u32) -> i32; }
    let mut left = 0;
    for &(pid, started) in ids {
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                // 87: it has already closed
                if GetLastError() != 87 { left += 1 }
                continue;
            }
            let mut t: [FILETIME; 4] = std::mem::zeroed();
            let [made, a, b, c] = &mut t;
            let same = GetProcessTimes(h, made, a, b, c) != 0 && ((made.dwHighDateTime as i64) << 32 | made.dwLowDateTime as i64) == started;
            let mut critical = 1; // 29 asks if ending it would crash Windows. No answer counts as yes.
            // 0xC0000003: there is no such thing on this system (Wine)
            let asked = NtQueryInformationProcess(h, 29, &mut critical, 4, std::ptr::null_mut()) as u32;
            if same && asked != 0xC000_0003 && (asked != 0 || critical != 0) { left += 1 }
            else if same && TerminateProcess(h, 1) == 0 {
                let mut code = 0;
                // 259: still running
                if GetExitCodeProcess(h, &mut code) == 0 || code == 259 { left += 1 }
            }
            CloseHandle(h);
        }
    }
    if left == 0 { Ok(()) } else { Err("Windows would not let it be ended".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    #[test]
    fn ends_only_the_right_process() {
        let mut child = Command::new("cmd.exe").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let p = processes().into_iter().find(|p| p.pid == child.id()).unwrap();
        assert!(p.exe.eq_ignore_ascii_case("cmd.exe"));
        end(&[(p.pid, p.started + 1)]).unwrap(); // same number, different process: left alone
        assert!(child.try_wait().unwrap().is_none());
        end(&[(p.pid, p.started)]).unwrap();
        child.wait().unwrap();
        end(&[(p.pid, p.started)]).unwrap(); // already gone is fine
    }
    #[test]
    fn protects_windows_and_itself() {
        let t = read(&mut Before::default());
        assert!((0.0..=100.0).contains(&t.total.cpu) && !t.list.is_empty());
        let protected = |t: &Task| t.safety == Safety::Protected;
        assert!(t.list.iter().any(|t| t.exe.eq_ignore_ascii_case("services.exe") && protected(t)));
        assert!(t.list.iter().filter(|t| t.ids().iter().any(|i| i.0 == std::process::id())).all(protected));
        assert!(part_of_windows("C:\\Windows\\explorer.exe") && !part_of_windows("C:\\Windows\\System32\\notepad.exe") && !part_of_windows("C:\\Windows Apps\\a.exe"));
    }
    #[test]
    fn judges_apps() {
        for (exe, group, want) in [("Discord.exe", Group::Apps, Safety::Safe), ("steamwebhelper.exe", Group::Background, Safety::Safe), ("FanControl.exe", Group::Apps, Safety::Keep),
            ("opera.exe", Group::Apps, Safety::SaveFirst), ("mystery.exe", Group::Background, Safety::Unsure), ("steam.exe", Group::Windows, Safety::Protected)] {
            assert_eq!(judge(exe, group).0, want, "{exe}");
        }
        assert_eq!(engine("pid_12_luid_0x0_0xA_phys_0_eng_0_engtype_3D").unwrap().0, 12);
    }
    #[test]
    #[ignore = "needs real Windows"]
    fn live_tasks() {
        let t = read(&mut Before::default());
        println!("CPU {:.1}%, GPU counters: {}", t.total.cpu, t.gpu);
        for x in t.list.iter().take(12) { println!("{} ({}) {:?} {:?} {} KB", x.name, x.exe, x.group, x.safety, x.total.memory >> 10) }
        assert!(icon("C:\\Windows\\explorer.exe").is_some_and(|i| i.pixels.iter().any(|p| p.a() > 0)));
    }
}
