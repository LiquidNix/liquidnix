//! Control Center: modules on a grid of 64 pt cells with 12 pt between them, each its own glass. Its text is white in both appearances.
//! Every number is read from the ControlCenter program or is what Apple's SwiftUI makes of its views.
use crate::{draw::{self, Look, Rect, Rgba, rect}, motion::Spring, overlay::{Recipe, Scene}, symbols::{Symbol, Weight, symbol, weighted}, system::Status};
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

pub fn hit(s: &Status, size: (f64, f64), top: f64, at: (f64, f64)) -> Option<(Part, Rect)> {
    let m = modules(s, size, top).into_iter().find(|m| m.area.has(at))?;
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
    held: (Part, Spring),
    dragging: bool,
    drawn: Option<Instant>,
}

impl Panel {
    pub fn new() -> Self {
        let mut shown = Spring::new(0.);
        appear(&mut shown, 1.);
        Self { shown, on: vec![], values: vec![], held: (Part::Volume, Spring::new(0.)), dragging: false, drawn: None }
    }
    pub fn hold(&mut self, part: Part) {
        if self.held.0 != part {
            self.held = (part, Spring::new(0.));
        }
        self.held.1.response(1., 0.25, 0.75);
        self.dragging = true;
    }
    pub fn release(&mut self) {
        self.held.1.response(0., 0.25, 0.75);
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
        !self.shown.settled() || !self.held.1.settled() || self.on.iter().chain(&self.values).any(|s| !s.1.settled())
    }
}

/// Also says whether it still moves.
pub fn scene(p: &mut Panel, s: &Status, focus: bool, look: Look, size: (f64, f64), top: f64) -> Result<(Scene, bool), cairo::Error> {
    let now = Instant::now();
    let dt = p.drawn.map_or(0., |t| (now - t).as_secs_f64());
    p.shown.step(dt);
    p.shown.rest();
    p.held.1.step(dt);
    p.held.1.rest();
    let modules = modules(s, size, top);
    let area = modules.iter().map(|m| m.area).reduce(Rect::union).unwrap_or_default();
    // The box around the grid: 308 wide, 6 above the first row and 40 below the last one with its gap (0x10026a8eb, 0x1003bd764).
    let shade = rect(area.x - 8., area.y - 6., WIDTH + 16., area.h + GAP + 40.);
    let (mut scene, c) = Scene::new(look, area.grown(6.))?;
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
    for m in &modules {
        scene.glass(&c, place(m.area), m.radius * scale, Recipe::ControlCenter);
        let a = m.area;
        let held = if p.held.0 == m.part { p.held.1.x } else { 0. };
        let named = |x: &Option<(bool, String)>| x.clone().unwrap_or_default();
        match m.part {
            Part::Wifi => {
                let (on, name) = named(&s.wifi);
                wide(&c, a, if on { Symbol::Wifi } else { Symbol::WifiOff }, p.switch(m.part, on, dt), "Wi-Fi", if !on { "Off" } else if name.is_empty() { "Not Connected" } else { &name });
            }
            Part::Bluetooth => {
                let (on, name) = named(&s.bluetooth);
                wide(&c, a, Symbol::Bluetooth, p.switch(m.part, on, dt), "Bluetooth", if !on { "Off" } else if name.is_empty() { "On" } else { &name });
            }
            Part::Focus => wide(&c, a, Symbol::Moon, p.switch(m.part, focus, dt), "Focus", if focus { "Do Not Disturb" } else { "" }),
            Part::Dark => small(&c, a, Symbol::Contrast, p.switch(m.part, look.dark, dt)),
            Part::Night => small(&c, a, Symbol::Night, p.switch(m.part, s.night == Some(true), dt)),
            Part::Capture => small(&c, a, Symbol::Capture, 0.),
            Part::Media => media(&c, a, s),
            Part::Brightness => {
                slider(&c, a, track(m.part, a), "Display", (Symbol::SunMin, 23.), p.value(m.part, s.brightness.unwrap_or(1.), dt), held, look);
                weighted(&c, Symbol::Sun, a.x + 268.5, a.y + 42.5, 12., Weight::MediumLarge, WHITE);
            }
            Part::Volume => {
                let (v, muted) = s.volume.unwrap_or_default();
                slider(&c, a, track(m.part, a), "Sound", (Symbol::Speaker(if muted { -1 } else { 0 }), 22.), p.value(m.part, if muted { 0. } else { v }, dt), held, look);
                weighted(&c, Symbol::Speaker(3), a.x + 231.5, a.y + 42., 12., Weight::MediumLarge, WHITE);
                draw::circle(&c, a.x + 265., a.y + 42., 13., OFF);
                symbol(&c, Symbol::Output, a.x + 265., a.y + 42., 14., WHITE);
            }
            _ => {}
        }
    }
    let moving = p.moving();
    p.drawn = moving.then_some(now);
    Ok((scene, moving))
}

/// SwiftUI's way from one colour to another: `Color.Resolved` is linear light and an opacity.
fn mix(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let light = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let code = |v: f64| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
    let one = |a: f64, b: f64| code(light(a) + (light(b) - light(a)) * t);
    (one(a.0, b.0), one(a.1, b.1), one(a.2, b.2), a.3 + (b.3 - a.3) * t)
}

fn wide(c: &Context, a: Rect, s: Symbol, on: f64, title: &str, detail: &str) {
    let middle = (a.x + 32., a.y + 32.);
    draw::circle(c, middle.0, middle.1, 18., mix(OFF, WHITE, on));
    let tint = if s == Symbol::Moon { (116. / 255., 131. / 255., 1., 1.) } else { BLUE };
    weighted(c, s, middle.0, middle.1, 17., Weight::Medium, mix(WHITE, tint, on));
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

fn slider(c: &Context, a: Rect, t: Rect, title: &str, left: (Symbol, f64), value: f64, held: f64, look: Look) {
    draw::text(c, title, 12., "Semi-Bold", (a.x + 16., a.y + 23.), Some(a.w - 60.), WHITE);
    weighted(c, left.0, a.x + left.1, a.y + 42., 12., Weight::MediumLarge, WHITE);
    bar(c, t, value, look.track(), WHITE);
    // MacLinearSliderKnob in DesignLibrary, 0x7ffc0a5aefc0.
    let knob = rect(t.x + value.clamp(0., 1.) * (t.w - KNOB.0), t.y + t.h / 2. - KNOB.1 / 2., KNOB.0, KNOB.1);
    // It grows by a quarter while it is held (0x7ffc0a59f430).
    let knob = rect(knob.x - knob.w * held / 8., knob.y - knob.h * held / 8., knob.w * (1. + held / 4.), knob.h * (1. + held / 4.));
    draw::shadow(c, knob, knob.h / 2., 12., 3., 0.1);
    draw::shadow(c, knob, knob.h / 2., 2., 1., 0.1);
    draw::fill(c, knob, knob.h / 2., (1., 1., 1., if look.dark { 0.85 } else { 1. }));
}

/// A track and its part up to the middle of the knob.
pub fn bar(c: &Context, t: Rect, value: f64, track: Rgba, ink: Rgba) {
    draw::fill(c, t, t.h / 2., track);
    if value > 0. {
        draw::fill(c, rect(t.x, t.y, KNOB.0 / 2. + (t.w - KNOB.0) * value.min(1.), t.h), t.h / 2., ink);
    }
}

fn media(c: &Context, a: Rect, s: &Status) {
    let (title, artist) = s.media.as_ref().map_or(("Not Playing", ""), |m| (&m.title, &m.artist));
    draw::fill(c, rect(a.x + 14., a.y + 14., 40., 40.), 10., OFF);
    symbol(c, Symbol::Note, a.x + 34., a.y + 34., 18., DIM);
    let y = a.y + if artist.is_empty() { 84. } else { 74. };
    draw::text(c, title, 12., "Semi-Bold", (a.x + 14., y), Some(a.w - 26.), WHITE);
    draw::text(c, artist, 11., "", (a.x + 14., a.y + 89.), Some(a.w - 26.), DIM);
    let ink = if s.media.is_some() { WHITE } else { DIM };
    let playing = s.media.as_ref().is_some_and(|m| m.playing);
    symbol(c, Symbol::Previous, a.x + 34., a.y + 112., 17., ink);
    symbol(c, if playing { Symbol::Pause } else { Symbol::Play }, a.x + 70., a.y + 112., 26., ink);
    symbol(c, Symbol::Next, a.x + 106., a.y + 112., 17., ink);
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
