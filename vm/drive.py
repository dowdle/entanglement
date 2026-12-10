#!/usr/bin/python3
# Drives a session through its agent socket (run as the session's user):
# drive.py SOCKET ACTION...  with key:NAME, type:TEXT, click:X,Y, move:X,Y,
# sleep:S, shot:FILE.png (raw full frame, halved).
import socket, struct, subprocess, sys, time, os
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])
def rd(n):
    b = b""
    while len(b) < n:
        c = s.recv(n - len(b)); assert c; b += c
    return b
rd(12); s.sendall(b"RFB 003.008\n")
n = rd(1)[0]; rd(n); s.sendall(b"\x01"); rd(4); s.sendall(b"\x01")
w, h = struct.unpack(">HH", rd(4)); rd(16); rd(struct.unpack(">I", rd(4))[0])
s.sendall(struct.pack(">BBHi", 2, 0, 1, 0))
KS = {"Return": 0xff0d, "Escape": 0xff1b, "Tab": 0xff09, "F10": 0xffc7, "Super_L": 0xffeb, "Up": 0xff52,
      "Down": 0xff54, "Control_L": 0xffe3, "Shift_L": 0xffe1, "BackSpace": 0xff08, "space": 0x20}
def key(k, down): s.sendall(struct.pack(">BBxxI", 4, int(down), KS.get(k, ord(k) if len(k) == 1 else 0)))
def press(*ks):
    for k in ks: key(k, True)
    for k in reversed(ks): key(k, False)
def shot(path):
    s.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, w, h))
    fb = bytearray(w * h * 4)
    while True:
        t = rd(1)[0]
        if t == 0: break
        if t == 3: rd(3); rd(abs(struct.unpack(">i", rd(4))[0])); continue
        if t == 2: continue
        raise SystemExit(f"message {t}")
    rd(1); (n,) = struct.unpack(">H", rd(2))
    for _ in range(n):
        x, y, rw, rh, e = struct.unpack(">HHHHi", rd(12)); assert e == 0, e
        data = rd(rw * rh * 4)
        for r in range(rh):
            o = ((y + r) * w + x) * 4; fb[o:o + rw * 4] = data[r * rw * 4:(r + 1) * rw * 4]
    subprocess.run(["magick", "-size", f"{w}x{h}", "-depth", "8", "bgra:-", "-alpha", "off", "-resize", "50%", path], input=bytes(fb), check=True)
for a in sys.argv[2:]:
    kind, _, arg = a.partition(":")
    if kind == "key": press(*arg.split("+"))
    elif kind == "type":
        for c in arg: press(c)
    elif kind in ("click", "move"):
        x, y = map(int, arg.split(","))
        s.sendall(struct.pack(">BBHH", 5, 0, x, y))
        if kind == "click":
            s.sendall(struct.pack(">BBHH", 5, 1, x, y)); time.sleep(0.05); s.sendall(struct.pack(">BBHH", 5, 0, x, y))
    elif kind == "sleep": time.sleep(float(arg))
    elif kind == "shot": shot(arg)
    time.sleep(0.15)
