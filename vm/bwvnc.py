#!/usr/bin/python3
"""Bandwidth benchmark viewer (stage 10.2).

Connects to USER's session through entanglement-connect (like a real
viewer, so connection records count it too), sets the screen size, asks
for every update as soon as the last one arrived (a fast LAN viewer),
runs a workload in the session and drives it with keys, and prints one
JSON line: what arrived from the server during the workload.

  bwvnc.py --user alice --size 1920x1080 --h264 yes --workload office --seconds 60

Workloads (apps run in the session with systemd-run --user):
  idle    a text editor with some text, nobody doing anything
  office  typing into a text editor, now and then paging up and down
  web     Firefox reading local pages (text, pictures), paging down
  video   a 480p video playing in Firefox (Big Buck Bunny, VP9)
  fullvideo  the same video full screen
Run it as a user that can `ssh USER@localhost`. Files in /tmp/bw.
"""
import argparse, json, os, struct, subprocess, sys, threading, time

p = argparse.ArgumentParser()
p.add_argument("--user", default="alice")
p.add_argument("--size", default="1920x1080")
p.add_argument("--h264", default="yes")
p.add_argument("--workload", default="idle")
p.add_argument("--seconds", type=int, default=60)
p.add_argument("--level", type=int, help="picture quality level 0-9 (9 best, 6 balanced, 2 less data)")
p.add_argument("--tight", default="no", help="take Tight JPEG for movement without H.264 (stage 10.4)")
p.add_argument("--continuous", default="yes", help="turn on continuous updates when offered (stage 10.4)")
p.add_argument("--quality", default="yes", help="answer fences and take the quality message (stage 10.3)")
a = p.parse_args()
W, H = map(int, a.size.split("x"))
DIR = "/tmp/bw"

def ssh(cmd, **kw):
    return subprocess.run(["ssh", "-o", "LogLevel=ERROR", f"{a.user}@localhost", cmd], **kw)

def app(unit, cmd):
    ssh(f"systemctl --user stop {unit} 2>/dev/null; systemctl --user reset-failed {unit} 2>/dev/null; "
        f"systemd-run --user --quiet --collect --unit={unit} {cmd}")

def stop_apps():
    ssh("systemctl --user stop bw-app 2>/dev/null; true")

# ---------------------------------------------------------------- connection
client = f"viewer=client;version=bench-{a.workload}"
conn = subprocess.Popen(["ssh", "-o", "LogLevel=ERROR", f"{a.user}@localhost",
                         f"env ENTANGLEMENT_CLIENT='{client}' entanglement-connect --size {W}x{H}"],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
rd, wr = conn.stdout, conn.stdin
wlock = threading.Lock()

def send(b):
    with wlock:
        wr.write(b)
        wr.flush()

class Counter:
    def __init__(self):
        self.lock = threading.Lock()
        self.bins = {}  # second -> bytes
        self.updates = []  # (time, h264?)
    def add(self, n):
        s = int(time.monotonic())
        with self.lock:
            self.bins[s] = self.bins.get(s, 0) + n

count = Counter()

def read(n):
    out = b""
    while len(out) < n:
        chunk = rd.read(n - len(out))
        if not chunk:
            raise EOFError("the connection closed")
        out += chunk
    count.add(n)
    return out

def u8(): return read(1)[0]
def u16(): return struct.unpack(">H", read(2))[0]
def u32(): return struct.unpack(">I", read(4))[0]
def s32(): return struct.unpack(">i", read(4))[0]

# Handshake: version, security None, shared, server init.
ver = read(12)
send(b"RFB 003.008\n")
types = read(u8())
if 1 not in types:
    sys.exit(f"no None security: {types}")
send(b"\x01")
if u32() != 0:
    sys.exit("security failed")
send(b"\x01")
sw, sh = u16(), u16()
read(16)
read(u32())

encodings = ([50] if a.h264 == "yes" else []) + [16, -223, -308, -314] + ([-312, -0x456e7406] if a.quality == "yes" else [])
if a.continuous == "yes":
    encodings.append(-313)
if a.tight == "yes":
    encodings.append(7)
cu = [False]
jpeg = [0]
if a.level is not None:
    encodings.append(-32 + a.level)
quality = {"fences": 0, "last": None}
send(struct.pack(">BxH", 2, len(encodings)) + b"".join(struct.pack(">i", e) for e in encodings))
send(struct.pack(">BxHHBx", 251, W, H, 1) + struct.pack(">IHHHHI", 0, 0, 0, W, H, 0))
send(struct.pack(">BBHHHH", 3, 0, 0, 0, W, H))

size = [sw, sh]
done = threading.Event()

def reader():
    try:
        while not done.is_set():
            t = u8()
            if t == 0:
                read(1)
                h264 = False
                for _ in range(u16()):
                    x, y, w, h = struct.unpack(">HHHH", read(8))
                    e = s32()
                    if e == 16:
                        read(u32())
                    elif e == 50:
                        n = u32(); read(4); read(n); h264 = True
                    elif e == 7:
                        c = u8() >> 4
                        if c == 9:
                            n = 0
                            for i in range(3):
                                b = u8(); n |= (b & 0x7f) << (7 * i)
                                if not b & 0x80 or i == 2:
                                    if i == 2: n |= (b & 0x80) << 14
                                    break
                            read(n); jpeg[0] += 1
                        elif c == 8:
                            read(3)
                        else:
                            raise ValueError(f"Tight compression {c}")
                    elif e == 0:
                        read(w * h * 4)
                    elif e == -223:
                        size[:] = [w, h]
                    elif e == -308:
                        n = u8(); read(3); read(16 * n); size[:] = [w, h]
                    elif e == -314:
                        read(4); read(w * h * 4)
                    elif e == -239:
                        read(w * h * 4 + (w + 7) // 8 * h)
                    else:
                        raise ValueError(f"encoding {e}")
                with count.lock:
                    count.updates.append((time.monotonic(), h264))
                if not cu[0]:
                    send(struct.pack(">BBHHHH", 3, 1, 0, 0, size[0], size[1]))
            elif t == 2:
                pass
            elif t == 3:
                read(3); read(abs(s32()))
            elif t == 150:
                if not cu[0]:
                    send(struct.pack(">BBHHHH", 150, 1, 0, 0, size[0], size[1]))
                    cu[0] = True
            elif t == 248:
                read(3); flags = u32(); payload = read(u8())
                if flags & (1 << 31):
                    send(struct.pack(">BxxxIB", 248, flags & 3, len(payload)) + payload)
                    quality["fences"] += 1
            elif t == 230:
                op = u8(); read(2)
                if op != 9:
                    raise ValueError(f"Entanglement message {op}")
                quality["last"] = read(u32()).decode()
            else:
                raise ValueError(f"message {t}")
    except Exception as e:
        if not done.is_set():
            print(f"reader: {e}", file=sys.stderr)
            done.set()

threading.Thread(target=reader, daemon=True).start()

# ---------------------------------------------------------------- input
KS = {"\n": 0xff0d, "Return": 0xff0d, "Page_Down": 0xff56, "Page_Up": 0xff55, "Super_L": 0xffeb,
      "Up": 0xff52, "Home": 0xff50, "End": 0xff57, "Escape": 0xff1b, "Control_L": 0xffe3}

def key(k, down):
    send(struct.pack(">BBxxI", 4, 1 if down else 0, KS.get(k, ord(k) if len(k) == 1 else 0)))

def press(*keys):
    for k in keys:
        key(k, True)
    for k in reversed(keys):
        key(k, False)

def maximize():
    press("Super_L", "Up")

# ---------------------------------------------------------------- run
for _ in range(100):
    if size == [W, H] or done.is_set():
        break
    time.sleep(0.1)
got = list(size)
stop_apps()
# A new GNOME session starts in the overview: leave it.
press("Escape")
time.sleep(1)
if a.workload in ("idle", "office"):
    app("bw-app", f"gnome-text-editor --standalone {DIR}/text.txt")
elif a.workload == "web":
    app("bw-app", f"firefox --new-instance --profile {DIR}/ffprofile-{a.user} file://{DIR}/web/page1.html")
elif a.workload == "video":
    app("bw-app", f"firefox --new-instance --profile {DIR}/ffprofile-{a.user} file://{DIR}/bbb.webm")
elif a.workload == "fullvideo":
    app("bw-app", f"gst-launch-1.0 -q playbin uri=file://{DIR}/bbb.webm video-sink='waylandsink fullscreen=true'")
time.sleep(8 if a.workload in ("web", "video") else 4)
if a.workload != "fullvideo":
    maximize()
time.sleep(3)

TEXT = ("The quarterly report shows steady growth in all regions. Costs stayed within the budget, "
        "and the new office opened on time. Next quarter we plan to hire two engineers. ")
start = time.monotonic()
i = 0
while time.monotonic() - start < a.seconds and not done.is_set():
    t = time.monotonic() - start
    if a.workload == "office":
        c = TEXT[i % len(TEXT)]
        if i and i % 70 == 0:
            c = "\n"
        press(c)
        i += 1
        if i % 120 == 0:
            press("Page_Up"); time.sleep(0.5); press("Page_Down")
        time.sleep(0.16)  # about 6 characters a second
    elif a.workload == "web":
        press("Page_Down")
        i += 1
        if i % 12 == 0:
            press("Home")
        time.sleep(2.5)
    else:
        time.sleep(0.5)
end = time.monotonic()
done.set()

# ---------------------------------------------------------------- results
s0, s1 = int(start) + 1, int(end)  # whole seconds inside the workload
bins = [count.bins.get(s, 0) for s in range(s0, s1)]
ups = [(t, h) for t, h in count.updates if start <= t < end]
busy10 = max((sum(bins[i:i + 10]) for i in range(max(1, len(bins) - 9))), default=0) / 10
print(json.dumps({
    "workload": a.workload, "level": a.level, "size": f"{W}x{H}", "got": f"{got[0]}x{got[1]}", "h264": a.h264,
    "seconds": len(bins), "bytes": sum(bins),
    "average_kbit": round(sum(bins) * 8 / max(1, len(bins)) / 1000),
    "busy10_kbit": round(busy10 * 8 / 1000),
    "peak_kbit": round(max(bins, default=0) * 8 / 1000),
    "fps": round(len(ups) / max(1, end - start), 1),
    "h264_share": round(sum(1 for _, h in ups if h) / max(1, len(ups)), 2),
    "continuous": cu[0], "jpeg_rects": jpeg[0],
    **({"fences": quality["fences"], "quality": quality["last"]} if a.quality == "yes" else {}),
}))
sys.stdout.flush()
stop_apps()
wr.close()
try:
    conn.wait(timeout=10)
except subprocess.TimeoutExpired:
    conn.kill()
