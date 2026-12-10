#!/bin/sh
# Installs built Entanglement (cargo build --release) into DESTDIR, laid out
# for packages: the RPM spec and build-deb.sh use it.
#
#   packaging/stage.sh DESTDIR [fedora|debian]
#
# NO_CLIENT=1 leaves the client out (where it is not built: Enterprise
# Linux 9).
#
# The second argument picks the PAM file (Fedora's includes system-auth,
# Debian's the common-* files); Debian also gets a udev rule opening the
# GPU's render nodes to remote sessions, as newer systemd does.
#
# SPDX-License-Identifier: GPL-3.0-or-later
set -eu
D=$1
FLAVOUR=${2:-fedora}
cd "$(dirname "$(readlink -f "$0")")/.."
T=${TARGET_DIR:-target/release}

# Server
install -D -m 755 "$T/entanglement-agent" "$D/usr/bin/entanglement-agent"
install -D -m 755 "$T/entanglement-connect" "$D/usr/bin/entanglement-connect"
install -D -m 755 "$T/entanglement-admin" "$D/usr/bin/entanglement-admin"
install -D -m 755 "$T/entanglement-session" "$D/usr/libexec/entanglement-session"
install -D -m 644 data/entanglement-session@.service "$D/usr/lib/systemd/system/entanglement-session@.service"
case $FLAVOUR in
    fedora) install -D -m 644 data/entanglement.pam "$D/etc/pam.d/entanglement" ;;
    debian)
        install -D -m 644 data/entanglement.pam.debian "$D/etc/pam.d/entanglement"
        install -D -m 644 data/70-entanglement-render.rules "$D/usr/lib/udev/rules.d/70-entanglement-render.rules"
        ;;
    *) echo "unknown flavour $FLAVOUR" >&2; exit 1 ;;
esac
install -D -m 644 data/49-entanglement.rules "$D/usr/share/polkit-1/rules.d/49-entanglement.rules"
# KWin lets the agent use its screen casting, input and clipboard protocols.
install -D -m 644 data/io.github.dowdle.Entanglement.Agent.desktop "$D/usr/share/applications/io.github.dowdle.Entanglement.Agent.desktop"
install -D -m 644 data/icons/io.github.dowdle.Entanglement.Agent.svg "$D/usr/share/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.Agent.svg"
install -D -m 644 data/entanglement.conf "$D/etc/entanglement/entanglement.conf"
install -D -m 644 data/entanglement-gnome-shell-mode.json "$D/usr/share/gnome-shell/modes/entanglement.json"
install -D -m 644 data/man/entanglement-connect.1 "$D/usr/share/man/man1/entanglement-connect.1"
install -D -m 644 data/man/entanglement-admin.8 "$D/usr/share/man/man8/entanglement-admin.8"
install -D -m 644 data/entanglement-admin.bash-completion "$D/usr/share/bash-completion/completions/entanglement-admin"
install -D -m 644 data/man/entanglement-agent.8 "$D/usr/share/man/man8/entanglement-agent.8"
install -D -m 644 data/man/entanglement.conf.5 "$D/usr/share/man/man5/entanglement.conf.5"
# Connection records (when turned on): root only.
install -d -m 700 "$D/var/lib/entanglement"

# Web access
install -D -m 755 "$T/entanglement-web" "$D/usr/libexec/entanglement-web"
install -D -m 644 data/entanglement-web.service "$D/usr/lib/systemd/system/entanglement-web.service"
install -d -m 755 "$D/usr/share/entanglement/web"
install -m 644 web/assets/* "$D/usr/share/entanglement/web/"

# Client
[ "${NO_CLIENT:-}" = 1 ] && exit 0
install -D -m 755 "$T/entanglement" "$D/usr/bin/entanglement"
install -D -m 644 data/io.github.dowdle.Entanglement.desktop "$D/usr/share/applications/io.github.dowdle.Entanglement.desktop"
install -D -m 644 data/icons/io.github.dowdle.Entanglement.svg "$D/usr/share/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.svg"
install -D -m 644 data/io.github.dowdle.Entanglement.metainfo.xml "$D/usr/share/metainfo/io.github.dowdle.Entanglement.metainfo.xml"
install -D -m 644 data/man/entanglement.1 "$D/usr/share/man/man1/entanglement.1"
