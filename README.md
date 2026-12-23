<h1 align="center">LiquidNix</h1>

<p align="center">
  <b>The macOS Tahoe desktop, rebuilt for Hyprland.</b><br>
  <a href="docs/install.md">Install</a> · <a href="docs/fixing.md">When something is wrong</a> · <a href="docs/how-it-was-made.md">How it was made</a> · <a href="docs/apple-files.md">Apple's files</a> · <a href="CONTRIBUTING.md">Contribute</a>
</p>

> **0.1.0 is a first, early version.** It was tried in virtual machines with Arch Linux. Nobody had run it on a real computer when it came out: no laptop, no NVIDIA card, no second display. It installs next to your desktop, and one command takes it away again.

LiquidNix is a Linux desktop that behaves like macOS 26: Liquid Glass, the Dock and its magnification, Spotlight, Control Center, Mission Control, the lock screen. It runs on [Hyprland](https://hypr.land), so windows still tile unless you'd rather have them float.

It isn't a theme drawn after screenshots. We took macOS apart, read how it lays things out and moves them, and wrote our own code from those numbers. When a Dock icon opens a gap for the one you're dragging, it takes 0.27 seconds, because that's what the Dock does. [How it was made](docs/how-it-was-made.md) goes into it, including the parts we had to guess.

## Install

On Arch Linux, or a system made from it, as your normal user:

```sh
git clone https://github.com/LiquidNix/liquidnix
./liquidnix/install.sh
```

Or without git: `curl -fsSL https://raw.githubusercontent.com/LiquidNix/liquidnix/main/install.sh | bash`

It fetches the release, checks it, shows everything it's going to do and asks before it starts. Your own Hyprland settings aren't read or changed: LiquidNix is one more desktop to choose at login. [More about installing, updating and removing](docs/install.md).

## Bring your own macOS

There are no Apple files in this repository, and there never will be. LiquidNix works without them, with a free font and its own shapes. If you want Apple's icons, font and symbols, the setup can fetch them from Apple's own server (about 400 MB) or take them out of an `InstallAssistant.pkg` you have. They belong to Apple, and Apple's license allows them on Apple's computers only. [Apple's files](docs/apple-files.md) lists what's taken.

## Where it stands

| | |
|---|---|
| Glass, title bars, shadows, minimising, Mission Control | works, also at scales 1.25, 1.5 and 2 |
| Menu bar, Dock, Spotlight, Control Center, notifications, lock screen, login screen | works |
| Settings and a file manager of our own | works; pages without a meaning on a PC are left out |
| Wi-Fi, USB disks, a second user | tried in virtual machines |
| Bluetooth, sleep, battery, NVIDIA, several displays | built, never tried on real hardware |
| CachyOS and others made from Arch | let in, not tried |
| Real menus of apps in the menu bar | for apps that offer them; not tried with Flatpak or XWayland |
| Other languages than English | not yet |

## Docs

[Installing](docs/install.md) · [When something is wrong](docs/fixing.md) · [How it was made](docs/how-it-was-made.md) · [Apple's files](docs/apple-files.md) · [Architecture](docs/architecture.md) · [Security](SECURITY.md)

If an AI helps you with your computer, point it to [AGENTS.md](AGENTS.md).

## License

GPL-3.0, see [LICENSE](LICENSE).

LiquidNix isn't affiliated with or endorsed by Apple Inc. Mac, macOS, Finder, Mission Control and Spotlight are trademarks of Apple Inc.
