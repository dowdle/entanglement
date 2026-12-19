//! H.264 for moving pictures (video, scrolling, dragging), through
//! GStreamer, with the best encoder this computer has: VA-API or NVIDIA
//! hardware, else x264 or OpenH264 in software. Each viewer that takes
//! VNC's "Open H.264" encoding gets its own encoder; it turns whole screen
//! pictures into H.264 (Annex B, one access unit each, the parameter sets
//! with each key frame).
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

use crate::frame::Frame;
use crate::traffic::{Codec, Traffic};

/// Encoders, best first, and the raw format each takes.
const ENCODERS: [(&str, &str); 6] = [
    ("vah264lpenc", "NV12"),
    ("vah264enc", "NV12"),
    ("nvh264enc", "NV12"),
    ("x264enc", "I420"),
    ("openh264enc", "I420"),
    ("v4l2h264enc", "NV12"),
];

/// The profile asked for, where the encoder can make it. Chromium (158 and
/// 159 at least) gives a decoded picture of the Main and High profiles only
/// once the next one is there, so the web page would wait forever; with
/// this one, at once. It takes about a tenth more data for a desktop.
const BASELINE: &str = ",profile=constrained-baseline";

/// An encoder that works here.
#[derive(Clone, Copy)]
pub struct Kind {
    name: &'static str,
    /// The raw format it takes.
    format: &'static str,
    /// Whether it holds each picture back until the next one comes (see
    /// `Encoder::nudge`).
    nudge: bool,
    /// Whether it makes `BASELINE`.
    baseline: bool,
}

/// Gives GStreamer a plugin list of the session's own, made anew. The
/// user's (~/.cache/gstreamer-1.0) is renewed only when a plugin's file
/// changes, so a graphics driver installed later, and the encoders it
/// brings, would stay unknown. Making it takes about half a second.
///
/// # Safety
/// Call it before the program starts any thread: it sets a variable of the
/// environment.
pub unsafe fn own_plugin_list(path: &std::path::Path) {
    if std::env::var_os("GST_REGISTRY").is_some() {
        return;
    }
    let _ = std::fs::remove_file(path);
    // SAFETY: the caller's promise: no other thread reads the environment.
    unsafe { std::env::set_var("GST_REGISTRY", path) };
}

/// Whether GStreamer works, and starts it.
fn gstreamer() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| gst::init().inspect_err(|e| eprintln!("H.264: GStreamer does not work: {e}")).is_ok())
}

/// Whether the encoder is installed and takes pictures of this size:
/// hardware has limits (AMD's: 128×128 to 4096×4096).
fn takes(name: &str, format: &str, width: usize, height: usize) -> bool {
    let Some(factory) = gst::ElementFactory::find(name) else { return false };
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", format)
        .field("width", width as i32)
        .field("height", height as i32)
        .build();
    factory.can_sink_any_caps(&caps)
}

/// Tries an encoder for real: a hardware encoder may be installed without
/// hardware that can do it. The trial picture is 256×256, which hardware
/// takes too.
fn try_out(name: &'static str, format: &'static str) -> Option<Kind> {
    for baseline in [true, false] {
        match Encoder::start(name, format, 256, 256, false, baseline, 1.0).and_then(|mut e| e.probe()) {
            Ok(nudge) => {
                eprintln!(
                    "H.264: {name}{}{}",
                    if baseline { "" } else { " (not Constrained Baseline)" },
                    if nudge { " (one picture behind: nudged)" } else { "" }
                );
                return Some(Kind { name, format, nudge, baseline });
            }
            Err(e) if !baseline => eprintln!("H.264: {name} does not work: {e:#}"),
            Err(_) => {}
        }
    }
    None
}

/// The best encoder this computer has for a screen of this size (None: no
/// H.264). Each is tried once, when it is first needed.
pub fn encoder(width: usize, height: usize) -> Option<Kind> {
    static TRIED: [OnceLock<Option<Kind>>; ENCODERS.len()] = [const { OnceLock::new() }; ENCODERS.len()];
    static NONE: std::sync::Once = std::sync::Once::new();
    if !gstreamer() {
        return None;
    }
    let found = ENCODERS
        .iter()
        .zip(&TRIED)
        .filter(|((name, format), _)| takes(name, format, width, height))
        .find_map(|((name, format), tried)| *tried.get_or_init(|| try_out(name, format)));
    if found.is_none() {
        NONE.call_once(|| {
            eprintln!(
                "H.264: no encoder for {width}×{height} (install x264 or OpenH264 for GStreamer); \
                 moving pictures go as JPEG or ZRLE"
            )
        });
    }
    found
}

/// Bits per second for a screen of this size: about 3 bits a pixel each
/// second (6 Mbit/s for 1920×1080), within 2–20 Mbit/s.
/// x264's lowest quantizer for a share of the bit rate: Best, Balanced,
/// Less Data.
fn x264_qp_min(share: f64) -> u32 {
    if share >= 2.0 {
        18
    } else if share >= 1.0 {
        20
    } else {
        26
    }
}

fn bitrate(width: usize, height: usize) -> u64 {
    ((width * height * 3) as u64).clamp(2_000_000, 20_000_000)
}

pub struct Encoder {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    sink: gst_app::AppSink,
    pub width: usize,
    pub height: usize,
    /// The bit rate as a share of the usual (the viewer's picture quality).
    pub share: f64,
    start: Instant,
    /// Nothing sent yet: the viewer's decoder starts afresh.
    pub fresh: bool,
    /// The encoder holds a picture back until the next one comes (x264
    /// does, even tuned for zero latency): each picture is followed by
    /// the same picture again, which pushes it out; the copy's few bytes
    /// come out with the next picture.
    nudge: bool,
    /// A copy was pushed whose output has not been taken yet.
    copy_pending: bool,
    /// Where its CPU time goes (the connection's numbers), from its
    /// threads (named after `threads`), counted each second and at the end.
    traffic: Option<Arc<Traffic>>,
    threads: String,
    seen: HashMap<u32, u64>,
    counted: u64,
    counted_at: Instant,
}

/// Sets a property if the encoder has it (they differ between versions).
fn set(e: &gst::Element, name: &str, value: &str) {
    if e.has_property(name) {
        e.set_property_from_str(name, value);
    }
}

impl Encoder {
    /// An encoder for pictures of `width`×`height` (both even).
    /// `share`: the bit rate as a share of the usual.
    /// Its CPU time is added to `traffic`'s.
    pub fn new(width: usize, height: usize, share: f64, traffic: Option<Arc<Traffic>>) -> Result<Encoder> {
        let Kind { name, format, nudge, baseline } = encoder(width, height).context("no H.264 encoder")?;
        let mut e = Encoder::start(name, format, width, height, nudge, baseline, share)?;
        e.traffic = traffic;
        Ok(e)
    }

    fn start(name: &str, format: &str, width: usize, height: usize, nudge: bool, baseline: bool, share: f64) -> Result<Encoder> {
        // Each pipeline's source has its own name: its threads take it.
        static N: AtomicU64 = AtomicU64::new(1);
        let src_name = format!("h264e{}", N.fetch_add(1, Ordering::Relaxed));
        if !width.is_multiple_of(2) || !height.is_multiple_of(2) || width == 0 || height == 0 {
            bail!("H.264 needs an even size, not {width}×{height}");
        }
        // x264enc holds each picture back until the next one comes when the
        // frame rate is variable (0/1): a nominal one lets it out at once
        // (and saves the nudge's extra picture: stage 10.4).
        let rate = if name == "x264enc" { "60/1" } else { "0/1" };
        let profile = if baseline { BASELINE } else { "" };
        let desc = format!(
            "appsrc name={src_name} is-live=true format=time caps=video/x-raw,format=BGRx,width={width},height={height},framerate={rate} \
             ! videoconvert name=conv ! video/x-raw,format={format} ! {name} name=enc ! video/x-h264{profile} \
             ! h264parse config-interval=-1 ! video/x-h264,stream-format=byte-stream,alignment=au \
             ! appsink name=sink sync=false"
        );
        let pipeline = gst::parse::launch(&desc)?.downcast::<gst::Pipeline>().map_err(|_| anyhow::anyhow!("not a pipeline"))?;
        let get = |n: &str| pipeline.by_name(n).with_context(|| format!("no {n}"));
        let conv = get("conv")?;
        set(&conv, "n-threads", "4");
        let enc = get("enc")?;
        let bits = (bitrate(width, height) as f64 * share) as u64;
        let kbit = (bits / 1000).to_string();
        match name {
            "x264enc" => {
                set(&enc, "tune", "zerolatency");
                set(&enc, "speed-preset", "veryfast");
                set(&enc, "bitrate", &kbit);
                set(&enc, "key-int-max", "600");
                // Typing (stage 10.4): with the whole bit rate to spend on
                // a keystroke, x264 goes near lossless (its floor is
                // quantizer 10), and zerolatency cuts each picture into a
                // slice per processor. Both cost: 658 bytes a keystroke at
                // 1920×1080 on 16 processors against OpenH264's 157; with
                // these, 270. Video at this bit rate stays above the floor,
                // and 4 threads encode 1080p as fast as 16.
                set(&enc, "threads", "4");
                set(&enc, "qp-min", &x264_qp_min(share).to_string());
            }
            "openh264enc" => {
                set(&enc, "usage-type", "screen");
                set(&enc, "complexity", "low");
                set(&enc, "rate-control", "bitrate");
                set(&enc, "bitrate", &bits.to_string());
                set(&enc, "gop-size", "600");
                set(&enc, "enable-frame-skip", "false");
            }
            "nvh264enc" => {
                set(&enc, "preset", "low-latency-hq");
                set(&enc, "zerolatency", "true");
                set(&enc, "rc-mode", "cbr");
                set(&enc, "bitrate", &kbit);
                set(&enc, "bframes", "0");
                set(&enc, "gop-size", "600");
            }
            _ => {
                // VA-API and V4L2.
                set(&enc, "rate-control", "cbr");
                set(&enc, "bitrate", &kbit);
                set(&enc, "b-frames", "0");
                set(&enc, "key-int-max", "600");
                set(&enc, "target-usage", "7");
            }
        }
        let src = get(&src_name)?.downcast::<gst_app::AppSrc>().map_err(|_| anyhow::anyhow!("not an appsrc"))?;
        let sink = get("sink")?.downcast::<gst_app::AppSink>().map_err(|_| anyhow::anyhow!("not an appsink"))?;
        pipeline.set_state(gst::State::Playing).context("the encoder does not start")?;
        Ok(Encoder {
            pipeline,
            src,
            sink,
            width,
            height,
            share,
            start: Instant::now(),
            fresh: true,
            nudge,
            copy_pending: false,
            traffic: None,
            threads: format!("{src_name}:"),
            seen: HashMap::new(),
            counted: 0,
            counted_at: Instant::now(),
        })
    }

    /// Adds the CPU time its threads took since the last time to the
    /// connection's.
    fn count_cpu(&mut self) {
        let Some(t) = &self.traffic else { return };
        let total = crate::cpu::threads_named(&self.threads, &mut self.seen);
        t.cpu(Codec::H264, Duration::from_nanos(total.saturating_sub(self.counted)));
        self.counted = total;
        self.counted_at = Instant::now();
    }

    /// Whether this encoder works, and whether it needs nudging: a
    /// picture's data comes out at once, or only once a second picture
    /// went in.
    fn probe(&mut self) -> Result<bool> {
        let frame = Frame::blank(self.width, self.height);
        self.push(&frame)?;
        if self.pull(gst::ClockTime::from_mseconds(1500)).is_some_and(|au| !au.is_empty()) {
            return Ok(false);
        }
        self.push(&frame)?;
        match self.pull(gst::ClockTime::from_seconds(2)) {
            Some(au) if !au.is_empty() => Ok(true),
            _ => bail!("the encoder gave nothing"),
        }
    }

    fn push(&mut self, frame: &Frame) -> Result<()> {
        let (width, height) = (self.width, self.height);
        let mut data = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for &p in &frame.row(y)[..width] {
                data.extend_from_slice(&p.to_le_bytes());
            }
        }
        let mut buf = gst::Buffer::from_mut_slice(data);
        buf.get_mut().unwrap().set_pts(gst::ClockTime::from_nseconds(self.start.elapsed().as_nanos() as u64));
        self.src.push_buffer(buf).context("the encoder stopped")?;
        Ok(())
    }

    fn pull(&self, timeout: gst::ClockTime) -> Option<Vec<u8>> {
        let sample = self.sink.try_pull_sample(timeout)?;
        let map = sample.buffer()?.map_readable().ok()?;
        Some(map.as_slice().to_vec())
    }

    /// The top left `width`×`height` of `frame` as H.264 access units, to
    /// be decoded in order: this picture's, after (with an encoder that
    /// needs nudging) the copy of the last one.
    pub fn encode(&mut self, frame: &Frame, width: usize, height: usize) -> Result<Vec<Vec<u8>>> {
        if (width, height) != (self.width, self.height) || frame.width < width || frame.height < height {
            bail!("the picture does not fit the encoder");
        }
        const WAIT: gst::ClockTime = gst::ClockTime::from_seconds(2);
        let mut aus = Vec::new();
        self.push(frame)?;
        if self.nudge {
            if self.copy_pending {
                aus.push(self.pull(WAIT).context("the encoder gave nothing")?);
            }
            self.push(frame)?;
            self.copy_pending = true;
        }
        aus.push(self.pull(WAIT).context("the encoder gave nothing")?);
        if self.counted_at.elapsed() >= Duration::from_secs(1) {
            self.count_cpu();
        }
        Ok(aus)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.count_cpu();
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x264_floors() {
        assert_eq!([2.0, 1.0, 0.35].map(x264_qp_min), [18, 20, 26]);
    }

    #[test]
    fn bitrates() {
        assert_eq!(bitrate(1920, 1080), 6_220_800);
        assert_eq!(bitrate(640, 480), 2_000_000);
        assert_eq!(bitrate(8192, 8192), 20_000_000);
    }

    #[test]
    fn encodes_when_there_is_an_encoder() {
        let Some(kind) = encoder(192, 128) else {
            return;
        };
        let traffic = Arc::new(Traffic::new(std::path::Path::new("/nonexistent"), None));
        let mut e = Encoder::new(192, 128, 1.0, Some(traffic.clone())).unwrap();
        let aus = e.encode(&Frame::blank(194, 129), 192, 128).unwrap();
        assert_eq!(aus.len(), 1);
        let au = &aus[0];
        // Annex B, with the parameter sets (SPS, NAL type 7) and a key
        // frame (IDR, 5).
        assert_eq!(&au[..4], &[0, 0, 0, 1]);
        let types: Vec<u8> = au.windows(4).filter(|w| w[..3] == [0, 0, 1]).map(|w| w[3] & 0x1f).collect();
        assert!(types.contains(&7) && types.contains(&5), "{types:?}");
        // The profile (after the SPS's type): Constrained Baseline.
        if kind.baseline {
            let sps = au.windows(4).position(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7).unwrap() + 4;
            assert_eq!((au[sps], au[sps + 1] & 0x40), (66, 0x40));
        }
        assert!(e.encode(&Frame::blank(194, 129), 194, 129).is_err());
        // Later pictures: one, or with nudging the last one's copy too.
        let aus = e.encode(&Frame::blank(194, 129), 192, 128).unwrap();
        assert_eq!(aus.len(), if e.nudge { 2 } else { 1 });
        // Its threads are found by their name, for the CPU time.
        e.count_cpu();
        assert!(!e.seen.is_empty());
        drop(e);
        assert!(traffic.text(false).lines().any(|l| l.starts_with("cpu_h264_ms = ")));
    }

    /// A screen too big for the hardware's encoder gets one that takes it.
    #[test]
    fn big_screens() {
        assert!(!gstreamer() || !takes("no such encoder", "I420", 640, 480));
        for (w, h) in [(1920, 1080), (5120, 1440)] {
            let Some(kind) = encoder(w, h) else { continue };
            assert!(takes(kind.name, kind.format, w, h));
            let mut e = Encoder::new(w, h, 1.0, None).unwrap();
            assert!(!e.encode(&Frame::blank(w, h), w, h).unwrap()[0].is_empty(), "{} at {w}×{h}", kind.name);
        }
    }
}
