//! Pictures of our own where Apple's aren't there: the coloured icons of the sidebar and the small pictures inside the pages.
//! An icon is made as macOS makes its own, from a tile in a system colour and a symbol on it. The numbers are
//! IconFoundation's and IconRendering's, and only the symbols are ours. The glass on it is left out: `liquidnix import` draws that.
use crate::{draw::{self, Rect, Rgba, rect}, symbols};
use cairo::Context;

type Rgb = [f64; 3];
/// IconFoundation's system colours for a tile, light and dark.
const GRAY: [Rgb; 2] = [[0.5569, 0.5569, 0.5765], [0.5961, 0.5961, 0.6157]];
const BLUE: [Rgb; 2] = [[0., 0.5333, 1.], [0., 0.5686, 1.]];
const BLACK: [Rgb; 2] = [[0.; 3]; 2];
const RED: [Rgb; 2] = [[1., 0.2196, 0.2353], [1., 0.2588, 0.2706]];
const PINK: [Rgb; 2] = [[1., 0.1765, 0.3333], [1., 0.2157, 0.3725]];
const GREEN: [Rgb; 2] = [[0.2039, 0.7804, 0.349], [0.1882, 0.8196, 0.3451]];
const ORANGE: [Rgb; 2] = [[1., 0.5529, 0.1569], [1., 0.5725, 0.1882]];
const INDIGO: [Rgb; 2] = [[0.3804, 0.3333, 0.9608], [0.4275, 0.4863, 1.]];
const CYAN: [Rgb; 2] = [[0., 0.7529, 0.9098], [0.2353, 0.8275, 0.9961]];

/// Colour as on the Mac, and a symbol of ours (../symbols.rs).
fn icon(name: &str) -> Option<([Rgb; 2], &'static str)> {
    Some(match name {
        "wifi" => (BLUE, "bar-wifi"),
        "bluetooth" => (BLUE, "bluetooth"),
        "network" => (BLUE, "globe"),
        "language" => (BLUE, "globe"),
        "vpn" => (BLUE, "globe"),
        "ethernet" => (GRAY, "ethernet"),
        "firewall" => (ORANGE, "shield"),
        "notifications" => (RED, "bell"),
        "sound" => (PINK, "speaker-2"),
        "focus" => (INDIGO, "moon"),
        "general" => (GRAY, "gear"),
        "updates" => (GRAY, "updates"),
        "appearance" => (BLACK, "contrast"),
        "accessibility" => (BLUE, "figure"),
        "bar" => (GRAY, "bar-control-center"),
        "spotlight" => (BLUE, "bar-search"),
        "dock" => (BLACK, "dock"),
        "displays" => (BLUE, "sun"),
        "wallpaper" => (CYAN, "photo"),
        "lock" => (BLACK, "lock"),
        "users" => (BLUE, "people"),
        "user-group" => (GRAY, "people"),
        "keyboard" => (GRAY, "keyboard"),
        "mouse" => (GRAY, "mouse"),
        "trackpad" => (GRAY, "trackpad"),
        "printers" => (GRAY, "printer"),
        "battery" => (GREEN, "battery"),
        "energy" => (GREEN, "bolt"),
        "about" => (GRAY, "display"),
        "storage" => (GRAY, "disk"),
        "date" => (BLUE, "calendar"),
        "login" => (GRAY, "list"),
        _ => return None,
    })
}

/// A gradient made from one colour (IconRendering 0x7ffc18918c80): each colour and its place, from the top.
fn automatic(c: Rgb) -> [(f64, Rgb); 2] {
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let (by, at, end) = if l <= 0.25 { (0.2, 0., 0.7) } else if l <= 0.5 { (0.25, 0., 0.7) } else if l <= 0.75 { (0.3, 0., 0.7) } else { (-0.1, 1., 0.3) };
    let other = c.map(|x| x + 0.2 * (x - l)).map(|x| (x + by * if by < 0. { x } else { 1. - x }).clamp(0., 1.));
    if at < end { [(at, other), (end, c)] } else { [(end, c), (at, other)] }
}

fn tile(c: &Context, name: &str, dark: bool, at: Rect) -> bool {
    let Some((colours, symbol)) = icon(name) else { return false };
    let inset = at.w * 100. / 1024.; // relativeInset of macosIconSpecification
    let t = at.grown(-inset);
    let own = colours[dark as usize];
    // In the dark the tile is the dark one, and the symbol has the colour. A black tile's symbol stays white
    let stops = if dark { [(0., [0.192; 3]), (1., [0.078; 3])] } else { automatic(own) };
    let ramp = cairo::LinearGradient::new(0., t.y + t.h * 0.1, 0., t.y + t.h * 0.9);
    for (place, c) in stops {
        ramp.add_color_stop_rgb(place, c[0], c[1], c[2]);
    }
    let radius = t.w * 0.25;
    draw::fill(c, rect(t.x, t.y + at.h * 0.02, t.w, t.h), radius, (0., 0., 0., 0.18));
    draw::rounded(c, t, radius);
    let _ = c.set_source(&ramp);
    let _ = c.fill();
    draw::rounded(c, t.grown(-at.w / 80.), radius - at.w / 80.);
    draw::colour(c, (1., 1., 1., if dark { 0.14 } else { 0.22 }));
    c.set_line_width(at.w / 40.);
    let _ = c.stroke();
    let ink = if dark && own != [0.; 3] { (own[0], own[1], own[2], 1.) } else { (1., 1., 1., 1.) };
    symbols::ours(c, symbol, at.x + at.w / 2., at.y + at.h / 2., at.w * 0.6, ink);
    true
}

/// A small desktop with one window, light or dark.
pub fn desktop(c: &Context, r: Rect, round: f64, dark: bool) {
    let k = r.w / 194.;
    let (sky, paper, ink): (Rgba, Rgba, Rgba) = if dark { ((0.10, 0.16, 0.32, 1.), (0.16, 0.16, 0.17, 1.), (1., 1., 1., 0.25)) } else { ((0.55, 0.75, 0.95, 1.), (0.98, 0.98, 0.98, 1.), (0., 0., 0., 0.2)) };
    let _ = c.save();
    draw::rounded(c, r, round);
    c.clip();
    c.translate(r.x, r.y);
    c.scale(k, r.h / 150.);
    draw::fill(c, rect(0., 0., 194., 150.), 0., sky);
    draw::fill(c, rect(0., 0., 194., 8.), 0., (paper.0, paper.1, paper.2, 0.5));
    let w = rect(34., 26., 126., 84.);
    draw::fill(c, w, 8., paper);
    for (i, ink) in [(1., 0.3608, 0.3725, 1.), (0.9804, 0.7843, 0., 1.), (0.2039, 0.7804, 0.349, 1.)].into_iter().enumerate() {
        draw::circle(c, w.x + 9. + 8. * i as f64, w.y + 9., 2.5, ink);
    }
    for i in 0..4 {
        draw::fill(c, rect(w.x + 9., w.y + 24. + 13. * i as f64, [96., 80., 104., 56.][i], 5.), 2.5, ink);
    }
    draw::fill(c, rect(47., 128., 100., 16.), 6., (paper.0, paper.1, paper.2, 0.6));
    let _ = c.restore();
}

/// The picture with the name of one of Apple's files, without its end. False: there is none of ours either.
pub fn own(c: &Context, name: &str, at: Rect) -> bool {
    let Some(name) = name.strip_prefix("settings/") else { return false };
    let (name, dark) = name.strip_prefix("dark/").map_or((name, false), |n| (n, true));
    if tile(c, name, dark, at) {
        return true;
    }
    let dark = dark || name.ends_with("Dark");
    let ink: Rgba = if dark { (1., 1., 1., 0.75) } else { (0., 0., 0., 0.65) };
    match name {
        "AppearanceLight" | "AppearanceLightNoColor" => desktop(c, at, 6., false),
        "AppearanceDark" | "AppearanceDarkNoColor" => desktop(c, at, 6., true),
        "GlassClear" | "GlassTinted" => {
            desktop(c, at, 6., false);
            let pane = rect(at.x + at.w * 0.2, at.y + at.h * 0.3, at.w * 0.6, at.h * 0.4);
            draw::fill(c, pane, pane.h / 2., (1., 1., 1., if name == "GlassClear" { 0.35 } else { 0.8 }));
        }
        "SelectedLight" | "SelectedDark" | "HoverLight" | "HoverDark" => {
            draw::rounded(c, at.grown(-1.5), 9.);
            draw::colour(c, if name.starts_with("Hover") { (ink.0, ink.1, ink.2, 0.2) } else { (0., 0.5333, 1., 1.) });
            c.set_line_width(3.);
            let _ = c.stroke();
        }
        // The same letters, larger for "Larger Text"
        _ if name.starts_with("Resolution") => {
            let step = name.as_bytes().get(10).map_or(3., |b| (b - b'0') as f64);
            draw::fill(c, at.grown(-5.), 6., (ink.0, ink.1, ink.2, 0.12));
            let size = 23. - 3. * step;
            draw::centred(c, "Aa", size, "", at.x + at.w / 2., at.y + at.h / 2. + size * 0.36, at.w, ink);
        }
        _ if name.starts_with("GenericDisplay") || name.starts_with("DisplayImage") => symbols::ours(c, "display", at.x + at.w / 2., at.y + at.h / 2., at.w.min(at.h) * 0.8, ink),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_an_icon() {
        for p in super::super::panes::PANES.iter().flat_map(|g| g.iter()).chain(super::super::panes::INNER.iter().map(|i| &i.1)) {
            assert!(p.id == "shortcuts" || icon(p.id).is_some(), "{}", p.id);
        }
    }
    #[test]
    fn every_symbol_draws_something() {
        for name in ["globe", "shield", "bell", "figure", "dock", "lock", "people", "mouse", "trackpad", "printer", "bolt", "disk", "calendar", "list", "bluetooth", "moon", "contrast", "thermometer"] {
            let mut s = cairo::ImageSurface::create(cairo::Format::ARgb32, 40, 40).unwrap();
            symbols::ours(&Context::new(&s).unwrap(), name, 20., 20., 30., (1., 1., 1., 1.));
            assert!(s.data().unwrap().iter().any(|b| *b > 0), "{name}");
        }
    }
    #[test]
    fn a_dark_colour_gets_lighter_at_the_top() {
        let [(a, top), (b, below)] = automatic(BLUE[0]);
        assert!(a == 0. && b == 0.7 && below == BLUE[0] && top[1] > below[1]);
    }
}
