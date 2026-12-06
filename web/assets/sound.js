// Entanglement web access: the session's sound and the microphone, over
// their own WebSocket (/sound). Opus where the browser has WebCodecs,
// 16-bit PCM elsewhere.
// SPDX-License-Identifier: GPL-3.0-or-later

const RATE = 48000;
const OPUS_OUT = { codec: 'opus', sampleRate: RATE, numberOfChannels: 2 };
const OPUS_IN = { codec: 'opus', sampleRate: RATE, numberOfChannels: 1, bitrate: 32000 };
// Microphone pieces sent as PCM: 20 ms.
const MIC_PIECE = RATE / 50;

async function opusWorks() {
    try {
        return typeof AudioDecoder !== 'undefined' && typeof AudioEncoder !== 'undefined'
            && (await AudioDecoder.isConfigSupported(OPUS_OUT)).supported
            && (await AudioEncoder.isConfigSupported(OPUS_IN)).supported;
    } catch {
        return false;
    }
}

// The page's one AudioContext, made while the user clicks (browsers start
// sound only then), and its worklets.
let context = null;
let worklets = null;
export function audioContext() {
    if (!context) {
        context = new AudioContext({ sampleRate: RATE, latencyHint: 'interactive' });
        worklets = context.audioWorklet.addModule('audio-worklet.js');
    }
    context.resume().catch(() => {});
    return context;
}

export default class Sound {
    constructor() {
        this.ctx = audioContext();
        this.ws = null;
        this.player = null;
        this.on = true;
        this.micAllowed = false;
        this.micWanted = false;
        this.mic = null; // {stream, source, node, encoder}
        this.onMicChange = () => {};
        // For tests and troubleshooting: what has arrived and been sent.
        this.stats = { codec: '', packets: 0, frames: 0, peak: 0, micPieces: 0 };
    }

    // Connects with the login's ticket.
    async connect(ticket, on, micAllowed) {
        this.on = on;
        this.micAllowed = micAllowed;
        this.opus = await opusWorks();
        this.stats.codec = this.opus ? 'opus' : 'pcm';
        await worklets;
        this.player = new AudioWorkletNode(this.ctx, 'entanglement-player', { outputChannelCount: [2] });
        this.player.connect(this.ctx.destination);
        if (this.opus) {
            this.timestamp = 0;
            this.decoder = new AudioDecoder({
                output: (d) => this.play(d),
                error: (e) => console.warn('sound:', e),
            });
            this.decoder.configure(OPUS_OUT);
        }
        this.ws = new WebSocket(`wss://${location.host}/sound`);
        this.ws.binaryType = 'arraybuffer';
        this.ws.onopen = () => {
            this.ws.send(JSON.stringify({ type: 'hello', ticket, codec: this.opus ? 'opus' : 'pcm' }));
            if (!this.on) {
                this.ws.send(JSON.stringify({ type: 'sound', on: false }));
            }
        };
        this.ws.onmessage = (e) => this.message(e.data);
        this.ws.onclose = () => this.stopMic();
        this.ctx.resume().catch(() => {});
    }

    message(data) {
        if (typeof data === 'string') {
            const m = JSON.parse(data);
            if (m.type === 'mic') {
                this.micWanted = m.wanted;
                this.updateMic();
            }
            return;
        }
        this.stats.packets++;
        if (this.opus) {
            if (this.decoder.state !== 'configured') {
                return;
            }
            this.decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: this.timestamp, data }));
            this.timestamp += 20000;
        } else {
            const s = new Int16Array(data);
            const left = new Float32Array(s.length / 2);
            const right = new Float32Array(s.length / 2);
            for (let i = 0; i < left.length; i++) {
                left[i] = s[2 * i] / 32768;
                right[i] = s[2 * i + 1] / 32768;
            }
            this.count(left);
            this.player.port.postMessage({ left, right }, [left.buffer, right.buffer]);
        }
    }

    count(left) {
        this.stats.frames += left.length;
        for (const v of left) {
            this.stats.peak = Math.max(this.stats.peak, Math.abs(v));
        }
    }

    play(d) {
        const n = d.numberOfFrames;
        const left = new Float32Array(n);
        const right = new Float32Array(n);
        d.copyTo(left, { planeIndex: 0, format: 'f32-planar' });
        d.copyTo(right, { planeIndex: d.numberOfChannels > 1 ? 1 : 0, format: 'f32-planar' });
        d.close();
        this.count(left);
        this.player.port.postMessage({ left, right }, [left.buffer, right.buffer]);
    }

    setOn(on) {
        this.on = on;
        if (this.ws?.readyState === WebSocket.OPEN) {
            this.ws.send(JSON.stringify({ type: 'sound', on }));
        }
        if (on) {
            this.ctx.resume().catch(() => {});
        }
    }

    // The user lets the session use the microphone, or not. Asking the
    // browser now (while the user clicks) saves a question later.
    async setMicAllowed(allowed) {
        this.micAllowed = allowed;
        if (allowed && !this.micWanted) {
            try {
                const s = await navigator.mediaDevices.getUserMedia({ audio: true });
                s.getTracks().forEach((t) => t.stop());
            } catch (e) {
                console.warn('microphone:', e);
            }
        }
        this.updateMic();
    }

    async updateMic() {
        const on = this.micAllowed && this.micWanted;
        if (on && !this.mic) {
            this.mic = {};
            try {
                await this.startMic(this.mic);
            } catch (e) {
                console.warn('microphone:', e);
                this.stopMic();
            }
        } else if (!on) {
            this.stopMic();
        }
        this.onMicChange(!!this.mic);
    }

    async startMic(mic) {
        mic.stream = await navigator.mediaDevices.getUserMedia({
            audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
        });
        if (this.mic !== mic) {
            mic.stream.getTracks().forEach((t) => t.stop());
            return;
        }
        mic.source = this.ctx.createMediaStreamSource(mic.stream);
        mic.node = new AudioWorkletNode(this.ctx, 'entanglement-recorder', { numberOfInputs: 1, numberOfOutputs: 1 });
        // Silent, but part of the graph so that it runs.
        mic.mute = new GainNode(this.ctx, { gain: 0 });
        mic.source.connect(mic.node).connect(mic.mute).connect(this.ctx.destination);
        const send = (buf) => {
            this.stats.micPieces++;
            if (this.ws?.readyState === WebSocket.OPEN) {
                this.ws.send(buf);
            }
        };
        if (this.opus) {
            mic.encoder = new AudioEncoder({
                output: (chunk) => {
                    const b = new Uint8Array(chunk.byteLength);
                    chunk.copyTo(b);
                    send(b);
                },
                error: (e) => console.warn('microphone:', e),
            });
            mic.encoder.configure(OPUS_IN);
            let t = 0;
            mic.node.port.onmessage = (e) => {
                const data = e.data;
                mic.encoder.encode(new AudioData({
                    format: 'f32', sampleRate: RATE, numberOfFrames: data.length, numberOfChannels: 1, timestamp: t, data,
                }));
                t += Math.round(data.length * 1e6 / RATE);
            };
        } else {
            let piece = new Int16Array(MIC_PIECE);
            let n = 0;
            mic.node.port.onmessage = (e) => {
                for (const v of e.data) {
                    piece[n++] = Math.max(-32768, Math.min(32767, Math.round(v * 32768)));
                    if (n === MIC_PIECE) {
                        send(piece.buffer);
                        piece = new Int16Array(MIC_PIECE);
                        n = 0;
                    }
                }
            };
        }
    }

    stopMic() {
        const mic = this.mic;
        this.mic = null;
        if (!mic) {
            return;
        }
        mic.stream?.getTracks().forEach((t) => t.stop());
        mic.source?.disconnect();
        mic.node?.disconnect();
        mic.mute?.disconnect();
        if (mic.encoder && mic.encoder.state !== 'closed') {
            mic.encoder.close();
        }
        this.onMicChange(false);
    }

    close() {
        this.stopMic();
        this.ws?.close();
        this.ws = null;
        if (this.decoder && this.decoder.state !== 'closed') {
            this.decoder.close();
        }
        this.player?.disconnect();
        this.player = null;
    }
}
