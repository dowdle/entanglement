# Entanglement RPMs (Fedora and similar). Built offline from the source
# tarball and a tarball of the Rust crates it uses (cargo vendor):
# packaging/build-rpm.sh makes both and runs rpmbuild.

Name:           entanglement
Version:        0.1.0
Release:        1%{?dist}
Summary:        Remote desktop sessions over SSH for GNOME and KDE Plasma
License:        GPL-3.0-or-later
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.gz

BuildRequires:  cargo >= 1.88
BuildRequires:  rust >= 1.88
BuildRequires:  cargo-rpm-macros
BuildRequires:  clang
BuildRequires:  pkgconfig(libpipewire-0.3)
BuildRequires:  pam-devel
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  pkgconfig(gstreamer-1.0)
BuildRequires:  pkgconfig(gstreamer-app-1.0)
BuildRequires:  pkgconfig(gstreamer-video-1.0)
BuildRequires:  pkgconfig(opus)
BuildRequires:  pkgconfig(gtk4) >= 4.16
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
BuildRequires:  systemd-rpm-macros

%description
Entanglement gives each user their own GNOME or KDE Plasma desktop session
on a server, reached over SSH with its own client, any VNC viewer, or a
web browser. Sessions go on when the viewer disconnects.

%package server
Summary:        Entanglement server: desktop sessions for users who connect over SSH
Requires:       (gnome-shell or plasma-workspace)
Requires:       pipewire
Requires:       polkit
Requires:       systemd
Recommends:     openssh-server
Recommends:     fuse-sshfs
Recommends:     gstreamer1-plugins-bad-free
Recommends:     gstreamer1-plugin-openh264
Requires(post): policycoreutils
Requires(post): policycoreutils-python-utils
Requires(postun): policycoreutils-python-utils

%description server
The server side of Entanglement: entanglement-connect (run over SSH) starts
the user's desktop session and carries its screen, sound, clipboard and
shared folders; entanglement-admin lists and ends sessions.

%package web
Summary:        Entanglement web access: desktop sessions in a web browser
Requires:       %{name}-server%{?_isa} = %{version}-%{release}
Requires:       novnc
Requires:       openssh-clients
Requires:       openssh-server

%description web
A web server (HTTPS, port 8443) through which users log in with their
password and use their Entanglement session in a browser, with sound and
the microphone. Off until enabled: systemctl enable --now entanglement-web

%package client
Summary:        Entanglement client: your desktop on an Entanglement server
Requires:       openssh-clients
Recommends:     pipewire-utils
Recommends:     bubblewrap
Recommends:     openssh-server
Recommends:     gstreamer1-plugins-bad-free
Recommends:     gstreamer1-plugin-openh264

%description client
Connects to your desktop session on an Entanglement server over SSH, with
sound, the microphone, copy and paste, and folder sharing. (Folder sharing
uses OpenSSH's sftp-server, which Fedora has in openssh-server.)

%prep
%autosetup -p1
tar -xzf %{SOURCE1}
mkdir -p .cargo
cat > .cargo/config.toml <<'CFG'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
CFG

%build
export RUSTFLAGS="%{build_rustflags}"
cargo build --release --frozen --offline

%install
packaging/stage.sh %{buildroot} fedora

%check
export RUSTFLAGS="%{build_rustflags}"
cargo test --release --frozen --offline

%post server
if [ -x /usr/sbin/semanage ] && /usr/sbin/selinuxenabled 2>/dev/null; then
    # Starts user sessions, like a display manager.
    semanage fcontext -a -t xdm_exec_t %{_libexecdir}/entanglement-session 2>/dev/null ||
        semanage fcontext -m -t xdm_exec_t %{_libexecdir}/entanglement-session 2>/dev/null || :
    restorecon %{_libexecdir}/entanglement-session || :
fi

%preun server
if [ $1 -eq 0 ]; then
    # Uninstalling: log everyone out.
    systemctl stop 'entanglement-session@*.service' 2>/dev/null || :
fi

%postun server
if [ $1 -eq 0 ] && [ -x /usr/sbin/semanage ] && /usr/sbin/selinuxenabled 2>/dev/null; then
    semanage fcontext -d %{_libexecdir}/entanglement-session 2>/dev/null || :
fi

%post web
%systemd_post entanglement-web.service

%preun web
%systemd_preun entanglement-web.service

%postun web
%systemd_postun_with_restart entanglement-web.service

%files server
%license LICENSE
%doc README.md
%{_bindir}/entanglement-agent
%{_bindir}/entanglement-connect
%{_bindir}/entanglement-admin
%{_libexecdir}/entanglement-session
%{_unitdir}/entanglement-session@.service
%config(noreplace) %{_sysconfdir}/pam.d/entanglement
%dir %{_sysconfdir}/entanglement
%config(noreplace) %{_sysconfdir}/entanglement/entanglement.conf
%{_datadir}/polkit-1/rules.d/49-entanglement.rules
%{_datadir}/applications/io.github.entanglement.Agent.desktop
%{_mandir}/man1/entanglement-connect.1*
%{_mandir}/man5/entanglement.conf.5*
%{_mandir}/man8/entanglement-admin.8*
%{_mandir}/man8/entanglement-agent.8*

%files web
%{_libexecdir}/entanglement-web
%{_unitdir}/entanglement-web.service
%{_datadir}/entanglement/

%files client
%license LICENSE
%{_bindir}/entanglement
%{_datadir}/applications/io.github.entanglement.Client.desktop
%{_mandir}/man1/entanglement.1*

%changelog
* Sat Dec 05 2026 Entanglement developers - 0.1.0-1
- First packages.
