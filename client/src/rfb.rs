//! The viewer's side of VNC (RFB 3.8): the handshake, the messages the
//! client sends, and decoding screen updates (raw and ZRLE) into a frame
//! buffer of BGRA pixels, which GTK shows as it is.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::Read;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use flate2::{Decompress, FlushDecompress};

const ENC_RAW: i32 = 0;
const ENC_ZRLE: i32 = 16;
const ENC_OPEN_H264: i32 = 50;
/// Tight, for its JPEG rectangles only: moving pictures from a server
/// without H.264, or for a client without it (stage 10.4).
const ENC_TIGHT: i32 = 7;
const ENC_DESKTOP_SIZE: i32 = -223;
const ENC_EXT_DESKTOP_SIZE: i32 = -308;
const ENC_CURSOR_ALPHA: i32 = -314;
const ENC_QEMU_AUDIO: i32 = -259;
/// Entanglement's own: the client has a microphone.
const ENC_ENT_MICROPHONE: i32 = -0x456e_7401;
/// "Ent" 3: sound and the microphone as Opus.
const ENC_ENT_OPUS: i32 = -0x456e_7403;
/// "Ent" 4: the client tells its keyboard layout, once told it may.
const ENC_ENT_LAYOUT: i32 = -0x456e_7404;
const MSG_ENT: u8 = 230;
/// "Ent" 5: the client tells the session's scale (percent), once told it may.
const ENC_ENT_SCALE: i32 = -0x456e_7405;
/// "Ent" 2: this client shares folders.
const ENC_ENT_FILES: i32 = -0x456e_7402;
const ENC_EXT_CLIPBOARD: i32 = 0xc0a1_e5ce_u32 as i32;
/// The picture quality asked for: the standard "quality level"
/// pseudo-encoding (-32 for 0 to -23 for 9). The server reads 6 as
/// automatic, 8–9 as best, 4, 5 and 7 as balanced, 0–3 as less data (for
/// slow connections).
const ENC_QUALITY_0: i32 = -32;
static PICTURE_LEVEL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(6);

/// The picture qualities offered: setting name, label, quality level.
pub const PICTURE: [(&str, &str, i32); 4] =
    [("auto", "Automatic", 6), ("best", "Best", 9), ("balanced", "Balanced", 7), ("less", "Less Data (Slow Connections)", 2)];

/// The picture quality for this and later connections ("auto", "best",
/// "balanced", "less"; anything else is automatic).
pub fn set_picture(name: &str) {
    let level = PICTURE.iter().find(|p| p.0 == name).map_or(6, |p| p.2);
    PICTURE_LEVEL.store(level, std::sync::atomic::Ordering::Relaxed);
}

/// "Ent" 6: the server tells the connection's quality.
const ENC_ENT_QUALITY: i32 = -0x456e_7406;
/// Fences: the server measures round trips with them; the client answers.
const ENC_FENCE: i32 = -312;
const MSG_FENCE: u8 = 248;
/// Continuous updates: the server sends pictures as the screen changes,
/// without being asked each time (it offers them with
/// EndOfContinuousUpdates; the client turns them on with
/// EnableContinuousUpdates, the same message type).
const ENC_CONTINUOUS: i32 = -313;
const MSG_CONTINUOUS: u8 = 150;
pub const FENCE_REQUEST: u32 = 1 << 31;
pub const FENCE_BLOCKS: u32 = 0b11;
const TILE: usize = 64;

/// The remote screen: 4 bytes per pixel, blue, green, red, alpha (255).
pub struct Framebuffer {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
    /// The areas changed since the picture was last shown (x, y, w, h).
    pub dirty: Vec<(usize, usize, usize, usize)>,
}

/// Past this many changed areas, the area around them all is used.
const MAX_DIRTY: usize = 64;

impl Framebuffer {
    pub fn new(width: usize, height: usize) -> Framebuffer {
        let mut data = vec![0u8; width * height * 4];
        for px in data.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Framebuffer { width, height, data, dirty: vec![(0, 0, width, height)] }
    }

    fn mark(&mut self, x: usize, y: usize, w: usize, h: usize) {
        self.dirty.push((x, y, w, h));
        if self.dirty.len() > MAX_DIRTY {
            let x0 = self.dirty.iter().map(|r| r.0).min().unwrap();
            let y0 = self.dirty.iter().map(|r| r.1).min().unwrap();
            let x1 = self.dirty.iter().map(|r| r.0 + r.2).max().unwrap();
            let y1 = self.dirty.iter().map(|r| r.1 + r.3).max().unwrap();
            self.dirty = vec![(x0, y0, x1 - x0, y1 - y0)];
        }
    }

    /// Copies `w`×`h` BGRA pixels to (x, y).
    fn put(&mut self, x: usize, y: usize, w: usize, h: usize, pixels: &[u8]) -> Result<()> {
        if x + w > self.width || y + h > self.height {
            bail!("the server sent a rectangle outside the screen");
        }
        for row in 0..h {
            let dst = ((y + row) * self.width + x) * 4;
            self.data[dst..dst + w * 4].copy_from_slice(&pixels[row * w * 4..(row + 1) * w * 4]);
        }
        self.mark(x, y, w, h);
        Ok(())
    }
}

pub struct ServerInit {
    pub width: usize,
    pub height: usize,
    pub name: String,
}

fn read_u8(r: &mut impl Read) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16(r: &mut impl Read) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_u32(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

/// Tight's compact length: 1 to 3 bytes, 7 bits each, low ones first
/// (the third has 8).
fn read_compact_len(r: &mut impl Read) -> Result<usize> {
    let mut n = 0;
    for i in 0..3 {
        let b = read_u8(r)? as usize;
        if i == 2 {
            return Ok(n | b << 14);
        }
        n |= (b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            break;
        }
    }
    Ok(n)
}

/// A JPEG picture `w` × `h` as B, G, R, A.
fn decode_jpeg(data: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::BGRA);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(data, options);
    let px = d.decode().map_err(|e| anyhow::anyhow!("a JPEG picture the client cannot read: {e:?}"))?;
    if d.dimensions() != Some((w, h)) || px.len() != w * h * 4 {
        bail!("a JPEG picture of the wrong size");
    }
    Ok(px)
}

fn read_vec(r: &mut impl Read, len: usize) -> Result<Vec<u8>> {
    let mut v = vec![0u8; len];
    r.read_exact(&mut v)?;
    Ok(v)
}

fn read_reason(r: &mut impl Read) -> String {
    match read_u32(r) {
        Ok(len) if len < 4096 => read_vec(r, len as usize).map(|v| String::from_utf8_lossy(&v).into_owned()).unwrap_or_default(),
        _ => String::new(),
    }
}

/// Version, security (None: SSH carries the connection) and the server's
/// init message. `send` writes to the server.
pub fn handshake(r: &mut impl Read, send: &mut impl FnMut(Vec<u8>)) -> Result<ServerInit> {
    let mut version = [0u8; 12];
    r.read_exact(&mut version).context("the server closed the connection")?;
    if &version[..4] != b"RFB " {
        bail!("this is not a VNC server");
    }
    send(b"RFB 003.008\n".to_vec());
    let n = read_u8(r)?;
    if n == 0 {
        bail!("the server refused the connection: {}", read_reason(r));
    }
    let types = read_vec(r, n as usize)?;
    if !types.contains(&1) {
        bail!("the server wants a kind of authentication this client does not know");
    }
    send(vec![1]);
    if read_u32(r)? != 0 {
        bail!("the server refused the connection: {}", read_reason(r));
    }
    send(vec![1]); // shared: other viewers of the session stay connected
    let width = read_u16(r)? as usize;
    let height = read_u16(r)? as usize;
    let _format = read_vec(r, 16)?;
    let len = read_u32(r)? as usize;
    if len > 4096 {
        bail!("the server's name is too long");
    }
    let name = String::from_utf8_lossy(&read_vec(r, len)?).into_owned();
    Ok(ServerInit { width, height, name })
}

/// What the client asks for once connected: 32-bit pixels whose bytes are
/// blue, green, red, unused; ZRLE or raw updates (and H.264 for moving
/// pictures, if it can be decoded); screen size changes; and
/// a first full screen.
pub fn setup(width: usize, height: usize) -> Vec<u8> {
    let mut m = vec![0, 0, 0, 0];
    m.extend_from_slice(&[32, 24, 0, 1]); // bpp, depth, little endian, true colour
    m.extend_from_slice(&255u16.to_be_bytes());
    m.extend_from_slice(&255u16.to_be_bytes());
    m.extend_from_slice(&255u16.to_be_bytes());
    m.extend_from_slice(&[16, 8, 0, 0, 0, 0]);
    m.extend_from_slice(&set_encodings());
    m.extend_from_slice(&update_request(false, width, height));
    m
}

/// SetEncodings: what the client takes, and the picture quality (sent
/// again when that changes).
pub fn set_encodings() -> Vec<u8> {
    let mut encodings = vec![ENC_TIGHT, ENC_ZRLE, ENC_RAW, ENC_EXT_DESKTOP_SIZE, ENC_DESKTOP_SIZE, ENC_CURSOR_ALPHA, ENC_QEMU_AUDIO, ENC_ENT_OPUS, ENC_ENT_MICROPHONE, ENC_EXT_CLIPBOARD, ENC_ENT_FILES, ENC_ENT_LAYOUT, ENC_ENT_SCALE, ENC_FENCE, ENC_CONTINUOUS, ENC_ENT_QUALITY, entanglement_server::clipboard::ENCODING];
    encodings.push(ENC_QUALITY_0 + PICTURE_LEVEL.load(std::sync::atomic::Ordering::Relaxed));
    // Moving pictures as H.264, if this computer decodes it.
    if crate::h264::decoder().is_some() {
        encodings.insert(0, ENC_OPEN_H264);
    }
    let mut m = vec![2, 0];
    m.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
    for e in encodings {
        m.extend_from_slice(&e.to_be_bytes());
    }
    m
}

pub fn update_request(incremental: bool, width: usize, height: usize) -> Vec<u8> {
    let mut m = vec![3, incremental as u8, 0, 0, 0, 0];
    m.extend_from_slice(&(width as u16).to_be_bytes());
    m.extend_from_slice(&(height as u16).to_be_bytes());
    m
}

/// SetDesktopSize: one screen of `width`×`height`.
pub fn set_desktop_size(width: u16, height: u16) -> Vec<u8> {
    let mut m = vec![251, 0];
    m.extend_from_slice(&width.to_be_bytes());
    m.extend_from_slice(&height.to_be_bytes());
    m.extend_from_slice(&[1, 0]);
    m.extend_from_slice(&0u32.to_be_bytes()); // screen id
    m.extend_from_slice(&[0, 0, 0, 0]); // at 0, 0
    m.extend_from_slice(&width.to_be_bytes());
    m.extend_from_slice(&height.to_be_bytes());
    m.extend_from_slice(&0u32.to_be_bytes()); // flags
    m
}

pub fn key_event(keysym: u32, down: bool) -> Vec<u8> {
    let mut m = vec![4, down as u8, 0, 0];
    m.extend_from_slice(&keysym.to_be_bytes());
    m
}

pub fn pointer_event(mask: u8, x: u16, y: u16) -> Vec<u8> {
    let mut m = vec![5, mask];
    m.extend_from_slice(&x.to_be_bytes());
    m.extend_from_slice(&y.to_be_bytes());
    m
}

/// The remote pointer's picture, drawn by the client where its own
/// pointer is.
#[derive(Debug, PartialEq)]
pub struct PointerShape {
    pub width: usize,
    pub height: usize,
    /// The pixel that points.
    pub hot_x: usize,
    pub hot_y: usize,
    /// R, G, B, A, colours premultiplied by alpha.
    pub rgba: Vec<u8>,
}

pub enum Sound {
    Begin,
    /// 16-bit stereo.
    Data(Vec<u8>),
    /// One Opus packet (20 ms, stereo).
    Opus(Vec<u8>),
    End,
}

/// QEMU audio: 16-bit signed samples, the client's channels and rate.
pub fn sound_format(channels: u8, rate: u32) -> Vec<u8> {
    let mut m = vec![255, 1, 0, 2, 3, channels];
    m.extend_from_slice(&rate.to_be_bytes());
    m
}

/// Entanglement: sound from the microphone.
pub fn mic_data(data: &[u8]) -> Vec<u8> {
    let mut m = vec![MSG_ENT, 0, 0, 0];
    m.extend_from_slice(&(data.len() as u32).to_be_bytes());
    m.extend_from_slice(data);
    m
}

/// Entanglement: the microphone as one Opus packet (48 kHz mono).
pub fn mic_opus(packet: &[u8]) -> Vec<u8> {
    ent_message(4, 0, packet)
}

/// Entanglement: [op, id, 0, length, data].
fn ent_message(op: u8, id: u8, data: &[u8]) -> Vec<u8> {
    let mut m = vec![MSG_ENT, op, id, 0];
    m.extend_from_slice(&(data.len() as u32).to_be_bytes());
    m.extend_from_slice(data);
    m
}

/// Shares a folder under `name` (`id` tells this share's messages apart).
pub fn share(id: u8, name: &str) -> Vec<u8> {
    ent_message(1, id, name.as_bytes())
}

/// SFTP data of a shared folder.
pub fn share_data(id: u8, data: &[u8]) -> Vec<u8> {
    ent_message(2, id, data)
}

pub fn unshare(id: u8) -> Vec<u8> {
    ent_message(3, id, &[])
}

/// This computer's keyboard layout (XKB: "de", "fr+azerty").
pub fn layout(name: &str) -> Vec<u8> {
    ent_message(5, 0, name.as_bytes())
}

/// The session's scale, in percent (150: 1.5).
pub fn scale(percent: u16) -> Vec<u8> {
    ent_message(6, 0, &percent.to_be_bytes())
}

/// QEMU audio: turns the sound on or off.
/// EnableContinuousUpdates for the whole screen.
pub fn continuous_updates(on: bool, width: usize, height: usize) -> Vec<u8> {
    let mut m = vec![MSG_CONTINUOUS, on as u8, 0, 0, 0, 0];
    m.extend_from_slice(&(width as u16).to_be_bytes());
    m.extend_from_slice(&(height as u16).to_be_bytes());
    m
}

/// A fence message (the answer to the server's: its flags without
/// Request, the same payload).
pub fn fence(flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut m = vec![MSG_FENCE, 0, 0, 0];
    m.extend_from_slice(&flags.to_be_bytes());
    m.push(payload.len().min(64) as u8);
    m.extend_from_slice(&payload[..payload.len().min(64)]);
    m
}

pub fn sound_on(on: bool) -> Vec<u8> {
    vec![255, 1, 0, if on { 0 } else { 1 }]
}

pub enum ServerMessage {
    /// The screen changed (and maybe its size). `size_reply`: the server
    /// can resize the screen, and this is its word on it (reason, status;
    /// reason 1 answers this client's request, status 0 is done).
    /// `cursor`: the pointer looks different. `sound`: the server can
    /// send sound (QEMU's audio extension).
    Update { resized: bool, size_reply: Option<(u16, u16)>, cursor: Option<PointerShape>, sound: bool },
    /// The session wants the microphone (an application records), or no
    /// longer.
    Microphone(bool),
    /// Sound from the session (48 kHz 16-bit stereo, as asked).
    Sound(Sound),
    Bell,
    /// The server can mount shared folders.
    FilesOffered,
    /// The server takes the microphone as Opus.
    OpusOffered,
    /// The server makes the session's keyboard layout the client's.
    LayoutOffered,
    /// The server sets the session's scale as the client says.
    ScaleOffered,
    /// SFTP data for shared folder `id`.
    FileData(u8, Vec<u8>),
    /// Shared folder `id` is mounted (at `text`) or has ended (`text`:
    /// why).
    FileStatus { id: u8, mounted: bool, text: String },
    /// The server's clipboard, the old way (Latin-1).
    CutText(Vec<u8>),
    /// An Extended Clipboard message: its flags and what follows them.
    Clipboard { flags: u32, payload: Vec<u8> },
    /// The clipboard with every format (`entanglement_server::clipboard`):
    /// the message's kind and data.
    RichClipboard { kind: u8, data: Vec<u8> },
    /// A fence: flags and payload.
    Fence { flags: u32, payload: Vec<u8> },
    /// EndOfContinuousUpdates: the server offers them (or has stopped).
    EndOfContinuous,
    /// The connection's quality, as the server measures it.
    Quality(String),
    Other,
}

/// Reads one message from the server and applies screen updates to `fb`.
/// The lock is taken only while pixels are copied, not while reading.
pub fn read_message(r: &mut impl Read, fb: &Mutex<Framebuffer>, dec: &mut Decoders) -> Result<ServerMessage> {
    match read_u8(r)? {
        0 => {
            read_u8(r)?;
            let n = read_u16(r)?;
            let mut resized = false;
            let mut size_reply = None;
            let mut cursor = None;
            let mut sound = false;
            for _ in 0..n {
                let x = read_u16(r)? as usize;
                let y = read_u16(r)? as usize;
                let w = read_u16(r)? as usize;
                let h = read_u16(r)? as usize;
                let encoding = read_u32(r)? as i32;
                match encoding {
                    ENC_RAW => {
                        let mut px = read_vec(r, w * h * 4)?;
                        for p in px.as_chunks_mut::<4>().0 {
                            p[3] = 255;
                        }
                        fb.lock().unwrap().put(x, y, w, h, &px)?;
                    }
                    ENC_ZRLE => {
                        let len = read_u32(r)? as usize;
                        if len > 64 << 20 {
                            bail!("the server sent an update that is too large");
                        }
                        let data = read_vec(r, len)?;
                        let px = dec.zrle.decode(&data, w, h)?;
                        fb.lock().unwrap().put(x, y, w, h, &px)?;
                    }
                    ENC_OPEN_H264 => {
                        let len = read_u32(r)? as usize;
                        let flags = read_u32(r)?;
                        if len > 64 << 20 {
                            bail!("the server sent an update that is too large");
                        }
                        let data = read_vec(r, len)?;
                        if let Some(px) = dec.h264.decode((x, y, w, h), flags, data)? {
                            fb.lock().unwrap().put(x, y, w, h, &px)?;
                        }
                    }
                    ENC_TIGHT => {
                        let control = read_u8(r)?;
                        if control >> 4 != 9 {
                            bail!("the server sent a Tight rectangle other than JPEG");
                        }
                        let len = read_compact_len(r)?;
                        let data = read_vec(r, len)?;
                        let px = decode_jpeg(&data, w, h)?;
                        fb.lock().unwrap().put(x, y, w, h, &px)?;
                    }
                    ENC_DESKTOP_SIZE => {
                        *fb.lock().unwrap() = Framebuffer::new(w, h);
                        resized = true;
                    }
                    ENC_EXT_DESKTOP_SIZE => {
                        // x is the reason, y the status; then the screens.
                        let screens = read_u8(r)? as usize;
                        read_vec(r, 3 + screens * 16)?;
                        let (reason, status) = (x as u16, y as u16);
                        size_reply = Some((reason, status));
                        let mut f = fb.lock().unwrap();
                        if status == 0 && (f.width, f.height) != (w, h) {
                            *f = Framebuffer::new(w, h);
                            resized = true;
                        }
                    }
                    ENC_CURSOR_ALPHA => {
                        // x, y: the hot spot; then how the pixels are sent.
                        let enc = read_u32(r)? as i32;
                        if enc != ENC_RAW {
                            bail!("the server sent the pointer in an encoding this client did not ask for ({enc})");
                        }
                        if w > 1024 || h > 1024 {
                            bail!("the server sent a pointer picture that is too large");
                        }
                        let rgba = read_vec(r, w * h * 4)?;
                        cursor = Some(PointerShape { width: w, height: h, hot_x: x.min(w.saturating_sub(1)), hot_y: y.min(h.saturating_sub(1)), rgba });
                    }
                    ENC_QEMU_AUDIO => sound = true,
                    // The server takes the microphone: it asks when it
                    // wants it.
                    ENC_ENT_MICROPHONE => {}
                    e => bail!("the server sent an update this client did not ask for (encoding {e})"),
                }
            }
            Ok(ServerMessage::Update { resized, size_reply, cursor, sound })
        }
        1 => {
            read_u8(r)?;
            read_u16(r)?;
            let n = read_u16(r)? as usize;
            read_vec(r, n * 6)?;
            Ok(ServerMessage::Other)
        }
        2 => Ok(ServerMessage::Bell),
        3 => {
            read_vec(r, 3)?;
            let len = read_u32(r)? as i32;
            let size = len.unsigned_abs() as usize;
            if size > crate::clipboard::MAX_TEXT + 1024 {
                bail!("the server sent too much clipboard text");
            }
            let data = read_vec(r, size)?;
            if len >= 0 {
                Ok(ServerMessage::CutText(data))
            } else if size >= 4 {
                let flags = u32::from_be_bytes(data[..4].try_into().unwrap());
                Ok(ServerMessage::Clipboard { flags, payload: data[4..].to_vec() })
            } else {
                Ok(ServerMessage::Other)
            }
        }
        MSG_ENT => {
            let mut b = [0u8; 3];
            r.read_exact(&mut b)?;
            match b[0] {
                0 => Ok(ServerMessage::Microphone(true)),
                1 => Ok(ServerMessage::Microphone(false)),
                2 => Ok(ServerMessage::FilesOffered),
                6 => Ok(ServerMessage::OpusOffered),
                7 => Ok(ServerMessage::LayoutOffered),
                8 => Ok(ServerMessage::ScaleOffered),
                9 => {
                    let len = read_u32(r)? as usize;
                    if len > 4096 {
                        bail!("the server sent a quality message too large");
                    }
                    Ok(ServerMessage::Quality(String::from_utf8_lossy(&read_vec(r, len)?).into_owned()))
                }
                5 => {
                    let len = read_u32(r)? as usize;
                    if len > 1 << 16 {
                        bail!("the server sent an Opus packet too large");
                    }
                    Ok(ServerMessage::Sound(Sound::Opus(read_vec(r, len)?)))
                }
                op @ (3 | 4) => {
                    let len = read_u32(r)? as usize;
                    if len > 1 << 20 {
                        bail!("the server sent an Entanglement message too large");
                    }
                    let data = read_vec(r, len)?;
                    if op == 3 {
                        Ok(ServerMessage::FileData(b[1], data))
                    } else {
                        Ok(ServerMessage::FileStatus { id: b[1], mounted: b[2] == 1, text: String::from_utf8_lossy(&data).into_owned() })
                    }
                }
                entanglement_server::clipboard::TO_VIEWER => {
                    let len = read_u32(r)? as usize;
                    if len > 1 << 20 {
                        bail!("the server sent a clipboard message too large");
                    }
                    Ok(ServerMessage::RichClipboard { kind: b[1], data: read_vec(r, len)? })
                }
                op => bail!("the server sent an unknown Entanglement message ({op})"),
            }
        }
        MSG_CONTINUOUS => Ok(ServerMessage::EndOfContinuous),
        MSG_FENCE => {
            read_vec(r, 3)?;
            let flags = read_u32(r)?;
            let len = read_u8(r)? as usize;
            if len > 64 {
                bail!("the server sent a fence too large");
            }
            Ok(ServerMessage::Fence { flags, payload: read_vec(r, len)? })
        }
        255 => {
            // QEMU: only its audio messages (1).
            let sub = read_u8(r)?;
            if sub != 1 {
                bail!("the server sent an unknown QEMU message ({sub})");
            }
            match read_u16(r)? {
                0 => Ok(ServerMessage::Sound(Sound::End)),
                1 => Ok(ServerMessage::Sound(Sound::Begin)),
                2 => {
                    let len = read_u32(r)? as usize;
                    if len > 1 << 20 {
                        bail!("the server sent too much sound at once");
                    }
                    Ok(ServerMessage::Sound(Sound::Data(read_vec(r, len)?)))
                }
                op => bail!("the server sent an unknown sound message ({op})"),
            }
        }
        t => bail!("the server sent an unknown message ({t})"),
    }
}

/// ZRLE: one zlib stream for the whole connection, rectangles in 64×64
/// tiles. Pixels come as 3-byte CPIXELs (blue, green, red) with the
/// pixel format `setup` asks for.
/// The decoders of one connection.
#[derive(Default)]
pub struct Decoders {
    pub zrle: ZrleDecoder,
    pub h264: crate::h264::Contexts,
}

pub struct ZrleDecoder {
    z: Decompress,
    raw: Vec<u8>,
}

impl Default for ZrleDecoder {
    fn default() -> Self {
        ZrleDecoder { z: Decompress::new(true), raw: Vec::new() }
    }
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn u8(&mut self) -> Result<u8> {
        let b = *self.buf.get(self.pos).context("a ZRLE update ended early")?;
        self.pos += 1;
        Ok(b)
    }

    fn pixel(&mut self) -> Result<[u8; 4]> {
        let b = self.buf.get(self.pos..self.pos + 3).context("a ZRLE update ended early")?;
        self.pos += 3;
        Ok([b[0], b[1], b[2], 255])
    }

    fn run_length(&mut self) -> Result<usize> {
        let mut len = 1;
        loop {
            let b = self.u8()? as usize;
            len += b;
            if b != 255 {
                return Ok(len);
            }
        }
    }
}

impl ZrleDecoder {
    fn inflate(&mut self, mut input: &[u8], expected: usize) -> Result<()> {
        self.raw.clear();
        loop {
            if self.raw.capacity() - self.raw.len() < 4096 {
                self.raw.reserve(expected.max(65536));
            }
            let (in0, out0) = (self.z.total_in(), self.raw.len());
            self.z.decompress_vec(input, &mut self.raw, FlushDecompress::Sync).context("a ZRLE update is damaged")?;
            input = &input[(self.z.total_in() - in0) as usize..];
            let room = self.raw.len() < self.raw.capacity();
            if input.is_empty() && room {
                return Ok(());
            }
            if self.z.total_in() == in0 && self.raw.len() == out0 {
                bail!("a ZRLE update is damaged");
            }
        }
    }

    /// The `w`×`h` rectangle as BGRA pixels.
    pub fn decode(&mut self, data: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
        self.inflate(data, w * h * 3 + w.div_ceil(TILE) * h.div_ceil(TILE) * 64)?;
        let mut c = Cursor { buf: &self.raw, pos: 0 };
        let mut out = vec![0u8; w * h * 4];
        let mut tile: Vec<[u8; 4]> = Vec::with_capacity(TILE * TILE);
        for ty in (0..h).step_by(TILE) {
            for tx in (0..w).step_by(TILE) {
                let (tw, th) = (TILE.min(w - tx), TILE.min(h - ty));
                let n = tw * th;
                tile.clear();
                match c.u8()? {
                    0 => {
                        for _ in 0..n {
                            tile.push(c.pixel()?);
                        }
                    }
                    1 => {
                        let p = c.pixel()?;
                        tile.resize(n, p);
                    }
                    sub @ 2..=16 => {
                        let palette = (0..sub).map(|_| c.pixel()).collect::<Result<Vec<_>>>()?;
                        let bits = match sub {
                            2 => 1,
                            3..=4 => 2,
                            _ => 4,
                        };
                        for _ in 0..th {
                            let (mut byte, mut used) = (0u8, 8);
                            for _ in 0..tw {
                                if used == 8 {
                                    byte = c.u8()?;
                                    used = 0;
                                }
                                let i = (byte >> (8 - bits - used)) & ((1 << bits) - 1);
                                tile.push(*palette.get(i as usize).context("a ZRLE update is damaged")?);
                                used += bits;
                            }
                        }
                    }
                    128 => {
                        while tile.len() < n {
                            let p = c.pixel()?;
                            let len = c.run_length()?;
                            if tile.len() + len > n {
                                bail!("a ZRLE update is damaged");
                            }
                            tile.resize(tile.len() + len, p);
                        }
                    }
                    sub @ 130..=255 => {
                        let palette = (0..sub - 128).map(|_| c.pixel()).collect::<Result<Vec<_>>>()?;
                        while tile.len() < n {
                            let i = c.u8()?;
                            let len = if i & 128 != 0 { c.run_length()? } else { 1 };
                            let p = *palette.get((i & 127) as usize).context("a ZRLE update is damaged")?;
                            if tile.len() + len > n {
                                bail!("a ZRLE update is damaged");
                            }
                            tile.resize(tile.len() + len, p);
                        }
                    }
                    s => bail!("a ZRLE update is damaged (subencoding {s})"),
                }
                for (row, chunk) in tile.chunks_exact(tw).enumerate() {
                    let dst = ((ty + row) * w + tx) * 4;
                    out[dst..dst + tw * 4].copy_from_slice(chunk.as_flattened());
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    #[test]
    fn tight_jpeg() {
        // Compact lengths.
        let len = |b: &[u8]| read_compact_len(&mut &b[..]).unwrap();
        assert_eq!(len(&[5]), 5);
        assert_eq!(len(&[0x90, 0x4e]), 10000);
        assert_eq!(len(&[0x80, 0x80, 1]), 0x4000);
        // A grey 16 × 8 picture, B, G, R, A.
        let mut jpeg = Vec::new();
        let enc = jpeg_encoder::Encoder::new(&mut jpeg, 90);
        enc.encode(&[128u8; 16 * 8 * 3], 16, 8, jpeg_encoder::ColorType::Rgb).unwrap();
        let px = decode_jpeg(&jpeg, 16, 8).unwrap();
        assert_eq!(px.len(), 16 * 8 * 4);
        assert!(px.chunks(4).all(|p| p[0].abs_diff(128) < 3 && p[1].abs_diff(128) < 3 && p[3] == 255));
        assert!(decode_jpeg(&jpeg, 16, 9).is_err());
    }

    fn zlib(z: &mut Compress, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 1024);
        z.compress_vec(data, &mut out, FlushCompress::Sync).unwrap();
        let mut msg = (out.len() as u32).to_be_bytes().to_vec();
        msg.extend(out);
        msg
    }

    #[test]
    fn decodes_tiles_across_one_stream() {
        let mut z = Compress::new(Compression::new(3), true);
        let mut dec = ZrleDecoder::default();
        // 70×2: a solid 64×2 tile, then a 6×2 palette RLE tile.
        let mut raw = vec![1, 10, 20, 30];
        raw.extend([130, 1, 2, 3, 4, 5, 6]); // two colours
        raw.extend([128, 3]); // colour 0, run of 1 + 3
        raw.extend([1]); // colour 1
        raw.extend([128 + 1, 6]); // colour 1, run of 7
        let data = zlib(&mut z, &raw);
        let px = dec.decode(&data[4..], 70, 2).unwrap();
        let at = |x: usize, y: usize| &px[(y * 70 + x) * 4..(y * 70 + x) * 4 + 4];
        assert_eq!(at(0, 0), [10, 20, 30, 255]);
        assert_eq!(at(63, 1), [10, 20, 30, 255]);
        assert_eq!(at(64, 0), [1, 2, 3, 255]);
        assert_eq!(at(67, 0), [1, 2, 3, 255]);
        assert_eq!(at(68, 0), [4, 5, 6, 255]);
        assert_eq!(at(69, 1), [4, 5, 6, 255]);

        // The next rectangle continues the same zlib stream: a packed
        // palette (2 colours, 1 bit per pixel, rows start on a byte).
        let raw = vec![2, 0, 0, 0, 255, 255, 255, 0b1010_0000, 0b0101_0000];
        let data = zlib(&mut z, &raw);
        let px = dec.decode(&data[4..], 4, 2).unwrap();
        assert_eq!(&px[..16], [255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255]);
        assert_eq!(&px[16..20], [0, 0, 0, 255]);
    }

    #[test]
    fn extended_desktop_size() {
        let mut msg = vec![0, 0, 0, 1];
        msg.extend([0, 1, 0, 0, 2, 128, 1, 224]); // reason 1, status 0, 640×480
        msg.extend((-308i32).to_be_bytes());
        msg.extend([1, 0, 0, 0]);
        msg.extend([0u8; 8]);
        msg.extend([2, 128, 1, 224, 0, 0, 0, 0]);
        let fb = Mutex::new(Framebuffer::new(400, 300));
        let m = read_message(&mut &msg[..], &fb, &mut Decoders::default()).unwrap();
        assert!(matches!(m, ServerMessage::Update { resized: true, size_reply: Some((1, 0)), cursor: None, sound: false }));
        let f = fb.lock().unwrap();
        assert_eq!((f.width, f.height), (640, 480));
        assert_eq!(set_desktop_size(640, 480).len(), 8 + 16);
    }

    #[test]
    fn tracks_changed_areas() {
        let mut fb = Framebuffer::new(100, 100);
        assert_eq!(std::mem::take(&mut fb.dirty), [(0, 0, 100, 100)]);
        fb.put(10, 20, 2, 1, &[0; 8]).unwrap();
        assert_eq!(fb.dirty, [(10, 20, 2, 1)]);
        fb.dirty.clear();
        for i in 0..=MAX_DIRTY {
            fb.put(i % 90, 5 + i % 7, 1, 1, &[0; 4]).unwrap();
        }
        // Too many: one area around them all.
        assert_eq!(fb.dirty, [(0, 5, 65, 7)]);
    }

    #[test]
    fn opus_messages() {
        let msg = [230u8, 6, 0, 0, 230, 5, 0, 0, 0, 0, 0, 3, 1, 2, 3];
        let fb = Mutex::new(Framebuffer::new(4, 4));
        let mut d = Decoders::default();
        let r = &mut &msg[..];
        assert!(matches!(read_message(r, &fb, &mut d).unwrap(), ServerMessage::OpusOffered));
        assert!(matches!(read_message(r, &fb, &mut d).unwrap(), ServerMessage::Sound(Sound::Opus(p)) if p == [1, 2, 3]));
        assert_eq!(mic_opus(&[9, 8]), [230, 4, 0, 0, 0, 0, 0, 2, 9, 8]);
    }

    #[test]
    fn sound() {
        let mut msg = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 4];
        msg.extend((-259i32).to_be_bytes());
        msg.extend([255, 1, 0, 1, 255, 1, 0, 2, 0, 0, 0, 4, 1, 2, 3, 4, 255, 1, 0, 0]);
        let fb = Mutex::new(Framebuffer::new(4, 4));
        let mut z = Decoders::default();
        let r = &mut &msg[..];
        assert!(matches!(read_message(r, &fb, &mut z).unwrap(), ServerMessage::Update { sound: true, .. }));
        assert!(matches!(read_message(r, &fb, &mut z).unwrap(), ServerMessage::Sound(Sound::Begin)));
        let ServerMessage::Sound(Sound::Data(d)) = read_message(r, &fb, &mut z).unwrap() else { panic!("no sound") };
        assert_eq!(d, [1, 2, 3, 4]);
        assert!(matches!(read_message(r, &fb, &mut z).unwrap(), ServerMessage::Sound(Sound::End)));
        assert_eq!(sound_format(2, 48000), [255, 1, 0, 2, 3, 2, 0, 0, 0xbb, 0x80]);
    }

    #[test]
    fn pointer_shape() {
        let mut msg = vec![0, 0, 0, 1];
        msg.extend([0, 1, 0, 0, 0, 2, 0, 1]); // hot spot 1,0; 2×1
        msg.extend((-314i32).to_be_bytes());
        msg.extend(0i32.to_be_bytes()); // raw
        msg.extend([255, 0, 0, 255, 0, 0, 0, 0]);
        let fb = Mutex::new(Framebuffer::new(4, 4));
        let m = read_message(&mut &msg[..], &fb, &mut Decoders::default()).unwrap();
        let ServerMessage::Update { cursor: Some(c), resized: false, .. } = m else { panic!("no pointer shape") };
        assert_eq!(c, PointerShape { width: 2, height: 1, hot_x: 1, hot_y: 0, rgba: vec![255, 0, 0, 255, 0, 0, 0, 0] });
    }

    #[test]
    fn rejects_damaged_updates() {
        let mut z = Compress::new(Compression::new(3), true);
        let mut dec = ZrleDecoder::default();
        let data = zlib(&mut z, &[130, 1, 2, 3, 4, 5, 6, 0x81, 200]); // run longer than the tile
        assert!(dec.decode(&data[4..], 4, 4).is_err());
    }

    #[test]
    fn handshake_and_raw_update() {
        let mut server = b"RFB 003.008\n".to_vec();
        server.extend([1, 1, 0, 0, 0, 0]);
        server.extend([0, 2, 0, 1]);
        server.extend([0u8; 16]);
        server.extend([0, 0, 0, 4]);
        server.extend(b"test");
        server.extend([0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 2, 3, 0]);
        let mut r = &server[..];
        let mut sent = Vec::new();
        let init = handshake(&mut r, &mut |m| sent.extend(m)).unwrap();
        assert_eq!((init.width, init.height, init.name.as_str()), (2, 1, "test"));
        assert_eq!(sent, b"RFB 003.008\n\x01\x01");
        let fb = Mutex::new(Framebuffer::new(2, 1));
        assert!(matches!(
            read_message(&mut r, &fb, &mut Decoders::default()).unwrap(),
            ServerMessage::Update { resized: false, size_reply: None, cursor: None, sound: false }
        ));
        assert_eq!(fb.lock().unwrap().data, [0, 0, 0, 255, 1, 2, 3, 255]);
    }
}
