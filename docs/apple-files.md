# Apple's files

LiquidNix needs a few things only Apple has: the system font, the symbols, the app icons. We can't give them to you. You can take them from a macOS installer you have, and this page explains what happens to it.

The import tool isn't in the repository yet. The format below has been tested with our research tools, and the import will be built on it.

## Which installer

`InstallAssistant.pkg` of **macOS 26.7.4, build 25G429**. It's the only one we've tried. Others may be packed the same way, but until somebody has checked, the import will refuse them and tell you which version it found.

## What's taken

| From macOS | Used for | State |
|---|---|---|
| `SFNS.ttf`, `SFNSMono.ttf`, `ADTNumeric.ttc` | text, and the clock on the lock screen | works |
| `CoreGlyphs.bundle` and `CoreGlyphsPrivate.bundle` | symbols in menus, the bar and Control Center | works |
| `DesignLibrary.framework` | the shapes inside the window buttons | works |
| pictures of the Settings pages | LiquidNix Settings | one page checked |
| `Assets.car` of each app | app icons | light ones are close, dark ones don't work |
| `CoreTypes.bundle` | folders and documents | not checked |
| account pictures | your account | not checked |

"Works" means that we made the picture from the installer alone and compared it with what a real macOS draws. The fonts are simply the same files.

Safari's icon is missing. Safari isn't stored with the other apps, and we can't read the part it's in.

The macOS installer is only read, never changed. The raw files come to about half a gigabyte and will be deleted afterwards. We expect around 90 MB to stay on your disk.

## Without an installer

The desktop is meant to work without one. You'd get a free font, icons from your icon theme and plain window buttons, and you can add the installer whenever you like.

## Inside the package

For anyone who wants to write their own reader. Nothing on this path is encrypted, and you don't have to mount anything.

1. `InstallAssistant.pkg` is a xar archive. `SharedSupport.dmg` sits in it uncompressed, so you can read its HFS+ partition in place.
2. In `com_apple_MobileAsset_MacSoftwareUpdate` there's one very large zip. `AssetData/boot/SystemVersion.plist` in it holds the version. Check that first, it's instant.
3. `AssetData/payloadv2/payload.000` to `payload.052` hold the system. Each is `pbzx`, which is a row of xz chunks, around an Apple Archive (`YAA1` or `AA01`).
4. The files are in no helpful order, so go through everything once and pick up what you need on the way. That takes around 40 seconds with six processes, or five minutes on one core with everything else going first.

### Symbols

Every symbol in `Assets.car` is stored as SVG outlines (layout 1017): three weights at the small size, and the regular weight at medium and large. Other weights lie in between. The outlines of one symbol use different shorthand in each weight, so turn them into plain curves before you mix them.

Two things that are easy to get wrong:

- A layer marked `-sfsymbols-clear-behind` cuts its shape out of the layers below. It's also drawn itself, unless its opacity is 0.
- Some names appear twice. The second one is for dark appearance and may be mirrored, so a half-filled circle suddenly fills on the wrong side.

### Bitmaps

Most are LZFSE. Compression 11 (`dmp2`) also filters each row the way PNG does, with colour stored as one brightness and two colour differences, and the high and low bytes kept apart.
