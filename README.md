# PC Tune-Up

A Windows 11 app that lowers background RAM use, sets your PC up for games, and shows PC news and deals. Written in Rust.

![Home page](screenshots/home-dark.png)

## Install

Download [PC-Tune-Up-Setup.exe](installer/PC-Tune-Up-Setup.exe) and run it. The app isn't signed, so Windows may say "Unknown publisher".

## What it does

- **Home:** live RAM graph, one button for every safe setting, restore point, temp file cleanup and undo
- **Max FPS:** a gaming preset, monitor refresh rate check, graphics driver age, and fast graphics card per game
- **Settings:** a switch for each tweak
- **Startup:** choose which apps open with Windows
- **Apps:** remove extras like News or Copilot
- **News:** PC headlines and deals, opened in your browser

Options with no downside are marked **Safe**. The rest say **Your choice**. Each one shows if it was already done, and when.

It never touches Windows Update, Defender, the Microsoft Store, Secure Boot or TPM.

## Undo

**Undo settings** on Home restores every setting to its original value. It does not bring back removed apps, deleted temp files or startup changes. Removed apps can be reinstalled from the Microsoft Store.

## Build

On Linux or WSL you need Rust with the `x86_64-pc-windows-gnu` target, plus `gcc-mingw-w64-x86-64`, `nsis` and `python3-pil`.

```sh
rustup target add x86_64-pc-windows-gnu
sh build.sh
```

The app and installer are written to `out/`.

## Testing so far

Tested in Wine, not yet on a real Windows 11 PC. Restore points, app removal, power plan switching and live news still need checking there.

Don't run `cargo test` on your own PC. The tests change real Windows settings and clear the app's undo file.
