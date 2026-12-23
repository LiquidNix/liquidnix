# Security

Only the newest release gets fixes. LiquidNix is young and nobody outside has reviewed it.

Please don't put the details of a security problem in a public issue. If this repository's **Security** tab offers "Report a vulnerability", use that. If it doesn't, open an issue that only says you'd like to report something, and we'll sort out a private way.

These are the parts we worry about most:

- **The lock screen.** Anything that gets past it, or shows what's behind it.
- **The login screen**, which hands your password to greetd and PAM.
- **The install script**, because parts of it run as root.
- **The import**, because it reads a large file that came from somewhere. A crafted file must not be able to write outside its own folder or run anything.
