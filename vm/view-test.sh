#!/bin/bash
# In the test VM, as dev: connect TigerVNC (on a private Xvfb display :5)
# to alice's (or $VUSER's) Entanglement session the way the client will:
#   socat gives the viewer a local port and runs
#   "ssh alice@localhost entanglement-connect" for the connection.
# Usage: view-test.sh [connect ARGS... | tunnel | stop]
#   connect (default): through entanglement-connect (starts the session)
#   tunnel: ssh -L to a running agent's socket (stage 1 style)
#   stop: close the viewer, relay and display
P=/tmp/ent-view
mkdir -p $P
for f in $P/*.pid; do [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null; rm -f "$f"; done
mode=${1:-connect}
[ $# -gt 0 ] && shift
[ "$mode" = stop ] && exit 0
sleep 0.5
case $mode in
connect)
    socat TCP-LISTEN:5900,bind=127.0.0.1,reuseaddr \
        EXEC:"ssh -o LogLevel=ERROR ${VUSER:-alice}@localhost entanglement-connect $*" \
        </dev/null >$P/relay.log 2>&1 & echo $! > $P/relay.pid ;;
tunnel)
    ssh -o LogLevel=ERROR -o ExitOnForwardFailure=yes -N \
        -L 5900:/run/user/$(id -u ${VUSER:-alice})/entanglement/vnc.sock ${VUSER:-alice}@localhost \
        </dev/null >$P/relay.log 2>&1 & echo $! > $P/relay.pid ;;
*) echo "usage: $0 [connect ARGS... | tunnel | stop]" >&2; exit 2 ;;
esac
Xvfb :5 -screen 0 1360x880x24 -nolisten tcp </dev/null >$P/xvfb.log 2>&1 & echo $! > $P/xvfb.pid
sleep 1.5
DISPLAY=:5 vncviewer localhost::5900 SecurityTypes=None </dev/null >$P/viewer.log 2>&1 & echo $! > $P/viewer.pid
# A new session takes a while to start.
for i in $(seq 1 60); do
    grep -q "Using pixel format\|Server name\|Using .* encoding\|desktop" $P/viewer.log 2>/dev/null && break
    sleep 1
done
sleep 3
DISPLAY=:5 xwd -root -silent | magick xwd:- /tmp/view.png
grep -v "^$" $P/viewer.log | tail -4
cat $P/relay.log
