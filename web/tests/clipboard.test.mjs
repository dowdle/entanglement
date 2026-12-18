// node --test web/tests/
// SPDX-License-Identifier: GPL-3.0-or-later
import test from 'node:test';
import assert from 'node:assert/strict';
import { HTML, PNG, Peer, TEXT, limit } from '../assets/clipboard.js';

// Two sides that talk to each other, each message taking `ms` on its way.
function pair(ms = 0, patience = 2000) {
    const p = {};
    const log = { onWay: 0, most: 0 };
    const to = (name) => (m) => {
        assert.deepEqual([m[0], m[1]], [230, 7]);
        assert.equal(new DataView(m.buffer).getUint32(4), m.length - 8);
        if (m[2] === 3) log.most = Math.max(log.most, log.onWay += m.length - 12);
        if (m[2] === 5 || m[2] === 4) log.onWay = m[2] === 4 ? log.onWay : Math.max(0, log.onWay - 16384);
        setTimeout(() => p[name].received(m[2], m.subarray(8)), ms);
    };
    const offers = [];
    p.a = new Peer(to('b'), { hello() {}, offer() {} }, patience);
    p.b = new Peer(to('a'), { hello() {}, offer: (n, f) => offers.push([n, f]) }, patience);
    return { ...p, offers, log };
}
const soon = (ms = 20) => new Promise((r) => setTimeout(r, ms));
const bytes = (n) => Uint8Array.from({ length: n }, (_, i) => (i * 7) >> 3);

test('a picture comes whole, with little on its way', async () => {
    const { a, b, offers, log } = pair(1);
    const picture = bytes(700001);
    a.offer(new Map([[PNG, picture], [HTML, bytes(5)]]));
    await soon();
    assert.deepEqual(offers, [[1, PNG | HTML]]);
    assert.deepEqual(await b.fetch(1, PNG), picture);
    assert.ok(log.most <= 1024 * 1024 && log.most > 16384, String(log.most));
    assert.equal(a.going.size + b.coming.size, 0);
});

test('empty, missing, and older copies', async () => {
    const { a, b } = pair();
    a.offer(new Map([[TEXT, bytes(0)]]));
    assert.deepEqual(await b.fetch(1, TEXT), bytes(0));
    assert.equal(await b.fetch(1, PNG), null);
    a.offer(new Map([[TEXT, bytes(3)]]));
    assert.equal(await b.fetch(1, TEXT), null);
    assert.deepEqual(await b.fetch(2, TEXT), bytes(3));
    assert.equal(a.offer(new Map([[TEXT, { length: limit(TEXT) + 1 }]])), false);
});

test('a newer offer, closing, and nobody answering', async () => {
    const { a, b } = pair(5);
    a.offer(new Map([[PNG, bytes(5000000)]]));
    const old = b.fetch(1, PNG);
    await soon();
    b.only(2);
    assert.equal(await old, null);
    await soon(40);
    assert.equal(a.going.size, 0);
    const cut = b.fetch(1, PNG);
    b.close();
    assert.equal(await cut, null);
    assert.equal(await b.fetch(1, PNG), null);
    const alone = new Peer(() => {}, {}, 50);
    assert.equal(await alone.fetch(1, TEXT), null);
    alone.offer(new Map([[PNG, bytes(200000)]]));
    await alone.serve(9, 1, PNG);
    assert.equal(alone.going.size, 0);
});

test('nonsense is harmless', () => {
    const p = new Peer(() => {}, { hello() {}, offer() {} });
    for (let kind = 0; kind < 256; kind++) {
        for (let n = 0; n < 12; n++) p.received(kind, new Uint8Array(n).fill(255));
    }
    assert.equal(p.going.size, 0);
});
