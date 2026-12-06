//! VNC's "Open H.264" encoding (50), decoded with GStreamer: the server
//! sends moving pictures this way. Each rectangle has its own decoder;
//! a rectangle's data is its length, flags (1: start its decoder afresh,
//! 2: all of them) and H.264 (Annex B, one picture).
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

/// Decoders, best first: hardware, then software.
const DECODERS: [&str; 5] = ["vah264dec", "nvh264dec", "avdec_h264", "openh264dec", "v4l2slh264dec"];
/// The software ones.
const SOFTWARE: [&str; 2] = ["avdec_h264", "openh264dec"];

static CHOICE: OnceLock<String> = OnceLock::new();

/// Sets which decoder to use: "auto" (the best one found), "software",
/// "off" (no H.264) or a GStreamer element's name. Before the first
/// connection; later calls are ignored.
pub fn choose(choice: &str) {
    let c = choice.trim();
    let _ = CHOICE.set(if c.is_empty() { "auto".into() } else { c.into() });
}

/// The choice given to [`choose`].
pub fn choice() -> &'static str {
    CHOICE.get().map(String::as_str).unwrap_or("auto")
}

/// Whether `choice` names a decoder setting: auto, software, off or an
/// element's name.
pub fn valid_choice(choice: &str) -> bool {
    !choice.is_empty() && choice.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The decoder this computer has (None: the client does not ask for H.264).
pub fn decoder() -> Option<&'static str> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let wanted: Vec<&str> = match choice() {
                "off" => return None,
                "auto" => DECODERS.to_vec(),
                "software" => SOFTWARE.to_vec(),
                name => vec![name],
            };
            gst::init().ok()?;
            let d = wanted.into_iter().find(|n| gst::ElementFactory::find(n).is_some());
            if d.is_none() && !matches!(choice(), "auto" | "software") {
                eprintln!("entanglement: no GStreamer element {}: no H.264", choice());
            }
            if crate::ui::trace() {
                eprintln!("H.264 decoder: {} (setting {})", d.unwrap_or("none"), choice());
            }
            d.map(String::from)
        })
        .as_deref()
}

struct Decoder {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    sink: gst_app::AppSink,
}

impl Decoder {
    fn new(name: &str) -> Result<Decoder> {
        let desc = format!(
            "appsrc name=src is-live=true format=time caps=video/x-h264,stream-format=byte-stream,alignment=au \
             ! h264parse ! {name} name=dec ! videoconvert ! video/x-raw,format=BGRA ! appsink name=sink sync=false"
        );
        let pipeline = gst::parse::launch(&desc)?.downcast::<gst::Pipeline>().map_err(|_| anyhow::anyhow!("not a pipeline"))?;
        let get = |n: &str| pipeline.by_name(n).with_context(|| format!("no {n}"));
        let dec = get("dec")?;
        // One picture in, one out: no frame threads.
        for (k, v) in [("max-threads", "1"), ("thread-type", "slice")] {
            if dec.has_property(k, None) {
                dec.set_property_from_str(k, v);
            }
        }
        let src = get("src")?.downcast::<gst_app::AppSrc>().map_err(|_| anyhow::anyhow!("not an appsrc"))?;
        let sink = get("sink")?.downcast::<gst_app::AppSink>().map_err(|_| anyhow::anyhow!("not an appsink"))?;
        pipeline.set_state(gst::State::Playing)?;
        Ok(Decoder { pipeline, src, sink })
    }

    /// One picture, as BGRA of `w`×`h` (None: the decoder holds it back).
    fn decode(&mut self, data: Vec<u8>, w: usize, h: usize) -> Result<Option<Vec<u8>>> {
        self.src.push_buffer(gst::Buffer::from_mut_slice(data)).context("the decoder stopped")?;
        let Some(sample) = self.sink.try_pull_sample(gst::ClockTime::from_mseconds(500)) else { return Ok(None) };
        let buf = sample.buffer().context("no picture")?;
        let map = buf.map_readable()?;
        let caps = sample.caps().context("no format")?;
        let info = gstreamer_video::VideoInfo::from_caps(caps)?;
        if (info.width() as usize, info.height() as usize) != (w, h) {
            bail!("an H.264 picture of {}×{} for a {w}×{h} area", info.width(), info.height());
        }
        let stride = info.stride()[0] as usize;
        let mut px = Vec::with_capacity(w * h * 4);
        for row in 0..h {
            px.extend_from_slice(&map[row * stride..row * stride + w * 4]);
        }
        Ok(Some(px))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// The decoders of one connection, by rectangle.
#[derive(Default)]
pub struct Contexts {
    decoders: HashMap<(usize, usize, usize, usize), Decoder>,
}

impl Contexts {
    pub fn decode(&mut self, rect: (usize, usize, usize, usize), flags: u32, data: Vec<u8>) -> Result<Option<Vec<u8>>> {
        let name = decoder().context("the server sent H.264, which this computer cannot decode")?;
        if flags & 2 != 0 {
            self.decoders.clear();
        }
        if flags & 1 != 0 {
            self.decoders.remove(&rect);
        }
        let d = match self.decoders.entry(rect) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(Decoder::new(name)?),
        };
        d.decode(data, rect.2, rect.3)
    }
}
