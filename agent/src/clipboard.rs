//! The clipboard between the session and its viewers: text, formatted text
//! (HTML) and pictures (PNG).
//!
//! The desktop side (GNOME's remote desktop API, KWin's data control)
//! reports what is copied in the session and puts what a viewer copied on
//! the session's clipboard. Text is kept here as soon as it is copied, so it
//! outlives the application and the viewer it came from. The other formats
//! are fetched from where they were copied when they are pasted.
//!
//! Entanglement's client gets all of them (see
//! `entanglement_server::clipboard`); other viewers get text, as VNC's
//! Extended Clipboard (UTF-8, compressed; TigerVNC, noVNC) or the old cut
//! text (Latin-1).
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex, OnceLock};

pub use entanglement_server::clipboard::{HTML, PNG, TEXT, format_of, limit, mime};

/// The most text taken (either way).
pub const MAX_TEXT: usize = 10 << 20;

/// The types text is offered and taken as, best first.
pub const TEXT_TYPES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

/// The types to offer for these formats.
pub fn types(formats: u8) -> Vec<&'static str> {
    let mut t = Vec::new();
    if formats & TEXT != 0 {
        t.extend(TEXT_TYPES);
    }
    t.extend([HTML, PNG].into_iter().filter(|f| formats & f != 0).map(mime));
    t
}

/// The formats among an application's types, and the type to ask for text
/// with.
pub fn formats(types: &[String]) -> (u8, Option<&'static str>) {
    let text = TEXT_TYPES.into_iter().find(|t| types.iter().any(|m| m == t));
    let others = types.iter().filter_map(|t| format_of(t)).filter(|f| *f != TEXT).fold(0, |a, f| a | f);
    (others | if text.is_some() { TEXT } else { 0 }, text)
}

/// Reads what an application gives for a format, whole: None when it is
/// too much, or the application gives nothing for ten seconds.
pub fn read_pipe(fd: OwnedFd, format: u8) -> Option<Vec<u8>> {
    let mut f = std::fs::File::from(fd);
    let (mut all, mut buf) = (Vec::new(), vec![0u8; 64 << 10]);
    loop {
        let mut p = libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        match unsafe { libc::poll(&mut p, 1, 10_000) } {
            0 => {
                eprintln!("clipboard: the application does not give its {}", mime(format));
                return None;
            }
            n if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted => return None,
            _ => {}
        }
        match f.read(&mut buf) {
            Ok(0) => return Some(all),
            Ok(n) => all.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {}
            Err(_) => return None,
        }
        if all.len() > limit(format) {
            eprintln!("clipboard: more than {} MB of {}: not taken", limit(format) >> 20, mime(format));
            return None;
        }
    }
}

/// The session's clipboard: gets what a viewer copied.
pub trait Desktop: Send + Sync {
    /// The clipboard now has these formats (0: nothing); applications that
    /// paste one get it from `Clipboard::paste`.
    fn set(&self, formats: u8);
}

/// Where something was copied: gives the formats other than text.
pub trait Source: Send + Sync {
    /// Writes a format to `to`; true if all of it went.
    fn give(&self, format: u8, to: &mut dyn Write) -> bool;
    /// The formats it can give without the place they were copied.
    fn here(&self) -> u8 {
        0
    }
}

/// Copied on a viewer's computer.
impl Source for entanglement_server::clipboard::Copied {
    fn give(&self, format: u8, to: &mut dyn Write) -> bool {
        self.give(format, to)
    }
    fn here(&self) -> u8 {
        self.here()
    }
}

#[derive(Default)]
struct State {
    text: Option<Arc<str>>,
    /// What there is (`TEXT` and so on).
    formats: u8,
    /// Where the formats other than text come from.
    source: Option<Arc<dyn Source>>,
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

    /// Text was copied in the session.
    #[cfg(test)]
    pub fn session_copied(&self, text: String) {
        self.session_offers(Some(text), TEXT, None);
    }

    /// Something was copied in the session.
    pub fn session_offers(&self, text: Option<String>, formats: u8, source: Option<Arc<dyn Source>>) {
        let mut s = self.state.lock().unwrap();
        // Our own text coming back (the session tells about every change,
        // including the ones the agent or a clipboard manager makes).
        if text.is_some() && s.text.as_deref() == text.as_deref() && formats & !s.formats == 0 {
            if s.origin.is_none() {
                s.source = source;
            }
            return;
        }
        if crate::trace() {
            eprintln!("clipboard: the session copied {} bytes of text, formats {formats}", text.as_ref().map_or(0, |t| t.len()));
        }
        s.text = text.map(Into::into);
        s.formats = formats;
        s.source = source;
        s.serial += 1;
        s.origin = None;
    }

    /// Viewers' copies may go to the session.
    pub fn takes(&self) -> bool {
        self.policy.to_session
    }

    /// Viewer `viewer` copied text: it goes on the session's clipboard (and
    /// to the other viewers).
    pub fn viewer_copied(&self, viewer: u64, text: String) {
        self.viewer_offers(viewer, Some(text), TEXT, None);
    }

    /// Viewer `viewer` copied something.
    pub fn viewer_offers(&self, viewer: u64, text: Option<String>, formats: u8, source: Option<Arc<dyn Source>>) {
        let bytes = text.as_ref().map_or(0, |t| t.len());
        if !self.policy.to_session {
            if crate::trace() {
                eprintln!("clipboard: viewer {viewer} copied {bytes} bytes; not taken (the server allows no copies to the session)");
            }
            return;
        }
        let mut s = self.state.lock().unwrap();
        if formats == TEXT && s.formats == TEXT && s.text.as_deref() == text.as_deref() {
            return;
        }
        if crate::trace() {
            eprintln!("clipboard: viewer {viewer} copied {bytes} bytes of text, formats {formats}");
        }
        s.text = text.map(Into::into);
        s.formats = formats;
        s.source = source;
        s.serial += 1;
        s.origin = Some(viewer);
        drop(s);
        if let Some(d) = self.desktop.get() {
            d.set(formats);
        }
    }

    /// Viewer `viewer` has disconnected: of what it copied, the text is
    /// left and what had been fetched.
    pub fn viewer_gone(&self, viewer: u64) {
        let mut s = self.state.lock().unwrap();
        let left = s.formats & (TEXT | s.source.as_ref().map_or(0, |f| f.here()));
        if s.origin != Some(viewer) || s.formats == left {
            return;
        }
        s.formats = left;
        drop(s);
        if let Some(d) = self.desktop.get() {
            d.set(left);
        }
    }

    /// An application in the session pastes: writes the format to `to`.
    pub fn paste(&self, format: u8, to: &mut dyn Write) -> bool {
        self.give(None, format, to)
    }

    /// A viewer pastes a format of the offer it was made (`serial`, as
    /// `offer_for_viewers` gave it).
    pub fn give_viewer(&self, offer: u32, format: u8, to: &mut dyn Write) -> bool {
        self.policy.from_session && self.give(Some(offer), format, to)
    }

    fn give(&self, offer: Option<u32>, format: u8, to: &mut dyn Write) -> bool {
        let (text, source) = {
            let s = self.state.lock().unwrap();
            if s.formats & format == 0 || offer.is_some_and(|o| o != s.serial as u32) {
                return false;
            }
            (s.text.clone(), s.source.clone())
        };
        match (format, text, source) {
            (TEXT, Some(t), _) => to.write_all(t.as_bytes()).is_ok(),
            (TEXT, None, _) => false,
            (_, _, Some(s)) => s.give(format, to),
            _ => false,
        }
    }

    /// (serial, formats, the viewer it came from): what viewers that take
    /// every format are offered. No formats when the server allows no
    /// copies out of the session.
    pub fn offer_for_viewers(&self) -> (u64, u8, Option<u64>) {
        let s = self.state.lock().unwrap();
        (s.serial, if self.policy.from_session { s.formats } else { 0 }, s.origin)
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

    struct Fixed(&'static [u8]);
    impl Source for Fixed {
        fn give(&self, _: u8, to: &mut dyn Write) -> bool {
            to.write_all(self.0).is_ok()
        }
    }

    #[derive(Clone, Default)]
    struct Seen(Arc<Mutex<Vec<u8>>>);
    impl Desktop for Seen {
        fn set(&self, formats: u8) {
            self.0.lock().unwrap().push(formats);
        }
    }

    #[test]
    fn pictures_and_formatted_text() {
        let (c, seen) = (Clipboard::default(), Seen::default());
        c.set_desktop(Box::new(seen.clone()));
        // A picture copied in the session: for the offer it came with only.
        c.session_offers(None, PNG, Some(Arc::new(Fixed(b"png"))));
        assert_eq!(c.offer_for_viewers(), (1, PNG, None));
        let mut got = Vec::new();
        assert!(c.give_viewer(1, PNG, &mut got) && got == b"png");
        assert!(!c.give_viewer(0, PNG, &mut got) && !c.give_viewer(1, HTML, &mut got) && !c.give_viewer(1, TEXT, &mut got));
        // Viewers that take only text get none of it.
        assert_eq!(c.for_viewers().1, None);

        // The same text, now formatted, is something new; back from a
        // clipboard manager as plain text, it is not.
        c.session_copied("x".into());
        c.session_offers(Some("x".into()), TEXT | HTML, Some(Arc::new(Fixed(b"<b>x</b>"))));
        assert_eq!(c.offer_for_viewers().0, 3);
        c.session_copied("x".into());
        assert_eq!(c.offer_for_viewers(), (3, TEXT | HTML, None));

        // From a viewer; when that disconnects, its text stays.
        c.viewer_offers(5, Some("y".into()), TEXT | HTML, Some(Arc::new(Fixed(b"<i>y</i>"))));
        got.clear();
        assert!(c.paste(HTML, &mut got) && got == b"<i>y</i>");
        c.viewer_gone(4);
        assert_eq!(*seen.0.lock().unwrap(), [TEXT | HTML]);
        c.viewer_gone(5);
        assert_eq!(*seen.0.lock().unwrap(), [TEXT | HTML, TEXT]);
        got.clear();
        assert!(!c.paste(HTML, &mut got) && c.paste(TEXT, &mut got) && got == b"y");
    }

    #[test]
    fn policy_holds_for_every_format() {
        let c = Clipboard::new(Policy::parse("to-session").unwrap());
        c.session_offers(None, PNG, Some(Arc::new(Fixed(b"png"))));
        assert_eq!(c.offer_for_viewers(), (1, 0, None));
        assert!(!c.give_viewer(1, PNG, &mut Vec::new()));
        let c = Clipboard::new(Policy::parse("from-session").unwrap());
        c.viewer_offers(1, None, PNG, Some(Arc::new(Fixed(b"png"))));
        assert!(!c.paste(PNG, &mut Vec::new()));
    }

    #[test]
    fn types_and_formats() {
        let s = |l: &[&str]| l.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(formats(&s(&["text/html", "UTF8_STRING", "text/plain", "image/jpeg"])), (TEXT | HTML, Some("UTF8_STRING")));
        assert_eq!(formats(&s(&["image/png", "image/bmp"])), (PNG, None));
        assert_eq!(types(HTML | PNG), ["text/html", "image/png"]);
        assert_eq!(types(0).len(), 0);
    }
}
