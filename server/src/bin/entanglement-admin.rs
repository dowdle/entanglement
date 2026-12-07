//! entanglement-admin: the administrator's view of this server's
//! Entanglement sessions, and a way to end them.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::process::Command;

use anyhow::{Context, Result, bail};
use entanglement_server::{CONFIG_FILE, Config, Desktop, Record, User, current_size, local_time, unit_name, viewers};

const USAGE: &str = "\
Usage: entanglement-admin [list]
       entanglement-admin end USER... | end --all
       entanglement-admin config
       entanglement-admin report [USER...]

  list         the sessions on this server: who, which desktop, since when,
               and whether anyone is connected (run as root to see that)
  end USER     log USER out of their session (applications in it are
               closed; unsaved work is lost)
  end --all    end every session
  config       check the settings file and show the settings in effect
  report       write a troubleshooting report (a text file in this folder)
               with what is needed to find out why something goes wrong:
               the system, packages, settings, sessions and logs, and for
               each USER (by default those with a session and the one
               running sudo) their desktop, PipeWire and logs. Run it as
               root (sudo) to see everything. It has no passwords or keys.";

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
    let mut rows = vec![["USER", "DESKTOP", "SIZE", "STATE", "STARTED", "CONNECTED"].map(String::from)];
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
        rows.push([r.user.clone(), desktop, size, r.state.clone(), local_time(r.started), connected]);
    }
    let widths: Vec<usize> = (0..6).map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0)).collect();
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
