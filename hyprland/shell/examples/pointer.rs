//! Test tool: a virtual mouse and keyboard. `pointer WIDTH HEIGHT STEP ...`
//! Steps: move:X,Y  click  rclick  down  up  rdown  rup  scroll:N  glide:X0,X1,Y,MS  wait:MS  type:TEXT  key:NAME  hold:CODE  let:CODE  run:COMMAND
//! LAYOUT=be: the keyboard's layout. `type` always presses the keys where an American keyboard has them.
use std::{env, error::Error, fs::File, io::Write, os::fd::AsFd, process::Command, thread::sleep, time::Duration};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, globals::{GlobalListContents, registry_queue_init}, protocol::{wl_pointer, wl_registry, wl_seat::WlSeat}};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1};

struct State;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ignore WlSeat);

const KEYMAP: &str = "xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" }; xkb_types { include \"complete\" }; xkb_compat { include \"complete\" }; xkb_symbols { include \"pc+us+inet(evdev)\" }; };\0";

/// Linux key code of a character on a US keyboard, unshifted.
fn code(c: char) -> Option<u32> {
    let rows = [(2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'"), (44, "zxcvbnm,./"), (57, " ")];
    rows.iter().find_map(|(start, keys)| keys.find(c).map(|i| start + i as u32))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let (w, h): (u32, u32) = (args[0].parse()?, args[1].parse()?);
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&queue.handle(), 1..=2, ())?;
    let pointer = manager.create_virtual_pointer(None, &queue.handle(), ());
    let seat: WlSeat = globals.bind(&queue.handle(), 1..=7, ())?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&queue.handle(), 1..=1, ())?;
    let keyboard = keyboards.create_virtual_keyboard(&seat, &queue.handle(), ());
    let keymap = KEYMAP.replace("+us+", &format!("+{}+", env::var("LAYOUT").unwrap_or("us".into())));
    let path = env::temp_dir().join(format!("keymap-{}", std::process::id()));
    File::create(&path)?.write_all(keymap.as_bytes())?;
    keyboard.keymap(1, File::open(&path)?.as_fd(), keymap.len() as u32);
    queue.roundtrip(&mut State)?;
    std::fs::remove_file(&path)?;
    let mut held = 0;
    let mut press = |queue: &mut wayland_client::EventQueue<State>, code: u32, down: bool| {
        keyboard.key(0, code, down as u32);
        let modifier = match code { 29 => 4, 56 => 8, 42 => 1, 125 | 126 => 64, _ => return queue.roundtrip(&mut State) };
        if down { held |= modifier } else { held &= !modifier }
        keyboard.modifiers(held, 0, 0, 0);
        queue.roundtrip(&mut State)
    };
    let mut time = 0;
    let mut go = |queue: &mut wayland_client::EventQueue<State>, x: u32, y: u32| {
        time += 5;
        pointer.motion_absolute(time, x, y, w, h);
        pointer.frame();
        queue.roundtrip(&mut State)
    };
    go(&mut queue, 1, h / 2)?; // not at the top, where a pointer brings the menu bar
    sleep(Duration::from_millis(100)); // the Dock first has to see that there is a pointer
    for a in &args[2..] {
        let (what, rest) = a.split_once(':').unwrap_or((a, ""));
        let n: Vec<u32> = rest.split(',').filter_map(|v| v.parse().ok()).collect();
        match what {
            "move" => drop(go(&mut queue, n[0], n[1])?),
            "glide" => {
                let steps = n[3] / 5;
                for i in 0..=steps {
                    go(&mut queue, (n[0] as f64 + (n[1] as f64 - n[0] as f64) * i as f64 / steps as f64) as u32, n[2])?;
                    sleep(Duration::from_millis(5));
                }
            }
            "wait" => sleep(Duration::from_millis(n[0] as u64)),
            "click" | "rclick" | "mclick" => {
                let button = match what { "click" => 0x110, "rclick" => 0x111, _ => 0x112 };
                for state in [wl_pointer::ButtonState::Pressed, wl_pointer::ButtonState::Released] {
                    pointer.button(0, button, state);
                    pointer.frame();
                    queue.roundtrip(&mut State)?;
                    sleep(Duration::from_millis(30));
                }
            }
            "rdown" | "rup" => {
                pointer.button(0, 0x111, if what == "rdown" { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released });
                pointer.frame();
                queue.roundtrip(&mut State)?;
            }
            "down" | "up" => {
                pointer.button(0, 0x110, if what == "down" { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released });
                pointer.frame();
                queue.roundtrip(&mut State)?;
            }
            "scroll" => {
                // One notch of 15 after the other, as a wheel does: Hyprland collects events of any other size and passes on 0 at first
                let n: i32 = rest.parse()?; // up if it is negative
                for _ in 0..n.abs() / 15 {
                    pointer.axis_discrete(0, wl_pointer::Axis::VerticalScroll, 15. * n.signum() as f64, n.signum());
                    pointer.axis_source(wl_pointer::AxisSource::Wheel);
                    pointer.frame();
                }
                queue.roundtrip(&mut State)?;
            }
            "type" | "key" => {
                let named = [("Escape", 1), ("Return", 28), ("Space", 57), ("Backspace", 14), ("Tab", 15), ("Up", 103), ("Down", 108), ("Left", 105), ("Right", 106)];
                let codes: Vec<u32> = if what == "key" { named.iter().filter(|k| k.0 == rest).map(|k| k.1).collect() } else { rest.chars().filter_map(code).collect() };
                for c in codes {
                    press(&mut queue, c, true)?;
                    press(&mut queue, c, false)?;
                    sleep(Duration::from_millis(20));
                }
            }
            "hold" | "let" => drop(press(&mut queue, n[0], what == "hold")?),
            "run" => drop(Command::new("sh").args(["-c", rest]).status()?),
            _ => return Err(format!("unknown step {a}").into()),
        }
    }
    Ok(())
}
