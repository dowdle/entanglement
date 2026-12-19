// Entanglement web access: the login, then the desktop through noVNC.
// SPDX-License-Identifier: GPL-3.0-or-later

import RFB from './novnc/core/rfb.js';
import Sound, { audioContext } from './sound.js';
import H264Decoder, { ENCODING as H264, install as installH264, supported as h264Supported, want as wantH264 } from './h264.js';
import { ENCODING as ENT_CLIPBOARD, HTML, PNG, Peer, TEXT, TO_VIEWER, TYPES } from './clipboard.js';
import { describe as describeQuality, install as installQuality, parse as parseQuality } from './quality.js';

const $ = (id) => document.getElementById(id);
let ws = null;
let rfb = null;
let loggingOut = false;
let lastError = '';
let sound = null;
// Moving pictures as H.264, where the browser decodes it (see h264.js) and
// the menu's switch is on.
let h264 = false;
let videoOn = localStorage.getItem('entanglement.video') !== 'false';
installH264(RFB);
wantH264(false);
h264Supported().then((ok) => {
    h264 = ok;
    $('video').hidden = !ok;
    changeVideo();
});
// Tells the server whether to send H.264 from now on, and has it send the
// whole screen again.
function changeVideo() {
    wantH264(h264 && videoOn);
    if (rfb?._rfbConnectionState === 'connected') {
        rfb._sendEncodings();
        RFB.messages.fbUpdateRequest(rfb._sock, false, 0, 0, rfb._fbWidth, rfb._fbHeight);
    }
}
function h264Broken() {
    h264 = false;
    $('video').hidden = true;
    changeVideo();
}
// The connection's quality, as the server says it (in the menu).
installQuality(RFB, (text) => {
    const q = describeQuality(parseQuality(text));
    $('quality').hidden = false;
    $('quality-word').textContent = q.word;
    $('quality-meaning').textContent = q.meaning;
    $('quality-figures').textContent = q.lines.join('\n');
}, { [TO_VIEWER]: { encoding: ENT_CLIPBOARD, handle: (kind, data) => peer?.received(kind, data) } });
// The picture quality: noVNC sends it as the standard quality level
// (6 automatic, 9 best, 7 balanced, 2 less data); the server follows it
// at once.
let pictureLevel = ['6', '9', '7', '2'].includes(localStorage.getItem('entanglement.picture')) ? localStorage.getItem('entanglement.picture') : '6';
$('picture').value = pictureLevel;
$('picture').addEventListener('change', () => {
    pictureLevel = $('picture').value;
    localStorage.setItem('entanglement.picture', pictureLevel);
    if (rfb) rfb.qualityLevel = Number(pictureLevel);
});
let soundOn = localStorage.getItem('entanglement.sound') !== 'false';
let micAllowed = localStorage.getItem('entanglement.microphone') === 'true';
// For tests and troubleshooting (from the browser's console).
window.entanglement = { get sound() { return sound; }, get h264() { return h264; }, get rfb() { return rfb; }, get every() { return every; } };
// What this computer's clipboard had last, as far as the page knows: its
// text, and its picture's checksum.
let lastClip = '';
let lastPicture = '';
// Formatted text and pictures, with sessions that take them (`every`);
// otherwise noVNC's clipboard, which is text.
let peer = null;
let every = false;
// What the session copied and this browser has not let us put on the
// computer's clipboard: formats to bytes; and whether the next key or
// click may do it.
let untaken = null;
let retry = false;

$('host').textContent = location.hostname;
$('user').value = localStorage.getItem('entanglement.user') || '';
$('desktop').value = localStorage.getItem('entanglement.desktop') || '';
// A remembered choice this server no longer offers (Plasma on EL9).
if ($('desktop').selectedIndex < 0) $('desktop').value = '';
($('user').value ? $('password') : $('user')).focus();

// Supported systems, and the desktops this server offers (/supported.json).
function element(tag, text, cls) {
    const e = document.createElement(tag);
    if (text !== undefined) e.textContent = text;
    if (cls) e.className = cls;
    return e;
}

async function showSupported() {
    const body = $('supported-body');
    $('supported').showModal();
    try {
        const r = await fetch('supported.json', { cache: 'no-store' });
        if (!r.ok) throw new Error(r.status);
        const info = await r.json();
        const parts = [element('h3', `This server (${location.hostname}) offers`)];
        const ul = element('ul');
        for (const d of info.desktops) {
            const li = element('li');
            li.append(element('strong', d.title), `: ${d.usable ? 'yes' : 'no'}`);
            if (d.note) li.append(element('div', d.note, 'muted'));
            ul.append(li);
        }
        parts.push(ul);
        for (const list of info.supported) {
            parts.push(element('h3', list.title));
            const items = element('ul');
            for (const [name, details] of list.items) {
                const li = element('li');
                li.append(element('strong', name));
                if (details) li.append(`: ${details}`);
                items.append(li);
            }
            parts.push(items);
        }
        body.replaceChildren(...parts);
    } catch (e) {
        body.replaceChildren(element('p', `The list could not be loaded (${e.message}).`));
    }
}
$('show-supported').addEventListener('click', showSupported);
$('close-supported').addEventListener('click', () => $('supported').close());

// What the browser tells about itself, for the server's connection records
// (kept only if the administrator turned them on).
function aboutBrowser() {
    const ua = navigator.userAgent;
    const m = (re) => ua.match(re);
    let browser = '';
    let r;
    if ((r = m(/Edg\/(\d+)/))) browser = `Edge ${r[1]}`;
    else if ((r = m(/Firefox\/(\d+)/))) browser = `Firefox ${r[1]}`;
    else if ((r = m(/(?:Chrome|Chromium)\/(\d+)/))) browser = `Chrome ${r[1]}`;
    else if ((r = m(/Version\/(\d+)[.\d]* .*Safari/))) browser = `Safari ${r[1]}`;
    const os = /Windows/.test(ua) ? 'Windows' : /iPhone|iPad/.test(ua) ? 'iOS' : /Mac OS X/.test(ua) ? 'macOS'
        : /Android/.test(ua) ? 'Android' : /CrOS/.test(ua) ? 'ChromeOS' : /Linux/.test(ua) ? 'Linux' : '';
    return {
        browser,
        os,
        screen: `${screen.width}x${screen.height}`,
        pixel_ratio: String(Math.round(window.devicePixelRatio * 100) / 100),
        language: navigator.language || '',
        time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone || '',
        h264: h264 ? 'yes' : 'no',
        microphone: navigator.mediaDevices?.getUserMedia ? 'yes' : 'no',
    };
}

function status(text, error = false) {
    $('status').textContent = text;
    $('status').classList.toggle('error', error);
}

function busy(on) {
    for (const id of ['user', 'password', 'desktop', 'connect']) {
        $(id).disabled = on;
    }
}

function showLogin(message, error) {
    sound?.close();
    sound = null;
    rfb = null;
    ws = null;
    $('screen').hidden = true;
    $('screen').replaceChildren();
    $('bar').hidden = true;
    $('menu').hidden = true;
    $('quality').hidden = true;
    $('question').hidden = true;
    $('form').hidden = false;
    $('login').hidden = false;
    document.title = 'Entanglement';
    busy(false);
    status(message, error);
    $('password').focus();
}

$('form').addEventListener('submit', (e) => {
    e.preventDefault();
    const user = $('user').value.trim();
    localStorage.setItem('entanglement.user', user);
    localStorage.setItem('entanglement.desktop', $('desktop').value);
    busy(true);
    status('Connecting…');
    // Now, while the user clicks: browsers allow sound only then.
    audioContext();
    lastError = '';
    loggingOut = false;
    ws = new WebSocket(`wss://${location.host}/connect`);
    ws.onopen = () => {
        ws.send(JSON.stringify({
            type: 'login',
            user,
            password: $('password').value,
            desktop: $('desktop').value,
            width: Math.round(window.innerWidth),
            height: Math.round(window.innerHeight),
            client: aboutBrowser(),
        }));
        $('password').value = '';
    };
    ws.onmessage = (e) => {
        if (typeof e.data !== 'string') {
            return;
        }
        const m = JSON.parse(e.data);
        if (m.type === 'status') {
            status(m.text);
        } else if (m.type === 'ask') {
            ask(m.prompt);
        } else if (m.type === 'error') {
            lastError = m.text;
        } else if (m.type === 'ready') {
            start();
            if (m.sound) {
                sound = new Sound();
                sound.onMicChange = (on) => { $('mic-state').hidden = !on; };
                sound.connect(m.sound, soundOn, micAllowed).catch((err) => console.warn('sound:', err));
            }
        }
    };
    ws.onclose = () => showLogin(lastError || 'The connection closed.', true);
});

// ssh asks something besides the password (a one-time code, say).
function ask(prompt) {
    $('prompt').textContent = prompt;
    $('answer').value = '';
    $('form').hidden = true;
    $('question').hidden = false;
    $('answer').focus();
}

function answer(text) {
    ws?.send(JSON.stringify(text === null ? { type: 'answer', cancel: true } : { type: 'answer', text }));
    $('question').hidden = true;
    $('form').hidden = false;
    status('Logging in…');
}

$('question').addEventListener('submit', (e) => {
    e.preventDefault();
    answer($('answer').value);
});
$('cancel').addEventListener('click', () => answer(null));

// The session is there: noVNC takes the WebSocket.
function start() {
    $('login').hidden = true;
    $('screen').hidden = false;
    $('bar').hidden = false;
    rfb = new RFB($('screen'), ws, {});
    every = false;
    const socket = ws;
    peer = new Peer((m) => {
        // Between noVNC's own messages.
        if (socket.readyState === WebSocket.OPEN) {
            rfb?._sock.flush();
            socket.send(m);
        }
    }, { hello: () => { every = true; }, offer: sessionCopied });
    rfb._decoders[H264] = new H264Decoder(h264Broken);
    rfb.resizeSession = true;
    rfb.qualityLevel = Number(pictureLevel);
    rfb.scaleViewport = false;
    rfb.clipViewport = false;
    rfb.focusOnClick = true;
    rfb.addEventListener('connect', () => rfb?.focus());
    rfb.addEventListener('desktopname', (e) => { document.title = e.detail.name; });
    rfb.addEventListener('disconnect', (e) => {
        peer?.close();
        offerToTake(null);
        if (loggingOut) {
            showLogin('You have logged out.');
        } else if (e.detail.clean) {
            showLogin('Disconnected. Your session goes on: log in again to continue.');
        } else {
            showLogin('The connection broke. Your session goes on: log in again to continue.', true);
        }
    });
    rfb.addEventListener('clipboard', (e) => {
        lastClip = e.detail.text;
        $('clipboard').value = lastClip;
        navigator.clipboard?.writeText(lastClip).catch(() => {});
    });
    ws.send(JSON.stringify({ type: 'start' }));
}

// This browser's clipboard goes to the session when the page is back in
// front, where the browser lets pages read it without asking each time
// (Chromium-based ones, once allowed). Elsewhere, the menu's clipboard.
async function readClipboard() {
    if (!rfb || !navigator.clipboard?.readText || !navigator.permissions) {
        return;
    }
    try {
        const p = await navigator.permissions.query({ name: 'clipboard-read' });
        if (p.state === 'denied') {
            return;
        }
        if (every && navigator.clipboard.read) {
            const data = new Map();
            for (const item of await navigator.clipboard.read()) {
                for (const [format, type] of TYPES) {
                    if (item.types.includes(type) && !data.has(format)) data.set(format, await item.getType(type));
                }
            }
            // Nothing new here: then what the session copied meanwhile.
            if (!(await sendCopied(data))) take();
            return;
        }
        const text = await navigator.clipboard.readText();
        if (text && text !== lastClip) {
            lastClip = text;
            rfb.clipboardPasteFrom(text);
        }
    } catch {
        // Not offered by this browser.
    }
}
window.addEventListener('focus', readClipboard);

const bytesOf = async (blob) => new Uint8Array(await blob.arrayBuffer());

// A picture as PNG, and its pixels' checksum: browsers pack a picture anew,
// so its bytes do not tell whether it is the one this page put there.
async function asPicture(blob) {
    const bitmap = await createImageBitmap(blob);
    const c = document.createElement('canvas');
    [c.width, c.height] = [bitmap.width, bitmap.height];
    const ctx = c.getContext('2d', { willReadFrequently: true });
    ctx.drawImage(bitmap, 0, 0);
    bitmap.close();
    const sum = await crypto.subtle.digest('SHA-256', ctx.getImageData(0, 0, c.width, c.height).data);
    const png = blob.type === 'image/png' ? blob : await new Promise((resolve) => c.toBlob(resolve, 'image/png'));
    return { png, sum: `${c.width}x${c.height} ${[...new Uint8Array(sum)].join()}` };
}

// Offers the session what was copied on this computer (formats to blobs),
// unless it is what the session had last. `asked`: the user pasted it here.
async function sendCopied(blobs, asked = false) {
    const data = new Map();
    const text = blobs.has(TEXT) ? await blobs.get(TEXT).text() : '';
    let news = asked;
    if (text) {
        data.set(TEXT, new TextEncoder().encode(text));
        news ||= text !== lastClip;
    }
    if (blobs.has(HTML)) data.set(HTML, await bytesOf(blobs.get(HTML)));
    let sum = '';
    if (blobs.has(PNG)) {
        const picture = await asPicture(blobs.get(PNG));
        sum = picture.sum;
        data.set(PNG, await bytesOf(picture.png));
        news ||= sum !== lastPicture;
    }
    if (!data.size || !news || !peer) return false;
    if (!peer.offer(data)) return false;
    [lastClip, lastPicture] = [text, sum];
    $('clipboard').value = text;
    offerToTake(null);
    return true;
}

function note(text) {
    $('clipboard-note').textContent = text;
    $('clipboard-note').hidden = !text;
}

// Shows (or hides) the menu's button for what this browser did not let the
// page put on the clipboard.
function offerToTake(data) {
    untaken = data;
    retry = Boolean(data) && document.hasFocus();
    $('take-clipboard').hidden = !data;
    const what = data?.has(PNG) ? 'a picture' : 'formatted text';
    note(data ? `The session copied ${what}.` : '');
}

// The session copied something. Its formats are fetched at once, and the
// browser is given them as they come: it lets a page do that only shortly
// after a key or a click (Firefox), or with the page in front (Chromium).
async function sessionCopied(offer, formats) {
    peer.only(offer);
    offerToTake(null);
    if (!formats) return;
    const asked = [...TYPES.keys()].filter((f) => formats & f).map((f) => [f, peer.fetch(offer, f)]);
    const blobs = asked.map(([f, p]) => [f, p.then(async (d) => {
        if (!d) throw new Error('the session did not give it');
        const b = new Blob([d], { type: TYPES.get(f) });
        // (With a broken picture, Chromium keeps the rest for the next copy.)
        if (f === PNG) (await createImageBitmap(b)).close();
        return b;
    })]);
    blobs.forEach(([, b]) => b.catch(() => {}));
    const written = write(blobs);
    const data = new Map();
    for (const [f, p] of asked) {
        const d = await p;
        if (d) data.set(f, d);
    }
    if (offer !== peer.latest || !data.size) return;
    $('clipboard').value = data.has(TEXT) ? new TextDecoder().decode(data.get(TEXT)) : '';
    if (await written) {
        await nowHere(data);
    } else if (offer === peer.latest) {
        offerToTake(data);
    }
}

// This computer's clipboard has what the session copied.
async function nowHere(data) {
    const picture = data.has(PNG) ? new Blob([data.get(PNG)], { type: 'image/png' }) : null;
    lastPicture = picture ? await asPicture(picture).then((p) => p.sum, () => '') : '';
    lastClip = data.has(TEXT) ? new TextDecoder().decode(data.get(TEXT)) : '';
}

// Puts formats (with promises of blobs) on this computer's clipboard.
async function write(blobs) {
    try {
        await navigator.clipboard.write([new ClipboardItem(Object.fromEntries(blobs.map(([f, b]) => [TYPES.get(f), b])))]);
        return true;
    } catch (err) {
        console.info('clipboard:', err);
        return false;
    }
}

// `clicked`: with the menu's button, so say it if that does not work.
let taking = false;
async function take(clicked = false) {
    const data = untaken;
    if (!data || taking) return;
    taking = true;
    const ok = await write([...data].map(([f, d]) => [f, new Blob([d], { type: TYPES.get(f) })]));
    taking = false;
    if (ok) {
        if (untaken === data) {
            offerToTake(null);
            note('Copied to this computer.');
        }
        await nowHere(data);
    } else if (untaken === data && clicked) {
        note('The browser does not let this page use the clipboard.');
    }
}
// The next key or click in the session, as long as the page stays in
// front: later, something else may have been copied on this computer.
// (Not every key counts for the browser: Shift alone does not in Firefox.)
for (const e of ['keydown', 'pointerup']) {
    window.addEventListener(e, () => { if (retry && (navigator.userActivation?.isActive ?? true)) take(); }, true);
}
window.addEventListener('blur', () => { retry = false; });
$('take-clipboard').addEventListener('click', () => take(true));

// Pictures and formatted text pasted into the menu's box go to the session.
$('clipboard').addEventListener('paste', (e) => {
    const items = [...(e.clipboardData?.items ?? [])];
    const picture = items.find((i) => i.kind === 'file' && i.type.startsWith('image/'));
    const text = e.clipboardData.getData('text/plain');
    const html = e.clipboardData.getData('text/html');
    if (!picture && !(text && html)) return;
    if (!every) {
        if (picture) note('This session takes only text.');
        return;
    }
    e.preventDefault();
    const blobs = new Map();
    if (text) blobs.set(TEXT, new Blob([text]));
    if (html) blobs.set(HTML, new Blob([html]));
    if (picture) blobs.set(PNG, picture.getAsFile());
    note('Sending…');
    sendCopied(blobs, true).then(
        (ok) => note(ok ? `${picture ? 'The picture' : 'The text'} is on the session's clipboard: paste it there.` : 'That cannot be sent (too large?).'),
        () => note('The browser cannot read that picture.'),
    );
});

function toggleMenu(open) {
    $('menu').hidden = !open;
    $('menu-button').setAttribute('aria-expanded', String(open));
    if (!open) {
        rfb?.focus();
    }
}
$('menu-button').addEventListener('click', () => toggleMenu($('menu').hidden));
$('screen').addEventListener('pointerdown', () => toggleMenu(false));

$('fullscreen').addEventListener('click', () => {
    if (document.fullscreenElement) {
        document.exitFullscreen();
    } else {
        document.documentElement.requestFullscreen().catch(() => {});
    }
    toggleMenu(false);
});
function showToggles() {
    $('sound').setAttribute('aria-checked', String(soundOn));
    $('microphone').setAttribute('aria-checked', String(micAllowed));
}
showToggles();
$('video').setAttribute('aria-checked', String(videoOn));
$('video').addEventListener('click', () => {
    videoOn = !videoOn;
    localStorage.setItem('entanglement.video', String(videoOn));
    $('video').setAttribute('aria-checked', String(videoOn));
    changeVideo();
});
$('sound').addEventListener('click', () => {
    soundOn = !soundOn;
    localStorage.setItem('entanglement.sound', String(soundOn));
    sound?.setOn(soundOn);
    showToggles();
});
$('microphone').addEventListener('click', () => {
    micAllowed = !micAllowed;
    localStorage.setItem('entanglement.microphone', String(micAllowed));
    sound?.setMicAllowed(micAllowed);
    showToggles();
});
$('ctrl-alt-del').addEventListener('click', () => {
    rfb?.sendCtrlAltDel();
    toggleMenu(false);
});
$('send-clipboard').addEventListener('click', () => {
    const text = $('clipboard').value;
    if (every) {
        offerToTake(null);
        peer.offer(new Map([[TEXT, new TextEncoder().encode(text)]]));
    } else {
        lastClip = text;
        rfb?.clipboardPasteFrom(text);
    }
    toggleMenu(false);
});
$('disconnect').addEventListener('click', () => rfb?.disconnect());
$('logout').addEventListener('click', () => {
    if (confirm('Log out of the session? Applications in it are closed, and unsaved work is lost.')) {
        loggingOut = true;
        ws?.send(JSON.stringify({ type: 'logout' }));
        toggleMenu(false);
    }
});

// Everything is in place: people can log in.
$('connect').disabled = false;
