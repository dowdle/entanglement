//! entanglement-session USER: runs one user's remote desktop session.
//!
//! Started by systemd as `entanglement-session@USER.service` (which the user
//! may start and stop through polkit, see entanglement-connect). It must run
//! as root and, with SELinux, as a display manager (`xdm_exec_t`).
//!
//! 1. checks the user, the session limit and that the user has no other
//!    desktop session (GNOME and Plasma allow one per user);
//! 2. opens a PAM session (service `entanglement`), which gives a logind
//!    session with the user's runtime folder, D-Bus and PipeWire;
//! 3. starts PipeWire if it is not running, then the desktop with no
//!    screen, and the agent, as the user;
//! 4. waits: restarts the agent if it stops (and ends the session, telling
//!    entanglement-connect why, if it keeps stopping), ends the session after
//!    the disconnected timeout, and when the desktop logs out closes the session.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

mod pam;

use std::ffi::CString;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::io::BufRead;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use entanglement_server::{Config, Desktop, Record, Request, SESSIONS_DIR, User, now, parse_keys, read_user_file, records, uid_min};

const USAGE: &str = "Usage: entanglement-session USER

Runs USER's Entanglement desktop session. systemd starts it as
entanglement-session@USER.service; it is not meant to be run by hand.";

const PAM_SERVICE: &str = "entanglement";

/// Plasma: KWin is started by a user unit; a drop-in in the runtime folder
/// (gone at logout, so normal logins are not affected) gives it a virtual
/// screen and no on-screen keyboard. Programs of no use in a remote session
/// are masked for this session the same way: phone pairing (kdeconnectd
/// listens on the network, and would for every user), update notices
/// (remote sessions may not install updates), the Xwayland screen-sharing
/// bridge. About 450 MB a session. Runs as the user.
const PLASMA: &str = r#"d="$XDG_RUNTIME_DIR/systemd/user/plasma-kwin_wayland.service.d"
mkdir -p "$d" &&
printf '[Service]\nExecStart=\nExecStart=/usr/bin/kwin_wayland_wrapper --xwayland --virtual --width %s --height %s --inputmethod /bin/false\n' "$1" "$2" > "$d/entanglement.conf" &&
systemctl --user mask --runtime --quiet \
    'app-org.kde.kdeconnect.daemon@autostart.service' \
    'app-org.kde.discover.notifier@autostart.service' \
    'app-org.kde.xwaylandvideobridge@autostart.service' 2>/dev/null
# kdeconnectd is started by D-Bus (the system tray asks for it).
mkdir -p "$XDG_RUNTIME_DIR/dbus-1/services" &&
printf '[D-BUS Service]\nName=org.kde.kdeconnect\nExec=/bin/false\n' > "$XDG_RUNTIME_DIR/dbus-1/services/org.kde.kdeconnect.service"
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1
systemctl --user daemon-reload
exec /usr/bin/startplasma-wayland"#;

/// GNOME: GNOME Shell runs in Entanglement's mode (the user mode without
/// the "screen is being shared" button, which is always there in a remote
/// session and whose stop button would cut the user off), through a
/// drop-in in the runtime folder, as for Plasma (GNOME 49 and newer start
/// `org.gnome.Shell@MODE.service` with `--mode`), and GNOME_SHELL_SESSION_MODE
/// (older ones, whose shell unit gives no mode). Without the mode file
/// (installed by the package), the normal mode. GNOME 40 and older (as on
/// Enterprise Linux 9) do not run headless by themselves in a session with
/// no seat ("Could not get seat for session"): their
/// `org.gnome.Shell@wayland.service` gets `--headless` the same way. Runs
/// as the user. With "ubuntu" as its argument: Ubuntu's own session, with
/// the mode file from `ubuntu_mode_file`.
const GNOME: &str = r#"if [ "$1" = ubuntu ]; then
    d="$XDG_RUNTIME_DIR/systemd/user/org.gnome.Shell@ubuntu.service.d"
    mkdir -p "$d" && cat > "$d/entanglement.conf" <<'CONF' && systemctl --user daemon-reload
[Service]
ExecStart=
ExecStart=/bin/sh -c 'exec env XDG_DATA_DIRS=/run/entanglement/share:$${XDG_DATA_DIRS:-/usr/local/share:/usr/share} /usr/bin/gnome-shell --mode=ubuntu'
CONF
    exec /usr/bin/gnome-session --session=ubuntu
fi
v=$(gnome-shell --version 2>/dev/null | sed -n 's/^[^0-9]*\([0-9][0-9]*\).*/\1/p')
if [ "${v:-99}" -le 40 ]; then
    m=
    [ -f /usr/share/gnome-shell/modes/entanglement.json ] && m=--mode=entanglement
    d="$XDG_RUNTIME_DIR/systemd/user/org.gnome.Shell@wayland.service.d"
    mkdir -p "$d" &&
    printf '[Service]\nExecStart=\nExecStart=/usr/bin/gnome-shell --headless %s\n' "$m" > "$d/entanglement.conf" &&
    systemctl --user daemon-reload
fi
if [ -f /usr/share/gnome-shell/modes/entanglement.json ]; then
    d="$XDG_RUNTIME_DIR/systemd/user/org.gnome.Shell@user.service.d"
    mkdir -p "$d" &&
    printf '[Service]\nExecStart=\nExecStart=/usr/bin/gnome-shell --mode=entanglement\n' > "$d/entanglement.conf" &&
    systemctl --user daemon-reload
    export GNOME_SHELL_SESSION_MODE=entanglement
    systemctl --user set-environment GNOME_SHELL_SESSION_MODE=entanglement
fi
exec /usr/bin/gnome-session"#;

const GNOME_UNDO: &str = r#"rm -f "$XDG_RUNTIME_DIR/systemd/user/org.gnome.Shell@user.service.d/entanglement.conf" \
    "$XDG_RUNTIME_DIR/systemd/user/org.gnome.Shell@ubuntu.service.d/entanglement.conf" \
    "$XDG_RUNTIME_DIR/systemd/user/org.gnome.Shell@wayland.service.d/entanglement.conf"
[ "$DESKTOP_SESSION" != ubuntu ] || systemctl --user unset-environment DESKTOP_SESSION
systemctl --user unset-environment GNOME_SHELL_SESSION_MODE
exec systemctl --user daemon-reload"#;

/// Ubuntu's GNOME session (its dock, theme and settings) is what its login
/// screen starts: so does Entanglement, where it is installed and GNOME is
/// 49 or newer (the shell's unit then takes the mode as its instance).
/// Elsewhere: GNOME as it comes.
fn has_ubuntu_session() -> bool {
    [
        "/usr/share/wayland-sessions/ubuntu.desktop",
        "/usr/share/gnome-session/sessions/ubuntu.session",
        "/usr/lib/systemd/user/org.gnome.Shell@.service",
        UBUNTU_MODE,
    ]
    .iter()
    .all(|f| Path::new(f).exists())
}

const UBUNTU_MODE: &str = "/usr/share/gnome-shell/modes/ubuntu.json";

/// Ubuntu's mode with the panel of Entanglement's (see `GNOME`). It keeps
/// the name "ubuntu", which the dock uses to find its icon, and so goes in
/// a data folder that only Entanglement's sessions look in.
fn ubuntu_mode_file() -> Result<()> {
    let mode = ubuntu_mode(
        &fs::read_to_string(UBUNTU_MODE)?,
        &fs::read_to_string("/usr/share/gnome-shell/modes/entanglement.json")?,
    )?;
    let dir = Path::new("/run/entanglement/share/gnome-shell/modes");
    fs::create_dir_all(dir)?;
    // Other sessions may be starting: never half a file. (Not *.json: GNOME
    // Shell would take it for a mode.)
    let new = dir.parent().unwrap().join(format!("ubuntu.{}", std::process::id()));
    fs::write(&new, mode)?;
    fs::rename(&new, dir.join("ubuntu.json"))?;
    Ok(())
}

fn ubuntu_mode(ubuntu: &str, entanglement: &str) -> Result<String> {
    let mut mode: serde_json::Value = serde_json::from_str(ubuntu)?;
    let ours: serde_json::Value = serde_json::from_str(entanglement)?;
    mode.as_object_mut().context("not a session mode")?.insert("panel".into(), ours["panel"].clone());
    Ok(serde_json::to_string_pretty(&mode)?)
}

/// Undoes PLASMA's changes when the session ends: the runtime folder
/// outlives it if the user stays logged in (over SSH, or lingering), and a
/// local Plasma login must get its keyboard and programs.
const PLASMA_UNDO: &str = r#"rm -f "$XDG_RUNTIME_DIR/systemd/user/plasma-kwin_wayland.service.d/entanglement.conf"
systemctl --user unmask --runtime --quiet \
    'app-org.kde.kdeconnect.daemon@autostart.service' \
    'app-org.kde.discover.notifier@autostart.service' \
    'app-org.kde.xwaylandvideobridge@autostart.service' 2>/dev/null
rm -f "$XDG_RUNTIME_DIR/dbus-1/services/org.kde.kdeconnect.service"
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1
exec systemctl --user daemon-reload"#;

/// Puts back the user's keyboard layouts, which the agent changed to the
/// viewer's (it wrote this script before its first change).
const LAYOUT_UNDO: &str = r#"f="$XDG_RUNTIME_DIR/entanglement/layout-undo.sh"
if [ -f "$f" ]; then sh "$f"; rm -f "$f"; fi"#;

/// PipeWire (the screen and the sound go through it) and WirePlumber are
/// started on demand by the user's systemd, but only by one that was
/// started after they were installed: a user who stayed logged in (over SSH,
/// or lingering) while the desktop was installed has them enabled and not
/// running. Starts what is not running. Runs as the user.
const PIPEWIRE: &str = r#"for u in pipewire.socket pipewire-pulse.socket wireplumber.service; do
    systemctl --user --quiet is-active "$u" && continue
    systemctl --user start "$u" 2>/dev/null && echo "started $u, which was not running" >&2
done"#;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 || args[0].starts_with('-') {
        eprintln!("{USAGE}");
        std::process::exit(2);
    }
    let name = &args[0];
    if let Err(e) = run(name) {
        eprintln!("{e:#}");
        // Tell entanglement-connect what went wrong.
        let _ = Record {
            user: name.clone(),
            pid: std::process::id(),
            state: "error".into(),
            message: format!("{e:#}"),
            started: now(),
            ..Default::default()
        }
        .write();
        std::process::exit(1);
    }
}

fn run(name: &str) -> Result<()> {
    let cfg = Config::load();
    let user = User::by_name(name)?;
    if user.uid < uid_min() {
        bail!("{name} is not an ordinary user account");
    }
    let request = read_user_file(&Request::file(&user.runtime_dir()), user.uid).map(|t| Request::parse(&t)).unwrap_or_default();
    let desktop = request.desktop.unwrap_or(cfg.desktop);
    let (width, height) = request.size.unwrap_or(cfg.size);
    let check = entanglement_server::systems::DesktopInfo::check(desktop);
    if !check.usable {
        bail!("{}", check.note);
    }

    // SIGTERM (systemctl stop) is handled in the main loop; block it from
    // now on so it cannot interrupt the start.
    let signals = block_signals();

    fs::create_dir_all(SESSIONS_DIR)?;
    let mut record = Record {
        user: user.name.clone(),
        pid: std::process::id(),
        state: "starting".into(),
        desktop: desktop.name().into(),
        size: format!("{width}x{height}"),
        started: now(),
        ..Default::default()
    };
    {
        let lock = fs::File::create("/run/entanglement/lock")?;
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) };
        let others = Record::all().into_iter().filter(|r| r.user != user.name && r.alive()).count();
        if others >= cfg.max_sessions {
            bail!("the server is full: it already runs {}, the most it allows", plural(others, "session"));
        }
        if let Some(other) = other_desktop_session(&user) {
            bail!(
                "you already have {other} on this computer; GNOME and Plasma allow only one desktop session per user, so log out of it first"
            );
        }
        record.write()?;
    }
    eprintln!("starting {} ({width}x{height}) for {}", desktop.title(), user.name);

    let ubuntu = desktop == Desktop::Gnome && has_ubuntu_session();
    if ubuntu {
        eprintln!("GNOME: Ubuntu's session");
        if let Err(e) = ubuntu_mode_file() {
            eprintln!("GNOME Shell keeps its screen sharing button: {e:#}");
        }
    }
    let xdg_desktop = match desktop {
        Desktop::Gnome if ubuntu => "ubuntu",
        Desktop::Gnome => "gnome",
        Desktop::Plasma => "KDE",
    };
    let pam = pam::Session::open(
        PAM_SERVICE,
        &user.name,
        &[("XDG_SESSION_TYPE", "wayland"), ("XDG_SESSION_CLASS", "user"), ("XDG_SESSION_DESKTOP", xdg_desktop)],
    )?;
    let mut env: Vec<(String, String)> = vec![
        ("PATH".into(), "/usr/local/bin:/usr/bin".into()),
        ("HOME".into(), user.home.display().to_string()),
        ("USER".into(), user.name.clone()),
        ("LOGNAME".into(), user.name.clone()),
        ("SHELL".into(), user.shell.display().to_string()),
        ("XDG_SESSION_TYPE".into(), "wayland".into()),
        (
            "XDG_CURRENT_DESKTOP".into(),
            match desktop {
                Desktop::Gnome if ubuntu => "ubuntu:GNOME",
                Desktop::Gnome => "GNOME",
                Desktop::Plasma => "KDE",
            }
            .into(),
        ),
    ];
    if ubuntu {
        // /etc/profile.d adds Ubuntu's folders to XDG_DATA_DIRS for it.
        env.push(("DESKTOP_SESSION".into(), "ubuntu".into()));
    }
    // LANG from the system; ENTANGLEMENT_TRACE (set on the unit) makes the
    // agent log every input event and screen update.
    for name in ["LANG", "ENTANGLEMENT_TRACE"] {
        if let Ok(v) = std::env::var(name) {
            env.push((name.into(), v));
        }
    }
    for (k, v) in pam.env() {
        env.retain(|(e, _)| *e != k);
        env.push((k, v));
    }
    let runtime = user.runtime_dir().display().to_string();
    if !env.iter().any(|(k, _)| k == "XDG_RUNTIME_DIR") {
        env.push(("XDG_RUNTIME_DIR".into(), runtime.clone()));
    }
    if !env.iter().any(|(k, _)| k == "DBUS_SESSION_BUS_ADDRESS") {
        env.push(("DBUS_SESSION_BUS_ADDRESS".into(), format!("unix:path={runtime}/bus")));
    }
    record.session = env.iter().find(|(k, _)| k == "XDG_SESSION_ID").map(|(_, v)| v.clone()).unwrap_or_default();

    // Leftovers of an earlier desktop session that did not end cleanly
    // (the user has no other desktop session: checked above).
    stop_graphical_session(&user, &env);
    run_as(&user, &env, LAYOUT_UNDO);
    run_as(&user, &env, PIPEWIRE);

    let (w, h) = (width.to_string(), height.to_string());
    let mut desktop_proc = match desktop {
        Desktop::Gnome => spawn_as(&user, &env, "/bin/sh", &["-c", GNOME, "sh", if ubuntu { "ubuntu" } else { "" }]),
        Desktop::Plasma => spawn_as(&user, &env, "/bin/sh", &["-c", PLASMA, "sh", &w, &h]),
    }
    .context("could not start the desktop")?;
    let agent_cmd = std::env::var("ENTANGLEMENT_AGENT").unwrap_or_else(|_| "/usr/bin/entanglement-agent".into());
    let size = format!("{width}x{height}");
    let mut agent_args = vec!["--size", &size, "--clipboard", &cfg.clipboard];
    if !cfg.folder_sharing {
        agent_args.push("--no-folder-sharing");
    }
    // The agent's last error, to tell the user if it keeps stopping.
    let agent_error = Arc::new(Mutex::new(String::new()));
    let start_agent = || spawn_agent(&user, &env, &agent_cmd, &agent_args, &agent_error);
    let mut agent = Some(start_agent().context("could not start the agent")?);
    let mut failure: Option<String> = None;
    // Connection notes and a logout request left from an earlier session.
    let _ = fs::remove_dir_all(records::notes_dir(&user));
    let _ = fs::remove_file(records::end_requested_file(&user));
    let _ = fs::remove_dir_all(records::traffic_file(&user, 0).parent().unwrap());
    record.state = "running".into();
    record.write()?;
    eprintln!("session {} running", record.session);

    let mut ending: Option<Instant> = None;
    // Why the session ends, for the connection records.
    let mut why_end: Option<String> = None;
    let mut agent_starts: Vec<Instant> = vec![Instant::now()];
    let mut ticks = 0u64;
    // The user's CPU and memory, every five seconds (resources).
    let mut meter = entanglement_server::resources::Meter::default();
    loop {
        let sig = wait_signal(&signals, Duration::from_secs(1));
        if sig > 0 && ending.is_none() {
            eprintln!("asked to end the session (signal {sig})");
            why_end = Some(if records::end_requested_file(&user).exists() {
                "logged out (Log Out in the viewer)".into()
            } else {
                "ended by the administrator or the system".into()
            });
            ending = Some(Instant::now());
            end_desktop(&user, &env, &desktop_proc);
        }
        if let Some(status) = desktop_proc.try_wait()? {
            eprintln!("the desktop ended ({status})");
            break;
        }
        if let Some(a) = agent.as_mut()
            && let Some(status) = a.try_wait()?
        {
            agent = None;
            if ending.is_none() {
                agent_starts.retain(|t| t.elapsed() < Duration::from_secs(60));
                if agent_starts.len() >= 5 {
                    // A desktop nobody can see is of no use: end it, and
                    // tell entanglement-connect why.
                    eprintln!("the agent keeps stopping ({status}); ending the session");
                    let why = agent_error.lock().unwrap().clone();
                    failure = Some(if why.is_empty() {
                        "the desktop started, but its screen cannot be shared".into()
                    } else {
                        format!("the desktop started, but its screen cannot be shared: {why}")
                    });
                    why_end = Some("error: the screen could not be shared".into());
                    ending = Some(Instant::now());
                    end_desktop(&user, &env, &desktop_proc);
                } else {
                    eprintln!("the agent stopped ({status}); starting it again");
                    agent = start_agent().map_err(|e| eprintln!("could not start the agent: {e}")).ok();
                    agent_starts.push(Instant::now());
                }
            }
        }
        if let Some(t) = ending
            && t.elapsed() > Duration::from_secs(20)
        {
            eprintln!("the desktop did not end; stopping it");
            unsafe { libc::kill(-(desktop_proc.id() as i32), libc::SIGKILL) };
            let _ = desktop_proc.wait();
            break;
        }
        if ticks.is_multiple_of(5) && ending.is_none()
            && let Some(s) = entanglement_server::resources::read(user.uid)
        {
            meter.add(s);
            record.usage = meter.now().filter(|_| ticks > 0);
            let _ = record.write();
        }
        ticks += 1;
        if ticks.is_multiple_of(5) && ending.is_none() {
            collect_notes(&user, &record, &cfg, None);
        }
        if ticks.is_multiple_of(30) && ending.is_none() && cfg.disconnected_timeout > 0 && disconnected_too_long(&user, cfg.disconnected_timeout) {
            eprintln!("nobody connected for {}: ending the session", plural(cfg.disconnected_timeout as usize, "minute"));
            why_end = Some(format!("nobody connected for {}", plural(cfg.disconnected_timeout as usize, "minute")));
            ending = Some(Instant::now());
            end_desktop(&user, &env, &desktop_proc);
        }
    }

    record.state = "ending".into();
    let _ = record.write();
    // Whatever way the desktop ended, its parts that run as systemd user
    // services must end with it (Plasma's do not when startplasma-wayland
    // is stopped, and the user's systemd outlives the session if they are
    // also logged in over SSH).
    stop_graphical_session(&user, &env);
    run_as(&user, &env, LAYOUT_UNDO);
    match desktop {
        Desktop::Plasma => run_as(&user, &env, PLASMA_UNDO),
        Desktop::Gnome => run_as(&user, &env, GNOME_UNDO),
    }
    if let Some(mut a) = agent {
        signal(&a, libc::SIGTERM);
        for _ in 0..20 {
            if a.try_wait()?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = a.kill();
        let _ = a.wait();
    }
    // The agent is gone, so its connections end: wait a moment for their
    // notes, then record them and the session.
    let why = why_end.unwrap_or_else(|| "logged out from the desktop".into());
    for _ in 0..30 {
        if !open_notes(&user) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    collect_notes(&user, &record, &cfg, Some((now(), &why)));
    if cfg.connection_records {
        let r = records::session_record(&user.name, &record.session, desktop.name(), record.started, now(), &why, meter.figures());
        if let Err(e) = records::append(&[r], cfg.connection_records_days) {
            eprintln!("connection records: {e:#}");
        }
    }
    let _ = fs::remove_dir_all(records::notes_dir(&user));
    let _ = fs::remove_file(records::end_requested_file(&user));
    let _ = fs::remove_dir_all(records::traffic_file(&user, 0).parent().unwrap());
    drop(pam);
    let _ = fs::remove_file(Record::path(&user.name));
    eprintln!("session ended");
    if let Some(f) = failure {
        // main writes the error for entanglement-connect.
        bail!("{f} (the administrator can see more with: journalctl -t entanglement-session)");
    }
    Ok(())
}

/// Whether a connection is still being written down (its
/// entanglement-connect runs and has not finished its note).
fn open_notes(user: &User) -> bool {
    let Ok(entries) = fs::read_dir(records::notes_dir(user)) else { return false };
    entries.flatten().any(|e| {
        let n = read_user_file(&e.path(), user.uid).map(|t| records::Note::parse(&t)).unwrap_or_default();
        n.ended == 0 && n.pid > 0 && Path::new(&format!("/proc/{}", n.pid)).exists()
    })
}

/// Moves finished connection notes into the records. `end`: the session
/// ends now (when, why), and every note goes, ended then if it was not.
fn collect_notes(user: &User, record: &Record, cfg: &Config, end: Option<(u64, &str)>) {
    let Ok(entries) = fs::read_dir(records::notes_dir(user)) else { return };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        // Being written (NAME.new).
        if path.extension().is_some() {
            continue;
        }
        let Some(text) = read_user_file(&path, user.uid) else {
            let _ = fs::remove_file(&path);
            continue;
        };
        let note = records::Note::parse(&text);
        let gone = note.pid == 0 || !Path::new(&format!("/proc/{}", note.pid)).exists();
        let (when, why) = match (note.ended > 0, note.ended_by.as_str(), end) {
            // The session's side closed it: the session ended, or (while
            // it goes on) its agent stopped.
            (true, "session", Some((_, why))) => (note.ended, why.to_string()),
            (true, "session", None) => (note.ended, "error: the session's agent stopped".to_string()),
            (true, by, _) => (note.ended, by.to_string()),
            (false, _, Some((t, why))) => (t, why.to_string()),
            (false, _, None) if gone => (now(), "disconnected (the connection was lost)".to_string()),
            (false, _, None) => continue,
        };
        let traffic = records::traffic_file(user, note.pid);
        if cfg.connection_records {
            let mut n = note.clone();
            (n.ended, n.ended_by) = (when, why.clone());
            // The connection was lost: what the agent counted last.
            if n.traffic.is_empty()
                && let Some(t) = read_user_file(&traffic, user.uid)
            {
                n.traffic = records::parse_traffic(&t);
            }
            out.push(n.record(&user.name, &record.session, when, &why));
        }
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&traffic);
    }
    if let Err(e) = records::append(&out, cfg.connection_records_days) {
        eprintln!("connection records: {e:#}");
    }
}

/// Starts the agent as the user; its messages go on to the journal, and
/// the last one is kept in `last_error`.
fn spawn_agent(user: &User, env: &[(String, String)], program: &str, args: &[&str], last_error: &Arc<Mutex<String>>) -> std::io::Result<Child> {
    let mut cmd = command_as(user, env, program, args)?;
    cmd.stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(err) = child.stderr.take() {
        let last = last_error.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                eprintln!("{line}");
                let line = line.trim();
                if !line.is_empty() {
                    *last.lock().unwrap() = line.strip_prefix("entanglement-agent: ").unwrap_or(line).to_string();
                }
            }
        });
    }
    Ok(child)
}

/// Starts `program` as the user, in a process group of its own, with the
/// session's environment.
fn spawn_as(user: &User, env: &[(String, String)], program: &str, args: &[&str]) -> std::io::Result<Child> {
    command_as(user, env, program, args)?.spawn()
}

fn command_as(user: &User, env: &[(String, String)], program: &str, args: &[&str]) -> std::io::Result<Command> {
    let name = CString::new(user.name.as_str())?;
    let (uid, gid) = (user.uid, user.gid);
    let home = if user.home.is_dir() { user.home.clone() } else { "/".into() };
    let mut cmd = Command::new(program);
    cmd.args(args).env_clear().envs(env.iter().map(|(k, v)| (k, v))).current_dir(home);
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0
                || libc::initgroups(name.as_ptr(), gid) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

/// Asks the desktop to end: its user services first, then the session
/// program itself.
fn end_desktop(user: &User, env: &[(String, String)], desktop: &Child) {
    stop_graphical_session(user, env);
    signal(desktop, libc::SIGTERM);
}

/// `systemctl --user stop graphical-session.target` as the user: GNOME's
/// and Plasma's services are bound to it. (A user has only one desktop
/// session, so this touches nothing else.)
///
/// Through `sh`: the first program started in the user's SELinux context
/// runs in "secure execution" mode, in which systemctl ignores
/// XDG_RUNTIME_DIR and cannot find the user's systemd; a program the shell
/// starts runs normally.
fn stop_graphical_session(user: &User, env: &[(String, String)]) {
    let Ok(mut c) = spawn_as(user, env, "/bin/sh", &["-c", "exec systemctl --user stop graphical-session.target"]) else {
        eprintln!("could not stop the desktop's services");
        return;
    };
    // Plasma takes over 10 s to stop everything.
    for _ in 0..300 {
        if let Ok(Some(_)) = c.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = c.kill();
    let _ = c.wait();
}

/// Runs a shell script as the user and waits for it (at most 10 s).
fn run_as(user: &User, env: &[(String, String)], script: &str) {
    let Ok(mut c) = spawn_as(user, env, "/bin/sh", &["-c", script]) else { return };
    for _ in 0..100 {
        if let Ok(Some(_)) = c.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = c.kill();
    let _ = c.wait();
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

fn signal(child: &Child, sig: i32) {
    unsafe { libc::kill(child.id() as i32, sig) };
}

fn block_signals() -> libc::sigset_t {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

/// The signal that arrived, or 0 when `timeout` passed.
fn wait_signal(set: &libc::sigset_t, timeout: Duration) -> i32 {
    let ts = libc::timespec { tv_sec: timeout.as_secs() as _, tv_nsec: timeout.subsec_nanos() as _ };
    let r = unsafe { libc::sigtimedwait(set, std::ptr::null_mut(), &ts) };
    r.max(0)
}

/// Another graphical login session of this user that is not closing (for
/// example a normal login at the computer), from logind's records.
fn other_desktop_session(user: &User) -> Option<String> {
    let u = parse_keys(&fs::read_to_string(format!("/run/systemd/users/{}", user.uid)).ok()?);
    for id in u.get("sessions")?.split_whitespace() {
        let Ok(t) = fs::read_to_string(format!("/run/systemd/sessions/{id}")) else { continue };
        let s = parse_keys(&t);
        let get = |k: &str| s.get(k).map(String::as_str).unwrap_or("");
        if matches!(get("type"), "wayland" | "x11" | "mir") && get("class") == "user" && get("state") != "closing" {
            return Some(if get("service") == PAM_SERVICE {
                format!("an earlier Entanglement session (session {id}) that is still running")
            } else {
                format!("a {} desktop session (session {id}, from {})", get("type"), get("service"))
            });
        }
    }
    None
}

/// No viewer has been connected for `minutes` (the agent keeps a note of
/// how many are connected and since when).
fn disconnected_too_long(user: &User, minutes: u64) -> bool {
    let Some(t) = read_user_file(&user.viewers_file(), user.uid) else { return false };
    let k = parse_keys(&t);
    let viewers: u64 = k.get("viewers").and_then(|v| v.parse().ok()).unwrap_or(1);
    let since: u64 = k.get("since").and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
    viewers == 0 && now().saturating_sub(since) >= minutes * 60
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ubuntu_mode_keeps_all_but_the_panel() {
        let ubuntu = r#"{"parentMode": "user", "enabledExtensions": ["ubuntu-dock@ubuntu.com"]}"#;
        let ours = include_str!("../../../../data/entanglement-gnome-shell-mode.json");
        let m: serde_json::Value = serde_json::from_str(&ubuntu_mode(ubuntu, ours).unwrap()).unwrap();
        assert_eq!(m["parentMode"], "user");
        assert_eq!(m["enabledExtensions"][0], "ubuntu-dock@ubuntu.com");
        let right = m["panel"]["right"].as_array().unwrap();
        assert!(right.iter().any(|b| b == "quickSettings") && !right.iter().any(|b| b == "screenSharing"));
        assert!(ubuntu_mode("[]", ours).is_err());
    }
}
