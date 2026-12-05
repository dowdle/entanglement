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
