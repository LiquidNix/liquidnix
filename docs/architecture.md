# Architecture

| Part | What it does | Written in | Where |
|---|---|---|---|
| Compositor plugin | glass, title bars, shadows and window animations, inside Hyprland | C++ | `hyprland/plugin`, its shaders in `prototype/glass_gpu` |
| Shell | menu bar, Dock, menus, Spotlight, Control Center, notifications, Settings, Finder, lock and login screen | Rust | `hyprland/shell` |
| Session | the entry on the login screen, Hyprland's configuration, services | Lua, systemd | `hyprland/session`, `hyprland/login` |
| Import | takes Apple's files out of the macOS installer and makes ours from them | Python, C | `tools/installer` |
| Installer | installs, updates, checks and removes everything | Bash | `installer` |

## Decisions, and what they cost

**Hyprland, with a plugin.** The glass has to know what's behind a window while the frame is being drawn, and only the compositor knows that. The price is that a plugin fits exactly one version of Hyprland. It's built on your computer and built again after an update. If that fails, the session starts without glass and says so.

**A session of its own.** LiquidNix has its own entry on the login screen and its own configuration. Your `~/.config/hypr` isn't read or changed, so you can go back to your old desktop by logging out.

**One package.** Everything outside your home folder belongs to a single pacman package, and every other change gets written down before it's made. That's what makes a clean uninstall possible.
