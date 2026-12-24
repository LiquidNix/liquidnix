#!/bin/sh
# Puts the built desktop where a package would put it. Meant for a test machine or virtual machine, and for building a package:
#   DESTDIR=/tmp/root ./install.sh       into a folder, needs no rights
#   sudo ./install.sh                    into the system
# It only makes new files and enables nothing: "LiquidNix" is then one more choice at login. Build first: make -C hyprland
set -eu
here=$(cd "$(dirname "$0")" && pwd)
from=$here/..
to=${DESTDIR:-}
for f in "$from/login/build/liquidnix-hold" "$from/plugin/build/liquidnix.so" "$from/plugin/build/liquidnix-menus.so" "$from/shell/target/release/liquidnix-shell" "$from/shell/target/release/liquidnix-lock" "$from/shell/target/release/liquidnix-settings" "$from/shell/target/release/liquidnix-finder" "$from/shell/target/release/liquidnix-ask" "$from/shell/target/release/liquidnix-login"; do
    [ -f "$f" ] || { echo "not built yet: $f" >&2; exit 1; }
done
old=$(find "$from/shell/src" "$from/shell/Cargo.toml" "$from/waybar" -newer "$from/shell/target/release/liquidnix-shell" -type f | head -1)
[ -z "$old" ] || { echo "build again first, this is newer than the programs: $old" >&2; exit 1; }
install -Dm755 "$from/plugin/build/liquidnix.so" "$to/usr/lib/liquidnix/liquidnix.so"
install -Dm755 "$from/plugin/build/liquidnix-menus.so" "$to/usr/lib/liquidnix/liquidnix-menus.so"
for p in liquidnix-shell liquidnix-lock liquidnix-settings liquidnix-finder liquidnix-ask liquidnix-login; do install -Dm755 "$from/shell/target/release/$p" "$to/usr/bin/$p"; done
install -Dm644 "$from/liquidnix.lua" "$to/usr/share/liquidnix/liquidnix.lua"
for f in hyprland.lua windows.lua keyboard.lua; do install -Dm644 "$here/$f" "$to/usr/share/liquidnix/session/$f"; done
install -Dm644 "$here/dconf" "$to/usr/share/liquidnix/session/dconf"
for f in lock on-battery; do install -Dm755 "$here/$f" "$to/usr/share/liquidnix/session/$f"; done
for f in "$here"/units/*; do install -Dm644 "$f" "$to/usr/lib/systemd/user/${f##*/}"; done
# These put icons into the bar for what its own symbols do
for f in nm-applet blueman; do install -Dm644 "$here/not-here.conf" "$to/usr/lib/systemd/user/app-$(systemd-escape "$f")@autostart.service.d/liquidnix.conf"; done
# Bars, notifications, wallpapers and the like of other setups (HyDE, Noctalia, plain Hyprland) are for every session if they are switched on. In ours our own do that
for f in hyde-config hyde-ipc noctalia noctalia-shell waybar dunst mako swaync hypridle hyprpaper hyprpolkitagent hyprsunset; do install -Dm644 "$here/not-here.conf" "$to/usr/lib/systemd/user/$f.service.d/liquidnix.conf"; done
install -Dm644 "$here/liquidnix.desktop" "$to/usr/share/wayland-sessions/liquidnix.desktop"
for f in liquidnix-settings liquidnix-about liquidnix-finder liquidnix-welcome; do install -Dm644 "$here/$f.desktop" "$to/usr/share/applications/$f.desktop"; done
# Handoff and AirDrop, where they were built: a release doesn't have them yet
for p in liquidnix-continuity liquidnix-airdrop; do [ ! -f "$from/shell/target/release/$p" ] || install -Dm755 "$from/shell/target/release/$p" "$to/usr/bin/$p"; done
[ ! -f "$here/liquidnix-airdrop.desktop" ] || install -Dm644 "$here/liquidnix-airdrop.desktop" "$to/usr/share/applications/liquidnix-airdrop.desktop"
# Folders open in our Finder in our session only, until people choose another program
install -Dm644 "$here/liquidnix-mimeapps.list" "$to/usr/share/applications/liquidnix-mimeapps.list"
for f in LiquidNix LiquidNix-dark; do install -Dm644 "$here/themes/$f.css" "$to/usr/share/themes/$f/gtk-3.0/gtk.css"; done
install -Dm644 "$here/liquidnix-portals.conf" "$to/usr/share/xdg-desktop-portal/liquidnix-portals.conf"
# The login screen. Only the files: which program asks for the password is decided elsewhere, with a way back
install -Dm755 "$from/login/liquidnix-greeter" "$to/usr/bin/liquidnix-greeter"
install -Dm755 "$from/login/build/liquidnix-hold" "$to/usr/lib/liquidnix/liquidnix-hold"
install -Dm644 "$from/login/pam" "$to/usr/lib/pam.d/liquidnix-login"
for f in liquidnix-login.service liquidnix-hold.socket liquidnix-hold.service; do install -Dm644 "$from/login/$f" "$to/usr/lib/systemd/system/$f"; done
for f in greeter.lua greetd.toml; do install -Dm644 "$from/login/$f" "$to/usr/share/liquidnix/login/$f"; done
install -Dm644 "$from/login/tmpfiles.conf" "$to/usr/share/liquidnix/login/tmpfiles.conf"
# What Apple's files need: the import, which runs as the person, and names under which other apps find the icons and the font. Without an import the links lead nowhere
import=$from/../tools/installer
for f in import.py draw.py wanted.py fetch.py remote.py car.py lzfse.py symbols.py icons.py buttons.py names.txt; do install -Dm644 "$import/$f" "$to/usr/share/liquidnix/import/$f"; done
for f in "$import"/index/*.json; do install -Dm644 "$f" "$to/usr/share/liquidnix/import/index/${f##*/}"; done
[ ! -f "$from/shell/target/icon" ] || install -Dm755 "$from/shell/target/icon" "$to/usr/share/liquidnix/import/icon"
mkdir -p "$to/usr/share/icons" "$to/usr/share/fonts"
for f in macos macos-dark; do ln -sfn "/var/lib/liquidnix/apple/current/icons/$f" "$to/usr/share/icons/$f"; done
ln -sfn /var/lib/liquidnix/apple/current/fonts "$to/usr/share/fonts/liquidnix"
# The cut of that font for small text. Arch switches on what is in conf.default
install -Dm644 "$from/waybar/60-liquidnix.conf" "$to/usr/share/fontconfig/conf.avail/60-liquidnix.conf"
mkdir -p "$to/usr/share/fontconfig/conf.default"; ln -sfn ../conf.avail/60-liquidnix.conf "$to/usr/share/fontconfig/conf.default/60-liquidnix.conf"
echo "installed: choose LiquidNix at login"
