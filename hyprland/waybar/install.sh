#!/bin/sh
# Adds the two Waybar themes to HyDE's list: install.sh | install.sh remove | install.sh programs (only the copies of our programs). It only makes new files with liquidnix in their names, and doesn't
# switch the bar. Choose one with `hyde-shell waybar --select`, or go through them with Super + Alt + Up/Down.
set -e
here=$(cd "$(dirname "$0")" && pwd)
config=${XDG_CONFIG_HOME:-$HOME/.config}/waybar
fonts=${XDG_DATA_HOME:-$HOME/.local/share}/fonts
rules=${XDG_CONFIG_HOME:-$HOME/.config}/fontconfig/conf.d
apple=${XDG_DATA_HOME:-$HOME/.local/share}/liquidnix
[ -d "$apple/symbols" ] || apple=${apple%/*}/macosui    # its first name
own=$apple/fonts/SFNS.ttf
bin=${XDG_DATA_HOME:-$HOME/.local/share}/liquidnix/bin    # copies: building again must not change what a running bar starts
entry=${XDG_DATA_HOME:-$HOME/.local/share}/applications/liquidnix-settings.desktop
about=${entry%/*}/liquidnix-about.desktop    # the name and icon of the window "About This Computer"
# What this script made when all of it was called macosui. The programs in ~/.local/share/macosui/bin stay: a bar that runs may still start them
old() {
    rm -f "$config"/layouts/macosui-menubar.jsonc "$config"/layouts/macosui-native.jsonc "$config"/styles/macosui-menubar.css "$config"/styles/macosui-native.css "$config"/styles/macosui-ink.css "$config"/styles/macosui-symbols/*.png
    rm -f "$fonts/macosui-SFNS.ttf" "$rules/60-macosui.conf" "${entry%/*}/macosui-settings.desktop" "${entry%/*}/macosui-about.desktop"
    rmdir "$config/styles/macosui-symbols" 2>/dev/null || true
}
programs() {
    mkdir -p "$bin"
    for p in "$here"/../shell/target/release/liquidnix-*; do
        [ -f "$p" ] && [ -x "$p" ] || continue
        cmp -s "$p" "$bin/${p##*/}" || { cp "$p" "$bin/.new" && mv "$bin/.new" "$bin/${p##*/}"; }
    done
    mkdir -p "${entry%/*}"
    rm -f "${entry%/*}/macosui-settings.desktop" "${entry%/*}/macosui-about.desktop"    # ours, from under the first name: Settings would be in the menu twice
    printf '[Desktop Entry]\nType=Application\nName=LiquidNix Settings\nComment=The look of the Dock, the menu bar and the windows\nIcon=preferences-system\nExec="%s"\nCategories=Settings;\nKeywords=dock;menu bar;appearance;macos;\n' "$bin/liquidnix-settings" > "$entry"
    sed "s|^Exec=liquidnix-settings|Exec=\"$bin/liquidnix-settings\"|" "$here/../session/liquidnix-about.desktop" > "$about"
}
if [ "$1" = programs ]; then programs; exit; fi
if [ "$1" = remove ]; then
    old
    rm -f "$config"/layouts/liquidnix-menubar.jsonc "$config"/layouts/liquidnix-native.jsonc "$config"/styles/liquidnix-menubar.css "$config"/styles/liquidnix-native.css "$config"/styles/liquidnix-ink.css "$config"/styles/liquidnix-symbols/*.png
    rm -f "$fonts/liquidnix-SFNS.ttf" "$rules/60-liquidnix.conf"
    rm -f "$entry" "$about" "$bin"/liquidnix-*; rmdir "$bin" 2>/dev/null || true
    rmdir "$config/styles/liquidnix-symbols" "$config/styles" 2>/dev/null || true
    exit
fi
[ -d "$apple/symbols" ] || { echo "the Mac's symbols are missing: import Apple's files first" >&2; exit 1; }
# Waybar can only use fonts that are installed. Nothing else asks for this one, ".SF NS".
if [ -f "$own" ]; then
    mkdir -p "$fonts" "$rules"
    ln -sfn "$own" "$fonts/liquidnix-SFNS.ttf"
    ln -sfn "$here/60-liquidnix.conf" "$rules/60-liquidnix.conf"
fi
# In the size and with the items that are set (shell/src/bar.rs)
programs
"$bin/liquidnix-shell" bar-themes
echo "added: liquidnix-menubar and liquidnix-native"
