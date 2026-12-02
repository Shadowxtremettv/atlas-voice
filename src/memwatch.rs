//! Atlas Voice keeps an eye on its own memory and on Windows' audio engine (audiodg). Once a minute it writes
//! its private memory, memory in RAM, handles and threads, plus audiodg's handle count, to
//! %APPDATA%\AtlasVoice\memory.log. All of them should stay flat; a climb shows when a leak started. Past 2 GB
//! the window offers a restart, and past a million audiodg handles it offers Fix audio. Nothing happens on its own.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Private memory (MB) at the last reading.
pub static PRIVATE_MB: AtomicU64 = AtomicU64::new(0);
/// The window shows "Restart Atlas Voice" past this much private memory (MB).
pub const WARN_MB: u64 = 2048;
/// "Not now" on the memory notice: hidden until Atlas Voice next opens.
pub static HIDE: AtomicBool = AtomicBool::new(false);
/// audiodg's open handles at the last reading (0 = couldn't read). Normal is a few hundred.
pub static AUDIODG_HANDLES: AtomicU64 = AtomicU64::new(0);
/// The window offers Fix audio past this many audiodg handles.
pub const AUDIODG_WARN: u64 = 1_000_000;
/// "Not now" on the audiodg notice.
pub static HIDE_AUDIODG: AtomicBool = AtomicBool::new(false);

pub struct Mem {
    pub private_mb: u64,
    pub ram_mb: u64,
    pub handles: u32,
    pub threads: u32,
}

pub fn log_path() -> std::path::PathBuf {
    let base = std::env::var("APPDATA").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("."));
    base.join("AtlasVoice").join("memory.log")
}

fn write_log(line: &str) {
    use std::io::Write;
    let p = log_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    if std::fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) { let _ = std::fs::remove_file(&p); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "[{now}] v{} {line}", env!("CARGO_PKG_VERSION"));
    }
}

/// Starts the once-a-minute check on a background thread.
pub fn start() {
    let _ = std::thread::Builder::new().name("memwatch".into()).spawn(|| {
        let started = std::time::Instant::now();
        loop {
            let dg = audiodg_handles();
            AUDIODG_HANDLES.store(dg.unwrap_or(0) as u64, Ordering::Relaxed);
            if let Some(m) = read() {
                PRIVATE_MB.store(m.private_mb, Ordering::Relaxed);
                let up = started.elapsed().as_secs();
                let dg = dg.map(|n| n.to_string()).unwrap_or_else(|| "?".into());
                write_log(&format!("up {}h{:02}m: private {} MB, in RAM {} MB, handles {}, threads {}, audiodg handles {dg}", up / 3600, (up / 60) % 60, m.private_mb, m.ram_mb, m.handles, m.threads));
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
    });
}

pub fn over_limit() -> Option<u64> {
    let mb = PRIVATE_MB.load(Ordering::Relaxed);
    (mb >= WARN_MB && !HIDE.load(Ordering::Relaxed)).then_some(mb)
}

/// audiodg's handle count when it's far too high (Windows' audio engine needs a restart: Fix audio).
pub fn audiodg_over() -> Option<u64> {
    let n = AUDIODG_HANDLES.load(Ordering::Relaxed);
    (n >= AUDIODG_WARN && !HIDE_AUDIODG.load(Ordering::Relaxed)).then_some(n)
}

/// How many handles Windows' audio engine (audiodg.exe) has open. Needs no admin rights.
#[cfg(windows)]
pub fn audiodg_handles() -> Option<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows::Win32::System::Threading::{GetProcessHandleCount, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut pid = None;
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let len = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                if String::from_utf16_lossy(&pe.szExeFile[..len]).eq_ignore_ascii_case("audiodg.exe") { pid = Some(pe.th32ProcessID); break; }
                if Process32NextW(snap, &mut pe).is_err() { break; }
            }
        }
        let _ = CloseHandle(snap);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid?).ok()?;
        let mut n = 0u32;
        let ok = GetProcessHandleCount(h, &mut n).is_ok();
        let _ = CloseHandle(h);
        ok.then_some(n)
    }
}

#[cfg(not(windows))]
pub fn audiodg_handles() -> Option<u32> { None }

#[cfg(windows)]
pub fn read() -> Option<Mem> {
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32};
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount};
    unsafe {
        let proc = GetCurrentProcess();
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        if !K32GetProcessMemoryInfo(proc, &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb).as_bool() {
            return None;
        }
        let mut handles = 0u32;
        let _ = GetProcessHandleCount(proc, &mut handles);
        let mut threads = 0u32;
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            let me = GetCurrentProcessId();
            let mut te = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
            if Thread32First(snap, &mut te).is_ok() {
                loop {
                    if te.th32OwnerProcessID == me { threads += 1; }
                    if Thread32Next(snap, &mut te).is_err() { break; }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
        Some(Mem { private_mb: (pmc.PrivateUsage / (1024 * 1024)) as u64, ram_mb: (pmc.WorkingSetSize / (1024 * 1024)) as u64, handles, threads })
    }
}

#[cfg(not(windows))]
pub fn read() -> Option<Mem> { None }
