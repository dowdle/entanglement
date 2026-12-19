#!/usr/bin/python3
# A window full of moving pictures, for vm/webvideo.py (run in the session).
import os
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Gtk
W, H = 640, 400
noise = os.urandom(W * 3 // 8) * 16
rows = [bytes(b // 2 + (y * 127 // H) for b in noise[:W * 3]) for y in range(H)]
def start(app):
    win = Gtk.ApplicationWindow(application=app, title="movie", default_width=1000, default_height=560)
    pic = Gtk.Picture(); win.set_child(pic); n = [0]
    def step():
        n[0] += 7; k = n[0] % W * 3
        data = b"".join(r[k:] + r[:k] for r in rows)
        pic.set_paintable(Gdk.MemoryTexture.new(W, H, Gdk.MemoryFormat.R8G8B8, GLib.Bytes.new(data), W * 3))
        return True
    GLib.timeout_add(40, step); win.present()
app = Gtk.Application(application_id="org.example.movie"); app.connect("activate", start); app.run()
