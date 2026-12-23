//! AppKit's plain controls. Shapes and colours are those of its layers, times are read from its animations.
use crate::draw::{self, Look, Rect, Rgba, Text, rect};
use cairo::Context;
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};

const RADIUS: f64 = 6.;

fn ink(look: Look, a: f64) -> Rgba {
    if look.dark { (1., 1., 1., a) } else { (0., 0., 0., a) }
}
fn faded((r, g, b, a): Rgba, by: f64) -> Rgba {
    (r, g, b, a * by)
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct State {
    pub off: bool,
    pub pressed: bool,
    /// Return presses it.
    pub default: bool,
}

/// NSButton with the push bezel, 24 high.
pub fn button(c: &Context, look: Look, r: Rect, title: &str, s: State, active: bool) {
    let accent = s.default && !s.off && active;
    if accent {
        draw::fill(c, r, RADIUS, look.accent());
    } else {
        let by = if s.off { 0.5 } else { 1. };
        draw::fill(c, r, RADIUS, ink(look, 0.047 * by));
        draw::fill(c, r, RADIUS, ink(look, 0.030 * by));
    }
    if s.pressed {
        draw::fill(c, r, RADIUS, ink(look, 0.098));
    }
    let colour = if accent { (1., 1., 1., 1.) } else if s.off { look.tertiary() } else { look.label() };
    draw::centred(c, title, 13., "", r.x + r.w / 2., r.y + 17., r.w - 8., colour);
}
/// What its title needs: 13 free on both sides, and at least 70 as in the nibs of these dialogs.
pub fn button_width(title: &str) -> f64 {
    (draw::width(title, 13., "").ceil() + 26.).max(70.)
}

/// NSButton as a checkbox: the box is 16 by 16 at the upper left corner, the title starts 22 to the right.
pub fn checkbox(c: &Context, look: Look, at: (f64, f64), title: &str, on: bool, s: State, active: bool) {
    let (b, by) = (rect(at.0, at.1, 16., 16.), if s.off { 0.5 } else { 1. });
    let filled = on && active;
    if filled {
        draw::fill(c, b, 5.5, faded(look.accent(), by));
    }
    draw::fill(c, b, 5.5, ink(look, 0.098 * by));
    if filled {
        draw::fill(c, b, 5.5, faded(look.accent(), 0.75 * by)); // twice at half
    }
    if s.pressed {
        draw::fill(c, b, 5.5, ink(look, 0.098));
    }
    if on {
        mark(c, (b.x + 3., b.y + 3.), if filled { (1., 1., 1., by) } else { faded(look.label(), by) });
    }
    draw::text(c, title, 13., "", (at.0 + 22., at.1 + 13.), None, if s.off { look.tertiary() } else { look.label() });
}
/// The tick, 10 by 10: one stroke of a round pen, laid over the Mac's.
fn mark(c: &Context, at: (f64, f64), ink: draw::Rgba) {
    c.new_path();
    c.move_to(at.0 + 1.07, at.1 + 5.75);
    c.line_to(at.0 + 3.93, at.1 + 9.);
    c.line_to(at.0 + 8.75, at.1 + 1.73);
    draw::colour(c, ink);
    c.set_line_width(2.1);
    c.set_line_cap(cairo::LineCap::Round);
    c.set_line_join(cairo::LineJoin::Round);
    let _ = c.stroke();
    c.set_line_cap(cairo::LineCap::Butt);
    c.set_line_join(cairo::LineJoin::Miter);
}
pub fn checkbox_width(title: &str) -> f64 {
    22. + draw::width(title, 13., "").ceil()
}

/// The bezel of an NSTextField, and its focus ring: 3 outside the field and 1 inside, in the accent's focus colour.
pub fn field(c: &Context, look: Look, r: Rect, focused: bool, off: bool) {
    let (v, border) = if look.dark { (0.118, 0.042) } else { (1., 0.047) };
    draw::fill(c, r, RADIUS, (v, v, v, if off && !look.dark { 0.5 } else { 1. }));
    draw::rounded(c, r.grown(0.5), RADIUS);
    draw::colour(c, ink(look, border));
    c.set_line_width(1.);
    let _ = c.stroke();
    if focused {
        draw::rounded(c, r.grown(1.), RADIUS + 1.);
        draw::colour(c, focus(look));
        c.set_line_width(4.);
        let _ = c.stroke();
    }
}
/// keyboardFocusIndicatorColor. Read for the blue accent; with another it is that accent, which is a guess.
fn focus(look: Look) -> Rgba {
    let (r, g, b, _) = look.accent();
    let blue = (r, (g * 1000.).round(), b) == (0., 478., 1.);
    match (blue, look.dark) {
        (true, true) => (0.102, 0.663, 1., 0.498),
        (true, false) => (0., 0.404, 0.957, 0.498),
        _ => (r, g, b, 0.498),
    }
}

/// The small round NSProgressIndicator: 24 steps in 0.8 s; each of the 8 spokes does the same 3 steps after the one before it.
const STEPS: [f64; 24] = [
    0.275, 0.267, 0.255, 0.243, 0.227, 0.216, 0.200, 0.192, 0.180, 0.169, 0.153, 0.137, 0.125, 0.118, 0.106, 0.094, 0.082, 0.071, 0.063, 0.051, 0.039, 0.047, 0.122, 0.200,
];
pub const SPIN: Duration = Duration::from_micros(33_333);
/// 16 by 16, from its upper left corner.
pub fn spinner(c: &Context, look: Look, at: (f64, f64), age: Duration) {
    let step = (age.as_secs_f64() / 0.8 * 24.) as usize;
    let _ = c.save();
    c.translate(at.0 + 8., at.1 + 8.);
    for spoke in 0..8 {
        draw::fill(c, rect(-1., -8., 2., 4.9), 1., ink(look, STEPS[(step + 24 - 3 * spoke) % 24]));
        c.rotate(std::f64::consts::FRAC_PI_4);
    }
    let _ = c.restore();
}

/// A picture that these windows show, from ~/.local/share/liquidnix/dialogs. False if it isn't there.
pub fn picture(c: &Context, name: &str, at: Rect) -> bool {
    file(c, &format!("dialogs/{name}"), ["", "@2x"], at)
}
/// Any of the pictures with a small and a large file, by its place among Apple's files.
#[allow(dead_code)]
pub fn image(c: &Context, name: &str, at: Rect) -> bool {
    file(c, name, ["", "@2x"], at)
}
/// A switch of Settings at rest, 36 by 16 (settings_app/view.rs has the one that moves).
#[allow(dead_code)]
pub fn switch(c: &Context, look: Look, (x, y): (f64, f64), on: bool, active: bool) {
    draw::fill(c, rect(x, y, 36., 16.), 8., if !on { look.track() } else if active { look.accent() } else { look.quaternary() });
    let knob = rect(x + if on { 14. } else { 1. }, y + 1., 21., 14.);
    draw::shadow(c, knob, 7., 12., 3., 0.1);
    draw::shadow(c, knob, 7., 2., 1., 0.1);
    draw::fill(c, knob, 7., (1., 1., 1., 1.));
}
/// The focus ring around something with these corners: 3 outside and 1 inside, as a field has it.
#[allow(dead_code)]
pub fn focused(c: &Context, look: Look, r: Rect, radius: f64) {
    draw::rounded(c, r.grown(1.), radius + 1.);
    draw::colour(c, focus(look));
    c.set_line_width(4.);
    let _ = c.stroke();
}
/// With the ends of the names of the small picture and the large one. One of them is enough.
fn file(c: &Context, name: &str, ends: [&str; 2], at: Rect) -> bool {
    thread_local!(static FILES: RefCell<HashMap<String, Option<Rc<cairo::ImageSurface>>>> = RefCell::default());
    let large = draw::dense(c) > 1.;
    let image = FILES.with_borrow_mut(|f| {
        f.entry(format!("{name}{large}")).or_insert_with(|| {
            let open = |end: &str| cairo::ImageSurface::create_from_png(&mut std::fs::File::open(crate::assets::path(format!("{name}{end}.png"))).ok()?).ok();
            if large { open(ends[1]).or_else(|| open(ends[0])) } else { open(ends[0]).or_else(|| open(ends[1])) }.map(Rc::new)
        }).clone()
    });
    image.inspect(|i| draw::image(c, std::slice::from_ref(&**i), at, 1.)).is_some()
}

/// Our regular glass over the window's own colour, which is all there is behind it here: rendered once by the plugin and put down as colours.
pub fn glass(c: &Context, look: Look, r: Rect, radius: f64, large: bool) {
    let dark = look.dark;
    let (sigma, down, alpha): (f64, f64, f64) = if large { (12., 4., if dark { 0.12 } else { 0.09 }) } else { (10., 5., if dark { 0.03 } else { 0.06 }) };
    draw::shadow(c, r, radius, sigma, down, alpha);
    let grey = |v: f64| (v / 255., v / 255., v / 255., 1.);
    let (rim, inner, body) = match (dark, large) { (true, true) => (58., 28., 27.), (true, false) => (48., 27., 26.), (false, true) => (255., 253., 250.), (false, false) => (255., 255., 253.) };
    draw::fill(c, r, radius, grey(rim));
    draw::fill(c, r.grown(-1.), radius - 1., grey(inner));
    draw::fill(c, r.grown(-2.), radius - 2., grey(body));
}

/// A window's button without its symbol, from the layers that macOS has for it: a disc, and .25 inside
/// its edge a ring of .5 in the same colour at .65. The ring darkens what is below (plusD), the inactive ones in the dark look lighten it (plusL).
/// The edge is as soft as CoreAnimation makes it, sat(.5 - d / fwidth(d)), so it is computed pixel by pixel: the same as in ../../plugin/TitleBar.cpp.
pub fn disc(c: &Context, look: Look, name: &str, state: &str, r: Rect) {
    let still = matches!(state, "inactive" | "disabled");
    let ink = match name {
        _ if still => [if look.dark { 0.1373 } else { 0.8627 }; 3],
        "close" => [1., 0.3608, 0.3725],
        "minimize" => [0.9804, 0.7843, 0.],
        _ => [0.2039, 0.7804, 0.349],
    };
    let back = if look.dark { 40. / 255. } else { 1. };
    let k = draw::dense(c);
    let (n, half) = ((r.w * k).round().max(2.) as usize, r.w * k / 2.);
    let middle = n as f64 / 2.;
    let far = |x: usize, y: usize| (x as f64 + 0.5 - middle).hypot(y as f64 + 0.5 - middle);
    let Ok(mut image) = cairo::ImageSurface::create(cairo::Format::ARgb32, n as i32, n as i32) else { return };
    let stride = image.stride() as usize;
    if let Ok(mut data) = image.data() {
        for y in 0..n {
            for x in 0..n {
                // Neighbours in a block of 2 x 2 pixels, as on a graphics card
                let (x0, y0) = (x & !1, y & !1);
                let wide = ((far(x0 + 1, y) - far(x0, y)).abs() + (far(x, y0 + 1) - far(x, y0)).abs()).max(1e-4);
                let inside = |radius: f64| (0.5 - (far(x, y) - radius) / wide).clamp(0., 1.);
                let (a, ring) = (inside(half), 0.65 * (inside(half - 0.25 * k) - inside(half - 0.75 * k)));
                let mut pixel = [0., 0., 0., a];
                for (to, i) in pixel.iter_mut().zip([ink[2], ink[1], ink[0]]) {
                    let v = match (still, look.dark) {
                        (true, true) => back + i * a + ring * i,
                        (true, false) => back - a * (1. - i) - ring * (1. - i),
                        _ => back * (1. - a) + i * a - ring * (1. - i),
                    };
                    *to = ((v.clamp(0., 1.) - back * (1. - a)) * if state == "pressed" { 1. - 0.1706 * a } else { 1. }).clamp(0., a);
                }
                for (to, v) in data[y * stride + x * 4..][..4].iter_mut().zip(pixel) {
                    *to = (v * 255.).round() as u8;
                }
            }
        }
    }
    let _ = c.save();
    c.translate(r.x, r.y);
    c.scale(r.w / n as f64, r.h / n as f64);
    if c.set_source_surface(&image, 0., 0.).is_ok() {
        let _ = c.paint();
    }
    let _ = c.restore();
}

/// One of a window's three buttons, at its left top corner: `close`, `minimize` or `zoom`, and `idle`, `hovered`, `pressed` or `inactive`.
pub fn window_button(c: &Context, look: Look, name: &str, state: &str, at: (f64, f64)) {
    let r = rect(at.0, at.1, 14., 14.);
    if !file(c, &format!("window-buttons/{name}-{state}-{}", if look.dark { "dark" } else { "light" }), ["@1x", "@8x"], r) {
        disc(c, look, name, state, r);
    }
}

/// The three buttons of a window that can only be closed, for those that draw their title bar themselves.
pub fn window_buttons(c: &Context, look: Look, close: &str) {
    let theme = if look.dark { "dark" } else { "light" };
    for (i, name) in [format!("close-{close}"), "minimize-disabled".into(), "zoom-disabled".into()].iter().enumerate() {
        let r = rect(9. + 23. * i as f64, 9., 14., 14.);
        if !file(c, &format!("window-buttons/{name}-{theme}"), ["@1x", "@8x"], r) {
            disc(c, look, "close", if i == 0 { close } else { "inactive" }, r);
        }
    }
}
pub fn close_state(pressed: bool, near: bool, active: bool) -> &'static str {
    if pressed { "pressed" } else if near { "hovered" } else if active { "idle" } else { "inactive" }
}

/// A button of an alert, 28 high and round. Two layers, read from it: white at .0471 and at .03
pub fn capsule(c: &Context, look: Look, r: Rect, title: &str, yes: bool, pressed: bool) {
    if yes {
        draw::fill(c, r, r.h / 2., look.accent());
    } else {
        draw::fill(c, r, r.h / 2., ink(look, 0.0471));
        draw::fill(c, r, r.h / 2., ink(look, 0.03));
    }
    if pressed {
        draw::fill(c, r, r.h / 2., look.quaternary());
    }
    draw::centred(c, title, 13., "", r.x + r.w / 2., r.y + 19., r.w - 16., if yes { (1., 1., 1., 1.) } else { look.label() });
}

/// A label of several lines. Small text (11) has 14 from line to line and its baseline at 11, normal text 16 and 13. Returns its height.
pub fn label(c: &Context, text: &str, size: f64, weight: &str, at: (f64, f64), width: f64, ink: Rgba) -> f64 {
    let (pitch, base) = if size <= 10. { (13., 10.) } else if size <= 11. { (14., 11.) } else if size <= 12. { (15., 12.) } else { (16., 13.) };
    let t = Text::new(c, text, size, weight, Some(width), 30).pitch(pitch);
    t.show(c, at.0, at.1 + base, ink);
    pitch * t.lines()
}
pub fn label_height(text: &str, size: f64, weight: &str, width: f64) -> f64 {
    let Ok(c) = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).and_then(|s| Context::new(&s)) else { return 16. };
    label(&c, text, size, weight, (0., 0.), width, (0., 0., 0., 0.))
}
