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
- Test users: `alice` (usually GNOME) and `bob` (usually Plasma). alice
  also accepts the password `entangle-test-1` over SSH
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

