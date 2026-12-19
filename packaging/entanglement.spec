# Entanglement RPMs (Fedora and similar). Built offline from the source
# tarball and a tarball of the Rust crates it uses (cargo vendor):
# packaging/build-rpm.sh makes both and runs rpmbuild.

# The client needs GTK 4.16 and libadwaita 1.5 (and its Rust bindings
# Pango 1.50): Enterprise Linux 9 has older ones, so there only the server
# and web access are built (rpmbuild --with client to try anyway).
%if 0%{?rhel} && 0%{?rhel} < 10
%bcond_with client
%else
%bcond_without client
%endif
%if %{with client}
%global cargo_packages %{nil}
%else
%global cargo_packages -p entanglement-server -p entanglement-agent -p entanglement-web
%endif

Name:           entanglement
Version:        0.9.5
Release:        1%{?dist}
Summary:        Remote desktop sessions over SSH for GNOME and KDE Plasma
License:        GPL-3.0-or-later
URL:            https://github.com/dowdle/entanglement
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.gz

BuildRequires:  cargo >= 1.96
BuildRequires:  rust >= 1.96
BuildRequires:  cargo-rpm-macros
BuildRequires:  clang
BuildRequires:  pkgconfig(libpipewire-0.3)
BuildRequires:  pam-devel
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  pkgconfig(gstreamer-1.0)
BuildRequires:  pkgconfig(gstreamer-app-1.0)
BuildRequires:  pkgconfig(gstreamer-video-1.0)
BuildRequires:  pkgconfig(opus)
%if %{with client}
BuildRequires:  pkgconfig(gtk4) >= 4.16
BuildRequires:  pkgconfig(libadwaita-1) >= 1.5
%endif
BuildRequires:  systemd-rpm-macros
BuildRequires:  selinux-policy-devel
BuildRequires:  bzip2

%description
Entanglement gives each user their own GNOME or KDE Plasma desktop session
on a server, reached over SSH with its own client, any VNC viewer, or a
web browser. Sessions go on when the viewer disconnects.

%package server
Summary:        Entanglement server: desktop sessions for users who connect over SSH
%if 0%{?rhel} && 0%{?rhel} < 10
# Plasma 5 (EL9) cannot be shared: GNOME only.
Requires:       gnome-shell
%else
Requires:       (gnome-shell or plasma-workspace)
%endif
Requires:       pipewire
Requires:       polkit
Requires:       hicolor-icon-theme
Requires:       systemd
Recommends:     openssh-server
Recommends:     fuse-sshfs
Recommends:     gstreamer1-plugins-bad-free
Recommends:     gstreamer1-plugin-openh264
%if 0%{?rhel}
# Enterprise Linux has no OpenH264: H.264 comes from x264 in RPM Fusion
# (Free).
Recommends:     gstreamer1-plugins-ugly
%endif
%{?selinux_requires}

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

%if %{with client}
%package client
Summary:        Entanglement client: your desktop on an Entanglement server
Requires:       openssh-clients
Requires:       hicolor-icon-theme
Recommends:     pipewire-utils
Recommends:     bubblewrap
Recommends:     openssh-server
Recommends:     gstreamer1-plugins-bad-free
Recommends:     gstreamer1-plugin-openh264
%if 0%{?rhel} >= 10
# Decodes H.264 with RPM Fusion's ffmpeg-libs (EPEL's libavcodec cannot).
Recommends:     gstreamer1-plugin-libav
%endif

%description client
Connects to your desktop session on an Entanglement server over SSH, with
sound, the microphone, copy and paste, and folder sharing. (Folder sharing
uses OpenSSH's sftp-server, which Fedora has in openssh-server.)
%endif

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
cargo build --release --frozen --offline %{cargo_packages}
# The SELinux module: entanglement-session labelled as a display manager.
make -C data/selinux -f %{_datadir}/selinux/devel/Makefile entanglement.pp
bzip2 -9 data/selinux/entanglement.pp

%install
%{!?with_client:NO_CLIENT=1} packaging/stage.sh %{buildroot} fedora
install -D -m 644 data/selinux/entanglement.pp.bz2 %{buildroot}%{_datadir}/selinux/packages/targeted/entanglement.pp.bz2

%check
export RUSTFLAGS="%{build_rustflags}"
cargo test --release --frozen --offline %{cargo_packages}

%pre server
%selinux_relabel_pre -s targeted

%post server
%selinux_modules_install -s targeted %{_datadir}/selinux/packages/targeted/entanglement.pp.bz2
# Earlier packages set the label with semanage: the module does it now.
if [ -x /usr/sbin/semanage ] && semanage fcontext -l -C 2>/dev/null | grep -q '^%{_libexecdir}/entanglement-session '; then
    semanage fcontext -d %{_libexecdir}/entanglement-session 2>/dev/null || :
fi

%posttrans server
%selinux_relabel_post -s targeted

%preun server
if [ $1 -eq 0 ]; then
    # Uninstalling: log everyone out.
    systemctl stop 'entanglement-session@*.service' 2>/dev/null || :
fi

%postun server
if [ $1 -eq 0 ]; then
    %selinux_modules_uninstall -s targeted entanglement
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
%{_datadir}/selinux/packages/targeted/entanglement.pp.bz2
%{_unitdir}/entanglement-session@.service
%config(noreplace) %{_sysconfdir}/pam.d/entanglement
%dir %{_sysconfdir}/entanglement
%config(noreplace) %{_sysconfdir}/entanglement/entanglement.conf
%dir %attr(0700,root,root) %{_sharedstatedir}/entanglement
%{_datadir}/polkit-1/rules.d/49-entanglement.rules
%{_datadir}/applications/io.github.dowdle.Entanglement.Agent.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.Agent.svg
%dir %{_datadir}/gnome-shell
%dir %{_datadir}/gnome-shell/modes
%{_datadir}/gnome-shell/modes/entanglement.json
%{_mandir}/man1/entanglement-connect.1*
%{_mandir}/man5/entanglement.conf.5*
%{_mandir}/man8/entanglement-admin.8*
%{_datadir}/bash-completion/completions/entanglement-admin
%{_mandir}/man8/entanglement-agent.8*

%files web
%{_libexecdir}/entanglement-web
%{_unitdir}/entanglement-web.service
%{_datadir}/entanglement/

%if %{with client}
%files client
%license LICENSE
%{_bindir}/entanglement
%{_datadir}/applications/io.github.dowdle.Entanglement.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.dowdle.Entanglement.svg
%{_metainfodir}/io.github.dowdle.Entanglement.metainfo.xml
%{_mandir}/man1/entanglement.1*
%endif

%changelog
* Sat Dec 19 2026 Entanglement developers - 0.9.5-1
- Use the H.264 encoders of AMD graphics (the trial picture was too small for
  them), and another encoder for screens too big for the hardware's.
- Find encoders whose graphics driver was installed later.

* Sat Dec 19 2026 Entanglement developers - 0.9.4-1
- Ubuntu: GNOME sessions are Ubuntu's own (its dock, theme and settings).
- The microphone is always the session's default source.

* Fri Dec 18 2026 Entanglement developers - 0.9.3-1
- Send H.264 as Constrained Baseline where the encoder can: Chrome shows its
  pictures at once, and keeps video in the web page.

* Fri Dec 18 2026 Entanglement developers - 0.9.2-1
- entanglement-web: no H.264 for browsers that hold pictures back (Chrome
  159: the page froze as soon as something moved).

* Fri Dec 18 2026 Entanglement developers - 0.9.1-1
- entanglement-web: copy and paste of formatted text and pictures.

* Fri Dec 18 2026 Entanglement developers - 0.9.0-1
- entanglement-web: whole video pictures for the browser with noVNC 1.6
  (green screen in Firefox), JPEG if it cannot play them, a menu switch.
- Copy and paste of formatted text and pictures between the session and
  the client (other viewers and the web page: text, as before).
- The User's Guide has the release notes and the roadmap.

* Mon Dec 14 2026 Entanglement developers - 0.2.1-1
- entanglement-web answers /about.json (name and version, no login), so
  tools such as VMpire can recognize it.

* Thu Dec 10 2026 Entanglement developers - 0.2.0-1
- CPU and memory of each session (entanglement-admin list, session
  records, entanglement-admin resources).
- The CPU time spent encoding each kind of picture and the sound, per
  connection (entanglement-admin resources --by encoding).
- Sound follows Picture Quality: 128, 96 or 32 kbit/s.
- Bash completion for entanglement-admin.

* Thu Dec 10 2026 Entanglement developers - 0.1.11-1
- Connection quality: the round trip and throughput, measured with fences,
  shown in the client and the web page and kept in the records
  (entanglement-admin bandwidth).
- Picture quality: Automatic (the default), Best, Balanced or Less Data,
  in the client's and the web page's menus; Automatic switches to less
  data while the connection is full.
- Continuous updates: smooth video over long round trips.
- JPEG for moving pictures where H.264 is not available.
- x264 sends far less while typing.

* Wed Dec 09 2026 Entanglement developers - 0.1.10-1
- Connection records keep what each connection used: data each way by
  kind, pictures and H.264 pictures, the busiest second and ten seconds,
  and every size and scale; entanglement-admin bandwidth reports it.
- H.264 with x264 works (it was refused: x264 holds a picture back);
  Enterprise Linux servers recommend x264 from RPM Fusion, the EL10 client
  the libav decoder.
- User's Guide: planning a server's network, with measured figures.

* Tue Dec 08 2026 Entanglement developers - 0.1.9-1
- Connection records (off unless connection_records = yes): who connected,
  when, for how long, with which viewer, from where, to which desktop and
  how it ended, and each session; kept 90 days by default
  (connection_records_days) in /var/lib/entanglement.
- entanglement-admin history and usage report on them (text, CSV, JSON).
- The client and web page describe themselves for the records.

* Tue Dec 08 2026 Entanglement developers - 0.1.8-1
- The server checks what it offers (system, version, usable desktops and
  why not, H.264, web access): entanglement-connect --server-info. The
  session runner and web access use the same check.
- Client: keeps each server's answer and offers only the desktops it can
  run; a gear in the Server field shows what the server offers and the
  supported systems, with Check Now. Session scale moved under a gear in
  the Screen row.
- Web access: a "Supported systems" link under the login form.
- One list of supported systems (data/supported-systems.conf) for the
  client, the web page and the User's Guide.

* Tue Dec 08 2026 Entanglement developers - 0.1.7-1
- Web access: the login page no longer offers KDE Plasma on a server whose
  Plasma cannot be shared (Plasma 5, as on Enterprise Linux 9); a Plasma
  choice remembered by the browser falls back to the server's choice.

* Tue Dec 08 2026 Entanglement developers - 0.1.6-1
- GNOME: the session scale is watched for a few seconds after it is set
  and set again if GNOME puts it back (GNOME 48 did, for 167 % and 200 %).
- KDE Plasma: when KWin closes the screen stream (Plasma 6.3 does on
  scale changes), a new one is opened; the viewer stayed disconnected
  before.

* Tue Dec 08 2026 Entanglement developers - 0.1.5-1
- GNOME with fractional scaling: GNOME Shell 49 (EL10) could crash when
  the scale and size changed together; the scale is set to 1 first when
  the new size does not fit the current scale.

* Tue Dec 08 2026 Entanglement developers - 0.1.4-1
- GNOME: when Mutter refuses a new scale because its state changed
  meanwhile, it is asked again (the session sometimes stayed at 100 %).
- GNOME 40 (EL9): the pointer lands where it is put at 200 % (Mutter's
  physical layout takes positions in screen pixels); scales are whole
  there (150 % and 167 % become 200 %) unless fractional scaling is on.

* Mon Dec 07 2026 Entanglement developers - 0.1.3-1
- Enterprise Linux 9: server and web access packages (the client needs
  newer GTK and libadwaita than EL9 has, so it is not built there).
- GNOME 40 (EL9): GNOME Shell is started headless, which it does not do
  by itself in a session with no seat.
- KDE Plasma 5 sessions are refused with a clear message: KWin 5 sends no
  picture of a screen with no display.
- Typing € works with older libxkbcommon (1.0, as on EL9), which named
  it with the deprecated Euro key symbol.

* Sun Dec 06 2026 Entanglement developers - 0.1.2-1
- Troubleshooting report: asks firewalld only when it runs; counts
  password guessing in the SSH log by address instead of listing it;
  asks kscreen-doctor only in Plasma sessions (it hung in GNOME ones);
  AppArmor on Debian 13; fewer harmless errors.

* Sun Dec 06 2026 Entanglement developers - 0.1.1-1
- entanglement-admin list: the SIZE column shows the screen's size now,
  after a viewer has resized the session (it showed the starting size).
- Sessions start PipeWire and WirePlumber when they are not running (a
  user logged in while the desktop was installed had them stopped, so the
  screen could not be shared and the session never started).
- When the agent keeps stopping, the session ends and the viewer is told
  why, instead of waiting two minutes.
- Troubleshooting reports: sudo entanglement-admin report [USER...] on
  servers, entanglement --report on computers with the client.

* Sun Dec 06 2026 Entanglement developers - 0.1.0-2
- Client: no crash when the pointer's picture changes on a scaled screen.
- Client: --h264 chooses the H.264 decoder or turns H.264 off.
- Client and agent: fractional screen scales; the session takes the
  client's scale (--scale, "Session scale" in the login window).

* Sat Dec 05 2026 Entanglement developers - 0.1.0-1
- First packages.
