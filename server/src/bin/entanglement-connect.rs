//! entanglement-connect: run over SSH by the user (or the Entanglement
//! client). Starts the user's desktop session on this server if it is not
//! running, waits for it, then carries the VNC connection over standard
//! input and output, so nothing but the SSH connection is needed:
//!
//!     socat TCP-LISTEN:5900 EXEC:"ssh user@server entanglement-connect"
//!     vncviewer localhost::5900
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use entanglement_server::{Config, Desktop, Record, Request, User, local_time, now, parse_size, records, unit_name};

const USAGE: &str = "\
Usage: entanglement-connect [--desktop gnome|plasma] [--size WIDTHxHEIGHT]
       entanglement-connect --socket-path | --status | --end | --server-info

Starts your Entanglement desktop session on this server if it is not
running, then carries the VNC connection over standard input and output
(run it through SSH; the Entanglement client does).

  --desktop D      desktop of a new session (default: the server's setting)
  --size WxH       screen size of a new session, like 1600x900
  --socket-path    start the session, then print the agent's socket path
                   (for ssh -L) instead of connecting
  --status         show your session
  --end            log out of your session
  --server-info    show what this server offers (its system, Entanglement's
                   version, the desktops that can be used); the client
                   keeps it to offer only those";

enum Mode {
    Connect,
    SocketPath,
    Status,
    End,
    ServerInfo,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("entanglement: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut request = Request::default();
    let mut mode = Mode::Connect;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--desktop" => request.desktop = Some(Desktop::parse(&args.next().context("--desktop needs gnome or plasma")?)?),
            "--size" => request.size = Some(parse_size(&args.next().context("--size needs WIDTHxHEIGHT")?)?),
            "--socket-path" => mode = Mode::SocketPath,
            "--status" => mode = Mode::Status,
            "--end" => mode = Mode::End,
            "--server-info" => mode = Mode::ServerInfo,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => bail!("unknown option {a}\n\n{USAGE}"),
        }
    }
    let user = User::current()?;
    let unit = unit_name(&user.name);
    match mode {
        Mode::ServerInfo => {
            print!("{}", entanglement_server::systems::ServerInfo::check().to_text());
            Ok(())
        }
        Mode::Status => {
            match Record::read(&user.name).filter(|r| r.alive()) {
                Some(r) => println!(
                    "Your {} session ({}) is {} since {}.",
                    Desktop::parse(&r.desktop).map_or(r.desktop.as_str(), |d| d.title()),
                    r.size,
                    r.state,
                    local_time(r.started)
                ),
                None => println!("You have no session on this server."),
            }
            Ok(())
        }
        Mode::End => {
            if !active(&unit) {
                println!("You have no session on this server.");
                return Ok(());
            }
            // For the connection records: the user ended it, not the
            // administrator.
            let _ = fs::write(records::end_requested_file(&user), "");
            systemctl(&["stop", &unit]).context("could not end your session")?;
            println!("Your session has ended.");
            Ok(())
        }
        Mode::Connect | Mode::SocketPath => {
            let started = now();
            let new_session = ensure_session(&user, &unit, &request)?;
            if let Mode::SocketPath = mode {
                println!("{}", user.socket().display());
                return Ok(());
            }
            let sock = UnixStream::connect(user.socket())?;
            let mut note = Config::load().connection_records.then(|| start_note(&user, started, new_session));
            let ended = relay(sock);
            if let Some(n) = note.as_mut() {
                n.ended = now();
                n.ended_by = match &ended {
                    Ok(Ended::Viewer) => "disconnected".into(),
                    Ok(Ended::Session) => "session".into(),
                    Err(e) => format!("error: {e:#}"),
                };
                (n.size_end, n.scale_end) = records::size_and_scale(&user);
                n.traffic = final_traffic(&user);
                let _ = n.write(&user);
            }
            ended.map(|_| ())
        }
    }
}

fn active(unit: &str) -> bool {
    Command::new("systemctl").args(["is-active", "--quiet", unit]).status().is_ok_and(|s| s.success())
}

fn systemctl(args: &[&str]) -> Result<()> {
    let out = Command::new("systemctl").args(args).output().context("could not run systemctl")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Starts the session if needed and waits until its agent accepts
/// connections; true when this started it.
fn ensure_session(user: &User, unit: &str, request: &Request) -> Result<bool> {
    if UnixStream::connect(user.socket()).is_ok() && active(unit) {
        if let Some(r) = Record::read(&user.name)
            && request.desktop.is_some_and(|d| d.name() != r.desktop)
        {
            eprintln!("Your {} session is already running; connecting to it.", r.desktop);
        }
        return Ok(false);
    }
    let started_at = now();
    let starting = !active(unit);
    if starting {
        let dir = user.runtime_dir().join("entanglement");
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let file = Request::file(&user.runtime_dir());
        let text = request.to_text();
        if text.is_empty() {
            let _ = fs::remove_file(&file);
        } else {
            fs::write(&file, text)?;
        }
        eprintln!("Starting your desktop session…");
        systemctl(&["start", "--no-block", unit]).context("could not start your session")?;
    } else {
        eprintln!("Waiting for your desktop session…");
    }

    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(120) {
        if UnixStream::connect(user.socket()).is_ok() {
            return Ok(starting);
        }
        if let Some(r) = Record::read(&user.name)
            && r.state == "error"
            && r.started >= started_at
        {
            bail!("{}", r.message);
        }
        if t0.elapsed() > Duration::from_secs(3) && !active(unit) {
            bail!("your session stopped while starting (the administrator can see why with: journalctl -t entanglement-session)");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bail!("your session did not start within two minutes (the administrator can see why with: journalctl -t entanglement-session)")
}

/// A connection's note for the records (written now; finished when it
/// ends): where from, which viewer (ENTANGLEMENT_CLIENT), the desktop.
/// What the agent counted for this connection: it writes its final
/// numbers when it sees the connection close (soon after the relay ends).
fn final_traffic(user: &User) -> std::collections::BTreeMap<String, String> {
    let file = records::traffic_file(user, std::process::id());
    let mut t = Default::default();
    for _ in 0..20 {
        t = records::parse_traffic(&fs::read_to_string(&file).unwrap_or_default());
        if t.contains_key("final") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = fs::remove_file(&file);
    t
}

fn start_note(user: &User, started: u64, new_session: bool) -> records::Note {
    let ssh_from = std::env::var("SSH_CONNECTION").ok().and_then(|c| c.split_whitespace().next().map(String::from));
    let local = |a: &str| a == "127.0.0.1" || a == "::1" || a == "::ffff:127.0.0.1";
    // Web logins come from this computer and give the browser's address.
    let from = match (ssh_from, std::env::var("ENTANGLEMENT_FROM")) {
        (Some(a), Ok(web)) if local(&a) && !web.is_empty() => web,
        (Some(a), _) => a,
        (None, _) => "this computer".into(),
    };
    let (size_start, scale_start) = records::size_and_scale(user);
    let note = records::Note {
        pid: std::process::id(),
        started,
        from,
        desktop: Record::read(&user.name).map(|r| r.desktop).unwrap_or_default(),
        new_session,
        size_start,
        scale_start,
        client: records::parse_client(&std::env::var("ENTANGLEMENT_CLIENT").unwrap_or_default()),
        ..Default::default()
    };
    let _ = note.write(user);
    note
}

/// Which side ended a connection.
enum Ended {
    /// The viewer closed it (or went away).
    Viewer,
    /// The session's agent closed it.
    Session,
}

/// Copies between the agent and standard input/output until either side
/// closes.
fn relay(sock: UnixStream) -> Result<Ended> {
    let viewer_closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed = viewer_closed.clone();
    let mut to_agent = sock.try_clone()?;
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buf = vec![0u8; 65536];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if to_agent.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        closed.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = to_agent.shutdown(std::net::Shutdown::Both);
    });
    // Unbuffered standard output: screen updates go out as they come.
    let mut stdout = std::mem::ManuallyDrop::new(unsafe { fs::File::from_raw_fd(1) });
    let mut from_agent = sock;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match from_agent.read(&mut buf) {
            Ok(0) | Err(_) => break,
            // The viewer went away.
            Ok(n) => {
                if stdout.write_all(&buf[..n]).is_err() {
                    return Ok(Ended::Viewer);
                }
            }
        }
    }
    Ok(if viewer_closed.load(std::sync::atomic::Ordering::Relaxed) { Ended::Viewer } else { Ended::Session })
}
