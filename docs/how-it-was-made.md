# How it was made

LiquidNix is the result of reverse engineering macOS 26.7.4. This page says what that means in practice, and how sure we are of what we found.

## Why not just copy the look

A screenshot tells you that a button is 14 pixels wide. It doesn't tell you that a second ring sits a quarter of a point inside its edge at 65 % opacity, or what happens to that ring when the window loses focus. An animation is worse: from a recording you can see that something slows down at the end, but plenty of curves do that.

So the rule became: if macOS has a number for it, find the number.

## Where the numbers come from

**The running system.** AppKit and Core Animation can be asked about their own windows: frames, colours, corner radii, filters, animations. Small test programs do that and write the answers down. The window buttons came out of this: 14 points wide, 9 apart, 9 from the edge.

**The programs themselves.** What a program doesn't say, its code does. We read the Dock in a disassembler to learn how it magnifies, what decides the thickness of the bar, and how far you have to pull an icon before "Remove" shows up. The glass took the same route, through its shaders.

**The files.** The installer, the picture catalogues (`.car`) and the symbol outlines are formats Apple doesn't document. We worked out as much of them as we need, and [Apple's files](apple-files.md) describes the result.

**Screenshots come last.** They check a result. When our version and the Mac's don't match, we go back to the code and look for what we missed, instead of nudging a number until the picture fits.

## What we write ourselves

All of the code. We read Apple's to find out what it does, note the values and the order of things, and write our own from the notes. No code, picture or font of Apple's goes into this repository.

## How sure we are

Not equally sure of everything:

- Most sizes, colours and timings were read. The Dock and the window buttons were then checked against the real thing as well.
- One of the compressions inside `.car` files was solved by comparing input and output. Of the 16 pictures we compared, 14 are identical to what macOS draws. The other two are one small dot at two sizes, off by up to 2 steps out of 255, probably from rounding. There's also a variant with a colour palette that we haven't decoded.
- The thickness of medium and semibold symbols is fitted. We know the outlines they lie between, but the exact position is an estimate for now.
- App icons are the weak spot. As far as we can tell, macOS puts them together from layers when it draws them, and we can't do that yet. The finished light pictures in the installer are close, but the edge is a little different and a few apps have paler colours.

Everything refers to macOS 26.7.4. Other versions weren't looked at.

If you know better about any of this, please [tell us](../CONTRIBUTING.md).
