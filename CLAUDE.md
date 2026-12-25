# PC Tune-Up

Windows 10 and 11 tune-up app in Rust, drawn with egui. It runs as administrator on other people's PCs, so be careful.

## Where things are

- `src/main.rs`: the window, pages and buttons
- `src/win.rs`: everything that reads or changes Windows. Settings are the list in `all_tweaks()`
- `src/monitor.rs`: live RAM, CPU and temperatures on Home. It only reads
- `src/tasks.rs`: the Tasks page, the apps on Home, and `judge()`, which decides what is safe to end
- `src/uninstall.rs`: the uninstaller. `may_remove()` and `may_remove_key()` have the last word on what can be deleted
- `src/news.rs`: news and deals feeds
- `src/update.rs`: updates from GitHub releases
- `setup.nsi`: the installer
- `build.sh`: builds both versions and the installer (Linux or WSL)
- `.github/workflows/build.yml`: builds and tests pull requests, and publishes releases

## Rules

- Follow `CONTRIBUTING.md`. Work on a branch and open a pull request. Don't push to `main`.
- Registry changes go through `Tweak`, so the original value is saved first and Undo works.
- Give each setting the Windows default to fall back on, or `None` to remove the value.
- Two settings must not use the same registry value. A test checks this.
- Slow work goes in `App::work` or `App::spawn`, never in drawing code.
- Commands given to PowerShell must be fixed text, never anything from a file, feed or the user.
- Never weaken `may_remove()` or `may_remove_key()`, and never delete without the Recycle Bin or a backup.
- Never weaken the SHA-256 check in `update.rs`.
- Don't run `cargo test` on someone's own PC: it changes real settings. Let GitHub run it, or use Wine.

## Releasing (Bubba only)

Raise `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` matches, and write `RELEASE_NOTES.txt`. When that reaches `main`, GitHub publishes it and every installed app offers it.
