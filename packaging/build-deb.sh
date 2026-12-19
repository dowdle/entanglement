#!/bin/bash
# Builds Entanglement's .deb packages (entanglement-server, -web, -client)
# from this source tree, for the Debian or Ubuntu release it runs on
# (Debian 13, Ubuntu 25.04 or newer: GTK 4.16 and libadwaita 1.5 are
# needed). Needs Rust 1.96 or newer (Debian 13's and Ubuntu 26.04's are
# older: rustup's works, also from Ubuntu's rustup package), dpkg-dev and
# the build dependencies. Packages built on Debian 13 also run on Ubuntu:
#
#   apt install build-essential dpkg-dev pkg-config clang \
#     libpipewire-0.3-dev libpam0g-dev libxkbcommon-dev libopus-dev \
#     libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
#     libgtk-4-dev libadwaita-1-dev
#
# The packages go to target/packages. NO_TESTS=1 skips the tests; set
# DEBFULLNAME and DEBEMAIL to name the packager.
#
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
# Files in packages: 0644 and 0755, whatever the builder's umask.
umask 022
cd "$(dirname "$(readlink -f "$0")")/.."
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The revision follows the RPM spec's Release (DEB_REVISION overrides it).
REV=${DEB_REVISION:-$(sed -n 's/^Release: *\([0-9][0-9.]*\).*/\1/p' packaging/entanglement.spec)}
ARCH=$(dpkg --print-architecture)
OUT=$PWD/target/packages
ROOT=$PWD/target/debroot
# The packager (Debian's usual DEBFULLNAME and DEBEMAIL).
MAINTAINER="${DEBFULLNAME:-Entanglement developers} <${DEBEMAIL:-entanglement@localhost}>"

cargo build --release --locked
[ "${NO_TESTS:-}" = 1 ] || cargo test --release --locked

rm -rf "$ROOT"
mkdir -p "$ROOT" "$OUT"
packaging/stage.sh "$ROOT/all" debian
find "$ROOT/all/usr/bin" "$ROOT/all/usr/libexec" -type f -exec strip --strip-unneeded {} +
gzip -9n "$ROOT"/all/usr/share/man/man*/*

# Moves these paths (relative to /) from the staged tree into package $1.
take() {
    local pkg=$1
    shift
    for p in "$@"; do
        mkdir -p "$ROOT/$pkg/$(dirname "$p")"
        mv "$ROOT/all/$p" "$ROOT/$pkg/$p"
    done
}
take entanglement-server usr/bin/entanglement-agent usr/bin/entanglement-connect usr/bin/entanglement-admin \
    usr/libexec/entanglement-session usr/lib/systemd/system/entanglement-session@.service \
    etc/pam.d/entanglement etc/entanglement usr/share/polkit-1 \
    usr/share/applications/io.github.dowdle.Entanglement.Agent.desktop usr/share/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.Agent.svg \
    usr/share/gnome-shell usr/lib/udev \
    usr/share/man/man1/entanglement-connect.1.gz usr/share/man/man5 usr/share/man/man8 \
    usr/share/bash-completion \
    var/lib/entanglement
take entanglement-web usr/libexec/entanglement-web usr/lib/systemd/system/entanglement-web.service usr/share/entanglement
take entanglement-client usr/bin/entanglement usr/share/applications usr/share/icons usr/share/metainfo usr/share/man/man1/entanglement.1.gz
left=$(find "$ROOT/all" -type f)
[ -z "$left" ] || { echo "not in any package: $left" >&2; exit 1; }

# The libraries' packages, from what the programs link to.
shlibs() {
    local tmp
    tmp=$(mktemp -d)
    mkdir "$tmp/debian"
    printf 'Source: entanglement\n\nPackage: entanglement\nArchitecture: any\n' > "$tmp/debian/control"
    (cd "$tmp" && dpkg-shlibdeps -O "$@" 2>/dev/null) | sed -n 's/^shlibs:Depends=//p'
    rm -rf "$tmp"
}

# control PACKAGE "Depends" "Recommends" "Summary" "Description"
control() {
    local pkg=$1 depends=$2 recommends=$3 summary=$4 description=$5
    local dir=$ROOT/$pkg
    local bins
    bins=$( (find "$dir/usr/bin" "$dir/usr/libexec" -type f 2>/dev/null || true) | sort)
    local libs=""
    if [ -n "$bins" ]; then
        # shellcheck disable=SC2086
        libs=$(shlibs $bins)
    fi
    mkdir -p "$dir/DEBIAN" "$dir/usr/share/doc/$pkg"
    install -m 644 packaging/debian/copyright "$dir/usr/share/doc/$pkg/copyright"
    printf 'entanglement (%s-%s) unstable; urgency=medium\n\n  * Packaged from the source tree.\n\n -- %s  %s\n' \
        "$V" "$REV" "$MAINTAINER" "$(date -R)" | gzip -9n > "$dir/usr/share/doc/$pkg/changelog.Debian.gz"
    {
        echo "Package: $pkg"
        echo "Version: $V-$REV"
        echo "Architecture: $ARCH"
        echo "Maintainer: $MAINTAINER"
        echo "Installed-Size: $(du -sk --exclude=DEBIAN "$dir" | cut -f1)"
        echo "Depends: ${libs:+$libs, }$depends"
        [ -z "$recommends" ] || echo "Recommends: $recommends"
        echo "Section: net"
        echo "Priority: optional"
        echo "Homepage: https://github.com/dowdle/entanglement"
        echo "Description: $summary"
        echo "$description" | fold -s -w 72 | sed 's/ *$//; s/^/ /'
    } > "$dir/DEBIAN/control"
    if [ -d "$dir/etc" ]; then
        (cd "$dir" && find etc -type f | sed 's,^,/,' | sort) > "$dir/DEBIAN/conffiles"
    fi
}

control entanglement-server \
    "systemd, polkitd, pipewire, gnome-shell | plasma-workspace" \
    "openssh-server, sshfs, wireplumber, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-ugly" \
    "Entanglement server: desktop sessions for users who connect over SSH" \
    "Entanglement gives each user their own GNOME or KDE Plasma desktop session on a server, reached over SSH with its own client, any VNC viewer, or a web browser. entanglement-connect (run over SSH) starts the session and carries its screen, sound, clipboard and shared folders; entanglement-admin lists and ends sessions."
control entanglement-web \
    "entanglement-server (= $V-$REV), novnc, openssh-client, openssh-server, libnss-systemd" "" \
    "Entanglement web access: desktop sessions in a web browser" \
    "A web server (HTTPS, port 8443) through which users log in with their password and use their Entanglement session in a browser, with sound and the microphone. Off until enabled: systemctl enable --now entanglement-web"
control entanglement-client \
    "openssh-client" \
    "pipewire-bin, bubblewrap, openssh-sftp-server, gstreamer1.0-plugins-bad, gstreamer1.0-libav" \
    "Entanglement client: your desktop on an Entanglement server" \
    "Connects to your desktop session on an Entanglement server over SSH, with sound, the microphone, copy and paste, and folder sharing."

# Maintainer scripts.
script() {
    install -m 755 /dev/stdin "$ROOT/$1/DEBIAN/$2"
}
script entanglement-server postinst <<'SH'
#!/bin/sh
set -e
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
# The render nodes' new permissions (70-entanglement-render.rules).
if command -v udevadm >/dev/null && [ -d /run/udev ]; then
    udevadm control --reload || true
    udevadm trigger --subsystem-match=drm --action=change || true
fi
SH
script entanglement-server prerm <<'SH'
#!/bin/sh
set -e
if [ "$1" = remove ] && [ -d /run/systemd/system ]; then
    # Uninstalling: log everyone out.
    systemctl stop 'entanglement-session@*.service' || true
fi
SH
script entanglement-server postrm <<'SH'
#!/bin/sh
set -e
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
if [ "$1" = purge ]; then
    rm -rf /etc/entanglement
fi
if [ "$1" = remove ] && command -v udevadm >/dev/null && [ -d /run/udev ]; then
    udevadm control --reload || true
    udevadm trigger --subsystem-match=drm --action=change || true
fi
SH
script entanglement-web postinst <<'SH'
#!/bin/sh
set -e
# Off until the administrator enables it; restarted on upgrades if running.
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
    if [ -n "$2" ]; then
        systemctl try-restart entanglement-web.service || true
    fi
fi
SH
script entanglement-web prerm <<'SH'
#!/bin/sh
set -e
if [ "$1" = remove ] && [ -d /run/systemd/system ]; then
    systemctl disable --now entanglement-web.service || true
fi
SH
script entanglement-web postrm <<'SH'
#!/bin/sh
set -e
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
SH

for pkg in entanglement-server entanglement-web entanglement-client; do
    dpkg-deb --root-owner-group -Zxz --build "$ROOT/$pkg" "$OUT/${pkg}_${V}-${REV}_${ARCH}.deb" >/dev/null
done
rm -rf "$ROOT"
ls -1 "$OUT"/*.deb
