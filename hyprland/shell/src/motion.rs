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

#[cfg(test)]
mod tests {
    use super::*;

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
