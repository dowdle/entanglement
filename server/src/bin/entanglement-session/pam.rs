//! Opening and closing a PAM session (and with it a logind session through
//! pam_systemd), as a display manager does. The user has already logged in
//! through SSH, so there is no password: only the account checks
//! (expired, locked, nologin) and the session itself.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

use anyhow::{Result, bail};

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

#[repr(C)]
struct PamConv {
    conv: extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int,
    appdata_ptr: *mut c_void,
}

type Handle = *mut c_void;

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, conv: *const PamConv, pamh: *mut Handle) -> c_int;
    fn pam_end(pamh: Handle, status: c_int) -> c_int;
    fn pam_acct_mgmt(pamh: Handle, flags: c_int) -> c_int;
    fn pam_setcred(pamh: Handle, flags: c_int) -> c_int;
    fn pam_open_session(pamh: Handle, flags: c_int) -> c_int;
    fn pam_close_session(pamh: Handle, flags: c_int) -> c_int;
    fn pam_putenv(pamh: Handle, name_value: *const c_char) -> c_int;
    fn pam_getenvlist(pamh: Handle) -> *mut *mut c_char;
    fn pam_strerror(pamh: Handle, errnum: c_int) -> *const c_char;
}

const PAM_SUCCESS: c_int = 0;
const PAM_CONV_ERR: c_int = 19;
const PAM_NEW_AUTHTOK_REQD: c_int = 12;
const PAM_ESTABLISH_CRED: c_int = 0x2;
const PAM_DELETE_CRED: c_int = 0x4;
const PAM_SILENT: c_int = 0x8000;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;

/// Nobody can answer questions: modules that only want to tell something
/// get it logged; anything that asks fails.
extern "C" fn conversation(n: c_int, msgs: *mut *const PamMessage, resp: *mut *mut PamResponse, _: *mut c_void) -> c_int {
    if n <= 0 || msgs.is_null() || resp.is_null() {
        return PAM_CONV_ERR;
    }
    let n = n as usize;
    for i in 0..n {
        let m = unsafe { &**msgs.add(i) };
        if m.msg_style != PAM_ERROR_MSG && m.msg_style != PAM_TEXT_INFO {
            return PAM_CONV_ERR;
        }
    }
    for i in 0..n {
        let m = unsafe { &**msgs.add(i) };
        if !m.msg.is_null() {
            eprintln!("PAM: {}", unsafe { CStr::from_ptr(m.msg) }.to_string_lossy());
        }
    }
    // PAM frees this array (and the empty answers in it).
    let r = unsafe { libc::calloc(n, std::mem::size_of::<PamResponse>()) } as *mut PamResponse;
    if r.is_null() {
        return PAM_CONV_ERR;
    }
    unsafe { *resp = r };
    PAM_SUCCESS
}

pub struct Session {
    handle: Handle,
    // PAM keeps a pointer to this for as long as the handle lives.
    _conv: Box<PamConv>,
    open: bool,
}

impl Session {
    /// Starts PAM service `service` for `user`, with `env` (such as
    /// XDG_SESSION_TYPE) visible to the modules, and opens the session.
    pub fn open(service: &str, user: &str, env: &[(&str, &str)]) -> Result<Session> {
        let conv = Box::new(PamConv { conv: conversation, appdata_ptr: std::ptr::null_mut() });
        let mut handle: Handle = std::ptr::null_mut();
        let svc = CString::new(service)?;
        let usr = CString::new(user)?;
        let r = unsafe { pam_start(svc.as_ptr(), usr.as_ptr(), &*conv, &mut handle) };
        if r != PAM_SUCCESS {
            bail!("PAM could not start (error {r})");
        }
        let mut s = Session { handle, _conv: conv, open: false };
        for (k, v) in env {
            let kv = CString::new(format!("{k}={v}"))?;
            s.check(unsafe { pam_putenv(s.handle, kv.as_ptr()) }, "setting the environment")?;
        }
        let r = unsafe { pam_acct_mgmt(s.handle, PAM_SILENT) };
        if r == PAM_NEW_AUTHTOK_REQD {
            bail!("your password has expired: change it (for example with passwd over SSH) and try again");
        }
        s.check(r, "the account check refused this user")?;
        s.check(unsafe { pam_setcred(s.handle, PAM_ESTABLISH_CRED) }, "setting credentials")?;
        s.check(unsafe { pam_open_session(s.handle, 0) }, "opening the session")?;
        s.open = true;
        Ok(s)
    }

    fn check(&self, r: c_int, what: &str) -> Result<()> {
        if r == PAM_SUCCESS {
            return Ok(());
        }
        let msg = unsafe { CStr::from_ptr(pam_strerror(self.handle, r)) }.to_string_lossy().into_owned();
        bail!("PAM: {what}: {msg}")
    }

    /// The environment PAM set up for the session (XDG_RUNTIME_DIR,
    /// XDG_SESSION_ID, DBUS_SESSION_BUS_ADDRESS, …).
    pub fn env(&self) -> Vec<(String, String)> {
        let list = unsafe { pam_getenvlist(self.handle) };
        let mut out = Vec::new();
        if list.is_null() {
            return out;
        }
        let mut i = 0;
        loop {
            let p = unsafe { *list.add(i) };
            if p.is_null() {
                break;
            }
            let kv = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
            if let Some((k, v)) = kv.split_once('=') {
                out.push((k.to_string(), v.to_string()));
            }
            unsafe { libc::free(p as *mut c_void) };
            i += 1;
        }
        unsafe { libc::free(list as *mut c_void) };
        out
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut status = PAM_SUCCESS;
        if self.open {
            status = unsafe { pam_close_session(self.handle, 0) };
            if status != PAM_SUCCESS {
                eprintln!("PAM: closing the session failed ({status})");
            }
            unsafe { pam_setcred(self.handle, PAM_DELETE_CRED) };
        }
        unsafe { pam_end(self.handle, status) };
    }
}
