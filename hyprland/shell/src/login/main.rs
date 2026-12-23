//! liquidnix-login: the login screen for greetd, made of the same parts as the lock screen. It is a layer surface in a Hyprland of its own
//! (../../../login/greeter.lua). It never sees whether a password is right: greetd asks PAM and says so.
//! Ends with 0 once greetd starts the session.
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
#[path = "../lock/scene.rs"]
#[allow(dead_code)]
mod scene;
mod face;
mod greetd;
mod people;
mod window;

mod apps {
    /// Nobody is logged in yet, so nothing comes from a home folder.
    pub fn data_home() -> std::path::PathBuf {
        std::env::var("XDG_DATA_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(|| "/usr/share/liquidnix".into(), Into::into)
    }
}

fn main() -> std::process::ExitCode {
    if std::env::args().len() > 1 {
        eprintln!("usage: liquidnix-login        started by greetd");
        return 2.into();
    }
    let Ok(socket) = std::env::var("GREETD_SOCK") else {
        eprintln!("liquidnix-login: there is no GREETD_SOCK: only greetd can start this");
        return 1.into();
    };
    match window::run(socket) {
        Ok(true) => 0.into(),
        Ok(false) => 1.into(),
        Err(e) => {
            eprintln!("liquidnix-login: {e}");
            1.into()
        }
    }
}
