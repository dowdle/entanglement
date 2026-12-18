// Formatted text and pictures on the clipboard, between the session and the
// browser's computer: the same messages the client uses ("Ent" 7, described
// in server/src/clipboard.rs). Nothing here touches the page; see
// entanglement.js for that.
// SPDX-License-Identifier: GPL-3.0-or-later

export const ENCODING = -0x456e7407;
export const TO_VIEWER = 10;
const FROM_VIEWER = 7;
const [HELLO, OFFER, REQUEST, DATA, END, TAKEN, CANCEL] = [0, 1, 2, 3, 4, 5, 6];
export const TEXT = 1;
export const HTML = 2;
export const PNG = 4;
export const TYPES = new Map([[TEXT, 'text/plain'], [HTML, 'text/html'], [PNG, 'image/png']]);
export const limit = (format) => (format === PNG ? 50 : 10) * 1024 * 1024;

const PIECE = 16 * 1024;
// How much may be on its way: what the connection carries in 0.2 s, within
// these limits.
const LEAST = 64 * 1024;
const MOST = 1024 * 1024;
const PATIENCE = 30000;

export class Peer {
    // `send` takes a whole message. `on`: hello(), offer(number, formats).
    constructor(send, on, patience = PATIENCE) {
        this.sendMessage = send;
        this.on = on;
        this.patience = patience;
        this.next = 1;
        // The session's last offer.
        this.latest = 0;
        this.closed = false;
        // What this side asked for, and what the other side did.
        this.coming = new Map();
        this.going = new Map();
        // What was copied here: its number, and its formats' bytes.
        this.copy = { number: 0, data: new Map() };
    }

    message(kind, numbers, bytes = new Uint8Array(0)) {
        if (this.closed) return;
        const m = new Uint8Array(8 + numbers.length * 4 + bytes.length);
        const v = new DataView(m.buffer);
        m.set([230, FROM_VIEWER, kind, 0]);
        v.setUint32(4, m.length - 8);
        numbers.forEach((n, i) => v.setUint32(8 + i * 4, n));
        m.set(bytes, 8 + numbers.length * 4);
        this.sendMessage(m);
    }

    // Something was copied here: `data` maps formats to bytes. The session
    // asks for them when it wants them.
    offer(data) {
        const fine = new Map([...data].filter(([f, d]) => d.length <= limit(f)));
        if (!fine.size) return false;
        this.copy = { number: this.copy.number + 1, data: fine };
        this.message(OFFER, [this.copy.number], Uint8Array.of([...fine.keys()].reduce((a, f) => a | f, 0)));
        return true;
    }

    received(kind, data) {
        const v = new DataView(data.buffer, data.byteOffset, data.byteLength);
        if (kind === HELLO) return this.on.hello();
        if (data.length < 4) return undefined;
        const n = v.getUint32(0);
        const c = this.coming.get(n);
        const g = this.going.get(n);
        if (kind === OFFER && data.length >= 5) {
            this.latest = n;
            this.on.offer(n, data[4] & (TEXT | HTML | PNG));
        } else if (kind === REQUEST && data.length >= 9) {
            this.serve(n, v.getUint32(4), data[8]);
        } else if (kind === DATA && c) {
            c.piece(data.slice(4));
        } else if (kind === END && c) {
            c.end(data[4] === 1);
        } else if (kind === TAKEN && g && data.length >= 8) {
            g.taken = Math.max(g.taken, v.getUint32(4));
            g.moved();
        } else if (kind === CANCEL && g) {
            this.going.delete(n);
            g.moved();
        }
        return undefined;
    }

    // Fetches a format of the session's offer: its bytes, or null.
    fetch(offer, format) {
        return new Promise((resolve) => {
            if (this.closed) {
                resolve(null);
                return;
            }
            const n = this.next++;
            const pieces = [];
            let size = 0;
            let timer;
            const done = (all, cancel) => {
                clearTimeout(timer);
                this.coming.delete(n);
                if (cancel) this.message(CANCEL, [n]);
                resolve(all);
            };
            const wait = () => {
                clearTimeout(timer);
                timer = setTimeout(() => done(null, true), this.patience);
            };
            this.coming.set(n, {
                offer,
                piece: (d) => {
                    size += d.length;
                    if (size > limit(format)) {
                        done(null, true);
                        return;
                    }
                    pieces.push(d);
                    this.message(TAKEN, [n, size]);
                    wait();
                },
                end: (whole) => {
                    if (!whole) {
                        done(null, false);
                        return;
                    }
                    const all = new Uint8Array(size);
                    let at = 0;
                    for (const p of pieces) {
                        all.set(p, at);
                        at += p.length;
                    }
                    done(all, false);
                },
                cancel: () => done(null, true),
            });
            wait();
            this.message(REQUEST, [n, offer], Uint8Array.of(format));
        });
    }

    // Stops fetching what is not of this offer: something newer was copied.
    only(offer) {
        for (const c of [...this.coming.values()]) {
            if (c.offer !== offer) c.cancel();
        }
    }

    async serve(n, offer, format) {
        const data = offer === this.copy.number ? this.copy.data.get(format) : undefined;
        if (!data || this.going.has(n) || this.going.size >= 16) {
            this.message(END, [n], Uint8Array.of(0));
            return;
        }
        const g = { taken: 0, moved: () => {} };
        this.going.set(n, g);
        let room = LEAST;
        let since = [performance.now(), 0];
        let sent = 0;
        while (sent < data.length) {
            const size = Math.min(PIECE, data.length - sent);
            while (this.going.has(n) && sent + size > g.taken + room) {
                let timer;
                const before = g.taken;
                await new Promise((resolve) => {
                    g.moved = resolve;
                    timer = setTimeout(resolve, this.patience);
                });
                clearTimeout(timer);
                if (g.taken === before) this.going.delete(n);
            }
            if (!this.going.has(n)) return;
            const time = (performance.now() - since[0]) / 1000;
            if (time >= 0.05 && g.taken > since[1]) {
                room = Math.min(MOST, Math.max(LEAST, (g.taken - since[1]) / time * 0.2));
                since = [performance.now(), g.taken];
            }
            this.message(DATA, [n], data.subarray(sent, sent + size));
            sent += size;
        }
        this.going.delete(n);
        this.message(END, [n], Uint8Array.of(1));
    }

    close() {
        this.closed = true;
        for (const c of [...this.coming.values()]) c.cancel();
        const going = [...this.going.values()];
        this.going.clear();
        going.forEach((g) => g.moved());
    }
}
