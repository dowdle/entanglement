#!/bin/bash
# Runs the bandwidth benchmark (stage 10.2) in the test VM: every workload
# at each size, with H.264 and with ZRLE only. One JSON line per run in
# /tmp/bw/results.jsonl. Run as dev: bash bw-run.sh [SECONDS]
S=${1:-60}
cd /tmp/bw || exit 1
: > results.jsonl
sudo entanglement-admin end alice >/dev/null 2>&1; sleep 3
for size in 1280x800 1920x1080 2560x1440; do
    for h264 in yes no; do
        for w in idle office web video fullvideo; do
            python3 bwvnc.py --size $size --h264 $h264 --workload $w --seconds "$S" >> results.jsonl 2>> errors.log
            sleep 3
        done
    done
done
echo finished >> results.jsonl
