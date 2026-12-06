//! The clipboard (text) between the session and its viewers.
//!
//! The desktop side (GNOME's remote desktop API, KWin's data control)
//! reports what is copied in the session and puts what a viewer copied on
//! the session's clipboard. Viewers get it as VNC's Extended Clipboard
//! (UTF-8, compressed; TigerVNC, noVNC and Entanglement's client) or the
//! old cut text (Latin-1).
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{Read, Write};
use std::sync::{Arc, Mutex, OnceLock};

/// The most text taken (either way).
pub const MAX_TEXT: usize = 10 << 20;

/// Puts text on the session's clipboard.
pub trait Desktop: Send + Sync {
    fn set_text(&self, text: &str);
}

#[derive(Default)]
struct State {
    text: Option<Arc<str>>,
    /// Goes up with every change.
    serial: u64,
    /// The viewer it came from (None: the session).
    origin: Option<u64>,
}

/// Which way text may go (the server's `clipboard` setting).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    /// Viewers' copies go to the session.
    pub to_session: bool,
    /// The session's copies go to viewers.
    pub from_session: bool,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy { to_session: true, from_session: true }
    }
}

impl Policy {
    /// "both", "to-session", "from-session" or "off".
    pub fn parse(s: &str) -> Option<Policy> {
        let (to_session, from_session) = match s {
            "both" => (true, true),
            "to-session" => (true, false),
            "from-session" => (false, true),
            "off" => (false, false),
            _ => return None,
        };
        Some(Policy { to_session, from_session })
    }
}

#[derive(Default)]
pub struct Clipboard {
    state: Mutex<State>,
    desktop: OnceLock<Box<dyn Desktop>>,
    policy: Policy,
}

impl Clipboard {
    pub fn new(policy: Policy) -> Clipboard {
        Clipboard { policy, ..Default::default() }
    }

    pub fn set_desktop(&self, d: Box<dyn Desktop>) {
        let _ = self.desktop.set(d);
    }

    /// Something was copied in the session.
    pub fn session_copied(&self, text: String) {
        let mut s = self.state.lock().unwrap();
        // Our own text coming back (the session tells about every change,
        // including the ones the agent makes).
        if s.text.as_deref() == Some(text.as_str()) {
            return;
        }
        if crate::trace() {
            eprintln!("clipboard: the session copied {} bytes", text.len());
        }
        s.text = Some(text.into());
        s.serial += 1;
        s.origin = None;
    }

    /// Viewer `viewer` copied something: it goes on the session's clipboard
    /// (and to the other viewers).
    pub fn viewer_copied(&self, viewer: u64, text: String) {
        if !self.policy.to_session {
            if crate::trace() {
                eprintln!("clipboard: viewer {viewer} copied {} bytes; not taken (the server allows no copies to the session)", text.len());
            }
            return;
        }
        let mut s = self.state.lock().unwrap();
        if s.text.as_deref() == Some(text.as_str()) {
            return;
        }
        if crate::trace() {
            eprintln!("clipboard: viewer {viewer} copied {} bytes", text.len());
        }
        let text: Arc<str> = text.into();
        s.text = Some(text.clone());
        s.serial += 1;
        s.origin = Some(viewer);
        drop(s);
        if let Some(d) = self.desktop.get() {
            d.set_text(&text);
        }
    }

    /// (serial, text, the viewer it came from)
    pub fn current(&self) -> (u64, Option<Arc<str>>, Option<u64>) {
        let s = self.state.lock().unwrap();
        (s.serial, s.text.clone(), s.origin)
    }

    /// What viewers may have: nothing when the server allows no copies
    /// out of the session (not even another viewer's text).
    pub fn for_viewers(&self) -> (u64, Option<Arc<str>>, Option<u64>) {
        let (serial, text, origin) = self.current();
        (serial, text.filter(|_| self.policy.from_session), origin)
    }
}

/// Extended Clipboard: formats and actions in a message's flags.
pub const EXT_TEXT: u32 = 1;
pub const EXT_CAPS: u32 = 1 << 24;
pub const EXT_REQUEST: u32 = 1 << 25;
pub const EXT_PEEK: u32 = 1 << 26;
pub const EXT_NOTIFY: u32 = 1 << 27;
pub const EXT_PROVIDE: u32 = 1 << 28;
pub const EXT_ACTIONS: u32 = EXT_CAPS | EXT_REQUEST | EXT_PEEK | EXT_NOTIFY | EXT_PROVIDE;

/// An Extended Clipboard message from the server: ServerCutText with the
/// length negated, then the flags and the payload.
pub fn server_message(flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut m = vec![3, 0, 0, 0];
    m.extend_from_slice(&(-((4 + payload.len()) as i32)).to_be_bytes());
    m.extend_from_slice(&flags.to_be_bytes());
    m.extend_from_slice(payload);
    m
}

/// The capabilities: text, all actions, and the most text taken.
pub fn caps() -> Vec<u8> {
    server_message(EXT_CAPS | EXT_REQUEST | EXT_PEEK | EXT_NOTIFY | EXT_PROVIDE | EXT_TEXT, &(MAX_TEXT as u32).to_be_bytes())
}

/// "provide" payload: a zlib stream of the size and the text (UTF-8,
/// CRLF line ends, NUL at the end).
pub fn provide_payload(text: &str) -> Vec<u8> {
    let mut wire = text.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes();
    wire.push(0);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(&(wire.len() as u32).to_be_bytes());
    let _ = z.write_all(&wire);
    z.finish().unwrap_or_default()
}

/// The text in a "provide" payload whose flags say text is there.
pub fn read_provide(payload: &[u8]) -> Option<String> {
    let mut z = flate2::read::ZlibDecoder::new(payload).take(MAX_TEXT as u64 + 8);
    let mut len = [0u8; 4];
    z.read_exact(&mut len).ok()?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_TEXT {
        return None;
    }
    let mut wire = vec![0u8; len];
    z.read_exact(&mut wire).ok()?;
    Some(from_wire(&wire))
}

/// UTF-8 with CRLF and a NUL → text with LF.
pub fn from_wire(wire: &[u8]) -> String {
    let end = wire.iter().position(|&b| b == 0).unwrap_or(wire.len());
    String::from_utf8_lossy(&wire[..end]).replace("\r\n", "\n")
}

/// The old cut text: Latin-1 (what does not fit becomes "?").
pub fn to_latin1(text: &str) -> Vec<u8> {
    text.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect()
}

pub fn from_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policies() {
        assert_eq!(Policy::parse("to-session"), Some(Policy { to_session: true, from_session: false }));
        assert_eq!(Policy::parse("sideways"), None);
        // Only into the session: viewers' text is taken, nothing goes back.
        let c = Clipboard::new(Policy::parse("to-session").unwrap());
        c.viewer_copied(1, "in".into());
        assert_eq!(c.current().1.as_deref(), Some("in"));
        assert_eq!(c.for_viewers().1, None);
        // Only out of it: viewers' text is not taken.
        let c = Clipboard::new(Policy::parse("from-session").unwrap());
        c.viewer_copied(1, "in".into());
        assert_eq!(c.current().1, None);
        c.session_copied("out".into());
        assert_eq!(c.for_viewers().1.as_deref(), Some("out"));
    }

    #[test]
    fn provide_round_trip() {
        let text = "two\nlines é ✓";
        let p = provide_payload(text);
        assert_eq!(read_provide(&p).as_deref(), Some(text));
        // On the wire: CRLF and a NUL.
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&p[..]).read_to_end(&mut raw).unwrap();
        assert_eq!(&raw[4..], "two\r\nlines é ✓\0".as_bytes());
        assert_eq!(u32::from_be_bytes(raw[..4].try_into().unwrap()) as usize, raw.len() - 4);
    }

    #[test]
    fn latin1() {
        assert_eq!(to_latin1("é✓"), [0xe9, b'?']);
        assert_eq!(from_latin1(&[0xe9, b'a']), "éa");
    }

    #[test]
    fn echo_is_ignored() {
        let c = Clipboard::default();
        c.viewer_copied(1, "x".into());
        assert_eq!(c.current().0, 1);
        c.session_copied("x".into());
        assert_eq!(c.current(), (1, Some("x".into()), Some(1)));
        c.session_copied("y".into());
        assert_eq!(c.current(), (2, Some("y".into()), None));
    }
}
