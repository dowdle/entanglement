# Stage 0: feasibility tests

Throw-away programs that answered "can it be done?" before the real code.
Tested 2026-12-05 in the test VM (Fedora 45, GNOME 51.1, Plasma 6.8.4).
**Result: everything needed works on both desktops.**

| Program | What it does |
|---|---|
| `start_session.py` | Starts a headless GNOME or Plasma session for a user, as the broker will |
| `gnome_capture.py` | Streams a GNOME session's screen, sends keys and clicks |
| `kwin-spike/` + `kwin_capture.py` | The same for Plasma (Rust, Wayland protocols) |

## Findings

### Starting a session (the broker's job)
- A real logind session (`Type=wayland`, `Class=user`) is opened through
  PAM with `pam_systemd`, like GDM's own `gdm-headless-login-session`. The
  user gets a runtime folder, D-Bus, PipeWire and their systemd user
  manager, with no seat and no screen.
- **It must be started by a system service**, not from inside someone's
  login: PAM otherwise attaches the new "session" to that login (it
  happened with `sudo` from an SSH login: no runtime folder, no D-Bus).
- **SELinux:** a plain service (`unconfined_service_t`) may not start a
  user session; a display manager (`xdm_t`) may. Labelling the program
  `xdm_exec_t`, like `/usr/sbin/gdm`, works. The broker needs that label
  or its own small policy module. (GNOME's own `gnome-headless-session@`
  unit fails on Fedora 45 for exactly this reason.)
- PAM service `gdm-autologin` does the account and session checks without
  a password. The broker should ship its own PAM file
  (`/etc/pam.d/entanglement`), since the user is checked through SSH.
- **GNOME:** `gnome-session` in such a session runs GNOME Shell headless
  with no monitors at all.
- **Plasma:** KWin is started by the user unit `plasma-kwin_wayland.service`.
  A drop-in in the user's *runtime* folder
  (`$XDG_RUNTIME_DIR/systemd/user/plasma-kwin_wayland.service.d/`, gone at
  logout) adds `--virtual --width W --height H`. Normal logins of the same
  user are not affected.

### Screen and input
- **GNOME:** Mutter's D-Bus APIs. `RemoteDesktop.CreateSession`, then a
  linked `ScreenCast` session with `RecordVirtual`: a virtual monitor of
  the size the stream reader asks for (1280×800 here), delivered as a
  PipeWire stream. Input through `NotifyPointerMotionAbsolute`,
  `NotifyPointerButton`, `NotifyKeyboardKeysym`. `ConnectToEIS` gives a
  libei socket.
- **Plasma:** Wayland protocols `zkde_screencast_unstable_v1`
  (`stream_output` gives a PipeWire node) and `org_kde_kwin_fake_input`
  (absolute pointer, buttons, keys). KWin also offers libei through
  D-Bus: `org.kde.KWin.EIS.RemoteDesktop.connectToEIS`.
- Neither desktop asked for permission: both APIs are open to the session's
  own user, with no portal dialog.
- Verified with frame grabs: the pointer lands on the exact spot, clicks
  close dialogs, Super opens the overview (GNOME) and the launcher
  (Plasma).

### Sound
- Each session has its own PipeWire, WirePlumber and pipewire-pulse,
  playing into a null sink (no sound card). This is where Entanglement
  will connect.

### Things the broker must deal with
- **polkit:** headless sessions have no seat, so they are not "active
  local" sessions and get password prompts for things a desktop normally
  allows: firmware refresh (GNOME Software/fwupd), network control
  (Plasma). The fix is a polkit rule for Entanglement sessions, and/or
  turning these background jobs off in remote sessions.
- First-login welcome tours on both desktops (harmless).
- **Memory:** GNOME about 0.4 GB, Plasma about 1.3 GB per session, with
  software rendering. Plasma's on-screen keyboard (260 MB) and polkit agent
  (220 MB) are candidates to turn off. A 25-user server needs real memory:
  roughly 10–35 GB for the desktops alone, depending on the mix.
- Changing the screen size: GNOME's virtual monitor follows the stream
  size. Plasma's virtual output needs another way (output management):
  to be tested in stage 1 or 3.
