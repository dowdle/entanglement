#!/bin/sh
# Installs the Entanglement client (built with cargo build --release) for
# all users. Run as root from the source directory. Needs OpenSSH's client
# and, for sound, PipeWire's pw-cat (pipewire-utils, or pipewire-bin); for
# shared folders, bubblewrap and OpenSSH's sftp-server.
set -e
PREFIX=${PREFIX:-/usr/local}
install -D -m 755 target/release/entanglement "$PREFIX/bin/entanglement"
install -D -m 644 data/io.github.dowdle.Entanglement.desktop "$PREFIX/share/applications/io.github.dowdle.Entanglement.desktop"
install -D -m 644 data/icons/io.github.dowdle.Entanglement.svg "$PREFIX/share/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.svg"
install -D -m 644 data/io.github.dowdle.Entanglement.metainfo.xml "$PREFIX/share/metainfo/io.github.dowdle.Entanglement.metainfo.xml"
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" || true
command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
echo "Installed $PREFIX/bin/entanglement"
