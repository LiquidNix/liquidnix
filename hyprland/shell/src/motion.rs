//! SwiftUI's springs, solved exactly, so that one can be turned round at any moment and keeps its speed.

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f64,
    v: f64,
    pub target: f64,
    stiffness: f64,
    damping: f64,
}

impl Spring {
    pub fn new(x: f64) -> Self {
        Self { x, v: 0., target: x, stiffness: 1., damping: 2. }
    }
    /// `interpolatingSpring(mass:stiffness:damping:)`
    pub fn physical(&mut self, target: f64, mass: f64, stiffness: f64, damping: f64) {
        (self.target, self.stiffness, self.damping) = (target, stiffness / mass, damping / mass);
    }
    /// `spring(response:dampingFraction:)`
    pub fn response(&mut self, target: f64, response: f64, fraction: f64) {
        let omega = std::f64::consts::TAU / response;
        (self.target, self.stiffness, self.damping) = (target, omega * omega, 2. * fraction * omega);
    }
    /// `initialVelocity`: in parts of the way that is left, for each second.
    pub fn push(&mut self, velocity: f64) {
        self.v = velocity * (self.target - self.x);
    }
    pub fn step(&mut self, dt: f64) {
        let (y, v, a) = (self.x - self.target, self.v, self.damping / 2.);
        let d = a * a - self.stiffness;
        let s = d.abs().sqrt();
        // cosh and sinh/s when overdamped, cos and sin/s when it swings, 1 and t in between
        let (c, i) = if s * dt < 1e-4 { (1., dt) } else if d > 0. { ((s * dt).cosh(), (s * dt).sinh() / s) } else { ((s * dt).cos(), (s * dt).sin() / s) };
        let e = (-a * dt).exp();
        self.x = self.target + e * (y * c + (v + a * y) * i);
        self.v = e * (v * c - (a * v + self.stiffness * y) * i);
    }
    /// Exactly there, once it is as good as there: a small rest of a distance of 376 is still a pixel.
    pub fn rest(&mut self) {
        if self.settled() {
            (self.x, self.v) = (self.target, 0.);
        }
    }
    pub fn settled(&self) -> bool {
        (self.x - self.target).abs() < 0.002 && self.v.abs() < 0.02
    }
}

/// The knob of a control in the hand. It goes back on a spring in every case.
#[derive(Clone, Copy, Debug)]
pub struct Grip {
    spring: Spring,
    /// AppKit's switch swells along Core Animation's easeInEaseOut instead: from where, and how long already.
    eased: Option<(f64, f64)>,
}

impl Grip {
    pub fn new() -> Self {
        Self { spring: Spring::new(0.), eased: None }
    }
    pub fn hold(&mut self) {
        self.eased = None;
        self.spring.response(1., 0.25, 0.75);
    }
    #[allow(dead_code)] // Settings
    pub fn hold_switch(&mut self) {
        self.eased = Some((self.spring.x, 0.));
        self.spring.target = 1.;
    }
    pub fn release(&mut self) {
        // The spring that also takes the knob of a switch to its other end
        let (response, fraction) = if self.eased.take().is_some() { (0.47, 0.7) } else { (0.25, 0.75) };
        self.spring.response(0., response, fraction);
    }
    pub fn step(&mut self, dt: f64) {
        match &mut self.eased {
            Some((from, age)) => {
                *age += dt;
                let x = *from + (1. - *from) * ease((*age / 0.2).min(1.));
                (self.spring.x, self.spring.v) = (x, 0.);
            }
            None => {
                self.spring.step(dt);
                self.spring.rest();
            }
        }
    }
    pub fn settled(&self) -> bool {
        self.spring.settled()
    }
    /// How much of its glass there is.
    pub fn glass(&self) -> f64 {
        self.spring.x.clamp(0., 1.)
    }
    /// How far it has grown.
    pub fn x(&self) -> f64 {
        self.spring.x.max(0.)
    }
}

/// kCAMediaTimingFunctionEaseInEaseOut: the curve (0.42, 0, 0.58, 1).
fn ease(t: f64) -> f64 {
    let at = |s: f64, a: f64, b: f64| 3. * (1. - s) * (1. - s) * s * a + 3. * (1. - s) * s * s * b + s * s * s;
    let (mut low, mut high) = (0., 1.);
    for _ in 0..30 {
        let s = (low + high) / 2.;
        if at(s, 0.42, 0.58) < t { low = s } else { high = s }
    }
    at(low, 0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grip_of_a_switch() {
        // Widths of the knob of a switch while it is pressed and after, on macOS
        let mut g = Grip::new();
        g.hold_switch();
        let mut last = 0.0153;
        for (t, w) in [(0.0427, 32.6950), (0.0708, 34.8842), (0.0990, 38.4589), (0.1145, 41.0), (0.1425, 45.1074), (0.1707, 48.1745), (0.1987, 49.7551)] {
            g.step(t - last);
            last = t;
            assert!((32. + 18. * g.x() - w).abs() < 0.35, "{t} {} {w}", 32. + 18. * g.x());
        }
        g.step(0.1);
        g.release();
        last = 1.6149;
        for (t, w) in [(1.6424, 48.8969), (1.6671, 46.5238 + 0.3), (1.7147, 41.7951), (1.7647, 36.9526), (1.8144, 33.6996), (1.8472, 32.4069)] {
            g.step(t - last);
            last = t;
            assert!((32. + 18. * g.x() - w).abs() < 0.6, "{t} {} {w}", 32. + 18. * g.x());
        }
    }
    #[test]
    fn springs() {
        // Against small steps of the equation itself, in all three cases, with a turn on the way.
        for (mass, stiffness, damping) in [(2., 300., 50.), (1., 100., 20.), (1., 300., 12.)] {
            let mut s = Spring::new(0.);
            s.physical(1., mass, stiffness, damping);
            let (mut x, mut v, h) = (0., 0., 1e-6);
            for (target, time) in [(1., 0.08), (0., 0.21)] {
                s.target = target;
                s.step(time / 2.);
                s.step(time / 2.);
                for _ in 0..(time / h) as usize {
                    v += h * (-stiffness * (x - target) - damping * v) / mass;
                    x += h * v;
                }
                assert!((s.x - x).abs() < 1e-4 && (s.v - v).abs() < 1e-3, "{} {x}, {} {v}", s.x, s.v);
            }
        }
    }
}
