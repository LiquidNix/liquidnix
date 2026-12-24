//! The first start of a new account: a few questions in the window of macOS's Setup Assistant. Places, sizes, fonts and the order of
//! the buttons are read from it and from OnBoardingKit, which makes its pages.
//!   liquidnix-settings --first-start      once: afterwards the session doesn't start it again
//!   liquidnix-settings --apple-files      only the page about Apple's files
use super::{general, panes};
use crate::{assets, controls, draw::{self, Look, Rect, rect}, hypr, keys::Key, settings, shortcuts, symbols, window::{self, App, Event, Wish}};
use cairo::Context;
use calloop::channel::Sender;
use serde_json::json;
use std::{error::Error, fs, os::unix::process::CommandExt, path::PathBuf, process::{Command, Stdio}, time::{Duration, Instant}};

/// The plugin gives it the corners of a window with a toolbar, 26, which is also what Setup Assistant's has, and no title bar (../../../plugin/TitleBar.cpp).
const ID: &str = "liquidnix-welcome";
const SIZE: (f64, f64) = (800., 600.);
/// Title and text. Wide content is 630 and starts at 85.
const LEFT: f64 = 175.;
const WIDTH: f64 = 450.;
/// The buttons: 36 high, 20 from the edges, 16 apart, and at least 128 wide.
const LINE: f64 = 544.;
const BACK: Rect = Rect { x: 20., y: 20., w: 36., h: 36. };
/// A row of the list: rowHeight 18 and 2 between two.
const ROW: f64 = 20.;
const LICENSE: &str = "https://www.apple.com/legal/sla/docs/macOSTahoe.pdf";

/// It says that the first start is over. `liquidnix update` makes it too, for people who were here before there was one.
fn over() -> PathBuf {
    let home = || PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state");
    std::env::var("XDG_STATE_HOME").ok().filter(|d| !d.is_empty()).map_or_else(home, PathBuf::from).join("liquidnix/first-start-done")
}

pub fn run(only_apple: bool) -> Result<(), Box<dyn Error>> {
    if let Some(open) = hypr::clients().into_iter().find(|c| c.class == ID) {
        if open.minimized || open.hidden { hypr::restore(&open) } else { hypr::focus(&open) }
        return Ok(());
    }
    let pages = if only_apple { vec![Page::Apple] } else { pages() };
    window::run(ID, "Welcome", |look, to| First::new(pages, look, to))?;
    if !only_apple {
        // Closed halfway counts too: everything in here is also in Settings
        let file = over();
        fs::create_dir_all(file.parent().ok_or("no folder")?)?;
        fs::write(file, "")?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Page {
    Keyboard,
    Look,
    Keys,
    Icons,
    Hyde,
    Apple,
}

fn pages() -> Vec<Page> {
    let mut all = vec![Page::Keyboard, Page::Look, Page::Keys];
    if crate::glass_icon::possible() {
        all.push(Page::Icons);
    }
    if crate::apps::config_dir().join("hyde").exists() || crate::apps::data_home().join("hyde").exists() {
        all.push(Page::Hyde);
    }
    if !assets::path("symbols/first-globe.png").exists() && installer().is_some() {
        all.push(Page::Apple);
    }
    all
}
fn installer() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("liquidnix")).find(|p| p.is_file())
}

impl Page {
    fn symbol(self) -> Option<&'static str> {
        match self {
            Page::Keyboard => Some("first-globe"),
            Page::Look => None, // Setup Assistant has none here either
            Page::Keys => Some("first-command"),
            Page::Icons | Page::Hyde => Some("first-sparkles"),
            Page::Apple => Some("first-download"),
        }
    }
    fn title(self) -> &'static str {
        match self {
            Page::Keyboard => "Choose Your Keyboard Layout",
            Page::Look => "Choose Your Look",
            Page::Keys => "Keyboard Shortcuts",
            Page::Icons => "App Icons",
            Page::Hyde => "What Is Different from HyDE",
            Page::Apple => "Apple’s Files",
        }
    }
    fn text(self) -> &'static str {
        match self {
            Page::Keyboard => "The layout of your keyboard, as it is printed on the keys. Type the first letters to find it.",
            Page::Look => "Light or dark, for windows, menus and the Dock. You can change this at any time in LiquidNix Settings.",
            Page::Keys => "LiquidNix has the shortcuts of the Mac, with Meta in place of Command. Each one can be changed in LiquidNix Settings.",
            Page::Icons => "macOS puts icons that weren’t made for it on a tile of glass, and LiquidNix can do that with all your apps. The icons themselves stay as they are, so you can go back at any time.",
            Page::Hyde => "Your HyDE desktop is still there: choose it when you log in. These shortcuts are different here.",
            Page::Apple => "LiquidNix can use the icons, font, symbols, sounds and wallpaper of macOS. They are not part of LiquidNix: this computer takes them out of Apple’s installer, straight from Apple’s server.",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Back,
    /// The button on the right.
    Go,
    /// The one on the left.
    Skip,
    List,
    Row(usize),
    Dark(bool),
    Switch(usize),
    Glass,
    License,
}

/// Page::Icons's.
const ICONS: (&str, &str, &str) = ("icons.glass", "Convert icons to Liquid Glass", "Apps you install later get the tile too. You can choose for each app in Settings");
const SWITCHES: [(&str, &str, &str); 3] = [
    ("keys.on", "Use the shortcuts of the Mac", "Meta+Space for Spotlight, Meta+Tab for apps, Control+Up for all windows"),
    ("keys.apps", "Use Meta in apps", "Meta+C, V, X, Z, A, S and others do in every app what Control does"),
    ("keys.previous", "Keep my Hyprland shortcuts", "Those you had before, too. Choose single ones in LiquidNix Settings"),
];
/// Without the last one where there is nothing to keep.
fn switches() -> &'static [(&'static str, &'static str, &'static str)] {
    &SWITCHES[..if shortcuts::before_file().is_some() { 3 } else { 2 }]
}
/// What people from HyDE press, and our shortcut for the same.
const WAS: [(&str, &str, &str); 6] =
    [("All apps", "Meta+A", "apps"), ("Terminal", "Meta+T", "terminal"), ("Clipboard history", "Meta+V", "clipboard"), ("Lock the screen", "Meta+L", "lock"), ("Tiled or floating", "Meta+W", "float"), ("All shortcuts", "Meta+/", "shortcuts")];

/// Getting Apple's files. The program goes on by itself when the window is closed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fetch {
    Ask,
    Runs(Instant),
    Done,
    Failed,
}

/// What it does now, from what it has said so far.
fn progress(said: &str) -> String {
    let lines: Vec<&str> = said.lines().map(str::trim).collect();
    let made = lines.iter().filter(|l| l.contains(" files in ") || l.contains(": FAILED")).count();
    let last = |f: fn(&str) -> bool| lines.iter().rev().find(|l| f(l)).copied();
    if last(|l| l.starts_with("putting them into")).is_some() {
        "Putting them in place. This needs an administrator’s password.".into()
    } else if made > 0 || last(|l| l.ends_with("files are right")).is_some() {
        "Making the icons and pictures…".into()
    } else if let Some(l) = last(|l| l.ends_with(" MB") && l.contains(" of ")) {
        format!("Downloading: {l}")
    } else {
        "Asking Apple’s server…".into()
    }
}

struct First {
    look: Look,
    to: Sender<bool>,
    pages: Vec<Page>,
    now: usize,
    layouts: &'static [(String, String)],
    /// Those that are used now, the first one first.
    used: Vec<String>,
    scroll: f64,
    typed: (String, Option<Instant>),
    fetch: Fetch,
    pressed: Option<Part>,
    over: Option<Part>,
    /// What Tab has reached. Return presses the button on the right without it.
    focus: Option<Part>,
}

impl First {
    fn new(pages: Vec<Page>, look: Look, to: Sender<bool>) -> Self {
        let used = general::sources(&panes::given("keyboard.layouts", "input:kb_layout"), &panes::given("keyboard.variants", "input:kb_variant"));
        let mut all = Self { look, to, pages, now: 0, layouts: general::layouts(), used, scroll: 0., typed: (String::new(), None), fetch: Fetch::Ask, pressed: None, over: None, focus: None };
        all.reveal(true);
        all
    }
    fn page(&self) -> Page {
        self.pages[self.now]
    }
    fn chosen(&self) -> Option<usize> {
        let first = self.used.first()?;
        self.layouts.iter().position(|l| l.0 == *first)
    }

    // ---- where everything is ----

    /// The top of the title: under the picture, or 1 under the first 63.
    fn top(&self) -> f64 {
        if self.page().symbol().is_some() { 186. } else { 64. }
    }
    /// The top of what is under the text.
    fn inside(&self) -> f64 {
        self.top() + 21. + 21. * lines(self.page().text()) + 26.
    }
    fn list(&self) -> Rect {
        rect(LEFT, self.inside(), WIDTH, 220.)
    }
    fn most(&self) -> f64 {
        (self.layouts.len() as f64 * ROW - 218.).max(0.)
    }
    /// 204 x 160 and 9 apart, as the three of the Mac; the middle one is left out here.
    fn picture(&self, dark: bool) -> Rect {
        rect(191. + if dark { 213. } else { 0. }, self.inside() + 24., 204., 160.)
    }
    fn row(&self, i: usize) -> Rect {
        rect(LEFT, self.inside() + 51. * i as f64, WIDTH, 51.)
    }
    fn go(&self) -> &'static str {
        match (self.page(), self.fetch) {
            (Page::Apple, Fetch::Ask) => "Download",
            (Page::Apple, Fetch::Failed) => "Try Again",
            _ if self.now + 1 == self.pages.len() => "Done",
            _ => "Continue",
        }
    }
    fn skip(&self) -> bool {
        self.page() == Page::Apple && matches!(self.fetch, Fetch::Ask | Fetch::Failed)
    }
    fn button(&self, part: Part) -> Rect {
        let width = |title: &str| (draw::width(title, 13., "").ceil() + 32.).max(128.);
        match part {
            Part::Back => BACK,
            Part::Skip => rect(20., LINE, width("Not Now"), 36.),
            _ => { let w = width(self.go()); rect(SIZE.0 - 20. - w, LINE, w, 36.) }
        }
    }
    fn license(&self) -> Rect {
        rect(LEFT, self.inside() + controls::label_height(TERMS, 13., "", WIDTH) + 12., draw::width("Read Apple’s license", 13., "").ceil(), 16.)
    }

    /// All that can be pressed on this page, in the order of the Tab key.
    fn parts(&self) -> Vec<(Part, Rect)> {
        let mut all = match self.page() {
            Page::Keyboard => vec![(Part::List, self.list())],
            Page::Look => vec![(Part::Dark(false), self.picture(false)), (Part::Dark(true), self.picture(true))],
            Page::Keys => (0..switches().len()).map(|i| { let r = self.row(i); (Part::Switch(i), rect(r.x + r.w - 46., r.y + 10., 36., 16.)) }).collect(),
            Page::Icons => { let r = self.row(0); vec![(Part::Glass, rect(r.x + r.w - 46., r.y + 10., 36., 16.))] }
            Page::Hyde => vec![],
            Page::Apple => vec![(Part::License, self.license())],
        };
        if self.skip() {
            all.push((Part::Skip, self.button(Part::Skip)));
        }
        all.push((Part::Go, self.button(Part::Go)));
        if self.now > 0 {
            all.push((Part::Back, BACK));
        }
        all
    }
    fn at(&self, q: (f64, f64)) -> Option<Part> {
        let part = self.parts().into_iter().find(|p| p.1.has(q))?.0;
        if part != Part::List {
            return Some(part);
        }
        let i = ((q.1 - self.list().y - 1. + self.scroll) / ROW).floor() as usize;
        (i < self.layouts.len()).then_some(Part::Row(i))
    }

    // ---- what it does ----

    /// Scrolls so far that the chosen layout can be seen.
    fn reveal(&mut self, middle: bool) {
        let y = self.chosen().unwrap_or(0) as f64 * ROW;
        self.scroll = if middle { y - 99. } else { self.scroll.clamp(y + ROW - 218., y) }.clamp(0., self.most());
    }
    /// It goes to the front, and other layouts that were there stay behind it.
    fn choose(&mut self, i: usize) {
        let new = &self.layouts[i].0;
        if self.used.first() == Some(new) {
            return;
        }
        let old = if self.used.len() > 1 { std::mem::take(&mut self.used) } else { vec![] };
        self.used = std::iter::once(new.clone()).chain(old.into_iter().filter(|l| l != new)).take(4).collect();
        let (layouts, variants) = general::halves(&self.used);
        set("keyboard.layouts", json!(layouts));
        set("keyboard.variants", json!(variants));
    }
    fn start(&mut self) {
        let Some(program) = installer() else { return self.fetch = Fetch::Failed };
        self.fetch = Fetch::Runs(Instant::now());
        let run = || -> std::io::Result<std::process::Child> {
            let said = said();
            fs::create_dir_all(said.parent().unwrap_or(&said))?;
            let out = fs::File::create(&said)?;
            // A group of its own, so that it doesn't end with this window
            Command::new(program).args(["import", "download", "--session"]).stdin(Stdio::null()).stderr(out.try_clone()?).stdout(out).process_group(0).spawn()
        };
        match run() {
            Ok(mut child) => {
                let to = self.to.clone();
                std::thread::spawn(move || to.send(child.wait().is_ok_and(|s| s.success())));
            }
            Err(e) => {
                eprintln!("liquidnix-settings: {e}");
                self.fetch = Fetch::Failed;
            }
        }
    }
    fn turn(&mut self, by: isize, wish: &mut Wish) {
        (self.focus, self.over) = (None, None);
        match self.now.checked_add_signed(by) {
            Some(n) if n < self.pages.len() => self.now = n, // at once: Setup Assistant has no animation here
            _ => wish.close = by > 0,
        }
    }
    fn act(&mut self, part: Part, wish: &mut Wish) {
        match part {
            Part::Back => self.turn(-1, wish),
            Part::Skip => self.turn(1, wish),
            Part::Go if self.skip() => self.start(),
            Part::Go => self.turn(1, wish),
            Part::Row(i) => self.choose(i),
            Part::List => {}
            Part::Dark(dark) => set("look.dark", json!(dark)),
            Part::Switch(i) => set(SWITCHES[i].0, json!(!settings::on(SWITCHES[i].0))),
            Part::Glass => set(ICONS.0, json!(!settings::on(ICONS.0))),
            Part::License => {
                if let Ok(mut child) = Command::new("xdg-open").arg(LICENSE).stdin(Stdio::null()).process_group(0).spawn() {
                    std::thread::spawn(move || child.wait());
                }
            }
        }
    }
    fn key(&mut self, key: Key, wish: &mut Wish, back: bool) {
        let step = |all: &mut Self, by: isize| {
            let i = all.chosen().unwrap_or(0).saturating_add_signed(by).min(all.layouts.len().saturating_sub(1));
            all.choose(i);
            all.reveal(false);
        };
        let letter = match &key { Key::Text(t) => Some(t.clone()), _ => None };
        match key {
            Key::Tab => {
                let all: Vec<Part> = self.parts().into_iter().map(|p| p.0).collect();
                let now = self.focus.and_then(|f| all.iter().position(|p| *p == f));
                self.focus = Some(all[match (now, back) { (None, false) => 0, (None, true) => all.len() - 1, (Some(i), false) => (i + 1) % all.len(), (Some(i), true) => (i + all.len() - 1) % all.len() }]);
            }
            Key::Return => self.act(self.focus.filter(|f| *f != Part::List).unwrap_or(Part::Go), wish),
            Key::Up if self.page() == Page::Keyboard => step(self, -1),
            Key::Down if self.page() == Page::Keyboard => step(self, 1),
            Key::Left if self.page() == Page::Look => self.act(Part::Dark(false), wish),
            Key::Right if self.page() == Page::Look => self.act(Part::Dark(true), wish),
            _ => {}
        }
        let Some(letter) = letter else { return };
        if letter == " " && (self.page() != Page::Keyboard || self.focus.is_some_and(|f| f != Part::List)) {
            if let Some(f) = self.focus {
                self.act(f, wish);
            }
        } else if self.page() == Page::Keyboard {
            if self.typed.1.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                self.typed.0.clear();
            }
            self.typed.0 += &letter.to_lowercase();
            self.typed.1 = Some(Instant::now());
            if let Some(i) = self.layouts.iter().position(|l| l.1.to_lowercase().starts_with(&self.typed.0)) {
                self.choose(i);
                self.reveal(false);
            }
        }
    }

    // ---- what it looks like ----

    fn label(&self, c: &Context, text: &str, weight: &str, y: f64, ink: draw::Rgba) {
        draw::Text::new(c, text, 17., weight, Some(WIDTH), 12).pitch(21.).show(c, LEFT, y + 16., ink);
    }
    fn box_(&self, c: &Context, r: Rect) {
        draw::fill(c, r, 12., if self.look.dark { (1., 1., 1., 0.03) } else { (0., 0., 0., 0.03) });
    }
    fn paint_list(&self, c: &Context, active: bool) {
        let (look, r) = (self.look, self.list());
        let (v, border) = if look.dark { (0.118, 0.1) } else { (1., 0.1) };
        draw::fill(c, r, 0., if look.dark { (1., 1., 1., border) } else { (0., 0., 0., border) });
        draw::fill(c, r.grown(-1.), 0., (v, v, v, 1.));
        let _ = c.save();
        c.rectangle(r.x + 1., r.y + 1., r.w - 2., r.h - 2.);
        c.clip();
        let chosen = self.chosen();
        let first = (self.scroll / ROW).floor().max(0.) as usize;
        for (i, (_, name)) in self.layouts.iter().enumerate().skip(first).take(12) {
            let y = r.y + 1. + i as f64 * ROW - self.scroll;
            let on = chosen == Some(i);
            if on {
                let grey = if look.dark { 0.275 } else { 0.863 };
                draw::fill(c, rect(r.x + 1., y, r.w - 2., ROW), 0., if active { look.chosen() } else { (grey, grey, grey, 1.) });
            }
            draw::text(c, name, 13., "", (r.x + 9., y + 15.), Some(r.w - 18.), if on && active { (1., 1., 1., 1.) } else { look.label() });
        }
        let _ = c.restore();
    }
    /// buttonImageFromImage:withHighlight: of MBAppearanceViewController: the picture 5 inside with corners of 6, a hairline of white at .1 around it, and for the
    /// chosen one a line of 5 in the accent colour behind it, 3.2 inside.
    fn paint_picture(&self, c: &Context, dark: bool, on: bool) {
        let r = self.picture(dark);
        if on {
            draw::rounded(c, r.grown(-3.2), 6.);
            draw::colour(c, self.look.accent());
            c.set_line_width(5.);
            let _ = c.stroke();
        }
        let p = r.grown(-5.);
        let _ = c.save();
        draw::rounded(c, p, 6.);
        c.clip();
        if !controls::image(c, if dark { "settings/appearance_composited_dark" } else { "settings/appearance_composited_light" }, p) {
            super::tiles::desktop(c, p, 6., dark);
        }
        let _ = c.restore();
        draw::rounded(c, p.grown(-0.5), 5.);
        draw::colour(c, (1., 1., 1., 0.1));
        c.set_line_width(0.5);
        let _ = c.stroke();
        draw::centred(c, if dark { "Dark" } else { "Light" }, 13., "", r.x + r.w / 2., r.y + r.h + 7. + 13., r.w, if on { self.look.label() } else { self.look.secondary() });
    }
    fn paint_button(&self, c: &Context, part: Part, title: &str, active: bool) {
        let (look, r) = (self.look, self.button(part));
        controls::glass(c, look, r, r.h / 2., false);
        if self.pressed == Some(part) && self.over == Some(part) {
            draw::fill(c, r, r.h / 2., look.quaternary());
        }
        let ink = if active { look.label() } else { look.secondary() };
        if part == Part::Back { symbols::menu(c, "fi-chevron-backward", r.x + r.w / 2., r.y + r.h / 2., ink) } else { draw::centred(c, title, 13., "", r.x + r.w / 2., r.y + 23., r.w - 16., ink) }
    }
}

/// How the first line and what is under the license are said, on the page about Apple's files.
const TERMS: &str = "They belong to Apple and are under Apple’s license, which allows them on Apple’s computers only. About 670 MB are downloaded, and nothing before you press Download.\n\nWithout them LiquidNix uses its own shapes and a free font. “liquidnix import” in a terminal gets them later, also out of an installer that you have.";

fn said() -> PathBuf {
    over().with_file_name("import.txt")
}
fn set(key: &str, value: serde_json::Value) {
    if let Err(e) = settings::set(key, value) {
        eprintln!("liquidnix-settings: {e}");
    }
}
fn lines(text: &str) -> f64 {
    let Ok(c) = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).and_then(|s| Context::new(&s)) else { return 2. };
    draw::Text::new(&c, text, 17., "", Some(WIDTH), 12).lines()
}
/// The pictures over the titles without Apple's, in the same place.
fn sign(c: &Context, name: &str, r: Rect, ink: draw::Rgba) {
    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
    draw::colour(c, ink);
    c.set_line_width(5.);
    c.set_line_cap(cairo::LineCap::Round);
    c.set_line_join(cairo::LineJoin::Round);
    let line = |points: &[(f64, f64)]| {
        c.new_path();
        points.iter().for_each(|p| c.line_to(x + p.0, y + p.1));
        let _ = c.stroke();
    };
    match name {
        "first-globe" => {
            for w in [1., 0.45] {
                let _ = c.save();
                c.translate(x, y);
                c.scale(w, 1.);
                c.new_path();
                c.arc(0., 0., 38., 0., std::f64::consts::TAU);
                let _ = c.restore();
                let _ = c.stroke();
            }
            line(&[(0., -38.), (0., 38.)]);
            line(&[(-38., 0.), (38., 0.)]);
        }
        "first-command" => {
            draw::rounded(c, rect(x - 14., y - 14., 28., 28.), 0.);
            let _ = c.stroke();
            for (a, b, from) in [(-1., -1., 0.), (1., -1., 0.5), (1., 1., 1.), (-1., 1., 1.5)] {
                c.new_path();
                let start = from * std::f64::consts::PI;
                c.arc_negative(x + a * 25., y + b * 25., 11., start, start - 1.5 * std::f64::consts::PI);
                let _ = c.stroke();
                line(&[(a * 14., b * 14.), (a * 25., b * 14.)]);
                line(&[(a * 14., b * 14.), (a * 14., b * 25.)]);
            }
        }
        "first-sparkles" => {
            for (a, b, s) in [(-8., 6., 30.), (24., -24., 14.)] {
                c.new_path();
                for i in 0..8 {
                    let (long, turn) = (if i % 2 == 0 { s } else { s * 0.28 }, i as f64 * std::f64::consts::FRAC_PI_4);
                    c.line_to(x + a + long * turn.cos(), y + b + long * turn.sin());
                }
                c.close_path();
                let _ = c.fill();
            }
        }
        _ => {
            line(&[(-14., -14.), (-30., -14.), (-30., 40.), (30., 40.), (30., -14.), (14., -14.)]);
            line(&[(0., -44.), (0., 20.)]);
            line(&[(-14., 6.), (0., 20.), (14., 6.)]);
        }
    }
}

impl App for First {
    type Message = bool;

    fn size(&self) -> (f64, f64) {
        SIZE
    }

    fn paint(&mut self, c: &Context, active: bool) -> Option<Duration> {
        let look = self.look;
        let v = if look.dark { 0.118 } else { 1. };
        draw::fill(c, rect(0., 0., SIZE.0, SIZE.1), 0., (v, v, v, 1.));
        let page = self.page();
        if let Some(name) = page.symbol() {
            // The middle of its line is at 111.5, its left where the text starts less the 10 of the image view
            if !symbols::large(c, name, 165., 111.5, look.accent()) {
                sign(c, name, rect(165., 64., 95., 95.), look.accent());
            }
        }
        self.label(c, page.title(), "Bold", self.top(), look.label());
        self.label(c, page.text(), "", self.top() + 21., look.secondary());
        let top = self.inside();
        match page {
            Page::Keyboard => self.paint_list(c, active),
            Page::Look => [false, true].into_iter().for_each(|d| self.paint_picture(c, d, d == look.dark)),
            page @ (Page::Keys | Page::Icons) => {
                let all = if page == Page::Keys { switches() } else { &[ICONS] };
                self.box_(c, rect(LEFT, top, WIDTH, 51. * all.len() as f64));
                for (i, (key, name, below)) in all.iter().enumerate() {
                    let r = self.row(i);
                    if i > 0 {
                        draw::fill(c, rect(r.x + 10., r.y - 1., r.w - 20., 1.), 0., look.quinary());
                    }
                    draw::text(c, name, 13., "", (r.x + 10., r.y + 22.), None, look.label());
                    draw::text(c, below, 11., "", (r.x + 10., r.y + 38.), Some(r.w - 20.), look.secondary());
                    controls::switch(c, look, (r.x + r.w - 46., r.y + 10.), settings::on(key), active);
                }
            }
            Page::Hyde => {
                self.box_(c, rect(LEFT, top, WIDTH, 36. * WAS.len() as f64));
                for (i, (name, was, id)) in WAS.iter().enumerate() {
                    let y = top + 36. * i as f64;
                    if i > 0 {
                        draw::fill(c, rect(LEFT + 10., y - 1., WIDTH - 20., 1.), 0., look.quinary());
                    }
                    draw::text(c, name, 13., "", (LEFT + 10., y + 23.), None, look.label());
                    draw::text(c, was, 13., "", (LEFT + 160., y + 23.), None, look.secondary());
                    let now = shortcuts::words(&shortcuts::key(id));
                    draw::text(c, &now, 13., "", (LEFT + WIDTH - 10. - draw::width(&now, 13., ""), y + 23.), None, look.label());
                }
            }
            Page::Apple => {
                controls::label(c, TERMS, 13., "", (LEFT, top), WIDTH, look.label());
                let at = self.license();
                draw::text(c, "Read Apple’s license", 13., "", (at.x, at.y + 13.), None, look.accent());
            }
        }
        // Spinner and message are where OnBoardingKit has them: the button on the left is away meanwhile
        let mut again = None;
        let status = match self.fetch {
            _ if page != Page::Apple => String::new(),
            Fetch::Ask => String::new(),
            Fetch::Runs(since) => {
                controls::spinner(c, look, (30., LINE + 10.), since.elapsed());
                again = Some(controls::SPIN);
                progress(&fs::read_to_string(said()).unwrap_or_default())
            }
            Fetch::Done => "They are there. Log out and in again to see them everywhere.".into(),
            Fetch::Failed => "It didn’t work. What was there before is still there.".into(),
        };
        if !status.is_empty() {
            let x = match self.fetch { Fetch::Runs(_) => 54., Fetch::Failed => 20. + self.button(Part::Skip).w + 14., _ => 30. };
            draw::text(c, &status, 13., "", (x, LINE + 23.), Some(self.button(Part::Go).x - x - 5.), look.label());
        }
        if self.skip() {
            self.paint_button(c, Part::Skip, "Not Now", active);
        }
        self.paint_button(c, Part::Go, self.go(), active);
        if self.now > 0 {
            self.paint_button(c, Part::Back, "", active);
        }
        if let Some((part, r)) = self.focus.and_then(|f| self.parts().into_iter().find(|p| p.0 == f)).filter(|_| active) {
            controls::focused(c, look, r, match part { Part::Back | Part::Go | Part::Skip => 18., Part::Switch(_) | Part::Glass => 8., Part::Dark(_) => 8., _ => 2. });
        }
        again
    }

    fn event(&mut self, event: Event<bool>, wish: &mut Wish) {
        match event {
            Event::Point(at) => {
                let new = self.at(at);
                wish.redraw = new != self.over && self.pressed.is_some();
                self.over = new;
            }
            Event::Leave => self.over = None,
            Event::Press(at, _) => {
                self.pressed = self.at(at);
                self.over = self.pressed;
                match self.pressed {
                    Some(Part::Row(i)) => self.choose(i),
                    Some(_) => {}
                    None => wish.drag = true,
                }
                wish.redraw = true;
            }
            Event::Release(at) => {
                if let Some(part) = self.pressed.take().filter(|p| self.at(at) == Some(*p)) {
                    self.act(part, wish);
                }
                wish.redraw = true;
            }
            Event::Scroll(at, by) if self.page() == Page::Keyboard && self.list().has(at) => {
                self.scroll = (self.scroll + by).clamp(0., self.most());
                wish.redraw = true;
            }
            Event::Key(k) => {
                self.key(k.key, wish, k.down & 1 != 0);
                wish.redraw = true;
            }
            Event::Look(look) => {
                self.look = look;
                wish.redraw = true;
            }
            Event::Message(worked) => {
                self.fetch = if worked { Fetch::Done } else { Fetch::Failed };
                wish.redraw = true;
            }
            Event::Close => wish.close = true,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn says_what_the_import_does() {
        assert_eq!(progress(""), "Asking Apple’s server…");
        assert_eq!(progress("Taking files out\n    38 of 386 MB\n    77 of 386 MB\n"), "Downloading: 77 of 386 MB");
        let made = "    386 of 386 MB\n  142 of 142 files are right\n    fonts: 3 files in 0 s\n";
        assert_eq!(progress(made), "Making the icons and pictures…");
        assert!(progress(&format!("{made}  putting them into /var/lib\n")).starts_with("Putting them in place"));
    }
    #[test]
    fn every_text_fits() {
        for p in [Page::Keyboard, Page::Look, Page::Keys, Page::Icons, Page::Hyde, Page::Apple] {
            let f = First { pages: vec![p], ..blank() };
            let end = match p { Page::Keyboard => f.list().y + 220., Page::Look => f.picture(true).y + 183., Page::Keys => f.row(SWITCHES.len()).y, Page::Icons => f.row(1).y, Page::Hyde => f.inside() + 216., Page::Apple => f.license().y + 16. };
            assert!(end < 537., "{p:?} ends at {end}");
        }
        for w in WAS {
            assert!(shortcuts::all().any(|s| s.id == w.2), "{} is no shortcut", w.2);
        }
    }
    fn blank() -> First {
        First { look: Look { dark: false, plain: false, scale: 1. }, to: calloop::channel::channel().0, pages: vec![], now: 0, layouts: &[], used: vec![], scroll: 0., typed: (String::new(), None), fetch: Fetch::Ask, pressed: None, over: None, focus: None }
    }
    #[test]
    fn the_first_layout_is_the_chosen_one() {
        let all: &'static [(String, String)] = Vec::leak(vec![("us".into(), "English (US)".into()), ("fr".into(), "French".into()), ("ru".into(), "Russian".into())]);
        let mut f = First { layouts: all, used: vec!["us".into(), "ru".into()], ..blank() };
        assert_eq!(f.chosen(), Some(0));
        f.used = vec!["ru".into(), "us".into()];
        assert_eq!(f.chosen(), Some(2));
    }
}
