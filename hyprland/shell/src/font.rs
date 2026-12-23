//! Apple's system font, if its file is on this computer. It is never in the repository. Without it, the closest free font.
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

/// Adwaita Sans comes from Inter, the free font closest to San Francisco. Pango takes the first one it has.
const FREE: &CStr = c"SF Pro Text,Inter,Adwaita Sans,Cantarell,sans-serif";
const APPLE: &CStr = c".SF NS";
const SCALE: f64 = 1024.; // PANGO_SCALE

#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
}
unsafe extern "C" {
    fn pango_cairo_show_layout(c: *mut cairo::ffi::cairo_t, layout: *mut c_void);
    fn pango_font_description_new() -> *mut c_void;
    fn pango_attr_list_new() -> *mut c_void;
    fn pango_attr_list_insert(list: *mut c_void, attribute: *mut c_void);
    fn pango_attr_list_unref(list: *mut c_void);
    fn pango_attr_font_features_new(features: *const c_char) -> *mut c_void;
    fn pango_layout_set_attributes(layout: *mut c_void, list: *mut c_void);
    fn pango_font_description_set_family(font: *mut c_void, family: *const c_char);
    fn pango_font_description_set_weight(font: *mut c_void, weight: c_int);
    fn pango_font_description_set_absolute_size(font: *mut c_void, size: f64);
    fn pango_font_description_set_variations(font: *mut c_void, variations: *const c_char);
    fn pango_font_description_free(font: *mut c_void);
    fn pango_layout_set_font_description(layout: *mut c_void, font: *const c_void);
    fn pango_layout_get_context(layout: *mut c_void) -> *mut c_void;
    fn pango_cairo_context_set_resolution(context: *mut c_void, dpi: f64);
    fn pango_layout_context_changed(layout: *mut c_void);
    fn pango_context_set_round_glyph_positions(context: *mut c_void, round: c_int);
    fn pango_cairo_context_set_font_options(context: *mut c_void, options: *const cairo::ffi::cairo_font_options_t);
}

pub fn file(name: &str) -> std::path::PathBuf {
    crate::assets::path(std::path::Path::new("fonts").join(name))
}

/// Loads Apple's font for this program alone the first time.
fn apple() -> bool {
    static LOADED: OnceLock<bool> = OnceLock::new();
    *LOADED.get_or_init(|| {
        let path = file("SFNS.ttf");
        let Some(name) = CString::new(path.as_os_str().as_encoded_bytes()).ok().filter(|_| path.is_file()) else { return false };
        // SAFETY: a plain call with a valid string; null means the configuration in use.
        unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), name.as_ptr()) != 0 }
    })
}

/// For programs that lay text out at 96 dots per inch, such as Waybar: they space Apple's letters for 3/4 of the size. This much per letter
/// makes up for it, from the font's own table. None without the font.
#[allow(dead_code)] // the bar's
pub fn spacing(px: f64) -> Option<f64> {
    const BY: [(f64, f64); 9] = [(11., -0.199), (12., -0.223), (13., -0.251), (14., -0.273), (15., -0.3), (16., -0.312), (17., -0.357), (18., -0.29), (20., -0.137)];
    apple().then(|| BY.iter().rfind(|b| b.0 <= px).unwrap_or(&BY[0]).1)
}

/// Sets the font of a layout: size in points, weight by its name ("", Medium, Semi-Bold, Bold). "Digits": regular, with digits of one width, as `monospacedDigit()`.
pub fn set(layout: *mut c_void, size: f64, weight: &str) {
    let (name, axis) = match weight {
        "Medium" => (500, 510),
        "Semi-Bold" => (600, 590),
        "Bold" => (700, 700),
        _ => (400, 400),
    };
    let apple = apple();
    // SAFETY: plain calls into Pango; `layout` is alive, and what is made here is released here.
    unsafe {
        let font = pango_font_description_new();
        pango_font_description_set_family(font, if apple { APPLE } else { FREE }.as_ptr());
        pango_font_description_set_weight(font, name);
        pango_font_description_set_absolute_size(font, size * SCALE);
        if apple {
            // the optical size is the size in points, 17 to 96
            let axes = CString::new(format!("wght={axis},opsz={}", size.clamp(17., 96.))).unwrap_or_default();
            pango_font_description_set_variations(font, axes.as_ptr());
        }
        pango_layout_set_font_description(layout, font);
        if weight == "Digits" {
            let list = pango_attr_list_new();
            pango_attr_list_insert(list, pango_attr_font_features_new(c"tnum".as_ptr())); // the list owns it now
            pango_layout_set_attributes(layout, list);
            pango_attr_list_unref(list);
        }
        pango_font_description_free(font);
        // glyphs stand where they belong, not on whole pixels, and keep their shape
        if let Ok(mut options) = cairo::FontOptions::new() {
            options.set_hint_style(cairo::HintStyle::None);
            options.set_hint_metrics(cairo::HintMetrics::Off);
            options.set_antialias(cairo::Antialias::Gray);
            let context = pango_layout_get_context(layout);
            pango_cairo_context_set_font_options(context, options.to_raw_none());
            pango_cairo_context_set_resolution(context, 72.); // a point is a pixel: the font's tracking table goes by points
            pango_context_set_round_glyph_positions(context, 0);
            pango_layout_context_changed(layout);
        }
    }
}

// ---- Drawing as CoreGraphics does: every outline a little thicker ----

/// How many pixels CoreGraphics adds to a stem of a font of `px` pixels, by how light the ink is.
fn thicker(px: f64, ink: f64) -> f64 {
    let by = [(0.953, 0.032), (0.797, 0.027), (0.64, 0.022), (0.39, 0.017)].iter().find(|s| ink >= s.0).map_or(0.012, |s| s.1);
    (px * by).min(0.6)
}

#[repr(C)]
struct Glyph {
    id: u32,
    width: c_int,
    x: c_int,
    y: c_int,
    attributes: u32,
}
#[repr(C)]
struct Glyphs {
    count: c_int,
    list: *const Glyph,
}
#[repr(C)]
struct Analysis {
    engines: [*mut c_void; 2],
    font: *mut c_void,
}
#[repr(C)]
struct Item {
    place: [c_int; 3],
    analysis: Analysis,
}
#[repr(C)]
struct Run {
    item: *const Item,
    glyphs: *const Glyphs,
}
#[repr(C)]
struct Box4 {
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
}
unsafe extern "C" {
    fn pango_layout_get_iter(layout: *mut c_void) -> *mut c_void;
    fn pango_layout_iter_free(iter: *mut c_void);
    fn pango_layout_iter_next_run(iter: *mut c_void) -> c_int;
    fn pango_layout_iter_get_run_readonly(iter: *mut c_void) -> *const Run;
    fn pango_layout_iter_get_run_extents(iter: *mut c_void, ink: *mut Box4, logical: *mut Box4);
    fn pango_layout_iter_get_baseline(iter: *mut c_void) -> c_int;
    fn pango_font_get_hb_font(font: *mut c_void) -> *mut c_void;
    fn pango_font_describe(font: *mut c_void) -> *mut c_void;
    fn pango_font_description_get_family(font: *const c_void) -> *const c_char;
    fn pango_cairo_show_glyph_string(c: *mut cairo::ffi::cairo_t, font: *mut c_void, glyphs: *const Glyphs);
}

/// Shows a layout whose corner is at x and y. `size` in points, `ink` from 0, black, to 1, white. The colour is set already.
pub fn show(c: &cairo::Context, layout: *mut c_void, (x, y): (f64, f64), size: f64, ink: f64) {
    if !apple() {
        c.move_to(x, y);
        // SAFETY: the layout is alive.
        return unsafe { pango_cairo_show_layout(c.to_raw_none(), layout) };
    }
    let px = size * c.matrix().xx().hypot(c.matrix().yx()) * crate::draw::dense(c);
    let bold = (thicker(px, ink) / px.max(1e-6)) as f32;
    // SAFETY: Pango's structures are read as its headers have them, within the number of glyphs it gives, while the iterator is alive.
    unsafe {
        let iter = pango_layout_get_iter(layout);
        loop {
            let run = pango_layout_iter_get_run_readonly(iter);
            if !run.is_null() {
                let (font, glyphs) = ((*(*run).item).analysis.font, &*(*run).glyphs);
                let mut place = Box4 { x: 0, y: 0, w: 0, h: 0 };
                pango_layout_iter_get_run_extents(iter, std::ptr::null_mut(), &mut place);
                let mut at = x + place.x as f64 / SCALE;
                let baseline = y + pango_layout_iter_get_baseline(iter) as f64 / SCALE;
                let about = pango_font_describe(font);
                let family = pango_font_description_get_family(about);
                let apples = !family.is_null() && matches!(CStr::from_ptr(family).to_bytes(), b".SF NS" | b"System Font");
                pango_font_description_free(about);
                if apples {
                    let own = hb_font_create_sub_font(pango_font_get_hb_font(font));
                    hb_font_set_synthetic_bold(own, bold, bold, 1);
                    let (mut wide, mut high) = (0, 0);
                    hb_font_get_scale(own, &mut wide, &mut high);
                    let mut to = Pen { c: c.to_raw_none(), x: 0., y: baseline, scale: size / wide.max(1) as f64, last: (0., 0.) };
                    cairo::ffi::cairo_new_path(to.c);
                    for i in 0..glyphs.count.max(0) as usize {
                        let g = &*glyphs.list.add(i);
                        if g.id < 0x0fff_ffff {
                            // HarfBuzz lets the outline grow to both sides, but only upwards
                            (to.x, to.y) = (at + g.x as f64 / SCALE, baseline + g.y as f64 / SCALE + bold as f64 * size / 2.);
                            hb_font_draw_glyph(own, g.id, pen(), (&raw mut to).cast());
                        }
                        at += g.width as f64 / SCALE;
                    }
                    cairo::ffi::cairo_fill(to.c);
                    hb_font_destroy(own);
                } else {
                    c.move_to(at, baseline);
                    pango_cairo_show_glyph_string(c.to_raw_none(), font, glyphs);
                }
            }
            if pango_layout_iter_next_run(iter) == 0 {
                break;
            }
        }
        pango_layout_iter_free(iter);
    }
}

struct Pen {
    c: *mut cairo::ffi::cairo_t,
    x: f64,
    y: f64,
    scale: f64,
    last: (f64, f64),
}
impl Pen {
    fn at(&self, x: f32, y: f32) -> (f64, f64) {
        (self.x + x as f64 * self.scale, self.y - y as f64 * self.scale)
    }
}
/// HarfBuzz's calls turned into a path of cairo.
fn pen() -> *mut c_void {
    static PEN: OnceLock<usize> = OnceLock::new();
    // SAFETY (this and the functions in it): HarfBuzz calls them with the Pen given to hb_font_draw_glyph, whose context is alive.
    unsafe extern "C" fn start(_: *mut c_void, p: *mut c_void, _: *mut c_void, x: f32, y: f32, _: *mut c_void) {
        let p = unsafe { &mut *p.cast::<Pen>() };
        p.last = p.at(x, y);
        unsafe { cairo::ffi::cairo_move_to(p.c, p.last.0, p.last.1) };
    }
    unsafe extern "C" fn line(_: *mut c_void, p: *mut c_void, _: *mut c_void, x: f32, y: f32, _: *mut c_void) {
        let p = unsafe { &mut *p.cast::<Pen>() };
        p.last = p.at(x, y);
        unsafe { cairo::ffi::cairo_line_to(p.c, p.last.0, p.last.1) };
    }
    unsafe extern "C" fn quadratic(_: *mut c_void, p: *mut c_void, _: *mut c_void, cx: f32, cy: f32, x: f32, y: f32, _: *mut c_void) {
        let p = unsafe { &mut *p.cast::<Pen>() };
        let (from, c, to) = (p.last, p.at(cx, cy), p.at(x, y));
        let third = |q: (f64, f64)| (q.0 + (c.0 - q.0) * 2. / 3., q.1 + (c.1 - q.1) * 2. / 3.);
        let (a, b) = (third(from), third(to));
        p.last = to;
        unsafe { cairo::ffi::cairo_curve_to(p.c, a.0, a.1, b.0, b.1, to.0, to.1) };
    }
    unsafe extern "C" fn cubic(_: *mut c_void, p: *mut c_void, _: *mut c_void, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32, _: *mut c_void) {
        let p = unsafe { &mut *p.cast::<Pen>() };
        let (a, b, to) = (p.at(ax, ay), p.at(bx, by), p.at(x, y));
        p.last = to;
        unsafe { cairo::ffi::cairo_curve_to(p.c, a.0, a.1, b.0, b.1, to.0, to.1) };
    }
    unsafe extern "C" fn close(_: *mut c_void, p: *mut c_void, _: *mut c_void, _: *mut c_void) {
        unsafe { cairo::ffi::cairo_close_path((*p.cast::<Pen>()).c) };
    }
    *PEN.get_or_init(|| unsafe {
        let (funcs, none) = (hb_draw_funcs_create(), std::ptr::null_mut());
        hb_draw_funcs_set_move_to_func(funcs, start, none, none);
        hb_draw_funcs_set_line_to_func(funcs, line, none, none);
        hb_draw_funcs_set_quadratic_to_func(funcs, quadratic, none, none);
        hb_draw_funcs_set_cubic_to_func(funcs, cubic, none, none);
        hb_draw_funcs_set_close_path_func(funcs, close, none, none);
        funcs as usize
    }) as _
}

// ---- The big clock of the lock screen, from ADTNumeric.ttc ----

#[repr(C)]
struct Variation {
    tag: u32,
    value: f32,
}
type Move = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, f32, f32, *mut c_void);
type Quadratic = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, f32, f32, f32, f32, *mut c_void);
type Cubic = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, f32, f32, f32, f32, f32, f32, *mut c_void);
type Close = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);

#[link(name = "harfbuzz")]
unsafe extern "C" {
    fn hb_blob_create_from_file_or_fail(file: *const c_char) -> *mut c_void;
    fn hb_face_create(blob: *mut c_void, index: c_uint) -> *mut c_void;
    fn hb_font_create(face: *mut c_void) -> *mut c_void;
    fn hb_font_set_scale(font: *mut c_void, x: c_int, y: c_int);
    fn hb_font_set_variations(font: *mut c_void, list: *const Variation, length: c_uint);
    fn hb_buffer_create() -> *mut c_void;
    fn hb_buffer_add_utf8(buffer: *mut c_void, text: *const c_char, length: c_int, from: c_uint, count: c_int);
    fn hb_buffer_guess_segment_properties(buffer: *mut c_void);
    fn hb_shape(font: *mut c_void, buffer: *mut c_void, features: *const c_void, count: c_uint);
    fn hb_buffer_get_glyph_infos(buffer: *mut c_void, length: *mut c_uint) -> *const [u32; 5];
    fn hb_buffer_get_glyph_positions(buffer: *mut c_void, length: *mut c_uint) -> *const [i32; 5];
    fn hb_buffer_destroy(buffer: *mut c_void);
    fn hb_draw_funcs_create() -> *mut c_void;
    fn hb_draw_funcs_set_move_to_func(funcs: *mut c_void, f: Move, data: *mut c_void, destroy: *const c_void);
    fn hb_draw_funcs_set_line_to_func(funcs: *mut c_void, f: Move, data: *mut c_void, destroy: *const c_void);
    fn hb_draw_funcs_set_quadratic_to_func(funcs: *mut c_void, f: Quadratic, data: *mut c_void, destroy: *const c_void);
    fn hb_draw_funcs_set_cubic_to_func(funcs: *mut c_void, f: Cubic, data: *mut c_void, destroy: *const c_void);
    fn hb_draw_funcs_set_close_path_func(funcs: *mut c_void, f: Close, data: *mut c_void, destroy: *const c_void);
    fn hb_font_draw_glyph(font: *mut c_void, glyph: u32, funcs: *mut c_void, data: *mut c_void);
    fn hb_font_create_sub_font(font: *mut c_void) -> *mut c_void;
    fn hb_font_set_synthetic_bold(font: *mut c_void, x: f32, y: f32, in_place: c_int);
    fn hb_font_get_scale(font: *mut c_void, x: *mut c_int, y: *mut c_int);
    fn hb_font_destroy(font: *mut c_void);
}

/// The outline of a line of digits as line segments, in ems, y down from the baseline.
#[derive(Default)]
pub struct Outline {
    pub width: f64,
    pub lines: Vec<[f64; 4]>,
    /// The bounding boxes of the glyphs: left, top, right, bottom.
    pub glyphs: Vec<[f64; 4]>,
    x: f64,
    start: (f64, f64),
    at: (f64, f64),
}

const EM: f64 = 65536.;

impl Outline {
    fn point(&self, x: f32, y: f32) -> (f64, f64) {
        (self.x + x as f64 / EM, -y as f64 / EM)
    }
    fn line(&mut self, to: (f64, f64)) {
        if to != self.at {
            self.lines.push([self.at.0, self.at.1, to.0, to.1]);
        }
        self.at = to;
    }
    fn curve(&mut self, a: (f64, f64), b: (f64, f64), to: (f64, f64)) {
        const STEPS: i32 = 12; // off by less than a hundredth of a pixel at 200 px
        let from = self.at;
        for i in 1..=STEPS {
            let t = i as f64 / STEPS as f64;
            let mix = |p: f64, q: f64, r: f64, s: f64| {
                let u = 1. - t;
                u * u * u * p + 3. * u * u * t * q + 3. * u * t * t * r + t * t * t * s
            };
            self.line((mix(from.0, a.0, b.0, to.0), mix(from.1, a.1, b.1, to.1)));
        }
    }
}

// SAFETY (all five): HarfBuzz calls them during hb_font_draw_glyph with the outline given there.
unsafe extern "C" fn move_to(_: *mut c_void, o: *mut c_void, _: *mut c_void, x: f32, y: f32, _: *mut c_void) {
    let o = unsafe { &mut *o.cast::<Outline>() };
    o.at = o.point(x, y);
    o.start = o.at;
}
unsafe extern "C" fn line_to(_: *mut c_void, o: *mut c_void, _: *mut c_void, x: f32, y: f32, _: *mut c_void) {
    let o = unsafe { &mut *o.cast::<Outline>() };
    o.line(o.point(x, y));
}
unsafe extern "C" fn quadratic_to(_: *mut c_void, o: *mut c_void, _: *mut c_void, cx: f32, cy: f32, x: f32, y: f32, _: *mut c_void) {
    let o = unsafe { &mut *o.cast::<Outline>() };
    let (from, c, to) = (o.at, o.point(cx, cy), o.point(x, y));
    let third = |p: (f64, f64)| (p.0 + (c.0 - p.0) * 2. / 3., p.1 + (c.1 - p.1) * 2. / 3.);
    o.curve(third(from), third(to), to);
}
unsafe extern "C" fn cubic_to(_: *mut c_void, o: *mut c_void, _: *mut c_void, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32, _: *mut c_void) {
    let o = unsafe { &mut *o.cast::<Outline>() };
    o.curve(o.point(ax, ay), o.point(bx, by), o.point(x, y));
}
unsafe extern "C" fn close_path(_: *mut c_void, o: *mut c_void, _: *mut c_void, _: *mut c_void) {
    let o = unsafe { &mut *o.cast::<Outline>() };
    o.line(o.start);
}

/// macOS's `.SFAdaptiveSoftNumeric-Regular`, which has the glyphs of the file's third face, SF Soft Numeric, with the default weight of the lock screen, 640 (-[LUIBigClockFont weight]).
/// The outline is not made thicker: the boxes of macOS's layers have the plain size (110.20 high).
pub fn clock(text: &str) -> Option<Outline> {
    let path = CString::new(file("ADTNumeric.ttc").into_os_string().into_encoded_bytes()).ok()?;
    let mut out = Outline::default();
    // SAFETY: plain calls into HarfBuzz; arrays are read within the length it gives. The font stays loaded: one per process.
    unsafe {
        static FONT: OnceLock<[usize; 2]> = OnceLock::new();
        let [font, funcs] = *FONT.get_or_init(|| {
            let blob = hb_blob_create_from_file_or_fail(path.as_ptr());
            if blob.is_null() {
                return [0; 2];
            }
            let font = hb_font_create(hb_face_create(blob, 2));
            hb_font_set_scale(font, EM as c_int, EM as c_int);
            hb_font_set_variations(font, &Variation { tag: u32::from_be_bytes(*b"wght"), value: 640. }, 1);
            let (funcs, none) = (hb_draw_funcs_create(), std::ptr::null_mut());
            hb_draw_funcs_set_move_to_func(funcs, move_to, none, none);
            hb_draw_funcs_set_line_to_func(funcs, line_to, none, none);
            hb_draw_funcs_set_quadratic_to_func(funcs, quadratic_to, none, none);
            hb_draw_funcs_set_cubic_to_func(funcs, cubic_to, none, none);
            hb_draw_funcs_set_close_path_func(funcs, close_path, none, none);
            [font as usize, funcs as usize]
        });
        if font == 0 {
            return None;
        }
        let buffer = hb_buffer_create();
        hb_buffer_add_utf8(buffer, text.as_ptr().cast(), text.len() as c_int, 0, -1);
        hb_buffer_guess_segment_properties(buffer);
        hb_shape(font as _, buffer, std::ptr::null(), 0);
        let (mut n, mut m) = (0, 0);
        let (infos, places) = (hb_buffer_get_glyph_infos(buffer, &mut n), hb_buffer_get_glyph_positions(buffer, &mut m));
        for i in 0..n.min(m) as usize {
            let (glyph, place, from) = ((*infos.add(i))[0], *places.add(i), out.lines.len());
            out.x = out.width + place[2] as f64 / EM;
            hb_font_draw_glyph(font as _, glyph, funcs as _, (&raw mut out).cast());
            out.width += place[0] as f64 / EM;
            let around = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            out.glyphs.push(out.lines[from..].iter().fold(around, |b, l| [b[0].min(l[0]), b[1].min(l[1]), b[2].max(l[0]), b[3].max(l[1])]));
        }
        hb_buffer_destroy(buffer);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only where Apple's files are.
    #[test]
    fn widths_are_those_of_macos() {
        if !apple() {
            return;
        }
        // Widths that macOS gave. They are not published, so elsewhere there is nothing to compare with
        let Ok(list) = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../sources/measurements/text-widths.txt")) else { return };
        for line in list.lines() {
            let p: Vec<_> = line.split(' ').collect();
            let (size, weight) = (p[0].parse::<f64>().unwrap(), match p[1] { "510" => "Medium", "590" => "Semi-Bold", "700" => "Bold", _ => "" });
            for (text, want) in ["Enter Password", "Tue Dec 22", "AVATAR Wi-Fi To", "Empty the Trash?", "0123456789 11:11"].iter().zip(&p[6..]) {
                let (got, want) = (crate::draw::width(text, size, weight), want.parse::<f64>().unwrap());
                assert!((got - want).abs() < 0.1 + size / 80., "{text} {size} {weight}: {got} instead of {want}");
            }
        }
    }

    #[test]
    fn the_clock_is_laid_out_as_on_macos() {
        let Some(clock) = clock("2:36") else { return };
        assert_eq!(clock.glyphs.len(), 4);
        // The views of macOS's lock screen at 1080, less the 4 around the text
        for (time, wide, high) in [("2:43", 305., 110.2), ("2:37", 293., 110.2)] {
            let clock = super::clock(time).unwrap();
            assert_eq!((clock.width * 151.2).ceil(), wide);
            let (top, bottom) = clock.glyphs.iter().fold((0f64, 0f64), |a, g| (a.0.min(g[1]), a.1.max(g[3])));
            assert!(((bottom - top) * 151.2 - high).abs() < 0.05);
        }
    }
}
