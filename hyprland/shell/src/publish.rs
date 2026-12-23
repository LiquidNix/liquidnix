//! What the login screen may know about someone before they log in: the wallpaper, the picture, the screens and the lock screen's settings
//! (../../login/tmpfiles.conf makes the folder; login/people.rs reads it). Pictures are plain pixels, so that nobody's files are decoded there.
use crate::{hypr, scene::{self, Picture}, settings};
use serde_json::{Value, json};
use std::{fs, io::{self, Write}, os::unix::fs::{DirBuilderExt, OpenOptionsExt}, path::{Path, PathBuf}, sync::Mutex};

fn folder() -> Option<PathBuf> {
    let all = PathBuf::from(std::env::var("LIQUIDNIX_LOGIN_LOOKS").unwrap_or("/var/lib/liquidnix/login".into()));
    let me = std::env::var("USER").ok().filter(|u| !u.is_empty() && !u.contains('/') && !u.starts_with('.'))?;
    if !all.is_dir() {
        return None; // our login screen is not installed
    }
    let mine = all.join(me);
    if !mine.is_dir() {
        fs::DirBuilder::new().mode(0o755).create(&mine).ok()?;
    }
    Some(mine)
}
fn write(folder: &Path, name: &str, parts: &[&[u8]]) -> io::Result<()> {
    let new = folder.join(format!(".{name}"));
    let _ = fs::remove_file(&new);
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&new)?;
    parts.iter().try_for_each(|p| f.write_all(p))?;
    fs::rename(new, folder.join(name))
}
fn picture(folder: &Path, name: &str, p: &Picture) -> io::Result<()> {
    let px: Vec<u8> = p.px.iter().flat_map(|c| c.map(|v| (v.clamp(0., 1.) * 255. + 0.5) as u8)).collect();
    write(folder, name, &[b"LNX1", &(p.w as u32).to_le_bytes(), &(p.h as u32).to_le_bytes(), &px])
}
/// As ../../login/greeter.lua reads it.
fn screens(all: &Value) -> String {
    let line = |m: &Value| -> Option<String> {
        let n = |k: &str| m[k].as_f64();
        (m["disabled"] != true).then_some(())?;
        Some(format!("{} {}x{}@{:.2} {}x{} {:.2} {}\n", m["name"].as_str()?, n("width")?, n("height")?, n("refreshRate")?, n("x")?, n("y")?, n("scale")?, n("transform")?))
    };
    all.as_array().into_iter().flatten().filter_map(line).collect()
}

/// Everything that has changed since the last time. `wall`: what is on the first screen.
pub fn look(wall: Option<&Path>) {
    static LAST: Mutex<(Option<PathBuf>, String, String)> = Mutex::new((None, String::new(), String::new()));
    let mut last = LAST.lock().unwrap();
    let Some(folder) = folder() else { return };
    let monitors = hypr::json("monitors");
    let mut done = || -> io::Result<()> {
        let list = screens(&monitors);
        if list != last.1 && !list.is_empty() {
            write(&folder, "screens", &[list.as_bytes()])?;
            last.1 = list;
        }
        let wishes = json!({"lock.message": settings::text("lock.message"), "lock.clock": settings::on("lock.clock")}).to_string();
        if wishes != last.2 {
            write(&folder, "look.json", &[wishes.as_bytes()])?;
            last.2 = wishes;
            if let Some(p) = face().and_then(|f| scene::load(&f, 216, 216)) {
                picture(&folder, "picture", &p)?;
            }
        }
        if let Some(wall) = wall && last.0.as_deref() != Some(wall) {
            let m = &monitors[0];
            let side = |k: &str| m[k].as_u64().unwrap_or(0) as usize;
            let (w, h) = if m["transform"].as_u64().unwrap_or(0) % 2 == 1 { (side("height"), side("width")) } else { (side("width"), side("height")) };
            if (1..=8192).contains(&w) && (1..=8192).contains(&h) && let Some(p) = scene::load(wall, w, h) {
                picture(&folder, "wallpaper", &p)?;
                last.0 = Some(wall.into());
            }
        }
        Ok(())
    };
    if let Err(e) = done() {
        eprintln!("liquidnix-shell: for the login screen: {e}");
    }
}
/// The person's own picture. Without one the login screen chooses, as the lock screen does.
fn face() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    let user = std::env::var("USER").unwrap_or_default();
    [home.join(".face"), home.join(".face.icon"), Path::new("/var/lib/AccountsService/icons").join(user)].into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_as_words() {
        let all = json!([{"name": "DP-1", "width": 2560, "height": 1440, "refreshRate": 59.95, "x": -10, "y": 0, "scale": 1.25, "transform": 1}, {"name": "off", "disabled": true}]);
        assert_eq!(screens(&all), "DP-1 2560x1440@59.95 -10x0 1.25 1\n");
    }
}
