# Entanglement

Remote graphical desktop sessions for Linux, entirely free software
(GPL-3.0-or-later). Log in from another computer and get your own GNOME or
KDE Plasma desktop running on the server, with sound; disconnect, and pick
up the same session later from anywhere.

Inspired by how ThinLinc works, but Wayland-native and fully open source.

**Status: early.** With GNOME, the server side works: log in over SSH, get
your own headless GNOME session, disconnect, come back to it later. There
is no client of its own yet (any VNC viewer works through a small relay).
See [ROADMAP.md](ROADMAP.md).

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

- **Sessions** (`entanglement-session@USER.service`): one systemd unit per
  user runs `entanglement-session`, which opens a real login session for
  the user (PAM, systemd-logind), starts GNOME or Plasma with no screen
  and the agent in it, restarts the agent if it stops, and closes
  everything when the user logs out. Sessions do not depend on the SSH
  connection: disconnecting leaves them running.
- **`entanglement-connect`**, run by the user over SSH: starts the user's
  session if it is not running (polkit lets users start and stop their own
  unit, and no one else's), waits for it, and carries the VNC connection
  over the SSH connection itself. `--status` and `--end` show and end the
  session.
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

Also needs the PAM development files (`pam-devel`, `libpam0g-dev`).

## Installing the server (by hand, until there are packages)

As root, from the built source tree: `packaging/install-server.sh`. It
installs:

| File | Purpose |
|---|---|
| `/usr/bin/entanglement-agent`, `/usr/bin/entanglement-connect` | |
| `/usr/libexec/entanglement-session` | labelled `xdm_exec_t` (SELinux), like a display manager |
| `/usr/lib/systemd/system/entanglement-session@.service` | one per user's session |
| `/etc/pam.d/entanglement` | account checks and the session; no password (SSH did that) |
| `/usr/share/polkit-1/rules.d/49-entanglement.rules` | see below |
| `/etc/entanglement/entanglement.conf` | session limit (25), disconnected timeout, default desktop and size |

The polkit rules let users start and end their own session, and quietly
refuse firmware, software-source, network and power actions to everyone
who is not at the server's own screen and keyboard, so that remote
sessions do not ask for administrator passwords. Over SSH this means
administrators use sudo for these.

The server needs GNOME or KDE Plasma (6) and nothing running on its own
screen is required. A user can have only one desktop session:
GNOME and Plasma do not allow two for the same user.

## Connecting (until the client exists)

From the client computer, with TigerVNC's viewer and socat:

```
socat TCP-LISTEN:5900,bind=127.0.0.1 EXEC:"ssh user@server entanglement-connect"
vncviewer localhost::5900
```

The first connection starts the session (a few seconds); later ones
return to it. Options for a new session: `entanglement-connect --desktop
plasma --size 1920x1080` (the default desktop and size are set in
`/etc/entanglement/entanglement.conf`). `ssh user@server entanglement-connect --status` shows the
session, `--end` logs out of it.

Logs: `journalctl -t entanglement-session` (the session, the agent and the
desktop). `Environment=ENTANGLEMENT_TRACE=1` in a drop-in for
`entanglement-session@.service` logs every input event and screen update.

## Testing

Sessions need root on the server, so development happens in a virtual
machine: see [vm/README.md](vm/README.md).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
