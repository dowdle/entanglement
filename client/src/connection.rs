//! One connection to an Entanglement server: the system's `ssh` runs
//! `entanglement-connect` there, and VNC goes over its standard input and
//! output. ssh's questions (passwords, new host keys) come back to this
//! program through SSH_ASKPASS and a private socket, and are shown in its
//! window.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use entanglement_server::clipboard::{self as every, Peer, Said};

use crate::rfb::{self, Decoders, Framebuffer, ServerMessage};

const ASKPASS_SOCKET: &str = "ENTANGLEMENT_ASKPASS_SOCKET";

/// What the connection tells the window.
pub enum Event {
    /// A line from the server or ssh ("Starting your desktop session…").
    Status(String),
    /// ssh asks something: a password, or whether to trust a host key
    /// (`confirm`: answer yes or no).
    Ask { prompt: String, confirm: bool, reply: mpsc::Sender<Option<String>> },
    Ready { name: String },
    /// The server did not change the screen size this client asked for
    /// (VNC status: 1 not allowed, 2 failed, 3 invalid).
    ResizeRefused(u16),
    /// The screen changed (call `Connection::take_frame`).
    Update,
    /// The remote pointer looks different.
    Cursor(rfb::PointerShape),
    /// The session copied something: its text, and what else there is
    /// (`every::HTML`, `every::PNG`) to fetch with `peer` from `offer`.
    Clipboard { text: Option<String>, formats: u8, offer: u32, peer: Arc<Peer> },
    /// The session pastes what this computer copied (`copy`'s number):
    /// `None` if it is no longer there.
    ClipboardWanted { copy: u32, format: u8, reply: mpsc::Sender<Option<Vec<u8>>> },
    /// The shared folder is in the session at this path, or could not be
    /// shared (or no longer is), and why.
    Folder(Result<String, String>),
    Bell,
    /// The server takes this computer's keyboard layout for the session.
    LayoutOffered,
    /// The server sets the session's scale (text and window size).
    ScaleOffered,
    /// How the connection is, as the server measured it.
    Quality(crate::quality::Quality),
    /// The connection ended, with the reason when it is an error.
    Closed(Option<String>),
    /// What the server offers (`entanglement-connect --server-info`'s
    /// text), or why it could not tell.
    ServerInfo { server: String, result: Result<String, String> },
}

/// A copy of the remote screen (BGRA).
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
    /// What changed since the previous frame (x, y, w, h).
    pub dirty: Vec<(usize, usize, usize, usize)>,
}

/// Where to connect: `server` is `host`, `host:port` or `[address]:port`.
#[derive(Clone)]
pub struct Target {
    pub server: String,
    pub user: String,
}

impl Target {
    fn host_port(&self) -> Result<(String, Option<u16>)> {
        let s = self.server.trim();
        if s.is_empty() {
            bail!("no server given");
        }
        if let Some(rest) = s.strip_prefix('[') {
            let (host, after) = rest.split_once(']').context("a ] is missing in the server's address")?;
            let port = match after.strip_prefix(':') {
                Some(p) => Some(p.parse().context("the port is not a number")?),
                None if after.is_empty() => None,
                None => bail!("cannot read the server's address"),
            };
            return Ok((host.to_string(), port));
        }
        match s.rsplit_once(':') {
            // One colon: host:port. More: an IPv6 address without a port.
            Some((host, port)) if !host.contains(':') => Ok((host.to_string(), Some(port.parse().context("the port is not a number")?))),
            _ => Ok((s.to_string(), None)),
        }
    }

    /// `ssh` running `remote` on the server.
    fn ssh(&self, remote: &[String], askpass: &Path) -> Result<Command> {
        let (host, port) = self.host_port()?;
        if host.starts_with('-') || self.user.starts_with('-') {
            bail!("the server or user name cannot start with -");
        }
        let mut c = Command::new("ssh");
        c.args(["-T", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4", "-o", "ConnectTimeout=20"]);
        // Later commands (logging out) share the connection's login
        // instead of asking for the password again.
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let path = PathBuf::from(dir).join("entanglement-ssh-%C");
            c.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=no"]);
            c.arg("-o").arg(format!("ControlPath={}", path.display()));
        }
        if let Some(p) = port {
            c.args(["-p", &p.to_string()]);
        }
        if !self.user.trim().is_empty() {
            c.args(["-l", self.user.trim()]);
        }
        c.arg(host).arg("--").args(remote);
        c.env("SSH_ASKPASS", std::env::current_exe()?)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env(ASKPASS_SOCKET, askpass)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Its own process group: Ctrl+C in a terminal that started the
        // client is not for ssh.
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        Ok(c)
    }
}

/// The askpass side: run by ssh as `entanglement PROMPT` with
/// ENTANGLEMENT_ASKPASS_SOCKET set; asks the client that started ssh and
/// prints the answer. Returns the exit code.
pub fn askpass_main(socket: &std::ffi::OsStr, prompt: &str) -> i32 {
    let ask = || -> Result<Option<String>> {
        let mut s = UnixStream::connect(socket)?;
        let kind = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
        s.write_all(format!("{kind}\n{prompt}").as_bytes())?;
        s.shutdown(std::net::Shutdown::Write)?;
        let mut answer = String::new();
        s.read_to_string(&mut answer)?;
        Ok(answer.strip_prefix('1').map(str::to_string))
    };
    match ask() {
        Ok(Some(a)) => {
            println!("{a}");
            0
        }
        Ok(None) => 1,
        Err(e) => {
            eprintln!("entanglement: {e}");
            1
        }
    }
}

/// The socket ssh's askpass calls reach; removed when dropped.
struct AskpassServer {
    path: PathBuf,
    stop: Arc<AtomicBool>,
}

impl AskpassServer {
    fn start(tx: async_channel::Sender<Event>) -> Result<AskpassServer> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let path = dir.join(format!("entanglement-askpass-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).with_context(|| format!("cannot create {}", path.display()))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let mut s = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                };
                let _ = s.set_nonblocking(false);
                let mut text = String::new();
                if s.read_to_string(&mut text).is_err() {
                    continue;
                }
                let (kind, prompt) = text.split_once('\n').unwrap_or(("", &text));
                // "Are you sure you want to continue connecting
                // (yes/no/[fingerprint])?" or an agent confirmation.
                let confirm = kind == "confirm" || prompt.contains("(yes/no");
                let (reply, answer) = mpsc::channel();
                if tx.send_blocking(Event::Ask { prompt: prompt.trim().to_string(), confirm, reply }).is_err() {
                    break;
                }
                let a = answer.recv().ok().flatten();
                let _ = s.write_all(match &a {
                    Some(a) => format!("1{a}"),
                    None => "0".into(),
                }.as_bytes());
            }
        });
        Ok(AskpassServer { path, stop })
    }
}

impl Drop for AskpassServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_file(&self.path);
    }
}

pub struct Connection {
    target: Target,
    child: Arc<Mutex<Child>>,
    out: mpsc::Sender<Vec<u8>>,
    fb: Arc<Mutex<Framebuffer>>,
    pending: Arc<AtomicBool>,
    closing: Arc<AtomicBool>,
    /// The server can change the screen size (ExtendedDesktopSize).
    resizable: Arc<AtomicBool>,
    /// The sound is wanted, and the server can send it.
    sound: Arc<SoundState>,
    clip: Arc<ClipState>,
    files: Arc<FileState>,
    askpass: AskpassServer,
}

/// The shared folder.
#[derive(Default)]
struct FileState {
    /// The server can mount folders.
    offered: AtomicBool,
    /// The folder the user shares.
    folder: Mutex<Option<PathBuf>>,
    /// The session may only read it.
    read_only: AtomicBool,
    /// The share in progress: its id and the server of the folder.
    serving: Mutex<Option<(u8, crate::files::FolderServer)>>,
    next_id: std::sync::atomic::AtomicU8,
}

impl FileState {
    /// Stops the current share and starts the chosen folder's (once the
    /// server can take it).
    fn update(&self, out: &mpsc::Sender<Vec<u8>>, tx: &async_channel::Sender<Event>) {
        if let Some((id, server)) = self.serving.lock().unwrap().take() {
            let _ = out.send(rfb::unshare(id));
            drop(server);
        }
        if !self.offered.load(Ordering::Relaxed) {
            return;
        }
        let Some(folder) = self.folder.lock().unwrap().clone() else { return };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let sender = out.clone();
        let started = crate::files::FolderServer::start(&folder, self.read_only.load(Ordering::Relaxed), move |data| {
            if data.is_empty() {
                let _ = sender.send(rfb::unshare(id));
                return false;
            }
            data.chunks(60 << 10).all(|c| sender.send(rfb::share_data(id, c)).is_ok())
        });
        match started {
            Ok(server) => {
                *self.serving.lock().unwrap() = Some((id, server));
                let _ = out.send(rfb::share(id, &crate::files::folder_name(&folder)));
            }
            Err(e) => {
                let _ = tx.send_blocking(Event::Folder(Err(format!("{e:#}"))));
            }
        }
    }
}

/// The clipboard as this connection knows it.
struct ClipState {
    /// The clipboard messages for every format, with servers that take them.
    peer: Arc<Peer>,
    every_format: AtomicBool,
    /// What this computer copied last: its number and formats.
    copy: Mutex<(u32, u8)>,
    /// The session's last offer.
    last_offer: std::sync::atomic::AtomicU32,
    /// The server's Extended Clipboard capabilities (0: none, or not yet).
    caps: std::sync::atomic::AtomicU32,
    /// The server has no Extended Clipboard: the old cut text is used.
    plain: AtomicBool,
    /// The text on either side last (what the client copied, or what the
    /// session copied): the same text is not sent back.
    text: Mutex<Option<String>>,
    /// The client copied this and the server is not told yet.
    pending: AtomicBool,
}

impl ClipState {
    fn new(out: mpsc::Sender<Vec<u8>>) -> ClipState {
        ClipState {
            peer: Arc::new(Peer::new(every::FROM_VIEWER, move |m| out.send(m.to_vec()).is_ok())),
            every_format: AtomicBool::new(false),
            copy: Mutex::new((0, 0)),
            last_offer: Default::default(),
            caps: Default::default(),
            plain: AtomicBool::new(false),
            text: Mutex::new(None),
            pending: AtomicBool::new(false),
        }
    }

    /// The server's word on the clipboard with every format.
    fn said(self: &Arc<Self>, said: Said, out: &mpsc::Sender<Vec<u8>>, tx: &async_channel::Sender<Event>) {
        let (clip, peer, tx) = (self.clone(), self.peer.clone(), tx.clone());
        match said {
            Said::Hello => {
                self.every_format.store(true, Ordering::Relaxed);
                self.announce(out);
            }
            Said::Offer { offer, mut formats } => {
                self.last_offer.store(offer, Ordering::SeqCst);
                std::thread::spawn(move || {
                    // Text straight away: it stays when the connection ends.
                    let text = (formats & every::TEXT != 0).then(|| peer.fetch_all(offer, every::TEXT)).flatten();
                    let text = text.map(|t| String::from_utf8_lossy(&t).into_owned());
                    if text.is_none() {
                        formats &= !every::TEXT;
                    }
                    if formats != 0 && clip.last_offer.load(Ordering::SeqCst) == offer {
                        *clip.text.lock().unwrap() = text.clone();
                        let _ = tx.send_blocking(Event::Clipboard { text, formats, offer, peer });
                    }
                });
            }
            Said::Request { transfer, offer, format } => {
                std::thread::spawn(move || {
                    peer.serve(transfer, |w| {
                        let data = if clip.copy.lock().unwrap().0 != offer {
                            None
                        } else if format == every::TEXT {
                            clip.text.lock().unwrap().clone().map(String::into_bytes)
                        } else {
                            let (reply, answer) = mpsc::channel();
                            let _ = tx.send_blocking(Event::ClipboardWanted { copy: offer, format, reply });
                            answer.recv().ok().flatten()
                        };
                        data.is_some_and(|d| w.write_all(&d).is_ok())
                    });
                });
            }
        }
    }

    /// Tells the server the client has text (or gives it).
    fn announce(&self, out: &mpsc::Sender<Vec<u8>>) {
        use crate::clipboard::*;
        if self.every_format.load(Ordering::Relaxed) {
            if self.pending.swap(false, Ordering::Relaxed) {
                let (copy, formats) = *self.copy.lock().unwrap();
                self.peer.offer(copy, formats);
            }
            return;
        }
        let caps = self.caps.load(Ordering::Relaxed);
        let plain = self.plain.load(Ordering::Relaxed);
        if caps == 0 && !plain {
            return;
        }
        let Some(text) = self.text.lock().unwrap().clone() else { return };
        if !self.pending.swap(false, Ordering::Relaxed) {
            return;
        }
        let m = if plain {
            cut_text(&text)
        } else if caps & NOTIFY != 0 {
            message(NOTIFY | TEXT, &[])
        } else {
            provide(&text)
        };
        let _ = out.send(m);
    }
}

#[derive(Default)]
struct SoundState {
    wanted: AtomicBool,
    offered: AtomicBool,
    /// The user lets the session use the microphone.
    mic_allowed: AtomicBool,
    /// The session asks for it (an application records).
    mic_asked: AtomicBool,
    recorder: Mutex<crate::audio::Recorder>,
    /// The server takes the microphone as Opus.
    opus: AtomicBool,
    /// How the recording shows in the desktop's sound settings.
    mic_name: String,
}

impl SoundState {
    /// Records while the session asks and the user allows it.
    fn update_mic(&self, out: &mpsc::Sender<Vec<u8>>) {
        let on = self.mic_allowed.load(Ordering::Relaxed) && self.mic_asked.load(Ordering::Relaxed);
        let mut r = self.recorder.lock().unwrap();
        if on && !r.recording() {
            let out = out.clone();
            // As Opus (32 kbit/s) where the server takes it: 20 ms pieces
            // are one packet each.
            let mut enc = self
                .opus
                .load(Ordering::Relaxed)
                .then(|| {
                    let mut e = opus::Encoder::new(crate::audio::RATE, opus::Channels::Mono, opus::Application::Voip).ok()?;
                    e.set_bitrate(opus::Bitrate::Bits(32_000)).ok()?;
                    Some(e)
                })
                .flatten();
            let mut packet = vec![0u8; 4000];
            r.start(&self.mic_name, move |piece| {
                let msg = match &mut enc {
                    Some(e) => {
                        let pcm: Vec<i16> = piece.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
                        match e.encode(&pcm, &mut packet) {
                            Ok(n) => rfb::mic_opus(&packet[..n]),
                            Err(_) => rfb::mic_data(piece),
                        }
                    }
                    None => rfb::mic_data(piece),
                };
                out.send(msg).is_ok()
            });
        } else if !on {
            r.stop();
        }
    }
}

impl Connection {
    /// Runs `entanglement-connect ARGS` on the server and speaks VNC to it.
    /// `sound`: play the session's sound; `mic`: let it use the
    /// microphone.
    /// `folder`: share it with the session (`read_only`: for reading).
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        target: Target,
        args: &[String],
        sound: bool,
        mic: bool,
        folder: Option<PathBuf>,
        read_only: bool,
        tx: async_channel::Sender<Event>,
    ) -> Result<Connection> {
        let askpass = AskpassServer::start(tx.clone())?;
        // What this client is, for the server's connection records (when
        // they are on). Servers older than 0.1.9 ignore it.
        let mut remote = vec!["env".to_string(), format!("ENTANGLEMENT_CLIENT='{}'", client_description()), "entanglement-connect".to_string()];
        remote.extend(args.iter().cloned());
        let mut child = target.ssh(&remote, &askpass.path)?.spawn().context("cannot run ssh (is OpenSSH's client installed?)")?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let child = Arc::new(Mutex::new(child));

        let (out, out_rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || writer(stdin, out_rx));

        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        {
            let (lines, tx) = (lines.clone(), tx.clone());
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let line = line.trim().to_string();
                    // ssh's note after a host key was trusted.
                    if line.is_empty() || line.starts_with("Warning: Permanently added") {
                        continue;
                    }
                    let _ = tx.send_blocking(Event::Status(line.strip_prefix("entanglement: ").unwrap_or(&line).to_string()));
                    let mut l = lines.lock().unwrap();
                    l.push(line);
                    if l.len() > 5 {
                        l.remove(0);
                    }
                }
            });
        }

        let fb = Arc::new(Mutex::new(Framebuffer::new(1, 1)));
        let pending = Arc::new(AtomicBool::new(false));
        let closing = Arc::new(AtomicBool::new(false));
        let resizable = Arc::new(AtomicBool::new(false));
        let sound_state = Arc::new(SoundState {
            wanted: AtomicBool::new(sound),
            mic_allowed: AtomicBool::new(mic),
            mic_name: format!("Microphone for {}", target.server),
            ..Default::default()
        });
        let clip = Arc::new(ClipState::new(out.clone()));
        let files = Arc::new(FileState { folder: Mutex::new(folder), read_only: AtomicBool::new(read_only), ..Default::default() });
        {
            let (fb, pending, closing, out, child, resizable, sound, clip, files) = (
                fb.clone(),
                pending.clone(),
                closing.clone(),
                out.clone(),
                child.clone(),
                resizable.clone(),
                sound_state.clone(),
                clip.clone(),
                files.clone(),
            );
            let name = format!("Sound from {}", target.server);
            std::thread::spawn(move || {
                let mut ready = false;
                let mut player = crate::audio::Player::new(&name);
                let shared =
                    Shared { out: &out, fb: &fb, pending: &pending, resizable: &resizable, sound: &sound, clip: &clip, files: &files, tx: &tx };
                let result = reader(stdout, shared, &mut player, &mut ready);
                clip.peer.close();
                player.end();
                files.serving.lock().unwrap().take();
                sound.recorder.lock().unwrap().stop();
                let _ = child.lock().unwrap().wait();
                // stderr's last lines arrive just after stdout closes.
                std::thread::sleep(Duration::from_millis(200));
                let reason = if closing.load(Ordering::Relaxed) {
                    None
                } else {
                    let said = lines.lock().unwrap().iter().rev().find(|l| !l.starts_with("Starting") && !l.starts_with("Waiting")).cloned();
                    let said = said.map(|l| l.strip_prefix("entanglement: ").unwrap_or(&l).to_string());
                    match (ready, result) {
                        (false, Err(e)) => Some(said.unwrap_or_else(|| format!("{e:#}"))),
                        (false, Ok(())) => Some(said.unwrap_or_else(|| "The connection closed.".into())),
                        (true, Err(e)) if !is_eof(&e) => Some(format!("The connection broke: {e:#}")),
                        (true, _) => Some(said.unwrap_or_else(|| "The session has ended or the connection closed.".into())),
                    }
                };
                let _ = tx.send_blocking(Event::Closed(reason));
            });
        }
        Ok(Connection { target, child, out, fb, pending, closing, resizable, sound: sound_state, clip, files, askpass })
    }

    pub fn key(&self, keysym: u32, down: bool) {
        let _ = self.out.send(rfb::key_event(keysym, down));
    }

    pub fn pointer(&self, mask: u8, x: u16, y: u16) {
        let _ = self.out.send(rfb::pointer_event(mask, x, y));
    }

    /// The session's keyboard layout becomes this (XKB code).
    pub fn set_layout(&self, code: &str) {
        let _ = self.out.send(rfb::layout(code));
    }

    /// The session's scale becomes this (percent).
    pub fn set_scale(&self, percent: u16) {
        let _ = self.out.send(rfb::scale(percent));
    }

    /// Plays the session's sound or not.
    /// A new picture quality (`rfb::PICTURE`'s name): the server is told
    /// straight away.
    pub fn set_picture(&self, name: &str) {
        rfb::set_picture(name);
        let _ = self.out.send(rfb::set_encodings());
    }

    pub fn set_sound(&self, on: bool) {
        self.sound.wanted.store(on, Ordering::Relaxed);
        if self.sound.offered.load(Ordering::Relaxed) {
            let _ = self.out.send(rfb::sound_on(on));
        }
    }

    /// The client copied something, its copy number `copy`: the session
    /// gets the text (unless it is what the session itself copied last),
    /// and is told of the other formats.
    pub fn copy(&self, copy: u32, text: Option<String>, mut formats: u8) {
        let text = text.filter(|t| t.len() <= crate::clipboard::MAX_TEXT);
        if text.is_none() {
            formats &= !every::TEXT;
        }
        if formats == 0 || (text.is_none() && self.clip.plain.load(Ordering::Relaxed)) {
            return;
        }
        {
            let mut t = self.clip.text.lock().unwrap();
            if formats == every::TEXT && *t == text {
                return;
            }
            *t = text;
            *self.clip.copy.lock().unwrap() = (copy, formats);
        }
        self.clip.pending.store(true, Ordering::Relaxed);
        self.clip.announce(&self.out);
    }

    /// Shares `folder` with the session (instead of the one shared), or
    /// stops sharing.
    pub fn set_folder(&self, folder: Option<PathBuf>, tx: &async_channel::Sender<Event>) {
        *self.files.folder.lock().unwrap() = folder;
        self.files.update(&self.out, tx);
    }

    /// The session may only read the shared folder (or also change it):
    /// a folder being shared is shared again.
    pub fn set_read_only(&self, on: bool, tx: &async_channel::Sender<Event>) {
        if self.files.read_only.swap(on, Ordering::Relaxed) != on && self.files.folder.lock().unwrap().is_some() {
            self.files.update(&self.out, tx);
        }
    }

    /// The server can mount shared folders.
    pub fn can_share(&self) -> bool {
        self.files.offered.load(Ordering::Relaxed)
    }

    /// Lets the session use the microphone (when it asks) or not.
    pub fn set_mic(&self, on: bool) {
        self.sound.mic_allowed.store(on, Ordering::Relaxed);
        self.sound.update_mic(&self.out);
    }

    pub fn can_resize(&self) -> bool {
        self.resizable.load(Ordering::Relaxed)
    }

    /// Asks the server to make the screen `width`×`height`.
    pub fn request_size(&self, width: u16, height: u16) {
        let _ = self.out.send(rfb::set_desktop_size(width, height));
    }

    /// The remote screen's size now.
    pub fn size(&self) -> (usize, usize) {
        let fb = self.fb.lock().unwrap();
        (fb.width, fb.height)
    }

    /// The current screen and the areas changed since the last call (and
    /// lets the next change be announced).
    pub fn take_frame(&self) -> Frame {
        self.pending.store(false, Ordering::Release);
        let mut fb = self.fb.lock().unwrap();
        let dirty = std::mem::take(&mut fb.dirty);
        Frame { width: fb.width, height: fb.height, data: fb.data.clone(), dirty }
    }

    /// Closes the connection; the session goes on on the server.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
        let _ = self.child.lock().unwrap().kill();
    }

    /// Logs out of the session on the server (`entanglement-connect --end`).
    /// Runs in the background; the connection then closes by itself.
    pub fn end_session(&self, tx: async_channel::Sender<Event>) {
        let cmd = self.target.ssh(&["entanglement-connect".into(), "--end".into()], &self.askpass.path);
        std::thread::spawn(move || {
            let result = cmd.and_then(|mut c| Ok(c.stdin(Stdio::null()).output()?));
            match result {
                Ok(o) if o.status.success() => {}
                Ok(o) => {
                    let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
                    let _ = tx.send_blocking(Event::Status(format!("Could not log out: {e}")));
                }
                Err(e) => {
                    let _ = tx.send_blocking(Event::Status(format!("Could not log out: {e:#}")));
                }
            }
        });
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}

/// ENTANGLEMENT_CLIENT's value: this client's version and system (only
/// harmless characters, so it can go in single quotes).
fn client_description() -> String {
    let os = std::fs::read_to_string("/etc/os-release").or_else(|_| std::fs::read_to_string("/usr/lib/os-release")).unwrap_or_default();
    entanglement_server::records::client_value(&[
        ("viewer", "client"),
        ("version", env!("CARGO_PKG_VERSION")),
        ("system", &entanglement_server::systems::pretty_name(&os)),
    ])
}

const SERVER_INFO: [&str; 2] = ["entanglement-connect", "--server-info"];

/// `entanglement-connect --server-info`'s outcome: the report, or why
/// there is none.
fn server_info_result(ok: bool, out: &str, err: &str) -> Result<String, String> {
    if ok && entanglement_server::systems::ServerInfo::parse(out).is_some() {
        return Ok(out.to_string());
    }
    if err.contains("unknown option") {
        return Err("This server's Entanglement is too old to tell what it offers (0.1.8 or newer can).".into());
    }
    let said = err
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .map(|l| l.strip_prefix("entanglement: ").unwrap_or(l).to_string());
    Err(said.unwrap_or_else(|| "The server did not answer.".into()))
}

impl Connection {
    /// Asks the server what it offers, in the background, over this
    /// connection's login (no password asked again); the answer comes as
    /// `Event::ServerInfo`.
    pub fn check_server(&self, tx: async_channel::Sender<Event>) {
        let remote: Vec<String> = SERVER_INFO.iter().map(|s| s.to_string()).collect();
        let cmd = self.target.ssh(&remote, &self.askpass.path);
        let server = self.target.server.clone();
        std::thread::spawn(move || {
            let result = match cmd.and_then(|mut c| Ok(c.stdin(Stdio::null()).output()?)) {
                Ok(o) => server_info_result(o.status.success(), &String::from_utf8_lossy(&o.stdout), &String::from_utf8_lossy(&o.stderr)),
                Err(e) => Err(format!("{e:#}")),
            };
            let _ = tx.send_blocking(Event::ServerInfo { server, result });
        });
    }
}

/// A "Check Server" in progress: its own ssh login (questions come as
/// `Event::Ask`), the answer as `Event::ServerInfo`. Dropping it cancels it.
pub struct Check {
    child: Arc<Mutex<Child>>,
    _askpass: AskpassServer,
}

impl Check {
    pub fn start(target: Target, tx: async_channel::Sender<Event>) -> Result<Check> {
        let askpass = AskpassServer::start(tx.clone())?;
        let remote: Vec<String> = SERVER_INFO.iter().map(|s| s.to_string()).collect();
        let mut child = target.ssh(&remote, &askpass.path)?.spawn().context("cannot run ssh (is OpenSSH's client installed?)")?;
        drop(child.stdin.take());
        let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let child = Arc::new(Mutex::new(child));
        let waited = child.clone();
        let server = target.server;
        std::thread::spawn(move || {
            let e = std::thread::spawn(move || {
                let mut s = String::new();
                let _ = err.read_to_string(&mut s);
                s
            });
            let mut o = String::new();
            let _ = out.read_to_string(&mut o);
            let e = e.join().unwrap_or_default();
            // Not locked while reading: cancelling kills it meanwhile.
            let ok = waited.lock().unwrap().wait().is_ok_and(|s| s.success());
            let _ = tx.send_blocking(Event::ServerInfo { server, result: server_info_result(ok, &o, &e) });
        });
        Ok(Check { child, _askpass: askpass })
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        // Locked: ssh has finished and is being waited for.
        if let Ok(mut c) = self.child.try_lock() {
            let _ = c.kill();
        }
    }
}

fn is_eof(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)
}

fn writer(mut stdin: ChildStdin, rx: mpsc::Receiver<Vec<u8>>) {
    while let Ok(mut m) = rx.recv() {
        // Send what has piled up in one write.
        while let Ok(more) = rx.try_recv() {
            m.extend(more);
        }
        if stdin.write_all(&m).and_then(|_| stdin.flush()).is_err() {
            break;
        }
    }
}

/// What the reader shares with the rest of the connection.
#[derive(Clone, Copy)]
struct Shared<'a> {
    out: &'a mpsc::Sender<Vec<u8>>,
    fb: &'a Mutex<Framebuffer>,
    pending: &'a AtomicBool,
    resizable: &'a AtomicBool,
    sound: &'a SoundState,
    clip: &'a Arc<ClipState>,
    files: &'a FileState,
    tx: &'a async_channel::Sender<Event>,
}

/// The session copied `text`: it goes on the client's clipboard.
fn session_copied(clip: &ClipState, tx: &async_channel::Sender<Event>, text: String) {
    *clip.text.lock().unwrap() = Some(text.clone());
    clip.pending.store(false, Ordering::Relaxed);
    let _ = tx.send_blocking(Event::Clipboard { text: Some(text), formats: every::TEXT, offer: 0, peer: clip.peer.clone() });
}

fn reader(stdout: std::process::ChildStdout, shared: Shared, player: &mut crate::audio::Player, ready: &mut bool) -> Result<()> {
    let Shared { out, fb, pending, resizable, sound, clip, files, tx } = shared;
    let mut r = BufReader::with_capacity(256 * 1024, stdout);
    let init = rfb::handshake(&mut r, &mut |m| {
        let _ = out.send(m);
    })?;
    *fb.lock().unwrap() = Framebuffer::new(init.width, init.height);
    let _ = out.send(rfb::setup(init.width, init.height));
    *ready = true;
    let _ = tx.send_blocking(Event::Ready { name: init.name });
    let mut decoders = Decoders::default();
    // Continuous updates are on: no request after each update.
    let mut continuous = false;
    // The session's sound as Opus (made when it first comes).
    let mut opus_dec: Option<opus::Decoder> = None;
    let mut opus_pcm = vec![0i16; 5760 * 2];
    loop {
        match rfb::read_message(&mut r, fb, &mut decoders)? {
            ServerMessage::Update { resized, size_reply, cursor, sound: offered } => {
                // No Extended Clipboard by the first update: the old way.
                if !clip.every_format.load(Ordering::Relaxed) && clip.caps.load(Ordering::Relaxed) == 0 && !clip.plain.swap(true, Ordering::Relaxed) {
                    clip.announce(out);
                }
                if offered && !sound.offered.swap(true, Ordering::Relaxed) {
                    let _ = out.send(rfb::sound_format(crate::audio::CHANNELS, crate::audio::RATE));
                    if sound.wanted.load(Ordering::Relaxed) {
                        let _ = out.send(rfb::sound_on(true));
                    }
                }
                if let Some(c) = cursor {
                    let _ = tx.send_blocking(Event::Cursor(c));
                }
                if let Some((reason, status)) = size_reply {
                    resizable.store(true, Ordering::Relaxed);
                    if reason == 1 && status != 0 {
                        let _ = tx.send_blocking(Event::ResizeRefused(status));
                    }
                }
                let (w, h) = {
                    let f = fb.lock().unwrap();
                    (f.width, f.height)
                };
                // Ask for the next change straight away: the server sends
                // it when there is one. With continuous updates it sends
                // them anyway (a new size is asked for whole, still).
                if !continuous || resized {
                    let _ = out.send(rfb::update_request(!resized, w, h));
                }
                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = tx.send_blocking(Event::Update);
                }
            }
            ServerMessage::Bell => {
                let _ = tx.send_blocking(Event::Bell);
            }
            ServerMessage::Sound(s) => match s {
                rfb::Sound::Begin => player.begin(),
                // Sound that was on its way when it was turned off is not
                // played.
                rfb::Sound::Data(d) if sound.wanted.load(Ordering::Relaxed) => player.play(d),
                rfb::Sound::Data(_) => {}
                rfb::Sound::Opus(p) if sound.wanted.load(Ordering::Relaxed) => {
                    if opus_dec.is_none() {
                        opus_dec = Some(opus::Decoder::new(crate::audio::RATE, opus::Channels::Stereo)?);
                    }
                    match opus_dec.as_mut().unwrap().decode(&p, &mut opus_pcm, false) {
                        Ok(n) => player.play(opus_pcm[..n * 2].iter().flat_map(|s| s.to_le_bytes()).collect()),
                        Err(e) => eprintln!("sound: a bad Opus packet: {e}"),
                    }
                }
                rfb::Sound::Opus(_) => {}
                rfb::Sound::End => player.end(),
            },
            ServerMessage::Microphone(on) => {
                eprintln!("the session {} the microphone", if on { "asks for" } else { "no longer uses" });
                sound.mic_asked.store(on, Ordering::Relaxed);
                sound.update_mic(out);
            }
            ServerMessage::CutText(text) => session_copied(clip, tx, crate::clipboard::from_latin1(&text)),
            ServerMessage::Clipboard { flags, payload } => {
                use crate::clipboard::*;
                let text = flags & TEXT != 0;
                match action(flags) {
                    CAPS => {
                        clip.caps.store(flags, Ordering::Relaxed);
                        clip.plain.store(false, Ordering::Relaxed);
                        let _ = out.send(caps());
                        clip.announce(out);
                    }
                    NOTIFY if text => {
                        let _ = out.send(message(REQUEST | TEXT, &[]));
                    }
                    REQUEST if text => {
                        if let Some(t) = clip.text.lock().unwrap().clone() {
                            let _ = out.send(provide(&t));
                        }
                    }
                    PEEK => {
                        let has = clip.text.lock().unwrap().is_some();
                        let _ = out.send(message(NOTIFY | if has { TEXT } else { 0 }, &[]));
                    }
                    PROVIDE if text => match read_provide(&payload) {
                        Some(t) => session_copied(clip, tx, t),
                        None => eprintln!("the session's clipboard text could not be read"),
                    },
                    _ => {}
                }
            }
            ServerMessage::RichClipboard { kind, data } => {
                if let Some(said) = clip.peer.received(kind, &data) {
                    clip.said(said, out, tx);
                }
            }
            ServerMessage::OpusOffered => sound.opus.store(true, Ordering::Relaxed),
            ServerMessage::LayoutOffered => {
                let _ = tx.send_blocking(Event::LayoutOffered);
            }
            ServerMessage::ScaleOffered => {
                let _ = tx.send_blocking(Event::ScaleOffered);
            }
            ServerMessage::FilesOffered => {
                files.offered.store(true, Ordering::Relaxed);
                files.update(out, tx);
            }
            ServerMessage::FileData(id, data) => {
                let mut serving = files.serving.lock().unwrap();
                if let Some((sid, server)) = &mut *serving
                    && *sid == id
                    && !server.data(&data)
                {
                    *serving = None;
                    let _ = out.send(rfb::unshare(id));
                }
            }
            ServerMessage::FileStatus { id, mounted, text } => {
                let current = files.serving.lock().unwrap().as_ref().is_some_and(|(sid, _)| *sid == id);
                if current {
                    if !mounted {
                        files.serving.lock().unwrap().take();
                    }
                    let _ = tx.send_blocking(Event::Folder(if mounted { Ok(text) } else { Err(text) }));
                }
            }
            ServerMessage::EndOfContinuous => {
                // Offered: turned on (pictures without waiting a round
                // trip for each). After that, the server stopped them:
                // back to asking.
                if !continuous {
                    let (w, h) = {
                        let f = fb.lock().unwrap();
                        (f.width, f.height)
                    };
                    let _ = out.send(rfb::continuous_updates(true, w, h));
                    continuous = true;
                } else {
                    continuous = false;
                    let (w, h) = {
                        let f = fb.lock().unwrap();
                        (f.width, f.height)
                    };
                    let _ = out.send(rfb::update_request(true, w, h));
                }
            }
            ServerMessage::Fence { flags, payload } => {
                // Answered once everything before it is read (and
                // decoded): the server measures round trips with them.
                if flags & rfb::FENCE_REQUEST != 0 {
                    let _ = out.send(rfb::fence(flags & rfb::FENCE_BLOCKS, &payload));
                }
            }
            ServerMessage::Quality(text) => {
                let _ = tx.send_blocking(Event::Quality(crate::quality::Quality::parse(&text)));
            }
            ServerMessage::Other => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_description_is_safe_to_quote() {
        let d = client_description();
        assert!(d.starts_with("viewer=client;version=") && !d.contains('\''));
    }

    #[test]
    fn server_info_answers() {
        let report = "version = 0.1.8\nsystem = Fedora\ndefault = gnome\ngnome.usable = true\n";
        assert_eq!(server_info_result(true, report, ""), Ok(report.to_string()));
        let old = "entanglement: unknown option --server-info\n\nUsage: entanglement-connect ...\n";
        assert!(server_info_result(false, "", old).unwrap_err().contains("too old"));
        assert_eq!(server_info_result(false, "", "bash: line 1: entanglement-connect: command not found\n"), Err("bash: line 1: entanglement-connect: command not found".into()));
        assert_eq!(server_info_result(true, "nonsense", ""), Err("The server did not answer.".into()));
    }

    fn hp(s: &str) -> (String, Option<u16>) {
        Target { server: s.into(), user: String::new() }.host_port().unwrap()
    }

    #[test]
    fn server_addresses() {
        assert_eq!(hp("example.org"), ("example.org".into(), None));
        assert_eq!(hp("example.org:2222"), ("example.org".into(), Some(2222)));
        assert_eq!(hp("[::1]:22"), ("::1".into(), Some(22)));
        assert_eq!(hp("[::1]"), ("::1".into(), None));
        assert_eq!(hp("fe80::1"), ("fe80::1".into(), None));
        assert!(Target { server: "host:abc".into(), user: String::new() }.host_port().is_err());
    }
}
