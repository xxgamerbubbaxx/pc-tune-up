//! Checks GitHub for a newer version, and installs it when asked.
use crate::news::download;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{os::windows::process::CommandExt, path::PathBuf, process::Command, time::Duration};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const INFO: &str = "https://github.com/xxgamerbubbaxx/pc-tune-up/releases/latest/download/update.json";
const SETUP: &str = "https://github.com/xxgamerbubbaxx/pc-tune-up/releases/latest/download/PC-Tune-Up-Setup.exe";
const FILE: &str = "PC-Tune-Up-Update.exe";

/// What update.json says. build.sh writes that file along with the installer.
#[derive(Deserialize, Clone)]
pub struct Update { pub version: String, pub sha256: String, #[serde(default)] pub notes: String }

fn number(v: &str) -> Option<(u32, u32, u32)> {
    let mut p = v.split('.').map(|x| x.parse().ok());
    let n = (p.next()??, p.next()??, p.next()??);
    p.next().is_none().then_some(n)
}

fn newer(json: &[u8], than: &str) -> Result<Option<Update>, String> {
    let u: Update = serde_json::from_slice(json).map_err(|_| "GitHub sent something unexpected")?;
    let (new, old) = (number(&u.version).ok_or("GitHub sent something unexpected")?, number(than).ok_or("bad version")?);
    Ok((new > old).then_some(u))
}

/// None means this is the newest version
pub fn check() -> Result<Option<Update>, String> { newer(&download(INFO, 1 << 16, Duration::from_secs(20))?, VERSION) }

fn matches(file: &[u8], sha256: &str) -> bool {
    Sha256::digest(file).iter().map(|b| format!("{b:02x}")).collect::<String>().eq_ignore_ascii_case(sha256.trim())
}

/// Downloads the installer, checks it is exactly the file update.json describes, and starts it.
/// The installer waits for this app to close, then opens the new one.
pub fn install(u: &Update) -> Result<(), String> {
    let file = download(SETUP, 64 << 20, Duration::from_secs(600))?;
    if !matches(&file, &u.sha256) { return Err("the download did not match. Try again in 5 minutes".into()) }
    // Saved next to the app, where only administrators can change it before it runs
    let dir = folder().ok_or("could not find the app's folder")?;
    let path = dir.join(FILE);
    std::fs::write(&path, file).map_err(|e| e.to_string())?;
    // NSIS wants /D last and without quotes, even with spaces in it
    Command::new(&path).raw_arg(format!("/S /UPDATE /D={}", dir.display())).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn folder() -> Option<PathBuf> { std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf()) }

/// Removes the installer left by the last update
pub fn tidy() {
    if let Some(f) = folder().map(|d| d.join(FILE)) {
        for _ in 0..20 {
            if !f.exists() || std::fs::remove_file(&f).is_ok() { return }
            std::thread::sleep(Duration::from_millis(500)); // it is still closing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_newer_versions_count() {
        let j = |v: &str| format!("{{\"version\":\"{v}\",\"sha256\":\"x\"}}").into_bytes();
        for (v, yes) in [("2.10.0", true), ("2.3.1", true), ("3.0.0", true), ("2.3.0", false), ("2.2.9", false)] {
            assert_eq!(newer(&j(v), "2.3.0").unwrap().is_some(), yes, "{v}");
        }
        for bad in ["", "2.3", "2.3.0.1", "v3.0.0"] { assert!(newer(&j(bad), "2.3.0").is_err()) }
        assert!(newer(b"404: Not Found", "2.3.0").is_err());
    }
    #[test]
    fn changed_files_are_refused() {
        let abc = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert!(matches(b"abc", abc) && !matches(b"abd", abc) && !matches(b"abc", ""));
    }
}
