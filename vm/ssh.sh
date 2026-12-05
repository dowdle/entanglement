#!/bin/bash
# Log in to the Entanglement test VM (or run a command there).
D=$(dirname "$(readlink -f "$0")")
exec ssh -i "$D/id_ed25519" -p 2222 -o UserKnownHostsFile="$D/known_hosts" -o LogLevel=ERROR dev@127.0.0.1 "$@"
