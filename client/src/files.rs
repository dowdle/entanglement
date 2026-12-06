//! Shares a folder of this computer with the session: OpenSSH's
//! `sftp-server` serves it, and the session mounts it (with sshfs) through
//! the connection.
//!
//! `sftp-server` itself would give the server every file this user can
//! read, so it runs in a bubblewrap sandbox that holds the system's
//! programs and libraries (read-only) and the shared folder, at /shared,
//! and nothing else of the user's: no home folder, no network.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use anyhow::{Context, Result, bail};

/// Where distributions keep sftp-server.
const SFTP_SERVERS: [&str; 4] =
    ["/usr/libexec/openssh/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/lib/ssh/sftp-server", "/usr/libexec/sftp-server"];

/// The folder inside the sandbox.
const INSIDE: &str = "/shared";

/// A folder being served.
pub struct FolderServer {
    child: Child,
    stdin: ChildStdin,
}

fn find_program(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

/// The name the session shows the folder under.
pub fn folder_name(folder: &Path) -> String {
    folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Shared folder".into())
}

impl FolderServer {
    /// Serves `folder`; what sftp-server says goes to `send` in pieces (it
    /// returns false once the connection is gone), then an empty piece when
    /// sftp-server ends.
    /// `read_only`: the session may only read it.
    pub fn start(folder: &Path, read_only: bool, send: impl Fn(&[u8]) -> bool + Send + 'static) -> Result<FolderServer> {
        let folder = folder.canonicalize().with_context(|| format!("cannot open {}", folder.display()))?;
        if !folder.is_dir() {
            bail!("{} is not a folder", folder.display());
        }
        let bwrap = find_program("bwrap").context("bubblewrap (bwrap) is needed to share a folder")?;
        let sftp = SFTP_SERVERS
            .iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .context("OpenSSH's sftp-server is needed to share a folder")?;
        let mut c = Command::new(bwrap);
        c.args(["--unshare-all", "--die-with-parent", "--new-session"]);
        c.args(["--ro-bind", "/usr", "/usr"]);
        // Merged /usr: /bin, /lib and so on point into it.
        for d in ["bin", "sbin", "lib", "lib64"] {
            let p = Path::new("/").join(d);
            match std::fs::read_link(&p) {
                Ok(target) => {
                    c.arg("--symlink").arg(target).arg(&p);
                }
                Err(_) if p.is_dir() => {
                    c.arg("--ro-bind").arg(&p).arg(&p);
                }
                Err(_) => {}
            }
        }
        for f in ["/etc/ld.so.cache", "/etc/passwd", "/etc/group", "/etc/nsswitch.conf", "/etc/localtime"] {
            c.args(["--ro-bind-try", f, f]);
        }
        c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
        // Read-only twice over: sftp-server refuses changes (-R), and the
        // folder is mounted read-only in the sandbox.
        c.arg(if read_only { "--ro-bind" } else { "--bind" }).arg(&folder).arg(INSIDE);
        c.args(["--chdir", INSIDE]);
        c.arg(sftp).args(["-d", INSIDE, "-l", "ERROR", "-e"]);
        if read_only {
            c.arg("-R");
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("cannot start bubblewrap")?;
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 << 10];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if !send(&buf[..n]) {
                            return;
                        }
                    }
                }
            }
            // An empty piece: sftp-server ended.
            send(&[]);
        });
        Ok(FolderServer { child, stdin })
    }

    /// What the session's sshfs says.
    pub fn data(&mut self, data: &[u8]) -> bool {
        self.stdin.write_all(data).is_ok()
    }
}

impl Drop for FolderServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
