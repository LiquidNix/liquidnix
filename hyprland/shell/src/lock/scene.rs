//! The picture of macOS's lock screen. Every number is LoginUIKit's.
//! It only draws: nothing here knows about locks or passwords, and nothing here may fail. What is missing is left out.
use crate::draw::Text;
use cairo::{Context, Format, ImageSurface};
use std::ffi::{CString, c_char, c_int, c_void};
use std::path::Path;

pub type Rgb = [f32; 3];

/// Opaque pixels, as they are on the screen: 0 to 1, not linear.
#[derive(Clone)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<Rgb>,
}

/// In pixels of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Picture {
    pub fn black(w: usize, h: usize) -> Self {
        Self { w, h, px: vec![[0.; 3]; w * h] }
    }
    pub fn cut(&self, a: Area) -> Picture {
        let mut out = Picture::black(a.w, a.h);
        for y in 0..a.h {
            for x in 0..a.w {
                out.px[y * a.w + x] = self.px[(a.y + y).min(self.h - 1) * self.w + (a.x + x).min(self.w - 1)];
            }
        }
        out
    }
    /// Runs over the pixels of an area: `f(x, y, pixel)` with x and y from its corner.
    pub fn each(&mut self, a: Area, mut f: impl FnMut(usize, usize, &mut Rgb)) {
        for y in 0..a.h.min(self.h.saturating_sub(a.y)) {
            for x in 0..a.w.min(self.w.saturating_sub(a.x)) {
                f(x, y, &mut self.px[(a.y + y) * self.w + a.x + x]);
            }
        }
    }
    pub fn bytes(&self, to: &mut [u8], a: Area) {
        for y in a.y..(a.y + a.h).min(self.h) {
            let row = &self.px[y * self.w + a.x..y * self.w + (a.x + a.w).min(self.w)];
            for (p, out) in row.iter().zip(to[(y * self.w + a.x) * 4..].chunks_exact_mut(4)) {
                let b = |v: f32| (v.clamp(0., 1.) * 255. + 0.5) as u8;
                out.copy_from_slice(&[b(p[2]), b(p[1]), b(p[0]), 255]);
            }
        }
    }
}

#[link(name = "gdk_pixbuf-2.0")]
unsafe extern "C" {
    fn gdk_pixbuf_new_from_file(path: *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn gdk_pixbuf_get_width(image: *const c_void) -> c_int;
    fn gdk_pixbuf_get_height(image: *const c_void) -> c_int;
    fn gdk_pixbuf_get_rowstride(image: *const c_void) -> c_int;
    fn gdk_pixbuf_get_n_channels(image: *const c_void) -> c_int;
    fn gdk_pixbuf_read_pixels(image: *const c_void) -> *const u8;
    fn g_object_unref(object: *mut c_void);
    fn g_error_free(error: *mut c_void);
}

/// Reads a picture and lets it fill w by h from its middle.
pub fn load(path: &Path, w: usize, h: usize) -> Option<Picture> {
    let name = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: the pixels are read within the size, stride and channels that GdkPixbuf gives; the last row may be shorter than the stride.
    unsafe {
        let mut error = std::ptr::null_mut();
        let image = gdk_pixbuf_new_from_file(name.as_ptr(), &mut error);
        if image.is_null() {
            if !error.is_null() {
                g_error_free(error);
            }
            return None;
        }
        let (iw, ih) = (gdk_pixbuf_get_width(image) as usize, gdk_pixbuf_get_height(image) as usize);
        let (stride, channels, data) = (gdk_pixbuf_get_rowstride(image) as usize, gdk_pixbuf_get_n_channels(image) as usize, gdk_pixbuf_read_pixels(image));
        let mut out = Picture::black(w, h);
        if iw > 0 && ih > 0 && channels >= 3 && !data.is_null() {
            let at = |x: usize, y: usize| -> Rgb {
                let p = data.add(y * stride + x * channels);
                let a = if channels == 4 { *p.add(3) as f32 / 255. } else { 1. };
                [0, 1, 2].map(|i| *p.add(i) as f32 / 255. * a)
            };
            out = fill(iw, ih, w, h, at);
        }
        g_object_unref(image);
        Some(out)
    }
}

/// Lets a picture of iw by ih fill w by h from its middle.
pub fn fill(iw: usize, ih: usize, w: usize, h: usize, at: impl Fn(usize, usize) -> Rgb) -> Picture {
    let mut out = Picture::black(w, h);
    let step = (iw as f64 / w as f64).min(ih as f64 / h as f64); // pixels of the file per pixel here
    let (left, top) = ((iw as f64 - w as f64 * step) / 2., (ih as f64 - h as f64 * step) / 2.);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (left + x as f64 * step, top + y as f64 * step);
            out.px[y * w + x] = if step > 1.001 {
                // the mean of what the pixel covers
                let (x1, y1) = ((sx + step).min(iw as f64), (sy + step).min(ih as f64));
                let (mut sum, mut all) = ([0f64; 3], 0.);
                for j in sy as usize..(y1.ceil() as usize).min(ih) {
                    let v = (y1.min(j as f64 + 1.) - sy.max(j as f64)).max(0.);
                    for i in sx as usize..(x1.ceil() as usize).min(iw) {
                        let u = v * (x1.min(i as f64 + 1.) - sx.max(i as f64)).max(0.);
                        let p = at(i, j);
                        (0..3).for_each(|k| sum[k] += p[k] as f64 * u);
                        all += u;
                    }
                }
                sum.map(|v| (v / all.max(1e-9)) as f32)
            } else {
                let (cx, cy) = ((sx + step / 2. - 0.5).clamp(0., iw as f64 - 1.), (sy + step / 2. - 0.5).clamp(0., ih as f64 - 1.));
                let (x0, y0) = (cx as usize, cy as usize);
                let (x1, y1, u, v) = ((x0 + 1).min(iw - 1), (y0 + 1).min(ih - 1), (cx - x0 as f64) as f32, (cy - y0 as f64) as f32);
                let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
                [0, 1, 2].map(|k| (a[k] * (1. - u) + b[k] * u) * (1. - v) + (c[k] * (1. - u) + d[k] * u) * v)
            };
        }
    }
    out
}

/// `gaussianBlur` with `inputNormalizeEdges`: nothing from outside counts.
fn blur(p: &mut Picture, sigma: f32) {
    let reach = (sigma * 3.).ceil() as i64;
    let weight: Vec<f32> = (0..=reach).map(|i| (-(i * i) as f32 / (2. * sigma * sigma)).exp()).collect();
    for along in [true, false] {
        let from = p.px.clone();
        let (w, h) = (p.w as i64, p.h as i64);
        for y in 0..h {
            for x in 0..w {
                let (at, end) = if along { (x, w) } else { (y, h) };
                let (mut sum, mut all) = ([0f32; 3], 0.);
                for i in (at - reach).max(0)..=(at + reach).min(end - 1) {
                    let q = from[(if along { y * w + i } else { i * w + x }) as usize];
                    let g = weight[(i - at).unsigned_abs() as usize];
                    (0..3).for_each(|k| sum[k] += q[k] * g);
                    all += g;
                }
                p.px[(y * w + x) as usize] = sum.map(|v| v / all);
            }
        }
    }
}

fn matrix(m: &[[f32; 4]; 3], c: Rgb) -> Rgb {
    m.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3])
}
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

/// Draws with cairo into an area of its own and gives how much of every pixel is covered.
pub fn mask(w: usize, h: usize, scale: f64, draw: impl FnOnce(&Context)) -> Vec<f32> {
    let make = || -> Option<Vec<f32>> {
        let mut s = ImageSurface::create(Format::ARgb32, w as i32, h as i32).ok()?;
        {
            let c = Context::new(&s).ok()?;
            c.scale(scale, scale);
            draw(&c);
        }
        let stride = s.stride() as usize;
        let data = s.data().ok()?;
        Some((0..w * h).map(|i| data[i / w * stride + i % w * 4 + 3] as f32 / 255.).collect())
    };
    make().unwrap_or_else(|| vec![0.; w * h])
}

pub const WHITE: (f64, f64, f64, f64) = (1., 1., 1., 1.);

/// The few symbols without which a button would be empty, drawn by hand where Apple's files are not installed. 20 points high, round the middle.
fn by_hand(c: &Context, name: &str) {
    use std::f64::consts::FRAC_PI_2 as Q;
    c.set_line_width(1.5);
    c.set_line_cap(cairo::LineCap::Round);
    c.set_line_join(cairo::LineJoin::Round);
    match name {
        "go" => {
            c.arc(0., 0., 9., 0., 4. * Q);
            for (x, y) in [(4.5, 0.), (0.5, -4.), (0.5, 4.)] {
                c.move_to(4.5, 0.);
                c.line_to(x, y);
            }
            c.move_to(-4.5, 0.);
            c.line_to(4.5, 0.);
        }
        "power" => {
            c.arc(0., 0.5, 7.5, -Q + 0.6, 3. * Q - 0.6);
            c.move_to(0., -8.);
            c.line_to(0., -0.5);
        }
        "keyboard" => {
            c.rectangle(-12., -7.5, 24., 15.);
            for (x, y, w) in [(-8., -3., 16.), (-8., 0.5, 16.), (-5., 4., 10.)] {
                c.move_to(x, y);
                c.line_to(x + w, y);
            }
            c.set_dash(&[], 0.);
        }
        _ => return,
    }
    let _ = c.stroke();
}

/// A white symbol, exported at 8 times 20 points.
pub fn symbol(c: &Context, name: &str, middle: (f64, f64), scale: f64, alpha: f64) {
    let path = crate::assets::path(format!("symbols/{name}.png"));
    let Some(s) = std::fs::File::open(path).ok().and_then(|mut f| ImageSurface::create_from_png(&mut f).ok()) else {
        let _ = c.save();
        c.translate(middle.0, middle.1);
        c.scale(scale, scale);
        crate::draw::colour(c, (1., 1., 1., alpha));
        by_hand(c, name);
        let _ = c.restore();
        return;
    };
    let _ = c.save();
    c.translate(middle.0, middle.1);
    c.scale(scale / 8., scale / 8.);
    if c.set_source_surface(&s, -s.width() as f64 / 2., -s.height() as f64 / 2.).is_ok() {
        c.source().set_filter(cairo::Filter::Good);
        let _ = c.paint_with_alpha(alpha);
    }
    let _ = c.restore();
}

/// Where everything is, in points, on a screen of w by h. The lower part hangs from the lower edge, the upper part from the upper one.
#[derive(Clone, Copy, Debug)]
pub struct Places {
    pub w: f64,
    pub h: f64,
    pub date_size: f64,
    pub date_top: f64,
    pub clock_size: f64,
    pub clock_baseline: f64,
    pub hint: f64,
    /// x, y, w, h
    pub field: [f64; 4],
    pub name: f64,
    pub picture: [f64; 3],
}

/// LUI2UIController's constraints: _dateConstraintConstant 0.09, _authMainHintContraintConstant 0.06, sizes 0.028 and 0.14 of the height.
pub fn places(w: f64, h: f64) -> Places {
    let (date_size, clock_size) = (0.028 * h, 0.14 * h);
    let date_top = (0.09 * h).round();
    let date_baseline = date_top + date_size * ASCENT;
    let clock_top = (date_baseline + 0.86 * clock_size - CLOCK_ASCENT * clock_size).round();
    let hint = h - 0.06 * h;
    let bottom = hint - 20.;
    let name = bottom - 28. - 18.;
    let field = [((w - 160.) / 2.).round(), (bottom - 28.).round(), 160., 28.];
    let cell = name - 23. - 68.; // LUI2UserView is 250 x 68 with the picture 7 from its top
    Places { w, h, date_size, date_top, clock_size, clock_baseline: (clock_top + CLOCK_ASCENT * clock_size).round(), hint: hint.round(), field, name: name.round(), picture: [((w - 54.) / 2.).round(), (cell + 7.).round(), 54.] }
}
const ASCENT: f64 = 0.966797; // of SFNS, in ems
const CLOCK_ASCENT: f64 = 0.9521; // of ADTNumeric

impl Places {
    /// Everything that changes while a password is typed: the field with the room it needs to shake, and the line below.
    pub fn moving(&self, scale: f64) -> Area {
        let (y0, y1) = (self.field[1] - 2., (self.hint + 8.).min(self.h));
        let (x0, x1) = ((self.w / 2. - 300.).max(0.), (self.w / 2. + 300.).min(self.w));
        let px = |v: f64| (v * scale).round().max(0.) as usize;
        Area { x: px(x0), y: px(y0), w: px(x1) - px(x0), h: px(y1) - px(y0) }
    }
    pub fn area(&self, x: f64, y: f64, w: f64, h: f64, scale: f64) -> Area {
        let px = |v: f64| (v * scale).round().max(0.) as usize;
        Area { x: px(x), y: px(y), w: px(w), h: px(h) }
    }
}

/// What does not change while a password is typed.
pub struct Still<'a> {
    pub date: &'a str,
    /// None: no large clock.
    pub time: Option<&'a str>,
    pub name: &'a str,
    pub picture: Option<&'a Picture>,
    pub layout: Option<&'a str>,
    /// What the owner of the computer wants to say, or nothing.
    pub message: &'a str,
}

/// Lines of at most this width; what is left after the last one is cut.
fn wrapped(text: &str, most: f64, count: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for part in text.lines() {
        let mut line = String::new();
        for word in part.split_whitespace() {
            let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && crate::draw::width(&longer, 13., "") > most {
                lines.push(std::mem::replace(&mut line, word.into()));
            } else {
                line = longer;
            }
            while crate::draw::width(&line, 13., "") > most {
                let mut fits = line.clone();
                while crate::draw::width(&fits, 13., "") > most {
                    fits.pop();
                }
                line = line.split_off(fits.len());
                lines.push(fits);
            }
        }
        lines.push(line);
    }
    if lines.len() > count {
        lines.truncate(count);
        lines[count - 1].push('…');
    }
    lines
}

/// Draws date, clock, picture, name and the keyboard's layout over the wallpaper.
pub fn still(to: &mut Picture, p: &Places, scale: f64, what: &Still) {
    date(to, p, scale, what.date);
    if let Some(time) = what.time {
        clock(to, p, scale, time);
    }
    if let Some(face) = what.picture {
        portrait(to, p, scale, (p.picture[0], p.picture[1]), p.picture[2], face);
    }
    title(to, p, scale, what.name);
    message(to, p, scale, what.message, p.picture[1] - 7.);
    if let Some(layout) = what.layout {
        // The stack of status items: 20 from the right, its middle 10 from the top
        let wide = crate::draw::width(layout, 13., "").ceil();
        shaded(to, p, scale, (p.w - 20. - 23. - 7. - wide, 10. + 4.6), 15., 1., wide + 30., |c, x, y| {
            Text::new(c, layout, 13., "", None, 1).show(c, x, y, WHITE);
            symbol(c, "keyboard", (x + wide + 7. + 9.5, y - 4.6), 13. / 20., 1.);
        });
    }
}

/// A round picture, `side` points wide.
pub fn portrait(to: &mut Picture, p: &Places, scale: f64, at: (f64, f64), side: f64, face: &Picture) {
    let a = p.area(at.0, at.1, side, side, scale);
    let (cx, r) = (a.w as f32 / 2., a.w as f32 / 2.);
    to.each(a, |x, y, q| {
        let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cx).powi(2)).sqrt();
        *q = mix(*q, face.px[y.min(face.h - 1) * face.w + x.min(face.w - 1)], (r + 0.5 - d).clamp(0., 1.));
    });
}
/// The name under the picture.
pub fn title(to: &mut Picture, p: &Places, scale: f64, name: &str) {
    let wide = crate::draw::width(name, 15., "Semi-Bold").min(600.);
    shaded(to, p, scale, (p.w / 2. - wide / 2., p.name), 6., 0.5, wide, |c, x, y| {
        Text::new(c, name, 15., "Semi-Bold", Some(604.), 1).show(c, x, y, WHITE);
    });
}
/// `cell`: the upper edge of the pictures' cells.
pub fn message(to: &mut Picture, p: &Places, scale: f64, text: &str, cell: f64) {
    // LUI2MessageViewController: 400 wide, 13 points, white, 1 to 4 lines of 17. On a Mac one line is at 807 of 1080,
    // 34 above the cell of the picture. That more lines grow upwards, and stand in the middle, is a guess
    let lines = wrapped(text, 400., 4);
    for (i, line) in lines.iter().enumerate() {
        let (wide, y) = (crate::draw::width(line, 13., ""), cell - 34. - 17. * (lines.len() - i) as f64);
        shaded(to, p, scale, (p.w / 2. - wide / 2., y + 13.), 6., 0.5, wide, |c, x, y| {
            Text::new(c, line, 13., "", None, 1).show(c, x, y, WHITE);
        });
    }
}

/// Something white with a black shadow, as layers have them: a Gaussian of `radius`.
pub fn shaded(to: &mut Picture, p: &Places, scale: f64, at: (f64, f64), radius: f64, opacity: f32, wide: f64, draw: impl FnOnce(&Context, f64, f64)) {
    let room = radius * 3. + 2.;
    let (x0, y0) = ((at.0 - room).max(0.).floor(), (at.1 - 20. - room).max(0.).floor());
    let a = p.area(x0, y0, (wide + 2. * room).min(p.w - x0), 30. + 2. * room, scale);
    let ink = mask(a.w, a.h, scale, |c| draw(c, at.0 - x0, at.1 - y0));
    let mut dark = Picture { w: a.w, h: a.h, px: ink.iter().map(|&v| [v; 3]).collect() };
    blur_open(&mut dark, (radius * scale) as f32);
    to.each(a, |x, y, q| {
        let i = y * a.w + x;
        *q = mix(q.map(|v| v * (1. - opacity * dark.px[i][0])), [1.; 3], ink[i]);
    });
}

/// A blur with nothing around the picture. The edges are far enough away, so that dividing by all weights is right.
fn blur_open(p: &mut Picture, sigma: f32) {
    let sum = |sigma: f32, at: usize, end: usize| {
        let reach = (sigma * 3.).ceil() as i64;
        let g = |i: i64| (-(i * i) as f32 / (2. * sigma * sigma)).exp();
        (-reach..=reach).filter(|i| (0..end as i64).contains(&(at as i64 + i))).map(g).sum::<f32>() / (-reach..=reach).map(g).sum::<f32>()
    };
    let (w, h) = (p.w, p.h);
    blur(p, sigma);
    let (across, down): (Vec<_>, Vec<_>) = ((0..w).map(|x| sum(sigma, x, w)).collect(), (0..h).map(|y| sum(sigma, y, h)).collect());
    p.px.iter_mut().enumerate().for_each(|(i, q)| *q = q.map(|v| v * across[i % w] * down[i / w]));
}

/// LUI2VibrancyEffectView: the text takes the colour of what is behind it, blurred by 10 within the view, through two matrices.
fn date(to: &mut Picture, p: &Places, scale: f64, text: &str) {
    const BEHIND: [[f32; 4]; 3] = [[1.1447, -0.1860, -0.0188, 0.12], [-0.0553, 1.0140, -0.0188, 0.12], [-0.0553, -0.1860, 1.1812, 0.12]];
    const INK: [[f32; 4]; 3] = [[0.8756, -0.2503, -0.0253, 0.6], [-0.0744, 0.6997, -0.0253, 0.6], [-0.0744, -0.2503, 0.9247, 0.6]];
    const ALPHA: f32 = 1. - 0.0985;
    let wide = crate::draw::width(text, p.date_size, "Medium");
    let view = wide.ceil();
    let left = ((p.w - view - 4.) / 2.).round(); // a label has 2 more on every side
    let a = p.area(left, p.date_top, view + 4., (p.date_size * 1.1777).floor(), scale); // of the font: ascent and descent
    let ink = mask(a.w, a.h, scale, |c| Text::new(c, text, p.date_size, "Medium", None, 1).show(c, ((view + 4. - wide) / 2.).ceil(), p.date_size * ASCENT, WHITE));
    let mut behind = to.cut(a);
    behind.px.iter_mut().for_each(|q| *q = matrix(&BEHIND, *q));
    blur(&mut behind, (10. * scale) as f32);
    to.each(a, |x, y, q| *q = mix(*q, matrix(&INK, behind.px[y * a.w + x]), ink[y * a.w + x] * ALPHA).map(|v| v.clamp(0., 1.)));
}

// ---- the clock: the glassBackground filter on a distance field of the digits ----

/// `variable_blur_downsample`: 13 bilinear taps.
fn half(s: &Picture) -> Picture {
    const A: f32 = 1.960085;
    const TAPS: [(f32, f32, f32); 13] = [
        (0., 0., 0.105497), (0., -A, 0.090186), (-A, 0., 0.090186), (0., A, 0.090186), (A, 0., 0.090186), (-A, A, 0.077098), (-A, -A, 0.077098),
        (A, -A, 0.077098), (A, A, 0.077098), (0., -2. * A, 0.056341), (-2. * A, 0., 0.056341), (0., 2. * A, 0.056341), (2. * A, 0., 0.056341),
    ];
    let mut d = Picture::black((s.w / 2).max(1), (s.h / 2).max(1));
    for y in 0..d.h {
        for x in 0..d.w {
            let mut sum = [0.; 3];
            for (dx, dy, weight) in TAPS {
                let q = bilinear(s, (2 * x + 1) as f32 + dx, (2 * y + 1) as f32 + dy);
                (0..3).for_each(|k| sum[k] += q[k] * weight);
            }
            d.px[y * d.w + x] = sum;
        }
    }
    d
}
/// At a point in pixels of the picture; the edge repeats.
fn bilinear(p: &Picture, x: f32, y: f32) -> Rgb {
    let (x, y) = (x.clamp(0., p.w as f32) - 0.5, y.clamp(0., p.h as f32) - 0.5);
    let (u, v) = (x - x.floor(), y - y.floor());
    let at = |i: f32, j: f32| p.px[(j.max(0.) as usize).min(p.h - 1) * p.w + (i.max(0.) as usize).min(p.w - 1)];
    mix(mix(at(x.floor(), y.floor()), at(x.floor() + 1., y.floor()), u), mix(at(x.floor(), y.floor() + 1.), at(x.floor() + 1., y.floor() + 1.), u), v)
}

struct Pyramid {
    levels: Vec<Picture>,
    x: f32,
    y: f32,
    /// Points per pixel of the first level.
    step: f32,
    /// Radius of a blur to the first level's pixels.
    unit: f32,
}
impl Pyramid {
    /// Of `around`, in points: x, y, w, h. The backdrop has a quarter of the size and 64 more on every side.
    fn new(from: &Picture, around: [f32; 4], widest: f32, scale: f32) -> Self {
        const SCALE: f32 = 0.25;
        let unit = 1.6 * SCALE;
        let count = ((unit * widest).log2().ceil().max(0.) as usize + 1).clamp(2, 7);
        let align = (1 << count) as f32;
        let (x0, y0) = (((around[0] - 64.) * SCALE).floor(), ((around[1] - 64.) * SCALE).floor());
        let (x1, y1) = (((around[0] + around[2] + 64.) * SCALE).ceil(), ((around[1] + around[3] + 64.) * SCALE).ceil());
        let grow = 2.8 * widest * SCALE;
        let (bx, by) = (((x0 - grow) / align).floor() * align, ((y0 - grow) / align).floor() * align);
        let (ex, ey) = (((x1 + grow) / align).ceil() * align, ((y1 + grow) / align).ceil() * align);
        let mut base = Picture::black((ex - bx) as usize, (ey - by) as usize);
        let each = (scale / SCALE).round().max(1.) as i64; // screen pixels per pixel here
        for y in 0..base.h {
            for x in 0..base.w {
                let (tx, ty) = ((bx + x as f32).clamp(x0, x1 - 1.) as i64, (by + y as f32).clamp(y0, y1 - 1.) as i64);
                let mut sum = [0.; 3];
                for j in 0..each {
                    for i in 0..each {
                        let q = from.px[(ty * each + j).clamp(0, from.h as i64 - 1) as usize * from.w + (tx * each + i).clamp(0, from.w as i64 - 1) as usize];
                        (0..3).for_each(|k| sum[k] += q[k]);
                    }
                }
                base.px[y * base.w + x] = sum.map(|v| v / (each * each) as f32);
            }
        }
        let mut levels = vec![base];
        while levels.len() < count {
            levels.push(half(&levels[levels.len() - 1]));
        }
        Self { levels, x: bx / SCALE, y: by / SCALE, step: 1. / SCALE, unit }
    }
    fn at(&self, x: f32, y: f32, radius: f32) -> Rgb {
        let r = radius * self.unit;
        let level = if r < 2. { r * 0.5 + 1. } else { r }.log2().clamp(0., self.levels.len() as f32 - 1.);
        let (a, t) = (level as usize, level.fract());
        let (u, v) = ((x - self.x) / self.step, (y - self.y) / self.step);
        let take = |l: usize| {
            let p = &self.levels[l];
            bilinear(p, u * p.w as f32 / self.levels[0].w as f32, v * p.h as f32 / self.levels[0].h as f32)
        };
        if t > 0. { mix(take(a), take(a + 1), t) } else { take(a) }
    }
}

/// How far the edge of the glass moves what is behind it.
fn bevel(d: f32, amount: f32, height: f32) -> f32 {
    let t = (-d / height).clamp(0., 1.);
    amount * (1. - ((2. - t) * t).sqrt().clamp(0., 1.))
}

fn clock(to: &mut Picture, p: &Places, scale: f64, time: &str) {
    let Some(shape) = crate::font::clock(time) else { return clock_without_glass(to, p, scale, time) };
    let size = p.clock_size;
    let (wide, view) = (shape.width * size, (shape.width * size).ceil());
    let left = ((p.w - view - 4.) / 2.).round() + 2. + (view - wide) / 2.;
    let Some(edge) = shape.glyphs.iter().filter(|g| g[0] < g[2]).copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { return };
    let around = [left + edge[0] * size, p.clock_baseline + edge[1] * size, (edge[2] - edge[0]) * size, (edge[3] - edge[1]) * size].map(|v| v as f32);
    let behind = Pyramid::new(to, around, 20., scale as f32); // radius 3, and half of the bleed's 40
    let s = scale as f32;
    // Outlines in points, by glyph: a pixel only looks at the glyphs near it.
    let lines: Vec<[f32; 4]> = shape.lines.iter().map(|l| [left + l[0] * size, p.clock_baseline + l[1] * size, left + l[2] * size, p.clock_baseline + l[3] * size].map(|v| v as f32)).collect();
    let (x0, y0) = ((around[0] - 2.).max(0.).floor(), (around[1] - 2.).max(0.).floor());
    let a = p.area(x0 as f64, y0 as f64, (around[2] + 5.) as f64, (around[3] + 5.) as f64, scale);
    // CASDFElementLayer's contents: 1 at -24, 0 at +1. Farther in, the distance stays at -24.
    let inside = |x: f32, y: f32| {
        let wind = |l: &[f32; 4]| {
            let (dx, dy) = (l[2] - l[0], l[3] - l[1]);
            let crosses = (l[1] <= y) != (l[3] <= y) && (dx * (y - l[1]) - (x - l[0]) * dy) * dy.signum() > 0.;
            if !crosses { 0 } else if dy > 0. { 1 } else { -1 }
        };
        lines.iter().map(wind).sum::<i32>() != 0
    };
    // The strokes of a variable font overlap: only the lines at the edge of the whole shape count.
    let mut edges: Vec<[f32; 4]> = vec![];
    for l in &lines {
        let (dx, dy) = (l[2] - l[0], l[3] - l[1]);
        let (long, parts) = ((dx * dx + dy * dy).sqrt().max(1e-6), ((dx * dx + dy * dy).sqrt() / 0.5).ceil().max(1.) as usize);
        for i in 0..parts {
            let at = |t: f32| (l[0] + dx * t / parts as f32, l[1] + dy * t / parts as f32);
            let ((ax, ay), (mx, my), (bx, by)) = (at(i as f32), at(i as f32 + 0.5), at(i as f32 + 1.));
            let (nx, ny) = (-dy / long * 0.01, dx / long * 0.01);
            if inside(mx + nx, my + ny) != inside(mx - nx, my - ny) {
                match edges.last_mut() {
                    Some(e) if i > 0 && e[2] == ax && e[3] == ay => (e[2], e[3]) = (bx, by),
                    _ => edges.push([ax, ay, bx, by]),
                }
            }
        }
    }
    let field = |x: f32, y: f32| -> (f32, f32, f32) {
        let (mut best, mut near) = (f32::MAX, (0., 0.));
        for l in &edges {
            let (dx, dy, px, py) = (l[2] - l[0], l[3] - l[1], x - l[0], y - l[1]);
            let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0., 1.);
            let (qx, qy) = (px - t * dx, py - t * dy);
            let d = qx * qx + qy * qy;
            if d < best {
                (best, near) = (d, (qx, qy));
            }
        }
        let d = best.sqrt().max(1e-6);
        let sign = if inside(x, y) { -1. } else { 1. };
        ((d * sign).clamp(-24., 1.), near.0 / d * sign, near.1 / d * sign) // the normal points out of the shape
    };
    let rows: Vec<Vec<(f32, f32, f32)>> = std::thread::scope(|scope| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
        let parts: Vec<_> = (0..cores)
            .map(|part| {
                let field = &field;
                scope.spawn(move || {
                    let rows = (0..a.h).filter(|y| y % cores == part);
                    rows.map(|y| (y, (0..a.w).map(|x| field((a.x as f32 + x as f32 + 0.5) / s, (a.y as f32 + y as f32 + 0.5) / s)).collect())).collect::<Vec<(usize, Vec<_>)>>()
                })
            })
            .collect();
        let mut all: Vec<_> = parts.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect();
        all.sort_by_key(|r| r.0);
        all.into_iter().map(|r| r.1).collect()
    });
    if rows.len() != a.h {
        return;
    }
    to.each(a, |x, y, q| {
        let (d, nx, ny) = rows[y][x];
        let cover = (0.5 - d * s).clamp(0., 1.);
        if cover <= 0. {
            return;
        }
        let (px, py) = ((a.x as f32 + x as f32 + 0.5) / s, (a.y as f32 + y as f32 + 0.5) / s);
        let ramp = |v: f32, from: f32, to: f32| ((v - from) / (to - from)).clamp(0., 1.);
        // the body: refraction -64.13 within 6, blur 3 times 0.5 … 1 … 0.5 at -24, -1 and 0
        let moved = bevel(d, -64.133_33, 6.);
        let at = d + moved;
        let radius = 3. * (0.5 + 0.5 * ramp(at, -24., -1.) - 0.5 * ramp(at, -1., 0.) + if at >= 0. { 0.5 } else { 0. });
        let mut c = behind.at(px + moved * nx, py + moved * ny, radius);
        // light from around it: more of it the darker the body is
        let far = bevel(d, 64., 8.);
        let light = (0.2125 * c[0] + 0.7154 * c[1] + 0.0721 * c[2]).clamp(0., 1.);
        let v = (1. - light).powi(2) * (1. - d).clamp(0., 1.);
        c = mix(c, behind.at(px + far * nx, py + far * ny, 20.), v * v);
        c = mix(c, c.map(|v| v * 0.97), 1. - ramp(d, -2., -1.)).map(|v| v.min(1.)); // SDR holding tone
        let mut out = mix(*q, c, cover);
        out = mix(out, out.map(|v| (v + 0.25).min(1.)), cover); // CASDFGradientEffect, white, through vibrantColorMatrix: + 0.25
        // CASDFKeyFillHighlightEffect: 0.75 wide, from the upper left and the lower right, spread 50 degrees
        let (depth, mut rim) = (-d, 0.);
        for angle in [-std::f32::consts::FRAC_PI_4, 3. * std::f32::consts::FRAC_PI_4] {
            let t = (depth / 0.75).clamp(0., 1.);
            let shape = if t < 1. { 0.3 * (1. - t) + 0.7 } else { 0.7 };
            let mut e = (depth * s + 0.5).clamp(0., 1.) * shape * ((0.75 - depth) * s + 0.5).clamp(0., 1.);
            let open = 0.872_664_6f32.cos();
            e *= ((angle.sin() * nx - angle.cos() * ny - open) / (1. - open)).clamp(0., 1.);
            rim += e; // amount 0.5: no curve
        }
        const RIM: [[f32; 4]; 3] = [[1.6031, -1.3352, -0.1346, 1.2], [-0.3968, 0.6650, -0.1348, 1.2], [-0.3970, -1.3349, 1.8652, 1.2]];
        *q = mix(out, matrix(&RIM, out).map(|v| v.clamp(-0.75, 1.2)), rim.min(1.)).map(|v| v.clamp(0., 1.));
    });
}

/// Without Apple's font there is no shape to make glass of: plain digits, so that there is a clock at all.
fn clock_without_glass(to: &mut Picture, p: &Places, scale: f64, time: &str) {
    let wide = crate::draw::width(time, p.clock_size, "Semi-Bold");
    let a = p.area((p.w - wide) / 2. - 4., p.clock_baseline - p.clock_size, wide + 8., p.clock_size * 1.25, scale);
    let ink = mask(a.w, a.h, scale, |c| Text::new(c, time, p.clock_size, "Semi-Bold", None, 1).show(c, 4., p.clock_size, WHITE));
    to.each(a, |x, y, q| *q = mix(*q, q.map(|v| (v + 0.25).min(1.)), ink[y * a.w + x]));
}

// ---- the field ----

/// What the field shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    /// What stands in the empty field, if it is not a password that is asked for.
    pub prompt: Option<String>,
    /// What was typed, if it may be seen.
    pub shown: Option<String>,
    /// How many characters are typed. Only their number ever comes here.
    pub typed: usize,
    pub caret: bool,
    /// From the middle, while it shakes.
    pub shift: f64,
    pub hint: String,
    /// How long the password has been checked, once that shows.
    pub busy: Option<std::time::Duration>,
}
/// Before that nothing turns. The Mac waits too (startProgressIndicatorAfterDelay:), but how long is in loginwindow, which is encrypted: a guess.
pub const PATIENCE: std::time::Duration = std::time::Duration::from_millis(500);
impl Field {
    /// Since when it has been checked.
    pub fn busy(since: Option<std::time::Instant>) -> Option<std::time::Duration> {
        since.map(|s| s.elapsed()).filter(|t| *t >= PATIENCE)
    }
}

/// NSImage(Threshold) hasPeakBrightnessHigherThanThreshold: 0.76 of any pixel, as device grey. Then the field is dark.
pub fn bright(wall: &Picture, p: &Places, scale: f64) -> bool {
    let mut peak = 0f32;
    let a = p.area(p.field[0], p.field[1], p.field[2], p.field[3], scale);
    // ColorSync: the luminance for D50 with sRGB's curve (measured with NSColor for eight colours)
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    wall.cut(a).px.iter().for_each(|c| peak = peak.max(0.2225 * linear(c[0]) + 0.7169 * linear(c[1]) + 0.0606 * linear(c[2])));
    let peak = if peak <= 0.003_130_8 { peak * 12.92 } else { 1.055 * peak.powf(1. / 2.4) - 0.055 };
    peak > 0.76
}

/// Draws the field and the line below over `to`, which has everything else.
pub fn field(to: &mut Picture, p: &Places, scale: f64, dark: bool, f: &Field) {
    let [x, y, w, h] = p.field;
    let a = p.area(x + f.shift, y, w, h, scale);
    let content = mask(a.w, a.h, scale, |c| {
        if f.typed == 0 {
            Text::new(c, f.prompt.as_deref().unwrap_or("Enter Password"), 13., "Medium", Some(w - 28.), 1).show(c, 14., 19., (1., 1., 1., PLACEHOLDER));
        }
        c.rectangle(13., 0., w - 13. - if f.typed > 0 { 28. } else { 14. }, h);
        c.clip();
        let dots = Text::new(c, &f.shown.clone().unwrap_or_else(|| "•".repeat(f.typed.min(200))), 13., "Medium", None, 1);
        let room = w - 14. - 28. - 2.;
        let wide = if f.typed > 0 { dots.w } else { 0. };
        let from = 14. - (wide - room).max(0.);
        if f.typed > 0 {
            let _ = c.save();
            c.translate(from.fract(), 0.);
            dots.show(c, from.trunc(), 19., WHITE);
            let _ = c.restore();
        }
        if f.caret {
            crate::draw::colour(c, WHITE);
            c.rectangle((from + wide).round() - 1., 6., 2., 16.); // NSTextInsertionIndicator
            let _ = c.fill();
        }
        c.reset_clip();
        if f.typed > 0 {
            symbol(c, "go", (w - 14., h / 2.), 26. / 24., SECONDARY);
        }
    });
    // LUI2TintView, plusL: grey 0.486, or black over a bright wallpaper; in it LUI2DarkenView with the text, black, opacity 0.4
    glass(to, a, scale, 14., if dark { 0. } else { 0.486 * 0.6 }, 0.4, &content);
    // LUI2AuthHintViewController: the spinner and the hint in one row, 6 apart, with the same upper edge
    let wide = if f.hint.is_empty() { 0. } else { crate::draw::width(&f.hint, 12., "Semi-Bold").min(500.) };
    let turns = if f.busy.is_none() { 0. } else if wide > 0. { 22. } else { 16. };
    let left = p.w / 2. - (wide + turns) / 2.;
    if let Some(age) = f.busy {
        let (x, y) = (left.round(), p.hint.round() - (12. * ASCENT).round());
        let a = p.area(x, y, 16., 16., scale);
        let ink = mask(a.w, a.h, scale, |c| crate::draw::spinner(c, true, (0., 0.), age));
        to.each(a, |i, j, q| *q = mix(*q, [1.; 3], ink[j * a.w + i]));
    }
    if !f.hint.is_empty() {
        shaded(to, p, scale, (left + turns, p.hint.round()), 6., 0.5, wide, |c, x, y| {
            Text::new(c, &f.hint, 12., "Semi-Bold", Some(504.), 1).show(c, x, y, WHITE);
        });
    }
}
/// LUI2TextFieldBackgroundView: 30 of blur within its bounds, saturation 1.6, grey 0.157 at 0.4 and at least 0.08. `tint` and the content are added to it.
pub fn glass(to: &mut Picture, a: Area, scale: f64, r: f64, tint: f32, strength: f32, content: &[f32]) {
    let mut glass = to.cut(a);
    blur(&mut glass, (30. * scale) as f32);
    let (cx, cy, r) = (a.w as f32 / 2., a.h as f32 / 2., (r * scale) as f32);
    to.each(a, |i, j, q| {
        let k = j * a.w + i;
        let b = glass.px[k];
        let grey = 0.213 * b[0] + 0.715 * b[1] + 0.072 * b[2];
        let b = b.map(|v| ((grey + 1.6 * (v - grey)).clamp(0., 1.) * 0.6 + 0.157 * 0.4).max(0.08));
        let b = b.map(|v| (v + tint + content[k] * strength).min(1.));
        let (dx, dy) = (((i as f32 + 0.5 - cx).abs() - (cx - r)).max(0.), ((j as f32 + 0.5 - cy).abs() - (cy - r)).max(0.));
        *q = mix(*q, b, (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.));
    });
}
const PLACEHOLDER: f64 = 0.5; // placeholderTextColor in this view: 51 of 255 brighter, which is 0.4 * 0.5
const SECONDARY: f64 = 0.55; // secondaryLabelColor, dark

/// LUIShakeAnimator: 14 points, 0.4 s, NSAnimation's curve 4 (NSAnimation currentValue, AppKit 7ff806fffafb).
pub fn shake(seconds: f64) -> Option<f64> {
    let p = seconds / 0.4;
    if !(0. ..1.).contains(&p) {
        return None;
    }
    let fade = if p < 0.5 { 1. } else { (-0.8 * p).exp() };
    let value = (p * 18.849_555_921_5).sin() * 0.5 * fade + 0.5;
    Some((value.clamp(0., 1.) - 0.5) * 28.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_has_at_most_four_lines() {
        assert!(wrapped("", 400., 4).is_empty());
        assert_eq!(wrapped("Lost?\nCall me.", 400., 4), ["Lost?", "Call me."]);
        assert_eq!(wrapped(&"word ".repeat(300), 400., 4).len(), 4);
        assert!(wrapped(&"m".repeat(300), 400., 4).iter().take(3).all(|l| crate::draw::width(l, 13., "") <= 400.));
    }
    #[test]
    fn at_1080_everything_is_where_macos_has_it() {
        let p = places(1920., 1080.);
        assert_eq!((p.field, p.name, p.picture), ([880., 967., 160., 28.], 949., [933., 865., 54.]));
        assert_eq!((p.date_top, (p.clock_baseline * 10.).round()), (97., 2560.));
        assert_eq!(p.hint, 1015.);
    }
    #[test]
    fn the_shake_starts_and_ends_in_the_middle() {
        assert_eq!(shake(0.), Some(0.));
        assert_eq!(shake(0.4), None);
        assert!((shake(0.4 / 12.).unwrap() - 14.).abs() < 1e-6); // a quarter of the first of three swings
        assert!(shake(0.399).unwrap().abs() < 0.35);
    }
}
