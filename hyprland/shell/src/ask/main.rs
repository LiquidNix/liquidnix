//! liquidnix-ask: the windows of macOS that ask for something while a device is being connected. The panels start it, one for each question.
//!   liquidnix-ask wifi NAME         joins a Wi-Fi network; asks for the password if it needs one
//!   liquidnix-ask wifi NAME -       the same without a window: the password is the first line of the standard input
//!   liquidnix-ask pair ADDRESS      pairs a Bluetooth device, with the code if there is one, and connects it
//!   liquidnix-ask unlock DEVICE     opens an encrypted disk (an object of UDisks) and mounts it
//!   liquidnix-ask stopped TITLE TEXT ICON   an app doesn't let the session end: succeeds with "Try Again"
//!   liquidnix-ask force-quit                the list of apps to end at once
//! It speaks with NetworkManager, BlueZ and UDisks itself, so what is typed never leaves it in another way.
#[path = "../assets.rs"]
mod assets;
#[path = "../controls.rs"]
#[allow(dead_code)]
mod controls;
#[path = "../draw.rs"]
#[allow(dead_code)]
mod draw;
#[path = "../field.rs"]
mod field;
#[path = "../font.rs"]
#[allow(dead_code)]
mod font;
#[path = "../games.rs"]
mod games;
#[path = "../hypr.rs"]
#[allow(dead_code)]
mod hypr;
#[path = "../keys.rs"]
#[allow(dead_code)]
mod keys;
#[path = "../settings.rs"]
#[allow(dead_code)]
mod settings;
#[path = "../symbols.rs"]
#[allow(dead_code)]
mod symbols;
#[path = "../window.rs"]
mod window;
mod bluetooth;
mod dialog;
mod disk;
mod force_quit;
mod wifi;

#[path = "../apps.rs"]
#[allow(dead_code)]
mod apps;

use dialog::{Answer, Dialog, Kind, Message};
use std::{error::Error, sync::mpsc};

fn main() {
    apps::take_over();
    let words: Vec<String> = std::env::args().skip(1).collect();
    let done = match &words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["wifi", name] => wifi(name),
        ["wifi", name, "-"] => join(name),
        ["pair", address] => bluetooth::pair(address),
        ["unlock", device] => disk::unlock(device),
        ["stopped", title, text, icon] => stopped(title, text, icon),
        ["force-quit"] => force_quit(),
        _ => {
            println!("liquidnix-ask wifi NAME [-] | pair ADDRESS | unlock DEVICE | stopped TITLE TEXT ICON | force-quit");
            Ok(())
        }
    };
    if let Err(e) = done {
        eprintln!("liquidnix-ask: {e}");
        std::process::exit(1);
    }
}

/// Shows a window; `work` runs beside it with the answers.
fn show(kind: Kind, work: impl FnOnce(mpsc::Receiver<Answer>, calloop::channel::Sender<Message>) + Send + 'static) -> Result<(), Box<dyn Error>> {
    window::run("liquidnix-ask", dialog::title(&kind), |look, to| {
        let (answers, receiver) = mpsc::channel();
        std::thread::spawn(move || work(receiver, to));
        Dialog::new(kind, look, answers)
    })
}

fn wifi(name: &str) -> Result<(), Box<dyn Error>> {
    let Some(wifi) = wifi::Wifi::find(name)? else { return show(wifi::failed(name), |answers, _| _ = answers.recv()) };
    if wifi.safety == wifi::Safety::Enterprise && !wifi.known() {
        // Names, certificates and so on: NetworkManager's own window has all of that
        return Ok(std::process::Command::new("nm-connection-editor").arg("--create").arg("--type=802-11-wireless").spawn().map(|_| ())?);
    }
    let question = wifi.question();
    let mut wrong = None;
    if wifi.known() || question.is_none() {
        match wifi.join(None) {
            Ok(()) => return Ok(()),
            Err(wifi::Trouble::Password) if question.is_some() => wrong = Some("Invalid password."),
            Err(_) => return show(wifi::failed(name), |answers, _| _ = answers.recv()),
        }
    }
    let Some(question) = question else { return Ok(()) };
    show(question, move |answers, to| {
        if let Some(text) = wrong {
            let _ = to.send(Message::Wrong(text.into()));
        }
        wifi::ask(&wifi, answers, to);
    })
}

fn join(name: &str) -> Result<(), Box<dyn Error>> {
    let wifi = wifi::Wifi::find(name)?.ok_or("there is no such network in reach")?;
    let mut password = String::new();
    if wifi.question().is_some() {
        std::io::stdin().read_line(&mut password)?;
    }
    let password = password.trim_end_matches('\n');
    wifi.join(Some(password).filter(|p| !p.is_empty())).map_err(|t| match t {
        wifi::Trouble::Password => "the password is wrong".into(),
        wifi::Trouble::Other(t) => t.into(),
    })
}

fn stopped(title: &str, text: &str, icon: &str) -> Result<(), Box<dyn Error>> {
    show(Kind::Stopped { title: title.into(), text: text.into(), icon: icon.into() }, |answers, _| {
        if let Ok(Answer::Yes { .. }) = answers.recv() {
            std::process::exit(0);
        }
    })?;
    std::process::exit(1)
}

fn force_quit() -> Result<(), Box<dyn Error>> {
    let open = hypr::json("clients");
    if let Some(c) = open.as_array().and_then(|a| a.iter().find(|c| c["class"] == "liquidnix-ask" && c["title"] == force_quit::TITLE)) {
        hypr::focus(&hypr::Client { address: c["address"].as_str().unwrap_or_default().into(), class: String::new(), pid: 0, title: String::new(), hidden: false, minimized: false });
        return Ok(());
    }
    window::run("liquidnix-ask", force_quit::TITLE, |look, _| force_quit::ForceQuit::new(look))
}
