//! Pictures of the screen, as macOS' `screencapture` makes them. A program of its own for each picture: `liquidnix-shell capture`.
//! The addresses are those of screencapture in macOS 26.7.4.
use crate::{apps, draw::{self, rect, Rect}, hypr, keys::{Key, Keys}};
use cairo::{Context, Format, ImageSurface};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_subcompositor,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState, pointer::{PointerEvent, PointerEventKind, PointerHandler}},
    shell::{WaylandSurface, wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}},
    shm::{Shm, ShmHandler, slot::SlotPool},
    subcompositor::SubcompositorState,
};
use std::{error::Error, fs::File, io::Write, os::unix::fs::FileExt, path::PathBuf, process::{Command, Stdio}};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_keyboard::{self, WlKeyboard}, wl_output::{self, WlOutput}, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm, wl_subsurface::WlSubsurface, wl_surface::WlSurface},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

const USAGE: &str = "liquidnix-shell capture screen|part [copy]";
type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Point = (f64, f64);

pub fn run(args: &[String]) -> Result<()> {
    let copy = args.iter().any(|a| a == "copy");
    match args.first().map(String::as_str) {
        Some(what @ ("screen" | "part")) => match shoot(what == "screen", copy)? {
            Some((pictures, copy)) => keep(pictures, copy),
            None => Ok(()),
        },
        _ => Err(USAGE.into()),
    }
}

// -- The picture --

/// A file for each display, the one with the pointer first. The clipboard holds only one, that one.
fn screens(copy: bool) -> Result<Vec<ImageSurface>> {
    let monitors = hypr::json("monitors");
    let mut names: Vec<(bool, &str)> = monitors.as_array().into_iter().flatten().filter_map(|m| Some((m["focused"] != true, m["name"].as_str()?))).collect();
    names.sort_by_key(|n| n.0);
    names.truncate(if copy { 1 } else { usize::MAX });
    names.iter().map(|n| grab(&["-o", n.1])).collect()
}

/// Through grim without packing it, so that the sound comes at once and not after the file.
fn grab(which: &[&str]) -> Result<ImageSurface> {
    let out = Command::new("grim").args(["-t", "ppm"]).args(which).arg("-").output()?;
    if !out.status.success() {
        return Err(format!("grim: {}", String::from_utf8_lossy(&out.stderr).trim()).into());
    }
    unpack(&out.stdout).ok_or_else(|| "grim: no picture".into())
}
fn unpack(ppm: &[u8]) -> Option<ImageSurface> {
    // "P6 WIDTH HEIGHT 255" with any space between, one of them after it, and then the pixels
    let mut parts = ppm.splitn(5, |b| b.is_ascii_whitespace());
    let mut number = |_| std::str::from_utf8(parts.next()?).ok()?.parse::<usize>().ok();
    if ppm.get(..2)? != b"P6" {
        return None;
    }
    number(0);
    let (w, h, _) = (number(1)?, number(2)?, number(3)?);
    let pixels = parts.next()?;
    let mut image = ImageSurface::create(Format::Rgb24, w as i32, h as i32).ok()?;
    let stride = image.stride() as usize;
    {
        let mut data = image.data().ok()?;
        for (to, from) in data.chunks_exact_mut(stride).zip(pixels.chunks_exact(w * 3)) {
            for (to, from) in to.chunks_exact_mut(4).zip(from.chunks_exact(3)) {
                to.copy_from_slice(&[from[2], from[1], from[0], 255]);
            }
        }
    }
    (pixels.len() >= w * h * 3).then_some(image)
}

/// A window with its title bar, and its shadow, as the plugin has it: "WIDTH HEIGHT" in a line and premultiplied RGBA.
fn window(address: &str, plain: bool) -> Result<ImageSurface> {
    let file = PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?).join("liquidnix-window.raw");
    let answer = hypr::request(&format!("liquidnix picture address:{address} {} {}", file.display(), if plain { "plain" } else { "" })).unwrap_or_default();
    if answer.trim() != "ok" {
        return Err(format!("window: {}", answer.trim()).into());
    }
    let data = std::fs::read(&file)?;
    std::fs::remove_file(&file)?;
    let end = data.iter().position(|b| *b == b'\n').ok_or("window: no size")?;
    let (w, h) = std::str::from_utf8(&data[..end])?.split_once(' ').ok_or("window: no size")?;
    let (w, h): (usize, usize) = (w.parse()?, h.parse()?);
    let mut image = ImageSurface::create(Format::ARgb32, w as i32, h as i32)?;
    let stride = image.stride() as usize;
    for (to, from) in image.data()?.chunks_exact_mut(stride).zip(data[end + 1..].chunks_exact(w * 4)) {
        for (to, from) in to.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
            to.copy_from_slice(&[from[2], from[1], from[0], from[3]]);
        }
    }
    Ok(image)
}

fn keep(pictures: Vec<ImageSurface>, copy: bool) -> Result<()> {
    apps::play("Screen Capture.aif");
    if copy {
        let mut call = Command::new("wl-copy").args(["-t", "image/png"]).stdin(Stdio::piped()).spawn()?;
        if let (Some(picture), Some(mut to)) = (pictures.first(), call.stdin.take()) {
            let mut png = vec![];
            picture.write_to_png(&mut png)?;
            let _ = to.write_all(&png);
        }
        call.wait()?;
        return Ok(());
    }
    let folder = Command::new("xdg-user-dir").arg("DESKTOP").output().ok().map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())).filter(|p| p.is_dir());
    let folder = folder.or_else(std::env::home_dir).ok_or("no folder")?;
    let now = Command::new("date").arg("+%Y-%m-%d at %H.%M.%S").output()?;
    let name = format!("Screenshot {}", String::from_utf8_lossy(&now.stdout).trim());
    for picture in pictures {
        // Never over another one
        let mut file = File::options().write(true).create_new(true).open(folder.join(format!("{name}.png")));
        for n in 2..100 {
            if !file.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) {
                break;
            }
            file = File::options().write(true).create_new(true).open(folder.join(format!("{name} ({n}).png")));
        }
        picture.write_to_png(&mut std::io::BufWriter::new(file?))?;
    }
    Ok(())
}

// -- The area --

/// Which way the mouse is held while Shift is down.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lock {
    None,
    /// Only up and down, at this x.
    X(f64),
    Y(f64),
}

/// 100017de5: how the mouse and the keys make the area. In whole points, rounded down.
#[derive(Clone, Debug)]
struct Drag {
    from: Point,
    to: Point,
    last: Point,
    shift: bool,
    /// Shift counts only if it changes during the drag: it is still down from the shortcut.
    armed: bool,
    option: bool,
    space: bool,
    lock: Lock,
}
impl Drag {
    fn new(at: Point) -> Self {
        Self { from: at, to: at, last: at, shift: false, armed: false, option: false, space: false, lock: Lock::None }
    }
    fn keys(&mut self, shift: bool, option: bool) {
        self.armed |= shift;
        self.lock = Lock::None;
        (self.shift, self.option) = (shift, option);
    }
    fn go(&mut self, at: Point, displays: &[Rect]) {
        let (dx, dy) = (at.0 - self.last.0, at.1 - self.last.1);
        if !(self.shift && self.armed) {
            self.lock = Lock::None;
        } else if self.lock == Lock::None && dx.abs() != dy.abs() {
            self.lock = if dy.abs() > dx.abs() { Lock::X(at.0) } else { Lock::Y(at.1) };
        }
        // Space moves the whole area, Option lets it grow from its middle: the first corner goes with the mouse, or against it
        let (dx, dy) = (if matches!(self.lock, Lock::X(_)) { 0. } else { dx }, if matches!(self.lock, Lock::Y(_)) { 0. } else { dy });
        if self.space {
            self.from = (self.from.0 + dx, self.from.1 + dy);
        } else if self.option {
            let from = (self.from.0 - dx, self.from.1 - dy);
            if displays.iter().any(|d| d.has(from)) {
                self.from = from;
            }
        }
        self.to = match self.lock { Lock::None => at, Lock::X(x) => (x, at.1), Lock::Y(y) => (at.0, y) };
        self.last = at;
    }
    /// 100018191: both corners belong to it.
    fn area(&self) -> Rect {
        rect(self.from.0.min(self.to.0), self.from.1.min(self.to.1), (self.from.0 - self.to.0).abs() + 1., (self.from.1 - self.to.1).abs() + 1.)
    }
}

/// 10003284c: where the numbers are beside the cross: 0 left above, 1 right above, 2 left below, 3 right below. They change sides 32 from an edge.
fn side(want: usize, (x, y): Point, (w, h): Point) -> usize {
    let (top, bottom) = (y <= 32., y + 32. >= h);
    if x <= 32. {
        if top { 3 } else if bottom { 1 } else { [1, 1, 3, 3][want] }
    } else if x + 32. >= w {
        if top { 2 } else if bottom { 0 } else { [0, 0, 2, 2][want] }
    } else if bottom {
        [0, 1, 0, 1][want]
    } else if top {
        [2, 3, 2, 3][want]
    } else {
        want
    }
}

/// 1000080c7: the pointer while a window is chosen, HIServices' `screenshotwindow`. Its hot spot is in its info.plist.
fn camera(scale: f64) -> Option<(ImageSurface, (i32, i32))> {
    let file = crate::assets::path(if scale > 1. { "capture/screenshotwindow@2x.png" } else { "capture/screenshotwindow.png" });
    Some((ImageSurface::create_from_png(&mut File::open(file).ok()?).ok()?, (14, 11)))
}

/// The pointer, 64 × 40, and its hot spot. 100032ce2: 9 pt, black with a white shadow, 1 right and 1 below.
fn cross(numbers: (f64, f64), side: usize, scale: f64) -> Result<(ImageSurface, (i32, i32))> {
    let image = draw::canvas(64., 40., scale)?;
    let c = Context::new(&image)?;
    let (left, above) = (side % 2 == 0, side < 2);
    let (x, y) = (if left { 32. } else { 0. }, if above { 8. } else { 0. });
    let file = crate::assets::path(if scale > 1. { "capture/cross@2x.png" } else { "capture/cross.png" });
    match File::open(file).ok().and_then(|mut f| ImageSurface::create_from_png(&mut f).ok()) {
        Some(p) => draw::image(&c, &[p], rect(x, y, 32., 32.), 1.),
        None => {
            // Ours, where Apple's is missing
            for (grow, ink) in [(1., (1., 1., 1., 0.5)), (0., (0., 0., 0., 1.))] {
                for bar in [rect(x + 5., y + 15., 21., 1.), rect(x + 15., y + 5., 1., 21.)] {
                    draw::fill(&c, bar.grown(grow), 0., ink);
                }
            }
        }
    }
    let lines = [grouped(numbers.0), grouped(numbers.1)];
    let base = if above { [11., 21.] } else { [26., 35.] };
    for (line, y) in lines.iter().zip(base) {
        let x = if left { 40. - draw::width(line, 9., "Regular") } else { 23. };
        draw::text(&c, line, 9., "Regular", (x, y), None, (1., 1., 1., 0.66));
        draw::text(&c, line, 9., "Regular", (x - 1., y - 1.), None, (0., 0., 0., 1.));
    }
    drop(c);
    Ok((image, (x as i32 + 15, y as i32 + 15)))
}

/// CFNumberFormatter's decimal style: thousands are set apart as in the user's language.
fn grouped(n: f64) -> String {
    use std::ffi::{CStr, c_char, c_int};
    #[repr(C)]
    struct Conventions {
        decimal: *const c_char,
        thousands: *const c_char,
    }
    unsafe extern "C" {
        fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
        fn localeconv() -> *const Conventions;
    }
    static APART: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let apart = APART.get_or_init(|| {
        const NUMERIC: c_int = 1;
        // SAFETY: the C library's own calls. Its answer starts with these two texts and is copied at once; the numbers' format is put back,
        // because cairo and Pango read numbers with it.
        unsafe {
            setlocale(NUMERIC, c"".as_ptr());
            let apart = localeconv().as_ref().filter(|c| !c.thousands.is_null()).map(|c| CStr::from_ptr(c.thousands).to_string_lossy().to_string());
            setlocale(NUMERIC, c"C".as_ptr());
            apart.unwrap_or_default()
        }
    });
    let n = n as i64;
    if n.abs() < 1000 { n.to_string() } else { format!("{}{apart}{:03}", n / 1000, n.abs() % 1000) }
}

// -- On the screen --

/// A stretched pixel. macOS makes the area of five such windows too, so that nothing large is drawn again while it changes.
struct Piece {
    subsurface: WlSubsurface,
    surface: WlSurface,
    viewport: WpViewport,
}
struct Screen {
    layer: LayerSurface,
    root: WpViewport,
    at: Rect,
    scale: f64,
    pieces: Vec<Piece>,
}

enum Chosen {
    All,
    Area(Rect),
    /// Its address, and whether it is without its shadow.
    Window(String, bool),
}

struct State {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    compositor: CompositorState,
    subcompositor: SubcompositorState,
    pool: SlotPool,
    queue: QueueHandle<State>,
    viewporter: WpViewporter,
    screens: Vec<Screen>,
    keyboard: Option<WlKeyboard>,
    keys: Option<Keys>,
    pointer: Option<WlPointer>,
    cursor: WlSurface,
    entered: u32,
    /// Where the mouse is, in Hyprland's layout, and on which screen.
    mouse: Option<(usize, Point)>,
    drag: Option<Drag>,
    moved: bool,
    control: bool,
    option: bool,
    /// What was chosen, and whether it is for the clipboard. Waits until the area is off the screen.
    chosen: Option<(Chosen, bool)>,
    /// A window is being chosen: its address, or nothing below the pointer.
    window: Option<Option<String>>,
    copy: bool,
    /// Frames that have to be on the screen first.
    frames: u32,
    done: bool,
}

/// Lets the user draw an area, or takes everything: the pictures and whether they are for the clipboard. Nothing after Escape.
/// Everything is taken from below our surfaces too: they hide the pointer, which is in the picture where the graphics card doesn't draw it.
fn shoot(all: bool, copy: bool) -> Result<Option<(Vec<ImageSurface>, bool)>> {
    // Only one at a time: the lock ends with the program
    let lock = File::create(PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?).join("liquidnix-capture.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(None);
    }
    let connection = Connection::connect_to_env()?;
    let (globals, mut events) = registry_queue_init::<State>(&connection)?;
    let q = events.handle();
    let compositor = CompositorState::bind(&globals, &q)?;
    let shell = LayerShell::bind(&globals, &q)?;
    let shm = Shm::bind(&globals, &q)?;
    let mut s = State {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        subcompositor: SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &q)?,
        pool: SlotPool::new(64 * 40 * 16 * 4, &shm)?,
        viewporter: globals.bind(&q, 1..=1, ())?,
        cursor: compositor.create_surface(&q),
        shm,
        compositor,
        queue: q.clone(),
        screens: vec![],
        keyboard: None,
        keys: None,
        pointer: None,
        entered: 0,
        mouse: None,
        drag: None,
        moved: false,
        control: false,
        option: false,
        chosen: all.then_some((Chosen::All, copy)),
        window: None,
        copy,
        frames: 0,
        done: false,
    };
    events.roundtrip(&mut s)?;
    events.roundtrip(&mut s)?;
    let monitors = hypr::json("monitors");
    for output in s.outputs.outputs() {
        let Some(info) = s.outputs.info(&output) else { continue };
        let (Some(at), Some(size)) = (info.logical_position, info.logical_size) else { continue };
        let scale = monitors.as_array().into_iter().flatten().find(|m| m["name"].as_str() == info.name.as_deref()).and_then(|m| m["scale"].as_f64()).unwrap_or(1.);
        let layer = shell.create_layer_surface(&q, s.compositor.create_surface(&q), Layer::Overlay, Some("liquidnix-capture"), Some(&output));
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(if all { KeyboardInteractivity::None } else { KeyboardInteractivity::Exclusive });
        let root = s.viewporter.get_viewport(layer.wl_surface(), &q, ());
        layer.commit();
        let pieces = (0..5).map(|_| {
            let (subsurface, surface) = s.subcompositor.create_subsurface(layer.wl_surface().clone(), &q);
            let viewport = s.viewporter.get_viewport(&surface, &q, ());
            Piece { subsurface, surface, viewport }
        }).collect();
        s.screens.push(Screen { layer, root, at: rect(at.0 as f64, at.1 as f64, size.0 as f64, size.1 as f64), scale, pieces });
    }
    if s.screens.is_empty() {
        return Err("no display".into());
    }
    while !s.done {
        events.blocking_dispatch(&mut s)?;
    }
    s.uncolour();
    let picture = |what: Chosen| match what {
        Chosen::All => screens(copy),
        Chosen::Area(a) => Ok(vec![grab(&["-g", &format!("{},{} {}x{}", a.x, a.y, a.w, a.h)])?]),
        Chosen::Window(address, plain) => Ok(vec![window(&address, plain)?]),
    };
    let pictures = s.chosen.take().map(|(what, copy)| picture(what).map(|p| (p, copy))).transpose();
    s.screens.clear();
    connection.roundtrip()?;
    pictures
}

impl State {
    /// A picture of a few pixels, `wide` in a row.
    fn pixels(&mut self, surface: &WlSurface, wide: i32, inks: &[[f64; 4]]) -> Result<()> {
        let high = inks.len() as i32 / wide;
        let (buffer, to) = self.pool.create_buffer(wide, high, wide * 4, wl_shm::Format::Argb8888)?;
        for (to, [r, g, b, a]) in to.chunks_exact_mut(4).zip(inks) {
            to.copy_from_slice(&[*b, *g, *r, 1.].map(|v| (v * a * 255.).round() as u8));
        }
        buffer.attach_to(surface)?;
        surface.damage_buffer(0, 0, wide, high);
        Ok(())
    }

    /// 1000105c0 and 100010b7e: grey .53 at a quarter, and four white lines of 1 inside its edges. Hyprland draws nothing narrower than 2, so the
    /// other half of a line, on the inner side, is empty.
    fn show(&mut self, area: Option<Rect>) -> Result<()> {
        for i in 0..self.screens.len() {
            let at = self.screens[i].at;
            for n in 0..5 {
                let piece = area.map(|a| match n {
                    0 => a,
                    1 => rect(a.x, a.y, 2., a.h),
                    2 => rect(a.x + a.w - 2., a.y, 2., a.h),
                    3 => rect(a.x, a.y, a.w, 2.),
                    _ => rect(a.x, a.y + a.h - 2., a.w, 2.),
                }).and_then(|p| common(p, at)).map(|p| p.moved(-at.x, -at.y));
                let surface = self.screens[i].pieces[n].surface.clone();
                match piece {
                    Some(p) => {
                        const WHITE: [f64; 4] = [1.; 4];
                        const NONE: [f64; 4] = [0.; 4];
                        match n {
                            0 => self.pixels(&surface, 1, &[[0.53, 0.53, 0.53, 0.25]])?,
                            1 => self.pixels(&surface, 2, &[WHITE, NONE])?,
                            2 => self.pixels(&surface, 2, &[NONE, WHITE])?,
                            3 => self.pixels(&surface, 1, &[WHITE, NONE])?,
                            _ => self.pixels(&surface, 1, &[NONE, WHITE])?,
                        }
                        let piece = &self.screens[i].pieces[n];
                        piece.viewport.set_destination(p.w as i32, p.h as i32);
                        piece.subsurface.set_position(p.x as i32, p.y as i32);
                    }
                    None => surface.attach(None, 0, 0),
                }
                surface.commit();
            }
            self.screens[i].layer.commit();
        }
        Ok(())
    }

    fn point(&mut self) -> Result<()> {
        let (Some(pointer), Some((screen, at))) = (self.pointer.clone(), self.mouse) else { return Ok(()) };
        // A drag can leave the screen that it began on
        let screen = &self.screens.iter().find(|s| s.at.has(at)).unwrap_or(&self.screens[screen]);
        let (scale, display) = (if screen.scale > 1. { 2. } else { 1. }, screen.at);
        let (numbers, place, want) = match &self.drag {
            Some(d) if self.moved && !d.space => {
                let a = d.area();
                // 10003253c: away from the area
                ((a.w, a.h), at, (d.from.1 <= d.to.1) as usize * 2 + (d.to.0 >= d.from.0) as usize)
            }
            Some(d) if self.moved => {
                let a = d.area();
                ((a.x - display.x, a.y - display.y), (a.x, a.y), 3)
            }
            _ => ((at.0 - display.x, at.1 - display.y), at, 3),
        };
        let (image, hot) = match self.window.as_ref().and_then(|_| camera(scale)) {
            Some(c) => c,
            None => cross(numbers, side(want, (place.0 - display.x, place.1 - display.y), (display.w, display.h)), scale)?,
        };
        image.flush();
        let (w, h) = (image.width(), image.height());
        let (buffer, to) = self.pool.create_buffer(w, h, image.stride(), wl_shm::Format::Argb8888)?;
        image.with_data(|d| to[..d.len()].copy_from_slice(d))?;
        buffer.attach_to(&self.cursor)?;
        self.cursor.set_buffer_scale(scale as i32);
        self.cursor.damage_buffer(0, 0, w, h);
        pointer.set_cursor(self.entered, Some(&self.cursor), hot.0, hot.1);
        self.cursor.commit();
        Ok(())
    }

    /// The plugin finds the window and colours it, because one in front of it covers the colour.
    fn colour(&mut self) {
        if let (Some(_), Some((_, at))) = (&self.window, self.mouse) {
            let answer = hypr::request(&format!("liquidnix choose {} {}", at.0, at.1)).unwrap_or_default();
            self.window = Some(Some(answer.trim().to_string()).filter(|a| a.starts_with("0x")));
        }
    }
    fn uncolour(&mut self) {
        if self.window.take().is_some() {
            hypr::request("liquidnix choose");
        }
    }
    /// 1000087e8: Option leaves the shadow out. Nothing below the pointer: it goes on.
    fn take_window(&mut self) {
        if let Some(Some(address)) = &self.window {
            self.chosen = Some((Chosen::Window(address.clone(), self.option), self.copy || self.control));
            self.done = true;
        }
    }

    fn drag(&mut self, at: Point) -> Result<()> {
        let displays: Vec<Rect> = self.screens.iter().map(|s| s.at).collect();
        let Some(d) = &mut self.drag else { return Ok(()) };
        d.go(at, &displays);
        self.moved = true;
        let area = d.area();
        self.show(Some(area))
    }

    /// 100017cc0: a click without a drag chooses nothing, and it goes on.
    fn release(&mut self) -> Result<()> {
        let Some(d) = self.drag.take().filter(|_| self.moved) else { return Ok(()) };
        self.moved = false;
        let screens = self.screens.iter().map(|s| s.at);
        let all = screens.reduce(Rect::union).unwrap_or(d.area());
        let Some(area) = common(d.area(), all) else { return Ok(()) };
        self.chosen = Some((Chosen::Area(area), self.copy || self.control));
        self.show(None)?;
        self.hide_pointer();
        for s in &self.screens {
            s.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            s.layer.commit();
        }
        (0..self.screens.len()).for_each(|i| self.wait_for(i));
        Ok(())
    }
    fn hide_pointer(&self) {
        if let Some(p) = &self.pointer {
            p.set_cursor(self.entered, None, 0, 0);
        }
    }
    /// The picture is taken after the next frame of this screen, which is without what was hidden.
    fn wait_for(&mut self, screen: usize) {
        let layer = &self.screens[screen].layer;
        layer.wl_surface().frame(&self.queue, layer.wl_surface().clone());
        layer.commit();
        self.frames += 1;
    }

    fn press(&mut self, key: u32) {
        let Some(k) = &self.keys else { return };
        let end = match k.key(key) {
            Key::Escape => true,
            _ => matches!(k.plain(key), Key::Text(t) if (t == "." && k.command) || (t == "c" && self.control)),
        };
        if end {
            (self.done, self.chosen) = (true, None);
            return;
        }
        const SPACE: u32 = 57;
        const RETURN: [u32; 2] = [28, 96];
        if RETURN.contains(&key) {
            self.take_window();
        } else if key == SPACE {
            match &mut self.drag {
                Some(d) if self.moved => d.space = true,
                Some(_) => {}
                None if self.window.is_some() => self.uncolour(),
                None => {
                    self.window = Some(None);
                    self.colour();
                }
            }
            self.fine(Self::point);
        }
    }

    fn fine(&mut self, what: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(e) = what(self) {
            eprintln!("liquidnix-shell: capture: {e}");
            self.done = true;
        }
    }
}

fn common(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (w, h) = ((a.x + a.w).min(b.x + b.w) - x, (a.y + a.h).min(b.y + b.h) - y);
    (w > 0. && h > 0.).then(|| rect(x, y, w, h))
}

impl PointerHandler for State {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        const LEFT: u32 = 0x110;
        for e in events {
            let Some(screen) = self.screens.iter().position(|s| *s.layer.wl_surface() == e.surface) else { continue };
            if self.chosen.is_some() {
                if let PointerEventKind::Enter { serial } = e.kind {
                    self.entered = serial;
                    self.hide_pointer();
                    self.wait_for(screen);
                }
                continue;
            }
            let origin = self.screens[screen].at;
            let at = ((origin.x + e.position.0).floor(), (origin.y + e.position.1).floor());
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    self.entered = serial;
                    self.mouse = Some((screen, at));
                    self.colour();
                    self.fine(Self::point);
                }
                PointerEventKind::Motion { .. } => {
                    if self.mouse != Some((screen, at)) {
                        self.mouse = Some((screen, at));
                        self.colour();
                        self.fine(|s| s.drag(at).and_then(|_| s.point()));
                    }
                }
                PointerEventKind::Release { button: LEFT, .. } if self.window.is_some() => self.take_window(),
                PointerEventKind::Press { button: LEFT, .. } if self.window.is_none() => self.drag = Some(Drag::new(at)),
                PointerEventKind::Release { button: LEFT, .. } => self.fine(Self::release),
                _ => {}
            }
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(s: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } if size < 1 << 22 => {
                let mut text = vec![0; size as usize];
                if File::from(fd).read_exact_at(&mut text, 0).is_ok() {
                    s.keys = Keys::new(&String::from_utf8_lossy(&text));
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(k) = &mut s.keys {
                    k.modifiers(mods_depressed, mods_latched, mods_locked, group);
                }
                (s.control, s.option) = (mods_depressed & 4 != 0, mods_depressed & 8 != 0);
                if let Some(d) = &mut s.drag {
                    d.keys(mods_depressed & 1 != 0, mods_depressed & 8 != 0);
                }
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } => s.press(key),
            wl_keyboard::Event::Key { key: 57, state: WEnum::Value(wl_keyboard::KeyState::Released), .. } => {
                if let Some(d) = &mut s.drag {
                    d.space = false;
                    s.fine(State::point);
                }
            }
            _ => {}
        }
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.done = true; // a display went away
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        let surface = layer.wl_surface().clone();
        self.fine(|s| {
            s.pixels(&surface, 1, &[[0.; 4]])?;
            if let Some(screen) = s.screens.iter().find(|s| s.layer == *layer) {
                screen.root.set_destination(configure.new_size.0.max(1) as i32, configure.new_size.1.max(1) as i32);
            }
            surface.commit();
            if s.chosen.is_some() && let Some(screen) = s.screens.iter().position(|s| s.layer == *layer) {
                s.wait_for(screen);
            }
            Ok(())
        });
    }
}
impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.frames = self.frames.saturating_sub(1);
        self.done |= self.chosen.is_some() && self.frames == 0;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}
impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, q: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(q, ()));
        } else if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(q, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && let Some(k) = self.keyboard.take() {
            k.release();
        } else if capability == Capability::Pointer && let Some(p) = self.pointer.take() {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}
impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}
impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_compositor!(State);
delegate_layer!(State);
delegate_output!(State);
delegate_pointer!(State);
delegate_registry!(State);
delegate_seat!(State);
delegate_shm!(State);
delegate_subcompositor!(State);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas() {
        let display = [rect(0., 0., 1000., 800.)];
        let mut d = Drag::new((100., 100.));
        d.go((149., 129.), &display);
        assert_eq!(d.area(), rect(100., 100., 50., 30.));
        d.space = true;
        d.go((159., 139.), &display);
        assert_eq!(d.area(), rect(110., 110., 50., 30.));
        d.space = false;
        d.keys(false, true);
        d.go((164., 139.), &display);
        assert_eq!(d.area(), rect(105., 110., 60., 30.));
        d.keys(true, false);
        d.go((180., 141.), &display); // more across than down: down stays as it is
        d.go((190., 300.), &display);
        assert_eq!(d.area(), rect(105., 110., 86., 32.));
    }
    #[test]
    fn sides() {
        let display = (1000., 800.);
        assert_eq!(side(3, (500., 400.), display), 3);
        assert_eq!(side(3, (980., 400.), display), 2);
        assert_eq!(side(3, (980., 790.), display), 0);
        assert_eq!(side(3, (10., 790.), display), 1);
        assert_eq!(side(0, (500., 10.), display), 2);
    }
    #[test]
    fn pictures() {
        let image = unpack(b"P6\n2 1\n255\n\x01\x02\x03\x0a\x20\x09").unwrap();
        assert_eq!((image.width(), image.height()), (2, 1));
        image.with_data(|d| assert_eq!(&d[..8], &[3, 2, 1, 255, 9, 32, 10, 255])).unwrap();
        assert!(unpack(b"P6\n2 2\n255\n\x01").is_none());
    }
}
