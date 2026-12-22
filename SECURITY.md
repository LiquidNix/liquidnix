# Security

There's nothing to install yet, so there are no supported versions either. This page gets a list with the first release.

Please don't put the details of a security problem in a public issue. If this repository's **Security** tab offers "Report a vulnerability", use that. If it doesn't, open an issue that only says you'd like to report something, and we'll sort out a private way.

Once there is code, these are the parts we'd worry about most:

- **The lock screen.** Anything that gets past it, or shows what's behind it.
- **The install script**, because parts of it run as root.
- **The import**, because it reads a large file that came from somewhere. A crafted file must not be able to write outside its own folder or run anything.
