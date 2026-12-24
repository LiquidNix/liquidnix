//! Something that goes from one value to another in a fixed time, on one of Core Animation's curves.
use std::time::{Duration, Instant};

type Points = (f64, f64, f64, f64);
/// kCAMediaTimingFunctionDefault, which is what an animation has that names no other.
const DEFAULT: Points = (0.25, 0.1, 0.25, 1.);
/// kCAMediaTimingFunctionEaseOut: rows of a table that come and go.
pub const OUT: Points = (0., 0., 0.58, 1.);
/// kCAMediaTimingFunctionEaseInEaseOut.
#[allow(dead_code)]
pub const IN_OUT: Points = (0.42, 0., 0.58, 1.);

fn curve((x1, y1, x2, y2): Points, t: f64) -> f64 {
    let at = |s: f64, a: f64, b: f64| 3. * (1. - s) * (1. - s) * s * a + 3. * (1. - s) * s * s * b + s * s * s;
    let (mut low, mut high) = (0., 1.);
    for _ in 0..30 {
        let s = (low + high) / 2.;
        if at(s, x1, x2) < t { low = s } else { high = s }
    }
    at(low, y1, y2)
}

#[derive(Clone, Copy, Debug)]
pub struct Ease {
    from: f64,
    pub to: f64,
    since: Option<Instant>,
    time: f64,
    points: Points,
}
impl Ease {
    pub fn new(at: f64) -> Self {
        Self { from: at, to: at, since: None, time: 0., points: DEFAULT }
    }
    /// The same on another curve, from now on.
    #[allow(dead_code)]
    pub fn on(self, points: Points) -> Self {
        Self { points, ..self }
    }
    /// One that goes from 0 to 1 now.
    pub fn begin(time: f64, points: Points) -> Self {
        Self { from: 0., to: 1., since: Some(Instant::now()), time, points }
    }
    /// From where it is now.
    pub fn go(&mut self, to: f64, time: f64) {
        if to != self.to {
            *self = Self { from: self.now(), to, since: Some(Instant::now()), time, ..*self };
        }
    }
    pub fn now(&self) -> f64 {
        self.after(self.since.map_or(f64::MAX, |s| s.elapsed().as_secs_f64()))
    }
    fn after(&self, t: f64) -> f64 {
        if t >= self.time { self.to } else { self.from + (self.to - self.from) * curve(self.points, t / self.time) }
    }
    pub fn moves(&self) -> bool {
        self.since.is_some_and(|s| s.elapsed().as_secs_f64() < self.time)
    }
    /// The time until the next picture, while it moves.
    pub fn next(&self) -> Option<Duration> {
        self.moves().then_some(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_and_turns_round() {
        let mut e = Ease::new(0.);
        assert!(!e.moves() && e.now() == 0.);
        e.go(1., 0.5);
        // cubic-bezier(.25, .1, .25, 1) halfway
        assert!((e.after(0.25) - 0.8024).abs() < 1e-3 && e.after(0.5) == 1. && e.moves(), "{}", e.after(0.25));
        e.go(0., 0.5);
        assert!(e.from < 0.1 && e.to == 0.);
    }
}
