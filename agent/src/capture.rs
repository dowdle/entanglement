//! Reads the desktop's screen from a PipeWire stream (shared-memory BGRx
//! frames) and publishes each new frame, and the pointer from the stream's
//! cursor metadata.

use std::sync::{Arc, Mutex};

use anyhow::Result;
use pipewire as pw;
use pw::spa;
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::Pod;

use crate::frame::{CursorShape, Frames};

/// What the capture thread can be asked to do while it runs.
enum Request {
    /// Offer only this size: GNOME then resizes its virtual monitor.
    Size(u32, u32),
    /// Read another PipeWire node instead (KWin's new stream after a
    /// resize); the number counts the tries.
    Node(u32, u32),
}

/// A handle on the running capture.
pub struct Resizer {
    tx: Mutex<pw::channel::Sender<Request>>,
    crop: Arc<Mutex<Option<(usize, usize)>>>,
}

impl Resizer {
    fn send(&self, r: Request) -> Result<()> {
        self.tx.lock().unwrap().send(r).map_err(|_| anyhow::anyhow!("the screen capture has stopped"))
    }

    /// Frames larger than `size` are cut to it (the right and bottom
    /// edges): a stream a few pixels larger than the screen wanted.
    pub fn crop(&self, size: Option<(u32, u32)>) {
        *self.crop.lock().unwrap() = size.map(|(w, h)| (w as usize, h as usize));
    }

    /// Reads node `node` from now on.
    pub fn switch(&self, node: u32) -> Result<()> {
        self.send(Request::Node(node, 0))
    }
}

impl crate::rfb::Resize for Resizer {
    fn resize(&self, width: u32, height: u32) -> Result<(u32, u32)> {
        self.send(Request::Size(width, height))?;
        Ok((width, height))
    }
}

/// Starts reading PipeWire node `node` in a thread of its own. `width` and
/// `height` are the size asked for: with `exact` only that size is
/// accepted (GNOME then makes its virtual monitor that size), otherwise any
/// size, preferably that one. The process exits if the stream fails, or
/// (`exact`: GNOME) if it goes away; otherwise (KWin, whose closing streams
/// the KWin side replaces) the capture waits for the next node.
pub fn spawn(node: u32, width: u32, height: u32, exact: bool, frames: Arc<Frames>) -> Resizer {
    let (tx, rx) = pw::channel::channel();
    let retry = tx.clone();
    let crop: Arc<Mutex<Option<(usize, usize)>>> = Default::default();
    let c = crop.clone();
    std::thread::Builder::new()
        .name("capture".into())
        .spawn(move || {
            let st = State { format: Default::default(), frames, crop: c };
            if let Err(e) = run(node, width, height, exact, st, rx, retry) {
                eprintln!("screen capture failed: {e}");
            }
            std::process::exit(1);
        })
        .unwrap();
    Resizer { tx: Mutex::new(tx), crop }
}

struct State {
    format: VideoInfoRaw,
    frames: Arc<Frames>,
    crop: Arc<Mutex<Option<(usize, usize)>>>,
}

fn run(
    node: u32,
    width: u32,
    height: u32,
    exact: bool,
    st: State,
    requests: pw::channel::Receiver<Request>,
    retry: pw::channel::Sender<Request>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let stream = pw::stream::StreamRc::new(
        core,
        "entanglement-agent",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;

    let ml = mainloop.clone();
    // The node the stream is moving to on purpose, and the try.
    let switching: std::rc::Rc<std::cell::Cell<Option<(u32, u32)>>> = Default::default();
    let sw = switching.clone();
    let _listener = stream
        .add_local_listener_with_user_data(st)
        .state_changed(move |_, _, old, new| {
            eprintln!("capture: {old:?} → {new:?}");
            use pw::stream::StreamState::*;
            if matches!(new, Streaming) {
                sw.set(None);
            }
            // A new node may not be known to PipeWire's session manager
            // yet: try again for a while.
            if let (Error(_), Some((node, tries))) = (&new, sw.get())
                && tries < 10
            {
                let _ = retry.send(Request::Node(node, tries + 1));
                return;
            }
            // Error, or the stream went away after it had been running.
            if matches!(new, Error(_)) || (exact && matches!(new, Unconnected) && !matches!(old, Connecting) && sw.get().is_none()) {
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
            let Some(mut buffer) = stream.dequeue_buffer() else {
                if crate::trace() {
                    eprintln!("capture: no buffer to take");
                }
                return;
            };
            if crate::trace() {
                eprintln!("capture: a buffer");
            }
            if let Some(c) = buffer.find_meta::<spa::buffer::meta::MetaCursor>()
                && c.id() != 0
            {
                let p = c.position();
                if crate::trace() {
                    eprintln!("capture: pointer at {},{}", p.x, p.y);
                }
                let shape = c.bitmap().and_then(|b| cursor_shape(b, c.hotspot()));
                st.frames.move_pointer(p.x, p.y, shape);
            }
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else {
                if crate::trace() {
                    eprintln!("capture: a buffer with no data");
                }
                return;
            };
            let (w, h) = (st.format.size().width as usize, st.format.size().height as usize);
            let chunk = d.chunk();
            let (size, offset, stride) = (chunk.size() as usize, chunk.offset() as usize, chunk.stride() as usize);
            // A buffer that carries only the pointer: an empty chunk
            // (Mutter), or one marked corrupted whose pixels are an older
            // picture (KWin).
            if size == 0 || w == 0 || h == 0 || chunk.flags().contains(spa::buffer::ChunkFlags::CORRUPTED) {
                if crate::trace() {
                    eprintln!("capture: skipped a buffer: size {size}, {w}×{h}, flags {:?}, type {:?}", chunk.flags(), d.type_());
                }
                return;
            }
            let stride = if stride == 0 { w * 4 } else { stride };
            let Some(bytes) = d.data() else {
                if crate::trace() {
                    eprintln!("capture: skipped a buffer that is not mapped (type {:?})", d.type_());
                }
                return;
            };
            if offset + stride * (h - 1) + w * 4 > bytes.len() {
                if crate::trace() {
                    eprintln!("capture: skipped a buffer smaller than its picture ({} bytes)", bytes.len());
                }
                return;
            }
            let (w, h) = match *st.crop.lock().unwrap() {
                Some((cw, ch)) => (w.min(cw), h.min(ch)),
                None => (w, h),
            };
            let mut pixels = Vec::with_capacity(w * h);
            for y in 0..h {
                let row = &bytes[offset + y * stride..offset + y * stride + w * 4];
                pixels.extend(row.as_chunks::<4>().0.iter().map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])));
            }
            st.frames.publish(w, h, pixels);
        })
        .register()?;

    let bytes = format_pod(width, height, exact)?;
    let meta = cursor_meta_pod()?;
    let mut params = [Pod::from_bytes(&bytes).unwrap(), Pod::from_bytes(&meta).unwrap()];
    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    // Size changes asked for by viewers, and node changes.
    let weak = stream.downgrade();
    let _requests = requests.attach(mainloop.loop_(), move |r| {
        let Some(stream) = weak.upgrade() else { return };
        match r {
            Request::Size(w, h) => {
                let result = format_pod(w, h, true).and_then(|bytes| {
                    let pod = Pod::from_bytes(&bytes).ok_or_else(|| anyhow::anyhow!("bad format"))?;
                    Ok(stream.update_params(&mut [pod])?)
                });
                match result {
                    Ok(()) => eprintln!("capture: asking for {w}×{h}"),
                    Err(e) => eprintln!("capture: cannot ask for {w}×{h}: {e}"),
                }
            }
            Request::Node(node, tries) => {
                if tries > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                switching.set(Some((node, tries)));
                let result = stream.disconnect().map_err(anyhow::Error::from).and_then(|_| {
                    // The stream keeps the target of its first connection
                    // (node.target, an id) in its properties: point it at
                    // the new node. (target.object would be read as a
                    // serial number.)
                    let props = pw::properties::properties! {
                        "node.target" => node.to_string(),
                    };
                    unsafe { pw::sys::pw_stream_update_properties(stream.as_raw_ptr(), &props.as_raw().dict) };
                    let bytes = format_pod(width, height, false)?;
                    let meta = cursor_meta_pod()?;
                    let pod = Pod::from_bytes(&bytes).ok_or_else(|| anyhow::anyhow!("bad format"))?;
                    let meta = Pod::from_bytes(&meta).ok_or_else(|| anyhow::anyhow!("bad format"))?;
                    Ok(stream.connect(
                        spa::utils::Direction::Input,
                        Some(node),
                        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
                        &mut [pod, meta],
                    )?)
                });
                match result {
                    Ok(()) => eprintln!("capture: reading stream {node}"),
                    Err(e) => {
                        eprintln!("capture: cannot read stream {node}: {e}");
                        switching.set(None);
                    }
                }
            }
        }
    });
    mainloop.run();
    anyhow::bail!("the screen stream ended")
}

/// The pointer's picture from the cursor metadata, as premultiplied RGBA
/// (what Mutter and KWin send; other byte orders are put in order).
fn cursor_shape(b: &spa::buffer::meta::MetaBitmap, hot: spa::utils::Point) -> Option<CursorShape> {
    let size = b.size();
    let (w, h) = (size.width as usize, size.height as usize);
    // A bitmap of size 0 says "no change"; a cursor that is hidden comes
    // as a transparent picture.
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    let data = b.bitmap_data()?;
    let stride = b.stride().unsigned_abs() as usize;
    if stride < w * 4 || data.len() < stride * (h - 1) + w * 4 {
        return None;
    }
    // Where R, G, B and A are in each pixel.
    let order: [usize; 4] = match b.format() {
        VideoFormat::RGBA => [0, 1, 2, 3],
        VideoFormat::BGRA => [2, 1, 0, 3],
        VideoFormat::ARGB => [1, 2, 3, 0],
        VideoFormat::ABGR => [3, 2, 1, 0],
        f => {
            eprintln!("capture: pointer picture in an unknown format {f:?}");
            return None;
        }
    };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for p in data[y * stride..y * stride + w * 4].as_chunks::<4>().0 {
            rgba.extend(order.map(|i| p[i]));
        }
    }
    let clamp = |v: i32, max: usize| (v.max(0) as usize).min(max - 1);
    Some(CursorShape { width: w, height: h, hot_x: clamp(hot.x, w), hot_y: clamp(hot.y, h), rgba })
}

/// Size of the cursor metadata for a `w`×`h` pointer picture.
const fn cursor_meta_size(w: usize, h: usize) -> i32 {
    (std::mem::size_of::<spa::sys::spa_meta_cursor>() + std::mem::size_of::<spa::sys::spa_meta_bitmap>() + w * h * 4) as i32
}

/// Asks for the pointer as metadata in the buffers (pictures up to
/// 1024×1024).
fn cursor_meta_pod() -> Result<Vec<u8>> {
    use spa::pod::{ChoiceValue, Object, Property, PropertyFlags, Value};
    use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Id};
    let meta = Object {
        type_: spa::sys::SPA_TYPE_OBJECT_ParamMeta,
        id: spa::sys::SPA_PARAM_Meta,
        properties: vec![
            Property { key: spa::sys::SPA_PARAM_META_type, flags: PropertyFlags::empty(), value: Value::Id(Id(spa::sys::SPA_META_Cursor)) },
            Property {
                key: spa::sys::SPA_PARAM_META_size,
                flags: PropertyFlags::empty(),
                value: Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range { default: cursor_meta_size(64, 64), min: cursor_meta_size(1, 1), max: cursor_meta_size(1024, 1024) },
                ))),
            },
        ],
    };
    Ok(spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(meta))?.0.into_inner())
}

/// The formats the agent takes: BGRx or BGRA at `width`×`height` (only that
/// size with `exact`, otherwise any size, preferably that one).
fn format_pod(width: u32, height: u32, exact: bool) -> Result<Vec<u8>> {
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
    Ok(bytes)
}
