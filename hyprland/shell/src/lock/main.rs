//! liquidnix-lock: macOS's lock screen.
//!   liquidnix-lock [--immediate]        --immediate: without the fade, for example before the computer sleeps
//! Ends with 0 after the right password, and with 1 if it could not lock.
#[path = "../assets.rs"]
mod assets;
#[path = "../draw.rs"]
#[allow(dead_code)]
mod draw;
#[path = "../font.rs"]
mod font;
#[path = "../keys.rs"]
#[allow(dead_code)]
mod keys;
#[path = "../secret.rs"]
mod secret;
mod auth;
mod scene;
mod session;

mod apps {
    pub fn data_home() -> std::path::PathBuf {
        let home = || std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share");
        std::env::var("XDG_DATA_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(home, Into::into)
    }
}

fn main() -> std::process::ExitCode {
    let given: Vec<String> = std::env::args().skip(1).collect();
    if given.iter().any(|a| a != "--immediate") {
        eprintln!("usage: liquidnix-lock [--immediate]");
        return 2.into();
    }
    session::run("/etc/pam.d", !given.is_empty())
}
