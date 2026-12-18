#!/usr/bin/python3
# The web page's clipboard in Firefox, run as bob in his Plasma session
# (firefox --marionette), against alice's session. Usage:
#   webclip-firefox.py PASSWORD STEP   (login, taken, paste)
import json, socket, sys, time
s = socket.create_connection(("127.0.0.1", 2828)); s.settimeout(40)
def rd():
    n = b""
    while (c := s.recv(1)) != b":": n += c
    b = b""
    while len(b) < int(n): b += s.recv(int(n) - len(b))
    return json.loads(b)
rd(); nr = 0
def call(m, **p):
    global nr; nr += 1; d = json.dumps([0, nr, m, p]).encode(); s.sendall(str(len(d)).encode() + b":" + d); r = rd()
    if r[2]: print("  error", r[2].get("error"), r[2].get("message", "")[:200], flush=True)
    return r[3]
def js(e): r = call("WebDriver:ExecuteAsyncScript", script=f"const done=arguments[0];(async()=>({e}))().then(done,x=>done(String(x)))", args=[], newSandbox=False); return r and r.get("value")
def keys(*ks):
    a = [{"type": "keyDown", "value": k} for k in ks] + [{"type": "keyUp", "value": k} for k in reversed(ks)]
    call("WebDriver:PerformActions", actions=[{"type": "key", "id": "k", "actions": a}])
def click(sel):
    e = call("WebDriver:FindElement", using="css selector", value=sel)["value"]
    call("WebDriver:ElementClick", id=list(e.values())[0])
CTRL = "\ue009"
W = "window"
SHOWN = "[document.getElementById('take-clipboard').hidden, document.getElementById('clipboard-note').textContent, document.getElementById('clipboard').value]"
call("WebDriver:NewSession", acceptInsecureCerts=True)
call("WebDriver:Navigate", url="https://localhost:8443/"); time.sleep(2)
js(f"(document.getElementById('user').value='alice',document.getElementById('password').value={json.dumps(sys.argv[1])},1)"); click("#connect")
for i in range(20):
    time.sleep(1)
    if js(f"{W}.entanglement.rfb?._rfbConnectionState") == "connected": break
time.sleep(3); js(f"({W}.entanglement.rfb.sendKey(0xff1b),1)"); print("every format:", js(f"{W}.entanglement.every"), flush=True)
def wait(f):  # the test script outside does its part
    import os
    print("READY", f, flush=True); open(f"/tmp/ff-{f}", "w").close()
    while not os.path.exists(f"/tmp/ff-{f}-done"): time.sleep(.2)
# The session copies just after a key press in the page, as with Ctrl+C.
js("(document.querySelector('#screen canvas').focus(),1)"); keys(CTRL, "c"); wait("copy1"); print("copied just after a key:", js(SHOWN), flush=True); wait("read1")
# And long after one.
time.sleep(6); wait("copy2"); print("copied long after a key:", js(SHOWN), flush=True); keys("\ue008"); time.sleep(1); print("then Shift:", js(SHOWN), flush=True); keys("a"); time.sleep(1.5); print("then a letter:", js(SHOWN), flush=True); wait("read2")
wait("local"); click("#menu-button"); click("#clipboard"); keys(CTRL, "v"); time.sleep(2); print("pasted in the box:", js(SHOWN), flush=True); wait("paste1")
wait("end")
