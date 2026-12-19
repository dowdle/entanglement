#!/usr/bin/python3
# The web page's clipboard, in a headless Chromium started with
# --remote-debugging-port=9222 (as dev; alice's GNOME session, gtkclip.py in
# /tmp, pictures in /tmp/c). Usage: webclip.py PASSWORD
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
print("connected, every format:", js("entanglement.every"))
print("1 session -> browser, by itself")
session("copy", "image/png=/tmp/c/big.png"); time.sleep(5); print("  picture", js(READ), js(SHOWN))
session("copy", "text/plain=/tmp/c/x.txt", "text/html=/tmp/c/x.html"); time.sleep(3); print("  html", js(READ), js(SHOWN))
print("2 back to the page: its own copy is not sent again"); before = js("window.sent=0;const o=WebSocket.prototype.send;WebSocket.prototype.send=function(m){const b=new Uint8Array(m.buffer||m);if(b[0]==230&&b[2]==1)sent++;return o.call(this,m)};0")
session("copy", "image/png=/tmp/c/small.png"); time.sleep(3); js("window.dispatchEvent(new Event('focus'))"); time.sleep(1.5); print("  offers sent:", js("sent"))
print("3 browser -> session, when the page comes to the front")
print(" ", js("(async()=>{const b=new Blob([Uint8Array.from(atob('" + base64.b64encode(open("/tmp/c/logo.png", "rb").read()).decode() + "'),c=>c.charCodeAt(0))],{type:'image/png'});await navigator.clipboard.write([new ClipboardItem({'image/png':b,'text/html':new Blob(['<i>hey</i>'],{type:'text/html'}),'text/plain':new Blob(['hey'],{type:'text/plain'})})]);return 'copied'})()"))
js("window.dispatchEvent(new Event('focus'))"); time.sleep(1.5); print("  offers sent:", js("sent"))
open("/tmp/wp1.png", "wb").write(paste("image/png")); print("  html", paste("text/html"), "text", paste("text/plain"))
print("  picture equal:", subprocess.run("magick compare -metric AE /tmp/wp1.png /tmp/c/logo.png null: 2>&1", shell=True, capture_output=True, text=True).stdout)
print("4 pasted into the menu's box (jpeg)")
js("{const b=Uint8Array.from(atob('" + base64.b64encode(open("/tmp/c/photo-s.jpg", "rb").read()).decode() + "'),c=>c.charCodeAt(0));const t=new DataTransfer();t.items.add(new File([b],'p.jpg',{type:'image/jpeg'}));document.getElementById('clipboard').dispatchEvent(new ClipboardEvent('paste',{clipboardData:t,bubbles:true,cancelable:true}))}"); time.sleep(1.5); print(" ", js(SHOWN))
open("/tmp/wp2.png", "wb").write(paste("image/png")); print("  ", subprocess.run("file -b /tmp/wp2.png", shell=True, capture_output=True, text=True).stdout.strip())
print("5 a browser that refuses until a key is pressed")
js("{const w=navigator.clipboard.write.bind(navigator.clipboard);window.ok=false;addEventListener('keydown',()=>ok=true,true);navigator.clipboard.write=(x)=>ok?w(x):Promise.reject(new Error('no'))}")
session("copy", "image/png=/tmp/c/big.png"); time.sleep(4); print("  before", js(SHOWN)); js("ok=true"); key(); time.sleep(1.5); print("  after ", js(SHOWN), js(READ)[:60])
js("ok=false"); session("copy", "text/plain=/tmp/c/x.txt", "text/html=/tmp/c/x.html"); time.sleep(2); js("window.dispatchEvent(new Event('blur'));ok=true"); key(); time.sleep(1); print("  after another window was in front:", js(SHOWN))
js("document.getElementById('take-clipboard').click()", True); time.sleep(1); print("  with the button:", js(SHOWN), js(READ)[:90])
print("6 copied in the session while away, and then here too"); js("ok=false"); n = js("sent"); session("copy", "image/png=/tmp/c/big.png"); time.sleep(4); js("window.dispatchEvent(new Event('blur'));ok=true;navigator.clipboard.writeText('mine')"); time.sleep(.5)
js("window.dispatchEvent(new Event('focus'))"); time.sleep(1.5); print("  offers sent:", js("sent") - n, paste("text/plain"))
print("7 only in the session: taken on return"); js("ok=false"); n = js("sent"); session("copy", "image/png=/tmp/c/big.png"); time.sleep(4); js("window.dispatchEvent(new Event('blur'));ok=true"); js("window.dispatchEvent(new Event('focus'))"); time.sleep(2); print("  offers sent:", js("sent") - n, js(READ), js(SHOWN))
print("8 two copies in quick succession: only the last"); js("ok=true;navigator.clipboard.writeText('-')"); session("copy", "text/html=/tmp/c/x.html", "image/png=/tmp/c/big.png"); time.sleep(1.3); session("copy", "image/png=/tmp/c/small.png"); time.sleep(4); print(" ", js(READ))
print("9 a broken picture with text, then a good one"); session("copy", "text/html=/tmp/c/x.html", "image/png=/tmp/c/x.txt"); time.sleep(3); print("  broken:", js(SHOWN), js(READ)); session("copy", "image/png=/tmp/c/small.png"); time.sleep(3); print("  good:  ", js(SHOWN), js(READ))
