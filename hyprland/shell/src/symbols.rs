//! Symbols: the Mac's own if they were imported (they are Apple's, so they are not in this
//! repository), otherwise ones drawn for this project.
use crate::draw::{Rect, Rgba, colour, rect};
use cairo::{Context, ImageSurface, LineCap, LineJoin};
use std::{collections::HashMap, f64::consts::{FRAC_PI_4, PI, TAU}, cell::RefCell};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Symbol {
    Wifi,
    WifiOff,
    Bluetooth,
    Moon,
    Sun,
    SunMin,
    /// Number of waves, 0 to 3; -1 is muted.
    Speaker(i32),
    Play,
    Pause,
    Next,
    Previous,
    Contrast,
    Night,
    Capture,
    Search,
    Note,
    Cross,
    /// An exclamation mark in a triangle.
    #[allow(dead_code)] // for the Settings app
    Warning,
    Output,
    /// What opens has it at its side.
    #[allow(dead_code)]
    Chevron,
    BrowseApps,
    BrowseFiles,
    BrowseActions,
    BrowseClipboard,
}

fn file(s: Symbol) -> &'static str {
    match s {
        Symbol::Wifi => "wifi",
        Symbol::WifiOff => "wifi-off",
        Symbol::Bluetooth => "bluetooth",
        Symbol::Moon => "moon",
        Symbol::Sun => "sun",
        Symbol::SunMin => "sun-min",
        Symbol::Speaker(..0) => "speaker-muted",
        Symbol::Speaker(0) => "speaker-0",
        Symbol::Speaker(1) => "speaker-1",
        Symbol::Speaker(2) => "speaker-2",
        Symbol::Speaker(_) => "speaker-3",
        Symbol::Play => "play",
        Symbol::Pause => "pause",
        Symbol::Next => "next",
        Symbol::Previous => "previous",
        Symbol::Contrast => "contrast",
        Symbol::Night => "night",
        Symbol::Capture => "capture",
        Symbol::Search => "search",
        Symbol::Note => "note",
        Symbol::Cross => "cross",
        Symbol::Warning => "warning",
        Symbol::Output => "output",
        Symbol::Chevron => "chevron",
        Symbol::BrowseApps => "browse-apps",
        Symbol::BrowseFiles => "browse-files",
        Symbol::BrowseActions => "browse-actions",
        Symbol::BrowseClipboard => "browse-clipboard",
    }
}

thread_local! {
    static FILES: RefCell<HashMap<(&'static str, Weight), Option<(ImageSurface, Rect)>>> = RefCell::default();
}

/// Where the picture has something in it. The files have the margins that macOS puts around a symbol.
fn shape(image: &ImageSurface) -> Rect {
    let (w, h, stride) = (image.width() as usize, image.height() as usize, image.stride() as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let _ = image.with_data(|d| {
        for (y, row) in d.chunks(stride).take(h).enumerate() {
            for (x, _) in row.chunks(4).take(w).enumerate().filter(|(_, p)| p[3] > 100) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    });
    if x1 > x0 { rect(x0 as f64, y0 as f64, (x1 - x0) as f64, (y1 - y0) as f64) } else { rect(0., 0., w as f64, h as f64) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
    /// Regular and medium at the large symbol scale, as beside a slider.
    Large,
    MediumLarge,
}

/// Draws the exported symbol for a font of `size`, with the middle of its shape at x, y, or of its `frame`, which is what macOS puts in place.
/// The files are white, so they work as a mask.
fn exported(c: &Context, s: Symbol, x: f64, y: f64, size: f64, weight: Weight, frame: bool, ink: Rgba) -> bool {
    FILES.with_borrow_mut(|files| {
        let image = files.entry((file(s), weight)).or_insert_with(|| {
            let folder = crate::assets::path("symbols");
            let end = match weight { Weight::Regular => "", Weight::Medium => "-medium", Weight::Semibold => "-semibold", Weight::Large => "-large", Weight::MediumLarge => "-medium-large" };
            // Without the exported files of a weight, the regular one.
            let open = |end: &str| std::fs::File::open(folder.join(format!("{}{end}.png", file(s)))).ok();
            let image = ImageSurface::create_from_png(&mut open(end).or_else(|| open(""))?).ok()?;
            let shape = shape(&image);
            Some((image, shape))
        });
        let Some((image, shape)) = image else { return false };
        let scale = size / 20. / 8.; // the files are 8 times a 20 point symbol
        let shape = if frame { rect(0., 0., image.width() as f64, image.height() as f64) } else { *shape };
        let _ = c.save();
        c.translate(x - (shape.x + shape.w / 2.) * scale, y - (shape.y + shape.h / 2.) * scale);
        c.scale(scale, scale);
        colour(c, ink);
        let pattern = cairo::SurfacePattern::create(&*image);
        pattern.set_filter(cairo::Filter::Good);
        let _ = c.mask(&pattern);
        let _ = c.restore();
        true
    })
}

/// The menu bar's logo beside text of `size`, 13 on the Mac. It is a letter whose file is a picture of its whole place, and that begins at x.
pub fn logo(c: &Context, x: f64, middle: f64, size: f64, ink: Rgba) {
    thread_local!(static LOGO: Option<ImageSurface> = {
        let file = std::fs::File::open(crate::assets::path("symbols/logo-letter.png")).ok();
        file.and_then(|mut f| ImageSurface::create_from_png(&mut f).ok())
    });
    LOGO.with(|logo| {
        let Some(image) = logo else { return own(c, "bar-logo", x + size * 7. / 13., middle, size, ink) };
        let scale = size * 20. / 13. / 20. / 8.; // the files are 8 times a 20 point symbol
        let _ = c.save();
        c.translate(x, crate::draw::snap(c, middle - image.height() as f64 * scale / 2.));
        c.scale(scale, scale);
        colour(c, ink);
        let pattern = cairo::SurfacePattern::create(image);
        pattern.set_filter(cairo::Filter::Good);
        let _ = c.mask(&pattern);
        let _ = c.restore();
    });
}

/// A picture that the import has put there, 8 pixels a point.
fn picture<T>(name: &str, with: impl FnOnce(Option<&ImageSurface>) -> T) -> T {
    thread_local!(static ALL: RefCell<HashMap<String, Option<ImageSurface>>> = RefCell::default());
    ALL.with_borrow_mut(|all| {
        with(all.entry(name.into()).or_insert_with(|| {
            let mut file = std::fs::File::open(crate::assets::path(format!("symbols/{name}.png"))).ok()?;
            ImageSurface::create_from_png(&mut file).ok()
        }).as_ref())
    })
}
/// With its corner at x and y, `k` times as large, in the colour that is set.
fn mask(c: &Context, image: &ImageSurface, (x, y): (f64, f64), k: f64) {
    let _ = c.save();
    c.translate(x, y);
    c.scale(k / 8., k / 8.);
    let pattern = cairo::SurfacePattern::create(image);
    pattern.set_filter(cairo::Filter::Good);
    let _ = c.mask(&pattern);
    let _ = c.restore();
}

/// The symbol of an item in our own menu bar. macOS drew the pictures as a whole item content, 22 high with 4 more on both sides,
/// so the symbol already stands where it belongs: `x` is where the content begins, `w` its width, and `line` 16 below the top of the content.
pub fn item(c: &Context, name: &str, (x, w): (f64, f64), line: f64, k: f64, ink: Rgba) {
    picture(&format!("item-{name}"), |image| match image {
        Some(image) => {
            colour(c, ink);
            // Spotlight's is AppKit's, which puts the image itself 8 below the top of the bar, and that is 4 here
            let top = if name == "search" { 4. } else { 0. };
            mask(c, image, (x - 4. * k, crate::draw::snap(c, line + (top - 16.) * k)), k);
        }
        None => {
            let faint = |by: f64| (ink.0, ink.1, ink.2, ink.3 * by);
            let (shape, ink) = match name {
                "wifi-0" => ("bar-wifi", faint(0.3)),
                "wifi-1" | "wifi-2" | "wifi-3" | "wifi-problem" => ("bar-wifi", ink),
                "wifi-off" => ("bar-wifi-off", ink),
                "sound-muted" => ("speaker-muted", ink),
                "sound-1" | "sound-2" | "sound-3" | "headphones" => ("speaker-2", ink),
                "search" => ("bar-search", ink),
                "control-center" => ("bar-control-center", ink),
                "awake" => ("coffee", ink),
                "awake-off" => ("coffee-off", ink),
                "keys" => ("keyboard", ink),
                "temperature" => ("thermometer", ink),
                "brightness" => ("sun", ink),
                "hyde" => ("gear", ink),
                "wallpaper" => ("photo", ink),
                "theme" => ("palette", ink),
                other => (other, ink),
            };
            own(c, shape, x + w / 2., line - 5. * k, 14. * k, ink);
        }
    });
}

#[allow(dead_code)] // the Settings app has no menu bar
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    /// In whole hundredths.
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    /// Saves power: the filling is yellow.
    pub saving: bool,
}

/// BatteryGlyph, 1003efaa8, 26 x 14 with its corner at x and y: the parts and their places are Control Center's, and so are the colours.
pub fn battery(c: &Context, (x, y): (f64, f64), k: f64, b: Battery, dark_ink: bool) {
    let ink = if dark_ink { (0., 0., 0., 0.85) } else { (1., 1., 1., 0.9) }; // 1005201d0
    let level = b.percent as f64 / 100.;
    let fill = match () { // 100317ed4: SwiftUI's yellow and red, which are the system's
        _ if b.saving => if dark_ink { (1., 0.8, 0., 1.) } else { (1., 0.839, 0., 1.) },
        _ if level <= 0.1 => if dark_ink { (1., 0.22, 0.235, 1.) } else { (1., 0.259, 0.271, 1.) },
        _ => ink,
    };
    let part = |name: &str, at: (f64, f64)| picture(&format!("battery-{name}"), |image| match image {
        Some(image) => {
            mask(c, image, (x + at.0 * k, y + at.1 * k), k);
            true
        }
        None => false,
    });
    c.push_group();
    colour(c, ink);
    if !part("outline", (0., 1.)) {
        colour(c, (ink.0, ink.1, ink.2, ink.3 * 0.5));
        crate::draw::rounded(c, rect(x + 0.5 * k, y + 1.5 * k, 22. * k, 11. * k), 3.5 * k);
        c.set_line_width(k);
        let _ = c.stroke();
    }
    crate::draw::fill(c, rect(x + 2. * k, y + 3. * k, (level.min(1.) * 19.).round().max(2.) * k, 8. * k), 1.5 * k, fill); // 1003ef848
    colour(c, ink);
    if !part("cap", (24., 0.)) {
        crate::draw::fill(c, rect(x + 24. * k, y + 5. * k, 1.5 * k, 4. * k), 0.7 * k, (ink.0, ink.1, ink.2, ink.3 * 0.6));
    }
    if b.charging || b.plugged {
        let name = if b.charging { "bolt" } else { "plug" };
        c.set_operator(cairo::Operator::DestOut);
        colour(c, (0., 0., 0., 1.));
        let there = part(&format!("{name}-mask"), (6., 0.));
        c.set_operator(cairo::Operator::Over);
        colour(c, ink);
        if !there {
            c.move_to(x + 12.6 * k, y + 2. * k);
            for (px, py) in [(8.2, 7.8), (11.1, 7.8), (10.4, 12.), (14.8, 6.2), (11.9, 6.2)] {
                c.line_to(x + px * k, y + py * k);
            }
            c.close_path();
            c.set_operator(cairo::Operator::DestOut);
            c.set_line_width(2. * k);
            let _ = c.stroke_preserve();
            c.set_operator(cairo::Operator::Over);
            let _ = c.fill();
        } else {
            part(name, (6., 0.));
        }
    }
    let _ = c.pop_group_to_source();
    let _ = c.paint();
}

/// For the Waybar themes (../waybar/install.sh): GTK's CSS shows pictures in their own size, so each symbol is written at the size of the
/// text it stands next to. Without the Mac's files they are our own shapes.
/// `size` is the text's, 13 on the Mac.
pub fn export(to: &std::path::Path, size: f64) -> Result<(), Box<dyn std::error::Error>> {
    let from = crate::assets::path("symbols");
    std::fs::create_dir_all(to)?;
    let Ok(table) = std::fs::read_to_string(from.join("symbols.tsv")) else { return export_own(to, size) };
    // The menu bar: AppKit draws a status item's symbol at 13 points in medium weight, Control Center its own at the large scale. The logo is
    // a letter, whose file is a picture of its whole place in the bar.
    let bar = [("logo-letter", "logo", 20. / 13.), ("wifi-medium-large", "wifi", 1.), ("wifi-off-medium-large", "wifi-off", 1.), ("search-medium", "search", 1.), ("control-center-medium-large", "control-center", 1.)];
    let all = table.lines().skip(1).filter_map(|l| l.split('\t').next()).flat_map(|n| [(format!("{n}-medium"), n.to_string(), 1., false), (format!("{n}-medium"), format!("{n}-dark"), 1., true)]);
    let bar = bar.iter().flat_map(|&(n, out, p)| [(n.to_string(), format!("bar-{out}"), p, false), (n.to_string(), format!("bar-{out}-dark"), p, true)]);
    for (name, out, share, dark) in all.chain(bar) {
        let Ok(mut file) = std::fs::File::open(from.join(format!("{name}.png"))) else { continue };
        let image = ImageSurface::create_from_png(&mut file)?;
        let scale = share * size / 20. / 8.; // the files are 8 times a 20 point symbol
        let whole = if out.starts_with("bar-") { f64::round } else { f64::ceil };
        let (w, h) = (whole(image.width() as f64 * scale), whole(image.height() as f64 * scale));
        let small = ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)?;
        {
            let c = Context::new(&small)?;
            c.translate((w - image.width() as f64 * scale) / 2., (h - image.height() as f64 * scale) / 2.);
            c.scale(scale, scale);
            let pattern = cairo::SurfacePattern::create(&image);
            pattern.set_filter(cairo::Filter::Good);
            colour(&c, if dark { (0., 0., 0., 1.) } else { (1., 1., 1., 1.) });
            c.mask(&pattern)?;
        }
        small.write_to_png(&mut std::fs::File::create(to.join(format!("{out}.png")))?)?;
    }
    Ok(())
}

/// The bar's pictures without the Mac's files: shapes of our own, under the same names.
const OWN: [&str; 26] = ["bar-logo", "bar-wifi", "bar-wifi-off", "bar-search", "bar-control-center", "bar", "battery", "clipboard", "coffee", "coffee-off", "cpu", "display", "ethernet", "gear", "keyboard",
    "memory", "mic", "mic-muted", "palette", "photo", "power", "speaker-2", "speaker-muted", "sun", "thermometer", "updates"];
fn export_own(to: &std::path::Path, size: f64) -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = ((size * 1.4).round(), (size * 1.25).round());
    for name in OWN {
        for (end, ink) in [("", (1., 1., 1., 1.)), ("-dark", (0., 0., 0., 1.))] {
            let image = ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32)?;
            own(&Context::new(&image)?, name, w / 2., h / 2., size, ink);
            image.write_to_png(&mut std::fs::File::create(to.join(format!("{name}{end}.png")))?)?;
        }
    }
    Ok(())
}
/// One of our own set, also where Apple's are on this computer: for pictures that would have come as a whole.
#[allow(dead_code)] // only Settings
pub fn ours(c: &Context, name: &str, x: f64, y: f64, size: f64, ink: Rgba) {
    own(c, name, x, y, size, ink);
}
fn own(c: &Context, name: &str, x: f64, y: f64, size: f64, ink: Rgba) {
    let known = match name {
        "bar-wifi" => Some(Symbol::Wifi),
        "bar-wifi-off" => Some(Symbol::WifiOff),
        "bar-search" => Some(Symbol::Search),
        "speaker-2" => Some(Symbol::Speaker(2)),
        "speaker-muted" => Some(Symbol::Speaker(-1)),
        "sun" => Some(Symbol::Sun),
        "bluetooth" => Some(Symbol::Bluetooth),
        "moon" => Some(Symbol::Moon),
        "contrast" => Some(Symbol::Contrast),
        _ => None,
    };
    if let Some(s) = known {
        return draw(c, s, x, y, size, Weight::Medium, true, ink);
    }
    let _ = c.save();
    c.translate(x, y);
    c.scale(size / 20., size / 20.); // drawn in a square from -10 to 10
    c.set_line_width(1.8);
    c.set_line_cap(LineCap::Round);
    c.set_line_join(LineJoin::Round);
    colour(c, ink);
    c.new_path();
    let line = |points: &[(f64, f64)]| {
        points.iter().enumerate().for_each(|(i, p)| if i == 0 { c.move_to(p.0, p.1) } else { c.line_to(p.0, p.1) });
        let _ = c.stroke();
    };
    let frame = |r: Rect, round: f64| {
        crate::draw::rounded(c, r, round);
        let _ = c.stroke();
    };
    let block = |r: Rect, round: f64| crate::draw::fill(c, r, round, ink);
    let dot = |x: f64, y: f64, r: f64| {
        c.new_path();
        c.arc(x, y, r, 0., TAU);
        let _ = c.fill();
    };
    match name {
        "bar-logo" => { // a drop
            c.move_to(0., -9.5);
            c.curve_to(2.5, -5., 7., -1., 7., 3.);
            c.arc(0., 3., 7., 0., PI);
            c.curve_to(-7., -1., -2.5, -5., 0., -9.5);
            c.close_path();
            let _ = c.fill();
        }
        "bar-control-center" => {
            for (y, knob) in [(-4.2, 4.), (4.2, -4.)] {
                frame(rect(-8.5, y - 3.2, 17., 6.4), 3.2);
                dot(knob * 1.3, y, 1.9);
            }
        }
        "bar" => {
            frame(rect(-9., -7., 18., 14.), 2.5);
            block(rect(-8., -6., 16., 3.6), 1.);
        }
        "display" => {
            frame(rect(-9., -7.5, 18., 11.5), 2.);
            line(&[(-4., 8.), (4., 8.)]);
            line(&[(0., 4.), (0., 8.)]);
        }
        "battery" => {
            frame(rect(-10., -4.8, 17.5, 9.6), 2.8);
            block(rect(-7.8, -2.6, 13., 5.2), 1.2);
            line(&[(10., -1.4), (10., 1.4)]);
        }
        "clipboard" => {
            frame(rect(-6.5, -7.5, 13., 16.5), 2.4);
            block(rect(-3.4, -9.6, 6.8, 4.2), 1.6);
            line(&[(-3., -0.6), (3., -0.6)]);
            line(&[(-3., 3.6), (3., 3.6)]);
        }
        "coffee" | "coffee-off" => {
            crate::draw::rounded(c, rect(-8., -3., 12., 10.5), 3.);
            let _ = if name == "coffee" { c.fill_preserve() } else { Ok(()) };
            let _ = c.stroke();
            c.arc(4.6, 1.4, 3., -PI / 2., PI / 2.);
            let _ = c.stroke();
            line(&[(-4.4, -8.6), (-4.4, -6.2)]);
            line(&[(0.4, -8.6), (0.4, -6.2)]);
        }
        "cpu" => {
            frame(rect(-6., -6., 12., 12.), 2.);
            block(rect(-2.6, -2.6, 5.2, 5.2), 1.);
            for at in [-3., 3.] {
                for side in [-1., 1.] {
                    line(&[(at, side * 6.), (at, side * 9.)]);
                    line(&[(side * 6., at), (side * 9., at)]);
                }
            }
        }
        "memory" => {
            frame(rect(-9.5, -5., 19., 9.), 1.8);
            for x in [-5.4, 0., 5.4] {
                block(rect(x - 1.4, -2.8, 2.8, 4.6), 0.6);
                line(&[(x, 5.), (x, 7.)]);
            }
        }
        "ethernet" => {
            line(&[(0., -3.), (0., 1.)]);
            line(&[(-6., 4.), (-6., 1.), (6., 1.), (6., 4.)]);
            for (x, y) in [(0., -6.), (-6., 6.), (6., 6.)] {
                block(rect(x - 2.8, y - 2.8, 5.6, 5.6), 1.2);
            }
        }
        "gear" => {
            c.set_line_width(3.);
            c.arc(0., 0., 5., 0., TAU);
            let _ = c.stroke();
            for i in 0..8 {
                let a = i as f64 * FRAC_PI_4;
                line(&[(6.4 * a.cos(), 6.4 * a.sin()), (7.6 * a.cos(), 7.6 * a.sin())]);
            }
        }
        "keyboard" => {
            frame(rect(-10., -6., 20., 12.), 2.2);
            for x in [-6., -2., 2., 6.] {
                dot(x, -2.2, 1.1);
            }
            line(&[(-4., 2.6), (4., 2.6)]);
        }
        "mic" | "mic-muted" => {
            block(rect(-3., -9.5, 6., 11.5), 3.);
            c.arc(0., -0.6, 5.8, 0., PI);
            let _ = c.stroke();
            line(&[(0., 5.4), (0., 8.6)]);
            line(&[(-3., 8.6), (3., 8.6)]);
            if name == "mic-muted" {
                line(&[(-8., -8.), (8., 8.)]);
            }
        }
        "updates" => {
            c.arc(0., 0., 8.4, 0., TAU);
            let _ = c.stroke();
            line(&[(0., -4.4), (0., 4.2)]);
            line(&[(-3.4, 1.), (0., 4.4), (3.4, 1.)]);
        }
        "palette" => {
            c.arc(0., 0., 8.4, 0., TAU);
            let _ = c.stroke();
            for a in [-2.6_f64, -1.6, -0.6] {
                dot(4.4 * a.cos(), 4.4 * a.sin(), 1.4);
            }
        }
        "photo" => {
            frame(rect(-9.5, -7.5, 19., 15.), 2.4);
            dot(-4.4, -2.8, 1.7);
            line(&[(-8., 5.4), (-2.6, 0.6), (0.6, 3.4), (4.2, -1.), (8.6, 4.)]);
        }
        "power" => {
            c.arc(0., 0.8, 7.4, -PI / 2. + 0.65, 1.5 * PI - 0.65);
            let _ = c.stroke();
            line(&[(0., -9.), (0., -0.6)]);
        }
        "globe" => {
            c.arc(0., 0., 8.4, 0., TAU);
            let _ = c.stroke();
            line(&[(-8., 0.), (8., 0.)]);
            line(&[(0., -8.), (0., 8.)]);
            for side in [-1., 1.] {
                c.move_to(0., -8.4);
                c.curve_to(side * 5.4, -4., side * 5.4, 4., 0., 8.4);
                let _ = c.stroke();
            }
        }
        "shield" => {
            c.move_to(0., -9.);
            c.line_to(7.4, -6.2);
            c.curve_to(7.4, 2., 5.6, 6.2, 0., 9.4);
            c.curve_to(-5.6, 6.2, -7.4, 2., -7.4, -6.2);
            c.close_path();
            let _ = c.fill();
        }
        "bell" => {
            c.move_to(-7.6, 5.);
            c.curve_to(-4.6, 2.6, -5.6, -1., -5.2, -3.4);
            c.curve_to(-4.6, -9.6, 4.6, -9.6, 5.2, -3.4);
            c.curve_to(5.6, -1., 4.6, 2.6, 7.6, 5.);
            c.close_path();
            let _ = c.fill_preserve();
            let _ = c.stroke();
            dot(0., 8., 1.8);
        }
        "figure" => {
            c.arc(0., 0., 8.8, 0., TAU);
            let _ = c.stroke();
            dot(0., -4.8, 1.6);
            line(&[(-4.6, -1.6), (4.6, -1.6)]);
            line(&[(0., -1.4), (0., 1.4), (-2.4, 5.4)]);
            line(&[(0., 1.4), (2.4, 5.4)]);
        }
        "dock" => {
            frame(rect(-9.5, -7.5, 19., 15.), 2.6);
            block(rect(-6., 2.6, 12., 2.8), 1.);
        }
        "lock" => {
            block(rect(-6., -1.6, 12., 10.), 2.2);
            c.arc(0., -4.2, 3.8, PI, 0.);
            c.line_to(3.8, -1.);
            c.move_to(-3.8, -4.2);
            c.line_to(-3.8, -1.);
            let _ = c.stroke();
        }
        "people" => {
            for (x, k) in [(5.2, 0.82), (-3.6, 1.)] {
                dot(x, 0.6 - 5. * k, 3.3 * k);
                c.arc(x, 7., 5.6 * k, PI, 0.);
                c.close_path();
                let _ = c.fill();
            }
        }
        "mouse" => {
            frame(rect(-5., -8.8, 10., 17.6), 5.);
            line(&[(0., -4.8), (0., -2.4)]);
        }
        "trackpad" => {
            frame(rect(-8.8, -7., 17.6, 14.), 2.6);
            line(&[(-8., 3.2), (8., 3.2)]);
        }
        "printer" => {
            line(&[(-4.6, -4.4), (-4.6, -8.4), (4.6, -8.4), (4.6, -4.4)]);
            block(rect(-9., -4.2, 18., 8.4), 2.);
            block(rect(-5., 2.6, 10., 6.2), 1.);
        }
        "bolt" => {
            for (i, p) in [(2.6, -9.6), (-6., 1.4), (-0.6, 1.4), (-2.6, 9.6), (6., -1.8), (0.6, -1.8)].iter().enumerate() {
                if i == 0 { c.move_to(p.0, p.1) } else { c.line_to(p.0, p.1) }
            }
            c.close_path();
            let _ = c.fill();
        }
        "disk" => {
            frame(rect(-9., -1., 18., 7.6), 2.4);
            line(&[(-8.4, 0.), (-5.4, -6.6), (5.4, -6.6), (8.4, 0.)]);
            dot(5.4, 2.8, 1.1);
        }
        "calendar" => {
            frame(rect(-8., -7., 16., 15.), 2.6);
            block(rect(-8., -7., 16., 4.6), 2.);
            for (x, y) in [(-3.8, 1.2), (0., 1.2), (3.8, 1.2), (-3.8, 4.8), (0., 4.8)] {
                dot(x, y, 1.);
            }
        }
        "list" => {
            for y in [-5., 0., 5.] {
                dot(-7.4, y, 1.2);
                line(&[(-3.6, y), (8., y)]);
            }
        }
        "fi-menubar-dock-rectangle" => {
            frame(rect(-9.5, -7.5, 19., 15.), 2.6);
            block(rect(-6., 2.6, 12., 2.8), 1.);
        }
        "fi-internaldrive" | "fi-externaldrive" => {
            frame(rect(-9.5, -5., 19., 10.), 2.6);
            dot(5.4, 0., 1.2);
        }
        "fi-house" => {
            line(&[(-9.4, 0.), (0., -8.4), (9.4, 0.)]);
            line(&[(-6.4, -1.), (-6.4, 7.6), (6.4, 7.6), (6.4, -1.)]);
        }
        "fi-document" => {
            line(&[(1.6, -8.8), (-6., -8.8), (-6., 8.8), (6., 8.8), (6., -4.4), (1.6, -8.8), (1.6, -4.4), (6., -4.4)]);
        }
        "fi-arrow-down-circle" => {
            c.arc(0., 0., 8.6, 0., TAU);
            let _ = c.stroke();
            line(&[(0., -4.4), (0., 4.2)]);
            line(&[(-3.4, 1.), (0., 4.4), (3.4, 1.)]);
        }
        "fi-plus" => {
            line(&[(-6., 0.), (6., 0.)]);
            line(&[(0., -6.), (0., 6.)]);
        }
        "fi-xmark" => {
            line(&[(-3.6, -3.6), (3.6, 3.6)]);
            line(&[(3.6, -3.6), (-3.6, 3.6)]);
        }
        "fi-clock" => {
            c.arc(0., 0., 8.6, 0., TAU);
            let _ = c.stroke();
            line(&[(0., -5.), (0., 0.4), (3.6, 2.4)]);
        }
        "fi-magnifyingglass" => {
            c.arc(-1.4, -1.4, 6.2, 0., TAU);
            let _ = c.stroke();
            line(&[(3.2, 3.2), (8.2, 8.2)]);
        }
        "fi-trash" => {
            line(&[(-8., -6.), (8., -6.)]);
            line(&[(-2.6, -8.6), (2.6, -8.6)]);
            line(&[(-6., -6.), (-5., 8.8), (5., 8.8), (6., -6.)]);
            line(&[(0., -2.4), (0., 5.2)]);
        }
        "fi-xmark-circle-fill" => {
            c.arc(0., 0., 8.8, 0., TAU);
            let _ = c.stroke();
            line(&[(-3., -3.), (3., 3.)]);
            line(&[(3., -3.), (-3., 3.)]);
        }
        "fi-square-grid-2x2" => {
            for (x, y) in [(-8., -8.), (1.4, -8.), (-8., 1.4), (1.4, 1.4)] {
                frame(rect(x, y, 6.6, 6.6), 1.6);
            }
        }
        "fi-rectangle-split-3x1" => {
            frame(rect(-9.6, -7., 19.2, 14.), 2.4);
            line(&[(-3.2, -6.6), (-3.2, 6.6)]);
            line(&[(3.2, -6.6), (3.2, 6.6)]);
        }
        "fi-list-bullet" => {
            for y in [-5.6, 0., 5.6] {
                dot(-8., y, 1.2);
                line(&[(-4., y), (8.6, y)]);
            }
        }
        "fi-ellipsis" => {
            for x in [-6.6, 0., 6.6] {
                dot(x, 0., 1.7);
            }
        }
        _ => { // thermometer
            c.arc(0., 5.4, 3.8, -PI / 2. + 0.75, 1.5 * PI - 0.75);
            c.line_to(-2.6, -6.6);
            c.arc(0., -6.6, 2.6, PI, 0.);
            c.close_path();
            let _ = c.stroke();
            dot(0., 5.4, 2.);
            line(&[(0., 5.), (0., -2.)]);
        }
    }
    let _ = c.restore();
}

/// `size` is that of the font, as on macOS. The middle of the shape is at x, y.
pub fn symbol(c: &Context, s: Symbol, x: f64, y: f64, size: f64, ink: Rgba) {
    draw(c, s, x, y, size, Weight::Regular, false, ink);
}

/// One of a menu's small pictures (file NAME-menu.png), with the middle of its frame at x, y.
pub fn menu(c: &Context, name: &'static str, x: f64, y: f64, ink: Rgba) {
    thread_local! {
        static FILES: RefCell<HashMap<&'static str, Option<ImageSurface>>> = RefCell::default();
    }
    let done = FILES.with_borrow_mut(|files| {
        let image = files.entry(name).or_insert_with(|| {
            let path = crate::assets::path(format!("symbols/{name}-menu.png"));
            ImageSurface::create_from_png(&mut std::fs::File::open(path).ok()?).ok()
        });
        let Some(image) = image else { return false };
        let _ = c.save();
        c.translate(x, y);
        c.scale(13. / 160., 13. / 160.); // the files are 8 times a 20 point symbol
        c.translate(-image.width() as f64 / 2., -image.height() as f64 / 2.);
        colour(c, ink);
        let pattern = cairo::SurfacePattern::create(&*image);
        pattern.set_filter(cairo::Filter::Good);
        let _ = c.mask(&pattern);
        let _ = c.restore();
        true
    });
    if done {
        return;
    }
    let _ = c.save();
    c.translate(x, y);
    colour(c, ink);
    c.set_line_width(1.6);
    c.set_line_cap(LineCap::Round);
    c.new_path();
    let line = |points: &[(f64, f64)]| {
        points.iter().for_each(|&(x, y)| c.line_to(x, y));
        let _ = c.stroke();
    };
    match name {
        "check" | "row-check" => line(&[(-4., 0.5), (-1.2, 3.8), (4., -4.)]),
        "row-plus" => {
            line(&[(-4.5, 0.), (4.5, 0.)]);
            c.new_path();
            line(&[(0., -4.5), (0., 4.5)]);
        }
        "row-minus" => line(&[(-4.5, 0.), (4.5, 0.)]),
        "row-badge" => crate::draw::circle(c, 0., 0., 4., ink),
        "row-lock" => {
            crate::draw::fill(c, rect(-4., -1., 8., 6.5), 1.5, ink);
            c.new_path();
            c.arc(0., -2., 2.5, std::f64::consts::PI, 0.);
            let _ = c.stroke();
        }
        "row-more" | "row-info" | "row-play" => {
            c.set_line_width(1.);
            c.arc(0., 0., 6., 0., std::f64::consts::TAU);
            let _ = c.stroke();
            match name {
                "row-more" => [-3., 0., 3.].iter().for_each(|x| crate::draw::circle(c, *x, 0., 0.9, ink)),
                "row-play" => crate::draw::centred(c, "▸", 11., "", 0.5, 4., 20., ink),
                _ => crate::draw::centred(c, "i", 9., "Bold", 0., 3.3, 20., ink),
            }
        }
        "row-warning" => crate::draw::centred(c, "⚠", 13., "", 0., 5., 20., ink),
        "row-wifi-1" | "row-wifi-2" | "row-wifi-3" => {
            for i in 0..3 {
                let on = i < name.as_bytes()[9] - b'0';
                colour(c, (ink.0, ink.1, ink.2, ink.3 * if on { 1. } else { 0.3 }));
                c.new_path();
                c.arc(0., 5., 1. + 3.5 * i as f64, -2.3, -0.84);
                let _ = c.stroke();
            }
        }
        "chevron" => line(&[(-2., -4.2), (2., 0.), (-2., 4.2)]),
        "fi-chevron-backward" => line(&[(2.5, -6.), (-3.5, 0.), (2.5, 6.)]),
        "fi-chevron-forward" => line(&[(-1.8, -4.), (2.2, 0.), (-1.8, 4.)]),
        _ if name.starts_with("fi-") => own(c, name, 0., 0., 15., ink),
        "chevron-up" => line(&[(-4.2, 2.), (0., -2.), (4.2, 2.)]),
        "chevron-down" => line(&[(-4.2, -2.), (0., 2.), (4.2, -2.)]),
        "window" => {
            crate::draw::rounded(c, rect(-5.4, -4.4, 10.8, 8.8), 2.);
            let _ = c.stroke();
            crate::draw::fill(c, rect(-5., -4., 10., 2.2), 1., ink);
        }
        _ => {
            let text = match name {
                "key-control" => "⌃", "key-option" => "⌥", "key-shift" => "⇧", "key-delete" => "⌫", "key-forward-delete" => "⌦",
                "key-return" => "↩", "key-escape" => "⎋", "key-tab" => "⇥", "key-left" => "←", "key-right" => "→", "key-up" => "↑", "key-down" => "↓",
                "key-page-up" => "⇞", _ => "⇟",
            };
            crate::draw::centred(c, text, 13., "", 0., 5., 40., ink);
        }
    }
    let _ = c.restore();
}

/// A symbol over the title of a page (NAME.png, 4 pixels a point), its left at x and its middle at y. False without Apple's files.
#[allow(dead_code)]
pub fn large(c: &Context, name: &str, x: f64, y: f64, ink: Rgba) -> bool {
    let Some(image) = std::fs::File::open(crate::assets::path(format!("symbols/{name}.png"))).ok().and_then(|mut f| ImageSurface::create_from_png(&mut f).ok()) else { return false };
    let _ = c.save();
    c.translate(x, y - image.height() as f64 / 8.);
    c.scale(0.25, 0.25);
    colour(c, ink);
    let pattern = cairo::SurfacePattern::create(&image);
    pattern.set_filter(cairo::Filter::Good);
    let _ = c.mask(&pattern);
    let _ = c.restore();
    true
}

/// With the middle of the symbol's frame at x, y.
pub fn weighted(c: &Context, s: Symbol, x: f64, y: f64, size: f64, weight: Weight, ink: Rgba) {
    draw(c, s, x, y, size, weight, true, ink);
}

fn draw(c: &Context, s: Symbol, x: f64, y: f64, size: f64, weight: Weight, frame: bool, ink: Rgba) {
    if exported(c, s, x, y, size, weight, frame, ink) {
        return;
    }
    let _ = c.save();
    c.translate(x, y);
    c.scale(size / 20., size / 20.); // drawn in a square from -10 to 10
    c.set_line_width(1.9);
    c.set_line_cap(LineCap::Round);
    c.set_line_join(LineJoin::Round);
    colour(c, ink);
    c.new_path();
    let poly = |points: &[(f64, f64)]| {
        points.iter().enumerate().for_each(|(i, p)| if i == 0 { c.move_to(p.0, p.1) } else { c.line_to(p.0, p.1) });
    };
    let done = |fill: bool| {
        let _ = if fill { c.fill() } else { c.stroke() };
    };
    match s {
        Symbol::Wifi | Symbol::WifiOff => {
            c.set_line_width(2.3);
            c.set_line_cap(LineCap::Butt);
            for r in [5.8, 10., 14.2] {
                c.new_path();
                c.arc(0., 7., r, -PI + FRAC_PI_4, -FRAC_PI_4);
                done(false);
            }
            c.move_to(0., 7.6);
            c.arc(0., 7., 3.2, -PI + FRAC_PI_4, -FRAC_PI_4);
            c.close_path();
            done(true);
            if s == Symbol::WifiOff {
                poly(&[(-8., -8.), (8., 8.)]);
                done(false);
            }
        }
        Symbol::Chevron => {
            poly(&[(-3.5, -8.), (4.5, 0.), (-3.5, 8.)]);
            done(false);
        }
        Symbol::Bluetooth => {
            poly(&[(-4.6, -4.4), (4.6, 4.4), (0., 9.), (0., -9.), (4.6, -4.4), (-4.6, 4.4)]);
            done(false);
        }
        Symbol::Moon => {
            c.arc(0., 0., 8.4, 0.144, 4.519); // the two circles meet at these angles
            c.arc_negative(3.9, -4.1, 6.9, 3.784, 0.877);
            c.close_path();
            done(true);
        }
        Symbol::Sun | Symbol::SunMin => {
            c.arc(0., 0., 4., 0., TAU);
            done(true);
            for i in 0..8 {
                let a = i as f64 * FRAC_PI_4;
                c.move_to(6.6 * a.cos(), 6.6 * a.sin());
                c.line_to(8.8 * a.cos(), 8.8 * a.sin());
            }
            done(false);
        }
        Symbol::Speaker(waves) => {
            let left = if waves == 0 { 0. } else { -3.5 };
            poly(&[(left - 5.5, -3.), (left - 2.5, -3.), (left + 1.8, -7.), (left + 1.8, 7.), (left - 2.5, 3.), (left - 5.5, 3.)]);
            c.close_path();
            let _ = c.fill_preserve();
            c.set_line_width(1.2);
            done(false);
            c.set_line_width(1.7);
            for i in 0..waves.max(0) {
                c.new_path();
                c.arc(-2.6, 0., 4.2 + 3.4 * i as f64, -0.72, 0.72);
                done(false);
            }
            if waves < 0 {
                poly(&[(2., -3.), (8., 3.)]);
                poly(&[(8., -3.), (2., 3.)]);
                done(false);
            }
        }
        Symbol::Play => {
            poly(&[(-5., -7.5), (7.5, 0.), (-5., 7.5)]);
            c.close_path();
            let _ = c.fill_preserve();
            done(false);
        }
        Symbol::Pause => {
            c.rectangle(-6.5, -7.5, 4.4, 15.);
            c.rectangle(2.1, -7.5, 4.4, 15.);
            done(true);
        }
        Symbol::Next | Symbol::Previous => {
            if s == Symbol::Previous {
                c.scale(-1., 1.);
            }
            for x in [-9., 0.] {
                poly(&[(x, -5.6), (x + 8.6, 0.), (x, 5.6)]);
                c.close_path();
            }
            done(true);
        }
        Symbol::Contrast => {
            c.arc(0., 0., 8., 0., TAU);
            done(false);
            c.arc(0., 0., 8., -PI / 2., PI / 2.);
            done(true);
        }
        Symbol::Night => {
            c.arc(0., 0., 4.4, 0., TAU);
            done(true);
            for i in 0..8 {
                let a = i as f64 * FRAC_PI_4;
                c.new_path();
                c.arc(7.8 * a.cos(), 7.8 * a.sin(), 1.15, 0., TAU);
                done(true);
            }
        }
        Symbol::Capture => {
            for (sx, sy) in [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)] {
                poly(&[(sx * 8., sy * 3.4), (sx * 8., sy * 8.), (sx * 3.4, sy * 8.)]);
            }
            done(false);
            c.arc(0., 0., 3.2, 0., TAU);
            done(true);
        }
        Symbol::Search => {
            c.arc(-1.6, -1.6, 6.4, 0., TAU);
            c.move_to(3.2, 3.2);
            c.line_to(8.2, 8.2);
            done(false);
        }
        Symbol::Note => {
            poly(&[(-3., 6.), (-3., -7.), (6., -8.5), (6., 4.2)]);
            done(false);
            c.arc(-5., 6., 2.6, 0., TAU);
            done(true);
            c.arc(4., 4.4, 2.6, 0., TAU);
            done(true);
        }
        Symbol::Cross => {
            poly(&[(-5.5, -5.5), (5.5, 5.5)]);
            poly(&[(5.5, -5.5), (-5.5, 5.5)]);
            done(false);
        }
        Symbol::Warning => {
            poly(&[(0., -7.), (8., 7.), (-8., 7.), (0., -7.)]);
            poly(&[(0., -2.), (0., 2.5)]);
            poly(&[(0., 4.8), (0., 4.9)]);
            done(false);
        }
        Symbol::BrowseApps => {
            poly(&[(-8., 5.), (8., 5.)]);
            poly(&[(-6., 8.), (1.6, -8.)]);
            poly(&[(6., 8.), (-1.6, -8.)]);
            done(false);
        }
        Symbol::BrowseFiles => {
            poly(&[(-9., 7.), (-9., -7.), (-3., -7.), (-1., -5.), (9., -5.), (9., 7.)]);
            c.close_path();
            poly(&[(-9., -1.8), (9., -1.8)]);
            done(false);
        }
        Symbol::BrowseActions => {
            for y in [-4., 0., 4.] {
                poly(&[(-8., y), (0., y + 4.), (8., y)]);
            }
            poly(&[(-8., -4.), (0., -8.), (8., -4.)]);
            done(false);
        }
        Symbol::BrowseClipboard => {
            c.rectangle(-7.5, -5., 10., 14.);
            c.rectangle(-2.5, -9., 10., 14.);
            done(false);
        }
        Symbol::Output => {
            for r in [2.4, 5.6, 8.8] {
                c.new_path();
                c.arc(0., 3., r, PI * 1.02, -PI * 0.02);
                done(false);
            }
            poly(&[(-4., 8.6), (0., 3.6), (4., 8.6)]);
            c.close_path();
            done(true);
        }
    }
    let _ = c.restore();
}

#[cfg(test)]
mod own_shapes {
    use super::*;

    /// Waybar shows nothing for a missing picture, and then an item without text can't even be clicked.
    #[test]
    fn every_picture_of_the_bar_has_one() {
        let used = [include_str!("../../waybar/liquidnix-native.css"), include_str!("../../waybar/liquidnix-menubar.css")];
        for name in used.iter().flat_map(|css| css.split("url(\"liquidnix-symbols/").skip(1)).filter_map(|t| t.split(".png").next()) {
            assert!(OWN.contains(&name.trim_end_matches("-dark")), "{name}");
        }
        for name in OWN {
            let mut image = ImageSurface::create(cairo::Format::ARgb32, 18, 16).unwrap();
            own(&Context::new(&image).unwrap(), name, 9., 8., 13., (1., 1., 1., 1.));
            image.flush();
            assert!(image.data().unwrap().chunks(4).filter(|p| p[3] > 100).count() > 15, "{name}");
        }
    }
}
