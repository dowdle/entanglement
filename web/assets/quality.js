// The connection's quality as the server measures it (stage 10.3). noVNC
// answers the server's fences itself (the round trips); this adds
// Entanglement's quality message, which the server sends every two
// seconds to viewers that ask for it: `key=value` pairs joined by `;`
// (round trips in ms, rates in kbit/s).
// SPDX-License-Identifier: GPL-3.0-or-later

// "Ent" 6, and Entanglement's message type.
export const ENCODING = -0x456e7406;
const MSG_ENT = 230;
const QUALITY = 9;

export function parse(text) {
    const q = {};
    for (const pair of text.split(';')) {
        const i = pair.indexOf('=');
        if (i < 0) continue;
        const [k, v] = [pair.slice(0, i), pair.slice(i + 1)];
        const n = Number(v);
        if (['rtt', 'rtt_low', 'throughput', 'sending'].includes(k) && Number.isFinite(n) && n >= 0) q[k] = n;
        if (k === 'throughput_more') q.more = v === 'yes';
        if (k === 'picture') {
            const auto = v.startsWith('auto-');
            const name = { best: 'Best', balanced: 'Balanced', less: 'Less data' }[auto ? v.slice(5) : v];
            if (name) q.picture = auto ? `${name} (chosen automatically)` : name;
        }
    }
    return q;
}

export function rate(kbit) {
    if (kbit >= 10000) return `${Math.round(kbit / 1000)} Mbit/s`;
    if (kbit >= 1000) return `${(kbit / 1000).toFixed(1)} Mbit/s`;
    return `${Math.round(kbit)} kbit/s`;
}

const ms = (v) => (v < 10 ? `${v.toFixed(1)} ms` : `${Math.round(v)} ms`);

// A word for the connection, what it means, and the figures (as the
// client says them).
export function describe(q) {
    if (q.rtt === undefined) {
        return { word: 'Measuring', meaning: 'The server measures the connection every second.', lines: [] };
    }
    const slowVideo = q.throughput !== undefined && !q.more && q.throughput < 3000;
    let word, meaning;
    if (q.rtt < 40 && !slowVideo) {
        [word, meaning] = ['Good', 'Typing and the pointer respond at once.'];
    } else if (q.rtt < 40) {
        [word, meaning] = ['Good for office work', 'Responds at once, but moving pictures need more than this connection gets through.'];
    } else if (q.rtt < 120) {
        [word, meaning] = ['Usable', 'Typing and the pointer respond with a slight delay.'];
    } else {
        [word, meaning] = ['Slow', 'Typing and the pointer respond late. A wired connection, or one closer to the server, helps.'];
    }
    let rtt = ms(q.rtt);
    if (q.rtt_low !== undefined && q.rtt > q.rtt_low * 1.5 + 2) rtt += ` (lately as low as ${ms(q.rtt_low)})`;
    const lines = [`Round trip: ${rtt}`];
    if (q.throughput !== undefined) lines.push(`Throughput: ${q.more ? 'more than' : 'about'} ${rate(q.throughput)}`);
    if (q.sending !== undefined) lines.push(`Sending now: ${rate(q.sending)}`);
    if (q.picture) lines.push(`Picture quality: ${q.picture}`);
    return { word, meaning, lines };
}

// Makes noVNC ask for the quality message and hand it to `onQuality`
// (text). `others`: the same for more Entanglement messages, by operation:
// the pseudo-encoding that asks for them, and what takes their third byte
// and data. No others are asked for, so none come.
export function install(RFB, onQuality, others = {}) {
    const asked = [ENCODING, ...Object.values(others).map((o) => o.encoding)];
    const ask = RFB.messages.clientEncodings;
    RFB.messages.clientEncodings = (sock, encodings) => ask(sock, [...encodings.filter((e) => !asked.includes(e)), ...asked]);
    const normal = RFB.prototype._normalMsg;
    RFB.prototype._normalMsg = function () {
        const sock = this._sock;
        if (this._FBU.rects !== 0 || sock.rQpeek8() !== MSG_ENT) {
            return normal.call(this);
        }
        if (sock.rQwait('Entanglement message', 8)) return false;
        sock.rQskipBytes(1);
        const op = sock.rQshift8();
        const kind = sock.rQshift8();
        sock.rQskipBytes(1);
        const other = others[op];
        if (op !== QUALITY && !other) {
            return this._fail(`Unexpected Entanglement message (${op})`);
        }
        const length = sock.rQshift32();
        if (length > (other ? 1 << 20 : 4096)) {
            return this._fail('An Entanglement message is too large');
        }
        if (sock.rQwait('Entanglement message', length, 8)) return false;
        // (A copy: noVNC may reuse its buffer.)
        const data = length ? sock.rQshiftBytes(length).slice() : new Uint8Array(0);
        if (other) {
            other.handle(kind, data);
        } else {
            onQuality(new TextDecoder().decode(data));
        }
        return true;
    };
}
