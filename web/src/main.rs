//! entanglement-web: web access to Entanglement desktop sessions.
//!
//! Serves a login page over HTTPS and the desktop in the browser (noVNC,
//! from the system's package). A login opens a WebSocket: the service runs
//! `ssh USER@localhost entanglement-connect` with the user's password
//! (answering ssh's questions through SSH_ASKPASS, and passing any other
//! question, such as a one-time code, to the page), so this computer's SSH
//! server decides who may log in, and the service needs no privileges of
//! its own. Once the session is there, the WebSocket carries VNC both ways.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

mod session;
mod sound;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use entanglement_server::systems::{DesktopInfo, Supported};
use entanglement_server::{Config, Desktop};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;

/// The page (index.html, entanglement.js, style.css).
const ASSETS: &str = "/usr/share/entanglement/web";
/// noVNC, as distributions package it.
const NOVNC: &str = "/usr/share/novnc";
/// The most requests' heads read.
const MAX_HEAD: usize = 16 << 10;
/// Logins and pages being served at once.
const MAX_CONNECTIONS: usize = 200;

pub struct Ctx {
    pub config: Config,
    assets: PathBuf,
    novnc: PathBuf,
    /// Files the service keeps (certificate, known_hosts).
    pub state: PathBuf,
    /// Its private runtime folder (askpass and ssh control sockets).
    pub runtime: PathBuf,
    /// Failed logins by address: how many, and the last one.
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    /// Logins' tickets for their sound connection.
    pub tickets: Mutex<HashMap<String, sound::Ticket>>,
}

impl Ctx {
    /// How long a login from `ip` must wait first (failed logins slow it
    /// down), or None if there were too many lately.
    pub fn login_delay(&self, ip: IpAddr) -> Option<Duration> {
        let mut f = self.failures.lock().unwrap();
        f.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(15 * 60));
        match f.get(&ip) {
            Some((n, _)) if *n >= 10 => None,
            Some((n, _)) => Some(Duration::from_secs((*n as u64).min(5))),
            None => Some(Duration::ZERO),
        }
    }

    pub fn login_result(&self, ip: IpAddr, ok: bool) {
        let mut f = self.failures.lock().unwrap();
        if ok {
            f.remove(&ip);
        } else {
            let e = f.entry(ip).or_insert((0, Instant::now()));
            *e = (e.0 + 1, Instant::now());
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Run by ssh as SSH_ASKPASS.
    if let Some(socket) = std::env::var_os(session::ASKPASS_SOCKET) {
        std::process::exit(session::askpass_main(&socket, args.get(1).map_or("", |s| s.as_str())));
    }
    if args.len() > 1 {
        eprintln!("Usage: entanglement-web\n\nServes Entanglement's web access (started by entanglement-web.service).");
        std::process::exit(if args[1] == "--help" || args[1] == "-h" { 0 } else { 2 });
    }
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    if let Err(e) = rt.block_on(run()) {
        eprintln!("entanglement-web: {e:#}");
        std::process::exit(1);
    }
}

fn env_dir(var: &str, default: &str) -> PathBuf {
    // systemd gives StateDirectory= and RuntimeDirectory= this way.
    std::env::var_os(var)
        .map(|v| PathBuf::from(v.to_string_lossy().split(':').next().unwrap_or("").to_string()))
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| default.into())
}

async fn run() -> Result<()> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let config = Config::load();
    let state = env_dir("STATE_DIRECTORY", "/var/lib/entanglement-web");
    let runtime = env_dir("RUNTIME_DIRECTORY", "/run/entanglement-web");
    for d in [&state, &runtime] {
        std::fs::create_dir_all(d).with_context(|| format!("cannot create {}", d.display()))?;
    }
    session::write_known_hosts(&state)?;
    let tls = TlsAcceptor::from(Arc::new(tls_config(&config, &state)?));
    let ctx = Arc::new(Ctx {
        assets: env_dir("ENTANGLEMENT_WEB_ASSETS", ASSETS),
        novnc: env_dir("ENTANGLEMENT_NOVNC", NOVNC),
        config,
        state,
        runtime,
        failures: Mutex::new(HashMap::new()),
        tickets: Mutex::new(HashMap::new()),
    });
    if !ctx.novnc.join("core/rfb.js").is_file() {
        eprintln!("warning: noVNC is not in {} (install the novnc package)", ctx.novnc.display());
    }
    let addr: IpAddr = ctx.config.web_address.parse().with_context(|| format!("web_address = {}", ctx.config.web_address))?;
    let listener = TcpListener::bind(SocketAddr::new(addr, ctx.config.web_port))
        .await
        .with_context(|| format!("cannot listen on port {}", ctx.config.web_port))?;
    eprintln!("listening on https://{}", listener.local_addr()?);
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(a) => a,
            Err(e) => {
                eprintln!("accept: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
        let (tls, ctx) = (tls.clone(), ctx.clone());
        tokio::spawn(async move {
            let _slot = slot;
            if let Err(e) = serve(stream, peer, tls, ctx).await
                && !quiet(&e)
            {
                eprintln!("{}: {e:#}", peer.ip());
            }
        });
    }
}

/// Errors browsers cause all the time (closed connections, refused
/// self-signed certificates).
fn quiet(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>().is_some_and(|e| {
            matches!(
                e.kind(),
                std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::TimedOut
            ) || e.to_string().contains("CertificateUnknown")
                || e.to_string().contains("BadCertificate")
        }) || c.downcast_ref::<tokio::time::error::Elapsed>().is_some()
    })
}

/// The configured certificate, or a self-signed one made once.
fn tls_config(config: &Config, state: &Path) -> Result<rustls::ServerConfig> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let (cert, key) = match (&config.web_certificate, &config.web_key) {
        (Some(c), Some(k)) => (c.clone(), k.clone()),
        (None, None) => {
            let (c, k) = (state.join("self-signed.crt"), state.join("self-signed.key"));
            if !c.exists() || !k.exists() {
                make_certificate(&c, &k)?;
            }
            (c, k)
        }
        _ => bail!("web_certificate and web_key go together"),
    };
    let certs: Vec<CertificateDer> = CertificateDer::pem_file_iter(&cert)
        .with_context(|| format!("cannot read {}", cert.display()))?
        .collect::<Result<_, _>>()
        .with_context(|| format!("cannot read {}", cert.display()))?;
    let key = PrivateKeyDer::from_pem_file(&key).with_context(|| format!("cannot read {}", key.display()))?;
    let mut c = rustls::ServerConfig::builder().with_no_client_auth().with_single_cert(certs, key)?;
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(c)
}

fn make_certificate(cert: &Path, key: &Path) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut names = vec!["localhost".to_string()];
    let host = hostname();
    if !host.is_empty() && host != "localhost" {
        names.insert(0, host);
    }
    let c = rcgen::generate_simple_self_signed(names.clone())?;
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(key)?.write_all(c.key_pair.serialize_pem().as_bytes())?;
    std::fs::write(cert, c.cert.pem())?;
    eprintln!("made a self-signed certificate for {} ({})", names.join(", "), cert.display());
    Ok(())
}

fn hostname() -> String {
    let mut b = [0u8; 256];
    if unsafe { libc::gethostname(b.as_mut_ptr().cast(), b.len()) } != 0 {
        return String::new();
    }
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// One request's head.
pub struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn has_token(&self, name: &str, token: &str) -> bool {
        self.header(name).is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    }
}

/// Reads a request's head (and returns what came after it).
async fn read_head<S: AsyncRead + Unpin>(s: &mut S, buf: &mut Vec<u8>) -> Result<Option<Request>> {
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..end]).into_owned();
            buf.drain(..end + 4);
            let mut lines = head.split("\r\n");
            let mut first = lines.next().unwrap_or("").split(' ');
            let (method, path) = (first.next().unwrap_or("").to_string(), first.next().unwrap_or("").to_string());
            let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
            return Ok(Some(Request { method, path, headers }));
        }
        if buf.len() > MAX_HEAD {
            bail!("request head too long");
        }
        let mut chunk = [0u8; 4096];
        let n = s.read(&mut chunk).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

async fn serve(stream: TcpStream, peer: SocketAddr, tls: TlsAcceptor, ctx: Arc<Ctx>) -> Result<()> {
    let _ = stream.set_nodelay(true);
    let mut s = tokio::time::timeout(Duration::from_secs(15), tls.accept(stream)).await??;
    let mut buf = Vec::new();
    loop {
        let Some(req) = tokio::time::timeout(Duration::from_secs(60), read_head(&mut s, &mut buf)).await?? else {
            return Ok(());
        };
        if req.has_token("Upgrade", "websocket") {
            let path = req.path.split('?').next().unwrap_or("");
            if path == "/connect" || path == "/sound" {
                let Some(ws) = session::upgrade(s, buf, &req).await? else { return Ok(()) };
                return if path == "/connect" { session::login(ws, peer.ip(), ctx).await } else { sound::run(ws, ctx).await };
            }
        }
        if req.method != "GET" && req.method != "HEAD" {
            respond(&mut s, 405, "text/plain", b"Not allowed\n", &req).await?;
        } else {
            match static_file(&ctx, &req.path).await {
                Some((ctype, body)) => respond(&mut s, 200, ctype, &body, &req).await?,
                None => respond(&mut s, 404, "text/plain", b"Not found\n", &req).await?,
            }
        }
        if req.has_token("Connection", "close") {
            return Ok(());
        }
    }
}

/// The file a path names: the page's own, or noVNC's (only its code).
fn file_for(ctx: &Ctx, path: &str) -> Option<PathBuf> {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let rel = path.strip_prefix('/')?;
    let (base, rel) = match rel {
        "" => (&ctx.assets, "index.html"),
        _ => match rel.strip_prefix("novnc/") {
            Some(r) if r.starts_with("core/") || r.starts_with("vendor/") => (&ctx.novnc, r),
            Some(_) => return None,
            None => (&ctx.assets, rel),
        },
    };
    // Plain names only: no "..", no hidden files, nothing encoded.
    if rel.split('/').any(|c| c.is_empty() || c.starts_with('.') || c.contains(['\\', '%', '\0'])) {
        return None;
    }
    Some(base.join(rel))
}

fn content_type(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

async fn static_file(ctx: &Ctx, path: &str) -> Option<(&'static str, Vec<u8>)> {
    match path.split(['?', '#']).next() {
        Some("/supported.json") => return Some(("application/json", supported_json())),
        Some("/about.json") => return Some(("application/json", about_json())),
        _ => {}
    }
    let file = file_for(ctx, path)?;
    let meta = tokio::fs::metadata(&file).await.ok()?;
    if !meta.is_file() || meta.len() > 8 << 20 {
        return None;
    }
    let mut body = tokio::fs::read(&file).await.ok()?;
    if file == ctx.assets.join("index.html") {
        let unusable: Vec<Desktop> = Desktop::ALL.into_iter().filter(|&d| !DesktopInfo::check(d).usable).collect();
        if !unusable.is_empty() {
            body = without_desktops(&body, &unusable);
        }
    }
    Some((content_type(&file), body))
}

/// The page without the choice of desktops this server cannot run (KDE
/// Plasma 5 on Enterprise Linux 9, one that is not installed).
fn without_desktops(page: &[u8], desktops: &[Desktop]) -> Vec<u8> {
    String::from_utf8_lossy(page)
        .lines()
        .filter(|l| !desktops.iter().any(|d| l.contains(&format!(r#"<option value="{}">"#, d.name()))))
        .flat_map(|l| [l, "\n"])
        .collect::<String>()
        .into_bytes()
}

/// /supported.json: the supported systems, and the desktops this server
/// offers. (Not its system or versions: anyone can load the page before
/// logging in.)
/// Who answers on this port, for tools such as VMpire that look for
/// Entanglement in a VM: the name and version only, no login needed.
fn about_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"name": "entanglement", "title": "Entanglement", "version": env!("CARGO_PKG_VERSION")}))
        .unwrap_or_default()
}

fn supported_json() -> Vec<u8> {
    let lists: Vec<_> = Supported::get()
        .0
        .into_iter()
        .map(|(title, items)| {
            serde_json::json!({"title": title, "items": items.into_iter().map(|(n, d)| serde_json::json!([n, d])).collect::<Vec<_>>()})
        })
        .collect();
    let desktops: Vec<_> = Desktop::ALL
        .into_iter()
        .map(DesktopInfo::check)
        .map(|d| serde_json::json!({"id": d.desktop.name(), "title": d.desktop.title(), "usable": d.usable, "note": d.note}))
        .collect();
    serde_json::to_vec(&serde_json::json!({"supported": lists, "desktops": desktops})).unwrap_or_default()
}

async fn respond<S: AsyncWrite + Unpin>(s: &mut S, status: u16, ctype: &str, body: &[u8], req: &Request) -> Result<()> {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'self'; img-src 'self' data: blob:; connect-src 'self' wss:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n\
         Cross-Origin-Opener-Policy: same-origin\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).await?;
    if req.method != "HEAD" {
        s.write_all(body).await?;
    }
    s.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            config: Config::default(),
            assets: "/a".into(),
            novnc: "/n".into(),
            state: "/s".into(),
            runtime: "/r".into(),
            failures: Mutex::new(HashMap::new()),
            tickets: Mutex::new(HashMap::new()),
        }
    }

    #[test]
    fn paths() {
        let c = ctx();
        let f = |p: &str| file_for(&c, p).map(|p| p.display().to_string());
        assert_eq!(f("/").as_deref(), Some("/a/index.html"));
        assert_eq!(f("/style.css?x=1").as_deref(), Some("/a/style.css"));
        assert_eq!(f("/novnc/core/rfb.js").as_deref(), Some("/n/core/rfb.js"));
        assert_eq!(f("/novnc/vendor/pako/lib/zlib/inflate.js").as_deref(), Some("/n/vendor/pako/lib/zlib/inflate.js"));
        for bad in ["/novnc/vnc.html", "/../etc/passwd", "/novnc/core/../../x", "/a//b", "/.hidden", "/%2e%2e/x", "x", "/novnc/core/"] {
            assert_eq!(f(bad), None, "{bad}");
        }
    }

    #[test]
    fn desktop_choices_removed() {
        let page = b"<select id=\"desktop\">\n  <option value=\"gnome\">GNOME</option>\n  <option value=\"plasma\">KDE Plasma</option>\n</select>\n";
        assert_eq!(without_desktops(page, &[Desktop::Plasma]), b"<select id=\"desktop\">\n  <option value=\"gnome\">GNOME</option>\n</select>\n");
        assert_eq!(without_desktops(page, &[Desktop::Gnome, Desktop::Plasma]), b"<select id=\"desktop\">\n</select>\n");
    }

    #[test]
    fn about() {
        let j: serde_json::Value = serde_json::from_slice(&about_json()).unwrap();
        assert_eq!(j["name"], "entanglement");
        assert_eq!(j["version"], env!("CARGO_PKG_VERSION"));
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let (kind, body) = rt.block_on(static_file(&ctx(), "/about.json?x")).unwrap();
        assert_eq!((kind, body), ("application/json", about_json()));
    }

    #[test]
    fn supported() {
        let j: serde_json::Value = serde_json::from_slice(&supported_json()).unwrap();
        assert_eq!(j["supported"][0]["title"], "Servers");
        assert!(j["supported"][0]["items"][0][0].as_str().unwrap().starts_with("Fedora"));
        assert_eq!(j["desktops"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn throttle() {
        let c = ctx();
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(c.login_delay(ip), Some(Duration::ZERO));
        for _ in 0..3 {
            c.login_result(ip, false);
        }
        assert_eq!(c.login_delay(ip), Some(Duration::from_secs(3)));
        for _ in 0..7 {
            c.login_result(ip, false);
        }
        assert_eq!(c.login_delay(ip), None);
        c.login_result(ip, true);
        assert_eq!(c.login_delay(ip), Some(Duration::ZERO));
    }

    #[tokio::test]
    async fn heads() {
        let mut input: &[u8] = b"GET /x HTTP/1.1\r\nHost: h\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\n\r\nrest";
        let mut buf = Vec::new();
        let r = read_head(&mut input, &mut buf).await.unwrap().unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.header("host")), ("GET", "/x", Some("h")));
        assert!(r.has_token("connection", "upgrade"));
        assert_eq!(buf, b"rest");
    }
}
