#!/usr/bin/python3
# Stage 0 spike: start a headless Wayland desktop session for a user, the
# way the broker will: a real logind session opened through PAM by a system
# service, then GNOME or Plasma started in it with no screen.
#
# Must run as root from a system service, not from inside someone's login
# (PAM would otherwise attach to that login's session), and as SELinux
# type xdm_t like a display manager:
#   chcon -t xdm_exec_t start_session.py
#   systemd-run --unit=ent-USER start_session.py --user USER --desktop plasma
#
# Based on GDM's gdm-headless-login-session.
# SPDX-License-Identifier: GPL-3.0-or-later

import argparse
import os
import pwd
import signal
import sys

import pam

DESKTOPS = {
    # name: (XDG_SESSION_DESKTOP, XDG_CURRENT_DESKTOP, command)
    "gnome": ("gnome", "GNOME", ["/usr/bin/gnome-session"]),
    "plasma": ("KDE", "KDE", ["/usr/bin/startplasma-wayland"]),
}

# Plasma: KWin is started by a user unit; a runtime drop-in (gone at
# logout) makes it render to a virtual screen instead of a real one.
KWIN_DROPIN = """[Service]
ExecStart=
ExecStart=/usr/bin/kwin_wayland_wrapper --xwayland --virtual --width {w} --height {h}
"""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--user", required=True)
    ap.add_argument("--desktop", choices=DESKTOPS, default="gnome")
    ap.add_argument("--size", default="1280x800")
    ap.add_argument("--log", help="session output (default: the journal)")
    a = ap.parse_args()
    w, h = (int(x) for x in a.size.split("x"))
    desktop, current, command = DESKTOPS[a.desktop]

    env = {
        "XDG_SESSION_TYPE": "wayland",
        "XDG_SESSION_CLASS": "user",
        "XDG_SESSION_DESKTOP": desktop,
    }
    p = pam.pam()
    for k, v in env.items():
        p.putenv(f"{k}={v}")
    # gdm-autologin: account and session checks, no password (the broker
    # will have checked the user through SSH already).
    if not p.authenticate(a.user, "", service="gdm-autologin", call_end=False):
        sys.exit(f"PAM: {p.reason}")
    for k, v in env.items():
        p.putenv(f"{k}={v}")
    if p.open_session() != pam.PAM_SUCCESS:
        sys.exit("PAM: could not open the session")

    user = pwd.getpwnam(a.user)
    senv = {
        "PATH": "/usr/local/bin:/usr/bin",
        "HOME": user.pw_dir,
        "USER": a.user,
        "LOGNAME": a.user,
        "SHELL": user.pw_shell,
        "LANG": os.environ.get("LANG", "C.UTF-8"),
        "XDG_CURRENT_DESKTOP": current,
    }
    senv.update(p.getenvlist())
    runtime = senv.get("XDG_RUNTIME_DIR", f"/run/user/{user.pw_uid}")
    senv.setdefault("XDG_RUNTIME_DIR", runtime)
    senv.setdefault("DBUS_SESSION_BUS_ADDRESS", f"unix:path={runtime}/bus")
    print("session environment:", {k: v for k, v in senv.items() if k.startswith(("XDG", "DBUS"))}, flush=True)

    out = os.open(a.log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644) if a.log else None
    pid = os.fork()
    if pid == 0:
        os.setsid()
        null = os.open("/dev/null", os.O_RDONLY)
        os.dup2(null, 0)
        if out is not None:
            os.dup2(out, 1)
            os.dup2(out, 2)
        os.initgroups(a.user, user.pw_gid)
        os.setgid(user.pw_gid)
        os.setuid(user.pw_uid)
        os.chdir(user.pw_dir)
        if a.desktop == "plasma":
            d = f"{runtime}/systemd/user/plasma-kwin_wayland.service.d"
            os.makedirs(d, exist_ok=True)
            with open(f"{d}/entanglement.conf", "w") as f:
                f.write(KWIN_DROPIN.format(w=w, h=h))
            os.spawnvpe(os.P_WAIT, "systemctl", ["systemctl", "--user", "daemon-reload"], senv)
        os.execvpe(command[0], command, senv)

    signal.signal(signal.SIGTERM, lambda s, f: os.kill(pid, s))
    _, status = os.waitpid(pid, 0)
    print("session ended:", status, flush=True)
    p.close_session()
    p.end()


if __name__ == "__main__":
    main()
