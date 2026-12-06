#!/bin/sh
# Installs the Entanglement client (built with cargo build --release) for
# all users. Run as root from the source directory. Needs OpenSSH's client
# and, for sound, PipeWire's pw-cat (pipewire-utils, or pipewire-bin); for
# shared folders, bubblewrap and OpenSSH's sftp-server.
set -e
PREFIX=${PREFIX:-/usr/local}
install -D -m 755 target/release/entanglement "$PREFIX/bin/entanglement"
install -D -m 644 data/io.github.entanglement.Client.desktop "$PREFIX/share/applications/io.github.entanglement.Client.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
echo "Installed $PREFIX/bin/entanglement"
