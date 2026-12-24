//! Locks the session with ext-session-lock and shows macOS's lock screen: on the monitor in use the whole screen, on the others the wallpaper.
//! If this program dies, the compositor keeps the session locked.
use crate::{auth::{Door, Secret}, keys::{Key, Keys}, scene::{self, Area, Picture}};
use calloop::{EventLoop, LoopHandle, LoopSignal, RegistrationToken, channel, timer::{TimeoutAction, Timer}};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_seat, delegate_session_lock, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState},
    session_lock::{SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure},
    shell::{WaylandSurface, wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::{env, error::Error, ffi::{CStr, c_char, c_int}, fs::File, os::unix::fs::FileExt, path::{Path, PathBuf}, process::{Command, ExitCode}, sync::Arc, time::{Duration, Instant}};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_keyboard::{self, WlKeyboard}, wl_output::{self, WlOutput}, wl_pointer::{self, WlPointer}, wl_seat::WlSeat, wl_shm, wl_surface::WlSurface},
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1, wp_alpha_modifier_v1::WpAlphaModifierV1},
    cursor_shape::v1::client::{wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1}, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1},
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

/// How long LUI2Window takes to come or go, linearly.
const FADE: f64 = 0.25;

unsafe extern "C" {
    fn getuid() -> u32;
    fn getpwuid(id: u32) -> *const Passwd;
    fn prctl(option: c_int, value: usize, a: usize, b: usize, c: usize) -> c_int;
    fn setlocale(category: c_int, name: *const c_char) -> *const c_char;
    fn time(to: *mut i64) -> i64;
    fn localtime_r(time: *const i64, to: *mut Moment) -> *mut Moment;
    fn strftime(to: *mut c_char, most: usize, format: *const c_char, at: *const Moment) -> usize;
}
#[repr(C)]
struct Passwd {
    name: *const c_char,
    password: *const c_char,
    uid: u32,
    gid: u32,
    gecos: *const c_char,
}
#[repr(C)]
#[derive(Default)]
struct Moment([u64; 8]); // struct tm, 56 bytes

#[derive(PartialEq)]
enum Phase {
    /// The picture fades in over the desktop; the keyboard is taken already.
    In,
    /// Asked for the lock, no answer yet.
    Asked,
    Locked,
    /// The password was right: the picture is put over the desktop, the lock goes, the picture fades out.
    Out,
}

struct Surface {
    wl: WlSurface,
    view: Option<WpViewport>,
    configured: bool,
}
struct Veil {
    layer: LayerSurface,
    at: Surface,
    alpha: WpAlphaModifierSurfaceV1,
}

struct Screen {
    output: WlOutput,
    name: String,
    size: (u32, u32),
    scale: f64,
    wall: Arc<Picture>,
    /// The wallpaper with everything but the field, and that with the field.
    base: Picture,
    now: Picture,
    bytes: Vec<u8>,
    dark: bool,
    lock: Option<(SessionLockSurface, Surface)>,
    veil: Option<Veil>,
}

impl Screen {
    fn pixels(&self) -> (usize, usize) {
        pixels(self.size, self.scale)
    }
    fn places(&self) -> scene::Places {
        scene::places(self.size.0 as f64, self.size.1 as f64)
    }
}

fn pixels((w, h): (u32, u32), scale: f64) -> (usize, usize) {
    ((w as f64 * scale).round() as usize, (h as f64 * scale).round() as usize)
}

struct Words {
    time: String,
    date: String,
}

enum Event {
    Still(String, Picture),
    Answer(bool, String),
}

struct State {
    registry: RegistryState,
    compositor: CompositorState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    layers: Option<LayerShell>,
    alpha: Option<WpAlphaModifierV1>,
    viewports: Option<WpViewporter>,
    shapes: Option<WpCursorShapeManagerV1>,
    locks: SessionLockState,
    queue: QueueHandle<State>,
    events: LoopHandle<'static, State>,
    stop: LoopSignal,
    sender: channel::Sender<Event>,

    phase: Phase,
    lock: Option<SessionLock>,
    /// When the fade began.
    since: Option<Instant>,
    screens: Vec<Screen>,
    /// The monitor with the clock and the field.
    main: String,
    ended: Option<bool>,

    door: Door,
    user: String,
    face: Option<PathBuf>,
    words: Words,
    secret: Secret,
    /// Since when, and how many characters it has: their dots stay until there is an answer.
    checking: Option<(Instant, usize)>,
    hint: String,
    shaking: Option<Instant>,

    keyboard: Option<WlKeyboard>,
    keys: Option<Keys>,
    repeat: Option<(u32, RegistrationToken)>,
    repeat_rate: (u64, u64),
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    pointed: Option<(WlSurface, (f64, f64))>,
}

pub fn run(services: &str, immediate: bool) -> ExitCode {
    match session(services, immediate) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("liquidnix-lock: {e}");
            ExitCode::FAILURE
        }
    }
}

fn session(services: &str, immediate: bool) -> Result<bool, Box<dyn Error>> {
    // SAFETY: plain calls into the C library before there are threads. 4 is PR_SET_DUMPABLE: no core dump with a password, no reading by other programs.
    let (user, name) = unsafe {
        prctl(4, 0, 0, 0, 0);
        setlocale(6, c"".as_ptr());
        let entry = getpwuid(getuid());
        if entry.is_null() {
            return Err("who is using this computer?".into());
        }
        let text = |p: *const c_char| if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().to_string() };
        let user = text((*entry).name);
        let name = text((*entry).gecos).split(',').next().unwrap_or_default().trim().to_string();
        (user.clone(), if name.is_empty() { user } else { name })
    };
    let door = Door::find(services, &user).ok_or("there is no PAM service to ask for the password (liquidnix, hyprlock, swaylock or login): not locking")?;

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let q = queue.handle();
    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    let (sender, receiver) = channel::channel();
    let shm = Shm::bind(&globals, &q)?;
    let mut state = State {
        registry: RegistryState::new(&globals),
        compositor: CompositorState::bind(&globals, &q)?,
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        pool: SlotPool::new(1920 * 1080 * 4, &shm)?,
        shm,
        layers: LayerShell::bind(&globals, &q).ok(),
        alpha: globals.bind(&q, 1..=1, ()).ok(),
        viewports: globals.bind(&q, 1..=1, ()).ok(),
        shapes: globals.bind(&q, 1..=1, ()).ok(),
        locks: SessionLockState::new(&globals, &q),
        queue: q.clone(),
        events: event_loop.handle(),
        stop: event_loop.get_signal(),
        sender,
        phase: Phase::In,
        lock: None,
        since: None,
        screens: vec![],
        main: focused().unwrap_or_default(),
        ended: None,
        door,
        face: face(&user),
        user: name,
        words: words(),
        secret: Secret::new(),
        checking: None,
        hint: String::new(),
        shaking: None,
        keyboard: None,
        keys: None,
        repeat: None,
        repeat_rate: (400, 33),
        pointer: None,
        pointed: None,
    };
    queue.roundtrip(&mut state)?;
    queue.roundtrip(&mut state)?;
    // Everything is drawn before anything is locked.
    let outputs: Vec<_> = state.outputs.outputs().collect();
    if !outputs.iter().any(|o| state.outputs.info(o).is_some_and(|i| i.name.as_ref() == Some(&state.main))) {
        state.main = outputs.iter().find_map(|o| state.outputs.info(o)?.name).unwrap_or_default();
    }
    outputs.into_iter().for_each(|o| state.add(o));

    if immediate || state.screens.is_empty() || !state.veils(KeyboardInteractivity::Exclusive) {
        state.ask()?;
    } else {
        // Whatever happens to the fade, the lock comes.
        event_loop.handle().insert_source(Timer::from_duration(Duration::from_millis(700)), |_, _, state| {
            if state.phase == Phase::In {
                state.ask_or_end();
            }
            TimeoutAction::Drop
        })?;
    }
    event_loop.handle().insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, state| {
        let words = words();
        if words.time != state.words.time || words.date != state.words.date {
            state.words = words;
            let main = state.main.clone();
            state.draw_still(&main);
        }
        TimeoutAction::ToDuration(Duration::from_secs(1))
    })?;
    event_loop.handle().insert_source(receiver, |event, _, state| {
        if let channel::Event::Msg(event) = event {
            state.event(event);
        }
    })?;
    WaylandSource::new(connection.clone(), queue).insert(event_loop.handle())?;
    event_loop.run(None, &mut state, |_| {})?;
    connection.roundtrip()?;
    Ok(state.ended == Some(true))
}

// ---- what is shown ----

fn words() -> Words {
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
    // Languages without AM and PM have 24 hours.
    let time = if say(c"%p", &at).is_empty() { say(c"%H:%M", &at) } else { say(c"%-I:%M", &at) };
    Words { time, date: say(c"%a %b %-d", &at) }
}

fn focused() -> Option<String> {
    use std::{io::{Read, Write}, os::unix::net::UnixStream};
    let path = format!("{}/hypr/{}/.socket.sock", env::var("XDG_RUNTIME_DIR").ok()?, env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?);
    let mut socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    socket.write_all(b"j/monitors").ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    let list: serde_json::Value = serde_json::from_str(&answer).ok()?;
    list.as_array()?.iter().find(|m| m["focused"] == true)?["name"].as_str().map(Into::into)
}

/// The user's picture, or one of macOS's own, the same one every time.
fn face(user: &str) -> Option<PathBuf> {
    let home = PathBuf::from(env::var("HOME").unwrap_or_default());
    let own = [home.join(".face"), home.join(".face.icon"), Path::new("/var/lib/AccountsService/icons").join(user)];
    if let Some(p) = own.into_iter().find(|p| p.is_file()) {
        return Some(p);
    }
    let mut list: Vec<_> = std::fs::read_dir(crate::assets::path("user-pictures")).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
    list.sort();
    let number = user.bytes().fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    (!list.is_empty()).then(|| list.swap_remove(number % list.len()))
}

fn wallpaper(output: &str, (w, h): (usize, usize)) -> Picture {
    let said = Command::new("timeout").args(["1", "awww", "query"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let shown = said.lines().find(|l| l.trim_start_matches([':', ' ']).starts_with(&format!("{output}:"))).and_then(|l| Some(PathBuf::from(l.split_once("image: ")?.1.trim())));
    // Without awww: the link our session keeps (../wallpaper.rs), or HyDE's where that is
    let home = PathBuf::from(env::var("HOME").unwrap_or_default());
    let state = env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()).map_or(home.join(".local/state"), PathBuf::from);
    let kept = if env::var_os("LIQUIDNIX_SESSION").is_some() { state.join("liquidnix/wallpaper") } else { home.join(".cache/hyde/wall.set") };
    shown.into_iter().chain([kept]).find_map(|p| scene::load(&p, w, h)).unwrap_or_else(|| Picture::black(w, h))
}

impl State {
    fn add(&mut self, output: WlOutput) {
        let Some(info) = self.outputs.info(&output) else { return };
        let (Some(name), Some((w, h))) = (info.name.clone(), info.logical_size) else { return };
        if w <= 0 || h <= 0 || self.screens.iter().any(|s| s.output == output) {
            return;
        }
        let size = (w as u32, h as u32);
        // Physical over logical pixels, also where that is not whole. Turned monitors have the sides the other way round.
        let mode = info.modes.iter().find(|m| m.current).map(|m| m.dimensions);
        let scale = mode.map_or(info.scale_factor as f64, |(a, b)| a.max(b) as f64 / w.max(h) as f64);
        let scale = if self.viewports.is_some() && (0.25..=8.).contains(&scale) { scale } else { 1. };
        let black = || Picture::black(1, 1);
        self.screens.push(Screen { output, name: name.clone(), size, scale, wall: black().into(), base: black(), now: black(), bytes: vec![], dark: false, lock: None, veil: None });
        self.prepare(&name);
    }

    /// Everything for a monitor's size, from the wallpaper on.
    fn prepare(&mut self, name: &str) {
        let (words, user, face, main) = (Words { ..words() }, self.user.clone(), self.face.clone(), self.main == name);
        let layout = None; // macOS shows it with more than one layout; Wayland does not say how many there are
        let Some(s) = self.screens.iter_mut().find(|s| s.name == name) else { return };
        s.wall = wallpaper(name, s.pixels()).into();
        s.dark = main && scene::bright(&s.wall, &s.places(), s.scale);
        s.base = if main { picture(&s.wall, &s.places(), s.scale, &words, &user, face.as_deref(), layout) } else { s.wall.cut(Area { x: 0, y: 0, w: s.wall.w, h: s.wall.h }) };
        self.whole(name);
    }

    /// Clock and date again, on a thread: it takes longer than a frame.
    fn draw_still(&self, name: &str) {
        let Some(s) = self.screens.iter().find(|s| s.name == name) else { return };
        let (wall, places, scale, name) = (s.wall.clone(), s.places(), s.scale, s.name.clone());
        let (user, face, words, sender) = (self.user.clone(), self.face.clone(), words(), self.sender.clone());
        std::thread::spawn(move || sender.send(Event::Still(name, picture(&wall, &places, scale, &words, &user, face.as_deref(), None))));
    }

    /// The whole picture from `base`.
    fn whole(&mut self, name: &str) {
        let field = (self.main == name).then(|| self.field());
        let Some(s) = self.screens.iter_mut().find(|s| s.name == name) else { return };
        let all = Area { x: 0, y: 0, w: s.base.w, h: s.base.h };
        s.now = s.base.cut(all);
        if let Some(f) = field {
            let places = s.places();
            scene::field(&mut s.now, &places, s.scale, s.dark, &f);
        }
        s.bytes.resize(all.w * all.h * 4, 0);
        s.now.bytes(&mut s.bytes, all);
    }

    fn field(&self) -> scene::Field {
        scene::Field {
            typed: self.checking.map_or(self.secret.characters(), |c| c.1),
            busy: scene::Field::busy(self.checking.map(|c| c.0)),
            caret: self.checking.is_none() && self.phase != Phase::Out,
            shift: self.shaking.and_then(|t| scene::shake(t.elapsed().as_secs_f64())).unwrap_or(0.),
            hint: self.hint.clone(),
            ..Default::default()
        }
    }

    /// Only the field and the line below it.
    fn redraw(&mut self) {
        let (field, main) = (self.field(), self.main.clone());
        let Some(s) = self.screens.iter_mut().find(|s| s.name == main) else { return };
        let (places, w) = (s.places(), s.now.w);
        let a = places.moving(s.scale);
        for y in a.y..(a.y + a.h).min(s.now.h) {
            s.now.px[y * w + a.x..y * w + a.x + a.w].copy_from_slice(&s.base.px[y * w + a.x..y * w + a.x + a.w]);
        }
        scene::field(&mut s.now, &places, s.scale, s.dark, &field);
        s.now.bytes(&mut s.bytes, a);
        self.present(&main, Some(a));
    }

    /// Shows a monitor's picture on whichever of its surfaces are ready.
    fn present(&mut self, name: &str, changed: Option<Area>) {
        let Some(s) = self.screens.iter().find(|s| s.name == name) else { return };
        let (w, h) = (s.now.w as i32, s.now.h as i32);
        let surfaces = [s.lock.as_ref().map(|l| &l.1), s.veil.as_ref().map(|v| &v.at)];
        for at in surfaces.into_iter().flatten().filter(|a| a.configured) {
            let Ok((buffer, canvas)) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Xrgb8888) else { continue };
            canvas[..s.bytes.len()].copy_from_slice(&s.bytes);
            let a = changed.unwrap_or(Area { x: 0, y: 0, w: s.now.w, h: s.now.h });
            at.wl.damage_buffer(a.x as i32, a.y as i32, a.w as i32, a.h as i32);
            if let Some(v) = &at.view {
                v.set_destination(s.size.0 as i32, s.size.1 as i32);
            }
            at.wl.frame(&self.queue, at.wl.clone());
            if buffer.attach_to(&at.wl).is_ok() {
                at.wl.commit();
            }
        }
    }

    fn surface(&self) -> Surface {
        let wl = self.compositor.create_surface(&self.queue);
        let view = self.viewports.as_ref().map(|v| v.get_viewport(&wl, &self.queue, ()));
        Surface { wl, view, configured: false }
    }

    // ---- the fade ----

    /// Puts the picture over the desktop, for the fade. Without the protocols for that there is none.
    fn veils(&mut self, keyboard: KeyboardInteractivity) -> bool {
        let (Some(layers), Some(alpha)) = (&self.layers, &self.alpha) else { return false };
        let mut made = vec![];
        for s in &self.screens {
            let at = self.surface();
            let layer = layers.create_layer_surface(&self.queue, at.wl.clone(), Layer::Overlay, Some("liquidnix-lock"), Some(&s.output));
            layer.set_anchor(Anchor::all());
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(keyboard);
            let alpha = alpha.get_surface(&at.wl, &self.queue, ());
            if self.phase == Phase::In {
                alpha.set_multiplier(0);
            } else if let Ok(none) = Region::new(&self.compositor) {
                at.wl.set_input_region(Some(none.wl_region())); // the desktop can be used already
            }
            layer.commit();
            made.push(Veil { layer, at, alpha });
        }
        self.screens.iter_mut().zip(made).for_each(|(s, v)| s.veil = Some(v));
        true
    }

    /// A frame of the fade, or its start or end.
    fn fade(&mut self) {
        if !matches!(self.phase, Phase::In | Phase::Out) || !self.screens.iter().all(|s| s.veil.as_ref().is_none_or(|v| v.at.configured)) {
            return;
        }
        if self.phase == Phase::Out && self.since.is_none() {
            // The picture is over the desktop now, so that the lock can go without anything to see.
            if let Some(lock) = self.lock.take() {
                lock.unlock();
            }
            self.screens.iter_mut().for_each(|s| s.lock = None);
        }
        let p = self.since.get_or_insert_with(Instant::now).elapsed().as_secs_f64() / FADE;
        if p >= 1. {
            return self.ask_or_end();
        }
        let part = if self.phase == Phase::In { p } else { 1. - p };
        for s in &self.screens {
            if let Some(v) = &s.veil {
                v.alpha.set_multiplier((part * u32::MAX as f64) as u32);
                v.at.wl.frame(&self.queue, v.at.wl.clone());
                v.at.wl.commit();
            }
        }
    }

    fn ask_or_end(&mut self) {
        match self.phase {
            Phase::In => {
                if let Err(e) = self.ask() {
                    eprintln!("liquidnix-lock: {e}");
                    self.end(false);
                }
            }
            Phase::Out => self.end(true),
            _ => {}
        }
    }

    /// `well`: only after the right password.
    fn end(&mut self, well: bool) {
        if well && let Some(lock) = self.lock.take() {
            lock.unlock();
        }
        self.ended = Some(well);
        self.stop.stop();
    }

    // ---- the lock ----

    fn ask(&mut self) -> Result<(), Box<dyn Error>> {
        self.phase = Phase::Asked;
        for s in &self.screens {
            if let Some(v) = &s.veil {
                v.alpha.set_multiplier(u32::MAX);
                v.at.wl.commit();
            }
        }
        self.lock = Some(self.locks.lock(&self.queue)?);
        self.cover();
        Ok(())
    }

    /// Every monitor needs its surface; one without shows nothing at all.
    fn cover(&mut self) {
        let Some(lock) = self.lock.clone() else { return };
        for i in 0..self.screens.len() {
            if self.screens[i].lock.is_none() {
                let at = self.surface();
                let surface = lock.create_lock_surface(at.wl.clone(), &self.screens[i].output, &self.queue);
                self.screens[i].lock = Some((surface, at));
            }
        }
    }

    fn unlock(&mut self) {
        self.phase = Phase::Out;
        self.since = None;
        self.stop_repeat();
        self.redraw();
        if !self.veils(KeyboardInteractivity::None) {
            return self.end(true);
        }
        // If the fade gets stuck, the lock still goes.
        let late = self.events.insert_source(Timer::from_duration(Duration::from_millis(800)), |_, _, state| {
            state.end(true);
            TimeoutAction::Drop
        });
        if late.is_err() {
            self.end(true);
        }
    }

    // ---- the password ----

    fn event(&mut self, event: Event) {
        match event {
            Event::Still(name, picture) => {
                if let Some(s) = self.screens.iter_mut().find(|s| s.name == name && (s.base.w, s.base.h) == (picture.w, picture.h)) {
                    s.base = picture;
                    self.whole(&name);
                    self.present(&name, None);
                }
            }
            Event::Answer(right, said) => {
                self.checking = None;
                if right {
                    return self.unlock();
                }
                self.hint = said;
                self.shaking = Some(Instant::now());
                self.redraw();
            }
        }
    }

    fn submit(&mut self) {
        if self.checking.is_some() || self.phase != Phase::Locked || self.secret.characters() == 0 {
            return;
        }
        let since = Instant::now();
        self.checking = Some((since, self.secret.characters()));
        self.hint.clear();
        self.redraw();
        let _ = self.events.insert_source(Timer::from_duration(scene::PATIENCE), move |_, _, state| {
            if state.checking.is_none_or(|c| c.0 != since) {
                return TimeoutAction::Drop;
            }
            state.redraw();
            TimeoutAction::ToDuration(crate::draw::SPIN)
        });
        let (door, sender, secret) = (self.door.clone(), self.sender.clone(), std::mem::replace(&mut self.secret, Secret::new()));
        std::thread::spawn(move || {
            let (right, said) = door.open(&secret);
            drop(secret);
            let _ = sender.send(Event::Answer(right, said));
        });
    }

    fn key(&mut self, code: u32, again: bool) {
        if self.checking.is_some() || self.phase == Phase::Out {
            return;
        }
        let Some(keys) = &mut self.keys else { return };
        match if again { keys.key(code) } else { keys.press(code) } {
            Key::Text(t) => self.secret.push(&t),
            Key::Backspace => self.secret.pop(),
            Key::Escape => self.secret.clear(),
            Key::Return if !again => return self.submit(),
            _ => return,
        }
        self.redraw();
    }

    fn stop_repeat(&mut self) {
        if let Some((_, t)) = self.repeat.take() {
            self.events.remove(t);
        }
    }
}

/// A switch of LiquidNix Settings, on unless it says otherwise. Nothing in that file can keep this program from locking.
fn setting(key: &str) -> serde_json::Value {
    let home = || PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config");
    let file = std::env::var("XDG_CONFIG_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(home, PathBuf::from);
    let text = ["liquidnix", "macosui"].iter().find_map(|f| std::fs::read_to_string(file.join(f).join("settings.json")).ok()); // the second is its first name
    let all: serde_json::Value = text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    all[key].clone()
}
fn on(key: &str) -> bool {
    setting(key).as_bool().unwrap_or(true)
}

fn picture(wall: &Picture, places: &scene::Places, scale: f64, words: &Words, user: &str, face: Option<&Path>, layout: Option<&str>) -> Picture {
    let (user, face) = if on("lock.user") { (user, face) } else { ("", None) };
    let mut p = wall.cut(Area { x: 0, y: 0, w: wall.w, h: wall.h });
    let side = (54. * scale).round() as usize;
    let face = face.and_then(|f| scene::load(f, side, side));
    scene::still(&mut p, places, scale, &scene::Still { date: &words.date, time: on("lock.clock").then_some(&*words.time), name: user, picture: face.as_ref(), layout, message: setting("lock.message").as_str().unwrap_or_default() });
    p
}

// ---- Wayland ----

impl SessionLockHandler for State {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.phase = Phase::Locked;
        self.since = None;
        self.screens.iter_mut().for_each(|s| s.veil = None);
    }
    /// Another program has locked the session, or the compositor ended the lock.
    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        eprintln!("liquidnix-lock: the compositor {}", if self.phase == Phase::Asked { "refused: is the session locked already?" } else { "ended the lock" });
        self.end(false);
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: SessionLockSurface, configure: SessionLockSurfaceConfigure, _: u32) {
        let Some(s) = self.screens.iter_mut().find(|s| s.lock.as_ref().is_some_and(|l| l.0.wl_surface() == surface.wl_surface())) else { return };
        s.lock.as_mut().unwrap().1.configured = true;
        let name = s.name.clone();
        if configure.new_size != s.size && configure.new_size.0 > 0 && configure.new_size.1 > 0 {
            s.size = configure.new_size;
            self.prepare(&name);
        }
        self.present(&name, None);
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.screens.iter_mut().filter(|s| s.veil.as_ref().is_some_and(|v| v.layer == *layer)).for_each(|s| s.veil = None);
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        let Some(s) = self.screens.iter_mut().find(|s| s.veil.as_ref().is_some_and(|v| v.layer == *layer)) else { return };
        let v = s.veil.as_mut().unwrap();
        let first = !v.at.configured;
        v.at.configured = true;
        let name = s.name.clone();
        self.present(&name, None);
        if first {
            self.fade();
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        let first = self.screens.iter().find_map(|s| s.veil.as_ref()).is_some_and(|v| v.at.wl == *surface);
        if first {
            self.fade();
        }
        if let Some(t) = self.shaking {
            if self.screens.iter().any(|s| s.name == self.main && s.lock.as_ref().is_some_and(|l| l.1.wl == *surface)) {
                if t.elapsed().as_secs_f64() >= 0.4 {
                    self.shaking = None;
                }
                self.redraw();
            }
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if self.phase == Phase::In && self.lock.is_none() && self.screens.is_empty() {
            return; // the first ones are added at the start
        }
        if self.screens.is_empty() {
            self.main = self.outputs.info(&output).and_then(|i| i.name).unwrap_or_default();
        }
        self.add(output);
        self.cover();
    }
    fn update_output(&mut self, connection: &Connection, queue: &QueueHandle<Self>, output: WlOutput) {
        // Without a name or a size at first; a new size comes with the surface's configure.
        if !self.screens.iter().any(|s| s.output == output) {
            self.new_output(connection, queue, output);
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        self.screens.retain(|s| s.output != output);
        if !self.screens.iter().any(|s| s.name == self.main) && let Some(s) = self.screens.first() {
            let name = s.name.clone();
            self.main = name.clone();
            self.prepare(&name);
            self.present(&name, None);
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
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(k) = &mut state.keys {
                    k.modifiers(mods_depressed, mods_latched, mods_locked, group);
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
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                if let Some(p) = &mut state.pointed {
                    p.1 = (surface_x, surface_y);
                }
            }
            wl_pointer::Event::Leave { .. } => state.pointed = None,
            wl_pointer::Event::Button { button: 0x110, state: WEnum::Value(wl_pointer::ButtonState::Released), .. } => {
                let Some((surface, (x, y))) = &state.pointed else { return };
                let Some(s) = state.screens.iter().find(|s| s.name == state.main && s.lock.as_ref().is_some_and(|l| l.1.wl == *surface)) else { return };
                let f = s.places().field;
                if (x - (f[0] + f[2] - 14.)).hypot(y - (f[1] + 14.)) <= 10. {
                    state.submit(); // the arrow
                }
            }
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
delegate_noop!(State: WpAlphaModifierV1);
delegate_noop!(State: WpAlphaModifierSurfaceV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_compositor!(State);
delegate_layer!(State);
delegate_output!(State);
delegate_registry!(State);
delegate_seat!(State);
delegate_session_lock!(State);
delegate_shm!(State);
