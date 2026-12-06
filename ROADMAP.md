# Entanglement roadmap

## 0. Can it be done? (feasibility tests in the VM) — done 2026-12-05
Yes, on both desktops: see [spikes/README.md](spikes/README.md).
- A headless GNOME Shell session with a virtual monitor, started for a
  user outside of GDM; capture its screen through Mutter's ScreenCast API
  and click into it through the RemoteDesktop API / libei.
- The same for a headless KWin + Plasma session (KWin's virtual backend,
  its screencast protocol, input through libei or fake-input).
- Find out which pieces need a logind session, and how the broker can open
  one (PAM with pam_systemd, as a display manager does).

## 1. First working session — done 2026-12-05
- Session agent (`agent/`): Mutter remote desktop session with a virtual
  monitor → PipeWire → VNC (RFB 3.8: raw and ZRLE, changed 64×64 tiles
  only) on a Unix socket in the user's runtime folder.
- Keyboard and pointer (buttons, wheel) through Mutter's D-Bus input
  methods, which take X keysyms directly; held keys and buttons are let go
  when a viewer disconnects.
- Tested with TigerVNC through an SSH tunnel: clicking, typing (with
  Shift), using an application, disconnecting and reconnecting to the
  unchanged session. Under 1 % CPU and 60 MB for the agent; a full
  1280×800 screen is about 0.7 MB, small changes a few hundred bytes.
- Left for later stages: the pointer drawn into the picture (a VNC cursor
  shape would feel faster), changing the screen size (stage 4), JPEG/H.264
  for photo-like content (stage 7), libei input (with Plasma, stage 3).
- Watch: in the very first test the pointer once landed at the left edge
  instead of where it was sent; it did not happen again in later tests.

## 2. Sessions over SSH — done 2026-12-05
- No broker daemon: systemd runs one `entanglement-session@USER` unit per
  session; `entanglement-session` (root, SELinux `xdm_t`) opens the PAM
  and logind session (PAM service `entanglement`, `auth` only for root),
  starts the desktop and the agent as the user, restarts the agent, ends
  everything at logout.
- `entanglement-connect` over SSH: starts the user's own unit (polkit),
  waits for the agent, relays VNC over the SSH connection; `--status`,
  `--end`, `--socket-path`; errors (server full, other desktop session,
  expired password) are shown to the user.
- `/etc/entanglement/entanglement.conf`: `max_sessions` (25),
  `disconnected_timeout` (minutes, 0 = never), default desktop and size.
- polkit: no administrator prompts in remote sessions (firmware, software
  sources, Flatpak metadata, network, power). A rule that asks logind
  which session a request comes from (`polkit.spawn`) blocked polkit for
  up to 100 s while GNOME started, so the rule uses "not local" instead.
- Tested in the VM: start over SSH (3 s), reconnect to the same session,
  agent restart after a crash, logout from GNOME cleans up, `--end`, the
  session limit, the disconnected timeout, refusal when the user already
  has another desktop session.
- Later: the "screen is being shared" indicator GNOME shows in remote
  sessions; a Debian PAM file; an SELinux policy module instead of the
  `xdm_exec_t` label.

## 3. KDE Plasma — done 2026-12-05
- The agent picks its backend from `XDG_CURRENT_DESKTOP`. On Plasma it
  talks to KWin's Wayland socket (found in the user's systemd environment):
  the screen from `zkde_screencast_unstable_v1` (PipeWire, the pointer drawn
  in), input through `org_kde_kwin_fake_input`. KWin runs with its virtual
  backend at the session size.
- VNC sends key symbols, KWin wants key codes: the agent turns one into the
  other with the session's own keyboard layout (the XKB keymap KWin gives
  every client), so non-US layouts work. It presses or lets go of Shift
  and AltGr itself when a symbol needs another level than the viewer
  holds (`@`, `<` on the ISO key).
- Ending a session stops the user's `graphical-session.target` too: Plasma's
  services (KWin, plasmashell…) are systemd user services that outlive
  `startplasma-wayland` when the user also has an SSH login. A new session
  clears such leftovers first. (systemctl runs through `sh`: started
  directly in the user's SELinux context it runs in secure-execution mode
  and ignores `XDG_RUNTIME_DIR`.)
- `ENTANGLEMENT_TRACE` set on the unit now reaches the agent.
- Tested in the VM: start over SSH, the launcher, typing every printable
  ASCII character, Shift+Enter, Ctrl+End, the wheel, reconnecting to the
  same session, logout (8 s; an unsaved document holds it up as on a
  local desktop), `--end` leaves nothing running; GNOME unchanged.
- Like a local desktop, Plasma locks the screen after 5 minutes without
  input; the user unlocks with their password.
- Later: KWin's libei input (`org.kde.KWin.EIS.RemoteDesktop`) once
  fake_input goes away; leaving Plasma's on-screen keyboard and polkit
  agent out of remote sessions (about 500 MB of the 1.3 GB a session
  uses); the Wayland keymap changes when the user switches layouts are
  followed, but not yet tested.

## 4. Linux client
- GTK4 login window: server, user, password or SSH key, desktop choice.
- Opens the SSH connection and shows the desktop (TigerVNC's viewer at
  first, then a built-in viewer); the session follows the window size;
  full screen.

## 5. Sound
- Playback and microphone through the SSH connection (PipeWire's
  PulseAudio protocol, as a start).

## 6. Clipboard and files
- Copy and paste between the client and the session.
- Sharing a folder of the client computer with the session.

## 7. Web client
- HTTPS login page served by the server; the desktop in the browser
  (noVNC); sound over a WebSocket (Opus).
- Faster video (H.264, hardware encoding where available).

## 8. Packages and administration
- RPM and .deb packages, a configuration file, a list of sessions with
  "end session" for the administrator.
