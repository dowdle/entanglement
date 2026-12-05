#!/usr/bin/python3
# Stage 0 spike: capture a headless GNOME session and inject input.
#
# Run as the session's user, inside the session's D-Bus:
#   python3 gnome_capture.py OUTDIR [WIDTH HEIGHT [CLICK_X CLICK_Y]]
#
# 1. Mutter RemoteDesktop.CreateSession + ScreenCast.CreateSession linked to it
# 2. RecordVirtual: a virtual monitor whose size the stream reader picks
# 3. Start; PipeWireStreamAdded gives the PipeWire node to read with GStreamer
# 4. frame 1, press Super (Activities overview), frame 2, click, frame 3
# 5. ConnectToEIS: the libei socket the real agent will use for input
#
# SPDX-License-Identifier: GPL-3.0-or-later

import sys
import time

import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gio, GLib, Gst

OUT = sys.argv[1]
W, H = (int(sys.argv[2]), int(sys.argv[3])) if len(sys.argv) > 3 else (1280, 800)
# where to click (default: the middle)
CX, CY = (float(sys.argv[4]), float(sys.argv[5])) if len(sys.argv) > 5 else (W / 2, H / 2)

Gst.init(None)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)


def call(path, iface, method, args=None, sig=None, fds=None):
    if fds is not None:
        r, out_fds = bus.call_with_unix_fd_list_sync(
            "org.gnome.Mutter.RemoteDesktop" if "RemoteDesktop" in iface else "org.gnome.Mutter.ScreenCast",
            path, iface, method, args, None, Gio.DBusCallFlags.NONE, -1, fds, None)
        return r, out_fds
    dest = "org.gnome.Mutter.RemoteDesktop" if "RemoteDesktop" in iface else "org.gnome.Mutter.ScreenCast"
    return bus.call_sync(dest, path, iface, method, args, None, Gio.DBusCallFlags.NONE, -1, None)


def pump(seconds):
    ctx = GLib.MainContext.default()
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        ctx.iteration(False)
        time.sleep(0.01)


RD = "org.gnome.Mutter.RemoteDesktop"
SC = "org.gnome.Mutter.ScreenCast"

rd_path = call("/org/gnome/Mutter/RemoteDesktop", RD, "CreateSession").unpack()[0]
rd_id = bus.call_sync(RD, rd_path, "org.freedesktop.DBus.Properties", "Get",
                      GLib.Variant("(ss)", (RD + ".Session", "SessionId")),
                      None, Gio.DBusCallFlags.NONE, -1, None).unpack()[0]
print("remote desktop session", rd_path, rd_id)

sc_path = call("/org/gnome/Mutter/ScreenCast", SC, "CreateSession",
               GLib.Variant("(a{sv})", ({"remote-desktop-session-id": GLib.Variant("s", rd_id)},))).unpack()[0]
# cursor-mode 1 = embedded in the frames (simplest for a test)
stream_path = call(sc_path, SC + ".Session", "RecordVirtual",
                   GLib.Variant("(a{sv})", ({"cursor-mode": GLib.Variant("u", 1),
                                             "is-platform": GLib.Variant("b", True)},))).unpack()[0]
print("stream", stream_path)

node = {}


def on_signal(conn, sender, path, iface, name, params):
    if name == "PipeWireStreamAdded":
        node["id"] = params.unpack()[0]


bus.signal_subscribe(None, SC + ".Stream", "PipeWireStreamAdded", stream_path, None,
                     Gio.DBusSignalFlags.NONE, on_signal)
call(rd_path, RD + ".Session", "Start")
for _ in range(500):
    if "id" in node:
        break
    pump(0.01)
print("pipewire node", node.get("id"))
if "id" not in node:
    sys.exit("no PipeWire stream")

pipeline = Gst.parse_launch(
    f"pipewiresrc path={node['id']} always-copy=true do-timestamp=true ! "
    f"video/x-raw,width={W},height={H},max-framerate=30/1 ! videoconvert ! "
    "video/x-raw,format=RGB ! appsink name=sink max-buffers=1 drop=true sync=false")
sink = pipeline.get_by_name("sink")
pipeline.set_state(Gst.State.PLAYING)

frames = {"n": 0}


def grab(name, wait=2.0):
    """Saves the newest frame as a binary PPM."""
    pump(wait)
    sample = None
    end = time.monotonic() + 5
    while time.monotonic() < end:
        s = sink.emit("try-pull-sample", 200 * Gst.MSECOND)
        if s:
            sample = s
            # keep pulling until the newest frame
            while True:
                s = sink.emit("try-pull-sample", 50 * Gst.MSECOND)
                if not s:
                    break
                sample = s
            break
        pump(0.05)
    if not sample:
        print("no frame for", name)
        return
    caps = sample.get_caps().get_structure(0)
    w, h = caps.get_value("width"), caps.get_value("height")
    buf = sample.get_buffer()
    ok, info = buf.map(Gst.MapFlags.READ)
    data = bytes(info.data)
    buf.unmap(info)
    stride = len(data) // h
    rows = b"".join(data[y * stride: y * stride + w * 3] for y in range(h))
    with open(f"{OUT}/{name}.ppm", "wb") as f:
        f.write(f"P6 {w} {h} 255\n".encode() + rows)
    print(f"frame {name}: {w}x{h}")


grab("1-desktop", 3.0)

# Super key: opens/closes the Activities overview
KS_SUPER = 0xffeb
call(rd_path, RD + ".Session", "NotifyKeyboardKeysym", GLib.Variant("(ub)", (KS_SUPER, True)))
call(rd_path, RD + ".Session", "NotifyKeyboardKeysym", GLib.Variant("(ub)", (KS_SUPER, False)))
grab("2-after-super", 2.0)

# Move the pointer and click (BTN_LEFT = 0x110)
call(rd_path, RD + ".Session", "NotifyPointerMotionAbsolute",
     GLib.Variant("(sdd)", (stream_path, CX, CY)))
grab("3a-pointer-moved", 1.0)
call(rd_path, RD + ".Session", "NotifyPointerButton", GLib.Variant("(ib)", (0x110, True)))
call(rd_path, RD + ".Session", "NotifyPointerButton", GLib.Variant("(ib)", (0x110, False)))
grab("3b-after-click", 2.0)

# libei: the agent will inject input through this socket
try:
    r, fds = call(rd_path, RD + ".Session", "ConnectToEIS",
                  GLib.Variant("(a{sv})", ({},)), fds=Gio.UnixFDList())
    print("ConnectToEIS: got", fds.get_length() if fds else 0, "fd(s)")
except GLib.Error as e:
    print("ConnectToEIS failed:", e.message)

pipeline.set_state(Gst.State.NULL)
call(rd_path, RD + ".Session", "Stop")
print("done")
