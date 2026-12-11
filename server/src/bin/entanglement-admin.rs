//! entanglement-admin: the administrator's view of this server's
//! Entanglement sessions, and a way to end them.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::process::Command;

use anyhow::{Context, Result, bail};
use entanglement_server::{CONFIG_FILE, Config, Desktop, Record, User, current_size, local_time, now, records, unit_name, viewers};
use serde_json::{Value, json};

const USAGE: &str = "\
Usage: entanglement-admin [list]
       entanglement-admin end USER... | end --all
       entanglement-admin config
       entanglement-admin report [USER...]
       entanglement-admin history [--sessions] [OPTIONS]
       entanglement-admin usage [--by user|desktop|viewer] [OPTIONS]
       entanglement-admin bandwidth [--by size|viewer|encoding|user] [OPTIONS]
       entanglement-admin resources [--by desktop|user|encoding] [OPTIONS]

  list         the sessions on this server: who, which desktop, since when,
               whether anyone is connected (run as root to see that), and
               the CPU (processors busy) and memory each user uses now
  end USER     log USER out of their session (applications in it are
               closed; unsaved work is lost)
  end --all    end every session
  config       check the settings file and show the settings in effect
  report       write a troubleshooting report (a text file in this folder)
               with what is needed to find out why something goes wrong:
               the system, packages, settings, sessions and logs, and for
               each USER (by default those with a session and the one
               running sudo) their desktop, PipeWire and logs. Run it as
               root (sudo) to see everything. It has no passwords or keys.
  history      the connections recorded (with --sessions: the sessions):
               when, how long, who, which viewer, from where, which
               desktop, and how each ended. Needs connection_records = yes
               in the settings, and root.
  usage        connections and time per user (or per desktop or viewer)
  bandwidth    the network connections used from the server to the viewer,
               per session size (or per viewer, picture encoding or user):
               the average while connected, the busiest ten seconds (of
               the typical connection, and of the busiest one), the
               busiest second, and the average from the viewer. Recorded
               by servers from 0.1.10 on.
  resources    the CPU and memory sessions used, per desktop (or user):
               the average, the busiest ten seconds of CPU and the peak
               memory (of the typical session, and of the busiest one).
               CPU is in processors: 1.0 is one processor busy all the
               time. --by encoding: the CPU the agent took to encode the
               pictures (H.264, JPEG, ZRLE, raw) and sound (Opus) of
               connections. Recorded by servers from 0.1.12 on.

Options of history, usage, bandwidth and resources:
  --since DAY      from this day: YYYY-MM-DD, or this many days ago (30d;
                   0d is today); default: 30d
  --until DAY      up to the end of this day
  --user USER      only this user's
  --format F       text (default), csv or json";

/// The troubleshooting report's script (also built into the client).
const REPORT: &str = include_str!("../../../data/report.sh");

fn main() {
    if let Err(e) = run() {
        eprintln!("entanglement-admin: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("list") if args.len() <= 1 => list(),
        Some("end") if args.len() > 1 => {
            let users: Vec<String> = if args[1..] == ["--all"] {
                sessions().into_iter().map(|r| r.user).collect()
            } else if args[1..].iter().any(|a| a.starts_with('-')) {
                bail!("unknown option\n\n{USAGE}")
            } else {
                args[1..].to_vec()
            };
            if users.is_empty() {
                println!("There are no sessions.");
            }
            let mut failed = false;
            for u in users {
                if let Err(e) = end(&u) {
                    eprintln!("entanglement-admin: {u}: {e:#}");
                    failed = true;
                }
            }
            if failed {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("config") if args.len() == 1 => config(),
        Some("report") => {
            if args[1..].iter().any(|a| a.starts_with('-')) {
                bail!("unknown option\n\n{USAGE}")
            }
            report(&args[1..])
        }
        Some(cmd @ ("history" | "usage" | "bandwidth" | "resources")) => records_report(cmd, &args[1..]),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

/// The sessions that are running (or starting or ending), by user.
fn sessions() -> Vec<Record> {
    let mut all: Vec<Record> = Record::all().into_iter().filter(Record::alive).collect();
    all.sort_by(|a, b| a.user.cmp(&b.user));
    all
}

fn list() -> Result<()> {
    let all = sessions();
    let max = Config::load().max_sessions;
    if all.is_empty() {
        println!("No sessions (at most {max}).");
        return Ok(());
    }
    let mut rows = vec![["USER", "DESKTOP", "SIZE", "STATE", "STARTED", "CONNECTED", "CPU", "MEMORY"].map(String::from)];
    for r in &all {
        let user = User::by_name(&r.user).ok();
        let connected = match user.as_ref().and_then(viewers) {
            Some((0, since)) => format!("no, since {}", local_time(since)),
            Some((1, _)) => "1 viewer".into(),
            Some((n, _)) => format!("{n} viewers"),
            None if r.state == "running" && unsafe { libc::geteuid() } != 0 => "?".into(),
            None => "-".into(),
        };
        let desktop = Desktop::parse(&r.desktop).map_or(r.desktop.clone(), |d| d.title().to_string());
        // The size now, if the agent has said (only root can read its
        // note); otherwise the size the session started with.
        let size = user.as_ref().and_then(current_size).unwrap_or_else(|| r.size.clone());
        let (cpu, memory) = r.usage.map_or((String::new(), String::new()), |(c, m)| (cpu_text(c), bytes_text(m)));
        rows.push([r.user.clone(), desktop, size, r.state.clone(), local_time(r.started), connected, cpu, memory]);
    }
    let widths: Vec<usize> = (0..8).map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0)).collect();
    for row in rows {
        let line: Vec<String> = row.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect();
        println!("{}", line.join("  ").trim_end());
    }
    println!("{} of at most {max} sessions.", all.len());
    Ok(())
}

/// Runs the report's script with bash; it says where the file went.
fn report(users: &[String]) -> Result<()> {
    let status = Command::new("bash")
        .arg("-c")
        .arg(REPORT)
        .arg("entanglement-admin report")
        .args(users)
        .env("ENT_REPORT_VERSION", env!("CARGO_PKG_VERSION"))
        .env("ENT_REPORT_COMMAND", "entanglement-admin report")
        .status()
        .context("could not run bash")?;
    if !status.success() {
        bail!("the report could not be written ({status})");
    }
    Ok(())
}

fn config() -> Result<()> {
    let c = match std::fs::read_to_string(CONFIG_FILE) {
        Ok(t) => Config::parse(&t).with_context(|| format!("{CONFIG_FILE} has a mistake"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("# There is no {CONFIG_FILE}: the defaults apply.");
            Config::default()
        }
        Err(e) => return Err(e).context(format!("cannot read {CONFIG_FILE}")),
    };
    let path = |p: &Option<std::path::PathBuf>| p.as_ref().map_or("(self-signed)".into(), |p| p.display().to_string());
    println!("max_sessions = {}", c.max_sessions);
    println!("disconnected_timeout = {}", c.disconnected_timeout);
    println!("desktop = {}", c.desktop.name());
    println!("size = {}x{}", c.size.0, c.size.1);
    println!("web_address = {}", c.web_address);
    println!("web_port = {}", c.web_port);
    println!("web_certificate = {}", path(&c.web_certificate));
    println!("web_key = {}", path(&c.web_key));
    println!("ssh_port = {}", c.ssh_port);
    println!("clipboard = {}", c.clipboard);
    println!("folder_sharing = {}", if c.folder_sharing { "yes" } else { "no" });
    println!("connection_records = {}", if c.connection_records { "yes" } else { "no" });
    println!("connection_records_days = {}", c.connection_records_days);
    Ok(())
}

fn end(user: &str) -> Result<()> {
    if !user.chars().all(|c| c.is_alphanumeric() || "._-@".contains(c)) {
        bail!("not a user name");
    }
    if !Record::read(user).is_some_and(|r| r.alive()) {
        bail!("has no session");
    }
    if unsafe { libc::geteuid() } != 0 && User::current().is_ok_and(|me| me.name != user) {
        bail!("only root can end other users' sessions (try sudo)");
    }
    let out = Command::new("systemctl").args(["stop", &unit_name(user)]).output().context("could not run systemctl")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    println!("Ended {user}'s session.");
    Ok(())
}

// ------------------------------------------------------------ connection records

/// What `history` and `usage` show.
#[derive(Debug, PartialEq)]
struct Query {
    since: u64,
    until: u64,
    user: Option<String>,
    format: String,
    sessions: bool,
    by: String,
}

/// Local midnight at the start of the day `days` after `y-m-d` (mktime
/// normalises the day, so `days` may be negative).
fn midnight(y: i32, m: i32, d: i32, days: i32) -> u64 {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_isdst) = (y - 1900, m - 1, d + days, -1);
    unsafe { libc::mktime(&mut tm) }.max(0) as u64
}

/// A day: `YYYY-MM-DD`, or `Nd`, N days before today (`0d`: today).
/// Its start (local midnight), or with `end` the start of the next day.
fn parse_when(s: &str, now: u64, end: bool) -> Result<u64> {
    let next = i32::from(end);
    if let Some(n) = s.strip_suffix('d').and_then(|n| n.parse::<i32>().ok()).filter(|n| (0..=36500).contains(n)) {
        let t = now as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&t, &mut tm) };
        return Ok(midnight(tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, next - n));
    }
    let bad = || format!("{s} is not a day: give YYYY-MM-DD, or a number of days ago like 30d (0d: today)");
    let parts: Vec<i32> = s.split('-').map(|p| p.parse().ok()).collect::<Option<_>>().with_context(bad)?;
    let [y, m, d] = parts[..] else { bail!(bad()) };
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) || local_time(midnight(y, m, d, 0))[..10] != *s {
        bail!(bad());
    }
    Ok(midnight(y, m, d, next))
}

fn parse_query(cmd: &str, args: &[String], today_now: u64) -> Result<Query> {
    let by = match cmd {
        "bandwidth" => "size",
        "resources" => "desktop",
        _ => "user",
    };
    let mut q = Query { since: parse_when("30d", today_now, false)?, until: u64::MAX, user: None, format: "text".into(), sessions: false, by: by.into() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().with_context(|| format!("{name} needs a value"));
        match a.as_str() {
            "--since" => q.since = parse_when(&value("--since")?, today_now, false)?,
            "--until" => q.until = parse_when(&value("--until")?, today_now, true)?,
            "--user" => q.user = Some(value("--user")?),
            "--format" => {
                q.format = value("--format")?;
                if !["text", "csv", "json"].contains(&q.format.as_str()) {
                    bail!("--format is text, csv or json");
                }
            }
            "--sessions" if cmd == "history" => q.sessions = true,
            "--by" if cmd == "usage" => {
                q.by = value("--by")?;
                if !["user", "desktop", "viewer"].contains(&q.by.as_str()) {
                    bail!("--by is user, desktop or viewer");
                }
            }
            "--by" if cmd == "resources" => {
                q.by = value("--by")?;
                if !["desktop", "user", "encoding"].contains(&q.by.as_str()) {
                    bail!("--by is desktop, user or encoding");
                }
            }
            "--by" if cmd == "bandwidth" => {
                q.by = value("--by")?;
                if !["size", "viewer", "encoding", "user"].contains(&q.by.as_str()) {
                    bail!("--by is size, viewer, encoding or user");
                }
            }
            _ => bail!("unknown option {a}\n\n{USAGE}"),
        }
    }
    // Sessions use the CPU and memory, not connections.
    // (Their encoding: per connection.)
    q.sessions |= cmd == "resources" && q.by != "encoding";
    Ok(q)
}

/// The records `q` asks for: connections (or sessions) that overlap its
/// period, of its user.
fn select<'a>(all: &'a [Value], q: &Query) -> Vec<&'a Value> {
    let kind = if q.sessions { "session" } else { "connection" };
    all.iter()
        .filter(|r| r["type"] == kind)
        .filter(|r| r["ended"].as_u64().unwrap_or(0) >= q.since && r["started"].as_u64().unwrap_or(0) < q.until)
        .filter(|r| q.user.as_deref().is_none_or(|u| r["user"] == u))
        .collect()
}

fn duration(seconds: u64) -> String {
    match seconds {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// How a connection's viewer is shown: "client 0.1.9", "web (Firefox 140)",
/// "VNC viewer".
fn viewer_text(r: &Value) -> String {
    let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
    match r["viewer"].as_str() {
        Some("client") => format!("client {}", s("client_version")).trim().to_string(),
        Some("web") if !s("client_browser").is_empty() => format!("web ({})", s("client_browser")),
        Some("web") => "web".into(),
        _ => "VNC viewer".into(),
    }
}

/// `history` as rows: a header, then one row per record.
fn history_rows(rows: &[&Value], sessions: bool) -> Vec<Vec<String>> {
    let s = |r: &Value, k: &str| match &r[k] {
        Value::String(v) => v.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let mut out = Vec::new();
    if sessions {
        out.push(["started", "duration", "user", "desktop", "CPU (average)", "CPU (busiest)", "memory (average)", "memory (peak)", "ended by"].map(String::from).to_vec());
        for r in rows {
            let num = |k: &str, f: fn(f64) -> String| r[k].as_f64().map_or(String::new(), f);
            out.push(vec![
                local_time(r["started"].as_u64().unwrap_or(0)),
                duration(r["seconds"].as_u64().unwrap_or(0)),
                s(r, "user"),
                s(r, "desktop"),
                num("cpu_average", cpu_text),
                num("cpu_busy10", cpu_text),
                num("memory_average", |m| bytes_text(m as u64)),
                num("memory_peak", |m| bytes_text(m as u64)),
                s(r, "ended_by"),
            ]);
        }
    } else {
        out.push(["started", "duration", "user", "viewer", "from", "desktop", "session", "size", "data", "ended by"].map(String::from).to_vec());
        for r in rows {
            let size = match (s(r, "size_end"), s(r, "scale_end")) {
                (sz, sc) if !sz.is_empty() && !sc.is_empty() => format!("{sz} at {sc} %"),
                (sz, _) => sz,
            };
            out.push(vec![
                local_time(r["started"].as_u64().unwrap_or(0)),
                duration(r["seconds"].as_u64().unwrap_or(0)),
                s(r, "user"),
                viewer_text(r),
                s(r, "from"),
                s(r, "desktop"),
                if r["new_session"] == true { "new".into() } else { "rejoined".into() },
                size,
                if r.get("out_picture").is_some() { bytes_text(total(r, "out_") + total(r, "in_")) } else { String::new() },
                s(r, "ended_by"),
            ]);
        }
    }
    out
}

/// `usage`: per user, desktop or viewer: connections, total and average
/// time, the last connection.
fn usage_rows(rows: &[&Value], by: &str) -> Vec<Vec<String>> {
    let mut groups: std::collections::BTreeMap<String, (u64, u64, u64)> = Default::default();
    for r in rows {
        let g = groups.entry(usage_key(r, by)).or_default();
        g.0 += 1;
        g.1 += r["seconds"].as_u64().unwrap_or(0);
        g.2 = g.2.max(r["started"].as_u64().unwrap_or(0));
    }
    let mut out = vec![vec![by.to_string(), "connections".into(), "total time".into(), "average".into(), "last".into()]];
    for (k, (n, total, last)) in groups {
        out.push(vec![k, n.to_string(), duration(total), duration(total / n.max(1)), local_time(last)]);
    }
    out
}

fn print_rows(rows: &[Vec<String>], format: &str) {
    match format {
        "csv" => {
            for r in rows {
                let cells: Vec<String> =
                    r.iter().map(|c| if c.contains([',', '"', '\n']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c.clone() }).collect();
                println!("{}", cells.join(","));
            }
        }
        _ => {
            let widths: Vec<usize> = (0..rows[0].len()).map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0)).collect();
            for (n, r) in rows.iter().enumerate() {
                let line: Vec<String> = r.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}")).collect();
                println!("{}", line.join("  ").trim_end());
                if n == 0 {
                    println!("{}", widths.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("  "));
                }
            }
        }
    }
}

fn records_report(cmd: &str, args: &[String]) -> Result<()> {
    let q = parse_query(cmd, args, now())?;
    let cfg = Config::load();
    let all = match records::read_log() {
        Ok(a) => a,
        Err(e) if unsafe { libc::geteuid() } != 0 => bail!("{e:#} (run it as root: sudo entanglement-admin {cmd})"),
        Err(e) => return Err(e),
    };
    if all.is_empty() && !cfg.connection_records {
        println!("Connection records are off. To keep them, set connection_records = yes in {CONFIG_FILE}");
        println!("(see entanglement.conf(5); the User's Guide says what is recorded).");
        return Ok(());
    }
    let rows = select(&all, &q);
    if q.format == "json" {
        let out: Value = if cmd == "bandwidth" {
            json!(bandwidth_groups(&rows, &q.by).into_iter().map(|(k, g)| json!({q.by.as_str(): k, "connections": g.connections,
                "seconds": g.seconds, "bytes_out": g.bytes_out, "bytes_in": g.bytes_in, "peak_out": g.peak_out, "peak_in": g.peak_in,
                "typical_busy_out": g.typical_busy_out(), "most_busy_out": g.most_busy_out(),
                "round_trip_ms": median(&g.rtts), "throughput_kbit": median(&g.throughputs)})).collect::<Vec<_>>())
        } else if cmd == "resources" && q.by == "encoding" {
            json!(encoding_groups(&rows).into_iter().map(|g| json!({"encoding": g.name, "connections": g.connections,
                "seconds": g.seconds, "cpu_seconds": g.cpu_ms as f64 / 1000.0,
                "cpu_average": (g.seconds > 0).then(|| g.cpu_ms as f64 / 1000.0 / g.seconds as f64),
                "ms_per_picture": g.per_picture()})).collect::<Vec<_>>())
        } else if cmd == "resources" {
            json!(resource_groups(&rows, &q.by).into_iter().map(|(k, g)| json!({q.by.as_str(): k, "sessions": g.sessions,
                "seconds": g.seconds, "cpu_average": g.cpu_average(), "cpu_busy_typical": median(&g.busy),
                "cpu_busy_most": g.busy.iter().copied().reduce(f64::max), "memory_average": g.memory_average(),
                "memory_peak_typical": median(&g.peaks), "memory_peak_most": g.peaks.iter().copied().reduce(f64::max)})).collect::<Vec<_>>())
        } else if cmd == "usage" {
            let table = usage_rows(&rows, &q.by);
            json!(table[1..].iter().map(|r| json!({q.by.as_str(): r[0], "connections": r[1].parse::<u64>().unwrap_or(0),
                "seconds": rows.iter().filter(|x| usage_key(x, &q.by) == r[0]).map(|x| x["seconds"].as_u64().unwrap_or(0)).sum::<u64>()})).collect::<Vec<_>>())
        } else {
            json!(rows)
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if rows.is_empty() && q.format == "text" {
        println!("No {} recorded in that period.", if q.sessions { "sessions" } else { "connections" });
        if !cfg.connection_records {
            println!("(Connection records are off now: connection_records = no.)");
        }
        return Ok(());
    }
    let table = match cmd {
        "usage" => usage_rows(&rows, &q.by),
        "resources" => {
            let t = if q.by == "encoding" { encoding_rows(&rows) } else { resource_rows(&rows, &q.by) };
            if t.len() == 1 && q.format == "text" {
                println!("None of these {} has CPU figures: they are recorded by servers from 0.1.12 on.", if q.by == "encoding" { "connections" } else { "sessions" });
                return Ok(());
            }
            t
        }
        "bandwidth" => {
            let t = bandwidth_rows(&rows, &q.by);
            if t.len() == 1 && q.format == "text" {
                println!("None of these connections has bandwidth figures: they are recorded by servers from 0.1.10 on.");
                return Ok(());
            }
            t
        }
        _ => history_rows(&rows, q.sessions),
    };
    print_rows(&table, &q.format);
    Ok(())
}

/// The sum of a record's numbers whose names start with `prefix`
/// (`out_`, `in_`).
fn total(r: &Value, prefix: &str) -> u64 {
    r.as_object().map_or(0, |o| o.iter().filter(|(k, _)| k.starts_with(prefix)).filter_map(|(_, v)| v.as_u64()).sum())
}

fn bytes_text(b: u64) -> String {
    match b {
        b if b < 1000 => format!("{b} B"),
        b if b < 1_000_000 => format!("{:.0} kB", b as f64 / 1e3),
        b if b < 1_000_000_000 => format!("{:.1} MB", b as f64 / 1e6),
        b => format!("{:.2} GB", b as f64 / 1e9),
    }
}

/// Bytes per second as a network rate.
fn rate_text(bytes_per_second: f64) -> String {
    let bits = bytes_per_second * 8.0;
    match bits {
        b if b < 10e3 => format!("{:.1} kbit/s", b / 1e3),
        b if b < 1e6 => format!("{:.0} kbit/s", b / 1e3),
        b => format!("{:.1} Mbit/s", b / 1e6),
    }
}

#[derive(Default)]
struct Group {
    connections: u64,
    seconds: u64,
    bytes_out: u64,
    bytes_in: u64,
    peak_out: u64,
    peak_in: u64,
    /// The busiest ten seconds out (bytes in them), each connection's.
    busy_out: Vec<u64>,
    /// Each connection's median round trip (ms) and throughput (kbit/s),
    /// where measured (servers from 0.1.11 on).
    rtts: Vec<f64>,
    throughputs: Vec<f64>,
}

/// The middle value (the lower one of two).
fn median(v: &[f64]) -> Option<f64> {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(v.len().checked_sub(1)? / 2).copied()
}

impl Group {
    /// The middle connection's busiest ten seconds (bytes per second):
    /// what a connection typically needs when busy.
    fn typical_busy_out(&self) -> u64 {
        let mut p = self.busy_out.clone();
        p.sort_unstable();
        p.get(p.len().saturating_sub(1) / 2).copied().unwrap_or(0) / 10
    }

    /// The busiest ten seconds of any connection (bytes per second).
    fn most_busy_out(&self) -> u64 {
        self.busy_out.iter().max().copied().unwrap_or(0) / 10
    }
}

/// Connections with bandwidth figures, grouped.
fn bandwidth_groups(rows: &[&Value], by: &str) -> std::collections::BTreeMap<String, Group> {
    let mut groups: std::collections::BTreeMap<String, Group> = Default::default();
    for r in rows.iter().filter(|r| r.get("out_picture").is_some()) {
        let key = match by {
            "size" => {
                let size = r["size_end"].as_str().unwrap_or("?");
                match r["scale_end"].as_str() {
                    Some(sc) if sc != "100" => format!("{size} at {sc} %"),
                    _ => size.to_string(),
                }
            }
            "encoding" => {
                let n = |k: &str| r[k].as_u64().unwrap_or(0);
                if n("h264_updates") > 0 { "H.264" } else if n("jpeg_updates") > 0 { "JPEG" } else { "ZRLE" }.to_string()
            }
            k => usage_key(r, k),
        };
        let g = groups.entry(key).or_default();
        let peak = r["peak_out"].as_u64().unwrap_or(0);
        // Records from before peak10_out: the busiest second instead.
        let busy = r["peak10_out"].as_u64().unwrap_or(peak * 10);
        g.connections += 1;
        g.seconds += r["seconds"].as_u64().unwrap_or(0);
        g.bytes_out += total(r, "out_");
        g.bytes_in += total(r, "in_");
        g.peak_out = g.peak_out.max(peak);
        g.peak_in = g.peak_in.max(r["peak_in"].as_u64().unwrap_or(0));
        g.busy_out.push(busy);
        g.rtts.extend(r["rtt_median"].as_f64());
        g.throughputs.extend(r["throughput"].as_f64());
    }
    groups
}

fn bandwidth_rows(rows: &[&Value], by: &str) -> Vec<Vec<String>> {
    let mut out = vec![[by, "connections", "time", "average", "busy (typical)", "busy (most)", "peak", "in (average)", "round trip", "throughput"].map(String::from).to_vec()];
    for (k, g) in bandwidth_groups(rows, by) {
        let secs = g.seconds.max(1) as f64;
        out.push(vec![
            k,
            g.connections.to_string(),
            duration(g.seconds),
            rate_text(g.bytes_out as f64 / secs),
            rate_text(g.typical_busy_out() as f64),
            rate_text(g.most_busy_out() as f64),
            rate_text(g.peak_out as f64),
            rate_text(g.bytes_in as f64 / secs),
            median(&g.rtts).map_or("—".into(), |m| if m < 10.0 { format!("{m:.1} ms") } else { format!("{m:.0} ms") }),
            median(&g.throughputs).map_or("—".into(), |t| rate_text(t * 1000.0 / 8.0)),
        ]);
    }
    out
}

/// Processors busy, as shown: "0.42".
fn cpu_text(c: f64) -> String {
    if c < 10.0 { format!("{c:.2}") } else { format!("{c:.1}") }
}

/// Sessions' CPU and memory, for `resources`.
#[derive(Default)]
struct ResourceGroup {
    sessions: u64,
    seconds: u64,
    cpu_seconds: f64,
    /// Measured seconds, and memory × seconds, for the averages.
    measured: f64,
    memory_seconds: f64,
    busy: Vec<f64>,
    peaks: Vec<f64>,
}

impl ResourceGroup {
    /// Processors busy on average, over all the sessions' time.
    fn cpu_average(&self) -> Option<f64> {
        (self.measured > 0.0).then(|| self.cpu_seconds / self.measured)
    }

    fn memory_average(&self) -> Option<f64> {
        (self.measured > 0.0).then(|| self.memory_seconds / self.measured)
    }
}

/// Sessions with CPU and memory figures, grouped.
fn resource_groups(rows: &[&Value], by: &str) -> std::collections::BTreeMap<String, ResourceGroup> {
    let mut groups: std::collections::BTreeMap<String, ResourceGroup> = Default::default();
    for r in rows.iter().filter(|r| r.get("cpu_seconds").is_some()) {
        let key = match by {
            "desktop" => {
                let d = r["desktop"].as_str().unwrap_or("");
                Desktop::parse(d).map_or(d.to_string(), |d| d.title().to_string())
            }
            k => usage_key(r, k),
        };
        let g = groups.entry(key).or_default();
        let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
        let secs = r["seconds"].as_u64().unwrap_or(0);
        g.sessions += 1;
        g.seconds += secs;
        g.cpu_seconds += f("cpu_seconds");
        // The CPU time is over the measured time, about the session's.
        let measured = if f("cpu_average") > 0.0 { f("cpu_seconds") / f("cpu_average") } else { secs as f64 };
        g.measured += measured;
        g.memory_seconds += f("memory_average") * measured;
        g.busy.push(f("cpu_busy10"));
        g.peaks.push(f("memory_peak"));
    }
    groups
}

fn resource_rows(rows: &[&Value], by: &str) -> Vec<Vec<String>> {
    let mut out = vec![[by, "sessions", "time", "CPU (average)", "CPU busy (typical)", "CPU busy (most)", "memory (average)", "memory peak (typical)", "memory peak (most)"].map(String::from).to_vec()];
    let or_dash = |v: Option<f64>, f: fn(f64) -> String| v.map_or("—".into(), f);
    let mem = |m: f64| bytes_text(m as u64);
    for (k, g) in resource_groups(rows, by) {
        out.push(vec![
            k,
            g.sessions.to_string(),
            duration(g.seconds),
            or_dash(g.cpu_average(), cpu_text),
            or_dash(median(&g.busy), cpu_text),
            or_dash(g.busy.iter().copied().reduce(f64::max), cpu_text),
            or_dash(g.memory_average(), mem),
            or_dash(median(&g.peaks), mem),
            or_dash(g.peaks.iter().copied().reduce(f64::max), mem),
        ]);
    }
    out
}

/// One encoding's CPU over connections, for `resources --by encoding`.
struct EncodingGroup {
    name: &'static str,
    connections: u64,
    seconds: u64,
    cpu_ms: u64,
    /// Pictures sent with it (None: sound).
    pictures: Option<u64>,
}

impl EncodingGroup {
    fn per_picture(&self) -> Option<f64> {
        self.pictures.filter(|p| *p > 0).map(|p| self.cpu_ms as f64 / p as f64)
    }
}

/// The encodings' CPU (those used at all), from connections that recorded it.
fn encoding_groups(rows: &[&Value]) -> Vec<EncodingGroup> {
    fn n(r: &Value, k: &str) -> u64 {
        r[k].as_u64().unwrap_or(0)
    }
    // ZRLE and raw pictures: the rest (a viewer takes one or the other).
    fn lossless(r: &Value) -> u64 {
        n(r, "updates").saturating_sub(n(r, "h264_updates") + n(r, "jpeg_updates"))
    }
    // Name, its CPU's key, and how many pictures (None: sound).
    type Kind = (&'static str, &'static str, Option<fn(&Value) -> u64>);
    let kinds: [Kind; 5] = [
        ("H.264", "cpu_h264_ms", Some(|r| n(r, "h264_updates"))),
        ("JPEG", "cpu_jpeg_ms", Some(|r| n(r, "jpeg_updates"))),
        ("ZRLE", "cpu_zrle_ms", Some(lossless)),
        ("raw", "cpu_raw_ms", Some(lossless)),
        ("Opus (sound)", "cpu_opus_ms", None),
    ];
    kinds
        .into_iter()
        .filter_map(|(name, key, pictures)| {
            let used: Vec<&&Value> = rows.iter().filter(|r| n(r, key) > 0).collect();
            (!used.is_empty()).then(|| EncodingGroup {
                name,
                connections: used.len() as u64,
                seconds: used.iter().map(|r| n(r, "seconds")).sum(),
                cpu_ms: used.iter().map(|r| n(r, key)).sum(),
                pictures: pictures.map(|f| used.iter().map(|r| f(r)).sum()),
            })
        })
        .collect()
}

fn encoding_rows(rows: &[&Value]) -> Vec<Vec<String>> {
    let mut out = vec![["encoding", "connections", "time", "CPU time", "CPU (average while connected)", "CPU per picture"].map(String::from).to_vec()];
    for g in encoding_groups(rows) {
        out.push(vec![
            g.name.to_string(),
            g.connections.to_string(),
            duration(g.seconds),
            format!("{:.1} s", g.cpu_ms as f64 / 1000.0),
            cpu_text(g.cpu_ms as f64 / 1000.0 / g.seconds.max(1) as f64),
            g.per_picture().map_or("—".into(), |ms| if ms < 10.0 { format!("{ms:.2} ms") } else { format!("{ms:.0} ms") }),
        ]);
    }
    out
}

fn usage_key(r: &Value, by: &str) -> String {
    match by {
        "viewer" => r["viewer"].as_str().map(|v| if v == "vnc" { "VNC viewer" } else { v }).unwrap_or("").to_string(),
        k => r[k].as_str().unwrap_or("").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(user: &str, started: u64, seconds: u64, viewer: &str, desktop: &str) -> Value {
        json!({"type": "connection", "user": user, "started": started, "ended": started + seconds, "seconds": seconds,
               "viewer": viewer, "desktop": desktop, "from": "192.0.2.1", "new_session": true, "ended_by": "disconnected",
               "client_version": "0.1.9", "client_browser": "Firefox 140"})
    }

    #[test]
    fn queries() {
        let now = parse_when("2026-12-08", 0, false).unwrap() + 15 * 3600;
        let today = parse_when("0d", now, false).unwrap();
        assert_eq!(today, parse_when("2026-12-08", now, false).unwrap());
        assert_eq!(parse_when("0d", now, true).unwrap(), parse_when("2026-12-09", now, false).unwrap());
        let q = parse_query("history", &[], now).unwrap();
        assert_eq!((q.since, q.until, q.format.as_str(), q.sessions), (parse_when("2026-11-08", now, false).unwrap(), u64::MAX, "text", false));
        let q = parse_query("usage", &["--since".into(), "7d".into(), "--by".into(), "desktop".into(), "--format".into(), "csv".into()], now).unwrap();
        assert_eq!((q.since, q.by.as_str(), q.format.as_str()), (parse_when("2026-12-01", now, false).unwrap(), "desktop", "csv"));
        assert!(parse_query("history", &["--by".into(), "user".into()], now).is_err());
        assert!(parse_query("usage", &["--format".into(), "xml".into()], now).is_err());
        assert!(parse_query("history", &["--since".into(), "2026-13-01".into()], now).is_err());
        for bad in ["2026-02-30", "2026-1-5", "x", "-1d", "2026-12"] {
            assert!(parse_when(bad, now, false).is_err(), "{bad}");
        }
        let day = parse_when("2026-12-08", now, false).unwrap();
        assert_eq!(parse_when("2026-12-08", now, true).unwrap(), day + 86400);
    }

    #[test]
    fn reports() {
        let all = vec![
            conn("alice", 1000, 600, "client", "gnome"),
            conn("bob", 2000, 30, "web", "plasma"),
            conn("alice", 5000, 7200, "vnc", "gnome"),
            json!({"type": "session", "user": "alice", "started": 900, "ended": 9000, "seconds": 8100, "desktop": "gnome", "ended_by": "logged out from the desktop"}),
        ];
        let q = Query { since: 0, until: u64::MAX, user: None, format: "text".into(), sessions: false, by: "user".into() };
        assert_eq!(select(&all, &q).len(), 3);
        assert_eq!(select(&all, &Query { user: Some("bob".into()), ..q }).len(), 1);
        let q = Query { since: 1700, until: 4000, user: None, format: "text".into(), sessions: false, by: "user".into() };
        // alice's first (ended 1600) is before; her second starts after.
        assert_eq!(select(&all, &q).iter().map(|r| r["user"].as_str().unwrap()).collect::<Vec<_>>(), ["bob"]);
        let q = Query { since: 0, until: u64::MAX, user: None, format: "text".into(), sessions: true, by: "user".into() };
        let rows = history_rows(&select(&all, &q), true);
        assert_eq!(rows[1][1], "2 h 15 min");

        let q = Query { since: 0, until: u64::MAX, user: None, format: "text".into(), sessions: false, by: "user".into() };
        let sel = select(&all, &q);
        let h = history_rows(&sel, false);
        assert_eq!([h[1][3].as_str(), h[2][3].as_str(), h[3][3].as_str()], ["client 0.1.9", "web (Firefox 140)", "VNC viewer"]);
        let u = usage_rows(&sel, "user");
        assert_eq!(u[1][..4], ["alice", "2", "2 h 10 min", "1 h 05 min"].map(String::from));
        let v = usage_rows(&sel, "viewer");
        assert_eq!(v.iter().skip(1).map(|r| r[0].as_str()).collect::<Vec<_>>(), ["VNC viewer", "client", "web"]);
        assert_eq!(duration(59), "59 s");
        // No bandwidth figures yet: blank, and left out of bandwidth.
        assert_eq!(h[1][8], "");
        assert_eq!(bandwidth_rows(&sel, "size").len(), 1);
    }

    #[test]
    fn resources() {
        let sess = |user: &str, desktop: &str, secs: u64, cpu: f64, busy: f64, mem: u64, peak: u64| {
            json!({"type": "session", "user": user, "desktop": desktop, "started": 1000, "ended": 1000 + secs, "seconds": secs,
                   "cpu_seconds": cpu * secs as f64, "cpu_average": cpu, "cpu_busy10": busy, "memory_average": mem, "memory_peak": peak})
        };
        let all = [
            sess("alice", "gnome", 3600, 0.2, 1.5, 800_000_000, 1_200_000_000),
            sess("bob", "gnome", 1200, 0.6, 2.5, 1_000_000_000, 1_500_000_000),
            sess("carol", "plasma", 600, 0.1, 0.8, 600_000_000, 700_000_000),
            // From before 0.1.12: left out.
            json!({"type": "session", "user": "dave", "desktop": "gnome", "started": 1000, "ended": 2000, "seconds": 1000}),
        ];
        let sel: Vec<&Value> = all.iter().collect();
        let t = resource_rows(&sel, "desktop");
        assert_eq!(t.len(), 3);
        // GNOME: (720 + 720) CPU seconds over 4800 s; memory weighted by time.
        assert_eq!(t[1][..], ["GNOME", "2", "1 h 20 min", "0.30", "1.50", "2.50", "850.0 MB", "1.20 GB", "1.50 GB"].map(String::from));
        assert_eq!(t[2][0], "KDE Plasma");
        assert_eq!(resource_rows(&sel, "user").len(), 4);
        let h = history_rows(&sel, true);
        assert_eq!(h[1][4..8], ["0.20", "1.50", "800.0 MB", "1.20 GB"].map(String::from));
        assert_eq!(h[4][4], "");
        let q = parse_query("resources", &["--by".into(), "user".into()], 0).unwrap();
        assert!(q.sessions && q.by == "user");
        assert!(!parse_query("resources", &["--by".into(), "encoding".into()], 0).unwrap().sessions);
        // The encodings' CPU, from connections.
        let c = |secs: u64, updates: u64, h264: u64, h264_ms: u64, zrle_ms: u64, opus_ms: u64| {
            json!({"type": "connection", "seconds": secs, "updates": updates, "h264_updates": h264, "jpeg_updates": 0,
                   "cpu_h264_ms": h264_ms, "cpu_zrle_ms": zrle_ms, "cpu_opus_ms": opus_ms, "cpu_jpeg_ms": 0, "cpu_raw_ms": 0})
        };
        let conns = [c(100, 1100, 1000, 30_000, 500, 800), c(300, 200, 0, 0, 1500, 0)];
        let sel: Vec<&Value> = conns.iter().collect();
        let e = encoding_rows(&sel);
        assert_eq!(e[1..].iter().map(|r| r[0].as_str()).collect::<Vec<_>>(), ["H.264", "ZRLE", "Opus (sound)"]);
        assert_eq!(e[1][3..], ["30.0 s", "0.30", "30 ms"].map(String::from));
        // ZRLE: 2 s over 400 s, 300 pictures.
        assert_eq!(e[2][1..], ["2", "6 min", "2.0 s", "0.01", "6.67 ms"].map(String::from));
        assert_eq!(e[3][5], "—");
        assert!(parse_query("resources", &["--by".into(), "size".into()], 0).is_err());
    }

    #[test]
    fn bandwidth() {
        let mut a = conn("alice", 1000, 100, "client", "gnome");
        let o = a.as_object_mut().unwrap();
        for (k, v) in [("out_picture", 1_000_000), ("out_sound", 250_000), ("in_input", 12_500), ("peak_out", 500_000), ("peak10_out", 2_500_000), ("peak_in", 2000), ("h264_updates", 9)] {
            o.insert(k.into(), json!(v));
        }
        o.insert("size_end".into(), json!("1920x1080"));
        o.insert("scale_end".into(), json!("150"));
        o.insert("rtt_median".into(), json!(23.4));
        o.insert("throughput".into(), json!(45000.0));
        let mut b = conn("bob", 2000, 50, "web", "gnome");
        let o = b.as_object_mut().unwrap();
        for (k, v) in [("out_picture", 100_000), ("peak_out", 10_000), ("h264_updates", 0), ("jpeg_updates", 3)] {
            o.insert(k.into(), json!(v));
        }
        o.insert("size_end".into(), json!("1280x800"));
        let all = [a, b];
        let sel: Vec<&Value> = all.iter().collect();
        let t = bandwidth_rows(&sel, "size");
        assert_eq!(t[1][0], "1280x800");
        assert_eq!(t[2][..], ["1920x1080 at 150 %", "1", "1 min", "100 kbit/s", "2.0 Mbit/s", "2.0 Mbit/s", "4.0 Mbit/s", "1.0 kbit/s", "23 ms", "45.0 Mbit/s"].map(String::from));
        // bob's server did not measure the connection.
        assert_eq!(t[1][8..], ["—", "—"]);
        // bob's record has no peak10_out: his busiest second stands in.
        assert_eq!(t[1][4], "80 kbit/s");
        let e = bandwidth_rows(&sel, "encoding");
        assert_eq!((e[1][0].as_str(), e[2][0].as_str()), ("H.264", "JPEG"));
        assert_eq!(history_rows(&sel, false)[1][8], "1.3 MB");
        assert_eq!((bytes_text(999), rate_text(125_000.0)), ("999 B".to_string(), "1.0 Mbit/s".to_string()));
    }
}
