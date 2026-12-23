# Installing, updating, removing

## What you need

- Arch Linux, or a system made from it, on a 64-bit PC, started normally (not in `arch-chroot`). Only Arch itself was tested.
- An internet connection, `sudo`, and a few minutes: it is built on your computer.

## Installing

```sh
git clone https://github.com/LiquidNix/liquidnix
./liquidnix/install.sh
```

Or without git: `curl -fsSL https://raw.githubusercontent.com/LiquidNix/liquidnix/main/install.sh | bash`

The script fetches the release and checks its checksum before it starts anything. Run it as your own user; it asks for the `sudo` password itself. To see what it would do without changing anything, add `--dry-run`.

**It updates your whole system** (`pacman -Syu`), because Arch doesn't support installing new packages into an old system. If you make snapshots, make one first.

It asks about the login screen, and keeps yours unless you say otherwise. After a restart, choose **LiquidNix** in the login screen's list of desktops.

## Next to Hyprland, HyDE, Noctalia and others

LiquidNix is one pacman package with its own entry at login. It doesn't copy anything over your `~/.config`.

- If something else already has one of its places, the setup stops before it changes anything and names it.
- It takes a checksum of every file in the setups it knows, and compares them at the end.
- Bars, notification and wallpaper programs of other setups stay out of the LiquidNix session. In your own session they start as before.

What it can't keep out: variables from `/etc/profile.d` and `~/.config/environment.d` count for every desktop.

## Your own settings

Most things are in LiquidNix Settings (the logo in the menu bar, then System Settings…). Your own lines for Hyprland go into `~/.config/liquidnix/hyprland.lua`. It is read last, and updates don't touch it.

## Updating

In the folder you cloned:

```sh
git pull
./install.sh
```

With a release file of your own: `liquidnix update --from FILE.tar.gz`.

After an update of Hyprland the glass has to be built again. The session does that by itself at the next login and runs without glass until it's done.

## Removing

```sh
liquidnix uninstall
```

The packages it brought go too, unless something else needs them. The login screen and network service from before are switched on again. Your settings in `~/.config/liquidnix` stay.
