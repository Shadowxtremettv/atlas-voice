//! When Windows Audio restarts (a driver update, a USB device reset, waking from sleep), the audio library's
//! connection to it can go stale: Atlas Voice then sees no devices ("Waiting for ... to be plugged in") even
//! though everything is plugged in, and with PC audio on the whole PC goes quiet. The only cure is a fresh
//! process, so Atlas Voice restarts itself (at most once a minute), and the new copy waits for this one to exit.

use crate::shared::Shared;

fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// The arguments for the new copy: the same ones, minus any old --wait-pid, plus --wait-pid <this process>.
pub fn restart_args(args: &[String], pid: u32) -> Vec<String> {
    let mut out = vec![];
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--wait-pid" { i += 2; continue; }
        out.push(args[i].clone());
        i += 1;
    }
    out.push("--wait-pid".into());
    out.push(pid.to_string());
    out
}

/// Atlas Voice's view of the audio devices looks stale (Windows reloaded its audio). The window shows a
/// "Reconnect" button for it; nothing restarts on its own.
pub static STALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn stale() -> bool { STALE.load(std::sync::atomic::Ordering::Relaxed) }
/// "Not now" on the audio notice: hidden until Atlas Voice next opens.
pub static HIDE_AUDIO_NOTICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Restarts Atlas Voice (settings saved first). Does nothing if this copy itself started less than a minute
/// ago because of a restart (so it can never loop).
pub fn restart(sh: &Shared, why: &str) {
    if let Some(t) = std::env::var("ATLAS_VOICE_RESTARTED_AT").ok().and_then(|t| t.parse::<u64>().ok()) {
        if now_secs() < t + 60 { return; }
    }
    let (count, first) = std::env::var("ATLAS_VOICE_RESTARTS").ok()
        .and_then(|v| { let (a, b) = v.split_once(':')?; Some((a.parse::<u32>().ok()?, b.parse::<u64>().ok()?)) })
        .unwrap_or((0, now_secs()));
    let (count, first) = if now_secs() > first + 1800 { (0, now_secs()) } else { (count, first) };
    if count >= 3 { return; }
    std::env::set_var("ATLAS_VOICE_RESTARTS", format!("{}:{first}", count + 1));
    restart_now(sh, why);
}

/// Restarts Atlas Voice right away (no once-a-minute guard).
pub fn restart_now(sh: &Shared, why: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    eprintln!("[selfheal] restarting: {why}");
    sh.save();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let started = std::process::Command::new(exe).args(restart_args(&args, std::process::id())).env("ATLAS_VOICE_RESTARTED_AT", now_secs().to_string()).spawn();
    if started.is_ok() { std::process::exit(0); }
}

/// The new copy: wait (up to 10 s) for the old one to exit before taking its network port and devices.
pub fn wait_for(pid: u32) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, 10_000);
            let _ = CloseHandle(h);
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
}

/// What a brand-new Atlas Voice process sees: (inputs, outputs). None if it couldn't be asked.
pub fn fresh_process_devices() -> Option<(Vec<String>, Vec<String>)> {
    let exe = std::env::current_exe().ok()?;
    let mut c = std::process::Command::new(exe);
    c.arg("--list-devices").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }   // no window
    // If Windows audio is stuck the copy can hang: give it 8 seconds, then close it.
    let mut child = c.stdout(std::process::Stdio::piped()).spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || { let mut s = String::new(); let _ = std::io::Read::read_to_string(&mut pipe, &mut s); s });
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < std::time::Duration::from_secs(8) => std::thread::sleep(std::time::Duration::from_millis(100)),
            _ => { let _ = child.kill(); let _ = child.wait(); return None; }
        }
    }
    let text = reader.join().ok()?;
    let (mut ins, mut outs) = (vec![], vec![]);
    for line in text.lines() {
        if let Some(d) = line.strip_prefix("in\t") { ins.push(d.to_string()); }
        else if let Some(d) = line.strip_prefix("out\t") { outs.push(d.to_string()); }
    }
    if ins.is_empty() && outs.is_empty() { return None; }
    Some((ins, outs))
}

/// The devices this PC's settings use (inputs, outputs), for "is something we need missing?".
pub fn wanted_devices(cfg: &crate::config::NodeConfig) -> (Vec<String>, Vec<String>) {
    let mut ins = vec![];
    let mut outs = vec![];
    for c in &cfg.channels {
        if c.device.is_empty() || c.device == crate::config::SOUNDBOARD_DEV { continue; }
        match c.kind {
            crate::config::SourceKind::Loopback => outs.push(c.device.clone()),
            crate::config::SourceKind::Input => ins.push(c.device.clone()),
            _ => {}
        }
    }
    for o in [&cfg.outputs.monitor, &cfg.outputs.stream, &cfg.outputs.voice] { if let Some(d) = o { outs.push(d.clone()); } }
    for m in &cfg.mixes { if let Some(d) = &m.device { outs.push(d.clone()); } }
    (ins, outs)
}

// ---- Repairing Windows audio without restarting the PC ----
// After the PC has been on for a long time (a day or more), Windows' own audio services can get stuck: apps
// stop seeing the real devices (headphones, speakers, mics) while the taskbar menu still lists them, and only a
// PC restart used to fix it. Restarting the two audio services (Audio Endpoint Builder and Windows Audio) does
// the same job in a few seconds. That needs admin, so Atlas Voice asks once (Windows' admin prompt).

fn repair_msg() -> &'static std::sync::Mutex<Option<String>> { static M: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new(); M.get_or_init(Default::default) }
/// What the last repair said (shown under the button), if anything.
pub fn repair_message() -> Option<String> { repair_msg().lock().ok().and_then(|m| m.clone()) }
fn say(m: &str) { if let Ok(mut g) = repair_msg().lock() { *g = Some(m.to_string()); } }

/// The repair (src/repair-audio.ps1): the same steps as the PowerShell fix that works on the owner's PC. Only
/// Windows Audio (Audiosrv) is forced closed and started again; AudioEndpointBuilder and the driver services keep
/// running, so the other devices stay connected. (0.7.4 and older stopped every audio service, which
/// disconnected everything.)
const REPAIR_SCRIPT: &str = include_str!("repair-audio.ps1");

/// Run as admin (`AtlasVoice.exe --repair-audio`): the repair script. 0 = Windows' audio services are running.
pub fn repair_audio_services() -> i32 {
    use base64::Engine;
    let utf16: Vec<u8> = REPAIR_SCRIPT.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
    let mut c = std::process::Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded])
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c.status().ok().and_then(|s| s.code()).unwrap_or(1)
}

/// Asks Windows for admin (one prompt), restarts its audio services, then restarts Atlas Voice so it sees the
/// rebuilt devices. Runs on a background thread; the result shows under the button.
pub fn repair_audio(sh: std::sync::Arc<Shared>) {
    say("Fixing audio… (allow the admin prompt)");
    let _ = std::thread::Builder::new().name("repair-audio".into()).spawn(move || {
        match run_elevated_and_wait("--repair-audio", 90_000) {
            Ok(0) => { say("Audio fixed. Reopening Atlas Voice…"); std::thread::sleep(std::time::Duration::from_millis(1500)); restart_now(&sh, "Windows audio was repaired"); }
            Ok(_) => say("Windows Audio didn't start again. Try Fix audio once more, or restart the PC."),
            Err(e) => say(&e),
        }
    });
}

#[cfg(windows)]
fn run_elevated_and_wait(arg: &str, wait_ms: u32) -> Result<u32, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (verb, file, params) = (HSTRING::from("runas"), HSTRING::from(exe.as_os_str()), HSTRING::from(arg));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() || info.hProcess.is_invalid() {
            return Err("The admin prompt was declined, so Windows audio wasn't repaired.".into());
        }
        let _ = WaitForSingleObject(info.hProcess, wait_ms);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        Ok(code)
    }
}
#[cfg(not(windows))]
fn run_elevated_and_wait(_arg: &str, _wait_ms: u32) -> Result<u32, String> { Err("Windows only".into()) }

/// Devices the engine is waiting for ("Waiting for ... to be plugged in").
pub fn waiting_count(sh: &Shared) -> usize {
    let c = crate::shared::lk(&sh.chan_errors).values().filter(|m| m.starts_with("Waiting for ")).count();
    let o = crate::shared::lk(&sh.output_errors).values().filter(|m| m.starts_with("Waiting for ")).count();
    c + o
}
