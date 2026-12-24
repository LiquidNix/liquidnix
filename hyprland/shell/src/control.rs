//! Control Center: modules on a grid of 64 pt cells with 12 pt between them, each its own glass. Its text is white in both appearances.
//! Every number is read from the ControlCenter program or is what Apple's SwiftUI makes of its views.
use crate::{change::Living, draw::{self, Look, Rect, Rgba, rect}, Action, menu::Item, motion::{Grip, Spring}, overlay::{Recipe, Scene}, symbols::{Symbol, Weight, symbol, weighted}, system::Status};
use cairo::Context;
use std::{f64::consts::TAU, time::Instant};

const CELL: f64 = 64.;
const GAP: f64 = 12.;
const EDGE: f64 = 14.;
const WIDTH: f64 = 4. * CELL + 3. * GAP;
/// Control Center goes away in this time, linearly (MenuFadeCoordinator, 0x100242332).
pub const FADE: f64 = 0.238;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Wifi,
    WifiList,
    Bluetooth,
    BluetoothList,
    Focus,
    Night,
    Dark,
    Capture,
    Previous,
    PlayPause,
    Next,
    Media,
    Brightness,
    Volume,
    Output,
    /// The button below the modules.
    Edit,
}
impl Part {
    /// What is lit under the pointer: these belong to a module.
    fn module(self) -> Part {
        match self { Part::WifiList => Part::Wifi, Part::BluetoothList => Part::Bluetooth, Part::Output => Part::Volume, p => p }
    }
    /// The list that opens when the button of a module is held.
    fn held(self) -> Option<Part> {
        match self { Part::Wifi => Some(Part::WifiList), Part::Bluetooth => Some(Part::BluetoothList), _ => None }
    }
    /// A round button that lights up itself, and not the module it is in.
    fn is_round(self) -> bool {
        matches!(self, Part::Wifi | Part::Bluetooth | Part::Previous | Part::PlayPause | Part::Next | Part::Edit)
    }
    pub fn is_slider(self) -> bool {
        matches!(self, Part::Brightness | Part::Volume)
    }
}

struct Module {
    part: Part,
    area: Rect,
    radius: f64,
}

/// The modules that make sense on this computer, in reading order.
fn modules(s: &Status, size: (f64, f64), top: f64) -> Vec<Module> {
    let (x0, y0) = (size.0 - EDGE - WIDTH, top + GAP);
    let cell = |col: f64, row: f64, w: f64, h: f64, radius: f64, part: Part| {
        let span = |n: f64| n * CELL + (n - 1.) * GAP;
        Module { part, area: rect(x0 + col * (CELL + GAP), y0 + row * (CELL + GAP), span(w), span(h)), radius }
    };
    let mut m = vec![];
    if s.wifi.is_some() {
        m.push(cell(0., 0., 2., 1., 32., Part::Wifi));
    }
    if s.bluetooth.is_some() {
        m.push(cell(0., 1., 2., 1., 32., Part::Bluetooth));
    }
    m.push(cell(2., 0., 2., 2., 32., Part::Media));
    m.push(cell(0., 2., 1., 1., 32., Part::Dark));
    m.push(cell(1., 2., 1., 1., 32., Part::Capture));
    m.push(cell(2., 2., 2., 1., 32., Part::Focus));
    let mut row = 3.;
    if s.brightness.is_some() {
        m.push(cell(0., row, 4., 1., 24., Part::Brightness));
        row += 1.;
    }
    if s.volume.is_some() {
        m.push(cell(0., row, 4., 1., 24., Part::Volume));
        row += 1.;
    }
    if s.night.is_some() {
        m.push(cell(0., row, 1., 1., 32., Part::Night));
    }
    m
}

const WHITE: Rgba = (1., 1., 1., 1.);
/// `.secondary` on white.
const DIM: Rgba = (1., 1., 1., 0.5);
/// Behind the symbol of something that is off.
const OFF: Rgba = (1., 1., 1., 0.25);
const BLUE: Rgba = (0., 122. / 255., 1., 1.);

/// The knob of a small slider. Its middle moves over the track without the last half knob at each end.
const KNOB: (f64, f64) = (18., 14.);

/// Track of a slider module. Sound's is shorter, for the button at its end.
fn track(part: Part, area: Rect) -> Rect {
    let (from, to) = if part == Part::Volume { (34., 215.) } else { (36., 255.) };
    rect(area.x + from, area.y + 40., to - from, 4.)
}

pub fn value_at(part: Part, area: Rect, x: f64) -> f64 {
    let t = track(part, area);
    ((x - t.x - KNOB.0 / 2.) / (t.w - KNOB.0)).clamp(0., 1.)
}

/// Edit Controls: 24 high with 10 beside its text, in the middle of the 40 below the modules (0x1003c6222).
fn edit(area: Rect) -> Rect {
    let w = 86.;
    rect(area.x + (WIDTH - w) / 2., area.y + area.h + GAP + 6. - 4., w, 24.)
}

pub fn hit(s: &Status, size: (f64, f64), top: f64, at: (f64, f64)) -> Option<(Part, Rect)> {
    let all = modules(s, size, top);
    let button = edit(all.iter().map(|m| m.area).reduce(Rect::union)?);
    if button.has(at) {
        return Some((Part::Edit, button));
    }
    let m = all.into_iter().find(|m| m.area.has(at))?;
    let (x, y) = (at.0 - m.area.x, at.1 - m.area.y);
    let part = match m.part {
        Part::Wifi if x > 56. => Part::WifiList,
        Part::Bluetooth if x > 56. => Part::BluetoothList,
        Part::Volume if x > 248. || y < 28. => Part::Output,
        Part::Media if y > 90. => {
            if x < 52. { Part::Previous } else if x < 88. { Part::PlayPause } else { Part::Next }
        }
        p => p,
    };
    Some((part, m.area))
}

/// `Animation.interpolatingSpring(duration: 0.25, bounce: -0.027)`, which brings the modules in (0x100212f67).
fn appear(s: &mut Spring, target: f64) {
    let omega = TAU / 0.25;
    s.physical(target, 1., omega * omega, 2. * omega / (1. - 0.027));
}

/// Control Center while it is open: what moves in it.
pub struct Panel {
    /// All modules, from 0 to 1.
    shown: Spring,
    /// How much each switch is on.
    on: Vec<(Part, Spring)>,
    /// Where each slider's knob is.
    values: Vec<(Part, Spring)>,
    /// The knob that was last held, and how much it is.
    held: (Part, Grip),
    dragging: bool,
    /// The module that has opened into its list.
    opened: Option<Opened>,
    /// The light over each module: 0, half of it under the pointer, 1 while it is pressed.
    light: Vec<(Part, Spring)>,
    /// The arrows of the modules that open.
    arrows: Vec<(Part, Spring)>,
    symbols: Vec<(Part, Living)>,
    over: Option<Part>,
    pressed: Option<Press>,
    drawn: Option<Instant>,
}

/// A button that is down. It does its work when it is let go over it.
#[derive(Clone, Copy)]
struct Press {
    part: Part,
    area: Rect,
    from: (f64, f64),
    /// The pointer is still on it.
    on: bool,
    /// It can still open its module: the pointer hasn't gone away from where it was pressed.
    still: bool,
}

/// A module on its way to its list and back. BentoBoxCoordinatorView goes through phases for it: the frame goes from the module's to the list's with
/// `spring(response: 0.33, dampingFraction: 1)` while the other modules vanish (0x10026ddc9, 0x100270a45); what is in the list is there from the moment that has
/// settled (0x100270ad4), and gone when the way back begins (0x100270c67).
struct Opened {
    part: Part,
    items: Vec<Item>,
    /// The row under the pointer.
    over: Option<usize>,
    /// The row that is down.
    down: Option<usize>,
    /// How far it is scrolled.
    scroll: f64,
    /// 0: the module, 1: the list.
    grown: Spring,
}
impl Opened {
    /// `logicallyComplete` of a spring is after its response.
    fn there(&self) -> bool {
        self.grown.target == 1. && self.grown.x > 0.985
    }
}

/// What a click in an open list means.
pub enum Click {
    Switch(Part),
    /// The row's action, and whether a window comes for it, which the panel would cover.
    Row(Action, bool),
    Nothing,
}

/// Which place each row has, below the list's top, and whether it has a symbol.
fn rows(items: &[Item]) -> (Vec<(f64, f64, bool)>, f64) {
    // ModuleStack: 5 around it and between its parts (0x10052bddd). The header is 32 high (0x1005589fc)
    let (mut y, mut plain) = (5. + 32., false);
    let places = items.iter().enumerate().map(|(i, item)| {
        // A line between two parts has 5 above and below it; a row is its symbol of 26 with 4 above and below (0x10055376a)
        let (h, symbol) = if i == 0 { (0., false) } else if item.is_line() { (11., false) } else if item.is_heading() { (22., false) } else if plain { (30., false) } else { (34., true) };
        plain = if item.is_line() { true } else { plain && !item.is_heading() };
        y += h;
        (y - h, h, symbol)
    });
    let places = places.collect();
    (places, y + 5.)
}

impl Panel {
    pub fn open(&mut self, part: Part, items: Vec<Item>) {
        let mut grown = Spring::new(0.);
        grown.response(1., 0.33, 1.);
        self.opened = Some(Opened { part, items, over: None, down: None, scroll: 0., grown });
    }
    /// Back to the modules. False if no list is open.
    pub fn back(&mut self) -> bool {
        let Some(o) = self.opened.as_mut().filter(|o| o.grown.target == 1.) else { return false };
        o.grown.response(0., 0.33, 1.);
        true
    }
    pub fn is_open(&self) -> bool {
        self.opened.is_some()
    }
    pub fn replace(&mut self, part: Part, items: Vec<Item>) {
        if let Some(o) = self.opened.as_mut().filter(|o| o.part == part) {
            o.items = items;
        }
    }
    /// As high as what is in it, or as there is room: a ScrollView without a bar for it (0x10053af4c).
    fn list(&self, size: (f64, f64), top: f64) -> Option<(&Opened, Rect)> {
        let o = self.opened.as_ref()?;
        Some((o, rect(size.0 - EDGE - WIDTH, top + GAP, WIDTH, rows(&o.items).1.min(size.1 - top - 2. * GAP))))
    }
    /// All of it, which begins above when it is scrolled.
    fn whole(o: &Opened, a: Rect) -> Rect {
        let h = rows(&o.items).1;
        rect(a.x, a.y - o.scroll.min(h - a.h).max(0.), a.w, h)
    }
    /// False if there is nothing to scroll.
    pub fn scroll_by(&mut self, by: f64, size: (f64, f64), top: f64, at: (f64, f64)) -> bool {
        let Some((o, a)) = self.list(size, top).filter(|(o, a)| o.there() && a.has(at)) else { return false };
        let to = (a.y - Self::whole(o, a).y + by).clamp(0., rows(&o.items).1 - a.h);
        let moved = self.opened.as_mut().is_some_and(|o| std::mem::replace(&mut o.scroll, to) != to);
        moved | self.point(size, top, at)
    }
    /// The row that a key chose is all there.
    pub fn reveal(&mut self, size: (f64, f64), top: f64) {
        let Some((o, a)) = self.list(size, top) else { return };
        let (Some(i), all) = (o.over, rows(&o.items)) else { return };
        let (y, h, _) = all.0[i];
        let to = o.scroll.min(y - 5.).max(y + h + 5. - a.h).clamp(0., all.1 - a.h);
        self.opened.as_mut().into_iter().for_each(|o| o.scroll = to);
    }
    fn row(&self, size: (f64, f64), top: f64, at: (f64, f64)) -> Option<usize> {
        let (o, a) = self.list(size, top).filter(|(o, a)| o.there() && a.has(at))?;
        let a = Self::whole(o, a);
        rows(&o.items).0.iter().position(|r| at.1 >= a.y + r.0 && at.1 < a.y + r.0 + r.1).filter(|i| o.items[*i].action.is_some())
    }
    /// True if another row is under the pointer now.
    pub fn point(&mut self, size: (f64, f64), top: f64, at: (f64, f64)) -> bool {
        self.over = None;
        let over = self.row(size, top, at);
        self.opened.as_mut().is_some_and(|o| std::mem::replace(&mut o.over, over) != over)
    }
    /// The same over the modules. `None`: the pointer has left.
    pub fn point_modules(&mut self, s: &Status, size: (f64, f64), top: f64, at: Option<(f64, f64)>) -> bool {
        let part = at.and_then(|at| hit(s, size, top, at)).map(|h| h.0);
        let before = (self.over, self.pressed.map(|p| p.on));
        self.over = part;
        if let Some(p) = &mut self.pressed {
            p.on = part == Some(p.part);
            // onLongPressGesture's distance is 10 (0x10014a9ac)
            p.still &= p.on && at.is_some_and(|at| (at.0 - p.from.0).hypot(at.1 - p.from.1) <= 10.);
        }
        before != (self.over, self.pressed.map(|p| p.on))
    }
    /// A button goes down. True if it opens its module when it is held for `HOLD`.
    pub fn press(&mut self, part: Part, area: Rect, at: (f64, f64)) -> bool {
        self.pressed = Some(Press { part, area, from: at, on: true, still: true });
        part.held().is_some()
    }
    /// It is up again: what it does, if the pointer is still on it.
    pub fn let_go(&mut self) -> Option<(Part, Rect)> {
        self.pressed.take().filter(|p| p.on).map(|p| (p.part, p.area))
    }
    /// The list of a button that was held long enough.
    pub fn held_long(&mut self) -> Option<Part> {
        let list = self.pressed.filter(|p| p.still)?.part.held()?;
        self.pressed = None;
        Some(list)
    }
    /// A row or the switch of an open list goes down. False next to the list.
    pub fn press_row(&mut self, size: (f64, f64), top: f64, at: (f64, f64)) -> bool {
        self.point(size, top, at);
        if !self.list(size, top).is_some_and(|l| l.1.has(at)) {
            return false;
        }
        let row = self.row(size, top, at).unwrap_or(0);
        self.opened.as_mut().is_some_and(|o| { o.down = Some(row); true })
    }
    /// It is up again, over the same one.
    pub fn let_go_row(&mut self, size: (f64, f64), top: f64, at: (f64, f64)) -> Option<Click> {
        let down = self.opened.as_mut()?.down.take()?;
        if self.row(size, top, at).unwrap_or(0) == down { self.click(size, top, at) } else { None }
    }
    pub fn bounce(&mut self, part: Part) {
        self.symbols.iter_mut().filter(|s| s.0 == part).for_each(|s| s.1.bounce());
    }
    /// How a symbol looks now, on its way to `s`.
    fn symbol(&mut self, part: Part, s: Symbol, dt: f64) -> Living {
        let i = self.symbols.iter().position(|x| x.0 == part).unwrap_or_else(|| {
            self.symbols.push((part, Living::new(s)));
            self.symbols.len() - 1
        });
        let living = &mut self.symbols[i].1;
        living.step(dt);
        living.show(s);
        *living
    }
    /// The light over a module, and how much its arrow is there (0x10022fe73, 0x1003695c8).
    fn lit(&mut self, module: Part, dt: f64) -> (f64, f64) {
        let over = self.pressed.is_none_or(|p| p.on) && self.over.is_some_and(|p| p.module() == module) && self.opened.is_none();
        let down = self.pressed.is_some_and(|p| p.on && p.part.module() == module && !p.part.is_round() && !p.part.is_slider());
        let light = if matches!(module, Part::Brightness | Part::Media) { 0. } else if down { 1. } else if over && !self.over.is_some_and(Part::is_round) { HOVER } else { 0. };
        let mut go = |all: fn(&mut Self) -> &mut Vec<(Part, Spring)>, target: f64, response: f64, fraction: f64| {
            let all = all(self);
            let i = all.iter().position(|x| x.0 == module).unwrap_or_else(|| {
                all.push((module, Spring::new(0.)));
                all.len() - 1
            });
            let s = &mut all[i].1;
            if s.target != target {
                s.response(target, response, fraction);
            }
            s.step(dt);
            s.rest();
            s.x.clamp(0., 1.)
        };
        // A press has the default animation, the pointer one of its own (0x100230da2)
        let fraction = if light == 1. { 1. } else { 0.85 };
        let opens = matches!(module, Part::Wifi | Part::Bluetooth | Part::Volume);
        (go(|p| &mut p.light, light, 0.5, fraction), go(|p| &mut p.arrows, (over && opens) as u8 as f64, 0.33, 0.825))
    }
    /// The arrows go through an open list, Return chooses.
    pub fn key(&mut self, key: &crate::keys::Key) -> Option<Click> {
        use crate::keys::Key;
        let o = self.opened.as_mut().filter(|o| o.there())?;
        let can = |i: &usize| o.items[*i].action.is_some();
        match key {
            Key::Down => o.over = (o.over.map_or(0, |i| i + 1)..o.items.len()).find(can).or(o.over),
            Key::Up => o.over = (0..o.over.unwrap_or(o.items.len())).rev().find(can).or(o.over),
            Key::Return => return self.choose(),
            _ => return None,
        }
        Some(Click::Nothing)
    }
    fn choose(&mut self) -> Option<Click> {
        let o = self.opened.as_mut()?;
        let (i, output) = (o.over?, o.part == Part::Output);
        let action = o.items[i].action.clone()?;
        if output {
            o.items.iter_mut().enumerate().for_each(|(n, item)| item.checked = n == i);
        }
        let window = !matches!(&action, Action::Shell(c) if !c.contains("liquidnix-"));
        Some(Click::Row(action, window))
    }
    /// None: next to the list.
    pub fn click(&mut self, size: (f64, f64), top: f64, at: (f64, f64)) -> Option<Click> {
        let (o, a) = self.list(size, top).filter(|(_, a)| a.has(at))?;
        if o.there() && has_switch(o.part) && header_switch(Self::whole(o, a)).grown(4.).has(at) {
            return Some(Click::Switch(if o.part == Part::WifiList { Part::Wifi } else { Part::Bluetooth }));
        }
        self.point(size, top, at);
        Some(self.choose().unwrap_or(Click::Nothing))
    }
    pub fn new() -> Self {
        let mut shown = Spring::new(0.);
        appear(&mut shown, 1.);
        Self { shown, on: vec![], values: vec![], held: (Part::Volume, Grip::new()), dragging: false, opened: None, light: vec![], arrows: vec![], symbols: vec![], over: None, pressed: None, drawn: None }
    }
    pub fn hold(&mut self, part: Part) {
        if self.held.0 != part {
            self.held = (part, Grip::new());
        }
        self.held.1.hold();
        self.dragging = true;
    }
    pub fn release(&mut self) {
        self.held.1.release();
        self.dragging = false;
    }
    /// How much a switch is on now, on its way to `on`.
    fn switch(&mut self, part: Part, on: bool, dt: f64) -> f64 {
        let target = on as u8 as f64;
        let Some((_, s)) = self.on.iter_mut().find(|s| s.0 == part) else {
            self.on.push((part, Spring::new(target)));
            return target;
        };
        if s.target != target {
            // A module that is one switch gets its white background with a spring of its own.
            let (response, fraction) = if matches!(part, Part::Dark | Part::Night) { (0.2, 1.) } else { (0.33, 0.825) };
            s.response(target, response, fraction);
        }
        s.step(dt);
        s.rest();
        s.x.clamp(0., 1.)
    }
    /// Under the pointer the knob follows at once. A change from elsewhere moves it.
    fn value(&mut self, part: Part, value: f64, dt: f64) -> f64 {
        let follows = self.dragging && self.held.0 == part;
        let Some((_, s)) = self.values.iter_mut().find(|s| s.0 == part) else {
            self.values.push((part, Spring::new(value)));
            return value;
        };
        if follows {
            *s = Spring::new(value);
        } else if s.target != value {
            s.response(value, 0.5, 0.85);
        }
        s.step(dt);
        s.rest();
        s.x
    }
    fn moving(&self) -> bool {
        !self.shown.settled() || !self.held.1.settled() || self.opened.as_ref().is_some_and(|o| !o.grown.settled()) || self.symbols.iter().any(|s| s.1.moving()) || self.on.iter().chain(&self.values).chain(&self.light).chain(&self.arrows).any(|s| !s.1.settled())
    }
}

/// `.quinary` under the pointer is this much of `.quaternary`, which a press has.
const HOVER: f64 = 0.047 / 0.098;
/// How long a round button is held until its module opens.
pub const HOLD: f64 = 0.5;

/// Also says whether it still moves.
pub fn scene(p: &mut Panel, s: &Status, focus: bool, look: Look, size: (f64, f64), top: f64) -> Result<(Scene, bool), cairo::Error> {
    let now = Instant::now();
    let dt = p.drawn.map_or(0., |t| (now - t).as_secs_f64());
    p.shown.step(dt);
    p.shown.rest();
    p.held.1.step(dt);
    if let Some(o) = &mut p.opened {
        o.grown.step(dt);
        o.grown.rest();
    }
    if p.opened.as_ref().is_some_and(|o| o.grown.target == 0. && o.grown.settled()) {
        p.opened = None;
    }
    let grown = p.opened.as_ref().map_or(0., |o| o.grown.x.clamp(0., 1.));
    let list = p.list(size, top).map(|l| l.1);
    let modules = modules(s, size, top);
    let area = modules.iter().map(|m| m.area).reduce(Rect::union).unwrap_or_default();
    // The box around the grid: 308 wide, 6 above the first row and 40 below the last one with its gap (0x10026a8eb, 0x1003bd764).
    let shade = rect(area.x - 8., area.y - 6., WIDTH + 16., area.h + GAP + 40.);
    let (mut scene, c) = Scene::new(look, list.map_or(area, |l| area.union(l)).union(edit(area)).grown(6.))?;
    // All of it comes from a hundredth larger than it is, around its middle, while it appears (0x10026ed7c, 0x1002201c1).
    let shown = p.shown.x.clamp(0., 1.);
    scene.alpha = shown;
    let scale = 1. + 0.01 * (1. - p.shown.x);
    let middle = (shade.x + shade.w / 2., shade.y + shade.h / 2.);
    let place = |r: Rect| rect(middle.0 + (r.x - middle.0) * scale, middle.1 + (r.y - middle.1) * scale, r.w * scale, r.h * scale);
    c.translate(middle.0, middle.1);
    c.scale(scale, scale);
    c.translate(-middle.0, -middle.1);
    scene.glass(&c, place(shade), 0., Recipe::Shade);
    c.push_group();
    for m in modules.iter().filter(|_| grown < 1.) {
        // The one that opens keeps its glass, which is the list's then
        if !p.opened.as_ref().is_some_and(|o| home(o.part) == m.part) {
            scene.glass_at(&c, place(m.area), m.radius * scale, Recipe::ControlCenter, 1. - grown);
        }
        let a = m.area;
        let (light, arrow) = p.lit(m.part, dt);
        if light > 0. {
            let q = look.quaternary();
            draw::fill(&c, a, m.radius, (q.0, q.1, q.2, q.3 * light));
        }
        if arrow > 0. {
            // 14 from the top and the right (0x10036a0c3); its picture is 9.6 by 13.2
            weighted(&c, Symbol::Chevron, a.x + a.w - 14. - 4.8, a.y + 14. + 6.6, 12., Weight::Semibold, (1., 1., 1., DIM.3 * arrow));
        }
        let down = p.pressed.filter(|x| x.on).map(|x| x.part);
        let held = if p.held.0 == m.part { Some(p.held.1) } else { None };
        let mut grip = |r: Option<Rect>| if let (Some(r), Some(h)) = (r, held) { scene.knob(place(r), h.glass()) };
        let named = |x: &Option<(bool, String)>| x.clone().unwrap_or_default();
        match m.part {
            Part::Wifi => {
                let (on, name) = named(&s.wifi);
                wide(&c, a, p.symbol(m.part, if on { Symbol::Wifi } else { Symbol::WifiOff }, dt), BLUE, down == Some(m.part), p.switch(m.part, on, dt), "Wi-Fi", if !on { "Off" } else if name.is_empty() { "Not Connected" } else { &name });
            }
            Part::Bluetooth => {
                let (on, name) = named(&s.bluetooth);
                wide(&c, a, Living::new(Symbol::Bluetooth), BLUE, down == Some(m.part), p.switch(m.part, on, dt), "Bluetooth", if !on { "Off" } else if name.is_empty() { "On" } else { &name });
            }
            Part::Focus => wide(&c, a, Living::new(Symbol::Moon), (116. / 255., 131. / 255., 1., 1.), false, p.switch(m.part, focus, dt), "Focus", if focus { "Do Not Disturb" } else { "" }),
            Part::Dark => small(&c, a, Symbol::Contrast, p.switch(m.part, look.dark, dt)),
            Part::Night => small(&c, a, Symbol::Night, p.switch(m.part, s.night == Some(true), dt)),
            Part::Capture => small(&c, a, Symbol::Capture, 0.),
            Part::Media => media(&c, a, s, p, down, look, dt),
            Part::Brightness => {
                grip(slider(&c, a, track(m.part, a), "Display", (Symbol::SunMin, 23.), p.value(m.part, s.brightness.unwrap_or(1.), dt), held, look));
                weighted(&c, Symbol::Sun, a.x + 268.5, a.y + 42.5, 12., Weight::MediumLarge, WHITE);
            }
            Part::Volume => {
                let (v, muted) = s.volume.unwrap_or_default();
                grip(slider(&c, a, track(m.part, a), "Sound", (Symbol::Speaker(if muted { -1 } else { 0 }), 22.), p.value(m.part, if muted { 0. } else { v }, dt), held, look));
                weighted(&c, Symbol::Speaker(3), a.x + 231.5, a.y + 42., 12., Weight::MediumLarge, WHITE);
                draw::circle(&c, a.x + 265., a.y + 42., 13., OFF);
                symbol(&c, Symbol::Output, a.x + 265., a.y + 42., 14., WHITE);
            }
            _ => {}
        }
    }
    if grown < 1. {
        let b = edit(area);
        scene.glass_at(&c, place(b), b.h / 2. * scale, Recipe::ControlCenter, 1. - grown);
        if p.pressed.is_some_and(|x| x.on && x.part == Part::Edit) {
            draw::fill(&c, b, b.h / 2., look.quaternary());
        }
        draw::centred(&c, "Edit Controls", 12., "", b.x + b.w / 2., b.y + 16., b.w, DIM);
    }
    c.pop_group_to_source()?;
    c.paint_with_alpha(1. - grown)?;
    if let (Some(to), Some(o)) = (list, &p.opened) {
        let from = modules.iter().find(|m| m.part == home(o.part)).map_or((to, 24.), |m| (m.area, m.radius));
        let way = |a: f64, b: f64| a + (b - a) * grown;
        let a = rect(way(from.0.x, to.x), way(from.0.y, to.y), way(from.0.w, to.w), way(from.0.h, to.h));
        scene.glass(&c, place(a), way(from.1, 24.), Recipe::ControlCenter);
        if o.there() {
            let on = if o.part == Part::WifiList { s.wifi.as_ref().is_some_and(|w| w.0) } else { s.bluetooth.as_ref().is_some_and(|b| b.0) };
            let (part, items, over, down, all) = (o.part, o.items.clone(), o.over, o.down, Panel::whole(o, to));
            let on = if has_switch(part) { Some(p.switch(home(part), on, dt)) } else { None };
            c.save()?;
            if all.h > to.h {
                draw::rounded(&c, to, 24.);
                c.clip();
            }
            inside(&c, all, part, &items, (over, down), on, look);
            c.restore()?;
        }
    }
    let moving = p.moving();
    p.drawn = moving.then_some(now);
    Ok((scene, moving))
}

/// The module that a list comes from.
fn home(list: Part) -> Part {
    match list { Part::WifiList => Part::Wifi, Part::BluetoothList => Part::Bluetooth, _ => Part::Volume }
}
fn has_switch(list: Part) -> bool {
    list != Part::Output
}
fn header_switch(a: Rect) -> Rect {
    rect(a.x + a.w - 14. - 36., a.y + 5. + 8., 36., 16.)
}

/// ModuleStack with its header, its rows of a symbol and a name, and its lines (0x1005575df, 0x1005478ff, 0x10053bd4a).
fn inside(c: &Context, a: Rect, part: Part, items: &[Item], (over, down): (Option<usize>, Option<usize>), on: Option<f64>, look: Look) {
    for (i, (item, (y, h, symbol))) in items.iter().zip(rows(items).0).enumerate() {
        let y = a.y + y;
        if i == 0 {
            draw::text(c, &item.label, 13., "Semi-Bold", (a.x + 14., a.y + 5. + 20.5), Some(a.w - 80.), WHITE);
            if let Some(on) = on {
                let t = header_switch(a);
                draw::fill(c, t, t.h / 2., mix(look.track(), look.accent(), on));
                let knob = rect(t.x + 1. + 13. * on, t.y + 1., 21., 14.);
                draw::fill(c, knob, 7., WHITE);
            }
        } else if item.is_line() {
            draw::line(c, a.x + 14., y + 5., a.w - 28., (1., 1., 1., 0.1));
        } else if item.is_heading() {
            draw::text(c, &item.label, 11., "Semi-Bold", (a.x + 14., y + 15.), Some(a.w - 28.), DIM);
        } else {
            if over == Some(i) {
                let r = rect(a.x + 5., y, a.w - 10., h);
                draw::fill(c, r, h / 2., look.quaternary());
            }
            if symbol {
                let middle = (a.x + 14. + 13., y + h / 2.);
                draw::circle(c, middle.0, middle.1, 13., if item.checked { look.accent() } else { OFF });
                let s = match part { Part::WifiList => Symbol::Wifi, Part::BluetoothList => Symbol::Bluetooth, _ => Symbol::Speaker(2) };
                weighted(c, s, middle.0, middle.1, 13., Weight::Medium, WHITE);
            }
            let left = if symbol { 14. + 34. } else { 14. };
            // What is in a row that is down has an opacity of .8 (0x10054fdfb)
            let ink = (1., 1., 1., if down == Some(i) && over == down { 0.8 } else { 1. });
            draw::text(c, &item.label, 13., "", (a.x + left, y + h / 2. + 4.5), Some(a.w - left - 14.), ink);
        }
    }
}

/// SwiftUI's way from one colour to another: `Color.Resolved` is linear light and an opacity.
fn mix(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let light = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let code = |v: f64| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
    let one = |a: f64, b: f64| code(light(a) + (light(b) - light(a)) * t);
    (one(a.0, b.0), one(a.1, b.1), one(a.2, b.2), a.3 + (b.3 - a.3) * t)
}

fn wide(c: &Context, a: Rect, s: Living, tint: Rgba, down: bool, on: f64, title: &str, detail: &str) {
    let middle = (a.x + 32., a.y + 32.);
    draw::circle(c, middle.0, middle.1, 18., mix(OFF, WHITE, on));
    if down {
        // A tenth of black over what is on, of white over what is off
        draw::circle(c, middle.0, middle.1, 18., mix((1., 1., 1., 0.1), (0., 0., 0., 0.1), on));
    }
    s.draw(c, middle.0, middle.1, 17., Weight::Medium, mix(WHITE, tint, on));
    let y = a.y + if detail.is_empty() { 37. } else { 29. };
    draw::text(c, title, 12., "Semi-Bold", (a.x + 55., y), Some(a.w - 65.), WHITE);
    if !detail.is_empty() {
        draw::text(c, detail, 11., "", (a.x + 55., a.y + 45.), Some(a.w - 65.), DIM);
    }
}

fn small(c: &Context, a: Rect, s: Symbol, on: f64) {
    let middle = (a.x + a.w / 2., a.y + a.h / 2.);
    if on > 0. {
        draw::circle(c, middle.0, middle.1, a.w / 2., (1., 1., 1., on));
    }
    weighted(c, s, middle.0, middle.1, 22., Weight::Semibold, mix(WHITE, (0., 0., 0., 1.), on));
}

fn slider(c: &Context, a: Rect, t: Rect, title: &str, left: (Symbol, f64), value: f64, held: Option<Grip>, look: Look) -> Option<Rect> {
    draw::text(c, title, 12., "Semi-Bold", (a.x + 16., a.y + 23.), Some(a.w - 60.), WHITE);
    weighted(c, left.0, a.x + left.1, a.y + 42., 12., Weight::MediumLarge, WHITE);
    bar(c, t, value, look.track(), WHITE);
    // MacLinearSliderKnob in DesignLibrary, 0x7ffc0a5aefc0.
    let knob = rect(t.x + value.clamp(0., 1.) * (t.w - KNOB.0), t.y + t.h / 2. - KNOB.1 / 2., KNOB.0, KNOB.1);
    // It grows by a quarter while it is held (0x7ffc0a59f430).
    let (grown, glass) = held.map_or((0., 0.), |h| (h.x(), if look.plain { 0. } else { h.glass() }));
    let knob = rect(knob.x - knob.w * grown / 8., knob.y - knob.h * grown / 8., knob.w * (1. + grown / 4.), knob.h * (1. + grown / 4.));
    // Its white part goes while the glass comes
    if glass < 1. {
        draw::shadow(c, knob, knob.h / 2., 12., 3., 0.1 * (1. - glass));
        draw::shadow(c, knob, knob.h / 2., 2., 1., 0.1 * (1. - glass));
        draw::fill(c, knob, knob.h / 2., (1., 1., 1., (1. - glass) * if look.dark { 0.85 } else { 1. }));
    }
    (glass > 0.).then_some(knob)
}

/// A track and its part up to the middle of the knob.
pub fn bar(c: &Context, t: Rect, value: f64, track: Rgba, ink: Rgba) {
    draw::fill(c, t, t.h / 2., track);
    if value > 0. {
        draw::fill(c, rect(t.x, t.y, KNOB.0 / 2. + (t.w - KNOB.0) * value.min(1.), t.h), t.h / 2., ink);
    }
}

fn media(c: &Context, a: Rect, s: &Status, p: &mut Panel, down: Option<Part>, look: Look, dt: f64) {
    let (title, artist) = s.media.as_ref().map_or(("Not Playing", ""), |m| (&m.title, &m.artist));
    draw::fill(c, rect(a.x + 14., a.y + 14., 40., 40.), 10., OFF);
    symbol(c, Symbol::Note, a.x + 34., a.y + 34., 18., DIM);
    let y = a.y + if artist.is_empty() { 84. } else { 74. };
    draw::text(c, title, 12., "Semi-Bold", (a.x + 14., y), Some(a.w - 26.), WHITE);
    draw::text(c, artist, 11., "", (a.x + 14., a.y + 89.), Some(a.w - 26.), DIM);
    let ink = if s.media.is_some() { WHITE } else { DIM };
    let playing = s.media.as_ref().is_some_and(|m| m.playing);
    // The middle one has 22, those beside it 15 (0x1001ecdc1)
    for (part, sign, x, size) in [(Part::Previous, Symbol::Previous, 34., 15.), (Part::PlayPause, if playing { Symbol::Pause } else { Symbol::Play }, 70., 22.), (Part::Next, Symbol::Next, 106., 15.)] {
        if down == Some(part) && s.media.is_some() {
            draw::circle(c, a.x + x, a.y + 111., 15., look.quaternary());
        }
        p.symbol(part, sign, dt).draw(c, a.x + x, a.y + 111., size, Weight::Semibold, ink);
    }
}

/// What the slider that appears after a key press shows.
pub fn level(s: &Status, brightness: bool) -> f64 {
    match (brightness, s.volume.unwrap_or_default()) {
        (true, _) => s.brightness.unwrap_or(1.),
        (_, (_, true)) => 0.,
        (_, (v, _)) => v,
    }
}

/// The volume or brightness, shown for a moment after a key press: SystemBannerSliderView, 10 below the menu bar and centred on Control Center's
/// button. `shown` goes from 0 to 1; it grows from nine tenths, from its top.
/// `at`: the value the slider shows on its way to the real one.
pub fn hud(s: &Status, brightness: bool, at: f64, look: Look, size: (f64, f64), top: f64, shown: f64) -> Result<Scene, cairo::Error> {
    let a = rect(size.0 - 58. - WIDTH, top + 10., WIDTH, CELL);
    let (mut scene, c) = Scene::new(look, a)?;
    scene.alpha = shown.clamp(0., 1.);
    let scale = 0.9 + 0.1 * shown;
    scene.glass(&c, rect(a.x + a.w / 2. * (1. - scale), a.y, a.w * scale, a.h * scale), 24. * scale, Recipe::ControlCenter);
    c.translate(a.x + a.w / 2., a.y);
    c.scale(scale, scale);
    c.translate(-a.x - a.w / 2., -a.y);
    // Its symbols have the slider's own font, unlike those in Control Center.
    let value = at;
    let (title, left, right, from, to) = if brightness {
        ("Display", (Symbol::SunMin, 21.5), (Symbol::Sun, 270.), 33., 258.)
    } else {
        let (_, muted) = s.volume.unwrap_or_default();
        let title = if s.output.is_empty() { "Sound" } else { &s.output };
        (title, (Symbol::Speaker(if muted { -1 } else { 0 }), 20.5), (Symbol::Speaker(3), 267.5), 31., 253.)
    };
    draw::text(&c, title, 12., "Semi-Bold", (a.x + 16., a.y + 23.), Some(a.w - 32.), WHITE);
    weighted(&c, left.0, a.x + left.1, a.y + 42.5, 10., Weight::Large, WHITE);
    weighted(&c, right.0, a.x + right.1, a.y + 42.5, 10., Weight::Large, WHITE);
    let t = rect(a.x + from, a.y + 39., to - from, 4.);
    draw::fill(&c, t, 2., look.track());
    // The fill goes to the mark of the value, the last one to the end.
    let mark = |v: f64| 5. + v * (t.w - 10.);
    if value > 0. {
        draw::fill(&c, rect(t.x, t.y, if value >= 1. { t.w } else { mark(value).round() }, t.h), 2., WHITE);
    }
    for i in 0..17 {
        draw::fill(&c, rect(t.x + (mark(i as f64 / 16.) - 1.).round(), t.y + 7., 2., 2.), 1., (1., 1., 1., 0.247));
    }
    Ok(scene)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves() {
        let mut p = Panel::new();
        // k = (2π / 0.25)², c = 2 √k / 0.973, from rest: worked out by hand from the equation.
        let (k, a): (f64, f64) = ((TAU / 0.25).powi(2), TAU / 0.25 / 0.973);
        let d = (a * a - k).sqrt();
        p.shown.step(0.1);
        let exact = 1. - (-a * 0.1).exp() * ((d * 0.1).cosh() + a / d * (d * 0.1).sinh());
        assert!((p.shown.x - exact).abs() < 1e-9 && exact > 0.6 && exact < 0.75, "{exact}");
        assert_eq!(p.switch(Part::Wifi, true, 0.1), 1., "nothing moves when it opens");
        let off = p.switch(Part::Wifi, false, 0.1);
        assert!(off > 0. && off < 1. && p.moving());
        assert_eq!(p.value(Part::Volume, 0.2, 0.1), 0.2);
        p.hold(Part::Volume);
        assert_eq!(p.value(Part::Volume, 0.7, 0.01), 0.7, "the knob is where the pointer is");
        p.release();
        let v = p.value(Part::Volume, 0.2, 0.1);
        assert!(v < 0.7 && v > 0.2, "{v}");
        assert!((mix(WHITE, BLUE, 1.).2 - 1.).abs() < 1e-9 && mix(WHITE, BLUE, 1.).0 == 0.);
    }

    #[test]
    fn a_list_opens_and_goes_back() {
        let (size, top) = ((1920., 1080.), 30.);
        let mut p = Panel::new();
        let item = |n: &str| Item::new(n, Action::Shell("pactl".into()));
        p.open(Part::Output, vec![Item::heading("Output"), item("a").checked(true), item("b"), Item::line(), item("Settings")]);
        let a = p.list(size, top).unwrap().1;
        assert_eq!((a.w, a.h), (292., 5. + 32. + 34. * 2. + 11. + 30. + 5.));
        let second = (a.x + 60., a.y + 37. + 34. + 5.);
        assert!(!p.point(size, top, second), "nothing is in it before it has grown");
        p.opened.as_mut().unwrap().grown.step(0.45);
        assert!(p.point(size, top, second));
        assert!(matches!(p.click(size, top, second), Some(Click::Row(_, false))));
        assert_eq!(p.opened.as_ref().unwrap().items.iter().map(|i| i.checked).collect::<Vec<_>>(), [false, false, true, false, false]);
        assert!(p.click(size, top, (a.x - 20., a.y)).is_none());
        // On a lower display it scrolls
        let (low, at) = ((1920., 150.), (a.x + 60., a.y + 70.));
        assert_eq!(p.list(low, top).unwrap().1.h, 96.);
        assert!(p.scroll_by(1000., low, top, at) && !p.scroll_by(10., low, top, at));
        assert_eq!(p.opened.as_ref().unwrap().over, Some(4), "the last row came under the pointer");
        p.key(&crate::keys::Key::Up);
        p.reveal(low, top);
        assert_eq!(p.opened.as_ref().unwrap().scroll, 151. - 96., "that row can be seen already");
        p.key(&crate::keys::Key::Up);
        p.reveal(low, top);
        assert_eq!(p.opened.as_ref().unwrap().scroll, 37. - 5.);
        assert!(p.scroll_by(10., size, top, at) && !p.scroll_by(10., size, top, at), "here all of it is there");
        assert_eq!(p.opened.as_ref().unwrap().scroll, 0.);
        assert!(p.back() && !p.back() && !p.opened.as_ref().unwrap().there());
    }

    #[test]
    fn a_button_works_when_it_is_let_go() {
        let s = Status { wifi: Some((true, "x".into())), volume: Some((0.5, false)), ..Default::default() };
        let (size, top) = ((1920., 1080.), 30.);
        let (circle, name) = ((1920. - 14. - 292. + 32., 74.), (1920. - 14. - 292. + 100., 74.));
        let mut p = Panel::new();
        assert!(p.point_modules(&s, size, top, Some(name)) && !p.point_modules(&s, size, top, Some(name)));
        for _ in 0..200 { p.lit(Part::Wifi, 0.01); }
        assert_eq!(p.lit(Part::Wifi, 0.01), (HOVER, 1.));
        let (part, area) = hit(&s, size, top, circle).unwrap();
        assert!(p.press(part, area, circle), "holding it opens the list");
        p.point_modules(&s, size, top, Some((circle.0 + 8., circle.1)));
        assert!(p.pressed.unwrap().still);
        assert_eq!(p.held_long(), Some(Part::WifiList));
        assert_eq!(p.let_go(), None, "and then it isn't a click");
        p.press(part, area, circle);
        p.point_modules(&s, size, top, Some(name));
        assert!(p.held_long().is_none() && p.let_go().is_none(), "the pointer went away");
        p.press(part, area, circle);
        assert_eq!(p.let_go().unwrap().0, Part::Wifi);
        let all = modules(&s, size, top).iter().map(|m| m.area).reduce(Rect::union).unwrap();
        let b = edit(all);
        assert_eq!(hit(&s, size, top, (b.x + 5., b.y + 5.)).unwrap().0, Part::Edit);
    }

    #[test]
    fn grid() {
        let s = Status { wifi: Some((true, "x".into())), bluetooth: Some((false, String::new())), volume: Some((0.5, false)), brightness: Some(1.), night: Some(false), ..Default::default() };
        let m = modules(&s, (1920., 1080.), 30.);
        assert_eq!(m[0].area, rect(1920. - 14. - 292., 42., 140., 64.));
        for (i, a) in m.iter().enumerate() {
            for b in &m[i + 1..] {
                assert!(!a.area.grown(5.).has((b.area.x + 1., b.area.y + 1.)), "{:?} and {:?} overlap", a.part, b.part);
            }
        }
        let volume = m.iter().find(|m| m.part == Part::Volume).expect("volume").area;
        assert_eq!(value_at(Part::Volume, volume, volume.x + 124.5), 0.5);
        assert_eq!(hit(&s, (1920., 1080.), 30., (10., 10.)), None);
    }
}
