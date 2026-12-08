//! KDE Plasma: KWin's Wayland protocols. The screen comes from
//! `zkde_screencast_unstable_v1` (a PipeWire stream of the output), input
//! goes through `org_kde_kwin_fake_input`, and the keyboard layout comes
//! from the seat's keyboard (to turn VNC key symbols into key codes).
//!
//! The clipboard goes through `ext_data_control_v1`, or the older
//! `zwlr_data_control_v1` (KWin gives them to every client): the agent reads each new selection that has text, and
//! offers a viewer's text as the selection.
//!
//! Resizing: KWin's virtual output takes another mode (kscreen-doctor),
//! but keeps rendering itself at its first size; a screen cast of the
//! region the output covers is drawn at the new size, so after a resize the
//! agent reads such a region stream instead.
//!
//! Scale: the output gets KWin's scale (kscreen-doctor); its mode stays the
//! size in pixels, the region streamed is the output's logical size drawn
//! at that scale, and pointer positions are divided by it (fake input
//! takes logical positions).

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use wayland_client::protocol::{wl_keyboard, wl_output, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput as FakeInput;
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{
    self as stream, ZkdeScreencastStreamUnstableV1 as Stream,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::ZkdeScreencastUnstableV1 as Screencast;


use crate::clipboard::{Clipboard, Desktop};
use crate::input::{Axis, Input};

/// Text types offered and taken, best first.
const TEXT_TYPES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// Marks the agent's own selection, so it is not read back.
const OWN_TYPE: &str = "application/x-entanglement";

/// The pointer comes as metadata of the stream (zkde_screencast's pointer
/// mode 4), and viewers draw it.
const POINTER: u32 = 4;
use crate::keymap::KeyTable;

pub struct Session {
    pub node: u32,
    pub input: KdeInput,
    pub screen: Screen,
}

/// What resizing needs: KWin's screen casting and the stream in use.
pub struct Screen {
    conn: Connection,
    screencast: Screencast,
    qh: QueueHandle<State>,
    current: Arc<Mutex<Option<Stream>>>,
    nodes: mpsc::Receiver<Result<u32, String>>,
    socket: PathBuf,
    /// The output's scale, shared with the input.
    scale: Arc<Mutex<f64>>,
    /// KWin closed the stream in use (Plasma 6.3 does on some scale
    /// changes): a new one is opened.
    closes: Option<mpsc::Receiver<()>>,
}

/// Resizes the Plasma session's screen (see the module's notes).
pub struct Resizer {
    screen: Mutex<Screen>,
    capture: crate::capture::Resizer,
    /// The screen's size now.
    size: Mutex<(u32, u32)>,
}

pub struct KdeInput {
    conn: Connection,
    fake: FakeInput,
    keys: Arc<Mutex<Option<KeyTable>>>,
    /// key symbol → the key code pressed for it, so the release matches
    /// even if Shift changed the symbol in between.
    held: Mutex<HashMap<u32, u32>>,
    /// The output's scale: pointer positions in screen pixels are divided
    /// by it.
    scale: Arc<Mutex<f64>>,
}

#[derive(Default)]
struct State {
    output: Option<wl_output::WlOutput>,
    /// The output's current size (its mode).
    output_size: (i32, i32),
    screencast: Option<Screencast>,
    fake: Option<FakeInput>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    node: Option<u32>,
    failed: Option<String>,
    keys: Arc<Mutex<Option<KeyTable>>>,
    /// The stream the agent reads: when KWin closes it, a new one is
    /// opened (or, before there is a resizer, the session is over).
    current: Arc<Mutex<Option<Stream>>>,
    closed: Option<mpsc::Sender<()>>,
    /// Once running, where new streams' nodes (or errors) go.
    new_nodes: Option<mpsc::Sender<Result<u32, String>>>,
    ext_data_control: Option<ext_dc::DcManager>,
    wlr_data_control: Option<wlr_dc::DcManager>,
    clipboard: Option<Arc<Clipboard>>,
    /// Destroys the current selection (when the next one comes).
    offer: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_output" if s.output.is_none() => s.output = Some(reg.bind(name, version.min(4), qh, ())),
                "wl_seat" if s.seat.is_none() => s.seat = Some(reg.bind(name, version.min(7), qh, ())),
                "zkde_screencast_unstable_v1" => s.screencast = Some(reg.bind(name, version.min(4), qh, ())),
                "org_kde_kwin_fake_input" => s.fake = Some(reg.bind(name, version.min(5), qh, ())),
                "ext_data_control_manager_v1" => s.ext_data_control = Some(reg.bind(name, 1, qh, ())),
                "zwlr_data_control_manager_v1" => s.wlr_data_control = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(s: &mut Self, seat: &wl_seat::WlSeat, ev: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = ev
            && c.contains(wl_seat::Capability::Keyboard)
            && s.keyboard.is_none()
        {
            s.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(s: &mut Self, _: &wl_keyboard::WlKeyboard, ev: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } = ev {
            match read_keymap(fd.as_raw_fd(), size as usize).and_then(KeyTable::from_text) {
                Some(t) => {
                    eprintln!("keyboard layout: {} key symbols", t.len());
                    *s.keys.lock().unwrap() = Some(t);
                }
                None => eprintln!("could not read the keyboard layout"),
            }
        }
    }
}

/// The keymap is a NUL-terminated text in shared memory.
fn read_keymap(fd: i32, size: usize) -> Option<String> {
    if size == 0 {
        return None;
    }
    unsafe {
        let p = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ, libc::MAP_PRIVATE, fd, 0);
        if p == libc::MAP_FAILED {
            return None;
        }
        let bytes = std::slice::from_raw_parts(p as *const u8, size);
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(size);
        let text = String::from_utf8_lossy(&bytes[..end]).into_owned();
        libc::munmap(p, size);
        Some(text)
    }
}

impl Dispatch<Stream, ()> for State {
    fn event(s: &mut Self, st: &Stream, ev: stream::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use wayland_client::Proxy;
        match ev {
            stream::Event::Created { node } => match &s.new_nodes {
                Some(tx) => {
                    let _ = tx.send(Ok(node));
                }
                None => s.node = Some(node),
            },
            stream::Event::Failed { error } => match &s.new_nodes {
                Some(tx) => {
                    let _ = tx.send(Err(error));
                }
                None => s.failed = Some(error),
            },
            stream::Event::Closed => {
                // Only the stream in use matters: older ones close after a
                // resize.
                if s.current.lock().unwrap().as_ref().is_some_and(|c| c.id() == st.id()) {
                    eprintln!("KWin closed the screen stream");
                    if s.closed.as_ref().is_none_or(|tx| tx.send(()).is_err()) {
                        std::process::exit(0);
                    }
                }
            }
            _ => {}
        }
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for State {
            fn event(_: &mut Self, _: &$t, _: <$t as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events!(Screencast, FakeInput);

/// The clipboard through `ext_data_control_v1`.
mod ext_dc {
    pub(super) use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1 as DcManager;
    use wayland_protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1::{self as dc_device, ExtDataControlDeviceV1 as DcDevice},
        ext_data_control_offer_v1::{self as dc_offer, ExtDataControlOfferV1 as DcOffer},
        ext_data_control_source_v1::{self as dc_source, ExtDataControlSourceV1 as DcSource},
    };
    include!("kde_data_control.rs");
}

/// The clipboard through `zwlr_data_control_v1` (older KWin).
mod wlr_dc {
    pub(super) use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as DcManager;
    use wayland_protocols_wlr::data_control::v1::client::{
        zwlr_data_control_device_v1::{self as dc_device, ZwlrDataControlDeviceV1 as DcDevice},
        zwlr_data_control_offer_v1::{self as dc_offer, ZwlrDataControlOfferV1 as DcOffer},
        zwlr_data_control_source_v1::{self as dc_source, ZwlrDataControlSourceV1 as DcSource},
    };
    include!("kde_data_control.rs");
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(s: &mut Self, _: &wl_output::WlOutput, ev: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_output::Event::Mode { flags: WEnum::Value(f), width, height, .. } = ev
            && f.contains(wl_output::Mode::Current)
        {
            s.output_size = (width, height);
        }
    }
}

/// KWin's Wayland socket. When started together with the desktop, the
/// agent learns it from the user's systemd environment once Plasma has
/// put it there.
fn wayland_socket() -> Result<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?);
    if let Some(d) = std::env::var_os("WAYLAND_DISPLAY") {
        return Ok(runtime.join(d));
    }
    let t0 = Instant::now();
    let mut said = false;
    loop {
        if let Some(d) = user_environment("WAYLAND_DISPLAY") {
            let path = runtime.join(d);
            if path.exists() {
                return Ok(path);
            }
        }
        if t0.elapsed() > Duration::from_secs(90) {
            bail!("Plasma did not start (no WAYLAND_DISPLAY in the session after 90 s)");
        }
        if !said {
            eprintln!("waiting for KWin");
            said = true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// A variable of the user's systemd environment (`systemctl --user
/// show-environment`).
fn user_environment(name: &str) -> Option<String> {
    let conn = zbus::blocking::Connection::session().ok()?;
    let p = zbus::blocking::Proxy::new(&conn, "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager").ok()?;
    let env: Vec<String> = p.get_property("Environment").ok()?;
    env.into_iter().find_map(|e| e.strip_prefix(&format!("{name}=")).map(str::to_string))
}

impl Session {
    /// `width`×`height`: the size KWin was started with (its output is
    /// drawn at that size).
    pub fn start(width: u32, height: u32, clipboard: Arc<Clipboard>) -> Result<Session> {
        let socket = wayland_socket()?;
        let stream = UnixStream::connect(&socket).with_context(|| format!("cannot connect to KWin at {}", socket.display()))?;
        let conn = Connection::from_socket(stream)?;
        let mut queue: EventQueue<State> = conn.new_event_queue();
        let qh = queue.handle();
        let mut st = State::default();
        conn.display().get_registry(&qh, ());
        for _ in 0..3 {
            queue.roundtrip(&mut st)?;
        }
        let sc = st.screencast.clone().ok_or_else(|| anyhow!("KWin offers no screen casting (zkde_screencast_unstable_v1)"))?;
        let output = st.output.clone().ok_or_else(|| anyhow!("KWin has no output"))?;
        let fake = st.fake.clone().ok_or_else(|| anyhow!("KWin offers no input injection (org_kde_kwin_fake_input)"))?;
        if st.keys.lock().unwrap().is_none() {
            eprintln!("no keyboard layout yet; keys will work once KWin sends one");
        }

        // KWin restores the mode the output had last time (a resized
        // session's); it must be the size KWin draws at.
        if let Err(e) = set_mode(&socket, width, height, 1.0) {
            eprintln!("cannot set KWin's screen to {width}×{height}: {e:#}");
        }
        let first = sc.stream_output(&output, POINTER, &qh, ());
        *st.current.lock().unwrap() = Some(first);
        let t0 = Instant::now();
        while st.node.is_none() && st.failed.is_none() {
            if t0.elapsed() > Duration::from_secs(30) {
                bail!("KWin did not start the screen stream");
            }
            queue.blocking_dispatch(&mut st)?;
        }
        if let Some(e) = st.failed.take() {
            bail!("KWin could not stream the screen: {e}");
        }
        let node = st.node.unwrap();
        fake.authenticate("Entanglement".into(), "remote desktop session".into());
        conn.flush()?;

        let scale = Arc::new(Mutex::new(1.0));
        let input = KdeInput { conn: conn.clone(), fake, keys: st.keys.clone(), held: Mutex::new(HashMap::new()), scale: scale.clone() };
        let desktop: Option<Box<dyn Desktop>> = match (st.ext_data_control.clone(), st.wlr_data_control.clone(), st.seat.clone()) {
            (Some(m), _, Some(seat)) => Some(Box::new(ext_dc::KdeClipboard::new(m, &seat, &conn, &qh))),
            (None, Some(m), Some(seat)) => Some(Box::new(wlr_dc::KdeClipboard::new(m, &seat, &conn, &qh))),
            _ => None,
        };
        match desktop {
            Some(d) => {
                st.clipboard = Some(clipboard.clone());
                clipboard.set_desktop(d);
            }
            None => eprintln!("KWin offers no clipboard access (ext_ or zwlr_data_control_v1): no copy and paste"),
        }
        let (tx, nodes) = mpsc::channel();
        st.new_nodes = Some(tx);
        let (tx, closes) = mpsc::channel();
        st.closed = Some(tx);
        let screen =
            Screen { conn: conn.clone(), screencast: sc, qh: qh.clone(), current: st.current.clone(), nodes, socket, scale, closes: Some(closes) };
        // Keep reading KWin's events (keymap changes, the stream closing);
        // when KWin goes away the session is over.
        std::thread::Builder::new().name("kwin".into()).spawn(move || {
            loop {
                if let Err(e) = queue.blocking_dispatch(&mut st) {
                    eprintln!("KWin went away ({e}): the session has ended");
                    std::process::exit(0);
                }
            }
        })?;
        Ok(Session { node, input, screen })
    }
}

impl Resizer {
    /// `size`: the size the session started with. When KWin closes the
    /// stream in use, a new one of the same size and scale is opened (a
    /// few times; then the session is over).
    pub fn new(mut screen: Screen, capture: crate::capture::Resizer, size: (u32, u32)) -> Arc<Resizer> {
        let closes = screen.closes.take();
        let r = Arc::new(Resizer { screen: Mutex::new(screen), capture, size: Mutex::new(size) });
        let weak = Arc::downgrade(&r);
        if let Some(closes) = closes {
            let spawned = std::thread::Builder::new().name("kwin-reopen".into()).spawn(move || {
                let mut recent: Vec<Instant> = Vec::new();
                while closes.recv().is_ok() {
                    let Some(r) = weak.upgrade() else { return };
                    recent.retain(|t| t.elapsed() < Duration::from_secs(30));
                    recent.push(Instant::now());
                    if recent.len() > 5 {
                        eprintln!("KWin keeps closing the screen stream: the session has ended");
                        std::process::exit(0);
                    }
                    let s = r.screen.lock().unwrap();
                    let (w, h) = *r.size.lock().unwrap();
                    let scale = *s.scale.lock().unwrap();
                    if let Err(e) = r.stream(&s, w, h, scale) {
                        eprintln!("cannot open a new screen stream ({e:#}): the session has ended");
                        std::process::exit(0);
                    }
                }
            });
            if let Err(e) = spawned {
                eprintln!("cannot watch the screen stream ({e})");
            }
        }
        r
    }
}

impl Resizer {
    /// Makes the output `width`×`height` pixels at `scale`, and reads a
    /// stream of it.
    fn apply(&self, s: &Screen, width: u32, height: u32, scale: f64) -> Result<(u32, u32)> {
        // Steps of 1/8: KWin's output scales go in steps of 1/120 and the
        // region stream's scale is a Wayland fixed-point number (1/256);
        // only these are both, so the stream draws the output exactly.
        let scale = ((scale * 8.0).round() / 8.0).max(1.0);
        // KWin makes custom modes (CVT timings) only in widths that are
        // multiples of 8: the output gets the next such width, and the
        // stream shows the size asked for (the rest, up to 7 columns at
        // the right, is cut off). Viewers that get another size than they
        // asked for may ask again and again.
        let scale = set_mode(&s.socket, width.div_ceil(8) * 8, height, scale)?;
        self.stream(s, width, height, scale)
    }

    /// Reads a new stream of the output, `width`×`height` at `scale`.
    fn stream(&self, s: &Screen, width: u32, height: u32, scale: f64) -> Result<(u32, u32)> {
        // A region stream of the new size (in logical pixels, drawn at the
        // scale; up to a pixel larger, cut off by the capture); then the
        // capture moves to it and the old stream is closed.
        let logical = |n: u32| (n as f64 / scale).ceil() as u32;
        self.capture.crop(Some((width, height)));
        let stream = s.screencast.stream_region(0, 0, logical(width), logical(height), scale, POINTER, &s.qh, ());
        s.conn.flush()?;
        let node = match s.nodes.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(node)) => node,
            Ok(Err(e)) => bail!("KWin could not stream the screen: {e}"),
            Err(_) => bail!("KWin did not start the new screen stream"),
        };
        self.capture.switch(node)?;
        let old = s.current.lock().unwrap().replace(stream);
        if let Some(old) = old {
            old.close();
            s.conn.flush()?;
        }
        *self.size.lock().unwrap() = (width, height);
        *s.scale.lock().unwrap() = scale;
        eprintln!("screen {width}×{height} at scale {scale}: stream {node}");
        Ok((width, height))
    }
}

impl crate::rfb::Resize for Resizer {
    fn resize(&self, width: u32, height: u32) -> Result<(u32, u32)> {
        let s = self.screen.lock().unwrap();
        if *self.size.lock().unwrap() == (width, height) {
            return Ok((width, height));
        }
        let scale = *s.scale.lock().unwrap();
        self.apply(&s, width, height, scale)
    }

    fn set_scale(&self, scale: f64) -> Result<()> {
        let s = self.screen.lock().unwrap();
        if (*s.scale.lock().unwrap() - scale).abs() < 0.005 {
            return Ok(());
        }
        let (w, h) = *self.size.lock().unwrap();
        self.apply(&s, w, h, scale).map(|_| ())
    }
}

/// The output and its modes, as `kscreen-doctor -o` shows them.
#[derive(Debug, Default, PartialEq)]
struct Output {
    name: String,
    /// (mode id, width, height)
    modes: Vec<(String, u32, u32)>,
    /// custom modes in their list order (removing takes the index)
    custom: Vec<(u32, u32)>,
    /// In logical pixels (the mode's size divided by the scale).
    geometry: (u32, u32),
    scale: f64,
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // ESC [ ... final letter
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// "1600x900@59.95" → (1600, 900)
fn size_of(mode: &str) -> Option<(u32, u32)> {
    let (w, h) = mode.split('@').next()?.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim_end_matches(['*', '!']).trim().parse().ok()?))
}

/// The first output in kscreen-doctor's listing.
fn parse_output(text: &str) -> Option<Output> {
    let text = strip_ansi(text);
    let mut out: Option<Output> = None;
    let mut in_custom = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("Output:") {
            if out.is_some() {
                break;
            }
            out = Some(Output { name: rest.split_whitespace().nth(1)?.to_string(), ..Default::default() });
            continue;
        }
        let Some(o) = out.as_mut() else { continue };
        if in_custom && line.starts_with("\t\t") {
            if let Some(s) = t.split_once(':').and_then(|(_, m)| size_of(m.trim())) {
                o.custom.push(s);
            }
            continue;
        }
        in_custom = false;
        if let Some(rest) = t.strip_prefix("Modes:") {
            for tok in rest.split_whitespace() {
                if let Some((id, m)) = tok.split_once(':')
                    && let Some((w, h)) = size_of(m)
                {
                    o.modes.push((id.to_string(), w, h));
                }
            }
        } else if let Some(rest) = t.strip_prefix("Custom modes:") {
            in_custom = rest.trim() != "None";
        } else if let Some(rest) = t.strip_prefix("Geometry:")
            && let Some(s) = rest.split_whitespace().nth(1).and_then(size_of)
        {
            o.geometry = s;
        } else if let Some(rest) = t.strip_prefix("Scale:")
            && let Ok(s) = rest.trim().parse()
        {
            o.scale = s;
        }
    }
    out
}

fn kscreen_doctor(socket: &std::path::Path, args: &[String]) -> Result<String> {
    let out = Command::new("kscreen-doctor")
        .args(args)
        .env("WAYLAND_DISPLAY", socket)
        .env("QT_QPA_PLATFORM", "wayland")
        .output()
        .context("cannot run kscreen-doctor (Plasma's display tool)")?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if crate::trace() {
        eprintln!("kscreen-doctor {}: {}", args.join(" "), text.trim());
    }
    Ok(text)
}

fn output(socket: &std::path::Path) -> Result<Output> {
    parse_output(&kscreen_doctor(socket, &["-o".into()])?).context("kscreen-doctor shows no output")
}

/// Makes KWin's output `width`×`height` at `scale`: its own mode of that
/// size, or a custom one; custom modes of other sizes are then removed, so
/// they do not pile up in the user's display settings. Returns the scale
/// KWin took (in steps of 1/120: 1.67 becomes 1.675).
fn set_mode(socket: &std::path::Path, width: u32, height: u32, scale: f64) -> Result<f64> {
    let mut o = output(socket)?;
    let find = |o: &Output| o.modes.iter().find(|m| (m.1, m.2) == (width, height)).map(|m| m.0.clone());
    let id = match find(&o) {
        Some(id) => id,
        None => {
            kscreen_doctor(socket, &[format!("output.{}.addCustomMode.{width}.{height}.60000.full", o.name)])?;
            o = output(socket)?;
            find(&o).with_context(|| format!("KWin did not take a {width}×{height} mode"))?
        }
    };
    kscreen_doctor(socket, &[format!("output.{}.mode.{id}", o.name)])?;
    if (o.scale - scale).abs() > 0.005 {
        kscreen_doctor(socket, &[format!("output.{}.scale.{scale}", o.name)])?;
    }
    // KWin rounds the logical size its own way: a pixel either way.
    let near = |logical: u32, pixels: u32, scale: f64| (logical as f64 - pixels as f64 / scale).abs() <= 1.0;
    let t0 = Instant::now();
    loop {
        o = output(socket)?;
        if (o.scale - scale).abs() < 0.01 && near(o.geometry.0, width, o.scale) && near(o.geometry.1, height, o.scale) {
            break;
        }
        if t0.elapsed() > Duration::from_secs(3) {
            bail!("KWin's screen did not become {width}×{height} at scale {scale}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for (i, s) in o.custom.iter().enumerate().rev() {
        if *s != (width, height) {
            kscreen_doctor(socket, &[format!("output.{}.removeCustomMode.{i}", o.name)])?;
        }
    }
    Ok(o.scale)
}

impl KdeInput {
    fn flush(&self) {
        if let Err(e) = self.conn.flush() {
            eprintln!("input: {e}");
        }
    }
}

impl Input for KdeInput {
    fn pointer_to(&self, x: f64, y: f64) {
        if crate::trace() {
            eprintln!("input: pointer {x} {y}");
        }
        let scale = *self.scale.lock().unwrap();
        self.fake.pointer_motion_absolute(x / scale, y / scale);
        self.flush();
    }

    fn button(&self, button: u32, pressed: bool) {
        if crate::trace() {
            eprintln!("input: button {button:#x} {pressed}");
        }
        self.fake.button(button, pressed as u32);
        self.flush();
    }

    fn scroll(&self, axis: Axis, steps: i32) {
        // One wheel click is 15 (degrees), as KWin's own wheel events.
        let a = match axis {
            Axis::Vertical => 0,
            Axis::Horizontal => 1,
        };
        self.fake.axis(a, steps as f64 * 15.0);
        self.flush();
    }

    fn key(&self, keysym: u32, pressed: bool) {
        let mut held = self.held.lock().unwrap();
        if !pressed {
            let code = held.remove(&keysym).or_else(|| self.keys.lock().unwrap().as_ref().and_then(|t| t.code(keysym)));
            if crate::trace() {
                eprintln!("input: key {keysym:#x} → {code:?} up");
            }
            if let Some(c) = code {
                self.fake.keyboard_key(c, 0);
                self.flush();
            }
            return;
        }
        // Shift and AltGr keys the viewer holds down (by their codes).
        let shifts: Vec<u32> = held.iter().filter(|(s, _)| matches!(**s, 0xffe1 | 0xffe2)).map(|(_, c)| *c).collect();
        let altgr = held.keys().any(|s| *s == 0xfe03);
        let key = self.keys.lock().unwrap().as_ref().and_then(|t| t.key(keysym, !shifts.is_empty()));
        if crate::trace() {
            eprintln!("input: key {keysym:#x} → {key:?} down");
        }
        let Some(key) = key else { return };
        held.insert(keysym, key.code);
        let is_modifier = (0xffe1..=0xffee).contains(&keysym) || keysym == 0xfe03;
        // Press or let go of Shift and AltGr around the key when the symbol
        // needs a different level than what the viewer holds.
        let mut before: Vec<(u32, u32)> = Vec::new();
        if !is_modifier {
            let want_shift = key.level % 2 == 1;
            if want_shift && shifts.is_empty() {
                before.push((KEY_LEFTSHIFT, 1));
            } else if !want_shift && !shifts.is_empty() && key.shift_matters {
                before.extend(shifts.iter().map(|&c| (c, 0)));
            }
            if key.level >= 2 && !altgr {
                before.push((KEY_RIGHTALT, 1));
            }
        }
        for &(c, s) in &before {
            self.fake.keyboard_key(c, s);
        }
        self.fake.keyboard_key(key.code, 1);
        for &(c, s) in before.iter().rev() {
            self.fake.keyboard_key(c, 1 - s);
        }
        self.flush();
    }
}

const KEY_LEFTSHIFT: u32 = 42;
/// AltGr (ISO_Level3_Shift) on most layouts.
const KEY_RIGHTALT: u32 = 100;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kscreen_doctor() {
        let text = "\x1b[01;32mOutput: \x1b[0;0m1 Virtual-0 a4711d9f\n\tenabled\n\tModes:  1:\x1b[01;32m1280x800@60.00!\x1b[0;0m  2:1600x900@59.95* 3:1500x800@59.90 \n\tCustom modes:\n\t\t0: 1600x900@59.95\n\t\t1: 1500x800@59.90\n\tGeometry: 0,0 1600x900\n\tScale: 1\n";
        let o = parse_output(text).unwrap();
        assert_eq!(o.name, "Virtual-0");
        assert_eq!(o.modes, [("1".into(), 1280, 800), ("2".into(), 1600, 900), ("3".into(), 1500, 800)]);
        assert_eq!(o.custom, [(1600, 900), (1500, 800)]);
        assert_eq!(o.geometry, (1600, 900));
        assert_eq!(o.scale, 1.0);
        let none = parse_output("Output: 1 Virtual-0 x\n\tModes:  1:1280x800@60.00*!\n\tCustom modes: None\n\tGeometry: 0,0 1280x800\n").unwrap();
        assert!(none.custom.is_empty());
    }
}
