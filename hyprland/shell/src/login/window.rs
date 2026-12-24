//! The login screen's window: who is chosen, what is typed, and what greetd wants.
use crate::{
    face::{self, Grid, Item, Menu},
    greetd::{self, Do, Said},
    keys::{Key, Keys},
    people::{self, Last, Person, Session},
    scene::{self, Area, Picture, Places},
    secret::Secret,
};
use calloop::{EventLoop, LoopHandle, LoopSignal, RegistrationToken, channel, timer::{TimeoutAction, Timer}};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState},
    shell::{WaylandSurface, wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::{
    env, error::Error, ffi::{CStr, c_char, c_int}, fs::File, io::{Read, Write}, os::unix::{fs::FileExt, net::UnixStream}, path::PathBuf, process::Command,
    sync::{Arc, mpsc::Sender}, time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_keyboard::{self, WlKeyboard}, wl_output::{self, WlOutput}, wl_pointer::{self, WlPointer}, wl_seat::WlSeat, wl_shm, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1}, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1},
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

/// How long LUI2Window takes to come or go, linearly.
const FADE: f64 = 0.25;
/// From the grid to one person and back, easeInEaseOut.
const SWITCH: f64 = 0.5;

unsafe extern "C" {
    fn prctl(option: c_int, value: usize, a: usize, b: usize, c: usize) -> c_int;
    fn setlocale(category: c_int, name: *const c_char) -> *const c_char;
    fn time(to: *mut i64) -> i64;
    fn localtime_r(time: *const i64, to: *mut Moment) -> *mut Moment;
    fn strftime(to: *mut c_char, most: usize, format: *const c_char, at: *const Moment) -> usize;
}
#[repr(C)]
#[derive(Default)]
struct Moment([u64; 8]); // struct tm, 56 bytes

struct Screen {
    output: WlOutput,
    name: String,
    size: (u32, u32),
    scale: f64,
    layer: LayerSurface,
    view: Option<WpViewport>,
    configured: bool,
    /// The wallpaper, and the wallpaper with the date and the clock.
    wall: Arc<Picture>,
    base: Arc<Picture>,
    now: Picture,
    bytes: Vec<u8>,
    dark: bool,
}
impl Screen {
    fn pixels(&self) -> (usize, usize) {
        ((self.size.0 as f64 * self.scale).round() as usize, (self.size.1 as f64 * self.scale).round() as usize)
    }
    fn places(&self) -> Places {
        scene::places(self.size.0 as f64, self.size.1 as f64)
    }
}

/// Someone in the grid; without a person it is "Other…".
struct Entry {
    person: Option<Person>,
    name: String,
    face: Option<Arc<Picture>>,
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    /// Everybody; the one that is chosen with the arrows or the pointer.
    All(Option<usize>),
    One(usize),
}

enum Event {
    Greetd(u32, Said),
    /// For a screen: which look it is, the wallpaper, and that with date and clock.
    Look(String, u32, Arc<Picture>, Arc<Picture>, bool),
    Layout(String),
    /// The wallpaper stays without us now, or never will.
    Held,
}

struct State {
    registry: RegistryState,
    compositor: CompositorState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    layers: LayerShell,
    viewports: Option<WpViewporter>,
    shapes: Option<WpCursorShapeManagerV1>,
    queue: QueueHandle<State>,
    events: LoopHandle<'static, State>,
    stop: LoopSignal,
    sender: channel::Sender<Event>,

    screens: Vec<Screen>,
    main: String,
    entries: Vec<Entry>,
    view: View,
    /// Since when, and from the grid (or to it).
    moving: Option<(Instant, bool, usize)>,
    /// The look of whom is on the screens, and a number that grows with every change.
    look: Option<Person>,
    looks: u32,
    words: (String, String),
    clock: bool,

    greetd: Sender<Do>,
    count: u32,
    /// What was asked for: whether it is hidden, and the words if it is not just the password.
    asked: Option<(bool, Option<String>)>,
    /// Return was pressed before there was a question.
    early: bool,
    waiting: bool,
    /// When the last password went off, and how many characters it has: their dots stay until there is an answer.
    sent: Option<(Instant, usize)>,
    /// greetd failed. It is only asked again when someone wants that.
    broken: bool,
    secret: Secret,
    /// The field for the name with "Other…", and whether it is the one that is typed in.
    typed_name: String,
    naming: bool,
    hint: String,
    shaking: Option<Instant>,
    /// Coming (true) or going.
    fading: Option<(Instant, bool)>,
    done: bool,
    held: bool,
    /// Everything but the wallpaper has faded.
    gone: bool,

    sessions: Vec<Session>,
    session: usize,
    last: Last,
    layout: String,
    menu: Option<Menu>,

    keyboard: Option<WlKeyboard>,
    keys: Option<Keys>,
    group: u32,
    repeat: Option<(u32, RegistrationToken)>,
    repeat_rate: (u64, u64),
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    pointed: Option<(WlSurface, (f64, f64))>,
}

pub fn run(socket: String) -> Result<bool, Box<dyn Error>> {
    // SAFETY: plain calls into the C library before there are threads. 4 is PR_SET_DUMPABLE: no core dump with a password, no reading by other programs.
    unsafe {
        prctl(4, 0, 0, 0, 0);
        setlocale(6, c"".as_ptr());
    }
    let people = people::people();
    let sessions = people::sessions();
    let last = Last::read();
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let q = queue.handle();
    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    let (sender, receiver) = channel::channel();
    let heard = sender.clone();
    let greetd = greetd::start(socket, Box::new(move |n, said| drop(heard.send(Event::Greetd(n, said)))));
    // Without a list of people, or where /etc/liquidnix/login.json wants it, a name can be typed
    let wishes: serde_json::Value = std::fs::read_to_string("/etc/liquidnix/login.json").ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let other = people.is_empty() || people.len() > 25 || wishes["other"] == true || env::var_os("LIQUIDNIX_LOGIN_OTHER").is_some();
    let mut entries: Vec<Entry> = people.into_iter().map(|p| Entry { name: p.name.clone(), person: Some(p), face: None }).collect();
    // More than fit on a page have to be typed; the last one is always there
    if entries.len() > 24 && other {
        entries.sort_by_key(|e| e.person.as_ref().is_none_or(|p| p.login != last.who));
        entries.truncate(24);
    }
    if other {
        entries.push(Entry { person: None, name: "Other…".into(), face: None });
    }
    let recent = entries.iter().position(|e| e.person.as_ref().is_some_and(|p| p.login == last.who));
    let look = entries[recent.unwrap_or(0)].person.clone();
    let shm = Shm::bind(&globals, &q)?;
    let mut state = State {
        registry: RegistryState::new(&globals),
        compositor: CompositorState::bind(&globals, &q)?,
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        pool: SlotPool::new(1920 * 1080 * 4, &shm)?,
        shm,
        layers: LayerShell::bind(&globals, &q)?,
        viewports: globals.bind(&q, 1..=1, ()).ok(),
        shapes: globals.bind(&q, 1..=1, ()).ok(),
        queue: q.clone(),
        events: event_loop.handle(),
        stop: event_loop.get_signal(),
        sender,
        screens: vec![],
        main: focused().unwrap_or_default(),
        view: View::All(recent),
        entries,
        moving: None,
        look,
        looks: 0,
        words: words(),
        clock: true,
        greetd,
        count: 0,
        asked: None,
        early: false,
        waiting: false,
        sent: None,
        broken: false,
        secret: Secret::new(),
        typed_name: String::new(),
        naming: false,
        hint: String::new(),
        shaking: None,
        fading: None,
        done: false,
        held: true,
        gone: false,
        session: 0,
        sessions,
        last,
        layout: String::new(),
        menu: None,
        keyboard: None,
        keys: None,
        group: 0,
        repeat: None,
        repeat_rate: (400, 33),
        pointer: None,
        pointed: None,
    };
    queue.roundtrip(&mut state)?;
    queue.roundtrip(&mut state)?;
    let outputs: Vec<_> = state.outputs.outputs().collect();
    if !outputs.iter().any(|o| state.outputs.info(o).is_some_and(|i| i.name.as_ref() == Some(&state.main))) {
        state.main = outputs.iter().find_map(|o| state.outputs.info(o)?.name).unwrap_or_default();
    }
    outputs.into_iter().for_each(|o| state.add(o));
    if state.entries.len() == 1 {
        state.choose(0, false);
    }
    state.ask_layout();
    event_loop.handle().insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, state| {
        let words = words();
        if words != state.words {
            state.words = words;
            state.dress();
        }
        TimeoutAction::ToDuration(Duration::from_secs(1))
    })?;
    event_loop.handle().insert_source(receiver, |event, _, state| {
        if let channel::Event::Msg(event) = event {
            state.event(event);
        }
    })?;
    WaylandSource::new(connection.clone(), queue).insert(event_loop.handle())?;
    if let Err(e) = event_loop.run(None, &mut state, |_| {}) && !state.done {
        return Err(e.into());
    }
    let _ = connection.flush();
    Ok(state.done)
}

fn words() -> (String, String) {
    let mut at = Moment::default();
    let say = |format: &CStr, at: &Moment| {
        let mut out = [0u8; 128];
        // SAFETY: at most the buffer's length is written.
        let n = unsafe { strftime(out.as_mut_ptr().cast(), out.len(), format.as_ptr(), at) };
        String::from_utf8_lossy(&out[..n]).trim().to_string()
    };
    // SAFETY: Moment is as large as struct tm.
    unsafe {
        let now = time(std::ptr::null_mut());
        localtime_r(&now, &mut at);
    }
    let time = if say(c"%p", &at).is_empty() { say(c"%H:%M", &at) } else { say(c"%-I:%M", &at) };
    (time, say(c"%a %b %-d", &at))
}

fn hyprland(order: &str) -> Option<String> {
    let path = format!("{}/hypr/{}/.socket.sock", env::var("XDG_RUNTIME_DIR").ok()?, env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?);
    let mut socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    socket.write_all(order.as_bytes()).ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    Some(answer)
}
fn focused() -> Option<String> {
    let list: serde_json::Value = serde_json::from_str(&hyprland("j/monitors")?).ok()?;
    list.as_array()?.iter().find(|m| m["focused"] == true)?["name"].as_str().map(Into::into)
}
/// The keyboard's layout by name. A password typed with another one than expected is the usual way to be locked out.
fn layout() -> Option<String> {
    let all: serde_json::Value = serde_json::from_str(&hyprland("j/devices")?).ok()?;
    let list = all["keyboards"].as_array()?;
    list.iter().find(|k| k["main"] == true).or(list.first())?["active_keymap"].as_str().map(Into::into)
}

/// Notes for the program that started us (login/liquidnix-greeter), so that it knows whether this works.
fn note(what: &str) {
    if let Ok(dir) = env::var("LIQUIDNIX_LOGIN_RUN") {
        let _ = std::fs::write(PathBuf::from(dir).join(what), "");
    }
}

/// Gives the wallpapers to ../../../login/hold.c, which keeps them on the screens until the session draws.
fn hold(screens: &[(String, Arc<Picture>)]) -> std::io::Result<()> {
    let mut to = UnixStream::connect(env::var("LIQUIDNIX_LOGIN_HOLD").unwrap_or("/run/liquidnix/hold".into()))?;
    to.set_write_timeout(Some(Duration::from_secs(1)))?;
    to.set_read_timeout(Some(Duration::from_secs(1)))?;
    to.write_all(b"HOLD")?;
    to.write_all(&(screens.len() as u32).to_ne_bytes())?;
    for (name, wall) in screens {
        let mut about = [0u8; 32];
        let name = &name.as_bytes()[..name.len().min(31)];
        about[..name.len()].copy_from_slice(name);
        to.write_all(&about)?;
        to.write_all(&(wall.w as u32).to_ne_bytes())?;
        to.write_all(&(wall.h as u32).to_ne_bytes())?;
        let mut bytes = vec![0; wall.w * wall.h * 4];
        wall.bytes(&mut bytes, Area { x: 0, y: 0, w: wall.w, h: wall.h });
        to.write_all(&bytes)?;
    }
    let mut answer = [0; 5];
    to.read_exact(&mut answer)
}

/// CAMediaTimingFunction easeInEaseOut.
fn ease(t: f64) -> f64 {
    let at = |s: f64, a: f64, b: f64| 3. * a * s * (1. - s).powi(2) + 3. * b * s * s * (1. - s) + s * s * s;
    let (mut low, mut high) = (0., 1.);
    for _ in 0..30 {
        let s = (low + high) / 2.;
        if at(s, 0.42, 0.58) < t { low = s } else { high = s }
    }
    at(low, 0., 1.)
}

impl State {
    fn add(&mut self, output: WlOutput) {
        let Some(info) = self.outputs.info(&output) else { return };
        let (Some(name), Some((w, h))) = (info.name.clone(), info.logical_size) else { return };
        if w <= 0 || h <= 0 || self.screens.iter().any(|s| s.output == output) {
            return;
        }
        let mode = info.modes.iter().find(|m| m.current).map(|m| m.dimensions);
        let scale = mode.map_or(info.scale_factor as f64, |(a, b)| a.max(b) as f64 / w.max(h) as f64);
        let scale = if self.viewports.is_some() && (0.25..=8.).contains(&scale) { scale } else { 1. };
        let wl = self.compositor.create_surface(&self.queue);
        let view = self.viewports.as_ref().map(|v| v.get_viewport(&wl, &self.queue, ()));
        let layer = self.layers.create_layer_surface(&self.queue, wl, Layer::Overlay, Some("liquidnix-login"), Some(&output));
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(if self.main == name { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None });
        layer.commit();
        let none = || Arc::new(Picture::black(1, 1));
        self.screens.push(Screen { output, name: name.clone(), size: (w as u32, h as u32), scale, layer, view, configured: false, wall: none(), base: none(), now: Picture::black(1, 1), bytes: vec![], dark: false });
        self.prepare(&name);
    }

    /// The first picture of a screen, before anything can be seen.
    fn prepare(&mut self, name: &str) {
        let (main, look, words) = (self.main == name, self.look.clone(), self.words.clone());
        let Some(s) = self.screens.iter_mut().find(|s| s.name == name) else { return };
        let wall = Arc::new(wallpaper(look.as_ref(), s.pixels()));
        let (base, dark, clock) = dressed(&wall, s.size, s.scale, main, look.as_ref(), &words);
        (s.wall, s.base, s.dark) = (wall, base, dark);
        self.clock = clock;
        if main {
            let side = (face::SIDE * s.scale).round() as usize;
            let own = |p: &Person| people::picture(p, "picture", side, side).or_else(|| stock(&p.login, side));
            for e in &mut self.entries {
                e.face = Some(Arc::new(e.person.as_ref().and_then(own).unwrap_or_else(|| face::letter(if e.person.is_some() { &e.name } else { "…" }, side))));
            }
        }
        self.whole(name);
    }

    /// Clock, date and wallpaper again, beside the drawing.
    fn dress(&mut self) {
        self.looks += 1;
        for s in &self.screens {
            let (name, size, px, scale, main, count) = (s.name.clone(), s.size, s.pixels(), s.scale, self.main == s.name, self.looks);
            let (look, words, sender, old) = (self.look.clone(), self.words.clone(), self.sender.clone(), s.wall.clone());
            std::thread::spawn(move || {
                let wall = wallpaper(look.as_ref(), px);
                let wall = if wall.px == old.px { old } else { Arc::new(wall) };
                let (base, dark, _) = dressed(&wall, size, scale, main, look.as_ref(), &words);
                let _ = sender.send(Event::Look(name, count, wall, base, dark));
            });
        }
    }

    /// The parts that change, in points from the top: the menus above, people and fields below.
    fn parts(&self, s: &Screen) -> (Area, Area) {
        let p = s.places();
        let names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
        let low = (Grid::new(&p, &names).top.min(p.picture[1] - 7.) - 34. - 17. * 4. - 24.).max(0.);
        let high = (26. + 10. + 24. * self.sessions.len().max(3) as f64 + 4.).min(p.h);
        let all = |y: f64, h: f64| {
            let y0 = ((y * s.scale) as usize).min(s.base.h);
            Area { x: 0, y: y0, w: s.base.w, h: ((h * s.scale).ceil() as usize).min(s.base.h - y0) }
        };
        (all(0., high), all(low, p.h - low))
    }

    fn whole(&mut self, name: &str) {
        let Some(s) = self.screens.iter_mut().find(|s| s.name == name) else { return };
        s.now = s.base.cut(Area { x: 0, y: 0, w: s.base.w, h: s.base.h });
        s.bytes.resize(s.now.w * s.now.h * 4, 0);
        if self.main == name {
            let mut now = std::mem::replace(&mut s.now, Picture::black(1, 1));
            let s = self.screens.iter().find(|s| s.name == name).unwrap();
            self.upper(s, &mut now);
            self.lower(s, &mut now);
            let part = self.fading.map_or(1., |(t, coming)| {
                let t = (t.elapsed().as_secs_f64() / FADE).min(1.);
                if coming { t } else { 1. - t }
            });
            if part < 1. {
                now.px.iter_mut().zip(&s.wall.px).for_each(|(q, w)| *q = scene::mix(*w, *q, part as f32));
            }
            self.screens.iter_mut().find(|s| s.name == name).unwrap().now = now;
        }
        let s = self.screens.iter_mut().find(|s| s.name == name).unwrap();
        let all = Area { x: 0, y: 0, w: s.now.w, h: s.now.h };
        s.now.bytes(&mut s.bytes, all);
        self.present(name, all);
    }

    /// Draws one of the two parts again.
    fn redraw(&mut self, upper: bool) {
        if self.fading.is_some() {
            return; // every frame draws all of it
        }
        let main = self.main.clone();
        let Some(i) = self.screens.iter().position(|s| s.name == main) else { return };
        let a = { let (up, low) = self.parts(&self.screens[i]); if upper { up } else { low } };
        let mut now = std::mem::replace(&mut self.screens[i].now, Picture::black(1, 1));
        let s = &self.screens[i];
        now.px[a.y * a.w..(a.y + a.h) * a.w].copy_from_slice(&s.base.px[a.y * a.w..(a.y + a.h) * a.w]);
        // The two may overlap on a very small screen
        let (up, low) = self.parts(s);
        if upper || low.y < up.h { self.upper(s, &mut now) }
        if !upper || low.y < up.h { self.lower(s, &mut now) }
        let s = &mut self.screens[i];
        s.now = now;
        s.now.bytes(&mut s.bytes, a);
        self.present(&main, a);
    }

    fn items(&self, p: &Places) -> (Vec<(Item, f64, f64)>, &str) {
        let session = if self.sessions.len() > 1 { self.sessions[self.session].name.as_str() } else { "" };
        (face::items(p, &self.layout, session), session)
    }
    fn upper(&self, s: &Screen, to: &mut Picture) {
        let p = s.places();
        let (items, session) = self.items(&p);
        face::top(to, &p, s.scale, &items, &self.layout, session);
        if let Some(m) = &self.menu {
            m.draw(to, &p, s.scale);
        }
    }

    fn lower(&self, s: &Screen, to: &mut Picture) {
        let (p, scale) = (s.places(), s.scale);
        let names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
        let grid = Grid::new(&p, &names);
        let one = (p.picture[0], p.picture[1]);
        let face = |to: &mut Picture, i: usize, at: (f64, f64)| if let Some(f) = &self.entries[i].face { face::face(to, &p, scale, at, f) };
        let note = self.look.as_ref().and_then(|l| people::wishes(l).get("lock.message")?.as_str().map(String::from)).unwrap_or_default();
        if let Some((since, to_one, i)) = self.moving {
            // The names go at once; all pictures travel to the one that stays, which lies on top
            let t = ease((since.elapsed().as_secs_f64() / SWITCH).min(1.));
            let t = if to_one { t } else { 1. - t };
            for k in (0..names.len()).filter(|&k| k != i).chain([i]) {
                let from = grid.face(k);
                face(to, k, (from.0 + (one.0 - from.0) * t, from.1 + (one.1 - from.1) * t));
            }
            return;
        }
        match self.view {
            View::All(over) => {
                scene::message(to, &p, scale, &note, grid.top);
                if let Some(i) = over {
                    face::chosen(to, &p, scale, grid.cell(i));
                }
                for (i, n) in names.iter().enumerate() {
                    face(to, i, grid.face(i));
                    face::name(to, &p, scale, grid.cell(i), n);
                }
            }
            View::One(i) => {
                scene::message(to, &p, scale, &note, p.picture[1] - 7. - if self.entries[i].person.is_none() { 36. } else { 0. });
                let shift = self.shaking.and_then(|t| scene::shake(t.elapsed().as_secs_f64())).unwrap_or(0.);
                if self.entries[i].person.is_some() {
                    face(to, i, one);
                    scene::title(to, &p, scale, &names[i]);
                } else {
                    let mut above = p;
                    above.field[1] -= 36.;
                    let f = scene::Field { prompt: Some("Name".into()), typed: self.typed_name.chars().count(), shown: Some(self.typed_name.clone()), caret: self.naming, ..Default::default() };
                    scene::field(to, &above, scale, s.dark, &f);
                }
                let sent = self.sent.filter(|_| self.waiting);
                let (hidden, prompt) = self.asked.clone().unwrap_or((true, None));
                let shown = (!hidden).then(|| String::from_utf8_lossy(self.secret.bytes()).to_string());
                scene::field(to, &p, scale, s.dark, &scene::Field { prompt, shown, typed: sent.map_or(self.secret.characters(), |c| c.1), caret: !self.waiting && !self.naming, shift, hint: self.hint.clone(), busy: scene::Field::busy(sent.map(|c| c.0)) });
                if self.entries.len() > 1 {
                    face::back(to, &p, scale);
                }
            }
        }
    }

    fn present(&mut self, name: &str, a: Area) {
        let Some(s) = self.screens.iter().find(|s| s.name == name && s.configured) else { return };
        let (w, h) = (s.now.w as i32, s.now.h as i32);
        let Ok((buffer, canvas)) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Xrgb8888) else { return };
        canvas[..s.bytes.len()].copy_from_slice(&s.bytes);
        let wl = s.layer.wl_surface();
        wl.damage_buffer(a.x as i32, a.y as i32, a.w as i32, a.h as i32);
        if let Some(v) = &s.view {
            v.set_destination(s.size.0 as i32, s.size.1 as i32);
        }
        if name == self.main {
            wl.frame(&self.queue, wl.clone());
        }
        if buffer.attach_to(wl).is_ok() {
            wl.commit();
        }
    }

    /// The next picture of whatever moves.
    fn frame(&mut self) {
        if let Some((t, coming)) = self.fading {
            let over = t.elapsed().as_secs_f64() >= FADE;
            if over && !coming {
                if self.held {
                    self.leave();
                }
                if !std::mem::replace(&mut self.gone, true) {
                    let main = self.main.clone();
                    self.whole(&main); // nothing but the wallpaper
                }
                return;
            }
            if over {
                self.fading = None;
            }
            let main = self.main.clone();
            return self.whole(&main);
        }
        if self.moving.is_some_and(|m| m.0.elapsed().as_secs_f64() >= SWITCH) {
            self.moving = None;
            return self.redraw(false);
        }
        if self.shaking.is_some_and(|t| t.elapsed().as_secs_f64() >= 0.4) {
            self.shaking = None;
            return self.redraw(false);
        }
        if self.moving.is_some() || self.shaking.is_some() {
            self.redraw(false);
        }
    }

    /// The compositor ends first, with the wallpaper still on it: without our window it would be black for a few pictures.
    fn leave(&mut self) {
        if env::var_os("LIQUIDNIX_LOGIN_ALONE").is_some() {
            std::thread::spawn(|| hyprland("dispatch hl.dsp.exit()")); // the broken connection ends us, or the timer
        } else {
            self.stop.stop();
        }
    }

    // ---- who ----

    fn choose(&mut self, i: usize, moves: bool) {
        self.view = View::One(i);
        self.moving = moves.then(|| (Instant::now(), true, i));
        self.secret.clear();
        (self.hint, self.early, self.waiting, self.asked) = (String::new(), false, false, None);
        self.typed_name.clear();
        let person = self.entries[i].person.clone();
        self.naming = person.is_none();
        if let Some(p) = person {
            self.session = self.last.session(&p.login).and_then(|id| self.sessions.iter().position(|s| s.id == id)).unwrap_or(0);
            self.begin(p.login.clone());
            if self.look.as_ref() != Some(&p) {
                self.look = Some(p);
                self.dress();
            }
        }
        self.redraw(true);
        self.redraw(false);
    }
    fn begin(&mut self, login: String) {
        self.count += 1;
        (self.asked, self.broken) = (None, false);
        let _ = self.greetd.send(Do::Begin(login));
    }
    fn back(&mut self) {
        let View::One(i) = self.view else { return };
        if self.entries.len() < 2 || self.waiting {
            return;
        }
        self.view = View::All(Some(i));
        self.moving = Some((Instant::now(), false, i));
        self.secret.clear();
        self.hint.clear();
        self.early = false;
        self.redraw(false);
    }
    fn login(&self) -> Option<String> {
        let View::One(i) = self.view else { return None };
        Some(self.entries[i].person.as_ref().map_or(self.typed_name.trim().to_string(), |p| p.login.clone())).filter(|l| !l.is_empty())
    }

    // ---- greetd ----

    fn event(&mut self, event: Event) {
        match event {
            Event::Look(name, count, wall, base, dark) => {
                if count == self.looks && let Some(s) = self.screens.iter_mut().find(|s| s.name == name && s.pixels() == (base.w, base.h)) {
                    (s.wall, s.base, s.dark) = (wall, base, dark);
                    self.whole(&name);
                }
            }
            Event::Layout(name) => {
                if name != self.layout {
                    self.layout = name;
                    self.redraw(true);
                }
            }
            Event::Held => {
                self.held = true;
                if self.gone {
                    self.leave();
                }
            }
            Event::Greetd(n, said) if n == self.count => self.said(said),
            Event::Greetd(..) => {}
        }
    }
    fn said(&mut self, said: Said) {
        match said {
            Said::Ask { hidden, text } => {
                let plain = text.trim_end_matches([':', ' ']).to_string();
                self.asked = Some((hidden, (!hidden || !plain.eq_ignore_ascii_case("password")).then_some(plain).filter(|t| !t.is_empty())));
                self.waiting = false;
                if self.early {
                    return self.submit();
                }
            }
            Said::Tell { text, .. } => {
                if !text.is_empty() {
                    self.hint = text;
                }
            }
            Said::Right => {
                let Some(s) = self.sessions.get(self.session) else {
                    self.hint = "No desktop is installed that can be started here.".into();
                    self.waiting = false;
                    return self.redraw(false);
                };
                self.waiting = true;
                let _ = self.greetd.send(Do::Start { command: s.command.clone(), env: s.env() });
            }
            Said::No { wrong, text } => {
                self.secret.clear();
                (self.waiting, self.early, self.asked, self.broken) = (false, false, None, !wrong);
                if wrong {
                    self.shaking = Some(Instant::now());
                    // The next try. A name that was typed stays
                    if let Some(login) = self.login() {
                        self.begin(login);
                    }
                }
                if !text.is_empty() {
                    self.hint = text;
                }
            }
            Said::Starts => {
                let (login, session) = (self.login().unwrap_or_default(), self.sessions[self.session].id.clone());
                if let Err(e) = self.last.write(&login, &session) {
                    eprintln!("liquidnix-login: who logged in is not remembered: {e}");
                }
                note("done");
                self.done = true;
                self.menu = None;
                self.fading = Some((Instant::now(), false));
                // The wallpapers go to liquidnix-hold while the rest fades, and we leave when it has them
                let screens: Vec<_> = self.screens.iter().filter(|s| self.outputs.info(&s.output).is_some_and(|i| i.transform == wl_output::Transform::Normal))
                    .map(|s| (s.name.clone(), s.wall.clone())).collect();
                let sender = self.sender.clone();
                self.held = false;
                std::thread::spawn(move || {
                    if let Err(e) = hold(&screens) {
                        eprintln!("liquidnix-login: the screen may be black for a moment: {e}");
                    }
                    let _ = sender.send(Event::Held);
                });
                // Even if no frame comes any more
                let stop = self.stop.clone();
                let _ = self.events.insert_source(Timer::from_duration(Duration::from_millis(2500)), move |_, _, _| {
                    stop.stop();
                    TimeoutAction::Drop
                });
                let main = self.main.clone();
                return self.whole(&main);
            }
        }
        self.redraw(false);
    }

    fn submit(&mut self) {
        if self.waiting || self.done {
            return;
        }
        if self.naming {
            if let Some(login) = self.login() {
                self.naming = false;
                self.begin(login);
                self.redraw(false);
            }
            return;
        }
        if self.secret.characters() == 0 && self.asked.as_ref().is_none_or(|a| a.1.is_none()) {
            return;
        }
        if self.asked.is_none() {
            // The question is still on its way, or the last try broke
            if std::mem::take(&mut self.broken) && let Some(login) = self.login() {
                self.begin(login);
            }
            self.early = true;
            return;
        }
        let since = Instant::now();
        (self.early, self.waiting, self.sent) = (false, true, Some((since, self.secret.characters())));
        self.hint.clear();
        self.redraw(false);
        let _ = self.events.insert_source(Timer::from_duration(scene::PATIENCE), move |_, _, state| {
            if !state.waiting || state.done || state.sent.is_none_or(|c| c.0 != since) {
                return TimeoutAction::Drop;
            }
            state.redraw(false);
            TimeoutAction::ToDuration(crate::draw::SPIN)
        });
        let secret = std::mem::replace(&mut self.secret, Secret::new());
        let _ = self.greetd.send(Do::Answer(secret));
    }

    // ---- menus ----

    fn open(&mut self, what: Item) {
        let Some(s) = self.screens.iter().find(|s| s.name == self.main) else { return };
        let p = s.places();
        let from = self.items(&p).0.iter().find(|i| i.0 == what).map_or(0., |i| i.1);
        self.menu = match what {
            _ if self.menu.as_ref().is_some_and(|m| m.of == what) => None,
            Item::Power => Some(Menu::new(&p, what, from, ["Restart", "Shut Down", "Sleep"].map(String::from).into(), None)),
            Item::Session => Some(Menu::new(&p, what, from, self.sessions.iter().map(|s| s.name.clone()).collect(), Some(self.session))),
            Item::Layout => {
                std::thread::spawn(|| hyprland("switchxkblayout all next"));
                self.ask_layout();
                None
            }
        };
        self.redraw(true);
    }
    fn pick(&mut self, row: usize) {
        let Some(m) = self.menu.take() else { return };
        match m.of {
            Item::Power => {
                let what = ["reboot", "poweroff", "suspend"][row.min(2)];
                std::thread::spawn(move || {
                    if !Command::new("systemctl").arg(what).status().is_ok_and(|s| s.success()) {
                        eprintln!("liquidnix-login: systemctl {what} did not work");
                    }
                });
            }
            Item::Session => self.session = row.min(self.sessions.len() - 1),
            Item::Layout => {}
        }
        self.redraw(true);
    }
    /// Hyprland knows it a moment after the keyboard has changed.
    fn ask_layout(&self) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            if let Some(l) = layout() {
                let _ = sender.send(Event::Layout(l));
            }
        });
    }

    // ---- keys and pointer ----

    fn key(&mut self, code: u32, again: bool) {
        if self.done {
            return;
        }
        let Some(keys) = &mut self.keys else { return };
        let key = if again { keys.key(code) } else { keys.press(code) };
        if let Some(m) = &mut self.menu {
            let (n, over) = (m.rows.len(), m.over);
            match key {
                Key::Down => m.over = Some(over.map_or(0, |i| (i + 1) % n)),
                Key::Up => m.over = Some(over.map_or(n - 1, |i| (i + n - 1) % n)),
                Key::Return if !again => match over {
                    Some(i) => return self.pick(i),
                    None => self.menu = None,
                },
                Key::Escape => self.menu = None,
                _ => return,
            }
            return self.redraw(true);
        }
        match self.view {
            View::All(over) => {
                let (n, columns) = (self.entries.len(), ((self.entries.len() as f64).sqrt() as usize).clamp(1, 5));
                let to = |by: isize| Some(over.map_or(0, |i| i.checked_add_signed(by).filter(|i| *i < n).unwrap_or(i)));
                self.view = View::All(match key {
                    Key::Right | Key::Tab => to(1),
                    Key::Left | Key::BackTab => to(-1),
                    Key::Down => to(columns as isize),
                    Key::Up => to(-(columns as isize)),
                    Key::Text(t) if t != " " => {
                        let t = t.to_lowercase();
                        self.entries.iter().position(|e| e.name.to_lowercase().starts_with(&t)).or(over)
                    }
                    Key::Return | Key::Text(_) if !again && self.moving.is_none() && let Some(i) = over => return self.choose(i, true),
                    _ => return,
                });
            }
            View::One(_) if self.waiting => return,
            View::One(_) => match key {
                Key::Escape if self.secret.characters() == 0 && self.typed_name.is_empty() => return self.back(),
                Key::Escape if self.naming => self.typed_name.clear(),
                Key::Escape => self.secret.clear(),
                Key::Tab | Key::BackTab if !again && self.login().is_some() && self.entries.iter().any(|e| e.person.is_none()) => {
                    let other = matches!(self.view, View::One(i) if self.entries[i].person.is_none());
                    match (other, self.naming) {
                        (true, true) => return self.submit(),
                        (true, false) => {
                            self.naming = true;
                            self.secret.clear();
                        }
                        _ => return,
                    }
                }
                Key::Text(t) if self.naming => if self.typed_name.len() < 64 { self.typed_name.push_str(&t) },
                Key::Backspace if self.naming => drop(self.typed_name.pop()),
                Key::Text(t) => self.secret.push(&t),
                Key::Backspace => self.secret.pop(),
                Key::Return if !again => return self.submit(),
                _ => return,
            },
        }
        self.redraw(false);
    }

    /// Where the pointer is on the screen with the fields.
    fn at(&self) -> Option<(f64, f64, Places)> {
        let (surface, (x, y)) = self.pointed.as_ref()?;
        let s = self.screens.iter().find(|s| s.name == self.main && s.layer.wl_surface() == surface)?;
        Some((*x, *y, s.places()))
    }
    fn moved(&mut self) {
        let Some((x, y, p)) = self.at() else { return };
        if let Some(m) = &mut self.menu {
            let over = m.row(x, y);
            if over != m.over {
                m.over = over;
                self.redraw(true);
            }
        } else if let View::All(over) = self.view && self.moving.is_none() {
            let names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
            if let Some(i) = Grid::new(&p, &names).at(x, y) && over != Some(i) {
                self.view = View::All(Some(i));
                self.redraw(false);
            }
        }
    }
    fn click(&mut self) {
        let Some((x, y, p)) = self.at() else { return };
        if self.done {
            return;
        }
        if let Some(i) = self.items(&p).0.iter().find(|i| y < 26. && (i.1 - 4.0..i.1 + i.2 + 4.).contains(&x)).map(|i| i.0) {
            return self.open(i);
        }
        if let Some(m) = &self.menu {
            match m.row(x, y) {
                Some(i) => self.pick(i),
                None => {
                    self.menu = None;
                    self.redraw(true);
                }
            }
            return;
        }
        match self.view {
            View::All(_) if self.moving.is_none() => {
                let names: Vec<String> = self.entries.iter().map(|e| e.name.clone()).collect();
                if let Some(i) = Grid::new(&p, &names).at(x, y) {
                    self.choose(i, true);
                }
            }
            View::One(i) => {
                let (f, b) = (p.field, face::back_at(&p));
                let within = |l: f64, t: f64, w: f64| (l..l + w).contains(&x) && (t..t + 28.).contains(&y);
                if (x - (f[0] + f[2] - 14.)).hypot(y - (f[1] + 14.)) <= 10. && !self.naming {
                    self.submit(); // the arrow
                } else if within(b.0, b.1, 28.) {
                    self.back();
                } else if self.entries[i].person.is_none() && !self.waiting {
                    if within(f[0], f[1] - 36., f[2]) && !self.naming {
                        self.naming = true;
                        self.secret.clear();
                        self.redraw(false);
                    } else if within(f[0], f[1], f[2]) && self.naming {
                        self.submit();
                    }
                }
            }
            _ => {}
        }
    }
    fn stop_repeat(&mut self) {
        if let Some((_, t)) = self.repeat.take() {
            self.events.remove(t);
        }
    }
}

/// What someone has published, or the computer's own picture.
fn wallpaper(who: Option<&Person>, (w, h): (usize, usize)) -> Picture {
    who.and_then(|p| people::picture(p, "wallpaper", w, h))
        .or_else(|| ["wallpaper", "wallpaper.jpg", "wallpaper.png"].iter().find_map(|n| scene::load(&crate::apps::data_home().join(n), w, h)))
        // Nobody has logged in here yet: what a new session begins with (../wallpaper.rs)
        .or_else(|| scene::load(&crate::assets::path("wallpapers/Tahoe.jpg"), w, h))
        .unwrap_or_else(|| {
            // Nothing at all: a calm blue instead of black, which would look broken
            scene::fill(1, 256, w, h, |_, y| { let t = y as f32 / 255.; [0.10 + 0.08 * t, 0.20 + 0.16 * t, 0.42 + 0.2 * t] })
        })
}
/// One of macOS's own pictures, the same one every time, if the installer has put them there.
fn stock(login: &str, side: usize) -> Option<Picture> {
    let mut list: Vec<_> = std::fs::read_dir(crate::assets::path("user-pictures")).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
    list.sort();
    let number = login.bytes().fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    (!list.is_empty()).then(|| list.swap_remove(number % list.len())).and_then(|p| scene::load(&p, side, side))
}
fn dressed(wall: &Arc<Picture>, (w, h): (u32, u32), scale: f64, main: bool, who: Option<&Person>, words: &(String, String)) -> (Arc<Picture>, bool, bool) {
    let p = scene::places(w as f64, h as f64);
    if !main {
        return (wall.clone(), false, true);
    }
    let clock = who.and_then(|w| people::wishes(w).get("lock.clock")?.as_bool()).unwrap_or(true);
    let mut base = wall.cut(Area { x: 0, y: 0, w: wall.w, h: wall.h });
    scene::still(&mut base, &p, scale, &scene::Still { date: &words.1, time: clock.then_some(&*words.0), name: "", picture: None, layout: None, message: "" });
    (Arc::new(base), scene::bright(wall, &p, scale), clock)
}

// ---- Wayland ----

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.screens.retain(|s| s.layer != *layer);
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        let Some(s) = self.screens.iter_mut().find(|s| s.layer == *layer) else { return };
        let (first, name) = (!s.configured, s.name.clone());
        s.configured = true;
        if configure.new_size != s.size && configure.new_size.0 > 0 && configure.new_size.1 > 0 {
            s.size = configure.new_size;
            self.prepare(&name);
        }
        if first && name == self.main && !self.done {
            self.fading = Some((Instant::now(), true));
            note("shown");
        }
        self.whole(&name);
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.frame();
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if self.screens.is_empty() {
            self.main = self.outputs.info(&output).and_then(|i| i.name).unwrap_or_default();
        }
        self.add(output);
    }
    fn update_output(&mut self, connection: &Connection, queue: &QueueHandle<Self>, output: WlOutput) {
        if !self.screens.iter().any(|s| s.output == output) {
            self.new_output(connection, queue, output);
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        self.screens.retain(|s| s.output != output);
        if !self.screens.iter().any(|s| s.name == self.main) && let Some(s) = self.screens.first() {
            let name = s.name.clone();
            s.layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            self.main = name.clone();
            self.prepare(&name);
        }
    }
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
            let pointer = seat.get_pointer(q, ());
            let shape = self.shapes.as_ref().map(|s| s.get_pointer(&pointer, q, ()));
            self.pointer = Some((pointer, shape));
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && let Some(k) = self.keyboard.take() {
            self.stop_repeat();
            if k.version() >= 3 {
                k.release();
            }
        } else if capability == Capability::Pointer && let Some((p, shape)) = self.pointer.take() {
            if let Some(s) = shape {
                s.destroy();
            }
            if p.version() >= 3 {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } if size < 1 << 22 => {
                let mut text = vec![0; size as usize];
                if File::from(fd).read_exact_at(&mut text, 0).is_ok() {
                    state.keys = Keys::new(&String::from_utf8_lossy(&text));
                }
                state.ask_layout();
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(k) = &mut state.keys {
                    k.modifiers(mods_depressed, mods_latched, mods_locked, group);
                }
                if group != state.group {
                    state.group = group;
                    state.ask_layout();
                }
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(pressed), .. } => {
                if pressed == wl_keyboard::KeyState::Pressed {
                    state.stop_repeat();
                    state.key(key, false);
                    if state.repeat_rate.1 > 0 && state.keys.as_ref().is_some_and(|k| k.repeats(key)) {
                        let token = state.events.insert_source(Timer::from_duration(Duration::from_millis(state.repeat_rate.0)), move |_, _, state| {
                            state.key(key, true);
                            TimeoutAction::ToDuration(Duration::from_millis(state.repeat_rate.1))
                        });
                        state.repeat = token.ok().map(|t| (key, t));
                    }
                } else if state.repeat.as_ref().is_some_and(|r| r.0 == key) {
                    state.stop_repeat();
                }
            }
            wl_keyboard::Event::Leave { .. } => state.stop_repeat(),
            wl_keyboard::Event::RepeatInfo { rate, delay } => state.repeat_rate = (delay.max(1) as u64, if rate > 0 { 1000 / rate as u64 } else { 0 }),
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { serial, surface, surface_x, surface_y } => {
                if let Some((_, Some(shape))) = &state.pointer {
                    shape.set_shape(serial, Shape::Default);
                }
                state.pointed = Some((surface, (surface_x, surface_y)));
                state.moved();
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                if let Some(p) = &mut state.pointed {
                    p.1 = (surface_x, surface_y);
                }
                state.moved();
            }
            wl_pointer::Event::Leave { .. } => state.pointed = None,
            wl_pointer::Event::Button { button: 0x110, state: WEnum::Value(wl_pointer::ButtonState::Released), .. } => state.click(),
            _ => {}
        }
    }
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
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_compositor!(State);
delegate_layer!(State);
delegate_output!(State);
delegate_registry!(State);
delegate_seat!(State);
delegate_shm!(State);
