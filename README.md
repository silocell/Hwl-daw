# SK Studio

**Make beats and songs:** a step sequencer, piano roll and mixer, with full recording and editing.
Runs in your browser at [design.chausima.com](https://design.chausima.com/apps/studio/) and on
Windows, macOS and Linux.

Everything you can click is also a command with an id and JSON parameters, reachable from the menus,
the keyboard, the command line and a JSON control channel. Programmatic calls never open dialogs, and
`session.inspect` returns the session's current state (tracks, clips, mixer, markers) and the
last undo and redo step labels, so a script can check its own work by comparing inspections from
before and after.

By **Chausima Systems**, a subsidiary of **HWL Systems**.
© 2026 Chausima Systems. All rights reserved.

SK Studio is built on SoundCraft, used under the MIT licence; that notice is in
[`LICENSE-MIT`](LICENSE-MIT) and [`NOTICE`](NOTICE), and in the app under **About** (Notices).
Third-party material is listed in [`ATTRIBUTION.md`](ATTRIBUTION.md).
