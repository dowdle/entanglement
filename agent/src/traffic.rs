//! What one viewer's connection sends and receives, for the server's
//! connection records (stage 10): bytes by kind, frames, the busiest
//! second each way, and the screen sizes and scales it used.
//!
//! The numbers are kept only for a connection that has a record note
//! (`$XDG_RUNTIME_DIR/entanglement/connections/STARTED-PID`, written by
//! entanglement-connect when records are on), and written to
//! `$XDG_RUNTIME_DIR/entanglement/traffic/PID`, PID being
//! entanglement-connect's: every few seconds, and finally (`final = yes`)
//! when the viewer goes.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often the numbers are written while a viewer is connected.
const WRITE_EVERY: Duration = Duration::from_secs(10);
/// The most sizes a connection keeps (the first ones).
const MAX_SIZES: usize = 20;

#[derive(Clone, Copy)]
pub enum Out {
    Picture,
    Sound,
    Clipboard,
    Files,
    Other,
}

#[derive(Clone, Copy)]
pub enum In {
    Input,
    Microphone,
    Clipboard,
    Files,
    Other,
}

const OUT_NAMES: [&str; 5] = ["out_picture", "out_sound", "out_clipboard", "out_files", "out_other"];
const IN_NAMES: [&str; 5] = ["in_input", "in_microphone", "in_clipboard", "in_files", "in_other"];
/// The CPU time each encoding took, in ms (see `cpu`).
const CPU_NAMES: [&str; 5] = ["cpu_h264_ms", "cpu_jpeg_ms", "cpu_zrle_ms", "cpu_raw_ms", "cpu_opus_ms"];

/// What took the CPU time: the picture encodings and the sound's.
#[derive(Clone, Copy)]
pub enum Codec {
    H264,
    Jpeg,
    Zrle,
    Raw,
    Opus,
}

pub struct Traffic {
    file: Option<PathBuf>,
    start: Instant,
    state: Mutex<State>,
    /// Round trips and throughput (stage 10.3), kept with the numbers.
    pub quality: crate::quality::Quality,
}

#[derive(Default)]
struct State {
    out: [u64; 5],
    inp: [u64; 5],
    updates: u64,
    h264_updates: u64,
    jpeg_updates: u64,
    /// CPU time (ns) by `Codec`.
    cpu: [u64; 5],
    /// The second (since the start) being counted, and its bytes.
    second: u64,
    second_out: u64,
    second_in: u64,
    peak_out: u64,
    peak_in: u64,
    /// The last ten whole seconds' bytes out (by second % 10), and the
    /// busiest ten seconds so far: steadier than one second, which the
    /// first picture fills.
    window: [u64; 10],
    peak10_out: u64,
    /// `WxH@PERCENT`, in the order used.
    sizes: Vec<String>,
    written: Option<Instant>,
}

impl State {
    /// Moves on to second `now`, keeping the busiest one.
    fn tick(&mut self, now: u64) {
        if now != self.second {
            self.peak_out = self.peak_out.max(self.second_out);
            self.peak_in = self.peak_in.max(self.second_in);
            self.window[(self.second % 10) as usize] = self.second_out;
            // Seconds with nothing.
            for s in (self.second + 1..now).take(10) {
                self.window[(s % 10) as usize] = 0;
            }
            self.peak10_out = self.peak10_out.max(self.window.iter().sum());
            (self.second, self.second_out, self.second_in) = (now, 0, 0);
        }
    }

    /// The busiest ten seconds, counting the second under way.
    fn peak10(&self) -> u64 {
        let slot = (self.second % 10) as usize;
        let now: u64 = self.window.iter().enumerate().map(|(i, b)| if i == slot { self.second_out } else { *b }).sum();
        self.peak10_out.max(now)
    }
}

/// The process at the other end of a Unix socket.
pub fn peer_pid(conn: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe { libc::getsockopt(conn.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    (r == 0 && cred.pid > 0).then_some(cred.pid as u32)
}

impl Traffic {
    /// Counts for the connection of entanglement-connect `pid`; written
    /// to `dir/traffic/PID` if `dir/connections` has its note (`dir`:
    /// the agent's folder in the runtime directory).
    pub fn new(dir: &Path, pid: Option<u32>) -> Traffic {
        let noted = |pid: u32| {
            std::fs::read_dir(dir.join("connections"))
                .map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().ends_with(&format!("-{pid}"))))
                .unwrap_or(false)
        };
        let file = pid.filter(|p| noted(*p)).map(|p| dir.join("traffic").join(p.to_string()));
        Traffic { file, start: Instant::now(), state: Mutex::default(), quality: Default::default() }
    }

    /// Counts nothing (for tests, and viewers with no record).
    #[cfg(test)]
    pub fn none() -> Traffic {
        Traffic { file: None, start: Instant::now(), state: Mutex::default(), quality: Default::default() }
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let mut s = self.state.lock().unwrap();
        s.tick(self.start.elapsed().as_secs());
        f(&mut s)
    }

    pub fn sent(&self, kind: Out, bytes: usize) {
        self.with(|s| {
            s.out[kind as usize] += bytes as u64;
            s.second_out += bytes as u64;
        });
    }

    pub fn received(&self, kind: In, bytes: usize) {
        self.with(|s| {
            s.inp[kind as usize] += bytes as u64;
            s.second_in += bytes as u64;
        });
    }

    /// A picture update was sent, of a `width`×`height` screen at `scale`
    /// percent (None: never set).
    /// Encoding took `t` of CPU.
    pub fn cpu(&self, codec: Codec, t: std::time::Duration) {
        self.with(|s| s.cpu[codec as usize] += t.as_nanos() as u64);
    }

    pub fn update(&self, h264: bool, jpeg: bool, width: usize, height: usize, scale: Option<u16>) {
        self.with(|s| {
            s.updates += 1;
            s.h264_updates += h264 as u64;
            s.jpeg_updates += jpeg as u64;
            let size = format!("{width}x{height}@{}", scale.unwrap_or(100));
            if s.sizes.last() != Some(&size) && s.sizes.len() < MAX_SIZES && !s.sizes.contains(&size) {
                s.sizes.push(size);
            }
        });
    }

    /// What was sent lately (kbit/s): the last three whole seconds.
    pub fn sending_kbit(&self) -> f64 {
        self.with(|s| {
            let last3: u64 = (1..=3).filter(|d| s.second >= *d).map(|d| s.window[((s.second - d) % 10) as usize]).sum();
            last3 as f64 * 8.0 / 3.0 / 1000.0
        })
    }

    pub fn text(&self, last: bool) -> String {
        let quality: String = self.quality.record().into_iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
        self.with(|s| {
            let mut t = String::new();
            for (name, n) in OUT_NAMES.iter().zip(s.out).chain(IN_NAMES.iter().zip(s.inp)) {
                t += &format!("{name} = {n}\n");
            }
            // The second under way counts too.
            let (po, pi) = (s.peak_out.max(s.second_out), s.peak_in.max(s.second_in));
            t += &format!("updates = {}\nh264_updates = {}\njpeg_updates = {}\npeak_out = {po}\npeak_in = {pi}\npeak10_out = {}\n", s.updates, s.h264_updates, s.jpeg_updates, s.peak10());
            t += &format!("seconds = {}\nsizes = {}\n", self.start.elapsed().as_secs(), s.sizes.join(" "));
            for (name, ns) in CPU_NAMES.iter().zip(s.cpu) {
                t += &format!("{name} = {}\n", ns / 1_000_000);
            }
            t += &quality;
            if last {
                t += "final = yes\n";
            }
            t
        })
    }

    /// Writes the numbers if it is time (or `last`).
    pub fn write(&self, last: bool) {
        let Some(f) = &self.file else { return };
        let due = self.with(|s| last || s.written.is_none_or(|w| w.elapsed() >= WRITE_EVERY));
        if !due {
            return;
        }
        let text = self.text(last);
        self.with(|s| s.written = Some(Instant::now()));
        if let Some(dir) = f.parent() {
            use std::os::unix::fs::DirBuilderExt;
            let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
        }
        let tmp = f.with_extension("new");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, f);
        }
    }
}

/// A reader that counts what it reads.
pub struct Counted<R> {
    pub inner: R,
    pub count: u64,
}

impl<R: std::io::Read> std::io::Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        let t = Traffic::none();
        t.sent(Out::Picture, 1000);
        t.sent(Out::Sound, 200);
        t.received(In::Input, 30);
        t.update(true, false, 1280, 800, None);
        t.update(false, false, 1280, 800, None);
        t.update(false, true, 1920, 1080, Some(150));
        t.update(false, false, 1280, 800, None);
        t.cpu(Codec::Zrle, std::time::Duration::from_millis(1500));
        t.cpu(Codec::Zrle, std::time::Duration::from_micros(700));
        t.cpu(Codec::Opus, std::time::Duration::from_millis(20));
        let text = t.text(true);
        for line in ["out_picture = 1000", "out_sound = 200", "in_input = 30", "updates = 4", "h264_updates = 1", "jpeg_updates = 1", "peak_out = 1200", "peak_in = 30", "sizes = 1280x800@100 1920x1080@150", "cpu_zrle_ms = 1500", "cpu_opus_ms = 20", "cpu_h264_ms = 0", "final = yes"] {
            assert!(text.lines().any(|l| l == line), "{line} in\n{text}");
        }
    }

    #[test]
    fn peaks_are_per_second() {
        let mut s = State::default();
        s.tick(0);
        s.second_out = 500;
        s.tick(1);
        s.second_out = 300;
        s.tick(2);
        assert_eq!((s.peak_out, s.second_out), (500, 0));
        assert_eq!(s.peak10(), 800);
        // Twenty quiet seconds later, 100 bytes: the busiest ten stay.
        s.tick(22);
        s.second_out = 100;
        assert_eq!(s.peak10(), 800);
        s.tick(23);
        assert_eq!(s.window.iter().sum::<u64>(), 100);
    }

    #[test]
    fn only_with_a_note() {
        let dir = std::env::temp_dir().join(format!("ent-traffic-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("connections")).unwrap();
        std::fs::write(dir.join("connections/1700000000-4242"), "").unwrap();
        assert!(Traffic::new(&dir, Some(4242)).file.is_some());
        assert!(Traffic::new(&dir, Some(4243)).file.is_none());
        assert!(Traffic::new(&dir, None).file.is_none());
        let t = Traffic::new(&dir, Some(4242));
        t.sent(Out::Files, 5);
        t.write(true);
        assert!(std::fs::read_to_string(dir.join("traffic/4242")).unwrap().contains("out_files = 5"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
