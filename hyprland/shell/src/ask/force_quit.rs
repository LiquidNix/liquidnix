//! "Force Quit Applications": loginwindow's panel, which ends an app that doesn't answer any more.
use crate::{apps::{self, App as Program, Icons}, controls::{self, State}, draw::{self, Look, Rect, rect}, hypr, keys::Key, settings, window::{App, Event, Wish}};
use std::{collections::BTreeSet, time::{Duration, Instant}};

pub const TITLE: &str = "Force Quit Applications";
const BAR: f64 = 32.;
const SIZE: (f64, f64) = (370., 278. + BAR);
/// The rows, inside the list's border.
const LIST: Rect = Rect { x: 21., y: 45. + BAR, w: 328., h: 172. };
const ROW: f64 = 22.;
const BUTTON: Rect = Rect { x: 262., y: 234. + BAR, w: 92., h: 28. };
const CLOSE: Rect = Rect { x: 9., y: 9., w: 14., h: 14. };
/// How often it looks which apps there are.
const AGAIN: Duration = Duration::from_millis(500);
/// The question over the window: an alert of AppKit.
const ALERT: (f64, f64) = (260., 228.);

struct Running {
    app: Program,
    windows: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Close,
    Quit,
    Row(usize),
    Yes,
    No,
}

pub struct ForceQuit {
    look: Look,
    all: Vec<Program>,
    icons: Icons,
    running: Vec<Running>,
    /// By name: the list can change under it.
    chosen: BTreeSet<String>,
    /// The last one that was clicked, for a range.
    last: String,
    seen: Instant,
    scroll: f64,
    asking: bool,
    pressed: Option<Part>,
    over: Option<Part>,
    near: bool,
    down: u32,
}

impl ForceQuit {
    pub fn new(look: Look) -> Self {
        let mut all = apps::load_apps();
        crate::games::begin(&mut all);
        let front = hypr::json("activewindow")["class"].as_str().map(|c| apps::find(&all, c).name).unwrap_or_default();
        let mut f = Self { look, all, icons: Icons::new(None), running: vec![], chosen: BTreeSet::from([front.clone()]), last: front, seen: Instant::now(), scroll: 0., asking: false, pressed: None, over: None, near: false, down: 0 };
        f.read();
        f
    }
    fn read(&mut self) {
        self.seen = Instant::now();
        let mut now: Vec<Running> = vec![];
        for c in hypr::clients().into_iter().filter(|c| c.class != "liquidnix-ask") {
            let app = apps::find(&self.all, &c.class);
            match now.iter_mut().find(|r| r.app.id == app.id) {
                Some(r) => r.windows.push(c.address),
                None => now.push(Running { app, windows: vec![c.address] }),
            }
        }
        // One that is there stays where it is
        now.sort_by_key(|n| self.running.iter().position(|r| r.app.id == n.app.id).unwrap_or(usize::MAX));
        self.running = now;
        self.chosen.retain(|n| self.running.iter().any(|r| r.app.name == *n));
        self.asking &= !self.chosen.is_empty();
        self.icons.load(self.running.iter().map(|r| r.app.icon.as_str()));
        self.scroll = self.scroll.min(self.most());
    }
    fn most(&self) -> f64 {
        (self.running.len() as f64 * ROW - LIST.h).max(0.)
    }
    fn alert(&self) -> (Rect, Rect, Rect) {
        let r = rect((SIZE.0 - ALERT.0) / 2., (SIZE.1 - ALERT.1) / 2., ALERT.0, ALERT.1);
        let button = |x: f64| rect(r.x + x, r.y + r.h - 44., 110., 28.);
        (r, button(134.), button(16.))
    }
    fn at(&self, at: (f64, f64)) -> Option<Part> {
        if self.asking {
            let (_, yes, no) = self.alert();
            return if yes.has(at) { Some(Part::Yes) } else if no.has(at) { Some(Part::No) } else { None };
        }
        let row = ((at.1 - LIST.y + self.scroll) / ROW).floor();
        if CLOSE.has(at) {
            Some(Part::Close)
        } else if BUTTON.has(at) {
            Some(Part::Quit)
        } else if LIST.has(at) && (row as usize) < self.running.len() {
            Some(Part::Row(row as usize))
        } else {
            None
        }
    }
    fn choose(&mut self, i: usize) {
        let Some(name) = self.running.get(i).map(|r| r.app.name.clone()) else { return };
        if self.down & 1 != 0 && let Some(from) = self.running.iter().position(|r| r.app.name == self.last) {
            self.chosen = self.running[from.min(i)..=from.max(i)].iter().map(|r| r.app.name.clone()).collect();
            return;
        }
        // Command, or Control as everywhere here
        if self.down & 68 != 0 {
            if !self.chosen.remove(&name) {
                self.chosen.insert(name.clone());
            }
        } else {
            self.chosen = BTreeSet::from([name.clone()]);
        }
        self.last = name;
        let y = i as f64 * ROW;
        self.scroll = self.scroll.clamp((y + ROW - LIST.h).max(0.), y.max(0.));
    }
    fn step(&mut self, by: isize) {
        let now = self.running.iter().position(|r| r.app.name == self.last).unwrap_or(0) as isize;
        self.down = 0;
        self.choose((now + by).clamp(0, self.running.len().max(1) as isize - 1) as usize);
    }
    fn quit(&mut self) {
        // Hyprland ends the program that a window belongs to; an app may have several
        for w in self.running.iter().filter(|r| self.chosen.contains(&r.app.name)).flat_map(|r| &r.windows) {
            hypr::dispatch(&format!("window.kill({{ window = \"address:{w}\" }})"));
        }
        self.asking = false;
    }
    fn act(&mut self, part: Part, wish: &mut Wish) {
        match part {
            Part::Close => wish.close = true,
            Part::Quit => self.asking = !self.chosen.is_empty(),
            Part::Yes => self.quit(),
            Part::No => self.asking = false,
            Part::Row(_) => {}
        }
    }
}

impl App for ForceQuit {
    type Message = ();

    fn size(&self) -> (f64, f64) {
        SIZE
    }

    fn paint(&mut self, c: &cairo::Context, active: bool) -> Option<Duration> {
        if self.seen.elapsed() >= AGAIN {
            self.read();
        }
        let look = self.look;
        let v = if look.dark { 0.118 } else { 1. };
        draw::fill(c, rect(0., 0., SIZE.0, SIZE.1), 0., (v, v, v, 1.));
        let held = |p: Part| self.pressed == Some(p) && self.over == Some(p);
        controls::window_buttons(c, look, controls::close_state(held(Part::Close), self.near, active));
        draw::text(c, TITLE, 13., "Bold", (84., 21.), None, match (look.dark, active) {
            (true, on) => { let v = 0.118 + if on { 0.4863 } else { 0.2549 }; (v, v, v, 1.) }
            (false, on) => (0., 0., 0., if on { 0.65 } else { 0.28 }),
        });
        const WHAT: &str = "Choose an app that no longer answers, and then click Force Quit.";
        // One line, as there; a font that is wider than the Mac's gets smaller
        let size = 13. * (334. / draw::width(WHAT, 13., "")).min(1.);
        draw::text(c, WHAT, size, "", (20., 33. + BAR), Some(338.), look.label());
        // NSBezelBorder around the list
        draw::fill(c, LIST.grown(1.), 0., look.separator());
        draw::fill(c, LIST, 0., (v, v, v, 1.));
        let _ = c.save();
        c.rectangle(LIST.x, LIST.y, LIST.w, LIST.h);
        c.clip();
        for (i, r) in self.running.iter().enumerate() {
            let y = LIST.y + i as f64 * ROW - self.scroll;
            let chosen = self.chosen.contains(&r.app.name);
            let grey = if look.dark { 0.275 } else { 0.863 };
            if chosen {
                draw::fill(c, rect(LIST.x, y, LIST.w, ROW), 0., if active { look.chosen() } else { (grey, grey, grey, 1.) });
            }
            draw::image(c, self.icons.get(&r.app.icon), rect(29., y + 3., 16., 16.), 1.);
            draw::text(c, &r.app.name, 13., "", (49., y + 16.), Some(290.), if chosen && active { (1., 1., 1., 1.) } else { look.label() });
        }
        let _ = c.restore();
        if settings::on("keys.on") {
            controls::label(c, "You can open this window by pressing Meta-Option-Escape.", 10., "", (20., 234. + BAR), 234., look.label());
        }
        controls::button(c, look, BUTTON, "Force Quit", State { off: self.chosen.is_empty(), pressed: held(Part::Quit), default: true }, active);
        if self.asking {
            draw::fill(c, rect(0., 0., SIZE.0, SIZE.1), 0., (0., 0., 0., 0.2));
            let (r, yes, no) = self.alert();
            let v = if look.dark { 0.157 } else { 0.98 };
            draw::shadow(c, r, 26., 12., 6., 0.3);
            draw::fill(c, r, 26., (v, v, v, 1.));
            let mut names = self.running.iter().filter(|r| self.chosen.contains(&r.app.name));
            if let Some(first) = names.next() {
                draw::image(c, self.icons.get(&first.app.icon), rect(r.x + 20., r.y + 20., 64., 64.), 1.);
                let title = if names.next().is_some() { format!("Do you want to force the {} selected apps to quit?", self.chosen.len()) } else { format!("Do you want to force “{}” to quit?", first.app.name) };
                let h = controls::label(c, &title, 13., "Bold", (r.x + 20., r.y + 100.), r.w - 40., look.label());
                controls::label(c, "You will lose any unsaved changes.", 13., "", (r.x + 20., r.y + 110. + h), r.w - 40., look.label());
            }
            for (b, name, part) in [(yes, "Force Quit", Part::Yes), (no, "Cancel", Part::No)] {
                controls::capsule(c, look, b, name, part == Part::Yes, held(part));
            }
        }
        Some(AGAIN)
    }

    fn event(&mut self, event: Event<()>, wish: &mut Wish) {
        match event {
            Event::Point(at) => {
                let new = (self.at(at), rect(9., 9., 60., 14.).has(at));
                wish.redraw = new != (self.over, self.near);
                (self.over, self.near) = new;
            }
            Event::Leave => {
                (self.over, self.near) = (None, false);
                wish.redraw = true;
            }
            Event::Press(at, clicks) => {
                self.pressed = self.at(at);
                match self.pressed {
                    Some(Part::Row(i)) => {
                        self.choose(i);
                        self.asking = clicks == 2;
                    }
                    None => wish.drag = at.1 < BAR,
                    _ => {}
                }
                wish.redraw = true;
            }
            Event::Release(at) => {
                if let Some(part) = self.pressed.take().filter(|p| self.at(at) == Some(*p)) {
                    self.act(part, wish);
                }
                wish.redraw = true;
            }
            Event::Scroll(at, by) if LIST.has(at) => {
                self.scroll = (self.scroll + by).clamp(0., self.most());
                wish.redraw = true;
            }
            Event::Key(k) => {
                self.down = k.down;
                match k.key {
                    Key::Up => self.step(-1),
                    Key::Down => self.step(1),
                    Key::Return => self.act(if self.asking { Part::Yes } else { Part::Quit }, wish),
                    Key::Escape => self.act(if self.asking { Part::No } else { Part::Close }, wish),
                    _ => {}
                }
                wish.redraw = true;
            }
            Event::Look(look) => self.look = look,
            Event::Close => wish.close = true,
            _ => {}
        }
    }
}
