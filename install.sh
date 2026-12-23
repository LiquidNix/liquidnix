#!/usr/bin/env bash
# LiquidNix for Arch Linux. Fetches one release, checks it, and starts its installer, which first shows what it would do and asks.
#   ./install.sh [--dry-run] [--yes] ...      (all options: liquidnix help). Where LiquidNix is installed already, it updates it
set -euo pipefail
version=0.1.0 sum=c3514814c878bfef261e88bddeb36972aa1ab5e2c62b818eda75fe8fd3fcfcd4
name=liquidnix-$version.tar.gz
url=https://github.com/LiquidNix/liquidnix/releases/download/v$version/$name

main() {
    local dir=${XDG_CACHE_HOME:-$HOME/.cache}/liquidnix/release-$version what=install
    command -v pacman > /dev/null || { echo "LiquidNix needs Arch Linux, or a system made from it." >&2; exit 1; }
    mkdir -p "$dir"
    if ! echo "$sum  $dir/$name" | sha256sum -c --status 2> /dev/null; then
        echo "Fetching LiquidNix $version"
        curl -fL --retry 3 -o "$dir/$name" "$url"
        echo "$sum  $dir/$name" | sha256sum -c --status || { echo "The download is damaged or not the right one. Nothing was started." >&2; exit 1; }
    fi
    tar -xzf "$dir/$name" -C "$dir" liquidnix/installer
    ! pacman -Qq liquidnix > /dev/null 2>&1 || what=update
    # After "curl ... | bash" the keyboard has to be asked for, or nobody could answer
    if [[ ! -t 0 ]] && { : < /dev/tty; } 2> /dev/null; then exec < /dev/tty; fi
    exec bash "$dir/liquidnix/installer/liquidnix" "$what" --from "$dir/$name" "$@"
}
main "$@" # the last line, so that half a download does nothing
