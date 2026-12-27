# DockPlay

A small capsule beside the [rustyfiles](https://github.com/gelenmedya/rustyfiles) Dock with what is playing: the cover, the title and the
artist, and previous, play / pause and next. It is an add-on: a program of its own that changes nothing in rustyfiles.

- It stands between the Dock's icons and its clock (above the clock when there is no room), and shows and hides with the Dock.
- It is there only while a program has a Windows media session (Spotify, a browser, the Media Player...).
- It follows rustyfiles' look: theme, accent, font, text size and HyperGlass, the Dock's own glass.
- Right click: Start with Windows (off until you turn it on) and Quit. In English and French.
- It uses no network and needs no administrator rights.

**Limits.** The main monitor only, and a Dock at the bottom or the top of the screen. The Dock tells add-ons nothing about where it is, so
DockPlay finds its windows from outside; a later rustyfiles may need a later DockPlay.

**What it changes outside its folder.** Only the `DockPlay` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, when Start
with Windows is on. `dockplay.exe --uninstall` ends the running copy and takes it away.

## Building

Rust (stable) and the Visual Studio C++ Build Tools: `cargo test`, then `cargo build --release`.

Written with an AI coding tool. MIT licensed.
