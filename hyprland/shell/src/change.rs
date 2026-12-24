//! How a symbol becomes another one or answers a click: the keyframes that macOS's renderer has for SF Symbols, for symbols of one layer.
use crate::{draw::Rgba, layout::bezier, symbols::{Symbol, Weight, weighted}};
use cairo::Context;

type Curve = (f64, f64, f64, f64);
/// From a value, in this time, along this curve, to the next one's.
type Key = (f64, f64, Curve);

const SMOOTH: Curve = (0.33, 0., 0.67, 1.);
/// The old symbol gets smaller, then the new one larger ("down up").
const LEAVES: [Key; 1] = [(1., 0.25, (0.75, 0., 0.8, 1.))];
const COMES: [Key; 1] = [(0.5, 0.25, (0.2, 0., 0.25, 1.))];
/// A line through a symbol draws itself a little too far.
const SLASH: [Key; 2] = [(0., 1. / 3., SMOOTH), (1.08, 1. / 3., SMOOTH)];
const UNSLASH: [Key; 1] = [(1., 0.25, SMOOTH)];
/// Without its line, the symbol jumps once.
const RELIEF: [Key; 3] = [(1., 0.22, (0.55, 0., 0.67, 1.)), (1.05, 0.22, (0.45, 0., 0.67, 1.)), (0.97, 0.26, (0.25, 0., 0.55, 1.))];
/// `.bounce`, upwards.
const BOUNCE: [Key; 3] = [(1., 0.2167, (0.55, 0., 0.67, 1.)), (1.25, 0.2167, (0.45, 0., 0.67, 1.)), (0.909, 0.2667, (0.25, 0., 0.55, 1.))];

fn along(keys: &[Key], end: f64, mut t: f64) -> f64 {
    for (i, (from, time, curve)) in keys.iter().enumerate() {
        if t < *time {
            let to = keys.get(i + 1).map_or(end, |k| k.0);
            return from + (to - from) * bezier(*curve, (t / time).max(0.));
        }
        t -= time;
    }
    end
}
fn time(keys: &[Key]) -> f64 {
    keys.iter().map(|k| k.1).sum()
}

pub trait Sign: Copy + PartialEq {
    /// `self` is `plain` with a line through it.
    fn is_slashed(self, plain: Self) -> bool;
}
impl Sign for Symbol {
    fn is_slashed(self, plain: Self) -> bool {
        (self, plain) == (Symbol::WifiOff, Symbol::Wifi)
    }
}

/// A symbol on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Living<S = Symbol> {
    now: S,
    /// What it was, and since when it isn't.
    old: Option<(S, f64)>,
    bounce: Option<f64>,
}
impl<S: Sign> Living<S> {
    pub fn new(now: S) -> Self {
        Self { now, old: None, bounce: None }
    }
    pub fn show(&mut self, s: S) {
        if self.now != s {
            self.old = Some((self.now, 0.));
            self.now = s;
        }
    }
    /// The same symbol with another value: nothing is replaced.
    pub fn becomes(&mut self, s: S) {
        self.now = s;
    }
    pub fn now(&self) -> S {
        self.now
    }
    pub fn bounce(&mut self) {
        self.bounce = Some(0.);
    }
    fn change(&self) -> f64 {
        match (self.old, self.now) {
            (Some((old, _)), now) if now.is_slashed(old) => time(&SLASH),
            (Some((old, _)), now) if old.is_slashed(now) => time(&RELIEF),
            _ => time(&LEAVES) + time(&COMES),
        }
    }
    pub fn step(&mut self, dt: f64) {
        let whole = self.change();
        self.old = self.old.map(|o| (o.0, o.1 + dt)).filter(|o| o.1 < whole);
        self.bounce = self.bounce.map(|t| t + dt).filter(|t| *t < time(&BOUNCE));
    }
    pub fn moving(&self) -> bool {
        self.old.is_some() || self.bounce.is_some()
    }
    /// What there is to draw: a symbol, its size, and how much of the line through it.
    fn parts(&self) -> (S, f64, Option<f64>) {
        let bounce = self.bounce.map_or(1., |t| along(&BOUNCE, 1., t));
        let (s, size, line) = match (self.old, self.now) {
            (None, s) => (s, 1., None),
            (Some((old, t)), now) if now.is_slashed(old) => (now, 1., Some(along(&SLASH, 1., t))),
            (Some((old, t)), now) if old.is_slashed(now) => (old, along(&RELIEF, 1., t), Some(along(&UNSLASH, 0., t))),
            (Some((old, t)), _) if t < time(&LEAVES) => (old, along(&LEAVES, 0.5, t), None),
            (Some((_, t)), s) => (s, along(&COMES, 1., t - time(&LEAVES)), None),
        };
        (s, size * bounce, line)
    }
    /// With its middle in the origin of `one`, which draws a symbol; `far` is about its size.
    pub fn paint(&self, c: &Context, (x, y): (f64, f64), far: f64, one: impl Fn(&Context, S)) {
        let (s, scale, line) = self.parts();
        let _ = c.save();
        c.translate(x, y);
        c.scale(scale, scale);
        let Some(line) = line else {
            one(c, s);
            let _ = c.restore();
            return;
        };
        let plain = if self.now == s { self.old.map_or(s, |o| o.0) } else { self.now };
        // The line goes from the top left to the bottom right: the symbol has it up to there, and none after that
        let at = far * (2. * line.clamp(0., 1.) - 1.);
        for (part, from, to) in [(s, -2. * far, at), (plain, at, 2. * far)] {
            let _ = c.save();
            c.rotate(std::f64::consts::FRAC_PI_4);
            c.rectangle(from, -2. * far, to - from, 4. * far);
            c.clip();
            c.rotate(-std::f64::consts::FRAC_PI_4);
            one(c, part);
            let _ = c.restore();
        }
        let _ = c.restore();
    }
}
impl Living {
    pub fn draw(&self, c: &Context, x: f64, y: f64, size: f64, weight: Weight, ink: Rgba) {
        self.paint(c, (x, y), size, |c, s| weighted(c, s, 0., 0., size, weight, ink));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_symbol_becomes_another_one() {
        let mut s = Living::new(Symbol::Play);
        s.show(Symbol::Play);
        assert!(!s.moving());
        s.show(Symbol::Pause);
        assert_eq!(s.parts(), (Symbol::Play, 1., None));
        s.step(0.2);
        let (which, size, _) = s.parts();
        assert!(which == Symbol::Play && size > 0.5 && size < 1.);
        s.step(0.0501);
        let (which, size, _) = s.parts();
        assert!(which == Symbol::Pause && size < 0.51);
        s.step(0.25);
        assert!(!s.moving() && s.parts() == (Symbol::Pause, 1., None));
    }

    #[test]
    fn wifi_gets_its_line_and_a_click_bounces() {
        let mut s = Living::new(Symbol::Wifi);
        s.show(Symbol::WifiOff);
        s.step(1. / 6.);
        assert!((s.parts().2.unwrap() - 0.54).abs() < 0.01, "half of the way to 1.08");
        s.step(0.51);
        assert!(!s.moving());
        s.bounce();
        s.step(0.21671);
        assert!((s.parts().1 - 1.25).abs() < 0.001);
        s.step(0.5);
        assert!(!s.moving());
    }
}
