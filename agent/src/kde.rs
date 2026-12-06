//! KDE Plasma: KWin's Wayland protocols. The screen comes from
//! `zkde_screencast_unstable_v1` (a PipeWire stream of the output), input
//! goes through `org_kde_kwin_fake_input`, and the keyboard layout comes
//! from the seat's keyboard (to turn VNC key symbols into key codes).

use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use wayland_client::protocol::{wl_keyboard, wl_output, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput as FakeInput;
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{
    self as stream, ZkdeScreencastStreamUnstableV1 as Stream,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::ZkdeScreencastUnstableV1 as Screencast;

use crate::input::{Axis, Input};
use crate::keymap::KeyTable;

pub struct Session {
    pub node: u32,
    pub input: KdeInput,
}

pub struct KdeInput {
    conn: Connection,
    fake: FakeInput,
    keys: Arc<Mutex<Option<KeyTable>>>,
    /// key symbol → the key code pressed for it, so the release matches
    /// even if Shift changed the symbol in between.
    held: Mutex<HashMap<u32, u32>>,
}

#[derive(Default)]
struct State {
    output: Option<wl_output::WlOutput>,
    screencast: Option<Screencast>,
    fake: Option<FakeInput>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    node: Option<u32>,
    failed: Option<String>,
    keys: Arc<Mutex<Option<KeyTable>>>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(s: &mut Self, reg: &wl_registry::WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_output" if s.output.is_none() => s.output = Some(reg.bind(name, version.min(4), qh, ())),
                "wl_seat" if s.seat.is_none() => s.seat = Some(reg.bind(name, version.min(7), qh, ())),
                "zkde_screencast_unstable_v1" => s.screencast = Some(reg.bind(name, version.min(4), qh, ())),
                "org_kde_kwin_fake_input" => s.fake = Some(reg.bind(name, version.min(5), qh, ())),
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
    fn event(s: &mut Self, _: &Stream, ev: stream::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match ev {
            stream::Event::Created { node } => s.node = Some(node),
            stream::Event::Failed { error } => s.failed = Some(error),
            stream::Event::Closed => {
                eprintln!("KWin closed the screen stream");
                std::process::exit(0);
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
ignore_events!(wl_output::WlOutput, Screencast, FakeInput);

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
    pub fn start() -> Result<Session> {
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

        let _stream = sc.stream_output(&output, 2 /* pointer drawn into the picture */, &qh, ());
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

        let input = KdeInput { conn: conn.clone(), fake, keys: st.keys.clone(), held: Mutex::new(HashMap::new()) };
        // Keep reading KWin's events (keymap changes, the stream closing);
        // when KWin goes away the session is over.
        std::thread::Builder::new().name("kwin".into()).spawn(move || {
            let _keep = _stream;
            loop {
                if let Err(e) = queue.blocking_dispatch(&mut st) {
                    eprintln!("KWin went away ({e}): the session has ended");
                    std::process::exit(0);
                }
            }
        })?;
        Ok(Session { node, input })
    }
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
        self.fake.pointer_motion_absolute(x, y);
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
