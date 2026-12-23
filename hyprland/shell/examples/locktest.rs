//! Test tool: liquidnix-lock with the PAM services of a given folder. Only runs in the test's own Hyprland (test/nest.sh), so it can never be a way around a password.
//! locktest PAM_FOLDER [--immediate]
#[path = "../src/assets.rs"]
mod assets;
#[path = "../src/draw.rs"]
#[allow(dead_code)]
mod draw;
#[path = "../src/font.rs"]
mod font;
#[path = "../src/keys.rs"]
#[allow(dead_code)]
mod keys;
#[path = "../src/lock/auth.rs"]
mod auth;
#[path = "../src/secret.rs"]
mod secret;
#[path = "../src/lock/scene.rs"]
mod scene;
#[path = "../src/lock/session.rs"]
mod session;

mod apps {
    pub fn data_home() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
    }
}

fn main() -> std::process::ExitCode {
    let nested = std::env::var("XDG_RUNTIME_DIR").is_ok_and(|d| d.starts_with("/tmp/mui"));
    let given: Vec<String> = std::env::args().skip(1).collect();
    if !nested || given.is_empty() {
        eprintln!("locktest: only for test/lock.sh");
        return 2.into();
    }
    session::run(&given[0], given.len() > 1)
}
