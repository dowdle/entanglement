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

/// The decoder this computer has (None: the client does not ask for H.264).
pub fn decoder() -> Option<&'static str> {
    static FOUND: OnceLock<Option<&str>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        gst::init().ok()?;
        let d = DECODERS.into_iter().find(|n| gst::ElementFactory::find(n).is_some());
        if crate::ui::trace() {
            eprintln!("H.264 decoder: {}", d.unwrap_or("none"));
        }
        d
    })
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
