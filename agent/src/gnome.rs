//! GNOME: Mutter's remote desktop D-Bus API. One remote desktop session
//! with a screen cast of a virtual monitor (whose size the PipeWire reader
//! chooses), and keyboard and pointer input through the same session.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, Value};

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
