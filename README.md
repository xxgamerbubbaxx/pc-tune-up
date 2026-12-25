# PC Tune-Up

A Windows 10 and 11 app that lowers background RAM use, sets your PC up for games, and shows PC news and deals. Written in Rust.

![Home page](screenshots/home-dark.png)

## Install

Download [PC-Tune-Up-Setup.exe](https://github.com/xxgamerbubbaxx/pc-tune-up/releases/latest/download/PC-Tune-Up-Setup.exe) and run it. The app isn't signed, so Windows may say "Unknown publisher".

## Works on

- Windows 10 and 11, 64-bit and 32-bit. The installer picks the right version.
- ARM PCs through Windows' built-in emulation (not tested yet)
- PCs with weak or missing graphics drivers. The app draws itself without the graphics card if it has to.

It does not work on Windows 7 or 8, macOS or Linux.

## What it does

- **Home:** live RAM graph, CPU use, CPU and graphics card temperature, and every app with its RAM and CPU use, most RAM first. Background processes are listed separately. Below that: one button for every safe setting, restore point, temp file cleanup and undo
- **Max FPS:** a gaming preset, monitor refresh rate check, graphics driver age, and fast graphics card per game
- **Settings:** a switch for each tweak
- **Startup:** choose which apps open with Windows
- **Apps:** remove extras like News or Copilot
- **News:** PC headlines and deals, opened in your browser

Everything on Home comes from Windows, so it works the same on Intel, AMD and NVIDIA. The exception is CPU temperature: Windows has no standard way to read it. The app uses Intel's thermal driver (most Intel laptops) or the PC's own temperature sensor, and shows "Not reported" when a PC offers neither, like many desktops.

Options with no downside are marked **Safe**. The rest say **Your choice**. Each one shows if it was already done, and when.

It never touches Windows Update, Defender, the Microsoft Store, Secure Boot or TPM.

## Updates

When a new version is out, an **Update** button shows at the top. One click downloads it from this repo, checks the file, installs it and opens the app again.

## Help make it

See [CONTRIBUTING.md](CONTRIBUTING.md). Anyone can suggest a change, and you can use Claude to do it.

## Undo

**Undo settings** on Home restores every setting to its original value. It does not bring back removed apps, deleted temp files or startup changes. Removed apps can be reinstalled from the Microsoft Store.

## Build

On Linux or WSL you need Rust with the two targets below, plus `gcc-mingw-w64-x86-64`, `gcc-mingw-w64-i686`, `nsis` and `python3-pil`.

```sh
rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu
sh build.sh
```

The app and installer are written to `out/`. GitHub also builds every pull request, so you can skip this.

## Testing so far

GitHub tests every change on real Windows. Version 2.2 was also opened on a real Windows 11 laptop, where the pages, news, deals and driver check worked. Restore points, app removal, power plan switching and the two Apply buttons still need checking on a real PC.

Don't run plain `cargo test` on your own PC (`cargo test monitor::` is fine, it only reads). The tests change real Windows settings and clear the app's undo file.
