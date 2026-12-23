# For an AI that helps with LiquidNix

You may be here to repair LiquidNix on somebody's computer, or to change its code.

## Repairing a computer

1. Run `liquidnix doctor` first, then read the logs listed in [docs/fixing.md](docs/fixing.md). Both change nothing.
2. Say what you found before you change something, and get the person's yes for anything with `sudo`.
3. Prefer `liquidnix` commands to doing it by hand. The setup keeps a record in `/var/lib/liquidnix/installer/record`, and undoing depends on it: never edit it.
4. Don't edit files in `/usr/share/liquidnix` or `/usr/lib/liquidnix`: they belong to the package and the next update replaces them. The person's own lines go to `~/.config/liquidnix/hyprland.lua`.
5. Don't touch `~/.config/hypr` or other setups there. LiquidNix doesn't use them.
6. Never lock the person out: keep a second way in (another desktop, or a console on Ctrl+Alt+F3) before you change the login screen, PAM or graphics drivers.

Way back at any time: `liquidnix login-manager restore`, or `liquidnix uninstall`.

## Trying a fix

Every version is a tag here, and what the tag holds is the source. Change it, pack it and update from that file:

```sh
git clone https://github.com/LiquidNix/liquidnix && git -C liquidnix checkout "v$(pacman -Q liquidnix | sed 's/.* //; s/-.*//')"
# change something in liquidnix/
echo 0.1.1.1 > liquidnix/version    # the version with one more number: the next real one is still newer
tar --exclude=.git -czf liquidnix-mine.tar.gz liquidnix
liquidnix update --from liquidnix-mine.tar.gz
```

Everything is built again, so it takes a few minutes. Log out and in to see it.

| Folder | What it is |
|---|---|
| `hyprland/plugin` | C++ plugin in Hyprland: glass, title bars, shadows, Mission Control, where the menu bar meets windows |
| `hyprland/shell` | Rust: Dock, menu bar, panels, Spotlight, Settings, Finder, lock and login screen |
| `hyprland/session` | the session: Hyprland's configuration in Lua, window rules, systemd services |
| `hyprland/login` | the service and configuration of our login screen, on greetd |
| `install.sh` | fetches the newest tag and starts its installer; changes in this repository don't reach people before the next tag |
| `installer` | the `liquidnix` command (Bash), the package, the list of packages |
| `tools/installer` | reads Apple's installer (Python) |

What to know:

- The plugin runs inside Hyprland, so a mistake in it ends the whole session. It must be built for exactly the Hyprland that runs. `pacman -Q hyprland` and `/usr/lib/liquidnix/built-for` have to agree.
- Without the plugin and without Apple's files everything still has to work. Both are normal states.
- Quick checks: `cargo test --offline` in `hyprland/shell` after `cargo fetch`, and `bash -n installer/liquidnix`.
- The other tests, which need an invisible Hyprland, are not in this repository yet.

## Changing this repository

Read [CONTRIBUTING.md](CONTRIBUTING.md). Never add files, pictures, fonts, decompiled code or data of Apple's, and don't paste them into an issue. Run `dev/check-apple-files` before a commit. Commit messages are plain sentences.
