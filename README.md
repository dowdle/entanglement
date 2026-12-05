# Entanglement

Remote graphical desktop sessions for Linux, entirely free software
(GPL-3.0-or-later). Log in from another computer and get your own GNOME or
KDE Plasma desktop running on the server, with sound; disconnect, and pick
up the same session later from anywhere.

Inspired by how ThinLinc works, but Wayland-native and fully open source.

**Status: early.** The session agent works with GNOME: a headless GNOME
session can be used with any VNC viewer through an SSH tunnel. There is no
broker or client yet, so sessions are started by hand. See
[ROADMAP.md](ROADMAP.md).

## Goals

- **Wayland only:** GNOME and KDE Plasma sessions, running headless on the
  server (no X11).
- **One server, up to about 25 users**, each with their own session that
  survives disconnecting.
- **Everything through SSH:** OpenSSH does the logging in and encryption;
  no new login protocol to trust.
- **Sound** both ways (playback and microphone).
- **Linux client first, then a web client** in the browser, so any
  operating system can connect without its own client.

## How it works

```
 client computer                          server
┌──────────────────┐   one SSH    ┌───────────────────────────────────────┐
│ Entanglement     │  connection  │ broker (system service)               │
│ client           │══════════════│  - checks the user (PAM, via SSH)     │
│  - login window  │              │  - starts or finds their session      │
│  - VNC viewer    │              │                                       │
│  - sound         │              │ the user's session (logind, PipeWire) │
└──────────────────┘              │  - GNOME Shell or KWin, headless,     │
                                  │    with a virtual monitor             │
                                  │  - session agent:                     │
                                  │      screen (PipeWire) → VNC          │
                                  │      VNC input → libei                │
                                  │      sound ↔ client                   │
                                  └───────────────────────────────────────┘
```

- **Broker:** a small system service. It opens a real login session for
  the user (PAM, systemd-logind), starts a headless GNOME Shell or KWin +
  Plasma in it, and hands back the existing session when the user comes
  back. It limits the number of sessions and ends idle ones.
- **Session agent:** runs inside each session. It gets the screen from the
  compositor as a PipeWire stream (Mutter's ScreenCast API on GNOME, KWin's
  screencast protocol on Plasma), sends it as VNC, and feeds keyboard and
  mouse back through libei. It resizes the virtual monitor to fit the
  client's window. It is the only part that knows GNOME from Plasma.
- **Client:** a GTK4 login window that opens the SSH connection and shows
  the desktop. Later, a browser client (noVNC) behind an HTTPS login.

## Building

```
cargo build --release
```

Needs Rust and the PipeWire development files (`pipewire-devel` on Fedora,
`libpipewire-0.3-dev` on Debian/Ubuntu) and clang (for the PipeWire
bindings). The program is `target/release/entanglement-agent`.

## Trying it (GNOME, by hand)

Inside a user's GNOME session on the server (a headless one, see
[spikes/start_session.py](spikes/start_session.py), or a normal one):

```
systemd-run --user --unit=entanglement-agent entanglement-agent --size 1600x900
```

The agent listens on `$XDG_RUNTIME_DIR/entanglement/vnc.sock`, which only
that user can open. From the client computer:

```
ssh -N -L 5900:/run/user/UID/entanglement/vnc.sock user@server
vncviewer localhost::5900
```

`ENTANGLEMENT_TRACE=1` makes the agent log every input event and screen
update.

## Testing

Sessions need root on the server, so development happens in a virtual
machine: see [vm/README.md](vm/README.md).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
