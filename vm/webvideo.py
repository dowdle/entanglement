#!/usr/bin/python3
# Moving pictures in the web page, in a headless Chromium started with
# --remote-debugging-port=9222 (as dev; alice's GNOME session, movie.py in
# /tmp). Usage: webvideo.py PASSWORD
import base64, hashlib, json, os, socket, struct, subprocess, sys, time, urllib.request
p = [p for p in json.load(urllib.request.urlopen("http://127.0.0.1:9222/json")) if p["type"] == "page"][0]
host, path = p["webSocketDebuggerUrl"][5:].split("/", 1); h, port = host.split(":")
s = socket.create_connection((h, int(port)))
s.sendall(f"GET /{path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode())
f = s.makefile("rb")
while f.readline() != b"\r\n": pass
nr = 0
def call(method, **params):
    global nr; nr += 1
    m = json.dumps({"id": nr, "method": method, "params": params}).encode(); n = len(m); k = os.urandom(4)
    hd = bytes([0x81]) + (bytes([0x80 | n]) if n < 126 else bytes([0xfe]) + struct.pack(">H", n) if n < 65536 else bytes([0xff]) + struct.pack(">Q", n))
    s.sendall(hd + k + bytes(b ^ k[i % 4] for i, b in enumerate(m)))
    while True:
        b0, b1 = f.read(2); n = b1 & 127
        n = struct.unpack(">H", f.read(2))[0] if n == 126 else struct.unpack(">Q", f.read(8))[0] if n == 127 else n
        r = json.loads(f.read(n))
        if r.get("id") == nr: return r.get("result", r)
def js(e, click=False):
    r = call("Runtime.evaluate", expression=e, returnByValue=True, awaitPromise=True, userGesture=click)
    return r.get("result", {}).get("value", r.get("exceptionDetails", {}).get("exception", {}).get("description"))
def key(k="a"):  # (Shift alone would not let the page use the clipboard)
    for t in ("keyDown", "keyUp"): call("Input.dispatchKeyEvent", type=t, key=k, code="KeyA", text=k if t == "keyDown" else "", windowsVirtualKeyCode=65)
U = ["sudo", "-u", "alice", f"XDG_RUNTIME_DIR=/run/user/{subprocess.run(['id', '-u', 'alice'], capture_output=True, text=True).stdout.strip()}"]
def session(*a): subprocess.run(U + ["pkill", "-u", "alice", "-f", "gtkclip"]); subprocess.run(U + ["systemd-run", "--user", "--quiet", "--collect", "-p", "StandardOutput=append:/tmp/wq", "python3", "/tmp/gtkclip.py", *a])
def paste(mime):
    subprocess.run(["sudo", "rm", "-f", "/tmp/wp", "/tmp/wq"]); session("paste", mime, "/tmp/wp"); time.sleep(2.5)
    r = subprocess.run(["sudo", "cat", "/tmp/wp"], capture_output=True).stdout; return r
ORIGIN = "https://localhost:8443"
def permit(*names): call("Browser.grantPermissions", origin=ORIGIN, permissions=list(names))
READ = "(async()=>{const o={};for(const i of await navigator.clipboard.read())for(const t of i.types){const b=await i.getType(t);o[t]=t=='image/png'?await (async()=>{const m=await createImageBitmap(b);const c=new OffscreenCanvas(m.width,m.height).getContext('2d');c.drawImage(m,0,0);const d=c.getImageData(0,0,m.width,m.height).data;let h=0;for(let k=0;k<d.length;k+=97)h=(h*31+d[k])>>>0;return [m.width,m.height,h]})():await b.text()}return JSON.stringify(o)})()"
SHOWN = "JSON.stringify([document.getElementById('take-clipboard').hidden, document.getElementById('clipboard-note').textContent, document.getElementById('clipboard').value])"
call("Emulation.setFocusEmulationEnabled", enabled=True); permit("clipboardReadWrite", "clipboardSanitizedWrite")
js(f"location.href='{ORIGIN}/'")
for i in range(20):
    time.sleep(1)
    if js("typeof window.entanglement") == "object": break
js(f"document.getElementById('user').value='alice';document.getElementById('password').value={json.dumps(sys.argv[1])};document.getElementById('form').requestSubmit()")
for i in range(20):
    time.sleep(1)
    if js("entanglement.rfb?._rfbConnectionState") == "connected": break
time.sleep(3); js("entanglement.rfb.sendKey(0xff1b)"); time.sleep(2)  # (out of GNOME's overview)
js("{const d=entanglement.rfb._decoders;window.n={};for(const [k,v] of Object.entries(d)){const f=v.decodeRect.bind(v);v.decodeRect=(...a)=>{const r=f(...a);if(r)n[k]=(n[k]||0)+1;return r}};1}")
def moving(s):
    js("window.n={};1"); seen = set()
    for i in range(s):
        time.sleep(1)
        seen.add(js("(()=>{const c=document.querySelector('#screen canvas')||document.querySelector('canvas'),d=c.getContext('2d').getImageData(c.width/4,c.height/4,c.width/2,c.height/2).data;let h=0,g=0;for(let k=0;k<d.length;k+=388){h=(h*31+d[k])>>>0;if(d[k]<9&&d[k+1]>120&&d[k+2]<9)g++}return h+(g>99?' GREEN':'')})()"))
    return f"{js('JSON.stringify(n)')} different pictures {len(seen)} of {s}{' GREEN' if any('GREEN' in str(x) for x in seen) else ''}, stuck {js('entanglement.rfb._flushing')}, H.264 used {js('entanglement.h264')}"
def movie(on): subprocess.run(U + (["systemd-run", "--user", "--quiet", "--collect", "--unit=movie", "python3", "/tmp/movie.py"] if on else ["systemctl", "--user", "stop", "movie"]))
print(js("navigator.userAgent.match(/Chrome.\\d+/)[0]"), "(decoders: 50 H.264, 7 JPEG, 16 ZRLE)")
movie(True); time.sleep(4)
print("moving:", moving(12))
js("document.getElementById('video').querySelector('input')?.click() ?? document.getElementById('video').click()"); time.sleep(1)
print("video switched off:", moving(8)); movie(False)
