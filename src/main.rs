#![cfg_attr(not(test), windows_subsystem = "windows")]
//! PC Tune-Up: the window. Everything that changes Windows is in win.rs.
mod win;
mod news;
mod tasks;
mod uninstall;
mod update;

use win::*;
use eframe::egui::{self, *};
use news::{News, Topic};
use uninstall::{Kind, Left, Program};
use tasks::{Group, Pid, Safety, Task, Tasks};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const TITLE: &str = "PC Tune-Up";
/// Colors from Windows 11, light and dark
#[derive(Clone, Copy)]
struct Pal { bg: Color32, bar: Color32, card: Color32, line: Color32, text: Color32, dim: Color32, accent: Color32, ink: Color32, good: Color32, good_bg: Color32, btn: Color32, btn_line: Color32, off: Color32, red: Color32, track: Color32 }
const fn g(n: u8) -> Color32 { Color32::from_gray(n) }
const DARK: Pal = Pal { bg: g(32), bar: g(26), card: g(43), line: g(56), text: g(255), dim: g(200), accent: Color32::from_rgb(76, 194, 255), ink: g(0),
    good: Color32::from_rgb(108, 203, 95), good_bg: Color32::from_rgb(30, 58, 34), btn: g(58), btn_line: g(74), off: g(158), red: Color32::from_rgb(255, 153, 164), track: g(64) };
const LIGHT: Pal = Pal { bg: g(243), bar: g(234), card: g(252), line: g(226), text: g(27), dim: g(92), accent: Color32::from_rgb(0, 95, 184), ink: g(255),
    good: Color32::from_rgb(15, 115, 15), good_bg: Color32::from_rgb(223, 246, 221), btn: g(255), btn_line: g(208), off: g(110), red: Color32::from_rgb(196, 43, 28), track: g(222) };
const fn c(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }
const NEON: Pal = Pal { bg: c(12, 7, 22), bar: c(7, 4, 14), card: c(24, 15, 42), line: c(70, 38, 122), text: c(245, 240, 255), dim: c(188, 172, 222), accent: c(196, 110, 255), ink: c(14, 4, 26),
    good: c(64, 236, 224), good_bg: c(12, 58, 66), btn: c(42, 26, 74), btn_line: c(98, 56, 164), off: c(150, 130, 190), red: c(255, 134, 160), track: c(52, 34, 88) };
const RED: Pal = Pal { bg: c(15, 11, 11), bar: c(8, 6, 6), card: c(27, 20, 20), line: c(66, 32, 32), text: c(250, 243, 242), dim: c(204, 182, 180), accent: c(255, 76, 70), ink: c(24, 3, 3),
    good: c(126, 211, 137), good_bg: c(26, 54, 32), btn: c(50, 32, 32), btn_line: c(94, 48, 48), off: c(158, 128, 126), red: c(255, 184, 92), track: c(64, 42, 42) };
const GOLD: Pal = Pal { bg: c(22, 25, 31), bar: c(16, 18, 23), card: c(32, 36, 44), line: c(48, 54, 65), text: c(238, 240, 244), dim: c(172, 179, 192), accent: c(247, 181, 56), ink: c(28, 22, 8),
    good: c(104, 211, 145), good_bg: c(28, 62, 45), btn: c(54, 60, 72), btn_line: c(76, 84, 100), off: c(140, 148, 163), red: c(255, 138, 128), track: c(58, 65, 78) };
const GREEN: Pal = Pal { bg: c(8, 14, 10), bar: c(4, 8, 5), card: c(15, 25, 18), line: c(30, 62, 40), text: c(236, 250, 240), dim: c(166, 198, 176), accent: c(60, 224, 118), ink: c(2, 22, 9),
    good: c(120, 226, 240), good_bg: c(16, 54, 62), btn: c(26, 46, 33), btn_line: c(44, 88, 58), off: c(120, 156, 131), red: c(255, 146, 130), track: c(32, 56, 40) };
/// Saved by number, so add new ones at the end
const THEMES: [(&str, Option<&Pal>); 5] = [("Match Windows", None), ("Neon purple", Some(&NEON)), ("Red and black", Some(&RED)), ("Gold", Some(&GOLD)), ("Green", Some(&GREEN))];
static THEME: AtomicUsize = AtomicUsize::new(0);
/// The Windows look with the accent color picked in Windows, once that is known
static MATCHED: Mutex<Option<&'static Pal>> = Mutex::new(None);
fn pal() -> &'static Pal {
    THEMES[THEME.load(Relaxed)].1.or_else(|| MATCHED.lock().ok().and_then(|m| *m)).unwrap_or(&DARK)
}
fn match_windows(dark: bool) {
    let base = if dark { &DARK } else { &LIGHT };
    let accent = accent(dark).map_or(base.accent, |[r, g, b]| c(r, g, b));
    let ink = if accent.intensity() > 0.42 { g(0) } else { g(255) };
    if let Ok(mut m) = MATCHED.lock() {
        // Kept for good, which is fine: it only changes when Windows' own colors do
        if m.is_none_or(|p| p.accent != accent || p.bg != base.bg) { *m = Some(Box::leak(Box::new(Pal { accent, ink, ..*base }))) }
    }
}

fn bold(size: f32) -> FontId { FontId::new(size, FontFamily::Name("bold".into())) }

#[derive(Clone, Copy, PartialEq)]
enum Page { Home, Tasks, Fps, Settings, Startup, Apps, News }
const PAGES: [(Page, &str); 7] = [(Page::Home, "Home"), (Page::Tasks, "Tasks"), (Page::Fps, "Max FPS"), (Page::Settings, "Settings"),
    (Page::Startup, "Startup"), (Page::Apps, "Apps"), (Page::News, "News")];

#[derive(Clone, Copy, PartialEq)]
enum Sort { Name, Cpu, Memory, Io, Gpu }

/// What a click asks for. Collected while drawing, then carried out.
#[derive(Clone)]
enum Act {
    AskSafe, AskFps, Apply { fps: bool, point: bool }, Tweak(usize, bool), Startup(usize, bool),
    AskPoint, AskUndo, Undo, AskTemp, Temp, AskRemove(usize), Remove(usize),
    CheckUpdate, AskUpdate, Update, Open(String), AddGame, DropGame(String), LoadNews,
    AskEnd(String, &'static str, Vec<Pid>), End(String, Vec<Pid>), Theme(usize),
    AskUninstall(Program), Uninstall(Program), Look, AskClean, Clean, Finish,
}
/// A program being uninstalled, and what it left behind once that is known
struct Removing { program: Program, left: Option<Vec<Left>>, still: bool }

struct Dialog { text: String, yes: Option<Act>, no: &'static str }

type Done = Box<dyn FnOnce(&mut App) + Send>;

/// Read from Windows when a page opens or something changes, not on every frame
#[derive(Default)]
struct State {
    on: Vec<bool>, done: HashMap<String, String>, can_undo: bool, startup: Vec<Startup>, games: Vec<String>,
    hz: Option<(u32, u32)>, gpu: Option<Gpu>,
}

struct App {
    frames: u32, tweaks: Vec<Tweak>, page: Page, state: State,
    status: String, bad: bool, busy: bool, dialog: Option<Dialog>,
    mem: (u64, u64), top: Vec<(String, u64)>, sampled: Option<Instant>, sampling: bool, trail: VecDeque<(Instant, f32)>,
    tasks: Tasks, before: tasks::Before, icons: HashMap<String, Option<TextureHandle>>, sort: Sort, up: bool, find: String,
    opened: HashSet<(String, bool)>, picked: Option<((String, bool), Option<Pid>)>,
    programs: Option<Vec<Program>>, removing: Option<Removing>, extras: bool, by_size: bool, wanted: String,
    temp: Option<u64>, apps: Option<HashSet<String>>, apps_failed: bool,
    newest: Option<Result<Option<update::Update>, String>>, // None while checking
    news: Option<News>, news_loading: bool, deals: bool, topic: Option<Topic>, search: String,
    tx: Sender<Done>, rx: Receiver<Done>, ctx: Context,
}

impl App {
    fn new(ctx: &Context) -> Self {
        load_fonts(ctx);
        THEME.store(saved_theme().min(THEMES.len() - 1), Relaxed);
        let (tx, rx) = channel();
        let mut a = App {
            frames: 0, tweaks: tweaks(), page: Page::Home, state: State::default(), status: "Ready. Nothing changes until you choose something.".into(), bad: false, busy: false,
            dialog: None, mem: (0, 0), top: vec![], sampled: None, sampling: false, trail: VecDeque::new(), temp: None,
            tasks: Tasks::default(), before: tasks::Before::default(), icons: HashMap::new(), sort: Sort::Memory, up: false, find: String::new(),
            opened: HashSet::new(), picked: None, programs: None, removing: None, extras: false, by_size: false, wanted: String::new(), apps: None, apps_failed: false,
            newest: None, news: None, news_loading: false, deals: false, topic: None, search: String::new(), tx, rx, ctx: ctx.clone(),
        };
        if different_user() {
            a.dialog = Some(Dialog { yes: None, no: "OK", text: "You signed in to Windows with one account and gave permission with another.\n\n\
                Some settings would change for the other account, not yours. For best results, run this from an administrator account.".into() });
        }
        a.refresh();
        a.check_temp();
        a.spawn(|| { update::tidy(); update::check() }, |a, r| a.newest = Some(r));
        a
    }

    fn say(&mut self, s: impl Into<String>) { self.status = s.into(); self.bad = false }
    fn oops(&mut self, s: impl Into<String>) { self.status = s.into(); self.bad = true }

    fn refresh(&mut self) {
        set_theme(&self.ctx);
        let startup = Startup::load();
        let games = dx::games();
        let mut keys: Vec<String> = self.tweaks.iter().map(|t| t.name.to_string()).chain([TEMP_KEY.into(), RESTORE_KEY.into()]).collect();
        keys.extend(startup.iter().map(|s| s.history_key()).chain(APPS.iter().map(|a| a.history_key())).chain(games.iter().map(|g| format!("gpu:{g}"))));
        self.state = State {
            on: self.tweaks.iter().map(|t| t.is_on()).collect(),
            done: keys.into_iter().filter_map(|k| history::when(&k).map(|w| (k, w))).collect(),
            can_undo: backup::any(), startup, games, hz: refresh_rate(), gpu: gpu(),
        };
    }

    /// Runs slow work off the window's thread, then hands the result back to it
    fn spawn<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = work();
            let _ = tx.send(Box::new(move |a: &mut App| done(a, r)));
            ctx.request_repaint();
        });
    }
    /// Same, for changes: one at a time, with buttons off until it finishes
    fn work<T: Send + 'static>(&mut self, doing: &str, work: impl FnOnce() -> Res<T> + Send + 'static, done: impl FnOnce(&mut App, Res<T>) + Send + 'static) {
        self.busy = true;
        self.say(doing);
        self.spawn(work, |a, r| { a.busy = false; done(a, r); if !a.busy { a.refresh() } });
    }
    fn add_icons(&mut self, icons: Vec<(String, Option<Vec<u8>>)>) {
        for (path, px) in icons {
            let img = px.map(|px| self.ctx.load_texture(&path, ColorImage::from_rgba_unmultiplied([tasks::ICON; 2], &px), TextureOptions::LINEAR));
            self.icons.insert(path, img);
        }
    }
    fn load_programs(&self) {
        let known: HashSet<String> = self.icons.keys().cloned().collect();
        self.spawn(move || {
            let list = uninstall::programs();
            let paths: HashSet<String> = list.iter().filter_map(|p| p.icon.clone()).filter(|p| !known.contains(p)).collect();
            (list, paths.into_iter().map(|p| { let i = tasks::icon(&p); (p, i) }).collect::<Vec<_>>())
        }, |a, (list, icons)| { a.programs = Some(list); a.add_icons(icons) });
    }
    fn check_temp(&self) { self.spawn(|| sweep_all(false), |a, n| a.temp = Some(n)) }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.sampled = None; // new numbers straight away
        self.refresh();
        if page == Page::Apps { self.load_programs() }
        if page == Page::Apps && self.apps.is_none() && !self.busy {
            self.work("Looking for installed apps...", installed_apps, |a, r| match r {
                Ok(x) => { a.apps = Some(x); a.apps_failed = false; a.say("Ready.") }
                Err(e) => { a.apps_failed = true; a.oops(format!("Could not read your apps: {e}")) }
            });
        }
        if page == Page::News && self.news.is_none() { self.act(Act::LoadNews) }
    }

    fn preset(&self, fps: bool) -> Vec<usize> { (0..self.tweaks.len()).filter(|&i| if fps { self.tweaks[i].fps } else { self.tweaks[i].safe }).collect() }

    fn ask(&mut self, text: String, yes: Act) { self.dialog = Some(Dialog { text, yes: Some(yes), no: "Cancel" }) }

    fn act(&mut self, act: Act) {
        if self.busy && !matches!(act, Act::Open(_) | Act::LoadNews) { return }
        let before = |a: &App, key: &str, what: &str| a.state.done.get(key).map(|w| format!("You {what} on {w}.\n\n")).unwrap_or_default();
        match act {
            Act::AskSafe | Act::AskFps => {
                let fps = matches!(act, Act::AskFps);
                let set = self.preset(fps);
                let todo: Vec<_> = set.iter().filter(|&&i| !self.state.on[i]).collect();
                if todo.is_empty() {
                    self.dialog = Some(Dialog { text: "You already did all of these. There is nothing left to change.".into(), yes: None, no: "OK" });
                    return;
                }
                let mut t = String::from("These will be changed:\n\n");
                for &&i in &todo { t += &format!("  \u{2022}  {}\n", self.tweaks[i].name) }
                if !fps { t += "  \u{2022}  Delete temp files older than 7 days\n" }
                if todo.len() < set.len() { t += &format!("\n{} already done and will be skipped.\n", set.len() - todo.len()) }
                if fps { t += "\nOn a laptop this uses more battery and runs hotter.\n" }
                self.ask(t + "\nA restore point is made first. Undo settings on Home puts the settings back.", Act::Apply { fps, point: true });
            }
            Act::Apply { fps, point } => {
                if point {
                    self.work("Making a restore point. This can take a minute...", restore_point, move |a, r| match r {
                        Ok(()) => a.act(Act::Apply { fps, point: false }),
                        Err(e) => {
                            a.oops(format!("No restore point: {e}"));
                            a.dialog = Some(Dialog { text: format!("Windows could not make a restore point.\n\n{e}\n\nUndo settings will still work. Continue anyway?"),
                                yes: Some(Act::Apply { fps, point: false }), no: "Stop" });
                        }
                    });
                    return;
                }
                let todo: Vec<usize> = self.preset(fps).into_iter().filter(|&i| !self.state.on[i]).collect();
                self.work("Applying...", move || {
                    let all = tweaks();
                    let failed: Vec<_> = todo.iter().filter(|&&i| all[i].turn_on().is_err()).map(|&i| all[i].name).collect();
                    Ok((todo.len() - failed.len(), failed, if fps { 0 } else { sweep_all(true) }))
                }, move |a, r| {
                    if let Ok((n, failed, freed)) = r {
                        if !failed.is_empty() { a.oops(format!("Could not change: {}", failed.join(", "))) }
                        else if fps { a.say(format!("Done. {n} settings changed. Restart your PC to feel the difference.")) }
                        else { a.say(format!("Done. {n} settings changed, {} freed. Restart your PC to feel the difference.", mb(freed))) }
                    }
                    a.check_temp();
                });
            }
            Act::Tweak(i, on) => {
                let name = self.tweaks[i].name;
                self.work("Changing...", move || { let t = &tweaks()[i]; if on { t.turn_on() } else { t.turn_off() } }, move |a, r| match r {
                    Ok(()) => a.say(format!("{name}: {}. Some changes need a restart.", if on { "on" } else { "off" })),
                    Err(e) => a.oops(format!("That did not work: {e}")),
                });
            }
            Act::Startup(i, on) => {
                let Some(s) = self.state.startup.get(i).cloned() else { return };
                match s.set(on) {
                    Ok(()) => self.say(format!("{} {} at startup.", s.name, if on { "will open" } else { "will not open" })),
                    Err(e) => self.oops(format!("That did not work: {e}")),
                }
                self.refresh();
            }
            Act::AskPoint => self.work("Making a restore point. This can take a minute...", restore_point, |a, r| match r {
                Ok(()) => a.say("Restore point made."),
                Err(e) => a.oops(format!("No restore point: {e}")),
            }),
            Act::AskUndo => self.ask("Put every setting back to how it was before PC Tune-Up?\n\nStartup apps, removed apps and games you added are not changed.".into(), Act::Undo),
            Act::Undo => self.work("Putting settings back...", backup::undo_all, |a, r| match r {
                Ok(0) => a.say("Settings restored. Restart your PC to finish."),
                Ok(n) => a.oops(format!("{n} setting(s) could not be restored. Restart and try Undo again.")),
                Err(e) => a.oops(format!("Undo did not work: {e}")),
            }),
            Act::AskTemp => { let b = before(self, TEMP_KEY, "last did this"); self.ask(b + "Delete temp files older than 7 days? This cannot be undone.", Act::Temp) }
            Act::Temp => self.work("Deleting old temp files...", || Ok(sweep_all(true)), |a, r| { a.say(format!("Freed {}.", mb(r.unwrap_or(0)))); a.check_temp() }),
            Act::AskRemove(i) => {
                let b = before(self, &APPS[i].history_key(), "removed this before,");
                self.ask(format!("{b}Remove {}?\n\nAnything saved only inside the app is deleted. You can get it back from the Microsoft Store.", APPS[i].name), Act::Remove(i));
            }
            Act::Remove(i) => self.work(&format!("Removing {}...", APPS[i].name), move || APPS[i].remove(), move |a, r| match r {
                Ok(()) => { if let Some(x) = &mut a.apps { x.remove(APPS[i].id); } a.say(format!("{} removed.", APPS[i].name)) }
                Err(e) => a.oops(format!("That did not work: {e}")),
            }),
            Act::CheckUpdate => {
                self.newest = None;
                self.work("Checking for updates...", || Ok(update::check()), |a, r| {
                    let Ok(r) = r else { return };
                    match &r {
                        Ok(Some(u)) => a.say(format!("Version {} is ready to install.", u.version)),
                        Ok(None) => a.say("You have the newest version."),
                        Err(e) => a.oops(format!("Could not check for updates: {e}")),
                    }
                    a.newest = Some(r);
                });
            }
            Act::AskUpdate => if let Some(Ok(Some(u))) = &self.newest {
                let notes = if u.notes.is_empty() { String::new() } else { format!("What's new:\n{}\n\n", u.notes) };
                self.ask(format!("Update PC Tune-Up from {} to {}?\n\n{notes}The app closes, updates and opens again by itself. Your settings and undo history stay.", update::VERSION, u.version), Act::Update);
            },
            Act::Update => if let Some(Ok(Some(u))) = self.newest.clone() {
                self.work("Downloading the update...", move || update::install(&u), |a, r| match r {
                    Ok(()) => std::process::exit(0), // the installer takes over from here
                    Err(e) => a.oops(format!("Could not update: {e}.")),
                });
            },
            Act::Theme(n) => {
                THEME.store(n, Relaxed);
                set_theme(&self.ctx);
                match save_theme(n) { Ok(()) => self.say(format!("Theme: {}.", THEMES[n].0)), Err(e) => self.oops(format!("Could not save the theme: {e}")) }
            }
            Act::AskEnd(name, why, ids) => self.ask(format!("End {name}?\n\n{why}\n\nIt closes right away, and anything not saved in it is lost."), Act::End(name, ids)),
            Act::End(name, ids) => self.work(&format!("Ending {name}..."), move || tasks::end(&ids), move |a, r| {
                match r { Ok(()) => a.say(format!("{name} ended.")), Err(e) => a.oops(format!("Could not end {name}: {e}.")) }
                a.picked = None;
                a.sampled = None;
            }),
            Act::AskUninstall(p) => {
                let warn = if p.needed { "Other programs or your hardware may need this one. Only remove it if you are sure.\n\n" } else { "" };
                self.ask(format!("Uninstall {}?\n\n{warn}This opens its own uninstaller. When that is done, PC Tune-Up looks for what it left behind.", p.name), Act::Uninstall(p));
            }
            Act::Uninstall(p) => {
                let q = p.clone();
                self.work(&format!("Opening the uninstaller for {}...", p.name), move || q.start(), move |a, r| {
                    let missing = r.is_err();
                    match r {
                        Ok(()) => a.say(format!("Finish the {} uninstaller.", p.name)),
                        Err(e) => a.oops(format!("Its uninstaller did not open: {e}")),
                    }
                    a.removing = Some(Removing { program: p, left: None, still: true });
                    if missing { a.act(Act::Look) } // broken: only the leftovers are left to deal with
                });
            }
            Act::Look => if let Some(x) = &self.removing {
                let p = x.program.clone();
                self.work("Looking for leftovers...", move || Ok((uninstall::leftovers(&p), p.installed())), |a, r| {
                    let Ok((left, still)) = r else { return };
                    a.say(if left.is_empty() { "No leftovers found.".into() } else { format!("Found {} leftover(s). Check the list before removing anything.", left.len()) });
                    if let Some(x) = &mut a.removing { x.left = Some(left); x.still = still }
                    a.load_programs();
                });
            },
            Act::AskClean => if let Some(Removing { left: Some(left), program, still }) = &self.removing {
                let n = left.iter().filter(|l| l.tick).count();
                let warn = if *still { format!("{} still looks installed, so removing its files can break it.\n\n", program.name) } else { String::new() };
                self.ask(format!("Remove {n} leftover(s) of {}?\n\n{warn}Files go to the Recycle Bin. Registry entries are saved first, so they can be put back.", program.name), Act::Clean);
            },
            Act::Clean => if let Some(Removing { left: Some(left), program, .. }) = &self.removing {
                let (p, items): (_, Vec<Left>) = (program.clone(), left.iter().filter(|l| l.tick).cloned().collect());
                let n = items.len();
                self.work("Removing leftovers...", move || uninstall::clean(&p, &items), move |a, r| {
                    match r {
                        Ok(0) => a.say(format!("{n} leftover(s) removed. Files are in the Recycle Bin.")),
                        Ok(bad) => a.oops(format!("{} removed. {bad} could not be, maybe because something is still using them.", n - bad)),
                        Err(e) => a.oops(format!("That did not work: {e}")),
                    }
                    a.removing = None;
                    a.load_programs();
                });
            },
            Act::Finish => { self.removing = None; self.load_programs(); self.say("Ready.") }
            Act::Open(url) => if let Err(e) = open(&url) { self.oops(format!("Could not open {url}: {e}")) },
            Act::AddGame => self.work("Choose the game's .exe file.", || Ok(rfd::FileDialog::new().set_title("Choose a game").add_filter("Games", &["exe"]).pick_file()), |a, r| {
                let Ok(Some(p)) = r else { a.say("Ready."); return };
                let (path, name) = (p.to_string_lossy().into_owned(), stem(&p.to_string_lossy()));
                if a.state.games.contains(&path) { a.say(format!("{name} already uses the fast graphics card.")); return }
                match dx::set(&path, "GpuPreference", Some("2")).and_then(|_| history::mark(&format!("gpu:{path}"))) {
                    Ok(()) => a.say(format!("{name} will use the fast graphics card next time it starts.")),
                    Err(e) => a.oops(format!("That did not work: {e}")),
                }
            }),
            Act::DropGame(path) => {
                match dx::set(&path, "GpuPreference", None).and_then(|_| history::clear(&format!("gpu:{path}"))) {
                    Ok(()) => self.say("Windows will choose the graphics card for this game."),
                    Err(e) => self.oops(format!("That did not work: {e}")),
                }
                self.refresh();
            }
            Act::LoadNews => if !self.news_loading {
                self.news_loading = true;
                self.spawn(news::load, |a, n| { a.news_loading = false; a.news = Some(n) });
            },
        }
    }

    // ---------- Pages ----------
    fn home(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let free = !self.busy;
        head(ui, "Home", "See what is using your RAM, then start with the safe options.");
        dashboard(ui, self.mem, &self.trail, &self.top);
        if self.preset_row(ui, false, "Apply every safe option", "Lowers background use and clears old temp files", "Apply safe options") { act = Some(Act::AskSafe) }
        let last = |k| self.state.done.get(k).map_or(("Not done before".to_string(), false), |w| (format!("Last done {w}"), true));
        let (s, d) = last(TEMP_KEY);
        let (info, any) = match self.temp {
            None => ("Checking...".into(), false),
            Some(n) if n < 1 << 20 => ("Nothing worth cleaning right now".into(), false),
            Some(n) => (format!("{} that has not been touched in 7 days", mb(n)), true),
        };
        if row(ui, "Old temp files", Some(true), &info, &s, d, |ui| button(ui, "Clean up", false, free && any, 176.0)) { act = Some(Act::AskTemp) }
        let (s, d) = last(RESTORE_KEY);
        if row(ui, "Restore point", Some(true), "Lets Windows roll your whole PC back if something goes wrong", &s, d, |ui| button(ui, "Make one", false, free, 176.0)) { act = Some(Act::AskPoint) }
        let undo = self.state.can_undo;
        if row(ui, "Undo settings", Some(true), "Puts back every setting changed here", if undo { "Your original settings are saved" } else { "Nothing to undo yet" }, false,
            |ui| button(ui, "Undo settings", false, free && undo, 176.0)) { act = Some(Act::AskUndo) }
        let v = update::VERSION;
        let (info, s, d, label, next) = match &self.newest {
            None => (format!("You have version {v}"), "Checking...".into(), false, "Check now", Act::CheckUpdate),
            Some(Ok(None)) => (format!("You have version {v}"), "You have the newest version".into(), true, "Check now", Act::CheckUpdate),
            Some(Ok(Some(u))) => (format!("You have version {v}"), format!("Version {} is ready", u.version), false, "Update", Act::AskUpdate),
            Some(Err(e)) => (format!("You have version {v}"), format!("Could not check for updates ({e})"), false, "Check now", Act::CheckUpdate),
        };
        if row(ui, "App updates", None, &info, &s, d, |ui| button(ui, label, label == "Update", free && self.newest.is_some(), 176.0)) { act = Some(next) }
        act
    }

    fn preset_row(&self, ui: &mut Ui, fps: bool, title: &str, info: &str, label: &str) -> bool {
        let set = self.preset(fps);
        let on = set.iter().filter(|&&i| self.state.on[i]).count();
        let what = if fps { "gaming" } else { "safe" };
        let all = on == set.len();
        let s = if all { format!("All {on} {what} settings are already done") } else { format!("{on} of {} {what} settings already done", set.len()) };
        row(ui, title, Some(!fps), info, &s, all, |ui| button(ui, label, true, !self.busy, 176.0))
    }

    fn tweak_rows(&self, ui: &mut Ui, safe: bool) -> Option<Act> {
        let mut act = None;
        for (i, t) in self.tweaks.iter().enumerate().filter(|(_, t)| t.safe == safe) {
            let (on, when) = (self.state.on[i], self.state.done.get(t.name));
            let s = match (on, when) {
                (true, Some(w)) => format!("You did this on {w}"),
                (true, None) => "Already done before you used this app".into(),
                (false, Some(w)) => format!("You did this on {w}, but something turned it back"),
                (false, None) => "Not done yet".into(),
            };
            if row(ui, t.name, Some(t.safe), t.info, &s, on, |ui| toggle(ui, on, !self.busy, t.name)) { act = Some(Act::Tweak(i, !on)) }
        }
        act
    }

    fn fps(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        head(ui, "Max FPS", "Frees up your PC for games. Start with the preset, then check the two rows under it.");
        if self.preset_row(ui, true, "Max FPS preset", "Applies every gaming setting at once. On a laptop it uses more battery", "Apply Max FPS") { act = Some(Act::AskFps) }
        let (info, s, good) = match self.state.hz {
            None => ("Could not read your monitor".into(), "Check it in Display settings", false),
            Some((now, best)) if best > now + 1 => (format!("Running at {now} Hz, but it can do {best} Hz"), "Raise it in Display settings. This is often the biggest upgrade here", false),
            Some((now, _)) => (format!("Running at {now} Hz"), "Already at the highest your monitor offers", true),
        };
        if row(ui, "Monitor refresh rate", Some(true), &info, s, good, |ui| button(ui, "Display settings", false, true, 176.0)) { act = Some(Act::Open("ms-settings:display-advanced".into())) }
        let (info, s, good) = match &self.state.gpu {
            None => ("Could not tell which graphics card you have".into(), "Get drivers from your PC maker".into(), false),
            Some(g) => match g.date {
                None => (g.name.clone(), "Driver date unknown".into(), false),
                Some(d) => {
                    let fresh = (chrono::Local::now().date_naive() - d).num_days() < 120;
                    (g.name.clone(), format!("Driver from {}{}", d.format("%b %-d, %Y"), if fresh { ", fairly new" } else { ", so there is probably a newer one" }), fresh)
                }
            },
        };
        if row(ui, "Graphics driver", Some(true), &info, &s, good, |ui| button(ui, "Get driver", false, self.state.gpu.is_some(), 176.0)) {
            act = self.state.gpu.as_ref().map(|g| Act::Open(g.site.into()));
        }
        act = self.tweak_rows(ui, false).or(act);
        if row(ui, "Use the fast graphics card for a game", Some(true), "For PCs with two graphics chips, like most gaming laptops", "Choose the game's .exe file", false,
            |ui| button(ui, "Add a game", false, !self.busy, 176.0)) { act = Some(Act::AddGame) }
        for g in &self.state.games {
            let s = self.state.done.get(&format!("gpu:{g}")).map_or("Uses the fast graphics card".into(), |w| format!("Uses the fast graphics card. You set this on {w}"));
            if row(ui, &stem(g), None, g, &s, true, |ui| button(ui, "Undo", false, !self.busy, 100.0)) { act = Some(Act::DropGame(g.clone())) }
        }
        act
    }

    fn startup(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        head(ui, "Startup apps", "These open when Windows starts. Safe ones still work when you open them yourself. Leave anything you don't recognize.");
        if row(ui, "Microsoft Store apps", None, "Windows keeps the startup list for Store apps in its own settings", "Opens Windows Settings", false,
            |ui| button(ui, "Open", false, true, 100.0)) { act = Some(Act::Open("ms-settings:startupapps".into())) }
        for (i, s) in self.state.startup.iter().enumerate() {
            let text = match (s.on, self.state.done.get(&s.history_key())) {
                (true, None) => "Opens at startup".into(),
                (true, Some(w)) => format!("You turned this off on {w}, but something turned it back on"),
                (false, Some(w)) => format!("You turned this off on {w}"),
                (false, None) => "Already turned off before you used this app".into(),
            };
            if row(ui, &s.name, Some(s.safe), &s.info, &text, !s.on, |ui| toggle(ui, s.on, !self.busy, &s.name)) { act = Some(Act::Startup(i, !s.on)) }
        }
        if self.state.startup.is_empty() { note(ui, "No other startup apps found.") }
        act
    }

    fn apps(&mut self, ui: &mut Ui) -> Option<Act> {
        head(ui, "Apps", if self.extras { "Windows extras. Safe ones hold nothing of yours, and all of them are free in the Microsoft Store." }
            else { "Uninstall programs, then clean up the files and registry entries they leave behind." });
        ui.horizontal(|ui| {
            if chip(ui, "Programs", !self.extras) { self.extras = false }
            if chip(ui, "Windows extras", self.extras) { self.extras = true }
            if self.extras { return }
            ui.add_space(12.0);
            ui.label(RichText::new("Sort by").color(pal().dim));
            if chip(ui, "Name", !self.by_size) { self.by_size = false }
            if chip(ui, "Size", self.by_size) { self.by_size = true }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_sized([ui.available_width().min(230.0), 34.0], TextEdit::singleline(&mut self.wanted).hint_text(RichText::new("Search programs").color(pal().dim)).vertical_align(Align::Center).margin(Margin::symmetric(10, 6)))
                    .widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Search programs"));
            });
        });
        ui.add_space(10.0);
        if self.extras { self.extra_apps(ui) } else { self.uninstaller(ui) }
    }

    fn uninstaller(&mut self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let free = !self.busy;
        if let Some(x) = &mut self.removing {
            Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().accent)).corner_radius(7).inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let name = &x.program.name;
                let Some(left) = &mut x.left else {
                    ui.label(RichText::new(format!("Uninstalling {name}")).font(bold(16.0)).color(pal().text));
                    ui.label(RichText::new("Finish its uninstaller window. The leftovers show up here when it is done.").color(pal().dim));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if button(ui, "Look for leftovers", true, free, 160.0) { act = Some(Act::Look) }
                        if button(ui, "Cancel", false, free, 100.0) { act = Some(Act::Finish) }
                    });
                    return;
                };
                ui.label(RichText::new(if left.is_empty() { format!("No leftovers from {name}") } else { format!("Left behind by {name}") }).font(bold(16.0)).color(pal().text));
                if x.still { ui.label(RichText::new(format!("{name} still looks installed. If you stopped its uninstaller, press Done and leave these alone.")).color(pal().red)); }
                ui.add_space(6.0);
                for l in left.iter_mut() {
                    ui.horizontal(|ui| {
                        if toggle(ui, l.tick, free, &l.path) { l.tick = !l.tick }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(Label::new(RichText::new(&l.path).size(13.5).color(pal().text)).truncate());
                            let size = if l.kind == Kind::Folder { format!(", {}", mb(l.size)) } else { String::new() };
                            ui.label(RichText::new(format!("{}{size}", l.about)).size(12.5).color(pal().dim));
                        });
                    });
                    ui.add_space(5.0);
                }
                ui.horizontal(|ui| {
                    let n = left.iter().filter(|l| l.tick).count();
                    if !left.is_empty() && button(ui, "Remove chosen", true, free && n > 0, 150.0) { act = Some(Act::AskClean) }
                    if button(ui, "Done", false, free, 100.0) { act = Some(Act::Finish) }
                });
            });
            ui.add_space(12.0);
        }
        let Some(all) = &self.programs else { note(ui, "Loading..."); return act };
        let words = self.wanted.to_lowercase();
        let mut list: Vec<&Program> = all.iter().filter(|p| p.name.to_lowercase().contains(&words) || p.publisher.to_lowercase().contains(&words)).collect();
        if self.by_size { list.sort_by(|a, b| b.size.cmp(&a.size)) }
        note(ui, &format!("{} programs", list.len()));
        for p in list { if program_row(ui, p, &self.icons, free && self.removing.is_none()) { act = Some(Act::AskUninstall(p.clone())) } }
        act
    }

    fn extra_apps(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let Some(have) = &self.apps else {
            note(ui, if self.apps_failed { "Could not read your apps. Open this page again to retry." } else { "Looking for installed apps..." });
            return None;
        };
        let mut shown = false;
        for (i, a) in APPS.iter().enumerate() {
            let (here, when) = (have.contains(a.id), self.state.done.get(&a.history_key()));
            let s = match (here, when) {
                (true, None) => "Installed".into(),
                (true, Some(w)) => format!("You removed this on {w}, but it is back"),
                (false, Some(w)) => format!("You removed this on {w}"),
                (false, None) => continue, // never here, nothing to say
            };
            shown = true;
            if row(ui, a.name, Some(a.safe), a.info, &s, !here, |ui| button(ui, if here { "Remove" } else { "Removed" }, false, here && !self.busy, 100.0)) { act = Some(Act::AskRemove(i)) }
        }
        if !shown { note(ui, "None of the extra Windows apps are installed. Nothing to remove.") }
        act
    }

    /// Laid out like Windows' own Task Manager, plus a column that says what is safe to end
    fn tasks(&mut self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let picked = self.picked.clone().and_then(|(key, one)| {
            let t = self.tasks.list.iter().find(|t| t.key() == key)?;
            Some((t.name.clone(), t.safety, t.why, match one { Some(id) => vec![t.parts.iter().find(|p| p.0 == id)?.0], None => t.ids() }))
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Tasks").font(bold(26.0)).color(pal().text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let can = picked.as_ref().is_some_and(|p| p.1 != Safety::Protected);
                if button(ui, "End task", can, can && !self.busy, 100.0) { act = picked.clone().map(|(n, _, why, ids)| Act::AskEnd(n, why, ids)) }
                ui.add_sized([ui.available_width().min(260.0), 34.0], TextEdit::singleline(&mut self.find).hint_text(RichText::new("Search by name or PID").color(pal().dim)).vertical_align(Align::Center).margin(Margin::symmetric(10, 6)))
                    .widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Search tasks"));
            });
        });
        let hint = picked.as_ref().map_or("Click a task to see if it is safe to end.".into(), |p| format!("{}: {}", p.0, p.2));
        ui.add(Label::new(RichText::new(hint).size(13.0).color(pal().dim)).truncate());
        ui.add_space(6.0);
        if self.tasks.list.is_empty() { note(ui, "Loading..."); return act }

        // Columns, from the right
        let width = ui.available_width() - 12.0;
        let mut cols = vec![(Sort::Cpu, 72.0), (Sort::Memory, 88.0), (Sort::Io, 92.0)];
        if self.tasks.gpu { cols.push((Sort::Gpu, 64.0)) }
        let numbers: f32 = cols.iter().map(|c| c.1).sum();
        let safe_w = 116.0;
        let name_w = width - numbers - safe_w;
        let total = self.tasks.total;
        let ram = if self.mem.1 > 0 { self.mem.0 as f32 / self.mem.1 as f32 * 100.0 } else { 0.0 };

        let (head, _) = ui.allocate_exact_size(vec2(width, 46.0), Sense::hover());
        let heading = |ui: &mut Ui, rect: Rect, s: Sort, big: String, small: &str, right: bool, on: bool, up: bool| {
            let r = ui.interact(rect, ui.id().with(small), Sense::click());
            r.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, format!("Sort by {small}")));
            if r.hovered() { ui.painter().rect_filled(rect, 0.0, pal().card); }
            let (x, a) = if right { (rect.right() - 8.0, Align2::RIGHT_CENTER) } else { (rect.left() + 8.0, Align2::LEFT_CENTER) };
            ui.painter().text(pos2(x, rect.top() + 14.0), a, big, FontId::proportional(16.0), pal().text);
            ui.painter().text(pos2(x, rect.bottom() - 11.0), a, small, FontId::proportional(12.5), if on { pal().accent } else { pal().dim });
            if on {
                let (c, d) = (pos2(rect.center().x, rect.top() + 4.0), if up { -2.0 } else { 2.0 });
                ui.painter().add(Shape::line(vec![c + vec2(-4.0, -d), c + vec2(0.0, d), c + vec2(4.0, -d)], Stroke::new(1.2_f32, pal().accent)));
            }
            focus_ring(ui, &r, 2.0);
            let _ = s;
            r.on_hover_cursor(CursorIcon::PointingHand).clicked()
        };
        let mut pick = None;
        if heading(ui, Rect::from_min_size(head.min, vec2(name_w, 46.0)), Sort::Name, String::new(), "Name", false, self.sort == Sort::Name, self.up) { pick = Some(Sort::Name) }
        ui.painter().text(pos2(head.left() + name_w + 8.0, head.bottom() - 11.0), Align2::LEFT_CENTER, "Safe to end?", FontId::proportional(12.5), pal().dim);
        let mut x = head.left() + name_w + safe_w;
        for &(s, w) in &cols {
            let (big, small) = match s {
                Sort::Cpu => (format!("{:.0}%", total.cpu), "CPU"),
                Sort::Memory => (format!("{ram:.0}%"), "Memory"),
                Sort::Io => (rate(total.io), "Read/write"),
                _ => (format!("{:.0}%", total.gpu), "GPU"),
            };
            if heading(ui, Rect::from_min_size(pos2(x, head.top()), vec2(w, 46.0)), s, big, small, true, self.sort == s, self.up) { pick = Some(s) }
            x += w;
        }
        if let Some(s) = pick { if self.sort == s { self.up = !self.up } else { self.sort = s; self.up = s == Sort::Name } }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0_f32, pal().line));

        let words = self.find.to_lowercase();
        let mut list: Vec<&Task> = self.tasks.list.iter().filter(|t| t.name.to_lowercase().contains(&words) || t.exe.to_lowercase().contains(&words) || t.parts.iter().any(|p| p.0.0.to_string() == words)).collect();
        let (sort, up) = (self.sort, self.up);
        list.sort_by(|a, b| {
            let name = || a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.exe.cmp(&b.exe));
            let o = match sort {
                Sort::Name => name(), Sort::Cpu => a.total.cpu.total_cmp(&b.total.cpu), Sort::Memory => a.total.memory.cmp(&b.total.memory),
                Sort::Io => a.total.io.total_cmp(&b.total.io), Sort::Gpu => a.total.gpu.total_cmp(&b.total.gpu),
            };
            a.group.cmp(&b.group).then(if up { o } else { o.reverse() }).then_with(name)
        });
        let (mut flip, mut choose) = (None, None);
        ScrollArea::vertical().id_salt("tasks").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let line = |ui: &mut Ui, t: &Task, part: Option<&(Pid, tasks::Use)>, icons: &HashMap<String, Option<TextureHandle>>, opened: bool, on: bool| -> (bool, bool) {
                let (rect, r) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
                if !ui.is_rect_visible(rect) { return (false, false) }
                let title = match part { Some(p) => format!("{}  (PID {})", t.exe, p.0.0), None if t.parts.len() > 1 => format!("{} ({})", t.name, t.parts.len()), None => t.name.clone() };
                r.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, on, &title));
                let p = ui.painter();
                if on { p.rect_filled(rect, 3.0, pal().accent.gamma_multiply(0.22)); } else if r.hovered() { p.rect_filled(rect, 3.0, pal().card); }
                let (y, left) = (rect.center().y, rect.left());
                if part.is_none() && t.parts.len() > 1 {
                    let c = pos2(left + 13.0, y);
                    let pts = if opened { [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)] } else { [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)] };
                    p.add(Shape::line(pts.iter().map(|v| c + *v).collect(), Stroke::new(1.3_f32, pal().text)));
                }
                let indent = if part.is_some() { 60.0 } else { 52.0 };
                if part.is_none() {
                    let spot = Rect::from_center_size(pos2(left + 36.0, y), vec2(17.0, 17.0));
                    match t.path.as_ref().and_then(|p| icons.get(p)).and_then(|i| i.as_ref()) {
                        Some(tex) => { p.image(tex.id(), spot, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
                        None => { p.rect(spot.shrink(1.5), 2.0, pal().track, Stroke::new(1.0_f32, pal().off), StrokeKind::Inside); }
                    }
                }
                let names = p.with_clip_rect(Rect::from_min_max(rect.min, pos2(left + name_w - 6.0, rect.bottom())).intersect(p.clip_rect()));
                names.text(pos2(left + indent, y), Align2::LEFT_CENTER, &title, FontId::proportional(13.5), if part.is_some() { pal().dim } else { pal().text });
                if part.is_none() {
                    let (word, fg, bg) = match t.safety {
                        Safety::Safe => ("Safe", pal().good, pal().good_bg),
                        Safety::SaveFirst => ("Save first", pal().accent, pal().track),
                        Safety::Unsure => ("Not sure", pal().dim, pal().track),
                        Safety::Keep => ("Better not", pal().red, pal().track),
                        Safety::Protected => ("Protected", pal().off, Color32::TRANSPARENT),
                    };
                    let g = p.layout_no_wrap(word.into(), bold(11.5), fg);
                    let pill = Rect::from_min_size(pos2(left + name_w + 6.0, y - 9.5), vec2(g.size().x + 16.0, 19.0));
                    p.rect_filled(pill, 9.0, bg);
                    p.galley(pill.center() - g.size() / 2.0, g, fg);
                }
                let u = part.map_or(t.total, |p| p.1);
                let mut x = left + name_w + safe_w;
                for &(s, w) in &cols {
                    // The more it uses, the stronger the color
                    let (text, heat) = match s {
                        Sort::Cpu => (format!("{:.1}%", u.cpu), u.cpu / 25.0),
                        Sort::Memory => (format!("{:.1} MB", u.memory as f64 / 1048576.0), u.memory as f32 / 1.5e9),
                        Sort::Io => (rate(u.io), u.io / 2e7),
                        _ => (format!("{:.1}%", u.gpu), u.gpu / 50.0),
                    };
                    let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(w - 1.0, 28.0));
                    p.rect_filled(cell, 0.0, pal().accent.gamma_multiply(0.09 + 0.38 * heat.clamp(0.0, 1.0).sqrt()));
                    p.text(pos2(cell.right() - 7.0, y), Align2::RIGHT_CENTER, text, FontId::proportional(13.0), pal().text);
                    x += w;
                }
                focus_ring(ui, &r, 3.0);
                let arrow = r.interact_pointer_pos().is_some_and(|q| q.x < left + 26.0);
                (r.clicked(), r.double_clicked() || r.clicked() && arrow)
            };
            for (group, title) in [(Group::Apps, "Apps"), (Group::Background, "Background processes"), (Group::Windows, "Windows processes")] {
                let these: Vec<_> = list.iter().filter(|t| t.group == group).collect();
                if these.is_empty() { continue }
                let (rect, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
                ui.painter().text(pos2(rect.left() + 8.0, rect.center().y + 2.0), Align2::LEFT_CENTER, format!("{title} ({})", these.len()), FontId::proportional(16.0), pal().text);
                for t in these {
                    let key = t.key();
                    let open = t.parts.len() > 1 && self.opened.contains(&key);
                    let on = self.picked.as_ref().is_some_and(|p| p.0 == key && p.1.is_none());
                    let (hit, toggle) = line(ui, t, None, &self.icons, open, on);
                    if hit { choose = Some((key.clone(), None)) }
                    if toggle && t.parts.len() > 1 { flip = Some(key.clone()) }
                    if open { for part in &t.parts {
                        let on = self.picked.as_ref().is_some_and(|p| p.0 == key && p.1 == Some(part.0));
                        if line(ui, t, Some(part), &self.icons, false, on).0 { choose = Some((key.clone(), Some(part.0))) }
                    } }
                }
            }
            if list.is_empty() { ui.add_space(12.0); note(ui, "Nothing matches your search.") }
        });
        if choose.is_some() { self.picked = choose }
        if let Some(k) = flip { if !self.opened.remove(&k) { self.opened.insert(k); } }
        act
    }

    fn news(&mut self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        head(ui, "News and deals", if self.deals { "PC deals from the last 14 days. Prices change fast, so check the store before you buy." }
            else { "The latest on Windows, PC hardware and PC games. Stories open in your browser." });
        ui.horizontal(|ui| {
            if chip(ui, "News", !self.deals) { self.deals = false }
            if chip(ui, "Deals", self.deals) { self.deals = true }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, if self.news_loading { "Loading..." } else { "Refresh" }, false, !self.news_loading, 100.0) { act = Some(Act::LoadNews) }
                let hint = if self.deals { "Search, like SSD or laptop" } else { "Search news" };
                ui.add_sized([230.0, 34.0], TextEdit::singleline(&mut self.search).hint_text(RichText::new(hint).color(pal().dim)).vertical_align(Align::Center).margin(Margin::symmetric(10, 6)))
                    .widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, hint));
            });
        });
        if !self.deals {
            ui.add_space(4.0);
            ui.horizontal(|ui| for (t, name) in [(None, "All"), (Some(Topic::Windows), "Windows"), (Some(Topic::Hardware), "Hardware"), (Some(Topic::Games), "Games")] {
                if chip(ui, name, self.topic == t) { self.topic = t }
            });
        }
        ui.add_space(10.0);
        let Some(news) = &self.news else { note(ui, "Loading..."); return act };
        if news.failed.len() == news::FEEDS.len() {
            note(ui, "Could not load anything. Check your internet connection, then press Refresh.");
            return act;
        }
        for f in news::FEEDS.iter().filter(|f| (f.topic == Topic::Deals) == self.deals) {
            if let Some((name, why)) = news.failed.iter().find(|x| x.0 == f.source) { note(ui, &format!("Could not load {name} ({why})")) }
        }
        let words = self.search.to_lowercase();
        let mut shown = 0;
        for s in news.stories.iter().filter(|s| (s.topic == Topic::Deals) == self.deals && (self.deals || self.topic.is_none_or(|t| t == s.topic))) {
            if !words.split_whitespace().all(|w| s.title.to_lowercase().contains(w)) { continue }
            shown += 1;
            if story(ui, s) { act = Some(Act::Open(s.link.clone())) }
        }
        if shown == 0 { note(ui, if words.is_empty() { "Nothing new here right now." } else { "Nothing matches your search." }) }
        act
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] { pal().bg.to_normalized_gamma_f32() }
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.frames += 1;
        if self.frames == 5 { graphics::works() }
        self.draw(ctx)
    }
}

/// The same window, drawn without a graphics card
impl egui_software_backend::App for App {
    fn update(&mut self, ctx: &Context, _: &mut egui_software_backend::SoftwareBackend) { self.draw(ctx) }
    fn on_exit(&mut self, _: &Context) {
        // Finish any change that is half done before closing
        while self.busy {
            match self.rx.recv_timeout(Duration::from_secs(180)) { Ok(done) => done(self), Err(_) => break }
        }
    }
}

impl App {
    fn draw(&mut self, ctx: &Context) {
        while let Ok(done) = self.rx.try_recv() { done(self) }
        if ctx.input(|i| i.viewport().close_requested()) && self.busy {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.say("Still working. You can close this when it finishes.");
        }
        // Live RAM numbers. The app list is only read while it is on screen.
        if !ctx.input(|i| i.viewport().minimized.unwrap_or(false)) {
            let every = Duration::from_secs(2);
            if !self.sampling && self.sampled.is_none_or(|t| t.elapsed() >= every) {
                self.sampling = true;
                let home = self.page == Page::Home;
                let before = (self.page == Page::Tasks).then(|| std::mem::take(&mut self.before));
                let known: HashSet<String> = self.icons.keys().cloned().collect();
                let leaving = self.removing.as_ref().filter(|x| x.left.is_none()).map(|x| x.program.clone());
                self.spawn(move || (leaving.is_some_and(|p| !p.installed()), memory(), home.then(|| top_memory(5)), before.map(|mut b| {
                    let t = tasks::read(&mut b);
                    let paths: HashSet<String> = t.list.iter().filter_map(|t| t.path.clone()).filter(|p| !known.contains(p)).collect();
                    let icons: Vec<_> = paths.into_iter().map(|p| { let i = tasks::icon(&p); (p, i) }).collect();
                    (t, b, icons)
                })), |a, (gone, m, t, k)| {
                    if gone && !a.busy && a.removing.as_ref().is_some_and(|x| x.left.is_none()) { a.act(Act::Look) }
                    if let Some((t, b, icons)) = k {
                        a.tasks = t;
                        a.before = b;
                        a.add_icons(icons);
                    }
                    let now = Instant::now();
                    a.mem = m;
                    if let Some(t) = t { a.top = t }
                    if m.1 > 0 { a.trail.push_back((now, m.0 as f32 / m.1 as f32)) }
                    while a.trail.front().is_some_and(|p| now - p.0 > GRAPH) { a.trail.pop_front(); }
                    a.sampled = Some(now);
                    a.sampling = false;
                });
            }
            ctx.request_repaint_after(every);
        }

        TopBottomPanel::bottom("status").frame(Frame::new().fill(pal().bar).inner_margin(Margin::symmetric(26, 9))).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.busy { ui.add(Spinner::new().size(15.0).color(pal().accent)); }
                ui.add(Label::new(RichText::new(&self.status).color(if self.bad { pal().red } else { pal().dim })).truncate());
            });
        });
        let mut act = None;
        TopBottomPanel::top("nav").frame(Frame::new().fill(pal().bar).inner_margin(Margin::symmetric(20, 0))).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (p, name) in PAGES { if nav(ui, p, name, self.page == p) { self.go(p) } }
                if matches!(self.newest, Some(Ok(Some(_)))) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| if button(ui, "Update", true, !self.busy, 90.0) { act = Some(Act::AskUpdate) });
                }
            });
        });
        CentralPanel::default().frame(Frame::new().fill(pal().bg)).show(ctx, |ui| {
            // Tasks scrolls its own list, so the column names stay in view
            ScrollArea::new([false, self.page != Page::Tasks]).id_salt((self.page as usize, self.deals)).auto_shrink(false).show(ui, |ui| {
                // On a big window the page stays readable in the middle, like Windows Settings
                let tall = ui.available_height() - 32.0;
                let side = ((ui.available_width() - 1100.0) / 2.0).max(26.0);
                ui.add_space(20.0);
                ui.horizontal_top(|ui| {
                    let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.x);
                    ui.add_space(side);
                    ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.set_width(ui.available_width() - side);
                    if self.page == Page::Tasks { ui.set_max_height(tall) }
                    let clicked = match self.page {
                        Page::Home => self.home(ui),
                        Page::Tasks => self.tasks(ui),
                        Page::Fps => self.fps(ui),
                        Page::Settings => { head(ui, "Settings", "Switch on what you want. Switching one off puts it back."); let theme = theme_row(ui); self.tweak_rows(ui, true).or(theme) }
                        Page::Startup => self.startup(ui),
                        Page::Apps => self.apps(ui),
                        Page::News => self.news(ui),
                    };
                    if clicked.is_some() { act = clicked }
                    });
                });
                ui.add_space(12.0);
            });
        });
        if let Some(d) = self.dialog.take() {
            let mut keep = true;
            let r = Modal::new(Id::new(&d.text)).frame(Frame::new().fill(pal().card).corner_radius(8).inner_margin(22).stroke(Stroke::new(1.0_f32, pal().btn_line))).show(ctx, |ui| {
                ui.set_width(430.0);
                ui.label(RichText::new(&d.text).color(pal().text).size(14.5));
                ui.add_space(16.0);
                ui.allocate_ui_with_layout(vec2(430.0, 36.0), Layout::right_to_left(Align::Center), |ui| {
                    if let Some(yes) = &d.yes { if button(ui, "Continue", true, true, 110.0) { act = Some(yes.clone()); keep = false } }
                    if button(ui, d.no, d.yes.is_none(), true, 100.0) { keep = false }
                });
            });
            if r.should_close() { keep = false }
            if keep { self.dialog = Some(d) }
        }
        if let Some(a) = act { self.act(a) }
    }
}

// ---------- Drawing ----------
fn mb(bytes: u64) -> String {
    if bytes >= 1 << 30 { format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64) } else if bytes >= 1 << 20 { format!("{} MB", bytes >> 20) } else { format!("{} KB", bytes.div_ceil(1024)) }
}
fn stem(path: &str) -> String { std::path::Path::new(path).file_stem().map_or(path.into(), |s| s.to_string_lossy().into_owned()) }

fn head(ui: &mut Ui, title: &str, intro: &str) {
    ui.label(RichText::new(title).font(bold(26.0)).color(pal().text));
    ui.label(RichText::new(intro).color(pal().dim));
    ui.add_space(14.0);
}
fn note(ui: &mut Ui, text: &str) { ui.label(RichText::new(text).color(pal().dim)); ui.add_space(8.0); }

fn focus_ring(ui: &Ui, r: &Response, radius: f32) {
    if r.has_focus() { ui.painter().rect_stroke(r.rect.expand(2.0), radius, Stroke::new(1.5_f32, pal().text), StrokeKind::Outside); }
}

fn button(ui: &mut Ui, text: &str, primary: bool, enabled: bool, width: f32) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 34.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, text));
    let mut fill = if !enabled { pal().card } else if primary { pal().accent } else { pal().btn };
    if enabled && r.hovered() { fill = fill.lerp_to_gamma(if primary { pal().bg } else { pal().dim }, 0.12) }
    ui.painter().rect(rect, 5.0, fill, Stroke::new(1.0_f32, if primary && enabled { fill } else { pal().btn_line }), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), if !enabled { pal().off } else if primary { pal().ink } else { pal().text });
    focus_ring(ui, &r, 6.0);
    if enabled { r.on_hover_cursor(CursorIcon::PointingHand).clicked() } else { false }
}

/// Windows 11 switch: an outline with a dot when off, filled when on
fn toggle(ui: &mut Ui, on: bool, enabled: bool, name: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(44.0, 22.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, on, name));
    let t = ui.ctx().animate_bool(r.id, on);
    ui.painter().rect(rect, 11.0, pal().card.lerp_to_gamma(pal().accent, t), Stroke::new(1.2_f32, pal().off.lerp_to_gamma(pal().accent, t)), StrokeKind::Inside);
    let size = if r.hovered() { 7.0 } else { 6.0 };
    ui.painter().circle_filled(pos2(egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t), rect.center().y), size, pal().off.lerp_to_gamma(pal().ink, t));
    focus_ring(ui, &r, 13.0);
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn chip(ui: &mut Ui, text: &str, on: bool) -> bool {
    let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(14.0), if on { pal().ink } else { pal().text });
    let (rect, r) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 32.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, text));
    let fill = if on { pal().accent } else if r.hovered() { pal().btn.lerp_to_gamma(pal().dim, 0.12) } else { pal().btn };
    ui.painter().rect(rect, 5.0, fill, Stroke::new(1.0_f32, if on { pal().accent } else { pal().btn_line }), StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, pal().text);
    focus_ring(ui, &r, 6.0);
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn nav(ui: &mut Ui, page: Page, text: &str, on: bool) -> bool {
    let g = ui.painter().layout_no_wrap(text.into(), if on { bold(14.5) } else { FontId::proportional(14.5) }, if on { pal().text } else { pal().dim });
    // Sized for the bold text, so the menu does not shift when the page changes
    let wide = ui.painter().layout_no_wrap(text.into(), bold(14.5), pal().text).size().x;
    let roomy = ui.ctx().content_rect().width() > 900.0; // without icons, seven pages also fit a small window
    let (rect, r) = ui.allocate_exact_size(vec2(wide + if roomy { 52.0 } else { 20.0 }, 52.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, text));
    if r.hovered() { ui.painter().rect_filled(rect.shrink2(vec2(2.0, 7.0)), 5.0, pal().card); }
    if roomy { icon(ui.painter(), page, rect.left_center() + vec2(22.0, 0.0), if on { pal().accent } else { pal().dim }) }
    ui.painter().galley(pos2(rect.left() + if roomy { 38.0 } else { 10.0 }, rect.center().y - g.size().y / 2.0), g, pal().text);
    let t = ui.ctx().animate_bool(r.id, on);
    if t > 0.0 { ui.painter().rect_filled(Rect::from_center_size(rect.center_bottom() - vec2(0.0, 4.5), vec2(24.0 * t, 3.0)), 1.5, pal().accent); }
    focus_ring(ui, &r, 6.0);
    r.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// Menu icons, drawn as lines on a 16-point grid around `c`
fn icon(p: &Painter, page: Page, c: Pos2, color: Color32) {
    let s = Stroke::new(1.5_f32, color);
    let line = |pts: &[(f32, f32)]| { p.add(Shape::line(pts.iter().map(|&(x, y)| c + vec2(x, y)).collect(), s)); };
    let arc = |r: f32, from: f32, to: f32| { p.add(Shape::line((0..=24).map(|i| { let a = (from + (to - from) * i as f32 / 24.0).to_radians(); c + r * vec2(a.cos(), a.sin()) }).collect(), s)); };
    match page {
        Page::Home => { line(&[(-8.0, -0.5), (0.0, -7.5), (8.0, -0.5)]); line(&[(-5.5, -2.0), (-5.5, 7.0), (-1.8, 7.0), (-1.8, 2.0), (1.8, 2.0), (1.8, 7.0), (5.5, 7.0), (5.5, -2.0)]) }
        Page::Tasks => line(&[(-8.0, 0.5), (-4.5, 0.5), (-1.8, -6.5), (2.0, 6.5), (4.5, 0.5), (8.0, 0.5)]),
        Page::Fps => { arc(7.5, 150.0, 390.0); line(&[(0.0, 1.0), (4.0, -3.5)]); p.circle_filled(c + vec2(0.0, 1.0), 1.8, color); }
        Page::Settings => for (y, x) in [(-5.0, 3.0), (0.0, -3.0), (5.0, 2.0)] {
            line(&[(-7.5, y), (x - 2.2, y)]);
            line(&[(x + 2.2, y), (7.5, y)]);
            p.circle_stroke(c + vec2(x, y), 2.0, s);
        },
        Page::Startup => { arc(7.0, -55.0, 235.0); line(&[(0.0, -8.0), (0.0, -1.0)]) }
        Page::Apps => for (x, y) in [(-4.2, -4.2), (4.2, -4.2), (-4.2, 4.2), (4.2, 4.2)] { p.rect_stroke(Rect::from_center_size(c + vec2(x, y), vec2(6.0, 6.0)), 1.5, s, StrokeKind::Middle); },
        Page::News => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 13.0)), 2.0, s, StrokeKind::Middle);
            p.rect_stroke(Rect::from_center_size(c + vec2(-3.4, 0.5), vec2(4.5, 5.0)), 0.0, s, StrokeKind::Middle);
            line(&[(1.5, -2.0), (5.5, -2.0)]);
            line(&[(1.5, 2.5), (5.5, 2.5)]);
        }
    }
}

fn tag(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    let g = ui.painter().layout_no_wrap(text.into(), bold(11.5), fg);
    let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 16.0, 19.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, bg);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, fg);
}

fn card<R>(ui: &mut Ui, right: f32, left: impl FnOnce(&mut Ui), control: impl FnOnce(&mut Ui) -> R) -> R {
    let r = Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(7).inner_margin(Margin::symmetric(18, 7)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let w = ui.available_width() - right - 16.0;
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| { ui.set_width(w); ui.spacing_mut().item_spacing.y = 2.0; left(ui) });
            ui.with_layout(Layout::right_to_left(Align::Center), control).inner
        }).inner
    }).inner;
    ui.add_space(8.0);
    r
}

fn program_row(ui: &mut Ui, x: &Program, icons: &HashMap<String, Option<TextureHandle>>, free: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.add_space(2.0);
    if !ui.is_rect_visible(rect) { return false }
    let p = ui.painter();
    p.rect(rect, 7.0, pal().card, Stroke::new(1.0_f32, pal().line), StrokeKind::Inside);
    let y = rect.center().y;
    let spot = Rect::from_center_size(pos2(rect.left() + 32.0, y), vec2(28.0, 28.0));
    match x.icon.as_ref().and_then(|i| icons.get(i)).and_then(|i| i.as_ref()) {
        Some(tex) => { p.image(tex.id(), spot, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        None => { p.rect(spot.shrink(3.0), 3.0, pal().track, Stroke::new(1.0_f32, pal().off), StrokeKind::Inside); }
    }
    let edge = rect.right() - 128.0;
    if x.size > 0 { p.text(pos2(edge, y), Align2::RIGHT_CENTER, mb(x.size), FontId::proportional(13.5), pal().text); }
    let names = p.with_clip_rect(Rect::from_min_max(rect.min, pos2(edge - 80.0, rect.bottom())).intersect(p.clip_rect()));
    let title = names.text(pos2(rect.left() + 60.0, y - 9.0), Align2::LEFT_CENTER, &x.name, bold(14.5), pal().text);
    if x.needed { names.text(pos2(title.right() + 10.0, y - 9.0), Align2::LEFT_CENTER, "Better not", bold(11.5), pal().red); }
    let about: Vec<&str> = [&x.publisher, &x.version, &x.date].into_iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect();
    names.text(pos2(rect.left() + 60.0, y + 10.0), Align2::LEFT_CENTER, about.join("  \u{2022}  "), FontId::proportional(12.5), pal().dim);
    let spot = Rect::from_center_size(pos2(rect.right() - 62.0, y), vec2(96.0, 34.0));
    button(&mut ui.new_child(UiBuilder::new().max_rect(spot).id_salt(&x.key)), "Uninstall", false, free, 96.0)
}

/// Bytes a second, such as "1.4 MB/s"
fn rate(b: f32) -> String { format!("{:.1} MB/s", b / 1048576.0) }

fn theme_row(ui: &mut Ui) -> Option<Act> {
    let mut act = None;
    Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(7).inner_margin(Margin::symmetric(18, 11)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Theme").font(bold(15.0)).color(pal().text));
        ui.label(RichText::new("Match Windows uses your light or dark mode and your accent color").size(13.0).color(pal().dim));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| for (i, (name, _)) in THEMES.iter().enumerate() {
            if chip(ui, name, THEME.load(Relaxed) == i) { act = Some(Act::Theme(i)) }
        });
    });
    ui.add_space(8.0);
    act
}

/// One option: name, Safe or Your choice, what it does, whether it was done before, and a control
fn row(ui: &mut Ui, title: &str, safe: Option<bool>, info: &str, status: &str, done: bool, control: impl FnOnce(&mut Ui) -> bool) -> bool {
    card(ui, 176.0, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).font(bold(15.0)).color(pal().text));
            match safe {
                Some(true) => tag(ui, "Safe", pal().good, pal().good_bg),
                Some(false) => tag(ui, "Your choice", pal().dim, pal().track),
                None => {}
            }
        });
        ui.label(RichText::new(info).size(13.0).color(pal().dim));
        ui.horizontal(|ui| {
            if done {
                let (r, _) = ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
                let p = r.left_center();
                ui.painter().add(Shape::line(vec![p + vec2(0.0, 1.0), p + vec2(4.0, 5.0), p + vec2(12.0, -4.0)], Stroke::new(2.0_f32, pal().good)));
            }
            ui.add(Label::new(RichText::new(status).size(13.0).color(if done { pal().good } else { pal().dim })).wrap());
        });
    }, control)
}

fn story(ui: &mut Ui, s: &news::Story) -> bool {
    card(ui, 90.0, |ui| {
        ui.label(RichText::new(&s.title).font(bold(15.0)).color(pal().text));
        ui.label(RichText::new(format!("{}  \u{2022}  {}", s.source, news::ago(s.when))).size(13.0).color(pal().dim));
    }, |ui| button(ui, if s.topic == Topic::Deals { "See deal" } else { "Read" }, false, true, 90.0))
}

const GRAPH: Duration = Duration::from_secs(180);

/// RAM now, the last 3 minutes, and what is using it
fn dashboard(ui: &mut Ui, (used, total): (u64, u64), trail: &VecDeque<(Instant, f32)>, top: &[(String, u64)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 286.0), Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect(rect, 7.0, pal().card, Stroke::new(1.0_f32, pal().line), StrokeKind::Inside);
    let gb = |b: u64| format!("{:.1} GB", b as f64 / (1u64 << 30) as f64);
    let share = if total > 0 { used as f32 / total as f32 } else { 0.0 };
    let (left, small) = (rect.left() + 20.0, FontId::proportional(12.5));

    let big = p.text(pos2(left, rect.top() + 14.0), Align2::LEFT_TOP, if total > 0 { format!("{:.0}%", share * 100.0) } else { "-".into() }, bold(40.0), pal().text);
    p.text(pos2(big.right() + 12.0, big.center().y - 9.0), Align2::LEFT_CENTER, "RAM in use", bold(14.5), pal().text);
    if total > 0 { p.text(pos2(big.right() + 12.0, big.center().y + 10.0), Align2::LEFT_CENTER, format!("{} of {}, {} free", gb(used), gb(total), gb(total - used)), FontId::proportional(13.5), pal().dim); }

    // Graph
    let split = rect.left() + rect.width() * 0.57;
    let area = Rect::from_min_max(pos2(left, rect.top() + 86.0), pos2(split - 48.0, rect.bottom() - 34.0));
    for (f, name) in [(0.0, "0%"), (0.5, "50%"), (1.0, "100%")] {
        let y = area.bottom() - area.height() * f;
        p.hline(area.x_range(), y, Stroke::new(1.0_f32, pal().track));
        p.text(pos2(area.right() + 6.0, y), Align2::LEFT_CENTER, name, small.clone(), pal().dim);
    }
    p.text(area.left_bottom() + vec2(0.0, 7.0), Align2::LEFT_TOP, "3 minutes ago", small.clone(), pal().dim);
    p.text(area.right_bottom() + vec2(0.0, 7.0), Align2::RIGHT_TOP, "Now", small, pal().dim);
    if let Some(last) = trail.back() {
        let pts: Vec<Pos2> = trail.iter().map(|(t, v)| pos2(area.right() - area.width() * ((last.0 - *t).as_secs_f32() / GRAPH.as_secs_f32()).min(1.0), area.bottom() - area.height() * v.clamp(0.0, 1.0))).collect();
        let mut fill = Mesh::default();
        for (i, q) in pts.iter().enumerate() {
            fill.colored_vertex(*q, pal().accent.gamma_multiply(0.22));
            fill.colored_vertex(pos2(q.x, area.bottom()), pal().accent.gamma_multiply(0.05));
            if i > 0 { let n = i as u32 * 2; fill.add_triangle(n - 2, n - 1, n); fill.add_triangle(n - 1, n, n + 1); }
        }
        p.add(Shape::mesh(fill));
        let end = pts[pts.len() - 1];
        p.add(Shape::line(pts, Stroke::new(2.0_f32, pal().accent)));
        p.circle_filled(end, 4.0, pal().accent);
    }

    // Biggest users, with bars compared to the largest one
    let (x, right) = (split + 20.0, rect.right() - 20.0);
    p.vline(split, rect.top() + 20.0..=rect.bottom() - 20.0, Stroke::new(1.0_f32, pal().line));
    p.text(pos2(x, rect.top() + 28.0), Align2::LEFT_CENTER, "Using the most right now", bold(14.5), pal().text);
    let most = top.first().map_or(1, |t| t.1.max(1)) as f32;
    for (i, (name, bytes)) in top.iter().enumerate() {
        let y = rect.top() + 58.0 + i as f32 * 44.0;
        let value = p.text(pos2(right, y), Align2::RIGHT_CENTER, mb(*bytes), FontId::proportional(13.5), pal().dim);
        let room = p.with_clip_rect(Rect::from_min_max(pos2(x, y - 12.0), pos2(value.left() - 8.0, y + 12.0)));
        room.text(pos2(x, y), Align2::LEFT_CENTER, name, FontId::proportional(13.5), pal().text);
        let bar = Rect::from_min_max(pos2(x, y + 14.0), pos2(right, y + 18.0));
        p.rect_filled(bar, 2.0, pal().track);
        p.rect_filled(bar.with_max_x(bar.left() + (bar.width() * *bytes as f32 / most).max(4.0)), 2.0, pal().accent);
    }
    ui.add_space(8.0);
}

fn load_fonts(ctx: &Context) {
    // Use Windows' own font, with the built-in one as a fallback
    let mut fonts = FontDefinitions::default();
    let base = fonts.families[&FontFamily::Proportional].clone();
    for (file, family) in [("segoeui.ttf", FontFamily::Proportional), ("seguisb.ttf", FontFamily::Name("bold".into()))] {
        let mut list = base.clone();
        if let Ok(b) = std::fs::read(std::path::Path::new(&std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("Fonts").join(file)) {
            fonts.font_data.insert(file.into(), std::sync::Arc::new(FontData::from_owned(b)));
            list.insert(0, file.into());
        }
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
}

/// Matches the light or dark mode chosen in Windows
fn set_theme(ctx: &Context) {
    let dark = THEMES[THEME.load(Relaxed)].1.is_some() || reg::text("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme") != "1";
    match_windows(dark);
    let theme = if dark { Theme::Dark } else { Theme::Light };
    ctx.set_theme(theme);
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(if dark { SystemTheme::Dark } else { SystemTheme::Light }));
    ctx.style_mut_of(theme, |s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.5));
        s.spacing.item_spacing = vec2(8.0, 4.0);
        s.interaction.selectable_labels = false;
        s.visuals.panel_fill = pal().bg;
        s.visuals.extreme_bg_color = pal().card;
        s.visuals.text_cursor.stroke.color = pal().accent;
        s.visuals.selection.bg_fill = pal().accent.gamma_multiply(0.35);
        s.visuals.selection.stroke = Stroke::new(1.0_f32, pal().accent);
        for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered] { w.corner_radius = 5.into(); w.bg_stroke = Stroke::new(1.0_f32, pal().btn_line); }
    });
}

fn main() {
    let arg = |name: &str| std::env::args().any(|a| a == name);
    if arg("/undo") { std::process::exit(if backup::undo_all() == Ok(0) { 0 } else { 1 }) }
    let no_gpu = arg("/safe-graphics");
    if !first_instance(TITLE, no_gpu) { return }

    let (w, h) = work_area();
    let size = vec2((w - 20.0).min(1000.0), (h - 45.0).min(760.0));
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../out/icon.png")).unwrap_or_default();
    let viewport = ViewportBuilder::default().with_title(TITLE).with_inner_size(size).with_min_inner_size(size.min(vec2(700.0, 420.0)))
        .with_position(pos2(((w - size.x) / 2.0).max(0.0), ((h - size.y - 35.0) / 2.0).max(0.0))).with_icon(icon);

    if no_gpu || graphics::failed_before() {
        let config = egui_software_backend::SoftwareBackendAppConfiguration::new().viewport_builder(viewport);
        let run = egui_software_backend::run_app_with_software_backend(config, |ctx: Context| {
            // This way of drawing has no timer of its own, so nudge it to keep the RAM graph moving
            let c = ctx.clone();
            std::thread::spawn(move || loop { std::thread::sleep(Duration::from_secs(1)); c.request_repaint() });
            App::new(&ctx)
        });
        if let Err(e) = run { error_box(&format!("PC Tune-Up could not open its window.\n\n{e}")) }
        return;
    }
    graphics::trying();
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    if let Err(e) = eframe::run_native(TITLE, options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx))))) {
        if !restart_without_gpu() { error_box(&format!("PC Tune-Up could not open its window.\n\n{e}")) }
    }
}
