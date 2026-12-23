//! What apps of GTK and Qt have to know to fit in: light or dark, the accent colour, font, pointer and the side of the window's buttons.
//! Only in our own session, whose settings are in a file of their own (../../session/dconf): GNOME and others find theirs as they were.
use crate::{hypr, settings};
use std::{collections::HashMap, process::{Command, Stdio}, sync::Mutex};

/// GNOME has nine colours to choose from; these are the nearest to the Mac's.
fn accent(ours: &str) -> &'static str {
    match ours { "purple" => "purple", "pink" => "pink", "red" => "red", "orange" => "orange", "yellow" => "yellow", "green" => "green", "graphite" => "slate", _ => "blue" }
}
fn wanted(dark: bool, bars: bool, ours: &str) -> Vec<(&'static str, &'static str, String)> {
    const FACE: &str = "org.gnome.desktop.interface";
    // Under the names that other apps find them by: the package links both to where the import puts them
    let there = |place: &str| std::path::Path::new(place).exists();
    let font = if there("/usr/share/fonts/liquidnix/SFNS.ttf") { "System Font 9.75" } else { "Inter 9.75" };
    let icons = if !there("/usr/share/icons/macos/index.theme") { "Adwaita" } else if dark { "macos-dark" } else { "macos" };
    vec![
        // GTK 3. Its own dark look has no name that can be set ("Adwaita-dark" is light without a package), so two of ours do nothing but take one of its two
        (FACE, "gtk-theme", if dark { "LiquidNix-dark" } else { "LiquidNix" }.into()),
        (FACE, "accent-color", accent(ours).into()),
        // The Mac's system font has 13 points, which are pixels at scale 1: 9.75 points of 96 to an inch
        (FACE, "font-name", font.into()),
        (FACE, "document-font-name", font.into()),
        (FACE, "icon-theme", icons.into()),
        // Our title bar has the buttons. Without it the app shows its own, on the Mac's side
        ("org.gnome.desktop.wm.preferences", "button-layout", if bars { ":" } else { "close,minimize,maximize:" }.into()),
        // xdg-desktop-portal-gtk tells everyone who asks, also Firefox, Chromium and Qt. Last, when the rest is there.
        // Not "default" for light: that means no wish, and apps that like it dark stay dark
        (FACE, "color-scheme", if dark { "prefer-dark" } else { "prefer-light" }.into()),
    ]
}
/// Everything that isn't so yet.
pub fn apply() {
    // Without the file of our session the only settings there are would be everybody's
    if !settings::session() || !profile().contains("liquidnix") || !std::path::Path::new(&profile()).is_file() {
        return;
    }
    static LAST: Mutex<Option<HashMap<&str, String>>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    let last = last.get_or_insert_default();
    // Not what the plugin says: at the start of the session it doesn't know our settings yet
    let on = |key| settings::get(key).as_bool().unwrap_or(true); // as in liquidnix.lua
    let bars = on("window.titlebars") && hypr::request("plugin list").is_some_and(|l| l.contains("liquidnix"));
    for (schema, key, value) in wanted(on("look.dark"), bars, &settings::text("look.accent")) {
        if last.get(key) == Some(&value) {
            continue;
        }
        // The profile is named here too: without it this would change the settings of every desktop
        let done = Command::new("gsettings").args(["set", schema, key, &value]).env("DCONF_PROFILE", profile()).stdin(Stdio::null()).stdout(Stdio::null()).status();
        if done.is_ok_and(|s| s.success()) {
            last.insert(key, value);
        } else {
            eprintln!("liquidnix-shell: apps can't be told: {key}");
        }
    }
}
fn profile() -> String {
    std::env::var("DCONF_PROFILE").unwrap_or("/usr/share/liquidnix/session/dconf".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_accent_has_a_near_one() {
        let of = |name| wanted(true, true, name).into_iter().find(|w| w.1 == "accent-color").unwrap().2;
        assert_eq!((of("graphite").as_str(), of("green").as_str(), of("blue").as_str()), ("slate", "green", "blue"));
        assert_eq!(wanted(false, true, "blue").last().unwrap().2, "prefer-light");
    }
}
