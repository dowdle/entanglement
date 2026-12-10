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
//! - A fence goes straight after a large picture update when no other
//!   update's is waiting: it comes back after the round trip plus the time
//!   the update took to get through, which gives the throughput (the
//!   update's size over that extra time). An update that got through
//!   faster than the measurement can tell gives "more than" a figure.
//! - With continuous updates (stage 10.4: the agent sends pictures without
//!   being asked), every update is followed by a fence. Each fence notes
//!   how much had been sent when it went, so its answer says how much has
//!   arrived: the agent sends the next picture only while little is on
//!   its way (`may_send`), so a slow link is not flooded with pictures
//!   that would only arrive late.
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
/// Updates on their way at once (continuous updates), and the least that
/// may be on its way; more as the throughput and the round trip allow.
const MAX_IN_FLIGHT: u64 = 4;
const MIN_WINDOW: u64 = 48 << 10;
/// A viewer that has not answered for this long is not waited for.
const STALL: Duration = Duration::from_secs(5);
/// What "recent" is: the lowest round trip and the throughput are taken
/// over this long.
const RECENT: Duration = Duration::from_secs(30);
/// Below this extra time, the throughput cannot be told well: it is
/// "more than" the update's size over this.
const RESOLUTION_MS: f64 = 2.0;
/// Automatic picture quality: less data while the connection is full —
/// sending at least `AUTO_FULL` of its throughput, or the round trip
/// `AUTO_QUEUE` ms over its lowest (and twice it): pictures queue up. Back
/// to balanced once the throughput is `AUTO_ROOM` times what was being
/// sent when it switched (or more than can be told), for `AUTO_BACK`.
const AUTO_FULL: f64 = 0.8;
const AUTO_QUEUE: f64 = 100.0;
const AUTO_ROOM: f64 = 1.5;
const AUTO_BACK: Duration = Duration::from_secs(10);
/// Full for this long first: the first picture, or a sharp one after
/// movement, fills the connection for a moment.
const AUTO_FULL_FOR: Duration = Duration::from_secs(5);
/// The throughputs that decide it: the last few, however old (a slow
/// connection sends few large updates once it sends less data).
const LINK_SAMPLES: usize = 5;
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

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// Once a second: the round trip.
    Plain,
    /// Behind an update.
    Update,
}

struct Waiting {
    id: u32,
    sent: Instant,
    kind: Kind,
    /// The update bytes and updates sent when it went.
    out: u64,
    updates: u64,
    /// The bytes ahead of it not yet known to have arrived, for a
    /// throughput fence (0: not one).
    train: u64,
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
    /// Update bytes and updates sent, and known to have arrived.
    out: u64,
    updates: u64,
    acked_out: u64,
    acked_updates: u64,
    /// The last update's size.
    last_update: u64,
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
    /// The last few throughputs (kbit/s, "more than").
    link: VecDeque<(f64, bool)>,
    /// Automatic picture quality: less data, and since when the
    /// connection has looked fast.
    auto_less: bool,
    fast_since: Option<Instant>,
    /// What was being sent (kbit/s) when it switched to less data.
    demand: f64,
    /// Since when the connection has been full.
    full_since: Option<Instant>,
    /// What the last switch saw (for the log).
    auto_why: String,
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

    fn fence(&mut self, now: Instant, kind: Kind, train: u64) -> Vec<u8> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.waiting.push_back(Waiting { id, sent: now, kind, out: self.out, updates: self.updates, train });
        fence_message(FENCE_REQUEST, &id.to_be_bytes())
    }

    /// Bytes per ms the connection can take now, at the least.
    fn window(&self) -> u64 {
        let by_rate = match (recent_rate(&self.rates), self.rtt_low()) {
            // kbit/s is bits per ms: an eighth of that in bytes, for twice
            // the round trip.
            (Some((kbit, _)), Some(rtt)) => (kbit / 8.0 * rtt * 2.0) as u64,
            _ => 0,
        };
        by_rate.max(MIN_WINDOW)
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
        // One at a time; one never answered (lost) does not stop the
        // measuring for good.
        let waiting = s.waiting.iter().any(|w| w.kind == Kind::Plain && now - w.sent < RECENT);
        if waiting || s.last_plain.is_some_and(|t| now - t < EVERY) {
            return None;
        }
        s.last_plain = Some(now);
        Some(s.fence(now, Kind::Plain, 0))
    }

    /// An update of `bytes` went.
    pub fn sent_update(&self, bytes: usize) {
        let mut s = self.state.lock().unwrap();
        s.out += bytes as u64;
        s.updates += 1;
        s.last_update = bytes as u64;
    }

    /// The fence to send after an update (`sent_update` first): always
    /// with continuous updates; otherwise when it can measure the
    /// throughput.
    pub fn update_fence(&self, continuous: bool) -> Option<Vec<u8>> {
        self.update_fence_at(Instant::now(), continuous)
    }

    fn update_fence_at(&self, now: Instant, continuous: bool) -> Option<Vec<u8>> {
        let mut s = self.state.lock().unwrap();
        // A throughput fence: large enough, and no other update's fence
        // waiting (all that is ahead of it went just now). Without
        // continuous updates, each update was asked for once the one
        // before had arrived: only the last one is ahead.
        let ahead = if continuous { s.out - s.acked_out } else { s.last_update };
        let train = ahead >= TRAIN_MIN as u64
            && !s.waiting.iter().any(|w| w.kind == Kind::Update)
            && s.last_train.is_none_or(|t| now - t >= TRAIN_EVERY);
        if train {
            s.last_train = Some(now);
        }
        (continuous || train).then(|| s.fence(now, Kind::Update, if train { ahead } else { 0 }))
    }

    /// With continuous updates: another update may go now (little is on
    /// its way).
    pub fn may_send(&self) -> bool {
        self.may_send_at(Instant::now())
    }

    fn may_send_at(&self, now: Instant) -> bool {
        let s = self.state.lock().unwrap();
        let in_flight = s.updates - s.acked_updates;
        let stalled = s.waiting.iter().find(|w| w.kind == Kind::Update).is_some_and(|w| now - w.sent > STALL);
        in_flight == 0 || stalled || (in_flight < MAX_IN_FLIGHT && s.out - s.acked_out < s.window())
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
        s.acked_out = s.acked_out.max(w.out);
        s.acked_updates = s.acked_updates.max(w.updates);
        let rtt = (now - w.sent).as_secs_f64() * 1000.0;
        s.forget_old(now);
        if w.kind == Kind::Update && w.train == 0 {
            return;
        }
        if w.train > 0 {
            // The extra time over the plain round trip; with none measured
            // yet, nothing can be told.
            let Some(low) = s.rtt_low() else { return };
            let extra = rtt - low.min(rtt);
            let (ms, more) = if extra >= RESOLUTION_MS { (extra, false) } else { (RESOLUTION_MS, true) };
            let kbit = w.train as f64 * 8.0 / ms;
            s.rates.push_back((now, kbit, more));
            s.rate_all.add(kbit);
            s.link.push_back((kbit, more));
            if s.link.len() > LINK_SAMPLES {
                s.link.pop_front();
            }
        } else {
            // A plain fence's time is the round trip itself; a train
            // fence's is not (it waited for the update).
            s.rtts.push_back((now, rtt));
            s.rtt_all.add(rtt);
            s.rtt_min = Some(s.rtt_min.map_or(rtt, |m| m.min(rtt)));
            s.last_rtt = Some(rtt);
        }
    }

    /// Automatic picture quality: whether the connection is slow enough
    /// for less data.
    /// (`sending`: what was sent lately, kbit/s.)
    pub fn auto_less(&self, sending: f64) -> bool {
        self.auto_less_at(Instant::now(), sending)
    }

    fn auto_less_at(&self, now: Instant, sending: f64) -> bool {
        let mut s = self.state.lock().unwrap();
        s.forget_old(now);
        let mut link: Vec<(f64, bool)> = s.link.iter().copied().collect();
        link.sort_by(|a, b| a.0.total_cmp(&b.0));
        let rate = link.get(link.len().saturating_sub(1) / 2).copied();
        // The round trip now (the middle of the last three) against the
        // lowest; the first ones often wait behind the first picture, so
        // not before five.
        let mut last: Vec<f64> = s.rtts.iter().rev().take(3).map(|r| r.1).collect();
        last.sort_by(f64::total_cmp);
        let (now_rtt, low) = (last.get(last.len().saturating_sub(1) / 2).copied(), s.rtt_low());
        let queued = s.rtts.len() >= 5 && now_rtt.zip(low).is_some_and(|(r, l)| r > l + AUTO_QUEUE && r > 2.0 * l);
        let full = rate.is_some_and(|(r, more)| !more && sending >= AUTO_FULL * r);
        let why = format!(
            "sending {sending:.0} kbit/s, throughput {}, round trip {}",
            rate.map_or("not measured".into(), |(r, more)| format!("{}{r:.0} kbit/s", if more { "more than " } else { "" })),
            match (now_rtt, low) {
                (Some(r), Some(l)) => format!("{r:.0} ms (lowest {l:.0} ms)"),
                _ => "not measured".into(),
            }
        );
        if !(queued || full) {
            s.full_since = None;
        } else if !s.auto_less && now - *s.full_since.get_or_insert(now) >= AUTO_FULL_FOR {
            s.auto_less = true;
            s.demand = sending;
            s.fast_since = None;
            s.auto_why = why.clone();
        }
        let demand = s.demand.max(500.0);
        let fast = !queued && rate.is_some_and(|(r, more)| more || r >= AUTO_ROOM * demand);
        if !fast {
            s.fast_since = None;
        } else if s.auto_less {
            let since = *s.fast_since.get_or_insert(now);
            if now - since >= AUTO_BACK {
                s.auto_less = false;
                s.auto_why = why;
            }
        }
        s.auto_less
    }

    /// What the measurements were when automatic picture quality last
    /// switched.
    pub fn auto_why(&self) -> String {
        self.state.lock().unwrap().auto_why.clone()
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
pub fn viewer_text(q: &Summary, sending_kbit: f64, picture: &str) -> String {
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
    parts.push(format!("picture={picture}"));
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

    /// An update of `bytes`, and its fence if one goes.
    fn update(q: &Quality, t: Instant, bytes: usize, continuous: bool) -> Option<Vec<u8>> {
        q.sent_update(bytes);
        q.update_fence_at(t, continuous)
    }

    #[test]
    fn throughput() {
        let q = Quality::default();
        let t0 = Instant::now();
        let f = q.plain_fence_at(t0).unwrap();
        q.answered_at(t0 + Duration::from_millis(10), &id(&f));
        // Small updates get no fence; a large one does.
        assert!(update(&q, t0, 1000, false).is_none());
        let t = t0 + Duration::from_secs(1);
        let f = update(&q, t, 1_000_000, false).unwrap();
        // 1 MB in 10 + 80 ms: 100 Mbit/s (the small update before it had
        // arrived: the viewer asked for this one).
        q.answered_at(t + Duration::from_millis(90), &id(&f));
        let s = q.summary();
        let (r, more) = s.throughput.unwrap();
        assert!((r - 100_000.0).abs() < 1.0, "{r}");
        assert!(!more);
        // The update's fence is not a round trip.
        assert!((s.rtt.unwrap() - 10.0).abs() < 0.01);
        // Faster than can be told: "more than".
        let t = t + Duration::from_secs(1);
        let f = update(&q, t, 100_000, false).unwrap();
        // Another update's fence waiting: no throughput fence.
        assert!(update(&q, t + Duration::from_secs(1), 100_000, false).is_none());
        q.answered_at(t + Duration::from_millis(11), &id(&f));
        let f = update(&q, t + Duration::from_secs(2), 100_000, false).unwrap();
        q.answered_at(t + Duration::from_millis(2011), &id(&f));
        let (r, more) = q.summary().throughput.unwrap();
        assert!(more);
        assert!((r - 400_000.0).abs() < 1.0, "{r}");
        // With continuous updates, all not yet known to have arrived is
        // ahead: 300 kB after one answered, in 10 + 30 ms.
        let t = t + Duration::from_secs(3);
        update(&q, t, 100_000, true).unwrap();
        let f = update(&q, t, 200_000, true).unwrap();
        q.answered_at(t + Duration::from_millis(40), &id(&f));
        assert_eq!(q.summary().throughput.map(|r| r.1), Some(true));
        assert!(viewer_text(&q.summary(), 1234.4, "auto-less").ends_with(";sending=1234;picture=auto-less"));
    }

    #[test]
    fn continuous_updates_wait_for_what_is_on_its_way() {
        let q = Quality::default();
        let t0 = Instant::now();
        assert!(q.may_send_at(t0));
        // Small updates: up to four on their way.
        let mut fences = Vec::new();
        for _ in 0..4 {
            assert!(q.may_send_at(t0));
            fences.push(update(&q, t0, 5000, true).unwrap());
        }
        assert!(!q.may_send_at(t0));
        q.answered_at(t0 + Duration::from_millis(50), &id(&fences[1]));
        assert!(q.may_send_at(t0 + Duration::from_millis(50)));
        // A large one: nothing more until it has arrived.
        let t = t0 + Duration::from_millis(60);
        q.answered_at(t, &id(&fences[3]));
        let f = update(&q, t, 1_000_000, true).unwrap();
        assert!(!q.may_send_at(t));
        // A viewer that stops answering is not waited for.
        assert!(q.may_send_at(t + Duration::from_secs(6)));
        q.answered_at(t + Duration::from_millis(500), &id(&f));
        assert!(q.may_send_at(t + Duration::from_millis(500)));
    }

    #[test]
    fn no_throughput_before_a_round_trip() {
        let q = Quality::default();
        let t0 = Instant::now();
        let f = update(&q, t0, 1_000_000, false).unwrap();
        q.answered_at(t0 + Duration::from_millis(60), &id(&f));
        assert_eq!(q.summary().throughput, None);
        // 50.5 ms is in a bucket whose middle is lower: the median is
        // not below the lowest.
        let f = q.plain_fence_at(t0 + Duration::from_secs(1)).unwrap();
        q.answered_at(t0 + Duration::from_micros(1_050_500), &id(&f));
        assert_eq!(q.record()[1], ("rtt_median", "50.5".to_string()));
    }

    #[test]
    fn automatic_picture_quality() {
        let q = Quality::default();
        let t0 = Instant::now();
        assert!(!q.auto_less_at(t0, 5000.0));
        let f = q.plain_fence_at(t0).unwrap();
        q.answered_at(t0 + Duration::from_millis(20), &id(&f));
        // A 2 Mbit/s connection (200 kB in 20 + 800 ms).
        let t = t0 + Duration::from_secs(1);
        let f = update(&q, t, 200_000, false).unwrap();
        q.answered_at(t + Duration::from_millis(820), &id(&f));
        // Sending 1.2 Mbit/s fits; 1.8 is full: less data.
        let t = t + Duration::from_secs(2);
        assert!(!q.auto_less_at(t, 1200.0));
        // Not for a moment.
        assert!(!q.auto_less_at(t, 1800.0));
        assert!(!q.auto_less_at(t + Duration::from_secs(2), 1200.0));
        assert!(!q.auto_less_at(t + Duration::from_secs(3), 1800.0));
        assert!(q.auto_less_at(t + Duration::from_secs(8), 1800.0));
        // Sending less now, but the connection has no more room than
        // before: it stays.
        assert!(q.auto_less_at(t + Duration::from_secs(20), 600.0));
        // Room for 1.5 times what was sent (three updates more than can
        // be told): back after ten seconds.
        let mut t = t + Duration::from_secs(21);
        for _ in 0..3 {
            let f = update(&q, t, 100_000, false).unwrap();
            q.answered_at(t + Duration::from_millis(21), &id(&f));
            t += Duration::from_secs(1);
        }
        assert!(q.auto_less_at(t, 600.0));
        assert!(q.auto_less_at(t + Duration::from_secs(9), 600.0));
        assert!(!q.auto_less_at(t + Duration::from_secs(10), 600.0));
    }

    #[test]
    fn automatic_picture_quality_sees_queues() {
        let q = Quality::default();
        let mut t = Instant::now();
        // Five round trips of 50 ms, then three of 400: pictures queue up.
        for ms in [50, 50, 50, 50, 50, 400, 400, 400] {
            let f = q.plain_fence_at(t).unwrap();
            q.answered_at(t + Duration::from_millis(ms), &id(&f));
            t += Duration::from_secs(1);
        }
        assert!(!q.auto_less_at(t, 100.0));
        assert!(q.auto_less_at(t + Duration::from_secs(5), 100.0));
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
