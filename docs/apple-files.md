# Apple's files

LiquidNix needs a few things only Apple has: the system font, the symbols, the app icons. We can't give them to you, but your computer can take them out of Apple's installer. This page explains what happens then.

## Which installer

`InstallAssistant.pkg` of **macOS 26.7.4, build 25G429**. It's the only one we've tried. Others may be packed the same way, but until somebody has checked, the import refuses them and tells you which version it found.

## What's taken

The fonts, symbols, app icons, folder and document icons, window buttons, pictures of Settings, account pictures, sounds and wallpapers. `liquidnix import` makes LiquidNix's own files from them on your computer and puts them into `/var/lib/liquidnix/apple`, about 50 MB. The fonts are simply the same files.

The setup offers it, and later `liquidnix import` does:

- Usually it fetches only the parts it needs from Apple's own server, about 400 MB instead of 18 GB.
- If that doesn't work, `liquidnix import InstallAssistant.pkg` takes them out of an installer you have. The installer is only read.

They belong to Apple and are under [Apple's license](https://www.apple.com/legal/sla/docs/macOSTahoe.pdf), which allows them on Apple's computers only. The setup says so and never fetches them without being told to.

Safari's icon is missing. Safari isn't stored with the other apps, and we can't read the part it's in.

## Without them

The desktop works without any of this, and nothing is missing. You get a free font, icons from your icon theme and plain shapes, and you can run the import whenever you like.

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
