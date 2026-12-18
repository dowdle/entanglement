#!/usr/bin/python3
# Copies or pastes in a session, as an application does (run it inside the
# session; it opens a window, which must get the focus).
#   gtkclip.py copy FORMAT=FILE...   (text/html=x.html image/png=x.png
#                                     text/plain=x.txt), then stays open
#   gtkclip.py paste MIME OUTFILE    (types: lists what there is)
import sys, gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, Gdk, Gio, GLib
app = Gtk.Application(flags=Gio.ApplicationFlags.NON_UNIQUE)
done = False
def active(win, _):
    global done
    if not win.is_active() or done: return
    done = True
    GLib.timeout_add(500, act, win)
def act(win):
    cb = win.get_clipboard()
    if sys.argv[1] == "copy":
        ps = []
        for a in sys.argv[2:]:
            mime, f = a.split("=", 1); data = GLib.Bytes.new(open(f, "rb").read())
            for m in (["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"] if mime == "text/plain" else [mime]):
                ps.append(Gdk.ContentProvider.new_for_bytes(m, data))
        print("copied", cb.set_content(Gdk.ContentProvider.new_union(ps)), flush=True)
    else:
        print("types", " ".join(cb.get_formats().get_mime_types() or []), flush=True)
        def spliced(out, r, t0):
            try: n = out.splice_finish(r)
            except GLib.Error as e: print("failed:", e.message, flush=True); app.quit(); return
            print("pasted", out.get_data_size(), "bytes in", round((GLib.get_monotonic_time() - t0) / 1e6, 2), "s", flush=True)
            open(sys.argv[3], "wb").write(out.steal_as_bytes().get_data()); app.quit()
        def got(cb, r, t0):
            try: stream, mime = cb.read_finish(r)
            except GLib.Error as e: print("failed:", e.message, flush=True); app.quit(); return
            out = Gio.MemoryOutputStream.new_resizable()
            out.splice_async(stream, Gio.OutputStreamSpliceFlags.CLOSE_SOURCE | Gio.OutputStreamSpliceFlags.CLOSE_TARGET, 0, None, spliced, t0)
        cb.read_async([sys.argv[2]], 0, None, got, GLib.get_monotonic_time())
    return False
def start(app):
    w = Gtk.ApplicationWindow(application=app, title="gtkclip", default_width=600, default_height=400)
    w.set_child(Gtk.Label(label="clipboard test")); w.connect("notify::is-active", active); w.present()
app.connect("activate", start); app.run([])
