//! liquidnix-settings: LiquidNix Settings, in the shape of macOS's System Settings.
//!   liquidnix-settings [PAGE]        its short name in panes.rs, such as dock or about
//!   liquidnix-settings --about      "About This Computer", a window of its own
//!   liquidnix-settings --first-start | --apple-files      first.rs
//! Our own settings go to ~/.config/liquidnix/settings.json, which the Dock and the panels follow. What belongs to the computer goes to its services (system.rs).
//! Pop-up menus are the panels'.
#[path = "../apps.rs"]
#[allow(dead_code)]
mod apps;
#[path = "../assets.rs"]
mod assets;
#[path = "../controls.rs"]
#[allow(dead_code)]
mod controls;
#[path = "../draw.rs"]
#[allow(dead_code)]
mod draw;
#[path = "../field.rs"]
mod field;
#[path = "../font.rs"]
#[allow(dead_code)]
mod font;
#[path = "../glass_icon/mod.rs"]
#[allow(dead_code)]
mod glass_icon;
#[path = "../hypr.rs"]
#[allow(dead_code)]
mod hypr;
#[path = "../keys.rs"]
#[allow(dead_code)]
mod keys;
#[path = "../motion.rs"]
#[allow(dead_code)]
mod motion;
#[path = "../options.rs"]
#[allow(dead_code)]
mod options;
#[path = "../settings.rs"]
#[allow(dead_code)]
mod settings;
#[path = "../shortcuts.rs"]
#[allow(dead_code)] // the panels use the other half
mod shortcuts;
#[path = "../symbols.rs"]
#[allow(dead_code)]
mod symbols;
#[path = "../window.rs"]
#[allow(dead_code)]
mod window;
mod about;
mod connect;
mod first;
mod general;
mod screens;
mod panes;
mod system;
mod tiles;
mod view;

use panes::Act;
use calloop::channel::Sender;
use std::{error::Error, io::{Read, Write}, os::unix::net::{UnixDatagram, UnixStream}, path::PathBuf, sync::mpsc, time::{Duration, Instant}};
use system::{News, Order, System};
use view::{Effect, Hit, View};
use window::{App, Event, Wish};

/// The window has the radius of one with a toolbar because of this name (../plugin/TitleBar.cpp).
const ID: &str = "liquidnix-settings";

fn main() {
    apps::take_over();
    if let Err(e) = run() {
        eprintln!("liquidnix-settings: {e}");
        std::process::exit(1);
    }
}

/// Where the window that is open listens: for the choices in its pop-up menus, and for a page to show.
fn socket(pid: impl std::fmt::Display) -> PathBuf {
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into())).join(format!("liquidnix-settings-{pid}.sock"))
}

fn run() -> Result<(), Box<dyn Error>> {
    let page = std::env::args().nth(1).unwrap_or_default();
    if page == "--about" {
        return about::run();
    }
    if page == "--first-start" || page == "--apple-files" {
        return first::run(page == "--apple-files");
    }
    if page == "--revert" {
        screens::wait_and_revert();
        return Ok(());
    }
    if page.starts_with('-') {
        println!("liquidnix-settings [PAGE] | --about | --first-start | --apple-files");
        return Ok(());
    }
    // One window is enough, as in macOS
    let clients = hypr::json("clients");
    if let Some(open) = clients.as_array().into_iter().flatten().find(|c| c["class"] == ID) {
        if panes::exists(&page) {
            let _ = UnixDatagram::unbound()?.send_to(format!("page {page}").as_bytes(), socket(&open["pid"]));
        }
        if let Some(open) = hypr::clients().into_iter().find(|c| c.class == ID) {
            if open.minimized || open.hidden { hypr::restore(&open) } else { hypr::focus(&open) }
        }
        return Ok(());
    }
    let to = socket(std::process::id());
    let _ = std::fs::remove_file(&to);
    let listener = UnixDatagram::bind(&to)?;
    let done = window::run(ID, "LiquidNix Settings", |look, sender| Settings::new(&page, look, sender, listener));
    let _ = std::fs::remove_file(&to);
    done
}

enum Message {
    /// The file of the settings has changed.
    File,
    /// Time to write what a slider has changed.
    Write,
    /// The choice in the pop-up menu.
    Chosen(usize),
    Page(String),
    /// The pop-up menu has gone, and another window is in front.
    Away,
    System(News),
    /// Where the icons are, and one that was asked for.
    Themes(crate::apps::Themes),
    Icon(crate::apps::Warm),
    /// A second of a question that ends by itself.
    Second,
}

struct Settings {
    view: View,
    to: Sender<Message>,
    orders: mpsc::Sender<Order>,
    /// The page that the thread reads.
    shown: String,
    /// What a slider in the hand has changed since it was last written.
    late: Vec<(&'static str, serde_json::Value)>,
    timed: bool,
    /// The same for something of the computer: only the last value counts.
    later: Option<system::Job>,
    /// Meta went down and nothing else since.
    alone: bool,
    /// What the choices of the last pop-up menu do. The answer can come after the window has the keyboard back.
    choices: Vec<Act>,
    /// The menu is open. It has the keyboard then, but as on the Mac the window still looks active.
    menu: bool,
}

impl Settings {
    fn new(page: &str, look: draw::Look, to: Sender<Message>, listener: UnixDatagram) -> Self {
        let (orders, receiver) = mpsc::channel();
        let (say, back) = (to.clone(), orders.clone());
        std::thread::spawn(move || system::work(receiver, back, move |n| say.send(Message::System(n)).is_ok()));
        let say = to.clone();
        std::thread::spawn(move || say.send(Message::Themes(crate::apps::Icons::look(None))));
        let say = to.clone();
        settings::watch(move || _ = say.send(Message::File));
        let say = to.clone();
        std::thread::spawn(move || {
            let mut text = [0; 256];
            while let Ok(n) = listener.recv(&mut text) {
                let text = String::from_utf8_lossy(&text[..n]).to_string();
                let message = match text.split_once(' ') {
                    Some(("chosen", n)) => n.parse().ok().map(Message::Chosen),
                    Some(("page", p)) => Some(Message::Page(p.into())),
                    _ => None,
                };
                if message.is_some_and(|m| say.send(m).is_err()) {
                    return;
                }
            }
        });
        let mut all = Self { view: View::new(page, look, System::default()), to, orders, shown: String::new(), late: vec![], timed: false, later: None, alone: false, choices: vec![], menu: false };
        all.follow();
        all
    }
    /// Tells the thread which page is open.
    fn follow(&mut self) {
        if self.shown != self.view.pane {
            self.shown = self.view.pane.clone();
            let _ = self.orders.send(Order::Show(self.shown.clone()));
        }
    }
    fn write(&mut self) {
        for (key, value) in std::mem::take(&mut self.late) {
            if let Err(e) = settings::set(key, value) {
                eprintln!("liquidnix-settings: {e}");
            } else if key == "sound.alert" {
                apps::alert(); // so that people hear what they choose
            }
        }
        if let Some(job) = self.later.take() {
            let _ = self.orders.send(Order::Do(job));
        }
    }
    /// A slider gives a value for every movement of the mouse. What follows it reads the file four times a second.
    fn write_soon(&mut self) {
        if !std::mem::replace(&mut self.timed, true) {
            let to = self.to.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(60));
                to.send(Message::Write)
            });
        }
    }
    fn act(&mut self, act: Act) {
        match act {
            Act::Set(all) => {
                for (key, value) in all {
                    self.late.retain(|l| l.0 != key);
                    self.late.push((key, value));
                }
                self.write_soon();
            }
            Act::Both(all) => all.into_iter().for_each(|a| self.act(a)),
            Act::Open(page) => self.view.open(&page),
            Act::Swap(page) => self.view.swap(page),
            Act::Ask(q) => self.view.ask(*q),
            Act::Do(job) if job.slides() => {
                self.later = Some(job);
                self.write_soon();
            }
            Act::Do(job) => _ = self.orders.send(Order::Do(job)),
            Act::NewUser(new) => {
                *general::NEW_USER.lock().unwrap() = *new;
                self.view.renew();
            }
            Act::AddUser => {
                let new = general::NEW_USER.lock().unwrap().clone();
                if let Some(wrong) = new.wrong() {
                    return self.view.ask(panes::Question { title: "This user can’t be added yet.".into(), text: wrong.into(), yes: "OK".into(), ..Default::default() });
                }
                _ = self.orders.send(Order::Do(system::Job::NewUser(new)));
                self.view.open("users");
            }
        }
    }
    fn effect(&mut self, effect: Effect, wish: &mut Wish) {
        match effect {
            Effect::Act(act) => self.act(act),
            Effect::Popup(all, now, (x, y)) => {
                let items: Vec<_> = all.iter().map(|a| &a.0).collect();
                let message = serde_json::json!({ "pid": std::process::id(), "x": x, "y": y, "now": now, "items": items, "to": socket(std::process::id()) });
                if ask(&format!("popup {message}")) {
                    (self.menu, self.choices) = (true, all.into_iter().map(|a| a.1).collect());
                    self.wait_for_menu();
                } else if let Some((_, act @ Act::Set(_))) = all.into_iter().nth(if now == usize::MAX { 0 } else { now + 1 }) {
                    // Without the panels there is no menu, so a click goes on to the next choice. Only for our own settings: those can be taken back
                    self.act(act);
                }
            }
            Effect::Close => wish.close = true,
            Effect::Minimize => wish.minimize = true,
            Effect::Zoom => wish.zoom = true,
        }
    }
    /// The compositor doesn't tell a window without the keyboard when a menu has gone.
    fn wait_for_menu(&self) {
        let to = self.to.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            while hypr::json("activewindow")["pid"] == std::process::id() {
                std::thread::sleep(Duration::from_millis(500));
            }
            to.send(Message::Away)
        });
    }
    /// A key for the shortcut that waits.
    fn record(&mut self, code: u32, pressed: bool, name: Option<String>, down: u32) {
        const META: [u32; 2] = [125, 126];
        let effect = match name {
            Some(n) if pressed => {
                self.alone = false;
                self.view.record(Some(&n), down)
            }
            None if pressed => {
                self.alone = META.contains(&code) && down & 0x4d == 0;
                None
            }
            None if std::mem::take(&mut self.alone) => self.view.record(None, 0),
            _ => None,
        };
        if let Some(Effect::Act(act)) = effect {
            self.act(act);
            self.write();
            self.view.refresh();
        }
    }
    fn news(&mut self, message: Message) {
        match message {
            Message::File => {
                draw::set_accent(&settings::text("look.accent"));
                self.view.look = hypr::monitor(None).look;
                if self.late.is_empty() {
                    self.view.refresh();
                }
            }
            Message::Write => {
                self.timed = false;
                self.write();
            }
            Message::Chosen(n) => {
                if let Some(act) = std::mem::take(&mut self.choices).into_iter().nth(n) {
                    self.act(act);
                }
            }
            Message::Page(page) => self.view.open(&page),
            Message::Themes(themes) => self.view.icons = Some(crate::apps::Icons::of(themes)),
            Message::Icon(i) => {
                if let Some(icons) = &mut self.view.icons {
                    icons.warmed(i);
                }
            }
            Message::Away => {
                if std::mem::take(&mut self.menu) {
                    self.view.active = false;
                }
            }
            Message::System(News::Now(now)) => {
                self.view.now = *now;
                self.view.refresh();
            }
            Message::System(News::Trial) => {
                let ends = Instant::now() + Duration::from_secs(screens::TRIAL);
                // Return takes it back, as on the Mac: someone who sees nothing can press it
                self.view.ask(panes::Question {
                    title: "Confirm new display setting".into(), text: "Confirm keeps the display like this. Revert brings back how it was before.".into(),
                    yes: "Revert".into(), act: Some(Act::Do(system::Job::RevertScreens)), no: Some(("Confirm".into(), Act::Do(system::Job::KeepScreens))), ends: Some(ends), ..Default::default()
                });
                let to = self.to.clone();
                std::thread::spawn(move || (0..=screens::TRIAL).all(|_| {
                    std::thread::sleep(Duration::from_secs(1));
                    to.send(Message::Second).is_ok()
                }));
            }
            Message::Second => {
                if self.view.asked.as_ref().and_then(|q| q.ends).is_some_and(|e| e <= Instant::now()) {
                    self.view.asked = None;
                    let _ = self.orders.send(Order::Again);
                }
            }
            Message::System(News::Failed(text)) => {
                eprintln!("liquidnix-settings: {text}");
                self.view.ask(panes::Question { title: "The change could not be made.".into(), text, ..Default::default() });
            }
        }
    }
}

impl App for Settings {
    type Message = Message;

    fn size(&self) -> (f64, f64) {
        (view::WIDTH, self.view.height)
    }
    fn heights(&self) -> Option<(f64, f64)> {
        Some((470., 4000.))
    }
    fn records(&self) -> bool {
        self.view.recording.is_some()
    }
    fn knob(&self) -> Option<(draw::Rect, f64)> {
        self.view.glass()
    }
    fn paint(&mut self, c: &cairo::Context, _: bool) -> Option<Duration> {
        let done = self.view.paint(c);
        let wanted = std::mem::take(&mut self.view.wanted);
        if let Some(icons) = self.view.icons.as_ref().filter(|_| !wanted.is_empty()) {
            let to = self.to.clone();
            icons.warm(wanted.iter().map(String::as_str), move |i| to.send(Message::Icon(i)).is_ok());
        }
        done
    }
    fn event(&mut self, event: Event<Message>, wish: &mut Wish) {
        wish.redraw = true;
        let effect = match event {
            Event::Point(at) => {
                let (changed, effect) = self.view.point(Some(at));
                wish.redraw = changed;
                effect
            }
            Event::Leave => self.view.point(None).1,
            Event::Press(at, clicks) if self.view.at(at) == Some(Hit::Toolbar) => {
                let effect = self.view.press(at, clicks);
                wish.drag = clicks == 1;
                // The second click of a double click, and every other one after that
                let double = if clicks % 2 == 0 { Some(settings::text("window.double_click")) } else { None };
                match double.as_deref() {
                    Some("minimize") => Some(Effect::Minimize),
                    Some("none") | None => effect,
                    _ => Some(Effect::Zoom),
                }
            }
            Event::Press(at, clicks) => self.view.press(at, clicks),
            Event::Release(at) => self.view.release(at),
            Event::Scroll(at, by) => {
                wish.redraw = self.view.wheel(at.0, by);
                let (changed, effect) = self.view.point(Some(at));
                wish.redraw |= changed;
                effect
            }
            Event::Key(k) => {
                const CONTROL: u32 = 4;
                const META: u32 = 64;
                let command = k.down & (CONTROL | META) != 0;
                if command && matches!(&k.plain, keys::Key::Text(t) if matches!(t.as_str(), "w" | "q")) {
                    wish.close = true;
                    None
                } else if let Some(effect) = self.view.answer_key(&k.key) {
                    effect
                } else if self.view.edits() {
                    self.view.edit(&k, wish)
                } else if command {
                    None
                } else {
                    self.view.key(k.key);
                    None
                }
            }
            Event::Raw(code, pressed, name, down) => {
                self.record(code, pressed, name, down);
                None
            }
            Event::Shape(height, active) => {
                self.view.height = height.unwrap_or(view::HEIGHT);
                self.menu &= !active;
                if !active {
                    self.view.recording = None;
                }
                self.view.active = active || self.menu;
                self.view.fit();
                None
            }
            Event::Paste(text) => {
                self.view.paste(&text);
                None
            }
            Event::Menu(_) | Event::Held(_) | Event::Sideways(..) | Event::Size(..) | Event::Over(_) | Event::Dropped(..) | Event::Carried => {
                wish.redraw = false;
                None
            }
            Event::Look(look) => {
                self.view.look = look;
                None
            }
            Event::Close => {
                wish.close = true;
                None
            }
            Event::Message(m) => {
                self.news(m);
                None
            }
        };
        if let Some(effect) = effect {
            self.effect(effect, wish);
        }
        self.follow();
        if wish.close {
            if let Some(Effect::Act(act)) = self.view.finish() {
                self.act(act);
            }
            self.write();
        }
    }
}

/// Whether the panels took a message.
fn ask(message: &str) -> bool {
    let send = || -> Option<String> {
        let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        let path = format!("{}/liquidnix-{}.sock", std::env::var("XDG_RUNTIME_DIR").ok()?, &instance[..instance.len().min(24)]);
        let mut socket = UnixStream::connect(path).ok()?;
        socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
        socket.write_all(message.as_bytes()).ok()?;
        socket.shutdown(std::net::Shutdown::Write).ok()?;
        let mut answer = String::new();
        socket.read_to_string(&mut answer).ok()?;
        Some(answer)
    };
    send().as_deref() == Some("ok")
}
