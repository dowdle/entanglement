//! Connection records (off unless `connection_records = yes`): who
//! connected, when and for how long, with which viewer, from where, to which
//! desktop, and how it ended; one JSON line per connection and per session
//! in /var/lib/entanglement/connections.jsonl, kept `connection_records_days`
//! days (90 unless set; 0: until deleted).
//!
//! `entanglement-connect` runs as the user, so it cannot write the log: it
//! leaves a note per connection in the user's runtime folder
//! (`entanglement/connections/`), and `entanglement-session` (root, for the
//! whole session) moves finished notes into the log, adding the user's name
//! itself. A user can make up notes, but only about their own sessions.
//!
//! What the viewer says about itself comes in ENTANGLEMENT_CLIENT
//! (`viewer=client;version=0.1.9;system=Fedora Linux 45`), set on the remote
//! command (`env ENTANGLEMENT_CLIENT=... entanglement-connect`): servers
//! older than 0.1.9 ignore it. Web logins also give the browser's address in
//! ENTANGLEMENT_FROM, believed only when SSH says the login came from this
//! computer.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

use crate::{User, now, parse_keys};

pub const DIR: &str = "/var/lib/entanglement";
pub const LOG: &str = "/var/lib/entanglement/connections.jsonl";
const LOCK: &str = "/var/lib/entanglement/connections.lock";
const PRUNED: &str = "/var/lib/entanglement/connections.pruned";

/// What a viewer may say about itself (ENTANGLEMENT_CLIENT), and the
/// names the records give it.
pub const CLIENT_KEYS: [&str; 11] =
    ["viewer", "version", "system", "browser", "os", "screen", "pixel_ratio", "language", "time_zone", "h264", "microphone"];

/// ENTANGLEMENT_CLIENT's fields, only the known ones, with harmless
/// characters and a sensible length.
pub fn parse_client(text: &str) -> BTreeMap<String, String> {
    text.split(';')
        .filter_map(|f| f.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), clean(v)))
        .filter(|(k, v)| CLIENT_KEYS.contains(&k.as_str()) && !v.is_empty())
        .collect()
}

/// A value for the records or the remote command: letters, digits and a
/// few marks, at most 80 characters (no quotes or shell characters).
pub fn clean(v: &str) -> String {
    v.chars()
        .filter(|c| c.is_alphanumeric() || " ._:/+()@,-".contains(*c))
        .take(80)
        .collect::<String>()
        .trim()
        .to_string()
}

/// ENTANGLEMENT_CLIENT's value from fields (cleaned).
pub fn client_value(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(k, v)| (k, clean(v))).filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(";")
}

// ------------------------------------------------------------ notes

/// What the agent counted for a connection (stage 10): numbers, kept in
/// the records under these names.
pub const TRAFFIC_NUMBERS: [&str; 24] = [
    "out_picture",
    "out_sound",
    "out_clipboard",
    "out_files",
    "out_other",
    "in_input",
    "in_microphone",
    "in_clipboard",
    "in_files",
    "in_other",
    "updates",
    "h264_updates",
    "jpeg_updates",
    "cpu_h264_ms",
    "cpu_jpeg_ms",
    "cpu_zrle_ms",
    "cpu_raw_ms",
    "cpu_opus_ms",
    "peak_out",
    "peak_in",
    "peak10_out",
    "seconds",
    "rtt_count",
    "throughput_count",
];

/// The connection's quality (stage 10.3): round trips in ms (lowest,
/// median, 90 %) and the median throughput in kbit/s, with decimals.
pub const QUALITY_NUMBERS: [&str; 4] = ["rtt_min", "rtt_median", "rtt_p90", "throughput"];

/// The agent's counts for entanglement-connect `pid`'s connection.
pub fn traffic_file(user: &User, pid: u32) -> PathBuf {
    user.runtime_dir().join(format!("entanglement/traffic/{pid}"))
}

/// The counts in a traffic file's text: the known numbers, `sizes`
/// (`WxH@PERCENT ...`, at most 20) and `final`.
pub fn parse_traffic(text: &str) -> BTreeMap<String, String> {
    let k = parse_keys(text);
    let mut t: BTreeMap<String, String> =
        TRAFFIC_NUMBERS.iter().filter_map(|n| Some((n.to_string(), k.get(*n)?.trim().parse::<u64>().ok()?.to_string()))).collect();
    for n in QUALITY_NUMBERS {
        if let Some(v) = k.get(n).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0 && *v < 1e9) {
            t.insert(n.to_string(), format!("{}", (v * 10.0).round() / 10.0));
        }
    }
    if let Some(sizes) = k.get("sizes") {
        let ok = |s: &&str| s.len() <= 16 && s.chars().all(|c| c.is_ascii_digit() || c == 'x' || c == '@');
        let sizes: Vec<&str> = sizes.split_whitespace().filter(ok).take(20).collect();
        if !sizes.is_empty() {
            t.insert("sizes".into(), sizes.join(" "));
        }
    }
    if k.get("final").is_some_and(|v| v == "yes") {
        t.insert("final".into(), "yes".into());
    }
    t
}

pub fn notes_dir(user: &User) -> PathBuf {
    user.runtime_dir().join("entanglement/connections")
}

/// Asked by `entanglement-connect --end`: the session's end is the user's.
pub fn end_requested_file(user: &User) -> PathBuf {
    user.runtime_dir().join("entanglement/end-requested")
}

/// One connection's note, written by `entanglement-connect` (`key = value`
/// lines; the viewer's own fields as `client.KEY`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub pid: u32,
    pub started: u64,
    /// 0 while the connection lasts.
    pub ended: u64,
    pub from: String,
    pub desktop: String,
    pub new_session: bool,
    pub size_start: String,
    pub scale_start: String,
    pub size_end: String,
    pub scale_end: String,
    /// disconnected, session (the session's side closed), or error: WHY
    pub ended_by: String,
    pub client: BTreeMap<String, String>,
    /// What the agent counted (see `parse_traffic`).
    pub traffic: BTreeMap<String, String>,
}

impl Note {
    pub fn to_text(&self) -> String {
        let mut t = format!(
            "pid = {}\nstarted = {}\nended = {}\nfrom = {}\ndesktop = {}\nnew_session = {}\nsize_start = {}\nscale_start = {}\nsize_end = {}\nscale_end = {}\nended_by = {}\n",
            self.pid,
            self.started,
            self.ended,
            clean(&self.from),
            clean(&self.desktop),
            self.new_session,
            clean(&self.size_start),
            clean(&self.scale_start),
            clean(&self.size_end),
            clean(&self.scale_end),
            clean(&self.ended_by)
        );
        for (k, v) in &self.client {
            t.push_str(&format!("client.{k} = {}\n", clean(v)));
        }
        for (k, v) in &self.traffic {
            t.push_str(&format!("traffic.{k} = {v}\n"));
        }
        t
    }

    pub fn parse(text: &str) -> Note {
        let k = parse_keys(text);
        let get = |n: &str| k.get(n).map(|v| clean(v)).unwrap_or_default();
        Note {
            pid: get("pid").parse().unwrap_or(0),
            started: get("started").parse().unwrap_or(0),
            ended: get("ended").parse().unwrap_or(0),
            from: get("from"),
            desktop: get("desktop"),
            new_session: get("new_session") == "true",
            size_start: get("size_start"),
            scale_start: get("scale_start"),
            size_end: get("size_end"),
            scale_end: get("scale_end"),
            ended_by: get("ended_by"),
            client: k
                .iter()
                .filter_map(|(key, v)| Some((key.strip_prefix("client.")?.to_string(), clean(v))))
                .filter(|(key, v)| CLIENT_KEYS.contains(&key.as_str()) && !v.is_empty())
                .collect(),
            traffic: parse_traffic(
                &k.iter().filter_map(|(key, v)| Some(format!("{} = {v}\n", key.strip_prefix("traffic.")?))).collect::<String>(),
            ),
        }
    }

    /// The note's file in the user's runtime folder.
    pub fn path(&self, user: &User) -> PathBuf {
        notes_dir(user).join(format!("{}-{}", self.started, self.pid))
    }

    /// Writes it (as the user), atomically.
    pub fn write(&self, user: &User) -> Result<()> {
        let dir = notes_dir(user);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let path = self.path(user);
        let tmp = path.with_extension("new");
        fs::write(&tmp, self.to_text())?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    /// The JSON record: the note, the user and the session, with the end
    /// filled in when the note has none (`ended`, `ended_by`).
    pub fn record(&self, user: &str, session: &str, ended: u64, ended_by: &str) -> Value {
        let (ended, ended_by) = if self.ended > 0 { (self.ended, self.ended_by.as_str()) } else { (ended, ended_by) };
        let viewer = match self.client.get("viewer").map(String::as_str) {
            Some("client") => "client",
            Some("web") => "web",
            _ => "vnc",
        };
        let mut r = Map::new();
        r.insert("type".into(), json!("connection"));
        r.insert("user".into(), json!(user));
        r.insert("session".into(), json!(session));
        r.insert("started".into(), json!(self.started));
        r.insert("ended".into(), json!(ended));
        r.insert("seconds".into(), json!(ended.saturating_sub(self.started)));
        r.insert("viewer".into(), json!(viewer));
        r.insert("from".into(), json!(self.from));
        r.insert("desktop".into(), json!(self.desktop));
        r.insert("new_session".into(), json!(self.new_session));
        for (k, v) in [("size_start", &self.size_start), ("scale_start", &self.scale_start), ("size_end", &self.size_end), ("scale_end", &self.scale_end)] {
            if !v.is_empty() {
                r.insert(k.into(), json!(v));
            }
        }
        r.insert("ended_by".into(), json!(ended_by));
        for (k, v) in &self.client {
            if k != "viewer" {
                r.insert(format!("client_{k}"), json!(v));
            }
        }
        // What the connection used: the agent's seconds are its own
        // (from the handshake), so they are not kept.
        for (k, v) in &self.traffic {
            match k.as_str() {
                "sizes" => {
                    r.insert("sizes".into(), json!(v.split(' ').collect::<Vec<_>>()));
                }
                "final" | "seconds" => {}
                _ if QUALITY_NUMBERS.contains(&k.as_str()) => {
                    r.insert(k.clone(), json!(v.parse::<f64>().unwrap_or(0.0)));
                }
                _ => {
                    r.insert(k.clone(), json!(v.parse::<u64>().unwrap_or(0)));
                }
            }
        }
        Value::Object(r)
    }
}

/// The session's size and scale now, from the agent's note.
pub fn size_and_scale(user: &User) -> (String, String) {
    let k = parse_keys(&fs::read_to_string(user.viewers_file()).unwrap_or_default());
    (k.get("size").cloned().unwrap_or_default(), k.get("scale").cloned().unwrap_or_default())
}

// ------------------------------------------------------------ the log

/// A session's record.
/// A session's record; `usage`: its CPU and memory figures (see
/// `resources::Meter::figures`).
pub fn session_record(user: &str, session: &str, desktop: &str, started: u64, ended: u64, ended_by: &str, usage: serde_json::Map<String, Value>) -> Value {
    let mut r = json!({
        "type": "session", "user": user, "session": session, "desktop": desktop,
        "started": started, "ended": ended, "seconds": ended.saturating_sub(started), "ended_by": ended_by,
    });
    r.as_object_mut().unwrap().extend(usage);
    r
}

/// Holds the log's lock (an flock on its own file) while alive.
struct Lock {
    _file: fs::File,
}

impl Lock {
    fn take() -> Result<Lock> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(DIR).with_context(|| format!("cannot create {DIR}"))?;
        let f = fs::OpenOptions::new().create(true).append(true).mode(0o600).open(LOCK).with_context(|| format!("cannot open {LOCK}"))?;
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
            anyhow::bail!("cannot lock {LOCK}: {}", std::io::Error::last_os_error());
        }
        Ok(Lock { _file: f })
    }
}

/// Adds records to the log (and drops those older than `days` days, once a
/// day; 0: never).
pub fn append(records: &[Value], days: u64) -> Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    let _lock = Lock::take()?;
    let mut text = String::new();
    for r in records {
        text.push_str(&r.to_string());
        text.push('\n');
    }
    let mut f = fs::OpenOptions::new().create(true).append(true).mode(0o600).open(LOG).with_context(|| format!("cannot open {LOG}"))?;
    f.write_all(text.as_bytes())?;
    drop(f);
    let pruned_long_ago = fs::metadata(PRUNED).and_then(|m| m.modified()).map(|t| t.elapsed().unwrap_or_default().as_secs() > 86400).unwrap_or(true);
    if days > 0 && pruned_long_ago {
        prune(Path::new(LOG), now().saturating_sub(days * 86400))?;
        fs::write(PRUNED, "")?;
    }
    Ok(())
}

/// Keeps the records that ended at or after `cutoff` (and lines that are
/// not records, so nothing unknown is lost).
fn prune(log: &Path, cutoff: u64) -> Result<()> {
    let text = fs::read_to_string(log)?;
    let kept: String = text
        .lines()
        .filter(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| v["ended"].as_u64()).is_none_or(|e| e >= cutoff))
        .map(|l| format!("{l}\n"))
        .collect();
    if kept.len() != text.len() {
        let tmp = log.with_extension("new");
        fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&tmp)?.write_all(kept.as_bytes())?;
        fs::rename(tmp, log)?;
    }
    Ok(())
}

/// The log's records (root only), oldest first.
pub fn read_log() -> Result<Vec<Value>> {
    let text = match fs::read_to_string(LOG) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {LOG}")),
    };
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_fields() {
        let c = parse_client("viewer=client;version=0.1.9;system=Fedora Linux 45 (Workstation Edition);evil=1;os=$(rm -rf /)'");
        assert_eq!(c.get("viewer").map(String::as_str), Some("client"));
        assert_eq!(c.get("system").map(String::as_str), Some("Fedora Linux 45 (Workstation Edition)"));
        assert_eq!(c.get("os").map(String::as_str), Some("(rm -rf /)"));
        assert!(!c.contains_key("evil"));
        assert_eq!(client_value(&[("viewer", "web"), ("browser", "Firefox 140';x"), ("os", "")]), "viewer=web;browser=Firefox 140x");
        assert_eq!(clean(&"x".repeat(100)).len(), 80);
    }

    #[test]
    fn notes_and_records() {
        let mut n = Note {
            pid: 42,
            started: 1000,
            from: "192.0.2.7".into(),
            desktop: "gnome".into(),
            new_session: true,
            size_start: "1920x1080".into(),
            scale_start: "150".into(),
            client: parse_client("viewer=web;browser=Firefox 140;h264=yes"),
            traffic: parse_traffic("out_picture = 123456\nin_input = 99\nbogus = 1\npeak_out = x\nsizes = 1280x800@100 1920x1080@150 rm;-rf\nfinal = yes\nrtt_median = 12.34\nrtt_p90 = NaN\nthroughput = -5\nrtt_count = 7\n"),
            ..Default::default()
        };
        assert_eq!(n.traffic.len(), 6);
        assert_eq!(Note::parse(&n.to_text()), n);
        // Still open: the session's end is used.
        let r = n.record("alice", "c3", 1600, "logged out from the desktop");
        assert_eq!((r["viewer"].as_str(), r["seconds"].as_u64(), r["ended_by"].as_str()), (Some("web"), Some(600), Some("logged out from the desktop")));
        assert_eq!(r["client_browser"], "Firefox 140");
        assert!(r.get("size_end").is_none());
        assert_eq!((r["out_picture"].as_u64(), r["in_input"].as_u64()), (Some(123456), Some(99)));
        assert_eq!(r["sizes"], json!(["1280x800@100", "1920x1080@150"]));
        assert!(r.get("final").is_none() && r.get("peak_out").is_none());
        assert_eq!((r["rtt_median"].as_f64(), r["rtt_count"].as_u64()), (Some(12.3), Some(7)));
        assert!(r.get("rtt_p90").is_none() && r.get("throughput").is_none());
        n.ended = 1300;
        n.ended_by = "disconnected".into();
        let r = n.record("alice", "c3", 1600, "x");
        assert_eq!((r["seconds"].as_u64(), r["ended_by"].as_str()), (Some(300), Some("disconnected")));
        assert_eq!(Note::default().record("bob", "", 5, "x")["viewer"], "vnc");
    }

    #[test]
    fn pruning() {
        let dir = std::env::temp_dir().join(format!("ent-records-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("log");
        fs::write(&log, "{\"ended\":100}\n{\"ended\":200}\nnot json\n{\"ended\":300}\n").unwrap();
        prune(&log, 200).unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap(), "{\"ended\":200}\nnot json\n{\"ended\":300}\n");
        fs::remove_dir_all(dir).unwrap();
    }
}
