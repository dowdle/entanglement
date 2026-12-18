#!/usr/bin/python3
# Records the H.264 a session sends (run as the session's user):
#   h264vnc.py SOCKET SECONDS PREFIX
# writes each rectangle's stream to PREFIX-N-WxH+X+Y.h264 (a new one each
# time the decoder is to start afresh) and prints what came.
import socket, struct, sys, time, zlib, collections
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.settimeout(10)
def rd(n):
    b = bytearray()
    while len(b) < n:
        c = s.recv(n - len(b)); assert c, "closed"; b += c
    return bytes(b)
rd(12); s.sendall(b"RFB 003.008\n"); n = rd(1)[0]; rd(n); s.sendall(b"\x01"); rd(4); s.sendall(b"\x01")
w, h = struct.unpack(">HH", rd(4)); rd(16); rd(struct.unpack(">I", rd(4))[0])
s.sendall(struct.pack(">BBHiii", 2, 0, 3, 50, 16, 0))
def ask(inc): s.sendall(struct.pack(">BBHHHH", 3, inc, 0, 0, w, h))
ask(0); end = time.time() + float(sys.argv[2]); files = {}; nr = 0; seen = collections.Counter()
s.settimeout(2)
while time.time() < end:
    try: t = s.recv(1)
    except socket.timeout: continue
    assert t
    if t[0] != 0:
        if t[0] == 2: continue
        if t[0] == 3: rd(3); rd(abs(struct.unpack(">i", rd(4))[0])); continue
        raise SystemExit(f"message {t[0]}")
    rd(1)
    for _ in range(struct.unpack(">H", rd(2))[0]):
        x, y, rw, rh, enc = struct.unpack(">HHHHi", rd(12))
        if enc == 50:
            n, flags = struct.unpack(">II", rd(8)); d = rd(n); r = (x, y, rw, rh)
            if flags & 3 or r not in files:
                nr += 1; files[r] = open(f"{sys.argv[3]}-{nr}-{rw}x{rh}+{x}+{y}.h264", "wb"); print("stream", nr, r, "flags", flags, flush=True)
            files[r].write(d); seen["h264"] += 1
        elif enc == 16: rd(struct.unpack(">I", rd(4))[0]); seen["zrle"] += 1
        elif enc == 0: rd(rw * rh * 4); seen["raw"] += 1
        else: raise SystemExit(f"encoding {enc}")
    ask(1)
for f in files.values(): f.close()
print(w, h, dict(seen))
