//! What `entanglement-session` (root, starts sessions) and
//! `entanglement-connect` (the user, over SSH) share: the server's
//! settings, the user's session request, and the session records in
//! /run/entanglement/sessions; and what the server supports and offers
//! ([`systems`]).
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub mod clipboard;
pub mod records;
pub mod resources;
pub mod systems;

pub const CONFIG_FILE: &str = "/etc/entanglement/entanglement.conf";
pub const SESSIONS_DIR: &str = "/run/entanglement/sessions";

/// The systemd unit that runs a user's session.
pub fn unit_name(user: &str) -> String {
    format!("entanglement-session@{user}.service")
}

// ------------------------------------------------------------ desktops

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Gnome,
    Plasma,
}

impl Desktop {
    pub const ALL: [Desktop; 2] = [Desktop::Gnome, Desktop::Plasma];

    pub fn parse(s: &str) -> Result<Desktop> {
        match s.trim().to_ascii_lowercase().as_str() {
            "gnome" => Ok(Desktop::Gnome),
            "plasma" | "kde" => Ok(Desktop::Plasma),
            other => bail!("unknown desktop {other:?} (use gnome or plasma)"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Desktop::Gnome => "gnome",
            Desktop::Plasma => "plasma",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Desktop::Gnome => "GNOME",
            Desktop::Plasma => "KDE Plasma",
        }
    }
}

/// `1600x900` → (1600, 900), within what the desktops and VNC can do.
pub fn parse_size(s: &str) -> Result<(u32, u32)> {
    let (w, h) = s.trim().split_once('x').context("a size is WIDTHxHEIGHT, like 1600x900")?;
    let w: u32 = w.parse().context("bad width")?;
    let h: u32 = h.parse().context("bad height")?;
    if !(320..=8192).contains(&w) || !(200..=8192).contains(&h) {
        bail!("{w}x{h}: the size must be between 320x200 and 8192x8192");
    }
    Ok((w, h))
}

// ------------------------------------------------------------ key = value files

/// `key = value` lines; `#` starts a comment.
/// yes/no, true/false, on/off, 1/0.
pub fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "yes" | "true" | "on" | "1" => Some(true),
        "no" | "false" | "off" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse_keys(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

// ------------------------------------------------------------ settings

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The most sessions the server runs at once.
    pub max_sessions: usize,
    /// End sessions nobody has been connected to for this many minutes
    /// (0: keep them until the user logs out).
    pub disconnected_timeout: u64,
    pub desktop: Desktop,
    pub size: (u32, u32),
    /// Web access (entanglement-web): the address and port it listens on.
    pub web_address: String,
    pub web_port: u16,
    /// Its certificate and key (PEM); none: a self-signed one it makes.
    pub web_certificate: Option<PathBuf>,
    pub web_key: Option<PathBuf>,
    /// The port of this computer's SSH server (web logins go through it).
    pub ssh_port: u16,
    /// Copy and paste: "both", "to-session", "from-session" or "off".
    pub clipboard: String,
    /// Client computers may share folders with sessions.
    pub folder_sharing: bool,
    /// Keep connection records ([`records`]); off unless turned on.
    pub connection_records: bool,
    /// Delete them after this many days (0: keep them until deleted).
    pub connection_records_days: u64,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            max_sessions: 25,
            disconnected_timeout: 0,
            desktop: Desktop::Gnome,
            size: (1280, 800),
            web_address: "::".into(),
            web_port: 8443,
            web_certificate: None,
            web_key: None,
            ssh_port: 22,
            clipboard: "both".into(),
            folder_sharing: true,
            connection_records: false,
            connection_records_days: 90,
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Config> {
        let mut c = Config::default();
        for (k, v) in parse_keys(text) {
            match k.as_str() {
                "max_sessions" => c.max_sessions = v.parse().with_context(|| format!("max_sessions = {v}"))?,
                "disconnected_timeout" => {
                    c.disconnected_timeout = v.parse().with_context(|| format!("disconnected_timeout = {v}"))?
                }
                "desktop" => c.desktop = Desktop::parse(&v)?,
                "size" => c.size = parse_size(&v)?,
                "web_address" => c.web_address = v,
                "web_port" => c.web_port = v.parse().with_context(|| format!("web_port = {v}"))?,
                "web_certificate" => c.web_certificate = Some(v.into()),
                "web_key" => c.web_key = Some(v.into()),
                "ssh_port" => c.ssh_port = v.parse().with_context(|| format!("ssh_port = {v}"))?,
                "clipboard" => {
                    let v = v.to_ascii_lowercase();
                    if !["both", "to-session", "from-session", "off"].contains(&v.as_str()) {
                        bail!("clipboard = {v}: use both, to-session, from-session or off");
                    }
                    c.clipboard = v;
                }
                "folder_sharing" => c.folder_sharing = parse_bool(&v).with_context(|| format!("folder_sharing = {v}: use yes or no"))?,
                "connection_records" => {
                    c.connection_records = parse_bool(&v).with_context(|| format!("connection_records = {v}: use yes or no"))?
                }
                "connection_records_days" => {
                    c.connection_records_days = v.parse().with_context(|| format!("connection_records_days = {v}: a number of days"))?
                }
                _ => bail!("unknown setting {k:?}"),
            }
        }
        Ok(c)
    }

    /// The server's settings; the defaults if there is no file. A broken
    /// file is reported and the defaults are used.
    pub fn load() -> Config {
        match fs::read_to_string(CONFIG_FILE) {
            Ok(t) => Config::parse(&t).unwrap_or_else(|e| {
                eprintln!("{CONFIG_FILE}: {e:#}; using the defaults");
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }
}

// ------------------------------------------------------------ the user's request

/// What the user asked for when starting a session (`entanglement-connect
/// --desktop plasma --size 1920x1080`), written to their runtime folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub desktop: Option<Desktop>,
    pub size: Option<(u32, u32)>,
}

impl Request {
    pub fn file(runtime_dir: &Path) -> PathBuf {
        runtime_dir.join("entanglement/request")
    }

    pub fn to_text(&self) -> String {
        let mut t = String::new();
        if let Some(d) = self.desktop {
            t += &format!("desktop = {}\n", d.name());
        }
        if let Some((w, h)) = self.size {
            t += &format!("size = {w}x{h}\n");
        }
        t
    }

    /// Bad values are left out rather than refusing the session.
    pub fn parse(text: &str) -> Request {
        let k = parse_keys(text);
        Request {
            desktop: k.get("desktop").and_then(|d| Desktop::parse(d).ok()),
            size: k.get("size").and_then(|s| parse_size(s).ok()),
        }
    }
}

/// Reads a small file that must belong to `uid`, without following a
/// symbolic link: root uses this for files in a user's runtime folder.
pub fn read_user_file(path: &Path, uid: u32) -> Option<String> {
    let mut f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() || m.uid() != uid || m.len() > 4096 {
        return None;
    }
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

// ------------------------------------------------------------ session records

/// /run/entanglement/sessions/USER, written by entanglement-session and
/// readable by everyone (like `who`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub user: String,
    pub pid: u32,
    /// starting, running, ending or error
    pub state: String,
    /// What went wrong (state error), for entanglement-connect to show.
    pub message: String,
    pub desktop: String,
    pub size: String,
    /// The logind session id.
    pub session: String,
    pub started: u64,
    /// The user's CPU (processors busy) and memory (bytes) lately, while
    /// running (see `resources`); None before the first readings.
    pub usage: Option<(f64, u64)>,
}

impl Record {
    pub fn path(user: &str) -> PathBuf {
        Path::new(SESSIONS_DIR).join(user)
    }

    pub fn to_text(&self) -> String {
        let usage = self.usage.map_or(String::new(), |(c, m)| format!("cpu = {c:.3}\nmemory = {m}\n"));
        format!(
            "user = {}\npid = {}\nstate = {}\nmessage = {}\ndesktop = {}\nsize = {}\nsession = {}\nstarted = {}\n{usage}",
            self.user,
            self.pid,
            self.state,
            self.message.replace('\n', " "),
            self.desktop,
            self.size,
            self.session,
            self.started
        )
    }

    pub fn parse(text: &str) -> Record {
        let k = parse_keys(text);
        let get = |n: &str| k.get(n).cloned().unwrap_or_default();
        Record {
            user: get("user"),
            pid: get("pid").parse().unwrap_or(0),
            state: get("state"),
            message: get("message"),
            desktop: get("desktop"),
            size: get("size"),
            session: get("session"),
            started: get("started").parse().unwrap_or(0),
            usage: get("cpu").parse().ok().zip(get("memory").parse().ok()),
        }
    }

    pub fn read(user: &str) -> Option<Record> {
        fs::read_to_string(Record::path(user)).ok().map(|t| Record::parse(&t))
    }

    /// Writes the record (atomically, readable by everyone).
    pub fn write(&self) -> Result<()> {
        let path = Record::path(&self.user);
        let tmp = path.with_extension("new");
        fs::write(&tmp, self.to_text())?;
        fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    /// The process that runs the session is still there. (It belongs to
    /// root: for other users "not permitted" also means it exists.)
    pub fn alive(&self) -> bool {
        self.pid > 0
            && self.state != "error"
            && (unsafe { libc::kill(self.pid as i32, 0) } == 0
                || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
    }

    /// All records, live or not.
    pub fn all() -> Vec<Record> {
        let Ok(dir) = fs::read_dir(SESSIONS_DIR) else { return vec![] };
        dir.flatten()
            .filter(|e| !e.file_name().to_string_lossy().contains('.'))
            .filter_map(|e| fs::read_to_string(e.path()).ok())
            .map(|t| Record::parse(&t))
            .collect()
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A Unix time as local `YYYY-MM-DD HH:MM`.
pub fn local_time(t: u64) -> String {
    let t = t as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// How many viewers a session has and since when (the agent's note, in
/// the user's runtime directory: readable by the user and root).
pub fn viewers(user: &User) -> Option<(u32, u64)> {
    let k = parse_keys(&fs::read_to_string(user.viewers_file()).ok()?);
    Some((k.get("viewers")?.parse().ok()?, k.get("since")?.parse().ok()?))
}

/// The session's screen size now (`WIDTHxHEIGHT`), from the same note:
/// a viewer may have resized it since the session started.
pub fn current_size(user: &User) -> Option<String> {
    size_in(&fs::read_to_string(user.viewers_file()).ok()?)
}

fn size_in(note: &str) -> Option<String> {
    let (w, h) = parse_size(parse_keys(note).get("size")?).ok()?;
    Some(format!("{w}x{h}"))
}

// ------------------------------------------------------------ users

#[derive(Clone, Debug)]
pub struct User {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
    pub shell: PathBuf,
}

impl User {
    fn from_passwd(pw: &libc::passwd) -> User {
        let s = |p: *const libc::c_char| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        User { name: s(pw.pw_name), uid: pw.pw_uid, gid: pw.pw_gid, home: s(pw.pw_dir).into(), shell: s(pw.pw_shell).into() }
    }

    pub fn by_name(name: &str) -> Result<User> {
        let c = std::ffi::CString::new(name)?;
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 16384];
        let mut out = std::ptr::null_mut();
        let r = unsafe { libc::getpwnam_r(c.as_ptr(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
        if r != 0 || out.is_null() {
            bail!("there is no user {name:?}");
        }
        Ok(User::from_passwd(&pw))
    }

    pub fn current() -> Result<User> {
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 16384];
        let mut out = std::ptr::null_mut();
        let r = unsafe { libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut out) };
        if r != 0 || out.is_null() {
            bail!("cannot find out who you are");
        }
        Ok(User::from_passwd(&pw))
    }

    pub fn runtime_dir(&self) -> PathBuf {
        PathBuf::from(format!("/run/user/{}", self.uid))
    }

    /// The agent's VNC socket.
    pub fn socket(&self) -> PathBuf {
        self.runtime_dir().join("entanglement/vnc.sock")
    }

    /// The agent's note of how many viewers are connected and since when.
    pub fn viewers_file(&self) -> PathBuf {
        self.runtime_dir().join("entanglement/viewers")
    }
}

/// The lowest user id of ordinary users (UID_MIN in /etc/login.defs).
pub fn uid_min() -> u32 {
    fs::read_to_string("/etc/login.defs")
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                let mut w = l.split_whitespace();
                (w.next() == Some("UID_MIN")).then(|| w.next()?.parse().ok()).flatten()
            })
        })
        .unwrap_or(1000)
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn current_size_from_the_agents_note() {
        assert_eq!(size_in("viewers = 1\nsince = 5\nsize = 1152x664\n").as_deref(), Some("1152x664"));
        assert_eq!(size_in("viewers = 1\nsince = 5\n"), None);
        assert_eq!(size_in("size = 1x1\n"), None);
    }

    #[test]
    fn config_file() {
        let c = Config::parse("# comment\nmax_sessions = 10\ndisconnected_timeout = 120 # two hours\ndesktop = KDE\nsize = 1920x1080\n").unwrap();
        assert_eq!(
            c,
            Config { max_sessions: 10, disconnected_timeout: 120, desktop: Desktop::Plasma, size: (1920, 1080), ..Config::default() }
        );
        let w = Config::parse("web_port = 443\nweb_certificate = /etc/pki/e.pem\nssh_port = 2222").unwrap();
        assert_eq!((w.web_port, w.ssh_port, w.web_certificate.as_deref()), (443, 2222, Some(Path::new("/etc/pki/e.pem"))));
        assert!(Config::parse("web_port = 70000").is_err());
        let d = Config::default();
        assert_eq!((d.connection_records, d.connection_records_days), (false, 90));
        let r = Config::parse("connection_records = yes\nconnection_records_days = 0").unwrap();
        assert_eq!((r.connection_records, r.connection_records_days), (true, 0));
        assert!(Config::parse("connection_records = maybe").is_err());
        assert_eq!(Config::parse("").unwrap(), Config::default());
        assert!(Config::parse("max_session = 3").is_err());
        let p = Config::parse("clipboard = To-Session\nfolder_sharing = no").unwrap();
        assert_eq!((p.clipboard.as_str(), p.folder_sharing), ("to-session", false));
        assert!(Config::parse("clipboard = out").is_err());
        assert!(Config::parse("folder_sharing = maybe").is_err());
        assert!(Config::parse("size = 10x10").is_err());
    }

    #[test]
    fn requests_and_records_round_trip() {
        let r = Request { desktop: Some(Desktop::Gnome), size: Some((1600, 900)) };
        assert_eq!(Request::parse(&r.to_text()), r);
        // Nonsense is dropped, not trusted.
        assert_eq!(Request::parse("desktop = ../../x\nsize = 99999x1\n"), Request::default());
        let rec = Record {
            user: "alice".into(),
            pid: 42,
            state: "error".into(),
            message: "too many\nsessions".into(),
            desktop: "gnome".into(),
            size: "1280x800".into(),
            session: "7".into(),
            started: 1_700_000_000,
            usage: Some((0.25, 123_456)),
        };
        let back = Record::parse(&rec.to_text());
        assert_eq!(back.message, "too many sessions");
        assert_eq!(back.usage, Some((0.25, 123_456)));
        assert_eq!(Record::parse("user = bob\n").usage, None);
        assert_eq!(back.pid, 42);
        assert_eq!(back.session, "7");
        assert!(!back.alive());
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("1920x1080").unwrap(), (1920, 1080));
        assert!(parse_size("1920").is_err());
        assert!(parse_size("100x100").is_err());
    }
}
