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
- Test users: `alice` (GNOME, `systemctl start gnome-headless-session@alice`;
  GDM's helper is relabelled `xdm_exec_t` in the VM) and `bob` (Plasma,
  `spikes/start_session.py`). `dev` can SSH to alice with its own key.
- `vm/view-test.sh` (copy it to `~/view.sh` in the VM with
  `vm/ssh.sh 'cat > ~/view.sh' < vm/view-test.sh`; `sync.sh` leaves `vm/`
  out), run as `dev`: TigerVNC on a private Xvfb display `:5`, connected
  through `socat` + `ssh alice@localhost entanglement-connect` (or `tunnel`
  for an `ssh -L` to a running agent, `stop` to close); screenshots with
  `xwd`, input with `xdotool`.
- The server is installed in the VM with `sudo packaging/install-server.sh`
  (from `~/entanglement`). `dev` can SSH to `alice` and `bob` with its key.
