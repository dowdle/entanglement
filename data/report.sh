#!/bin/bash
# Entanglement's troubleshooting report: gathers what is needed to find out
# why Entanglement misbehaves on this computer (a server, a computer with
# the client, or both) into one text file to send to whoever is helping.
#
# Built into two programs, which run it with bash:
#   sudo entanglement-admin report [USER...]   (servers)
#   entanglement --report                      (computers with the client)
# They set ENT_REPORT_VERSION and ENT_REPORT_COMMAND; the arguments are the
# users to look at closely (their desktop session, systemd, PipeWire,
# logs). Without any: those with a session, the one running sudo and,
# without root, yourself. Without root the report sees less.
#
# It only reads: it changes nothing. It leaves out passwords, SSH keys and
# private keys, but has host names, user names and addresses in it.
#
# SPDX-License-Identifier: GPL-3.0-or-later

VERSION=${ENT_REPORT_VERSION:-?}
COMMAND=${ENT_REPORT_COMMAND:-entanglement-report}
set -u
export LC_ALL=C.UTF-8 SYSTEMD_PAGER= SYSTEMD_COLORS=0 PAGER=cat

ROOT=no
[ "$(id -u)" = 0 ] && ROOT=yes
HOST=$(hostname 2>/dev/null || cat /etc/hostname)
OUT=$PWD/entanglement-report-$HOST-$(date +%Y%m%d-%H%M%S).txt
if ! { exec 3>"$OUT"; } 2>/dev/null; then
    OUT=${TMPDIR:-/tmp}/$(basename "$OUT")
    exec 3>"$OUT" || exit 1
fi
# Theirs, so whoever ran sudo can attach it. (Only once it is open: in /tmp
# root may not open another user's file.)
[ $ROOT = yes ] && [ -n "${SUDO_UID:-}" ] && chown "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$OUT" 2>/dev/null

have() { command -v "$1" >/dev/null 2>&1; }

section() {
    printf '\n\n==================== %s ====================\n' "$*" >&3
    printf '  %s\n' "$*" >&2
}

# Runs a command (through sh: pipes are fine) for at most 20 seconds and
# writes it and what it printed into the report.
run() {
    printf '\n$ %s\n' "$*" >&3
    timeout 20 sh -c "$*" </dev/null >&3 2>&1
    local rc=$?
    [ $rc = 0 ] || printf '[exit status %s]\n' "$rc" >&3
}

# A file's contents, if it is there.
show() {
    for f in "$@"; do
        if [ -r "$f" ]; then
            printf '\n--- %s\n' "$f" >&3
            cat "$f" >&3 2>&1
        elif [ -e "$f" ]; then
            printf '\n--- %s (cannot read it)\n' "$f" >&3
        fi
    done
}

# As USER, with their systemd and D-Bus (root, or USER themselves; their
# systemd must be running).
as_user() {
    local u=$1 uid
    shift
    uid=$(id -u "$u")
    # The report shows the command as written; it runs in a shell of the user's.
    printf '\n$ (as %s) %s\n' "$u" "$*" >&3
    if [ "$(id -u)" = "$uid" ]; then
        timeout 20 env XDG_RUNTIME_DIR="/run/user/$uid" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" sh -c "$*" </dev/null >&3 2>&1
    else
        timeout 20 runuser -u "$u" -- env XDG_RUNTIME_DIR="/run/user/$uid" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" \
            sh -c "$*" </dev/null >&3 2>&1
    fi
    local rc=$?
    [ $rc = 0 ] || printf '[exit status %s]\n' "$rc" >&3
}

# USER's systemd has UNIT active (quietly).
user_has() {
    local uid
    uid=$(id -u "$1")
    if [ "$(id -u)" = "$uid" ]; then
        timeout 5 systemctl --user -q is-active "$2" 2>/dev/null
    else
        timeout 5 runuser -u "$1" -- env XDG_RUNTIME_DIR="/run/user/$uid" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" \
            systemctl --user -q is-active "$2" 2>/dev/null
    fi
}

SERVER=no CLIENT=no WEB=no
[ -x /usr/bin/entanglement-connect ] && SERVER=yes
[ -x /usr/bin/entanglement ] && CLIENT=yes
[ -x /usr/libexec/entanglement-web ] && WEB=yes

echo "Writing the report to $OUT ..." >&2
{
    echo "Entanglement troubleshooting report ($COMMAND, Entanglement $VERSION)"
    echo "Made: $(date -R)   on: $HOST   as root: $ROOT"
    echo "Server installed: $SERVER   web access: $WEB   client: $CLIENT"
    echo
    echo "It has no passwords or keys, but has host names, user names and"
    echo "addresses: look it over before posting it in public."
    [ $ROOT = yes ] || echo "NOT run as root: with sudo it sees more (other users, SELinux denials)."
} >&3

# ---------------------------------------------------------------- system
section "System"
run 'cat /etc/os-release'
run 'uname -a'
run 'uptime'
have systemd-detect-virt && run 'systemd-detect-virt'
run 'nproc; free -h'
run 'df -h / /home /tmp /run 2>/dev/null'
run 'systemctl get-default; systemctl is-system-running'
run 'systemctl is-active gdm sddm lightdm display-manager 2>/dev/null; true'
have getenforce && run 'getenforce'
have aa-status && [ $ROOT = yes ] && run 'aa-status 2>&1 | head -4'
run 'ls -l /dev/dri 2>/dev/null'
have lspci && run "lspci -nnk | grep -A3 -Ei 'vga|3d|display'"
run 'cat /proc/cmdline'

section "Packages"
# Package names and patterns, quoted for the shell that run uses.
quoted() { printf "'%s' " "$@"; }
if have rpm; then
    run "rpm -qa --qf '%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}\n' $(quoted 'entanglement*' gnome-shell mutter 'gnome-session*' gdm plasma-workspace 'kwin*' kscreen 'libkscreen*' 'pipewire*' wireplumber 'xdg-desktop-portal*' gtk4 libadwaita 'gstreamer1*' openh264 'ffmpeg-free' 'libavcodec-free' novnc 'openssh*' fuse-sshfs bubblewrap selinux-policy polkit systemd pam) | sort"
    run "rpm -qa 'entanglement*' --qf '%{NAME}-%{VERSION}-%{RELEASE} installed %{INSTALLTIME:date}\n'"
    run "rpm -qa --last | grep -Ei 'gnome-shell|plasma-workspace|pipewire|wireplumber|mutter|kwin|entanglement' | head -20"
    run 'rpm -V entanglement-server entanglement-web entanglement-client 2>&1 | grep -v "is not installed"; true'
    have dnf && run 'dnf repolist 2>/dev/null'
fi
if have dpkg-query; then
    run "dpkg-query -W -f='\${db:Status-Abbrev} \${Package} \${Version}\n' $(quoted 'entanglement*' gnome-shell mutter 'gnome-session*' gdm3 plasma-workspace 'kwin*' 'pipewire*' wireplumber 'xdg-desktop-portal*' libgtk-4-1 libadwaita-1-0 'gstreamer1.0-*' novnc 'openssh-*' sshfs bubblewrap polkitd systemd) 2>/dev/null | grep '^ii'"
    run 'ls -lt /var/lib/dpkg/info/*.list | head -15'
    have debsums && run 'debsums -s entanglement-server entanglement-web entanglement-client 2>&1'
fi

# ---------------------------------------------------------------- server
if [ $SERVER = yes ]; then
    section "Server: settings and sessions"
    run 'entanglement-admin config'
    run 'entanglement-admin list'
    run 'ls -la /run/entanglement/sessions/ 2>/dev/null'
    for f in /run/entanglement/sessions/*; do show "$f"; done
    run 'systemctl list-units --all --no-pager "entanglement*"'
    run "systemctl status --no-pager -l 'entanglement-session@*' 2>/dev/null | head -80"
    run 'loginctl list-sessions --no-pager'
    run 'loginctl list-users --no-pager'

    section "Server: installed files"
    run 'ls -lZ /usr/bin/entanglement* /usr/libexec/entanglement* 2>/dev/null || ls -l /usr/bin/entanglement* /usr/libexec/entanglement*'
    show /etc/pam.d/entanglement /usr/share/polkit-1/rules.d/49-entanglement.rules
    run 'ls -l /etc/polkit-1/rules.d/ /usr/share/polkit-1/rules.d/ 2>/dev/null'
    run 'ls -l /usr/share/gnome-shell/modes/ 2>/dev/null'
    have semodule && [ $ROOT = yes ] && run 'semodule -l | grep -i entanglement'
    have matchpathcon && run 'matchpathcon /usr/libexec/entanglement-session'
    show /usr/lib/udev/rules.d/70-entanglement-render.rules

    section "Server: logs"
    run 'journalctl -b --no-pager -o short-precise -t entanglement-session -n 400'
    run 'journalctl -b --no-pager -o short-precise -u "entanglement-session@*" -n 200'
    run "journalctl -b --no-pager -o short-precise -n 100 -u polkit 2>/dev/null | grep -i -E 'entanglement|error|fail' | tail -40"
    # Password guessing from the internet drowns the rest: count it by
    # address, then show what is left.
    local_noise='Failed password|Invalid user|authentication failure|password check failed|\[preauth\]|Unable to negotiate|Connection (closed|reset) by [0-9a-f.:]+ port|banner exchange|Did not receive identification|Received disconnect|Disconnected from'
    run "echo 'Failed or unfinished SSH logins this boot: log lines by address'; journalctl -b --no-pager -o cat -u sshd -u ssh 2>/dev/null | grep -E 'Failed password|Invalid user|Unable to negotiate|\[preauth\]' | grep -oE '(from|by( invalid user [^ ]+| authenticating user [^ ]+)?) [0-9a-f.:]+ port' | grep -oE '[0-9a-f.:]+ port' | sed 's/ port//' | sort | uniq -c | sort -rn | head -10"
    run "journalctl -b --no-pager -o short-precise -n 20000 -u sshd -u ssh 2>/dev/null | grep -v -E '$local_noise' | tail -40"
    if [ $ROOT = yes ]; then
        if have ausearch; then
            run 'ausearch -m avc,user_avc,selinux_err -ts boot --input-logs 2>&1 | tail -60'
        fi
        run "journalctl -b --no-pager -k -n 5000 | grep -E 'avc:|apparmor=\"DENIED\"' | tail -30"
    fi

    section "Server: network"
    run "ss -ltnp 2>/dev/null | grep -E ':22 |:8443 |sshd|entanglement'"
    run 'systemctl is-active firewalld ufw nftables 2>/dev/null; true'
    if have firewall-cmd && systemctl -q is-active firewalld; then
        run 'firewall-cmd --list-all'
    elif have ufw && [ $ROOT = yes ]; then
        run 'ufw status verbose'
    fi
    [ $ROOT = yes ] && have sshd && run "sshd -T 2>/dev/null | grep -Ei '^(port|listenaddress|passwordauthentication|kbdinteractiveauthentication|pubkeyauthentication|usepam|allowusers|allowgroups|denyusers|denygroups|permitrootlogin|subsystem|maxsessions|maxstartups|allowstreamlocalforwarding|disableforwarding) '"
fi

if [ $WEB = yes ]; then
    section "Web access"
    run 'systemctl status --no-pager -l entanglement-web'
    run 'journalctl -b --no-pager -o short-precise -u entanglement-web -n 150'
    run 'ls -l /var/lib/entanglement-web/ 2>/dev/null'
    have openssl && run "openssl x509 -noout -subject -issuer -dates -ext subjectAltName -in /var/lib/entanglement-web/self-signed.crt 2>/dev/null"
fi

# ---------------------------------------------------------------- users
USERS=("$@")
if [ ${#USERS[@]} = 0 ]; then
    for f in /run/entanglement/sessions/*; do
        [ -f "$f" ] && USERS+=("$(basename "$f")")
    done
    [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != root ] && USERS+=("$SUDO_USER")
    [ $ROOT = no ] && USERS+=("$(id -un)")
fi
# Each once.
mapfile -t USERS < <(printf '%s\n' "${USERS[@]}" | awk 'NF && !seen[$0]++')

for u in "${USERS[@]}"; do
    if ! id "$u" >/dev/null 2>&1; then
        section "User $u: no such user"
        continue
    fi
    uid=$(id -u "$u")
    home=$(getent passwd "$u" | cut -d: -f6)
    rt=/run/user/$uid
    me=no
    [ "$(id -u)" = "$uid" ] && me=yes
    section "User $u (uid $uid)"
    run "id '$u'"
    run "loginctl show-user '$u' -p State -p Linger -p Sessions -p Display -p RuntimePath 2>&1"
    run "loginctl list-sessions --no-pager | awk 'NR==1 || \$3==\"$u\"'"
    for s in $(loginctl list-sessions --no-legend 2>/dev/null | awk -v u="$u" '$3==u {print $1}'); do
        run "loginctl show-session $s -p Id -p Type -p Class -p State -p Service -p Remote -p Desktop -p Leader -p Timestamp"
    done
    [ -d /var/lib/systemd/linger ] && run "ls /var/lib/systemd/linger/"
    if [ $ROOT = yes ] || [ $me = yes ]; then
        # (FUSE mounts such as doc and gvfs refuse even root: left out.)
        run "ls -la '$rt' 2>&1 | grep -v -E 'Permission denied|^d\\?'; ls -la '$rt/entanglement' 2>&1"
        show "$rt/entanglement/viewers" "$rt/entanglement/request"
        run "ls -la '$rt/systemd/user' 2>/dev/null; find '$rt/systemd/user' -name '*.conf' -exec sh -c 'echo \"--- \$1\"; cat \"\$1\"' _ {} \\; 2>/dev/null; true"
        show "$home/.config/entanglement/client.conf"
        [ -d "$home/.config/systemd/user" ] && run "ls -la '$home/.config/systemd/user'"
    fi
    if { [ $ROOT = yes ] || [ $me = yes ]; } && [ -S "$rt/bus" ]; then
        section "User $u: their systemd"
        as_user "$u" systemctl --user is-system-running
        as_user "$u" systemctl --user --no-pager --failed
        as_user "$u" "systemctl --user --no-pager status pipewire.socket pipewire.service pipewire-pulse.socket pipewire-pulse.service wireplumber.service 2>&1 | grep -E '^[^ ]|Loaded:|Active:|Main PID:'"
        as_user "$u" "systemctl --user is-enabled pipewire.socket pipewire-pulse.socket wireplumber.service"
        as_user "$u" "systemctl --user --no-pager list-units --type=service --type=target --state=active 'org.gnome.Shell*' 'gnome-session*' 'plasma*' 'graphical-session*' 'xdg-desktop-portal*'"
        as_user "$u" "systemctl --user show-environment | grep -E '^(XDG_|WAYLAND_DISPLAY|DISPLAY|DESKTOP_SESSION|GNOME_SHELL_SESSION_MODE|KDE_|QT_QPA|GDK_BACKEND)'"
        as_user "$u" "systemctl --user --no-pager list-unit-files --state=masked; true"
        have pw-cli && as_user "$u" "pw-cli info 0 2>&1 | head -15"
        have wpctl && as_user "$u" "wpctl status 2>&1 | head -40"
        have gdbus && as_user "$u" "gdbus call --session -d org.gnome.Mutter.DisplayConfig -o /org/gnome/Mutter/DisplayConfig -m org.gnome.Mutter.DisplayConfig.GetCurrentState 2>&1 | grep -oE '[0-9]+x[0-9]+@[0-9.]+' | head -5"
        # (kscreen-doctor waits forever outside Plasma.)
        if user_has "$u" plasma-kwin_wayland.service; then
            have kscreen-doctor && as_user "$u" "WAYLAND_DISPLAY=\$(ls $rt | grep -m1 -E '^wayland-[0-9]+\$') QT_QPA_PLATFORM=wayland kscreen-doctor -o 2>&1 | sed \"s/\$(printf '\\033')\\[[0-9;]*m//g\" | head -20"
        fi
        have gsettings && as_user "$u" "for k in org.gnome.desktop.session:idle-delay org.gnome.desktop.screensaver:lock-enabled org.gnome.desktop.input-sources:sources; do echo \"\$k = \$(gsettings get \${k%%:*} \${k#*:} 2>&1)\"; done"
    elif [ $ROOT = yes ] || [ $me = yes ]; then
        printf '\n(%s has no running systemd user manager: not logged in anywhere.)\n' "$u" >&3
    fi
    if [ $ROOT = yes ] || [ $me = yes ]; then
        section "User $u: logs (this boot)"
        run "journalctl -b --no-pager -o short-precise _UID=$uid -n 20000 | grep -i -E 'entanglement|gnome-shell|mutter|kwin|plasma|pipewire|wireplumber|portal|remote.?desktop|screencast|fail|error|warn|crash|segfault|core dump' | grep -v -E 'kdeconnect|bluez|obex|geoclue|tracker|evolution' | tail -250"
        run "journalctl -b --no-pager -o short-precise -t systemd-coredump -n 50 2>/dev/null | grep -A3 -E 'Process .*\\(' | tail -60"
    fi
done

# ---------------------------------------------------------------- client
if [ $CLIENT = yes ]; then
    section "Client"
    run 'entanglement --version'
    run 'ssh -V'
    run 'echo "XDG_SESSION_TYPE=${XDG_SESSION_TYPE:-} XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-} DISPLAY=${DISPLAY:-} GSK_RENDERER=${GSK_RENDERER:-} GDK_SCALE=${GDK_SCALE:-} GST_PLUGIN_FEATURE_RANK=${GST_PLUGIN_FEATURE_RANK:-}"'
    if have gst-inspect-1.0; then
        run "gst-inspect-1.0 2>/dev/null | grep -i -E 'h264|h\\.264' | grep -i -E 'dec|parse'"
        run "gst-inspect-1.0 2>/dev/null | grep -i -E 'opus|pipewire|pulse' | head"
    fi
    have vulkaninfo && run 'vulkaninfo --summary 2>/dev/null | grep -E "deviceName|driverName|apiVersion" | head'
    have glxinfo && run 'glxinfo -B 2>/dev/null | grep -E "renderer|version string"; true'
    run "journalctl -b --no-pager -o short-precise -n 20000 _COMM=entanglement 2>/dev/null | tail -100"
    run "journalctl -b --no-pager -o short-precise -t systemd-coredump -n 50 2>/dev/null | grep -B2 -A25 -E 'Process .*\\(entanglement\\)' | tail -120"
fi

exec 3>&-
echo "Done: $OUT ($(wc -c < "$OUT") bytes)." >&2
echo "Look it over, then send or attach it." >&2
