//! The session's sound devices, made in its PipeWire and preferred over any
//! others (the user listens and speaks where the client is):
//!
//! - speakers, "Entanglement (the client's speakers)": what applications
//!   play goes to the viewers that asked for sound, as 48 kHz 16-bit
//!   stereo;
//! - a microphone, "Entanglement (the client's microphone)": while an
//!   application records from it, viewers that offer a microphone are asked
//!   for one, and what they send (48 kHz 16-bit mono) is what it records.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use anyhow::Result;
use pipewire as pw;
use pw::spa;
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use spa::pod::Pod;

pub const RATE: u32 = 48000;
pub const CHANNELS: u32 = 2;
/// Bytes per frame (one sample for each channel).
pub const FRAME: usize = 2 * CHANNELS as usize;
/// The microphone: one channel.
pub const MIC_FRAME: usize = 2;
/// Microphone sound kept waiting at most (beyond it, the oldest is
/// dropped down to `MIC_KEEP`, so the delay cannot grow).
const MIC_MAX: usize = RATE as usize * MIC_FRAME * 3 / 10;
const MIC_KEEP: usize = RATE as usize * MIC_FRAME / 10;

#[derive(Default)]
pub struct Sound {
    listeners: Mutex<Vec<mpsc::SyncSender<Arc<[u8]>>>>,
    mic: Mutex<VecDeque<u8>>,
    /// An application records from the microphone.
    mic_wanted: AtomicBool,
}

impl Sound {
    /// What the speakers play from now on, in pieces of a few
    /// milliseconds. Pieces are dropped when the listener falls more than
    /// about a second behind.
    pub fn listen(&self) -> mpsc::Receiver<Arc<[u8]>> {
        let (tx, rx) = mpsc::sync_channel(64);
        self.listeners.lock().unwrap().push(tx);
        rx
    }

    pub(crate) fn play(&self, data: &[u8]) {
        let mut l = self.listeners.lock().unwrap();
        if l.is_empty() {
            return;
        }
        let piece: Arc<[u8]> = data.into();
        l.retain(|tx| !matches!(tx.try_send(piece.clone()), Err(mpsc::TrySendError::Disconnected(_))));
    }

    /// Whether an application records from the microphone.
    pub fn mic_wanted(&self) -> bool {
        self.mic_wanted.load(Ordering::Relaxed)
    }

    /// Sound from a viewer's microphone.
    pub fn speak(&self, data: &[u8]) {
        if !self.mic_wanted() {
            return;
        }
        let mut m = self.mic.lock().unwrap();
        m.extend(data);
        if m.len() > MIC_MAX {
            let drop = (m.len() - MIC_KEEP) / MIC_FRAME * MIC_FRAME;
            m.drain(..drop);
        }
    }

    /// Fills `out` with microphone sound, silence where there is none.
    fn record(&self, out: &mut [u8]) {
        let mut m = self.mic.lock().unwrap();
        let n = m.len().min(out.len());
        for (o, b) in out.iter_mut().zip(m.drain(..n)) {
            *o = b;
        }
        out[n..].fill(0);
    }
}

/// Makes the devices in a thread of their own. Without them the session
/// still works, silently.
pub fn spawn(sound: Arc<Sound>) {
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            if let Err(e) = run(sound) {
                eprintln!("sound: {e}");
            }
        })
        .unwrap();
}

/// 16-bit samples at 48 kHz, `channels` of them (front left and right, or
/// mono).
fn format(channels: u32) -> Result<Vec<u8>> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::S16LE);
    info.set_rate(RATE);
    info.set_channels(channels);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    if channels == 2 {
        position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
        position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    } else {
        position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    }
    info.set_position(position);
    Ok(spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Format,
            id: spa::sys::SPA_PARAM_EnumFormat,
            properties: info.into(),
        }),
    )?
    .0
    .into_inner())
}

fn run(sound: Arc<Sound>) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let flags = pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS;

    let speakers = pw::stream::StreamRc::new(
        core.clone(),
        "entanglement-speakers",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CLASS => "Audio/Sink",
            *pw::keys::NODE_NAME => "entanglement-speakers",
            *pw::keys::NODE_DESCRIPTION => "Entanglement (the client's speakers)",
            "priority.session" => "2000",
        },
    )?;
    let ml = mainloop.clone();
    let _speakers = speakers
        .add_local_listener_with_user_data(sound.clone())
        .state_changed(move |_, _, old, new| {
            if crate::trace() {
                eprintln!("speakers: {old:?} → {new:?}");
            }
            if matches!(new, pw::stream::StreamState::Error(_)) {
                eprintln!("speakers: {new:?}");
                ml.quit();
            }
        })
        .process(|stream, sound| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let Some(d) = buffer.datas_mut().first_mut() else { return };
            let chunk = d.chunk();
            let (offset, size) = (chunk.offset() as usize, chunk.size() as usize);
            if let Some(bytes) = d.data()
                && size > 0
                && offset + size <= bytes.len()
            {
                sound.play(&bytes[offset..offset + size - size % FRAME]);
            }
        })
        .register()?;
    speakers.connect(spa::utils::Direction::Input, None, flags, &mut [Pod::from_bytes(&format(CHANNELS)?).unwrap()])?;

    let mic = pw::stream::StreamRc::new(
        core,
        "entanglement-microphone",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CLASS => "Audio/Source",
            *pw::keys::NODE_NAME => "entanglement-microphone",
            *pw::keys::NODE_DESCRIPTION => "Entanglement (the client's microphone)",
            // Above the speakers': WirePlumber also takes them (what they
            // play) for a source, and at the same priority the default one
            // was whichever came first.
            "priority.session" => "2100",
        },
    )?;
    let ml = mainloop.clone();
    let _mic = mic
        .add_local_listener_with_user_data(sound)
        .state_changed(move |_, sound, old, new| {
            use pw::stream::StreamState::*;
            // Streaming while an application records.
            let wanted = matches!(new, Streaming);
            if sound.mic_wanted.swap(wanted, Ordering::Relaxed) != wanted {
                eprintln!("microphone: {}", if wanted { "in use" } else { "not in use" });
                sound.mic.lock().unwrap().clear();
            }
            if crate::trace() {
                eprintln!("microphone: {old:?} → {new:?}");
            }
            if matches!(new, Error(_)) {
                eprintln!("microphone: {new:?}");
                ml.quit();
            }
        })
        .process(|stream, sound| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let frames = match buffer.requested() as usize {
                0 => 1024,
                n => n,
            };
            let Some(d) = buffer.datas_mut().first_mut() else { return };
            let Some(bytes) = d.data() else { return };
            let n = (frames * MIC_FRAME).min(bytes.len() / MIC_FRAME * MIC_FRAME);
            sound.record(&mut bytes[..n]);
            let chunk = d.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.size_mut() = n as u32;
            *chunk.stride_mut() = MIC_FRAME as i32;
        })
        .register()?;
    mic.connect(spa::utils::Direction::Output, None, flags, &mut [Pod::from_bytes(&format(1)?).unwrap()])?;

    eprintln!("sound: speakers and microphone ready");
    mainloop.run();
    anyhow::bail!("the sound devices stopped")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_keeps_up() {
        let s = Sound::default();
        s.speak(&[1, 2]);
        let mut out = [9u8; 4];
        s.record(&mut out);
        assert_eq!(out, [0; 4], "nothing is kept while no application records");
        s.mic_wanted.store(true, Ordering::Relaxed);
        s.speak(&[1, 2, 3, 4]);
        s.record(&mut out[..2]);
        assert_eq!(&out[..2], &[1, 2]);
        s.record(&mut out);
        assert_eq!(out, [3, 4, 0, 0]);
        // Too much waiting: only the newest tenth of a second is kept.
        s.speak(&vec![7; MIC_MAX + 2]);
        assert_eq!(s.mic.lock().unwrap().len(), MIC_KEEP);
    }
}
