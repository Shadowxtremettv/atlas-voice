//! Crash safety. Atlas Voice used to quit on the spot on any internal error, with no trace. Now:
//! - Windows' audio code (via cpal) can fail while Windows Audio is stuck or restarting (it reads every
//!   device's properties); those calls run "guarded" and just return nothing for that moment.
//! - Any other failure is written to %APPDATA%\AtlasVoice\crash.log, and Atlas Voice reopens itself (the new
//!   copy waits for this one to exit). At most 3 times in 10 minutes; after that it gives your PC sound back to
//!   your speakers and says where the log is, instead of looping.

use crate::shared::Shared;
use std::cell::Cell;
use std::sync::{Arc, OnceLock};

thread_local!(static GUARDED: Cell<bool> = const { Cell::new(false) });
static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

pub fn log_path() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("."));
    base.join("AtlasVoice").join("crash.log")
}

fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

fn write_log(line: &str) {
    use std::io::Write;
    let p = log_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    // Keep the log small: start over past 256 KB.
    if std::fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) { let _ = std::fs::remove_file(&p); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "[{}] v{} {line}", now_secs(), env!("CARGO_PKG_VERSION"));
    }
}

/// Adds a line to crash.log (for problems worth knowing about that aren't crashes).
pub fn note(line: &str) {
    write_log(line);
}

/// Runs `f`; if it fails (panics), returns `fallback` instead of crashing. For calls into Windows' audio code.
pub fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    let was = GUARDED.with(|g| g.replace(true));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    GUARDED.with(|g| g.set(was));
    r.unwrap_or(fallback)
}

pub fn set_shared(sh: Arc<Shared>) { let _ = SHARED.set(sh); }

/// Installs the crash handler (first thing in main).
pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into());
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let guarded = GUARDED.with(|g| g.get());
        write_log(&format!("{} in thread '{thread}' at {at}: {msg}", if guarded { "caught" } else { "CRASH" }));
        if guarded { return; }
        recover();
    }));
}

/// After a real crash: reopen Atlas Voice (rate-limited), or give PC sound back and explain.
fn recover() {
    let (mut count, mut first) = std::env::var("ATLAS_VOICE_CRASHES").ok()
        .and_then(|v| { let (a, b) = v.split_once(':')?; Some((a.parse::<u32>().ok()?, b.parse::<u64>().ok()?)) })
        .unwrap_or((0, now_secs()));
    if now_secs() > first + 600 { count = 0; first = now_secs(); }
    count += 1;
    // Never wait for a lock here: the thread that crashed may be holding the settings lock, and waiting would
    // freeze Atlas Voice for good instead of reopening it.
    if let Some(sh) = SHARED.get() { sh.save_if_free(); }
    if count <= 3 {
        if let Ok(exe) = std::env::current_exe() {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let started = std::process::Command::new(exe).args(crate::selfheal::restart_args(&args, std::process::id()))
                .env("ATLAS_VOICE_CRASHES", format!("{count}:{first}")).spawn();
            if started.is_ok() { write_log("reopening Atlas Voice"); std::process::exit(1); }
        }
    }
    // Not reopening: never leave Windows playing into the PC audio cable with nobody listening.
    if let Some(sh) = SHARED.get() {
        if let Ok(cfg) = sh.cfg.try_lock() { crate::pcaudio::give_back(&cfg); }
    }
    write_log("crashed too often; not reopening");
    #[cfg(windows)]
    unsafe {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let text = format!("Atlas Voice stopped working several times in a few minutes, so it won't reopen by itself.\n\nYour PC sound plays on your speakers directly for now. Details are in:\n{}\n\nPlease send that file to Atlas so it can be fixed.", log_path().display());
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Atlas Voice"), MB_OK | MB_ICONERROR);
    }
    std::process::exit(1);
}
