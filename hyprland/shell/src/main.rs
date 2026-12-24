//! macOS' Dock, menus, Control Center, notifications and Spotlight for Hyprland. The glass is drawn by ../plugin. See ../README.md.
mod alert;
mod app_menus;
mod apps;
mod assets;
mod badges;
mod bar;
mod capture;
mod change;
#[allow(dead_code)]
mod controls;
mod control;
mod dock;
mod disks;
mod draw;
mod drops;
#[allow(dead_code)] // the clock is liquidnix-lock's
mod font;
mod games;
#[allow(dead_code)]
mod glass_icon;
mod hypr;
mod idle;
mod keys;
mod live;
mod layout;
mod leave;
mod menu;
mod menubar;
mod motion;
mod night;
mod notify;
mod options;
mod wallpaper;
mod overlay;
mod look;
mod publish;
#[path = "lock/scene.rs"]
#[allow(dead_code)]
mod scene;
mod settings;
#[allow(dead_code)] // the Settings app uses the other half
mod shortcuts;
mod spotlight;
mod symbols;
mod tiles;
mod system;
mod trash;
mod tray;
mod tray_host;

use apps::{App, Icons};
use calloop::{EventLoop, LoopHandle, RegistrationToken, channel, timer::{TimeoutAction, Timer}};
use calloop_wayland_source::WaylandSource;
use control::Part;
use keys::{Key, Keys};
use menu::{Anchor, Item, Menu, Outcome};
use notify::{Click, Notes};
use overlay::{Gfx, Overlay};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{DataDeviceManagerState, data_device::DataDevice},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_subcompositor,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager},
    },
    shell::{WaylandSurface, wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}},
    shm::{Shm, ShmHandler, slot::SlotPool},
    subcompositor::SubcompositorState,
};
use spotlight::{Spotlight, Switcher};
use std::{
    error::Error,
    fs::File,
    io::{Read, Write},
    os::unix::{fs::FileExt, net::{UnixListener, UnixStream}},
    sync::mpsc,
    time::{Duration, Instant},
};
use system::{Job, Status};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::registry_queue_init,
    protocol::{wl_keyboard::{self, WlKeyboard}, wl_output::{self, WlOutput}, wl_pointer, wl_seat, wl_surface},
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    idle_inhibit::zv1::client::{zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1},
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle},
    zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager},
};

const USAGE: &str = "liquidnix-shell dock [OPTIONS] [APP ...]
  The Dock. APP is the name of a desktop file, for example firefox. They are only the first choice: Options, Keep in Dock in an
  icon's menu changes them, and ~/.config/liquidnix/dock remembers that. Other running apps appear after the divider.
  Size, magnification, side and monitors are settings (liquidnix-shell set); these go before them:
  --size N        icon tile size, 16 to 128
  --magnified N   size of the icon under the mouse, 0 for no magnification
  --side NAME     bottom, left or right
  --output NAMES  monitors, for example DP-1, or all
  --bar           draw a plain bar, for use without the glass plugin
  --installed     leave out those of the named apps that are not installed
  --theme NAME    icon theme
liquidnix-shell panels [--theme NAME] [--no-notifications] [--apps-key KEY]
  Menus, Control Center, notifications, Spotlight, the app switcher and the volume display. Waits for messages.
liquidnix-shell msg MESSAGE
  control-center | notifications | spotlight | apps | switcher | switcher-back | do-not-disturb | dark
  item NAME                                 the menu of an item of the bar, below the mouse
  menu logo|app|file|edit|view|window       for the menu bar
  volume up|down|mute, brightness up|down   changes it and shows it
liquidnix-shell set [KEY VALUE]
  Changes a setting, or lists all of them. They are in ~/.config/liquidnix/settings.json, and what runs follows at once.
liquidnix-shell windows
  Which app, name and icon each open window has in the Dock.
liquidnix-shell bar-themes
  Writes the Waybar themes in the size and with the items that are set (../waybar/install.sh).
liquidnix-shell app-names
  Prints the name of the focused app whenever it changes, for Waybar.
liquidnix-shell capture screen|part [copy]
  Pictures of every screen, or of an area that is drawn with the mouse, on the desktop or in the clipboard.
liquidnix-shell empty-trash
  Deletes what is in the Trash, without asking.
liquidnix-shell show-all
  Brings every hidden or minimised window back.";

#[derive(Clone, Debug)]
pub enum Action {
    Window(Handle),
    Open(String),
    Shell(String),
    Dispatch(String),
    Keep(String),
    AtLogin(String),
    Reveal(String),
    ShowAll(String),
    Hide(String),
    HideOthers(String),
    Unhide,
    /// Hyprland addresses of windows in the Dock.
    Restore(String),
    CloseWindow(String),
    Quit(String),
    ForceQuit,
    /// The last answer has been given: apps are closed now. With whether they are opened again.
    Leave(leave::How, Option<bool>),
    /// As if it had come through the socket.
    Message(String),
    Ask(Box<alert::Question>),
    EmptyTrash,
    /// A disk, and whether nobody is asked.
    Eject(crate::disks::Disk, bool),
    Spotlight,
    Close,
    Note(u32, String),
    /// Which choice of a pop-up button in LiquidNix Settings, and where that listens.
    Chosen(std::path::PathBuf, usize),
    /// A choice in the menu of an app in the tray.
    Tray(tray::Menu, i32),
    /// The same in the menu of a GTK app.
    App(app_menus::Choice),
    DropNote(u32),
}

pub enum Event {
    Status(Box<Status>),
    Notify(Box<notify::Note>),
    CloseNote(u32),
    Message(String),
    /// Windows went into the Dock or came out of it.
    Minimized,
    Settings,
    /// Light or dark, or the plugin came.
    Look,
    Icon(crate::apps::Warm),
    /// Who has an icon in the bar's tray.
    Trays(Vec<tray::Owner>),
    /// Something was installed or removed: all apps, and where the icons are.
    Apps(Vec<App>, apps::Themes),
    /// Flat icons were put on their tiles.
    Converted,
    /// A right click on an icon in the tray, and then its menu.
    TrayClick(String),
    TrayMenu(String, draw::Rect, Vec<Item>),
    /// The icons in the tray of our own bar.
    Tray(tray_host::Change),
    /// The plugin's list of the bar's text colour on each display.
    Ink(String),
    /// Something that the menu bar shows.
    Live(live::Change),
    /// Another window has the focus: its class.
    Front(app_menus::Front),
    /// The count that an app wants on its icon, and whether it just asked for attention.
    Badge(String, Option<String>, bool),
    /// The address of a window that asks for attention.
    Urgent(String),
    /// Something went wrong that has a question.
    Ask(Box<alert::Question>),
    /// The rows of a menu that watches something.
    Watched(menu::Watch, Vec<Item>),
    /// The Trash was emptied, with what could not be deleted.
    Emptied(Vec<String>),
}

pub enum Popup {
    Menu(Menu),
    /// A menu of the menu bar, with the number of its title.
    Bar(Menu, usize, bar::Titles),
    Control(control::Panel),
    Center,
    Spotlight(Spotlight),
    Switcher(Switcher),
    Alert(alert::Alert),
}

struct Modal {
    overlay: Overlay,
    /// The same on the other monitors, to notice clicks there.
    others: Vec<Overlay>,
    popup: Popup,
    top: f64,
    /// A slider that is being dragged.
    drag: Option<(Part, draw::Rect)>,
    /// What is looked for while it is open stops with it.
    _open: Option<std::sync::Arc<()>>,
}

impl Modal {
    fn take_keys(&self) {
        std::iter::once(&self.overlay).chain(&self.others).for_each(Overlay::take_keys);
    }
}

struct Window {
    handle: Handle,
    /// Name of the desktop file, or the window's own id without one.
    app: String,
    /// Its own id, as it was given.
    class: String,
    title: String,
    active: bool,
    last_active: u64,
}

struct Hud {
    overlay: Overlay,
    brightness: bool,
    until: Instant,
    top: f64,
    shown: motion::Spring,
    /// Where its slider is. It is there at once when the banner appears, and moves with each press after that.
    value: motion::Spring,
    fresh: bool,
    /// When it was drawn last, while it moves.
    drawn: Option<Instant>,
}

impl Hud {
    /// From SystemBannerContentView (0x100373e97, 0x1004ff4f3).
    fn appear(&mut self) {
        self.shown.physical(1., 2., 300., 50.);
        self.overlay.dirty = true;
    }
    fn vanish(&mut self) {
        self.shown.response(0., 0.48669, 1.);
        self.overlay.dirty = true;
    }
}

pub struct State {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    gfx: Gfx,
    seat: Option<wl_seat::WlSeat>,
    /// For files that are dragged onto the Dock.
    data: Option<(DataDeviceManagerState, Option<DataDevice>)>,
    pointer: Option<wl_pointer::WlPointer>,
    cursor: Option<(CursorShapeManager, Option<WpCursorShapeDeviceV1>)>,
    keyboard: Option<WlKeyboard>,
    keys: Option<Keys>,
    repeat: Option<(u32, RegistrationToken)>,
    repeat_rate: (u64, u64),
    apps: Vec<App>,
    icons: Icons,
    file_manager: String,
    /// Its desktop file.
    folders: String,
    trays: Vec<tray::Owner>,
    /// The counts on the icons, by app.
    badges: std::collections::HashMap<String, String>,
    /// The icon theme that was asked for.
    theme: Option<String>,
    /// Which state of the installed apps `apps` is.
    stamp: Vec<Option<std::time::SystemTime>>,
    /// The settings for flat icons, as they are shown.
    glass: (bool, String),
    windows: Vec<Window>,
    counter: u64,
    docks: dock::Docks,
    bars: menubar::Bars,
    modal: Option<Modal>,
    /// A menu, the app switcher or Control Center while it fades out, and since when.
    leaving: Option<(Modal, Instant)>,
    notes: Notes,
    banners: Option<(Overlay, f64)>,
    banner_timer: Option<RegistrationToken>,
    hold_timer: Option<RegistrationToken>,
    hud: Option<Hud>,
    dim: Option<idle::Dim>,
    bus: Option<zbus::blocking::Connection>,
    status: Status,
    jobs: mpsc::Sender<Job>,
    events: LoopHandle<'static, State>,
    sender: channel::Sender<Event>,
    /// The icons of all apps are here or on their way.
    warm: bool,
    trays_known: bool,
    exit: bool,
}

fn main() {
    apps::take_over();
    if let Err(e) = run() {
        eprintln!("liquidnix-shell: {e}");
        std::process::exit(1);
    }
}

fn socket_path() -> Result<String, Box<dyn Error>> {
    let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or("none".into());
    Ok(format!("{}/liquidnix-{}.sock", std::env::var("XDG_RUNTIME_DIR")?, &instance[..instance.len().min(24)]))
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    draw::set_accent(&settings::text("look.accent"));
    let role = args.next().unwrap_or_default();
    match role.as_str() {
        "dock" | "panels" => {}
        "msg" => {
            let message = args.collect::<Vec<_>>().join(" ");
            let mut socket = UnixStream::connect(socket_path()?).map_err(|_| "`liquidnix-shell panels` is not running")?;
            socket.write_all(message.as_bytes())?;
            socket.shutdown(std::net::Shutdown::Write)?;
            let mut answer = String::new();
            socket.read_to_string(&mut answer)?;
            return if answer == "ok" { Ok(()) } else { Err(answer.into()) };
        }
        "set" => {
            let (Some(key), value) = (args.next(), args.collect::<Vec<_>>().join(" ")) else {
                for (key, _) in settings::ALL {
                    println!("{key} = {}", settings::get(key));
                }
                return Ok(());
            };
            return Ok(settings::set(&key, settings::parse(&key, &value))?);
        }
        "app-names" => return app_names(),
        "windows" => return windows(),
        "empty-trash" => {
            let failed = trash::empty();
            return if failed.is_empty() { Ok(()) } else { Err(failed.join("\n").into()) };
        }
        "show-all" => return Ok(hypr::show_all()),
        "idle" => return idle::run(),
        "capture" => return capture::run(&args.collect::<Vec<_>>()),
        "wallpaper" => return Ok(wallpaper::apply(true)),
        "look" => return Ok(look::apply()),
        "reopen" => return Ok(leave::reopen()),
        "bar-themes" => return bar::write_themes(),
        "--help" | "-h" => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    }
    let mut apps_key: Option<String> = None;
    let (mut theme, mut plain, mut serve, mut there, mut names) = (None, false, true, false, vec![]);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        let number = |v: String| v.parse::<f64>().ok().filter(|v| (0. ..=128.).contains(v)).ok_or(format!("{v} is not a number from 0 to 128"));
        match a.as_str() {
            "--size" => settings::force("dock.size", number(value()?)?.max(16.).into()),
            "--magnified" => {
                let large = number(value()?)?;
                settings::force("dock.magnification", (large > 0.).into());
                settings::force("dock.magnified", large.into());
            }
            "--side" => settings::force("dock.position", value()?.into()),
            "--output" => settings::force("dock.monitors", value()?.into()),
            "--theme" => theme = Some(value()?),
            "--bar" => plain = true,
            // The apps named here are only a suggestion: those that this computer doesn't have are left out
            "--installed" => there = true,
            "--no-notifications" => serve = false,
            "--apps-key" => apps_key = Some(value()?),
            _ if a.starts_with('-') => return Err(format!("unknown option {a}\n{USAGE}").into()),
            _ => names.push(a),
        }
    }

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    let (sender, receiver) = channel::channel();
    let mut apps = apps::load_apps();
    games::begin(&mut apps);
    let folders = if role == "dock" { apps::file_manager() } else { String::new() };
    let mut state = State {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        gfx: Gfx {
            subcompositor: SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh)?,
            viewporter: globals.bind(&qh, 1..=1, ())?,
            idle: globals.bind(&qh, 1..=1, ()).ok(),
            shell: LayerShell::bind(&globals, &qh)?,
            pool: SlotPool::new(1920 * 200 * 4, &shm)?,
            qh: qh.clone(),
            compositor,
            shm,
        },
        seat: None,
        data: DataDeviceManagerState::bind(&globals, &qh).ok().filter(|_| role == "dock").map(|m| (m, None)),
        pointer: None,
        cursor: CursorShapeManager::bind(&globals, &qh).ok().map(|m| (m, None)),
        keyboard: None,
        keys: None,
        repeat: None,
        repeat_rate: (400, 33),
        file_manager: apps::find(&apps, &folders).name,
        folders,
        trays: vec![],
        badges: Default::default(),
        apps,
        icons: Icons::new(theme.as_deref()),
        theme,
        stamp: apps::stamp(),
        glass: glass_settings(),
        windows: vec![],
        counter: 0,
        docks: dock::Docks::default(),
        bars: menubar::Bars::default(),
        modal: None,
        leaving: None,
        notes: Notes::default(),
        banners: None,
        banner_timer: None,
        hold_timer: None,
        hud: None,
        dim: None,
        bus: None,
        status: Status::default(),
        jobs: system::worker(sender.clone()),
        events: event_loop.handle(),
        sender: sender.clone(),
        warm: false,
        trays_known: false,
        exit: false,
    };
    queue.roundtrip(&mut state)?; // for the monitors' names
    queue.roundtrip(&mut state)?;
    let _manager: Manager = globals.bind(&qh, 1..=3, ())?;
    if role == "dock" {
        (state.docks.on, state.docks.plain, state.docks.pins) = (true, plain, apps::pins().unwrap_or(names));
        if there && apps::pins().is_none() {
            let apps = &state.apps;
            state.docks.pins.retain(|n| apps::find(apps, n).exec.is_some());
        }
        state.watch_trash();
        state.place_docks();
        state.minimized();
        let changes = sender.clone();
        std::thread::spawn(move || {
            for line in hypr::events().into_iter().flatten() {
                let _ = match line.as_str() {
                    "liquidnix>>minimized" => changes.send(Event::Minimized),
                    "liquidnix>>look" => changes.send(Event::Look),
                    l if l.starts_with("urgent>>") => changes.send(Event::Urgent(format!("0x{}", &l[8..]))),
                    _ => continue,
                };
            }
        });
        state.events.insert_source(Timer::from_duration(Duration::from_secs(3)), |_, _, state| {
            state.watch_trash();
            state.watch_look();
            TimeoutAction::ToDuration(Duration::from_secs(3))
        })?;
    } else {
        listen(sender.clone())?;
        state.start_bars(&event_loop)?;
        let changes = sender.clone();
        std::thread::spawn(move || {
            let _ = changes.send(Event::Ink(bar::ink()));
            let mut class = String::new();
            for l in hypr::events().into_iter().flatten() {
                if l == "liquidnix>>ink" {
                    let _ = changes.send(Event::Ink(bar::ink()));
                } else if let Some(front) = l.strip_prefix("activewindow>>") {
                    class = front.split(',').next().unwrap_or_default().into();
                } else if let Some(window) = l.strip_prefix("activewindowv2>>") {
                    app_menus::front(&changes, &class, window);
                } else if l == "liquidnix>>menus" {
                    app_menus::again();
                }
            }
        });
        let clicks = sender.clone();
        std::thread::spawn(move || {
            let mine = || hypr::request(&format!("liquidnix tray {}", std::process::id()));
            mine();
            options::apply(false);
            take_keys(false);
            std::thread::spawn(night::watch);
            std::thread::spawn(night::apply); // it may wait for hyprsunset
            for l in hypr::events().into_iter().flatten() {
                if let Some(at) = l.strip_prefix("liquidnix>>tray ") {
                    let _ = clicks.send(Event::TrayClick(at.into()));
                } else if l.starts_with("monitoraddedv2>>") {
                    if settings::session() {
                        std::thread::spawn(|| {
                            std::thread::sleep(Duration::from_millis(300)); // awww has to see it first
                            wallpaper::apply(true);
                        });
                    }
                } else if l == "liquidnix>>look" || l == "liquidnix>>ink" {
                    if settings::session() && l == "liquidnix>>look" {
                        std::thread::spawn(|| wallpaper::apply(false));
                        std::thread::spawn(look::apply);
                    }
                    mine(); // the plugin came later
                    app_menus::offer();
                    options::apply(false);
                    take_keys(false);
                } else if l.starts_with("configreloaded>>") {
                    options::apply(true);
                    take_keys(true);
                } else if l.starts_with("activelayout>>") {
                    shortcuts::again(); // another keyboard or layout: other keys may be the same now
                }
            }
        });
        if let Some(key) = apps_key {
            let command = format!("{} msg apps", apps::own_program());
            std::thread::spawn(move || {
                let hold = || {
                    hypr::hold_key(&key, &command);
                    if settings::on("keys.on") || settings::on("keys.apps") {
                        take_keys(true); // which pauses that one, too
                    }
                };
                hold();
                // Others set the key again after a reload or a submap: a moment later it is ours again
                for _ in hypr::events().into_iter().flatten().filter(|l| l.starts_with("configreloaded>>") || l.starts_with("submap>>")) {
                    std::thread::sleep(Duration::from_secs(1));
                    hold();
                }
            });
        }
        if serve {
            match notify::serve(sender.clone()) {
                Ok(b) => state.bus = Some(b),
                Err(e) => eprintln!("liquidnix-shell: no notifications, because another program shows them: {e}"),
            }
        }
        disks::watch(sender.clone());
        if settings::session() {
            leave::hold_power_key();
            idle::watch_battery(sender.clone());
            idle::settings_changed();
        }
        state.jobs.send(Job::Poll)?;
        // The first rows of all apps, so that they are there when the view opens.
        state.icons.fit(hypr::scale());
        state.icons.warm(Spotlight::apps(&state.apps).icons(), send_icons(&state.sender));
    }
    queue.roundtrip(&mut state)?; // all windows there are come before the answer to this
    state.docks.settled = true;
    let changes = sender.clone();
    tray::watch(state.apps.clone(), role != "dock", move |all| changes.send(Event::Trays(all)).is_ok());
    WaylandSource::new(connection, queue).insert(event_loop.handle())?;
    event_loop.handle().insert_source(receiver, |event, _, state| {
        if let channel::Event::Msg(e) = event {
            state.event(e);
        }
    })?;
    badges::listen(sender.clone());
    let changed = sender.clone();
    settings::watch(move || drop(changed.send(Event::Settings)));
    let signal = event_loop.get_signal();
    state.redraw();
    event_loop.run(None, &mut state, |state| {
        state.redraw();
        if state.exit {
            signal.stop();
        }
    })?;
    Ok(())
}

/// Messages from `liquidnix-shell msg`, one per connection.
fn listen(events: channel::Sender<Event>) -> Result<(), Box<dyn Error>> {
    let path = socket_path()?;
    if UnixStream::connect(&path).is_ok() {
        return Err("`liquidnix-shell panels` is already running".into());
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
            let mut text = String::new();
            let _ = (&mut socket).take(1 << 14).read_to_string(&mut text);
            let known = known(&text);
            let _ = socket.write_all(if known { b"ok" } else { b"unknown message, see liquidnix-shell --help" });
            if known {
                let _ = events.send(Event::Message(text));
            }
        }
    });
    Ok(())
}

fn send_icons(sender: &channel::Sender<Event>) -> impl Fn(apps::Warm) -> bool + Send + 'static {
    let sender = sender.clone();
    move |i| sender.send(Event::Icon(i)).is_ok()
}

/// The rows of a menu that another program wants: `label`, `key`, `on`, `sub`, and the `id` of those that can be chosen. Null is a line.
fn rows(all: &serde_json::Value, to: &str) -> Vec<Item> {
    all.as_array().into_iter().flatten().map(|r| {
        if r.is_null() {
            return Item::line();
        }
        let mut item = Item::off(r["label"].as_str().unwrap_or_default());
        (item.shortcut, item.checked, item.sub) = (r["key"].as_str().unwrap_or_default().into(), r["on"] == true, rows(&r["sub"], to));
        item.note = r["note"].as_str().unwrap_or_default().into();
        item.icon = r["icon"].as_str().filter(|i| !i.is_empty()).map(String::from);
        item.action = r["id"].as_u64().map(|i| Action::Chosen(to.into(), i as usize));
        item
    }).collect()
}

fn known(message: &str) -> bool {
    if let Some(menu) = message.strip_prefix("popup ") {
        return serde_json::from_str::<serde_json::Value>(menu).is_ok();
    }
    match message.split_once(' ') {
        None => ["control-center", "notifications", "spotlight", "apps", "switcher", "switcher-back", "do-not-disturb", "dark"].contains(&message),
        Some(("menu", t)) => bar::TITLES.contains(&t),
        Some(("item", t)) => bar::MENUS.contains(&t),
        Some(("volume", t)) => ["up", "down", "mute"].contains(&t),
        Some(("brightness", t)) => ["up", "down"].contains(&t),
        Some(("dim", t)) => ["on", "off"].contains(&t),
        Some(("do", what)) => what == "power" || shortcuts::messages().any(|m| m == message),
        _ => false,
    }
}

/// Do Not Disturb, or its opposite.
fn quiet(on: Option<bool>) {
    let on = on.unwrap_or(!settings::on("focus.on"));
    if let Err(e) = settings::set("focus.on", on.into()) {
        eprintln!("liquidnix-shell: {e}");
    }
}

/// What the Dock makes of every window, to find out why one has a wrong name or icon.
fn windows() -> Result<(), Box<dyn Error>> {
    let mut apps = apps::load_apps();
    games::begin(&mut apps);
    let icons = Icons::new(None);
    for c in hypr::clients() {
        let a = apps::find(&apps, &c.class);
        println!("{}\n  name  {}\n  app   {}\n  icon  {}", c.class, a.name, if a.file.is_file() { a.file.display().to_string() } else { a.id.clone() }, icons.file(&a.icon).map_or("none".into(), |p| p.display().to_string()));
    }
    Ok(())
}

/// For Waybar's custom module: one line per change.
fn app_names() -> Result<(), Box<dyn Error>> {
    let mut apps = apps::load_apps();
    games::begin(&mut apps);
    let events = hypr::events().ok_or("Hyprland is not running")?;
    let mut last = None;
    let mut show = |class: &str| {
        let name = bar::app_name(&apps, class);
        if last.as_ref() != Some(&name) {
            println!("{}", serde_json::json!({ "text": name.replace('&', "&amp;").replace('<', "&lt;") }));
            last = Some(name);
        }
        std::io::stdout().flush()
    };
    show(hypr::json("activewindow")["class"].as_str().unwrap_or_default())?;
    for line in events {
        if let Some(rest) = line.strip_prefix("activewindow>>") {
            show(rest.split(',').next().unwrap_or_default())?;
        }
    }
    Ok(())
}

/// The shortcuts of LiquidNix Settings, in this Hyprland.
fn take_keys(fresh: bool) {
    let shell = apps::own_program();
    shortcuts::apply(fresh, &shell, &bar::lock_command(), bar::settings_command);
}

fn glass_settings() -> (bool, String) {
    (settings::on("icons.glass"), settings::text("icons.original"))
}

impl State {
    fn output(&self, name: &str) -> Option<WlOutput> {
        self.outputs.outputs().find(|o| self.outputs.info(o).is_some_and(|i| i.name.as_deref() == Some(name)))
    }

    fn redraw(&mut self) {
        if let Err(e) = self.try_redraw() {
            eprintln!("liquidnix-shell: drawing: {e}");
            self.exit = true;
        }
    }

    fn try_redraw(&mut self) -> Result<(), Box<dyn Error>> {
        self.draw_docks()?;
        self.draw_drag()?;
        self.draw_bars()?;
        if let Some(m) = &mut self.modal {
            for o in m.others.iter_mut().filter(|o| o.ready()) {
                o.show(&mut self.gfx, None, false)?;
            }
            if m.overlay.ready() {
                let (look, size) = (m.overlay.look, m.overlay.size);
                let mut more = false;
                let scene = match &mut m.popup {
                    Popup::Menu(menu) => Some(menu.scene(look, &self.icons, size)?),
                    Popup::Bar(menu, title, titles) => {
                        let place = titles.lay(m.top, size.0, self.bars.reserved()).places.get(*title).copied();
                        Some(menu.scene_with(look, &self.icons, size, place)?)
                    }
                    Popup::Control(panel) => {
                        let (scene, moving) = control::scene(panel, &self.status, settings::on("focus.on"), look, size, m.top)?;
                        more = moving;
                        Some(scene)
                    }
                    Popup::Center => {
                        let (scene, moving) = self.notes.scene(&mut self.icons, look, size, m.top, true)?;
                        more = moving;
                        scene
                    }
                    Popup::Spotlight(s) => {
                        self.warm &= !self.icons.fit(look.scale); // or all of them once more
                        self.icons.load_small(s.icons());
                        if s.browses_apps() && !std::mem::replace(&mut self.warm, true) {
                            self.icons.warm(s.all_icons(), send_icons(&self.sender));
                        }
                        let (scene, moving) = s.scene(look, &self.icons, size)?;
                        more = moving;
                        Some(scene)
                    }
                    Popup::Switcher(s) if !s.shown => None,
                    Popup::Switcher(s) => Some(s.scene(look, &self.icons, &self.badges, size)?),
                    Popup::Alert(a) => {
                        let (scene, moving) = a.scene(look, &self.icons)?;
                        more = moving;
                        Some(scene)
                    }
                };
                m.overlay.show(&mut self.gfx, scene, more)?;
            }
        }
        if let Some((m, _)) = &mut self.leaving && matches!(m.popup, Popup::Center) {
            if m.overlay.ready() {
                let (scene, _) = self.notes.scene(&mut self.icons, m.overlay.look, m.overlay.size, m.top, true)?;
                m.overlay.show(&mut self.gfx, scene, true)?;
            }
            if self.notes.closed() {
                self.leaving = None;
            }
        } else if let Some((Modal { popup: Popup::Spotlight(s), overlay, .. }, _)) = &mut self.leaving {
            if overlay.ready() {
                let (scene, _) = s.scene(overlay.look, &self.icons, overlay.size)?;
                overlay.show(&mut self.gfx, Some(scene), true)?;
            }
            if s.gone() {
                self.leaving = None;
            }
        } else if let Some((m, since)) = &mut self.leaving {
            let t = since.elapsed().as_secs_f64() / match m.popup { Popup::Control(_) => control::FADE, Popup::Menu(_) | Popup::Bar(..) => menu::FADE.as_secs_f64(), _ => spotlight::FADE };
            if t >= 1. {
                self.leaving = None;
            } else if m.overlay.ready() {
                let (look, size) = (m.overlay.look, m.overlay.size);
                let mut scene = match &mut m.popup {
                    Popup::Menu(menu) => menu.scene(look, &self.icons, size)?,
                    Popup::Bar(menu, title, titles) => menu.scene_with(look, &self.icons, size, titles.lay(m.top, size.0, self.bars.reserved()).places.get(*title).copied())?,
                    Popup::Switcher(s) => s.scene(m.overlay.look, &self.icons, &self.badges, m.overlay.size)?,
                    Popup::Control(panel) => control::scene(panel, &self.status, settings::on("focus.on"), look, size, m.top)?.0,
                    Popup::Center | Popup::Spotlight(_) | Popup::Alert(_) => return Ok(()), // above, or closes at once
                };
                scene.alpha = match m.popup { Popup::Control(_) => scene.alpha * (1. - t), Popup::Menu(_) | Popup::Bar(..) => menu::fading(t), _ => 1. - layout::ease_in_out(t) };
                m.overlay.show(&mut self.gfx, Some(scene), true)?;
            }
        }
        if let Some((o, top)) = &mut self.banners && o.ready() {
            for id in self.notes.expire() {
                notify::closed(&self.bus, id, 1);
            }
            if !self.notes.banners() {
                self.banners = None;
            } else {
                let (scene, moving) = self.notes.scene(&mut self.icons, o.look, o.size, *top, false)?;
                o.show(&mut self.gfx, scene, moving)?;
            }
        }
        if let Some(d) = &mut self.dim {
            d.show(&mut self.gfx)?;
        }
        if let Some(h) = &mut self.hud && h.overlay.ready() {
            let now = Instant::now();
            let dt = h.drawn.replace(now).map_or(0., |t| (now - t).as_secs_f64());
            h.shown.step(dt);
            let level = control::level(&self.status, h.brightness);
            if h.fresh {
                h.value = motion::Spring::new(level);
            } else if h.value.target != level {
                h.value.response(level, 0.5, 0.85); // SystemBannerSlider
            }
            h.value.step(dt);
            h.value.rest();
            let moving = !h.shown.settled() || !h.value.settled();
            if h.shown.settled() && h.shown.target == 0. {
                self.hud = None;
            } else {
                let scene = control::hud(&self.status, h.brightness, h.value.x, h.overlay.look, h.overlay.size, h.top, h.shown.x)?;
                h.overlay.show(&mut self.gfx, Some(scene), moving)?;
                h.drawn = moving.then_some(now);
            }
        }
        Ok(())
    }

    /// Opens a popup on the named monitor, or on the one with the mouse.
    pub fn open_popup(&mut self, mut popup: Popup, output: Option<String>) {
        self.look_for_new();
        self.close_popup_only();
        let monitor = hypr::monitor(output.as_deref());
        if let Popup::Menu(menu) | Popup::Bar(menu, ..) = &mut popup {
            menu.below = monitor.reserved_bottom;
        }
        let target = self.output(&monitor.name);
        if let Popup::Alert(a) = &mut popup {
            let (w, h) = target.as_ref().and_then(|o| self.outputs.info(o)?.logical_size).map_or((0., 0.), |(w, h)| (w as f64, h as f64));
            let (x, y) = (monitor.reserved_left, monitor.reserved_top);
            a.area = draw::rect(x, y, w - x - monitor.reserved_right, h - y - monitor.reserved_bottom);
        }
        let result = Overlay::new(&self.gfx, target.as_ref(), "panel", monitor.look, true).and_then(|overlay| {
            let others = self.outputs.outputs().filter(|o| Some(o) != target.as_ref() && target.is_some());
            let others = others.map(|o| Overlay::new(&self.gfx, Some(&o), "catcher", monitor.look, true)).collect::<Result<_, _>>()?;
            let watch = if let Popup::Menu(menu) | Popup::Bar(menu, ..) = &popup { menu.watch } else { None };
            let _open = watch.map(|what| {
                let open = std::sync::Arc::new(());
                system::watch(what, std::sync::Arc::downgrade(&open), self.sender.clone());
                open
            });
            Ok(Modal { overlay, others, popup, top: bar::below(monitor.reserved_top), drag: None, _open })
        });
        match result {
            Ok(m) => {
                if !matches!(&m.popup, Popup::Menu(menu) | Popup::Bar(menu, ..) if menu.held.is_some()) {
                    m.take_keys();
                }
                self.modal = Some(m);
            }
            Err(e) => {
                eprintln!("liquidnix-shell: {e}");
                self.close_popup();
            }
        }
    }

    fn close_popup_only(&mut self) {
        if let Some(mut m) = self.modal.take() && (matches!(&m.popup, Popup::Switcher(s) if s.shown) || matches!(m.popup, Popup::Menu(_) | Popup::Bar(..) | Popup::Control(_) | Popup::Center | Popup::Spotlight(_))) {
            match &mut m.popup {
                Popup::Menu(menu) | Popup::Bar(menu, ..) => menu.close(),
                Popup::Center => self.notes.close(),
                Popup::Spotlight(s) => s.leave(),
                _ => {}
            }
            m.others.clear();
            m.overlay.leave(&self.gfx);
            self.leaving = Some((m, Instant::now()));
        }
        self.stop_repeat();
    }

    pub fn close_popup(&mut self) {
        self.close_popup_only();
        if let Some(d) = self.docks.with_menu() {
            d.menu = None;
            d.point(None);
        }
    }

    fn dirty(&mut self) {
        if let Some(m) = &mut self.modal {
            m.overlay.dirty = true;
        }
    }

    fn outcome(&mut self, o: Outcome) {
        match o {
            Outcome::Nothing => {}
            Outcome::Redraw => self.dirty(),
            Outcome::Close => self.close_popup(),
            Outcome::Run(a) => {
                if let Some(menu) = self.menu() {
                    menu.flash();
                    self.dirty();
                    return self.chosen(a);
                }
                self.close_popup();
                self.run_action(a);
            }
        }
        self.plan_menu();
    }

    fn menu(&mut self) -> Option<&mut Menu> {
        self.modal.as_mut().and_then(|m| if let Popup::Menu(menu) | Popup::Bar(menu, ..) = &mut m.popup { Some(menu) } else { None })
    }

    /// The row blinks, the menu fades, and only then comes the action.
    fn chosen(&mut self, action: Action) {
        let after = |state: &Self, time: Duration, then: Box<dyn FnOnce(&mut Self)>| {
            let mut then = Some(then);
            let _ = state.events.insert_source(Timer::from_duration(time), move |_, _, state| {
                if let Some(f) = then.take() {
                    f(state);
                }
                TimeoutAction::Drop
            });
        };
        after(self, menu::DARK, Box::new(|state| state.dirty()));
        after(self, menu::DARK + menu::BRIGHT, Box::new(|state| if state.menu().is_some_and(|m| m.flashing()) { state.close_popup() }));
        after(self, menu::DARK + menu::BRIGHT + menu::FADE, Box::new(move |state| state.run_action(action)));
    }

    /// For what a menu does without the mouse moving: a submenu opens, or the pointer rested on its way to one.
    fn plan_menu(&mut self) {
        let Some(when) = self.menu().and_then(|m| m.next()) else { return };
        let _ = self.events.insert_source(Timer::from_deadline(when), |_, _, state| {
            let size = state.modal.as_ref().map_or((0., 0.), |m| m.overlay.size);
            if state.menu().is_some_and(|m| m.tick(size, Instant::now())) {
                state.dirty();
                state.plan_menu();
            }
            TimeoutAction::Drop
        });
    }

    fn run_action(&mut self, action: Action) {
        let mine = |apps: &[App], c: &hypr::Client, id: &str| apps::find(apps, &c.class).id == id;
        match action {
            Action::Window(w) => {
                // By handle: the wlroots protocol does not say which Hyprland window it is, but a hidden one has its title.
                let title = self.windows.iter().find(|x| x.handle == w).map(|x| (x.app.clone(), x.title.clone()));
                if let Some((app, title)) = title && let Some(c) = hypr::clients().iter().find(|c| (c.hidden || c.minimized) && c.title == title && mine(&self.apps, c, &app)) {
                    if c.minimized {
                        hypr::restore(c);
                    } else {
                        hypr::unhide(c);
                        hypr::focus(c);
                    }
                } else if let Some(seat) = &self.seat {
                    if self.windows.iter().any(|x| x.handle == w && x.active) {
                        hypr::raise(None);
                    }
                    w.unset_minimized();
                    w.activate(seat);
                }
            }
            Action::Open(id) => {
                let app = apps::find(&self.apps, &id);
                self.open_app(&app);
            }
            Action::Shell(command) => apps::spawn(&command),
            Action::Message(m) => self.message(&m),
            Action::Dispatch(call) => {
                // Hyprland gives the keyboard back to the window only after the panel is gone.
                let later = Timer::from_duration(Duration::from_millis(60));
                let _ = self.events.insert_source(later, move |_, _, _| {
                    hypr::dispatch(&call);
                    TimeoutAction::Drop
                });
            }
            Action::Keep(id) => {
                let pins = &mut self.docks.pins;
                let before = pins.len();
                pins.retain(|a| apps::find(&self.apps, a).id != id);
                if pins.len() == before {
                    pins.push(id);
                }
                apps::save_pins(pins);
                self.arrange();
            }
            Action::AtLogin(id) => {
                let app = apps::find(&self.apps, &id);
                apps::set_at_login(&app, !apps::at_login(&app));
            }
            Action::Reveal(id) => {
                let uri = format!("file://{}", apps::find(&self.apps, &id).file.display());
                apps::spawn(&format!("gdbus call --session --dest org.freedesktop.FileManager1 --object-path /org/freedesktop/FileManager1 --method org.freedesktop.FileManager1.ShowItems {} ''", apps::shell_quote(&format!("[{uri:?}]"))));
            }
            Action::ShowAll(id) => {
                let app = apps::find(&self.apps, &id);
                let windows = self.windows.iter().filter(|w| w.app == id);
                let items = windows.map(|w| (w.title.clone(), app.icon.clone(), Action::Window(w.handle.clone()))).collect();
                self.open_popup(Popup::Switcher(Switcher::new(items, false)), None);
            }
            Action::Hide(id) => hypr::clients().iter().filter(|c| !c.hidden && !c.minimized && mine(&self.apps, c, &id)).for_each(hypr::hide),
            Action::HideOthers(id) => {
                let here = hypr::json("activeworkspace")["windows"].as_i64().unwrap_or(0);
                if here > 0 {
                    hypr::clients().iter().filter(|c| !c.hidden && !c.minimized && !mine(&self.apps, c, &id)).for_each(hypr::hide);
                }
            }
            Action::Unhide => hypr::clients().iter().filter(|c| c.hidden).for_each(hypr::unhide),
            Action::Quit(id) => self.quit(id),
            Action::EmptyTrash => {
                let done = self.sender.clone();
                std::thread::spawn(move || {
                    let left = trash::empty();
                    if left.is_empty() {
                        apps::play(apps::EMPTIED);
                    }
                    let _ = done.send(Event::Emptied(left));
                });
            }
            Action::Eject(disk, force) => {
                let events = self.sender.clone();
                std::thread::spawn(move || {
                    if let Some(question) = disks::eject(&disk, force) {
                        let _ = events.send(Event::Ask(Box::new(question)));
                    }
                });
            }
            Action::ForceQuit => apps::spawn(&bar::own_command("liquidnix-ask", "force-quit")),
            Action::Ask(question) => {
                self.icons.load([question.icon.as_str()].into_iter());
                let alert = alert::Alert::new(*question);
                if alert.tick().is_some() {
                    let since = alert.since();
                    let _ = self.events.insert_source(Timer::from_duration(Duration::from_secs(1)), move |_, _, state| {
                        let Some(Popup::Alert(a)) = state.modal.as_ref().map(|m| &m.popup) else { return TimeoutAction::Drop };
                        let Some(outcome) = a.tick().filter(|_| a.same(since)) else { return TimeoutAction::Drop };
                        state.outcome(outcome);
                        TimeoutAction::ToDuration(Duration::from_secs(1))
                    });
                }
                self.open_popup(Popup::Alert(alert), None);
            }
            Action::Leave(how, reopen) => leave::start(how, reopen, self.apps.clone(), self.sender.clone()),
            Action::Spotlight => self.open_popup(Popup::Spotlight(Spotlight::new()), None),
            Action::Close => {}
            Action::Restore(address) => hypr::restore_address(&address),
            Action::CloseWindow(address) => hypr::dispatch(&format!("window.close({{ window = \"address:{address}\" }})")),
            Action::Note(id, action) => {
                notify::invoked(&self.bus, id, &action);
                self.drop_note(id, 2);
            }
            Action::DropNote(id) => self.drop_note(id, 2),
            Action::Tray(menu, id) => menu.choose(id),
            Action::App(choice) => choice.run(),
            Action::Chosen(to, n) => {
                if let Err(e) = std::os::unix::net::UnixDatagram::unbound().and_then(|s| s.send_to(format!("chosen {n}").as_bytes(), &to)) {
                    eprintln!("liquidnix-shell: LiquidNix Settings: {e}");
                }
            }
        }
    }

    /// Closes the app's windows. One that goes on without a window, with an icon in the tray, is asked to end as soon as they are gone: not before, since a
    /// window may still ask what to do with a document, and answering "Cancel" there keeps the app.
    fn quit(&mut self, id: String) {
        self.windows.iter().filter(|w| w.app == id).for_each(|w| w.handle.close());
        if !self.trays.iter().any(|t| t.app == id) {
            return;
        }
        let (since, mut gone) = (Instant::now(), None);
        let _ = self.events.insert_source(Timer::from_duration(Duration::from_millis(50)), move |_, _, state| {
            if state.windows.iter().any(|w| w.app == id) {
                gone = None;
                if since.elapsed() > Duration::from_secs(60) {
                    return TimeoutAction::Drop;
                }
            } else if gone.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(400) {
                state.trays.iter().filter(|t| t.app == id && tray::alive(t)).for_each(tray::end);
                return TimeoutAction::Drop;
            }
            TimeoutAction::ToDuration(Duration::from_millis(100))
        });
    }

    fn drop_note(&mut self, id: u32, reason: u32) {
        if self.notes.remove(id) {
            notify::closed(&self.bus, id, reason);
        }
        self.dirty_notes();
        self.plan_banners();
    }

    fn dirty_notes(&mut self) {
        if let Some((o, _)) = &mut self.banners {
            o.dirty = true;
        }
        if self.modal.as_ref().is_some_and(|m| matches!(m.popup, Popup::Center)) {
            self.dirty();
        }
    }

    /// Flat icons that are new get macOS's tile. One of our processes is enough; the others see the new files (`apps::stamp`).
    fn convert_icons(&self) {
        if !self.docks.on || !self.glass.0 {
            return;
        }
        let (theme, sender) = (self.theme.clone(), self.sender.clone());
        std::thread::spawn(move || {
            if glass_icon::fill(&apps::load_apps(), &Icons::new(theme.as_deref())) {
                let _ = sender.send(Event::Converted);
            }
        });
    }

    /// If apps were installed or removed, they are read again on another thread: `Event::Apps`.
    fn look_for_new(&mut self) {
        let now = apps::stamp();
        if now == self.stamp {
            return;
        }
        self.stamp = now;
        self.read_apps();
    }
    fn read_apps(&self) {
        let (theme, sender) = (self.theme.clone(), self.sender.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300)); // an installer writes the icons after the desktop file
            sender.send(Event::Apps(apps::load_apps(), Icons::look(theme.as_deref())))
        });
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Status(s) => {
                if self.status != *s {
                    self.status = *s;
                    if self.modal.as_ref().is_some_and(|m| matches!(m.popup, Popup::Control(_)) && m.drag.is_none()) {
                        self.dirty();
                    }
                    if let Some(h) = &mut self.hud {
                        h.overlay.dirty = true;
                    }
                }
            }
            Event::Notify(note) => {
                let app = note.app.replace('\n', " ");
                if !app.is_empty() && !settings::listed("notifications.apps", &app) {
                    let all = settings::text("notifications.apps");
                    // Many apps come and go; the ones that were there first make room
                    let kept: Vec<&str> = all.lines().rev().take(99).collect();
                    let all: Vec<&str> = kept.into_iter().rev().chain([app.as_str()]).collect();
                    let _ = settings::set("notifications.apps", all.join("\n").into());
                }
                if settings::listed("notifications.off", &app) {
                    return notify::closed(&self.bus, note.id, 4); // for no reason that the specification has
                }
                let mut note = note;
                if settings::listed("notifications.stay", &app) {
                    note.timeout = 0;
                }
                // Do Not Disturb still lets critical ones through.
                // Notification Center shows it in its list.
                let center = self.modal.as_ref().is_some_and(|m| matches!(m.popup, Popup::Center));
                if self.leaving.as_ref().is_some_and(|l| matches!(l.0.popup, Popup::Center)) {
                    self.leaving = None;
                    self.notes.shut();
                }
                let show = (!settings::on("focus.on") || note.critical) && !center && !settings::listed("notifications.center", &app);
                if show && note.sound {
                    apps::alert();
                }
                self.notes.add(*note, show);
                if show {
                    self.hud = None; // they share the same corner
                }
                if show && self.banners.is_none() {
                    let m = hypr::monitor(None);
                    match Overlay::new(&self.gfx, self.output(&m.name).as_ref(), "notifications", m.look, false) {
                        Ok(o) => self.banners = Some((o, bar::below(m.reserved_top))),
                        Err(e) => eprintln!("liquidnix-shell: {e}"),
                    }
                }
                self.dirty_notes();
                self.plan_banners();
            }
            Event::CloseNote(id) => self.drop_note(id, 3),
            Event::Message(m) => self.message(&m),
            Event::Minimized => self.minimized(),
            Event::Look => self.watch_look(),
            Event::Settings => {
                draw::set_accent(&settings::text("look.accent"));
                let glass = glass_settings();
                if std::mem::replace(&mut self.glass, glass.clone()) != glass {
                    self.read_apps();
                }
                if self.docks.on {
                    return self.place_docks();
                }
                self.place_bars();
                std::thread::spawn(|| {
                    options::apply(false);
                    take_keys(false);
                    bar::settings_changed();
                    idle::settings_changed();
                    std::thread::spawn(night::apply); // it may wait for hyprsunset
                    if settings::session() {
                        wallpaper::apply(false);
                        look::apply();
                    }
                });
                self.dirty();
            }
            Event::Trays(all) => {
                self.trays = all;
                let first = !std::mem::replace(&mut self.trays_known, true);
                self.docks.settled = !first; // the first list has what ran before
                self.arrange();
                self.docks.settled = true;
            }
            Event::Apps(mut list, themes) => {
                games::begin(&mut list);
                self.apps = list;
                self.icons.renew(themes);
                self.windows.iter_mut().for_each(|w| w.app = apps::find(&self.apps, &w.class).id);
                self.arrange();
                self.dirty();
                self.convert_icons();
            }
            Event::Converted => self.look_for_new(),
            Event::TrayClick(at) => {
                let sender = self.sender.clone();
                std::thread::spawn(move || {
                    let words: Vec<&str> = at.split(' ').collect();
                    let number = |i: usize| words.get(i).and_then(|w| w.parse::<f64>().ok()).unwrap_or(0.);
                    let (monitor, x, w) = (words[0].to_string(), number(3), number(4));
                    match tray::menu(number(1) as usize, number(2) as usize, x as i32) {
                        Ok(items) if items.is_empty() => {}
                        Ok(items) => drop(sender.send(Event::TrayMenu(monitor, bar::tray_place(x, w), items))),
                        Err(e) => eprintln!("liquidnix-shell: tray: {e}"),
                    }
                });
            }
            Event::Tray(change) => self.bar_tray(change),
            Event::TrayMenu(monitor, place, items) => {
                let mut menu = Menu::new(items, Anchor::At(place.x + 1., bar::below(hypr::monitor(Some(&monitor)).reserved_top) + 1.));
                menu.title = Some(place);
                self.open_popup(Popup::Menu(menu), Some(monitor));
            }
            Event::Emptied(failed) => {
                failed.iter().for_each(|f| eprintln!("liquidnix-shell: {f}"));
                self.watch_trash();
            }
            Event::Ask(question) => self.run_action(Action::Ask(question)),
            Event::Watched(what, items) => {
                if let Some(Modal { popup: Popup::Control(panel), .. }) = &mut self.modal {
                    panel.replace(if what == menu::Watch::Wifi { Part::WifiList } else { Part::BluetoothList }, items);
                    return self.dirty();
                }
                if let Some(m) = self.menu().filter(|m| m.watch == Some(what) && !m.flashing()) {
                    m.replace(items);
                    self.dirty();
                }
            }
            Event::Icon(i) => self.icons.warmed(i),
            Event::Ink(answer) => self.bar_inks(&answer),
            Event::Front(front) => self.bar_app(front),
            Event::Badge(id, label, asks) => {
                let id = apps::find(&self.apps, &id).id;
                if asks {
                    self.wants_attention(id.clone());
                }
                match label { Some(l) => drop(self.badges.insert(id, l)), None => drop(self.badges.remove(&id)) }
                self.arrange();
                self.dirty();
            }
            Event::Urgent(address) => {
                if let Some(c) = hypr::clients().iter().find(|c| c.address == address) {
                    self.wants_attention(apps::find(&self.apps, &c.class).id);
                }
            }
            Event::Live(change) => self.bar_live(change),
        }
    }

    /// Wakes up when the next banner's time is over.
    fn plan_banners(&mut self) {
        if let Some(t) = self.banner_timer.take() {
            self.events.remove(t);
        }
        if let Some(wait) = self.notes.next_change() {
            let timer = self.events.insert_source(Timer::from_duration(wait), |_, _, state| {
                state.banner_timer = None;
                state.dirty_notes();
                state.plan_banners();
                TimeoutAction::Drop
            });
            self.banner_timer = timer.ok();
        }
    }

    /// What the shortcuts do to the app that is in front.
    fn shortcut(&mut self, what: &str) {
        let class = self.front_class();
        let id = apps::find(&self.apps, &class).id;
        match what {
            "clipboard" => {
                self.open_popup(Popup::Spotlight(Spotlight::new()), None);
                if let Some(Popup::Spotlight(s)) = self.modal.as_mut().map(|m| &mut m.popup) {
                    let outcome = s.choose_mode(3, &self.apps);
                    self.outcome(outcome);
                }
            }
            "force-quit" => self.run_action(Action::ForceQuit),
            "log-out" => {
                self.run_action(leave::How::LogOut.ask(false));
            }
            "power" => self.run_action(leave::How::ShutDown.ask(true)),
            "move-left" => tiles::go(tiles::Half::Left),
            "move-right" => tiles::go(tiles::Half::Right),
            "move-up" => tiles::go(tiles::Half::Up),
            "move-down" => tiles::go(tiles::Half::Down),
            "previous-size" => tiles::back(),
            _ if class.is_empty() => {}
            "quit" => self.run_action(Action::Quit(id)),
            "hide" => self.run_action(Action::Hide(id)),
            "hide-others" => self.run_action(Action::HideOthers(id)),
            "dock-hiding" => drop(settings::set("dock.hide", (!settings::on("dock.hide")).into())),
            "minimize-all" => {
                for c in hypr::clients().iter().filter(|c| !c.hidden && !c.minimized && apps::find(&self.apps, &c.class).id == id) {
                    hypr::request(&format!("liquidnix minimize address:{}", c.address));
                }
            }
            "next-window" | "previous-window" => {
                let mine: Vec<_> = self.windows.iter().filter(|w| w.app == id).collect();
                if let Some(at) = mine.iter().position(|w| w.active) && mine.len() > 1 {
                    let next = mine[(at + if what == "next-window" { 1 } else { mine.len() - 1 }) % mine.len()].handle.clone();
                    self.run_action(Action::Window(next));
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, m: &str) {
        let open = self.modal.as_ref().map(|m| std::mem::discriminant(&m.popup));
        let toggle = |p: &Popup| open == Some(std::mem::discriminant(p));
        match m.split_once(' ').unwrap_or((m, "")) {
            ("control-center", _) if toggle(&Popup::Control(control::Panel::new())) => self.close_popup(),
            ("control-center", _) => {
                self.open_popup(Popup::Control(control::Panel::new()), None);
                let _ = self.jobs.send(Job::Poll);
                let again = Timer::from_duration(Duration::from_secs(1));
                let _ = self.events.insert_source(again, |_, _, state| {
                    if state.modal.as_ref().is_none_or(|m| !matches!(m.popup, Popup::Control(_))) {
                        return TimeoutAction::Drop;
                    }
                    let _ = state.jobs.send(Job::Poll);
                    TimeoutAction::ToDuration(Duration::from_secs(1))
                });
            }
            ("notifications", _) if toggle(&Popup::Center) => self.close_popup(),
            ("notifications", _) => {
                self.banners = None;
                self.notes.open();
                self.open_popup(Popup::Center, None);
            }
            ("spotlight", _) => {
                if matches!(self.modal.as_ref().map(|m| &m.popup), Some(Popup::Spotlight(_))) {
                    self.close_popup();
                } else {
                    self.open_popup(Popup::Spotlight(Spotlight::new()), None);
                }
            }
            ("apps", _) => {
                // launchAppsBrowsingWithCompletion: closes it, changes an open Spotlight to it, or opens it.
                match self.modal.as_mut().map(|m| &mut m.popup) {
                    Some(Popup::Spotlight(s)) if s.browses_apps() => self.close_popup(),
                    Some(Popup::Spotlight(s)) => {
                        let outcome = s.choose_mode(0, &self.apps);
                        self.outcome(outcome);
                    }
                    _ => self.open_popup(Popup::Spotlight(Spotlight::apps(&self.apps)), None),
                }
            }
            (s @ ("switcher" | "switcher-back"), _) => {
                let by = if s == "switcher" { 1 } else { -1 };
                if let Some(Modal { popup: Popup::Switcher(s), .. }) = &mut self.modal {
                    s.step(by, true);
                    return self.dirty();
                }
                let mut order: Vec<&Window> = self.windows.iter().filter(|w| !w.app.is_empty()).collect();
                order.sort_by_key(|w| std::cmp::Reverse(w.last_active));
                let mut items: Vec<(String, String, Action)> = vec![];
                for w in order {
                    let app = apps::find(&self.apps, &w.app);
                    if !items.iter().any(|i| i.0 == app.name) {
                        items.push((app.name, app.icon, Action::Open(app.id)));
                    }
                }
                if !items.is_empty() {
                    self.icons.load(items.iter().map(|i| i.1.as_str()));
                    let mut s = Switcher::new(items, true);
                    s.step(by, true);
                    self.open_popup(Popup::Switcher(s), None);
                    let show = Timer::from_duration(Duration::from_millis(spotlight::DELAY));
                    let _ = self.events.insert_source(show, |_, _, state| {
                        if let Some(Modal { popup: Popup::Switcher(s), .. }) = &mut state.modal {
                            s.shown = true;
                            state.dirty();
                        }
                        TimeoutAction::Drop
                    });
                }
            }
            ("popup", what) => {
                // From LiquidNix Settings: the choices of a pop-up button in its window, which only the compositor can place
                let what: serde_json::Value = serde_json::from_str(what).unwrap_or_default();
                let (clients, monitors) = (hypr::json("clients"), hypr::json("monitors"));
                // The one in front, of several windows of one program
                let its = clients.as_array().into_iter().flatten().filter(|c| c["pid"] == what["pid"] && !what["pid"].is_null());
                let Some(window) = its.min_by_key(|c| c["focusHistoryID"].as_i64().unwrap_or(i64::MAX)) else { return };
                let Some(m) = monitors.as_array().into_iter().flatten().find(|m| m["id"] == window["monitor"]) else { return };
                let place = |i: usize, name: &str| window["at"][i].as_f64().unwrap_or(0.) - m[name].as_f64().unwrap_or(0.) + what[name].as_f64().unwrap_or(0.);
                let items: Vec<Item> = what["items"].as_array().into_iter().flatten().enumerate().map(|(i, item)| {
                    let to = what["to"].as_str().unwrap_or_default().into();
                    let mut choice = Item::new(item.as_str().unwrap_or_default(), Action::Chosen(to, i));
                    choice.checked = what["now"] == i;
                    choice
                }).collect();
                // The Finder's menus have rows of their own, and begin where the click was
                let own = what["rows"].is_array();
                let items = if own { rows(&what["rows"], what["to"].as_str().unwrap_or_default()) } else { items };
                self.icons.load_small(items.iter().flat_map(|i| std::iter::once(i).chain(&i.sub)).filter_map(|i| i.icon.as_deref()));
                if !items.is_empty() {
                    let at = (place(0, "x"), place(1, "y"));
                    let menu = Menu::new(items, if own { Anchor::Pointer(at.0, at.1) } else { Anchor::Over(at.0, at.1) });
                    self.open_popup(Popup::Menu(menu), m["name"].as_str().map(Into::into));
                }
            }
            ("do", what) => self.shortcut(what),
            ("dim", "on") => {
                let sheets: Vec<Overlay> = self.outputs.outputs().filter_map(|o| {
                    let look = hypr::monitor(self.outputs.info(&o)?.name.as_deref()).look;
                    Overlay::new(&self.gfx, Some(&o), "dim", look, false).ok()
                }).collect();
                self.dim = Some(idle::Dim::new(sheets));
            }
            ("dim", _) => self.dim = None,
            ("dark", _) => hypr::set_dark(!hypr::monitor(None).look.dark),
            ("do-not-disturb", _) => {
                quiet(None);
                self.dirty();
            }
            ("menu", title) => {
                let title = bar::TITLES.iter().position(|t| *t == title).unwrap_or(0);
                if matches!(self.modal.as_ref().map(|m| &m.popup), Some(Popup::Bar(_, t, _)) if *t == title) {
                    return self.close_popup();
                }
                let titles = self.titles_now();
                self.open_bar_menu(title, titles, None, None);
            }
            ("item", name) => {
                let monitor = hypr::monitor(None).name;
                self.open_item_menu(name, monitor, None);
            }
            ("volume", how) => {
                let command = match how {
                    "up" => format!("{}; {}", system::unmute(), system::sound_command(false, system::Sound::By(0.0625))),
                    "down" => system::sound_command(false, system::Sound::By(-0.0625)),
                    _ => system::sound_command(false, system::Sound::Mute),
                };
                let _ = self.jobs.send(Job::Run(command));
                if settings::on("sound.feedback") && how != "mute" {
                    apps::sound("volume.aiff");
                }
                self.show_hud(false);
            }
            ("brightness", how) => {
                let old = self.status.brightness.unwrap_or(1.);
                let new = (old + if how == "up" { 0.0625 } else { -0.0625 }).clamp(0.1, 1.);
                self.status.brightness = Some(new);
                let _ = self.jobs.send(Job::Set("brightness", system::brightness_command(new)));
                self.show_hud(true);
            }
            _ => {}
        }
    }

    /// On the named monitor, or on the one with the mouse. `held`: with a button that is still down.
    fn open_bar_menu(&mut self, title: usize, titles: bar::Titles, output: Option<String>, held: Option<(Instant, (f64, f64))>) {
        let open = self.modal.as_ref().filter(|m| matches!(m.popup, Popup::Bar(..))).map(|m| (m.top, m.overlay.size.0));
        let (top, width) = open.unwrap_or_else(|| {
            let monitor = hypr::monitor(output.as_deref());
            bar::look(&titles.app, &monitor.name);
            (bar::below(monitor.reserved_top), self.bars.width(&monitor.name))
        });
        let Some(place) = titles.lay(top, width, self.bars.reserved()).places.get(title).copied() else { return };
        let mut menu = Menu::new(self.title_menu(title, &titles), Anchor::At(place.x + 1., top + 1.));
        menu.held = held;
        if let Some(m) = &mut self.modal && matches!(m.popup, Popup::Bar(..)) {
            m.popup = Popup::Bar(menu, title, titles);
            return self.dirty();
        }
        self.open_popup(Popup::Bar(menu, title, titles), output);
    }

    fn show_hud(&mut self, brightness: bool) {
        let _ = self.jobs.send(Job::Poll);
        if self.modal.as_ref().is_some_and(|m| matches!(m.popup, Popup::Control(_))) {
            return self.dirty();
        }
        self.notes.hide_banners();
        self.banners = None;
        // The Mac's keyboard handler asks for 4 s while the key is down and 1 s when it is let go; here only the presses are known.
        let stay = Duration::from_millis(1000);
        let until = Instant::now() + stay;
        let waits = self.hud.as_ref().is_some_and(|h| h.shown.target == 1.);
        if let Some(h) = &mut self.hud {
            h.fresh = h.brightness != brightness;
            (h.brightness, h.until) = (brightness, until);
            h.appear();
        } else {
            let m = hypr::monitor(None);
            let Ok(overlay) = Overlay::new(&self.gfx, self.output(&m.name).as_ref(), "hud", m.look, false) else { return };
            let mut h = Hud { overlay, brightness, until, top: bar::below(m.reserved_top), shown: motion::Spring::new(0.), value: motion::Spring::new(0.), fresh: true, drawn: None };
            h.appear();
            self.hud = Some(h);
        }
        if !waits {
            let _ = self.events.insert_source(Timer::from_duration(stay), |_, _, state| {
                let Some(h) = &mut state.hud else { return TimeoutAction::Drop };
                match h.until.saturating_duration_since(Instant::now()) {
                    left if !left.is_zero() => TimeoutAction::ToDuration(left),
                    _ => {
                        h.vanish();
                        TimeoutAction::Drop
                    }
                }
            });
        }
    }

    /// Left button on a part of Control Center.
    fn control(&mut self, part: Part, area: draw::Rect, at: (f64, f64)) {
        let run = |c: &str| {
            let _ = self.jobs.send(Job::Run(c.into()));
            let _ = self.jobs.send(Job::Poll);
        };
        if let (Part::Previous | Part::Next, Some(Modal { popup: Popup::Control(panel), .. })) = (part, &mut self.modal) {
            panel.bounce(part);
        }
        let s = &mut self.status;
        match part {
            Part::Wifi => {
                let on = s.wifi.as_mut().map(|w| {
                    w.0 = !w.0;
                    w.0
                });
                run(if on == Some(true) { "nmcli radio wifi on" } else { "nmcli radio wifi off" });
                system::wait_then_poll(&self.jobs, 3000);
            }
            Part::Bluetooth => {
                let on = s.bluetooth.as_mut().map(|b| {
                    b.0 = !b.0;
                    b.0
                });
                run(if on == Some(true) { "rfkill unblock bluetooth; bluetoothctl power on" } else { "bluetoothctl power off" });
            }
            Part::Night => {
                let on = s.night != Some(true);
                s.night = Some(on);
                std::thread::spawn(move || night::turn(on));
            }
            Part::Focus => quiet(None),
            Part::Dark => {
                let dark = self.modal.as_ref().is_some_and(|m| !m.overlay.look.dark);
                hypr::set_dark(dark);
                if let Some(m) = &mut self.modal {
                    m.overlay.look.dark = dark;
                }
            }
            Part::Capture => {
                self.close_popup();
                // After the panel is gone. The picture goes to the clipboard, like Control-Shift-Meta-4.
                return apps::spawn(&format!("sleep .2; {} capture part copy", apps::own_program()));
            }
            Part::Edit => {
                self.close_popup();
                return apps::spawn(&bar::settings_command("control-center"));
            }
            Part::Previous => run("playerctl previous"),
            Part::PlayPause => {
                s.media.iter_mut().for_each(|m| m.playing = !m.playing);
                run("playerctl play-pause");
            }
            Part::Next => run("playerctl next"),
            Part::Media => {}
            Part::Brightness | Part::Volume => {
                if let Some(m) = &mut self.modal {
                    m.drag = Some((part, area));
                    if let Popup::Control(panel) = &mut m.popup {
                        panel.hold(part);
                    }
                }
                self.slide(at.0);
            }
            Part::WifiList => {
                return self.list(part, bar::networks(), Some(menu::Watch::Wifi));
            }
            Part::BluetoothList => {
                return self.list(part, bar::bluetooth(), Some(menu::Watch::Bluetooth));
            }
            Part::Output => {
                return self.list(part, bar::sound_devices("sink"), None);
            }
        }
        self.dirty();
    }

    /// A round button of Control Center that is held opens its module.
    fn hold_control(&mut self) {
        if let Some(t) = self.hold_timer.take() {
            self.events.remove(t);
        }
        let timer = self.events.insert_source(Timer::from_duration(Duration::from_secs_f64(control::HOLD)), |_, _, state| {
            state.hold_timer = None;
            let Some(Modal { popup: Popup::Control(panel), .. }) = &mut state.modal else { return TimeoutAction::Drop };
            if let Some(list) = panel.held_long() {
                state.control(list, draw::Rect::default(), (0., 0.));
            }
            TimeoutAction::Drop
        });
        self.hold_timer = timer.ok();
    }

    /// A module of Control Center opens into its list.
    fn list(&mut self, part: Part, items: Vec<Item>, watch: Option<menu::Watch>) {
        let events = self.sender.clone();
        let Some(m) = &mut self.modal else { return };
        let Popup::Control(panel) = &mut m.popup else { return };
        panel.open(part, items);
        m._open = watch.map(|what| {
            let open = std::sync::Arc::new(());
            system::watch(what, std::sync::Arc::downgrade(&open), events);
            open
        });
        self.dirty();
    }

    fn in_list(&mut self, click: control::Click, at: (f64, f64)) {
        match click {
            control::Click::Switch(part) => return self.control(part, draw::Rect::default(), at),
            control::Click::Row(action, window) => {
                if window {
                    self.close_popup();
                }
                self.run_action(action);
                let _ = self.jobs.send(Job::Poll);
            }
            control::Click::Nothing => {}
        }
        self.dirty();
    }

    fn slide(&mut self, x: f64) {
        let Some((part, area)) = self.modal.as_ref().and_then(|m| m.drag) else { return };
        let v = control::value_at(part, area, x);
        let job = if part == Part::Volume {
            self.status.volume = Some((v, false));
            Job::Set("volume", format!("{}; {}", system::unmute(), system::sound_command(false, system::Sound::To(v))))
        } else {
            self.status.brightness = Some(v.max(0.1));
            Job::Set("brightness", system::brightness_command(v))
        };
        let _ = self.jobs.send(job);
        self.dirty();
    }

    fn modal_pointer(&mut self, e: &PointerEvent) {
        const LEFT: u32 = 0x110;
        let Some(m) = &mut self.modal else { return };
        if !m.overlay.owns(&e.surface) {
            if matches!(e.kind, PointerEventKind::Press { .. }) && !matches!(m.popup, Popup::Alert(_)) {
                self.close_popup();
            }
            return;
        }
        let (size, at, top) = (m.overlay.size, e.position, m.top);
        let now = Instant::now();
        if let Popup::Menu(menu) | Popup::Bar(menu, ..) = &m.popup && menu.flashing() {
            return;
        }
        let outcome = match (&e.kind, &mut m.popup) {
            (PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. }, popup) => {
                if m.drag.is_some() {
                    return self.slide(at.0);
                }
                match popup {
                    Popup::Menu(menu) => menu.point(size, at, now),
                    Popup::Bar(..) => return self.bar_menu_moves(size, at),
                    Popup::Spotlight(s) => s.point(size, at),
                    Popup::Alert(a) => a.point(at),
                    Popup::Switcher(s) => s.point(size, at),
                    Popup::Center if self.notes.drag(at).is_some() => Outcome::Redraw,
                    Popup::Center => if self.notes.point(size, top, true, Some(at)) { Outcome::Redraw } else { Outcome::Nothing },
                    Popup::Control(panel) if panel.is_open() => if panel.point(size, top, at) { Outcome::Redraw } else { Outcome::Nothing },
                    Popup::Control(panel) => if panel.point_modules(&self.status, size, top, Some(at)) { Outcome::Redraw } else { Outcome::Nothing },
                }
            }
            (PointerEventKind::Release { .. }, Popup::Menu(menu) | Popup::Bar(menu, ..)) => menu.release(size, at, now),
            (PointerEventKind::Release { .. }, Popup::Control(panel)) if m.drag.take().is_some() => {
                panel.release();
                Outcome::Redraw
            }
            (PointerEventKind::Release { button: LEFT, .. }, Popup::Control(panel)) => {
                if let Some(click) = panel.let_go_row(size, top, at) {
                    return self.in_list(click, at);
                }
                match panel.let_go() {
                    Some((part, area)) => return self.control(part, area, at),
                    None => Outcome::Redraw,
                }
            }
            (PointerEventKind::Leave { .. }, Popup::Control(panel)) if m.drag.is_none() => if panel.point_modules(&self.status, size, top, None) { Outcome::Redraw } else { Outcome::Nothing },
            (PointerEventKind::Release { .. }, Popup::Center) => match self.notes.let_go(size, top, true, at) {
                Some(c) => return self.note_click(c, at),
                None => Outcome::Nothing,
            },
            (PointerEventKind::Release { .. }, Popup::Alert(a)) => a.release(at),
            (PointerEventKind::Release { .. }, Popup::Spotlight(s)) => s.release(size, at, &self.apps),
            (PointerEventKind::Release { .. }, _) => {
                m.drag = None;
                Outcome::Nothing
            }
            (PointerEventKind::Press { button: LEFT, .. }, popup) => match popup {
                Popup::Menu(menu) | Popup::Bar(menu, ..) => menu.press(size, at, now),
                Popup::Spotlight(s) => s.click(size, at, &self.apps),
                Popup::Switcher(s) => s.click(size, at),
                Popup::Alert(a) => a.press(at),
                Popup::Control(panel) if panel.is_open() => {
                    if !panel.press_row(size, top, at) {
                        panel.back();
                        m._open = None;
                    }
                    Outcome::Redraw
                }
                Popup::Control(panel) => match control::hit(&self.status, size, top, at) {
                    Some((part, area)) if part.is_slider() => return self.control(part, area, at),
                    Some((part, area)) => {
                        if panel.press(part, area, at) {
                            self.hold_control();
                        }
                        Outcome::Redraw
                    }
                    None => Outcome::Close,
                },
                Popup::Center if self.notes.grab(size, top, true, at) => Outcome::Nothing,
                Popup::Center => match self.notes.click(size, top, true, at) {
                    Some(c) => return self.note_click(c, at),
                    None => Outcome::Close,
                },
            },
            (PointerEventKind::Press { .. }, Popup::Alert(_)) => Outcome::Nothing,
            (PointerEventKind::Press { .. }, _) => Outcome::Close,
            (PointerEventKind::Axis { vertical, .. }, Popup::Center) => {
                self.notes.scroll_by(vertical.absolute, size, top);
                Outcome::Redraw
            }
            (PointerEventKind::Axis { vertical, .. }, Popup::Control(panel)) => if panel.scroll_by(vertical.absolute, size, top, at) { Outcome::Redraw } else { Outcome::Nothing },
            (PointerEventKind::Axis { vertical, .. }, Popup::Menu(menu) | Popup::Bar(menu, ..)) => {
                let steps = if vertical.value120 != 0 { Some(vertical.value120 as f64 / 120.) } else { Some(vertical.discrete as f64).filter(|d| *d != 0.) };
                menu.wheel(size, at, vertical.absolute, steps, now)
            }
            (PointerEventKind::Axis { vertical, .. }, Popup::Spotlight(s)) => s.scroll_by(size, vertical.absolute),
            _ => Outcome::Nothing,
        };
        self.outcome(outcome);
    }

    fn note_click(&mut self, click: Click, at: (f64, f64)) {
        match click {
            Click::Redraw => self.dirty_notes(),
            Click::Drop(ids) => ids.into_iter().for_each(|id| self.drop_note(id, 2)),
            Click::Options(id) => {
                let Some(b) = self.notes.list.iter().find(|b| b.note.id == id) else { return };
                let actions: Vec<_> = b.note.actions.iter().filter(|a| a.0 != "default").collect();
                if let [only] = actions[..] {
                    let action = Action::Note(id, only.0.clone());
                    return self.run_action(action);
                }
                let mut items: Vec<Item> = b.note.actions.iter().filter(|a| a.0 != "default").map(|a| Item::new(&a.1, Action::Note(id, a.0.clone()))).collect();
                items.extend([Item::line(), Item::new("Close", Action::DropNote(id))]);
                self.open_popup(Popup::Menu(Menu::new(items, Anchor::Pointer(at.0, at.1))), None);
            }
            Click::Open(id) => {
                let Some(b) = self.notes.list.iter().find(|b| b.note.id == id) else { return };
                if b.note.actions.iter().any(|a| a.0 == "default") {
                    self.close_popup();
                    self.run_action(Action::Note(id, "default".into()));
                } else {
                    self.drop_note(id, 2);
                }
            }
        }
    }

    fn banner_pointer(&mut self, e: &PointerEvent) {
        let Some((o, top)) = &self.banners else { return };
        let (size, top) = (o.size, *top);
        match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } | PointerEventKind::Leave { .. } => {
                let inside = !matches!(e.kind, PointerEventKind::Leave { .. });
                if inside && self.notes.drag(e.position).is_some() {
                    return self.dirty_notes();
                }
                if self.notes.point(size, top, false, inside.then_some(e.position)) {
                    self.dirty_notes();
                    self.plan_banners();
                }
            }
            PointerEventKind::Press { button: 0x110, .. } if self.notes.grab(size, top, false, e.position) => {}
            PointerEventKind::Release { button: 0x110, .. } => {
                if let Some(c) = self.notes.let_go(size, top, false, e.position) {
                    self.note_click(c, e.position);
                }
            }
            PointerEventKind::Press { button: 0x110, .. } => {
                if let Some(c) = self.notes.click(size, top, false, e.position) {
                    self.note_click(c, e.position);
                }
            }
            _ => {}
        }
    }

    /// `again`: the key is being held down.
    fn key(&mut self, code: u32, again: bool) {
        let Some(keys) = &mut self.keys else { return };
        let key = if again { keys.key(code) } else { keys.press(code) };
        if let Some(Modal { popup: Popup::Switcher(s), .. }) = &mut self.modal {
            let key = keys.plain(code);
            // -[ASAppSwitcher bezelIconList:handleKeyboardEvent:], 0x1001284e3
            let id = match s.items.get(s.chosen) { Some((_, _, Action::Open(id))) => id.clone(), _ => String::new() };
            let action = match &key {
                _ if id.is_empty() || again => None,
                Key::Text(t) if t.eq_ignore_ascii_case("h") => {
                    s.hidden = Some(s.chosen);
                    Some(Action::Hide(id))
                }
                Key::Text(t) if t.eq_ignore_ascii_case("q") && s.items.len() > 1 => Some(Action::Quit(id)),
                Key::Up | Key::Down => {
                    self.close_popup();
                    return self.run_action(Action::ShowAll(id));
                }
                _ => None,
            };
            let outcome = s.key(&key, again);
            return match action {
                Some(a) => self.run_action(a),
                None => self.outcome(outcome),
            };
        }
        if self.menu().is_some_and(|m| m.flashing()) {
            return;
        }
        let Some(keys) = &self.keys else { return };
        let Some(m) = &mut self.modal else { return };
        let outcome = match &mut m.popup {
            Popup::Menu(menu) => menu.key(m.overlay.size, &key),
            Popup::Bar(menu, title, titles) => match key {
                Key::Left | Key::Right if !menu.takes(&key) => {
                    let (n, titles) = (titles.count(), titles.clone());
                    let next = if key == Key::Right { (*title + 1) % n } else { (*title + n - 1) % n };
                    return self.open_bar_menu(next, titles, None, None);
                }
                _ => menu.key(m.overlay.size, &key),
            },
            Popup::Spotlight(s) => match keys.plain(code) {
                Key::Text(t) if keys.command && !again && matches!(t.as_str(), "1" | "2" | "3" | "4") => s.choose_mode(t.parse::<usize>().unwrap_or(1) - 1, &self.apps),
                _ => s.key(&key, &self.apps),
            },
            Popup::Alert(a) => a.key(&key),
            Popup::Control(panel) if panel.is_open() => match panel.key(&key) {
                Some(click) => {
                    panel.reveal(m.overlay.size, m.top);
                    return self.in_list(click, (0., 0.));
                }
                // A second one, while the list is still going, closes the panel
                None if key == Key::Escape && !panel.back() => Outcome::Close,
                None if key == Key::Escape => {
                    m._open = None;
                    Outcome::Redraw
                }
                None => Outcome::Nothing,
            },
            Popup::Control(_) | Popup::Center if key == Key::Escape => Outcome::Close,
            _ => Outcome::Nothing,
        };
        self.outcome(outcome);
    }

    /// The button that opened the Dock's menu is still down, so the mouse still belongs to the Dock.
    fn dragged(&mut self, dock: usize, e: &PointerEvent) -> bool {
        if self.docks.all[dock].menu.is_none() {
            return false;
        }
        let size = self.modal.as_ref().map_or((0., 0.), |m| m.overlay.size);
        let (at, now) = (self.on_screen(dock, e.position), Instant::now());
        let Some(menu) = self.menu().filter(|m| m.held.is_some() && !m.flashing()) else { return false };
        let outcome = match e.kind {
            PointerEventKind::Motion { .. } => menu.point(size, at, now),
            PointerEventKind::Release { .. } => {
                let outcome = menu.release(size, at, now);
                if let Some(m) = &self.modal {
                    m.take_keys();
                }
                outcome
            }
            _ => return false,
        };
        self.outcome(outcome);
        true
    }

    fn stop_repeat(&mut self) {
        if let Some((_, t)) = self.repeat.take() {
            self.events.remove(t);
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        if let Some(i) = self.docks.of(surface) {
            self.docks.all[i].waiting = false;
        }
        self.bar_frame(surface);
        for o in self.overlays().filter(|o| o.owns(surface)) {
            o.waiting = false;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &WlOutput) {}
}

impl State {
    fn overlays(&mut self) -> impl Iterator<Item = &mut Overlay> {
        let drag = self.docks.layers();
        let modal = self.modal.iter_mut().flat_map(|m| std::iter::once(&mut m.overlay).chain(m.others.iter_mut()));
        let leaving = self.leaving.iter_mut().map(|l| &mut l.0.overlay);
        modal.chain(leaving).chain(self.banners.iter_mut().map(|b| &mut b.0)).chain(self.hud.iter_mut().map(|h| &mut h.overlay)).chain(self.dim.iter_mut().flat_map(|d| d.sheets.iter_mut())).chain(drag)
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        // Its monitor is gone. Panels open again somewhere else, and so does a Dock (place_docks).
        let surface = layer.wl_surface();
        self.dock_closed(layer);
        self.bar_closed(layer);
        if self.modal.as_ref().is_some_and(|m| m.overlay.owns(surface) || m.others.iter().any(|o| o.owns(surface))) {
            self.close_popup();
        }
        if self.banners.as_ref().is_some_and(|b| b.0.owns(surface)) {
            self.banners = None;
            self.notes.hide_banners();
        }
        if let Some(d) = &mut self.dim {
            d.sheets.retain(|o| !o.owns(surface));
        }
        if self.hud.as_ref().is_some_and(|h| h.overlay.owns(surface)) {
            self.hud = None;
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        let (w, h) = configure.new_size;
        self.dock_configured(layer, (w as i32, h as i32));
        self.bar_configured(layer, (w as i32, h as i32));
        for o in self.overlays().filter(|o| o.owns(layer.wl_surface())) {
            o.size = (w as f64, h as f64);
            o.waiting = false;
            o.dirty = true;
        }
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            if let (Some(p), Some((m, d))) = (&self.pointer, &mut self.cursor) {
                *d = Some(m.get_shape_device(p, qh));
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(qh, ()));
        }
        if let Some((manager, device @ None)) = &mut self.data {
            *device = Some(manager.get_data_device(qh, &seat));
        }
        self.seat = Some(seat);
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Pointer && let Some(p) = self.pointer.take() {
            if let Some(d) = self.cursor.as_mut().and_then(|c| c.1.take()) {
                d.destroy();
            }
            p.release();
            (0..self.docks.all.len()).for_each(|i| self.dock_leaves(i));
        }
        if capability == Capability::Keyboard && let Some(k) = self.keyboard.take() {
            self.stop_repeat();
            k.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for State {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        const LEFT: u32 = 0x110;
        const RIGHT: u32 = 0x111;
        for e in events {
            if let (PointerEventKind::Enter { serial }, Some((_, Some(device)))) = (&e.kind, &self.cursor) {
                device.set_shape(*serial, Shape::Default);
            }
            if self.modal.as_ref().is_some_and(|m| m.overlay.owns(&e.surface) || m.others.iter().any(|o| o.owns(&e.surface))) {
                self.modal_pointer(e);
                continue;
            }
            if self.banners.as_ref().is_some_and(|b| b.0.owns(&e.surface)) {
                self.banner_pointer(e);
                continue;
            }
            if self.bar_pointer(e) {
                continue;
            }
            let Some(i) = self.docks.of(&e.surface) else { continue };
            if self.dragged(i, e) {
                continue;
            }
            match e.kind {
                PointerEventKind::Enter { .. } => self.dock_enters(i, e.position),
                PointerEventKind::Motion { .. } => self.dock_moves(i, e.position),
                PointerEventKind::Leave { .. } => self.dock_leaves(i),
                PointerEventKind::Press { button: LEFT, .. } => self.dock_presses(i, e.position),
                PointerEventKind::Press { button: RIGHT, .. } => {
                    if let Some(t) = self.docks.all[i].tile_at(e.position) {
                        self.open_tile_menu(i, t, Instant::now(), e.position);
                    }
                }
                PointerEventKind::Release { button: LEFT, .. } => self.dock_releases(i, e.position),
                _ => {}
            }
        }
    }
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
                let Some(k) = &mut state.keys else { return };
                k.modifiers(mods_depressed, mods_latched, mods_locked, group);
                if !k.command && let Some(Modal { popup: Popup::Switcher(s), .. }) = &state.modal && s.held {
                    let o = s.choose();
                    state.outcome(o);
                }
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(pressed), .. } => {
                if pressed == wl_keyboard::KeyState::Pressed {
                    state.stop_repeat();
                    state.key(key, false);
                    if state.modal.is_some() && state.repeat_rate.1 > 0 && state.keys.as_ref().is_some_and(|k| k.repeats(key)) {
                        let token = state.events.insert_source(Timer::from_duration(Duration::from_millis(state.repeat_rate.0)), move |_, _, state| {
                            // The timer ends itself: key() may close the popup, which would remove it a second time.
                            let Some((code, token)) = state.repeat.take() else { return TimeoutAction::Drop };
                            state.key(code, true);
                            if state.modal.is_none() {
                                return TimeoutAction::Drop;
                            }
                            state.repeat = Some((code, token));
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

impl Dispatch<Manager, ()> for State {
    fn event(state: &mut Self, _: &Manager, event: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let manager::Event::Toplevel { toplevel } = event {
            state.windows.push(Window { handle: toplevel, app: String::new(), class: String::new(), title: String::new(), active: false, last_active: 0 });
        }
    }
    event_created_child!(State, Manager, [manager::EVT_TOPLEVEL_OPCODE => (Handle, ())]);
}

impl Dispatch<Handle, ()> for State {
    fn event(state: &mut Self, handle: &Handle, event: handle::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(i) = state.windows.iter().position(|w| w.handle == *handle) else { return };
        match event {
            handle::Event::AppId { app_id } if bar::asks(&app_id) => {}
            handle::Event::AppId { app_id } => {
                state.look_for_new();
                state.windows[i].app = apps::find(&state.apps, &app_id).id;
                state.windows[i].class = app_id;
            }
            handle::Event::Title { title } => state.windows[i].title = title,
            handle::Event::State { state: flags } => {
                let active = flags.chunks_exact(4).any(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) == handle::State::Activated as u32);
                if active && !state.windows[i].active {
                    state.counter += 1;
                    state.windows[i].last_active = state.counter;
                }
                state.windows[i].active = active;
            }
            handle::Event::Done => {
                // Hyprland may not have listed the window yet when its name came, so its process was not known
                if state.windows[i].app == state.windows[i].class {
                    games::retry(&state.windows[i].class);
                    state.windows[i].app = apps::find(&state.apps, &state.windows[i].class).id;
                }
                state.arrange()
            }
            handle::Event::Closed => {
                state.windows.remove(i).handle.destroy();
                state.arrange();
                let State { modal, windows, .. } = state;
                if let Some(Modal { popup: Popup::Switcher(s), overlay, .. }) = modal {
                    s.keep(|id| windows.iter().any(|w| w.app == id));
                    overlay.dirty = true;
                }
            }
            _ => {}
        }
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.gfx.shm
    }
}
impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.place_docks();
        self.place_bars();
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.place_bars(); // another scale
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        self.docks.unplugged(&output);
        self.place_docks();
        self.bars.unplugged(&output);
    }
}
impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(State);
delegate_subcompositor!(State);
delegate_output!(State);
delegate_shm!(State);
delegate_seat!(State);
delegate_pointer!(State);
delegate_layer!(State);
delegate_registry!(State);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: ZwpIdleInhibitManagerV1);
delegate_noop!(State: ZwpIdleInhibitorV1);
delegate_noop!(State: WpViewport);

#[cfg(test)]
mod tests {
    #[test]
    fn the_panels_know_what_shortcuts_send() {
        assert!(super::shortcuts::messages().count() > 10);
        for m in super::shortcuts::messages() {
            assert!(super::known(m), "{m}");
        }
    }
}
