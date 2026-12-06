//! GNOME: Mutter's remote desktop D-Bus API. One remote desktop session
//! with a screen cast of a virtual monitor (whose size the PipeWire reader
//! chooses), keyboard and pointer input, and the clipboard through the same
//! session.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::clipboard::{Clipboard, Desktop, MAX_TEXT};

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

        Ok(Session { node, input: GnomeInput { rd: rd.clone(), stream: stream_path.to_string() }, rd })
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

/// Text types offered and taken, best first.
const TEXT_TYPES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

/// Puts text on GNOME's clipboard: the session says it has text, and Mutter
/// asks for it (SelectionTransfer) when an application pastes.
struct GnomeClipboard {
    rd: Proxy<'static>,
}

impl Desktop for GnomeClipboard {
    fn set_text(&self, _text: &str) {
        let mut opts: HashMap<&str, Value> = HashMap::new();
        opts.insert("mime-types", Value::from(TEXT_TYPES.to_vec()));
        if let Err(e) = self.rd.call::<_, _, ()>("SetSelection", &(opts,)) {
            eprintln!("clipboard: {e}");
        }
    }
}

impl Session {
    /// Shares the session's clipboard with `clip`.
    pub fn clipboard(&self, clip: Arc<Clipboard>) -> Result<()> {
        let rd = self.rd.clone();
        let opts: HashMap<&str, Value> = HashMap::new();
        rd.call::<_, _, ()>("EnableClipboard", &(opts,))?;
        clip.set_desktop(Box::new(GnomeClipboard { rd: rd.clone() }));

        // Something was copied in the session: read it.
        let mut owner = rd.receive_signal("SelectionOwnerChanged")?;
        let (r, c) = (rd.clone(), clip.clone());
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
                let Some(mime) = TEXT_TYPES.iter().find(|t| types.iter().any(|m| m == *t)) else { continue };
                match read_selection(&r, mime) {
                    Ok(text) => c.session_copied(text),
                    Err(e) => eprintln!("clipboard: cannot read the session's text: {e:#}"),
                }
            }
        })?;

        // An application pastes what a viewer copied.
        let mut transfer = rd.receive_signal("SelectionTransfer")?;
        std::thread::Builder::new().name("clipboard-out".into()).spawn(move || {
            for msg in transfer.by_ref() {
                let Ok((_mime, serial)) = msg.body().deserialize::<(String, u32)>() else { continue };
                let text = clip.current().1;
                let ok = text.is_some_and(|t| write_selection(&rd, serial, &t).map_err(|e| eprintln!("clipboard: {e:#}")).is_ok());
                let _ = rd.call::<_, _, ()>("SelectionWriteDone", &(serial, ok));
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

fn read_selection(rd: &Proxy, mime: &str) -> Result<String> {
    let fd: zbus::zvariant::OwnedFd = rd.call("SelectionRead", &(mime,))?;
    let mut f = blocking_file(fd);
    let mut bytes = Vec::new();
    (&mut f).take(MAX_TEXT as u64).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn write_selection(rd: &Proxy, serial: u32, text: &str) -> Result<()> {
    let fd: zbus::zvariant::OwnedFd = rd.call("SelectionWrite", &(serial,))?;
    let mut f = blocking_file(fd);
    f.write_all(text.as_bytes())?;
    Ok(())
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
        self.send("NotifyPointerMotionAbsolute", &(self.stream.as_str(), x, y));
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
    fn mime_types_in_either_shape() {
        let list = vec!["text/plain".to_string(), "UTF8_STRING".to_string()];
        let bare = OwnedValue::try_from(Value::from(list.clone())).unwrap();
        assert_eq!(string_list(bare), list);
        let wrapped = OwnedValue::try_from(Value::from(zbus::zvariant::Structure::from((list.clone(),)))).unwrap();
        assert_eq!(string_list(wrapped), list);
    }
}
