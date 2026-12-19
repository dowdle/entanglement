//! A VNC (RFB 3.8, RFC 6143) server for the session's screen.
//!
//! It listens only on a Unix socket in the user's private runtime folder;
//! viewers reach it through SSH (`ssh -L 5900:/run/user/UID/...`), so the
//! VNC connection itself needs no password or encryption.
//!
//! Each viewer gets two threads: one reads its messages (input, update
//! requests, format changes), the other sends screen updates. Only the
//! 64×64 tiles that changed since the last update are sent.
//!
//! The pointer is not in the picture: viewers get its shape (Cursor With
//! Alpha, or the older Cursor with a 1-bit mask) and draw it themselves,
//! where their own pointer is. For viewers that can do neither, the agent
//! draws it into the picture it sends them.
//!
//! Sound uses QEMU's audio extension: a viewer that lists its encoding is
//! told the server has it (an empty rectangle of that encoding), picks the
//! format and turns it on; the server then sends "begin", pieces of sound,
//! and "end" after a pause. A third thread per viewer sends the sound;
//! the socket is shared, a whole message at a time.
//!
//! The microphone is Entanglement's own extension (QEMU's has none): a
//! viewer that lists `ENC_ENT_MICROPHONE` is told the server takes one (an
//! empty rectangle), then "start" and "stop" (message 230) as applications
//! in the session begin and end recording, and sends 48 kHz 16-bit mono
//! sound (message 230 too) in between.
//!
//! Shared folders (Entanglement's extension, see `files`): a viewer that
//! lists `ENC_ENT_FILES` is told the server can mount them (message 230,
//! "files"); it then shares a folder by name, and the SFTP conversation
//! with the mount goes both ways in message 230, with a status message
//! when the folder is mounted or the mount ends.
//!
//! Moving pictures: to viewers that take "Open H.264" (encoding 50), while
//! much of the screen keeps changing, updates are the whole screen in
//! H.264 (see `h264`); once it has been still for a moment, the whole
//! screen is sent again without loss (ZRLE), and updates go back to ZRLE.
//!
//! The clipboard: Extended Clipboard for viewers that list it (the server
//! sends its capabilities, says when the session copied text, and gives it
//! when asked; the viewer does the same), the old cut text otherwise.
//! Entanglement's client gets formatted text and pictures too ("Ent" 7, see
//! `entanglement_server::clipboard`).

use crate::quality::{ENC_FENCE, FENCE_BLOCKS, FENCE_REQUEST, MSG_FENCE, fence_message};
use crate::traffic::{Codec, Counted, In, Out, Traffic, peer_pid};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::audio::{self, Sound};
use crate::clipboard::{self, Clipboard};
use entanglement_server::clipboard::{self as rich, Peer, Said};
use crate::files::{self, Shares, ToViewer};
use crate::frame::{CursorShape, Frame, Frames};
use crate::input::{Input, VncInput};
use crate::pixel::PixelFormat;
use crate::zrle;

const ENC_RAW: i32 = 0;
const ENC_ZRLE: i32 = 16;
const ENC_OPEN_H264: i32 = 50;
const ENC_DESKTOP_SIZE: i32 = -223;
const ENC_EXT_DESKTOP_SIZE: i32 = -308;
const ENC_CURSOR: i32 = -239;
const ENC_CURSOR_ALPHA: i32 = -314;
const ENC_QEMU_AUDIO: i32 = -259;
const ENC_EXT_CLIPBOARD: i32 = 0xc0a1_e5ce_u32 as i32;
/// "Ent" 1: the viewer has a microphone.
const ENC_ENT_MICROPHONE: i32 = -0x456e_7401;
/// Entanglement's messages, both ways.
const MSG_ENT: u8 = 230;
const ENT_MIC_START: u8 = 0;
const ENT_MIC_STOP: u8 = 1;
const ENT_MIC_DATA: u8 = 0;
/// "Ent" 2: the viewer can share folders.
const ENC_ENT_FILES: i32 = -0x456e_7402;
/// To the viewer: folders can be shared; SFTP data [id, 0, len, data];
/// status [id, mounted (1) or ended (0), len, path or reason].
const ENT_FILES_OFFER: u8 = 2;
const ENT_FILE_DATA: u8 = 3;
const ENT_FILE_STATUS: u8 = 4;
/// From the viewer: share [id, 0, len, name]; SFTP data [id, 0, len,
/// data]; stop sharing [id, 0, len 0].
const ENT_SHARE: u8 = 1;
const ENT_SHARE_DATA: u8 = 2;
const ENT_UNSHARE: u8 = 3;
/// "Ent" 3: the viewer takes sound as Opus. It is told so (to the viewer:
/// [ENT_OPUS_OFFER, 0, 0]); then the sound comes as Opus packets
/// ([ENT_OPUS_SOUND, 0, 0, len, packet]: 20 ms, 48 kHz stereo) between
/// QEMU's "begin" and "end", and the viewer may send the microphone as
/// Opus ([ENT_MIC_OPUS, 0, 0, len, packet]: 48 kHz mono).
const ENC_ENT_OPUS: i32 = -0x456e_7403;
const ENT_OPUS_SOUND: u8 = 5;
const ENT_OPUS_OFFER: u8 = 6;
const ENT_MIC_OPUS: u8 = 4;
/// "Ent" 4: the viewer can tell its keyboard layout. It is told it may
/// ([ENT_LAYOUT_OFFER, 0, 0]), then sends [ENT_LAYOUT, 0, 0, len, XKB
/// layout] ("de", "fr+azerty") at the start and when it changes.
const ENC_ENT_LAYOUT: i32 = -0x456e_7404;
const ENT_LAYOUT_OFFER: u8 = 7;
const ENT_LAYOUT: u8 = 5;
/// "Ent" 5: the viewer can set the session's scale (text and window size).
/// It is told it may ([ENT_SCALE_OFFER, 0, 0]), then sends [ENT_SCALE, 0,
/// 0, len 2, percent (u16)] at the start and when it changes. A viewer
/// that resizes the screen without having sent one gets 100 %.
const ENC_ENT_SCALE: i32 = -0x456e_7405;
const ENT_SCALE_OFFER: u8 = 8;
const ENT_SCALE: u8 = 6;
/// "Ent" 6: the viewer shows the connection's quality. Every two seconds
/// it gets [ENT_QUALITY, 0, 0, len, text]: `key=value` pairs joined by
/// `;` (see `quality::viewer_text`).
const ENC_ENT_QUALITY: i32 = -0x456e_7406;
const ENT_QUALITY: u8 = 9;
const QUALITY_EVERY: Duration = Duration::from_secs(2);
/// Continuous updates (stage 10.4): a viewer that lists the
/// pseudo-encoding (and fences) is told the server has them with an
/// EndOfContinuousUpdates message; once it turns them on
/// (EnableContinuousUpdates, the same message type), pictures go as the
/// screen changes, without waiting to be asked, as fast as the connection
/// takes them (`Quality::may_send`). Without them a viewer gets at most
/// one picture a round trip.
const ENC_CONTINUOUS: i32 = -313;
const MSG_CONTINUOUS: u8 = 150;
/// The scales taken (1 to 4).
const SCALE_RANGE: std::ops::RangeInclusive<f64> = 1.0..=4.0;
/// Opus: 20 ms packets.
const OPUS_FRAMES: usize = 960;

/// The picture quality a viewer asks for, with the standard "quality
/// level" pseudo-encodings (Tight's, -32 for 0 to -23 for 9), which noVNC
/// and TigerVNC send too: 8–9 best, 4, 5 and 7 balanced, 0–3 less data
/// (for slow connections), and 6 (noVNC's default) or none at all
/// automatic: balanced, or less data while the connection is slow
/// (`Quality::auto_less`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Level {
    #[default]
    Auto,
    Best,
    Balanced,
    LessData,
}

const ENC_QUALITY_0: i32 = -32;

impl Level {
    fn of(encodings: &[i32]) -> Level {
        let level = encodings.iter().filter(|e| (ENC_QUALITY_0..=ENC_QUALITY_0 + 9).contains(*e)).map(|e| e - ENC_QUALITY_0).max();
        match level {
            None | Some(6) => Level::Auto,
            Some(8..) => Level::Best,
            Some(..=3) => Level::LessData,
            _ => Level::Balanced,
        }
    }

    /// What it means now: automatic is balanced or less data.
    fn resolve(self, q: &crate::quality::Quality, sending: f64) -> Level {
        match self {
            Level::Auto if q.auto_less(sending) => Level::LessData,
            Level::Auto => Level::Balanced,
            l => l,
        }
    }

    /// For the viewer: the level in effect, and whether chosen
    /// automatically.
    fn viewer_name(self, q: &crate::quality::Quality, sending: f64) -> String {
        let r = self.resolve(q, sending);
        let name = match r {
            Level::Best => "best",
            Level::LessData => "less",
            _ => "balanced",
        };
        if self == Level::Auto { format!("auto-{name}") } else { name.to_string() }
    }

    /// H.264's bit rate, as a share of the usual.
    fn h264_share(self) -> f64 {
        match self {
            Level::Best => 2.0,
            Level::LessData => 0.35,
            _ => 1.0,
        }
    }

    /// The shortest time between two picture updates.
    fn min_interval(self) -> Duration {
        match self {
            Level::LessData => Duration::from_millis(66),
            _ => Duration::ZERO,
        }
    }

    /// H.264 once this many updates within a second changed this many
    /// screens' worth of pixels.
    fn video_threshold(self) -> (usize, f64) {
        match self {
            // Sharp: lossless through scrolling and dragging; H.264 only
            // for steady moving pictures.
            Level::Best => (12, 4.0),
            Level::LessData => (3, 0.25),
            _ => (VIDEO_UPDATES, VIDEO_AREA),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Level::Auto => "automatic",
            Level::Best => "best",
            Level::Balanced => "balanced",
            Level::LessData => "less data",
        }
    }

    /// JPEG's quality, for viewers without H.264.
    fn jpeg_quality(self) -> u8 {
        match self {
            Level::Best => 85,
            Level::LessData => 45,
            _ => 70,
        }
    }

    /// The sound's bit rate (stereo Opus).
    fn opus_bitrate(self) -> i32 {
        match self {
            Level::LessData => 32_000,
            Level::Best => 128_000,
            _ => 96_000,
        }
    }
}

/// The session's sound as Opus packets for one viewer.
struct OpusOut {
    enc: opus::Encoder,
    /// Samples (interleaved) waiting for a whole packet.
    pending: Vec<i16>,
    packet: Vec<u8>,
    bitrate: i32,
}

impl OpusOut {
    fn new(bitrate: i32) -> Result<OpusOut> {
        let mut enc = opus::Encoder::new(audio::RATE, opus::Channels::Stereo, opus::Application::Audio)?;
        enc.set_bitrate(opus::Bitrate::Bits(bitrate))?;
        Ok(OpusOut { enc, pending: Vec::new(), packet: vec![0; 4000], bitrate })
    }

    /// Adds 16-bit stereo sound; whole packets go into `msg`.
    fn push(&mut self, data: &[u8], msg: &mut Vec<u8>) -> Result<()> {
        self.pending.extend(data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
        let n = OPUS_FRAMES * audio::CHANNELS as usize;
        while self.pending.len() >= n {
            let len = self.enc.encode(&self.pending[..n], &mut self.packet)?;
            self.pending.drain(..n);
            msg.extend_from_slice(&[MSG_ENT, ENT_OPUS_SOUND, 0, 0]);
            msg.extend_from_slice(&(len as u32).to_be_bytes());
            msg.extend_from_slice(&self.packet[..len]);
        }
        Ok(())
    }

    fn set_bitrate(&mut self, bitrate: i32) -> Result<()> {
        if self.bitrate != bitrate {
            self.enc.set_bitrate(opus::Bitrate::Bits(bitrate))?;
            self.bitrate = bitrate;
        }
        Ok(())
    }

    /// The sound paused: the rest (under 20 ms) is dropped. Sent later,
    /// after the pause, it would be heard as a click.
    fn discard(&mut self) {
        self.pending.clear();
    }
}

/// QEMU audio: the only format offered (16-bit signed, stereo, 48 kHz).
const QEMU_AUDIO_S16: u8 = 3;
/// After this long without sound, the viewer is told it ended.
const SOUND_PAUSE: Duration = Duration::from_secs(2);

/// Screen sizes a viewer may ask for.
const MIN_SIZE: (usize, usize) = (320, 200);
const MAX_SIDE: usize = 8192;
/// How long the desktop has to take a new size before the viewer is told
/// it failed.
const RESIZE_TIMEOUT: Duration = Duration::from_secs(10);

const TILE: usize = 64;

/// Moving pictures: H.264 once, within a second, at least `VIDEO_UPDATES`
/// updates changed `VIDEO_AREA` screens' worth of pixels between them;
/// lossless again after `STILL` without change.
const VIDEO_UPDATES: usize = 6;
const VIDEO_AREA: f64 = 0.6;
const STILL: Duration = Duration::from_millis(400);

/// One viewer's moving-picture state.
#[derive(Default)]
struct Video {
    /// Sending H.264.
    on: bool,
    /// The last second's updates: when, and how much of the screen.
    recent: std::collections::VecDeque<(Instant, f64)>,
    last_change: Option<Instant>,
    encoder: Option<crate::h264::Encoder>,
    /// The encoder failed: ZRLE only from now on.
    failed: bool,
    /// JPEG failed: not again for this viewer.
    jpeg_failed: bool,
}

impl Video {
    /// An update changed `share` of the screen.
    /// `lossy`: H.264 or JPEG can be sent.
    fn observe(&mut self, share: f64, lossy: bool, level: Level) {
        let now = Instant::now();
        self.last_change = Some(now);
        self.recent.push_back((now, share));
        while self.recent.front().is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(1)) {
            self.recent.pop_front();
        }
        let (updates, area) = level.video_threshold();
        let busy = self.recent.len() >= updates && self.recent.iter().map(|r| r.1).sum::<f64>() >= area;
        if busy && !self.on && lossy {
            if crate::trace() {
                eprintln!("moving pictures: lossy");
            }
            self.on = true;
        }
    }

    /// Time for the lossless picture.
    fn still(&self) -> bool {
        self.on && self.last_change.is_none_or(|t| t.elapsed() > STILL)
    }
}

pub struct Server {
    pub frames: Arc<Frames>,
    pub input: Arc<dyn Input>,
    pub name: String,
    pub viewers: Arc<Viewers>,
    /// The agent's folder in the runtime directory (its socket's): what
    /// connections use goes in `traffic/` there.
    pub dir: std::path::PathBuf,
    /// Changes the screen size when a viewer asks; None: the size is fixed.
    pub resize: Option<Arc<dyn Resize>>,
    /// What the session's speakers play.
    pub sound: Arc<Sound>,
    pub clipboard: Arc<Clipboard>,
    /// Makes the session's keyboard layout the viewer's.
    pub layout: Arc<crate::layout::Follower>,
}

/// Changes the desktop's screen size (VNC SetDesktopSize). It only asks:
/// the new size shows in the frames once the desktop has taken it. Returns
/// the size the desktop will have.
pub trait Resize: Send + Sync {
    fn resize(&self, width: u32, height: u32) -> Result<(u32, u32)>;

    /// Sets the desktop's scale (1.5: text and windows half as big again;
    /// the screen keeps its size in pixels). Asks only, like `resize`.
    fn set_scale(&self, _scale: f64) -> Result<()> {
        Ok(())
    }
}

/// How many viewers are connected and since when, and the screen's size
/// and scale, kept in a small file (`viewers = N`, `since = UNIX TIME`,
/// `size = WxH`, `scale = PERCENT`) so the session can be ended after
/// nobody has been connected for a while, `entanglement-admin list` can
/// show the size the screen has now, and connection records (when on) can
/// say what a connection used.
pub struct Viewers {
    file: Option<std::path::PathBuf>,
    state: Mutex<ViewersState>,
}

#[derive(Default)]
struct ViewersState {
    count: usize,
    /// When `count` last changed.
    since: u64,
    size: Option<(usize, usize)>,
    /// The session's scale in percent, once a viewer set it.
    scale: Option<u16>,
}

impl Viewers {
    pub fn new(file: std::path::PathBuf) -> Viewers {
        let v = Viewers { file: Some(file), state: Mutex::new(ViewersState { since: now(), ..Default::default() }) };
        v.write(&v.state.lock().unwrap());
        v
    }

    /// No file (for tests).
    #[cfg(test)]
    pub fn none() -> Viewers {
        Viewers { file: None, state: Mutex::default() }
    }

    fn change(&self, by: isize) {
        let mut s = self.state.lock().unwrap();
        s.count = s.count.saturating_add_signed(by);
        s.since = now();
        self.write(&s);
    }

    /// The screen's size now; written only when it changes.
    pub fn set_size(&self, width: usize, height: usize) {
        let mut s = self.state.lock().unwrap();
        if s.size != Some((width, height)) {
            s.size = Some((width, height));
            self.write(&s);
        }
    }

    /// The scale a viewer set; written only when it changes.
    pub fn set_scale(&self, scale: f64) {
        let mut s = self.state.lock().unwrap();
        let percent = Some((scale * 100.0).round() as u16);
        if s.scale != percent {
            s.scale = percent;
            self.write(&s);
        }
    }

    /// The scale a viewer set, in percent.
    pub fn scale(&self) -> Option<u16> {
        self.state.lock().unwrap().scale
    }

    fn write(&self, s: &ViewersState) {
        let Some(f) = &self.file else { return };
        let mut text = format!("viewers = {}\nsince = {}\n", s.count, s.since);
        if let Some((w, h)) = s.size {
            text += &format!("size = {w}x{h}\n");
        }
        if let Some(p) = s.scale {
            text += &format!("scale = {p}\n");
        }
        let tmp = f.with_extension("new");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, f);
        }
    }

    #[cfg(test)]
    fn text(&self) -> String {
        std::fs::read_to_string(self.file.as_ref().unwrap()).unwrap()
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn serve(listener: UnixListener, server: Arc<Server>) -> Result<()> {
    for conn in listener.incoming() {
        let conn = conn?;
        let server = server.clone();
        std::thread::Builder::new().name("viewer".into()).spawn(move || {
            // Connections that close before the handshake (such as
            // entanglement-connect checking that the agent is up) are not
            // viewers and are not logged.
            if let Err(e) = handle(conn, &server) {
                eprintln!("viewer disconnected: {e:#}");
            }
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Request {
    incremental: bool,
}

struct Shared {
    format: PixelFormat,
    encodings: Vec<i32>,
    request: Option<Request>,
    gone: bool,
    /// The viewer has been told the screen layout (ExtendedDesktopSize).
    announced: bool,
    /// A size this viewer asked for, and when.
    resize_asked: Option<(usize, usize, Instant)>,
    /// A size request to refuse, with its status (1 not allowed, 2 the
    /// desktop failed, 3 invalid).
    resize_refused: Option<u16>,
    /// The viewer has been told the server has sound.
    sound_offered: bool,
    /// The viewer wants sound (and asked for a format the server sends).
    sound_on: bool,
    sound_format_ok: bool,
    /// The viewer has been told the server takes its microphone.
    mic_offered: bool,
    /// The viewer has said which encodings it takes.
    encodings_known: bool,
    /// The viewer's Extended Clipboard capabilities (0: none yet).
    clip_caps: u32,
    /// The viewer has been told it can have every clipboard format.
    rich_clipboard: bool,
    /// Continuous updates: offered, and turned on by the viewer.
    continuous_offered: bool,
    continuous: bool,
}

impl Shared {
    fn encoding(&self) -> i32 {
        self.encodings.iter().copied().find(|e| matches!(*e, ENC_RAW | ENC_ZRLE)).unwrap_or(ENC_RAW)
    }

    /// How this viewer takes the pointer's shape (None: it is drawn into
    /// the picture).
    fn cursor_encoding(&self) -> Option<i32> {
        [ENC_CURSOR_ALPHA, ENC_CURSOR].into_iter().find(|e| self.encodings.contains(e))
    }
}

fn handle(mut conn: UnixStream, server: &Server) -> Result<()> {
    // Wait for the first picture: it gives the screen size.
    let mut frame = None;
    for _ in 0..100 {
        frame = server.frames.latest();
        if frame.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let frame = frame.context("no picture of the screen yet")?;
    if handshake(&mut conn, &frame, &server.name).is_err() {
        return Ok(());
    }
    eprintln!("viewer connected");
    server.viewers.change(1);
    let traffic = Arc::new(Traffic::new(&server.dir, peer_pid(&conn)));
    let r = serve_viewer(conn, server, &frame, &traffic);
    traffic.write(true);
    server.viewers.change(-1);
    if r.is_ok() {
        eprintln!("viewer disconnected");
    }
    r
}

fn serve_viewer(conn: UnixStream, server: &Server, frame: &Frame, traffic: &Arc<Traffic>) -> Result<()> {
    let shared = Arc::new(Mutex::new(Shared {
        format: PixelFormat::NATIVE,
        encodings: vec![ENC_RAW],
        request: None,
        gone: false,
        announced: false,
        resize_asked: None,
        resize_refused: None,
        sound_offered: false,
        sound_on: false,
        sound_format_ok: false,
        mic_offered: false,
        encodings_known: false,
        clip_caps: 0,
        rich_clipboard: false,
        continuous_offered: false,
        continuous: false,
    }));
    static VIEWER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let viewer = VIEWER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let writer = Arc::new(Mutex::new(conn.try_clone()?));

    let peer = {
        let (writer, traffic) = (writer.clone(), traffic.clone());
        Arc::new(Peer::new(rich::TO_VIEWER, move |m| {
            traffic.sent(Out::Clipboard, m.len());
            writer.lock().unwrap().write_all(m).is_ok()
        }))
    };

    let extras = {
        let shared = shared.clone();
        let peer = peer.clone();
        let writer = writer.clone();
        let sound = server.sound.clone();
        let clipboard = server.clipboard.clone();
        let pieces = sound.listen();
        let traffic = traffic.clone();
        std::thread::Builder::new()
            .name("viewer-extras".into())
            .spawn(move || send_extras(&pieces, &sound, &clipboard, &peer, viewer, &shared, &writer, &traffic))?
    };

    let shares = {
        let writer = writer.clone();
        let traffic = traffic.clone();
        Shares::new(move |m| {
            let (op, id, flag, data) = match m {
                ToViewer::Data(id, d) => (ENT_FILE_DATA, id, 0, d),
                ToViewer::Status(id, ok, text) => (ENT_FILE_STATUS, id, ok as u8, text.into_bytes()),
            };
            let mut msg = Vec::with_capacity(8 + data.len());
            msg.extend_from_slice(&[MSG_ENT, op, id, flag]);
            msg.extend_from_slice(&(data.len() as u32).to_be_bytes());
            msg.extend_from_slice(&data);
            traffic.sent(Out::Files, msg.len());
            let _ = writer.lock().unwrap().write_all(&msg);
        })
    };

    let reader = {
        let conn = conn.try_clone()?;
        let shared = shared.clone();
        let ctx = ViewerContext {
            shares,
            frames: server.frames.clone(),
            input: server.input.clone(),
            resize: server.resize.clone(),
            sound: server.sound.clone(),
            clipboard: server.clipboard.clone(),
            layout: server.layout.clone(),
            writer: writer.clone(),
            viewer,
            viewers: server.viewers.clone(),
            traffic: traffic.clone(),
            peer: peer.clone(),
            last_offer: Arc::default(),
        };
        std::thread::Builder::new().name("viewer-in".into()).spawn(move || {
            let mut vnc = VncInput::default();
            let r = read_messages(conn, &shared, &ctx, &mut vnc);
            vnc.release_all(&*ctx.input);
            ctx.shares.stop_all();
            ctx.peer.close();
            ctx.clipboard.viewer_gone(ctx.viewer);
            shared.lock().unwrap().gone = true;
            ctx.frames.nudge();
            r
        })?
    };

    let result = send_updates(&writer, &shared, server, frame.width, frame.height, traffic);
    let _ = conn.shutdown(std::net::Shutdown::Both);
    let read_result = reader.join().unwrap_or(Ok(()));
    let _ = extras.join();
    result.and(read_result)
}

fn handshake(conn: &mut UnixStream, frame: &Frame, name: &str) -> Result<()> {
    conn.write_all(b"RFB 003.008\n")?;
    let mut version = [0u8; 12];
    conn.read_exact(&mut version)?;
    if &version[..4] != b"RFB " {
        bail!("not a VNC viewer");
    }
    let minor: u32 = std::str::from_utf8(&version[8..11])?.parse().unwrap_or(3);
    if minor < 7 {
        // 3.3: the server picks; 1 = no authentication (SSH did that).
        conn.write_all(&1u32.to_be_bytes())?;
    } else {
        conn.write_all(&[1, 1])?;
        let mut choice = [0u8];
        conn.read_exact(&mut choice)?;
        if choice[0] != 1 {
            bail!("viewer chose an unsupported security type {}", choice[0]);
        }
        if minor >= 8 {
            conn.write_all(&0u32.to_be_bytes())?;
        }
    }
    let mut shared_flag = [0u8];
    conn.read_exact(&mut shared_flag)?;

    let mut init = Vec::new();
    init.extend_from_slice(&(frame.width as u16).to_be_bytes());
    init.extend_from_slice(&(frame.height as u16).to_be_bytes());
    init.extend_from_slice(&PixelFormat::NATIVE.to_bytes());
    init.extend_from_slice(&(name.len() as u32).to_be_bytes());
    init.extend_from_slice(name.as_bytes());
    conn.write_all(&init)?;
    Ok(())
}

/// What the input thread works with.
struct ViewerContext {
    frames: Arc<Frames>,
    input: Arc<dyn Input>,
    resize: Option<Arc<dyn Resize>>,
    sound: Arc<Sound>,
    clipboard: Arc<Clipboard>,
    layout: Arc<crate::layout::Follower>,
    writer: Arc<Mutex<UnixStream>>,
    viewer: u64,
    shares: Arc<Shares>,
    viewers: Arc<Viewers>,
    traffic: Arc<Traffic>,
    peer: Arc<Peer>,
    /// The viewer's last clipboard offer.
    last_offer: Arc<std::sync::atomic::AtomicU32>,
}

/// A clipboard message from a viewer that takes every format.
fn rich_clipboard(said: Said, ctx: &ViewerContext) {
    use std::sync::atomic::Ordering;
    let (peer, clip) = (ctx.peer.clone(), ctx.clipboard.clone());
    match said {
        Said::Offer { offer, mut formats } if clip.takes() => {
            ctx.last_offer.store(offer, Ordering::SeqCst);
            let (last, viewer) = (ctx.last_offer.clone(), ctx.viewer);
            std::thread::spawn(move || {
                // Text straight away: it stays when the viewer goes.
                let text = (formats & clipboard::TEXT != 0).then(|| peer.fetch_all(offer, clipboard::TEXT)).flatten();
                let text = text.map(|t| String::from_utf8_lossy(&t).into_owned());
                if text.is_none() {
                    formats &= !clipboard::TEXT;
                }
                if formats != 0 && last.load(Ordering::SeqCst) == offer {
                    clip.viewer_offers(viewer, text, formats, Some(Arc::new(rich::Copied::new(peer, offer))));
                }
            });
        }
        Said::Request { transfer, offer, format } => {
            std::thread::spawn(move || peer.serve(transfer, |w| clip.give_viewer(offer, format, w)));
        }
        _ => {}
    }
}

fn read_messages(conn: UnixStream, shared: &Mutex<Shared>, ctx: &ViewerContext, vnc: &mut VncInput) -> Result<()> {
    let (frames, input, resize, sound) = (&*ctx.frames, &*ctx.input, ctx.resize.as_deref(), &*ctx.sound);
    let mut conn = Counted { inner: conn, count: 0 };
    // What the last message was, and the count before it.
    let (mut class, mut counted) = (In::Other, 0);
    let mut kind = [0u8];
    // The microphone as Opus (made when it first comes).
    let mut mic_opus: Option<opus::Decoder> = None;
    // The scale this viewer asked for (None: it never did).
    let mut viewer_scale: Option<f64> = None;
    let mut mic_pcm = vec![0i16; 5760];
    loop {
        ctx.traffic.received(class, (conn.count - counted) as usize);
        counted = conn.count;
        if conn.read(&mut kind)? == 0 {
            return Ok(());
        }
        class = match kind[0] {
            4 | 5 => In::Input,
            6 => In::Clipboard,
            _ => In::Other,
        };
        match kind[0] {
            0 => {
                // SetPixelFormat
                let mut b = [0u8; 19];
                conn.read_exact(&mut b)?;
                let f = PixelFormat::from_bytes(b[3..19].try_into().unwrap())?;
                shared.lock().unwrap().format = f;
            }
            2 => {
                // SetEncodings
                let mut b = [0u8; 3];
                conn.read_exact(&mut b)?;
                let n = u16::from_be_bytes([b[1], b[2]]) as usize;
                let mut e = vec![0u8; n * 4];
                conn.read_exact(&mut e)?;
                let mut s = shared.lock().unwrap();
                let before = s.encodings_known.then(|| Level::of(&s.encodings));
                s.encodings = e.as_chunks::<4>().0.iter().map(|c| i32::from_be_bytes(*c)).collect();
                s.encodings_known = true;
                // Said before the first picture, so that the viewer does not
                // take up the old clipboard messages meanwhile.
                let hello = !s.rich_clipboard && s.encodings.contains(&rich::ENCODING);
                s.rich_clipboard |= hello;
                let level = Level::of(&s.encodings);
                drop(s);
                if hello {
                    ctx.peer.hello();
                }
                if before.is_some_and(|b| b != level) || (before.is_none() && level != Level::Auto) {
                    eprintln!("viewer asks for picture quality: {}", level.name());
                }
            }
            3 => {
                // FramebufferUpdateRequest (the area is ignored: the whole
                // screen is always considered)
                let mut b = [0u8; 9];
                conn.read_exact(&mut b)?;
                let mut s = shared.lock().unwrap();
                let incremental = b[0] != 0 && s.request.is_none_or(|r| r.incremental);
                s.request = Some(Request { incremental });
                drop(s);
                frames.nudge();
            }
            4 => {
                // KeyEvent
                let mut b = [0u8; 7];
                conn.read_exact(&mut b)?;
                vnc.key(input, u32::from_be_bytes(b[3..7].try_into().unwrap()), b[0] != 0);
            }
            5 => {
                // PointerEvent
                let mut b = [0u8; 5];
                conn.read_exact(&mut b)?;
                let x = u16::from_be_bytes([b[1], b[2]]);
                let y = u16::from_be_bytes([b[3], b[4]]);
                vnc.pointer(input, b[0], x, y);
            }
            6 => {
                // ClientCutText: Latin-1 text, or (length negated) an
                // Extended Clipboard message.
                let mut b = [0u8; 7];
                conn.read_exact(&mut b)?;
                let len = i32::from_be_bytes(b[3..7].try_into().unwrap());
                let size = len.unsigned_abs() as usize;
                if size > clipboard::MAX_TEXT + 1024 {
                    std::io::copy(&mut (&mut conn).take(size as u64), &mut std::io::sink())?;
                    eprintln!("clipboard: the viewer sent too much ({size} bytes)");
                    continue;
                }
                let mut data = vec![0u8; size];
                conn.read_exact(&mut data)?;
                if len >= 0 {
                    ctx.clipboard.viewer_copied(ctx.viewer, clipboard::from_latin1(&data));
                } else if size >= 4 {
                    extended_clipboard(&data, shared, ctx)?;
                }
            }
            255 => {
                // QEMU: only its audio messages (1).
                let mut b = [0u8; 3];
                conn.read_exact(&mut b)?;
                if b[0] != 1 {
                    bail!("unknown QEMU message {} from the viewer", b[0]);
                }
                match u16::from_be_bytes([b[1], b[2]]) {
                    0 => shared.lock().unwrap().sound_on = true,
                    1 => shared.lock().unwrap().sound_on = false,
                    2 => {
                        let mut f = [0u8; 6];
                        conn.read_exact(&mut f)?;
                        let (format, channels, rate) = (f[0], f[1], u32::from_be_bytes(f[2..6].try_into().unwrap()));
                        let ok = (format, channels as u32, rate) == (QEMU_AUDIO_S16, audio::CHANNELS, audio::RATE);
                        if !ok {
                            eprintln!("viewer asks for sound as format {format}, {channels} channels, {rate} Hz: not offered");
                        }
                        shared.lock().unwrap().sound_format_ok = ok;
                    }
                    op => bail!("unknown QEMU audio message {op} from the viewer"),
                }
            }
            MSG_ENT => {
                // Entanglement: [op, id, 0, length, data].
                let mut b = [0u8; 7];
                conn.read_exact(&mut b)?;
                let (op, id) = (b[0], b[1]);
                class = match op {
                    ENT_MIC_DATA | ENT_MIC_OPUS => In::Microphone,
                    ENT_SHARE | ENT_SHARE_DATA | ENT_UNSHARE => In::Files,
                    rich::FROM_VIEWER => In::Clipboard,
                    _ => In::Other,
                };
                let len = u32::from_be_bytes(b[3..7].try_into().unwrap()) as usize;
                if len > 1 << 20 {
                    bail!("the viewer sent an Entanglement message too large");
                }
                let mut data = vec![0u8; len];
                conn.read_exact(&mut data)?;
                match op {
                    ENT_MIC_DATA => sound.speak(&data),
                    ENT_MIC_OPUS => {
                        if mic_opus.is_none() {
                            if crate::trace() {
                                eprintln!("microphone: Opus");
                            }
                            mic_opus = Some(opus::Decoder::new(audio::RATE, opus::Channels::Mono)?);
                        }
                        match mic_opus.as_mut().unwrap().decode(&data, &mut mic_pcm, false) {
                            Ok(n) => sound.speak(&mic_pcm[..n].iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>()),
                            Err(e) => eprintln!("microphone: a bad Opus packet: {e}"),
                        }
                    }
                    ENT_SHARE => ctx.shares.start(id, &String::from_utf8_lossy(&data)),
                    ENT_SHARE_DATA => ctx.shares.data(id, &data),
                    ENT_UNSHARE => ctx.shares.stop(id),
                    rich::FROM_VIEWER => {
                        if let Some(said) = ctx.peer.received(id, &data) {
                            rich_clipboard(said, ctx);
                        }
                    }
                    ENT_LAYOUT => {
                        // It runs programs: not in the way of input.
                        let (layout, name) = (ctx.layout.clone(), String::from_utf8_lossy(&data).into_owned());
                        std::thread::spawn(move || layout.follow(&name));
                    }
                    ENT_SCALE if data.len() == 2 => {
                        let s = (u16::from_be_bytes([data[0], data[1]]) as f64 / 100.0).clamp(*SCALE_RANGE.start(), *SCALE_RANGE.end());
                        eprintln!("viewer asks for scale {s}");
                        viewer_scale = Some(s);
                        if let Some(r) = resize {
                            match r.set_scale(s) {
                                Ok(()) => ctx.viewers.set_scale(s),
                                Err(e) => eprintln!("cannot set the scale to {s}: {e:#}"),
                            }
                        }
                    }
                    op => bail!("unknown Entanglement message {op} from the viewer"),
                }
            }
            MSG_CONTINUOUS => {
                // EnableContinuousUpdates: on or off (the area is ignored:
                // the whole screen is always considered). Off is answered
                // with EndOfContinuousUpdates.
                let mut b = [0u8; 9];
                conn.read_exact(&mut b)?;
                let on = b[0] != 0;
                let mut s = shared.lock().unwrap();
                if !s.continuous_offered {
                    bail!("the viewer turned on continuous updates without being offered them");
                }
                if s.continuous != on {
                    eprintln!("continuous updates {}", if on { "on" } else { "off" });
                }
                s.continuous = on;
                drop(s);
                if !on {
                    ctx.traffic.sent(Out::Other, 1);
                    ctx.writer.lock().unwrap().write_all(&[MSG_CONTINUOUS])?;
                }
                frames.nudge();
            }
            MSG_FENCE => {
                // A fence: the answer to the agent's (round trips), or the
                // viewer's own, answered at once (messages are taken in
                // order, which is what its flags ask for).
                let mut b = [0u8; 8];
                conn.read_exact(&mut b)?;
                let flags = u32::from_be_bytes(b[3..7].try_into().unwrap());
                let len = b[7] as usize;
                if len > 64 {
                    bail!("the viewer sent a fence too large");
                }
                let mut payload = vec![0u8; len];
                conn.read_exact(&mut payload)?;
                if flags & FENCE_REQUEST != 0 {
                    let m = fence_message(flags & FENCE_BLOCKS, &payload);
                    ctx.traffic.sent(Out::Other, m.len());
                    ctx.writer.lock().unwrap().write_all(&m)?;
                } else {
                    ctx.traffic.quality.answered(&payload);
                    // More may go now (continuous updates).
                    frames.nudge();
                }
            }
            251 => {
                // SetDesktopSize: one screen of the size the viewer wants.
                let mut b = [0u8; 7];
                conn.read_exact(&mut b)?;
                let w = u16::from_be_bytes([b[1], b[2]]) as usize;
                let h = u16::from_be_bytes([b[3], b[4]]) as usize;
                let mut screens = vec![0u8; b[5] as usize * 16];
                conn.read_exact(&mut screens)?;
                let valid = b[5] == 1 && w >= MIN_SIZE.0 && h >= MIN_SIZE.1 && w <= MAX_SIDE && h <= MAX_SIDE;
                // A viewer that does not set the scale sees the desktop
                // at 100 %, as before scales existed.
                if valid
                    && viewer_scale.is_none()
                    && let Some(r) = resize
                {
                    match r.set_scale(1.0) {
                        Ok(()) => ctx.viewers.set_scale(1.0),
                        Err(e) => eprintln!("cannot set the scale to 1: {e:#}"),
                    }
                }
                let result = match resize {
                    None => Err(1),
                    Some(_) if !valid => Err(3),
                    Some(r) => r.resize(w as u32, h as u32).map_err(|e| {
                        eprintln!("cannot resize the screen to {w}×{h}: {e:#}");
                        2
                    }),
                };
                eprintln!("viewer asks for a {w}×{h} screen{}", match result {
                    Ok((gw, gh)) if (gw as usize, gh as usize) != (w, h) => format!(": {gw}×{gh}"),
                    Ok(_) => String::new(),
                    Err(s) => format!(": refused ({s})"),
                });
                let mut s = shared.lock().unwrap();
                match result {
                    Ok((gw, gh)) => s.resize_asked = Some((gw as usize, gh as usize, Instant::now())),
                    Err(st) => s.resize_refused = Some(st),
                }
                drop(s);
                frames.nudge();
            }
            k => bail!("unknown message type {k} from the viewer"),
        }
    }
}

/// An Extended Clipboard message from the viewer (flags, then the rest).
fn extended_clipboard(data: &[u8], shared: &Mutex<Shared>, ctx: &ViewerContext) -> Result<()> {
    use clipboard::*;
    let flags = u32::from_be_bytes(data[..4].try_into().unwrap());
    let text = flags & EXT_TEXT != 0;
    // Capabilities list every action the viewer takes; other messages
    // carry one action.
    let action = if flags & EXT_CAPS != 0 { EXT_CAPS } else { flags & EXT_ACTIONS };
    let reply = match action {
        EXT_CAPS => {
            shared.lock().unwrap().clip_caps = flags;
            None
        }
        // The viewer pastes: give the session's text.
        EXT_REQUEST if text => ctx.clipboard.for_viewers().1.map(|t| server_message(EXT_PROVIDE | EXT_TEXT, &provide_payload(&t))),
        EXT_PEEK => Some(server_message(EXT_NOTIFY | if ctx.clipboard.for_viewers().1.is_some() { EXT_TEXT } else { 0 }, &[])),
        // The viewer copied text: take it straight away.
        EXT_NOTIFY if text => Some(server_message(EXT_REQUEST | EXT_TEXT, &[])),
        EXT_PROVIDE if text => {
            match read_provide(&data[4..]) {
                Some(t) => ctx.clipboard.viewer_copied(ctx.viewer, t),
                None => eprintln!("clipboard: the viewer's text could not be read"),
            }
            None
        }
        _ => None,
    };
    if let Some(m) = reply {
        ctx.traffic.sent(Out::Clipboard, m.len());
        ctx.writer.lock().unwrap().write_all(&m)?;
    }
    Ok(())
}

/// Sends what the speakers play while the viewer wants it, asks for the
/// viewer's microphone while an application records, and tells the viewer
/// about the clipboard.
#[allow(clippy::too_many_arguments)]
fn send_extras(
    pieces: &std::sync::mpsc::Receiver<Arc<[u8]>>,
    sound: &Sound,
    clip: &Clipboard,
    peer: &Peer,
    viewer: u64,
    shared: &Mutex<Shared>,
    writer: &Mutex<UnixStream>,
    traffic: &Traffic,
) -> Result<()> {
    use std::sync::mpsc::RecvTimeoutError;
    let mut playing = false;
    let mut mic_asked = false;
    let mut silent_since = Instant::now();
    let mut caps_sent = false;
    let mut files_offered = false;
    let mut opus_offered = false;
    let mut layout_offered = false;
    let mut scale_offered = false;
    let mut opus_out: Option<OpusOut> = None;
    let mut clip_serial = 0;
    let mut quality_sent: Option<Instant> = None;
    let mut msg = Vec::new();
    loop {
        let piece = pieces.recv_timeout(Duration::from_millis(200));
        let (on, mic, known, ext, viewer_caps, opus, fences, show_quality, level) = {
            let s = shared.lock().unwrap();
            if s.gone {
                return Ok(());
            }
            let opus = s.encodings.contains(&ENC_ENT_OPUS);
            let has = |e| s.encodings_known && s.encodings.contains(&e);
            (s.sound_on && s.sound_format_ok, s.mic_offered, s.encodings_known, s.encodings.contains(&ENC_EXT_CLIPBOARD), s.clip_caps, opus, has(ENC_FENCE), has(ENC_ENT_QUALITY), Level::of(&s.encodings))
        };
        msg.clear();
        // Round trips: a fence when one is due; the viewer shown how the
        // connection is.
        if fences && let Some(f) = traffic.quality.plain_fence() {
            msg.extend_from_slice(&f);
        }
        if fences {
            let mut s = shared.lock().unwrap();
            if !s.continuous_offered && s.encodings.contains(&ENC_CONTINUOUS) {
                s.continuous_offered = true;
                msg.push(MSG_CONTINUOUS);
            }
        }
        if show_quality && quality_sent.is_none_or(|t| t.elapsed() >= QUALITY_EVERY) {
            quality_sent = Some(Instant::now());
            let text = crate::quality::viewer_text(&traffic.quality.summary(), traffic.sending_kbit(), &level.viewer_name(&traffic.quality, traffic.sending_kbit()));
            msg.extend_from_slice(&[MSG_ENT, ENT_QUALITY, 0, 0]);
            msg.extend_from_slice(&(text.len() as u32).to_be_bytes());
            msg.extend_from_slice(text.as_bytes());
        }
        if known && opus && !opus_offered {
            opus_offered = true;
            msg.extend_from_slice(&[MSG_ENT, ENT_OPUS_OFFER, 0, 0]);
        }
        if known && !layout_offered {
            layout_offered = true;
            if shared.lock().unwrap().encodings.contains(&ENC_ENT_LAYOUT) {
                msg.extend_from_slice(&[MSG_ENT, ENT_LAYOUT_OFFER, 0, 0]);
            }
        }
        if known && !scale_offered {
            scale_offered = true;
            if shared.lock().unwrap().encodings.contains(&ENC_ENT_SCALE) {
                msg.extend_from_slice(&[MSG_ENT, ENT_SCALE_OFFER, 0, 0]);
            }
        }
        if known && !files_offered {
            files_offered = true;
            if shared.lock().unwrap().encodings.contains(&ENC_ENT_FILES) && files::available() {
                msg.extend_from_slice(&[MSG_ENT, ENT_FILES_OFFER, 0, 0]);
            }
        }
        let every_format = shared.lock().unwrap().rich_clipboard;
        if known && ext && !every_format && !caps_sent {
            msg.extend_from_slice(&clipboard::caps());
            caps_sent = true;
        }
        // The clipboard changed (not by this viewer): once the viewer has
        // said what it takes.
        let clip_from = msg.len();
        let (serial, text, origin) = clip.for_viewers();
        if every_format {
            let (serial, formats, origin) = clip.offer_for_viewers();
            if serial != clip_serial {
                clip_serial = serial;
                if formats != 0 && origin != Some(viewer) {
                    peer.offer(serial as u32, formats);
                }
            }
        } else if serial != clip_serial && known && (!ext || viewer_caps != 0) {
            clip_serial = serial;
            if let Some(t) = text.filter(|_| origin != Some(viewer)) {
                use clipboard::*;
                if !ext {
                    let latin = to_latin1(&t);
                    msg.extend_from_slice(&[3, 0, 0, 0]);
                    msg.extend_from_slice(&(latin.len() as u32).to_be_bytes());
                    msg.extend_from_slice(&latin);
                } else if viewer_caps & EXT_NOTIFY != 0 {
                    msg.extend_from_slice(&server_message(EXT_NOTIFY | EXT_TEXT, &[]));
                } else if viewer_caps & EXT_PROVIDE != 0 {
                    msg.extend_from_slice(&server_message(EXT_PROVIDE | EXT_TEXT, &provide_payload(&t)));
                }
            }
        }
        let clip_bytes = msg.len() - clip_from;
        if piece.is_ok() {
            silent_since = Instant::now();
        }
        if let (Err(RecvTimeoutError::Timeout), Some(o)) = (&piece, &mut opus_out) {
            o.discard();
        }
        if mic && sound.mic_wanted() != mic_asked {
            mic_asked = !mic_asked;
            msg.extend_from_slice(&[MSG_ENT, if mic_asked { ENT_MIC_START } else { ENT_MIC_STOP }, 0, 0]);
        }
        let sound_from = msg.len();
        match piece {
            Ok(data) if on => {
                if !playing {
                    if crate::trace() {
                        eprintln!("sound to a viewer: {}", if opus { "Opus" } else { "PCM" });
                    }
                    msg.extend_from_slice(&[255, 1, 0, 1]); // begin
                    playing = true;
                }
                if opus {
                    if opus_out.is_none() {
                        opus_out = Some(OpusOut::new(level.resolve(&traffic.quality, traffic.sending_kbit()).opus_bitrate())?);
                    }
                    let o = opus_out.as_mut().unwrap();
                    o.set_bitrate(level.resolve(&traffic.quality, traffic.sending_kbit()).opus_bitrate())?;
                    let t0 = crate::cpu::thread();
                    o.push(&data, &mut msg)?;
                    traffic.cpu(Codec::Opus, crate::cpu::thread().saturating_sub(t0));
                } else {
                    msg.extend_from_slice(&[255, 1, 0, 2]);
                    msg.extend_from_slice(&(data.len() as u32).to_be_bytes());
                    msg.extend_from_slice(&data);
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            // Turned off, or a pause.
            _ if playing && (!on || silent_since.elapsed() > SOUND_PAUSE) => {
                msg.extend_from_slice(&[255, 1, 0, 0]); // end
                playing = false;
            }
            _ => {}
        }
        if !msg.is_empty() {
            let sound_bytes = msg.len() - sound_from;
            traffic.sent(Out::Sound, sound_bytes);
            traffic.sent(Out::Clipboard, clip_bytes);
            traffic.sent(Out::Other, msg.len() - sound_bytes - clip_bytes);
            writer.lock().unwrap().write_all(&msg)?;
        }
        traffic.write(false);
    }
}

fn send_updates(writer: &Mutex<UnixStream>, shared: &Mutex<Shared>, server: &Server, mut width: usize, mut height: usize, traffic: &Arc<Traffic>) -> Result<()> {
    let mut zrle = zrle::Encoder::new();
    let mut video = Video::default();
    let mut sent: Option<Arc<Frame>> = None;
    // The pointer as last sent: its serial (drawn into the picture) and
    // its shape's serial.
    let (mut sent_pointer, mut sent_shape) = (0, 0);
    let mut out = Vec::new();
    let mut last_update = Instant::now() - Duration::from_secs(1);
    // What automatic picture quality last meant (Auto: not yet).
    let mut auto_level = Level::Auto;
    loop {
        let (request, format, encoding, cursor_enc, desktop_size, ext, announce, refused, asked, offer_sound, offer_mic, h264, fences, level, continuous, tight) = {
            let mut s = shared.lock().unwrap();
            if s.gone {
                return Ok(());
            }
            let ext = s.encodings.contains(&ENC_EXT_DESKTOP_SIZE);
            (
                s.request,
                s.format,
                s.encoding(),
                s.cursor_encoding(),
                s.encodings.contains(&ENC_DESKTOP_SIZE),
                ext,
                ext && !s.announced,
                s.resize_refused.take(),
                s.resize_asked,
                s.encodings.contains(&ENC_QEMU_AUDIO) && !s.sound_offered,
                s.encodings.contains(&ENC_ENT_MICROPHONE) && !s.mic_offered,
                s.encodings.contains(&ENC_OPEN_H264),
                s.encodings.contains(&ENC_FENCE),
                Level::of(&s.encodings),
                s.continuous,
                // JPEG needs true colour of 24 bits in 32.
                s.encodings.contains(&crate::jpeg::ENC_TIGHT) && s.format.true_colour && s.format.bits_per_pixel == 32 && s.format.depth == 24,
            )
        };
        // Automatic: balanced, or less data while the connection is slow.
        let asked_level = level;
        let level = level.resolve(&traffic.quality, traffic.sending_kbit());
        if asked_level == Level::Auto && level != auto_level {
            if auto_level != Level::Auto || level != Level::Balanced {
                eprintln!("picture quality (automatic): {} ({})", level.name(), traffic.quality.auto_why());
            }
            auto_level = level;
        }
        // Continuous updates: as if asked (for a change), while the
        // connection takes more.
        let request = match request {
            None if continuous => {
                if !traffic.quality.may_send() {
                    server.frames.wait(u64::MAX, Duration::from_millis(3));
                    continue;
                }
                Some(Request { incremental: true })
            }
            r => r,
        };
        // A refused size request is answered straight away, with the
        // screen as it is.
        let timed_out = asked.is_some_and(|(w, h, t)| (w, h) != (width, height) && t.elapsed() > RESIZE_TIMEOUT);
        if timed_out {
            shared.lock().unwrap().resize_asked = None;
        }
        if let Some(status) = refused.or(timed_out.then_some(2)) {
            if ext {
                out.clear();
                out.extend_from_slice(&[0, 0, 0, 1]);
                ext_size_rect(&mut out, 1, status, width, height);
                traffic.sent(Out::Other, out.len());
                writer.lock().unwrap().write_all(&out)?;
            }
            continue;
        }

        let latest = server.frames.latest();
        let Some(frame) = latest.filter(|_| request.is_some()) else {
            server.frames.wait(u64::MAX, Duration::from_millis(30));
            continue;
        };
        let request = request.unwrap();
        // Less data: not more than so many pictures a second.
        let since = last_update.elapsed();
        if since < level.min_interval() {
            std::thread::sleep(level.min_interval() - since);
            continue;
        }
        let new_size = frame.width != width || frame.height != height;
        if new_size && !desktop_size && !ext {
            bail!("the screen size changed and the viewer cannot follow");
        }
        // This viewer's size request, now done.
        let answered = asked.is_some_and(|(w, h, _)| (w, h) == (frame.width, frame.height));

        let pointer = server.frames.pointer();
        let shape_due = cursor_enc.is_some() && pointer.shape.is_some() && pointer.shape_serial != sent_shape;
        let drawn = cursor_enc.is_none() && pointer.shape.is_some();
        let pointer_moved = drawn && pointer.serial != sent_pointer;
        let still = video.still();
        let rects = match &sent {
            Some(old) if request.incremental && !new_size => {
                if old.serial == frame.serial
                    && !pointer_moved
                    && !shape_due
                    && !announce
                    && !answered
                    && !offer_sound
                    && !offer_mic
                    && !still
                {
                    server.frames.wait(frame.serial, Duration::from_millis(30));
                    continue;
                }
                None
            }
            _ => Some(vec![(0, 0, frame.width, frame.height)]),
        };
        let frame = if drawn { Arc::new(pointer.draw_into(&frame)) } else { frame };
        let mut rects = match rects {
            Some(r) => r,
            // Still again: everything once more, without loss.
            None if still && sent.as_ref().is_some_and(|old| old.serial == frame.serial) => {
                if crate::trace() {
                    eprintln!("moving pictures: still, lossless");
                }
                video.on = false;
                // Moving again later starts from nothing.
                video.recent.clear();
                vec![(0, 0, frame.width, frame.height)]
            }
            None => changed_areas(sent.as_ref().unwrap(), &frame),
        };
        // Lossy pictures for movement: H.264, or else JPEG (Tight).
        let use_h264 = h264 && !video.failed && crate::h264::encoder(frame.width & !1, frame.height & !1).is_some();
        let use_jpeg = !use_h264 && tight && !video.jpeg_failed;
        if request.incremental && !new_size && !rects.is_empty() && !(still && !video.on) {
            let changed: usize = rects.iter().map(|r| r.2 * r.3).sum();
            video.observe(changed as f64 / (frame.width * frame.height) as f64, use_h264 || use_jpeg, level);
        }
        // Moving pictures: the screen in H.264 (an even size), and the odd
        // column or row, if any, in ZRLE.
        let mut h264_rect: Option<(usize, usize, Vec<Vec<u8>>, u32)> = None;
        if video.on && !rects.is_empty() && use_h264 {
            let (w, h) = (frame.width & !1, frame.height & !1);
            if video.encoder.as_ref().is_none_or(|e| (e.width, e.height) != (w, h) || e.share != level.h264_share()) {
                video.encoder = None;
                match crate::h264::Encoder::new(w, h, level.h264_share(), Some(traffic.clone())) {
                    Ok(e) => video.encoder = Some(e),
                    Err(e) => {
                        eprintln!("H.264: {e:#}");
                        video.failed = true;
                        video.on = false;
                    }
                }
            }
            if let Some(enc) = &mut video.encoder {
                match enc.encode(&frame, w, h) {
                    Ok(aus) => {
                        // 1: the viewer starts this rectangle's decoder afresh.
                        let flags = if enc.fresh { 1 } else { 0 };
                        enc.fresh = false;
                        h264_rect = Some((w, h, aus, flags));
                        rects.clear();
                        if frame.width > w {
                            rects.push((w, 0, 1, frame.height));
                        }
                        if frame.height > h {
                            rects.push((0, h, w, 1));
                        }
                    }
                    Err(e) => {
                        eprintln!("H.264: {e:#}");
                        video.encoder = None;
                        video.failed = true;
                        video.on = false;
                    }
                }
            }
        }
        // Or JPEG: the changed area (as strips), in one go.
        let mut jpeg: Option<(Vec<u8>, usize)> = None;
        if video.on && !rects.is_empty() && use_jpeg {
            let x0 = rects.iter().map(|r| r.0).min().unwrap();
            let y0 = rects.iter().map(|r| r.1).min().unwrap();
            let x1 = rects.iter().map(|r| r.0 + r.2).max().unwrap();
            let y1 = rects.iter().map(|r| r.1 + r.3).max().unwrap();
            let mut data = Vec::new();
            let t0 = crate::cpu::thread();
            let r = crate::jpeg::encode(&frame, (x0, y0, x1 - x0, y1 - y0), level.jpeg_quality(), &mut data);
            traffic.cpu(Codec::Jpeg, crate::cpu::thread().saturating_sub(t0));
            match r {
                Ok(()) => {
                    jpeg = Some((data, crate::jpeg::strips(x1 - x0)));
                    rects.clear();
                }
                Err(e) => {
                    eprintln!("JPEG: {e:#}");
                    video.jpeg_failed = true;
                    video.on = false;
                }
            }
        }
        sent_pointer = pointer.serial;
        let size_rect = new_size || announce || answered;
        if rects.is_empty() && h264_rect.is_none() && jpeg.is_none() && !size_rect && !shape_due && !offer_sound && !offer_mic {
            sent = Some(frame);
            continue;
        }

        out.clear();
        out.extend_from_slice(&[0, 0]);
        let count = rects.len() + h264_rect.as_ref().map_or(0, |r| r.2.len()) + jpeg.as_ref().map_or(0, |j| j.1) + size_rect as usize + shape_due as usize + offer_sound as usize + offer_mic as usize;
        out.extend_from_slice(&(count as u16).to_be_bytes());
        if offer_mic {
            rect_header(&mut out, 0, 0, frame.width, frame.height, ENC_ENT_MICROPHONE);
            shared.lock().unwrap().mic_offered = true;
        }
        if offer_sound {
            rect_header(&mut out, 0, 0, frame.width, frame.height, ENC_QEMU_AUDIO);
            shared.lock().unwrap().sound_offered = true;
        }
        if shape_due && let (Some(shape), Some(enc)) = (&pointer.shape, cursor_enc) {
            cursor_rect(&mut out, shape, enc, &format);
            sent_shape = pointer.shape_serial;
        }
        if size_rect {
            if ext {
                ext_size_rect(&mut out, if answered { 1 } else { 0 }, 0, frame.width, frame.height);
            } else {
                rect_header(&mut out, 0, 0, frame.width, frame.height, ENC_DESKTOP_SIZE);
            }
            width = frame.width;
            height = frame.height;
            let mut s = shared.lock().unwrap();
            s.announced |= ext;
            if answered {
                s.resize_asked = None;
            }
        }
        if let Some((data, _)) = &jpeg {
            out.extend_from_slice(data);
        }
        if let Some((w, h, aus, flags)) = &h264_rect {
            // Open H.264: length, flags, then the H.264 data; one access
            // unit a rectangle, decoded in order.
            for (i, au) in aus.iter().enumerate() {
                rect_header(&mut out, 0, 0, *w, *h, ENC_OPEN_H264);
                out.extend_from_slice(&(au.len() as u32).to_be_bytes());
                out.extend_from_slice(&(if i == 0 { *flags } else { 0 }).to_be_bytes());
                out.extend_from_slice(au);
            }
        }
        let t0 = crate::cpu::thread();
        for &(x, y, w, h) in &rects {
            rect_header(&mut out, x, y, w, h, encoding);
            if encoding == ENC_ZRLE {
                zrle.encode(&frame, (x, y, w, h), &format, &mut out);
            } else {
                for row in y..y + h {
                    for &p in &frame.row(row)[x..x + w] {
                        format.put(p, &mut out);
                    }
                }
            }
        }
        if !rects.is_empty() {
            traffic.cpu(if encoding == ENC_ZRLE { Codec::Zrle } else { Codec::Raw }, crate::cpu::thread().saturating_sub(t0));
        }
        // The request is answered; the viewer sends the next one when
        // it has drawn this update.
        shared.lock().unwrap().request = None;
        if crate::trace() {
            let pixels: usize = rects.iter().map(|r| r.2 * r.3).sum();
            let kind = if h264_rect.is_some() { "H.264" } else if jpeg.is_some() { "JPEG" } else if encoding == ENC_ZRLE { "ZRLE" } else { "raw" };
            eprintln!("update: {} areas, {pixels} pixels, {} bytes ({kind})", rects.len(), out.len());
        }
        traffic.sent(Out::Picture, out.len());
        traffic.update(h264_rect.is_some(), jpeg.is_some(), frame.width, frame.height, server.viewers.scale());
        // A large update: a fence straight behind it tells how long it
        // took to get through (the throughput).
        traffic.quality.sent_update(out.len());
        let fence = if fences { traffic.quality.update_fence(continuous) } else { None };
        if let Some(f) = &fence {
            traffic.sent(Out::Other, f.len());
            out.extend_from_slice(f);
        }
        writer.lock().unwrap().write_all(&out)?;
        last_update = Instant::now();
        sent = Some(frame);
    }
}

/// The pointer's shape. Cursor With Alpha: premultiplied RGBA after an
/// encoding (raw); Cursor: pixels in the viewer's format, then a mask of
/// the pixels that are drawn (one bit each, rows rounded up to bytes).
fn cursor_rect(out: &mut Vec<u8>, c: &CursorShape, encoding: i32, format: &PixelFormat) {
    rect_header(out, c.hot_x, c.hot_y, c.width, c.height, encoding);
    if encoding == ENC_CURSOR_ALPHA {
        out.extend_from_slice(&ENC_RAW.to_be_bytes());
        out.extend_from_slice(&c.rgba);
        return;
    }
    let px = c.rgba.as_chunks::<4>().0;
    for p in px {
        let un = |v: u8| if p[3] == 0 { 0 } else { (v as u32 * 255 / p[3] as u32).min(255) };
        format.put(un(p[0]) << 16 | un(p[1]) << 8 | un(p[2]), out);
    }
    let row = c.width.div_ceil(8);
    for y in 0..c.height {
        let mut bits = vec![0u8; row];
        for x in 0..c.width {
            if px[y * c.width + x][3] >= 128 {
                bits[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&bits);
    }
}

/// ExtendedDesktopSize: the screen's size and its one screen. `reason` 0:
/// the desktop changed it, 1: this viewer asked; `status` 0: done.
fn ext_size_rect(out: &mut Vec<u8>, reason: u16, status: u16, w: usize, h: usize) {
    rect_header(out, reason as usize, status as usize, w, h, ENC_EXT_DESKTOP_SIZE);
    out.extend_from_slice(&[1, 0, 0, 0]); // one screen
    out.extend_from_slice(&0u32.to_be_bytes()); // its id
    out.extend_from_slice(&[0, 0, 0, 0]); // at 0, 0
    out.extend_from_slice(&(w as u16).to_be_bytes());
    out.extend_from_slice(&(h as u16).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes()); // flags
}

pub(crate) fn rect_header(out: &mut Vec<u8>, x: usize, y: usize, w: usize, h: usize, encoding: i32) {
    for v in [x, y, w, h] {
        out.extend_from_slice(&(v as u16).to_be_bytes());
    }
    out.extend_from_slice(&encoding.to_be_bytes());
}

/// The areas that differ between two frames of the same size, as
/// rectangles made of runs of changed 64×64 tiles in each row of tiles.
fn changed_areas(old: &Frame, new: &Frame) -> Vec<(usize, usize, usize, usize)> {
    let (w, h) = (new.width, new.height);
    let mut rects = Vec::new();
    for ty in (0..h).step_by(TILE) {
        let th = TILE.min(h - ty);
        let mut run: Option<usize> = None;
        for tx in (0..w).step_by(TILE).chain(std::iter::once(w)) {
            let dirty = tx < w && {
                let tw = TILE.min(w - tx);
                (ty..ty + th).any(|y| old.row(y)[tx..tx + tw] != new.row(y)[tx..tx + tw])
            };
            match (dirty, run) {
                (true, None) => run = Some(tx),
                (false, Some(start)) => {
                    rects.push((start, ty, tx - start, th));
                    run = None;
                }
                _ => {}
            }
        }
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_quality_levels() {
        assert_eq!(Level::of(&[ENC_ZRLE]), Level::Auto);
        // noVNC's default, 6.
        assert_eq!(Level::of(&[ENC_ZRLE, -26, -250]), Level::Auto);
        assert_eq!(Level::of(&[-25]), Level::Balanced);
        assert_eq!(Level::of(&[-23]), Level::Best);
        assert_eq!(Level::of(&[-30]), Level::LessData);
        // Not quality levels: compression levels (-256..), others.
        assert_eq!(Level::of(&[-256, -33, -22]), Level::Auto);
        let q = crate::quality::Quality::default();
        assert_eq!(Level::Auto.resolve(&q, 1000.0), Level::Balanced);
        assert_eq!(Level::Auto.viewer_name(&q, 1000.0), "auto-balanced");
        assert_eq!(Level::LessData.viewer_name(&q, 1000.0), "less");
    }

    #[test]
    fn viewers_note_keeps_since_when_the_size_changes() {
        let dir = std::env::temp_dir().join(format!("ent-viewers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v = Viewers::new(dir.join("viewers"));
        assert!(!v.text().contains("size"));
        v.change(1);
        let since = v.state.lock().unwrap().since;
        v.set_size(1152, 664);
        assert_eq!(v.text(), format!("viewers = 1\nsince = {since}\nsize = 1152x664\n"));
        v.change(-1);
        assert!(v.text().starts_with("viewers = 0\n") && v.text().ends_with("size = 1152x664\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn frame(w: usize, h: usize, serial: u64, f: impl Fn(usize, usize) -> u32) -> Frame {
        let pixels = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| f(x, y)).collect();
        Frame { width: w, height: h, pixels, serial }
    }

    #[test]
    fn sends_the_pointer_shape() {
        // 9×1, so the mask needs two bytes: opaque red, then transparent,
        // then half-transparent white (premultiplied 128).
        let mut rgba = vec![255, 0, 0, 255, 0, 0, 0, 0];
        rgba.extend([128, 128, 128, 128].repeat(7));
        let c = CursorShape { width: 9, height: 1, hot_x: 2, hot_y: 0, rgba };
        let mut out = Vec::new();
        cursor_rect(&mut out, &c, ENC_CURSOR_ALPHA, &PixelFormat::NATIVE);
        assert_eq!(&out[..12], &[0, 2, 0, 0, 0, 9, 0, 1, 0xff, 0xff, 0xfe, 0xc6]);
        assert_eq!(&out[12..16], &[0, 0, 0, 0]);
        assert_eq!(out.len(), 16 + 9 * 4);
        out.clear();
        cursor_rect(&mut out, &c, ENC_CURSOR, &PixelFormat::NATIVE);
        // Native pixels are B, G, R, 0; un-premultiplied white is 255.
        assert_eq!(&out[12..20], &[0, 0, 255, 0, 0, 0, 0, 0]);
        assert_eq!(&out[20..24], &[255, 255, 255, 0]);
        assert_eq!(&out[12 + 9 * 4..], &[0b1011_1111, 0b1000_0000]);
    }

    #[test]
    fn finds_changed_tiles() {
        let a = frame(200, 140, 1, |_, _| 0);
        let b = frame(200, 140, 2, |x, y| if (x == 70 && y == 5) || (x == 199 && y == 139) || (x == 140 && y == 5) { 1 } else { 0 });
        // Tiles 1 and 2 of the first row join into one area; the last tile
        // of the last row is cut to the screen's edge.
        assert_eq!(changed_areas(&a, &b), vec![(64, 0, 128, 64), (192, 128, 8, 12)]);
        assert!(changed_areas(&a, &a).is_empty());
    }

    /// A whole session through a socket pair: handshake, a full update, an
    /// incremental one with only the changed area, and input.
    #[test]
    fn talks_to_a_viewer() {
        use std::sync::Mutex as M;
        #[derive(Default)]
        struct Log(M<Vec<String>>);
        impl Input for Log {
            fn pointer_to(&self, x: f64, y: f64) {
                self.0.lock().unwrap().push(format!("move {x} {y}"));
            }
            fn button(&self, b: u32, p: bool) {
                self.0.lock().unwrap().push(format!("button {b:#x} {p}"));
            }
            fn scroll(&self, _: crate::input::Axis, s: i32) {
                self.0.lock().unwrap().push(format!("scroll {s}"));
            }
            fn key(&self, k: u32, p: bool) {
                self.0.lock().unwrap().push(format!("key {k:#x} {p}"));
            }
        }
        let frames = Arc::new(Frames::default());
        frames.publish(100, 70, vec![0x00102030; 100 * 70]);
        let log = Arc::new(Log::default());
        let server = Arc::new(Server {
            frames: frames.clone(),
            input: log.clone(),
            name: "test".into(),
            viewers: Arc::new(Viewers::none()),
            dir: std::env::temp_dir(),
            resize: None,
            sound: Default::default(),
            clipboard: Default::default(),
            layout: Arc::new(crate::layout::Follower::new(false, std::path::Path::new("/nonexistent/vnc.sock"))),
        });
        let (mut viewer, agent) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || handle(agent, &server));

        let mut buf = [0u8; 12];
        viewer.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"RFB 003.008\n");
        viewer.write_all(b"RFB 003.008\n").unwrap();
        let mut sec = [0u8; 2];
        viewer.read_exact(&mut sec).unwrap();
        assert_eq!(sec, [1, 1]);
        viewer.write_all(&[1]).unwrap();
        let mut ok = [0u8; 4];
        viewer.read_exact(&mut ok).unwrap();
        assert_eq!(ok, [0; 4]);
        viewer.write_all(&[1]).unwrap(); // shared
        let mut init = [0u8; 24];
        viewer.read_exact(&mut init).unwrap();
        assert_eq!(&init[0..4], &[0, 100, 0, 70]);
        let mut name = [0u8; 4];
        viewer.read_exact(&mut name).unwrap();
        assert_eq!(&name, b"test");

        // Full update, raw.
        viewer.write_all(&[3, 0, 0, 0, 0, 0, 0, 100, 0, 70]).unwrap();
        let mut head = [0u8; 4 + 12];
        viewer.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], &[0, 0, 0, 1]);
        assert_eq!(&head[4..12], &[0, 0, 0, 0, 0, 100, 0, 70]);
        assert_eq!(i32::from_be_bytes(head[12..16].try_into().unwrap()), ENC_RAW);
        let mut pixels = vec![0u8; 100 * 70 * 4];
        viewer.read_exact(&mut pixels).unwrap();
        assert_eq!(&pixels[..4], &[0x30, 0x20, 0x10, 0]);

        // Incremental: one pixel changes in the second tile of the second row.
        viewer.write_all(&[3, 1, 0, 0, 0, 0, 0, 100, 0, 70]).unwrap();
        let mut px = vec![0x00102030; 100 * 70];
        px[66 * 100 + 70] = 0x00ffffff;
        frames.publish(100, 70, px);
        viewer.read_exact(&mut head).unwrap();
        assert_eq!(&head[4..12], &[0, 64, 0, 64, 0, 36, 0, 6]);
        let mut pixels = vec![0u8; 36 * 6 * 4];
        viewer.read_exact(&mut pixels).unwrap();
        assert_eq!(&pixels[(2 * 36 + 6) * 4..(2 * 36 + 6) * 4 + 3], &[0xff, 0xff, 0xff]);

        // Input, then the viewer goes away with the button still down.
        viewer.write_all(&[5, 1, 0, 10, 0, 20]).unwrap();
        viewer.write_all(&[4, 1, 0, 0, 0, 0, 0, 0x61]).unwrap();
        drop(viewer);
        t.join().unwrap().unwrap();
        assert_eq!(
            *log.0.lock().unwrap(),
            ["move 10 20", "button 0x110 true", "key 0x61 true", "key 0x61 false", "button 0x110 false"]
        );
    }

    /// A viewer asks for another size: the desktop takes it, and the
    /// viewer gets the new size (reason 1, done) with a full picture.
    #[test]
    fn resizes_on_request() {
        struct Desk(Arc<Frames>);
        impl Resize for Desk {
            fn resize(&self, w: u32, h: u32) -> Result<(u32, u32)> {
                self.0.publish(w as usize, h as usize, vec![0; (w * h) as usize]);
                Ok((w, h))
            }
        }
        struct NoInput;
        impl Input for NoInput {
            fn pointer_to(&self, _: f64, _: f64) {}
            fn button(&self, _: u32, _: bool) {}
            fn scroll(&self, _: crate::input::Axis, _: i32) {}
            fn key(&self, _: u32, _: bool) {}
        }
        let frames = Arc::new(Frames::default());
        frames.publish(400, 300, vec![0; 400 * 300]);
        let server = Arc::new(Server {
            frames: frames.clone(),
            input: Arc::new(NoInput),
            name: "t".into(),
            viewers: Arc::new(Viewers::none()),
            dir: std::env::temp_dir(),
            resize: Some(Arc::new(Desk(frames.clone()))),
            sound: Default::default(),
            clipboard: Default::default(),
            layout: Arc::new(crate::layout::Follower::new(false, std::path::Path::new("/nonexistent/vnc.sock"))),
        });
        let (mut v, agent) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || handle(agent, &server));
        let mut skip = vec![0u8; 12];
        v.read_exact(&mut skip).unwrap();
        v.write_all(b"RFB 003.008\n").unwrap();
        let mut b = [0u8; 2];
        v.read_exact(&mut b).unwrap();
        v.write_all(&[1]).unwrap();
        let mut b = [0u8; 4];
        v.read_exact(&mut b).unwrap();
        v.write_all(&[1]).unwrap();
        let mut init = vec![0u8; 24 + 1];
        v.read_exact(&mut init).unwrap();

        // Raw and ExtendedDesktopSize; the first update announces the size.
        let mut enc = vec![2, 0, 0, 2];
        enc.extend(ENC_RAW.to_be_bytes());
        enc.extend(ENC_EXT_DESKTOP_SIZE.to_be_bytes());
        v.write_all(&enc).unwrap();
        v.write_all(&[3, 0, 0, 0, 0, 0, 1, 144, 1, 44]).unwrap();
        let mut head = [0u8; 4 + 12 + 20];
        v.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], &[0, 0, 0, 2]);
        assert_eq!(&head[4..12], &[0, 0, 0, 0, 1, 144, 1, 44]); // reason 0, 400×300
        assert_eq!(i32::from_be_bytes(head[12..16].try_into().unwrap()), ENC_EXT_DESKTOP_SIZE);
        let mut rest = vec![0u8; 12 + 400 * 300 * 4];
        v.read_exact(&mut rest).unwrap();

        // Ask for 640×480.
        let mut m = vec![251, 0, 2, 128, 1, 224, 1, 0];
        m.extend([0, 0, 0, 0, 0, 0, 0, 0, 2, 128, 1, 224, 0, 0, 0, 0]);
        v.write_all(&m).unwrap();
        v.write_all(&[3, 1, 0, 0, 0, 0, 2, 128, 1, 224]).unwrap();
        v.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], &[0, 0, 0, 2]);
        assert_eq!(&head[4..12], &[0, 1, 0, 0, 2, 128, 1, 224]); // reason 1, status 0
        assert_eq!(&head[16..20], &[1, 0, 0, 0]);
        drop(v);
        let _ = t.join();
    }

    /// Without a way to resize, the request is refused (status 1) and the
    /// size stays.
    #[test]
    fn refuses_resizing_when_fixed() {
        let frames = Arc::new(Frames::default());
        frames.publish(400, 300, vec![0; 400 * 300]);
        struct NoInput;
        impl Input for NoInput {
            fn pointer_to(&self, _: f64, _: f64) {}
            fn button(&self, _: u32, _: bool) {}
            fn scroll(&self, _: crate::input::Axis, _: i32) {}
            fn key(&self, _: u32, _: bool) {}
        }
        let server = Arc::new(Server {
            frames,
            input: Arc::new(NoInput),
            name: "t".into(),
            viewers: Arc::new(Viewers::none()),
            dir: std::env::temp_dir(),
            resize: None,
            sound: Default::default(),
            clipboard: Default::default(),
            layout: Arc::new(crate::layout::Follower::new(false, std::path::Path::new("/nonexistent/vnc.sock"))),
        });
        let (mut v, agent) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || handle(agent, &server));
        let mut skip = vec![0u8; 12];
        v.read_exact(&mut skip).unwrap();
        v.write_all(b"RFB 003.008\n").unwrap();
        let mut b = [0u8; 2];
        v.read_exact(&mut b).unwrap();
        v.write_all(&[1]).unwrap();
        let mut b = [0u8; 4];
        v.read_exact(&mut b).unwrap();
        v.write_all(&[1]).unwrap();
        let mut init = vec![0u8; 24 + 1];
        v.read_exact(&mut init).unwrap();
        let mut enc = vec![2, 0, 0, 1];
        enc.extend(ENC_EXT_DESKTOP_SIZE.to_be_bytes());
        v.write_all(&enc).unwrap();
        let mut m = vec![251, 0, 2, 128, 1, 224, 1, 0];
        m.extend([0u8; 16]);
        v.write_all(&m).unwrap();
        let mut head = [0u8; 4 + 12];
        v.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], &[0, 0, 0, 1]);
        assert_eq!(&head[4..12], &[0, 1, 0, 1, 1, 144, 1, 44]); // reason 1, status 1, 400×300
        drop(v);
        let _ = t.join();
    }

    #[test]
    fn opus_packets() {
        // 1.5 packets of a 440 Hz tone: one packet; the rest waits for
        // more, or is dropped.
        let pcm: Vec<u8> = (0..OPUS_FRAMES * 3 / 2)
            .flat_map(|i| {
                let v = ((i as f64 * 440.0 * std::f64::consts::TAU / 48000.0).sin() * 8000.0) as i16;
                [v, v]
            })
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let mut out = OpusOut::new(128_000).unwrap();
        let mut msg = Vec::new();
        out.push(&pcm, &mut msg).unwrap();
        let packets = |msg: &[u8]| {
            let mut v = Vec::new();
            let mut m = msg;
            while !m.is_empty() {
                assert_eq!(&m[..4], &[MSG_ENT, ENT_OPUS_SOUND, 0, 0]);
                let len = u32::from_be_bytes(m[4..8].try_into().unwrap()) as usize;
                v.push(m[8..8 + len].to_vec());
                m = &m[8 + len..];
            }
            v
        };
        assert_eq!(packets(&msg).len(), 1);
        assert_eq!(out.pending.len(), OPUS_FRAMES);
        let mut dec = opus::Decoder::new(48000, opus::Channels::Stereo).unwrap();
        let mut buf = vec![0i16; 5760 * 2];
        let n = dec.decode(&packets(&msg)[0], &mut buf, false).unwrap();
        assert_eq!(n, OPUS_FRAMES);
        out.discard();
        let mut more = Vec::new();
        out.push(&pcm[..OPUS_FRAMES * 4], &mut more).unwrap();
        assert_eq!(packets(&more).len(), 1);
        assert!(out.pending.is_empty());
    }

    #[test]
    fn sends_sound() {
        let frames = Arc::new(Frames::default());
        frames.publish(400, 300, vec![0; 400 * 300]);
        struct NoInput;
        impl Input for NoInput {
            fn pointer_to(&self, _: f64, _: f64) {}
            fn button(&self, _: u32, _: bool) {}
            fn scroll(&self, _: crate::input::Axis, _: i32) {}
            fn key(&self, _: u32, _: bool) {}
        }
        let sound = Arc::new(Sound::default());
        let server = Arc::new(Server {
            frames,
            input: Arc::new(NoInput),
            name: "t".into(),
            viewers: Arc::new(Viewers::none()),
            dir: std::env::temp_dir(),
            resize: None,
            sound: sound.clone(),
            clipboard: Default::default(),
            layout: Arc::new(crate::layout::Follower::new(false, std::path::Path::new("/nonexistent/vnc.sock"))),
        });
        let (mut v, agent) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || handle(agent, &server));
        let mut skip = vec![0u8; 12];
        v.read_exact(&mut skip).unwrap();
        v.write_all(b"RFB 003.008\n").unwrap();
        let mut b = [0u8; 2];
        v.read_exact(&mut b).unwrap();
        v.write_all(&[1]).unwrap();
        let mut b = [0u8; 4];
        v.read_exact(&mut b).unwrap();
        v.write_all(&[1]).unwrap();
        let mut init = vec![0u8; 24 + 1];
        v.read_exact(&mut init).unwrap();
        let mut enc = vec![2, 0, 0, 1];
        enc.extend(ENC_QEMU_AUDIO.to_be_bytes());
        v.write_all(&enc).unwrap();
        // A full update, with the sound offer first.
        v.write_all(&[3, 0, 0, 0, 0, 0, 1, 144, 1, 44]).unwrap();
        let mut head = [0u8; 4 + 12];
        v.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], &[0, 0, 0, 2]);
        assert_eq!(&head[12..16], &ENC_QEMU_AUDIO.to_be_bytes());
        let mut rest = vec![0u8; 12 + 400 * 300 * 4];
        v.read_exact(&mut rest).unwrap();
        // 16-bit stereo 48 kHz, then on.
        v.write_all(&[255, 1, 0, 2, QEMU_AUDIO_S16, 2, 0, 0, 0xbb, 0x80]).unwrap();
        v.write_all(&[255, 1, 0, 0]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sound.play(&[1, 2, 3, 4]);
        let mut m = [0u8; 4 + 4 + 4 + 4];
        v.read_exact(&mut m).unwrap();
        assert_eq!(m, [255, 1, 0, 1, 255, 1, 0, 2, 0, 0, 0, 4, 1, 2, 3, 4]);
        // Off: the sound ends.
        v.write_all(&[255, 1, 0, 1]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sound.play(&[5, 6, 7, 8]);
        let mut m = [0u8; 4];
        v.read_exact(&mut m).unwrap();
        assert_eq!(m, [255, 1, 0, 0]);
        drop(v);
        let _ = t.join();
    }
}
