//! CPU time, for what each encoding costs (the connection records).
//!
//! ZRLE, JPEG, raw pictures and Opus are encoded on the agent's own
//! threads: the calling thread's CPU time around the work is exact. H.264
//! is encoded by GStreamer's threads: the source's streaming thread is
//! named after the element ("h264e7:src"), and the threads it starts
//! (x264's, the colour conversion's) inherit the name, so an encoder's
//! threads are the ones whose names start with its source's.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::fs;
use std::time::Duration;

/// This thread's CPU time so far.
pub fn thread() -> Duration {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// The CPU time (ns) of this process's threads whose names start with
/// `prefix`. `seen` keeps each thread's last figure, so threads that have
/// ended still count.
pub fn threads_named(prefix: &str, seen: &mut HashMap<u32, u64>) -> u64 {
    if let Ok(dir) = fs::read_dir("/proc/self/task") {
        for e in dir.flatten() {
            let Some(tid) = e.file_name().to_str().and_then(|t| t.parse::<u32>().ok()) else { continue };
            let p = e.path();
            if !fs::read_to_string(p.join("comm")).is_ok_and(|c| c.starts_with(prefix)) {
                continue;
            }
            if let Some(ns) = fs::read_to_string(p.join("schedstat")).ok().and_then(|s| s.split_whitespace().next()?.parse().ok()).or_else(|| ticks(&p)) {
                let v = seen.entry(tid).or_insert(0);
                *v = (*v).max(ns);
            }
        }
    }
    seen.values().sum()
}

/// A thread's user and system time from its `stat` (ns), where there is
/// no `schedstat`.
fn ticks(task: &std::path::Path) -> Option<u64> {
    let stat = fs::read_to_string(task.join("stat")).ok()?;
    // After the name (which may hold spaces), utime and stime are the
    // 12th and 13th fields.
    let f: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    let t: u64 = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    Some(t * 1_000_000_000 / hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads() {
        let t0 = thread();
        let mut x = 0u64;
        for i in 0..2_000_000u64 {
            x = x.wrapping_mul(31).wrapping_add(i);
        }
        assert!(x != 1 && thread() > t0);
        // A named thread that works, then ends: still counted.
        let h = std::thread::Builder::new()
            .name("cputest7:src".into())
            .spawn(|| {
                let t = std::time::Instant::now();
                let mut x = 0u64;
                while t.elapsed() < Duration::from_millis(50) {
                    x = std::hint::black_box(x.wrapping_add(1));
                }
                std::thread::sleep(Duration::from_millis(200));
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let mut seen = HashMap::new();
        let busy = threads_named("cputest7:", &mut seen);
        assert!(busy >= 30_000_000, "{busy}");
        h.join().unwrap();
        // Ended, and still counted (with what it took while ending).
        assert!(threads_named("cputest7:", &mut seen) >= busy);
        assert_eq!(threads_named("nosuchthread:", &mut HashMap::new()), 0);
    }
}
