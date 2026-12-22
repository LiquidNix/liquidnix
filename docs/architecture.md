# Architecture

This is the plan for the repository. None of these parts are in it yet, though most of them exist and run.

| Part | What it does | Written in |
|---|---|---|
| Compositor plugin | glass, title bars, shadows and window animations, inside Hyprland | C++ |
| Shell | Dock, menus, Spotlight, Control Center, notifications, lock screen | Rust |
| Settings | the settings window | Rust |
| Look | the measured sizes, colours and curves that all of the above share | Rust |
| Import | reads the macOS installer and makes our files from it | not started |
| Session | the entry on the login screen, and the script that installs and removes everything | not started |

## Decisions, and what they cost

**Hyprland, with a plugin.** The glass has to know what's behind a window while the frame is being drawn, and only the compositor knows that. The price is that a plugin fits exactly one version of Hyprland. It'll be built on your computer and built again after an update. If that fails, the session starts without glass and says so.

**One place for the look.** A size or a duration is written down once and used by every part. If the Dock and a menu disagree about a corner, one of them isn't using it.

**A session of its own.** LiquidNix gets its own entry on the login screen and its own configuration. Your `~/.config/hypr` isn't read or changed, so you can go back to your old desktop by logging out.

**One package.** Everything outside your home folder will belong to a single pacman package, and every other change gets written down before it's made. That's what makes a clean uninstall possible.
