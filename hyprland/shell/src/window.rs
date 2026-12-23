//! One ordinary window with a picture of our own in it: what the programs beside the panels share. The program gives an `App`; this gives it a window,
//! the pointer, the keyboard with repeats, the clipboard, sharp pictures at every scale, and messages from its other threads.
use crate::{draw::Look, hypr, keys::{Key, Keys}, settings};
use calloop::{EventLoop, LoopHandle, RegistrationToken, channel, timer::{TimeoutAction, Timer}};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState, pointer::{PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager}},
    shell::{WaylandSurface, xdg::{XdgShell, XdgSurface, window::{Window, WindowConfigure, WindowDecorations, WindowHandler}}},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::{error::Error, fs::File, io::Write, os::unix::fs::FileExt, process::{Command, Stdio}, time::{Duration, Instant}};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_keyboard::{self, WlKeyboard}, wl_output::{self, WlOutput}, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm, wl_surface::WlSurface},
};
pub use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
use wayland_protocols_plasma::appmenu::client::{org_kde_kwin_appmenu::OrgKdeKwinAppmenu, org_kde_kwin_appmenu_manager::OrgKdeKwinAppmenuManager};
use wayland_protocols::wp::{
    keyboard_shortcuts_inhibit::zv1::client::{zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1, zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1},
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    fractional_scale::v1::client::{wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1::{self, WpFractionalScaleV1}},
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

pub enum Event<M> {
    Point((f64, f64)),
    Leave,
    /// Left button; how many clicks in a row.
    Press((f64, f64), u32),
    Release((f64, f64)),
    /// The right button.
    #[allow(dead_code)]
    Menu((f64, f64)),
    /// What of 1 Shift, 4 Control, 8 Alt and 64 Meta is down now.
    #[allow(dead_code)]
    Held(u32),
    #[allow(dead_code)] // for windows with lists
    Scroll((f64, f64), f64),
    #[allow(dead_code)]
    Sideways((f64, f64), f64),
    Key(Pressed),
    /// Any key going down or up, only while the program `records`: its number, its name in a shortcut, and what is down as in `Pressed`.
    #[allow(dead_code)]
    Raw(u32, bool, Option<String>, u32),
    /// The height that people gave it, for a window that can have one, and whether it is in front.
    #[allow(dead_code)]
    Shape(Option<f64>, bool),
    /// The same for a window with `sizes`.
    #[allow(dead_code)]
    Size(Option<(f64, f64)>, bool),
    Paste(String),
    /// Light or dark, the accent, or another setting.
    Look(Look),
    Close,
    Message(M),
}

pub struct Pressed {
    /// Empty (`Other`) for letters while Control, Alt or Meta is down.
    pub key: Key,
    /// The same without them.
    pub plain: Key,
    /// 1 Shift, 4 Control, 8 Alt, 64 Meta.
    pub down: u32,
}

/// What the program wants done after an event.
#[derive(Default)]
pub struct Wish {
    pub redraw: bool,
    pub close: bool,
    /// The pointer drags the window from now on.
    pub drag: bool,
    pub paste: bool,
    pub copy: Option<String>,
    pub cursor: Option<Shape>,
    pub minimize: bool,
    /// As large as the screen, or back.
    pub zoom: bool,
    /// The pointer pulls this edge from now on.
    pub resize: Option<ResizeEdge>,
    pub title: Option<String>,
}

pub trait App: 'static {
    type Message: Send + 'static;
    /// The size it wants. Asked again after each event.
    fn size(&self) -> (f64, f64);
    /// The smallest and largest height, if people can change it.
    fn heights(&self) -> Option<(f64, f64)> {
        None
    }
    /// The smallest size, if people can give it any above that. `size` has to follow `Event::Size` then.
    fn sizes(&self) -> Option<(f64, f64)> {
        None
    }
    /// Where its menus for the menu bar are: a name on the session bus, and a path there.
    fn menus(&self) -> Option<(String, String)> {
        None
    }
    /// It wants every key, also those of Hyprland's shortcuts.
    fn records(&self) -> bool {
        false
    }
    /// Draws everything; the time until it has to be drawn again without an event.
    fn paint(&mut self, c: &cairo::Context, active: bool) -> Option<Duration>;
    fn event(&mut self, event: Event<Self::Message>, wish: &mut Wish);
}

struct Host<A: App> {
    app: A,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    queue: QueueHandle<Host<A>>,
    events: LoopHandle<'static, Host<A>>,
    window: Window,
    viewport: Option<WpViewport>,
    scale: f64,
    size: (f64, f64),
    look: Look,
    active: bool,
    ready: bool,
    dirty: bool,
    waiting: bool,
    timer: Option<RegistrationToken>,
    seat: Option<WlSeat>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    shapes: Option<CursorShapeManager>,
    /// Serials: the pointer's way in, and its last press.
    entered: u32,
    pressed: u32,
    cursor: Shape,
    keys: Option<Keys>,
    repeat: Option<RegistrationToken>,
    repeat_rate: (u64, u64),
    clicked: Option<(Instant, (f64, f64), u32)>,
    pasted: channel::Sender<String>,
    exit: bool,
    high: bool,
    /// While it is there Hyprland leaves its shortcuts to us.
    inhibit: Option<(ZwpKeyboardShortcutsInhibitManagerV1, Option<ZwpKeyboardShortcutsInhibitorV1>)>,
}

/// Shows the window until it is closed. `start` gets the way to send messages from other threads.
pub fn run<A: App>(id: &str, title: &str, make: impl FnOnce(Look, channel::Sender<A::Message>) -> A) -> Result<(), Box<dyn Error>> {
    crate::draw::set_accent(&settings::text("look.accent"));
    let connection = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Host<A>>(&connection)?;
    let q = queue.handle();
    let mut event_loop: EventLoop<'static, Host<A>> = EventLoop::try_new()?;
    let compositor = CompositorState::bind(&globals, &q)?;
    let shell = XdgShell::bind(&globals, &q)?;
    let shm = Shm::bind(&globals, &q)?;
    let monitor = hypr::monitor(None);
    let (sender, receiver) = channel::channel();
    let app = make(monitor.look, sender);
    let size = app.size();
    let surface = compositor.create_surface(&q);
    let viewport = globals.bind::<WpViewporter, _, _>(&q, 1..=1, ()).ok().map(|v| v.get_viewport(&surface, &q, ()));
    if let Ok(m) = globals.bind::<WpFractionalScaleManagerV1, _, _>(&q, 1..=1, ()) {
        m.get_fractional_scale(&surface, &q, ());
    }
    let window = shell.create_window(surface, WindowDecorations::RequestClient, &q);
    window.set_app_id(id);
    window.set_title(title);
    limit(&window, &app, size);
    if let Some((name, path)) = app.menus() && let Ok(m) = globals.bind::<OrgKdeKwinAppmenuManager, _, _>(&q, 1..=1, ()) {
        m.create(window.wl_surface(), &q, ()).set_address(name, path);
    }
    window.commit();
    let (pasted, paste) = channel::channel();
    let mut host = Host {
        app,
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        pool: SlotPool::new((size.0 * size.1) as usize * 8, &shm)?,
        shm,
        queue: q.clone(),
        events: event_loop.handle(),
        window,
        viewport,
        scale: monitor.look.scale.max(1.),
        size,
        look: monitor.look,
        active: true,
        ready: false,
        dirty: true,
        waiting: false,
        timer: None,
        seat: None,
        keyboard: None,
        pointer: None,
        shapes: CursorShapeManager::bind(&globals, &q).ok(),
        entered: 0,
        pressed: 0,
        cursor: Shape::Default,
        keys: None,
        repeat: None,
        repeat_rate: (400, 33),
        clicked: None,
        pasted,
        exit: false,
        high: false,
        inhibit: globals.bind(&q, 1..=1, ()).ok().map(|m| (m, None)),
    };
    event_loop.handle().insert_source(receiver, |event, _, host: &mut Host<A>| {
        if let channel::Event::Msg(m) = event {
            host.tell(Event::Message(m));
        }
    })?;
    event_loop.handle().insert_source(paste, |event, _, host: &mut Host<A>| {
        if let channel::Event::Msg(m) = event {
            host.tell(Event::Paste(m));
        }
    })?;
    // Light or dark can be changed in Hyprland itself, the accent in Settings
    event_loop.handle().insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, host: &mut Host<A>| {
        crate::draw::set_accent(&settings::text("look.accent"));
        let look = hypr::monitor(None).look;
        if look.dark != host.look.dark {
            host.look = look;
            host.tell(Event::Look(look));
        }
        TimeoutAction::ToDuration(Duration::from_secs(1))
    })?;
    WaylandSource::new(connection, queue).insert(event_loop.handle())?;
    while !host.exit {
        event_loop.dispatch(None, &mut host)?;
        if host.ready && !host.waiting && host.dirty {
            host.paint()?;
        }
    }
    Ok(())
}

fn limit<A: App>(window: &Window, app: &A, size: (f64, f64)) {
    if let Some((w, h)) = app.sizes() {
        window.set_min_size(Some((w as u32, h as u32)));
        window.set_max_size(None);
        return;
    }
    let (low, high) = app.heights().unwrap_or((size.1, size.1));
    window.set_min_size(Some((size.0 as u32, low as u32)));
    window.set_max_size(Some((size.0 as u32, high as u32)));
}

impl<A: App> Host<A> {
    fn tell(&mut self, event: Event<A::Message>) {
        let mut wish = Wish::default();
        self.dirty |= matches!(event, Event::Look(_));
        self.app.event(event, &mut wish);
        self.exit |= wish.close;
        self.dirty |= wish.redraw;
        if wish.paste {
            let to = self.pasted.clone();
            std::thread::spawn(move || {
                let out = Command::new("wl-paste").args(["-n", "-t", "text"]).stderr(Stdio::null()).output();
                if let Some(text) = out.ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok()) {
                    let _ = to.send(text);
                }
            });
        }
        if let Some(text) = wish.copy {
            std::thread::spawn(move || {
                // Through its input: arguments can be read by every program
                let mut child = Command::new("wl-copy").stdin(Stdio::piped()).spawn().ok()?;
                child.stdin.take()?.write_all(text.as_bytes()).ok()?;
                child.wait().ok()
            });
        }
        if let Some(shape) = wish.cursor.filter(|s| *s != self.cursor) {
            self.cursor = shape;
            if let Some((_, Some(device))) = &self.pointer {
                device.set_shape(self.entered, shape);
            }
        }
        if wish.drag && let Some(seat) = &self.seat {
            self.window.move_(seat, self.pressed);
        }
        if let (Some(edge), Some(seat)) = (wish.resize, &self.seat) {
            self.window.resize(seat, self.pressed, edge);
        }
        if let Some(title) = wish.title {
            self.window.set_title(title);
        }
        let size = self.app.size();
        if size != self.size {
            self.size = size;
            self.dirty = true;
            limit(&self.window, &self.app, size);
        }
        if wish.minimize {
            self.window.set_minimized();
        }
        if wish.zoom {
            if self.high { self.window.unset_maximized() } else { self.window.set_maximized() }
        }
        if let (Some((manager, now)), Some(seat)) = (&mut self.inhibit, &self.seat) {
            match (self.app.records(), now.is_some()) {
                (true, false) => *now = Some(manager.inhibit_shortcuts(self.window.wl_surface(), seat, &self.queue, ())),
                (false, true) => now.take().into_iter().for_each(|i| i.destroy()),
                _ => {}
            }
        }
    }

    fn paint(&mut self) -> Result<(), Box<dyn Error>> {
        let scale = if self.viewport.is_some() { self.scale } else { self.scale.ceil() };
        let mut image = crate::draw::canvas(self.size.0, self.size.1, scale)?;
        let next = self.app.paint(&cairo::Context::new(&image)?, self.active);
        let (w, h) = (image.width(), image.height());
        let (buffer, canvas) = self.pool.create_buffer(w, h, image.stride(), wl_shm::Format::Argb8888)?;
        let pixels = image.data()?;
        canvas[..pixels.len()].copy_from_slice(&pixels); // the pool gives a little more
        let surface = self.window.wl_surface();
        match &self.viewport {
            Some(v) => v.set_destination(self.size.0 as i32, self.size.1 as i32),
            None => surface.set_buffer_scale(scale as i32),
        }
        self.window.set_window_geometry(0, 0, self.size.0 as u32, self.size.1 as u32);
        surface.damage_buffer(0, 0, w, h);
        surface.frame(&self.queue, surface.clone());
        buffer.attach_to(surface)?;
        surface.commit();
        (self.dirty, self.waiting) = (false, true);
        if let Some(t) = self.timer.take() {
            self.events.remove(t);
        }
        if let Some(wait) = next {
            self.timer = self.events.insert_source(Timer::from_duration(wait), |_, _, host: &mut Self| {
                (host.timer, host.dirty) = (None, true);
                TimeoutAction::Drop
            }).ok();
        }
        Ok(())
    }

    fn press(&mut self, code: u32) {
        let Some(k) = &mut self.keys else { return };
        let pressed = Pressed { plain: k.plain(code), down: k.down, key: k.press(code) };
        self.tell(Event::Key(pressed));
    }
    fn stop_repeat(&mut self) {
        if let Some(t) = self.repeat.take() {
            self.events.remove(t);
        }
    }
}

impl<A: App> PointerHandler for Host<A> {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        const LEFT: u32 = 0x110;
        const RIGHT: u32 = 0x111;
        for e in events {
            let at = e.position;
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    self.entered = serial;
                    if let Some((_, Some(device))) = &self.pointer {
                        device.set_shape(serial, self.cursor);
                    }
                    self.tell(Event::Point(at));
                }
                PointerEventKind::Motion { .. } => self.tell(Event::Point(at)),
                PointerEventKind::Leave { .. } => self.tell(Event::Leave),
                PointerEventKind::Press { button: LEFT, serial, .. } => {
                    let near = |p: (f64, f64)| (p.0 - at.0).abs() < 4. && (p.1 - at.1).abs() < 4.;
                    let count = self.clicked.filter(|c| c.0.elapsed() < Duration::from_millis(500) && near(c.1)).map_or(1, |c| c.2 + 1);
                    self.clicked = Some((Instant::now(), at, count));
                    self.pressed = serial;
                    self.tell(Event::Press(at, count));
                }
                PointerEventKind::Release { button: LEFT, .. } => self.tell(Event::Release(at)),
                PointerEventKind::Press { button: RIGHT, serial, .. } => {
                    self.pressed = serial;
                    self.tell(Event::Menu(at));
                }
                PointerEventKind::Axis { horizontal, vertical, .. } => {
                    if vertical.absolute != 0. || horizontal.absolute == 0. {
                        self.tell(Event::Scroll(at, vertical.absolute));
                    }
                    if horizontal.absolute != 0. {
                        self.tell(Event::Sideways(at, horizontal.absolute));
                    }
                }
                _ => {}
            }
        }
    }
}

impl<A: App> Dispatch<WlKeyboard, ()> for Host<A> {
    fn event(host: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } if size < 1 << 22 => {
                let mut text = vec![0; size as usize];
                if File::from(fd).read_exact_at(&mut text, 0).is_ok() {
                    host.keys = Keys::new(&String::from_utf8_lossy(&text));
                }
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                if let Some(k) = &mut host.keys {
                    k.modifiers(mods_depressed, mods_latched, mods_locked, group);
                    let down = k.down;
                    host.tell(Event::Held(down));
                }
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(state), .. } => {
                host.stop_repeat();
                if host.app.records() {
                    let (name, down) = host.keys.as_ref().map_or((None, 0), |k| (k.name(key), k.down));
                    return host.tell(Event::Raw(key, state == wl_keyboard::KeyState::Pressed, name, down));
                }
                if state == wl_keyboard::KeyState::Pressed {
                    host.press(key);
                    if host.repeat_rate.1 > 0 && host.keys.as_ref().is_some_and(|k| k.repeats(key)) {
                        host.repeat = host.events.insert_source(Timer::from_duration(Duration::from_millis(host.repeat_rate.0)), move |_, _, host: &mut Self| {
                            host.press(key);
                            TimeoutAction::ToDuration(Duration::from_millis(host.repeat_rate.1))
                        }).ok();
                    }
                }
            }
            wl_keyboard::Event::Leave { .. } => host.stop_repeat(),
            wl_keyboard::Event::RepeatInfo { rate, delay } => host.repeat_rate = (delay.max(1) as u64, if rate > 0 { 1000 / rate as u64 } else { 0 }),
            _ => {}
        }
    }
}

impl<A: App> Dispatch<WpFractionalScaleV1, ()> for Host<A> {
    fn event(host: &mut Self, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            (host.scale, host.dirty) = (scale as f64 / 120., true);
        }
    }
}

impl<A: App> WindowHandler for Host<A> {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.tell(Event::Close);
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, configure: WindowConfigure, _: u32) {
        self.active = configure.is_activated();
        self.high = configure.is_maximized() || configure.is_fullscreen();
        if self.app.sizes().is_some() {
            let size = configure.new_size.0.zip(configure.new_size.1).map(|(w, h)| (w.get() as f64, h.get() as f64));
            self.tell(Event::Size(size, self.active));
        } else if self.app.heights().is_some() {
            self.tell(Event::Shape(configure.new_size.1.map(|h| h.get() as f64), self.active));
        }
        (self.ready, self.dirty) = (true, true);
    }
}
impl<A: App> CompositorHandler for Host<A> {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, scale: i32) {
        if self.viewport.is_none() {
            (self.scale, self.dirty) = (scale.max(1) as f64, true);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.waiting = false;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &WlOutput) {}
}
impl<A: App> SeatHandler for Host<A> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, q: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(q, ()));
        } else if capability == Capability::Pointer && self.pointer.is_none() && let Ok(pointer) = self.seats.get_pointer(q, &seat) {
            let shape = self.shapes.as_ref().map(|s| s.get_shape_device(&pointer, q));
            self.pointer = Some((pointer, shape));
        }
        self.seat = Some(seat);
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && let Some(k) = self.keyboard.take() {
            self.stop_repeat();
            k.release();
        } else if capability == Capability::Pointer && let Some((p, shape)) = self.pointer.take() {
            shape.inspect(WpCursorShapeDeviceV1::destroy);
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}
impl<A: App> OutputHandler for Host<A> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}
impl<A: App> ShmHandler for Host<A> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl<A: App> ProvidesRegistryState for Host<A> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}
delegate_noop!(@<A: App> Host<A>: OrgKdeKwinAppmenuManager);
delegate_noop!(@<A: App> Host<A>: OrgKdeKwinAppmenu);
delegate_noop!(@<A: App> Host<A>: WpFractionalScaleManagerV1);
delegate_noop!(@<A: App> Host<A>: ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(@<A: App> Host<A>: ignore ZwpKeyboardShortcutsInhibitorV1);
delegate_noop!(@<A: App> Host<A>: WpViewporter);
delegate_noop!(@<A: App> Host<A>: WpViewport);
delegate_compositor!(@<A: App> Host<A>);
delegate_output!(@<A: App> Host<A>);
delegate_pointer!(@<A: App> Host<A>);
delegate_registry!(@<A: App> Host<A>);
delegate_seat!(@<A: App> Host<A>);
delegate_shm!(@<A: App> Host<A>);
delegate_xdg_shell!(@<A: App> Host<A>);
delegate_xdg_window!(@<A: App> Host<A>);
