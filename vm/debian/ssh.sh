#!/bin/bash
# Log in to the Debian test VM (or run a command there).
D=$(dirname "$(readlink -f "$0")")
exec ssh -i "$D/../id_ed25519" -p 2223 -o UserKnownHostsFile="$D/known_hosts" -o StrictHostKeyChecking=accept-new -o LogLevel=ERROR dev@127.0.0.1 "$@"
