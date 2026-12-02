//! With "Atlas Voice PC Audio" on, Windows plays every app into the PC audio cable, so an app that also has its
//! own input in the mixer (Discord, Spotify, a game) came in twice: once in "PC audio" and once in its own row,
//! doubled on stream. Now those apps are sent straight to your headphones (your Monitor output) instead, the same
//! as Windows' Settings > Sound > Volume mixer > per-app output: you hear them as before, their own row sends them
//! to your stream, and PC audio carries everything else. Turning PC audio off, removing the app from the mixer or
//! closing Atlas Voice gives the app back to Windows' default device.
//!
//! The per-app setting uses the same Windows interface as the Settings app (and tools like EarTrumpet). It isn't
//! a public one, so each change runs in a short helper process (`AtlasVoice.exe --route-app`): if Windows ever
//! answers unexpectedly, only the helper is affected, never your audio.

use crate::shared::{lk, Shared};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the PC audio card shows: apps kept out of PC audio, and anything that went wrong.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct RouteStatus {
    pub routed: Vec<String>,
    pub failed: Vec<String>,
    pub note: Option<String>,
}

static STATUS: Mutex<Option<RouteStatus>> = Mutex::new(None);

pub fn status() -> Option<RouteStatus> {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_status(s: Option<RouteStatus>) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

/// Apps that were given their own output by Atlas Voice (lowercase exe names), kept on disk so a leftover can be
/// put back to the Windows default even after a crash.
fn list_path() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("."));
    base.join("AtlasVoice").join("routed-apps.txt")
}

fn load_list() -> HashSet<String> {
    std::fs::read_to_string(list_path()).unwrap_or_default().lines().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect()
}

fn save_list(l: &HashSet<String>) {
    let mut v: Vec<&String> = l.iter().collect();
    v.sort();
    let text: String = v.iter().map(|s| format!("{s}\n")).collect();
    let p = list_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, text);
}

/// Windows' id string for a playback device in the form the per-app setting wants.
#[cfg(windows)]
fn endpoint_id(name: &str) -> Option<String> {
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let d = crate::winvol::device(name, false)?;
        let id = d.GetId().ok()?;
        let s = id.to_string().ok();
        CoTaskMemFree(Some(id.0 as _));
        s.map(|s| format!(r"\\?\SWD#MMDEVAPI#{s}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}"))
    }
}
#[cfg(not(windows))]
fn endpoint_id(_: &str) -> Option<String> {
    None
}

/// Sets (or with None, clears) one process's own playback device. Runs inside the helper process.
#[cfg(windows)]
fn set_app_endpoint(pid: u32, device: Option<&str>) -> Result<(), String> {
    use std::ffi::c_void;
    use windows::core::{GUID, HRESULT};
    // In combase.dll; runtimeobject.lib is the Windows SDK's import library for these.
    #[link(name = "runtimeobject")]
    extern "system" {
        fn RoGetActivationFactory(class: *mut c_void, iid: *const GUID, factory: *mut *mut c_void) -> HRESULT;
        fn WindowsCreateString(s: *const u16, len: u32, out: *mut *mut c_void) -> HRESULT;
        fn WindowsDeleteString(s: *mut c_void) -> HRESULT;
    }
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let hs = |s: &str| -> *mut c_void {
            let w: Vec<u16> = s.encode_utf16().collect();
            let mut h = std::ptr::null_mut();
            let _ = WindowsCreateString(w.as_ptr(), w.len() as u32, &mut h);
            h
        };
        let class = hs("Windows.Media.Internal.AudioPolicyConfig");
        // Windows 10 21H2 / Windows 11, then the older Windows 10 version of the same interface.
        let iids = [GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324), GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258)];
        let mut factory: *mut c_void = std::ptr::null_mut();
        for iid in &iids {
            if RoGetActivationFactory(class, iid, &mut factory).is_ok() && !factory.is_null() {
                break;
            }
            factory = std::ptr::null_mut();
        }
        let _ = WindowsDeleteString(class);
        if factory.is_null() {
            return Err("this version of Windows doesn't offer per-app outputs".into());
        }
        let vt = *(factory as *const *const usize);
        // SetPersistedDefaultAudioEndpoint(process id, EDataFlow, ERole, device id HSTRING) is method 25.
        type SetFn = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
        let set: SetFn = std::mem::transmute(*vt.add(25));
        let release: ReleaseFn = std::mem::transmute(*vt.add(2));
        let dev = device.map(hs).unwrap_or(std::ptr::null_mut());
        let mut res = Ok(());
        // Render (0), for apps (eConsole 0) and media (eMultimedia 1), like the Settings app.
        for role in [0i32, 1] {
            let hr = set(factory, pid, 0, role, dev);
            if hr.is_err() {
                res = Err(format!("Windows said 0x{:08x}", hr.0 as u32));
            }
        }
        if !dev.is_null() {
            let _ = WindowsDeleteString(dev);
        }
        release(factory);
        res
    }
}
#[cfg(not(windows))]
fn set_app_endpoint(_: u32, _: Option<&str>) -> Result<(), String> {
    Err("Windows only".into())
}

/// `AtlasVoice.exe --route-app <pid> <device id | default>`: exit code 0 when Windows took it.
pub fn helper_main(args: &[String]) -> i32 {
    let i = args.iter().position(|a| a == "--route-app").unwrap_or(0);
    let pid = args.get(i + 1).and_then(|p| p.parse::<u32>().ok());
    let dev = args.get(i + 2).cloned();
    match (pid, dev) {
        (Some(pid), Some(d)) => match set_app_endpoint(pid, if d == "default" { None } else { Some(d.as_str()) }) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        _ => 2,
    }
}

/// Runs the helper (no window) and waits up to 5 s.
fn run_helper(pid: u32, device: Option<&str>) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut c = std::process::Command::new(exe);
    c.args(["--route-app", &pid.to_string(), device.unwrap_or("default")]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let Ok(mut child) = c.spawn() else { return false };
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if t0.elapsed() < Duration::from_secs(5) => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// The processes that should play straight to the Monitor output right now (pid -> exe, lowercase), and the
/// device id to send them to. Empty when PC audio is off or there's no real Monitor output.
fn wanted(cfg: &crate::config::NodeConfig, procs: &[crate::appcapture::Proc]) -> (HashMap<u32, String>, Option<String>, Option<String>) {
    let Some(_) = cfg.pc_audio_sink else { return (HashMap::new(), None, None) };
    let apps = crate::appcapture::app_exes(&cfg.channels);
    if apps.is_empty() {
        return (HashMap::new(), None, None);
    }
    let monitor = cfg.outputs.monitor.clone().filter(|m| !crate::pcaudio::is_pc_cable(m));
    let Some(monitor) = monitor else {
        return (HashMap::new(), None, Some("Choose your headphones as the Monitor output so apps in the mixer can skip PC audio (until then they're heard twice on stream).".into()));
    };
    let Some(id) = endpoint_id(&monitor) else {
        return (HashMap::new(), None, Some(format!("{monitor} isn't connected, so apps in the mixer still play into PC audio for now.")));
    };
    let me = std::process::id();
    // Only the app's own processes (Discord.exe, Spotify.exe...), not helper programs it starts: Windows keeps the
    // setting per program, and a shared helper (like msedgewebview2.exe) would move every app that uses it.
    let want = procs
        .iter()
        .filter(|p| p.pid != me && apps.iter().any(|a| p.exe.eq_ignore_ascii_case(a)) && !p.exe.eq_ignore_ascii_case("AtlasVoice.exe"))
        .map(|p| (p.pid, p.exe.to_lowercase()))
        .collect();
    (want, Some(id), None)
}

/// Starts the background check (every 3 s).
pub fn spawn(sh: Arc<Shared>) {
    let _ = std::thread::Builder::new().name("app-route".into()).spawn(move || {
        // pid -> device id it was sent to ("" = given back to the Windows default)
        let mut done: HashMap<u32, String> = HashMap::new();
        // Processes Windows refused, and when (asked again after 30 s).
        let mut failed: HashMap<u32, std::time::Instant> = HashMap::new();
        let mut listed = load_list();
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut sessions = crate::appcapture::SessionWatch::new();
        loop {
            let cfg = lk(&sh.cfg).clone();
            let procs = crate::appcapture::processes();
            let alive: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
            done.retain(|pid, _| alive.contains(pid));
            failed.retain(|pid, t| alive.contains(pid) && t.elapsed() < Duration::from_secs(30));
            let (want, target, note) = wanted(&cfg, &procs);
            let mut list_changed = false;
            // Only processes with sound open can take the setting (Windows refuses the others), so an app is moved
            // the moment it starts playing. If Windows' session list can't be read, every process is tried.
            let leftovers = procs.iter().any(|p| listed.contains(&p.exe.to_lowercase()) && !done.contains_key(&p.pid));
            let audio = if want.is_empty() && !leftovers && done.values().all(|d| d.is_empty()) { None } else { sessions.pids() };
            let has_sound = |pid: u32| audio.as_ref().map(|a| a.contains(&pid)).unwrap_or(true);
            // Send the mixer's apps to the Monitor output.
            if let Some(t) = &target {
                for (pid, exe) in &want {
                    if done.get(pid) == Some(t) || failed.contains_key(pid) {
                        continue;
                    }
                    // Already taken for this app through another of its processes: no need to ask again.
                    if procs.iter().any(|q| q.pid != *pid && q.exe.eq_ignore_ascii_case(exe) && done.get(&q.pid) == Some(t)) {
                        done.insert(*pid, t.clone());
                        continue;
                    }
                    if !has_sound(*pid) {
                        continue;
                    }
                    if run_helper(*pid, Some(t)) {
                        done.insert(*pid, t.clone());
                        list_changed |= listed.insert(exe.clone());
                    } else {
                        failed.insert(*pid, std::time::Instant::now());
                    }
                }
            }
            // Give everything else Atlas Voice changed back to the Windows default (PC audio turned off, the app
            // removed from the mixer, or left over from an earlier run).
            let mut gave: HashSet<String> = HashSet::new();
            for p in &procs {
                let exe = p.exe.to_lowercase();
                let ours = done.get(&p.pid).map(|d| !d.is_empty()).unwrap_or(false) || (listed.contains(&exe) && !done.contains_key(&p.pid));
                if !ours || want.contains_key(&p.pid) || failed.contains_key(&p.pid) {
                    continue;
                }
                // One process of the app taking it is enough (Windows keeps it per app).
                if gave.contains(&exe) {
                    done.insert(p.pid, String::new());
                    continue;
                }
                if !has_sound(p.pid) {
                    continue;
                }
                if run_helper(p.pid, None) {
                    done.insert(p.pid, String::new());
                    gave.insert(exe);
                } else {
                    failed.insert(p.pid, std::time::Instant::now());
                }
            }
            // An exe is off the list once none of its running processes still uses an output Atlas Voice set.
            let still: HashSet<String> = procs.iter().filter(|p| done.get(&p.pid).map(|d| !d.is_empty()).unwrap_or(false)).map(|p| p.exe.to_lowercase()).collect();
            let wanted_exes: HashSet<String> = want.values().cloned().collect();
            let before = listed.len();
            listed.retain(|e| still.contains(e) || wanted_exes.contains(e) || !procs.iter().any(|p| p.exe.eq_ignore_ascii_case(e)));
            list_changed |= listed.len() != before;
            if list_changed {
                save_list(&listed);
            }
            let name = |exe: &String| crate::appcapture::display_name(exe);
            let routed: Vec<String> = {
                let mut v: Vec<String> = want.iter().filter(|(pid, _)| target.is_some() && done.get(pid) == target.as_ref()).map(|(_, e)| name(e)).collect();
                v.sort();
                v.dedup();
                v
            };
            // Windows keeps the setting per app, so one of its processes taking it is enough (an app's processes
            // that have no sound open are refused, which is normal).
            let bad: Vec<String> = {
                let mut v: Vec<String> = want.iter().filter(|(pid, _)| failed.contains_key(pid)).map(|(_, e)| name(e)).filter(|n| !routed.contains(n)).collect();
                v.sort();
                v.dedup();
                v
            };
            set_status(if cfg.pc_audio_sink.is_some() { Some(RouteStatus { routed, failed: bad, note }) } else { None });
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Atlas Voice is closing: every app it gave its own output goes back to the Windows default.
pub fn give_back_all() {
    let listed = load_list();
    if listed.is_empty() {
        return;
    }
    let procs = crate::appcapture::processes();
    let mut left = HashSet::new();
    for exe in &listed {
        // One process of the app taking it is enough (Windows keeps the setting per app); at most 4 tries each
        // so closing never drags on.
        let mine: Vec<u32> = procs.iter().filter(|p| p.exe.eq_ignore_ascii_case(exe)).map(|p| p.pid).take(4).collect();
        if !mine.is_empty() && !mine.iter().any(|pid| run_helper(*pid, None)) {
            left.insert(exe.clone());
        }
    }
    // Apps that aren't running keep their entry, to be given back the next time they're seen.
    let running: HashSet<String> = procs.iter().map(|p| p.exe.to_lowercase()).collect();
    left.extend(listed.into_iter().filter(|e| !running.contains(e)));
    save_list(&left);
}
