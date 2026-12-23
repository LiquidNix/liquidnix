//! What the login screen has and the lock screen hasn't: several people, a field for a name, a way back, and menus at the top.
//! Every number of the grid is LoginUIKit's.
use crate::{draw::{Text, width}, scene::{Area, Picture, Places, WHITE, glass, mask, mix, portrait, shaded, symbol}};
use cairo::Context;

pub const CELL: (f64, f64) = (250., 68.);
/// Of a picture from its cell's corner.
const FACE: (f64, f64) = (18., 7.);
pub const SIDE: f64 = 54.;

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub left: f64,
    pub top: f64,
    pub columns: usize,
    pub count: usize,
}
impl Grid {
    /// As many columns as the root of the number says, at most five; rows from the top; the lower edge stays where it is.
    /// What is seen stands in the middle: from the first picture to the end of the longest name.
    pub fn new(p: &Places, names: &[String]) -> Self {
        let count = names.len();
        let columns = ((count as f64).sqrt() as usize).clamp(1, 5);
        let bottom = p.picture[1] - FACE.1 + CELL.1 + 36.; // without a field below it
        let longest = names.iter().map(|n| width(n, 15., "Semi-Bold").min(NAME)).fold(0., f64::max).ceil() + 7.;
        let seen = (columns - 1) as f64 * CELL.0 + SIDE + 8. + longest;
        Self { left: ((p.w - seen) / 2. - FACE.0).round(), top: bottom - count.div_ceil(columns) as f64 * CELL.1, columns, count }
    }
    pub fn cell(&self, i: usize) -> (f64, f64) {
        (self.left + (i % self.columns) as f64 * CELL.0, self.top + (i / self.columns) as f64 * CELL.1)
    }
    pub fn at(&self, x: f64, y: f64) -> Option<usize> {
        (0..self.count).find(|&i| {
            let c = self.cell(i);
            (c.0..c.0 + CELL.0).contains(&x) && (c.1..c.1 + CELL.1).contains(&y)
        })
    }
    pub fn face(&self, i: usize) -> (f64, f64) {
        let c = self.cell(i);
        (c.0 + FACE.0, c.1 + FACE.1)
    }
}
const NAME: f64 = 250. - 18. - 54. - 8. - 8.;

/// NSVisualEffectView's cell under the pointer: radius 12, an edge of 1 with a tenth of white.
pub fn chosen(to: &mut Picture, p: &Places, scale: f64, (x, y): (f64, f64)) {
    let a = p.area(x, y, CELL.0, CELL.1, scale);
    let edge = mask(a.w, a.h, scale, |c| {
        crate::draw::colour(c, WHITE);
        c.set_line_width(1.);
        rounded(c, 0.5, 0.5, CELL.0 - 1., CELL.1 - 1., 11.5);
        let _ = c.stroke();
    });
    glass(to, a, scale, 12., 0., 0.1, &edge);
}
fn rounded(c: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::FRAC_PI_2 as Q;
    c.new_sub_path();
    for (cx, cy, from) in [(x + w - r, y + r, -Q), (x + w - r, y + h - r, 0.), (x + r, y + h - r, Q), (x + r, y + r, 2. * Q)] {
        c.arc(cx, cy, r, from, from + Q);
    }
    c.close_path();
}
pub fn name(to: &mut Picture, p: &Places, scale: f64, cell: (f64, f64), name: &str) {
    let wide = width(name, 15., "Semi-Bold").min(NAME);
    shaded(to, p, scale, (cell.0 + 80., cell.1 + 39.5), 6., 0.5, wide, |c, x, y| {
        Text::new(c, name, 15., "Semi-Bold", Some(NAME + 4.), 1).show(c, x, y, WHITE);
    });
}
pub fn face(to: &mut Picture, p: &Places, scale: f64, at: (f64, f64), picture: &Picture) {
    portrait(to, p, scale, at, SIDE, picture);
}
/// Someone without a picture: the first letter of the name on grey, as Contacts does it. The two greys are a guess.
pub fn letter(name: &str, side: usize) -> Picture {
    let mut out = Picture::black(side, side);
    let first: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    let ink = mask(side, side, side as f64 / SIDE, |c| {
        let wide = width(&first, 26., "Medium");
        Text::new(c, &first, 26., "Medium", None, 1).show(c, (SIDE - wide) / 2., 36.4, WHITE);
    });
    let all = Area { x: 0, y: 0, w: side, h: side };
    out.each(all, |x, y, q| {
        let t = y as f32 / side as f32;
        *q = mix([0.65 - 0.13 * t, 0.68 - 0.14 * t, 0.74 - 0.15 * t], [1.; 3], ink[y * side + x]);
    });
    out
}

/// The round button before the field: arrow.backward.circle, which is the other one the other way round.
pub fn back(to: &mut Picture, p: &Places, scale: f64) {
    let (x, y) = back_at(p);
    let a = p.area(x, y, 28., 28., scale);
    let ink = mask(a.w, a.h, scale, |c| {
        c.translate(28., 0.);
        c.scale(-1., 1.);
        symbol(c, "go", (14., 14.), 26. / 24., 0.55);
    });
    glass(to, a, scale, 14., 0., 1., &ink);
}
pub fn back_at(p: &Places) -> (f64, f64) {
    (p.field[0] - 34., p.field[1])
}

// ---- the menus at the top ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Power,
    Layout,
    Session,
}
/// What stands at the top right, from the right: 20 from the edge, the middle 10 from the top. Each with its left edge and width.
pub fn items(p: &Places, layout: &str, session: &str) -> Vec<(Item, f64, f64)> {
    let mut out = vec![(Item::Power, p.w - 20. - 39., 39.)];
    for (what, text, more) in [(Item::Layout, layout, 7. + 20.), (Item::Session, session, 0.)] {
        if !text.is_empty() {
            let w = width(text, 13., "").ceil() + more;
            out.push((what, out.last().unwrap().1 - 12. - w, w));
        }
    }
    out
}
pub fn top(to: &mut Picture, p: &Places, scale: f64, items: &[(Item, f64, f64)], layout: &str, session: &str) {
    for &(what, x, w) in items {
        shaded(to, p, scale, (x, 14.6), 15., 1., w, |c, x, y| match what {
            Item::Power => symbol(c, "power", (x + 19.5, y - 4.6), 13. / 20., 1.),
            Item::Layout => {
                Text::new(c, layout, 13., "", None, 1).show(c, x, y, WHITE);
                symbol(c, "keyboard", (x + w - 10., y - 4.6), 13. / 20., 1.);
            }
            Item::Session => {
                Text::new(c, session, 13., "", None, 1).show(c, x, y, WHITE);
            }
        });
    }
}

/// An open menu. Rows of 24 as in our other menus; without the desktop's glass, which needs our plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub of: Item,
    pub rows: Vec<String>,
    pub ticked: Option<usize>,
    pub over: Option<usize>,
    /// x, y, w, h
    pub at: [f64; 4],
}
impl Menu {
    pub fn new(p: &Places, of: Item, from: f64, rows: Vec<String>, ticked: Option<usize>) -> Self {
        let left = if ticked.is_some() { 24. } else { 14. };
        let w = (rows.iter().map(|r| width(r, 13., "")).fold(60., f64::max) + left + 24.).ceil().min(p.w - 20.);
        let h = rows.len() as f64 * 24. + 10.;
        Self { of, at: [from.min(p.w - w - 10.), 26., w, h.min(p.h - 30.)], rows, ticked, over: None }
    }
    pub fn row(&self, x: f64, y: f64) -> Option<usize> {
        let [l, t, w, _] = self.at;
        let i = (y - t - 5.) / 24.;
        ((l..l + w).contains(&x) && (0. ..self.rows.len() as f64).contains(&i)).then_some(i as usize)
    }
    pub fn draw(&self, to: &mut Picture, p: &Places, scale: f64) {
        let [x, y, w, h] = self.at;
        let a = p.area(x, y, w, h, scale);
        let row = |i: usize| 5. + i as f64 * 24.;
        glass(to, a, scale, 10., 0., 0., &vec![0.; a.w * a.h]);
        if let Some(i) = self.over {
            let blue = mask(a.w, a.h, scale, |c| {
                crate::draw::colour(c, WHITE);
                rounded(c, 5., row(i), w - 10., 24., 5.);
                let _ = c.fill();
            });
            to.each(a, |i, j, q| *q = mix(*q, [0., 0.478, 1.], blue[j * a.w + i]));
        }
        let left = if self.ticked.is_some() { 24. } else { 14. };
        let ink = mask(a.w, a.h, scale, |c| {
            for (i, r) in self.rows.iter().enumerate() {
                Text::new(c, r, 13., "", Some(w - left - 10.), 1).show(c, left, row(i) + 16.5, WHITE);
                if self.ticked == Some(i) {
                    Text::new(c, "✓", 12., "", None, 1).show(c, 10., row(i) + 16.5, WHITE);
                }
            }
        });
        to.each(a, |i, j, q| *q = mix(*q, [1.; 3], ink[j * a.w + i]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_macs_grid() {
        let p = crate::scene::places(1920., 1080.);
        // As on the Mac: columns, and the first cell's upper edge
        for (n, columns, top) in [(1, 1, 894.), (2, 1, 826.), (3, 1, 758.), (5, 2, 758.), (8, 2, 690.), (13, 3, 622.), (16, 4, 690.), (25, 5, 622.)] {
            let g = Grid::new(&p, &vec!["user 003".to_string(); n]);
            assert_eq!((g.columns, g.top), (columns, top), "{n} users");
        }
        // The Mac has 750 for eight; its font is not here in every test, so a few points are allowed
        let g = Grid::new(&p, &vec!["user 003".to_string(); 8]);
        assert!((g.left - 750.).abs() < 8., "{}", g.left);
        assert_eq!(g.at(g.left + 251., g.top + 69.), Some(3));
        assert_eq!(g.at(g.left - 1., g.top), None);
    }
}
