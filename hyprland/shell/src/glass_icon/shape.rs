//! Finds an app's tile in a flat picture and says which kind it is: ISShapeDetection of IconServices (7ff814aa3c45, 7ff814aa467f).

/// Premultiplied red, green, blue and opacity, a byte each.
#[derive(Clone, PartialEq, Debug)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    pub data: Vec<[u8; 4]>,
}
impl Picture {
    pub fn new(w: i32, h: i32) -> Self {
        Self { w, h, data: vec![[0; 4]; (w * h) as usize] }
    }
    pub fn at(&self, x: i32, y: i32) -> [u8; 4] {
        self.data[(y * self.w + x) as usize]
    }
    fn opacity(&self, x: i32, y: i32) -> u8 {
        self.at(x, y)[3]
    }
    /// The colour without its opacity, and the opacity.
    fn sample(&self, x: i32, y: i32) -> ([f32; 3], f32) {
        let [r, g, b, a] = self.at(x, y);
        if a == 0 { ([0.; 3], 0.) } else { ([r, g, b].map(|v| v as f32 / a as f32), a as f32 / 255.) }
    }
    pub fn cut(&self, b: Bounds) -> Self {
        let data = (b.y..b.y + b.h).flat_map(|y| (b.x..b.x + b.w).map(move |x| self.at(x, y))).collect();
        Self { w: b.w, h: b.h, data }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Opaque enough to count as the tile's edge.
const SOLID: u8 = 0xfd;
/// The least in the middle of the tile.
const FILLED: u8 = 0xec;

/// The tile's box and the radius of its corners.
pub fn detect(p: &Picture) -> Option<(Bounds, i32)> {
    if p.w != p.h {
        return None;
    }
    let side = p.w;
    let half = side / 2;
    let first = |most: i32, at: &dyn Fn(i32) -> (i32, i32)| (0..most).find(|&i| { let (x, y) = at(i); p.opacity(x, y) >= SOLID });
    let left = first(half, &|i| (i, half))?;
    let right = side - first(half, &|i| (side - 1 - i, half))?;
    let top = first(half, &|i| (half, i))?;
    let bottom = side - first(half, &|i| (half, side - 1 - i))?;
    let b = Bounds { x: left, y: top, w: right - left, h: bottom - top };
    if !square(b.w, b.h) {
        return None;
    }
    let half = b.w.min(b.h) / 2;
    let corners = [first(half, &|i| (left + i, top + i))?, first(half, &|i| (right - 1 - i, top + i))?, first(half, &|i| (left + i, bottom - 1 - i))?, first(half, &|i| (right - 1 - i, bottom - 1 - i))?];
    let (least, most) = (corners.into_iter().min()?, corners.into_iter().max()?);
    // How far the corner is cut off along its diagonal, as the radius of a quarter circle: 2 + √2
    let radius = (most as f64 * 3.414213562373095).min(half as f64) as i32;
    let differ = ((most - least) as f64 * std::f64::consts::SQRT_2) as i32;
    if differ >= 8 || !clear_outside(p, b) || !filled(p, b, radius) {
        return None;
    }
    let (outer, inner) = ((differ + radius) as f32 + 1.75, radius as f32 - 5.25);
    let (l, r, t, u) = (left + radius, right - radius, top + radius, bottom - radius);
    let round = |x0: i32, x1: i32, y0: i32, y1: i32, cx: i32, cy: i32| {
        (y0..y1).all(|y| (x0..x1).all(|x| {
            let away = ((x as f64 + 0.5) as f32 - cx as f32).hypot((y as f64 + 0.5) as f32 - cy as f32);
            if away < inner { p.opacity(x, y) >= FILLED } else { away <= outer || p.opacity(x, y) < SOLID }
        }))
    };
    (round(left, l, top, t, l, t) && round(r, right, top, t, r, t) && round(left, l, u, bottom, l, u) && round(r, right, u, bottom, r, u)).then_some((b, radius))
}

fn square(w: i32, h: i32) -> bool {
    w.min(h) as f32 / w.max(h) as f32 >= 0.97 || (w - h).abs() <= 2
}
/// Nothing solid beside the tile, but for one pixel along its edge.
fn clear_outside(p: &Picture, b: Bounds) -> bool {
    let inside = |x: i32, y: i32| x >= b.x - 1 && x < b.x + b.w + 1 && y >= b.y - 1 && y < b.y + b.h + 1;
    (0..p.h).all(|y| (0..p.w).all(|x| inside(x, y) || p.opacity(x, y) < SOLID))
}
/// The cross between the corners, four pixels away from the edge.
fn filled(p: &Picture, b: Bounds, radius: i32) -> bool {
    let (x0, x1, y0, y1) = (b.x + 4, b.x + b.w - 4, b.y + 4, b.y + b.h - 4);
    let (l, r) = ((b.x + radius).max(x0), (b.x + b.w - radius).min(x1));
    let (t, u) = ((b.y + radius).max(y0), (b.y + b.h - radius).min(y1));
    (y0..y1).all(|y| {
        let (from, to) = if y >= t && y < u { (x0, x1) } else { (l, r) };
        (from..to).all(|x| p.opacity(x, y) >= FILLED)
    })
}

/// The radius of a tile's corner, of its side. It was .225 before macOS 26.
pub const STANDARD: f64 = 0.26;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Circle,
    TooRound,
    /// The corners are cut off further than the standard has them.
    Rounder,
    Standard,
    /// The corners reach further out, and are cut off.
    Fuller,
    TooSquare,
    Square,
    Oblong,
}
pub fn kind(w: i32, h: i32, radius: i32) -> Kind {
    if !square(w, h) {
        return Kind::Oblong;
    }
    let side = w.min(h) as f64;
    let (r, standard) = (radius as f64, (side * STANDARD) as f32);
    if r >= 0.48 * side {
        Kind::Circle
    } else if radius == 0 {
        Kind::Square
    } else if r > 0.305 * side {
        Kind::TooRound
    } else if r < 0.115 * side {
        Kind::TooSquare
    } else if (radius as f32 - standard) as f64 > 0.002 * side {
        Kind::Rounder
    } else if (standard - radius as f32) as f64 > 0.025 * side {
        Kind::Fuller
    } else {
        Kind::Standard
    }
}

/// Paints the missing corners in, from the edge outwards, until they are as full as the standard's: __outpaintCorner (7ff814acb66d).
pub fn with_corners(mut p: Picture, radius: i32, standard: i32) -> Picture {
    let (w, h) = (p.w, p.h);
    for (x0, y0, cx, cy) in [(0, 0, radius, radius), (w - radius, 0, w - radius, radius), (0, h - radius, radius, h - radius), (w - radius, h - radius, w - radius, h - radius)] {
        // When a pixel was painted. 255: not yet
        let mut when = vec![0u8; (radius * radius) as usize];
        for y in 0..radius {
            for x in 0..radius {
                let away = (((x0 + x) as f64 + 0.5) as f32 - cx as f32).hypot(((y0 + y) as f64 + 0.5) as f32 - cy as f32);
                if away >= (radius - 2) as f32 {
                    when[(y * radius + x) as usize] = 255;
                }
            }
        }
        for turn in 1..(radius - standard + 4).min(255) as u8 {
            for y in 0..radius {
                for x in 0..radius {
                    if when[(y * radius + x) as usize] != 255 {
                        continue;
                    }
                    let (mut sum, mut all, mut count) = ([0f32; 3], 0f32, 0);
                    for x in (x - 1).max(0)..=(x + 1).min(radius - 1) {
                        for y in (y - 1).max(0)..=(y + 1).min(radius - 1) {
                            let (colour, a) = p.sample(x0 + x, y0 + y);
                            if when[(y * radius + x) as usize] < turn && a >= 0.99 {
                                (0..3).for_each(|k| sum[k] += colour[k]);
                                (all, count) = (all + a, count + 1);
                            }
                        }
                    }
                    if count > 1 {
                        let n = count as f32;
                        let a = all / n;
                        p.data[((y0 + y) * w + x0 + x) as usize] = [sum[0] / n * a, sum[1] / n * a, sum[2] / n * a, a].map(byte);
                        when[(y * radius + x) as usize] = turn;
                    }
                }
            }
        }
    }
    p
}
fn byte(v: f32) -> u8 {
    (v * 255.) as u8
}

const EDGE: u8 = 1;
/// All around it is as solid, or as clear, as itself.
const EVEN: u8 = 2;

/// The picture without the grey shadow around it: __removeShadow (7ff814acba35). None: it has none, or what is around it isn't one.
pub fn without_shadow(p: &Picture) -> Option<Picture> {
    let (w, h) = (p.w, p.h);
    let solid = |x: i32, y: i32| p.opacity(x, y) >= 0xfa;
    let near = |v: i32, by: i32, end: i32| (v - by).max(0)..(v + by + 1).min(end);
    let mut kinds = vec![0u8; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let (mut some, mut all) = (false, true);
            for v in near(y, 2, h) {
                for u in near(x, 2, w).filter(|u| (u - x).abs() + (v - y).abs() < 4) {
                    some |= solid(u, v);
                    all &= solid(u, v);
                }
            }
            kinds[(y * w + x) as usize] = solid(x, y) as u8 * EDGE | if all || !some { EVEN } else { 0 };
        }
    }
    let kind = |x: i32, y: i32| kinds[(y * w + x) as usize];
    let premultiplied = |x: i32, y: i32| { let (c, a) = p.sample(x, y); c.map(|v| v * a) };

    // Its colour: everything that isn't solid and not beside something solid
    let (mut sum, mut opacities, mut most, mut count) = ([0f32; 3], 0f32, 0f32, 0);
    for y in 0..h {
        for x in 0..w {
            if kind(x, y) & 3 != EVEN {
                continue;
            }
            let (c, a) = (premultiplied(x, y), p.sample(x, y).1);
            let (high, low) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
            if high as f64 >= 0.15 || (high - low) as f64 >= 0.0196078431372549 || a as f64 >= 0.71 {
                return None;
            }
            (0..3).for_each(|k| sum[k] += c[k]);
            (opacities, most, count) = (opacities + a, most.max(a), count + 1);
        }
    }
    if count == 0 || opacities == 0. {
        return None;
    }
    let shadow = sum.map(|s| s / opacities);
    let far = |a: [f32; 3], b: [f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt() as f64;
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

    let mut out = Picture::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            if kind(x, y) & EDGE != 0 {
                out.data[i] = p.data[i];
                continue;
            }
            if kind(x, y) & EVEN != 0 {
                continue;
            }
            // The solid pixels and the shadow's that are nearest
            let (own, a) = p.sample(x, y);
            let (mut to_solid, mut to_shadow) = (i32::MAX, i32::MAX);
            let (mut colour, mut solids, mut same) = ([0f32; 3], 0, false);
            let (mut depth, mut shadows) = (0f32, 0);
            for u in near(x, 7, w) {
                for v in near(y, 7, h) {
                    let (d, k) = ((u - x).abs() + (v - y).abs(), kind(u, v));
                    if k & EDGE != 0 {
                        if d < to_solid {
                            (to_solid, colour, solids, same) = (d, [0.; 3], 0, false);
                        }
                        if d == to_solid {
                            let c = p.sample(u, v).0;
                            (0..3).for_each(|k| colour[k] += c[k]);
                            solids += 1;
                            same |= far(own, c) < 0.00784313725490196;
                        }
                    } else if k & EVEN != 0 {
                        if d < to_shadow {
                            (to_shadow, depth, shadows) = (d, 0., 0);
                        }
                        if d == to_shadow {
                            (depth, shadows) = (depth + p.sample(u, v).1, shadows + 1);
                        }
                    }
                }
            }
            if solids == 0 {
                return None;
            }
            let colour = if same { own } else { colour.map(|c| c / solids as f32) };
            // The pixel is that colour over the shadow: how strong is the shadow alone?
            let under = if far(colour, shadow) >= 1e-6 {
                let mixed = own.map(|c| c * a);
                let line: [f32; 3] = std::array::from_fn(|k| mixed[k] - colour[k] + shadow[k] - a * shadow[k]);
                let rest: [f32; 3] = std::array::from_fn(|k| mixed[k] - a * colour[k]);
                (dot(rest, line) / dot(line, line)).max(0.).min(a.min(most))
            } else if shadows > 0 {
                depth / shadows as f32
            } else {
                most
            };
            let own = (a - under) / (1. - under);
            out.data[i] = [colour[0] * own, colour[1] * own, colour[2] * own, own].map(byte);
        }
    }
    Some(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// A rounded square in the middle, as large as `size` of 512.
    pub fn tile(size: i32, radius: f64, colour: [u8; 3]) -> Picture {
        let (mut p, from) = (Picture::new(512, 512), (512 - size) / 2);
        for y in 0..512 {
            for x in 0..512 {
                let (u, v) = (x as f64 + 0.5 - 256., y as f64 + 0.5 - 256.);
                let flat = size as f64 / 2. - radius;
                let d = (u.abs() - flat).max(0.).hypot((v.abs() - flat).max(0.)) - radius;
                if x >= from && y >= from && x < from + size && y < from + size {
                    let a = if radius == 0. { 1. } else { (0.5 - d).clamp(0., 1.) };
                    p.data[(y * 512 + x) as usize] = [colour[0], colour[1], colour[2], 255].map(|c| (c as f64 * a).round() as u8);
                }
            }
        }
        p
    }

    #[test]
    fn kinds() {
        for (size, radius, wanted) in [(512, 256., Kind::Circle), (400, 160., Kind::TooRound), (400, 114., Kind::Rounder), (400, 100., Kind::Standard), (400, 60., Kind::Fuller), (400, 30., Kind::TooSquare), (512, 0., Kind::Square)] {
            let (b, r) = detect(&tile(size, radius, [9, 9, 200])).unwrap();
            assert_eq!((b.w, b.h), (size, size));
            assert!((r as f64 - radius).abs() < 8., "{r} for {radius}");
            assert_eq!(kind(b.w, b.h, r), wanted, "{radius}");
        }
    }
    #[test]
    fn other_shapes() {
        let mut hole = tile(400, 100., [9; 3]);
        hole.data[256 * 512 + 200] = [0; 4];
        assert_eq!(detect(&hole), None);
        let mut spot = tile(400, 100., [9; 3]);
        spot.data[20 * 512 + 20] = [255; 4];
        assert_eq!(detect(&spot), None);
    }
    #[test]
    fn a_shadow_goes_and_the_shape_stays() {
        let mut p = tile(300, 30., [200, 40, 40]);
        for (i, c) in p.data.iter_mut().enumerate() {
            let (x, y) = (i as i32 % 512, i as i32 / 512);
            // Black, below everything, and weaker further down
            let a = if (90..422).contains(&x) && (90..450).contains(&y) { 0.3 } else { 0. };
            let under = (a * (255 - c[3]) as f64) as u8;
            c[3] += under;
        }
        let q = without_shadow(&p).unwrap();
        assert_eq!((q.at(256, 256), q.at(95, 95), q.at(256, 440)), ([200, 40, 40, 255], [0; 4], [0; 4]));
        // A pale glow isn't a shadow
        p.data.iter_mut().filter(|c| c[3] > 0 && c[3] < 200).for_each(|c| *c = [80, 10, 10, 80]);
        assert_eq!(without_shadow(&p), None);
    }
}
