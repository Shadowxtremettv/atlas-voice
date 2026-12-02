//! Self-updater. Checks Atlas for a newer version in the background (at start
//! and every 30 minutes), and installs it on request.
//!
//! An update is installed only if ALL of these hold:
//!   - the JSON and the installer come over https
//!   - its version is newer than this one
//!   - its Ed25519 signature over "atlas-voice|<version>|<sha256>" is valid
//!     for the public key built into this app
//!   - the downloaded file's SHA-256 matches
//! So even a compromised download server can't push its own installer.
//!
//! Downloads use Windows' own WinHTTP inside this process; no helper program
//! is started, which also keeps antivirus heuristics calm.

use crate::shared::{lk, Shared};
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const UPDATE_URL: &str = "https://app.innovativeatlas.pro/downloads/atlas-voice/latest.json";
/// Atlas release signing key (Ed25519, raw 32 bytes, base64).
const PUBLIC_KEY_B64: &str = "WClU9AFhMMBCGEmxvgFWoeHTIzT3mmE6HyTEhPU/X/M=";
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(5);
/// An update found this soon after opening is installed straight away.
const STARTUP_INSTALL_WINDOW: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub sig: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Idle,
    Checking,
    UpToDate,
    /// latest.json isn't published (404): not an error, just nothing to offer.
    NoInfo,
    Available(Release),
    Downloading,
    Installing,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct UpdateState {
    pub status: Status,
    pub last_check: Option<Instant>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self { status: Status::Idle, last_check: None }
    }
}

#[derive(Clone, Copy)]
pub enum Cmd {
    Check = 1,
    Install = 2,
}

pub fn request(sh: &Shared, cmd: Cmd) {
    sh.update_cmd.store(cmd as u8, Ordering::SeqCst);
}

// ----------------------------------------------------------------- checks

/// "1.10.2" > "1.9.0". Anything after '-' or '+' is ignored.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    fn parse(v: &str) -> Option<Vec<u64>> {
        let core = v.trim().trim_start_matches('v').split(['-', '+']).next()?;
        core.split('.').map(|p| p.parse().ok()).collect()
    }
    match (parse(candidate), parse(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

fn public_key() -> Result<VerifyingKey, String> {
    #[cfg(debug_assertions)]
    if let Ok(k) = std::env::var("ATLAS_TEST_PUBKEY") {
        return key_from_b64(&k); // debug builds only, for the end-to-end test
    }
    key_from_b64(PUBLIC_KEY_B64)
}

fn key_from_b64(k: &str) -> Result<VerifyingKey, String> {
    let raw = base64::engine::general_purpose::STANDARD.decode(k).map_err(|_| "bad key")?;
    let arr: [u8; 32] = raw.try_into().map_err(|_| "bad key length")?;
    VerifyingKey::from_bytes(&arr).map_err(|_| "bad key".to_string())
}

pub fn signed_message(version: &str, sha256: &str) -> String {
    format!("atlas-voice|{version}|{sha256}")
}

pub fn verify_signature(key: &VerifyingKey, r: &Release) -> bool {
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(r.sig.trim()) else { return false };
    let Ok(arr) = <[u8; 64]>::try_from(raw.as_slice()) else { return false };
    let sig = Signature::from_bytes(&arr);
    key.verify_strict(signed_message(&r.version, &r.sha256).as_bytes(), &sig).is_ok()
}

fn url_allowed(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    // Debug builds may use a local test server.
    cfg!(debug_assertions) && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:"))
}

/// Validates a release from latest.json. Ok(None) = nothing newer.
pub fn validate(r: &Release, current: &str, key: &VerifyingKey) -> Result<Option<Release>, String> {
    if !is_newer(&r.version, current) {
        return Ok(None);
    }
    if !url_allowed(&r.url) {
        return Err("download isn't https".into());
    }
    let sha_ok = r.sha256.len() == 64 && r.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    if !sha_ok {
        return Err("bad checksum in update info".into());
    }
    if !r.version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err("bad version in update info".into());
    }
    if !verify_signature(key, r) {
        return Err("signature didn't match".into());
    }
    Ok(Some(r.clone()))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// ------------------------------------------------------------------- http
//
// Downloads use Windows' own WinHTTP inside this process (no helper program
// is started), honour the system proxy, and never follow https -> http.

/// Split "https://host:port/path?q" into (secure, host, port, path).
fn split_url(url: &str) -> Option<(bool, String, u16, String)> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (hostport, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return None;
    }
    Some((secure, host.to_string(), port, path.to_string()))
}

/// GET a URL into a file. Returns the HTTP status code.
#[cfg(windows)]
fn fetch_to(url: &str, out: &Path, max_secs: u32) -> Result<u16, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;
    use std::io::Write;

    let (secure, host, port, path) = split_url(url).ok_or("bad update address")?;
    if !secure && !cfg!(debug_assertions) {
        return Err("update address isn't https".into());
    }
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    let fail = |what: &str| format!("no connection ({what}: {})", std::io::Error::last_os_error());
    unsafe {
        let agent = HSTRING::from(concat!("AtlasVoice/", env!("CARGO_PKG_VERSION")));
        let session = H(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(fail("open"));
        }
        let ms = (max_secs.min(900) * 1000) as i32;
        let _ = WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, ms);
        let conn = H(WinHttpConnect(session.0, &HSTRING::from(host.as_str()), port, 0));
        if conn.0.is_null() {
            return Err(fail("connect"));
        }
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let req = H(WinHttpOpenRequest(conn.0, &HSTRING::from("GET"), &HSTRING::from(path.as_str()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if req.0.is_null() {
            return Err(fail("request"));
        }
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(|e| format!("no connection ({})", e.message()))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|e| format!("no connection ({})", e.message()))?;
        let mut code: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut _), &mut size, std::ptr::null_mut())
            .map_err(|e| e.message().to_string())?;
        let mut file = std::fs::File::create(out).map_err(|e| format!("can't save the download ({e})"))?;
        let deadline = Instant::now() + Duration::from_secs(max_secs as u64);
        let mut buf = vec![0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let mut n = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n).map_err(|e| format!("download interrupted ({})", e.message()))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n as usize]).map_err(|e| format!("can't save the download ({e})"))?;
            total += n as u64;
            if total > 200 * 1024 * 1024 {
                return Err("download is too large".into());
            }
            if Instant::now() > deadline {
                return Err("download took too long".into());
            }
        }
        Ok(code as u16)
    }
}

#[cfg(not(windows))]
fn fetch_to(_url: &str, _out: &Path, _max_secs: u32) -> Result<u16, String> {
    Err("updates need Windows".into())
}

/// Download a URL to a file (https only in release builds). Returns the HTTP status.
pub fn download(url: &str, out: &Path, max_secs: u32) -> Result<u16, String> {
    fetch_to(url, out, max_secs)
}

fn work_dir() -> PathBuf {
    let d = std::env::temp_dir().join("AtlasVoice-Update");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn update_url(sh: &Shared) -> String {
    let custom = lk(&sh.cfg).update_url.trim().to_string();
    if custom.is_empty() {
        UPDATE_URL.into()
    } else {
        custom
    }
}

pub fn check(sh: &Shared) {
    set(sh, Status::Checking);
    let url = update_url(sh);
    let status = (|| {
        if !url_allowed(&url) {
            return Status::Failed("update address isn't https".into());
        }
        let tmp = work_dir().join("latest.json");
        let code = match fetch_to(&url, &tmp, 20) {
            Ok(c) => c,
            Err(e) => return Status::Failed(e),
        };
        if code == 404 {
            return Status::NoInfo;
        }
        if code != 200 {
            return Status::Failed(format!("server answered {code}"));
        }
        let text = std::fs::read_to_string(&tmp).unwrap_or_default();
        let _ = std::fs::remove_file(&tmp);
        let rel: Release = match serde_json::from_str(&text) {
            Ok(r) => r,
            Err(_) => return Status::Failed("update info is unreadable".into()),
        };
        let key = match public_key() {
            Ok(k) => k,
            Err(e) => return Status::Failed(e),
        };
        match validate(&rel, CURRENT, &key) {
            Ok(Some(r)) => Status::Available(r),
            Ok(None) => Status::UpToDate,
            Err(e) => Status::Failed(e),
        }
    })();
    eprintln!("[update] {status:?}");
    let mut st = lk(&sh.update);
    st.status = status;
    st.last_check = Some(Instant::now());
}

/// Downloads, verifies and launches the installer, then exits this app.
/// The installer closes nothing else and starts Atlas Voice again when done.
/// Install the available update and restart Atlas Voice on the new version.
pub fn install(sh: &Shared) {
    install_with(sh, true, true)
}

/// Called when the window closes: if automatic updates are on and one is
/// waiting, install it now (without reopening). Returns quickly otherwise.
pub fn install_on_exit(sh: &Shared) {
    let (auto, skip) = {
        let c = lk(&sh.cfg);
        (c.auto_install, c.skip_auto_version.clone())
    };
    // A version that already failed to install isn't retried by itself on every close (the window offers
    // "Try the update again" for it instead).
    let waiting = match &lk(&sh.update).status {
        Status::Available(r) => r.version != skip,
        _ => false,
    };
    if auto && waiting {
        // The window is already closing: start the installer and let it finish.
        install_with(sh, false, false);
    }
}

fn install_with(sh: &Shared, relaunch: bool, exit_after: bool) {
    let rel = match lk(&sh.update).status.clone() {
        Status::Available(r) => r,
        _ => return,
    };
    set(sh, Status::Downloading);
    let key = match public_key() {
        Ok(k) => k,
        Err(e) => return set(sh, Status::Failed(e)),
    };
    // Re-validate: never trust state that could have been changed since the check.
    match validate(&rel, CURRENT, &key) {
        Ok(Some(_)) => {}
        Ok(None) => return set(sh, Status::UpToDate),
        Err(e) => return set(sh, Status::Failed(e)),
    }
    let path = work_dir().join(format!("AtlasVoice-Setup-{}.exe", rel.version));
    let _ = std::fs::remove_file(&path);
    match fetch_to(&rel.url, &path, 900) {
        Ok(200) => {}
        Ok(code) => return set(sh, Status::Failed(format!("download failed (server answered {code})"))),
        Err(e) => return set(sh, Status::Failed(e)),
    }
    match sha256_file(&path) {
        Ok(h) if h == rel.sha256 => {}
        _ => {
            let _ = std::fs::remove_file(&path);
            return set(sh, Status::Failed("download didn't match its checksum".into()));
        }
    }
    set(sh, Status::Installing);
    sh.save();
    eprintln!("[update] installing {}", rel.version);
    // Remember the attempt, and have the installer keep a log, so the next start
    // can say why if it didn't work.
    let log = work_dir().join("install.log");
    let _ = std::fs::remove_file(&log);
    lk(&sh.cfg).update_attempt = rel.version.clone();
    sh.save();
    let started = Command::new(&path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", if relaunch { "/RELAUNCH=1" } else { "/RELAUNCH=0" }])
        .arg(format!("/LOG={}", log.display()))
        .spawn();
    match started {
        Ok(_) => {
            // Close cleanly so the installer can replace the files: the window (or
            // the headless loop) sees `quit` and shuts down normally. Killing the
            // process from this thread while the window is drawing can crash it.
            if exit_after {
                sh.quit.store(true, Ordering::SeqCst);
                // Last resort if the window doesn't close (the installer also
                // closes Atlas Voice itself before it replaces any file).
                std::thread::sleep(Duration::from_secs(15));
                std::process::exit(0);
            }
        }
        Err(e) => set(sh, Status::Failed(format!("couldn't start the installer ({e})"))),
    }
}

fn set(sh: &Shared, s: Status) {
    lk(&sh.update).status = s;
}

pub fn spawn(sh: Arc<Shared>) {
    std::thread::Builder::new()
        .name("updater".into())
        .spawn(move || {
            let started = Instant::now();
            let mut next_auto = started + FIRST_CHECK_AFTER;
            let mut tried_startup = false;
            loop {
                std::thread::sleep(Duration::from_millis(250));
                match sh.update_cmd.swap(0, Ordering::SeqCst) {
                    1 => {
                        check(&sh);
                        next_auto = Instant::now() + CHECK_EVERY;
                    }
                    2 => {
                        // "Try again" can come before the first check: check first.
                        if !matches!(lk(&sh.update).status, Status::Available(_)) {
                            check(&sh);
                        }
                        install(&sh)
                    }
                    _ => {}
                }
                let auto = lk(&sh.cfg).auto_update;
                let busy = matches!(lk(&sh.update).status, Status::Downloading | Status::Installing);
                if auto && !busy && Instant::now() >= next_auto {
                    check(&sh);
                    next_auto = Instant::now() + CHECK_EVERY;
                }
                // Found right after opening: install now, before you're using it.
                // Found later: it installs when you close Atlas Voice instead
                // (install_on_exit), so a stream is never cut off.
                let auto_install = lk(&sh.cfg).auto_install;
                let skip = lk(&sh.cfg).skip_auto_version.clone();
                let avail = match &lk(&sh.update).status { Status::Available(r) => Some(r.version.clone()), _ => None };
                // (No more installing right after opening: that restarted the app while you were using it.)
                if false && auto_install && !tried_startup && started.elapsed() < STARTUP_INSTALL_WINDOW && avail.map(|v| v != skip).unwrap_or(false) {
                    tried_startup = true;
                    eprintln!("[update] installing right after start");
                    install(&sh);
                }
            }
        })
        .expect("spawn updater");
}

/// Why the last installer run failed, from its log (empty if unknown).
pub fn last_install_error() -> String {
    let text = std::fs::read_to_string(work_dir().join("install.log")).unwrap_or_default();
    text.lines()
        .rev()
        .map(|l| l.splitn(3, ' ').nth(2).unwrap_or(l).trim())
        .find(|l| {
            let s = l.to_lowercase();
            (s.contains("failed") || s.contains("exception") || s.contains("error") || s.contains("could not")) && !s.contains("ignoring")
        })
        .map(|s| s.chars().take(220).collect())
        .unwrap_or_default()
}
