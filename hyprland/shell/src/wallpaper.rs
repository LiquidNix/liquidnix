//! The picture behind everything, from our own setting. `awww` draws it. The lock screen asks awww what it shows, so both are the same.
use crate::{draw, hypr, settings};
use cairo::{Context, LinearGradient};
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Mutex, time::Duration};

/// WallpaperAgent, 0x1000b6079: the opacity of the old picture goes to 0 in 2 s, kCAMediaTimingFunctionEaseOut.
const FADE: [&str; 8] = ["--transition-type", "fade", "--transition-duration", "2", "--transition-bezier", "0,0,.58,1", "--transition-fps", "60"];

/// The one for this monitor: its own, that for all, the Mac's, or one drawn by us. In the dark look the dark one beside it, "NAME (dark).jpg".
pub fn chosen(monitor: &str, dark: bool) -> Option<PathBuf> {
    let own = settings::text("wallpaper.monitors").lines().find_map(|l| l.split_once('=').filter(|(m, _)| *m == monitor).map(|(_, p)| p.to_string()));
    let all = Some(settings::text("wallpaper.picture"));
    let macs = crate::assets::path("wallpapers/Tahoe.jpg");
    let picture = [own, all].into_iter().flatten().filter(|p| !p.is_empty()).map(PathBuf::from).chain([macs]).find(|p| p.is_file()).or_else(drawn)?;
    Some(if dark { dark_one(&picture).unwrap_or(picture) } else { picture })
}
fn dark_one(p: &Path) -> Option<PathBuf> {
    let name = format!("{} (dark).{}", p.file_stem()?.to_str()?, p.extension()?.to_str()?);
    Some(p.with_file_name(name)).filter(|p| p.is_file())
}

/// Without Apple's files: soft waves of blue, drawn once.
fn drawn() -> Option<PathBuf> {
    let to = std::env::var("XDG_CACHE_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(|| std::env::home_dir().unwrap_or_default().join(".cache"), PathBuf::from).join("liquidnix/wallpaper.png");
    if !to.is_file() {
        paint(&to).inspect_err(|e| eprintln!("liquidnix-shell: wallpaper: {e}")).ok()?;
    }
    Some(to)
}
fn paint(to: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (3840., 2160.);
    let image = draw::canvas(w, h, 1.)?;
    let c = Context::new(&image)?;
    let sky = LinearGradient::new(0., 0., w * 0.3, h);
    for (at, (r, g, b)) in [(0., (0.56, 0.78, 0.97)), (0.5, (0.27, 0.55, 0.93)), (1., (0.10, 0.22, 0.62))] {
        sky.add_color_stop_rgb(at, r, g, b);
    }
    c.set_source(&sky)?;
    c.paint()?;
    for i in 0..7 {
        let n = i as f64;
        let y = h * (0.30 + n * 0.10);
        c.move_to(0., y);
        c.curve_to(w * 0.25, y - h * (0.22 - n * 0.02), w * (0.45 + n * 0.03), y + h * 0.24, w, y - h * (0.10 + n * 0.015));
        c.line_to(w, h);
        c.line_to(0., h);
        c.close_path();
        let wave = LinearGradient::new(0., y - h * 0.15, w * 0.2, h);
        wave.add_color_stop_rgba(0., 0.75 - n * 0.08, 0.90 - n * 0.09, 1., 0.34);
        wave.add_color_stop_rgba(0.6, 0.12, 0.30, 0.80, 0.18);
        wave.add_color_stop_rgba(1., 0.05, 0.12, 0.45, 0.30);
        c.set_source(&wave)?;
        c.fill()?;
    }
    drop(c);
    fs::create_dir_all(to.parent().ok_or("no folder")?)?;
    // Never half a file: awww may read it at any time
    let new = to.with_extension("new");
    image.write_to_png(&mut fs::File::create(&new)?)?;
    Ok(fs::rename(new, to)?)
}

/// A link to what is shown, for those who are there before the shell: the plugin's first picture (../plugin/FirstPicture.cpp) and the login screen.
fn remember(picture: &Path) -> std::io::Result<()> {
    let state = std::env::var("XDG_STATE_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(|| std::env::home_dir().unwrap_or_default().join(".local/state"), PathBuf::from).join("liquidnix");
    fs::create_dir_all(&state)?;
    let new = state.join("wallpaper.new");
    let _ = fs::remove_file(&new);
    std::os::unix::fs::symlink(picture, &new)?;
    fs::rename(new, state.join("wallpaper"))
}

/// Gives each monitor its picture, where it isn't there yet. `first`: at the start of the session, without the fade.
pub fn apply(first: bool) {
    // One after the other, and what changes meanwhile is seen by the next one
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let query = || Command::new("awww").arg("query").stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    let tries = if first { 50 } else { 1 };
    let Some(shown) = (0..tries).find_map(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        query()
    }) else { return };
    let dark = hypr::monitor(None).look.dark;
    let fit = settings::text("wallpaper.fit");
    static LAST: Mutex<String> = Mutex::new(String::new());
    let refit = std::mem::replace(&mut *LAST.lock().unwrap(), fit.clone()) != fit && !first;
    let monitors = hypr::json("monitors");
    let names: Vec<&str> = monitors.as_array().into_iter().flatten().filter_map(|m| m["name"].as_str()).collect();
    let mut for_login = None;
    let first_monitor = names.first().copied().unwrap_or_default();
    for m in names {
        let Some(picture) = chosen(m, dark) else { continue };
        let now = shown.lines().find(|l| l.trim_start_matches([':', ' ']).starts_with(&format!("{m}:"))).and_then(|l| l.split_once("image: "));
        if m == first_monitor {
            if let Err(e) = remember(&picture) {
                eprintln!("liquidnix-shell: wallpaper: {e}");
            }
            for_login = Some(picture.clone());
        }
        if !refit && now.is_some_and(|n| Path::new(n.1.trim()) == picture) {
            continue;
        }
        let resize = match fit.as_str() { "center" => "no", "fit" => "fit", "stretch" => "stretch", _ => "crop" };
        let mut call = Command::new("awww");
        call.args(["img", "-o", m, "--resize", resize]);
        if first { call.args(["--transition-type", "none"]) } else { call.args(FADE) };
        if !call.arg(&picture).stdin(Stdio::null()).stdout(Stdio::null()).status().is_ok_and(|s| s.success()) {
            eprintln!("liquidnix-shell: wallpaper: awww can't show {}", picture.display());
        }
    }
    crate::publish::look(for_login.as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark() {
        let dir = std::env::temp_dir().join(format!("liquidnix-wall-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for n in ["A.jpg", "A (dark).jpg", "B.png"] {
            fs::write(dir.join(n), "").unwrap();
        }
        assert_eq!(dark_one(&dir.join("A.jpg")), Some(dir.join("A (dark).jpg")));
        assert_eq!(dark_one(&dir.join("B.png")), None);
        paint(&dir.join("own.png")).unwrap();
        assert!(fs::metadata(dir.join("own.png")).unwrap().len() > 10_000);
        fs::remove_dir_all(dir).unwrap();
    }
}
