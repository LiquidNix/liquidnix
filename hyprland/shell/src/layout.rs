//! Dock geometry: the rules of the Dock of macOS 26.7.4, read from its program.
//! A test at the bottom checks it against an older version in Python, where that is there.
use crate::draw::Rect;
use std::f64::consts::PI;

pub const SEPARATOR: f64 = 0.45;
const FISH_TILES: f64 = 3.;
const SCREEN_GAP: f64 = 5.;
/// DockBar::moveSpeed: how long the others take to make room for an icon.
pub const MOVE: f64 = 0.27;
/// DockBar::dropSpeed: how long an icon takes to its place.
pub const DROP: f64 = 0.35;

/// The edge of the screen the Dock is at. Everything below is worked out for the lower one: `along` it, and down to it. For the others macOS uses the same
/// numbers along the height below the menu bar (0x10002e17a, 0x10002ec27).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Bottom,
    Left,
    Right,
}

impl Side {
    pub fn named(name: &str) -> Self {
        match name { "left" => Self::Left, "right" => Self::Right, _ => Self::Bottom }
    }
    /// From a Dock at the bottom of a surface that is `depth` high to the surface at this side.
    pub fn turn(self, r: Rect, depth: f64) -> Rect {
        match self {
            Self::Bottom => r,
            Self::Left => Rect { x: depth - r.y - r.h, y: r.x, w: r.h, h: r.w },
            Self::Right => Rect { x: r.y, y: r.x, w: r.h, h: r.w },
        }
    }
    /// And back, for a point.
    pub fn flat(self, (x, y): (f64, f64), depth: f64) -> (f64, f64) {
        match self {
            Self::Bottom => (x, y),
            Self::Left => (y, depth - x),
            Self::Right => (y, x),
        }
    }
}

/// Which place a dragged icon would take: among the icons `tiles`, which lie next to each other, with the pointer at `x` after it was at `last`. `now` is the
/// place that is open already. -[DockBar updateWithContext:…], 0x10010a090: a new place opens only in the outer quarters of an icon, and an open one moves
/// when the pointer has passed three quarters of the next icon in the direction of the drag.
pub fn insertion(tiles: &[Rect], x: f64, last: f64, now: Option<usize>) -> Option<usize> {
    for (i, t) in tiles.iter().enumerate() {
        if x < t.x {
            return Some(i);
        }
        if x > t.x + t.w {
            continue;
        }
        let share = (x - t.x) / t.w;
        if now.is_none() && (0.25..=0.75).contains(&share) {
            return None;
        }
        // The icon is before the open place: dragged on to the right, nothing changes on it.
        let before = now.is_some_and(|n| i < n) as usize;
        return Some(i + if x > last {
            if share >= 0.75 { 1 } else { before }
        } else if x < last {
            before.min((share >= 0.25) as usize).max((now.is_none() && share >= 0.25) as usize)
        } else if share >= 0.5 { 1 } else { before });
    }
    Some(tiles.len())
}

#[derive(Debug)]
pub struct Dock {
    /// The Dock's own `distanceTop`. The bar ends less far above the tiles, by the inset on both sides of an icon.
    pub distance_top: f64,
    pub bar: Rect,
    pub tiles: Vec<Rect>,
    /// Icon image, or the divider's line, of each tile.
    pub contents: Vec<Rect>,
    pub dot: i32,
    pub cell: f64,
    pub reserved: i32,
}

/// Inset around an icon, margin below the tiles, above them and at the ends.
fn margins(t: f64) -> [f64; 4] {
    let [inset, below, above, ends] = match t {
        t if t > 127. => [3., 10., 12., 12.],
        t if t > 47. => [2., 10., 10., 10.],
        t if t > 31. => [1., 7., 7., 4.],
        _ => [1., 7., 7., 7.],
    };
    [inset, below, above - 2. * inset, ends - inset]
}

/// Core Animation's easeInEaseOut.
pub fn ease_in_out(t: f64) -> f64 {
    bezier((0.42, 0., 0.58, 1.), t)
}

/// A CAMediaTimingFunction with these control points.
pub fn bezier((x1, y1, x2, y2): (f64, f64, f64, f64), t: f64) -> f64 {
    let axis = |a: f64, b: f64, s: f64| 3. * a * s * (1. - s) * (1. - s) + 3. * b * s * s * (1. - s) + s * s * s;
    let (mut low, mut high) = (0., 1.);
    for _ in 0..30 {
        let s = (low + high) / 2.;
        if axis(x1, x2, s) < t { low = s } else { high = s }
    }
    axis(y1, y2, low)
}

pub fn ease(t: f64) -> f64 {
    0.5 - 0.5 * (PI * t.clamp(0., 1.)).cos()
}

pub fn fish_milliseconds(distance: f64) -> f64 {
    ((distance.abs() * 0.5 + 1.).ln() * 42. + 1.).floor()
}

/// How long a Dock that hides takes for this distance (-[DockBar startAutoHide], 0x1000c1f8a, with autohide-time-modifier 1).
pub fn hide_milliseconds(distance: f64) -> f64 {
    ((distance.abs() * 0.5 + 1.).ln() + 1.).floor() * 60.
}

pub const HOP_MS: f64 = 700.;

/// Points a launching icon is up, `ms` after the start.
pub fn launch_hop(ms: f64, cell: f64) -> f64 {
    let x = (ms + HOP_MS / 2.) % HOP_MS;
    (1. - (x.min(HOP_MS - x) / (HOP_MS / 2.)).powi(2)) * ((cell - 8.) * 0.2 + 6.)
}

/// Size of the largest magnified tile, or of any tile when magnification is off.
pub fn largest_cell(cell: f64, large: f64) -> f64 {
    let inset = if cell > 133. { 3. } else if cell > 51. { 2. } else { 1. };
    cell.max(large + 2. * inset)
}

/// `units` has one entry per tile: 1 for an icon, SEPARATOR for the divider. `mouse` is an x position.
pub fn layout(units: &[f64], tilesize: f64, width: f64, height: f64, largesize: f64, mouse: Option<f64>, fish: f64) -> Dock {
    let total: f64 = units.iter().sum();
    let [mut inset, mut below, mut above, mut ends] = margins(tilesize);
    let mut cell = tilesize + 2. * inset;
    if cell * (total + 2.) > width + 12. {
        cell = (width + 12.) / (total + 2.);
        [inset, below, above, ends] = margins(cell);
    }
    let left = width / 2. - cell * total / 2.;
    let right = left + cell * total;
    let large = largesize + 2. * inset;
    let magnify = mouse.filter(|_| large > cell).map(|m| {
        let reach = FISH_TILES * cell;
        (m.max(left).min(right), reach, fish * 0.5 * (large - cell) / (PI * cell * 0.5 / (2. * reach)).sin())
    });
    let shift = |x: f64| match magnify {
        Some((centre, reach, scale)) => x + scale * (PI / 2. * ((x - centre) / reach).clamp(-1., 1.)).sin(),
        None => x,
    };
    let bottom = height - SCREEN_GAP;
    let (x0, x1) = ((shift(left) - ends + 0.5).floor(), (shift(right) + ends + 0.5).floor());
    let top = (bottom - below - cell - above + 0.5).floor();
    let bar = Rect { x: x0, y: top, w: x1 - x0, h: bottom - top };
    let (mut tiles, mut contents, mut at) = (vec![], vec![], left);
    for &u in units {
        let (a, b) = (at, at + u * cell);
        at = b;
        let middle = (a + b) / 2.;
        let size = shift(middle + cell / 2.) - shift(middle - cell / 2.);
        let tile = Rect { x: shift(a), y: bottom - below - size + inset, w: shift(b) - shift(a), h: size };
        tiles.push(tile);
        contents.push(if u == SEPARATOR {
            let short = (bar.h * 0.125).ceil();
            Rect { x: tile.x + tile.w / 2., y: top + short, w: 1., h: bar.h - 2. * short }
        } else {
            Rect { x: tile.x + inset, y: tile.y + inset, w: tile.w - 2. * inset, h: tile.h - 2. * inset }
        });
    }
    let reserved = ((cell + above + below) * 1e6).round() / 1e6;
    Dock { distance_top: above + 2. * inset, bar, tiles, contents, dot: if cell < 33. { 3 } else { 4 }, cell, reserved: (reserved.ceil() + SCREEN_GAP + 1.) as i32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const PYTHON: &str = r#"
import sys
sys.path.insert(0, sys.argv[1])
from dock_layout import *
for apps, more in ((1, 0), (7, 0), (20, 3), (40, 5)):
    units = [1.] * apps + ([SEPARATOR] + [1.] * more if more else [])
    for size in range(16, 129, 3):
        for width in (1366, 1920, 2560):
            for large, mouse, fish in ((0, None, 1), (128, width / 2 + 7.3, 1), (90, width / 2 - 300, .37), (128, 0, 1)):
                d = layout(units, size, width, 400, large, mouse, fish)
                icons, seps = iter(d.icons), iter(d.separators)
                rects = [d.bar] + d.tiles + [next(seps) if u == SEPARATOR else next(icons) for u in units]
                print(apps, more, size, width, large, 'x' if mouse is None else mouse, fish, d.dot, d.reserved, d.cell, *(v for r in rects for v in (r.x, r.y, r.w, r.h)))
"#;

    #[test]
    fn same_as_python() {
        let reference = concat!(env!("CARGO_MANIFEST_DIR"), "/../../prototype/dock_reference");
        if !std::path::Path::new(reference).is_dir() {
            return;
        }
        let out = Command::new("python3").args(["-c", PYTHON, reference]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut cases = 0;
        for line in String::from_utf8(out.stdout).unwrap().lines() {
            let f: Vec<&str> = line.split(' ').collect();
            let n = |i: usize| f[i].parse::<f64>().unwrap();
            let mut units = vec![1.; n(0) as usize];
            if n(1) > 0. {
                units.push(SEPARATOR);
                units.extend(vec![1.; n(1) as usize]);
            }
            let d = layout(&units, n(2), n(3), 400., n(4), f[5].parse().ok(), n(6));
            assert_eq!((d.dot as f64, d.reserved as f64), (n(7), n(8)), "{line}");
            let ours = std::iter::once(d.cell).chain(std::iter::once(&d.bar).chain(&d.tiles).chain(&d.contents).flat_map(|r| [r.x, r.y, r.w, r.h]));
            for (i, v) in ours.enumerate() {
                assert!((v - n(9 + i)).abs() < 1e-6, "value {i}: {v} in {line}");
            }
            cases += 1;
        }
        assert_eq!(cases, 4 * 38 * 3 * 4);
    }

    #[test]
    fn sides() {
        let r = Rect { x: 100., y: 20., w: 30., h: 50. };
        for side in [Side::Bottom, Side::Left, Side::Right] {
            let t = side.turn(r, 90.);
            let mut corners = [side.flat((t.x, t.y), 90.), side.flat((t.x + t.w, t.y + t.h), 90.)];
            corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
            assert_eq!((corners[0].0, corners[1].0, corners[0].1.min(corners[1].1), corners[0].1.max(corners[1].1)), (100., 130., 20., 70.), "{side:?}");
        }
        assert_eq!(Side::Left.turn(r, 90.).x, 20.); // the lower edge of the flat Dock is the edge of the screen
    }

    #[test]
    fn places_for_a_dragged_icon() {
        let tiles: Vec<Rect> = (0..3).map(|i| Rect { x: i as f64 * 100., y: 0., w: 100., h: 100. }).collect();
        assert_eq!(insertion(&tiles, 150., 140., None), None); // the middle of an icon
        assert_eq!(insertion(&tiles, 110., 100., None), Some(1));
        assert_eq!(insertion(&tiles, 180., 170., None), Some(2));
        assert_eq!(insertion(&tiles, 180., 190., None), Some(2));
        // Open at 1, so the icons are at 0, 200 and 300
        let tiles: Vec<Rect> = [0., 200., 300.].iter().map(|&x| Rect { x, y: 0., w: 100., h: 100. }).collect();
        assert_eq!(insertion(&tiles, 150., 140., Some(1)), Some(1));
        assert_eq!(insertion(&tiles, 270., 260., Some(1)), Some(1));
        assert_eq!(insertion(&tiles, 276., 270., Some(1)), Some(2));
        assert_eq!(insertion(&tiles, 40., 50., Some(1)), Some(1));
        assert_eq!(insertion(&tiles, 24., 30., Some(1)), Some(0));
        assert_eq!(insertion(&tiles, 90., 20., Some(1)), Some(1));
        assert_eq!(insertion(&tiles, 450., 440., Some(1)), Some(3));
    }

    #[test]
    fn hop() {
        assert!(launch_hop(0., 68.).abs() < 1e-9 && launch_hop(700., 68.).abs() < 1e-9);
        assert!((launch_hop(350., 68.) - 18.).abs() < 1e-9); // measured in the VM
    }
}
