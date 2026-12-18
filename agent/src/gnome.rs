//! GNOME: Mutter's remote desktop D-Bus API. One remote desktop session
//! with a screen cast of a virtual monitor (whose size the PipeWire reader
//! chooses), keyboard and pointer input, and the clipboard through the same
//! session. The virtual monitor's scale goes through Mutter's display
//! settings.

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::clipboard::{self, Clipboard, Desktop, Source, TEXT};

use crate::input::{Axis, Input};

const RD: &str = "org.gnome.Mutter.RemoteDesktop";
const SC: &str = "org.gnome.Mutter.ScreenCast";

pub struct Session {
    pub node: u32,
    pub input: GnomeInput,
    rd: Proxy<'static>,
}

pub struct GnomeInput {
    rd: Proxy<'static>,
    stream: String,
    /// What pointer positions are divided by: the monitor's scale, as
    /// Mutter takes positions on the stream in logical pixels (screen
    /// pixels divided by it); 1 in its physical layout (GNOME 40).
    pub scale: Arc<Mutex<f64>>,
}

impl Session {
    pub fn start() -> Result<Session> {
        let conn = Connection::session().context("no D-Bus session bus (is this inside the user's session?)")?;
        let rd_mgr = Proxy::new(&conn, RD, "/org/gnome/Mutter/RemoteDesktop", RD)?;
        // When started together with the desktop, GNOME Shell needs a few
        // seconds before its remote desktop API appears.
        let t0 = std::time::Instant::now();
        let rd_path: OwnedObjectPath = loop {
            match rd_mgr.call("CreateSession", &()) {
                Ok(p) => break p,
                Err(e) if t0.elapsed() < std::time::Duration::from_secs(90) => {
                    if t0.elapsed().as_secs().is_multiple_of(10) {
                        eprintln!("waiting for GNOME Shell ({e})");
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
                Err(e) => return Err(e).context("Mutter's remote desktop API is not available (is GNOME running?)"),
            }
        };
        let rd = Proxy::new(&conn, RD, rd_path, format!("{RD}.Session"))?;
        let id: String = rd.get_property("SessionId")?;

        let sc_mgr = Proxy::new(&conn, SC, "/org/gnome/Mutter/ScreenCast", SC)?;
        let mut opts: HashMap<&str, Value> = HashMap::new();
        opts.insert("remote-desktop-session-id", Value::from(id.as_str()));
        let sc_path: OwnedObjectPath = sc_mgr.call("CreateSession", &(opts,))?;
        let sc = Proxy::new(&conn, SC, sc_path, format!("{SC}.Session"))?;

        let mut opts: HashMap<&str, Value> = HashMap::new();
        opts.insert("cursor-mode", Value::from(2u32)); // as metadata: viewers draw it
        opts.insert("is-platform", Value::from(true));
        let stream_path: OwnedObjectPath = sc.call("RecordVirtual", &(opts,))?;
        let stream = Proxy::new(&conn, SC, stream_path.clone(), format!("{SC}.Stream"))?;
        let mut added = stream.receive_signal("PipeWireStreamAdded")?;

        rd.call::<_, _, ()>("Start", &())?;
        let msg = added.next().ok_or_else(|| anyhow!("Mutter gave no PipeWire stream"))?;
        let node: u32 = msg.body().deserialize()?;

        Ok(Session { node, input: GnomeInput { rd: rd.clone(), stream: stream_path.to_string(), scale: Arc::new(Mutex::new(1.0)) }, rd })
    }

    /// Calls `f` when Mutter ends the session (the user logged out, or
    /// GNOME Shell went away).
    pub fn on_closed(&self, f: impl FnOnce() + Send + 'static) -> Result<()> {
        let mut closed = self.rd.receive_signal("Closed")?;
        std::thread::spawn(move || {
            closed.next();
            f();
        });
        Ok(())
    }
}

const DC: &str = "org.gnome.Mutter.DisplayConfig";

type MonitorSpec = (String, String, String, String);
type Mode = (String, i32, i32, f64, f64, Vec<f64>, HashMap<String, OwnedValue>);
type Monitor = (MonitorSpec, Vec<Mode>, HashMap<String, OwnedValue>);
type LogicalMonitor = (i32, i32, f64, u32, bool, Vec<MonitorSpec>, HashMap<String, OwnedValue>);
type State = (u32, Vec<Monitor>, Vec<LogicalMonitor>, HashMap<String, OwnedValue>);
/// ApplyMonitorsConfig's logical monitors: x, y, scale, transform,
/// primary, (connector, mode, properties).
type MonitorsConfig = Vec<(i32, i32, f64, u32, bool, Vec<(String, String, HashMap<String, Value<'static>>)>)>;

/// Resizes and scales GNOME's virtual monitor: the PipeWire reader asks
/// for the size (Mutter makes the monitor that size), and a thread sets
/// the scale wanted once the monitor has its new size (Mutter may set its
/// own after a resize).
///
/// Mutter takes only scales that leave a whole number of logical pixels
/// (5/3 needs a width and height that are multiples of 5): with a scale,
/// the monitor is made a few pixels larger than asked, to such a size, and
/// the capture cuts the picture to the size asked.
pub struct Resizer {
    capture: crate::capture::Resizer,
    /// The monitor's size and the scale wanted.
    wanted: Arc<Mutex<(u32, u32, f64)>>,
    /// The size the viewer asked for.
    asked: Mutex<(u32, u32)>,
    wake: Mutex<mpsc::Sender<()>>,
    /// Mutter lays monitors out in physical pixels (`layout-mode` 2:
    /// GNOME 40 without fractional scaling), where it scales only by
    /// whole numbers.
    physical: Arc<AtomicBool>,
    /// Mutter's display settings (None: not reachable).
    dc: Option<Proxy<'static>>,
}

/// Whether GetCurrentState's properties say the layout is physical.
fn physical_layout(props: &HashMap<String, OwnedValue>) -> bool {
    props.get("layout-mode").and_then(|v| u32::try_from(v).ok()) == Some(2)
}

/// The scale to aim for: in a physical layout the nearest whole one.
fn reachable(scale: f64, physical: bool) -> f64 {
    if physical { scale.round().max(1.0) } else { scale }
}

/// GNOME's scales as fractions, from its list (steps of 1/4, and 4/3,
/// 5/3).
const SCALES: [(u32, u32); 13] = [(1, 1), (5, 4), (4, 3), (3, 2), (5, 3), (7, 4), (2, 1), (9, 4), (5, 2), (11, 4), (3, 1), (7, 2), (4, 1)];

/// The monitor size for a screen of `width`×`height` at `scale`: rounded
/// up to multiples of the nearest GNOME scale's numerator.
fn monitor_size(width: u32, height: u32, scale: f64) -> (u32, u32) {
    let (p, _) = SCALES
        .iter()
        .min_by(|a, b| (a.0 as f64 / a.1 as f64 - scale).abs().total_cmp(&(b.0 as f64 / b.1 as f64 - scale).abs()))
        .copied()
        .unwrap_or((1, 1));
    (width.div_ceil(p) * p, height.div_ceil(p) * p)
}

impl Resizer {
    /// `applied`: the input's scale, set to the one the monitor has.
    /// Without Mutter's display settings the scale stays as it is.
    pub fn new(capture: crate::capture::Resizer, size: (u32, u32), applied: Arc<Mutex<f64>>) -> Resizer {
        let wanted = Arc::new(Mutex::new((size.0, size.1, 1.0)));
        let (wake, woken) = mpsc::channel::<()>();
        let dc = match Connection::session().and_then(|c| Proxy::new(&c, DC, "/org/gnome/Mutter/DisplayConfig", DC)) {
            Ok(dc) => dc,
            Err(e) => {
                eprintln!("no access to GNOME's display settings ({e}): the scale stays as it is");
                return Resizer { capture, wanted, asked: Mutex::new(size), wake: Mutex::new(wake), physical: Arc::default(), dc: None };
            }
        };
        let physical = Arc::new(AtomicBool::new(
            dc.call::<_, _, State>("GetCurrentState", &()).is_ok_and(|state| physical_layout(&state.3)),
        ));
        let (w, p, dc_thread) = (wanted.clone(), physical.clone(), dc.clone());
        let thread = std::thread::Builder::new().name("scale".into()).spawn(move || {
            while woken.recv().is_ok() {
                while woken.try_recv().is_ok() {}
                let t0 = Instant::now();
                // Once set, the scale is watched for a while: Mutter 48
                // sometimes puts it back to 1 just after (when it handles
                // the stream's new size), and it is set again.
                let mut settled: Option<Instant> = None;
                loop {
                    let (width, height, scale) = *w.lock().unwrap();
                    match apply_scale(&dc_thread, width, height, scale, &p) {
                        Ok(Some((s, changed))) => {
                            *applied.lock().unwrap() = s;
                            if changed || settled.is_none() {
                                settled = Some(Instant::now());
                            }
                            if settled.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) || t0.elapsed() > Duration::from_secs(15) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        Ok(None) if t0.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(100)),
                        Ok(None) => {
                            eprintln!("GNOME's screen did not become {width}×{height}: scale not set");
                            break;
                        }
                        // Mutter refuses a configuration made from a state
                        // that changed meanwhile ("based on stale
                        // information"), as when the size was still
                        // settling: read it again.
                        Err(_) if t0.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(100)),
                        Err(e) => {
                            eprintln!("cannot set GNOME's scale to {scale}: {e:#}");
                            break;
                        }
                    }
                }
            }
        });
        if let Err(e) = thread {
            eprintln!("cannot start the scale thread ({e}): the scale stays as it is");
        }
        Resizer { capture, wanted, asked: Mutex::new(size), wake: Mutex::new(wake), physical, dc: Some(dc) }
    }
}

impl crate::rfb::Resize for Resizer {
    fn resize(&self, width: u32, height: u32) -> Result<(u32, u32)> {
        *self.asked.lock().unwrap() = (width, height);
        let scale = self.wanted.lock().unwrap().2;
        let (mw, mh) = monitor_size(width, height, reachable(scale, self.physical.load(Ordering::Relaxed)));
        self.capture.crop(Some((width, height)));
        if let Some(dc) = &self.dc
            && let Err(e) = unscale_for(dc, mw, mh)
        {
            eprintln!("cannot set GNOME's scale to 1 before resizing: {e:#}");
        }
        self.capture.resize(mw, mh)?;
        // Mutter may choose a scale of its own for the new size: set the
        // one wanted again.
        {
            let mut w = self.wanted.lock().unwrap();
            (w.0, w.1) = (mw, mh);
        }
        let _ = self.wake.lock().unwrap().send(());
        Ok((width, height))
    }

    fn set_scale(&self, scale: f64) -> Result<()> {
        self.wanted.lock().unwrap().2 = scale;
        // The monitor's size depends on the scale.
        let (w, h) = *self.asked.lock().unwrap();
        self.resize(w, h).map(|_| ())
    }
}

/// Whether `width`×`height` is a whole number of logical pixels at `scale`.
fn whole_at(width: u32, height: u32, scale: f64) -> bool {
    let whole = |side: u32| {
        let logical = side as f64 / scale;
        (logical - logical.round()).abs() < 0.001
    };
    whole(width) && whole(height)
}

/// Before the monitor becomes `width`×`height`: if that size is not a
/// whole number of logical pixels at its scale, sets the scale to 1 first
/// (Mutter 49, with fractional scaling, writes past the stream's buffer
/// when a frame is recorded between the two and crashes); the scale
/// wanted is set again once the size is there.
fn unscale_for(dc: &Proxy, width: u32, height: u32) -> Result<()> {
    let (serial, monitors, logical, props): State = dc.call("GetCurrentState", &())?;
    if physical_layout(&props) {
        return Ok(());
    }
    let Some((spec, modes, _)) = monitors.into_iter().next() else { return Ok(()) };
    let Some(scale) = logical.iter().find(|l| l.5.contains(&spec)).map(|l| l.2) else { return Ok(()) };
    if (scale - 1.0).abs() < 0.001 || whole_at(width, height, scale) {
        return Ok(());
    }
    let current = |m: &&Mode| m.6.get("is-current").and_then(|v| bool::try_from(v).ok()) == Some(true);
    let Some(mode) = modes.iter().find(current) else { return Ok(()) };
    let config: MonitorsConfig = vec![(0, 0, 1.0, 0, true, vec![(spec.0.clone(), mode.0.clone(), HashMap::new())])];
    dc.call::<_, _, ()>("ApplyMonitorsConfig", &(serial, 1u32, config, HashMap::<String, Value<'static>>::new()))?;
    Ok(())
}

/// Gives the virtual monitor the supported scale nearest `scale` (in a
/// physical layout, nearest the whole scale nearest it), once it
/// is `width`×`height`, and returns what pointer positions are divided by,
/// and whether it had to change the scale (None: not that size yet).
/// Positions are divided by the scale, or by 1 when Mutter lays monitors
/// out in physical pixels (`layout-mode` 2: GNOME 40 without fractional
/// scaling), where the stream takes positions in its own pixels.
fn apply_scale(dc: &Proxy, width: u32, height: u32, scale: f64, layout: &AtomicBool) -> Result<Option<(f64, bool)>> {
    let (serial, monitors, logical, props): State = dc.call("GetCurrentState", &())?;
    let physical = physical_layout(&props);
    layout.store(physical, Ordering::Relaxed);
    let scale = reachable(scale, physical);
    let divisor = |s: f64| if physical { 1.0 } else { s };
    // The session has one monitor: the virtual one.
    let (spec, modes, _) = monitors.into_iter().next().context("GNOME has no monitor")?;
    let Some(mode) = modes.into_iter().find(|m| (m.1, m.2) == (width as i32, height as i32)) else {
        return Ok(None);
    };
    let chosen = mode.5.iter().copied().min_by(|a, b| (a - scale).abs().total_cmp(&(b - scale).abs())).unwrap_or(1.0);
    let now = logical.iter().find(|l| l.5.contains(&spec)).map(|l| l.2);
    if now.is_some_and(|s| (s - chosen).abs() < 0.001) {
        return Ok(Some((divisor(chosen), false)));
    }
    let config: MonitorsConfig = vec![(0, 0, chosen, 0, true, vec![(spec.0.clone(), mode.0.clone(), HashMap::new())])];
    // 1: temporary (not saved in the user's monitors.xml).
    dc.call::<_, _, ()>("ApplyMonitorsConfig", &(serial, 1u32, config, HashMap::<String, Value>::new()))?;
    eprintln!("GNOME's screen {width}×{height} at scale {chosen}{}", if physical { " (physical layout)" } else { "" });
    Ok(Some((divisor(chosen), true)))
}

/// Puts a viewer's copies on GNOME's clipboard: the session says what it
/// has, and Mutter asks for it (SelectionTransfer) when an application pastes.
struct GnomeClipboard {
    rd: Proxy<'static>,
}

impl Desktop for GnomeClipboard {
    fn set(&self, formats: u8) {
        let mut opts: HashMap<&str, Value> = HashMap::new();
        // (No types: the clipboard is left empty.)
        if formats != 0 {
            opts.insert("mime-types", Value::from(clipboard::types(formats)));
        }
        if let Err(e) = self.rd.call::<_, _, ()>("SetSelection", &(opts,)) {
            eprintln!("clipboard: {e}");
        }
    }
}

/// What applications in the session copied. Mutter gives one thing at a
/// time.
struct GnomeSelection {
    rd: Proxy<'static>,
    reading: Mutex<()>,
}

impl GnomeSelection {
    fn read(&self, mime: &str, format: u8) -> Option<Vec<u8>> {
        let _one = self.reading.lock().unwrap();
        match self.rd.call::<_, _, zbus::zvariant::OwnedFd>("SelectionRead", &(mime,)) {
            Ok(fd) => clipboard::read_pipe(fd.into(), format),
            Err(e) => {
                eprintln!("clipboard: cannot read the session's {mime}: {e}");
                None
            }
        }
    }
}

impl Source for GnomeSelection {
    fn give(&self, format: u8, to: &mut dyn Write) -> bool {
        self.read(clipboard::mime(format), format).is_some_and(|d| to.write_all(&d).is_ok())
    }
}

impl Session {
    /// Shares the session's clipboard with `clip`.
    pub fn clipboard(&self, clip: Arc<Clipboard>) -> Result<()> {
        let rd = self.rd.clone();
        let opts: HashMap<&str, Value> = HashMap::new();
        rd.call::<_, _, ()>("EnableClipboard", &(opts,))?;
        clip.set_desktop(Box::new(GnomeClipboard { rd: rd.clone() }));

        // Something was copied in the session: its text is read, the rest
        // when it is pasted.
        let mut owner = rd.receive_signal("SelectionOwnerChanged")?;
        let (selection, c) = (Arc::new(GnomeSelection { rd: rd.clone(), reading: Mutex::new(()) }), clip.clone());
        std::thread::Builder::new().name("clipboard-in".into()).spawn(move || {
            for msg in owner.by_ref() {
                let opts = match msg.body().deserialize::<HashMap<String, OwnedValue>>() {
                    Ok(o) => o,
                    Err(e) => {
                        eprintln!("clipboard: {e}");
                        continue;
                    }
                };
                let get = |k: &str| opts.get(k).and_then(|v| v.try_clone().ok());
                if crate::trace() {
                    eprintln!("clipboard: the session's selection changed: {opts:?}");
                }
                if get("session-is-owner").and_then(|v| bool::try_from(v).ok()) == Some(true) {
                    continue;
                }
                let types = get("mime-types").map(string_list).unwrap_or_default();
                let (mut formats, text) = clipboard::formats(&types);
                let text = text.and_then(|mime| selection.read(mime, TEXT)).map(|t| String::from_utf8_lossy(&t).into_owned());
                if text.is_none() {
                    formats &= !TEXT;
                }
                if formats != 0 {
                    c.session_offers(text, formats, Some(selection.clone()));
                }
            }
        })?;

        // An application pastes what a viewer copied.
        let mut transfer = rd.receive_signal("SelectionTransfer")?;
        std::thread::Builder::new().name("clipboard-out".into()).spawn(move || {
            for msg in transfer.by_ref() {
                let Ok((mime, serial)) = msg.body().deserialize::<(String, u32)>() else { continue };
                // A picture may take a while to come from the viewer.
                let (rd, clip) = (rd.clone(), clip.clone());
                std::thread::spawn(move || {
                    let ok = clipboard::format_of(&mime).is_some_and(|f| match rd.call::<_, _, zbus::zvariant::OwnedFd>("SelectionWrite", &(serial,)) {
                        Ok(fd) => clip.paste(f, &mut blocking_file(fd)),
                        Err(e) => {
                            eprintln!("clipboard: {e}");
                            false
                        }
                    });
                    let _ = rd.call::<_, _, ()>("SelectionWriteDone", &(serial, ok));
                });
            }
        })?;
        Ok(())
    }
}

/// A list of strings, as `as` or (what Mutter sends for the MIME types)
/// wrapped in a structure, `(as)`.
fn string_list(v: OwnedValue) -> Vec<String> {
    if let Value::Structure(s) = &*v
        && let Some(first) = s.fields().first()
        && let Ok(list) = first.try_clone().and_then(Vec::<String>::try_from)
    {
        return list;
    }
    Vec::<String>::try_from(v).unwrap_or_default()
}

/// Mutter's pipes are non-blocking: the agent waits on them instead.
fn blocking_file(fd: zbus::zvariant::OwnedFd) -> std::fs::File {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::from(std::os::fd::OwnedFd::from(fd));
    unsafe {
        let flags = libc::fcntl(f.as_raw_fd(), libc::F_GETFL);
        if flags >= 0 {
            libc::fcntl(f.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK);
        }
    }
    f
}

impl GnomeInput {
    fn send<B>(&self, method: &str, body: &B)
    where
        B: serde::ser::Serialize + zbus::zvariant::DynamicType + std::fmt::Debug,
    {
        if crate::trace() {
            eprintln!("input: {method}{body:?}");
        }
        if let Err(e) = self.rd.call_noreply(method, body) {
            eprintln!("input: {method}: {e}");
        }
    }
}

impl Input for GnomeInput {
    fn pointer_to(&self, x: f64, y: f64) {
        let scale = *self.scale.lock().unwrap();
        self.send("NotifyPointerMotionAbsolute", &(self.stream.as_str(), x / scale, y / scale));
    }

    fn button(&self, button: u32, pressed: bool) {
        self.send("NotifyPointerButton", &(button as i32, pressed));
    }

    fn scroll(&self, axis: Axis, steps: i32) {
        let a: u32 = match axis {
            Axis::Vertical => 0,
            Axis::Horizontal => 1,
        };
        self.send("NotifyPointerAxisDiscrete", &(a, steps));
    }

    fn key(&self, keysym: u32, pressed: bool) {
        self.send("NotifyKeyboardKeysym", &(keysym, pressed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_logical_sizes() {
        assert!(super::whole_at(1602, 1002, 1.5));
        assert!(!super::whole_at(1600, 1000, 1.5));
        assert!(super::whole_at(1600, 1000, 5.0 / 3.0));
        assert!(super::whole_at(1440, 900, 1.25));
    }

    #[test]
    fn physical_layouts_take_whole_scales() {
        assert_eq!(super::reachable(1.5, true), 2.0);
        assert_eq!(super::reachable(1.67, true), 2.0);
        assert_eq!(super::reachable(1.25, true), 1.0);
        assert_eq!(super::reachable(1.67, false), 1.67);
        assert_eq!(super::monitor_size(1601, 1001, super::reachable(1.67, true)), (1602, 1002));
    }

    #[test]
    fn monitor_sizes_fit_the_scale() {
        assert_eq!(monitor_size(2296, 1352, 1.63), (2300, 1355));
        assert_eq!(monitor_size(2296, 1352, 1.0), (2296, 1352));
        assert_eq!(monitor_size(1921, 1201, 1.5), (1923, 1203));
        assert_eq!(monitor_size(1920, 1200, 2.0), (1920, 1200));
    }

    #[test]
    fn mime_types_in_either_shape() {
        let list = vec!["text/plain".to_string(), "UTF8_STRING".to_string()];
        let bare = OwnedValue::try_from(Value::from(list.clone())).unwrap();
        assert_eq!(string_list(bare), list);
        let wrapped = OwnedValue::try_from(Value::from(zbus::zvariant::Structure::from((list.clone(),)))).unwrap();
        assert_eq!(string_list(wrapped), list);
    }
}
