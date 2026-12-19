//! entanglement-agent: runs inside a user's (headless) desktop session and
//! serves it over VNC on a private Unix socket.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

mod audio;
mod capture;
mod clipboard;
mod cpu;
mod files;
mod frame;
mod gnome;
mod h264;
mod input;
mod jpeg;
mod kde;
mod keymap;
mod layout;
mod pixel;
mod quality;
mod rfb;
mod traffic;
mod zrle;

use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};

const USAGE: &str = "\
Usage: entanglement-agent [--socket PATH] [--size WIDTHxHEIGHT]
                          [--clipboard both|to-session|from-session|off]
                          [--no-folder-sharing]

Serves this desktop session's screen over VNC on a Unix socket that only
this user can open (default: $XDG_RUNTIME_DIR/entanglement/vnc.sock).
Reach it through SSH, for example:
    ssh -L 5900:/run/user/1000/entanglement/vnc.sock user@server
then point a VNC viewer at localhost:5900.

Desktops: GNOME and KDE Plasma (from XDG_CURRENT_DESKTOP).";

struct Options {
    socket: PathBuf,
    width: u32,
    height: u32,
    clipboard: clipboard::Policy,
    folders: bool,
}

fn options() -> Result<Options> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set: run this inside a session")?;
    let mut o = Options {
        socket: PathBuf::from(runtime).join("entanglement/vnc.sock"),
        width: 1280,
        height: 800,
        clipboard: clipboard::Policy::default(),
        folders: true,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--socket" => o.socket = args.next().context("--socket needs a path")?.into(),
            "--size" => {
                let s = args.next().context("--size needs WIDTHxHEIGHT")?;
                let (w, h) = s.split_once('x').context("--size: use WIDTHxHEIGHT, like 1920x1080")?;
                o.width = w.parse().context("--size: bad width")?;
                o.height = h.parse().context("--size: bad height")?;
                if !(64..=8192).contains(&o.width) || !(64..=8192).contains(&o.height) {
                    bail!("--size: between 64 and 8192 pixels each way");
                }
            }
            "--clipboard" => {
                let s = args.next().context("--clipboard needs both, to-session, from-session or off")?;
                o.clipboard = clipboard::Policy::parse(&s).with_context(|| format!("--clipboard: {s:?} is not both, to-session, from-session or off"))?;
            }
            "--no-folder-sharing" => o.folders = false,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => bail!("unknown option {a}\n\n{USAGE}"),
        }
    }
    Ok(o)
}

/// A socket in a folder only this user can enter.
fn listen(path: &PathBuf) -> Result<UnixListener> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    let l = UnixListener::bind(path).with_context(|| format!("cannot listen on {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

/// `ENTANGLEMENT_TRACE=1` logs every input event and screen update.
pub fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("ENTANGLEMENT_TRACE").is_some_and(|v| v != "0"))
}

fn main() {
    if let Err(e) = run() {
        eprintln!("entanglement-agent: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let o = options()?;
    // SAFETY: no thread has been started yet.
    unsafe { h264::own_plugin_list(&o.socket.with_file_name("gstreamer-plugins.bin")) };
    let current = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let is = |name: &str| current.split(':').any(|d| d.eq_ignore_ascii_case(name));
    let frames = Arc::new(frame::Frames::default());
    let clip = Arc::new(clipboard::Clipboard::new(o.clipboard));
    files::allow(o.folders);
    if o.clipboard != clipboard::Policy::default() || !o.folders {
        eprintln!("clipboard: {:?}; shared folders: {}", o.clipboard, if o.folders { "allowed" } else { "not allowed" });
    }
    let socket = o.socket.clone();
    let (input, resize): (Arc<dyn input::Input>, Option<Arc<dyn rfb::Resize>>) = if is("KDE") {
        let session = kde::Session::start(o.width, o.height, clip.clone())?;
        eprintln!("KWin screen stream {}", session.node);
        // KWin's output already has its size (entanglement-session gives
        // it to KWin): take what it sends.
        let capture = capture::spawn(session.node, o.width, o.height, false, frames.clone());
        (Arc::new(session.input), Some(kde::Resizer::new(session.screen, capture, (o.width, o.height))))
    } else if is("GNOME") || current.is_empty() {
        let session = gnome::Session::start()?;
        eprintln!("GNOME remote desktop session started, screen stream {}", session.node);
        // GNOME makes its virtual monitor the size asked for.
        let resizer = capture::spawn(session.node, o.width, o.height, true, frames.clone());
        if let Err(e) = session.clipboard(clip.clone()) {
            eprintln!("no copy and paste: {e}");
        }
        session.on_closed(move || {
            eprintln!("the desktop ended the session");
            let _ = std::fs::remove_file(&socket);
            std::process::exit(0);
        })?;
        let resizer = gnome::Resizer::new(resizer, (o.width, o.height), session.input.scale.clone());
        (Arc::new(session.input), Some(Arc::new(resizer)))
    } else {
        bail!("this desktop ({current}) is not supported: GNOME and KDE Plasma are");
    };

    for _ in 0..100 {
        if frames.latest().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let size = frames.latest().map(|f| (f.width, f.height)).context("the desktop sent no picture")?;
    eprintln!("screen {}×{}", size.0, size.1);

    let sound = Arc::new(audio::Sound::default());
    audio::spawn(sound.clone());

    let listener = listen(&o.socket)?;
    eprintln!("listening on {}", o.socket.display());
    // Finds the H.264 encoder now (up to a second or two), not when the
    // first viewer needs it.
    std::thread::spawn(move || h264::encoder(size.0 & !1, size.1 & !1));
    let user = std::env::var("USER").unwrap_or_default();
    let host = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
    let server = Arc::new(rfb::Server {
        frames,
        input,
        name: format!("{user}@{} (Entanglement)", host.trim()),
        viewers: Arc::new(rfb::Viewers::new(o.socket.with_file_name("viewers"))),
        dir: o.socket.parent().map(Into::into).unwrap_or_default(),
        resize,
        sound,
        clipboard: clip,
        layout: Arc::new(layout::Follower::new(is("KDE"), &o.socket)),
    });
    let weak = Arc::downgrade(&server);
    server.frames.on_size(move |w, h| {
        if let Some(s) = weak.upgrade() {
            s.viewers.set_size(w, h);
        }
    });
    rfb::serve(listener, server)
}
