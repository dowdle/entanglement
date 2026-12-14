<p align="center"><img src="../data/logo/entanglement-wordmark-flat.png" alt="Entanglement" width="520"></p>

# Entanglement User's Guide

Version 0.2.1 · December 2026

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

**Desktops on the server**

- GNOME: 40 or newer
- KDE Plasma: 6 or newer; before 6.8 (Debian 13 has 6.3) the server needs a graphics card with 3D acceleration

**Client computers**

- Fedora 41 or newer: packages for Fedora 45
- Enterprise Linux 10: packages for Enterprise Linux 10
- Debian 13 or newer: packages for Debian 13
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
sudo dnf install ./entanglement-server-0.2.1-1.fc45.x86_64.rpm
```

**On Enterprise Linux 10** (RHEL 10, AlmaLinux, Rocky Linux):

```
sudo dnf install ./entanglement-server-0.2.1-1.el10.x86_64.rpm
```

**On Enterprise Linux 9** (GNOME only: its KDE Plasma 5 cannot be
shared):

```
sudo dnf install ./entanglement-server-0.2.1-1.el9.x86_64.rpm
```

**On Debian:**

```
sudo apt install ./entanglement-server_0.2.1-1_amd64.deb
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

The package manager also installs what Entanglement needs, such as
PipeWire, and suggests the rest (sshfs for shared folders, video
encoders).

**Make sure the SSH server is running.** Fedora Workstation installs it
but does not start it:

```
sudo systemctl enable --now sshd       # Fedora
sudo systemctl enable --now ssh        # Debian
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
sudo dnf install ./entanglement-web-0.2.1-1.fc45.x86_64.rpm     # Fedora
sudo dnf install ./entanglement-web-0.2.1-1.el10.x86_64.rpm     # EL 10
sudo dnf install ./entanglement-web-0.2.1-1.el9.x86_64.rpm      # EL 9
sudo apt install ./entanglement-web_0.2.1-1_amd64.deb           # Debian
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
sudo dnf install ./entanglement-client-0.2.1-1.fc45.x86_64.rpm   # Fedora
sudo dnf install ./entanglement-client-0.2.1-1.el10.x86_64.rpm   # EL 10
sudo apt install ./entanglement-client_0.2.1-1_amd64.deb         # Debian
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

**Debian** has no firewall turned on by default, so nothing needs to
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

Text copied on your computer can be pasted in the session, and text copied
in the session can be pasted on your computer. What you copy on your
computer is passed to the session when the Entanglement window is active
(or becomes active). Turn **Share Clipboard** off in the menu to keep the
two apart. Your administrator may limit copying to one direction, or turn
it off.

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
| **Play Sound** | plays the session's sound in the browser (on by default) |
| **Use Microphone** | lets applications in the session use the browser's microphone. The browser asks your permission first; 🎙 on the menu tab shows when it is in use. |
| **Send Ctrl+Alt+Del** | sends that key combination, which the browser or your computer would otherwise catch |
| **Clipboard** | a box showing text copied in the session; text typed or pasted here goes to the session with **Send to the Session's Clipboard** |
| **Picture quality** | Automatic, Best, Balanced or Less data (slow connections): see 6.12 |
| **Connection** | how good the connection to the server is: the round trip, the throughput and what is being sent now (see 6.11) |
| **Disconnect** | closes the connection; your session keeps running |
| **Log Out of the Session…** | ends the session (unsaved work is lost) |

### 7.2 Copy and paste in the browser

- Text copied **in the session** goes to your computer's clipboard.
- Text copied **on your computer** goes to the session when you return to
  the browser tab, in Chrome, Edge and other Chromium-based browsers
  (they ask permission once). In other browsers, paste it into the menu's
  **Clipboard** box and click **Send to the Session's Clipboard**.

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
the processors. Applications themselves (decoding the video, drawing web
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
| The browser warns about the certificate | Expected with the self-signed certificate; configure a real one (section 4.2). |
| "KDE Plasma 5 cannot be shared" | Plasma 5 (Enterprise Linux 9 has 5.27) sends no picture of a screen with no display; use GNOME there. |
| KDE Plasma sessions fail on Debian 13 | Plasma 6.3 needs a graphics card with 3D acceleration on the server; use GNOME there. |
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
  clipboard text, the keyboard layout and shared folders travel as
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
