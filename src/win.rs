//! Everything that reads or changes Windows. The window itself is in main.rs.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::windows::{fs::MetadataExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use std::{fs, io};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

pub type Res<T> = Result<T, String>;
fn msg<E: std::fmt::Display>(e: E) -> String { e.to_string() }

// ---------- Registry ----------
#[derive(Clone, Debug, PartialEq)]
pub enum Val { D(u32), S(String) }
impl Val {
    pub fn text(&self) -> String { match self { Val::D(n) => n.to_string(), Val::S(s) => s.clone() } }
}

pub mod reg {
    use super::*;
    fn split(path: &str) -> (RegKey, &str) {
        let hive = if path.starts_with("HKLM") { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        (RegKey::predef(hive), &path[path.find('\\').map_or(path.len(), |i| i + 1)..])
    }
    fn missing<T>(r: io::Result<T>) -> Res<Option<T>> {
        match r { Ok(v) => Ok(Some(v)), Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None), Err(e) => Err(msg(e)) }
    }
    pub fn raw(path: &str, name: &str) -> Res<Option<RegValue>> {
        let (root, sub) = split(path);
        match missing(root.open_subkey_with_flags(sub, KEY_READ | KEY_WOW64_64KEY))? { Some(k) => missing(k.get_raw_value(name)), None => Ok(None) }
    }
    pub fn get(path: &str, name: &str) -> Res<Option<Val>> {
        match path {
            power::PATH => return power::current().map(|o| o.map(Val::S)),
            dx::PATH => return dx::get(dx::GLOBAL, name).map(|o| o.map(Val::S)),
            _ => {}
        }
        let Some(v) = raw(path, name)? else { return Ok(None) };
        use winreg::types::FromRegValue;
        match v.vtype {
            REG_DWORD => u32::from_reg_value(&v).map(|n| Some(Val::D(n))).map_err(msg),
            REG_SZ | REG_EXPAND_SZ => String::from_reg_value(&v).map(|s| Some(Val::S(s))).map_err(msg),
            _ => Err(format!("{name} holds an unexpected kind of value")),
        }
    }
    pub fn text(path: &str, name: &str) -> String { get(path, name).ok().flatten().map(|v| v.text()).unwrap_or_default() }
    fn create(path: &str) -> Res<RegKey> {
        let (root, sub) = split(path);
        root.create_subkey_with_flags(sub, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY).map(|k| k.0).map_err(msg)
    }
    pub fn set(path: &str, name: &str, v: &Val) -> Res<()> {
        match path {
            power::PATH => return power::activate(&v.text()),
            dx::PATH => return dx::set(dx::GLOBAL, name, Some(&v.text())),
            _ => {}
        }
        let k = create(path)?;
        match v { Val::D(n) => k.set_value(name, n), Val::S(s) => k.set_value(name, s) }.map_err(msg)
    }
    pub fn set_bytes(path: &str, name: &str, bytes: Vec<u8>) -> Res<()> {
        create(path)?.set_raw_value(name, &RegValue { bytes: bytes.into(), vtype: REG_BINARY }).map_err(msg)
    }
    pub fn delete(path: &str, name: &str) -> Res<()> {
        match path {
            power::PATH => return power::activate(power::BALANCED),
            dx::PATH => return dx::set(dx::GLOBAL, name, None),
            _ => {}
        }
        let (root, sub) = split(path);
        match missing(root.open_subkey_with_flags(sub, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY))? {
            Some(k) => missing(k.delete_value(name)).map(|_| ()),
            None => Ok(()),
        }
    }
    pub fn keys(path: &str) -> Vec<String> {
        let (root, sub) = split(path);
        root.open_subkey_with_flags(sub, KEY_READ | KEY_WOW64_64KEY).map(|k| k.enum_keys().flatten().collect()).unwrap_or_default()
    }
    /// Removes a key and everything in it. Only uninstall.rs uses this, after checking and backing up.
    pub fn delete_tree(path: &str) -> Res<()> {
        let (root, sub) = split(path);
        let (parent, name) = sub.rsplit_once('\\').filter(|x| !x.1.is_empty()).ok_or("not a key")?;
        root.open_subkey_with_flags(parent, KEY_ALL_ACCESS | KEY_WOW64_64KEY).and_then(|k| k.delete_subkey_all(name)).map_err(msg)
    }
    pub fn names(path: &str) -> Vec<String> {
        let (root, sub) = split(path);
        root.open_subkey_with_flags(sub, KEY_READ | KEY_WOW64_64KEY).map(|k| k.enum_values().flatten().map(|v| v.0).collect()).unwrap_or_default()
    }
}

/// The active power plan, handled like any other setting so undo works the same way
pub mod power {
    use super::*;
    pub const PATH: &str = "POWER:\\";
    pub const BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
    pub const HIGH: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
    const ULTIMATE: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
    const COPY: &str = "5d0f1c3e-7b52-4c1a-9e64-2a7c90b1f0a7"; // our copy of High, for PCs where Windows hides it

    pub fn current() -> Res<Option<String>> {
        let id = reg::text("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes", "ActivePowerScheme").to_lowercase();
        Ok(if id.is_empty() { None } else { Some(id) })
    }
    /// High performance, Ultimate Performance, and copies of either (each copy has an id of its own)
    pub fn is_fast(id: &str) -> bool {
        if [HIGH, ULTIMATE, COPY].contains(&id) { return true }
        if id == BALANCED { return false }
        let Ok(n) = u128::from_str_radix(&id.replace('-', ""), 16) else { return false };
        let name = reg::text(&format!("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes\\{id}"), "FriendlyName").to_lowercase();
        if name.contains("ultimate performance") || name.contains("high performance") { return true }
        // Works in every language: Windows marks each plan as saver (0), high performance (1) or balanced (2)
        let (plan, group, kind) = (GUID::from_u128(n), GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294), GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7));
        let mut v = u32::MAX;
        unsafe { PowerReadACValueIndex(std::ptr::null_mut(), &plan, &group, &kind, &mut v) == 0 && v == 1 }
    }
    pub fn activate(id: &str) -> Res<()> {
        let id = id.to_lowercase();
        if id.len() != 36 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') { return Err("That is not a power plan".into()) }
        let done = |now: Option<String>| now.is_some_and(|now| now == id || id == HIGH && is_fast(&now)); // never swaps Ultimate for High
        if done(current()?) { return Ok(()) }
        if !cfg(&["/setactive", &id]) && id == HIGH {
            cfg(&["/duplicatescheme", HIGH, COPY]);
            cfg(&["/setactive", COPY]);
        }
        if done(current()?) { Ok(()) } else { Err("Windows would not switch the power plan".into()) }
    }
    fn cfg(args: &[&str]) -> bool { hidden("powercfg.exe").args(args).status().is_ok_and(|s| s.success()) }
}

/// Windows keeps several graphics choices in one text value, like "VRROptimizeEnable=1;SwapEffectUpgradeEnable=1;"
pub mod dx {
    use super::*;
    pub const PATH: &str = "DX:\\";
    pub const GLOBAL: &str = "DirectXUserGlobalSettings";
    const KEY: &str = "HKCU:\\Software\\Microsoft\\DirectX\\UserGpuPreferences";

    fn parts(value: &str) -> Res<Vec<String>> {
        Ok(reg::get(KEY, value)?.map(|v| v.text()).unwrap_or_default().split(';').filter(|s| !s.is_empty()).map(String::from).collect())
    }
    pub fn get(value: &str, token: &str) -> Res<Option<String>> {
        Ok(parts(value)?.iter().find_map(|p| p.split_once('=').filter(|x| x.0 == token).map(|x| x.1.to_string())))
    }
    pub fn set(value: &str, token: &str, to: Option<&str>) -> Res<()> {
        let mut p = parts(value)?;
        p.retain(|s| s.split_once('=').is_none_or(|x| x.0 != token)); // leaves every other choice as it was
        if let Some(v) = to { p.push(format!("{token}={v}")) }
        if p.is_empty() { reg::delete(KEY, value) } else { reg::set(KEY, value, &Val::S(p.join(";") + ";")) }
    }
    /// Games told to use the fast graphics card
    pub fn games() -> Vec<String> {
        let mut g: Vec<_> = reg::names(KEY).into_iter()
            .filter(|n| n.to_lowercase().ends_with(".exe") && get(n, "GpuPreference").ok().flatten().as_deref() == Some("2")).collect();
        g.sort();
        g
    }
}

// ---------- Settings ----------
pub struct Reg { path: String, name: &'static str, on: Val, default: Option<Val> } // default: used when there is no original to restore
impl Reg {
    fn is_on(&self, now: &str) -> bool { if self.path == power::PATH { power::is_fast(now) } else { now == self.on.text() } }
}

pub struct Tweak {
    pub name: &'static str, pub info: &'static str,
    pub safe: bool,      // no downside: part of "Apply safe options"
    pub fps: bool,       // part of the Max FPS preset
    on_when_missing: bool,
    builds: std::ops::Range<u32>, // Windows versions that have it
    regs: Vec<Reg>,
}

pub const WIN11: u32 = 22000;
/// Windows build number, such as 19045 for Windows 10 or 22631 for Windows 11
pub fn build() -> u32 { reg::text("HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "CurrentBuildNumber").parse().unwrap_or(WIN11) }

/// The settings this version of Windows has
pub fn tweaks() -> Vec<Tweak> {
    let b = build();
    all_tweaks().into_iter().filter(|t| t.builds.contains(&b)).collect()
}

fn all_tweaks() -> Vec<Tweak> {
    let cv = |s: &str| format!("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\{s}");
    let pol = |s: &str| format!("HKLM:\\SOFTWARE\\Policies\\Microsoft\\{s}");
    let d = |path: String, name, on, default: Option<u32>| Reg { path, name, on: Val::D(on), default: default.map(Val::D) };
    let s = |path: &str, name, on: &str, default: Option<&str>| Reg { path: path.into(), name, on: Val::S(on.into()), default: default.map(|x| Val::S(x.into())) };
    let t = |name, info, safe, fps, regs| Tweak { name, info, safe, fps, on_when_missing: false, builds: 0..u32::MAX, regs };
    let cdm = |name| d(cv("ContentDeliveryManager"), name, 0, Some(1));
    let mouse = "HKCU:\\Control Panel\\Mouse";
    vec![
        t("Turn off transparency", "Less graphics work on the desktop", true, true, vec![d(cv("Themes\\Personalize"), "EnableTransparency", 0, Some(1))]),
        t("Reduce window animations", "Windows open and close faster", true, true, vec![
            s("HKCU:\\Control Panel\\Desktop\\WindowMetrics", "MinAnimate", "0", Some("1")),
            d(cv("Explorer\\Advanced"), "TaskbarAnimations", 0, Some(1))]),
        Tweak { builds: WIN11..u32::MAX, ..t("Turn off Widgets", "Stops the news and weather panel using RAM", true, true, vec![d(pol("Dsh"), "AllowNewsAndInterests", 0, None)]) },
        Tweak { builds: 0..WIN11, ..t("Turn off News and interests", "Stops the taskbar news and weather panel using RAM", true, true, vec![d(pol("Windows\\Windows Feeds"), "EnableFeeds", 0, None)]) },
        t("Stop Edge running in the background", "Edge still works, but says it is managed by your organization", true, true, vec![
            d(pol("Edge"), "StartupBoostEnabled", 0, None), d(pol("Edge"), "BackgroundModeEnabled", 0, None)]),
        Tweak { on_when_missing: true, ..t("Use Game Mode", "Gives games priority over background work", true, true, vec![
            d("HKCU:\\Software\\Microsoft\\GameBar".into(), "AutoGameModeEnabled", 1, Some(0))]) },
        t("Stop sharing updates with other PCs", "Saves upload. Your own updates still work", true, false, vec![d(pol("Windows\\DeliveryOptimization"), "DODownloadMode", 0, None)]),
        t("Turn off ads and app suggestions", "Also stops suggested apps installing themselves", true, false, vec![
            cdm("SilentInstalledAppsEnabled"), cdm("SystemPaneSuggestionsEnabled"), cdm("SoftLandingEnabled"),
            cdm("SubscribedContent-338388Enabled"), cdm("SubscribedContent-338389Enabled"),
            d(cv("Explorer\\Advanced"), "Start_IrisRecommendations", 0, Some(1)), d(cv("AdvertisingInfo"), "Enabled", 0, Some(1))]),
        t("Turn off web results in Start search", "Search only looks on your PC", true, false, vec![
            d("HKCU:\\Software\\Policies\\Microsoft\\Windows\\Explorer".into(), "DisableSearchBoxSuggestions", 1, None)]),
        t("Send only required diagnostic data", "Less data sent to Microsoft", true, false, vec![d(pol("Windows\\DataCollection"), "AllowTelemetry", 1, None)]),
        t("Turn off Game Bar recording", "Skip this if you save clips with Xbox Game Bar", false, true, vec![
            d("HKCU:\\System\\GameConfigStore".into(), "GameDVR_Enabled", 0, Some(1)), d(cv("GameDVR"), "AppCaptureEnabled", 0, Some(1))]),
        t("Use the High performance power plan", "Keeps the CPU fast. Ultimate Performance counts too. Uses more battery and runs hotter", false, true, vec![
            s(power::PATH, "Plan", power::HIGH, Some(power::BALANCED))]),
        Tweak { builds: 19041..u32::MAX, ..t("Use GPU scheduling", "Needed for DLSS frame generation. Turn it off if a game stutters. Needs a restart", false, true, vec![
            d("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers".into(), "HwSchMode", 2, None)]) },
        Tweak { builds: WIN11..u32::MAX, ..t("Speed up windowed games", "Lower delay for older DirectX games in windowed or borderless mode", false, true, vec![s(dx::PATH, "SwapEffectUpgradeEnable", "1", None)]) },
        Tweak { builds: 18362..u32::MAX, ..t("Use variable refresh rate", "Smoother games on G-Sync, FreeSync or VRR monitors. Does nothing on others", false, true, vec![s(dx::PATH, "VRROptimizeEnable", "1", None)]) },
        t("Turn off power throttling", "Stops Windows slowing apps down to save power. Uses more battery on a laptop", false, true, vec![
            d("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power\\PowerThrottling".into(), "PowerThrottlingOff", 1, None)]),
        t("Stop Store apps running in the background", "You may miss notifications from apps like Phone Link or WhatsApp", false, true, vec![
            d(pol("Windows\\AppPrivacy"), "LetAppsRunInBackground", 2, None)]),
        t("Turn off mouse acceleration", "Steadier aim, not more FPS. Your mouse will feel different, so the preset skips it", false, false, vec![
            s(mouse, "MouseSpeed", "0", Some("1")), s(mouse, "MouseThreshold1", "0", Some("6")), s(mouse, "MouseThreshold2", "0", Some("10"))]),
    ]
}

impl Tweak {
    pub fn is_on(&self) -> bool {
        self.regs.iter().all(|r| match reg::get(&r.path, r.name) {
            Ok(None) => self.on_when_missing,
            Ok(Some(v)) => r.is_on(&v.text()),
            Err(_) => false,
        })
    }
    /// Saves the original values before the first change, and never overwrites them later
    fn remember(&self) -> Res<Vec<Entry>> {
        let mut b = backup::load()?;
        for r in &self.regs {
            if b.iter().any(|e| e.is(r)) { continue }
            let old = reg::get(&r.path, r.name)?;
            b.push(Entry {
                path: r.path.clone(), name: r.name.into(), kind: if matches!(r.on, Val::D(_)) { "DWord" } else { "String" }.into(), existed: old.is_some(),
                old: match old { Some(Val::D(n)) => n.into(), Some(Val::S(s)) => s.into(), None => serde_json::Value::Null },
            });
        }
        backup::save(&b)?;
        Ok(b)
    }
    pub fn turn_on(&self) -> Res<()> {
        self.remember()?;
        for r in &self.regs { reg::set(&r.path, r.name, &r.on)? }
        let _ = history::mark(self.name); // only a label: the setting itself has changed
        Ok(())
    }
    pub fn turn_off(&self) -> Res<()> {
        let mut b = self.remember()?;
        for r in &self.regs {
            let i = b.iter().position(|e| e.is(r)).ok_or("The undo file is missing an entry")?;
            let was_on = if b[i].existed { r.is_on(&b[i].old_text()) } else { self.on_when_missing };
            if !was_on { b[i].restore()?; b.remove(i); }
            // Already on before this app, so the original would not turn it off: use the Windows default
            else if let Some(v) = &r.default { reg::set(&r.path, r.name, v)? }
            else { reg::delete(&r.path, r.name)? }
        }
        backup::save(&b)?;
        let _ = history::clear(self.name);
        Ok(())
    }
}

// ---------- Undo and history files (same format as version 1) ----------
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "PascalCase")]
pub struct Entry {
    path: String, name: String,
    #[serde(rename = "Type")] kind: String,
    existed: bool, old: serde_json::Value,
}
impl Entry {
    fn is(&self, r: &Reg) -> bool { self.path == r.path && self.name == r.name }
    fn old_text(&self) -> String { self.old.as_str().map(String::from).unwrap_or_else(|| self.old.to_string()) }
    fn restore(&self) -> Res<()> {
        if !self.existed { return reg::delete(&self.path, &self.name) }
        let v = if self.kind == "String" { Val::S(self.old_text()) } else {
            Val::D(self.old.as_i64().or_else(|| self.old_text().parse().ok()).ok_or("The undo file is damaged")? as u32)
        };
        reg::set(&self.path, &self.name, &v)
    }
}

pub fn data_dir() -> PathBuf { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("PC-Tune-Up") }

/// The window reads these files while a worker thread may be saving them, and Windows will not replace a file that is open
static FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_json<T: Serialize>(file: &Path, data: &T) -> Res<()> {
    let _lock = FILES.lock();
    fs::create_dir_all(data_dir()).map_err(msg)?;
    // Write a second file first, so a crash cannot leave half a file
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(data).map_err(msg)?).map_err(msg)?;
    // An antivirus scan can also hold a new file for a moment
    for _ in 0..20 {
        if fs::rename(&tmp, file).is_ok() { return Ok(()) }
        std::thread::sleep(Duration::from_millis(50));
    }
    fs::rename(&tmp, file).map_err(msg)
}
fn read_json<T: for<'a> Deserialize<'a> + Default>(file: &Path) -> Res<T> {
    let _lock = FILES.lock();
    match fs::read_to_string(file) {
        Ok(s) => serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(|_| format!("This file is damaged: {}", file.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(msg(e)),
    }
}

pub mod backup {
    use super::*;
    fn file() -> PathBuf { data_dir().join("backup.json") }
    pub fn any() -> bool { file().exists() }
    pub fn load() -> Res<Vec<Entry>> { read_json(&file()) }
    pub fn save(b: &[Entry]) -> Res<()> {
        if !b.is_empty() { return write_json(&file(), &b) }
        if any() { fs::remove_file(file()).map_err(msg)? }
        Ok(())
    }
    /// Returns how many settings could not be restored
    pub fn undo_all() -> Res<usize> {
        let all = all_tweaks(); // including ones from before a Windows upgrade
        let mut left = load()?;
        // Only ever writes settings this app manages, whatever the file says
        left.retain(|e| all.iter().flat_map(|t| &t.regs).any(|r| e.is(r)) && e.restore().is_err());
        save(&left)?;
        for t in &all { if !t.regs.iter().any(|r| left.iter().any(|e| e.is(r))) { history::clear(t.name)? } }
        Ok(left.len())
    }
}

/// Remembers what was done with this app, and when
pub mod history {
    use super::*;
    fn file() -> PathBuf { data_dir().join("history.json") }
    fn load() -> BTreeMap<String, String> { read_json(&file()).unwrap_or_default() } // only used for labels
    pub fn mark(what: &str) -> Res<()> {
        let mut h = load();
        h.insert(what.into(), chrono::Local::now().format("%Y-%m-%d").to_string());
        write_json(&file(), &h)
    }
    pub fn clear(what: &str) -> Res<()> {
        let mut h = load();
        if h.remove(what).is_some() { write_json(&file(), &h) } else { Ok(()) }
    }
    /// "Dec 25, 2026", or None if it was never done here
    pub fn when(what: &str) -> Option<String> {
        chrono::NaiveDate::parse_from_str(load().get(what)?, "%Y-%m-%d").ok().map(|d| d.format("%b %-d, %Y").to_string())
    }
}

// ---------- Startup apps, switched the same way Task Manager does it ----------
#[derive(Clone)]
pub struct Startup { pub name: String, pub info: String, pub safe: bool, pub on: bool, approved: String, key: String }

impl Startup {
    pub fn history_key(&self) -> String { format!("startup:{}|{}", self.approved, self.key) }
    pub fn set(&self, on: bool) -> Res<()> {
        let mut b = vec![0u8; 12];
        b[0] = if on { 2 } else { 3 };
        if !on {
            // Windows file time: 100 ns steps since 1601
            let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64 / 100 + 116_444_736_000_000_000;
            b[4..].copy_from_slice(&t.to_le_bytes());
        }
        reg::set_bytes(&self.approved, &self.key, b)?;
        if on { history::clear(&self.history_key()) } else { history::mark(&self.history_key()) }
    }
    fn new(name: String, info: String, approved: String, key: String) -> Self {
        // Launchers, chat apps and updaters that work fine when opened by hand
        const SAFE: [&str; 24] = ["discord", "steam", "epicgames", "spotify", "eadm", "eadesktop", "riotclient", "goggalaxy", "battle.net", "ubisoft",
            "microsoftedgeautolaunch", "googlechromeautolaunch", "opera", "teams", "skype", "zoom", "adobe", "ccleaner", "itunes", "utorrent",
            "bittorrent", "roblox", "overwolf", "medal"];
        let low = name.to_lowercase();
        let on = reg::raw(&approved, &key).ok().flatten().is_none_or(|v| v.bytes.first().is_none_or(|b| b & 1 == 0));
        Startup { safe: SAFE.iter().any(|s| low.contains(s)), on, name, info, approved, key }
    }
    pub fn load() -> Vec<Startup> {
        const RUN: &str = "Microsoft\\Windows\\CurrentVersion\\Run";
        const OK: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\";
        let mut list = Vec::new();
        for (path, approved) in [(format!("HKCU:\\SOFTWARE\\{RUN}"), format!("HKCU:\\{OK}Run")), (format!("HKLM:\\SOFTWARE\\{RUN}"), format!("HKLM:\\{OK}Run")),
            (format!("HKLM:\\SOFTWARE\\WOW6432Node\\{RUN}"), format!("HKLM:\\{OK}Run32"))] {
            for n in reg::names(&path) {
                if n.is_empty() || n == "SecurityHealth" { continue } // leave the Windows Security icon alone
                list.push(Startup::new(n.clone(), exe_path(&reg::text(&path, &n)), approved.clone(), n));
            }
        }
        for (var, hive) in [("APPDATA", "HKCU"), ("ProgramData", "HKLM")] {
            let dir = PathBuf::from(std::env::var_os(var).unwrap_or_default()).join("Microsoft\\Windows\\Start Menu\\Programs\\Startup");
            for f in fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.path().is_file()) {
                let n = f.file_name().to_string_lossy().into_owned();
                if n.eq_ignore_ascii_case("desktop.ini") { continue }
                let stem = f.path().file_stem().unwrap_or_default().to_string_lossy().into_owned();
                list.push(Startup::new(stem, "In your Startup folder".into(), format!("{hive}:\\{OK}StartupFolder"), n));
            }
        }
        list.sort_by_key(|i| (!i.safe, i.name.to_lowercase()));
        list
    }
}

pub fn exe_path(cmd: &str) -> String {
    let cmd = cmd.trim();
    // rundll32 only starts something else, so name that instead
    if let Some(i) = cmd.to_ascii_lowercase().find("rundll32.exe") {
        let rest = cmd[i + 12..].trim_start_matches('"').trim();
        let file = if let Some(q) = rest.strip_prefix('"') { q.split('"').next() } else { rest.split(',').next() }.unwrap_or("");
        if !file.is_empty() { return file.into() }
    }
    if let Some(rest) = cmd.strip_prefix('"') { return rest.split('"').next().unwrap_or("").into() }
    match cmd.to_ascii_lowercase().find(".exe") { Some(i) => cmd[..i + 4].into(), None => cmd.into() }
}

// ---------- Windows extras that can be removed ----------
pub struct StoreApp { pub id: &'static str, pub name: &'static str, pub info: &'static str, pub safe: bool }
impl StoreApp {
    pub fn history_key(&self) -> String { format!("app:{}", self.id) }
    pub fn remove(&self) -> Res<()> {
        powershell(&format!("Get-AppxPackage -Name '{}' | Remove-AppxPackage", self.id))?;
        history::mark(&self.history_key())
    }
}
const fn app(id: &'static str, name: &'static str, info: &'static str, safe: bool) -> StoreApp { StoreApp { id, name, info, safe } }
/// Safe = holds nothing of yours. The rest can hold your files, chats or accounts.
pub static APPS: [StoreApp; 16] = [
    app("Microsoft.BingNews", "News", "Headlines from MSN", true),
    app("Microsoft.WindowsFeedbackHub", "Feedback Hub", "Sends feedback to Microsoft", true),
    app("Microsoft.Getstarted", "Tips", "Windows tips", true),
    app("Microsoft.BingWeather", "Weather", "Forecasts", true),
    app("Microsoft.MicrosoftOfficeHub", "Microsoft 365 hub", "Links to Office. Does not remove Word or Excel", true),
    app("Microsoft.Copilot", "Copilot", "Microsoft's AI assistant", true),
    app("Microsoft.549981C3F5F10", "Cortana", "Microsoft's old voice assistant", true),
    app("Microsoft.Microsoft3DViewer", "3D Viewer", "Opens 3D model files", true),
    app("Microsoft.MixedReality.Portal", "Mixed Reality Portal", "Only for Windows VR headsets", true),
    app("Microsoft.SkypeApp", "Skype", "Keep it if you have chats in it", false),
    app("Microsoft.PowerAutomateDesktop", "Power Automate", "Keep it if you built any automations", false),
    app("MSTeams", "Teams", "Keep it if you use it for chat, school or work", false),
    app("Microsoft.OutlookForWindows", "Outlook (new)", "Keep it if it is your email app", false),
    app("Microsoft.Todos", "To Do", "Keep it if you have task lists in it", false),
    app("Microsoft.MicrosoftSolitaireCollection", "Solitaire", "Keep it if you play it", false),
    app("Clipchamp.Clipchamp", "Clipchamp", "Video editor. Deletes projects saved only on this PC", false),
];
pub fn installed_apps() -> Res<HashSet<String>> {
    Ok(powershell("Get-AppxPackage | ForEach-Object { $_.Name }")?.lines().map(|l| l.trim().to_string()).collect())
}

pub fn windows_dir() -> PathBuf { PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())) }
pub fn hidden(exe: &str) -> Command {
    // The 32-bit version on 64-bit Windows has to ask for the real System32
    let real = windows_dir().join("Sysnative");
    let mut c = Command::new(if real.is_dir() { real } else { windows_dir().join("System32") }.join(exe));
    c.creation_flags(0x0800_0000).stdin(Stdio::null()); // no console window
    c
}
/// Only ever called with fixed commands from this file
fn powershell(command: &str) -> Res<String> {
    let script = format!("$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; try {{ {command} }} catch {{ [Console]::Error.Write($_.Exception.Message); exit 1 }}");
    let out = hidden("WindowsPowerShell\\v1.0\\powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &script]).output().map_err(msg)?;
    if out.status.success() { return Ok(String::from_utf8_lossy(&out.stdout).into_owned()) }
    let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if e.is_empty() { "Windows reported an error".into() } else { e })
}

pub const RESTORE_KEY: &str = "restorepoint";
pub fn restore_point() -> Res<()> {
    const KEY: &str = "HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\SystemRestore";
    const NAME: &str = "SystemRestorePointCreationFrequency";
    let old = reg::get(KEY, NAME)?;
    reg::set(KEY, NAME, &Val::D(0))?; // Windows normally allows one a day; lift that for this one
    let made = powershell("Enable-ComputerRestore -Drive ($env:SystemDrive + '\\'); Checkpoint-Computer -Description 'Before PC Tune-Up' -RestorePointType MODIFY_SETTINGS");
    match old { Some(v) => reg::set(KEY, NAME, &v)?, None => reg::delete(KEY, NAME)? }
    made?;
    history::mark(RESTORE_KEY)
}

/// Opens a web page or Settings page. Explorer does it, so the browser does not get this app's admin rights.
pub fn open(target: &str) -> Res<()> {
    if target.contains('"') { return Err("That link is not valid".into()) }
    Command::new(windows_dir().join("explorer.exe")).raw_arg(format!("\"{target}\"")).spawn().map(|_| ()).map_err(msg)
}

// ---------- Temp files ----------
pub const TEMP_KEY: &str = "temp";
/// Counts (or deletes) files not touched since the cutoff. Returns bytes.
pub fn sweep(dir: &Path, cutoff: SystemTime, delete: bool) -> u64 {
    let mut total = 0;
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = fs::symlink_metadata(f.path()) else { continue };
        if m.file_attributes() & 0x400 != 0 { continue } // never follow links elsewhere
        if m.is_dir() { total += sweep(&f.path(), cutoff, delete); continue }
        let old = |t: io::Result<SystemTime>| t.is_ok_and(|t| t < cutoff);
        if old(m.modified()) && old(m.created()) && (!delete || fs::remove_file(f.path()).is_ok()) { total += m.len() }
    }
    total
}
pub fn sweep_all(delete: bool) -> u64 {
    let cutoff = SystemTime::now() - Duration::from_secs(7 * 86400);
    let n = [std::env::temp_dir(), windows_dir().join("Temp")].iter().map(|d| sweep(d, cutoff, delete)).sum();
    if delete { let _ = history::mark(TEMP_KEY); }
    n
}

// ---------- Hardware ----------
use windows_sys::core::GUID;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::{Diagnostics::ToolHelp::*, Power::PowerReadACValueIndex, ProcessStatus::*, RemoteDesktop::*, SystemInformation::*, Threading::*}, UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*}};

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
pub fn narrow(w: &[u16]) -> String { String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]) }

/// RAM in use and in total, in bytes
pub fn memory() -> (u64, u64) {
    unsafe {
        let mut s: MEMORYSTATUSEX = std::mem::zeroed();
        s.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut s) == 0 { return (0, 0) }
        (s.ullTotalPhys - s.ullAvailPhys, s.ullTotalPhys)
    }
}
/// One running process, as Windows reports it
pub struct Process { pub pid: u32, pub started: i64, pub exe: String, pub memory: u64, pub cpu: i64, pub io: i64, pub service: bool }

/// Everything that is running. The memory is what only that process uses, the same number Task Manager shows.
/// Memory shared between a browser's many processes would otherwise be counted once for each of them.
pub fn processes() -> Vec<Process> {
    #[repr(C)]
    struct Raw {
        next: u32, threads: u32, private: i64, faults: u32, peak_threads: u32, cycles: u64, started: i64, user: i64, kernel: i64,
        name_len: u16, name_max: u16, name: *const u16, priority: i32, pid: usize, parent: usize, handles: u32, session: u32,
        key: usize, peak_virtual: usize, virtual_size: usize, page_faults: u32, sizes: [usize; 9], operations: [i64; 3], read: i64, written: i64,
    }
    #[link(name = "ntdll")]
    extern "system" { fn NtQuerySystemInformation(class: i32, out: *mut u64, len: u32, need: *mut u32) -> i32; }
    let mut list = Vec::new();
    let mut buf = vec![0u64; 1 << 17]; // u64 so the entries are aligned
    unsafe {
        loop {
            let mut need = 0;
            let r = NtQuerySystemInformation(5, buf.as_mut_ptr(), (buf.len() * 8) as u32, &mut need);
            if r == 0 { break }
            // 0xC0000004: more room needed
            if r as u32 != 0xC000_0004 || buf.len() > 1 << 23 { return list }
            buf.resize((need as usize / 8 + 8192).max(buf.len() * 2), 0);
        }
        let mut at = 0;
        loop {
            let p = &*(buf.as_ptr() as *const u8).add(at).cast::<Raw>();
            // The only one without a name is the idle time
            if !p.name.is_null() && p.pid != 0 {
                let exe = String::from_utf16_lossy(std::slice::from_raw_parts(p.name, p.name_len as usize / 2));
                list.push(Process { pid: p.pid as u32, started: p.started, exe, memory: if p.private > 0 { p.private as u64 } else { p.sizes[1] as u64 }, cpu: p.user + p.kernel, io: p.read + p.written, service: p.session == 0 });
            }
            if p.next == 0 { break }
            at += p.next as usize;
        }
    }
    list
}
fn private_memory() -> HashMap<String, u64> {
    let mut sums: HashMap<String, u64> = HashMap::new();
    for p in processes() { if p.memory > 0 { *sums.entry(label(&p.exe)).or_default() += p.memory } }
    sums
}

/// The accent color picked in Windows, in the shade it uses for light or dark mode
pub fn accent(dark: bool) -> Option<[u8; 3]> {
    let v = reg::raw("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent", "AccentPalette").ok()??;
    let at = if dark { 4 } else { 16 }; // 8 shades from light to dark, 4 bytes each
    Some([*v.bytes.get(at)?, *v.bytes.get(at + 1)?, *v.bytes.get(at + 2)?])
}

/// The look picked in Settings
pub fn saved_theme() -> usize { fs::read_to_string(data_dir().join("theme")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0) }
pub fn save_theme(n: usize) -> Res<()> {
    fs::create_dir_all(data_dir()).map_err(msg)?;
    fs::write(data_dir().join("theme"), n.to_string()).map_err(msg)
}

pub fn label(exe: &str) -> String {
    match exe.strip_suffix(".exe").unwrap_or(exe) { "svchost" => "Windows services".into(), n => n.into() }
}
pub fn top_memory(count: usize) -> Vec<(String, u64)> {
    let mut sums = private_memory();
    if sums.is_empty() { sums = working_sets() }
    let mut v: Vec<_> = sums.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(count);
    v
}
/// Less exact, for when Windows will not give the numbers above
fn working_sets() -> HashMap<String, u64> {
    let mut sums: HashMap<String, u64> = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return sums }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
            if !h.is_null() {
                let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                if K32GetProcessMemoryInfo(h, &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) != 0 {
                    *sums.entry(label(&narrow(&e.szExeFile))).or_default() += m.WorkingSetSize as u64;
                }
                CloseHandle(h);
            }
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    sums
}
/// Main monitor: refresh rate now, and the best it offers at this resolution
pub fn refresh_rate() -> Option<(u32, u32)> {
    unsafe {
        let mut m: DEVMODEW = std::mem::zeroed();
        m.dmSize = size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut m) == 0 { return None }
        let (w, h, now) = (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency);
        let (mut best, mut i) = (now, 0);
        while EnumDisplaySettingsW(std::ptr::null(), i, &mut m) != 0 {
            if m.dmPelsWidth == w && m.dmPelsHeight == h { best = best.max(m.dmDisplayFrequency) }
            i += 1;
        }
        (now > 1).then_some((now, best))
    }
}
pub struct Gpu { pub name: String, pub site: &'static str, pub date: Option<chrono::NaiveDate> }
pub fn gpu() -> Option<Gpu> {
    let mut found: Option<Gpu> = None;
    for i in 0..8 {
        let key = format!("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{i:04}");
        let name = reg::text(&key, "DriverDesc");
        let low = name.to_lowercase();
        let site = if low.contains("nvidia") { "https://www.nvidia.com/drivers" }
            else if low.contains("amd") || low.contains("radeon") { "https://www.amd.com/support" }
            else if low.contains("intel") { "https://www.intel.com/content/www/us/en/support/detect.html" } else { continue };
        if found.is_some() && low.contains("intel") { continue } // prefer a separate card over a built-in one
        found = Some(Gpu { name, site, date: chrono::NaiveDate::parse_from_str(&reg::text(&key, "DriverDate"), "%m-%d-%Y").ok() });
    }
    found
}

// ---------- Starting up ----------
/// Room for a window on the main monitor, after scaling and the taskbar
pub fn work_area() -> (f32, f32) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let dpi = GetDpiForSystem().max(96) as f32 / 96.0;
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as _, 0) == 0 { return (1280.0, 720.0) }
        ((r.right - r.left) as f32 / dpi, (r.bottom - r.top) as f32 / dpi)
    }
}

/// Some graphics drivers cannot draw the window, or crash trying. A note is left while the graphics card is
/// first used, and removed once it works. If the note is still there next time, the app draws without the card,
/// until the driver changes.
pub mod graphics {
    use super::*;
    fn note() -> PathBuf { data_dir().join("graphics-check") }
    fn driver() -> String { gpu().map_or("unknown".into(), |g| format!("{} {:?}", g.name, g.date)) }
    pub fn failed_before() -> bool { fs::read_to_string(note()).is_ok_and(|s| s == driver()) }
    pub fn trying() { let _ = fs::create_dir_all(data_dir()); let _ = fs::write(note(), driver()); }
    pub fn works() { let _ = fs::remove_file(note()); }
}
/// Starts this app again, drawing without the graphics card
pub fn restart_without_gpu() -> bool {
    std::env::current_exe().is_ok_and(|e| Command::new(e).arg("/safe-graphics").spawn().is_ok())
}

/// False if the app is already open (and brings that window forward)
pub fn first_instance(title: &str, wait: bool) -> bool {
    unsafe {
        // Tries for a moment, in case the app is just restarting
        for _ in 0..if wait { 20 } else { 1 } {
            let h = CreateMutexW(std::ptr::null(), 1, wide("PC-Tune-Up-single").as_ptr());
            if GetLastError() != ERROR_ALREADY_EXISTS { return true }
            CloseHandle(h);
            std::thread::sleep(Duration::from_millis(100));
        }
        let w = FindWindowW(std::ptr::null(), wide(title).as_ptr());
        if !w.is_null() { ShowWindow(w, SW_RESTORE); SetForegroundWindow(w); }
        false
    }
}
/// On a standard account, admin permission runs the app as a different user, whose settings are not yours
pub fn different_user() -> bool {
    unsafe {
        let (mut p, mut n) = (std::ptr::null_mut(), 0);
        if WTSQuerySessionInformationW(std::ptr::null_mut(), u32::MAX, WTSUserName, &mut p, &mut n) == 0 || p.is_null() { return false }
        let who = narrow(std::slice::from_raw_parts(p, n as usize / 2));
        WTSFreeMemory(p as _);
        !who.is_empty() && std::env::var("USERNAME").is_ok_and(|me| !me.eq_ignore_ascii_case(&who))
    }
}
pub fn error_box(text: &str) {
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("PC Tune-Up").as_ptr(), MB_ICONERROR); }
}

#[cfg(test)]
mod tests {
    use super::*;
    // One test, because every check shares the same registry
    #[test]
    fn everything_can_be_undone() {
        let all = tweaks();
        let find = |s: &str| all.iter().find(|t| t.name.contains(s)).unwrap();
        let state = || all.iter().flat_map(|t| &t.regs).map(|r| (r.name, reg::get(&r.path, r.name).unwrap())).collect::<Vec<_>>();
        power::activate(power::BALANCED).unwrap();
        let dxkey = "HKCU:\\Software\\Microsoft\\DirectX\\UserGpuPreferences";
        reg::set(dxkey, dx::GLOBAL, &Val::S("Other=5;VRROptimizeEnable=0;".into())).unwrap();
        find("diagnostic").regs.iter().for_each(|r| reg::set(&r.path, r.name, &r.on).unwrap());
        find("mouse").regs.iter().for_each(|r| reg::set(&r.path, r.name, &Val::S("1".into())).unwrap());
        let _ = fs::remove_dir_all(data_dir());
        let before = state();

        assert_eq!(all.iter().filter(|t| t.fps).count(), if build() < WIN11 { 11 } else { 12 });
        assert_eq!(all.iter().any(|t| t.name.contains("Widgets")), build() >= WIN11);
        let mut names: Vec<_> = all_tweaks().iter().flat_map(|t| t.regs.iter().map(|r| format!("{} {}", r.path, r.name))).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n, "two settings share a value");
        println!("Windows build {}, {}-bit", build(), usize::BITS);
        assert_eq!(all.iter().filter(|t| t.safe).count(), 9);
        assert!(find("Game Mode").is_on() && find("diagnostic").is_on() && history::when(find("diagnostic").name).is_none());
        for _ in 0..2 { all.iter().for_each(|t| t.turn_on().unwrap()) }
        assert!(all.iter().all(|t| t.is_on() && history::when(t.name).is_some()));
        assert_eq!(backup::undo_all().unwrap(), 0);
        assert_eq!(state(), before);
        assert!(!backup::any() && all.iter().all(|t| history::when(t.name).is_none()));
        for t in &all { t.turn_on().unwrap(); t.turn_off().unwrap(); assert!(!t.is_on(), "{} stayed on", t.name) }
        backup::undo_all().unwrap();
        assert_eq!(state(), before);

        // Undo files from version 1, and entries this app does not own
        fs::write(data_dir().join("backup.json"), "\u{feff}[{\"Path\":\"HKCU:\\\\Evil\",\"Name\":\"x\",\"Type\":\"DWord\",\"Existed\":true,\"Old\":1},\
            {\"Path\":\"HKCU:\\\\Control Panel\\\\Mouse\",\"Name\":\"MouseSpeed\",\"Type\":\"String\",\"Existed\":true,\"Old\":\"7\"}]").unwrap();
        assert_eq!(backup::undo_all().unwrap(), 0);
        assert_eq!(reg::get("HKCU:\\Evil", "x").unwrap(), None);
        assert_eq!(reg::text("HKCU:\\Control Panel\\Mouse", "MouseSpeed"), "7");

        // These need a pretend powercfg.exe, so they only run in the Wine test setup
        if std::env::var("FAKE_POWERCFG").is_ok() {
            // Someone already on their own copy of Ultimate Performance keeps it
            let own = "11111111-2222-3333-4444-555555555555";
            reg::set(&format!("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Power\\User\\PowerSchemes\\{own}"), "FriendlyName", &Val::S("Ultimate Performance".into())).unwrap();
            power::activate(own).unwrap();
            let plan = find("power plan");
            assert!(plan.is_on());
            plan.turn_on().unwrap();
            assert_eq!(power::current().unwrap().unwrap(), own);
            plan.turn_off().unwrap();
            assert!(!plan.is_on() && power::current().unwrap().unwrap() == power::BALANCED);
            backup::undo_all().unwrap();
            assert_eq!(power::current().unwrap().unwrap(), own);
            power::activate(power::BALANCED).unwrap();

            // Laptops where Windows hides the High performance plan
            fs::write("C:\\hide", "").unwrap();
            find("power plan").turn_on().unwrap();
            assert!(find("power plan").is_on());
            backup::undo_all().unwrap();
            fs::remove_file("C:\\hide").unwrap();
            assert_eq!(power::current().unwrap().unwrap(), power::BALANCED);
        }

        dx::set("C:\\g\\a.exe", "GpuPreference", Some("2")).unwrap();
        assert_eq!(dx::games(), ["C:\\g\\a.exe"]);
        dx::set("C:\\g\\a.exe", "GpuPreference", None).unwrap();
        assert!(dx::games().is_empty() && dx::get(dx::GLOBAL, "Other").unwrap().unwrap() == "5");

        let run = "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
        reg::set(run, "Discord", &Val::S("\"C:\\x y\\Update.exe\" --p".into())).unwrap();
        reg::set(run, "SecurityHealth", &Val::S("s".into())).unwrap();
        let discord = || Startup::load().into_iter().find(|s| s.name == "Discord").unwrap();
        discord().set(false).unwrap();
        assert!(!discord().on && discord().safe && discord().info == "C:\\x y\\Update.exe" && history::when(&discord().history_key()).is_some());
        discord().set(true).unwrap();
        assert!(discord().on && Startup::load().iter().all(|s| s.name != "SecurityHealth"));
        reg::delete(run, "SecurityHealth").unwrap();
        assert_eq!(exe_path("C:\\a b\\c.exe -z"), "C:\\a b\\c.exe");
        assert_eq!(exe_path("C:\\W\\rundll32.exe C:\\W\\Logi.dll,Fetch"), "C:\\W\\Logi.dll");
        assert_eq!(exe_path("\"C:\\W\\rundll32.exe\" \"C:\\a b\\x.dll\",Go"), "C:\\a b\\x.dll");

        let dir = Path::new("C:\\ttest\\s");
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("f"), "abc").unwrap();
        let now = SystemTime::now();
        assert_eq!(sweep(dir, now - Duration::from_secs(60), true), 0);
        assert_eq!(sweep(dir, now + Duration::from_secs(60), false), 3);
        assert!(dir.join("f").exists());
        assert_eq!(sweep(dir, now + Duration::from_secs(60), true), 3);
        assert!(!dir.join("f").exists());

        // Saving while the window keeps reading
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = stop.clone();
        let reader = std::thread::spawn(move || while !s2.load(std::sync::atomic::Ordering::Relaxed) { history::when("a"); });
        for _ in 0..200 { history::mark("a").unwrap(); }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        reader.join().unwrap();

        assert!(memory().1 > 0 && !top_memory(5).is_empty());
        let _ = fs::remove_dir_all(data_dir());
    }

    #[test]
    #[ignore = "needs real Windows"]
    fn live_store_apps() {
        let apps = installed_apps().unwrap();
        println!("{} Store apps", apps.len());
        assert!(!apps.is_empty());
    }
    #[test]
    #[ignore = "needs real Windows"]
    fn live_memory() {
        let top = top_memory(5);
        println!("{top:?}");
        assert!(!private_memory().is_empty());
    }
}
