<h1 align="center">LiquidNix</h1>

<p align="center">
  <b>The macOS Tahoe desktop, rebuilt for Hyprland.</b><br>
  <a href="#where-it-stands">Status</a> · <a href="docs/how-it-was-made.md">How it was made</a> · <a href="docs/apple-files.md">Apple's files</a> · <a href="CONTRIBUTING.md">Contribute</a>
</p>

> **You can't install this yet.** The code hasn't moved into this repository. What's here for now is the documentation and the ground rules.

LiquidNix is a Linux desktop that behaves like macOS 26: Liquid Glass, the Dock and its magnification, Spotlight, Control Center, Mission Control, the lock screen. It runs on [Hyprland](https://hypr.land), so windows still tile unless you'd rather have them float.

It isn't a theme drawn after screenshots. We took macOS apart, read how it lays things out and moves them, and wrote our own code from those numbers. When a Dock icon opens a gap for the one you're dragging, it takes 0.27 seconds, because that's what the Dock does. [How it was made](docs/how-it-was-made.md) goes into it, including the parts we had to guess.

## Bring your own macOS

There are no Apple files in this repository, and there never will be. Icons, symbols and the system font come from a macOS installer that you supply. LiquidNix will read it on your computer and keep only what it needs.

You won't need a Mac for that, or root to read the file. You will need `InstallAssistant.pkg` for macOS 26, which is about 18 GB. If you don't have it at hand, you'll be able to install first and add it later. Until then you get a free font and plain icons. [Apple's files](docs/apple-files.md) lists what's taken.

## Where it stands

So far the desktop runs on one computer, ours. Getting it onto yours is the work that's left.

| | |
|---|---|
| Glass, window shadows and corners, minimising, Mission Control | works, but the glass only at scale 1 |
| Dock, Spotlight, Control Center, notifications, lock screen | works |
| Settings | the pages for looks and input work, most of the others don't exist |
| Reading the macOS installer | symbols, window buttons and light app icons come out right or close to it; dark icons don't yet |
| Menu bar | borrowed from Waybar, our own is planned |
| A session of its own, the install script, updating, removing | planned |

The first release is for Arch Linux. It has to work at the scales laptops use, and it has to uninstall cleanly. There's no date.

## Contributing

There's no code to patch yet, but you can already help: ideas, corrections to the docs, and knowledge about macOS internals are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) says what we can and can't accept, which matters more here than in most projects.

## Docs

[How it was made](docs/how-it-was-made.md) · [Apple's files](docs/apple-files.md) · [Architecture](docs/architecture.md) · [Security](SECURITY.md)

## License

GPL-3.0, see [LICENSE](LICENSE).

LiquidNix isn't affiliated with or endorsed by Apple Inc. Mac, macOS, Finder, Mission Control and Spotlight are trademarks of Apple Inc.
