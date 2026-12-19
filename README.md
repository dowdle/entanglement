<h1 align="center"><img src="data/logo/entanglement-wordmark-flat.png" alt="Entanglement" width="560"></h1>

Remote graphical desktop sessions for Linux, entirely free software
(GPL-3.0-or-later). Log in from another computer and get your own GNOME or
KDE Plasma desktop running on the server, with sound; disconnect, and pick
up the same session later from anywhere.

Inspired by how ThinLinc works, but Wayland-native and fully open source.

**Status: 0.9.5, in regular use; feedback before 1.0 is welcome.** Log in over SSH with the Linux
client, any VNC viewer or a web browser, get your own headless GNOME or KDE
Plasma session, disconnect, come back to it later. Sound and microphone,
copy and paste (text, formatted text and pictures), a shared folder and
H.264 for moving pictures work. There are packages for Fedora, Enterprise
Linux 9 and 10 (RPM), and Debian and Ubuntu (.deb). What comes next is in
[ROADMAP.md](ROADMAP.md).

**Using it:** the [User's Guide](docs/USERS-GUIDE.md) (also as a
[PDF](docs/Entanglement-Users-Guide-0.9.5.pdf)) covers installing, firewalls,
the client, the web access and administration.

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
                                  │      VNC input → the compositor       │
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
  mouse back through the compositor (Mutter's remote desktop interface on
  GNOME, KWin's fake-input protocol on Plasma). It resizes the virtual monitor to fit the
  client's window, and sends the pointer's shape so viewers draw it
  without lag. It is the only part that knows GNOME from Plasma.
- **Client:** a GTK4 login window that opens the SSH connection and shows
  the desktop.
- **Web access** (`entanglement-web.service`, off until enabled): an HTTPS
  login page and the desktop in the browser (noVNC). It logs users in by
  running `ssh USER@localhost entanglement-connect` with their password,
  so the SSH server's rules (passwords, two-factor codes, who may log in)
  apply, and it runs as an unprivileged dynamic user.

## Building

```
cargo build --release                           # everything
cargo build --release -p entanglement-client    # only the client
```

The server needs Rust, the PipeWire development files (`pipewire-devel` on
Fedora, `libpipewire-0.3-dev` on Debian/Ubuntu), clang (for the PipeWire
bindings), the PAM development files (`pam-devel`, `libpam0g-dev`),
`libxkbcommon-devel`, GStreamer (`gstreamer1-devel
gstreamer1-plugins-base-devel`, `libgstreamer1.0-dev
libgstreamer-plugins-base1.0-dev`) and, for web access, Opus
(`opus-devel`, `libopus-dev`). The client needs the GTK 4 (4.16 or newer) and
libadwaita (1.5 or newer) development files (`gtk4-devel libadwaita-devel`,
`libgtk-4-dev libadwaita-1-dev`) and GStreamer's (as for the server).

## Packages

`packaging/build-rpm.sh` (Fedora; first `sudo dnf builddep
packaging/entanglement.spec`) and `packaging/build-deb.sh` (Debian 13,
Ubuntu 25.04 or newer; its first lines list the build dependencies, and it
needs Rust 1.96 or newer, which Debian 13 and Ubuntu 26.04 have only
through rustup) build
three packages each into `target/packages`:

| Package | Contents |
|---|---|
| `entanglement-server` | sessions, `entanglement-connect`, `entanglement-admin` |
| `entanglement-web` | web access (off until `systemctl enable --now entanglement-web`) |
| `entanglement-client` | the client |

The RPM build is offline once the crates are vendored (the script does
that) and runs the tests. Removing `entanglement-server` logs everyone out.
Both are tested in VMs (Fedora 45; Debian 13 with GNOME 48 and Plasma 6.3; Ubuntu 26.04):
sessions on both desktops, the client, and web access.

On Debian and Ubuntu, `entanglement-server` adds a udev rule that lets
every user use the GPU's render nodes, as newer systemd does by default:
Debian 13 gives them only to the user at the computer's own screen, and
remote sessions need them (KWin streams the screen only with OpenGL; VA-API
encodes video). To undo it: `ln -s /dev/null
/etc/udev/rules.d/70-entanglement-render.rules`.

KDE Plasma before 6.8 (6.3, in Debian 13) needs a GPU with 3D acceleration
on the server: without one, KWin crashes when the screen is cast. Use GNOME
there, or a newer Plasma.

Enterprise Linux (9 and 10) has no H.264 of its own: video and
scrolling go as ZRLE, which needs many times the bandwidth (stage 10.2
measured 50 to 100 times as much for video). [RPM Fusion](https://rpmfusion.org)
(Free) has it: with RPM Fusion and EPEL on, the server package brings x264
(`gstreamer1-plugins-ugly`), and on an EL10 client computer
`sudo dnf install --allowerasing ffmpeg-libs gstreamer1-plugin-libav`
gives the client an H.264 decoder.

Fedora's graphics driver for AMD leaves out H.264: RPM Fusion (Free) has
the full one, `mesa-va-drivers-freeworld`. With it the server encodes video
on the graphics chip instead of the processors.

Enterprise Linux 10 gets all three packages. Enterprise Linux 9 gets only
the server and web access: the client needs GTK 4.16 and libadwaita 1.5
(EL9 has 4.12 and 1.4). There only GNOME (40) works: KWin 5.27 casts no
picture of a screen with no display, so the server refuses Plasma 5
sessions with a message saying so.

## Administration

`entanglement-admin` lists the sessions (who, which desktop, since when,
whether anyone is connected), `entanglement-admin end USER` (or `end
--all`, as root) logs users out, and `entanglement-admin config` checks the
settings file. Settings are in `/etc/entanglement/entanglement.conf`
(`man entanglement.conf`); sessions log to the journal (`journalctl -t
entanglement-session`). There, `clipboard` limits copy and paste to one
way (`to-session`, `from-session`) or turns it off, and `folder_sharing =
no` refuses shared folders; the server enforces both, whatever viewer is
used.

## Installing the server by hand

As root, from the built source tree: `packaging/install-server.sh`. It
installs:

| File | Purpose |
|---|---|
| `/usr/bin/entanglement-agent`, `/usr/bin/entanglement-connect`, `/usr/bin/entanglement-admin` | |
| `/usr/libexec/entanglement-session` | labelled `xdm_exec_t` (SELinux), like a display manager (the RPM's `entanglement` policy module; by hand: `semanage fcontext`) |
| `/usr/share/gnome-shell/modes/entanglement.json` | GNOME Shell's mode in Entanglement sessions: no "screen is being shared" button |
| `/usr/lib/systemd/system/entanglement-session@.service` | one per user's session |
| `/etc/pam.d/entanglement` | account checks and the session; no password (SSH did that) |
| `/usr/share/polkit-1/rules.d/49-entanglement.rules` | see below |
| `/etc/entanglement/entanglement.conf` | session limit (25), disconnected timeout, default desktop and size; web access port and certificate |
| `/usr/libexec/entanglement-web`, `/usr/lib/systemd/system/entanglement-web.service`, `/usr/share/entanglement/web/` | web access (off until enabled) |

The polkit rules let users start and end their own session, and quietly
refuse firmware, software-source, network and power actions to everyone
who is not at the server's own screen and keyboard, so that remote
sessions do not ask for administrator passwords. Over SSH this means
administrators use sudo for these.

The server needs GNOME or KDE Plasma (6) and nothing running on its own
screen is required. For shared folders it needs sshfs; for web access,
noVNC (`novnc`). For moving pictures it uses an H.264 encoder for
GStreamer if there is one: VA-API or NVIDIA hardware, x264, or OpenH264
(`gstreamer1-plugin-openh264` on Fedora, from Cisco's repository). A user can have only one desktop session: GNOME and
Plasma do not allow two for the same user.

## Connecting

Install the client (`sudo ./packaging/install-client.sh` after building)
and start **Entanglement**, or `entanglement user@server` (`server:port` for
another SSH port). It uses the system's `ssh`, so `~/.ssh/config`, keys and
the SSH agent apply; passwords and new host keys are asked in its window.
The screen choice is a large window or full screen, sized to the screen
the client is on. The session's screen then follows the window: resize,
maximize or go full screen and the remote desktop takes the new size (on
GNOME and Plasma). With **Resize Session with Window** turned off in the
menu, the picture is scaled down to fit instead.

In the window, **F8** opens the menu: full screen, resizing the session
with the window, sound, microphone, send F8, disconnect
(the session goes on), log out of the session. Full screen, the desktop's
own shortcuts (Super, Alt+Tab) go to the remote desktop, and resting the
pointer at the top edge brings back the title bar with the menu and "leave
full screen". When F8 is taken (inside a ThinLinc or another VNC session,
whose own menu is on F8), pick another menu key in the login window or
with `--menu-key F9` (F8–F12, Pause or None). `ENTANGLEMENT_TRACE=1` makes
the client log pointer positions and size requests.

Copy and paste works both ways for text. What is copied on the client
computer goes to the session only while the Entanglement window is the
active one (or when it becomes active).

While much of the screen keeps changing (a video, scrolling, a window
being dragged), it comes as H.264, if the server has an encoder and the
viewer a decoder (the client: GStreamer's VA-API, NVIDIA, libav or
OpenH264 decoder; browsers: WebCodecs; TigerVNC 1.14 and newer); a
moment after it stops, the screen is sent again without loss.

The session's keyboard layout follows the client computer's (GTK 4.18 and
newer tell it): it is put first in the user's own list of layouts for as
long as the session runs, and the list is put back when the session ends.
GNOME and Plasma type only what the session's layout has, so with other
viewers (TigerVNC, browsers), whose layout is not known, the session's
layout should match the keyboard in use.

Sound travels in the same SSH connection. Each session has its own
"Entanglement" speakers and microphone (made its defaults): what the
session plays comes out of the client computer (**Play Sound**, on unless
turned off), and while an application in the session records, the client's
microphone is recorded and sent, but only after **Use Microphone** has
been turned on in the menu. Sound goes as Opus (about 130 kbit/s; the
microphone about 32 kbit/s), as it does to browsers; other VNC viewers get
it uncompressed (1.5 Mbit/s). The client plays and records with `pw-cat`
(`pipewire-utils` on Fedora, `pipewire-bin` on Debian/Ubuntu).

**Share a Folder…** in the menu shares one folder of the client computer
with the session, now and in later connections, until **Stop Sharing the
Folder**. It appears in the session as `~/Entanglement/NAME` while the
client is connected; with **Read-Only** on, the session can read it but
not change it. The client serves it with OpenSSH's `sftp-server`
inside a bubblewrap sandbox that holds only that folder (and the system's
programs, read-only), so the server cannot reach any other file of the
client computer. The client needs `bwrap` (`bubblewrap`) and
`sftp-server` (`openssh-server` on Fedora, `openssh-sftp-server` on
Debian/Ubuntu); the server needs `sshfs` (`fuse-sshfs` on Fedora, `sshfs`
on Debian/Ubuntu).

Text, formatted text and pictures copied on either side can be pasted on
the other; **Share Clipboard**
in the menu turns that off (and on again). On a HiDPI screen the session
has the screen's pixels, and the remote pointer is shown at its size in
the session (smaller too when the picture is scaled down to fit).

Without the client, any VNC viewer works through socat:

```
socat TCP-LISTEN:5900,bind=127.0.0.1 EXEC:"ssh user@server entanglement-connect"
vncviewer localhost::5900
```

The first connection starts the session (a few seconds); later ones
return to it. Options for a new session: `entanglement-connect --desktop
plasma --size 1920x1080` (the default desktop and size are set in
`/etc/entanglement/entanglement.conf`). `ssh user@server entanglement-connect --status` shows the
session, `--end` logs out of it.

### In a browser

On the server, as root: `systemctl enable --now entanglement-web`, and
open its port in the firewall (`firewall-cmd --add-port=8443/tcp
--permanent && firewall-cmd --reload`). Users then go to
`https://SERVER:8443/` and log in with the same user name and password as
over SSH; the SSH server must allow password (or keyboard-interactive)
logins from the server itself (`Match Address 127.0.0.1,::1` in
`sshd_config` can allow them only there). Other questions the SSH server
asks, such as a one-time code, are shown on the page.

Without `web_certificate` and `web_key` in `entanglement.conf`, the
service makes a self-signed certificate, which browsers warn about; the
comments in `entanglement-web.service` show how to give it one only root
can read (Let's Encrypt). After 10 failed logins from one address in 15
minutes, logins from it are refused for a while.

In the browser, the session follows the window's size; the tab at the
top of the screen opens a menu (full screen, Ctrl+Alt+Del, the clipboard,
disconnecting and logging out). Text, formatted text and pictures copied
in the session go to the browser's clipboard. What is copied on the client computer goes to the
session when the page comes back to the front in Chromium-based browsers
(after allowing it once); in others, through the menu's clipboard box.
Sound plays in the browser (**Play Sound** in the menu, on unless
turned off) and, after **Use Microphone** is turned on, the browser's
microphone is used while an application in the session records (the
browser asks for permission first; 🎙 on the menu tab shows when it is
in use). Sound goes as Opus where the browser has WebCodecs (current
Chromium-based browsers, Firefox, Safari), and uncompressed otherwise.
Shared folders are not available in the browser.

Logs: `journalctl -u entanglement-web` (web logins) and
`journalctl -t entanglement-session` (the session, the agent and the
desktop). `Environment=ENTANGLEMENT_TRACE=1` in a drop-in for
`entanglement-session@.service` logs every input event and screen update.

## Testing

Sessions need root on the server, so development happens in a virtual
machine: see [vm/README.md](vm/README.md).

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
