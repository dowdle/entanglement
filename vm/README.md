# Test VM

`entanglement-dev`: Fedora 45 with GNOME and KDE Plasma, in the libvirt
**user session** (`qemu:///session`, no root needed; it also shows up in
GNOME Boxes and virt-manager). Used to test sessions, which need root
inside the VM.

- Log in: `vm/ssh.sh` (user `dev`, passwordless sudo; SSH on
  127.0.0.1:2222 only). `vm/ssh.sh COMMAND` runs a command there.
- Start/stop: `virsh -c qemu:///session start|shutdown entanglement-dev`.
- Console password for user `dev`: `vm/console-password`.

Made from the official Fedora Cloud Base 45 image (signature checked)
with a cloud-init seed (`vm/seed/`): 4 CPUs, 8 GB memory, 40 GB disk
(`vm/disk.qcow2`, an overlay on the downloaded image), networking with
passt. The files in `vm/` other than this README and `ssh.sh` are not in
Git.

Snapshot **clean-desktops**: freshly updated Fedora 45 with GNOME 51.1 and
Plasma 6.8.4, before anything of Entanglement was installed. Go back to it
with `virsh -c qemu:///session snapshot-revert entanglement-dev clean-desktops`.

## Building and testing in the VM

This computer has no PipeWire development files, so the agent is built in
the VM (which has Rust, `pipewire-devel`, `clang-devel`, Xvfb, TigerVNC,
xdotool):

- `vm/sync.sh` copies the source tree to `~/entanglement` in the VM; then
  `vm/ssh.sh 'cd entanglement && cargo build --release'`.
- Test users: `alice` (usually GNOME) and `bob` (usually Plasma). Both
  (bob since stage 10.3) also accept the password in `vm/test-password` (not in git) over SSH
  (`/etc/ssh/sshd_config.d/60-entanglement-test.conf`), to test the
  client's password dialog.
- The client is tested inside bob's Plasma session (GTK's popovers need a
  real desktop): install it with `sudo packaging/install-client.sh`, start
  bob's session with `VUSER=bob ~/view.sh connect --desktop plasma`, then
  `ssh bob@localhost systemd-run --user --unit=ent-client
  /usr/local/bin/entanglement alice@localhost`.
- `vm/view-test.sh` (copy it to `~/view.sh` in the VM with
  `vm/ssh.sh 'cat > ~/view.sh' < vm/view-test.sh`; `sync.sh` leaves `vm/`
  out), run as `dev`: TigerVNC on a private Xvfb display `:5`, connected
  through `socat` + `ssh alice@localhost entanglement-connect` (`VUSER=bob`
  for bob; arguments after `connect` go to entanglement-connect, like
  `--desktop plasma`; `tunnel` for an `ssh -L` to a running agent, `stop`
  to close); screenshots with `xwd`, input with `xdotool` (root-window
  coordinates: a half-size screenshot's ×2).
- `vm/cursor-shot.py` (copy it to `~/cursor-shot.py` the same way): a
  screenshot of `:5` with the pointer in it (`xwd` leaves it out, and the
  pointer is TigerVNC's own, from the shape the agent sends):
  `DISPLAY=:5 ~/cursor-shot.py /tmp/shot.png [50%]`.
- Test viewers that talk to an agent's socket directly (copy them to
  `/tmp` in the VM and run them as the session's user, for example
  `sudo -u alice /tmp/rawvnc.py /run/user/1001/entanglement/vnc.sock
  /tmp/shot.png`): `rawvnc.py` (raw pixels only: the pointer is drawn
  in), `sndvnc.py SOCKET SECONDS` (asks for sound and measures it),
  `micvnc.py SOCKET SECONDS` (a microphone that sends a 440 Hz tone when
  asked), `cdp.py EXPRESSION` (evaluates JavaScript in a
  Chromium started with `--remote-debugging-port=9222`, such as
  `window.entanglement.sound.stats`), `webvnc.py USER PASSWORD [PORT]` (logs in to
  entanglement-web like the page and checks VNC starts),
  `clipvnc.py SOCKET SECONDS [TEXT]` (Extended Clipboard:
  prints what the server announces and gives; with TEXT, copies it to the
  server first). `sine.py SECONDS` makes a tone to play with `pw-cat --playback
  --raw -`; `measure.py` measures a mono recording from `pw-cat --record
  --raw --channels 1 -`. pw-cat needs `pipewire-utils` in the VM.
- The server is installed in the VM with `sudo packaging/install-server.sh`
  (from `~/entanglement`). `dev` can SSH to `alice` and `bob` with its key.
- Packages: `packaging/build-rpm.sh` in the VM (rpm-build, rpmlint and the
  build dependencies are installed). The .deb packages are built in the
  `debbuild` podman container (Debian 13, rustup's Rust; the source is
  mounted read-only at /src, packages go to ~/debout):
  `podman start debbuild; podman exec debbuild bash -c "rsync -a --delete
  --exclude target --exclude .git /src/ /build/; cd /build && . ~/.cargo/env
  && packaging/build-deb.sh && cp target/packages/*.deb /out/"`. `dev` has
  lingering enabled so that containers survive the SSH session.
- `/tmp` in the VM is cleared on each boot: copy the test tools (cdp.py and
  others) in again.


# Debian test VM

`entanglement-deb`: Debian 13 (trixie) with GNOME 48 and KDE Plasma 6.3,
also in the libvirt user session, for the .deb packages and older desktops.

- Log in: `vm/debian/ssh.sh` (user `dev`, passwordless sudo, the same key
  as the Fedora VM; SSH on 127.0.0.1:2223). `vm/debian/sync.sh` copies the
  source tree to `~/entanglement` there. Run one VM at a time (8 GB each).
- Start/stop: `virsh -c qemu:///session start|shutdown entanglement-deb`.
- Made from Debian's official `debian-13-generic-amd64.qcow2` (build
  20261130, SHA512 checked; Debian publishes no signature for cloud images)
  with a cloud-init seed (`vm/debian/seed/`): 4 CPUs, 8 GB, 40 GB disk.
- 3D graphics (virgl through the host's render node): KWin 6.3 needs a
  working GPU to cast the screen (without one it crashes). The domain must
  not pin `device='virtio-vga'`, or libvirt does not pick `virtio-vga-gl`.
- Test users as in the Fedora VM: alice (uid 1001, also the password
  in `vm/test-password` (not in git) over SSH) and bob (1002); `~/view.sh` is
  `vm/view-test.sh`. Note: KWin's socket is `wayland-0` here, `wayland-1`
  on Fedora.
- Snapshot **clean-desktops**: updated, desktops and test users, no
  Entanglement.
- Building: Rust from rustup (`. ~/.cargo/env`), then
  `packaging/build-deb.sh`; installed with `sudo apt install
  ./target/packages/*.deb`. After building there, copy `Cargo.lock` back.


# Ubuntu test VM

`entanglement-ubuntu`: Ubuntu 26.04 LTS with GNOME 50 (Ubuntu's own session)
and KDE Plasma 6.6, also in the libvirt user session.

- Log in: `vm/ubuntu/ssh.sh` (user `dev`, passwordless sudo, the same key;
  SSH on 127.0.0.1:2226). `vm/ubuntu/sync.sh` copies the source tree there.
  Run one VM at a time. Shutting down takes 90 s (multipathd).
- Made from `ubuntu-26.04-server-cloudimg-amd64.img` (2026-12-14; SHA256SUMS'
  signature checked, key D2EB 4462 6FDD C30B 513D 5BB7 1A5D 6C4C 7DB8 7C81)
  with a cloud-init seed (`vm/ubuntu/seed/`); 4 CPUs, 8 GB, 40 GB, virgl 3D
  like the Debian VM. `ubuntu-desktop-minimal` and `kde-plasma-desktop`;
  default target multi-user.
- Test users alice (1001) and bob (1002), as in the other VMs.
- Rust from Ubuntu's `rustup` package (its own 1.93 is too old), then
  `packaging/build-deb.sh`. The .debs built on Debian 13 are the ones
  published: they install and run here too.
- Chromium is a snap: its `--user-data-dir` must be in
  `~/snap/chromium/common`, and the command is `chromium`.
- Snapshot **clean-desktops**: updated, desktops, build tools and test
  users, no Entanglement (nor rustup and Chromium).


# EL10 test VM

`entanglement-el10`: AlmaLinux 10.3 with GNOME 49 and KDE Plasma 6.7
(Plasma from EPEL), for the EL10 RPMs. Also in the libvirt user session.

- Log in: `vm/el10/ssh.sh` (user `dev`, passwordless sudo, the same key;
  SSH on 127.0.0.1:2224). `vm/el10/sync.sh` copies the source tree there.
  Run one VM at a time.
- Made from AlmaLinux's `AlmaLinux-10-GenericCloud-10.3-20261116.0`
  image (CHECKSUM's signature checked against the AlmaLinux 10 key) with a
  cloud-init seed (`vm/el10/seed/`); 4 CPUs, 8 GB, 40 GB, virgl 3D like the
  Debian VM. EPEL and CRB are enabled; groups "Server with GUI" and
  "KDE Plasma Workspaces"; default target multi-user; firewalld is on.
- Test users alice (1001, SSH password in `vm/test-password` (not in git)) and bob (1002);
  `dev` can SSH to both, bob can SSH to alice (for the client). KWin's
  socket is `wayland-0`. bob's Plasma auto-lock is off.
- EL10 has no X server: no Xvfb, TigerVNC or xdotool, so `view-test.sh`
  does not work. Test with the Python viewers (`rawvnc.py`, `typevnc.py`,
  `sndvnc.py`, `clipvnc.py`, `webvnc.py`) on a socket made by `socat
  UNIX-LISTEN:/tmp/a.sock,fork EXEC:"ssh alice@localhost
  entanglement-connect"`, and the client inside bob's Plasma session.
- No H.264 decoder in EL10 (EPEL's ffmpeg-free has none): the client uses
  ZRLE.
- Snapshot **clean-desktops**: updated, desktops and test users, no
  Entanglement. The EL10 RPMs are built in the `el10build` container in
  the Fedora VM (see the roadmap).

## Enterprise Linux 9 test VM (entanglement-el9)

AlmaLinux 9.9 GenericCloud (AlmaLinux-9-GenericCloud-9.9-20261130.x86_64.qcow2,
CHECKSUM signed by the AlmaLinux 9 key BF18 AC28 7617 8908 D6E7 1267 D36C
B86C B86B 3716), in `vm/el9/` (not in git), set up like the EL10 one: same
seed, 40 GB overlay disk, virgl, SSH on port 2225 (`vm/el9/ssh.sh`,
`vm/el9/sync.sh`). EPEL and CRB on; "Server with GUI" (GNOME 40) and "KDE
Plasma Workspaces" (Plasma 5.27, EPEL); multi-user.target; users alice
(1001) and bob (1002) as on the other VMs. Snapshot `clean-desktops` has
no Entanglement.

EL9 still has Xvfb and TigerVNC, so `view-test.sh` works there. There is no
`magick` (ImageMagick 6): the VM has a `/usr/local/bin/magick` shim to
`convert` for `rawvnc.py`. GNOME 40 has gedit, not GNOME Text Editor.

## Bandwidth benchmark (stage 10.2)

In the VM, as dev: `mkdir -p /tmp/bw`, copy `bwvnc.py`, `bw-setup.py`,
`bw-run.sh` and `rawvnc.py` there, run `python3 bw-setup.py`, put the
video at `/tmp/bw/bbb.webm` (Big Buck Bunny 480p VP9 from Wikimedia
Commons), make alice's Firefox profile `/tmp/bw/ffprofile-alice` (owned by
alice; a `user.js` turning off the welcome pages and session restore), then
`bash bw-run.sh 60` (about 45 minutes). One JSON line per run in
`/tmp/bw/results.jsonl`. Keep the VM otherwise idle while it runs (no
builds): the numbers depend on its CPU. One run by hand:
`python3 bwvnc.py --size 1920x1080 --h264 yes --workload office --seconds 60`.

The benchmark viewer answers fences and prints the server's last quality
message (`"quality"`); `--quality no` leaves that out.

## Connection quality and screen tests (stage 10.3)

`drive.py` (copy it to `/tmp/bw`) drives a session through its agent's
socket, as the session's user, and takes screenshots:
`sudo -u alice XDG_RUNTIME_DIR=/run/user/1001 python3 /tmp/bw/drive.py
/run/user/1001/entanglement/vnc.sock key:Escape click:958,792 sleep:5
shot:/tmp/bw/shots/x.png` (also `type:TEXT`, `move:X,Y`; keys joined with
`+`, such as `key:Super_L+Up`). A connection that resizes that session
drops drive.py's viewer: run it again.

To see the client or the web page, run them inside alice's session, connected
to bob's (alice has an SSH key for bob; for the web page, bob has the
password in
`vm/test-password` (not in git) too — logging in to alice's own session from
inside it squeezes her screen): `sudo -u alice XDG_RUNTIME_DIR=/run/user/1001
systemd-run --user --collect --unit=qa-client entanglement bob@localhost`,
or `... --unit=qa-ff firefox --profile /tmp/bw/ffprofile-alice
https://localhost:8443/`.

A slow link for connections to localhost: `sudo tc qdisc add dev lo root
netem delay 25ms rate 10mbit limit 10000` (a 50 ms round trip); remove it
with `sudo tc qdisc del dev lo root`. It does not touch `vm/ssh.sh`, which
comes in through the network card.
