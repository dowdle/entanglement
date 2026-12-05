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

## 1. First working session
- Session agent: PipeWire screen stream → VNC (RFB) server on a local
  socket; VNC keyboard and mouse → libei.
- One user, GNOME, viewed with an existing VNC viewer through an SSH
  tunnel.

## 2. Broker
- Log in over SSH, start a session or reconnect to the running one.
- Disconnect leaves the session running; logging out ends it.
- Session limit (25 by default), idle timeout, one session per user.

## 3. KDE Plasma
- The Plasma backend of the session agent; the user picks GNOME or Plasma.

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
