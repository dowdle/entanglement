//! A VNC (RFB 3.8, RFC 6143) server for the session's screen.
//!
//! It listens only on a Unix socket in the user's private runtime folder;
//! viewers reach it through SSH (`ssh -L 5900:/run/user/UID/...`), so the
//! VNC connection itself needs no password or encryption.
//!
//! Each viewer gets two threads: one reads its messages (input, update
//! requests, format changes), the other sends screen updates. Only the
//! 64×64 tiles that changed since the last update are sent.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::frame::{Frame, Frames};
use crate::input::{Input, VncInput};
use crate::pixel::PixelFormat;
use crate::zrle;

const ENC_RAW: i32 = 0;
const ENC_ZRLE: i32 = 16;
const ENC_DESKTOP_SIZE: i32 = -223;

const TILE: usize = 64;

pub struct Server {
    pub frames: Arc<Frames>,
    pub input: Arc<dyn Input>,
    pub name: String,
    pub viewers: Viewers,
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
}

impl Shared {
    fn encoding(&self) -> i32 {
        self.encodings.iter().copied().find(|e| matches!(*e, ENC_RAW | ENC_ZRLE)).unwrap_or(ENC_RAW)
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
    }));

    let reader = {
        let conn = conn.try_clone()?;
        let shared = shared.clone();
        let frames = server.frames.clone();
        let input = server.input.clone();
        std::thread::Builder::new().name("viewer-in".into()).spawn(move || {
            let mut vnc = VncInput::default();
            let r = read_messages(conn, &shared, &frames, &*input, &mut vnc);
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
            k => bail!("unknown message type {k} from the viewer"),
        }
    }
}

fn send_updates(conn: &mut UnixStream, shared: &Mutex<Shared>, server: &Server, mut width: usize, mut height: usize) -> Result<()> {
    let mut zrle = zrle::Encoder::new();
    let mut sent: Option<Arc<Frame>> = None;
    let mut out = Vec::new();
    loop {
        let (request, format, encoding, desktop_size) = {
            let s = shared.lock().unwrap();
            if s.gone {
                return Ok(());
            }
            (s.request, s.format, s.encoding(), s.encodings.contains(&ENC_DESKTOP_SIZE))
        };
        let latest = server.frames.latest();
        let Some(frame) = latest.filter(|_| request.is_some()) else {
            server.frames.wait(u64::MAX, Duration::from_millis(30));
            continue;
        };
        let request = request.unwrap();
        let new_size = frame.width != width || frame.height != height;
        if new_size && !desktop_size {
            bail!("the screen size changed and the viewer cannot follow");
        }

        let rects = match &sent {
            Some(old) if request.incremental && !new_size => {
                if old.serial == frame.serial {
                    server.frames.wait(frame.serial, Duration::from_millis(30));
                    continue;
                }
                changed_areas(old, &frame)
            }
            _ => vec![(0, 0, frame.width, frame.height)],
        };
        if rects.is_empty() {
            sent = Some(frame);
            continue;
        }

        out.clear();
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&((rects.len() + new_size as usize) as u16).to_be_bytes());
        if new_size {
            rect_header(&mut out, 0, 0, frame.width, frame.height, ENC_DESKTOP_SIZE);
            width = frame.width;
            height = frame.height;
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
}
