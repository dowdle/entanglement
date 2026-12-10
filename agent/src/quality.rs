//! Connection quality (stage 10.3): how long a round trip to the viewer
//! takes, and roughly how fast pictures get through.
//!
//! Measured with RFB fences, which every viewer that lists the Fence
//! pseudo-encoding answers (Entanglement's client, noVNC, TigerVNC): the
//! agent sends a fence request carrying a number, the viewer sends it back
//! once it has read everything before it. The time that takes is the round
//! trip as the user feels it: the network, SSH, and the viewer reading
//! (and decoding) what was ahead of it.
//!
//! - A fence goes once a second while nothing is waiting for an answer:
//!   when little is being sent, these give the round trip itself.
//! - A fence goes straight after a large picture update when nothing else
//!   is waiting: it comes back after the round trip plus the time the
//!   update took to get through, which gives the throughput (the update's
//!   size over that extra time). An update that got through faster than
//!   the measurement can tell gives "more than" a figure.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The Fence pseudo-encoding, and the fence message (both ways).
pub const ENC_FENCE: i32 = -312;
pub const MSG_FENCE: u8 = 248;
/// Flags: the other side answers it (Request), and what it must have done
/// before (BlockBefore) and after (BlockAfter), which messages taken in
/// order always meet.
pub const FENCE_REQUEST: u32 = 1 << 31;
pub const FENCE_BLOCKS: u32 = 0b11;

/// How often a plain fence goes.
const EVERY: Duration = Duration::from_secs(1);
/// An update at least this large gets a fence of its own.
const TRAIN_MIN: usize = 64 << 10;
/// At most one such fence this often.
const TRAIN_EVERY: Duration = Duration::from_millis(250);
/// The most fences waiting for an answer.
const MAX_WAITING: usize = 4;
/// What "recent" is: the lowest round trip and the throughput are taken
/// over this long.
const RECENT: Duration = Duration::from_secs(30);
/// Below this extra time, the throughput cannot be told well: it is
/// "more than" the update's size over this.
const RESOLUTION_MS: f64 = 2.0;
/// Histogram buckets: eight a doubling from 0.1 (ms or kbit/s).
const BUCKETS: usize = 200;
const BASE: f64 = 0.1;

/// A histogram of positive numbers, for the median and the 90th
/// percentile of a whole connection (within about 5 %).
#[derive(Clone)]
pub struct Histogram {
    counts: Vec<u32>,
    total: u64,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram { counts: vec![0; BUCKETS], total: 0 }
    }
}

impl Histogram {
    pub fn add(&mut self, v: f64) {
        let i = if v <= BASE { 0 } else { ((v / BASE).log2() * 8.0) as usize };
        self.counts[i.min(BUCKETS - 1)] += 1;
        self.total += 1;
    }

    pub fn count(&self) -> u64 {
        self.total
    }

    /// The value at fraction `q` (0.5: the median).
    pub fn quantile(&self, q: f64) -> Option<f64> {
        if self.total == 0 {
            return None;
        }
        let want = ((self.total as f64 * q).ceil() as u64).max(1);
        let mut seen = 0;
        for (i, c) in self.counts.iter().enumerate() {
            seen += *c as u64;
            if seen >= want {
                return Some(BASE * 2f64.powf((i as f64 + 0.5) / 8.0));
            }
        }
        None
    }
}

struct Waiting {
    id: u32,
    sent: Instant,
    /// The update just ahead of it (bytes), for a throughput fence.
    train: usize,
}

/// What the measurements say now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    /// The last round trip, and the lowest of recent ones (ms).
    pub rtt: Option<f64>,
    pub rtt_low: Option<f64>,
    /// Recent throughput (kbit/s), and whether it is "more than".
    pub throughput: Option<(f64, bool)>,
}

#[derive(Default)]
struct State {
    next_id: u32,
    waiting: VecDeque<Waiting>,
    last_plain: Option<Instant>,
    last_train: Option<Instant>,
    /// Recent round trips and throughputs, with when.
    rtts: VecDeque<(Instant, f64)>,
    rates: VecDeque<(Instant, f64, bool)>,
    last_rtt: Option<f64>,
    /// The whole connection.
    rtt_all: Histogram,
    rate_all: Histogram,
    rtt_min: Option<f64>,
}

impl State {
    fn forget_old(&mut self, now: Instant) {
        while self.rtts.front().is_some_and(|(t, _)| now - *t > RECENT) {
            self.rtts.pop_front();
        }
        while self.rates.front().is_some_and(|(t, _, _)| now - *t > RECENT) {
            self.rates.pop_front();
        }
    }

    fn rtt_low(&self) -> Option<f64> {
        self.rtts.iter().map(|r| r.1).reduce(f64::min)
    }

    fn fence(&mut self, now: Instant, train: usize) -> Vec<u8> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.waiting.push_back(Waiting { id, sent: now, train });
        fence_message(FENCE_REQUEST, &id.to_be_bytes())
    }
}

/// A fence message with these flags and payload (at most 64 bytes).
pub fn fence_message(flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut m = vec![MSG_FENCE, 0, 0, 0];
    m.extend_from_slice(&flags.to_be_bytes());
    m.push(payload.len() as u8);
    m.extend_from_slice(payload);
    m
}

#[derive(Default)]
pub struct Quality {
    state: Mutex<State>,
}

impl Quality {
    /// A plain fence, when one is due.
    pub fn plain_fence(&self) -> Option<Vec<u8>> {
        self.plain_fence_at(Instant::now())
    }

    fn plain_fence_at(&self, now: Instant) -> Option<Vec<u8>> {
        let mut s = self.state.lock().unwrap();
        let due = s.waiting.is_empty() && s.last_plain.is_none_or(|t| now - t >= EVERY);
        // An answer that never comes (a viewer that stopped answering)
        // does not stop the measuring for good.
        let stuck = s.waiting.front().is_some_and(|w| now - w.sent > RECENT) && s.waiting.len() < MAX_WAITING;
        if !due && !stuck {
            return None;
        }
        s.last_plain = Some(now);
        Some(s.fence(now, 0))
    }

    /// A fence after an update of `bytes`, when it can measure the
    /// throughput: large enough, and nothing else waiting.
    pub fn train_fence(&self, bytes: usize) -> Option<Vec<u8>> {
        self.train_fence_at(Instant::now(), bytes)
    }

    fn train_fence_at(&self, now: Instant, bytes: usize) -> Option<Vec<u8>> {
        let mut s = self.state.lock().unwrap();
        if bytes < TRAIN_MIN || !s.waiting.is_empty() || s.last_train.is_some_and(|t| now - t < TRAIN_EVERY) {
            return None;
        }
        s.last_train = Some(now);
        Some(s.fence(now, bytes))
    }

    /// The viewer answered a fence.
    pub fn answered(&self, payload: &[u8]) {
        self.answered_at(Instant::now(), payload);
    }

    fn answered_at(&self, now: Instant, payload: &[u8]) {
        let Ok(id) = <[u8; 4]>::try_from(payload).map(u32::from_be_bytes) else { return };
        let mut s = self.state.lock().unwrap();
        // Answers come in order: earlier ones not answered are lost.
        while s.waiting.front().is_some_and(|w| w.id != id) {
            s.waiting.pop_front();
        }
        let Some(w) = s.waiting.pop_front() else { return };
        let rtt = (now - w.sent).as_secs_f64() * 1000.0;
        s.forget_old(now);
        if w.train > 0 {
            // The extra time over the plain round trip; with none measured
            // yet, nothing can be told.
            let Some(low) = s.rtt_low() else { return };
            let extra = rtt - low.min(rtt);
            let (ms, more) = if extra >= RESOLUTION_MS { (extra, false) } else { (RESOLUTION_MS, true) };
            let kbit = w.train as f64 * 8.0 / ms;
            s.rates.push_back((now, kbit, more));
            s.rate_all.add(kbit);
        } else {
            // A plain fence's time is the round trip itself; a train
            // fence's is not (it waited for the update).
            s.rtts.push_back((now, rtt));
            s.rtt_all.add(rtt);
            s.rtt_min = Some(s.rtt_min.map_or(rtt, |m| m.min(rtt)));
            s.last_rtt = Some(rtt);
        }
    }

    pub fn summary(&self) -> Summary {
        let mut s = self.state.lock().unwrap();
        s.forget_old(Instant::now());
        Summary { rtt: s.last_rtt, rtt_low: s.rtt_low(), throughput: recent_rate(&s.rates) }
    }

    /// For the records: round trips (lowest, median, 90 %) in ms and the
    /// throughput's median in kbit/s, with how many of each.
    pub fn record(&self) -> Vec<(&'static str, String)> {
        let s = self.state.lock().unwrap();
        let mut v = Vec::new();
        if let Some(m) = s.rtt_min {
            v.push(("rtt_min", format!("{m:.1}")));
            // The histogram is within about 5 %: never below the lowest.
            let median = s.rtt_all.quantile(0.5).unwrap_or(m).max(m);
            v.push(("rtt_median", format!("{median:.1}")));
            v.push(("rtt_p90", format!("{:.1}", s.rtt_all.quantile(0.9).unwrap_or(m).max(median))));
            v.push(("rtt_count", s.rtt_all.count().to_string()));
        }
        if let Some(r) = s.rate_all.quantile(0.5) {
            v.push(("throughput", format!("{r:.0}")));
            v.push(("throughput_count", s.rate_all.count().to_string()));
        }
        v
    }
}

/// The median of recent throughputs; "more than" when that one was.
fn recent_rate(rates: &VecDeque<(Instant, f64, bool)>) -> Option<(f64, bool)> {
    let mut v: Vec<(f64, bool)> = rates.iter().map(|r| (r.1, r.2)).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(v[(v.len() - 1) / 2])
}

/// What the viewer is told (Entanglement's quality message): `key=value`
/// pairs joined by `;`, the round trips in ms, rates in kbit/s.
pub fn viewer_text(q: &Summary, sending_kbit: f64) -> String {
    let mut parts = Vec::new();
    if let Some(r) = q.rtt {
        parts.push(format!("rtt={r:.1}"));
    }
    if let Some(r) = q.rtt_low {
        parts.push(format!("rtt_low={r:.1}"));
    }
    if let Some((r, more)) = q.throughput {
        parts.push(format!("throughput={r:.0}"));
        if more {
            parts.push("throughput_more=yes".into());
        }
    }
    parts.push(format!("sending={sending_kbit:.0}"));
    parts.join(";")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(m: &[u8]) -> Vec<u8> {
        assert_eq!(m[0], MSG_FENCE);
        assert_eq!(u32::from_be_bytes(m[4..8].try_into().unwrap()), FENCE_REQUEST);
        assert_eq!(m[8], 4);
        m[9..].to_vec()
    }

    #[test]
    fn round_trips() {
        let q = Quality::default();
        let t0 = Instant::now();
        let f = q.plain_fence_at(t0).unwrap();
        // One at a time.
        assert!(q.plain_fence_at(t0 + Duration::from_secs(2)).is_none());
        q.answered_at(t0 + Duration::from_millis(20), &id(&f));
        assert!(q.plain_fence_at(t0 + Duration::from_millis(500)).is_none());
        let f = q.plain_fence_at(t0 + Duration::from_secs(1)).unwrap();
        q.answered_at(t0 + Duration::from_millis(1012), &id(&f));
        let s = q.summary();
        assert!((s.rtt.unwrap() - 12.0).abs() < 0.01);
        assert!((s.rtt_low.unwrap() - 12.0).abs() < 0.01);
        assert_eq!(s.throughput, None);
        let r = q.record();
        assert_eq!(r[0], ("rtt_min", "12.0".to_string()));
        assert_eq!(r[3], ("rtt_count", "2".to_string()));
        // An unknown answer changes nothing.
        q.answered_at(t0 + Duration::from_secs(2), &[9, 9, 9, 9]);
        assert_eq!(q.summary().rtt, s.rtt);
    }

    #[test]
    fn throughput() {
        let q = Quality::default();
        let t0 = Instant::now();
        let f = q.plain_fence_at(t0).unwrap();
        q.answered_at(t0 + Duration::from_millis(10), &id(&f));
        // Small updates get no fence; a large one does, unless one is
        // waiting.
        assert!(q.train_fence_at(t0, 1000).is_none());
        let t = t0 + Duration::from_secs(1);
        let f = q.train_fence_at(t, 1_000_000).unwrap();
        assert!(q.train_fence_at(t + Duration::from_secs(1), 1_000_000).is_none());
        // 1 MB in 10 + 80 ms: 8 Mbit in 80 ms, 100 Mbit/s.
        q.answered_at(t + Duration::from_millis(90), &id(&f));
        let s = q.summary();
        let (r, more) = s.throughput.unwrap();
        assert!((r - 100_000.0).abs() < 1.0, "{r}");
        assert!(!more);
        // The train fence is not a round trip.
        assert!((s.rtt.unwrap() - 10.0).abs() < 0.01);
        // Faster than can be told: "more than".
        let t = t + Duration::from_secs(1);
        let f = q.train_fence_at(t, 100_000).unwrap();
        q.answered_at(t + Duration::from_millis(11), &id(&f));
        let f = q.train_fence_at(t + Duration::from_secs(1), 100_000).unwrap();
        q.answered_at(t + Duration::from_millis(1011), &id(&f));
        let (r, more) = q.summary().throughput.unwrap();
        assert!((r - 400_000.0).abs() < 1.0, "{r}");
        assert!(more);
        assert!(viewer_text(&q.summary(), 1234.4).ends_with("throughput=400000;throughput_more=yes;sending=1234"));
    }

    #[test]
    fn no_throughput_before_a_round_trip() {
        let q = Quality::default();
        let t0 = Instant::now();
        let f = q.train_fence_at(t0, 1_000_000).unwrap();
        q.answered_at(t0 + Duration::from_millis(60), &id(&f));
        assert_eq!(q.summary().throughput, None);
        // 50.5 ms is in a bucket whose middle is lower: the median is
        // not below the lowest.
        let f = q.plain_fence_at(t0 + Duration::from_secs(1)).unwrap();
        q.answered_at(t0 + Duration::from_micros(1_050_500), &id(&f));
        assert_eq!(q.record()[1], ("rtt_median", "50.5".to_string()));
    }

    #[test]
    fn lost_answers() {
        let q = Quality::default();
        let t0 = Instant::now();
        let a = q.plain_fence_at(t0).unwrap();
        // Not answered for long: another goes.
        let b = q.plain_fence_at(t0 + Duration::from_secs(31)).unwrap();
        q.answered_at(t0 + Duration::from_millis(31_050), &id(&b));
        assert!((q.summary().rtt.unwrap() - 50.0).abs() < 0.01);
        // The first was dropped with it.
        q.answered_at(t0 + Duration::from_secs(40), &id(&a));
        assert!((q.summary().rtt.unwrap() - 50.0).abs() < 0.01);
    }

    #[test]
    fn histogram() {
        let mut h = Histogram::default();
        assert_eq!(h.quantile(0.5), None);
        for v in 1..=100 {
            h.add(v as f64);
        }
        let m = h.quantile(0.5).unwrap();
        assert!((m - 50.0).abs() < 50.0 * 0.06, "{m}");
        let p = h.quantile(0.9).unwrap();
        assert!((p - 90.0).abs() < 90.0 * 0.06, "{p}");
        h.add(1e12);
        h.add(0.0);
    }
}
