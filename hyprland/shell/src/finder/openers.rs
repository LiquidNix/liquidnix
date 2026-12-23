//! Open With: the apps for a kind of file, as the desktop's own settings have them (`gio mime`). Laid out as macOS does it:
//! the default one, a line, the others by name, each with its icon.
use crate::apps;
use std::{path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex}, time::{Duration, Instant}};

pub struct Opener {
    pub name: String,
    pub icon: String,
    /// Its desktop file.
    pub file: PathBuf,
    /// It is the one that opens the file with a double click.
    pub first: bool,
}
pub type Openers = Arc<[Opener]>;

/// Kept for a moment, so a menu opened twice is there at once and a new app is not missed for long.
pub fn of(mime: &str) -> Openers {
    static LAST: Mutex<Option<(Instant, String, Openers)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if let Some((at, m, all)) = &*last && m == mime && at.elapsed() < Duration::from_secs(20) {
        return all.clone();
    }
    let text = Command::new("gio").args(["mime", mime]).env("LC_ALL", "C").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let apps = apps::load_apps();
    let mut all: Vec<_> = ids(&text).into_iter().filter_map(|(id, first)| {
        let app = apps.iter().find(|a| a.id == id.trim_end_matches(".desktop"))?;
        Some(Opener { name: app.name.clone(), icon: app.icon.clone(), file: app.file.clone(), first })
    }).collect();
    all.sort_by_key(|o| (!o.first, o.name.to_lowercase()));
    let all: Openers = all.into();
    *last = Some((Instant::now(), mime.into(), all.clone()));
    all
}

/// From what `gio mime` prints: each desktop file once, and whether it is the default.
fn ids(text: &str) -> Vec<(String, bool)> {
    let first = text.lines().find(|l| l.starts_with("Default application")).and_then(|l| l.rsplit_once(": ")).map(|l| l.1.trim().to_string());
    let mut all: Vec<(String, bool)> = first.into_iter().map(|f| (f, true)).collect();
    for id in text.lines().filter(|l| l.starts_with([' ', '\t'])).map(str::trim).filter(|l| l.ends_with(".desktop")) {
        if !all.iter().any(|a| a.0 == id) {
            all.push((id.into(), false));
        }
    }
    all
}

/// Opens the files with it, and says whether it started.
pub fn open(app: &Path, files: &[PathBuf]) -> bool {
    let done = Command::new("gio").arg("launch").arg(app).args(files).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    done.is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_gio_prints() {
        let text = "Default application for “text/plain”: b.desktop\nRegistered applications:\n\ta.desktop\n\tb.desktop\nRecommended applications:\n\ta.desktop\n";
        assert_eq!(super::ids(text), [("b.desktop".into(), true), ("a.desktop".into(), false)]);
        assert_eq!(super::ids("No default applications for “x/y”\n"), []);
    }
}
