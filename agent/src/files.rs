//! Folders of the client computer, shared with the session.
//!
//! The client serves a folder with OpenSSH's `sftp-server` (shut in a
//! sandbox that holds only that folder) and sends its side of the SFTP
//! conversation in Entanglement messages; the agent mounts it with
//! `sshfs -o passive`, which talks SFTP on its standard input and output,
//! at `~/Entanglement/NAME`. The folder is unmounted when the viewer stops
//! sharing it or disconnects.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};

/// Where shared folders appear, in the user's home folder.
pub const FOLDER: &str = "Entanglement";

/// Whether this computer can mount shared folders (sshfs and FUSE).
/// The server's `folder_sharing` setting.
static ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn allow(on: bool) {
    ALLOWED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Folders can be shared: allowed, and sshfs is there.
pub fn available() -> bool {
    ALLOWED.load(std::sync::atomic::Ordering::Relaxed) && can_mount()
}

fn can_mount() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        let found = |name: &str| {
            std::env::var_os("PATH")
                .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
        };
        let ok = found("sshfs") && Path::new("/dev/fuse").exists();
        if !ok {
            eprintln!("shared folders: not offered (needs sshfs and /dev/fuse)");
        }
        ok
    })
}

/// A message to the viewer: (share, data) for SFTP data, or the status.
pub enum ToViewer {
    Data(u8, Vec<u8>),
    /// Mounted at the path (true), or ended with the reason (false).
    Status(u8, bool, String),
}

struct Share {
    child: Child,
    stdin: ChildStdin,
    mount: PathBuf,
}

/// The folders one viewer shares.
pub struct Shares {
    shares: Mutex<HashMap<u8, Share>>,
    send: Box<dyn Fn(ToViewer) + Send + Sync>,
}

impl Shares {
    pub fn new(send: impl Fn(ToViewer) + Send + Sync + 'static) -> Arc<Shares> {
        Arc::new(Shares { shares: Mutex::new(HashMap::new()), send: Box::new(send) })
    }

    /// The viewer shares a folder called `name` as `id`.
    pub fn start(self: &Arc<Self>, id: u8, name: &str) {
        self.stop(id);
        match self.mount(id, name) {
            Ok(path) => {
                eprintln!("shared folder {:?} mounted at {}", name, path.display());
                (self.send)(ToViewer::Status(id, true, path.display().to_string()));
            }
            Err(e) => {
                eprintln!("cannot mount the shared folder {name:?}: {e:#}");
                (self.send)(ToViewer::Status(id, false, format!("{e:#}")));
            }
        }
    }

    fn mount(self: &Arc<Self>, id: u8, name: &str) -> Result<PathBuf> {
        if !ALLOWED.load(std::sync::atomic::Ordering::Relaxed) {
            bail!("this server does not allow shared folders");
        }
        if !can_mount() {
            bail!("the server cannot mount folders");
        }
        let home = std::env::var_os("HOME").context("no home folder")?;
        let base = Path::new(&home).join(FOLDER);
        std::fs::create_dir_all(&base)?;
        let mount = free_mount_point(&base, &clean_name(name))?;
        std::fs::create_dir(&mount)?;
        let fs_name = format!("entanglement:{}", clean_name(name));
        let mut child = Command::new("sshfs")
            // The host is not used (passive); the path is sftp-server's
            // starting folder.
            .arg("entanglement:")
            .arg(&mount)
            .args(["-f", "-o", "passive", "-o", "idmap=user", "-o", &format!("fsname={fs_name}")])
            .args(["-o", "subtype=entanglement"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("sshfs")?;
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let me = Arc::downgrade(self);
        std::thread::Builder::new().name("share".into()).spawn(move || {
            let mut buf = vec![0u8; 64 << 10];
            loop {
                let n = match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let Some(s) = me.upgrade() else { return };
                (s.send)(ToViewer::Data(id, buf[..n].to_vec()));
            }
            // sshfs ended by itself (not by `stop`, which takes it away
            // first).
            if let Some(s) = me.upgrade()
                && let Some(share) = s.shares.lock().unwrap().remove(&id)
            {
                eprintln!("shared folder {} ended", share.mount.display());
                (s.send)(ToViewer::Status(id, false, "the folder was unmounted".into()));
                end(share);
            }
        })?;
        self.shares.lock().unwrap().insert(id, Share { child, stdin, mount: mount.clone() });
        Ok(mount)
    }

    /// SFTP data from the viewer's side.
    pub fn data(&self, id: u8, data: &[u8]) {
        let mut shares = self.shares.lock().unwrap();
        if let Some(s) = shares.get_mut(&id)
            && s.stdin.write_all(data).is_err()
        {
            let s = shares.remove(&id).unwrap();
            drop(shares);
            end(s);
        }
    }

    pub fn stop(&self, id: u8) {
        let s = self.shares.lock().unwrap().remove(&id);
        if let Some(s) = s {
            eprintln!("shared folder {} unmounted", s.mount.display());
            end(s);
        }
    }

    pub fn stop_all(&self) {
        let all: Vec<Share> = self.shares.lock().unwrap().drain().map(|(_, s)| s).collect();
        for s in all {
            eprintln!("shared folder {} unmounted", s.mount.display());
            end(s);
        }
    }
}

impl Drop for Shares {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// Unmounts, stops sshfs and takes the empty mount point away.
fn end(mut s: Share) {
    let _ = Command::new("fusermount3").arg("-u").arg("-z").arg(&s.mount).stderr(Stdio::null()).status();
    drop(s.stdin);
    let _ = s.child.kill();
    let _ = s.child.wait();
    let _ = std::fs::remove_dir(&s.mount);
}

/// A name that is one plain folder name.
fn clean_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).map(|c| if c == '/' { '-' } else { c }).take(80).collect();
    let n = n.trim().trim_start_matches('.').to_string();
    if n.is_empty() { "Shared folder".into() } else { n }
}

/// `base/name`, or `base/name (2)` and so on if that is taken. A folder
/// left mounted by an agent that died is unmounted first.
fn free_mount_point(base: &Path, name: &str) -> Result<PathBuf> {
    for i in 1..100 {
        let p = if i == 1 { base.join(name) } else { base.join(format!("{name} ({i})")) };
        if std::fs::symlink_metadata(&p).is_err() {
            return Ok(p);
        }
        if stale_mount(&p) {
            let _ = Command::new("fusermount3").arg("-u").arg("-z").arg(&p).stderr(Stdio::null()).status();
        }
        // An empty folder is taken (rmdir fails on anything else).
        if std::fs::remove_dir(&p).is_ok() {
            return Ok(p);
        }
    }
    bail!("no free folder name for {name:?} in {}", base.display())
}

/// A mount point whose sshfs is gone ("Transport endpoint is not
/// connected").
fn stale_mount(p: &Path) -> bool {
    matches!(std::fs::metadata(p), Err(e) if e.raw_os_error() == Some(libc::ENOTCONN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clean_name("Documents"), "Documents");
        assert_eq!(clean_name("../a/b"), "-a-b");
        assert_eq!(clean_name(" .. "), "Shared folder");
        assert_eq!(clean_name("x\ny"), "xy");
    }

    #[test]
    fn mount_points() {
        let base = std::env::temp_dir().join(format!("ent-files-test-{}", std::process::id()));
        std::fs::create_dir_all(base.join("Docs")).unwrap();
        std::fs::write(base.join("Docs/f"), "x").unwrap();
        std::fs::create_dir_all(base.join("Empty")).unwrap();
        assert_eq!(free_mount_point(&base, "Docs").unwrap(), base.join("Docs (2)"));
        assert_eq!(free_mount_point(&base, "Empty").unwrap(), base.join("Empty"));
        assert_eq!(free_mount_point(&base, "New").unwrap(), base.join("New"));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
