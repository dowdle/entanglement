// Entanglement web access: VNC's "Open H.264" encoding (50) for noVNC 1.5
// (which has no decoder for it), with the browser's WebCodecs.
//
// Each rectangle: its length, flags (1: start this rectangle's decoder
// afresh, 2: all of them), then H.264 (Annex B). Pictures are decoded in
// the background; noVNC's drawing queue waits for each in turn, so they
// are drawn in order with the other updates.
//
// SPDX-License-Identifier: GPL-3.0-or-later

export const ENCODING = 50;

// Whether this browser decodes H.264 (High profile covers the others).
export async function supported() {
    try {
        if (typeof VideoDecoder === 'undefined') {
            return false;
        }
        for (const codec of ['avc1.42E01F', 'avc1.640028']) {
            if (!(await VideoDecoder.isConfigSupported({ codec, optimizeForLatency: true })).supported) {
                return false;
            }
        }
        return true;
    } catch {
        return false;
    }
}

// The NAL units' types in an access unit.
function nalTypes(data) {
    const types = [];
    for (let i = 0; i + 3 < data.length; i++) {
        if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1) {
            types.push({ type: data[i + 3] & 0x1f, at: i + 3 });
            i += 2;
        }
    }
    return types;
}

// "avc1.PPCCLL" from the sequence parameter set.
function codecOf(data) {
    const sps = nalTypes(data).find((n) => n.type === 7);
    if (!sps || sps.at + 3 >= data.length) {
        return null;
    }
    const hex = (v) => v.toString(16).padStart(2, '0');
    return `avc1.${hex(data[sps.at + 1])}${hex(data[sps.at + 2])}${hex(data[sps.at + 3])}`;
}

// One rectangle's decoder.
class Context {
    constructor(width, height) {
        this.width = width;
        this.height = height;
        this.codec = null;
        this.time = 0;
        // Pictures waiting for their frame, in order.
        this.waiting = [];
        this.decoder = new VideoDecoder({
            output: (frame) => this.output(frame),
            error: (e) => {
                console.warn('H.264:', e);
                this.flushWaiting();
            },
        });
    }

    output(frame) {
        const picture = this.waiting.shift();
        if (picture) {
            picture.getContext('2d').drawImage(frame, 0, 0, this.width, this.height);
            picture.complete = true;
            picture.dispatchEvent(new Event('load'));
        }
        frame.close();
    }

    // Let the drawing queue go on (nothing to show).
    flushWaiting() {
        for (const p of this.waiting.splice(0)) {
            p.complete = true;
            p.dispatchEvent(new Event('load'));
        }
    }

    decode(data, picture) {
        const key = nalTypes(data).some((n) => n.type === 5);
        if (key) {
            const codec = codecOf(data);
            if (codec && codec !== this.codec) {
                this.decoder.configure({ codec, optimizeForLatency: true, hardwareAcceleration: 'no-preference' });
                this.codec = codec;
            }
        }
        if (this.decoder.state !== 'configured' || (!key && this.time === 0)) {
            // A delta frame with no key frame before it: nothing to draw.
            picture.complete = true;
            return;
        }
        this.waiting.push(picture);
        this.decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: this.time, data }));
        this.time += 1;
    }

    close() {
        this.flushWaiting();
        if (this.decoder.state !== 'closed') {
            this.decoder.close();
        }
    }
}

export default class H264Decoder {
    constructor() {
        this.length = 0;
        this.flags = 0;
        this.contexts = new Map();
    }

    decodeRect(x, y, width, height, sock, display, depth) {
        if (this.length === 0) {
            if (sock.rQwait('H.264 header', 8)) {
                return false;
            }
            this.length = sock.rQshift32();
            this.flags = sock.rQshift32();
        }
        if (sock.rQwait('H.264 data', this.length)) {
            return false;
        }
        const data = sock.rQshiftBytes(this.length, true);
        this.length = 0;

        const name = `${x},${y},${width},${height}`;
        if (this.flags & 2) {
            for (const c of this.contexts.values()) {
                c.close();
            }
            this.contexts.clear();
        }
        let ctx = this.contexts.get(name);
        if (ctx && this.flags & 1) {
            ctx.close();
            ctx = null;
        }
        if (!ctx) {
            ctx = new Context(width, height);
            this.contexts.set(name, ctx);
        }
        const picture = document.createElement('canvas');
        picture.width = width;
        picture.height = height;
        picture.complete = false;
        ctx.decode(data, picture);
        display._renderQPush({ type: 'img', img: picture, x, y, width, height });
        return true;
    }
}

// Adds H.264 to the encodings noVNC asks for, first (preferred).
export function install(RFB) {
    const ask = RFB.messages.clientEncodings;
    RFB.messages.clientEncodings = (sock, encodings) => ask(sock, [ENCODING, ...encodings.filter((e) => e !== ENCODING)]);
}
