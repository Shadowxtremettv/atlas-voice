//! When the window redraws. Every redraw draws the whole mixer again on the graphics card, so it only happens when
//! something on screen changed:
//! - the mouse or keyboard (egui handles those itself);
//! - a meter moved. The audio engine updates the meters 20 times a second, so that's at most 20 redraws a second
//!   while the window is in front or under the mouse, and 10 while another app (a game) has the keyboard;
//! - a setting changed somewhere else (a hotkey, the Stream Deck, the other PC), the other PC came or went, or an
//!   error appeared;
//! - a slow check, 4 times a second, for everything else (status lines, Windows' own volume and mute).
//! Silence moves no meter, so a quiet mixer redraws 4 times a second.
//!
//! Before 0.7.12 the window asked for a redraw "in 33 ms" after every frame, and egui takes 1/60 s off every such
//! delay, so it really redrew about 50 times a second whatever happened, most of them identical.

use crate::shared::{lk, Shared};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// The window is in front, or the mouse is over it.
pub const SHOWN: u8 = 0;
/// The window can be seen but another app has the keyboard (a game, OBS, the browser).
pub const BEHIND: u8 = 1;
/// Minimized: the window's own once-a-second check is enough.
pub const HIDDEN: u8 = 2;

/// The slow check the window schedules for itself after every frame.
pub const FALLBACK: Duration = Duration::from_millis(250);

/// Everything on screen that can change without the mouse or keyboard.
#[derive(PartialEq, Default, Debug)]
struct Seen {
    meters: HashMap<(u64, u32), i16>,
    version: u64,
    peer: Option<(u64, usize, bool)>,
    hotkey: Option<Instant>,
    errors: (usize, usize),
}

/// A meter level as the window draws it: dB from -60 (an empty bar) to the top, in quarter-dB steps. Anything
/// quieter than -60 dB draws as an empty bar, so silence never causes a redraw.
pub fn step(level: f32) -> i16 {
    let db = (20.0 * level.max(1e-5).log10()).clamp(-60.0, crate::config::VOL_MAX_DB);
    (db * 4.0).round() as i16
}

fn look(sh: &Shared) -> Seen {
    // One lock at a time, each released at the end of its own line. The window locks some of these together in
    // another order (peer, then meters), so holding two at once here could leave both waiting on each other forever.
    let meters = lk(&sh.meters).iter().map(|(k, v)| (*k, step(*v))).collect();
    let peer = lk(&sh.peer).as_ref().map(|p| (p.node_id, p.channels.len(), p.allow_into_mic));
    let hotkey = lk(&sh.last_hotkey).as_ref().map(|(_, t)| *t);
    let chan = lk(&sh.chan_errors).len();
    let out = lk(&sh.output_errors).len();
    Seen { meters, version: sh.version(), peer, hotkey, errors: (chan, out) }
}

/// Shortest time between two redraws this watcher asks for, by window state. Just under the engine's 50 ms
/// between meter updates, so each update gets its own redraw (or every other one, behind a game).
fn gap(state: u8) -> Option<Duration> {
    match state {
        SHOWN => Some(Duration::from_millis(45)),
        BEHIND => Some(Duration::from_millis(95)),
        _ => None,
    }
}

/// Starts the watcher. Returns the window-state flag (SHOWN / BEHIND / HIDDEN) the window keeps up to date; the
/// watcher stops once the window drops it.
pub fn spawn(sh: Arc<Shared>, ctx: eframe::egui::Context) -> Arc<AtomicU8> {
    let state = Arc::new(AtomicU8::new(SHOWN));
    let weak = Arc::downgrade(&state);
    let _ = std::thread::Builder::new().name("redraw".into()).spawn(move || run(sh, ctx, weak));
    state
}

fn run(sh: Arc<Shared>, ctx: eframe::egui::Context, state: Weak<AtomicU8>) {
    let mut seen = Seen::default();
    let mut last = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(25));
        let Some(st) = state.upgrade() else { return };
        let Some(gap) = gap(st.load(Ordering::Relaxed)) else { continue };
        drop(st);
        if last.elapsed() < gap {
            continue;
        }
        let now = look(&sh);
        if now != seen {
            seen = now;
            last = Instant::now();
            // A tiny delay, not request_repaint(): egui answers a plain request with two redraws.
            ctx.request_repaint_after(Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watcher and the window lock the same state. In the first draft of 0.7.12 the watcher held the meters and
    /// then asked for the other PC's state, while the window held that and asked for the meters: both waited on
    /// each other forever and the window froze.
    #[test]
    fn watcher_never_blocks_the_window() {
        let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let sh = Arc::new(Shared::new("redraw-lock-test".into(), Default::default(), sock, 0));
        let (done, finished) = std::sync::mpsc::channel();
        let (sh1, done1) = (sh.clone(), done.clone());
        std::thread::spawn(move || {
            for _ in 0..200_000 {
                let _ = look(&sh1);
            }
            let _ = done1.send(());
        });
        std::thread::spawn(move || {
            for i in 0..200_000u32 {
                // Like app.rs's View: the other PC's state, then the meters, both held together.
                let peer = lk(&sh.peer);
                lk(&sh.meters).insert((1, i % 8), (i % 100) as f32 / 100.0);
                drop(peer);
            }
            let _ = done.send(());
        });
        for _ in 0..2 {
            finished.recv_timeout(Duration::from_secs(30)).expect("the redraw watcher and the window blocked each other");
        }
    }

    #[test]
    fn silence_and_tiny_changes_cause_no_redraw() {
        assert_eq!(step(0.0), step(1e-9));
        assert_eq!(step(0.0), step(0.0009)); // -61 dB: still an empty bar
        assert_eq!(step(0.5), step(0.5001));
        assert_ne!(step(0.5), step(0.45));
    }
}
