#!/bin/bash
# In the VM, as dev: tunnel to alice's agent and view it with TigerVNC on Xvfb :5.
for f in /tmp/ent-tunnel.pid /tmp/ent-xvfb.pid /tmp/ent-viewer.pid; do [ -f $f ] && kill $(cat $f) 2>/dev/null; rm -f $f; done
sleep 1
ssh -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR -o ExitOnForwardFailure=yes -N -L 5900:/run/user/1001/entanglement/vnc.sock alice@localhost </dev/null >/tmp/tunnel.log 2>&1 & echo $! > /tmp/ent-tunnel.pid
Xvfb :5 -screen 0 1360x880x24 -nolisten tcp </dev/null >/tmp/xvfb.log 2>&1 & echo $! > /tmp/ent-xvfb.pid
sleep 2
DISPLAY=:5 vncviewer localhost::5900 SecurityTypes=None </dev/null >/tmp/viewer.log 2>&1 & echo $! > /tmp/ent-viewer.pid
sleep 6
DISPLAY=:5 xwd -root -silent | magick xwd:- /tmp/view1.png
grep -v "^$" /tmp/viewer.log | tail -8
