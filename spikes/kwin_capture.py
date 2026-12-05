#!/usr/bin/python3
# Stage 0 spike: drive kwin-spike in a headless Plasma session: grab frames
# from its PipeWire stream between input commands.
#
#   python3 kwin_capture.py KWIN_SPIKE OUTDIR STEP...
# where a STEP is a kwin-spike command ("move 20 790", "click", "key 125")
# or "grab NAME".
#
# SPDX-License-Identifier: GPL-3.0-or-later

import subprocess
import sys
import time

import gi
gi.require_version("Gst", "1.0")
from gi.repository import Gst

spike, out, steps = sys.argv[1], sys.argv[2], sys.argv[3:]
Gst.init(None)

p = subprocess.Popen([spike], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
line = p.stdout.readline().split()
if not line or line[0] != "node":
    sys.exit("kwin-spike gave no stream")
node = line[1]
print("pipewire node", node)

pipeline = Gst.parse_launch(
    f"pipewiresrc path={node} always-copy=true do-timestamp=true ! videoconvert ! "
    "video/x-raw,format=RGB ! appsink name=sink max-buffers=1 drop=true sync=false")
sink = pipeline.get_by_name("sink")
pipeline.set_state(Gst.State.PLAYING)


def grab(name):
    time.sleep(1.5)
    sample = None
    end = time.monotonic() + 5
    while time.monotonic() < end and sample is None:
        sample = sink.emit("try-pull-sample", 200 * Gst.MSECOND)
    while sample is not None:
        newer = sink.emit("try-pull-sample", 50 * Gst.MSECOND)
        if newer is None:
            break
        sample = newer
    if sample is None:
        print("no frame for", name)
        return
    s = sample.get_caps().get_structure(0)
    w, h = s.get_value("width"), s.get_value("height")
    buf = sample.get_buffer()
    ok, info = buf.map(Gst.MapFlags.READ)
    data = bytes(info.data)
    buf.unmap(info)
    stride = len(data) // h
    with open(f"{out}/{name}.ppm", "wb") as f:
        f.write(f"P6 {w} {h} 255\n".encode())
        f.write(b"".join(data[y * stride: y * stride + w * 3] for y in range(h)))
    print(f"frame {name}: {w}x{h}")


for step in steps:
    if step.startswith("grab "):
        grab(step[5:])
    else:
        p.stdin.write(step + "\n")
        p.stdin.flush()
        print(p.stdout.readline().strip())
        time.sleep(0.3)

pipeline.set_state(Gst.State.NULL)
p.stdin.write("quit\n")
p.stdin.flush()
p.wait(timeout=5)
print("done")
