//! Formatted text and pictures on the clipboard: what the agent and the
//! client say to each other about them ("Ent" 7). Both use this, each for
//! its own side.
//!
//! Copying only tells the other side what there is (an offer). A format is
//! fetched when it is asked for there: when it is pasted, or at once by a
//! desktop's clipboard manager. It comes in pieces, with only so much on its
//! way at a time that the screen, the sound and the keys still get through
//! on a slow connection; and only once, however many ask (`Copied`). A viewer that lists the pseudo-encoding `ENCODING` is told
//! that the server takes these messages (HELLO); both then use them for
//! text too, instead of VNC's Extended Clipboard.
//!
//! A message is Entanglement's (230) with operation 10 to the viewer and 7
//! from it: [230, op, kind, 0, length, data]. The data, by kind:
//!
//! - HELLO: nothing
//! - OFFER: the offer's number (u32), its formats (u8, `TEXT` and so on)
//! - REQUEST: the transfer's number (u32, the asker's choice), the offer's
//!   (u32), the format (u8)
//! - DATA: the transfer's number, then a piece of it
//! - END: the transfer's number, 1 if that was all of it, 0 if it failed
//! - TAKEN: the transfer's number, how much has been taken so far (u32)
//! - CANCEL: the transfer's number; the asker wants no more
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The pseudo-encoding of a viewer that takes these messages.
pub const ENCODING: i32 = -0x456e_7407;
/// The operation of the messages to the viewer, and from it.
pub const TO_VIEWER: u8 = 10;
pub const FROM_VIEWER: u8 = 7;

pub const HELLO: u8 = 0;
pub const OFFER: u8 = 1;
pub const REQUEST: u8 = 2;
pub const DATA: u8 = 3;
pub const END: u8 = 4;
pub const TAKEN: u8 = 5;
pub const CANCEL: u8 = 6;

/// Formats, as they are in an offer.
pub const TEXT: u8 = 1;
pub const HTML: u8 = 2;
pub const PNG: u8 = 4;
const ALL: u8 = TEXT | HTML | PNG;

/// The most taken of a format: 10 MB of text, 50 MB of a picture.
pub fn limit(format: u8) -> usize {
    if format == PNG { 50 << 20 } else { 10 << 20 }
}

/// The largest piece, and how much may be on its way (sent, and not yet
/// said to be taken): what the connection carries in `QUEUE`, within these
/// limits.
const PIECE: usize = 16 << 10;
const WINDOW: std::ops::RangeInclusive<usize> = 64 << 10..=1 << 20;
const QUEUE: f64 = 0.2;
/// A transfer that stands still this long has failed.
const PATIENCE: Duration = Duration::from_secs(30);
/// Transfers one side may have asked for at the same time.
const MOST: usize = 16;

/// The transfers with the other side of one connection.
pub struct Peer {
    op: u8,
    send: Box<dyn Fn(&[u8]) -> bool + Send + Sync>,
    patience: Duration,
    next: AtomicU32,
    state: Mutex<State>,
    moved: Condvar,
}

#[derive(Default)]
struct State {
    closed: bool,
    /// What this side asked for: where the pieces go.
    coming: HashMap<u32, mpsc::Sender<Piece>>,
    /// What the other side asked for: how much it has taken.
    going: HashMap<u32, usize>,
}

enum Piece {
    Data(Vec<u8>),
    End(bool),
}

/// What the other side said that its user has to act on.
#[derive(Debug, PartialEq)]
pub enum Said {
    Hello,
    /// Something was copied there.
    Offer { offer: u32, formats: u8 },
    /// Something of this side's offer is pasted there: answer with
    /// `Peer::serve`, in a thread of its own.
    Request { transfer: u32, offer: u32, format: u8 },
}

fn number(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

impl Peer {
    /// `op`: this side's (`TO_VIEWER` or `FROM_VIEWER`). `send` sends a
    /// whole message, and says if the connection still stands.
    pub fn new(op: u8, send: impl Fn(&[u8]) -> bool + Send + Sync + 'static) -> Peer {
        Peer { op, send: Box::new(send), patience: PATIENCE, next: AtomicU32::new(1), state: Mutex::default(), moved: Condvar::new() }
    }

    fn message(&self, kind: u8, parts: &[&[u8]]) -> bool {
        let mut m = vec![230, self.op, kind, 0];
        m.extend_from_slice(&(parts.iter().map(|p| p.len()).sum::<usize>() as u32).to_be_bytes());
        for p in parts {
            m.extend_from_slice(p);
        }
        (self.send)(&m)
    }

    pub fn hello(&self) {
        self.message(HELLO, &[]);
    }

    /// Tells the other side what was copied here.
    pub fn offer(&self, offer: u32, formats: u8) {
        self.message(OFFER, &[&offer.to_be_bytes(), &[formats]]);
    }

    /// A message from the other side (its kind and data). Never waits.
    pub fn received(&self, kind: u8, data: &[u8]) -> Option<Said> {
        let n = number(data, 0);
        match kind {
            HELLO => return Some(Said::Hello),
            OFFER => return Some(Said::Offer { offer: n?, formats: data.get(4)? & ALL }),
            REQUEST => {
                let (transfer, offer, format) = (n?, number(data, 4)?, *data.get(8)?);
                let mut s = self.state.lock().unwrap();
                let fine = matches!(format, TEXT | HTML | PNG) && !s.closed && s.going.len() < MOST && !s.going.contains_key(&transfer);
                if fine {
                    s.going.insert(transfer, 0);
                }
                drop(s);
                if fine {
                    return Some(Said::Request { transfer, offer, format });
                }
                self.message(END, &[&transfer.to_be_bytes(), &[0]]);
            }
            DATA | END => {
                let n = n?;
                let mut s = self.state.lock().unwrap();
                let piece = if kind == DATA { Piece::Data(data[4..].to_vec()) } else { Piece::End(data.get(4) == Some(&1)) };
                if let Some(to) = s.coming.get(&n)
                    && (to.send(piece).is_err() || kind == END)
                {
                    s.coming.remove(&n);
                }
            }
            TAKEN => {
                let taken = number(data, 4)? as usize;
                if let Some(t) = self.state.lock().unwrap().going.get_mut(&n?) {
                    *t = taken.max(*t);
                }
                self.moved.notify_all();
            }
            CANCEL => {
                self.state.lock().unwrap().going.remove(&n?);
                self.moved.notify_all();
            }
            _ => {}
        }
        None
    }

    /// Fetches a format of the other side's offer: its pieces go to `take`
    /// as they come (which says if it wants more). True: all of it came.
    /// Waits, so never call it from the thread that calls `received`.
    pub fn fetch(&self, offer: u32, format: u8, mut take: impl FnMut(&[u8]) -> bool) -> bool {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let (to, pieces) = mpsc::channel();
        {
            let mut s = self.state.lock().unwrap();
            if s.closed {
                return false;
            }
            s.coming.insert(n, to);
        }
        let id = n.to_be_bytes();
        let mut ended = false;
        let mut whole = false;
        if self.message(REQUEST, &[&id, &offer.to_be_bytes(), &[format]]) {
            let mut taken = 0;
            loop {
                match pieces.recv_timeout(self.patience) {
                    Ok(Piece::Data(d)) => {
                        taken += d.len();
                        if taken > limit(format) || !take(&d) {
                            break;
                        }
                        self.message(TAKEN, &[&id, &(taken as u32).to_be_bytes()]);
                    }
                    Ok(Piece::End(ok)) => {
                        (ended, whole) = (true, ok);
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        self.state.lock().unwrap().coming.remove(&n);
        if !ended {
            self.message(CANCEL, &[&id]);
        }
        whole
    }

    /// Like `fetch`, all at once.
    pub fn fetch_all(&self, offer: u32, format: u8) -> Option<Vec<u8>> {
        let mut all = Vec::new();
        self.fetch(offer, format, |d| {
            all.extend_from_slice(d);
            true
        })
        .then_some(all)
    }

    /// Answers a request: `give` writes the format into what it is given
    /// (an error from that means the other side wants no more), and says if
    /// that went well. Waits while the other side takes it.
    pub fn serve(&self, transfer: u32, give: impl FnOnce(&mut dyn std::io::Write) -> bool) {
        let mut g = Going { peer: self, transfer, sent: 0, window: *WINDOW.start(), since: (Instant::now(), 0) };
        let ok = give(&mut g);
        if self.state.lock().unwrap().going.remove(&transfer).is_some() {
            self.message(END, &[&transfer.to_be_bytes(), &[ok as u8]]);
        }
    }

    /// The connection is over: whoever waits stops.
    pub fn close(&self) {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        s.coming.clear();
        s.going.clear();
        self.moved.notify_all();
    }
}

struct Going<'a> {
    peer: &'a Peer,
    transfer: u32,
    sent: usize,
    window: usize,
    /// How much had been taken when: the connection's speed since then.
    since: (Instant, usize),
}

impl std::io::Write for Going<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let gone = || std::io::Error::from(std::io::ErrorKind::BrokenPipe);
        let piece = &data[..data.len().min(PIECE)];
        if piece.is_empty() {
            return Ok(0);
        }
        let s = self.peer.state.lock().unwrap();
        let full = |s: &mut State| s.going.get(&self.transfer).is_some_and(|taken| self.sent + piece.len() > taken + self.window);
        let (s, late) = self.peer.moved.wait_timeout_while(s, self.peer.patience, full).unwrap();
        let Some(&taken) = s.going.get(&self.transfer).filter(|_| !late.timed_out()) else {
            return Err(gone());
        };
        drop(s);
        let time = self.since.0.elapsed().as_secs_f64();
        if time >= 0.05 && taken > self.since.1 {
            let speed = (taken - self.since.1) as f64 / time;
            self.window = ((speed * QUEUE) as usize).clamp(*WINDOW.start(), *WINDOW.end());
            self.since = (Instant::now(), taken);
        }
        if !self.peer.message(DATA, &[&self.transfer.to_be_bytes(), piece]) {
            return Err(gone());
        }
        self.sent += piece.len();
        Ok(piece.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What was copied on the other side. Each format is fetched once, when it
/// is first asked for; whoever else asks gets it as it comes, or later.
pub struct Copied {
    peer: Arc<Peer>,
    offer: u32,
    fetched: Mutex<HashMap<u8, Arc<Fetched>>>,
}

#[derive(Default)]
struct Fetched {
    /// What has come, and if that is all of it (None: more is coming).
    so_far: Mutex<(Vec<u8>, Option<bool>)>,
    more: Condvar,
}

impl Copied {
    pub fn new(peer: Arc<Peer>, offer: u32) -> Copied {
        Copied { peer, offer, fetched: Mutex::default() }
    }

    /// Writes a format to `to`; true if all of it went. Waits for it.
    pub fn give(&self, format: u8, to: &mut dyn std::io::Write) -> bool {
        let f = {
            let mut all = self.fetched.lock().unwrap();
            match all.get(&format).filter(|f| f.so_far.lock().unwrap().1 != Some(false)) {
                Some(f) => f.clone(),
                None => {
                    let f = Arc::new(Fetched::default());
                    all.insert(format, f.clone());
                    self.fetch(format, &f);
                    f
                }
            }
        };
        let mut given = 0;
        loop {
            let s = f.more.wait_while(f.so_far.lock().unwrap(), |s| s.0.len() == given && s.1.is_none()).unwrap();
            if s.0.len() == given {
                return s.1 == Some(true);
            }
            // Not locked while writing: that may take long.
            let piece = s.0[given..s.0.len().min(given + (256 << 10))].to_vec();
            drop(s);
            if to.write_all(&piece).is_err() {
                return false;
            }
            given += piece.len();
        }
    }

    /// Fetches in a thread, until nobody has any use for it.
    fn fetch(&self, format: u8, f: &Arc<Fetched>) {
        let (peer, offer, f) = (self.peer.clone(), self.offer, Arc::downgrade(f));
        std::thread::spawn(move || {
            let whole = peer.fetch(offer, format, |d| {
                f.upgrade().is_some_and(|f| {
                    f.so_far.lock().unwrap().0.extend_from_slice(d);
                    f.more.notify_all();
                    true
                })
            });
            if let Some(f) = f.upgrade() {
                f.so_far.lock().unwrap().1 = Some(whole);
                f.more.notify_all();
            }
        });
    }

    /// The formats that are here whole: they outlive the connection.
    pub fn here(&self) -> u8 {
        let all = self.fetched.lock().unwrap();
        all.iter().filter(|(_, f)| f.so_far.lock().unwrap().1 == Some(true)).fold(0, |a, (format, _)| a | format)
    }
}

/// The formats, as applications name them on the clipboard.
pub fn mime(format: u8) -> &'static str {
    match format {
        HTML => "text/html",
        PNG => "image/png",
        _ => "text/plain;charset=utf-8",
    }
}

/// The format of a type an application asks for or has.
pub fn format_of(mime: &str) -> Option<u8> {
    match mime {
        "text/html" => Some(HTML),
        "image/png" => Some(PNG),
        "text/plain;charset=utf-8" | "UTF8_STRING" | "text/plain" | "STRING" | "TEXT" => Some(TEXT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicUsize;

    struct Pair {
        a: Arc<Peer>,
        b: Arc<Peer>,
        /// The most that was on its way (sent by a, not yet taken by b).
        most: Arc<AtomicUsize>,
    }

    /// Two sides joined by threads; b's answers to requests come from a's
    /// `content`. Each message takes `delay` on its way to b.
    fn pair(content: Vec<u8>, ok: bool, delay: Duration, patience: Duration) -> Pair {
        let (to_b, at_b) = mpsc::channel::<Vec<u8>>();
        let (to_a, at_a) = mpsc::channel::<Vec<u8>>();
        let on_way = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (w, m) = (on_way.clone(), most.clone());
        let make = |op, to: mpsc::Sender<Vec<u8>>, count: Option<(Arc<AtomicUsize>, Arc<AtomicUsize>)>| {
            let mut p = Peer::new(op, move |msg| {
                if let Some((w, m)) = &count
                    && msg[2] == DATA
                {
                    let now = w.fetch_add(msg.len() - 12, Ordering::SeqCst) + msg.len() - 12;
                    m.fetch_max(now, Ordering::SeqCst);
                }
                to.send(msg.to_vec()).is_ok()
            });
            p.patience = patience;
            Arc::new(p)
        };
        let a = make(TO_VIEWER, to_b, Some((w, m)));
        let b = make(FROM_VIEWER, to_a, None);
        let a2 = a.clone();
        std::thread::spawn(move || {
            let content = Arc::new(content);
            for m in at_a {
                assert_eq!((m[0], m[1]), (230, FROM_VIEWER));
                if let Some(Said::Request { transfer, offer, format }) = a2.received(m[2], &m[8..]) {
                    assert_eq!((offer, format), (7, PNG));
                    let (p, c) = (a2.clone(), content.clone());
                    std::thread::spawn(move || p.serve(transfer, |w| w.write_all(&c).is_ok() && ok));
                }
            }
        });
        let b2 = b.clone();
        std::thread::spawn(move || {
            for m in at_b {
                std::thread::sleep(delay);
                if m[2] == DATA {
                    on_way.fetch_sub(m.len() - 12, Ordering::SeqCst);
                }
                b2.received(m[2], &m[8..]);
            }
        });
        Pair { a, b, most }
    }

    const SOON: Duration = Duration::from_secs(5);

    #[test]
    fn a_picture_comes_whole_and_in_pieces() {
        let picture: Vec<u8> = (0..3_000_001u32).map(|i| (i * 7 >> 3) as u8).collect();
        let p = pair(picture.clone(), true, Duration::from_micros(200), SOON);
        assert!(p.b.fetch_all(7, PNG) == Some(picture));
        let most = p.most.load(Ordering::SeqCst);
        assert!(most <= *WINDOW.end() && most > PIECE, "{most} on its way");
    }

    #[test]
    fn little_is_on_its_way_on_a_slow_connection() {
        // 16 KB each 20 ms: 800 KB/s, 160 KB in 0.2 s.
        let p = pair(vec![1; 1_000_000], true, Duration::from_millis(20), SOON);
        assert!(p.b.fetch_all(7, PNG).is_some());
        let most = p.most.load(Ordering::SeqCst);
        assert!(most <= 200 << 10, "{most} on its way");
    }

    #[test]
    fn fetched_once_for_all() {
        let picture: Vec<u8> = (0..2_000_000u32).map(|i| (i * 5 >> 2) as u8).collect();
        let p = pair(picture.clone(), true, Duration::from_micros(500), SOON);
        let c = Arc::new(Copied::new(p.b.clone(), 7));
        assert_eq!(c.here(), 0);
        let all: Vec<_> = (0..4)
            .map(|_| {
                let c = c.clone();
                std::thread::spawn(move || {
                    let mut got = Vec::new();
                    c.give(PNG, &mut got).then_some(got)
                })
            })
            .collect();
        for t in all {
            assert!(t.join().unwrap().as_ref() == Some(&picture));
        }
        assert_eq!(p.b.next.load(Ordering::Relaxed), 2, "asked once");
        // All of it is here: it can be given without the connection.
        p.b.close();
        let mut got = Vec::new();
        assert!(c.here() == PNG && c.give(PNG, &mut got) && got == picture);
        assert!(!c.give(HTML, &mut got));
    }

    #[test]
    fn nobody_wants_it_any_more() {
        let p = pair(vec![0; 20_000_000], true, Duration::from_millis(2), SOON);
        let c = Copied::new(p.b.clone(), 7);
        struct Full;
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(!c.give(PNG, &mut Full));
        drop(c);
        let t0 = Instant::now();
        while !p.a.state.lock().unwrap().going.is_empty() {
            assert!(t0.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn empty_and_failed() {
        assert_eq!(pair(vec![], true, Duration::ZERO, SOON).b.fetch_all(7, PNG), Some(vec![]));
        assert_eq!(pair(vec![1; 10], false, Duration::ZERO, SOON).b.fetch_all(7, PNG), None);
    }

    #[test]
    fn the_asker_stops() {
        let p = pair(vec![0; 5_000_000], true, Duration::ZERO, SOON);
        let mut got = 0;
        assert!(!p.b.fetch(7, PNG, |d| {
            got += d.len();
            got < 100_000
        }));
        let t0 = Instant::now();
        while !p.a.state.lock().unwrap().going.is_empty() {
            assert!(t0.elapsed() < SOON);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn too_much_is_refused() {
        let p = pair(vec![0; limit(PNG) + 1], true, Duration::ZERO, SOON);
        assert_eq!(p.b.fetch_all(7, PNG), None);
    }

    #[test]
    fn nobody_answers_or_the_connection_ends() {
        let mut quiet = Peer::new(FROM_VIEWER, |_| true);
        quiet.patience = Duration::from_millis(50);
        assert_eq!(quiet.fetch_all(1, TEXT), None);

        // Nobody says how much they took: the sender gives up.
        let mut stuck = Peer::new(TO_VIEWER, |_| true);
        stuck.patience = Duration::from_millis(50);
        let req = [1u32.to_be_bytes(), 9u32.to_be_bytes()].concat();
        let said = stuck.received(REQUEST, &[&req[..], &[TEXT]].concat());
        assert_eq!(said, Some(Said::Request { transfer: 1, offer: 9, format: TEXT }));
        let done = OnceLock::new();
        stuck.serve(1, |w| *done.get_or_init(|| w.write_all(&vec![0; WINDOW.end() + 1]).is_ok()));
        assert_eq!(done.get(), Some(&false));

        let p = Arc::new(Peer::new(FROM_VIEWER, |_| true));
        let q = p.clone();
        let t = std::thread::spawn(move || q.fetch_all(1, TEXT));
        std::thread::sleep(Duration::from_millis(50));
        p.close();
        assert_eq!(t.join().unwrap(), None);
        assert_eq!(p.fetch_all(1, TEXT), None);
    }

    #[test]
    fn nonsense_is_harmless() {
        let p = Peer::new(TO_VIEWER, |_| true);
        for kind in 0..=255u8 {
            for len in 0..12 {
                p.received(kind, &vec![255; len]);
            }
        }
        assert!(p.state.lock().unwrap().going.is_empty());
        assert_eq!(p.received(OFFER, &[0, 0, 0, 3, 255]), Some(Said::Offer { offer: 3, formats: ALL }));
    }

    #[test]
    fn types() {
        for f in [TEXT, HTML, PNG] {
            assert_eq!(format_of(mime(f)), Some(f));
        }
        assert_eq!(format_of("image/jpeg"), None);
    }
}
