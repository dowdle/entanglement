// Entanglement web access: VNC's "Open H.264" encoding (50) for noVNC, with
// the browser's WebCodecs. noVNC 1.5 has no decoder for it. 1.6 has one, but
// it gives the browser each slice as if it were a picture, and x264 makes
// several for each: with hardware decoding the screen went green (Firefox).
// So this one is used with every noVNC.
//
// Pictures are decoded in software where the browser lets us choose. If they
// still come out blank, cannot be decoded or do not come out at all, the page
// is told (`onBroken`) and goes on without H.264. Chromium (158 and 159 at
// least) keeps each picture of the Main and High profiles until the next one
// is there; since noVNC reads on only once a picture is drawn, that would
// never come. So the server sends Constrained Baseline where its encoder can,
// `supported` tries one such picture first, and `SLOW` catches the rest
// (sessions from before 0.9.3, some hardware encoders).
//
// Each rectangle: its length, flags (1: start this rectangle's decoder
// afresh, 2: all of them), then H.264 (Annex B). Pictures are decoded in
// the background; noVNC's drawing queue waits for each in turn, so they
// are drawn in order with the other updates.
//
// SPDX-License-Identifier: GPL-3.0-or-later

export const ENCODING = 50;
const HARDWARE = 'prefer-software';

// Whether the server may send H.264 (the page's setting, and `broken`).
let wanted = true;
export function want(on) {
    wanted = on;
}

// Whether this browser decodes H.264 (High profile covers the others).
export async function supported() {
    try {
        if (typeof VideoDecoder === 'undefined') {
            return false;
        }
        for (const codec of ['avc1.42E01F', 'avc1.640028']) {
            if (!(await VideoDecoder.isConfigSupported({ codec, optimizeForLatency: true, hardwareAcceleration: HARDWARE })).supported) {
                return false;
            }
        }
        return await givesPictures();
    } catch {
        return false;
    }
}

// One picture, 64×64, red (Constrained Baseline, as the server sends).
const SAMPLE = [
    'AAAAAWdCwAraEJsBEAAAAwAQAAADA8jxImoAAAABaM4PyAAAAWWIhAS///8EUUAARLfHAAEfWOAA',
    'LCEnJyddddddddddddeA',
].join('');
// How long a picture may take to come out.
const SLOW = 2000;

// Whether the browser gives a picture without waiting for the next one, and
// the right one.
function givesPictures() {
    return new Promise((resolve) => {
        const data = Uint8Array.from(atob(SAMPLE), (c) => c.charCodeAt(0));
        const picture = document.createElement('canvas');
        picture.width = picture.height = 64;
        let timer = null;
        const done = (ok, why) => {
            if (timer === null) return;
            clearTimeout(timer);
            timer = null;
            if (!ok) console.info(`H.264: not used, the browser ${why}`);
            if (decoder.state !== 'closed') decoder.close();
            resolve(ok);
        };
        const decoder = new VideoDecoder({
            output: (frame) => {
                picture.getContext('2d').drawImage(frame, 0, 0);
                frame.close();
                const [r, g] = picture.getContext('2d').getImageData(32, 32, 1, 1).data;
                done(r > 200 && g < 60, 'decodes it wrongly');
            },
            error: () => done(false, 'cannot decode it'),
        });
        timer = setTimeout(() => done(false, 'holds pictures back'), SLOW);
        decoder.configure({ codec: codecOf(data), optimizeForLatency: true, hardwareAcceleration: HARDWARE });
        decoder.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data }));
    });
}

// Whether a picture is what a decoder that failed leaves: all of it the
// green that zeros stand for in video (its shade depends on the color
// range). `small` is a canvas to look at it with.
const SIDE = 16;
let small = null;
export function isBlank(pixels) {
    for (let i = 0; i < pixels.length; i += 4) {
        const [r, g, b] = [pixels[i], pixels[i + 1], pixels[i + 2]];
        if (r > 8 || b > 8 || g < 60 || g > 160 || Math.abs(g - pixels[1]) > 3) {
            return false;
        }
    }
    return true;
}
function looksBlank(picture) {
    if (!small) {
        const c = document.createElement('canvas');
        c.width = c.height = SIDE;
        small = c.getContext('2d', { willReadFrequently: true });
    }
    small.drawImage(picture, 0, 0, SIDE, SIDE);
    return isBlank(small.getImageData(0, 0, SIDE, SIDE).data);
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
    constructor(width, height, onBroken) {
        this.onBroken = onBroken;
        this.broken = false;
        this.drawn = 0;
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
                this.fail();
            },
        });
    }

    output(frame) {
        const picture = this.waiting.shift();
        if (picture) {
            const c = picture.getContext('2d');
            if (!this.broken) {
                c.drawImage(frame, 0, 0, this.width, this.height);
                // The first ones, then one now and then.
                if ((this.drawn < 30 || this.drawn % 60 === 0) && looksBlank(picture)) {
                    console.warn('H.264: the browser decodes it to blank pictures');
                    // (Nothing is drawn: the screen stays as it was.)
                    c.clearRect(0, 0, this.width, this.height);
                    this.fail();
                }
                this.drawn += 1;
            }
            picture.complete = true;
            picture.dispatchEvent(new Event('load'));
        }
        frame.close();
    }

    fail() {
        if (!this.broken) {
            this.broken = true;
            this.onBroken();
        }
        this.flushWaiting();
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
                this.decoder.configure({ codec, optimizeForLatency: true, hardwareAcceleration: HARDWARE });
                this.codec = codec;
            }
        }
        if (this.broken || this.decoder.state !== 'configured' || (!key && this.time === 0)) {
            // A delta frame with no key frame before it: nothing to draw.
            picture.complete = true;
            return;
        }
        this.waiting.push(picture);
        setTimeout(() => {
            if (this.waiting.includes(picture)) {
                console.warn('H.264: the browser holds pictures back');
                this.fail();
            }
        }, SLOW);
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
    constructor(onBroken) {
        this.onBroken = onBroken;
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
            ctx = new Context(width, height, this.onBroken);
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

// Adds H.264 to the encodings noVNC asks for, first (preferred), while it
// is wanted.
export function install(RFB) {
    const ask = RFB.messages.clientEncodings;
    RFB.messages.clientEncodings = (sock, encodings) => ask(sock, [...(wanted ? [ENCODING] : []), ...encodings.filter((e) => e !== ENCODING)]);
}
