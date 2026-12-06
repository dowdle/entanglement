//! Reads the desktop's screen from a PipeWire stream (shared-memory BGRx
//! frames) and publishes each new frame.

use std::sync::Arc;

use anyhow::Result;
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;

use crate::frame::Frames;

/// Starts reading PipeWire node `node` in a thread of its own. `width` and
/// `height` are the size asked for: with `exact` only that size is
/// accepted (GNOME then makes its virtual monitor that size), otherwise any
/// size, preferably that one. The process exits if the stream fails.
pub fn spawn(node: u32, width: u32, height: u32, exact: bool, frames: Arc<Frames>) {
    std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            if let Err(e) = run(node, width, height, exact, frames) {
                eprintln!("screen capture failed: {e}");
            }
            std::process::exit(1);
        })
        .unwrap();
}

struct State {
    format: VideoInfoRaw,
    frames: Arc<Frames>,
}

fn run(node: u32, width: u32, height: u32, exact: bool, frames: Arc<Frames>) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let stream = pw::stream::StreamBox::new(
        &core,
        "entanglement-agent",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;

    let ml = mainloop.clone();
    let _listener = stream
        .add_local_listener_with_user_data(State { format: Default::default(), frames })
        .state_changed(move |_, _, old, new| {
            eprintln!("capture: {old:?} → {new:?}");
            use pw::stream::StreamState::*;
            // Error, or the stream went away after it had been running.
            if matches!(new, Error(_)) || (matches!(new, Unconnected) && !matches!(old, Connecting)) {
                ml.quit();
            }
        })
        .param_changed(|_, st, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if st.format.parse(param).is_ok() {
                let s = st.format.size();
                eprintln!("capture: {}×{} {:?}", s.width, s.height, st.format.format());
            }
        })
        .process(|stream, st| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else { return };
            let (w, h) = (st.format.size().width as usize, st.format.size().height as usize);
            let chunk = d.chunk();
            let (size, offset, stride) = (chunk.size() as usize, chunk.offset() as usize, chunk.stride() as usize);
            // An empty chunk carries only cursor or other metadata.
            if size == 0 || w == 0 || h == 0 {
                return;
            }
            let stride = if stride == 0 { w * 4 } else { stride };
            let Some(bytes) = d.data() else { return };
            if offset + stride * (h - 1) + w * 4 > bytes.len() {
                return;
            }
            let mut pixels = Vec::with_capacity(w * h);
            for y in 0..h {
                let row = &bytes[offset + y * stride..offset + y * stride + w * 4];
                pixels.extend(row.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])));
            }
            st.frames.publish(w, h, pixels);
        })
        .register()?;

    let size = if exact {
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Rectangle,
            spa::utils::Rectangle { width, height }
        )
    } else {
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle { width, height },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle { width: 8192, height: 8192 }
        )
    };
    let format = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(spa::param::format::FormatProperties::MediaType, Id, spa::param::format::MediaType::Video),
        spa::pod::property!(spa::param::format::FormatProperties::MediaSubtype, Id, spa::param::format::MediaSubtype::Raw),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA
        ),
        size,
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 60, denom: 1 }
        ),
    );
    let bytes: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(format),
    )?
    .0
    .into_inner();
    let mut params = [Pod::from_bytes(&bytes).unwrap()];
    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    mainloop.run();
    anyhow::bail!("the screen stream ended")
}
