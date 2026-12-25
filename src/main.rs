#![cfg_attr(not(test), windows_subsystem = "windows")]
//! PC Tune-Up: the window. Everything that changes Windows is in win.rs.
mod win;
mod news;
mod update;
mod monitor;

use win::*;
use eframe::egui::{self, *};
use monitor::{Heat, Live, Look, Monitor, Row, GRAPH, ICON};
use news::{News, Topic};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

const TITLE: &str = "PC Tune-Up";
/// Near-black with one crimson accent. Because the accent is red, warnings are amber and always say what is wrong.
struct Pal { bg: Color32, card: Color32, line: Color32, text: Color32, dim: Color32, accent: Color32, tab: Color32, ink: Color32, good: Color32, good_bg: Color32, btn: Color32, btn_line: Color32, off: Color32, warn: Color32, track: Color32 }
const fn c(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }
static PAL: Pal = Pal { bg: c(17, 17, 19), card: c(26, 26, 29), line: c(42, 42, 46), text: Color32::WHITE, dim: c(184, 184, 190), accent: c(222, 48, 71), tab: c(242, 86, 106), ink: Color32::WHITE,
    good: c(108, 203, 95), good_bg: c(26, 48, 30), btn: c(42, 42, 46), btn_line: c(62, 62, 68), off: c(140, 140, 148), warn: c(255, 178, 36), track: c(46, 46, 51) };
fn pal() -> &'static Pal { &PAL }

fn bold(size: f32) -> FontId { FontId::new(size, FontFamily::Name("bold".into())) }

#[derive(Clone, Copy, PartialEq)]
enum Page { Home, Fps, Settings, Startup, Apps, News }
const PAGES: [(Page, &str); 6] = [(Page::Home, "Home"), (Page::Fps, "Max FPS"), (Page::Settings, "Settings"),
    (Page::Startup, "Startup"), (Page::Apps, "Apps"), (Page::News, "News")];

/// What a click asks for. Collected while drawing, then carried out.
#[derive(Clone)]
enum Act {
    AskSafe, AskFps, Apply { fps: bool, point: bool }, Tweak(usize, bool), Startup(usize, bool),
    AskPoint, AskUndo, Undo, AskTemp, Temp, AskRemove(usize), Remove(usize),
    CheckUpdate, AskUpdate, Update, Open(String), AddGame, DropGame(String), LoadNews, ShowBackground,
}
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
    monitor: Monitor, background: bool,
    temp: Option<u64>, apps: Option<HashSet<String>>, apps_failed: bool,
    newest: Option<Result<Option<update::Update>, String>>, // None while checking
    news: Option<News>, news_loading: bool, deals: bool, topic: Option<Topic>, search: String,
    tx: Sender<Done>, rx: Receiver<Done>, ctx: Context,
}

impl App {
    fn new(ctx: &Context) -> Self {
        load_fonts(ctx);
        set_theme(ctx);
        let (tx, rx) = channel();
        let mut a = App {
            frames: 0, tweaks: tweaks(), page: Page::Home, state: State::default(), status: "Ready. Nothing changes until you choose something.".into(), bad: false, busy: false,
            dialog: None, monitor: Monitor::start(ctx), background: false, temp: None, apps: None, apps_failed: false,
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
    fn check_temp(&self) { self.spawn(|| sweep_all(false), |a, n| a.temp = Some(n)) }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.refresh();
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
        if self.busy && !matches!(act, Act::Open(_) | Act::LoadNews | Act::ShowBackground) { return }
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
            Act::ShowBackground => self.background = !self.background,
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
        let live = self.monitor.read();
        dashboard(ui, &live);
        if app_list(ui, &live, self.background) { act = Some(Act::ShowBackground) }
        if self.preset_row(ui, false, "Apply every safe option", "Lowers background use and clears old temp files", "Apply safe options") { act = Some(Act::AskSafe) }
        let last = |k| self.state.done.get(k).map_or(("Not done before".to_string(), false), |w| (format!("Last done {w}"), true));
        let (temp, any) = match self.temp {
            None => ("Checking...".into(), false),
            Some(n) if n < 1 << 20 => ("Nothing worth cleaning right now".into(), false),
            Some(n) => (format!("{} that has not been touched in 7 days", mb(n)), true),
        };
        let ((swept, a), (pointed, b), undo) = (last(TEMP_KEY), last(RESTORE_KEY), self.state.can_undo);
        match tiles(ui, [
            Tile { title: "Old temp files", info: &temp, status: &swept, done: a, label: "Clean up", enabled: free && any },
            Tile { title: "Restore point", info: "Lets Windows roll your whole PC back if something goes wrong", status: &pointed, done: b, label: "Make one", enabled: free },
            Tile { title: "Undo settings", info: "Puts back every setting changed here", status: if undo { "Your original settings are saved" } else { "Nothing to undo yet" }, done: false, label: "Undo settings", enabled: free && undo },
        ]) { Some(0) => act = Some(Act::AskTemp), Some(1) => act = Some(Act::AskPoint), Some(_) => act = Some(Act::AskUndo), None => {} }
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
        option(ui, pal().accent, title, Some(!fps), info, &s, all, |ui| button(ui, label, true, !self.busy, 176.0))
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

    fn apps(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        head(ui, "Remove apps", "Safe ones hold nothing of yours. You can get any of these back free from the Microsoft Store.");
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
        // The graph moves with the clock, so it stays smooth between readings. Slower when another window is in use, like a game.
        let (away, focused) = ctx.input(|i| (i.viewport().minimized.unwrap_or(false), i.viewport().focused.unwrap_or(true)));
        let home = self.page == Page::Home;
        self.monitor.look(if away { Look::Away } else if home { Look::Home } else { Look::OtherPage });
        if home && !away { ctx.request_repaint_after(Duration::from_millis(if focused { 50 } else { 100 })) }

        TopBottomPanel::bottom("status").frame(Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(26, 9))).show_separator_line(true).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.busy { ui.add(Spinner::new().size(15.0).color(pal().accent)); }
                ui.add(Label::new(RichText::new(&self.status).color(if self.bad { pal().warn } else { pal().dim })).truncate());
            });
        });
        let mut act = None;
        TopBottomPanel::top("nav").frame(Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(20, 0))).show_separator_line(true).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (p, name) in PAGES { if nav(ui, p, name, self.page == p) { self.go(p) } }
                if matches!(self.newest, Some(Ok(Some(_)))) {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| if button(ui, "Update", true, !self.busy, 90.0) { act = Some(Act::AskUpdate) });
                }
            });
        });
        CentralPanel::default().frame(Frame::new().fill(pal().bg)).show(ctx, |ui| {
            ScrollArea::vertical().id_salt((self.page as usize, self.deals)).auto_shrink(false).show(ui, |ui| {
                // On a big window the page stays readable in the middle, like Windows Settings
                let side = ((ui.available_width() - 1100.0) / 2.0).max(26.0);
                ui.add_space(20.0);
                ui.horizontal_top(|ui| {
                    let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.x);
                    ui.add_space(side);
                    ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.set_width(ui.available_width() - side);
                    let clicked = match self.page {
                        Page::Home => self.home(ui),
                        Page::Fps => self.fps(ui),
                        Page::Settings => { head(ui, "Settings", "Switch on what you want. Switching one off puts it back."); self.tweak_rows(ui, true) }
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
    if bytes >= 1 << 30 { format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64) } else { format!("{} MB", bytes >> 20) }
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
    let g = ui.painter().layout_no_wrap(text.into(), if on { bold(14.5) } else { FontId::proportional(14.5) }, if on { pal().tab } else { pal().dim });
    // Sized for the bold text, so the menu does not shift when the page changes
    let wide = ui.painter().layout_no_wrap(text.into(), bold(14.5), pal().text).size().x;
    let (rect, r) = ui.allocate_exact_size(vec2(wide + 56.0, 52.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, text));
    if r.hovered() { ui.painter().rect_filled(rect.shrink2(vec2(2.0, 7.0)), 5.0, pal().card); }
    icon(ui.painter(), page, rect.left_center() + vec2(24.0, 0.0), if on { pal().tab } else { pal().dim });
    ui.painter().galley(pos2(rect.left() + 42.0, rect.center().y - g.size().y / 2.0), g, pal().text);
    let t = ui.ctx().animate_bool(r.id, on);
    if t > 0.0 { ui.painter().rect_filled(Rect::from_center_size(rect.center_bottom() - vec2(0.0, 2.0), vec2((rect.width() - 16.0) * t, 2.0)), 0.0, pal().accent); }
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

fn card<R>(ui: &mut Ui, edge: Color32, right: f32, left: impl FnOnce(&mut Ui), control: impl FnOnce(&mut Ui) -> R) -> R {
    let r = Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, edge)).corner_radius(8).inner_margin(Margin::symmetric(18, 9)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let w = ui.available_width() - right - 16.0;
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| { ui.set_width(w); ui.spacing_mut().item_spacing.y = 2.0; left(ui) });
            ui.with_layout(Layout::right_to_left(Align::Center), control).inner
        }).inner
    }).inner;
    ui.add_space(8.0);
    r
}

/// One option: name, Safe or Your choice, what it does, whether it was done before, and a control
fn row(ui: &mut Ui, title: &str, safe: Option<bool>, info: &str, status: &str, done: bool, control: impl FnOnce(&mut Ui) -> bool) -> bool {
    option(ui, pal().line, title, safe, info, status, done, control)
}
/// The same, with a border color of its own
#[allow(clippy::too_many_arguments)]
fn option(ui: &mut Ui, edge: Color32, title: &str, safe: Option<bool>, info: &str, status: &str, done: bool, control: impl FnOnce(&mut Ui) -> bool) -> bool {
    card(ui, edge, 176.0, |ui| about(ui, title, safe, info, status, done), control)
}
fn about(ui: &mut Ui, title: &str, safe: Option<bool>, info: &str, status: &str, done: bool) {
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
}

const GAP: f32 = 12.0;
/// Three equal boxes across the page
fn thirds(area: Rect) -> [Rect; 3] {
    let w = (area.width() - 2.0 * GAP) / 3.0;
    [0.0, 1.0, 2.0].map(|i| Rect::from_min_size(area.min + vec2(i * (w + GAP), 0.0), vec2(w, area.height())))
}

struct Tile<'a> { title: &'a str, info: &'a str, status: &'a str, done: bool, label: &'a str, enabled: bool }
/// Three smaller options side by side, all as tall as the one with the most text. Returns the one clicked.
fn tiles(ui: &mut Ui, all: [Tile; 3]) -> Option<usize> {
    let wide = thirds(ui.available_rect_before_wrap())[0].width() - 32.0;
    let tall = |text: &str, w: f32| ui.painter().layout(text.into(), FontId::proportional(13.0), pal().dim, w).size().y;
    let text = all.iter().map(|t| tall(t.info, wide) + tall(t.status, wide - if t.done { 20.0 } else { 0.0 })).fold(0.0, f32::max);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), text + 100.0), Sense::hover());
    let mut clicked = None;
    for (i, (t, rect)) in all.iter().zip(thirds(area)).enumerate() {
        ui.painter().rect(rect, 8.0, pal().card, Stroke::new(1.0_f32, pal().line), StrokeKind::Inside);
        let inner = rect.shrink2(vec2(16.0, 12.0));
        ui.scope_builder(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            about(ui, t.title, Some(true), t.info, t.status, t.done);
        });
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_min_y(inner.bottom() - 34.0)).layout(Layout::left_to_right(Align::Min)), |ui| {
            if button(ui, t.label, false, t.enabled, 124.0) { clicked = Some(i) }
        });
    }
    ui.advance_cursor_after_rect(area);
    ui.add_space(8.0);
    clicked
}

fn story(ui: &mut Ui, s: &news::Story) -> bool {
    card(ui, pal().line, 90.0, |ui| {
        ui.label(RichText::new(&s.title).font(bold(15.0)).color(pal().text));
        ui.label(RichText::new(format!("{}  \u{2022}  {}", s.source, news::ago(s.when))).size(13.0).color(pal().dim));
    }, |ui| button(ui, if s.topic == Topic::Deals { "See deal" } else { "Read" }, false, true, 90.0))
}

/// RAM now and over the last minute, plus CPU use and temperatures
fn dashboard(ui: &mut Ui, live: &Live) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 300.0), Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 8.0, pal().card);
    let (used, total) = live.ram;
    let gb = |b: u64| format!("{:.1} GB", b as f64 / (1u64 << 30) as f64);
    let share = if total > 0 { used as f32 / total as f32 } else { 0.0 };
    let (left, small) = (rect.left() + 24.0, FontId::proportional(13.0));

    p.text(pos2(left - 3.0, rect.top() + 55.0), Align2::LEFT_CENTER, if total > 0 { format!("{:.0}%", share * 100.0) } else { "-".into() }, bold(62.0), pal().text);
    p.text(pos2(left, rect.top() + 106.0), Align2::LEFT_CENTER, "RAM in use", bold(14.5), pal().text);
    if total > 0 { p.text(pos2(left, rect.top() + 126.0), Align2::LEFT_CENTER, format!("{} of {}, {} free", gb(used), gb(total), gb(total - used)), small.clone(), pal().dim); }

    // CPU and temperatures, right to left with a thin line between them
    let degrees = |t: Option<f32>| t.map(|t| if t >= 90.0 { (format!("{t:.0}\u{b0}C hot"), true) } else { (format!("{t:.0}\u{b0}C"), false) });
    let (heat, name) = match live.heat { Some(Heat::Cpu(t)) => (Some(t), "CPU temp"), Some(Heat::Board(t)) => (Some(t), "PC temp"), None => (None, "CPU temp") };
    let stats = [("GPU temp", degrees(live.gpu_heat)), (name, degrees(heat)), ("CPU", live.cpu.map(|c| (format!("{c:.0}%"), false)))];
    let mut x = rect.right() - 24.0;
    for (i, (name, value)) in stats.iter().enumerate() {
        if i > 0 { p.vline(x - 20.0, rect.top() + 24.0..=rect.top() + 70.0, Stroke::new(1.0_f32, pal().line)); x -= 40.0 }
        let a = p.text(pos2(x, rect.top() + 32.0), Align2::RIGHT_CENTER, name, small.clone(), pal().dim);
        let b = match value {
            Some((v, hot)) => p.text(pos2(x, rect.top() + 57.0), Align2::RIGHT_CENTER, v, bold(24.0), if *hot { pal().warn } else { pal().text }),
            None => p.text(pos2(x, rect.top() + 57.0), Align2::RIGHT_CENTER, "Not reported", small.clone(), pal().dim),
        };
        x -= a.width().max(b.width()).max(54.0); // so 9% and 10% take the same room
    }
    r.widget_info(|| {
        let said: Vec<_> = stats.iter().rev().map(|(n, v)| format!("{n} {}", v.as_ref().map_or("not reported", |v| &v.0))).collect();
        WidgetInfo::labeled(WidgetType::Label, true, format!("RAM {:.0}%, {}", share * 100.0, said.join(", ")))
    });

    // Graph, from the left edge of the card to a strip on the right for the scale
    let area = Rect::from_min_max(pos2(rect.left(), rect.top() + 152.0), pos2(rect.right() - 56.0, rect.bottom()));
    let grid = Stroke::new(1.0_f32, pal().track);
    for (f, name) in [(1.0, "100%"), (0.5, "50%")] {
        let y = area.bottom() - area.height() * f;
        p.hline(rect.x_range(), y, grid);
        p.text(pos2(rect.right() - 14.0, y + 11.0), Align2::RIGHT_CENTER, name, small.clone(), pal().dim);
    }
    p.text(pos2(rect.right() - 14.0, area.bottom() - 13.0), Align2::RIGHT_CENTER, "0%", small.clone(), pal().dim);
    // A line every 10 seconds that moves with time, so you can see it is live even when RAM use is steady
    let past = chrono::Local::now().timestamp_millis().rem_euclid(10_000) as f32 / 1000.0;
    for i in 0..6 {
        let x = area.right() - area.width() * (past + i as f32 * 10.0) / GRAPH.as_secs_f32();
        p.vline(x, area.y_range(), grid);
    }
    if let Some(&(_, last)) = live.trail.back() {
        let now = Instant::now();
        let at = |t: Instant, v: f32| pos2(area.right() - area.width() * ((now - t).as_secs_f32() / GRAPH.as_secs_f32()), area.bottom() - area.height() * v.clamp(0.0, 1.0));
        let pts: Vec<Pos2> = live.trail.iter().map(|&(t, v)| at(t, v)).chain([at(now, last)]).collect();
        let mut fill = Mesh::default();
        for (i, q) in pts.iter().enumerate() {
            fill.colored_vertex(*q, pal().accent.gamma_multiply(0.34));
            fill.colored_vertex(pos2(q.x, area.bottom()), pal().accent.gamma_multiply(0.05));
            if i > 0 { let n = i as u32 * 2; fill.add_triangle(n - 2, n - 1, n); fill.add_triangle(n - 1, n, n + 1); }
        }
        let end = pts[pts.len() - 1];
        let inside = p.with_clip_rect(area.expand2(vec2(0.0, 2.0)));
        inside.add(Shape::mesh(fill));
        inside.add(Shape::line(pts, Stroke::new(2.0_f32, pal().accent)));
        p.circle_filled(end, 4.0, pal().accent);
    }
    p.text(pos2(left, area.bottom() - 13.0), Align2::LEFT_CENTER, "60 seconds ago", small.clone(), pal().dim);
    p.text(pos2(area.right() - 8.0, area.bottom() - 13.0), Align2::RIGHT_CENTER, "Now", small, pal().dim);
    p.rect_stroke(rect, 8.0, Stroke::new(1.0_f32, pal().line), StrokeKind::Inside);
    ui.add_space(8.0);
}

/// Every app and what it uses, most RAM first: the top three large, then a list. Returns true when the background heading is clicked.
fn app_list(ui: &mut Ui, live: &Live, open: bool) -> bool {
    let most = live.apps.iter().chain(live.background.iter()).map(|r| r.ram).max().unwrap_or(1).max(1);
    let total = live.ram.1.max(1);
    let (top, others) = live.apps.split_at(live.apps.len().min(3));
    if !top.is_empty() {
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::hover());
        for (i, (r, rect)) in top.iter().zip(thirds(area)).enumerate() { top_app(ui, i, rect, r, most, total) }
        ui.add_space(8.0);
    }
    let mut clicked = false;
    Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(8).inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if top.is_empty() { ui.horizontal(|ui| { ui.add_space(12.0); note(ui, "Reading your apps...") }); }
        if !others.is_empty() {
            section(ui, "Other apps", others, None);
            for r in others { app_row(ui, r, most, total) }
            ui.add_space(6.0);
            ui.painter().hline(ui.max_rect().expand(8.0).x_range(), ui.cursor().top(), Stroke::new(1.0_f32, pal().line));
            ui.add_space(4.0);
        }
        clicked = section(ui, "Background processes", &live.background, Some(open));
        if open { for r in live.background.iter() { app_row(ui, r, most, total) } }
    });
    ui.add_space(8.0);
    clicked
}

fn full_name(row: &Row) -> String { if row.count > 1 { format!("{} ({})", row.name, row.count) } else { row.name.clone() } }
fn read_out(row: &Row, total: u64) -> WidgetInfo {
    WidgetInfo::labeled(WidgetType::Label, true, format!("{}, CPU {:.1}%, RAM {:.1}%, {}", row.name, row.cpu, row.ram as f64 / total as f64 * 100.0, megabytes(row.ram)))
}
fn app_icon(p: &Painter, row: &Row, spot: Rect) {
    match &row.icon {
        Some(i) => { p.image(i.id(), spot, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        None => { // a plain window
            let (s, w) = (Stroke::new(1.2_f32, pal().off), spot.shrink2(vec2(2.0, 3.5)));
            p.rect_stroke(w, 2.0, s, StrokeKind::Middle);
            p.hline(w.x_range(), w.top() + 3.5, s);
        }
    }
}

/// One of the three biggest apps
fn top_app(ui: &mut Ui, place: usize, rect: Rect, row: &Row, most: u64, total: u64) {
    ui.interact(rect, ui.id().with(("top app", place)), Sense::hover()).widget_info(|| read_out(row, total));
    if !ui.is_rect_visible(rect) { return }
    let p = ui.painter().with_clip_rect(rect);
    p.rect(rect, 8.0, pal().card, Stroke::new(1.0_f32, pal().line), StrokeKind::Inside);
    // The bar compares it with the biggest app. It follows the card's round corners.
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 4.0), pos2(rect.left() + (rect.width() * (row.ram as f64 / most as f64) as f32).max(8.0), rect.bottom()));
    p.with_clip_rect(bar).rect_filled(rect, 8.0, pal().accent);
    let inner = rect.shrink2(vec2(16.0, 0.0));
    let spot = Rect::from_center_size(pos2(inner.left() + ICON / 2.0, rect.top() + 26.0), Vec2::splat(ICON));
    app_icon(&p, row, spot);
    let name = p.layout_job(egui::text::LayoutJob { wrap: egui::text::TextWrapping::truncate_at_width(inner.right() - spot.right() - 10.0), ..egui::text::LayoutJob::simple_singleline(full_name(row), bold(14.5), pal().text) });
    p.galley(pos2(spot.right() + 10.0, spot.center().y - name.size().y / 2.0), name, pal().text);
    p.text(pos2(inner.left(), rect.top() + 62.0), Align2::LEFT_CENTER, megabytes(row.ram), bold(26.0), pal().text);
    let (y, small) = (rect.top() + 94.0, FontId::proportional(13.0));
    p.text(pos2(inner.left(), y), Align2::LEFT_CENTER, format!("RAM {:.1}%", row.ram as f64 / total as f64 * 100.0), small.clone(), pal().dim);
    p.text(pos2(inner.right(), y), Align2::RIGHT_CENTER, format!("CPU {:.1}%", row.cpu), small, pal().dim);
}

/// Right edges of the CPU, RAM % and RAM MB columns
fn columns(rect: Rect) -> [f32; 3] { [rect.right() - 186.0, rect.right() - 106.0, rect.right() - 12.0] }

fn section(ui: &mut Ui, name: &str, rows: &[Row], open: Option<bool>) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), if open.is_some() { Sense::click() } else { Sense::hover() });
    let title = format!("{name} ({})", rows.len());
    r.widget_info(|| match open { Some(o) => WidgetInfo::selected(WidgetType::Button, true, o, &title), None => WidgetInfo::labeled(WidgetType::Label, true, &title) });
    if open.is_some() && r.hovered() { ui.painter().rect_filled(rect, 5.0, pal().btn.lerp_to_gamma(pal().dim, 0.08)); }
    let (p, y, small) = (ui.painter(), rect.center().y, FontId::proportional(12.5));
    let t = p.text(pos2(rect.left() + 12.0, y), Align2::LEFT_CENTER, title, bold(14.5), pal().text);
    let [cpu, share, ram] = columns(rect);
    if let Some(open) = open {
        let c = pos2(t.right() + 14.0, y);
        let pts = if open { [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)] } else { [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)] };
        p.add(Shape::line(pts.map(|v| c + v).to_vec(), Stroke::new(1.5_f32, pal().dim)));
        p.text(pos2(cpu, y), Align2::RIGHT_CENTER, format!("{:.1}%", rows.iter().map(|r| r.cpu).sum::<f32>()), small.clone(), pal().dim);
        p.text(pos2(ram, y), Align2::RIGHT_CENTER, megabytes(rows.iter().map(|r| r.ram).sum()), small, pal().dim);
    } else {
        for (x, name) in [(cpu, "CPU"), (share, "RAM %"), (ram, "RAM")] { p.text(pos2(x, y), Align2::RIGHT_CENTER, name, small.clone(), pal().dim); }
    }
    focus_ring(ui, &r, 6.0);
    if open.is_some() { r.on_hover_cursor(CursorIcon::PointingHand).clicked() } else { false }
}

fn app_row(ui: &mut Ui, row: &Row, most: u64, total: u64) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let share = row.ram as f64 / total as f64 * 100.0;
    r.widget_info(|| read_out(row, total));
    if !ui.is_rect_visible(rect) { return }
    let p = ui.painter();
    // The bar behind each app compares it with the biggest one
    let bar = rect.shrink2(vec2(0.0, 2.0));
    p.rect_filled(bar.with_max_x(bar.left() + (bar.width() * (row.ram as f64 / most as f64) as f32).max(3.0)), 4.0, pal().accent.gamma_multiply(0.24));
    let (y, font) = (rect.center().y, FontId::proportional(13.5));
    let spot = Rect::from_center_size(pos2(rect.left() + 12.0 + ICON / 2.0, y), Vec2::splat(ICON));
    app_icon(p, row, spot);
    let [cpu, part, ram] = columns(rect);
    p.with_clip_rect(rect.with_max_x(cpu - 60.0).intersect(ui.clip_rect())).text(pos2(spot.right() + 10.0, y), Align2::LEFT_CENTER, full_name(row), font.clone(), pal().text);
    for (x, text) in [(cpu, format!("{:.1}%", row.cpu)), (part, format!("{share:.1}%")), (ram, megabytes(row.ram))] { p.text(pos2(x, y), Align2::RIGHT_CENTER, text, font.clone(), pal().text); }
}
/// Like "3,187 MB"
fn megabytes(bytes: u64) -> String {
    let n = bytes >> 20;
    if n < 1000 { format!("{n} MB") } else { format!("{},{:03} MB", n / 1000, n % 1000) }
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

/// Always dark, whatever Windows uses, so the title bar matches the window
fn set_theme(ctx: &Context) {
    ctx.set_theme(Theme::Dark);
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(SystemTheme::Dark));
    ctx.style_mut_of(Theme::Dark, |s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.5));
        s.spacing.item_spacing = vec2(8.0, 4.0);
        s.interaction.selectable_labels = false;
        s.visuals.panel_fill = pal().bg;
        s.visuals.extreme_bg_color = pal().card;
        s.visuals.text_cursor.stroke.color = pal().accent;
        s.visuals.selection.bg_fill = pal().accent.gamma_multiply(0.35);
        s.visuals.selection.stroke = Stroke::new(1.0_f32, pal().accent);
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal().line);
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
            std::thread::spawn(move || loop { std::thread::sleep(Duration::from_millis(250)); c.request_repaint() });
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
