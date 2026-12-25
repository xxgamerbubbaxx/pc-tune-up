//! Uninstalls programs, then finds what they left behind.
//! Files go to the Recycle Bin and registry keys are backed up first, so a wrong guess can be put back.
use crate::win::*;
use std::collections::HashSet;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*, UI::Shell::*};

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub name: String, pub publisher: String, pub version: String, pub size: u64, pub date: String,
    pub icon: Option<String>, pub needed: bool, // needed: other programs or the hardware may rely on it
    pub key: String, command: String, folder: Option<PathBuf>,
}

const UNINSTALL: [&str; 3] = ["HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall", "HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    "HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"];

pub fn programs() -> Vec<Program> {
    let mut list: Vec<Program> = UNINSTALL.iter().flat_map(|root| reg::keys(root).into_iter().filter_map(move |k| read(root, &k))).collect();
    list.sort_by_key(|p| p.name.to_lowercase());
    // The same program can be listed twice, once for each kind of Windows program
    list.dedup_by(|a, b| a.name == b.name && a.version == b.version && a.command == b.command);
    list
}

fn read(root: &str, id: &str) -> Option<Program> {
    let key = format!("{root}\\{id}");
    let t = |n: &str| reg::text(&key, n).trim().to_string();
    let name = t("DisplayName");
    // Updates and hidden parts of other programs are not programs of their own. This app has its own uninstaller.
    if name.is_empty() || id == "PCTuneUp" || t("SystemComponent") == "1" || !t("ParentKeyName").is_empty() { return None }
    let command = if t("WindowsInstaller") == "1" && id.starts_with('{') { format!("msiexec.exe /x{id}") } else { t("UninstallString") };
    if command.is_empty() { return None }
    let d = t("InstallDate");
    let folder = t("InstallLocation").trim_matches('"').trim_end_matches('\\').to_string();
    let icon = t("DisplayIcon").rsplit_once(',').map_or(t("DisplayIcon"), |x| x.0.to_string()).trim_matches('"').to_string();
    let low = name.to_lowercase();
    let needed = ["visual c++", "redistributable", ".net ", "webview2", "driver", "chipset", "nvidia", "amd software", "realtek", "directx", "intel(r)", "intel®", "vulkan", "update health", "windows sdk", "physx", "easy anti-cheat", "easyanticheat", "battleye"]
        .iter().any(|w| low.contains(w));
    Some(Program {
        publisher: t("Publisher"), version: t("DisplayVersion"), size: t("EstimatedSize").parse::<u64>().unwrap_or(0) * 1024,
        date: chrono::NaiveDate::parse_from_str(&d, "%Y%m%d").map(|d| d.format("%b %-d, %Y").to_string()).unwrap_or_default(),
        icon: Path::new(&icon).is_file().then_some(icon), needed, key, command, folder: (!folder.is_empty()).then(|| folder.into()), name,
    })
}

impl Program {
    /// Opens the program's own uninstaller. It decides what to ask and what to keep.
    pub fn start(&self) -> Res<()> {
        let mut line = wide(&self.command);
        unsafe {
            let mut s: STARTUPINFOW = std::mem::zeroed();
            s.cb = size_of::<STARTUPINFOW>() as u32;
            let mut p: PROCESS_INFORMATION = std::mem::zeroed();
            if CreateProcessW(std::ptr::null(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), &s, &mut p) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            CloseHandle(p.hThread);
            CloseHandle(p.hProcess);
        }
        Ok(())
    }
    pub fn installed(&self) -> bool { !reg::text(&self.key, "DisplayName").is_empty() }
}

// ---------- Leftovers ----------
#[derive(Clone, Debug, PartialEq)]
pub enum Kind { Folder, Shortcut, Registry }
#[derive(Clone, Debug)]
pub struct Left { pub kind: Kind, pub path: String, pub size: u64, pub about: &'static str, pub tick: bool }

/// "7-Zip 23.01 (x64)" and "7-Zip" both become "7zip", so names only match when they are really the same
fn plain(s: &str) -> String {
    let mut s = s.to_lowercase();
    while let (Some(a), Some(b)) = (s.find('('), s.find(')')) { if a < b { s.replace_range(a..=b, " ") } else { break } }
    let mut words: Vec<&str> = s.split_whitespace().collect();
    while words.len() > 1 {
        let w = words[words.len() - 1];
        let number = w.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_digit() || ".vb-".contains(c));
        if number || ["version", "x64", "x86", "64-bit", "32-bit", "-"].contains(&w) { words.pop(); } else { break }
    }
    words.concat().chars().filter(|c| c.is_alphanumeric() || *c == '+' || *c == '#').collect()
}

/// Names that belong to more than one program, or to Windows
fn too_common(name: &str) -> bool {
    name.chars().count() < 4 || ["microsoft", "windows", "windowsapps", "common", "commonfiles", "temp", "packages", "programs", "google", "adobe", "apple", "intel", "nvidia", "nvidiacorporation", "mozilla", "classes",
        "policies", "clients", "wow6432node", "internetexplorer", "local", "roaming", "locallow", "users", "data", "games", "steam", "epicgames", "driver", "drivers", "setup", "update", "launcher", "client", "java", "python",
        "public", "default", "startup", "system", "system32", "packagecache", "regid", "ubisoft", "electronicarts", "riotgames", "rockstargames", "valve", "realtek"].contains(&name)
}

fn var(name: &str) -> Option<PathBuf> { std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute()) }
fn low(p: &Path) -> String { p.to_string_lossy().to_lowercase().trim_end_matches('\\').replace('/', "\\") }
fn inside(p: &str, dir: &str) -> bool { p.strip_prefix(dir).is_some_and(|r| r.starts_with('\\')) }

fn program_roots() -> Vec<PathBuf> {
    let mut v: Vec<_> = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(|n| var(n)).chain(var("LOCALAPPDATA").map(|p| p.join("Programs"))).collect();
    v.dedup();
    v
}

/// The last word on whether a folder may ever be removed, whatever the search found
fn may_remove(dir: &Path, others: &[Program]) -> bool {
    let p = low(dir);
    let parts: Vec<&str> = p.split('\\').collect();
    // A real folder at least two deep, such as C:\Games\Thing, written plainly
    if parts.len() < 3 || parts[0].len() != 2 || !parts[0].ends_with(':') || parts.iter().any(|x| x.is_empty() || *x == "." || *x == ".." || x.contains('~')) { return false }
    let Ok(m) = std::fs::symlink_metadata(dir) else { return false };
    if !m.is_dir() || m.file_attributes() & 0x400 != 0 { return false } // a link to somewhere else
    let win = low(&windows_dir());
    if p == win || inside(&p, &win) { return false }
    let mut keep: Vec<PathBuf> = program_roots();
    keep.extend(["ProgramData", "PUBLIC", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "OneDrive", "TEMP"].iter().filter_map(|n| var(n)));
    if let Some(home) = var("USERPROFILE") { keep.extend(["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music", "Saved Games", "AppData", "AppData\\LocalLow"].iter().map(|d| home.join(d))) }
    if let Some(me) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) { keep.push(me) }
    // Never one of these, or a folder that holds one of them
    if keep.iter().map(|k| low(k)).any(|k| k == p || inside(&k, &p)) { return false }
    // Never the person's own files
    if let Some(home) = var("USERPROFILE") {
        let home = low(&home);
        if inside(&p, &home) && !inside(&p, &(home + "\\appdata")) { return false }
    }
    // Never a folder that another program is in, or that is part of another program
    !others.iter().filter_map(|o| o.folder.as_ref()).map(|f| low(f)).filter(|f| f.len() > 3).any(|f| f == p || inside(&f, &p) || inside(&p, &f))
}

fn size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| match std::fs::symlink_metadata(f.path()) {
        Ok(m) if m.file_attributes() & 0x400 != 0 => 0,
        Ok(m) if m.is_dir() => size(&f.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    }).sum()
}
fn children(dir: &Path) -> Vec<PathBuf> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).collect() }
fn named(p: &Path, stem: bool) -> String { plain(&if stem { p.file_stem() } else { p.file_name() }.unwrap_or_default().to_string_lossy()) }

/// Looks only for things with exactly this program's name, in the places programs put them
pub fn leftovers(p: &Program) -> Vec<Left> {
    let others: Vec<Program> = programs().into_iter().filter(|o| o.key != p.key).collect();
    let still = p.installed();
    let (name, maker) = (plain(&p.name), plain(&p.publisher));
    let ours = !too_common(&name) && others.iter().all(|o| plain(&o.name) != name);
    let mut out: Vec<Left> = Vec::new();
    let mut seen = HashSet::new();
    let mut folder = |out: &mut Vec<Left>, dir: PathBuf, about, tick| {
        if may_remove(&dir, &others) && seen.insert(low(&dir)) { out.push(Left { kind: Kind::Folder, size: size(&dir), path: dir.to_string_lossy().into(), about, tick }) }
    };
    // Where it was installed. Only ticked when the folder is clearly its own.
    if let Some(dir) = &p.folder {
        let own = ours && named(dir, false) == name || program_roots().iter().any(|r| inside(&low(dir), &low(r)));
        folder(&mut out, dir.clone(), "Where it was installed", own && !still);
    }
    if ours {
        let mut places: Vec<(PathBuf, &'static str, bool)> = program_roots().into_iter().map(|r| (r, "Program files", true)).collect();
        places.extend(["ProgramData", "LOCALAPPDATA", "APPDATA"].iter().filter_map(|n| var(n)).map(|r| (r, "May hold your saves or settings", false)));
        for (root, about, tick) in places {
            for dir in children(&root) {
                let n = named(&dir, false);
                if n == name { folder(&mut out, dir, about, tick && !still) }
                else if n == maker && maker.chars().count() > 2 { for d in children(&dir) { if named(&d, false) == name { folder(&mut out, d, about, tick && !still) } } }
            }
        }
        let menus = ["ProgramData", "APPDATA"].iter().filter_map(|n| var(n)).map(|r| r.join("Microsoft\\Windows\\Start Menu\\Programs"));
        let desktops = ["PUBLIC", "USERPROFILE"].iter().filter_map(|n| var(n)).map(|r| r.join("Desktop"));
        for root in menus.chain(desktops) {
            for f in children(&root) {
                if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) && named(&f, true) == name {
                    out.push(Left { kind: Kind::Shortcut, size: 0, path: f.to_string_lossy().into(), about: "Shortcut", tick: !still });
                }
            }
        }
        for (root, tick) in [("HKLM:\\SOFTWARE", true), ("HKLM:\\SOFTWARE\\WOW6432Node", true), ("HKCU:\\SOFTWARE", false)] {
            let about = if tick { "Registry entry" } else { "Registry entry with your settings" };
            for k in reg::keys(root) {
                let n = plain(&k);
                if n == name { out.push(Left { kind: Kind::Registry, size: 0, path: format!("{root}\\{k}"), about, tick: tick && !still }) }
                else if n == maker && maker.chars().count() > 2 && n != "microsoft" {
                    for d in reg::keys(&format!("{root}\\{k}")) { if plain(&d) == name { out.push(Left { kind: Kind::Registry, size: 0, path: format!("{root}\\{k}\\{d}"), about, tick: tick && !still }) } }
                }
            }
        }
    }
    // Still listed, but its uninstaller is gone: only the entry in the list is left
    if still && !p.command.to_lowercase().starts_with("msiexec") && !Path::new(&exe_path(&p.command)).exists() {
        out.push(Left { kind: Kind::Registry, size: 0, path: p.key.clone(), about: "Its entry in the list. Its uninstaller is missing", tick: true });
    }
    out
}

/// Removes what was ticked. Returns how many could not be removed.
pub fn clean(p: &Program, items: &[Left]) -> Res<usize> {
    let others: Vec<Program> = programs().into_iter().filter(|o| o.key != p.key).collect();
    let mut left = 0;
    for i in items {
        let ok = match i.kind {
            // Checked again, because things can change between looking and removing
            Kind::Folder => may_remove(Path::new(&i.path), &others) && recycle(&i.path),
            Kind::Shortcut => i.path.to_lowercase().ends_with(".lnk") && recycle(&i.path),
            Kind::Registry => remove_key(p, &i.path),
        };
        if !ok { left += 1 }
    }
    Ok(left)
}

fn recycle(path: &str) -> bool {
    let from: Vec<u16> = path.encode_utf16().chain([0, 0]).collect(); // a list, so it ends twice
    unsafe {
        let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        // Windows asks first if something is too big for the Recycle Bin
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as u16;
        SHFileOperationW(&mut op) == 0 && op.fAnyOperationsAborted == 0
    }
}

pub fn backups() -> PathBuf { data_dir().join("Removed registry entries") }

fn may_remove_key(p: &Program, path: &str) -> bool {
    if path == p.key { return UNINSTALL.iter().any(|u| path.strip_prefix(u).is_some_and(|r| r.len() > 1 && !r[1..].contains('\\'))) }
    let Some((_, rest)) = path.split_once(":\\") else { return false };
    let rest = rest.strip_prefix("SOFTWARE\\WOW6432Node\\").or_else(|| rest.strip_prefix("SOFTWARE\\")).unwrap_or("");
    let parts: Vec<&str> = rest.split('\\').collect();
    let last = plain(parts[parts.len() - 1]);
    parts.len() <= 2 && last == plain(&p.name) && !too_common(&last) && !parts[0].eq_ignore_ascii_case("microsoft") && !parts[0].eq_ignore_ascii_case("classes")
}
fn remove_key(p: &Program, path: &str) -> bool {
    if !may_remove_key(p, path) || std::fs::create_dir_all(backups()).is_err() { return false }
    let name: String = p.name.chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).take(60).collect();
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S%.3f");
    let file = backups().join(format!("{name} {stamp}.reg"));
    let saved = hidden("reg.exe").arg("export").arg(path.replacen(":\\", "\\", 1)).arg(&file).arg("/y").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    // No backup, no removal
    saved && file.metadata().is_ok_and(|m| m.len() > 0) && reg::delete_tree(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn names_match_only_when_they_are_the_same() {
        for (a, b) in [("7-Zip 23.01 (x64)", "7-Zip"), ("Notepad++ (64-bit x64)", "Notepad++"), ("Mozilla Firefox (x64 en-US)", "Mozilla Firefox"), ("Thing version 2.1", "thing")] { assert_eq!(plain(a), plain(b)) }
        for (a, b) in [("Half-Life 2", "Half-Life Alyx"), ("Steam", "Steam Link"), ("Notepad++", "Notepad")] { assert_ne!(plain(a), plain(b)) }
        assert!(too_common("steam") && too_common("abc") && !too_common("notepad++"));
    }
    #[test]
    fn never_offers_important_folders() {
        for v in ["SystemRoot", "ProgramFiles", "ProgramData", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] { assert!(!may_remove(&var(v).unwrap(), &[]), "{v}") }
        let home = var("USERPROFILE").unwrap();
        let mine = home.join("Documents\\Zzq Mine");
        fs::create_dir_all(&mine).unwrap();
        for d in [PathBuf::from("C:\\"), "C:\\Windows\\System32".into(), "C:\\Users".into(), home.join("Documents"), mine.clone(), home.join("AppData"), "C:\\Program Files\\..\\Windows".into()] { assert!(!may_remove(&d, &[]), "{d:?}") }
        fs::remove_dir(mine).unwrap();
    }
    #[test]
    fn finds_and_removes_leftovers() {
        let pf = var("ProgramFiles").unwrap();
        let (app, other) = (pf.join("Zzq Test App"), pf.join("Zzq Test App Two"));
        let saves = var("APPDATA").unwrap().join("Zzq Test App");
        for d in [&app, &other, &saves] { fs::create_dir_all(d.join("sub")).unwrap(); fs::write(d.join("sub\\f.txt"), "hello").unwrap() }
        let key = format!("{}\\ZzqTestApp", UNINSTALL[0]);
        let s = |k: &str, n: &str, v: &str| reg::set(k, n, &Val::S(v.into())).unwrap();
        s(&key, "DisplayName", "Zzq Test App 1.2 (x64)");
        s(&key, "Publisher", "Zzq Maker");
        s(&key, "UninstallString", &format!("\"{}\"", app.join("gone.exe").display()));
        s(&key, "InstallLocation", &app.to_string_lossy());
        s("HKLM:\\SOFTWARE\\Zzq Maker\\Zzq Test App", "a", "1");
        s("HKLM:\\SOFTWARE\\Zzq Maker\\Another", "a", "1");
        let p = programs().into_iter().find(|p| p.name.starts_with("Zzq")).unwrap();

        // Still installed: everything in use starts unticked, apart from the dead entry in the list
        let l = leftovers(&p);
        assert!(l.iter().filter(|x| x.tick).all(|x| x.path == key), "{l:?}");
        assert!(l.iter().any(|x| x.path == key));

        reg::delete_tree(&key).unwrap();
        assert!(!p.installed());
        let l = leftovers(&p);
        let has = |path: &str| l.iter().find(|x| x.path.eq_ignore_ascii_case(path)).map(|x| x.tick);
        assert_eq!(has(&app.to_string_lossy()), Some(true), "{l:?}");
        assert_eq!(has(&saves.to_string_lossy()), Some(false));
        assert_eq!(has("HKLM:\\SOFTWARE\\Zzq Maker\\Zzq Test App"), Some(true));
        assert_eq!(l.len(), 3, "{l:?}");
        assert_eq!(l.iter().find(|x| x.kind == Kind::Folder).unwrap().size, 5);

        // Another program in the same folder protects it
        let mut roommate = p.clone();
        roommate.folder = Some(app.join("sub"));
        assert!(may_remove(&app, &[]) && !may_remove(&app, &[roommate]));

        let _ = fs::remove_dir_all(backups());
        assert_eq!(clean(&p, &l).unwrap(), 0);
        assert!(!app.exists() && !saves.exists() && other.exists());
        assert!(reg::keys("HKLM:\\SOFTWARE\\Zzq Maker") == ["Another"]);
        assert_eq!(fs::read_dir(backups()).unwrap().count(), 1);
        // Keys that are not this program's are refused, even if asked
        for k in ["HKLM:\\SOFTWARE\\Microsoft", "HKLM:\\SOFTWARE\\Zzq Maker", "HKLM:\\SYSTEM\\Zzq Test App", "HKLM:\\SOFTWARE\\Microsoft\\Zzq Test App"] { assert!(!may_remove_key(&p, k), "{k}") }
        fs::remove_dir_all(other).unwrap();
        reg::delete_tree("HKLM:\\SOFTWARE\\Zzq Maker").unwrap();
        let _ = fs::remove_dir_all(backups());
    }
    #[test]
    #[ignore = "needs real Windows"]
    fn live_programs() {
        let l = programs();
        println!("{} programs", l.len());
        for p in l.iter().take(8) { println!("{} | {} | {} MB | {} | needed {} | {}", p.name, p.version, p.size >> 20, p.date, p.needed, p.command) }
        assert!(!l.is_empty());
    }
}
