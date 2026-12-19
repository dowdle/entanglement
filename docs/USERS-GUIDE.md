<p align="center"><img src="../data/logo/entanglement-wordmark-flat.png" alt="Entanglement" width="520"></p>

# Entanglement User's Guide

Version 0.9.5 · December 2026

Entanglement is free software, licensed under the GNU General Public
License, version 3 or later. Source code and packages:
<https://github.com/dowdle/entanglement>

**Contents**

1. [What Entanglement is](#1-what-entanglement-is)
2. [Main features](#2-main-features)
3. [What you need](#3-what-you-need)
4. [Installing](#4-installing)
5. [Network ports and firewalls](#5-network-ports-and-firewalls)
6. [Using the Entanglement client](#6-using-the-entanglement-client)
7. [Using Entanglement in a web browser](#7-using-entanglement-in-a-web-browser)
8. [Administering the server](#8-administering-the-server)
9. [Troubleshooting](#9-troubleshooting)
10. [How it works: a semi-technical overview](#10-how-it-works-a-semi-technical-overview)
11. [Release notes](#11-release-notes)
12. [Roadmap](#12-roadmap)

---

## 1. What Entanglement is

Entanglement gives each person their own **Linux desktop running on a
server**, which they use from another computer. You log in from your
laptop, your office computer or a web browser, and a full GNOME or KDE
Plasma desktop appears in a window. The applications run on the server;
your computer shows the screen and sends your keyboard and mouse.

The desktop **keeps running when you disconnect**. Close the window, shut
your laptop, or lose the network: your applications stay open on the
server, exactly as you left them. Connect again later, from the same
computer or a different one, and you pick up where you left off.

One server can host desktops for up to about **25 people** at the same
time, each in their own private session.

Entanglement was inspired by how ThinLinc works, but it is built for
**Wayland**, the display system that current GNOME and KDE Plasma use, and
it is entirely free and open source. It does not invent its own login or
encryption: everything travels through **SSH**, the standard, well-tested
way to log in to Linux computers remotely.

## 2. Main features

- **Your own desktop on the server:** GNOME or KDE Plasma, running
  without a monitor attached to the server.
- **Sessions that survive disconnecting:** come back to the same open
  windows from anywhere.
- **Two ways to connect:**
  - the **Entanglement client**, a desktop application for Linux;
  - **any modern web browser**, with nothing to install (optional, turned
    on by the server's administrator).
- **The desktop fits your window:** resize the window or go full screen,
  and the remote desktop takes the new size.
- **Sound both ways:** what the session plays comes out of your
  computer's speakers, and applications in the session can use your
  microphone (only after you turn it on).
- **Copy and paste** of text between your computer and the session.
- **Share a folder** of your computer with the session (client only),
  read-write or read-only.
- **Smooth video:** while much of the screen is moving, it is sent as
  H.264 video; when it settles, a sharp, lossless picture follows.
- **Your keyboard layout follows you:** the session uses the same layout
  as the computer you connect from (client only).
- **Security from SSH:** passwords, SSH keys, two-factor codes and the
  server's existing login rules all apply. The only network port needed is
  SSH's.
- **Simple administration:** one command, `entanglement-admin`, lists and
  ends sessions and checks the settings.

## 3. What you need

**The server**

- A Linux computer with **GNOME** or **KDE Plasma 6** installed (see
  3.1 for the systems with packages).
- An **SSH server** (OpenSSH) that the users can log in to.
- Enough memory for the desktops: plan on roughly 1 GB per GNOME or
  Plasma session, more for heavy applications such as web browsers.

**Each person's computer**

- For the **client**: Linux with GTK 4.16 and libadwaita 1.5 or newer.
- For **web access**: any current browser, on any operating system.

### 3.1 Supported systems

The client (the **gear** in its **Server** field, or **Supported
Systems** in its menu) and the web login page (**Supported systems**
under the form) show this list too, and what the server you connect to
offers (see 6.2).

<!-- supported systems: from data/supported-systems.conf (cargo test checks it) -->

**Servers**

- Fedora 45: GNOME and KDE Plasma
- Enterprise Linux 10 (RHEL, AlmaLinux, Rocky Linux): GNOME; KDE Plasma and web access from EPEL
- Enterprise Linux 9 (RHEL, AlmaLinux, Rocky Linux): GNOME only (its KDE Plasma 5.27 cannot share a screen); web access from EPEL; no client
- Debian 13: GNOME and KDE Plasma
- Ubuntu 26.04 LTS: GNOME (as Ubuntu sets it up, with its dock) and KDE Plasma

**Desktops on the server**

- GNOME: 40 or newer
- KDE Plasma: 6 or newer; before 6.8 (Debian 13 has 6.3, Ubuntu 26.04 has 6.6) the server needs a graphics card with 3D acceleration

**Client computers**

- Fedora 41 or newer: packages for Fedora 45
- Enterprise Linux 10: packages for Enterprise Linux 10
- Debian 13 or newer, Ubuntu 26.04 LTS or newer: packages for Debian 13
- Other Linux: GTK 4.16 and libadwaita 1.5 or newer, built from the source

**Web browsers**

- Firefox, Chrome, Edge, Safari: current versions, on any operating system

<!-- end of supported systems -->

## 4. Installing

Download the packages from the project's **Releases** page:
<https://github.com/dowdle/entanglement/releases>

There are three packages:

| Package | Install it on | What it is |
|---|---|---|
| `entanglement-server` | the server | sessions, `entanglement-connect`, `entanglement-admin` |
| `entanglement-web` | the server (optional) | web access: the desktop in a browser |
| `entanglement-client` | each person's computer | the Entanglement client application |

### 4.1 Installing the server

**On Fedora:**

```
sudo dnf install ./entanglement-server-0.9.5-1.fc45.x86_64.rpm
```

**On Enterprise Linux 10** (RHEL 10, AlmaLinux, Rocky Linux):

```
sudo dnf install ./entanglement-server-0.9.5-1.el10.x86_64.rpm
```

**On Enterprise Linux 9** (GNOME only: its KDE Plasma 5 cannot be
shared):

```
sudo dnf install ./entanglement-server-0.9.5-1.el9.x86_64.rpm
```

**On Debian and Ubuntu** (the same packages):

```
sudo apt install ./entanglement-server_0.9.5-1_amd64.deb
```

On Enterprise Linux, **web access** (noVNC) and **KDE Plasma** come from
**EPEL**; turn it on before installing them:

```
sudo dnf install epel-release
sudo dnf config-manager --set-enabled crb
```

**On Enterprise Linux, turn on RPM Fusion too** (before installing
the server), for H.264 video. EL9 and EL10 have no H.264 encoder of their
own;
without one, moving pictures (video, scrolling, dragging windows) go as
JPEG, which needs about 15 to 20 times the network for video (or, to
viewers that take neither, as ZRLE: 50 to 100 times). RPM Fusion
(Free) has x264; with it on, the server package installs it
(`gstreamer1-plugins-ugly`):

```
sudo dnf install https://mirrors.rpmfusion.org/free/el/rpmfusion-free-release-$(rpm -E %rhel).noarch.rpm
```

If the server was installed before, add x264 afterwards with
`sudo dnf install gstreamer1-plugins-ugly` (sessions started afterwards
use it). `entanglement-connect --server-info` shows `h264 = yes` when the
server has an encoder.

**Video on the graphics chip (optional).** If the server's graphics can
encode H.264, sessions use that by themselves and leave the processors
free. Fedora's driver for AMD graphics leaves H.264 out; RPM Fusion (Free)
has the full one:

```
sudo dnf install https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm
sudo dnf install mesa-va-drivers-freeworld
```

Sessions started afterwards use it: log out of those that are running. To
see which encoder a session took, look for the newest `H.264:` line in
`sudo journalctl -t entanglement-session` (`vah264enc` or `vah264lpenc` is
the graphics chip through VA-API, `nvh264enc` NVIDIA's; `x264enc` and
`openh264enc` are the processors).

The package manager also installs what Entanglement needs, such as
PipeWire, and suggests the rest (sshfs for shared folders, video
encoders).

**Make sure the SSH server is running.** Fedora Workstation installs it
but does not start it:

```
sudo systemctl enable --now sshd       # Fedora
sudo systemctl enable --now ssh        # Debian, Ubuntu
```

Nothing else needs to be started: each person's session starts on its own
the first time they connect.

**Optional settings** are in `/etc/entanglement/entanglement.conf`: the
default desktop for new sessions (GNOME unless you change it), the
starting screen size, the session limit, and more. See
[section 8.4](#84-the-settings-file).

### 4.2 Installing web access (optional)

On the server, after the server package:

```
sudo dnf install ./entanglement-web-0.9.5-1.fc45.x86_64.rpm     # Fedora
sudo dnf install ./entanglement-web-0.9.5-1.el10.x86_64.rpm     # EL 10
sudo dnf install ./entanglement-web-0.9.5-1.el9.x86_64.rpm      # EL 9
sudo apt install ./entanglement-web_0.9.5-1_amd64.deb           # Debian, Ubuntu
```

(On Enterprise Linux, with EPEL on: section 4.1.)

Web access is **off until you turn it on**:

```
sudo systemctl enable --now entanglement-web
```

Then open its port in the firewall (see
[section 5](#5-network-ports-and-firewalls)).

Three things to know about web access:

**Logins go through the SSH server.** The web service checks a person's
password by logging in to the server's own SSH server, as that person,
from the server itself. So the SSH server must accept **password logins
from the server itself** (`localhost`). Most installations do. If yours
allows only SSH keys, you can allow passwords just for local logins by
adding this at the end of `/etc/ssh/sshd_config` and restarting the SSH
server:

```
Match Address 127.0.0.1,::1
    PasswordAuthentication yes
```

Because the real SSH server does the checking, its rules apply to web
logins too: who may log in, two-factor codes, and so on.

**The certificate.** Without one configured, the service makes its own
(self-signed) certificate, and browsers show a warning the first time.
For a certificate browsers trust, such as one from Let's Encrypt, set
`web_certificate` and `web_key` in `entanglement.conf` and restart
`entanglement-web`. The comments in `entanglement-web.service` show how to
let the service read a key that only root can read.

**Protection against guessing.** After 10 failed logins from one address
within 15 minutes, logins from that address are refused for a while.

### 4.3 Installing the client

On each person's computer:

```
sudo dnf install ./entanglement-client-0.9.5-1.fc45.x86_64.rpm   # Fedora
sudo dnf install ./entanglement-client-0.9.5-1.el10.x86_64.rpm   # EL 10
sudo apt install ./entanglement-client_0.9.5-1_amd64.deb         # Debian, Ubuntu
```

There is no client for Enterprise Linux 9 (its GTK and libadwaita are
too old): from there, use web access, or the client on another computer.

On Enterprise Linux 10 the client decodes H.264 with RPM Fusion's
ffmpeg libraries (EPEL's cannot): with EPEL and RPM Fusion on (4.1),

```
sudo dnf install --allowerasing ffmpeg-libs gstreamer1-plugin-libav
```

Without them the client still works, and the server sends JPEG instead.

**Entanglement** then appears among the computer's applications.

### 4.4 Checking the installation

On the server:

```
sudo entanglement-admin config
```

shows the settings in effect, or explains any mistake in the settings
file. From a person's computer, this checks the whole path without the
client:

```
ssh alice@desktops.example.org entanglement-connect --status
```

It answers "You have no session" (or describes the running one).

## 5. Network ports and firewalls

Entanglement needs **very few open ports**, because everything (the
screen, keyboard and mouse, sound, the clipboard and shared folders)
travels inside the SSH connection.

| Port | Direction | Needed for | Required? |
|---|---|---|---|
| **22/TCP** (SSH) | from people's computers **to the server** | the Entanglement client, other VNC viewers | yes, for the client |
| **8443/TCP** (HTTPS) | from people's browsers **to the server** | web access | only with web access |

Nothing else is needed: **no extra ports** for sound, video, the
clipboard or shared folders, and **no connections from the server back to
people's computers**.

Notes:

- If the SSH server uses another port, give it to the client as
  `server:port` (for example `desktops.example.org:2222`), or put it in
  `~/.ssh/config`. Tell web access about it with `ssh_port` in
  `entanglement.conf`.
- The web port can be changed with `web_port` in `entanglement.conf`
  (for example to 443, if nothing else uses it).
- Web access also logs in to the server's own SSH server, but over the
  internal `localhost` connection, which firewalls do not block.
- Without a login, web access answers only its pages and two small
  descriptions: `/supported.json` (the systems and desktops it supports)
  and `/about.json` (its name and version, so that tools such as VMpire
  can tell that a VM runs Entanglement).

### 5.1 The server's firewall

**Fedora** and **Enterprise Linux** (RHEL, AlmaLinux, Rocky Linux) use
firewalld. *Fedora Workstation's* standard firewall already allows SSH and
all ports above 1024, so nothing needs to change. *Fedora Server's* and
*Enterprise Linux's* allow SSH only; for web access, open its port:

```
sudo firewall-cmd --permanent --add-port=8443/tcp
sudo firewall-cmd --reload
```

If SSH is not allowed in your firewall zone:

```
sudo firewall-cmd --permanent --add-service=ssh
sudo firewall-cmd --reload
```

**Debian** and **Ubuntu** have no firewall turned on by default, so nothing needs to
change. If you use **ufw**:

```
sudo ufw allow OpenSSH
sudo ufw allow 8443/tcp        # only for web access
```

For other firewalls (nftables rules, a cloud provider's security groups, a
router's port forwarding), allow incoming TCP connections to port 22, and
to 8443 for web access.

### 5.2 The client computer's firewall

**No changes are needed.** The client and the browser only make outgoing
connections, which desktop firewalls allow. Nothing listens for incoming
connections on the client computer, not even for shared folders: the
server reaches a shared folder through the connection the client opened.

On restrictive networks (some companies, hotels, schools) outgoing
connections may be limited. People then need outgoing access to the
server's port 22 for the client, or to 8443 for the browser. Running web
access on port 443 is the most likely to get through such networks.

## 6. Using the Entanglement client

### 6.1 Logging in

Start **Entanglement** from your applications. The login window opens:

<p align="center"><img src="images/client-login.png" alt="The Entanglement client's login window" width="380"></p>

| Field | What to enter |
|---|---|
| **Server** | the server's name, such as `desktops.example.org` (add `:port` if its SSH server uses another port). Its **gear** button shows what that server offers, and the systems Entanglement supports (see 6.2). |
| **User name** | your user name on the server |
| **Desktop** | for a **new** session: GNOME, KDE Plasma, or the server's default. A running session keeps its desktop. Once the client knows the server, it offers only the desktops the server can run, and says which one is missing. |
| **Screen** | **Window** (a large window) or **Full screen**, sized to the screen the window is on. Its **gear** button holds the **Session scale**: the size of text and windows in the session, **As on this computer** (the scale of the screen the window is on) or 100 % to 300 %; the row shows the one chosen. |
| **Menu key** | the key that opens the client's menu (F8 unless you change it) |

Click **Connect**. The client remembers these choices for next time.

### 6.2 What the server offers

Each time you connect, the client asks the server what it offers and
keeps the answer: the server's system and Entanglement version, which
desktops it can run (and why not, as with KDE Plasma 5 on Enterprise
Linux 9), its default desktop, H.264 video and web access. Asking takes
no extra login and no noticeable time.

The **gear** button in the **Server** field shows that answer, with when
it was made, followed by the systems Entanglement supports (also under
**Supported Systems** in the window's ☰ menu). **Check Now** asks the
server again: for a server you have not connected to yet, or one that
has changed since (it logs in over SSH, so it may ask for your
password). A server whose Entanglement is older than 0.1.8 cannot
answer; the client then offers every desktop, as before.

If a server changed after it was checked (a desktop removed), the server
still refuses a desktop it cannot run when the session starts, and says
why; that connection updates what the client knows.

**The first time you connect to a server**, the client shows the
server's identity (its key fingerprint) and asks whether to trust it:

<p align="center"><img src="images/client-host-key.png" alt="The client asking whether to trust a new server" width="380"></p>

This protects you from connecting to an impostor. If you can, compare the
fingerprint with the one your administrator gives you, then click **Trust
and connect**. It is remembered, so you are only asked again if the
server's identity changes (which you should report to your
administrator).

Then the client asks for **your password** on the server:

<p align="center"><img src="images/client-password.png" alt="The client asking for the password" width="380"></p>

If the server asks for more, such as a one-time code, the client shows
that question too.

> **Tip:** the client uses your computer's normal SSH settings. If you
> already log in to the server with an **SSH key** (or have one loaded in
> an SSH agent), the client uses it, and no password is asked. Settings
> in `~/.ssh/config` (such as another port or user name for the server)
> apply as well.

### 6.3 Your desktop

A few seconds later your desktop appears. The first connection starts it
(this takes a few seconds); later connections return to it at once.

![The client showing a GNOME desktop on the server](images/client-session.jpg)

- **The desktop follows the window.** Resize or maximize the window, and
  the remote desktop takes the new size, just like a local one.
- **Full screen:** the button next to the menu button in the title bar,
  or **Full Screen** in the menu. In full screen, the desktop's own
  shortcuts (the Super key, Alt+Tab) go to the remote desktop. To leave
  full screen, rest the pointer at the top edge of the screen: the title
  bar comes back with the menu and a button to leave full screen.
- **High-resolution screens** get a desktop with the screen's full
  sharpness, and with the same scale as your own desktop (a laptop set
  to 150 % or 167 % in its display settings shows the session's text and
  windows at that size too). **Session scale** (the gear in the login
  window's **Screen** row) chooses another. GNOME and Plasma round the scale to steps of their
  own (Plasma to eighths: 167 % becomes 162.5 %). GNOME on Enterprise
  Linux 9 and 10 has only whole scales, so 150 % and 167 % become 200 %,
  unless fractional scaling is turned on for the user (`gsettings set
  org.gnome.mutter experimental-features "['scale-monitor-framebuffer']"`;
  then GNOME 40 makes 167 % into 175 %). The web page and other VNC
  viewers show the session at 100 %.

### 6.4 The menu

Press **F8** (or the menu key you chose), or click the **☰** button in
the title bar:

![The client's menu](images/client-menu.jpg)

| Menu item | What it does |
|---|---|
| **Full Screen** | switches between a window and full screen |
| **Resize Session with Window** | on: the desktop takes the window's size. Off: the desktop keeps its size and the picture is scaled down to fit. |
| **Play Sound** | plays the session's sound on this computer (on by default) |
| **Use Microphone** | lets applications in the session use this computer's microphone (off by default) |
| **Share Clipboard** | copy and paste between this computer and the session (on by default) |
| **Picture Quality** | Automatic, Best, Balanced or Less Data: what to favour, a sharp picture or less data (6.12) |
| **Connection Quality** | shows how good the connection to the server is (6.11) |
| **Send F8** | sends the menu key itself to the session |
| **Share a Folder…** | shares a folder of this computer with the session |
| **Stop Sharing the Folder** | stops sharing it |
| **Read-Only** | the session can read the shared folder but not change it |
| **Disconnect** | closes the connection; **your session keeps running** |
| **Log Out of the Session…** | ends the session: its applications are closed, and unsaved work is lost |

If F8 is needed by something else, for example when you run the client
inside another remote desktop that uses F8 itself, choose another menu key
in the login window: F9 to F12, Pause, or None.

### 6.5 Sound and microphone

Each session has its own "Entanglement" speakers and microphone, which the
session uses automatically.

- **Sound** from the session plays on your computer while **Play Sound**
  is on.
- **Your microphone** is used only after you turn on **Use Microphone**,
  and only while an application in the session is actually recording.
  The client remembers your choice.

Sound is compressed (Opus) to use little network capacity.

### 6.6 Copy and paste

What you copy on your computer can be pasted in the session, and what you
copy in the session can be pasted on your computer: text, formatted text
(bold, links, tables) and pictures. What you copy on your
computer is passed to the session when the Entanglement window is active
(or becomes active). Turn **Share Clipboard** off in the menu to keep the
two apart. Your administrator may limit copying to one direction, or turn
it off.

- **Pictures** arrive as PNG, whatever kind they were. The limit is 50 MB
  for a picture and 10 MB for text. On a slow connection a large picture
  takes a while to arrive; the screen and the keyboard go on working
  meanwhile.
- **After you disconnect**, copied text can still be pasted. So can a
  picture or formatted text that had arrived completely.
- **Files** are not copied this way: use a [shared folder](#67-sharing-a-folder).
- **Formatted text and pictures need** Entanglement 0.9.0 or newer on both
  the server and your computer. With an older version on either side, and
  with other VNC viewers, plain text is copied. For the web page, see
  [Copy and paste in the browser](#72-copy-and-paste-in-the-browser).

### 6.7 Sharing a folder

**Share a Folder…** lets you pick a folder on your computer. It appears in
the session as **`~/Entanglement/`*folder name***, and applications there
can open and save files in it directly.

- The folder stays shared in later connections too, until you choose
  **Stop Sharing the Folder**.
- With **Read-Only** on, the session can read the folder but cannot
  change, add or delete anything.
- The session can reach **only that folder**, nothing else on your
  computer.
- The folder is available only while you are connected.

Your administrator may turn folder sharing off.

### 6.8 Disconnecting and logging out

- **Disconnect** (or closing the window) leaves your desktop running on
  the server. Connect again, from any computer, to continue.
- **Log Out of the Session…** ends your desktop, like logging out of a
  computer. Save your work first.
- You can also log out from inside the desktop itself, as usual.

Your administrator may set sessions to end after a period with nobody
connected.

### 6.9 Starting the client from a terminal

```
entanglement alice@desktops.example.org
```

connects at once, skipping the login window. `--menu-key F9` chooses
another menu key. `--h264` chooses how moving pictures are decoded:
`auto` (the default: hardware if there is any, else software),
`software`, `off` (still pictures only) or a GStreamer decoder's name
such as `vah264dec`. If the client crashes or the picture breaks up
while things move, try `--h264 software`, then `--h264 off`. `--scale`
sets the session scale (`auto`, or `100` to `300`). These choices are
remembered for the next start.

### 6.10 Other VNC viewers

Entanglement desktops speak the standard VNC protocol, so other VNC
viewers (TigerVNC, for example) can connect too, through SSH. On your
computer:

```
socat TCP-LISTEN:5900,bind=127.0.0.1 EXEC:"ssh alice@desktops.example.org entanglement-connect"
vncviewer localhost::5900
```

The connection is still encrypted by SSH. Sound comes uncompressed, and
folder sharing and keyboard-layout following are available only in the
Entanglement client. With other viewers, the session's keyboard layout
should match your keyboard.

### 6.11 Connection quality

**Connection Quality** in the menu shows how the connection is doing,
measured by the server every second and updated while the window is
open:

- **Round trip:** how long it takes for what you do (a key, a click) to
  reach the session and for the screen's answer to come back. On a
  local network it is a few milliseconds.
- **Throughput:** roughly how fast pictures get through, measured when
  the screen changes a lot. On a fast network it shows as "more than" a
  figure: the connection was faster than the measurement can tell.
- **Sending now:** what the server is sending at the moment.

And a word for it:

| Word | Round trip | What it feels like |
|---|---|---|
| **Good** | under 40 ms | typing and the pointer respond at once |
| **Good for office work** | under 40 ms | as above, but the throughput is under 3 Mbit/s: video will be jerky |
| **Usable** | 40–120 ms | a slight delay when typing |
| **Slow** | over 120 ms | typing and the pointer respond late |

A slow round trip usually comes from Wi-Fi, a mobile connection or a
long distance to the server; a wired connection, or a server closer to
you, helps. The round trip also grows while a lot is being sent (a video
over a slow connection), because the screen's pictures queue up. Servers
measure the connection from Entanglement 0.1.11 on. TigerVNC and other
viewers are measured too (the administrator sees it in the connection
records), but cannot show it.

### 6.12 Picture quality

**Picture Quality** in the menu chooses what to favour. The choice takes
effect at once and is remembered for the next connection:

| Choice | What it does | Use it for |
|---|---|---|
| **Automatic** | Balanced, switching to Less Data by itself while the connection is full (the server sends nearly all it can carry, or pictures queue up), and back once it has room again (the default) | almost always |
| **Best** | keeps the picture sharp (lossless) while scrolling and dragging windows; video gets twice the usual bit rate | a fast local network |
| **Balanced** | sharp still pictures, compressed video for anything that moves a lot | when Automatic switches back and forth more than you like |
| **Less Data (Slow Connections)** | at most 15 pictures a second, compressed video sooner and at a third of the bit rate, lighter sound (32 kbit/s instead of 96, or 128 with Best) | Wi-Fi, mobile or home connections, or when Connection Quality says Slow |

Less Data sends roughly half as much while reading web pages or watching
a video, and a sixth as much for video where H.264 is not available
(JPEG, at up to 15 pictures a second).
**Connection Quality** (6.11) shows which one is in effect, and whether
Automatic chose it.

Pictures are sent as the screen changes, without the client asking for
each one, as fast as the connection takes them: video stays smooth even
when the round trip is long (on a 50 ms connection, 58 pictures a second
instead of 15).
Still pictures stay sharp with every choice: once the screen stops
changing, it is sent again without loss.

In the web page, the menu's **Picture quality** does the same. Other VNC
viewers' quality settings (TigerVNC's, for example) are followed too:
their quality levels 8–9 are Best, 6 (or none) Automatic, 4, 5 and 7
Balanced, and 0–3 Less Data.

## 7. Using Entanglement in a web browser

If your administrator has turned on web access, go to:

**`https://desktops.example.org:8443/`** (with your server's name)

If the server uses its own certificate, the browser warns the first time
that the connection is "not private". Ask your administrator whether that
is expected before continuing.

<p align="center"><img src="images/web-login.png" alt="The web login page" width="620"></p>

Enter your **user name** and **password** on the server, choose a
**desktop** for a new session if you like, and click **Connect**. If the
server asks for more, such as a one-time code, the page asks for it next.
The page offers only the desktops the server can run (on Enterprise
Linux 9, only GNOME). **Supported systems**, under the form, lists the
desktops this server offers and the systems Entanglement supports. (The
page does not show the server's system or versions: anyone can open it
before logging in.)

Your desktop appears in the browser tab. It is **the same session** the
client uses: a desktop you left open in the client is waiting for you
here, and the other way around.

![A desktop session in a web browser](images/web-session.jpg)

The desktop follows the size of the browser window.

### 7.1 The web menu

The small tab at the **top center** of the page opens the menu:

![The web page's menu](images/web-menu.jpg)

| Menu item | What it does |
|---|---|
| **Full Screen** | uses the whole screen for the desktop |
| **Use Video for Moving Pictures** | sends moving pictures as H.264 video (on by default; not shown where the browser cannot play it). Off, they come as JPEG pictures, which need more network capacity. |
| **Play Sound** | plays the session's sound in the browser (on by default) |
| **Use Microphone** | lets applications in the session use the browser's microphone. The browser asks your permission first; 🎙 on the menu tab shows when it is in use. |
| **Send Ctrl+Alt+Del** | sends that key combination, which the browser or your computer would otherwise catch |
| **Clipboard** | a box showing text copied in the session; text typed here goes to the session with **Send to the Session's Clipboard**, and pictures can be pasted here (see 7.2) |
| **Copy to This Computer** | shown when the session copied something that the browser has not let the page pass on yet |
| **Picture quality** | Automatic, Best, Balanced or Less data (slow connections): see 6.12 |
| **Connection** | how good the connection to the server is: the round trip, the throughput and what is being sent now (see 6.11) |
| **Disconnect** | closes the connection; your session keeps running |
| **Log Out of the Session…** | ends the session (unsaved work is lost) |

### 7.2 Copy and paste in the browser

Text, formatted text and pictures can be copied both ways. Browsers limit
what a page may do with your computer's clipboard, so it is not quite as
automatic as in the client.

- **From the session to your computer:** what you copy goes to your
  computer's clipboard by itself. If the browser does not allow that at
  the moment, the page tries again when you next type or click in it, and
  the menu has the button **Copy to This Computer**. (Firefox allows it
  only just after a key or a click; a large picture on a slow connection
  may arrive too late for that.)
- **From your computer to the session, in Chrome, Edge and other
  Chromium-based browsers:** what you copied goes to the session when you
  return to the browser tab. They ask permission once.
- **From your computer to the session, in Firefox and others:** open the
  menu and paste into the **Clipboard** box. A picture or formatted text
  goes to the session at once; for plain text, click **Send to the
  Session's Clipboard**. Then paste in the session.
- The limits are those of the client: 50 MB for a picture, 10 MB for text.
- A session that was already running when the server was upgraded to 0.9.0
  copies only plain text until you log out of it.

### 7.3 What the browser cannot do

Folder sharing is available only in the Entanglement client. The
browser's own shortcuts (such as Ctrl+W) may go to the browser rather than
the session; full screen helps with some of them.

## 8. Administering the server

### 8.1 The `entanglement-admin` command

`entanglement-admin` lists the sessions, ends them, checks the
settings, writes troubleshooting reports, and (when connection records
are on) shows how the server was used (`history`, `usage`, `bandwidth`,
`resources`: see 8.5). In bash, Tab completes its commands, options and
values, and for `end` the users with a session (with the
`bash-completion` package; in shells started after installing the
server). Anyone can list sessions; ending other people's sessions and
seeing who is connected require root (use `sudo`).

**Listing sessions:**

```
$ sudo entanglement-admin
USER   DESKTOP     SIZE      STATE    STARTED           CONNECTED                   CPU   MEMORY
alice  GNOME       1440x848  running  2026-12-06 12:49  2 viewers                   0.35  1.02 GB
bob    KDE Plasma  1600x900  running  2026-12-06 12:55  no, since 2026-12-06 12:55  0.00  701.0 MB
2 of at most 25 sessions.
```

| Column | Meaning |
|---|---|
| **USER** | whose session it is |
| **DESKTOP** | GNOME or KDE Plasma |
| **SIZE** | the desktop's current screen size (without root: the size it started with) |
| **STATE** | `starting`, `running` or `ending` |
| **STARTED** | when the session began |
| **CONNECTED** | how many viewers are connected, or since when nobody has been (root only: others see `?`) |
| **CPU** | the CPU the user's processes use now, in processors: 1.0 is one processor busy all the time (averaged over the last few seconds) |
| **MEMORY** | the memory they use now, without the file cache the system can drop when it needs the room |

CPU and memory are the user's whole systemd slice (`user-UID.slice`), so
they include the user's other logins on the server, such as SSH, and
anything they left running.

A browser with sound on counts as two viewers, because the sound has its
own connection.

**Ending sessions:**

```
sudo entanglement-admin end bob          # log bob out
sudo entanglement-admin end alice bob    # several people
sudo entanglement-admin end --all        # everyone (before maintenance, say)
```

This logs people out as if they had done it themselves: **their
applications are closed and unsaved work is lost**, so warn them first.
Without `sudo`, people can end only their own session.

**Checking the settings:**

```
$ sudo entanglement-admin config
max_sessions = 25
disconnected_timeout = 0
desktop = gnome
size = 1280x800
web_address = ::
web_port = 8443
web_certificate = (self-signed)
web_key = (self-signed)
ssh_port = 22
clipboard = both
folder_sharing = yes
connection_records = no
connection_records_days = 90
```

If the settings file has a mistake, it says what and where, and exits
with status 1. The server then uses the defaults until the file is fixed.

**Troubleshooting report:**

```
$ sudo entanglement-admin report
Writing the report to /home/alice/entanglement-report-server-20261206-201500.txt ...
  System
  Packages
  ...
Done: /home/alice/entanglement-report-server-20261206-201500.txt (84213 bytes).
```

When something goes wrong, this gathers what is needed to find out why
into one text file to send to whoever is helping you: the system and the
desktops' packages, the settings, the sessions and their logs, SELinux or
AppArmor denials, the firewall, and for each user with a session (and
you) their desktop's services, PipeWire and logs. Name users to look at
someone in particular: `sudo entanglement-admin report bob`. It only
reads, and takes up to a minute. It has no passwords or keys, but has
host names, user names and addresses in it: look it over before posting
it in public. On a computer with only the client, `entanglement --report`
writes the client's part (graphics, H.264 decoders, its log and crashes).

### 8.2 What people can do themselves

Over SSH, without the client:

```
ssh alice@desktops.example.org entanglement-connect --status   # show my session
ssh alice@desktops.example.org entanglement-connect --end      # log out of it
```

### 8.3 Logs

```
journalctl -t entanglement-session      # sessions, the agent and the desktops
journalctl -u entanglement-web          # web logins
```

### 8.4 The settings file

`/etc/entanglement/entanglement.conf` holds lines of the form
`name = value`; `#` starts a comment. Settings left out have the defaults
shown. Changes apply to sessions started afterwards; after changing a web
setting, restart web access (`sudo systemctl restart entanglement-web`).

| Setting | Default | Meaning |
|---|---|---|
| `max_sessions` | `25` | the most sessions at the same time |
| `disconnected_timeout` | `0` | end a session after this many minutes with nobody connected (`0`: never) |
| `desktop` | `gnome` | the desktop of new sessions unless people choose: `gnome` or `plasma` |
| `size` | `1280x800` | the starting screen size of new sessions (the client and browser then resize them) |
| `clipboard` | `both` | copy and paste: `both`, `to-session` (only into sessions), `from-session` (only out of them) or `off` |
| `folder_sharing` | `yes` | whether people may share folders with their sessions |
| `web_address` | `::` | the address web access listens on (`::` means all) |
| `web_port` | `8443` | web access's port |
| `web_certificate`, `web_key` | (none: self-signed) | web access's certificate and key, as PEM files |
| `ssh_port` | `22` | the port of this server's SSH server, used by web logins |
| `connection_records` | `no` | keep a record of each connection and session (see 8.5) |
| `connection_records_days` | `90` | delete connection records after this many days (`0`: keep them until you delete them) |

The server enforces `clipboard` and `folder_sharing`, whatever program
people connect with.

### 8.5 Connection records

Entanglement can keep a record of how the server is used, for
administrators: who connected, when and for how long, and from where.
It is **off unless you turn it on**, because the records are personal
data. Tell the people who use the server before you turn it on (they can
read in 8.6 what is recorded). To turn it on, add this to
`/etc/entanglement/entanglement.conf`:

```
connection_records = yes
```

It applies to connections made afterwards. Records are deleted after 90
days (`connection_records_days`; `0` keeps them until you delete them).
They are kept in `/var/lib/entanglement/connections.jsonl` (one JSON
object per line, readable only by root).

**Connections** in the last 30 days, oldest first:

```
$ sudo entanglement-admin history
started           duration    user   viewer             from          desktop  session   size                ended by
----------------  ----------  -----  -----------------  ------------  -------  --------  ------------------  ----------------------------------
2026-12-08 09:02  3 h 12 min  alice  client 0.1.9       192.0.2.24    gnome    new       2560x1440 at 150 %  disconnected
2026-12-08 13:40  45 min      alice  web (Firefox 140)  198.51.100.7  gnome    rejoined  1600x900            logged out (Log Out in the viewer)
```

`--sessions` lists the sessions instead (when each started and ended, and
how). **Usage** adds them up:

```
$ sudo entanglement-admin usage --since 2026-11-01
user   connections  total time   average     last
-----  -----------  -----------  ----------  ----------------
alice  41           62 h 10 min  1 h 31 min  2026-12-08 13:40
bob    12           9 h 05 min   45 min      2026-12-07 16:02
```

`--by desktop` or `--by viewer` groups them differently.
`history --sessions` also shows each session's CPU and memory (servers
from 0.2.0 on).

**Bandwidth** shows the network the connections used, to plan a
server's network:

```
$ sudo entanglement-admin bandwidth
size                connections  time         average     busy (typical)  busy (most)  peak         in (average)  round trip  throughput
------------------  -----------  -----------  ----------  --------------  -----------  -----------  ------------  ----------  -----------
1280x800            14           11 h 20 min  310 kbit/s  2.1 Mbit/s      5.8 Mbit/s   16.2 Mbit/s  1.9 kbit/s    4.2 ms      85.0 Mbit/s
1920x1080 at 150 %  9            8 h 05 min   540 kbit/s  3.6 Mbit/s      9.4 Mbit/s   24.0 Mbit/s  2.4 kbit/s    38 ms       12.4 Mbit/s
```

The figures are from the server to the viewer, except the last column.
**Average** is over the whole time connected (mostly idle time, when
almost nothing is sent). **Busy** is a connection's busiest ten seconds:
**typical** for the middle connection, **most** for the busiest one; it
is what to plan for when several people are busy at once. **Peak** is the
busiest single second, usually the first picture after connecting.
**Round trip** and **throughput** say how good the connections were
(6.11): the middle connection's typical round trip, and its throughput
(on fast networks a lower bound). `--by user` shows who has slow
connections, for example people working over Wi-Fi or from home.
`--by viewer`, `--by encoding` (H.264, JPEG or ZRLE: what the connection
used for moving pictures) or `--by user` groups them
differently. Servers record these figures from 0.1.10 on, the round trip
and throughput from 0.1.11 on.

**Resources** shows the CPU and memory sessions used, to plan a
server's processors and memory:

```
$ sudo entanglement-admin resources
desktop     sessions  time         CPU (average)  CPU busy (typical)  CPU busy (most)  memory (average)  memory peak (typical)  memory peak (most)
----------  --------  -----------  -------------  ------------------  ---------------  ----------------  ---------------------  ------------------
GNOME       31        96 h 40 min  0.18           1.10                2.08             1.05 GB           1.31 GB                1.92 GB
KDE Plasma  8         20 h 15 min  0.14           0.95                1.62             880.0 MB          1.08 GB                1.40 GB
```

CPU is in processors (1.0 is one processor busy all the time), for the
whole session, desktop and applications. **Average** is over the
sessions' whole time (mostly idle). **Busy** is a session's busiest ten
seconds: **typical** for the middle session, **most** for the busiest.
Memory leaves out the file cache the system can drop. Like the CPU and
MEMORY columns of `list`, they count everything the user ran on the
server while the session was on, including other logins such as SSH.
`--by user` shows who uses the most.

`--by encoding` shows what encoding the connections' pictures and sound
cost the server (part of the sessions' CPU above):

```
$ sudo entanglement-admin resources --by encoding
encoding      connections  time         CPU time  CPU (average while connected)  CPU per picture
------------  -----------  -----------  --------  -----------------------------  ---------------
H.264         22           6 h 05 min   1752.0 s  0.08                           7.92 ms
JPEG          3            50 min       90.0 s    0.03                           2.71 ms
ZRLE          39           92 h 30 min  380.2 s   0.00                           4.10 ms
Opus (sound)  17           40 h 12 min  95.3 s    0.00                           —
```

A connection is counted under each encoding it used; the time is those
connections' whole time, so the average is low when they were mostly
idle. **CPU per picture** is the better guide: H.264 is counted only for
the pictures sent as H.264, ZRLE for the rest.

Servers record these from 0.2.0 on.

All four take the same options: `--since` and
`--until` take a day (`2026-11-01`) or a number of days ago (`7d`; `0d`
is today);
`--user` shows one person's; `--format csv` or `--format json` is for
spreadsheets and other tools (JSON has every field, such as the browser's
screen size and time zone).

A connection's end says how it ended: **disconnected** (the viewer closed
or the network went away), **logged out (Log Out in the viewer)**,
**logged out from the desktop**, **ended by the administrator or the
system**, **nobody connected for N minutes** (the disconnected timeout),
or an **error**.

The records are as good as what the viewers say about themselves: a
user could make up records about their own connections, but not about
anyone else's.

### 8.6 What the records contain

When the administrator turns connection records on (8.5), the server
keeps, for each connection:

- your user name, when you connected and disconnected, and the address
  you connected from;
- the desktop, whether the connection started your session or rejoined
  it, and the session's screen sizes and scales;
- how much data went each way, by kind (picture, sound, clipboard,
  files, keyboard and mouse, microphone), how many pictures were sent and
  how many as H.264 video, and the busiest moments;
- how good the connection was: its round trips (the lowest, the typical
  one and the slow moments) and its throughput (6.11);
- how much CPU time the server spent encoding its pictures (by kind:
  H.264, JPEG, ZRLE, raw) and sound;
- how the connection ended;
- with the Entanglement client: its version and your computer's system
  (such as "Fedora Linux 45");
- with a web browser: the browser and its version, the operating system,
  the screen size and pixel ratio, the language and time zone, and
  whether it can decode H.264 video and use a microphone.

And for each session: when it started and ended, the desktop, how it
ended, and the CPU and memory it used (on average, its busiest ten
seconds and its peak). Nothing you type, see or copy in the session is recorded. Records
are deleted after 90 days unless the administrator chose otherwise. Ask
your administrator whether they are on.

### 8.7 Planning the network

How much network each person needs depends mostly on what they do, much
less on the screen size. These figures were measured in the test virtual
machines (GNOME, a viewer on a fast network asking for every picture)
with repeatable work, one minute each: **average** over the minute and,
after the slash, the **busiest ten seconds**, in Mbit/s from the server
to the viewer.

With H.264 (the Entanglement client and web browsers, when the server
has an encoder):

| What the person does | 1280×800 | 1920×1080 | 2560×1440 |
|---|---|---|---|
| Nothing (a document open) | 0.01 / 0.03 | 0.01 / 0.05 | 0.01 / 0.01 |
| Typing in a document | 0.14 / 0.32 | 0.18 / 0.29 | 0.26 / 0.43 |
| Reading web pages (paging down) | 1.6 / 2.3 | 1.7 / 2.9 | 1.4 / 3.8 |
| A video in the web browser | 1.4 / 2.0 | 1.3 / 1.9 | 1.1 / 1.5 |
| A video on the whole screen | 1.9 / 2.6 | 3.0 / 4.2 | 3.0 / 4.7 |

Without H.264 (a server with no encoder, see 4.1, or a viewer that
cannot decode it), moving pictures go as JPEG; viewers that take neither
get ZRLE only:

| What the person does | 1280×800 | 1920×1080 | 2560×1440 |
|---|---|---|---|
| Typing in a document | 0.57 / 0.69 | 1.0 / 1.4 | 1.3 / 1.9 |
| Reading web pages | 2.4 / 3.1 | 2.3 / 4.0 | 1.7 / 4.3 |
| A video in the web browser, JPEG | | 27 / 42 | |
| A video on the whole screen, JPEG | | 79 / 117 | |
| The same with Less Data (6.12) | | 4.7 / 7.4 and 12 / 17 | |
| Any video, ZRLE | 150–210 | 150–210 | 150–210 |

(JPEG at 1920×1080 only; it sends up to 60 pictures a second where the
network allows, fewer on a slower one, and Automatic picture quality
switches to Less Data when the network is full.)

What this means:

- **Office work and reading need little**: well under 1 Mbit/s on
  average, a few Mbit/s while scrolling. The first picture after
  connecting is a burst (up to about 20 Mbit/s for a second).
- **Video needs H.264.** Without it video is sent as JPEG pictures,
  15 to 20 times as much (27–79 Mbit/s here), or as lossless pictures
  (150–210 Mbit/s) to viewers that take no JPEG, so on a real network it
  stutters and fills the link. On Enterprise Linux, turn on RPM Fusion (4.1).
- **H.264 caps itself** at about 3 bits per pixel each second: 3 Mbit/s
  at 1280×800, 6 at 1920×1080, 11 at 2560×1440. The test machines could
  not draw a full-screen video at 2560×1440 faster than 21 pictures a
  second; a faster server sends more, up to that cap.
- **Sound** adds about 100 kbit/s while something plays (130 with Best,
  30 with Less Data; the Entanglement client and browsers; other VNC viewers that take sound get it
  uncompressed, 1.5 Mbit/s). The **microphone** sends about 32 kbit/s
  while in use.
- **From the viewer** (keyboard and mouse) is a few kbit/s.

**An example:** 25 people at 1920×1080, most doing office work and
reading, a few watching videos: at most a third of them are busy at the
same moment, so plan for roughly 8 × 3 Mbit/s plus the rest's averages:
about 30 Mbit/s from the server. Each person's own connection needs
2–5 Mbit/s to feel quick. `entanglement-admin bandwidth` (8.5) shows what
your server's connections really used once connection records are on.

**Processors and memory.** Measured in the test virtual machine (Fedora,
GNOME, 1920×1080), for the whole session:

| What the person does | CPU (processors) | Memory |
|---|---|---|
| Nothing (session idle, or nobody connected) | about 0 | 0.7–0.75 GB |
| Office work, reading | 0.1–0.5 while typing or scrolling | about 1 GB |
| Watching a full-screen video in Firefox | about 2 (1.8 on average) | 1.3–1.6 GB |

Of that, encoding what is sent to the viewer takes (per picture, at
1920×1080; pictures a second times this is the CPU):

| Encoding | CPU per picture | Video at up to 60 pictures a second |
|---|---|---|
| H.264 (x264, in software) | 7–15 ms | about 0.3–0.5 processors |
| JPEG (browsers without H.264) | about 3 ms | about 0.12 processors |
| ZRLE (lossless; still pictures, typing) | about 3 ms while typing and scrolling, 14 ms for a whole changing screen | about 0.5 processors |
| Opus (sound) | | about 0.02 processors while something plays |

A hardware H.264 encoder (VA-API, 4.1) takes most of the H.264 work off
the processors: on an AMD Radeon 780M, about 2 ms of CPU per picture at
1600×880 (the chip itself takes about 10 ms). Applications themselves (decoding the video, drawing web
pages) take the rest. **An example:** 25 people, most doing office work,
a few watching videos: plan about 8 processors (5 busy people at 1–2
each, the rest near idle) and 25–35 GB of memory, plus the system's own.
`entanglement-admin resources` (8.5) shows what your server's sessions
really used.

### 8.8 Good to know

- **One session per person.** GNOME and KDE Plasma do not allow the same
  person two desktop sessions at once, so a person has one desktop: GNOME
  *or* Plasma.
- **No administrator pop-ups in remote sessions.** Entanglement's polkit
  rules quietly refuse firmware updates, software sources, network
  settings and power actions (shut down, restart) to everyone who is not
  sitting at the server itself. Remote users are never asked for an
  administrator password; administrators use `sudo` over SSH for those
  tasks.
- **Removing the server package logs everyone out.**
- **On Debian**, the server package lets all users use the graphics
  card's render devices (newer systemd versions do this by default),
  which remote sessions need. The README explains how to undo this.

## 9. Troubleshooting

| Problem | What to check |
|---|---|
| The client cannot connect | Can you `ssh user@server` from a terminal? If not, check that the SSH server runs and that port 22 is open (section 5). |
| "Unknown server" appears again for a known server | The server's identity changed: ask your administrator before trusting it. |
| The browser cannot reach the page | Is web access on (`systemctl status entanglement-web`) and is port 8443 open in the server's firewall? |
| Web login fails, but SSH works | The SSH server must accept passwords from `localhost` (section 4.2). See `journalctl -u entanglement-web`. |
| The browser's screen freezes, turns green or breaks up while something moves | Update the server to 0.9.3 or newer, and reload the page with Ctrl+Shift+R. Otherwise turn off **Use Video for Moving Pictures** in the web menu. |
| The browser warns about the certificate | Expected with the self-signed certificate; configure a real one (section 4.2). |
| "KDE Plasma 5 cannot be shared" | Plasma 5 (Enterprise Linux 9 has 5.27) sends no picture of a screen with no display; use GNOME there. |
| KDE Plasma sessions fail on Debian 13 or Ubuntu 26.04 | Plasma before 6.8 needs a graphics card with 3D acceleration on the server; use GNOME there. |
| No sound in the client | The client plays sound with `pw-cat` (package `pipewire-utils` on Fedora, `pipewire-bin` on Debian). Check **Play Sound** in the menu. |
| Typed characters come out wrong | With the client, the layout follows yours (GTK 4.18 or newer). With other viewers, set the session's keyboard layout to match your keyboard. |
| "The server is full" | The server runs `max_sessions` sessions already; see `sudo entanglement-admin`. |
| Text in the session is tiny or huge | Check **Session scale** (the gear in the login window's **Screen** row, or `--scale`). A session last used from the web page or another VNC viewer is at 100 % until the client sets its scale again. |
| A session is stuck | `sudo entanglement-admin end USER`, then connect again. |
| "The desktop started, but its screen cannot be shared" | The agent could not get the desktop's screen. If the message names PipeWire, check that it runs for that user (`systemctl --user status pipewire.socket` as them); Entanglement starts it when it can. See `journalctl -t entanglement-session`. |

Anything else, or none of the above helps: run `sudo entanglement-admin
report` on the server (or `entanglement --report` on your own computer,
for problems with the client) and send the file it writes to whoever
helps you (section 8.1).

## 10. How it works: a semi-technical overview

### 10.1 The pieces

![How the pieces of Entanglement connect](images/architecture.png)

Entanglement is made of a few small programs, written in Rust:

- **`entanglement-session`**: one per person, run by a systemd service
  (`entanglement-session@USER.service`). It opens a real login session
  for the person (through PAM and systemd-logind, like a login screen
  would), starts GNOME Shell or KWin **headless**, with a virtual monitor
  instead of a real one, and starts the agent inside it. It restarts the
  agent if it stops, and closes everything when the person logs out.
- **`entanglement-agent`**: the VNC server inside each session, and the
  only part that knows GNOME from Plasma. It reads the screen, injects
  keyboard and mouse input, resizes the virtual monitor, and handles
  sound, the clipboard, shared folders and the keyboard layout. It listens
  only on a private socket in the person's own runtime directory
  (`/run/user/UID/entanglement/vnc.sock`), never on the network.
- **`entanglement-connect`**: what a client runs on the server, over SSH.
  It starts the person's session if it is not running, waits for it, and
  then simply passes bytes between the SSH connection and the agent's
  socket.
- **`entanglement-admin`**: the administration command.
- **`entanglement-web`** (optional): the web server for browser access.
- **The client**: a GTK 4 application that opens the SSH connection and
  shows the desktop.

### 10.2 What happens when you connect

1. The client runs your system's `ssh` command:
   `ssh user@server entanglement-connect`. SSH does all the
   authentication (password, key, two-factor) and the encryption, so
   Entanglement adds no new login system to trust.
2. On the server, `entanglement-connect` checks whether your session
   exists. If not, it asks systemd to start
   `entanglement-session@you.service`. Polkit rules let people start and
   stop their own session unit, and no one else's.
3. The session starts the desktop and the agent, and
   `entanglement-connect` joins the SSH connection to the agent's socket.
4. From then on, the client and the agent talk the **VNC protocol (RFB)**
   through SSH: the agent sends screen updates, the client sends keyboard
   and mouse events.
5. When you disconnect, only the connection ends; the systemd service
   keeps the session running, independent of SSH.

### 10.3 Inside the agent

- **Screen:** the desktop's compositor sends the screen as a **PipeWire**
  stream: Mutter's remote desktop and screen cast interfaces (D-Bus) on
  GNOME, KWin's screen cast protocol on Plasma. The agent compares each
  frame with the last one and sends only the changed areas.
- **Encoding:** still pictures are compressed **losslessly** (ZRLE). When
  much of the screen keeps changing (video, scrolling, a window being
  dragged) and both sides can, the agent switches to **H.264** video
  using GStreamer (hardware VA-API or NVIDIA encoders when available,
  otherwise x264 or OpenH264), or else to **JPEG** pictures (Tight
  encoding, which the client, noVNC and TigerVNC take), and sends a
  lossless picture again a moment after the movement stops.
- **Input:** keyboard and mouse events go to the compositor through
  Mutter's remote desktop interface on GNOME, and KWin's fake-input
  protocol on Plasma.
- **Pointer:** the agent sends the pointer's shape separately, so the
  client draws the pointer locally and it moves without delay.
- **Resizing:** when the client's window changes size, the agent changes
  the size of the virtual monitor.
- **Connection quality:** once a second the agent sends a VNC *fence*, a
  marker the viewer sends straight back once it has read everything
  before it; the time that takes is the round trip. A fence right behind
  a large picture comes back later by the time the picture took to get
  through, which gives the throughput. The client and the web page show
  the results; the connection records keep them.
- **Pacing:** viewers that can (the client, noVNC, TigerVNC) take
  *continuous updates*: the agent sends pictures as the screen changes
  instead of waiting to be asked for each, with a fence behind each one;
  while too much is still on its way, it waits, so a slow connection is
  not flooded with pictures that would arrive late. Automatic picture
  quality uses the same measurements.
- **Extras in the same stream:** sound (Opus-compressed, both ways),
  the clipboard, the keyboard layout and shared folders travel as
  extension messages inside the same VNC connection, so they need no
  extra ports. Standard VNC viewers simply do not ask for them.

### 10.4 Sound

Each session's PipeWire has virtual "Entanglement" speakers and
microphone. The agent records the speakers, compresses the sound with
Opus (about 130 kbit/s) and sends it to the client, which plays it with
PipeWire's `pw-cat`. The microphone works the other way (about 32 kbit/s),
and only when the person has allowed it and an application is recording.

### 10.5 Shared folders

The client serves the chosen folder with OpenSSH's own `sftp-server`,
locked in a **bubblewrap** sandbox that contains only that folder (and
read-only system programs), and sends the file-transfer conversation
inside the existing connection. In the session, the agent mounts it with
**sshfs** at `~/Entanglement/NAME`. Because the sandbox holds only the
shared folder, the server cannot reach any other file on the client
computer, and no connection from the server to the client is ever opened.

### 10.6 Web access

`entanglement-web` runs as an unprivileged, dynamically created system
user. It serves the login page and **noVNC**, a VNC viewer written in
JavaScript, over HTTPS. When someone logs in, it runs
`ssh USER@localhost entanglement-connect` with the password they typed,
so the server's SSH rules decide who gets in, exactly as for the client.
The VNC stream then flows between the browser (a secure WebSocket) and
that SSH connection. Sound uses a second connection over the same SSH
login, and browsers decode H.264 video and Opus sound with their built-in
WebCodecs support.

### 10.7 Security in brief

- **One way in:** SSH. Entanglement opens no network ports of its own,
  apart from optional web access.
- **Separation between people:** each session runs as its own user, and
  its agent's socket lives in that user's private runtime directory.
- **No administrator prompts** in remote sessions, thanks to the polkit
  rules (section 8.8).
- **Server-side policy:** clipboard and folder-sharing limits are
  enforced by the agent, not by the client, so they cannot be bypassed
  with another viewer.
- **SELinux** (Fedora): the session program is labeled like a display
  manager, so it may start login sessions.

## 11. Release notes

What each version brought, newest first. Every version so far is a
pre-release. The packages, with their SHA-256 checksums, and the full notes
are at <https://github.com/dowdle/entanglement/releases>. Sessions that are
running during an upgrade keep the old version until they end. How to
install or upgrade is in [chapter 4](#4-installing).

### 0.9.5 (December 2026)

- **Video is encoded on AMD graphics chips.** Entanglement passed over their
  H.264 encoders and used the processors instead. On Fedora this needs a
  driver from RPM Fusion: see "Video on the graphics chip" in
  [chapter 4](#4-installing).
- **Very large screens keep H.264.** A screen too big for the graphics
  chip's encoder (over 4096 pixels wide or high on AMD) is now encoded by the
  processors.
- **A graphics driver installed later is noticed** by the next session.

### 0.9.4 (December 18, 2026)

- **Ubuntu 26.04 LTS** is supported, with the packages for Debian 13.
- **On Ubuntu, GNOME looks as it does when you log in at the computer:**
  with Ubuntu's dock, theme, desktop icons and settings. Before, sessions
  got GNOME without them.
- **The microphone is always the session's default one.** In some sessions, on
  any system, programs recorded what the speakers played (or silence) unless
  **Entanglement (the client's microphone)** was chosen in the sound settings.

### 0.9.3 (December 18, 2026)

(0.9.1 and 0.9.2 were test versions with parts of this.)

- **Web access no longer freezes in Chrome** and other browsers made from
  Chromium (seen with versions 158 and 159). With the kind of video that
  most servers sent, they hold each picture back until the next one
  arrives, so the page stopped as soon as something moved. The server now
  sends a kind that they show at once (H.264 Constrained Baseline; about a
  tenth more data for a desktop). Where its encoder cannot make that, and in
  sessions started before the upgrade, the page notices within two seconds
  and goes on with JPEG pictures.
- **Copy and paste of formatted text and pictures in the web page**, both
  ways, as far as browsers allow it. See
  [Copy and paste in the browser](#72-copy-and-paste-in-the-browser).

### 0.9.0 (December 18, 2026)

The number is much higher because Entanglement is in regular use by now.
Version 1.0 follows once more people have tried it.

- **Copy and paste of formatted text and pictures** between the session and
  the client, both ways, on GNOME and Plasma. Other viewers and the web
  page copy plain text, as before. See
  [Copy and paste](#66-copy-and-paste).
- **Web access: no more green screen** while something moves (a system
  monitor was enough). On servers with noVNC 1.6, such as Debian 13, the
  browser was given video pictures in fragments. If a browser still cannot
  play the video, the page goes on with JPEG pictures by itself, and its
  menu can turn video off.
- **Web login:** **Connect** can be pressed once the page is ready; before,
  pressing it too early did nothing.
- **This guide** has the release notes and the roadmap.

### 0.2.1 (December 14, 2026)

- **Web access answers `/about.json`** with its name and version, without a
  login, so that tools such as VMpire can recognize it.

### 0.2.0 (December 10, 2026)

- **CPU and memory of each session**, for planning a server:
  `entanglement-admin list` shows them now, and with connection records on,
  `entanglement-admin resources` adds them up by desktop or user.
- **CPU time spent encoding**, by kind of picture and sound
  (`resources --by encoding`).
- **Sound follows Picture Quality:** 128 kbit/s with Best, 96 with Balanced
  and Automatic, 32 with Less Data.
- **Bash completion** for `entanglement-admin`.

### 0.1.11 (December 10, 2026)

- **Connection Quality** in the client's and the web page's menus: the round
  trip, the throughput and what is being sent.
- **Picture Quality:** Automatic (the default), Best, Balanced or Less Data.
  Automatic sends less while the connection is full.
- **Smooth video over long distances:** pictures no longer wait to be asked
  for one at a time.
- **JPEG for moving pictures** where H.264 is not available: a fraction of
  the data it took before.
- **Far less data from x264** (Enterprise Linux and Debian servers),
  especially while typing.

### 0.1.10 (December 9, 2026)

- **What each connection uses** is kept in the connection records;
  `entanglement-admin bandwidth` adds it up.
- **Figures for planning a server's network**, in the administration
  chapter.
- **H.264 works with x264**, which Enterprise Linux (with RPM Fusion) and
  Debian servers use. Before, they fell back to a format that needs far more
  data.

### 0.1.9 (December 8, 2026)

- **Connection records** for administrators, off unless turned on: who
  connected, when, for how long and with what. `entanglement-admin history`
  and `usage` show them.

### 0.1.8 (December 8, 2026)

- **What the server offers:** the client and the web page offer only the
  desktops that server can run. A gear in the client's Server field shows
  that and the supported systems.

### 0.1.7 (December 8, 2026)

- **Web access on Enterprise Linux 9** no longer offers KDE Plasma, which
  does not work there.

### 0.1.6 (December 8, 2026)

- **GNOME 48 (Debian 13)** keeps the session scale that was set.
- **KDE Plasma 6.3 (Debian 13):** changing the scale no longer disconnects
  the viewer.

### 0.1.5 (December 8, 2026)

- **GNOME 49 (Enterprise Linux 10)** no longer crashes when the scale and
  the size change together with fractional scaling on.

### 0.1.4 (December 8, 2026)

- **GNOME's session scale** is asked for again when GNOME refuses it at
  first.
- **GNOME 40 (Enterprise Linux 9):** at 200 % the pointer lands where it
  should.

### 0.1.3 (December 7, 2026)

- **Enterprise Linux 9** packages: server and web access, with GNOME only.
- **KDE Plasma 5** is refused at once, with a message saying why.

### 0.1.2 (December 6, 2026)

- **Sessions that never started**, because PipeWire was not running for the
  user, now start.
- **Errors reach you** within seconds when a screen cannot be shared.
- **Troubleshooting reports:** `sudo entanglement-admin report` on a server,
  `entanglement --report` on a computer with the client.

### 0.1.0-2 (December 6, 2026)

- **The client no longer crashes** on scaled (HiDPI) screens.
- **Session scale:** text and windows are the same size as on your own
  desktop, with fractional scales too.
- **`--h264`** chooses the client's decoder, or turns H.264 off.

### 0.1.0 (December 6, 2026)

- The first release: a GNOME or KDE Plasma session for each user that keeps
  running when you disconnect, the Linux client, web access, sound and
  microphone, copy and paste, a shared folder, and settings for
  administrators.

## 12. Roadmap

What has been done and what may come: a copy of `ROADMAP.md` in
Entanglement's repository, as it was for this version. It is a working
document for developers, with technical notes; the release notes in
[chapter 11](#11-release-notes) say more briefly what each version brought.
Plans change as the work goes on.

### 12.1 Stage 0: Can it be done? (feasibility tests in the VM) — done 2026-12-05
Yes, on both desktops: see [spikes/README.md](../spikes/README.md).

- A headless GNOME Shell session with a virtual monitor, started for a
    user outside of GDM; capture its screen through Mutter's ScreenCast API
    and click into it through the RemoteDesktop API / libei.
- The same for a headless KWin + Plasma session (KWin's virtual backend,
    its screencast protocol, input through libei or fake-input).
- Find out which pieces need a logind session, and how the broker can open
    one (PAM with pam_systemd, as a display manager does).

### 12.2 Stage 1: First working session — done 2026-12-05
- Session agent (`agent/`): Mutter remote desktop session with a virtual
    monitor → PipeWire → VNC (RFB 3.8: raw and ZRLE, changed 64×64 tiles
    only) on a Unix socket in the user's runtime folder.
- Keyboard and pointer (buttons, wheel) through Mutter's D-Bus input
    methods, which take X keysyms directly; held keys and buttons are let go
    when a viewer disconnects.
- Tested with TigerVNC through an SSH tunnel: clicking, typing (with
    Shift), using an application, disconnecting and reconnecting to the
    unchanged session. Under 1 % CPU and 60 MB for the agent; a full
    1280×800 screen is about 0.7 MB, small changes a few hundred bytes.
- Left for later stages: the pointer drawn into the picture (done in
    stage 4: a cursor shape), changing the screen size (done in stage 4), JPEG/H.264
    for photo-like content (stage 7), libei input (with Plasma, stage 3).
- Watch: in the very first test the pointer once landed at the left edge
    instead of where it was sent; it did not happen again in later tests.

### 12.3 Stage 2: Sessions over SSH — done 2026-12-05
- No broker daemon: systemd runs one `entanglement-session@USER` unit per
    session; `entanglement-session` (root, SELinux `xdm_t`) opens the PAM
    and logind session (PAM service `entanglement`, `auth` only for root),
    starts the desktop and the agent as the user, restarts the agent, ends
    everything at logout.
- `entanglement-connect` over SSH: starts the user's own unit (polkit),
    waits for the agent, relays VNC over the SSH connection; `--status`,
    `--end`, `--socket-path`; errors (server full, other desktop session,
    expired password) are shown to the user.
- `/etc/entanglement/entanglement.conf`: `max_sessions` (25),
    `disconnected_timeout` (minutes, 0 = never), default desktop and size.
- polkit: no administrator prompts in remote sessions (firmware, software
    sources, Flatpak metadata, network, power). A rule that asks logind
    which session a request comes from (`polkit.spawn`) blocked polkit for
    up to 100 s while GNOME started, so the rule uses "not local" instead.
- Tested in the VM: start over SSH (3 s), reconnect to the same session,
    agent restart after a crash, logout from GNOME cleans up, `--end`, the
    session limit, the disconnected timeout, refusal when the user already
    has another desktop session.
- GNOME's "screen is being shared" button (2026-12-06): GNOME Shell
    shows it for every remote desktop session, and its stop button would
    cut the user off from their own session. GNOME sessions now run GNOME
    Shell in an "entanglement" mode (`/usr/share/gnome-shell/modes/
    entanglement.json`: the user mode, its panel without `screenSharing`;
    the way GNOME Classic has its own), chosen by a runtime drop-in for
    `org.gnome.Shell@user.service` (`--mode=entanglement`; GNOME 49 and
    newer) and `GNOME_SHELL_SESSION_MODE` (GNOME 48, whose shell unit gives
    no mode; also set in the user's systemd environment), both removed when
    the session ends. Without the mode file, the normal mode. Tested on
    Fedora (GNOME 51) and Debian 13 (GNOME 48, from the .deb): the button
    is gone, the rest of the panel and the overview as before; with the
    mode file moved away, the button is back (control).
- Debian PAM file: done (stage 8).
- SELinux policy module (2026-12-06): the RPM ships `entanglement.pp`
    (data/selinux: only the file context, `xdm_exec_t` for
    entanglement-session) and installs it with Fedora's
    `%selinux_modules_install` / relabel macros instead of `semanage
    fcontext` in %post (an earlier package's local entry is removed).
    Tested in the VM: reinstall (module loaded, local entry gone, label
    right), removal (module unloaded), install again, a GNOME session.
    The by-hand install still uses semanage. A confined domain of its own
    would need most of a display manager's rights; not planned.

### 12.4 Stage 3: KDE Plasma — done 2026-12-05
- The agent picks its backend from `XDG_CURRENT_DESKTOP`. On Plasma it
    talks to KWin's Wayland socket (found in the user's systemd environment):
    the screen from `zkde_screencast_unstable_v1` (PipeWire; the pointer as
    metadata since stage 4), input through `org_kde_kwin_fake_input`. KWin runs with its virtual
    backend at the session size.
- VNC sends key symbols, KWin wants key codes: the agent turns one into the
    other with the session's own keyboard layout (the XKB keymap KWin gives
    every client), so non-US layouts work. It presses or lets go of Shift
    and AltGr itself when a symbol needs another level than the viewer
    holds (`@`, `<` on the ISO key).
- Ending a session stops the user's `graphical-session.target` too: Plasma's
    services (KWin, plasmashell…) are systemd user services that outlive
    `startplasma-wayland` when the user also has an SSH login. A new session
    clears such leftovers first. (systemctl runs through `sh`: started
    directly in the user's SELinux context it runs in secure-execution mode
    and ignores `XDG_RUNTIME_DIR`.)
- `ENTANGLEMENT_TRACE` set on the unit now reaches the agent.
- Tested in the VM: start over SSH, the launcher, typing every printable
    ASCII character, Shift+Enter, Ctrl+End, the wheel, reconnecting to the
    same session, logout (8 s; an unsaved document holds it up as on a
    local desktop), `--end` leaves nothing running; GNOME unchanged.
- Like a local desktop, Plasma locks the screen after 5 minutes without
    input; the user unlocks with their password.
- Lighter Plasma sessions (2026-12-06): KWin gets `--inputmethod
    /bin/false` (no on-screen keyboard; an empty value means the default),
    and for the session only (runtime folder) the autostart units of
    kdeconnectd, DiscoverNotifier and xwaylandvideobridge are masked and
    kdeconnectd's D-Bus activation points at /bin/false (the system tray
    tries a few times at start, then stops). kdeconnectd also listened on
    the network, once per user. The polkit agent stays (authentication
    prompts). When the session ends all of it is undone, since the runtime
    folder outlives it if the user is still logged in. Measured in the VM:
    the session's processes use about 490 MB less (cgroup 995 → 883 MB just
    after start); the desktop looks the same.
- The session's keyboard layout follows the viewer's (2026-12-06):
    viewers that list "Ent" 4 (-0x456e7404) are told they may (message 230,
    op 7) and send the XKB layout (op 5: "de", "fr+azerty") at the start
    and when it changes. The agent puts it first in the user's layouts and
    makes it current: GNOME's input-sources `sources` and `mru-sources`
    (GNOME Shell picks the most recently used), Plasma's kxkbrc written
    with `kwriteconfig6 --notify` (KWin rereads it on KConfig's change
    notice, not on the old `org.kde.keyboard reloadConfig` signal) and
    `setLayout 0`. Before the first change it writes
    `$XDG_RUNTIME_DIR/entanglement/layout-undo.sh`, which
    entanglement-session runs when the session ends (and before one
    starts, after a crash). Key symbols sent as Unicode (0x1000000 + code
    point) are turned into the classic ones (EuroSign) first. Tested in
    the VM: a client in a German Plasma session → alice's GNOME and Plasma
    sessions (US): `de` made current, "zy ü ö ß € @ <>|" typed as sent
    on both; alice's settings back after each session.
- Later: KWin's libei input (`org.kde.KWin.EIS.RemoteDesktop`) once
    fake_input goes away; the web client (browsers do not tell the
    layout's name).
- A layout change during the connection follows too: tested with bob's
    Plasma at "de,us" switched to US while connected to alice's Plasma
    (her list became "us,de"; GDK notifies a few times, the client sends
    only changes).

### 12.5 Stage 4: Linux client — done 2026-12-06
- Done (2026-12-05): `entanglement` (crate `client`, GTK 4 + libadwaita).
    - Login window: server (`host`, `host:port`, `[v6]:port`), user name,
        desktop for a new session, window or full screen; remembered in
        `~/.config/entanglement/client.conf`.
    - The system's `ssh` runs `entanglement-connect`; VNC goes over its
        standard input and output. ssh's questions (password, unknown host
        key) come back through SSH_ASKPASS (the client itself, over a private
        socket) and are shown as dialogs; a refused key or a wrong password
        is said so. Later ssh commands share the login (ControlMaster), so
        logging out does not ask again.
    - Built-in viewer: raw and ZRLE, screen size changes, scaled to the
        window with black around; keyboard (key symbols, each release matches
        its press), buttons, wheel (whole clicks); everything held is let go
        when the window loses focus. F8 menu: full screen, send F8,
        disconnect, log out (asks first). Full screen grabs the desktop's
        shortcuts.
    - The menu key can be changed (F8–F12, Pause, none; login window or
        `--menu-key`): inside ThinLinc, F8 never reaches the client. Full
        screen, resting the pointer at the top edge (250 ms, top 4 pixels)
        brings back the title bar over the picture, with a solid background;
        it stays while its menu is open and hides when the pointer moves
        away. Tested nested in Plasma with F9.
    - `data/io.github.dowdle.Entanglement.desktop`,
        `packaging/install-client.sh`.
    - Tested in the VM, running in bob's Plasma session (Wayland) and
        connecting to alice's GNOME session: unknown host key (trust and
        refuse), wrong then right password, typing every printable ASCII
        character, shortcuts, the wheel, full screen with Super going to the
        remote desktop, disconnect and return, log out. On a bare Xvfb
        (no window manager) GTK's popovers do not show: test under a
        desktop.
- The session follows the window size (VNC ExtendedDesktopSize and
    SetDesktopSize; DesktopSize for older viewers). The client asks once
    the window has kept a size for 400 ms; a menu toggle (remembered) turns
    it off, and the picture is then scaled down, never up. A new session
    starts at the window's size.
    - GNOME: the agent offers PipeWire only the new size and Mutter
        resizes its virtual monitor.
    - Plasma: KWin's virtual output takes a custom mode (kscreen-doctor),
        but keeps drawing its output at the first size; a screen cast of the
        region the output covers is drawn at the new size. So the agent sets
        the mode (the next multiple of 8 in width: CVT), starts a region
        stream of exactly the size asked for, moves the capture to its node
        (node.target updated, retried while the session manager catches up)
        and closes the old stream. Custom modes of other sizes are removed;
        at start the mode is set back to the session's size.
    - Viewers get exactly the size they ask for: TigerVNC asks again and
        again (10 times a second) when the answer differs.
    - Tested with TigerVNC and the client (window ↔ full screen) on both
        desktops.
- The remote pointer is drawn by the viewer, where its own pointer is, so
    it does not lag. Mutter (cursor-mode 2) and KWin (pointer mode 4) put
    the pointer in the PipeWire buffers as metadata (place and picture);
    the agent sends the picture as Cursor With Alpha (-314, premultiplied
    RGBA) or Cursor (-239, 1-bit mask), and draws the pointer into the
    picture itself for viewers that take neither. The client makes it its
    GTK cursor over the screen. KWin's pointer-only buffers hold an older
    picture, marked corrupted: they must be skipped, or the screen jumps
    back. Tested on both desktops with TigerVNC, a raw-only viewer and the
    client (arrow, then the text cursor over GNOME's search field).
- Only the changed areas of the picture go to the graphics card
    (GdkMemoryTextureBuilder with the previous texture and an update region;
    past 64 areas, the area around them all). The client needs GTK 4.16.
    Checked against a raw capture after typing in KRunner.
- The pointer's picture is shown at the session's scale (2026-12-06):
    GTK 4.16's `Cursor::from_callback` gets the picture as it is and the
    size it covers in window pixels: its size × min(1/scale factor, the
    fit of a picture scaled down), redone when that changes (checked on
    the window's frame clock). Before, it showed at twice its size on a 2×
    screen and was not made smaller with a scaled-down picture. Tested in
    the VM at scale 1 only (32×32 → 32×32); HiDPI not tried on real
    hardware.
- Found on a 2× laptop (2026-12-06): gdk4 0.9's `from_callback` binding
    hands GTK the texture without a reference of its own (GTK takes it,
    transfer full), so it was freed twice when the pointer's picture
    changed: the client crashed. It now gives GTK an extra reference.
    `--h264 auto|software|off|ELEMENT` (client.conf `h264`) picks or turns
    off the H.264 decoder.
- Fractional screens and the session's scale (2026-12-06): the client
    measured screens with GTK's whole-number scale (a 167 % laptop counted
    as 2×, so it asked for more pixels than the screen has); it now uses
    the surface's and monitor's own scale. Viewers that list "Ent" 5
    (-0x456e7405) are told they may (message 230, op 8) and send the
    session's scale in percent (op 6, u16). The client sends its screen's
    scale (`--scale auto`, the default) or a chosen one, again when the
    window moves to a screen of another scale. Plasma: kscreen-doctor
    sets the output's scale, snapped to eighths (KWin's scales go in
    1/120, the region stream's in wl_fixed 1/256; only eighths are both),
    the region streamed is the logical size rounded up and the capture
    crops it to the size asked; fake input takes logical positions, so
    pointer positions are divided by the scale. GNOME: DisplayConfig
    `ApplyMonitorsConfig` (temporary) with the supported scale nearest;
    Mutter lists only scales that leave whole logical pixels, so the
    virtual monitor is made up to a few pixels larger (multiples of the
    scale's numerator: 2296×1352 at 5/3 → 2300×1355) and cropped; Mutter
    too takes pointer positions on the stream as logical. A viewer that
    resizes without having sent a scale gets 100 %. Tested in the VM:
    150 %, 167 % and back to 100 % on both desktops (sizes exact, pointer
    within a pixel), and the client inside a 162.5 % Plasma session showing
    GNOME at 5/3.

### 12.6 Stage 5: Sound
- In the VNC connection rather than a second SSH forward (it comes back
    with the session, needs no socket of the client's sound server on the
    server, and the web client can use it later).
- The agent makes two PipeWire nodes in the session (streams with
    `media.class` Audio/Sink and Audio/Source, `priority.session` 2000, so
    they are the defaults): "Entanglement (the client's speakers)" and
    "Entanglement (the client's microphone)". (Tested by hand first with
    `pw-cat -P '{ media.class=Audio/Sink }'`.)
- Playback: QEMU's audio extension (pseudo-encoding -259; the server
    answers it with an empty rectangle, the viewer sets 16-bit/2/48000 and
    turns it on; begin, data, end after 2 s of silence). Plain PCM: about
    1.5 Mbit/s while something plays, nothing when quiet. A third thread per
    viewer sends it; the socket is shared a whole message at a time (sound
    waits behind a large screen update).
- Microphone: Entanglement's own extension (QEMU's has no recording):
    pseudo-encoding -0x456e7401, message 230 both ways (server: start/stop
    as an application in the session begins or stops recording, that is
    when the source node streams; client: 16-bit mono 48 kHz in 20 ms
    pieces). The agent keeps at most 0.3 s waiting (back to 0.1 s beyond),
    silence when none.
- Client: `pw-cat --playback/--record --raw` (no sound library to link);
    menu "Play Sound" (on) and "Use Microphone" (off until chosen: a remote
    application should not hear the room unless the user said so); both
    remembered.
- Tested in the VM with test viewers (`sndvnc.py`, `micvnc.py`: 440 Hz
    tones, measured): alice's agent alone, then through the client running
    in bob's session (tone in alice's session → client → bob's speakers;
    bob's microphone → client → alice's recording, 0.5 s to start), and both
    toggles off.
- Opus: done (2026-12-06). Viewers that list "Ent" 3 (-0x456e7403) are
    told the server takes Opus (message 230, op 6), get the sound as Opus
    packets (op 5: 20 ms, 48 kHz stereo, 128 kbit/s) between QEMU's begin
    and end, and may send the microphone as Opus (op 4, mono; the client
    uses 32 kbit/s). The client asks for it and sends Opus once offered;
    the web server now asks the agent for Opus and passes packets through
    both ways (it no longer links libopus). At a pause, the rest of a
    packet (under 20 ms) is dropped: sent late, it was heard as a click.
    Tested in the VM: a 2 s 440 Hz tone in alice's session → client in
    bob's session: 1.96 s at 440 Hz; a tone in bob's microphone → client
    → alice's recording: 441 Hz throughout; Chromium's sound and fake
    microphone through the web server.
- Delay (2026-12-06, VM, client in bob's session ← alice's Plasma): the
    same recorder (`pw-record` of the speakers' monitor, stopped by
    `timeout`, so first loud sample − length is comparable) on alice's own
    speakers and on bob's: the client's sound is 49 or 92 ms behind (5
    runs; two clusters ~43 ms apart, PipeWire's quantum). That is the agent's
    capture, 20 ms Opus packets, SSH on one machine, decoding and pw-cat's
    60 ms buffer. A real network adds its round trip's half.
- Later: the microphone's delay (same method, not measured).

### 12.7 Stage 6: Clipboard and files
- Copy and paste (text) between the client and the session: done.
    - VNC's Extended Clipboard (pseudo-encoding 0xc0a1e5ce: capabilities,
        notify, request, provide, peek; UTF-8 with CRLF and a NUL, zlib), the
        old Latin-1 cut text for viewers without it. Works with TigerVNC
        (which takes a notice only while its window has focus).
    - GNOME: Mutter's remote desktop session (EnableClipboard,
        SelectionOwnerChanged/SelectionRead, SetSelection,
        SelectionTransfer/SelectionWrite/SelectionWriteDone). Its MIME list
        comes wrapped in a structure, `(as)`, and its pipes are non-blocking.
    - Plasma: `ext_data_control_v1` (KWin gives it to any client); the
        agent's own selection carries an extra type so it is not read back.
    - The agent keeps the last text and where it came from: a viewer's copy
        is not sent back to it, and the session's report of the agent's own
        change is dropped.
    - Client: the GTK clipboard; its text goes to the session while the
        viewer window is active (copies made meanwhile in other applications
        go when it becomes active again).
    - Tested in the VM: Plasma ↔ TigerVNC (`wl-copy`/`wl-paste`, `xclip`),
        GNOME ↔ TigerVNC through GNOME Text Editor (`wl-copy` cannot work on
        a headless GNOME: no keyboard), and the client in bob's session ↔
        alice's GNOME session, both ways, with non-ASCII text and line ends.
    - Client menu: **Share Clipboard** (remembered; on unless turned off):
        when off, nothing is sent and the session's copies are not taken;
        turned on, what was copied meanwhile goes. Tested in the VM: off,
        alice's copy did not reach bob's clipboard; on, it did.
    - Server settings (2026-12-06): `clipboard = both | to-session |
        from-session | off` and `folder_sharing = yes | no` in
        entanglement.conf, passed to the agent (`--clipboard`,
        `--no-folder-sharing`), which enforces them: viewers' copies are not
        taken, the session's text (and other viewers') is not given, the
        folder offer is not sent and shares are refused. Tested in the VM
        with test viewers: to-session (in yes, out no, no folder offer),
        from-session (out yes, in no, folders offered).
    - Formatted text (HTML) and pictures (PNG), for 0.9.0 (2026-12-18):
        - Own messages ("Ent" 7, `server/src/clipboard.rs`, used by the agent
            and the client): an offer, then each format in pieces when it is
            asked for. Other viewers and older versions keep to text.
        - Clipboard managers (GNOME Shell's, Klipper) ask for everything at
            once, so "only when pasted" does not hold in practice. Each format is
            therefore fetched once, however many ask, and what may be on its way
            follows the connection's speed (0.2 s worth, 64 KB to 1 MB).
        - Text is always fetched at once; text and whatever else has arrived
            whole outlive the connection.
        - The client refuses to give what was copied after its last offer (in
            another application).
        - Tested in the VM with a 9.5 MB picture, HTML and a JPEG: test viewer
            ↔ GNOME and Plasma, and the client in bob's Plasma session ↔ alice's
            GNOME session, both ways; a 30-second transfer is not given up by
            Mutter or KWin; disconnecting. Test tools: `vm/gtkclip.py`,
            `vm/richvnc.py`.
    - The same in the web page, for 0.9.3 (2026-12-18):
        - `web/assets/clipboard.js` speaks the same messages (tests:
            `node --test web/tests/`); they go into noVNC's WebSocket between its
            own messages. Sessions without them keep noVNC's clipboard (text).
        - Firefox 162 lets a page write to the clipboard only just after a key
            or a click, and not every key counts (Ctrl+C and letters do, Shift
            does not); reading is not possible without a question each time, so
            pictures are pasted into the menu's box. Chromium reads when the tab
            gets the focus, once allowed.
        - Browsers pack pictures anew: a checksum of the pixels tells whether a
            picture is the one the page put there.
        - Tested with `vm/webclip.py` (Chromium, noVNC 1.5 and 1.6) and
            `vm/webclip-firefox.py` (Firefox in bob's Plasma session).
    - Later: primary selection.
- Sharing a folder of the client computer with the session: done.
    - The client runs OpenSSH's `sftp-server` in a bubblewrap sandbox
        (`--unshare-all`; /usr and a few /etc files read-only, the folder at
        /shared); the SFTP conversation goes in Entanglement messages
        (pseudo-encoding `ENC_ENT_FILES` -0x456e7402; message 230: server
        "files" 2, data 3, status 4; client share 1, data 2, stop 3, each with
        a share id); the agent mounts it with `sshfs -o passive` at
        `~/Entanglement/NAME` (a free name; stale mounts are unmounted first)
        and unmounts it when the share stops or the viewer disconnects.
    - Menu: Share a Folder… (the desktop's folder chooser) and Stop Sharing
        the Folder; the folder is remembered for later connections.
    - Tested in the VM: the client in bob's Plasma session sharing with
        alice's session: reading, writing, folders, renames, 20 MB both ways
        (same checksum), files owned by the session's user; changing the
        folder and stopping from the menu; the client killed (the mount and
        all processes go away); and `sftp -D` with the client's exact sandbox
        command cannot read the home folder or /etc/shadow, or write outside
        the folder. The mount works the same on GNOME (it is the agent's, not
        the desktop's), but was only tried on Plasma.
    - Read-only shares (2026-12-06): **Read-Only** in the menu
        (remembered); `sftp-server -R`, and the folder is mounted read-only
        in the sandbox too. Changing it shares the folder again. Tested: the
        session can read the file but not write, delete or create; with it
        off, writing works.
    - Later: several folders, printers.

### 12.8 Stage 7: Web client
- HTTPS login page served by the server; the desktop in the browser
    (noVNC): done (part 1).
    - `entanglement-web` (new crate `web`): tokio, rustls (aws-lc-rs,
        post-quantum key exchange preferred), a self-signed certificate made
        with rcgen unless one is configured; HTTP/1.1 for the page (from
        /usr/share/entanglement/web) and noVNC's `core/` and `vendor/` (from
        the system's novnc package), with a strict Content-Security-Policy.
    - Logins: a WebSocket at /connect (only from the site's own origin); the
        service runs `ssh -l USER localhost entanglement-connect` (pinned host
        keys from /etc/ssh, no public keys or agent, one password prompt), with
        itself as SSH_ASKPASS: the password is answered once, other questions
        go to the page. Each login has its own ssh control socket, used only
        to log out. Failed logins are slowed down, and refused after 10 from
        one address in 15 minutes.
    - Then the WebSocket carries VNC (noVNC takes it over); the page sends
        `{"type":"logout"}` as text.
    - systemd: DynamicUser, StateDirectory, RuntimeDirectory, no
        capabilities, ProtectSystem=strict and the like.
    - Tested in the VM with Chromium: wrong and right passwords, the
        lockout, GNOME in the browser at the window's size, following window
        resizes, keyboard and mouse, the clipboard both ways (session → browser
        clipboard; menu box → session), disconnecting and logging in again to
        the same session, logging out.
- Sound in the browser over a WebSocket (Opus); the microphone: done
    (part 2).
    - The login's "ready" message carries a ticket (32 random bytes, for
        that login only, once); with it, a WebSocket at /sound makes the
        service open a second VNC connection through the login's ssh control
        socket (no second password) that asks only for QEMU audio and the
        microphone (it skips the one picture it gets, ZRLE).
    - Opus (libopus in the service: 20 ms packets, 128 kbit/s stereo; the
        microphone 32 kbit/s mono, decoded back to PCM for the agent) where
        the browser has WebCodecs, 16-bit PCM otherwise. The page plays
        through an AudioWorklet with a small buffer (60 ms before starting,
        at most 300 ms, then cut to 100 ms), and records the microphone with
        another.
    - Menu: Play Sound, Use Microphone (off until chosen), remembered in
        the browser.
    - Tested in the VM with Chromium (read through its DevTools protocol,
        `vm/cdp.py`): a 440 Hz tone at 0.244 arrives at 0.2496 with Opus and
        exactly 0.2441 as PCM, at the right length; Play Sound off stops it;
        the fake microphone's beeps reach the session's recording from 0.7 s,
        and it is let go when recording stops; sound goes on across window
        resizes; nothing is left after logging out.
- Faster video (H.264, hardware encoding where available): done (part 3).
    - Agent (`h264`): a GStreamer pipeline per viewer (appsrc BGRx →
        videoconvert → encoder → h264parse, Annex B, parameter sets with key
        frames → appsink), with the first encoder that works: vah264lpenc,
        vah264enc, nvh264enc, x264enc, openh264enc, v4l2h264enc, each set for
        low latency (no B-frames, zero latency, screen content for OpenH264);
        bitrate ~3 bits per pixel a second, 2–20 Mbit/s.
    - To viewers that list "Open H.264" (50): once, within a second, 6
        updates changed 60 % of the screen between them, updates are the
        screen (an even size; an odd column or row goes as ZRLE) in H.264
        (length, flags 1 on a new encoder, data); 400 ms after the last
        change, the whole screen again in ZRLE, and back to ZRLE.
    - Client: GStreamer decoding (vah264dec, nvh264dec, avdec_h264,
        openh264dec), asked for only if a decoder is there. Web page: noVNC
        1.5 has no H.264 decoder, so the page adds one (`h264.js`) with
        WebCodecs, drawn in order through noVNC's drawing queue.
    - Tested in the VM (openh264, software): a GStreamer test pattern at 30
        fps in GNOME reaches TigerVNC 1.16, Chromium and the client as H.264
        at 30 fps (~3 Mbit/s at 1280×800; a ball on black ~250 bytes a
        frame), the agent using ~31 % of one core; Plasma to TigerVNC too;
        the switch back to lossless each time it stops.
    - Later: H.264 for only the moving part of the screen; a quality or
        bandwidth setting.

### 12.9 Stage 8: Packages and administration
- RPM and .deb packages, a configuration file, a list of sessions with
    "end session" for the administrator. Done:
    - `entanglement-admin`: `list` (user, desktop, size, state, started,
        viewers or "no, since"; viewers need root), `end USER...`/`end --all`
        (systemctl stop of the session unit; others' only as root), `config`
        (checks the file, prints the settings in effect, exit 1 on a mistake).
    - Man pages: entanglement(1), entanglement-connect(1),
        entanglement.conf(5), entanglement-admin(8), entanglement-agent(8).
    - `packaging/stage.sh DESTDIR fedora|debian`: the file layout both
        package formats use (Debian gets its own PAM file, with common-*).
    - RPM (`packaging/entanglement.spec`, `build-rpm.sh`): server, web and
        client subpackages, built offline from a vendored-crates tarball with
        Fedora's Rust flags (debuginfo packages); SELinux label for
        entanglement-session in %post (removed on erase); uninstalling the
        server stops all sessions; web access off until enabled. rpmlint: only
        spelling false positives. Tested in the VM: install over
        the hand install, TigerVNC and web sessions, removal and reinstall.
    - .deb (`build-deb.sh`, run on Debian/Ubuntu): binary packages made with
        dpkg-deb, library dependencies from dpkg-shlibdeps, conffiles,
        maintainer scripts. Built in a Debian 13 container (rustup's Rust:
        Debian's 1.85 is too old); installs (with GNOME) and purges cleanly
        there; lintian: only the placeholder maintainer address unless
        DEBFULLNAME/DEBEMAIL are set. Sessions not yet tried on Debian.
    - The web page uses its own H.264 decoder with every noVNC (since 0.9.0).
        Until then it left that to noVNC 1.6 and newer (as in Debian 13), whose
        decoder gives the browser each slice as a picture; x264 makes 4 for
        each. Firefox with hardware decoding showed solid green (seen on two
        laptops with System Monitor open), and in software 15 % of the
        recorded screen was wrong; with whole pictures, none.
        - Software decoding is asked for; a blank (green) picture or a decoder
            error makes the page go on with JPEG. Tested in Chromium with
            `drawImage` replaced by one that paints green: one picture, not
            shown, then JPEG. Menu switch **Use Video for Moving Pictures**.
        - Chromium gives a decoded picture of the Main and High profiles only
            once the next one is there, whatever `optimizeForLatency`, AVCC
            instead of Annex B, or an end-of-sequence unit say (measured: 158 and
            159; Google Chrome 159 too; not Firefox 162). noVNC reads on only when
            a picture is drawn: with x264 servers the page froze, in 0.9.0 and
            before too. Constrained Baseline (what OpenH264 makes) comes out at
            once, so since 0.9.3 every encoder is asked for it, and goes without
            if it cannot. Size, x264 at the same quality: +9 % for a recorded
            desktop, +12 to 22 % for test patterns. The page decodes a small
            sample first, and gives up on H.264 when a picture takes over 2 s.
            Test: `vm/webvideo.py`.
        - Hardware encoder tested 2026-12-19 (0.9.5) on a Radeon 780M (Fedora
            45, Plasma, `vah264enc` from RPM Fusion's `mesa-va-drivers-freeworld`),
            in the web page: Constrained Baseline, about 10 ms a picture on the
            chip and 2 ms of CPU at 1600×880. It was never used before: the trial
            picture was 64×64, and this encoder takes 128×128 to 4096×4096. Now
            the trial is 256×256, the encoder is chosen by the screen's size, and
            the agent makes its own GStreamer plugin list at each start (the
            user's does not notice a new driver). Not tested: Intel and NVIDIA.
        - noVNC knows (issue 2111, proposed fix 2119): tested with our
            recording, and the result posted there (2026-12-18).
    - Debian test VM (`entanglement-deb`, Debian 13, GNOME 48, Plasma 6.3)
        found and fixed:
        - KWin 6.3 gives its screen casting, fake input and clipboard
            protocols only to programs whose desktop file lists them
            (`X-KDE-Wayland-Interfaces`): the server now installs a hidden
            `io.github.dowdle.Entanglement.Agent.desktop` (harmless where KWin does not
            check).
        - Debian 13's render nodes are 0660 (group render, plus the console
            user): KWin in a remote session got no OpenGL. The .deb adds a udev
            rule making them 0666, as newer systemd does.
        - KWin 6.3 with no 3D GPU (Mesa's software path needs dumb buffers on
            card0, which remote users cannot open) crashes in
            EglSwapchainSlot::texture() when the screen is cast: a KWin bug,
            not ours; documented (use GNOME or Plasma 6.8+ there). The VM has
            virgl.
        - KWin 6.3 has only `zwlr_data_control_v1`: the agent now uses it when
            `ext_data_control_v1` is missing (one code file included for both).
        - Web access: `ssh` in the DynamicUser service needs nss-systemd,
            which Debian packages separately: entanglement-web depends on
            libnss-systemd.
        - build-deb.sh sets umask 022 (lintian: 0775 directories otherwise).
        - Then all worked on Debian: GNOME and Plasma through TigerVNC, the
            client (H.264 with avdec_h264), web access with noVNC 1.6's own
            H.264 decoder and Opus sound, the clipboard both ways on Plasma 6.3
            (and still on Fedora's 6.8).
    - Project URL (https://github.com/dowdle/entanglement) in the packages and the AppStream file;
        application IDs io.github.dowdle.Entanglement (client) and
        io.github.dowdle.Entanglement.Agent, after the GitHub account.
    - Ubuntu 26.04 LTS (GNOME 50, Plasma 6.6), done 2026-12-18 for 0.9.4: the
        Debian 13 packages install and run as they are. Tested: both desktops,
        web access (Chromium 159: video, clipboard), the client with a shared
        folder (Ubuntu's AppArmor lets bubblewrap and sshfs through).
        - Its GNOME is a session of its own (`gnome-session --session=ubuntu`,
            desktop `ubuntu:GNOME`, shell mode `ubuntu`), which Entanglement now
            starts where it is installed (GNOME 49 or newer). The mode must keep
            its name (the dock's icon), so the one without the sharing button is
            made from the installed one at each start, in
            `/run/entanglement/share`, which only these sessions look in.
        - Sound, the microphone and GNOME's screen lock (with gdm running) work.
            Found there, but true everywhere: WirePlumber also takes speakers for
            a source, and ours had the microphone's priority, so the default
            source was the speakers in 2 of 3 sessions. The microphone now has
            the higher one: right in 5 of 5.
        - Not tested: older Ubuntu releases.
    - Enterprise Linux 10 packages (RHEL 10, AlmaLinux, Rocky Linux,
        CentOS Stream 10), done 2026-12-06: the Fedora spec builds unchanged
        in an AlmaLinux 10 container (`el10build` in the Fedora VM, EPEL and
        CRB on; Rust 1.97). Only web access (novnc) and Plasma need EPEL.
        Tested on an AlmaLinux 10.3 VM (`entanglement-el10`, GNOME 49.5,
        Plasma 6.7.5 from EPEL, virgl): install and SELinux (module, label,
        no denials), GNOME and Plasma sessions, typing, sound, the clipboard
        both ways, the client, web access, entanglement-admin. Differences:
        no H.264 on EL10 (the client uses ZRLE); GTK 4.16 (the session's
        layout does not follow the client's); Plasma needs a 3D GPU;
        firewalld on with only SSH allowed; gnome-session 46 starts
        `org.gnome.Shell@wayland`, so the Shell mode comes from
        GNOME_SHELL_SESSION_MODE, not the drop-in; no X server, so tests use
        the Python viewers and the client inside a Plasma session.
    - Enterprise Linux 9 packages (RHEL 9, AlmaLinux, Rocky Linux), done
        2026-12-07 in 0.1.3: **server and web access, GNOME only.** Built in
        an AlmaLinux 9.9 container (`el9build` in the Fedora VM, EPEL and CRB
        on; Rust 1.97). The client cannot be built: gtk-rs needs GTK 4.16,
        libadwaita 1.5 and Pango 1.50, EL9 has 4.12, 1.4 and 1.48. The spec
        has a `client` build condition, off when `rhel < 10` (cargo builds
        only the server, agent and web crates; `stage.sh` takes `NO_CLIENT=1`),
        and the EL9 server requires `gnome-shell`. Tested on an AlmaLinux 9.9
        VM (`entanglement-el9`, port 2225, GNOME 40.10, Plasma 5.27.12 from
        EPEL, virgl; EL9 still has Xvfb/TigerVNC). Findings:
        - GNOME 40 stopped at once ("Could not get seat for session"): it
            does not go headless by itself. For `gnome-shell` 40 and older
            entanglement-session writes an `org.gnome.Shell@wayland.service`
            drop-in with `--headless` (and the Shell mode). Then the picture,
            typing, sound, the clipboard both ways and the Shell mode work.
        - libxkbcommon 1.0 turns € into the deprecated Euro key symbol
            (0x13a4), which no layout has; `classic_keysym` answers 0x20ac for
            it. Compared all of U+0020–U+FFFF between EL9 and Fedora: the
            other differences are box drawing, shapes and old currencies.
        - KDE Plasma 5.27 cannot be shared: the stream negotiates and runs and
            KWin makes memfd buffers, but no frame ever comes. In KWin 5.27
            `Output::outputChange`, which drives screencast recording, is only
            emitted by the DRM and nested-Wayland backends, not `--virtual`
            (fixed in KWin 6). Its kscreen-doctor also crashes on the virtual
            output. entanglement-session refuses Plasma before 6 at once with a
            message (version from `X-KDE-PluginInfo-Version` in
            `/usr/share/wayland-sessions/plasma.desktop`; running
            `kwin_wayland --version` as root was an SELinux denial). A
            screenshot-polling capture through KWin's ScreenShot2 D-Bus would be
            the only way around it; not done (user's choice).
        - KWin grants `zkde_screencast` only to `/usr/bin/entanglement-agent`
            itself: a wrapper script that runs another binary is refused.
        - The agent's capture logs why it skips buffers when tracing.
    - Resizing and scale on EL9 (GNOME 40), fixed in 0.1.4 (2026-12-08),
        tested with a new test viewer (`vm/resizevnc.py`: SetDesktopSize and
        the "Ent" 5 scale; local only, like the other Python viewers):
        - Resizing is exact (1440×900 to 1920×1080, odd sizes too).
        - `ApplyMonitorsConfig` can fail with "based on stale information"
            when Mutter's state changed meanwhile, and the scale stayed at 100 %
            (any GNOME): the scale thread retries any error for 5 s.
        - Mutter's `layout-mode` (GetCurrentState properties): 2, physical, is
            GNOME 40 without fractional scaling. There the stream takes pointer
            positions in screen pixels (dividing by the scale put a click at
            (800,32) on (400,16)), and only whole scales exist (Mutter 40 snaps
            them to whole logical pixels: 1605×1005 offered 2.14). The agent
            reads the layout: positions are divided by the scale only in the
            logical layout; in the physical one the scale wanted is rounded
            (150 % and 167 % become 200 %) and the monitor is padded for it.
        - With fractional scaling on (`experimental-features
            ['scale-monitor-framebuffer']`) GNOME 40 is logical: 125 % and
            150 % exact, 167 % becomes 175 % (no 5/3 in Mutter 40).
        - Checked by clicking GNOME's clock (the calendar opens) at 200 %
            (physical) and 150 % (logical) on EL9 and 150 % on Fedora (GNOME 51).
    - Scale on EL10, 0.1.5 (2026-12-08): GNOME 49 on EL10 is also in the
        physical layout (RHEL does not turn fractional scaling on, Fedora
        does), so 0.1.4's pointer fix applied there too; whole scales, click
        at 200 % right. Plasma 6.7: 125–200 % exact (167 % → 162.5 %).
        With fractional scaling on, GNOME Shell 49.4 crashed (1 in 2) going
        from 150 % to 167 %: segfault in `convert_ubyte_rgba_to_bgra` under
        `meta_screen_cast_virtual_stream_src_record_to_buffer`. The monitor was
        briefly 1600×1000 at 1.5 (not whole logical pixels) and Mutter drew a
        frame larger than the stream's buffer. `unscale_for`: before a resize
        to a size that is not whole at the current scale (logical layout),
        the agent sets scale 1 first; 0 crashes in 6 runs after.
    - Scale on Debian 13, 0.1.6 (2026-12-08), the two issues known since
        0.1.0-2: GNOME 48 (logical layout) put 167 % and 200 % back to 1 a
        moment after they were set, every time (Mutter, after the stream's
        resize); the scale thread now watches the scale for 3 s after setting
        it and sets it again. Plasma 6.3 closed the stream in use on scale
        changes (9 of 10) and the agent exited: KWin's Closed event now opens
        a new region stream of the same size and scale (a `kwin-reopen`
        thread; more than 5 closes in 30 s ends the session), and the capture
        no longer quits when a KWin stream goes away (it waits for the new
        node; GNOME's still ends the session). Clicks on the clock right at
        175 % (GNOME) and 162.5 % (Plasma). Fedora (GNOME 51, Plasma 6.8)
        unchanged with 0.1.6: KWin 6.8 never closed a stream, so the
        reopening was not needed there.
    - Session scale with 0.1.6 on EL9 and EL10 (2026-12-08), from the
        packages: GNOME 40 and 49 in their default physical layout (whole
        scales) and with fractional scaling on, Plasma 6.7; sizes exact, the
        clock clicks right (GNOME 200 % and 150/167 %, Plasma 162.5 %). EL10:
        three runs of the 150 % → 167 % change that crashed GNOME Shell 49
        before 0.1.5, no crashes; KWin 6.7 closed no streams. No SELinux
        denials. No fixes needed.
    - Session scale with 0.1.6 on Debian 13 (2026-12-08), full run from
        the packages (two rounds per desktop): GNOME 48 kept every scale (the
        agent set 175 % again 4 times after Mutter reset it); Plasma 6.3 took
        every scale and KWin closed the stream 9 times without the viewer
        noticing; resizing Plasma 6.3 is still refused (open issue). Clock
        clicks right (GNOME 200 %, Plasma 162.5 %). bob's Plasma screen locker
        was on in the Debian VM (it locked after ~10 min idle and caught a
        click): Autolock is now off there, as on the EL9 VM.
    - Session scale with 0.1.6 on Fedora 45 (2026-12-08), full run from
        the packages (two rounds per desktop): GNOME 51 (logical layout) kept
        every scale, 167 % exactly 5/3, never reset; Plasma 6.8 took every
        scale and size exactly and closed no streams. Clock clicks right
        (GNOME 167 %, Plasma 162.5 %); no crashes. With this, all four test
        systems have had the full scale test with 0.1.6.
    - User's Guide §4 (2026-12-08): install commands for Enterprise Linux
        10 and 9 (EPEL for web access and Plasma; no client on EL9) beside
        Fedora and Debian; the PDF in the v0.1.6 release replaced with it.
    - Web access on EL9 with 0.1.6 (2026-12-08): `webvnc.py` (login,
        wrong password refused), then a real browser: Chromium from EPEL,
        headless in the VM (`--headless=new --remote-debugging-port=9222
        --ignore-certificate-errors`), driven with `cdp.py`. Login starts
        GNOME sized to the window (1280×757); typing through the page (€
        too); clipboard both ways (`rfb.clipboardPasteFrom`, the `clipboard`
        event); Opus sound (~50 packets/s, the tone's level); Disconnect keeps
        the session and logging in again comes back to it; Log Out ends it
        (headless: `window.confirm` replaced first, as the question blocks
        CDP); choosing KDE Plasma shows the Plasma 5 refusal as an error. No
        SELinux denials. firewalld allows only ssh and cockpit by default
        (8443 closed, as the guide says). The page then still offered KDE
        Plasma on EL9; now (2026-12-08, after 0.1.6) the web server leaves
        the KDE Plasma choice out of the page when the server's Plasma is
        older than 6 (the same check the session runner refuses on, moved to
        the shared library), and a remembered Plasma choice falls back to
        the server's choice. Checked on EL9 with curl and headless Chromium.
    - Session scale now, by desktop (all tested 2026-12-08 at 100, 125,
        150, 167 and 200 %, sizes exact, pointer checked by clicking the
        clock; every desktop with 0.1.6):

        | Desktop | Layout | 150 % | 167 % | Notes |
        |---|---|---|---|---|
        | GNOME 51 (Fedora 45) | logical (default) | 150 % | 5/3 | — |
        | GNOME 49 (EL10) | physical (default) | 200 % | 200 % | logical with fractional scaling on: 150 %, 5/3; first pointer motion after a change lands at an edge |
        | GNOME 48 (Debian 13) | logical (default) | 150 % | 175 % | Mutter resets the scale; the agent sets it again |
        | GNOME 40 (EL9) | physical (default) | 200 % | 200 % | with fractional scaling on: 150 %, 175 % |
        | Plasma 6.8 (Fedora) | — | 150 % | 162.5 % | — |
        | Plasma 6.7 (EL10) | — | 150 % | 162.5 % | — |
        | Plasma 6.3 (Debian) | — | 150 % | 162.5 % | KWin closes the stream; the agent opens a new one; no resizing |
    - Found on a real AlmaLinux server, fixed in 0.1.2:
        - PipeWire not running: a user's systemd that was already running
            when the desktop was installed (logged in over SSH, or lingering)
            has `pipewire.socket` enabled but never started, so Mutter cannot
            cast the screen. entanglement-session now starts pipewire.socket,
            pipewire-pulse.socket and wireplumber.service when they are not
            active, before the desktop.
        - When the agent keeps stopping (5 times in a minute),
            entanglement-session ends the session and writes the agent's last
            error into the session record, which entanglement-connect shows the
            viewer at once ("the desktop started, but its screen cannot be
            shared: ..."); before, the session stayed up without an agent and
            the viewer waited two minutes. The agent's messages go through
            entanglement-session to keep the last one.
        - `entanglement-admin list` SIZE: the agent writes the screen's
            current size into its `viewers` note (`size = WxH`); root sees it,
            others the starting size.
    - Troubleshooting report (0.1.2): `sudo entanglement-admin report
        [USER...]` and `entanglement --report` run the same bash script
        (`data/report.sh`, built into both programs) and write
        `entanglement-report-HOST-DATE.txt`: system, packages (with install
        times), settings, sessions, PAM/polkit/SELinux, session and web logs,
        denials, firewall, SSH settings and failed SSH logins by address; per
        user their logind sessions, lingering, runtime folder, systemd user
        services (PipeWire, WirePlumber, the desktop), screen (Mutter or
        kscreen-doctor) and log; for the client its version, H.264 decoders,
        Vulkan driver, log and crash dumps. 20 s limit per command; 2–9 s in
        the test VMs. Read-only; no passwords or keys.
    - Releases (GitHub pre-releases, with RPMs, .debs, source RPMs, the
        User's Guide PDF and SHA256SUMS): v0.1.0 and v0.1.0-2 (Fedora 45,
        Debian 13; EL10 RPMs added to 0.1.0-2 later), v0.1.2 (Fedora 45,
        EL10, Debian 13), 2026-12-06; v0.1.3 (Fedora 45, EL10, EL9 without
        the client, Debian 13), 2026-12-07 (EL10 and Debian sessions last run
        with 0.1.2); v0.1.4, v0.1.5, v0.1.6, v0.1.7 and v0.1.8 (same packages), 2026-12-08.
        Sessions run with each release's own packages: 0.1.4 Fedora and EL9;
        0.1.5 Fedora and EL10; 0.1.6 Fedora, Debian, EL9 and EL10 (all four); 0.1.7 EL9 (page and
        Plasma refusal) and Fedora (page still offers Plasma) only, as its
        change matters only where Plasma is older than 6. Version numbers: a code change raises the
        version (0.1.x for fixes), the release after the dash is only for
        rebuilds of the same code. 0.1.1 was a test build only.
    - Ubuntu: see above (stage 8).

### 12.10 Stage 8a: Small features before stage 9 — done 2026-12-08, released in 0.1.8
- Supported systems, shown where people connect:
    - `data/supported-systems.conf` is the only place the list is written
        (`[Section]`, then `Name: details` lines; plain text rather than
        TOML, like the other settings files). Built into the server library
        (`systems::Supported`), so the client and the web server show it.
    - The User's Guide's 3.1 is a block made from it; a test fails when
        they differ, and `UPDATE_GUIDE=1 cargo test -p entanglement-server`
        rewrites the block. A release that changes what is supported edits
        the file; the release notes' table follows it by hand.
    - Client: the gear in the Server field opens "Server and Supported
        Systems" (also Supported Systems in the ☰ menu). Web page: a
        "Supported systems" link under the form opens a dialog
        (`/supported.json`).
- What this server offers:
    - `systems::ServerInfo::check()`: `/etc/os-release`, Entanglement's
        version, the default desktop, each desktop (GNOME: gnome-shell
        installed; Plasma: startplasma-wayland installed, version from its
        session file, unusable before 6, a 3D graphics note before 6.8),
        H.264 (yes with x264/openh264 GStreamer plugins, maybe with only
        VA/NVIDIA ones), web access's port when it runs. About 5 ms (Fedora
        and EL9 VMs). `entanglement-connect --server-info` prints it
        (`key = value`); `entanglement-session` refuses an unusable desktop
        with its note (replaces 0.1.7's Plasma 5 check); the web page leaves
        out unusable desktops.
    - Client: after each connection is up, asks over the same SSH login
        (ControlMaster) and keeps the answer in
        `~/.config/entanglement/servers/SERVER`. The Desktop row offers only
        usable desktops ("Default (GNOME)" when the default is known) and
        says which one is missing; the dialog shows the details, when they
        were checked, and Check Now (its own SSH login). Older servers
        answer "unknown option": the client says they are too old and offers
        every desktop.
    - The web page shows only the desktops, not the system or versions
        (anyone can open it before logging in).
- Login window tidied: Session scale moved under a gear in the Screen
    row (the row's subtitle shows the chosen scale).
- Tested in the VMs: `--server-info` on Fedora 45 and AlmaLinux 9.9;
    client on Xvfb (Check Now, the dialog, an EL9-style report hiding
    Plasma, the scale popover); web page dialog in Chromium; EL9 page
    without Plasma and the Plasma refusal through the web login. New
    screenshot of the client's login window in the guide.
- 0.1.8 packages tested on all four: Fedora 45 (a real client
    connection keeps the server's report over the same login), AlmaLinux
    9.9 (no Plasma on the page, Plasma refused, GNOME starts, no SELinux
    denials), AlmaLinux 10.3 and Debian 13 (`--server-info`: Plasma 6.7
    and 6.3 usable with the 3D graphics note; the page offers both).

### 12.11 Stage 9: Connection records for administrators — done 2026-12-08, released in 0.1.9
Decided with the user: off by default (`connection_records = no`),
kept 90 days (`connection_records_days`, 0: until deleted).

- `entanglement-connect` (the user) leaves a note per connection in
    `$XDG_RUNTIME_DIR/entanglement/connections/`; `entanglement-session`
    (root, for the whole session) moves finished notes into
    `/var/lib/entanglement/connections.jsonl` (JSON lines, root only,
    flock'd, pruned once a day), adding the user's name itself, and writes
    a record per session. Labelled `xdm_var_lib_t` (SELinux module 1.1.0):
    the session runner runs as `xdm_t`, which keeps state there, not in
    /var/log. A user can make up notes, but only about their own sessions.
- Each connection: user, session, start, end, duration, viewer (client,
    web, VNC), address (SSH's; for web logins the browser's, given by the
    web server and believed only for logins from this computer), desktop,
    new session or rejoined, size and scale at start and end (the agent's
    note now has the scale), and how it ended (disconnected; the session's
    end: logged out in the viewer or from the desktop, ended by the
    administrator or the system, the disconnected timeout, an error; or
    the connection lost). Each session: start, end, desktop, how it ended.
- What viewers say about themselves comes in `ENTANGLEMENT_CLIENT` on the
    remote command (`env ENTANGLEMENT_CLIENT='...' entanglement-connect`),
    which older servers ignore: the client its version and system; the web
    page the browser and version, OS, screen, pixel ratio, language, time
    zone, H.264 and microphone ability. Values are cleaned to harmless
    characters (they go in single quotes and in the records).
- `entanglement-admin history [--sessions]` and `usage [--by
    user|desktop|viewer]`, with `--since`/`--until` (a day or `30d`),
    `--user` and `--format text|csv|json`. Settings, man pages
    (entanglement.conf(5), entanglement-admin(8)) and the User's Guide (8.5
    for administrators, 8.6 what is recorded, for users) say what is kept.
- Tested in the Fedora VM: client, web (with browser details), VNC
    viewer, Log Out, administrator end; no SELinux denials.
- Moved to stage 10 (with the agent's per-viewer counting): every size
    and scale used during a connection, and whether the microphone and
    H.264 were actually used.

### 12.12 Stage 10: Bandwidth and connection quality — done, except 10.5 (put off)
How much network a connection uses, to plan for it, and making slow
connections feel quicker. In four parts:

#### Stage 10.1: Measuring each connection — done 2026-12-09, released in 0.1.10
- The agent counts each viewer's bytes by kind (out: picture, sound,
    clipboard, files, other; in: keyboard and mouse, microphone, clipboard,
    files, other), its picture updates and how many were H.264, the busiest
    second each way, the busiest ten seconds out (steadier: the first
    picture fills a second), and every size and scale it used.
- It knows which entanglement-connect is at the other end (SO_PEERCRED)
    and keeps numbers only when that connection has a record note (records
    on), in `$XDG_RUNTIME_DIR/entanglement/traffic/PID` (every 10 s, and
    `final = yes` when the viewer goes). entanglement-connect folds them
    into its note; for a lost connection the session runner uses the last
    ones. They go into the connection record (`out_*`, `in_*`, `updates`,
    `h264_updates`, `peak_out`, `peak_in`, `peak10_out`, `sizes`), which
    also answers stage 9's leftovers: every size and scale used, and
    whether the microphone (`in_microphone`) and H.264 were used.
- `entanglement-admin history` has a data column; `entanglement-admin
    bandwidth [--by size|viewer|encoding|user]`: average, busy (typical
    and most) and peak rates. Man pages, settings file and the User's
    Guide (8.5, 8.6) say so.
- Tested in the Fedora VM: client (H.264), VNC viewer (ZRLE); no SELinux
    denials. First figures: an idle-ish GNOME session at 1214×726 over the
    client averaged 1.8 Mbit/s with its busiest ten seconds at 3.6 Mbit/s.

#### Stage 10.2: Planning figures — done 2026-12-09, released in 0.1.10
- `vm/bwvnc.py`: a benchmark viewer that connects through
    entanglement-connect (so records count it too), sets the size, asks
    for every picture (a fast LAN viewer), runs a workload in the session
    (systemd-run --user) and drives it with keys: idle, office (typing),
    web (Firefox paging through local pages from `vm/bw-setup.py`), video
    (Big Buck Bunny 480p VP9, CC-BY, in Firefox) and fullvideo (the same
    full screen). `vm/bw-run.sh` runs all at 1280×800, 1920×1080 and
    2560×1440 with H.264 and with ZRLE (60 s each).
- Results (Fedora VM, OpenH264) in the User's Guide, 8.7, with how to
    plan a server's network. H.264: office 0.14–0.26 Mbit/s average,
    web 1.4–1.7, video 1.1–3.0; ZRLE: office 0.6–1.3, web 1.7–2.4, video
    150–210 Mbit/s. The VM caps frame rates at 2560×1440 (web 6, full-screen
    video 21 pictures a second).
- Found on the way: x264 holds each picture back until the next (even
    tuned for zero latency), so the agent's probe rejected it and EL never
    had H.264. The probe now detects that and the encoder is nudged with a
    copy of each picture (the copy's few bytes go out first next time).
    Enterprise Linux gets x264 from RPM Fusion: the server package
    recommends `gstreamer1-plugins-ugly` on EL9 and EL10, the EL10 client
    `gstreamer1-plugin-libav` (with RPM Fusion's `ffmpeg-libs`); README and
    User's Guide 4.1 and 4.3 say how. Tested on EL10: typing and video go
    as H.264 (video at 1920×1080: 2.2 Mbit/s instead of about 200).

#### Stage 10.3: Connection quality — done 2026-12-09, released in 0.1.11
- The agent measures each connection with RFB fences (pseudo-encoding
    -312), which Entanglement's client, noVNC (1.4–1.6) and TigerVNC
    answer: a plain fence once a second gives the round trip (network, SSH
    and the viewer reading what was ahead); a fence straight behind an
    update of 64 KiB or more, with nothing else waiting, comes back later
    by the time the update took, which gives the throughput (update size
    over the extra time; under 2 ms it is "more than"). No throughput until
    a plain round trip is known.
- Viewers that ask ("Ent" 6, -0x456e7406) get the figures every two
    seconds as `key=value` text (rtt, rtt_low, throughput, throughput_more,
    sending). The client's menu has **Connection Quality** (a word —
    Good, Good for office work, Usable, Slow — and the figures, live); the
    web page's menu shows the same (quality.js teaches noVNC the message).
- The records keep rtt_min, rtt_median, rtt_p90, rtt_count, throughput
    (median) and throughput_count; `entanglement-admin bandwidth` has
    **round trip** and **throughput** columns.
- Tested in the Fedora VM, also over tc netem on the loopback (25 ms each
    way, 10 Mbit/s): round trip 51–53 ms, throughput 9.7–9.9 Mbit/s; ZRLE
    video over it pushes the round trip to 0.3–0.8 s (queued pictures).
- **Picture quality chosen by hand** (asked for 2026-12-09): Best,
    Balanced or Less Data (Automatic, the default, came in 10.4) in the
    client's menu and the web page's, remembered. Sent as the standard quality-level pseudo-encoding
    (-32..-23; noVNC's `qualityLevel`, TigerVNC's quality), so other
    viewers' settings work too: 8–9 best, 4–7 balanced, 0–3 less data.
    Best: H.264 only for steady motion (12 updates and 4 screens' worth a
    second; scrolling stays lossless), twice the bit rate. Less data: at most
    15 pictures a second, H.264 sooner (3 updates, a quarter screen), 0.35×
    the bit rate, Opus at 48 kbit/s. Measured at 1920×1080: video 1.46 →
    0.62 Mbit/s, ZRLE video 194 → 57 Mbit/s, web reading 1.5–1.7 → 0.69
    Mbit/s; Best's web reading 2.1 Mbit/s with 1 % H.264 (Balanced 33 %).
    The agent logs a viewer's change ("viewer asks for picture quality").
- Not done: TCP statistics from the kernel (the agent only sees a Unix
    socket; sshd and entanglement-web hold the TCP ones), and WebSocket
    ping/pong (the fences already measure the whole way).

#### Stage 10.4: Slow connections — done 2026-12-10, released in 0.1.11 and 0.2.0
- **Continuous updates — done 2026-12-09:** pseudo-encoding -313 with
    fences; the agent offers them (EndOfContinuousUpdates) to viewers with
    fences, sends pictures as the screen changes once turned on, with a
    fence behind each; `Quality::may_send` holds the next while 4 updates or
    more than max(48 KiB, throughput × twice the round trip) are on their
    way (a viewer silent 5 s is not waited for). The client turns them on;
    noVNC and TigerVNC do by themselves. 50 ms / 10 Mbit/s (netem): H.264
    video 14.6 → 57.6 pictures a second at the same round trip (51–54 ms);
    ZRLE unchanged (the link is full either way).
- **Automatic picture quality — done 2026-12-09** (the default): quality
    level 6 (noVNC's default) or none; 7 is now fixed Balanced. Less data
    once the connection has been full for 5 s (sending ≥ 80 % of the
    throughput, or the round trip 100 ms over its lowest and twice it);
    back after 10 s with room for 1.5× what was sent at the switch. The
    throughput is the median of the last 5 measurements, however old.
    Logged with the figures ("picture quality (automatic): less data
    (sending 7341 kbit/s, throughput 9955 kbit/s, round trip 254 ms (lowest
    51 ms))"); the viewer's quality message says `picture=auto-less`.
    Measured: H.264 video stays balanced on 3 and 1 Mbit/s links (continuous
    updates keep the queue short); a ZRLE flood on 10 Mbit/s switches.
- Throughput fences without continuous updates count only the last
    update (the viewer asked for it once the one before had arrived).
- **JPEG for viewers without H.264 — done 2026-12-09:** Tight's JPEG
    rectangles (encoding 7, control 0x90; `jpeg-encoder` in the agent, at
    quality 85 / 70 / 45 for Best / Balanced / Less Data; strips at most
    2048 wide) when moving pictures start and H.264 cannot be sent (no
    encoder on the server, or the viewer lists no H.264); the client
    decodes them (`zune-jpeg`), noVNC and TigerVNC do anyway. Records count
    `jpeg_updates`; `bandwidth --by encoding` shows JPEG. 1920×1080 locally:
    a video in Firefox 27 Mbit/s at 59 pictures a second (ZRLE: 212 at 41),
    full screen 79; Less Data 4.7 and 12 at 12–14. Over 50 ms / 10 Mbit/s:
    13.9 pictures a second instead of ZRLE's 1.6, round trip 72 ms instead
    of 154. Seen on screen in the client (`--h264 off`) and noVNC (Firefox
    with WebCodecs off).
- (Planned:) find out what helps interactivity most and let it adjust by
    itself as the measured quality changes: a lower H.264 bit rate or frame
    rate, a lossy encoding
    instead of ZRLE where H.264 is missing (EL10 without RPM Fusion), fewer frames while the
    network is backed up instead of queuing them, a lower Opus bit rate for
    sound.
- Test on slowed-down links (tc netem: limited bandwidth, delay, loss)
    between the VMs and the host. (tc netem on a VM's loopback works for
    ssh-to-localhost tests: `tc qdisc add dev lo root netem delay 25ms rate
    10mbit limit 10000`.)
- **The round trip caps the frame rate:** a viewer asks for the next
    update only when one has arrived, so at most one picture goes per round
    trip (H.264 video at 1920×1080 over a 50 ms round trip: about 15
    pictures a second instead of 60). ContinuousUpdates (pseudo-encoding
    -313; noVNC and TigerVNC take it) or asking ahead in the client would
    lift that, with the fences (10.3) to keep from flooding a slow link.
    (Done: continuous updates, above.)
- **x264 while typing — done 2026-12-10:** x264 (Enterprise Linux, from
    RPM Fusion) sent 3–4 times what OpenH264 does while typing. Three
    causes, found with a typing simulation through the agent's pipeline on
    the host (both encoders there) and traces on EL10:
    - With the whole bit rate free, x264 coded keystrokes near lossless
        (its lowest quantizer is 10): now `qp-min` 18 / 20 / 26 for Best /
        Balanced / Less Data. Video at these bit rates stays above it.
    - `tune=zerolatency` cuts every picture into a slice per processor
        (16 on the host): now `threads=4`, which encodes 1080p as fast.
    - With a variable frame rate (`framerate=0/1`) GStreamer's x264enc held
        each picture back until the next came, so the agent nudged it with a
        copy: two pictures per keystroke. A nominal 60/1 lets it out at once.
    A keystroke at 1920×1080 now costs a median 414 bytes (OpenH264: 340;
    before: 658 in the simulation). EL10, packaged 0.1.10 against now:
    typing 732–825 → 392–522 kbit/s, web pages 3.65 → 2.90 Mbit/s, video
    6.06 → 2.98 Mbit/s. What is left while typing is content: GNOME on EL10
    draws the document scrolling as about 40 pictures over 3 seconds where
    Fedora's came as a few.
- **CPU and memory for planning — done 2026-12-10 (0.2.0):**
    each session's CPU and memory from its systemd slice
    (`user-UID.slice`: `cpu.stat`, and `memory.current` without the
    inactive file cache), sampled every 5 seconds by entanglement-session:
    `entanglement-admin list` shows them now, session records keep the
    average, busiest ten seconds and peak, and `entanglement-admin
    resources` adds them up by desktop or user. The slice includes the
    user's other logins (SSH). Each connection also records the CPU time
    spent encoding, by kind: the agent's own threads around ZRLE, raw,
    JPEG and Opus, and for H.264 the GStreamer threads, found by name (each
    encoder's source is named `h264eN`; its streaming thread takes the
    name and the x264 and conversion threads it starts inherit it).
    `resources --by encoding` shows CPU time and CPU per picture. Measured
    at 1920×1080 in the Fedora VM: H.264 7–15 ms a picture, JPEG 2.7 ms,
    ZRLE 2.8 ms while typing and 14 ms for full-screen video, Opus about
    0.02 processors while playing; a GNOME session idles at 0.7 GB and
    takes about 2 processors and 1.3–1.6 GB playing a video in Firefox.
- **Sound follows Picture Quality — done 2026-12-10:** Opus at 128
    kbit/s with Best, 96 with Balanced (and Automatic), 32 with Less Data
    (was 128, and 48 with Less Data). Measured with pink noise: 109 and
    29 kbit/s.

#### Stage 10.5: Royalty-free video: VP9, later AV1 — put off 2026-12-18
- **Put off:** it would only help servers without an H.264 encoder, which
    means Enterprise Linux without RPM Fusion. Those get JPEG for moving
    pictures (10.4).
- **Measured first** (software encoders on a Ryzen 7 7840HS, 1920×1080, 30
    pictures a second, 6.2 Mbit/s at most; CPU time for each picture):
    - Film: VP9 18–21 ms to encode and 4 to decode, x264 20 and 7, OpenH264
        16 and 6, at about the same size and quality. JPEG takes about 3 ms to
        encode, but far more data.
    - Typing and scrolling text: VP9 0.9–1.1 Mbit/s at speed 6 (3–4 at speed
        8), x264 1.7, OpenH264 0.2.
- If it is taken up again: `cpu-used=6`, `min-quantizer` about 16 (without
    it, still pictures keep costing data), and libvpx directly rather than
    GStreamer's `vp9enc`, which lacks the screen-content tuning that brought
    the text down to 0.34 Mbit/s. Not measured: decoding in a browser, and
    EL10's own libvpx.
- VP9 as an Entanglement picture encoding (an extension, like sound):
    libvpx's encoder and decoder are in every supported system's base
    repositories (`gstreamer1-plugins-good`; checked on EL9, EL10, Fedora),
    so Enterprise Linux servers get efficient video without RPM Fusion.
    Used when the server has no H.264 encoder, or when the administrator
    chooses it. The client decodes with GStreamer's `vp9dec`, the web page
    with WebCodecs (Chrome, Edge, Firefox; Safari on most current Apple
    hardware). Other VNC viewers keep H.264 or ZRLE.
- Measure it against H.264 and ZRLE with the 10.2 benchmark (bandwidth,
    frame rate, server CPU per session).
- Later: AV1, best for screen content, for servers whose GPU encodes it
    (VA-API on Intel Arc and newer AMD, NVENC on newer NVIDIA); too heavy in
    software for many sessions. Browsers decode it (Safari only with AV1
    hardware); the client with dav1d or aom.

### 12.13 Why no X11 (looked at 2026-12-18)
- It would fit without an overhaul: an X11 module in the agent beside
    `gnome.rs` and `kde.rs` (picture, input, clipboard, screen size), a
    private X server for each user, and support for each desktop. About as
    much work as Plasma was, and more to test for every release.
- It is not planned. Enterprise Linux 10 has no X server but Xwayland, and
    no X11 desktops in its own repositories or EPEL; GNOME's X11 session is
    gone from Fedora 45. Other tools serve X11 desktops already.
- X11 programs work: GNOME and Plasma run them through Xwayland.

### 12.14 Other desktops — later (looked at 2026-12-18)
- **GNOME Classic:** on every supported system's GNOME, Enterprise Linux 10
    too (`gnome-classic-session`). GNOME underneath, so mostly a matter of
    offering it at login; the server starts `gnome-session` without a choice
    of session now.
- **Desktops on wlroots** (Xfce or LXQt on labwc, Sway, probably Budgie):
    lighter than GNOME and Plasma. One agent module for all of them: wlroots
    runs without a screen and has protocols for capture, pointer and keyboard,
    clipboard and output sizes. Not tried. Fedora 45 and Debian 13 (which
    lacks LXQt's Wayland session); Enterprise Linux 10 has wlroots in EPEL,
    but none of these desktops.
- COSMIC (Fedora only) and Cinnamon (its Wayland session is young) need
    modules of their own: look again later.

### 12.15 Open issues

- Plasma 6.3 (Debian 13): kscreen-doctor has no custom modes, so its
    sessions cannot follow the window's size.
- GNOME 49 (EL10) with fractional scaling: the first pointer motion
    after a scale change lands at x = 0 or y = 0; the next one is right
    (Mutter, also on a fresh session). Not worked around: a priming motion
    could hit the top-left hot corner.

### 12.16 Known limits

- Enterprise Linux 9: no client (GTK/libadwaita too old) and no KDE
    Plasma (KWin 5 casts no picture of a virtual screen); GNOME only.

- Only characters the session's keyboard layout has can be typed: GNOME
    (mutter 51 looks a symbol up in the current layout only) and KWin
    (fake_input takes key codes; 6.8 has no virtual-keyboard protocol)
    drop the rest, and neither takes a keymap from a client, so a spare key
    cannot be given a symbol. With the client the session's layout follows
    the client's; other viewers need the session's layout to match.
