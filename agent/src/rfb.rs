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

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::frame::{CursorShape, Frame, Frames};
use crate::input::{Input, VncInput};
use crate::pixel::PixelFormat;
use crate::zrle;

const ENC_RAW: i32 = 0;
const ENC_ZRLE: i32 = 16;
const ENC_DESKTOP_SIZE: i32 = -223;
const ENC_EXT_DESKTOP_SIZE: i32 = -308;
const ENC_CURSOR: i32 = -239;
const ENC_CURSOR_ALPHA: i32 = -314;

/// Screen sizes a viewer may ask for.
const MIN_SIZE: (usize, usize) = (320, 200);
const MAX_SIDE: usize = 8192;
/// How long the desktop has to take a new size before the viewer is told
/// it failed.
const RESIZE_TIMEOUT: Duration = Duration::from_secs(10);

const TILE: usize = 64;

pub struct Server {
    pub frames: Arc<Frames>,
    pub input: Arc<dyn Input>,
    pub name: String,
    pub viewers: Viewers,
    /// Changes the screen size when a viewer asks; None: the size is fixed.
    pub resize: Option<Arc<dyn Resize>>,
}

/// Changes the desktop's screen size (VNC SetDesktopSize). It only asks:
/// the new size shows in the frames once the desktop has taken it. Returns
/// the size the desktop will have.
pub trait Resize: Send + Sync {
    fn resize(&self, width: u32, height: u32) -> Result<(u32, u32)>;
}

/// How many viewers are connected and since when, kept in a small file
/// (`viewers = N`, `since = UNIX TIME`) so the session can be ended after
/// nobody has been connected for a while.
pub struct Viewers {
    file: Option<std::path::PathBuf>,
    count: Mutex<usize>,
}

impl Viewers {
    pub fn new(file: std::path::PathBuf) -> Viewers {
        let v = Viewers { file: Some(file), count: Mutex::new(0) };
        v.write(0);
        v
    }

    fn change(&self, by: isize) {
        let mut n = self.count.lock().unwrap();
        *n = n.saturating_add_signed(by);
        self.write(*n);
    }

    fn write(&self, n: usize) {
        let Some(f) = &self.file else { return };
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let tmp = f.with_extension("new");
        if std::fs::write(&tmp, format!("viewers = {n}\nsince = {since}\n")).is_ok() {
            let _ = std::fs::rename(tmp, f);
        }
    }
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
    let r = serve_viewer(conn, server, &frame);
    server.viewers.change(-1);
    if r.is_ok() {
        eprintln!("viewer disconnected");
    }
    r
}

fn serve_viewer(mut conn: UnixStream, server: &Server, frame: &Frame) -> Result<()> {
    let shared = Arc::new(Mutex::new(Shared {
        format: PixelFormat::NATIVE,
        encodings: vec![ENC_RAW],
        request: None,
        gone: false,
        announced: false,
        resize_asked: None,
        resize_refused: None,
    }));

    let reader = {
        let conn = conn.try_clone()?;
        let shared = shared.clone();
        let frames = server.frames.clone();
        let input = server.input.clone();
        let resize = server.resize.clone();
        std::thread::Builder::new().name("viewer-in".into()).spawn(move || {
            let mut vnc = VncInput::default();
            let r = read_messages(conn, &shared, &frames, &*input, resize.as_deref(), &mut vnc);
            vnc.release_all(&*input);
            shared.lock().unwrap().gone = true;
            frames.nudge();
            r
        })?
    };

    let result = send_updates(&mut conn, &shared, server, frame.width, frame.height);
    let _ = conn.shutdown(std::net::Shutdown::Both);
    let read_result = reader.join().unwrap_or(Ok(()));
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

fn read_messages(
    mut conn: UnixStream,
    shared: &Mutex<Shared>,
    frames: &Frames,
    input: &dyn Input,
    resize: Option<&dyn Resize>,
    vnc: &mut VncInput,
) -> Result<()> {
    let mut kind = [0u8];
    loop {
        if conn.read(&mut kind)? == 0 {
            return Ok(());
        }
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
                shared.lock().unwrap().encodings =
                    e.as_chunks::<4>().0.iter().map(|c| i32::from_be_bytes(*c)).collect();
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
                // ClientCutText: the clipboard comes later; skip the text.
                let mut b = [0u8; 7];
                conn.read_exact(&mut b)?;
                let len = i32::from_be_bytes(b[3..7].try_into().unwrap()).unsigned_abs() as u64;
                std::io::copy(&mut (&mut conn).take(len), &mut std::io::sink())?;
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

fn send_updates(conn: &mut UnixStream, shared: &Mutex<Shared>, server: &Server, mut width: usize, mut height: usize) -> Result<()> {
    let mut zrle = zrle::Encoder::new();
    let mut sent: Option<Arc<Frame>> = None;
    // The pointer as last sent: its serial (drawn into the picture) and
    // its shape's serial.
    let (mut sent_pointer, mut sent_shape) = (0, 0);
    let mut out = Vec::new();
    loop {
        let (request, format, encoding, cursor_enc, desktop_size, ext, announce, refused, asked) = {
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
            )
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
                conn.write_all(&out)?;
            }
            continue;
        }

        let latest = server.frames.latest();
        let Some(frame) = latest.filter(|_| request.is_some()) else {
            server.frames.wait(u64::MAX, Duration::from_millis(30));
            continue;
        };
        let request = request.unwrap();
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
        let rects = match &sent {
            Some(old) if request.incremental && !new_size => {
                if old.serial == frame.serial && !pointer_moved && !shape_due && !announce && !answered {
                    server.frames.wait(frame.serial, Duration::from_millis(30));
                    continue;
                }
                None
            }
            _ => Some(vec![(0, 0, frame.width, frame.height)]),
        };
        let frame = if drawn { Arc::new(pointer.draw_into(&frame)) } else { frame };
        let rects = rects.unwrap_or_else(|| changed_areas(sent.as_ref().unwrap(), &frame));
        sent_pointer = pointer.serial;
        let size_rect = new_size || announce || answered;
        if rects.is_empty() && !size_rect && !shape_due {
            sent = Some(frame);
            continue;
        }

        out.clear();
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&((rects.len() + size_rect as usize + shape_due as usize) as u16).to_be_bytes());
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
        // The request is answered; the viewer sends the next one when
        // it has drawn this update.
        shared.lock().unwrap().request = None;
        if crate::trace() {
            let pixels: usize = rects.iter().map(|r| r.2 * r.3).sum();
            eprintln!("update: {} areas, {pixels} pixels, {} bytes ({})", rects.len(), out.len(), if encoding == ENC_ZRLE { "ZRLE" } else { "raw" });
        }
        conn.write_all(&out)?;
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

fn rect_header(out: &mut Vec<u8>, x: usize, y: usize, w: usize, h: usize, encoding: i32) {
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
            viewers: Viewers { file: None, count: Mutex::new(0) },
            resize: None,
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
            viewers: Viewers { file: None, count: Mutex::new(0) },
            resize: Some(Arc::new(Desk(frames.clone()))),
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
            viewers: Viewers { file: None, count: Mutex::new(0) },
            resize: None,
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
}
