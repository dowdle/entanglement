//! CPU and memory used by a user's session, for capacity planning.
//!
//! Everything a user runs is in their systemd slice, `user-UID.slice`: the
//! desktop in `user@UID.service`, the agent in the session's scope (and,
//! if they are also logged in otherwise, that too). entanglement-session
//! reads the slice's cgroup (v2) every few seconds: the CPU time used
//! (`cpu.stat`) and the memory in use. Memory is the working set: what the
//! cgroup holds less the file cache the kernel can drop at once (inactive
//! files), as `free` and container tools count it.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

/// The span of the busiest CPU figure.
const BUSY: Duration = Duration::from_secs(10);

/// A user's slice in the cgroup tree.
pub fn slice_dir(uid: u32) -> PathBuf {
    PathBuf::from(format!("/sys/fs/cgroup/user.slice/user-{uid}.slice"))
}

/// One reading: CPU time so far (µs) and the working set (bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub cpu_usec: u64,
    pub memory: u64,
}

/// A user's slice now (None: no such slice, or no cgroup v2).
pub fn read(uid: u32) -> Option<Sample> {
    let dir = slice_dir(uid);
    let cpu = fs::read_to_string(dir.join("cpu.stat")).ok()?;
    let current: u64 = fs::read_to_string(dir.join("memory.current")).ok()?.trim().parse().ok()?;
    let stat = fs::read_to_string(dir.join("memory.stat")).unwrap_or_default();
    Some(Sample { cpu_usec: key(&cpu, "usage_usec")?, memory: current.saturating_sub(key(&stat, "inactive_file").unwrap_or(0)) })
}

/// A `name value` line's value.
fn key(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.trim().parse().ok())
}

/// A session's figures, from readings taken while it runs.
#[derive(Default)]
pub struct Meter {
    first: Option<(Instant, Sample)>,
    last: Option<(Instant, Sample)>,
    /// The last `BUSY` of readings, for the busiest span.
    recent: VecDeque<(Instant, u64)>,
    memory_sum: f64,
    memory_count: u64,
    memory_peak: u64,
    busy: f64,
    /// CPU (processors) between the last two readings.
    now_cpu: f64,
}

impl Meter {
    pub fn add(&mut self, s: Sample) {
        self.add_at(Instant::now(), s);
    }

    fn add_at(&mut self, t: Instant, s: Sample) {
        if let Some((lt, ls)) = self.last {
            let secs = (t - lt).as_secs_f64();
            if secs > 0.0 {
                self.now_cpu = s.cpu_usec.saturating_sub(ls.cpu_usec) as f64 / 1e6 / secs;
            }
        }
        self.first.get_or_insert((t, s));
        self.last = Some((t, s));
        self.memory_sum += s.memory as f64;
        self.memory_count += 1;
        self.memory_peak = self.memory_peak.max(s.memory);
        self.recent.push_back((t, s.cpu_usec));
        // Keep one reading at least BUSY old, to measure from.
        while self.recent.len() > 2 && t - self.recent[1].0 >= BUSY {
            self.recent.pop_front();
        }
        if let Some(&(ot, ou)) = self.recent.front() {
            let span = (t - ot).as_secs_f64();
            if t - ot >= BUSY {
                self.busy = self.busy.max(s.cpu_usec.saturating_sub(ou) as f64 / 1e6 / span);
            }
        }
    }

    /// CPU now (processors busy, over the last few seconds) and memory now.
    pub fn now(&self) -> Option<(f64, u64)> {
        self.last.map(|(_, s)| (self.now_cpu, s.memory))
    }

    /// For the session's record: CPU time (seconds), the average and the
    /// busiest ten seconds (processors busy: 1.0 is one processor all the
    /// time), memory's average and peak (bytes). Empty without two
    /// readings.
    pub fn figures(&self) -> Map<String, Value> {
        let mut m = Map::new();
        let (Some((ft, fs)), Some((lt, ls))) = (self.first, self.last) else { return m };
        let secs = (lt - ft).as_secs_f64();
        if secs <= 0.0 {
            return m;
        }
        let cpu = ls.cpu_usec.saturating_sub(fs.cpu_usec) as f64 / 1e6;
        let round = |v: f64, d: i32| (v * 10f64.powi(d)).round() / 10f64.powi(d);
        m.insert("cpu_seconds".into(), json!(round(cpu, 1)));
        m.insert("cpu_average".into(), json!(round(cpu / secs, 3)));
        // A session shorter than ten seconds: its average.
        m.insert("cpu_busy10".into(), json!(round(if self.busy > 0.0 { self.busy } else { cpu / secs }, 3)));
        m.insert("memory_average".into(), json!((self.memory_sum / self.memory_count as f64) as u64));
        m.insert("memory_peak".into(), json!(self.memory_peak));
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings() {
        assert_eq!(key("usage_usec 1234\nuser_usec 1000\n", "usage_usec"), Some(1234));
        assert_eq!(key("usage_usec_x 5\n", "usage_usec"), None);
        assert_eq!(key("inactive_file 4096\nactive_file 1\n", "inactive_file"), Some(4096));
    }

    #[test]
    fn figures() {
        let mut m = Meter::default();
        assert!(m.figures().is_empty());
        let t = Instant::now();
        let s = |cpu_s: f64, mb: u64| Sample { cpu_usec: (cpu_s * 1e6) as u64, memory: mb << 20 };
        // 60 s: half a processor for 35 s, then 2.5 processors for ten seconds,
        // then idle; 400 MB, 1 GB for a moment.
        let mut cpu = 0.0;
        for i in 0..=12 {
            let busy = if (8..10).contains(&i) { 2.5 } else if i < 8 { 0.5 } else { 0.0 };
            if i > 0 {
                cpu += busy * 5.0;
            }
            m.add_at(t + Duration::from_secs(i * 5), s(cpu, if i == 9 { 1024 } else { 400 }));
        }
        let f = m.figures();
        assert_eq!(f["cpu_seconds"], json!(42.5));
        assert_eq!(f["cpu_average"], json!(0.708));
        assert_eq!(f["cpu_busy10"], json!(2.5));
        assert_eq!(f["memory_peak"], json!(1024u64 << 20));
        assert_eq!(f["memory_average"], json!((((400u64 << 20) * 12 + (1024 << 20)) as f64 / 13.0) as u64));
        assert_eq!(m.now(), Some((0.0, 400 << 20)));
    }
}
