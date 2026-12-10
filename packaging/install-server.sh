#!/bin/bash
# Installs a built Entanglement server (cargo build --release) on this
# computer. Run as root from the source tree. (For a lasting install, build
# packages instead: packaging/build-rpm.sh or packaging/build-deb.sh.)
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")/.."
T=target/release
install -m 755 $T/entanglement-agent $T/entanglement-connect $T/entanglement-admin /usr/bin/
install -D -m 644 data/entanglement-admin.bash-completion /usr/share/bash-completion/completions/entanglement-admin
install -D -m 755 $T/entanglement-session /usr/libexec/entanglement-session
install -m 644 data/entanglement-session@.service /usr/lib/systemd/system/
# Web access (off until enabled: systemctl enable --now entanglement-web).
install -D -m 755 $T/entanglement-web /usr/libexec/entanglement-web
install -m 644 data/entanglement-web.service /usr/lib/systemd/system/
install -d -m 755 /usr/share/entanglement/web
install -m 644 web/assets/* /usr/share/entanglement/web/
if [ -f /etc/pam.d/system-auth ]; then
    install -m 644 data/entanglement.pam /etc/pam.d/entanglement
else
    echo "warning: no /etc/pam.d/system-auth: write /etc/pam.d/entanglement for this system by hand" >&2
fi
install -m 644 data/49-entanglement.rules /usr/share/polkit-1/rules.d/
install -m 644 data/io.github.dowdle.Entanglement.Agent.desktop /usr/share/applications/
install -D -m 644 data/icons/io.github.dowdle.Entanglement.Agent.svg /usr/share/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.Agent.svg
install -D -m 644 data/entanglement-gnome-shell-mode.json /usr/share/gnome-shell/modes/entanglement.json
install -d -m 755 /etc/entanglement
[ -e /etc/entanglement/entanglement.conf ] || install -m 644 data/entanglement.conf /etc/entanglement/
if command -v semanage >/dev/null && selinuxenabled 2>/dev/null; then
    # Starts user sessions, like a display manager.
    semanage fcontext -a -t xdm_exec_t /usr/libexec/entanglement-session 2>/dev/null ||
        semanage fcontext -m -t xdm_exec_t /usr/libexec/entanglement-session
    restorecon -v /usr/libexec/entanglement-session
fi
systemctl daemon-reload
echo "Entanglement installed. Users connect with: ssh USER@$(hostname) entanglement-connect"
