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
use entanglement_server::{Desktop, Record, Request, User, local_time, now, parse_size, unit_name};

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
            systemctl(&["stop", &unit]).context("could not end your session")?;
            println!("Your session has ended.");
            Ok(())
        }
        Mode::Connect | Mode::SocketPath => {
            ensure_session(&user, &unit, &request)?;
            if let Mode::SocketPath = mode {
                println!("{}", user.socket().display());
                return Ok(());
            }
            relay(UnixStream::connect(user.socket())?)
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
/// connections.
fn ensure_session(user: &User, unit: &str, request: &Request) -> Result<()> {
    if UnixStream::connect(user.socket()).is_ok() && active(unit) {
        if let Some(r) = Record::read(&user.name)
            && request.desktop.is_some_and(|d| d.name() != r.desktop)
        {
            eprintln!("Your {} session is already running; connecting to it.", r.desktop);
        }
        return Ok(());
    }
    let started_at = now();
    if !active(unit) {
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
            return Ok(());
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

/// Copies between the agent and standard input/output until either side
/// closes.
fn relay(sock: UnixStream) -> Result<()> {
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
        let _ = to_agent.shutdown(std::net::Shutdown::Both);
    });
    // Unbuffered standard output: screen updates go out as they come.
    let mut stdout = std::mem::ManuallyDrop::new(unsafe { fs::File::from_raw_fd(1) });
    let mut from_agent = sock;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match from_agent.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => stdout.write_all(&buf[..n])?,
        }
    }
    Ok(())
}
