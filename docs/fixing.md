# When something is wrong

Start with this. It changes nothing and says what's wrong:

```sh
liquidnix doctor
```

## The desktop or the login screen doesn't come up

1. Press **Ctrl+Alt+F3** and log in with your name and password.
2. Your old login screen: `liquidnix login-manager restore`, then `sudo systemctl reboot`. If you kept yours, just choose your old desktop there.
3. Everything away: `liquidnix uninstall`.

If the `liquidnix` command itself is broken, use the one in the folder you cloned: `./installer/liquidnix uninstall`.

## Where to look

| What | Where |
|---|---|
| The setup | newest file in `~/.local/state/liquidnix/logs/` |
| What the setup changed | `/var/lib/liquidnix/installer/record` |
| Dock, menu bar and panels, Finder, wallpaper and so on | `journalctl --user -b -u 'liquidnix-*'` |
| Which of them failed | `systemctl --user --failed` |
| Hyprland, while it runs | `hyprctl rollinglog`, `hyprctl configerrors`, `hyprctl plugin list` |
| Our login screen | `journalctl -b -u liquidnix-login` |
| Something crashed | `coredumpctl list`, then `coredumpctl info PID` |
| Building the glass | `~/.cache/liquidnix/plugin/log` |

## Common cases

**No glass, or plain window corners.** The plugin doesn't fit your Hyprland. `liquidnix plugin` builds it again and writes the log above.

**The Dock or the menu bar is gone.** `systemctl --user restart liquidnix-dock liquidnix-panels`

**It crashes, flickers or stays black.** Try it without our plugin, which draws the glass. From another desktop or a console: `mkdir -p ~/.config/liquidnix`, then `touch ~/.config/liquidnix/no-glass`, and log in again. Remove that file to have the glass back. If it helps, please report it with your graphics card.

**No Wi-Fi in the menu bar.** It needs NetworkManager: `liquidnix network networkmanager`, and `liquidnix network restore` to go back.

**A different resolution or scale.** Settings → Displays, or a line in `~/.config/liquidnix/hyprland.lua`, as in any Hyprland configuration in Lua.

**Building fails.** The end of the setup's log has the compiler's message. The setup can be started again as often as you like.

## Reporting it

Open an issue with your graphics card, whether it's a laptop, the output of `liquidnix doctor`, and the lines from the log. Read them first and take out names you don't want to share. No screenshots with Apple's icons or font, please ([why](../CONTRIBUTING.md#never-add-apples-files)).

## Some apps are dark in light mode, or light in dark mode

Another setup wrote its own colours for apps into `~/.config`, and those win over every theme. `liquidnix doctor` names the files. `liquidnix colours aside` renames them, `liquidnix colours restore` brings them back. Your other desktop loses those colours meanwhile.

## Icons are missing or plain

Update first: 0.1.0 forgot some. Then run `liquidnix import`, which fetches Apple's icons, font and symbols.
