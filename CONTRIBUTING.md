# Contributing

Thanks for having a look. The code isn't here yet, so for now this is about ideas, docs and knowledge. We'll add how to build and test when there's something to build.

## Never add Apple's files

This is the one rule we can't bend. Please don't commit, attach to an issue, or link to:

- a macOS installer or anything unpacked from one
- icons, symbols, fonts, sounds, wallpapers or other pictures from macOS
- screenshots or recordings that show them, which includes most screenshots of a Mac
- Apple's code, decompiled or disassembled, whole or in pieces
- data taken from those files and pasted into source code, like the outline of a symbol

What you learned from them is fine: a size, a duration, a colour, the layout of a file format, a checksum.

`dev/check-apple-files` looks for the obvious cases. Please run it before you open a pull request. It can't recognise a pasted outline or somebody else's code, so it's no substitute for care.

## Telling us that a value is wrong

Say which macOS version you looked at, what you found, and how: from the running system, from code, or by measuring a picture. "The Dock's gap closes in 0.27 s on 26.7.4, read from the animation" is something we can use. "It feels too slow" is worth reporting too. We'll go and look it up.

## Changing something

For a typo, open a pull request. For anything bigger, open an issue first, so nobody writes something twice.

Commit messages are plain sentences that say what changed: "Close the gap in the Dock when the icon leaves it". Keep one topic to a commit.

In the docs, write what is true today. If something is planned, untested or guessed, say so.

## License

What you contribute is published under the GPL-3.0, like the rest. If you bring code from another project, its license has to allow that, and its notice stays in the file.
