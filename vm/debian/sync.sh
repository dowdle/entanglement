#!/bin/bash
# Copy the source tree into the Debian test VM (~/entanglement there).
D=$(dirname "$(readlink -f "$0")")
exec rsync -a --delete --exclude target --exclude /vm -e "ssh -i $D/../id_ed25519 -p 2223 -o UserKnownHostsFile=$D/known_hosts -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR" "$D/../../" dev@127.0.0.1:entanglement/
