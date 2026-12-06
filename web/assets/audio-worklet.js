// Entanglement web access: audio worklets.
// SPDX-License-Identifier: GPL-3.0-or-later

const RATE = 48000;
// Playback waits for this much sound before it starts (after a gap), and
// drops the oldest when more than MAX waits, down to KEEP, so the delay
// cannot grow.
const PREFILL = RATE * 0.06;
const MAX = RATE * 0.3;
const KEEP = RATE * 0.1;

// The session's sound: stereo, from the page's messages ({left, right}).
class Player extends AudioWorkletProcessor {
    constructor() {
        super();
        this.size = RATE * 2;
        this.l = new Float32Array(this.size);
        this.r = new Float32Array(this.size);
        this.head = 0; // read position
        this.count = 0; // frames waiting
        this.playing = false;
        this.port.onmessage = (e) => this.add(e.data.left, e.data.right);
    }

    add(left, right) {
        for (let i = 0; i < left.length; i++) {
            if (this.count === this.size) {
                this.head = (this.head + 1) % this.size;
                this.count--;
            }
            const at = (this.head + this.count) % this.size;
            this.l[at] = left[i];
            this.r[at] = right[i];
            this.count++;
        }
        if (this.count > MAX) {
            const drop = this.count - KEEP;
            this.head = (this.head + drop) % this.size;
            this.count -= drop;
        }
    }

    process(inputs, outputs) {
        const out = outputs[0];
        const n = out[0].length;
        if (!this.playing && this.count >= PREFILL) {
            this.playing = true;
        }
        for (let i = 0; i < n; i++) {
            let a = 0, b = 0;
            if (this.playing && this.count > 0) {
                a = this.l[this.head];
                b = this.r[this.head];
                this.head = (this.head + 1) % this.size;
                this.count--;
            } else {
                this.playing = false;
            }
            out[0][i] = a;
            if (out[1]) {
                out[1][i] = b;
            }
        }
        return true;
    }
}

// The microphone: its first channel, to the page in pieces.
class Recorder extends AudioWorkletProcessor {
    process(inputs) {
        const ch = inputs[0]?.[0];
        if (ch?.length) {
            this.port.postMessage(ch.slice());
        }
        return true;
    }
}

registerProcessor('entanglement-player', Player);
registerProcessor('entanglement-recorder', Recorder);
