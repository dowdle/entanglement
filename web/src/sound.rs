//! Sound for web logins: a second WebSocket, at /sound.
//!
//! When a login is ready, the page gets a ticket for it. With the ticket,
//! /sound opens a second VNC connection to the session through the login's
//! own ssh connection (no second password) that asks only for sound (QEMU's
//! audio extension) and the microphone (Entanglement's), and passes them
//! on:
//!
//! - to the page: `{"type":"mic","wanted":bool}` when an application in the
//!   session starts or stops recording, and the sound as binary messages:
//!   one Opus packet (20 ms, 48 kHz stereo) each, or 16-bit 48 kHz stereo
//!   PCM if the page asked for "pcm";
//! - from the page: `{"type":"hello","ticket":…,"codec":"opus"|"pcm"}`
//!   first, `{"type":"sound","on":bool}`, and the microphone as binary
//!   messages (Opus packets, or 16-bit 48 kHz mono PCM).
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::Ctx;

const ENC_ZRLE: i32 = 16;
const ENC_DESKTOP_SIZE: i32 = -223;
const ENC_QEMU_AUDIO: i32 = -259;
const ENC_ENT_MICROPHONE: i32 = -0x456e_7401;
const MSG_ENT: u8 = 230;

/// 48 kHz; Opus packets of 20 ms.
const RATE: u32 = 48000;
const PACKET_FRAMES: usize = 960;

/// What /sound needs from a login, while it lasts.
pub struct Ticket {
    pub user: String,
    pub control: PathBuf,
    /// Changes (or closes) when the login ends.
    pub ended: watch::Receiver<()>,
}

/// A ticket's name: 32 random bytes, in hex.
pub fn new_ticket_name() -> Result<String> {
    let mut b = [0u8; 32];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

async fn next_text<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<S>) -> Result<Option<Value>> {
    while let Some(m) = ws.next().await {
        match m? {
            Message::Text(t) => return Ok(Some(serde_json::from_str(&t)?)),
            Message::Close(_) => return Ok(None),
            _ => {}
        }
    }
    Ok(None)
}

pub async fn run<S>(mut ws: WebSocketStream<S>, ctx: Arc<Ctx>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Some(hello) = tokio::time::timeout(Duration::from_secs(10), next_text(&mut ws)).await?? else { return Ok(()) };
    let name = hello["ticket"].as_str().unwrap_or("");
    // Each ticket opens one sound connection.
    let Some(ticket) = ctx.tickets.lock().unwrap().remove(name).filter(|_| !name.is_empty()) else {
        bail!("sound: unknown ticket");
    };
    let opus = hello["codec"] == "opus";
    let mut ended = ticket.ended.clone();

    let mut c = crate::session::ssh(&ctx, &ticket.user, &ticket.control, None, &["entanglement-connect".into()])?;
    let mut child = c.spawn().context("cannot run ssh")?;
    let mut to_agent = child.stdin.take().unwrap();
    let mut from_agent = child.stdout.take().unwrap();
    handshake(&mut from_agent, &mut to_agent).await?;

    let (mut sink, mut source) = ws.split();
    let (tx, mut rx) = mpsc::channel::<Message>(64);

    let reading = to_page(&mut from_agent, &tx, opus);
    let sending = async {
        while let Some(m) = rx.recv().await {
            sink.send(m).await?;
        }
        anyhow::Ok(())
    };
    // The page → the session.
    let writing = async {
        let mut dec = if opus { Some(opus::Decoder::new(RATE, opus::Channels::Mono)?) } else { None };
        let mut pcm = vec![0i16; 5760];
        while let Some(m) = source.next().await {
            match m? {
                Message::Binary(d) => {
                    let data: Vec<u8> = match &mut dec {
                        Some(dec) => {
                            let n = dec.decode(&d, &mut pcm, false)?;
                            pcm[..n].iter().flat_map(|s| s.to_le_bytes()).collect()
                        }
                        None => d.to_vec(),
                    };
                    if data.is_empty() || data.len() > 1 << 16 {
                        continue;
                    }
                    let mut msg = vec![MSG_ENT, 0, 0, 0];
                    msg.extend_from_slice(&(data.len() as u32).to_be_bytes());
                    msg.extend_from_slice(&data);
                    to_agent.write_all(&msg).await?;
                }
                Message::Text(t) => {
                    let m: Value = serde_json::from_str(&t).unwrap_or_default();
                    if m["type"] == "sound" {
                        to_agent.write_all(&[255, 1, 0, if m["on"] == true { 0 } else { 1 }]).await?;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        anyhow::Ok(())
    };
    let r = tokio::select! {
        r = reading => r,
        r = sending => r,
        r = writing => r,
        _ = ended.changed() => Ok(()),
    };
    let _ = child.kill().await;
    r
}

/// The session's sound (and its wish for the microphone) → the page.
async fn to_page<R: AsyncRead + Unpin>(from_agent: &mut R, tx: &mpsc::Sender<Message>, opus: bool) -> Result<()> {
    let mut enc = if opus {
        let mut e = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio)?;
        e.set_bitrate(opus::Bitrate::Bits(128_000))?;
        Some(e)
    } else {
        None
    };
    // Samples waiting for a whole Opus packet.
    let mut pending: Vec<i16> = Vec::new();
    let mut packet = vec![0u8; 4000];
    loop {
        match read_message(from_agent).await? {
            FromAgent::Sound(data) => match &mut enc {
                Some(e) => {
                    pending.extend(data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
                    while pending.len() >= PACKET_FRAMES * 2 {
                        let n = e.encode(&pending[..PACKET_FRAMES * 2], &mut packet)?;
                        pending.drain(..PACKET_FRAMES * 2);
                        tx.send(Message::binary(packet[..n].to_vec())).await?;
                    }
                }
                None => tx.send(Message::binary(data)).await?,
            },
            FromAgent::SoundEnd => {
                // The rest, padded with silence.
                if let Some(e) = &mut enc
                    && !pending.is_empty()
                {
                    pending.resize(PACKET_FRAMES * 2, 0);
                    let n = e.encode(&pending, &mut packet)?;
                    pending.clear();
                    tx.send(Message::binary(packet[..n].to_vec())).await?;
                }
            }
            FromAgent::Mic(on) => tx.send(Message::text(json!({"type": "mic", "wanted": on}).to_string())).await?,
            FromAgent::Other => {}
        }
    }
}

/// The VNC handshake, then: sound in 16-bit 48 kHz stereo, on; one update
/// (it carries the offers of sound and microphone).
async fn handshake<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(r: &mut R, w: &mut W) -> Result<()> {
    let mut version = [0u8; 12];
    r.read_exact(&mut version).await.context("the session did not answer")?;
    if &version != b"RFB 003.008\n" {
        bail!("not a VNC server");
    }
    w.write_all(b"RFB 003.008\n").await?;
    let n = r.read_u8().await?;
    let mut types = vec![0u8; n as usize];
    r.read_exact(&mut types).await?;
    if !types.contains(&1) {
        bail!("the session wants a password");
    }
    w.write_all(&[1]).await?;
    if r.read_u32().await? != 0 {
        bail!("the session refused");
    }
    w.write_all(&[1]).await?; // shared
    let mut init = [0u8; 20];
    r.read_exact(&mut init).await?;
    let (width, height) = (u16::from_be_bytes([init[0], init[1]]), u16::from_be_bytes([init[2], init[3]]));
    let name_len = r.read_u32().await? as usize;
    let mut name = vec![0u8; name_len.min(1 << 16)];
    r.read_exact(&mut name).await?;

    let encodings = [ENC_ZRLE, ENC_DESKTOP_SIZE, ENC_QEMU_AUDIO, ENC_ENT_MICROPHONE];
    let mut m = vec![2, 0];
    m.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
    for e in encodings {
        m.extend_from_slice(&e.to_be_bytes());
    }
    // QEMU audio: format S16, 2 channels, 48 kHz; on.
    m.extend_from_slice(&[255, 1, 0, 2, 3, 2]);
    m.extend_from_slice(&RATE.to_be_bytes());
    m.extend_from_slice(&[255, 1, 0, 0]);
    // One update, which brings the offers (and a picture, skipped).
    m.extend_from_slice(&[3, 0, 0, 0, 0, 0]);
    m.extend_from_slice(&width.to_be_bytes());
    m.extend_from_slice(&height.to_be_bytes());
    w.write_all(&m).await?;
    w.flush().await?;
    Ok(())
}

enum FromAgent {
    Sound(Vec<u8>),
    SoundEnd,
    Mic(bool),
    Other,
}

async fn skip<R: AsyncRead + Unpin>(r: &mut R, n: u64) -> Result<()> {
    let copied = tokio::io::copy(&mut r.take(n), &mut tokio::io::sink()).await?;
    if copied != n {
        bail!("the session closed");
    }
    Ok(())
}

/// One message from the session, of those a sound-only viewer gets.
async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> Result<FromAgent> {
    match r.read_u8().await? {
        0 => {
            // A screen update: skipped, but for the offers.
            r.read_u8().await?;
            let rects = r.read_u16().await?;
            for _ in 0..rects {
                let mut head = [0u8; 12];
                r.read_exact(&mut head).await?;
                match i32::from_be_bytes(head[8..12].try_into().unwrap()) {
                    ENC_ZRLE => {
                        let len = r.read_u32().await?;
                        skip(r, len as u64).await?;
                    }
                    ENC_DESKTOP_SIZE | ENC_QEMU_AUDIO | ENC_ENT_MICROPHONE => {}
                    e => bail!("unexpected rectangle encoding {e}"),
                }
            }
            Ok(FromAgent::Other)
        }
        2 => Ok(FromAgent::Other),
        3 => {
            // The old cut text.
            let mut pad = [0u8; 3];
            r.read_exact(&mut pad).await?;
            let len = r.read_u32().await?;
            skip(r, len as u64).await?;
            Ok(FromAgent::Other)
        }
        255 => {
            if r.read_u8().await? != 1 {
                bail!("unknown QEMU message");
            }
            match r.read_u16().await? {
                0 => Ok(FromAgent::SoundEnd),
                1 => Ok(FromAgent::Other),
                2 => {
                    let len = r.read_u32().await? as usize;
                    if len > 1 << 20 {
                        bail!("too much sound at once");
                    }
                    let mut d = vec![0u8; len];
                    r.read_exact(&mut d).await?;
                    Ok(FromAgent::Sound(d))
                }
                op => bail!("unknown QEMU audio message {op}"),
            }
        }
        MSG_ENT => {
            let mut b = [0u8; 3];
            r.read_exact(&mut b).await?;
            match b[0] {
                0 => Ok(FromAgent::Mic(true)),
                1 => Ok(FromAgent::Mic(false)),
                op => bail!("unknown Entanglement message {op}"),
            }
        }
        t => bail!("unexpected message {t}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn messages() {
        let mut input: Vec<u8> = vec![0, 0, 0, 3];
        // ZRLE rectangle of 5 bytes, then the two offers.
        input.extend_from_slice(&[0, 0, 0, 0, 0, 10, 0, 10, 0, 0, 0, 16, 0, 0, 0, 5, 9, 9, 9, 9, 9]);
        input.extend_from_slice(&[0, 0, 0, 0, 0, 10, 0, 10]);
        input.extend_from_slice(&ENC_QEMU_AUDIO.to_be_bytes());
        input.extend_from_slice(&[0, 0, 0, 0, 0, 10, 0, 10]);
        input.extend_from_slice(&ENC_ENT_MICROPHONE.to_be_bytes());
        input.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 2, b'h', b'i']);
        input.extend_from_slice(&[255, 1, 0, 2, 0, 0, 0, 4, 1, 2, 3, 4]);
        input.extend_from_slice(&[255, 1, 0, 0]);
        input.extend_from_slice(&[MSG_ENT, 0, 0, 0]);
        let mut r: &[u8] = &input;
        assert!(matches!(read_message(&mut r).await.unwrap(), FromAgent::Other));
        assert!(matches!(read_message(&mut r).await.unwrap(), FromAgent::Other));
        assert!(matches!(read_message(&mut r).await.unwrap(), FromAgent::Sound(d) if d == [1, 2, 3, 4]));
        assert!(matches!(read_message(&mut r).await.unwrap(), FromAgent::SoundEnd));
        assert!(matches!(read_message(&mut r).await.unwrap(), FromAgent::Mic(true)));
        assert!(r.is_empty());
    }
}
