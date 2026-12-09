#!/usr/bin/python3
# Minimal VNC viewer: raw encoding only (no cursor shapes); saves one frame.
import socket, struct, subprocess, sys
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
s.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, w, h))
fb = bytearray(w * h * 4)
assert rd(1)[0] == 0; rd(1); (n,) = struct.unpack(">H", rd(2))
for _ in range(n):
    x, y, rw, rh, e = struct.unpack(">HHHHi", rd(12)); assert e == 0, e
    data = rd(rw * rh * 4)
    for r in range(rh):
        o = ((y + r) * w + x) * 4; fb[o:o + rw * 4] = data[r * rw * 4:(r + 1) * rw * 4]
subprocess.run(["magick", "-size", f"{w}x{h}", "-depth", "8", "bgra:-", "-alpha", "off", "-resize", "50%", sys.argv[2]], input=bytes(fb), check=True)
print(w, h, n)
