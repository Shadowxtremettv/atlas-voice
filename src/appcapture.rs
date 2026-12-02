//! Record one app's sound (e.g. Discord or a game) without a virtual cable,
//! using Windows' per-process loopback (Windows 10 2004 or newer).
//!
//! Channel device strings: "@app:Discord.exe" = that app and its child
//! processes; "@app:*" = "All PC sound": everything on this PC except Atlas Voice itself and except the apps that
//! already have their own input in the mixer (so Discord isn't heard twice on stream: once in its own row and
//! once inside All PC sound).
//!
//! Windows can leave out only one program per capture, so with apps in the mixer "All PC sound" is built from one
//! capture per program that has sound open (Windows' list of audio sessions), skipping the mixer's apps, Atlas
//! Voice, and any program whose child programs include one of those (Windows records a program together with
//! the programs it started).

use crate::audio::{ms_to_frames, Ring, SR};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const PREFIX: &str = "@app:";
pub const ALL_APPS: &str = "@app:*";

pub fn is_app_device(dev: &str) -> bool {
    dev.starts_with(PREFIX)
}

/// "Discord.exe" -> "Discord"; "*" -> "All PC sound".
pub fn display_name(dev: &str) -> String {
    let exe = dev.strip_prefix(PREFIX).unwrap_or(dev);
    if exe == "*" {
        return "All PC sound".into();
    }
    exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(exe).to_string()
}

/// Apps (exe names, lowercase) that have their own input in this PC's mixer. The engine keeps it current;
/// "All PC sound" leaves them out.
static MIXER_APPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn set_mixer_apps(mut apps: Vec<String>) {
    apps.sort();
    apps.dedup();
    *MIXER_APPS.lock().unwrap_or_else(|e| e.into_inner()) = apps;
}

pub fn mixer_apps() -> Vec<String> {
    MIXER_APPS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The exe names of the app inputs in a mixer (lowercase, without "All PC sound").
pub fn app_exes(channels: &[crate::config::ChannelConfig]) -> Vec<String> {
    channels.iter().filter_map(|c| c.device.strip_prefix(PREFIX)).filter(|e| *e != "*" && !e.is_empty()).map(|e| e.to_lowercase()).collect()
}

/// A running app capture. Dropping it stops the capture thread.
pub struct AppCapture {
    stop: Arc<AtomicBool>,
    /// "All PC sound": one ring per program being recorded; the engine adds them up.
    pub rings: Option<Arc<Mutex<Vec<Arc<Ring>>>>>,
}

impl Drop for AppCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Start capturing. `status` gets a message while the app isn't running or
/// capture failed, and is cleared while audio is flowing.
pub fn start(dev: &str, ring: Arc<Ring>, status: Arc<Mutex<Option<String>>>) -> AppCapture {
    let stop = Arc::new(AtomicBool::new(false));
    let exe = dev.strip_prefix(PREFIX).unwrap_or(dev).to_string();
    let s = stop.clone();
    if exe == "*" {
        let rings: Arc<Mutex<Vec<Arc<Ring>>>> = Arc::new(Mutex::new(Vec::new()));
        let r = rings.clone();
        std::thread::Builder::new().name("app-capture all".into()).spawn(move || imp::run_all(&r, &status, &s)).ok();
        return AppCapture { stop, rings: Some(rings) };
    }
    std::thread::Builder::new()
        .name(format!("app-capture {exe}"))
        .spawn(move || imp::run(&exe, &ring, &status, &s))
        .ok();
    AppCapture { stop, rings: None }
}

/// Apps with a visible window right now, as exe names (for the "Add source" list).
pub fn running_apps() -> Vec<String> {
    imp::running_apps()
}

/// One running process: (id, parent id, exe name).
#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub exe: String,
}

pub fn processes() -> Vec<Proc> {
    imp::processes()
}

/// Every process belonging to one of the mixer's apps: the app's own processes and everything they started.
/// (These are what Windows records in that app's row.)
pub fn app_trees(procs: &[Proc], apps: &[String]) -> std::collections::HashSet<u32> {
    let mut out: std::collections::HashSet<u32> = procs.iter().filter(|p| apps.iter().any(|a| p.exe.eq_ignore_ascii_case(a))).map(|p| p.pid).collect();
    // Add children until nothing new (a tree is rarely more than a few levels deep).
    for _ in 0..16 {
        let before = out.len();
        for p in procs {
            if p.parent != p.pid && out.contains(&p.parent) {
                out.insert(p.pid);
            }
        }
        if out.len() == before {
            break;
        }
    }
    out
}

/// Which programs to record for "All PC sound" when apps in the mixer must be left out.
/// `audio`: programs with sound open. Returns the programs whose recording (each with its child programs)
/// together covers every sound except Atlas Voice (`me`) and the mixer's apps, without recording anything twice.
pub fn plan_roots(procs: &[Proc], audio: &std::collections::HashSet<u32>, apps: &[String], me: u32) -> Vec<u32> {
    use std::collections::{HashMap, HashSet};
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    // Never recorded: Atlas Voice (its own output would loop back in) and the mixer's apps, with their child programs.
    let mut forbidden = app_trees(procs, apps);
    let mut mine: HashSet<u32> = HashSet::from([me]);
    for _ in 0..16 {
        let before = mine.len();
        for p in procs {
            if p.parent != p.pid && mine.contains(&p.parent) {
                mine.insert(p.pid);
            }
        }
        if mine.len() == before {
            break;
        }
    }
    forbidden.extend(mine);
    let ancestors = |pid: u32| -> Vec<u32> {
        let mut v = Vec::new();
        let mut cur = pid;
        for _ in 0..64 {
            let Some(p) = by_pid.get(&cur) else { break };
            if p.parent == cur || p.parent == 0 || !by_pid.contains_key(&p.parent) || v.contains(&p.parent) {
                break;
            }
            cur = p.parent;
            v.push(cur);
        }
        v
    };
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs {
        if p.parent != p.pid {
            children.entry(p.parent).or_default().push(p.pid);
        }
    }
    let tree_is_clean = |root: u32| -> bool {
        let mut stack = vec![root];
        let mut seen = HashSet::new();
        while let Some(p) = stack.pop() {
            if !seen.insert(p) || seen.len() > 4096 {
                continue;
            }
            if forbidden.contains(&p) {
                return false;
            }
            if let Some(c) = children.get(&p) {
                stack.extend(c.iter().copied());
            }
        }
        true
    };
    // Parents before their children, so a parent's recording covers a child that also has sound open.
    let mut cands: Vec<(usize, u32)> = audio.iter().copied().filter(|p| *p != 0 && by_pid.contains_key(p) && !forbidden.contains(p)).map(|p| (ancestors(p).len(), p)).collect();
    cands.sort();
    let mut chosen: Vec<u32> = Vec::new();
    for (_, p) in cands {
        if ancestors(p).iter().any(|a| chosen.contains(a)) {
            continue; // already recorded with its parent
        }
        // A program whose child programs include Atlas Voice or a mixer app can't be recorded without them
        // (Windows records a program with everything it started), so it's left out; its other children that
        // have sound are recorded on their own.
        if tree_is_clean(p) {
            chosen.push(p);
        }
        if chosen.len() >= 32 {
            break;
        }
    }
    chosen
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::{implement, Interface, IUnknown, HRESULT};
    use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible};

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct Done(Mutex<Option<mpsc::Sender<()>>>);

    impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
        fn ActivateCompleted(&self, _op: Option<&IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
            if let Some(tx) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(());
            }
            Ok(())
        }
    }

    /// The bit of PROPVARIANT we need: VT_BLOB pointing at the activation params.
    #[repr(C)]
    struct BlobVariant {
        vt: u16,
        r1: u16,
        r2: u16,
        r3: u16,
        size: u32,
        data: *const u8,
    }
    const VT_BLOB: u16 = 65;

    pub fn processes() -> Vec<Proc> {
        let mut out = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push(Proc { pid: e.th32ProcessID, parent: e.th32ParentProcessID, exe: String::from_utf16_lossy(&e.szExeFile[..len]) });
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    /// The top process for an exe (its children are captured with it).
    fn find_root(exe: &str) -> Option<u32> {
        let ps = processes();
        let mine: Vec<&Proc> = ps.iter().filter(|p| p.exe.eq_ignore_ascii_case(exe)).collect();
        let is_mine = |pid: u32| mine.iter().any(|p| p.pid == pid);
        mine.iter().find(|p| !is_mine(p.parent)).or(mine.first()).map(|p| p.pid)
    }

    fn alive(pid: u32) -> bool {
        processes().iter().any(|p| p.pid == pid)
    }

    fn activate(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> windows::core::Result<IAudioClient> {
        unsafe {
            let params = AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: mode },
                },
            };
            let var = BlobVariant { vt: VT_BLOB, r1: 0, r2: 0, r3: 0, size: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, data: &params as *const _ as *const u8 };
            let (tx, rx) = mpsc::channel();
            let handler: IActivateAudioInterfaceCompletionHandler = Done(Mutex::new(Some(tx))).into();
            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&var as *const BlobVariant as *const windows::core::PROPVARIANT),
                &handler,
            )?;
            rx.recv_timeout(Duration::from_secs(5)).map_err(|_| windows::core::Error::from(HRESULT(0x8000_000Au32 as i32)))?;
            let mut hr = HRESULT(0);
            let mut unk: Option<IUnknown> = None;
            op.GetActivateResult(&mut hr, &mut unk)?;
            hr.ok()?;
            unk.ok_or_else(|| windows::core::Error::from(HRESULT(0x8000_4005u32 as i32)))?.cast()
        }
    }

    /// One running process-loopback recording.
    struct Sub {
        client: IAudioClient,
        cap: IAudioCaptureClient,
        buf: Vec<f32>,
    }

    impl Sub {
        fn open(pid: u32, mode: PROCESS_LOOPBACK_MODE) -> Result<Sub, String> {
            let client = activate(pid, mode).map_err(|e| format!("Windows refused app capture ({})", e.message()))?;
            unsafe {
                let fmt = WAVEFORMATEX {
                    wFormatTag: 1, // PCM
                    nChannels: 2,
                    nSamplesPerSec: SR,
                    nAvgBytesPerSec: SR * 4,
                    nBlockAlign: 4,
                    wBitsPerSample: 16,
                    cbSize: 0,
                };
                client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                        2_000_000,
                        0,
                        &fmt,
                        None,
                    )
                    .map_err(|e| format!("Couldn't start app capture ({})", e.message()))?;
                let cap: IAudioCaptureClient = client.GetService().map_err(|e| e.message().to_string())?;
                client.Start().map_err(|e| e.message().to_string())?;
                Ok(Sub { client, cap, buf: Vec::with_capacity(4096) })
            }
        }

        /// Moves what was recorded since last time into `ring`. An error means this recording died (Windows Audio
        /// restarted, the app's audio was reset...). It used to be read as "no sound right now", so the input
        /// stayed silent until Atlas Voice restarted; now the caller starts it again.
        fn poll(&mut self, ring: &Ring) -> Result<(), String> {
            unsafe {
                loop {
                    let n = self.cap.GetNextPacketSize().map_err(|e| format!("App capture stopped ({}), reconnecting…", e.message()))?;
                    if n == 0 {
                        return Ok(());
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                    self.cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None).map_err(|e| format!("App capture stopped ({}), reconnecting…", e.message()))?;
                    self.buf.clear();
                    if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                        self.buf.resize(frames as usize * 2, 0.0);
                    } else {
                        let s = std::slice::from_raw_parts(data as *const i16, frames as usize * 2);
                        self.buf.extend(s.iter().map(|&v| v as f32 / 32768.0));
                    }
                    let _ = self.cap.ReleaseBuffer(frames);
                    ring.push(&self.buf);
                    ring.adapt(self.buf.len() / 2);
                }
            }
        }
    }

    impl Drop for Sub {
        fn drop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }

    /// Capture until the app exits or we're stopped. Returns an error message on failure.
    fn capture(pid: u32, mode: PROCESS_LOOPBACK_MODE, ring: &Ring, status: &Mutex<Option<String>>, stop: &AtomicBool) -> Result<(), String> {
        let mut sub = Sub::open(pid, mode)?;
        *status.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let mut last_check = Instant::now();
        while !stop.load(Ordering::SeqCst) {
            sub.poll(ring)?;
            if last_check.elapsed() > Duration::from_secs(2) {
                last_check = Instant::now();
                if mode == PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE && !alive(pid) {
                    break; // app closed: go back to waiting for it
                }
            }
            crate::audio::precise_sleep(Duration::from_millis(4));
        }
        Ok(())
    }

    pub fn run(exe: &str, ring: &Ring, status: &Mutex<Option<String>>, stop: &AtomicBool) {
        crate::audio::boost_thread();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let set = |m: Option<String>| *status.lock().unwrap_or_else(|e| e.into_inner()) = m;
        let name = super::display_name(&format!("{PREFIX}{exe}"));
        while !stop.load(Ordering::SeqCst) {
            match find_root(exe) {
                None => set(Some(format!("Waiting for {name} to open"))),
                Some(pid) => {
                    if let Err(e) = capture(pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, ring, status, stop) {
                        set(Some(e));
                    }
                }
            }
            for _ in 0..20 {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// Which programs have sound open, from Windows' audio sessions on every playback device. The session
    /// managers are opened once and reused (opening them again and again is what filled up Windows' audio engine
    /// in 0.7.5), and refreshed once a minute so new devices are seen.
    pub struct Sessions {
        managers: Vec<IAudioSessionManager2>,
        opened: Option<Instant>,
    }

    impl Sessions {
        pub fn new() -> Self {
            Sessions { managers: Vec::new(), opened: None }
        }

        pub fn pids(&mut self) -> Option<std::collections::HashSet<u32>> {
            if self.opened.map(|t| t.elapsed() > Duration::from_secs(60)).unwrap_or(true) {
                self.managers.clear();
                self.opened = Some(Instant::now());
                unsafe {
                    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
                    let list = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok()?;
                    for i in 0..list.GetCount().unwrap_or(0) {
                        if let Some(m) = list.Item(i).ok().and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()) {
                            self.managers.push(m);
                        }
                    }
                }
            }
            if self.managers.is_empty() {
                return None;
            }
            let mut out = std::collections::HashSet::new();
            for m in &self.managers {
                let r = (|| -> windows::core::Result<()> {
                    unsafe {
                        let en = m.GetSessionEnumerator()?;
                        for i in 0..en.GetCount()? {
                            let s = en.GetSession(i)?;
                            if s.GetState()? == AudioSessionStateExpired {
                                continue;
                            }
                            let s2: IAudioSessionControl2 = s.cast()?;
                            if let Ok(pid) = s2.GetProcessId() {
                                if pid != 0 {
                                    out.insert(pid);
                                }
                            }
                        }
                    }
                    Ok(())
                })();
                if r.is_err() {
                    self.opened = None; // a device went away: reopen next time
                    return None;
                }
            }
            Some(out)
        }
    }

    /// "All PC sound". Without apps in the mixer: one capture of everything except Atlas Voice (as before).
    /// With apps in the mixer: one capture per program that has sound open, leaving those apps out.
    pub fn run_all(rings: &Mutex<Vec<Arc<Ring>>>, status: &Mutex<Option<String>>, stop: &AtomicBool) {
        crate::audio::boost_thread();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let set = |m: Option<String>| *status.lock().unwrap_or_else(|e| e.into_inner()) = m;
        let me = std::process::id();
        let (t, mx) = crate::audio::capture_buffer_ms();
        let new_ring = || Arc::new(Ring::new(ms_to_frames(t, SR), ms_to_frames(mx, SR)));
        struct Live {
            key: (u32, i32),
            sub: Sub,
            ring: Arc<Ring>,
        }
        let mut live: Vec<Live> = Vec::new();
        let mut sessions = Sessions::new();
        let mut next_plan = Instant::now();
        let mut failed_open: std::collections::HashMap<(u32, i32), Instant> = std::collections::HashMap::new();
        while !stop.load(Ordering::SeqCst) {
            if Instant::now() >= next_plan {
                next_plan = Instant::now() + Duration::from_secs(2);
                let apps = super::mixer_apps();
                let everything = (me, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE.0);
                let want: Vec<(u32, i32)> = if apps.is_empty() {
                    vec![everything]
                } else {
                    match sessions.pids() {
                        Some(audio) => super::plan_roots(&processes(), &audio, &apps, me).into_iter().map(|p| (p, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE.0)).collect(),
                        // Can't tell which programs play sound right now: record everything (doubled apps beat silence).
                        None => vec![everything],
                    }
                };
                let before = live.len();
                live.retain(|l| want.contains(&l.key));
                let mut changed = live.len() != before;
                failed_open.retain(|_, t| t.elapsed() < Duration::from_secs(10));
                for k in want {
                    if live.iter().any(|l| l.key == k) || failed_open.contains_key(&k) {
                        continue;
                    }
                    match Sub::open(k.0, PROCESS_LOOPBACK_MODE(k.1)) {
                        Ok(sub) => {
                            live.push(Live { key: k, sub, ring: new_ring() });
                            changed = true;
                        }
                        Err(e) => {
                            failed_open.insert(k, Instant::now());
                            if k == everything {
                                set(Some(e));
                            }
                        }
                    }
                }
                if changed {
                    *rings.lock().unwrap_or_else(|e| e.into_inner()) = live.iter().map(|l| l.ring.clone()).collect();
                }
                if !live.is_empty() {
                    set(None);
                }
            }
            let mut died = false;
            live.retain_mut(|l| {
                let ok = l.sub.poll(&l.ring).is_ok();
                died |= !ok;
                ok
            });
            if died {
                *rings.lock().unwrap_or_else(|e| e.into_inner()) = live.iter().map(|l| l.ring.clone()).collect();
                next_plan = next_plan.min(Instant::now() + Duration::from_millis(500));
            }
            crate::audio::precise_sleep(Duration::from_millis(4));
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        let pids = &mut *(lp.0 as *mut Vec<u32>);
        if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pids.push(pid);
        }
        BOOL(1)
    }

    pub fn running_apps() -> Vec<String> {
        let mut pids: Vec<u32> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(collect), LPARAM(&mut pids as *mut _ as isize));
        }
        let me = std::process::id();
        let skip = ["explorer.exe", "applicationframehost.exe", "textinputhost.exe", "systemsettings.exe", "shellexperiencehost.exe", "searchhost.exe", "startmenuexperiencehost.exe"];
        let mut names: Vec<String> = processes()
            .into_iter()
            .filter(|p| p.pid != me && pids.contains(&p.pid) && !skip.contains(&p.exe.to_lowercase().as_str()))
            .map(|p| p.exe)
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn run(_: &str, _: &Ring, status: &Mutex<Option<String>>, _: &AtomicBool) {
        *status.lock().unwrap() = Some("App capture needs Windows".into());
    }
    pub fn run_all(_: &Mutex<Vec<Arc<Ring>>>, status: &Mutex<Option<String>>, _: &AtomicBool) {
        *status.lock().unwrap() = Some("App capture needs Windows".into());
    }
    pub fn running_apps() -> Vec<String> {
        Vec::new()
    }
    pub fn processes() -> Vec<Proc> {
        Vec::new()
    }
    pub struct Sessions;
    impl Sessions {
        pub fn new() -> Self {
            Sessions
        }
        pub fn pids(&mut self) -> Option<std::collections::HashSet<u32>> {
            None
        }
    }
}

/// Which programs have sound open (Windows' audio sessions), with the session lists kept open between checks.
pub use imp::Sessions as SessionWatch;
