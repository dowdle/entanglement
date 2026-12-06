//! Plays the session's sound (48 kHz 16-bit stereo) through `pw-cat`, which
//! comes with PipeWire, so the client needs no sound library of its own.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc;

pub const RATE: u32 = 48000;
pub const CHANNELS: u8 = 2;

/// Sound while it plays: a `pw-cat` fed by a thread of its own, so a slow
/// sound server never holds up the screen.
pub struct Player {
    name: String,
    feed: Option<mpsc::SyncSender<Vec<u8>>>,
    /// pw-cat could not be started: say it once.
    failed: bool,
}

impl Player {
    /// `name`: how the sound shows in the desktop's volume settings.
    pub fn new(name: &str) -> Player {
        Player { name: name.to_string(), feed: None, failed: false }
    }

    pub fn begin(&mut self) {
        if self.feed.is_some() || self.failed {
            return;
        }
        let child = Command::new("pw-cat")
            .args(["--playback", "--raw", "--format", "s16", "--channels", &CHANNELS.to_string()])
            .args(["--rate", &RATE.to_string(), "--latency", "60ms", "--media-role", "Movie"])
            .args(["-P", &format!("{{ application.name = \"Entanglement\" media.name = \"{}\" }}", self.name.replace('"', "'"))])
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                eprintln!("cannot play sound: pw-cat (PipeWire's tools) is missing or failed: {e}");
                self.failed = true;
                return;
            }
        };
        let mut stdin = child.stdin.take().unwrap();
        // About a second of sound may wait; more is dropped.
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(64);
        std::thread::spawn(move || {
            for piece in rx {
                if stdin.write_all(&piece).is_err() {
                    break;
                }
            }
            drop(stdin);
            let _ = child.wait();
        });
        self.feed = Some(tx);
    }

    pub fn play(&mut self, data: Vec<u8>) {
        if self.feed.is_none() {
            self.begin();
        }
        if let Some(tx) = &self.feed
            && let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(data)
        {
            self.feed = None;
        }
    }

    /// The sound stopped: pw-cat plays what it has and exits.
    pub fn end(&mut self) {
        self.feed = None;
    }
}

/// The microphone: 48 kHz 16-bit mono.
pub const MIC_CHANNELS: u8 = 1;
/// Sent in pieces of 20 ms.
const MIC_PIECE: usize = RATE as usize / 50 * 2 * MIC_CHANNELS as usize;

/// Records the client's microphone through `pw-cat` while the session
/// asks for it, and hands the sound to `send` in pieces.
#[derive(Default)]
pub struct Recorder {
    child: Option<std::process::Child>,
}

impl Recorder {
    pub fn recording(&self) -> bool {
        self.child.is_some()
    }

    pub fn start(&mut self, name: &str, mut send: impl FnMut(&[u8]) -> bool + Send + 'static) {
        if self.child.is_some() {
            return;
        }
        let child = Command::new("pw-cat")
            .args(["--record", "--raw", "--format", "s16", "--channels", &MIC_CHANNELS.to_string()])
            .args(["--rate", &RATE.to_string(), "--latency", "20ms", "--media-role", "Communication"])
            .args(["-P", &format!("{{ application.name = \"Entanglement\" media.name = \"{}\" }}", name.replace('"', "'"))])
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                eprintln!("cannot record the microphone: pw-cat (PipeWire's tools) is missing or failed: {e}");
                return;
            }
        };
        let mut stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut piece = vec![0u8; MIC_PIECE];
            while stdout.read_exact(&mut piece).is_ok() && send(&piece) {}
        });
        self.child = Some(child);
    }

    pub fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}
