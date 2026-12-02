//! Global hotkeys: work even when the window isn't focused (or in --headless).
//!
//! Uses Win32 RegisterHotKey on a dedicated thread. Windows delivers WM_HOTKEY
//! to that thread's message queue, so no window is needed. If another app has
//! already claimed a combo, registration fails and the window shows why.

use crate::config::{EffectKind, Hotkey, HotkeyAction};
use crate::control::{all_mics, channel_settings};
use crate::shared::{lk, Shared};
use std::sync::Arc;
use std::time::Instant;

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;
const MOD_NOREPEAT: u32 = 0x4000;

/// Parses "Ctrl+Alt+M" into (modifiers, virtual-key code).
/// A combo needs at least one modifier, except F1–F24 (handy for macro pads).
pub fn parse_combo(s: &str) -> Result<(u32, u32), String> {
    let mut mods = 0;
    let mut key: Option<u32> = None;
    for part in s.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        let p = part.to_ascii_lowercase();
        let m = match p.as_str() {
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            "win" | "windows" | "super" | "cmd" => MOD_WIN,
            _ => 0,
        };
        if m != 0 {
            mods |= m;
            continue;
        }
        if key.is_some() {
            return Err(format!("\"{s}\" has more than one key"));
        }
        key = Some(vk_for(&p).ok_or_else(|| format!("unknown key \"{part}\""))?);
    }
    let vk = key.ok_or_else(|| "no key".to_string())?;
    let is_fkey = (0x70..=0x87).contains(&vk);
    if mods == 0 && !is_fkey {
        return Err("add Ctrl, Alt, Shift or Win (only F-keys work alone)".into());
    }
    Ok((mods, vk))
}

fn vk_for(k: &str) -> Option<u32> {
    let b = k.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_alphanumeric()) {
        return Some(b[0].to_ascii_uppercase() as u32); // 'A'..'Z', '0'..'9' match their VK codes
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    for prefix in ["numpad", "num"] {
        if let Some(n) = k.strip_prefix(prefix).and_then(|n| n.parse::<u32>().ok()) {
            if n <= 9 {
                return Some(0x60 + n);
            }
        }
    }
    Some(match k {
        "left" | "arrowleft" => 0x25,
        "up" | "arrowup" => 0x26,
        "right" | "arrowright" => 0x27,
        "down" | "arrowdown" => 0x28,
        "space" => 0x20,
        "enter" => 0x0D,
        "tab" => 0x09,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "insert" => 0x2D,
        "delete" => 0x2E,
        "pause" => 0x13,
        "minus" | "-" => 0xBD,
        "plus" | "equals" | "=" => 0xBB,
        "comma" | "," => 0xBC,
        "period" | "." => 0xBE,
        _ => return None,
    })
}

/// Runs a hotkey action. Returns a short description for the window.
pub fn run_action(sh: &Shared, action: HotkeyAction) -> String {
    let mics = all_mics(sh);
    if mics.is_empty() {
        return "no mic set up".into();
    }
    match action {
        HotkeyAction::Effect(e) => {
            for &(n, i) in &mics {
                sh.edit_channel(n, i, |s| s.effect = e);
            }
            format!("Effect: {}", e.label())
        }
        HotkeyAction::NextEffect | HotkeyAction::PrevEffect => {
            let step = if action == HotkeyAction::NextEffect { 1 } else { -1 };
            let cur = channel_settings(sh, mics[0].0, mics[0].1).map(|s| s.effect).unwrap_or(EffectKind::None);
            let all = EffectKind::ALL;
            let idx = all.iter().position(|&e| e == cur).unwrap_or(0) as i32;
            let e = all[(idx + step).rem_euclid(all.len() as i32) as usize];
            for &(n, i) in &mics {
                sh.edit_channel(n, i, |s| s.effect = e);
            }
            format!("Effect: {}", e.label())
        }
        HotkeyAction::ToggleMicMute => {
            // If any mic is live, mute them all; otherwise unmute them all.
            let any_live = mics.iter().any(|&(n, i)| channel_settings(sh, n, i).map(|s| !s.muted).unwrap_or(false));
            for &(n, i) in &mics {
                sh.edit_channel(n, i, |s| s.muted = any_live);
            }
            if any_live { "Mic muted".into() } else { "Mic live".into() }
        }
    }
}

/// What should be registered right now: (index in cfg.hotkeys, mods, vk), plus errors.
pub fn plan(enabled: bool, paused: bool, keys: &[Hotkey]) -> (Vec<(usize, u32, u32)>, Vec<(usize, String)>) {
    let mut want = Vec::new();
    let mut errs = Vec::new();
    if !enabled || paused {
        return (want, errs);
    }
    for (i, h) in keys.iter().enumerate() {
        if h.combo.trim().is_empty() {
            continue;
        }
        match parse_combo(&h.combo) {
            Ok((m, vk)) => {
                if want.iter().any(|&(_, m2, vk2)| m2 == m && vk2 == vk) {
                    errs.push((i, "same combo is used twice".into()));
                } else {
                    want.push((i, m, vk));
                }
            }
            Err(e) => errs.push((i, e)),
        }
    }
    (want, errs)
}

#[cfg(windows)]
mod win {
    #[repr(C)]
    pub struct Msg {
        pub hwnd: isize,
        pub message: u32,
        pub wparam: usize,
        pub lparam: isize,
        pub time: u32,
        pub pt: [i32; 2],
        pub private: u32,
    }
    #[link(name = "user32")]
    extern "system" {
        pub fn RegisterHotKey(hwnd: isize, id: i32, mods: u32, vk: u32) -> i32;
        pub fn UnregisterHotKey(hwnd: isize, id: i32) -> i32;
        pub fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
    }
    pub const WM_HOTKEY: u32 = 0x0312;
    pub const PM_REMOVE: u32 = 1;
}

#[cfg(windows)]
pub fn spawn(sh: Arc<Shared>) {
    use std::sync::atomic::Ordering;
    std::thread::Builder::new()
        .name("hotkeys".into())
        .spawn(move || {
            // id -> action; ids are index + 1 (0 isn't allowed)
            let mut registered: Vec<(i32, HotkeyAction)> = Vec::new();
            let mut applied: Option<(bool, bool, Vec<Hotkey>)> = None;
            let mut msg: win::Msg = unsafe { std::mem::zeroed() };
            const TAKEN: &str = "taken by another app (retrying)";
            let mut has_taken = false;
            let mut last_apply = Instant::now();
            loop {
                let (enabled, keys) = {
                    let c = lk(&sh.cfg);
                    (c.hotkeys_enabled, c.hotkeys.clone())
                };
                let paused = sh.hotkeys_paused.load(Ordering::SeqCst);
                let now = (enabled, paused, keys);
                // A combo another app was holding may have been freed: retry every 5 s.
                let retry = has_taken && last_apply.elapsed() > std::time::Duration::from_secs(5);
                if applied.as_ref() != Some(&now) || retry {
                    last_apply = Instant::now();
                    for (id, _) in registered.drain(..) {
                        unsafe { win::UnregisterHotKey(0, id) };
                    }
                    let (want, errs) = plan(now.0, now.1, &now.2);
                    let mut errors: std::collections::HashMap<usize, String> = errs.into_iter().collect();
                    for (i, m, vk) in want {
                        let id = i as i32 + 1;
                        if unsafe { win::RegisterHotKey(0, id, m | MOD_NOREPEAT, vk) } != 0 {
                            registered.push((id, now.2[i].action));
                        } else {
                            errors.insert(i, TAKEN.into());
                        }
                    }
                    has_taken = errors.values().any(|e| e == TAKEN);
                    *lk(&sh.hotkey_errors) = errors;
                    applied = Some(now);
                }
                while unsafe { win::PeekMessageW(&mut msg, 0, 0, 0, win::PM_REMOVE) } != 0 {
                    if msg.message == win::WM_HOTKEY {
                        let id = msg.wparam as i32;
                        if let Some(&(_, action)) = registered.iter().find(|(r, _)| *r == id) {
                            let what = run_action(&sh, action);
                            eprintln!("[hotkey] {what}");
                            *lk(&sh.last_hotkey) = Some((what, Instant::now()));
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        })
        .expect("spawn hotkeys");
}

#[cfg(not(windows))]
pub fn spawn(_sh: Arc<Shared>) {}
