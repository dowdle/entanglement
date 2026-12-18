#!/usr/bin/python3
# Test viewer for the clipboard with every format ("Ent" 7, see
# server/src/clipboard.rs). Run as the session's user:
#   richvnc.py SOCKET SECONDS [MIME=FILE...]
# With files: offers them, and gives them when the session pastes. Without:
# fetches what the session offers, and prints its size and checksum.
# RATE=bytes per second slows its reading down.
import hashlib, os, socket, struct, sys, time
s = socket.socket(socket.AF_UNIX); s.connect(sys.argv[1])
RATE = float(os.environ.get("RATE", 0))
GIVE = float(os.environ.get("GIVE", 0))  # the same for what it gives
def rd(n):
    b = b""
    while len(b) < n:
        c = s.recv(min(n - len(b), 65536))
        if not c: raise SystemExit("closed")
        b += c
        if RATE: time.sleep(len(c) / RATE)
    return b
F = {"text/plain": 1, "text/html": 2, "image/png": 4}; N = {v: k for k, v in F.items()}
mine = {F[a.split("=", 1)[0]]: open(a.split("=", 1)[1], "rb").read() for a in sys.argv[3:]}
def say(kind, data): s.sendall(struct.pack(">BBBBI", 230, 7, kind, 0, len(data)) + data)
rd(12); s.sendall(b"RFB 003.008\n"); n = rd(1)[0]; rd(n); s.sendall(b"\x01"); rd(4); s.sendall(b"\x01")
w, h = struct.unpack(">HH", rd(4)); rd(16); rd(struct.unpack(">I", rd(4))[0])
s.sendall(struct.pack(">BBHiii", 2, 0, 3, -0x456e7407, 0xC0A1E5CE - (1 << 32), 0))
end = time.time() + float(sys.argv[2]); s.settimeout(0.3)
got, going, taken, nr = {}, {}, {}, 100
def push(t):
    f, at, t0 = going[t]; d = mine[f]
    while at < len(d) and at + 16384 <= taken[t] + 65536:
        say(3, struct.pack(">I", t) + d[at:at + 16384]); at += 16384
        if GIVE: time.sleep(16384 / GIVE)
    going[t] = (f, at, t0)
    if at >= len(d): say(4, struct.pack(">IB", t, 1)); del going[t]; print("gave", N[f], len(d), flush=True)
while time.time() < end:
    try: t = s.recv(1)
    except socket.timeout: continue
    if not t: raise SystemExit("closed")
    s.settimeout(60)
    if t[0] == 3:
        rd(3); rd(abs(struct.unpack(">i", rd(4))[0])); print("OLD clipboard message", flush=True)
    elif t[0] == 230:
        op, kind, _ = rd(3); d = rd(struct.unpack(">I", rd(4))[0]); assert op == 10, op
        if kind == 0:
            print("hello", flush=True)
            if mine: say(1, struct.pack(">IB", 5, sum(mine)))
        elif kind == 1:
            o, f = struct.unpack(">IB", d); print("offer", o, [N[x] for x in N if f & x], flush=True)
            for x in N:
                if f & x: nr += 1; got[nr] = [x, b"", 0, time.time()]; say(2, struct.pack(">IIB", nr, o, x))
        elif kind == 2:
            t, o, f = struct.unpack(">IIB", d); print("wanted", N[f], "of", o, flush=True)
            if o == 5 and f in mine: going[t] = (f, 0, time.time()); taken[t] = 0; push(t)
            else: say(4, struct.pack(">IB", t, 0))
        elif kind == 3:
            t = struct.unpack(">I", d[:4])[0]; g = got[t]; g[1] += d[4:]
            say(5, struct.pack(">II", t, len(g[1])))
        elif kind == 4:
            t, ok = struct.unpack(">IB", d); g = got.pop(t)
            print("got", N[g[0]], "ok" if ok else "FAILED", len(g[1]), hashlib.md5(g[1]).hexdigest(), round(time.time() - g[3], 2), "s", flush=True)
        elif kind == 5:
            t, n = struct.unpack(">II", d)
            if t in going: taken[t] = n; push(t)
        elif kind == 6: going.pop(struct.unpack(">I", d)[0], None); print("cancelled", flush=True)
    else: raise SystemExit(f"message {t[0]}")
    s.settimeout(0.3)
