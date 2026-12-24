//! Text through the system's Pango (font fallback, emoji, ellipsis), shapes and the measured colours of macOS 26.7.4.
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use cairo::Context;
use std::ffi::{CString, c_char, c_int, c_void};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn has(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn moved(self, x: f64, y: f64) -> Rect {
        Rect { x: self.x + x, y: self.y + y, ..self }
    }
    pub fn union(self, o: Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        rect(x, y, (self.x + self.w).max(o.x + o.w) - x, (self.y + self.h).max(o.y + o.h) - y)
    }
    pub fn grown(self, by: f64) -> Rect {
        rect(self.x - by, self.y - by, self.w + 2. * by, self.h + 2. * by)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    /// No glass plugin, or it does not draw on this monitor: panels need a background of their own.
    pub plain: bool,
    /// Pixels a point of the monitor.
    pub scale: f64,
}

/// The fewest points that are whole pixels at this scale, 4 at 1.25: pictures of such sizes at such places are shown without being resized.
/// Scales are in steps of 1/120, as Wayland has them.
pub fn grid(scale: f64) -> f64 {
    let (mut a, mut b) = ((scale * 120.).round().max(1.) as u32, 120);
    while b > 0 {
        (a, b) = (b, a % b);
    }
    120. / a as f64
}

/// A picture of this many points, drawn on in points.
pub fn canvas(w: f64, h: f64, scale: f64) -> Result<cairo::ImageSurface, cairo::Error> {
    let image = cairo::ImageSurface::create(cairo::Format::ARgb32, (w * scale).round() as i32, (h * scale).round() as i32)?;
    image.set_device_scale(scale, scale);
    Ok(image)
}

/// The small round NSProgressIndicator: 24 steps in 0.8 s; each of the 8 spokes does the same 3 steps after the one before it.
#[allow(dead_code)] // not every program waits for something
const STEPS: [f64; 24] = [
    0.275, 0.267, 0.255, 0.243, 0.227, 0.216, 0.200, 0.192, 0.180, 0.169, 0.153, 0.137, 0.125, 0.118, 0.106, 0.094, 0.082, 0.071, 0.063, 0.051, 0.039, 0.047, 0.122, 0.200,
];
#[allow(dead_code)]
pub const SPIN: std::time::Duration = std::time::Duration::from_micros(33_333);
/// 16 by 16, from its upper left corner, white or black.
#[allow(dead_code)]
pub fn spinner(c: &Context, white: bool, at: (f64, f64), age: std::time::Duration) {
    let (step, v) = ((age.as_secs_f64() / 0.8 * 24.) as usize, white as u8 as f64);
    let _ = c.save();
    c.translate(at.0 + 8., at.1 + 8.);
    for spoke in 0..8 {
        fill(c, rect(-1., -8., 2., 4.9), 1., (v, v, v, STEPS[(step + 24 - 3 * spoke) % 24]));
        c.rotate(std::f64::consts::FRAC_PI_4);
    }
    let _ = c.restore();
}

/// What the plugin knows a held knob by: Recipe::Knob of overlay.rs.
#[allow(dead_code)] // not every program that has this file has a window
pub const KNOB: i32 = 17;
/// A held knob, put on whole pixels as SwiftUI does it: both edges go down. And the size of its marker's buffer, which says what is missing from
/// whole points to its edges, in quarters (addKnobs in plugin/main.cpp).
pub fn on_pixels(r: Rect, scale: f64) -> (Rect, i32) {
    let down = |v: f64| ((v * scale + 1e-6).floor() / scale * 4.).round() / 4.;
    let r = rect(down(r.x), down(r.y), down(r.x + r.w) - down(r.x), down(r.y + r.h) - down(r.y));
    let more = |v: f64| ((v - v.floor()) * 4.).round() as i32;
    (r, 1 + (more(r.x) | more(r.y) << 2 | more(r.w) << 4 | more(r.h) << 6))
}

/// Puts a place on a whole pixel.
pub fn snap(c: &Context, at: f64) -> f64 {
    let scale = dense(c);
    (at * scale).round() / scale
}

/// A line between two parts, one point high, on whole pixels.
pub fn line(c: &Context, x: f64, y: f64, w: f64, ink: Rgba) {
    let one = (dense(c).round().max(1.)) / dense(c);
    fill(c, rect(snap(c, x), snap(c, y), snap(c, x + w) - snap(c, x), one), 0., ink);
}

/// Pixels a point of what this draws on.
pub fn dense(c: &Context) -> f64 {
    c.target().device_scale().0
}

pub type Rgba = (f64, f64, f64, f64);

/// Name; controlAccentColor, selectedContentBackgroundColor and a menu's chosen row, each light and dark.
#[rustfmt::skip]
pub const ACCENTS: [(&str, [(f64, f64, f64); 6]); 8] = [
    ("blue", [(0., 0.4784, 1.), (0., 0.4784, 1.), (0., 0.3922, 0.8824), (0., 0.349, 0.8196), (0.03922, 0.5098, 1.), (0.0902, 0.4824, 0.898)]),
    ("purple", [(0.5843, 0.2392, 0.5882), (0.6471, 0.3137, 0.6549), (0.4902, 0.1647, 0.4941), (0.502, 0.2039, 0.5098), (0.63704, 0.10863, 0.65119), (0.79961, 0.17872, 0.79706)]),
    ("pink", [(0.9686, 0.3098, 0.6196), (0.9686, 0.3098, 0.6196), (0.851, 0.2314, 0.5255), (0.7882, 0.2, 0.4745), (0.92172, 0.31888, 0.59918), (0.90136, 0.29313, 0.57044)]),
    ("red", [(0.8784, 0.2196, 0.2431), (1., 0.3216, 0.3412), (0.7686, 0.149, 0.1686), (0.8196, 0.2078, 0.2235), (0.8663, 0.12782, 0.15545), (0.9347, 0.25044, 0.2678)]),
    ("orange", [(0.9686, 0.5098, 0.1059), (0.9686, 0.5098, 0.1059), (0.851, 0.4196, 0.0392), (0.7882, 0.3765, 0.0118), (0.96343, 0.4426, 0.), (0.95836, 0.44973, 0.)]),
    ("yellow", [(1., 0.7804, 0.149), (1., 0.7765, 0.), (0.8824, 0.6745, 0.0824), (0.8196, 0.6196, 0.), (0.94292, 0.70589, 0.0085145), (0.91605, 0.68908, 0.01638)]),
    ("green", [(0.3843, 0.7294, 0.2745), (0.3843, 0.7294, 0.2745), (0.302, 0.6275, 0.2), (0.2627, 0.5765, 0.1647), (0.26293, 0.68712, 0.12949), (0.29619, 0.69554, 0.17601)]),
    ("graphite", [(0.5961, 0.5961, 0.5961), (0.549, 0.549, 0.549), (0.502, 0.502, 0.502), (0.4118, 0.4118, 0.4118), (0.9647, 0.9647, 0.9647), (0.1569, 0.1569, 0.1569)]),
];
static ACCENT: AtomicUsize = AtomicUsize::new(0);
pub fn set_accent(name: &str) {
    ACCENT.store(ACCENTS.iter().position(|a| a.0 == name).unwrap_or(0), Relaxed);
}

impl Look {
    fn ink(&self, dark: f64, light: f64) -> Rgba {
        if self.dark { (1., 1., 1., dark) } else { (0., 0., 0., light) }
    }
    pub fn label(&self) -> Rgba {
        self.ink(0.847, 0.847)
    }
    pub fn secondary(&self) -> Rgba {
        self.ink(0.549, 0.498)
    }
    pub fn tertiary(&self) -> Rgba {
        self.ink(0.247, 0.259)
    }
    pub fn quaternary(&self) -> Rgba {
        self.ink(0.098, 0.098)
    }
    pub fn quinary(&self) -> Rgba {
        self.ink(0.047, 0.047)
    }
    pub fn ink_track(&self) -> Rgba {
        self.ink(0.2, 0.12)
    }
    /// Track of an active slider.
    pub fn track(&self) -> Rgba {
        self.ink(0.098, 0.098)
    }
    pub fn separator(&self) -> Rgba {
        self.ink(0.098, 0.098)
    }
    pub fn accent(&self) -> Rgba {
        self.accents(0)
    }
    /// Behind a chosen row of a list with the keyboard's focus.
    pub fn chosen(&self) -> Rgba {
        self.accents(2)
    }
    fn accents(&self, first: usize) -> Rgba {
        let (r, g, b) = ACCENTS[ACCENT.load(Relaxed)].1[first + self.dark as usize];
        (r, g, b, 1.)
    }
}

pub fn colour(c: &Context, (r, g, b, a): Rgba) {
    c.set_source_rgba(r, g, b, a);
}

pub fn rounded(c: &Context, r: Rect, radius: f64) {
    use std::f64::consts::FRAC_PI_2 as Q;
    let radius = radius.min(r.w / 2.).min(r.h / 2.).max(0.);
    let (left, right, top, bottom) = (r.x + radius, r.x + r.w - radius, r.y + radius, r.y + r.h - radius);
    c.new_path();
    for (i, (x, y)) in [(right, top), (right, bottom), (left, bottom), (left, top)].into_iter().enumerate() {
        c.arc(x, y, radius, Q * (i as f64 - 1.), Q * i as f64);
    }
    c.close_path();
}

pub fn fill(c: &Context, r: Rect, radius: f64, ink: Rgba) {
    rounded(c, r, radius);
    colour(c, ink);
    let _ = c.fill();
}

fn cdf(x: f64) -> f64 {
    0.5 + 0.5 * x.signum() * (1. - (-0.6366 * x * x).exp()).sqrt()
}
/// Alpha of `shadow` for the pixels from x0, y0 on.
fn shade(r: Rect, radius: f64, sigma: f64, (x0, y0, w, h): (f64, f64, i32, i32)) -> Option<cairo::ImageSurface> {
    let mut mask = cairo::ImageSurface::create(cairo::Format::A8, w, h).ok()?;
    let (radius, rows) = (radius.min(r.w / 2.).min(r.h / 2.), r.h.ceil().max(1.) as i32);
    let step = r.h / rows as f64;
    // How far the rows of the shape are in from the sides. Those between the corners are all alike, so they count as one.
    let mut bands: Vec<(f64, i32, i32)> = vec![];
    for i in 0..rows {
        let y = (i as f64 + 0.5) * step;
        let d = (radius - y).max(y - (r.h - radius)).max(0.);
        let inset = radius - (radius * radius - d * d).max(0.).sqrt();
        match bands.last_mut() {
            Some(b) if b.0 == inset => b.2 = i + 1,
            _ => bands.push((inset, i, i + 1)),
        }
    }
    let across: Vec<Vec<f64>> = (0..w).map(|x| {
        let px = x0 + x as f64 + 0.5;
        bands.iter().map(|b| cdf((r.x + r.w - b.0 - px) / sigma) - cdf((r.x + b.0 - px) / sigma)).collect()
    }).collect();
    let stride = mask.stride() as usize;
    let mut data = mask.data().ok()?;
    for y in 0..h as usize {
        let py = y0 + y as f64 + 0.5;
        let weight: Vec<f64> = bands.iter().map(|b| cdf((r.y + b.2 as f64 * step - py) / sigma) - cdf((r.y + b.1 as f64 * step - py) / sigma)).collect();
        for (x, across) in across.iter().enumerate() {
            let v: f64 = weight.iter().zip(across).map(|(w, a)| w * a).sum();
            data[y * stride + x] = (v * 255.).round().clamp(0., 255.) as u8;
        }
    }
    drop(data);
    Some(mask)
}

/// `shadow(color: black at alpha, radius: sigma, y: down)` of SwiftUI: a Gaussian with that sigma around a capsule or rounded rectangle.
pub fn shadow(c: &Context, r: Rect, radius: f64, sigma: f64, down: f64, alpha: f64) {
    thread_local!(static DONE: std::cell::RefCell<std::collections::HashMap<[u64; 6], cairo::ImageSurface>> = std::cell::RefCell::default());
    let shape = r.moved(0., down);
    let area = shape.grown((sigma * 3.).ceil());
    let (x0, y0, w, h) = (area.x.floor(), area.y.floor(), area.w.ceil() as i32 + 1, area.h.ceil() as i32 + 1);
    // The same shape elsewhere has the same shadow
    let at = shape.moved(-x0, -y0);
    let key = [at.x, at.y, at.w, at.h, radius, sigma].map(f64::to_bits);
    let mask = DONE.with_borrow_mut(|done| {
        if done.len() > 40 {
            done.clear();
        }
        if !done.contains_key(&key) {
            done.insert(key, shade(at, radius, sigma, (0., 0., w, h))?);
        }
        done.get(&key).cloned()
    });
    if let Some(mask) = mask {
        colour(c, (0., 0., 0., alpha));
        let _ = c.mask_surface(&mask, x0, y0);
    }
}

/// A menu's chosen row without the plugin: its layers over middle grey, since what is behind the menu is not known here.
pub fn selection(c: &Context, look: Look, r: Rect, radius: f64) {
    let accent = ACCENT.load(Relaxed);
    if ACCENTS[accent].0 == "graphite" {
        // Another recipe: a grey over what is behind at .8 or .84, then .25 more or less
        let v = if look.dark { 0.8 * 0.1569 + 0.2 * 0.5 + 0.25 } else { 0.84 * 0.9647 + 0.16 * 0.5 - 0.25 };
        return fill(c, r, radius, (v, v, v, 1.));
    }
    let (red, green, blue) = ACCENTS[accent].1[4 + look.dark as usize];
    let over = |s: f64| 0.25 * ((1. - 2. * s) * 0.25 + s) + 0.75 * s; // softLightBlendMode over .5, then the accent at .75
    fill(c, r, radius, (over(red), over(green), over(blue), 1.));
}

pub fn circle(c: &Context, x: f64, y: f64, radius: f64, ink: Rgba) {
    c.new_path();
    c.arc(x, y, radius, 0., std::f64::consts::TAU);
    colour(c, ink);
    let _ = c.fill();
}

unsafe extern "C" {
    fn pango_cairo_create_layout(c: *mut cairo::ffi::cairo_t) -> *mut c_void;
    fn pango_layout_set_text(layout: *mut c_void, text: *const c_char, length: c_int);
    fn pango_layout_set_width(layout: *mut c_void, width: c_int);
    fn pango_layout_set_height(layout: *mut c_void, height: c_int);
    fn pango_layout_set_ellipsize(layout: *mut c_void, mode: c_int);
    fn pango_layout_set_wrap(layout: *mut c_void, mode: c_int);
    fn pango_layout_get_size(layout: *mut c_void, w: *mut c_int, h: *mut c_int);
    fn pango_layout_get_baseline(layout: *mut c_void) -> c_int;
    fn pango_layout_get_line_count(layout: *mut c_void) -> c_int;
    fn pango_layout_set_spacing(layout: *mut c_void, spacing: c_int);
    fn g_object_unref(object: *mut c_void);
}
const SCALE: f64 = 1024.; // PANGO_SCALE

/// One run of text. `width` ellipsizes it, `lines` allows more than one line.
pub struct Text {
    layout: *mut c_void,
    pub w: f64,
    pub h: f64,
    pub baseline: f64,
    size: f64,
}

impl Text {
    pub fn new(c: &Context, text: &str, size: f64, weight: &str, width: Option<f64>, lines: i32) -> Self {
        let clean: String = text.chars().filter(|&ch| ch != '\0').collect();
        let clean = CString::new(clean).unwrap_or_default();
        // SAFETY: plain calls into Pango with a live cairo context; the layout is released in drop.
        unsafe {
            let layout = pango_cairo_create_layout(c.to_raw_none());
            crate::font::set(layout, size, weight);
            pango_layout_set_text(layout, clean.as_ptr(), -1);
            if let Some(w) = width {
                pango_layout_set_width(layout, (w.max(0.) * SCALE) as c_int);
                pango_layout_set_height(layout, -lines);
                pango_layout_set_wrap(layout, 2); // word, then char
                pango_layout_set_ellipsize(layout, 3); // at the end
            }
            let (mut w, mut h) = (0, 0);
            pango_layout_get_size(layout, &mut w, &mut h);
            let baseline = pango_layout_get_baseline(layout) as f64 / SCALE;
            Self { layout, w: w as f64 / SCALE, h: h as f64 / SCALE, baseline, size }
        }
    }
    pub fn lines(&self) -> f64 {
        // SAFETY: as in new.
        unsafe { pango_layout_get_line_count(self.layout).max(1) as f64 }
    }
    /// Sets the distance from line to line.
    pub fn pitch(mut self, pitch: f64) -> Self {
        // SAFETY: as in new.
        unsafe {
            let lines = pango_layout_get_line_count(self.layout).max(1) as f64;
            pango_layout_set_spacing(self.layout, ((pitch - self.h / lines) * SCALE) as c_int);
            self.h = pitch * lines;
        }
        self
    }
    /// Draws with the first baseline at y.
    pub fn show(&self, c: &Context, x: f64, y: f64, ink: Rgba) {
        colour(c, ink);
        let light = 0.2126 * ink.0 + 0.7152 * ink.1 + 0.0722 * ink.2;
        crate::font::show(c, self.layout, (snap(c, x), snap(c, y) - self.baseline), self.size, light); // baselines are on whole pixels
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        // SAFETY: created in new, released once.
        unsafe { g_object_unref(self.layout) };
    }
}

pub fn text(c: &Context, string: &str, size: f64, weight: &str, at: (f64, f64), width: Option<f64>, ink: Rgba) -> f64 {
    let t = Text::new(c, string, size, weight, width, 1);
    t.show(c, at.0, at.1, ink);
    t.w
}

/// How wide a text is, for places that are needed without drawing.
pub fn width(string: &str, size: f64, weight: &str) -> f64 {
    thread_local!(static C: Option<Context> = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).and_then(|s| Context::new(&s)).ok());
    C.with(|c| c.as_ref().map_or(0., |c| Text::new(c, string, size, weight, None, 1).w))
}

pub fn centred(c: &Context, string: &str, size: f64, weight: &str, middle: f64, y: f64, width: f64, ink: Rgba) {
    let t = Text::new(c, string, size, weight, Some(width), 1);
    t.show(c, middle - t.w / 2., y, ink);
}

/// Width of one line, without a surface.
pub fn measure(string: &str, size: f64, weight: &str) -> f64 {
    let Ok(s) = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1) else { return 0. };
    Context::new(&s).map_or(0., |c| Text::new(&c, string, size, weight, None, 1).w)
}

/// An icon that is held down or has its menu open: DOCKTileLayer's filter `multiplyColor` with grey .4 (0x100035026).
pub fn darkened(c: &Context, sizes: &[cairo::ImageSurface], r: Rect) {
    c.push_group();
    image(c, sizes, r, 1.);
    c.set_operator(cairo::Operator::Atop);
    colour(c, (0., 0., 0., 0.6));
    let _ = c.paint();
    if c.pop_group_to_source().is_ok() {
        let _ = c.paint();
    }
}

pub fn image(c: &Context, sizes: &[cairo::ImageSurface], r: Rect, alpha: f64) {
    let wide = r.w * dense(c);
    let Some(image) = sizes.iter().rev().find(|i| i.width() as f64 >= wide).or(sizes.first()) else { return };
    let _ = c.save();
    c.translate(r.x, r.y);
    c.scale(r.w / image.width() as f64, r.h / image.height() as f64);
    if c.set_source_surface(image, 0., 0.).is_ok() {
        c.source().set_filter(cairo::Filter::Bilinear);
        let _ = c.paint_with_alpha(alpha);
    }
    let _ = c.restore();
}

/// NotificationCenter's headings (PrimaryShadowTextModifier, 0x1001a4431): always white, with two shadows of black.
pub fn shadowed(c: &Context, string: &str, size: f64, weight: &str, at: (f64, f64)) -> Result<(), cairo::Error> {
    const SHADOWS: [(f64, f64, f64); 2] = [(1., 1., 0.4), (8., 2., 0.2)]; // blur, down, opacity
    const ROOM: f64 = 24.;
    thread_local! {
        static DONE: std::cell::RefCell<std::collections::HashMap<(String, i32), cairo::ImageSurface>> = std::cell::RefCell::default();
    }
    let text = Text::new(c, string, size, weight, None, 1);
    let shadow = DONE.with_borrow_mut(|done| -> Result<_, cairo::Error> {
        if done.len() > 40 {
            done.clear();
        }
        let key = (string.to_string(), size as i32);
        if !done.contains_key(&key) {
            let (w, h) = ((text.w + 2. * ROOM).ceil() as usize, (text.h + 2. * ROOM).ceil() as usize);
            let mut sum = vec![0f64; w * h]; // what is left of the light
            sum.fill(1.);
            for (sigma, down, opacity) in SHADOWS {
                let mut mask = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)?;
                let to = Context::new(&mask)?;
                let t = Text::new(&to, string, size, weight, None, 1);
                t.show(&to, ROOM, ROOM + t.baseline + down, (0., 0., 0., 1.));
                drop((t, to));
                let stride = mask.stride() as usize;
                let data = mask.data().map_err(|_| cairo::Error::SurfaceTypeMismatch)?;
                let alpha: Vec<f64> = (0..w * h).map(|i| data[i / w * stride + i % w * 4 + 3] as f64 / 255.).collect();
                sum.iter_mut().zip(blurred(&alpha, w, h, sigma)).for_each(|(s, a)| *s *= 1. - a * opacity);
            }
            let mut out = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)?;
            let stride = out.stride() as usize;
            let mut data = out.data().map_err(|_| cairo::Error::SurfaceTypeMismatch)?;
            (0..w * h).for_each(|i| data[i / w * stride + i % w * 4 + 3] = ((1. - sum[i]) * 255.).round() as u8);
            drop(data);
            done.insert(key.clone(), out);
        }
        Ok(done[&key].clone())
    })?;
    c.set_source_surface(&shadow, (at.0 - ROOM).round(), (at.1 - text.baseline - ROOM).round())?;
    c.paint()?;
    text.show(c, at.0, at.1, Look { dark: true, plain: false, scale: 1. }.label());
    Ok(())
}

/// Three box blurs, which are close to a Gaussian with this sigma and cost the same for any.
/// A wide blur leaves nothing finer than two pixels, so it is done on a picture of half the size: a quarter of the work, or a sixteenth.
pub fn soften(image: &mut cairo::ImageSurface, sigma: f64) -> Result<(), cairo::Error> {
    let scale = image.device_scale().0;
    if scale != 1. {
        image.set_device_scale(1., 1.);
        let done = soften(image, sigma * scale);
        image.set_device_scale(scale, scale);
        return done;
    }
    if sigma > 5. {
        let (w, h) = (image.width(), image.height());
        let scaled = |from: &cairo::ImageSurface, to: &Context, by: f64| {
            to.scale(by, by);
            to.set_operator(cairo::Operator::Source);
            to.set_source_surface(from, 0., 0.)?;
            to.source().set_filter(cairo::Filter::Bilinear);
            to.paint()
        };
        let mut half = cairo::ImageSurface::create(cairo::Format::ARgb32, (w + 1) / 2, (h + 1) / 2)?;
        scaled(image, &Context::new(&half)?, 0.5)?;
        soften(&mut half, (sigma * sigma - 1.).sqrt() / 2.)?; // going down and up again blurs by about 1
        return scaled(&half, &Context::new(&*image)?, 2.);
    }
    // A box over 2 · reach + 1 pixels and `edge` of the one after it on both sides: that way three of them have exactly the variance sigma².
    let v = sigma * sigma / 3.;
    let reach = ((v * 3. + 0.25).sqrt() - 0.5).floor().max(0.) as usize;
    let r = reach as f64;
    let edge = ((2. * r + 1.) * (v - r * (r + 1.) / 3.) / (2. * ((r + 1.).powi(2) - v))) as f32;
    let part = 1. / (2. * r as f32 + 1. + 2. * edge);
    let (w, h, stride) = (image.width() as usize, image.height() as usize, image.stride() as usize);
    let mut data = image.data().map_err(|_| cairo::Error::SurfaceTypeMismatch)?;
    let mut lines = [vec![[0f32; 4]; w.max(h)], vec![[0f32; 4]; w.max(h)]];
    let mut pass = |start: usize, step: usize, n: usize| {
        let [from, to] = &mut lines;
        (0..n).for_each(|i| (0..4).for_each(|k| from[i][k] = data[start + i * step + k] as f32));
        for _ in 0..3 {
            let mut sum = [0f32; 4];
            (0..reach.min(n)).for_each(|i| (0..4).for_each(|k| sum[k] += from[i][k]));
            for i in 0..n {
                let (new, old) = (from[..n].get(i + reach).copied().unwrap_or_default(), if i > reach { from[i - reach - 1] } else { [0.; 4] });
                let after = from[..n].get(i + reach + 1).copied().unwrap_or_default();
                for k in 0..4 {
                    sum[k] += new[k] - if i > reach { old[k] } else { 0. };
                    to[i][k] = (sum[k] + edge * (after[k] + old[k])) * part;
                }
            }
            std::mem::swap(from, to);
        }
        (0..n).for_each(|i| (0..4).for_each(|k| data[start + i * step + k] = (from[i][k] + 0.5) as u8));
    };
    (0..h).for_each(|y| pass(y * stride, 4, w));
    (0..w).for_each(|x| pass(x * 4, stride, h));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_knobs() {
        // As recorded on macOS at one pixel a point: a knob of 32.0266 × 20.0162 at 19.9867, 1.9926 was drawn as 33 × 21 at 19, 1
        let (r, code) = on_pixels(rect(19.9867, 1.9926, 32.0266, 20.0162), 1.);
        assert_eq!((r.x, r.y, r.w, r.h, code), (19., 1., 33., 21., 1));
        let (r, code) = on_pixels(rect(89.4151, 1.4151, 21.4622, 17.1698), 1.);
        assert_eq!((r.x, r.y, r.w, r.h, code), (89., 1., 21., 17., 1));
        let (r, code) = on_pixels(rect(10.6, 5., 20.2, 16.), 2.);
        assert_eq!((r.x, r.y, r.w, r.h, code), (10.5, 5., 20., 16., 3));
    }

    /// The largest difference to the exact Gaussian, of 255, for a square of 40 in 200.
    fn error(sigma: f64) -> f64 {
        let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, 200, 200).unwrap();
        fill(&Context::new(&image).unwrap(), rect(80., 80., 40., 40.), 0., (0., 0., 0., 1.));
        let sharp: Vec<f64> = image.data().unwrap().chunks(4).map(|p| p[3] as f64).collect();
        soften(&mut image, sigma).unwrap();
        let right = blurred(&sharp, 200, 200, sigma);
        image.data().unwrap().chunks(4).zip(&right).map(|(p, r)| (p[3] as f64 - r).abs()).fold(0., f64::max)
    }

    #[test]
    fn baselines_on_pixels() {
        for scale in [1., 1.25, 1.5, 2.] {
            for y in [30., 31., 32., 33.] {
                let mut image = canvas(100., 50., scale).unwrap();
                text(&Context::new(&image).unwrap(), "HHHH", 20., "", (4., y), None, (0., 0., 0., 1.));
                let (w, h, stride) = (image.width() as usize, image.height() as usize, image.stride() as usize);
                let data = image.data().unwrap();
                let rows: Vec<u32> = (0..h).map(|y| (0..w).map(|x| data[y * stride + x * 4 + 3] as u32).sum()).collect();
                let last = rows.iter().rposition(|r| *r > 0).unwrap();
                // The letters end within one pixel: below the last full row there is less than half of one (the outlines are a little thicker).
                let part = if rows[last] * 10 > rows[last - 2] * 9 { 0. } else { rows[last] as f64 / rows[last - 2] as f64 };
                assert!(part < 0.45, "{scale} {y}: {part}");
            }
        }
    }

    #[test]
    fn blur_is_a_gaussian() {
        // Three boxes are not quite a Gaussian: measured 1.4 to 4.5 up to 12 and 6.5 at 20, with no step where it changes to half the size at 5.
        for (sigma, most) in [(0.5, 2.), (1., 2.), (4., 5.), (4.99, 5.), (5.01, 5.), (12., 5.), (20., 7.)] {
            assert!(error(sigma) < most, "{sigma}: {}", error(sigma));
        }
    }
}

fn blurred(from: &[f64], w: usize, h: usize, sigma: f64) -> Vec<f64> {
    let reach = (3. * sigma).ceil() as i64;
    let weights: Vec<f64> = (-reach..=reach).map(|i| (-(i * i) as f64 / (2. * sigma * sigma)).exp()).collect();
    let all: f64 = weights.iter().sum();
    let pass = |from: &[f64], step: i64, of: i64, place: &dyn Fn(usize) -> i64| -> Vec<f64> {
        (0..w * h).map(|i| {
            let p = place(i);
            weights.iter().enumerate().map(|(k, v)| (k as i64 - reach, v)).filter(|(d, _)| (0..of).contains(&(p + d))).map(|(d, v)| from[(i as i64 + d * step) as usize] * v).sum::<f64>() / all
        }).collect()
    };
    let across = pass(from, 1, w as i64, &|i| (i % w) as i64);
    pass(&across, w as i64, h as i64, &|i| (i / w) as i64)
}

#[cfg(test)]
mod shadow_tests {
    use super::*;

    /// Every row on its own, as the shadow is defined.
    fn slowly(r: Rect, radius: f64, sigma: f64, (w, h): (i32, i32)) -> Vec<u8> {
        let (radius, rows) = (radius.min(r.w / 2.).min(r.h / 2.), r.h.ceil() as i32);
        let step = r.h / rows as f64;
        (0..w * h).map(|i| {
            let (px, py) = ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
            let v: f64 = (0..rows).map(|i| {
                let y = (i as f64 + 0.5) * step;
                let d = (radius - y).max(y - (r.h - radius)).max(0.);
                let inset = radius - (radius * radius - d * d).max(0.).sqrt();
                (cdf((r.y + (i + 1) as f64 * step - py) / sigma) - cdf((r.y + i as f64 * step - py) / sigma)) * (cdf((r.x + r.w - inset - px) / sigma) - cdf((r.x + inset - px) / sigma))
            }).sum();
            (v * 255.).round().clamp(0., 255.) as u8
        }).collect()
    }
    #[test]
    fn shadows_are_quick_and_the_same() {
        for (r, radius, sigma) in [(rect(36., 40., 90., 70.), 18., 12.), (rect(30.4, 35.3, 73., 36.), 18., 10.), (rect(20., 20., 40.5, 80.2), 0., 5.)] {
            let size = ((r.w + 2. * r.x) as i32, (r.h + 2. * r.y) as i32);
            let mut quick = shade(r, radius, sigma, (0., 0., size.0, size.1)).unwrap();
            let stride = quick.stride() as usize;
            let (data, slow) = (quick.data().unwrap(), slowly(r, radius, sigma, size));
            // The sum in another order can round the other way
            assert!((0..slow.len()).all(|i| data[i / size.0 as usize * stride + i % size.0 as usize].abs_diff(slow[i]) <= 1));
        }
        let start = std::time::Instant::now();
        shade(rect(36., 40., 192., 420.), 18., 12., (0., 0., 265, 493)).unwrap();
        // What people get is optimised; a debug build only has to be not much worse
        let most = if cfg!(debug_assertions) { 300 } else { 60 };
        assert!(start.elapsed().as_millis() < most, "{:?}", start.elapsed());
    }
}
