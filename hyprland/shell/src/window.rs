//! One ordinary window with a picture of our own in it: what the programs beside the panels share. The program gives an `App`; this gives it a window,
//! the pointer, the keyboard with repeats, the clipboard, sharp pictures at every scale, and messages from its other threads.
use crate::{draw::{Look, Rect}, hypr, keys::{Key, Keys}, settings};
use calloop::{EventLoop, LoopHandle, RegistrationToken, channel, timer::{TimeoutAction, Timer}};
use calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    data_device_manager::{DataDeviceManagerState, WritePipe, data_device::{DataDevice, DataDeviceHandler}, data_offer::{DataOfferHandler, DragOffer}, data_source::{DataSourceHandler, DragSource}},
    delegate_compositor, delegate_data_device, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_subcompositor, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{Capability, SeatHandler, SeatState, pointer::{PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager}},
    shell::{WaylandSurface, xdg::{XdgShell, XdgSurface, window::{Window, WindowConfigure, WindowDecorations, WindowHandler}}},
    shm::{Shm, ShmHandler, slot::SlotPool},
    subcompositor::SubcompositorState,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{error::Error, fs::File, io::{Read, Write}, os::{fd::OwnedFd, unix::fs::FileExt}, process::{Command, Stdio}, time::{Duration, Instant}};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    globals::registry_queue_init,
    protocol::{wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_keyboard::{self, WlKeyboard}, wl_output::{self, WlOutput}, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm, wl_subsurface::WlSubsurface, wl_surface::WlSurface},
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
    /// Something is dragged over the window, in the form named, or no longer. The answer is `Wish::take`.
    #[allow(dead_code)] // for windows that `accept`
    Over(Option<((f64, f64), String)>),
    /// It was let go here: its form, what is in it, and whether it moves.
    #[allow(dead_code)]
    Dropped((f64, f64), String, Vec<u8>, bool),
    /// What we gave out with `Wish::carry` is no longer in the hand.
    #[allow(dead_code)]
    Carried,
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

/// Something to drag out of the window.
pub struct Carry {
    /// Each form and what it holds.
    pub forms: Vec<(String, Vec<u8>)>,
    /// The picture in the hand: its size, where the pointer is in it, and how it is drawn.
    #[allow(clippy::type_complexity)]
    pub picture: ((f64, f64), (f64, f64), Box<dyn FnMut(&cairo::Context)>),
}
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Take {
    Copy,
    Move,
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
    /// The pointer has this from now on. No `Release` follows.
    pub carry: Option<Carry>,
    /// The answer to `Over`: what happens if it is let go now.
    pub take: Option<Take>,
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
    /// Forms of things that can be dropped on it, the best one first.
    fn accepts(&self, offered: &[String]) -> Option<String> {
        let _ = offered;
        None
    }
    /// Draws everything; the time until it has to be drawn again without an event.
    fn paint(&mut self, c: &cairo::Context, active: bool) -> Option<Duration>;
    /// After `paint`: the knob that is held, in window coordinates, and how much of its glass there is. The plugin draws it.
    fn knob(&self) -> Option<(Rect, f64)> {
        None
    }
    fn event(&mut self, event: Event<Self::Message>, wish: &mut Wish);
}

struct Carried {
    source: DragSource,
    forms: Vec<(String, std::sync::Arc<Vec<u8>>)>,
    _picture: WlSurface,
}
struct Dropped {
    offer: DragOffer,
    at: (f64, f64),
    form: String,
    data: Option<Vec<u8>>,
    moves: bool,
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
    /// What markers of glass need, and the one for a held knob. See Marker in overlay.rs.
    parts: Option<(SubcompositorState, WpViewporter)>,
    knob: Option<(WlSubsurface, WlSurface, WpViewport)>,
    scale: f64,
    size: (f64, f64),
    look: Look,
    active: bool,
    ready: bool,
    dirty: bool,
    waiting: bool,
    timer: Option<RegistrationToken>,
    compositor: CompositorState,
    data: Option<(DataDeviceManagerState, Option<DataDevice>)>,
    carried: Option<Carried>,
    /// What is over the window: its form, and our last answer.
    over: Option<(String, Option<Take>)>,
    dropped: channel::Sender<Dropped>,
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
    let parts = SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &q).ok().zip(globals.bind::<WpViewporter, _, _>(&q, 1..=1, ()).ok());
    let window = shell.create_window(surface, WindowDecorations::RequestClient, &q);
    window.set_app_id(id);
    window.set_title(title);
    limit(&window, &app, size);
    if let Some((name, path)) = app.menus() && let Ok(m) = globals.bind::<OrgKdeKwinAppmenuManager, _, _>(&q, 1..=1, ()) {
        m.create(window.wl_surface(), &q, ()).set_address(name, path);
    }
    window.commit();
    let (pasted, paste) = channel::channel();
    let (dropped, drops) = channel::channel::<Dropped>();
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
        parts,
        knob: None,
        scale: monitor.look.scale.max(1.),
        size,
        look: monitor.look,
        active: true,
        ready: false,
        dirty: true,
        waiting: false,
        timer: None,
        compositor,
        data: DataDeviceManagerState::bind(&globals, &q).ok().map(|m| (m, None)),
        carried: None,
        over: None,
        dropped,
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
    event_loop.handle().insert_source(drops, |event, _, host: &mut Host<A>| {
        if let channel::Event::Msg(d) = event {
            if let Some(data) = d.data {
                d.offer.finish();
                host.tell(Event::Dropped(d.at, d.form, data, d.moves));
            }
            d.offer.destroy();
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
        if let Some(carry) = wish.carry {
            self.carry(carry);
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
            // Still until Control, Option and Meta are up: letting go of Meta alone would open the apps
            let down = now.is_some() && self.keys.as_ref().is_some_and(|k| k.down & 0x4c != 0);
            match (self.app.records() || down, now.is_some()) {
                (true, false) => *now = Some(manager.inhibit_shortcuts(self.window.wl_surface(), seat, &self.queue, ())),
                (false, true) => now.take().into_iter().for_each(|i| i.destroy()),
                _ => {}
            }
        }
    }

    fn carry(&mut self, carry: Carry) {
        let (Some((manager, Some(device))), Some(seat)) = (&self.data, &self.seat) else { return self.tell(Event::Carried) };
        let _ = seat;
        // The files are never ours to remove afterwards: whoever takes them as a move moves them
        let source = manager.create_drag_and_drop_source(&self.queue, carry.forms.iter().map(|f| f.0.clone()), DndAction::Copy | DndAction::Move);
        let surface = self.compositor.create_surface(&self.queue);
        source.start_drag(device, self.window.wl_surface(), Some(&surface), self.pressed);
        let ((w, h), (x, y), mut draw) = carry.picture;
        let scale = self.scale.ceil();
        let shown = (|| -> Result<(), Box<dyn Error>> {
            let mut image = crate::draw::canvas(w.ceil(), h.ceil(), scale)?;
            draw(&cairo::Context::new(&image)?);
            let (pw, ph) = (image.width(), image.height());
            let (buffer, canvas) = self.pool.create_buffer(pw, ph, image.stride(), wl_shm::Format::Argb8888)?;
            let pixels = image.data()?;
            canvas[..pixels.len()].copy_from_slice(&pixels);
            surface.set_buffer_scale(scale as i32);
            surface.damage_buffer(0, 0, pw, ph);
            buffer.attach_to(&surface)?;
            if surface.version() >= 5 {
                surface.offset(-x.round() as i32, -y.round() as i32); // after the buffer, whose place would undo it
            }
            surface.commit();
            Ok(())
        })();
        if let Err(e) = shown {
            eprintln!("the picture of what is dragged: {e}");
        }
        self.carried = Some(Carried { source, forms: carry.forms.into_iter().map(|(n, d)| (n, d.into())).collect(), _picture: surface });
    }
    /// Asks the program what it would do with what is over it, and tells the compositor.
    fn hover(&mut self, device: &WlDataDevice, at: (f64, f64), new: bool) {
        let Some((_, Some(d))) = &self.data else { return };
        let Some(offer) = d.data().drag_offer().filter(|_| d.inner() == device) else { return };
        if new {
            self.over = offer.with_mime_types(|kinds| self.app.accepts(kinds)).map(|k| (k, None));
        }
        let Some((kind, last)) = self.over.clone() else {
            return offer.accept_mime_type(offer.serial, None);
        };
        let mut wish = Wish::default();
        self.app.event(Event::Over(Some((at, kind.clone()))), &mut wish);
        self.dirty |= wish.redraw;
        if new || wish.take != last {
            offer.accept_mime_type(offer.serial, wish.take.map(|_| kind.clone()));
            let action = match wish.take {
                None => DndAction::empty(),
                Some(Take::Copy) => DndAction::Copy,
                Some(Take::Move) => DndAction::Move,
            };
            // What only gives copies is copied
            offer.set_actions(if wish.take.is_some() { action | DndAction::Copy } else { action }, action);
            self.over = Some((kind, wish.take));
        }
    }

    /// Tells the plugin where the held knob is, together with the window's next picture.
    fn mark(&mut self) -> Result<(), Box<dyn Error>> {
        let Some((r, alpha)) = self.app.knob().filter(|_| !self.look.plain) else {
            if let Some((_, surface, _)) = &self.knob {
                surface.attach(None, 0, 0);
                surface.commit();
            }
            return Ok(());
        };
        let Some((sub, viewporter)) = &self.parts else { return Ok(()) };
        if self.knob.is_none() {
            let (subsurface, surface) = sub.create_subsurface(self.window.wl_surface().clone(), &self.queue);
            subsurface.place_below(self.window.wl_surface());
            surface.set_input_region(Some(Region::new(&self.compositor)?.wl_region()));
            let view = viewporter.get_viewport(&surface, &self.queue, ());
            self.knob = Some((subsurface, surface, view));
        }
        let Some((subsurface, surface, view)) = &self.knob else { return Ok(()) };
        let (r, w) = crate::draw::on_pixels(r, self.scale);
        let h = 1 + crate::draw::KNOB;
        let (buffer, pixels) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
        pixels.fill(0);
        buffer.attach_to(surface)?;
        view.set_source(0., 0., alpha.clamp(1. / 256., 1.), 1.);
        view.set_destination(r.w.floor().max(1.) as i32, r.h.floor().max(1.) as i32);
        subsurface.set_position(r.x.floor() as i32, r.y.floor() as i32);
        surface.damage_buffer(0, 0, w, h);
        surface.commit();
        Ok(())
    }

    fn paint(&mut self) -> Result<(), Box<dyn Error>> {
        let scale = if self.viewport.is_some() { self.scale } else { self.scale.ceil() };
        // It can also change by itself, while something opens
        let size = self.app.size();
        if size != self.size {
            self.size = size;
            limit(&self.window, &self.app, size);
        }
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
        self.mark()?;
        let surface = self.window.wl_surface();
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
        if let Some((manager, device @ None)) = &mut self.data {
            *device = Some(manager.get_data_device(q, &seat));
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
/// Someone who doesn't read must not stop the others, nor keep a thread for ever.
pub fn give(to: OwnedFd, data: std::sync::Arc<Vec<u8>>) {
    std::thread::spawn(move || {
        let mut to = File::from(to);
        for part in data.chunks(4096) {
            let wait = Timespec { tv_sec: 10, tv_nsec: 0 };
            if poll(&mut [PollFd::new(&to, PollFlags::OUT)], Some(&wait)).unwrap_or(0) == 0 || to.write_all(part).is_err() {
                return;
            }
        }
    });
}
/// Everything another program writes, if it does so within ten seconds each time and it isn't more than a list of files can be.
fn taken(mut from: File) -> Option<Vec<u8>> {
    let (mut all, mut part) = (vec![], [0; 4096]);
    loop {
        let wait = Timespec { tv_sec: 10, tv_nsec: 0 };
        if poll(&mut [PollFd::new(&from, PollFlags::IN)], Some(&wait)).unwrap_or(0) == 0 || all.len() > 64 << 20 {
            return None;
        }
        match from.read(&mut part).ok()? {
            0 => return Some(all),
            n => all.extend_from_slice(&part[..n]),
        }
    }
}

impl<A: App> DataDeviceHandler for Host<A> {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice, x: f64, y: f64, _: &WlSurface) {
        self.hover(device, (x, y), true);
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice, x: f64, y: f64) {
        self.hover(device, (x, y), false);
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if self.over.take().is_some() {
            self.tell(Event::Over(None));
        }
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, connection: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let offer = self.data.as_ref().and_then(|d| d.1.as_ref()).filter(|d| d.inner() == device).and_then(|d| d.data().drag_offer());
        let (Some(offer), Some((form, take))) = (offer, self.over.take()) else { return };
        self.tell(Event::Over(None));
        // The library loses a choice that comes before the way in, as Hyprland's does. Then it is the one we asked for
        let moves = if offer.selected_action.is_empty() { take == Some(Take::Move) } else { offer.selected_action == DndAction::Move };
        if take.is_none() {
            return offer.destroy();
        }
        let Ok(pipe) = offer.receive(form.clone()) else { return offer.destroy() };
        let _ = connection.flush(); // the other program gets its end only now
        let (to, at) = (self.dropped.clone(), (offer.x, offer.y));
        std::thread::spawn(move || {
            let data = taken(File::from(OwnedFd::from(pipe)));
            let _ = to.send(Dropped { offer, at, form, data, moves });
        });
    }
}
impl<A: App> DataOfferHandler for Host<A> {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}
impl<A: App> Host<A> {
    fn let_go(&mut self, source: &WlDataSource) {
        if self.carried.as_ref().is_some_and(|c| c.source.inner() == source) {
            self.carried = None;
            self.tell(Event::Carried);
        }
    }
}
impl<A: App> DataSourceHandler for Host<A> {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, form: String, to: WritePipe) {
        let data = self.carried.as_ref().filter(|c| c.source.inner() == source).and_then(|c| c.forms.iter().find(|f| f.0 == form));
        if let Some((_, data)) = data {
            give(to.into(), data.clone());
        }
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.let_go(source);
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.let_go(source);
    }
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_noop!(@<A: App> Host<A>: OrgKdeKwinAppmenuManager);
delegate_noop!(@<A: App> Host<A>: OrgKdeKwinAppmenu);
delegate_noop!(@<A: App> Host<A>: WpFractionalScaleManagerV1);
delegate_noop!(@<A: App> Host<A>: ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(@<A: App> Host<A>: ignore ZwpKeyboardShortcutsInhibitorV1);
delegate_noop!(@<A: App> Host<A>: WpViewporter);
delegate_noop!(@<A: App> Host<A>: WpViewport);
delegate_compositor!(@<A: App> Host<A>);
delegate_data_device!(@<A: App> Host<A>);
delegate_output!(@<A: App> Host<A>);
delegate_pointer!(@<A: App> Host<A>);
delegate_registry!(@<A: App> Host<A>);
delegate_seat!(@<A: App> Host<A>);
delegate_shm!(@<A: App> Host<A>);
delegate_subcompositor!(@<A: App> Host<A>);
delegate_xdg_shell!(@<A: App> Host<A>);
delegate_xdg_window!(@<A: App> Host<A>);
