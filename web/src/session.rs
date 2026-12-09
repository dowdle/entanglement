//! One web login: the WebSocket at /connect.
//!
//! The page sends `{"type":"login", user, password, desktop, width,
//! height}`. The service runs `ssh USER@localhost entanglement-connect`;
//! ssh asks for the password through SSH_ASKPASS (this program again),
//! which is answered with the one given; other questions go to the page as
//! `{"type":"ask"}` and come back as `{"type":"answer"}`. ssh's and
//! entanglement-connect's messages go to the page as `{"type":"status"}`.
//! When VNC starts, the page gets `{"type":"ready"}`, hands the WebSocket to
//! noVNC and says `{"type":"start"}`; from then on binary messages carry
//! VNC both ways, and the page may send `{"type":"logout"}`.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::Role;

use crate::{Ctx, Request};

pub const ASKPASS_SOCKET: &str = "ENTANGLEMENT_WEB_ASKPASS";
/// What ssh calls the server in known_hosts.
const HOST_ALIAS: &str = "entanglement-localhost";
/// How long a login may take (with the user answering questions).
const LOGIN_TIME: Duration = Duration::from_secs(180);

/// known_hosts for logging in to this computer: its own host keys.
pub fn write_known_hosts(state: &Path) -> Result<()> {
    let mut lines = String::new();
    for e in std::fs::read_dir("/etc/ssh").context("/etc/ssh")?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("ssh_host_") && name.ends_with("_key.pub")
            && let Ok(k) = std::fs::read_to_string(e.path())
        {
            let mut parts = k.split_whitespace();
            if let (Some(kind), Some(key)) = (parts.next(), parts.next()) {
                lines.push_str(&format!("{HOST_ALIAS} {kind} {key}\n"));
            }
        }
    }
    if lines.is_empty() {
        bail!("no SSH host keys in /etc/ssh (is the SSH server installed?)");
    }
    std::fs::write(state.join("known_hosts"), lines)?;
    Ok(())
}

/// The askpass side: ssh runs `entanglement-web PROMPT`; it asks the
/// service through the socket and prints the answer.
pub fn askpass_main(socket: &std::ffi::OsStr, prompt: &str) -> i32 {
    use std::io::{Read, Write};
    let ask = || -> std::io::Result<Option<String>> {
        let mut s = std::os::unix::net::UnixStream::connect(socket)?;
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
        _ => 1,
    }
}

/// A question from ssh.
struct Question {
    prompt: String,
    /// A yes/no question (a new host key; never expected here).
    confirm: bool,
    reply: oneshot::Sender<Option<String>>,
}

/// The askpass socket of one login; removed when dropped.
struct Askpass {
    path: PathBuf,
}

impl Askpass {
    fn start(dir: &Path, id: u64, tx: mpsc::Sender<Question>) -> Result<Askpass> {
        let path = dir.join(format!("askpass-{id}"));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut text = String::new();
                if s.read_to_string(&mut text).await.is_err() {
                    continue;
                }
                let (kind, prompt) = text.split_once('\n').unwrap_or(("", &text));
                let (reply, answer) = oneshot::channel();
                let q = Question { prompt: prompt.trim().to_string(), confirm: kind == "confirm" || prompt.contains("(yes/no"), reply };
                if tx.send(q).await.is_err() {
                    break;
                }
                let a = answer.await.ok().flatten();
                let _ = s.write_all(a.map_or("0".into(), |a| format!("1{a}")).as_bytes()).await;
            }
        });
        Ok(Askpass { path })
    }
}

impl Drop for Askpass {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A plain user name (ssh takes it as an argument).
fn valid_user(u: &str) -> bool {
    !u.is_empty() && u.len() <= 64 && !u.starts_with('-') && u.chars().all(|c| c.is_alphanumeric() || "._-@".contains(c))
}

/// ssh to this computer as `user`, sharing its connection through
/// `control` (for logging out).
pub(crate) fn ssh(ctx: &Ctx, user: &str, control: &Path, askpass: Option<&Path>, remote: &[String]) -> Result<Command> {
    let mut c = Command::new("ssh");
    c.arg("-T");
    for o in [
        "BatchMode=no",
        "StrictHostKeyChecking=yes",
        "GlobalKnownHostsFile=/dev/null",
        "PubkeyAuthentication=no",
        "HostbasedAuthentication=no",
        "GSSAPIAuthentication=no",
        "PreferredAuthentications=keyboard-interactive,password",
        "NumberOfPasswordPrompts=1",
        "IdentityAgent=none",
        "ForwardAgent=no",
        "ClearAllForwardings=yes",
        "ConnectTimeout=20",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=4",
        "LogLevel=ERROR",
        "ControlPersist=no",
    ] {
        c.arg("-o").arg(o);
    }
    c.arg("-o").arg(format!("HostKeyAlias={HOST_ALIAS}"));
    c.arg("-o").arg(format!("UserKnownHostsFile={}", ctx.state.join("known_hosts").display()));
    c.arg("-o").arg(format!("ControlMaster={}", if askpass.is_some() { "yes" } else { "no" }));
    c.arg("-o").arg(format!("ControlPath={}", control.display()));
    c.args(["-p", &ctx.config.ssh_port.to_string(), "-l", user, "localhost", "--"]).args(remote);
    c.env("HOME", &ctx.state).env_remove("SSH_AUTH_SOCK").env_remove("DISPLAY");
    match askpass {
        Some(a) => {
            c.env("SSH_ASKPASS", std::env::current_exe()?).env("SSH_ASKPASS_REQUIRE", "force").env(ASKPASS_SOCKET, a);
        }
        None => {
            c.env("SSH_ASKPASS_REQUIRE", "never");
        }
    }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    Ok(c)
}

type Ws<S> = WebSocketStream<S>;

/// The WebSocket handshake (None: refused).
pub async fn upgrade<S>(mut s: S, rest: Vec<u8>, req: &Request) -> Result<Option<Ws<S>>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // Only this site's own page (a page elsewhere cannot use the
    // browser's way in).
    let host = req.header("Host").unwrap_or("");
    let origin_ok = req.header("Origin").is_some_and(|o| o.strip_prefix("https://") == Some(host));
    let key = req.header("Sec-WebSocket-Key");
    let (Some(key), true) = (key, origin_ok) else {
        s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(None);
    };
    let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
    s.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes())
        .await?;
    Ok(Some(WebSocketStream::from_partially_read(s, rest, Role::Server, None).await))
}

async fn send<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut Ws<S>, v: Value) -> Result<()> {
    ws.send(Message::text(v.to_string())).await?;
    Ok(())
}

/// The next JSON message from the page (None: it closed).
async fn next_json<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut Ws<S>) -> Result<Option<Value>> {
    while let Some(m) = ws.next().await {
        match m? {
            Message::Text(t) => return Ok(Some(serde_json::from_str(&t).context("not JSON")?)),
            Message::Close(_) => return Ok(None),
            _ => {}
        }
    }
    Ok(None)
}

/// The start of the command a login runs: entanglement-connect, told
/// what the browser said about itself and its address (for the server's
/// connection records, when they are on; servers ignore what they do not
/// know).
fn remote_start(client: &Value, ip: IpAddr) -> Vec<String> {
    let mut fields = vec![("viewer", "web".to_string())];
    for k in ["browser", "os", "screen", "pixel_ratio", "language", "time_zone", "h264", "microphone"] {
        if let Some(v) = client[k].as_str() {
            fields.push((k, v.to_string()));
        }
    }
    let fields: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let ip = ip.to_canonical();
    vec![
        "env".into(),
        format!("ENTANGLEMENT_CLIENT='{}'", entanglement_server::records::client_value(&fields)),
        format!("ENTANGLEMENT_FROM={}", entanglement_server::records::clean(&ip.to_string())),
        "entanglement-connect".into(),
    ]
}

pub async fn login<S>(mut ws: Ws<S>, ip: IpAddr, ctx: Arc<Ctx>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Some(m) = tokio::time::timeout(LOGIN_TIME, next_json(&mut ws)).await?? else { return Ok(()) };
    if m["type"] != "login" {
        bail!("expected a login");
    }
    let user = m["user"].as_str().unwrap_or("").trim().to_string();
    let mut password = m["password"].as_str().map(str::to_string);
    if !valid_user(&user) {
        send(&mut ws, json!({"type": "error", "text": "That is not a valid user name."})).await?;
        let _ = ws.close(None).await;
        return Ok(());
    }
    let Some(delay) = ctx.login_delay(ip) else {
        eprintln!("{ip}: login as {user} refused: too many failed logins");
        send(&mut ws, json!({"type": "error", "text": "Too many failed logins from your address. Try again later."})).await?;
        let _ = ws.close(None).await;
        return Ok(());
    };
    tokio::time::sleep(delay).await;

    let mut remote = remote_start(&m["client"], ip);
    let (w, h) = (m["width"].as_u64().unwrap_or(0), m["height"].as_u64().unwrap_or(0));
    if (320..=8192).contains(&w) && (200..=8192).contains(&h) {
        remote.extend(["--size".into(), format!("{w}x{h}")]);
    }
    if let Some(d @ ("gnome" | "plasma")) = m["desktop"].as_str() {
        remote.extend(["--desktop".into(), d.into()]);
    }

    static N: AtomicU64 = AtomicU64::new(0);
    let id = N.fetch_add(1, Ordering::Relaxed);
    // Its own control socket: no other login can use this one's.
    let control = ctx.runtime.join(format!("ssh-{id}"));
    // ssh is killed when the login ends, so its socket is removed here.
    struct Remove(PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _remove = Remove(control.clone());
    let (qtx, mut questions) = mpsc::channel(4);
    let askpass = Askpass::start(&ctx.runtime, id, qtx)?;
    let mut child = ssh(&ctx, &user, &control, Some(&askpass.path), &remote)?.spawn().context("cannot run ssh")?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (ltx, mut lines) = mpsc::unbounded_channel::<String>();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    tokio::spawn(async move {
        while let Ok(Some(l)) = stderr.next_line().await {
            if ltx.send(l).is_err() {
                break;
            }
        }
    });

    // Until VNC starts: questions, messages, the page's answers.
    let mut hello = [0u8; 12];
    let mut last_line = String::new();
    let mut waiting: Option<oneshot::Sender<Option<String>>> = None;
    let started = {
        let ready = stdout.read_exact(&mut hello);
        tokio::pin!(ready);
        let deadline = tokio::time::sleep(LOGIN_TIME);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                r = &mut ready => break r.is_ok(),
                Some(q) = questions.recv() => {
                    if q.confirm {
                        let _ = q.reply.send(None);
                    } else if q.prompt.to_lowercase().contains("password") {
                        // Asked again (by ssh's other method): it was wrong.
                        let _ = q.reply.send(password.take());
                    } else {
                        send(&mut ws, json!({"type": "ask", "prompt": q.prompt, "secret": true})).await?;
                        waiting = Some(q.reply);
                    }
                }
                Some(l) = lines.recv() => {
                    let l = l.trim();
                    let l = l.strip_prefix("entanglement: ").unwrap_or(l);
                    if !l.is_empty() {
                        last_line = l.to_string();
                        send(&mut ws, json!({"type": "status", "text": l})).await?;
                    }
                }
                m = next_json(&mut ws) => match m? {
                    Some(m) if m["type"] == "answer" => {
                        if let Some(w) = waiting.take() {
                            let _ = w.send(m["text"].as_str().map(str::to_string).filter(|_| m["cancel"] != true));
                        }
                    }
                    Some(_) => {}
                    None => return Ok(()),
                },
                _ = &mut deadline => break false,
            }
        }
    };
    drop(password);
    if !started || &hello != b"RFB 003.008\n" {
        let _ = child.wait().await;
        // The last messages arrive as ssh ends.
        while let Ok(Some(l)) = tokio::time::timeout(Duration::from_millis(300), lines.recv()).await {
            let l = l.trim();
            if !l.is_empty() {
                last_line = l.strip_prefix("entanglement: ").unwrap_or(l).to_string();
            }
        }
        let denied = last_line.contains("Permission denied");
        if denied {
            ctx.login_result(ip, false);
        }
        eprintln!("{ip}: login as {user} failed: {last_line}");
        let text = if denied {
            "Wrong user name or password.".to_string()
        } else if last_line.is_empty() {
            "The login did not succeed.".to_string()
        } else {
            last_line
        };
        send(&mut ws, json!({"type": "error", "text": text})).await?;
        let _ = ws.close(None).await;
        return Ok(());
    }
    ctx.login_result(ip, true);
    eprintln!("{ip}: {user} connected");
    // The page's way to the sound, while this login lasts.
    let (_ended, ended) = tokio::sync::watch::channel(());
    let ticket = crate::sound::new_ticket_name()?;
    ctx.tickets.lock().unwrap().insert(ticket.clone(), crate::sound::Ticket { user: user.clone(), control: control.clone(), ended });
    struct Forget<'a>(&'a Ctx, String);
    impl Drop for Forget<'_> {
        fn drop(&mut self) {
            self.0.tickets.lock().unwrap().remove(&self.1);
        }
    }
    let _forget = Forget(&ctx, ticket.clone());
    send(&mut ws, json!({"type": "ready", "sound": ticket})).await?;
    // The page hands the WebSocket to noVNC first.
    loop {
        match tokio::time::timeout(Duration::from_secs(30), next_json(&mut ws)).await?? {
            Some(m) if m["type"] == "start" => break,
            Some(_) => {}
            None => return Ok(()),
        }
    }

    // VNC both ways.
    let (mut sink, mut source) = ws.split();
    sink.send(Message::binary(hello.to_vec())).await?;
    let to_page = async {
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let n = stdout.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            sink.send(Message::binary(buf[..n].to_vec())).await?;
        }
        let _ = sink.close().await;
        anyhow::Ok(())
    };
    let from_page = async {
        while let Some(m) = source.next().await {
            match m? {
                Message::Binary(d) => stdin.write_all(&d).await?,
                Message::Text(t) => {
                    let m: Value = serde_json::from_str(&t).unwrap_or_default();
                    if m["type"] == "logout" {
                        eprintln!("{ip}: {user} logs out");
                        let mut c = ssh(&ctx, &user, &control, None, &["entanglement-connect".into(), "--end".into()])?;
                        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                        let _ = c.status().await;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        anyhow::Ok(())
    };
    let r = tokio::select! {
        r = to_page => r,
        r = from_page => r,
    };
    drop(stdin);
    let _ = child.kill().await;
    eprintln!("{ip}: {user} disconnected");
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_details_for_the_records() {
        let c = json!({"browser": "Firefox 140", "os": "Linux", "screen": "1920x1080", "evil": "x", "language": "en-US'; rm -rf ~"});
        let r = remote_start(&c, "::ffff:192.0.2.9".parse().unwrap());
        assert_eq!(r[0], "env");
        assert_eq!(r[1], "ENTANGLEMENT_CLIENT='viewer=web;browser=Firefox 140;os=Linux;screen=1920x1080;language=en-US rm -rf'");
        assert_eq!(r[2], "ENTANGLEMENT_FROM=192.0.2.9");
        assert_eq!(r[3], "entanglement-connect");
    }

    #[test]
    fn user_names() {
        assert!(valid_user("alice"));
        assert!(valid_user("first.last@AD"));
        for bad in ["", "-oProxyCommand=x", "a b", "a;b", "a\nb", &"x".repeat(65)] {
            assert!(!valid_user(bad), "{bad:?}");
        }
    }
}
