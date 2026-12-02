//! "Atlas Voice PC Audio": a virtual speaker that Windows plays everything
//! into, so all PC sound comes into Atlas Voice as one input instead of going
//! straight to your headphones. You then choose what you hear (the Monitor
//! mix), what the stream gets, and so on, like Wave Link's "System" input.
//!
//! It uses a second virtual cable, separate from the mic cable: VB-Audio's
//! free Hi-Fi Cable (or VB-CABLE A/B/C/D if those are installed).

use crate::winvol::PC_NAME;

/// The PC audio device pair: Windows plays into `sink`, Atlas Voice records `capture`.
#[derive(Clone, Debug, PartialEq)]
pub struct PcCable {
    pub sink: String,
    pub capture: String,
    /// The speaker side shows as "Atlas Voice PC Audio" in Windows.
    pub renamed: bool,
}

/// A device that belongs to a virtual cable usable for PC audio (not the
/// VB-Audio Virtual Cable, which is the mic).
pub fn is_pc_cable(name: &str) -> bool {
    let d = name.to_lowercase();
    d.contains("hi-fi cable") || ["vb-audio cable a", "vb-audio cable b", "vb-audio cable c", "vb-audio cable d"].iter().any(|k| d.contains(k))
}

/// The driver's own name, in the last brackets: "(VB-Audio Hi-Fi Cable)".
/// Both ends of one cable share it, whatever their device names are.
fn family(name: &str) -> String {
    match (name.rfind('('), name.rfind(')')) {
        (Some(a), Some(b)) if b > a => name[a + 1..b].trim().to_lowercase(),
        _ => name.to_lowercase(),
    }
}

/// Find the PC audio cable among the devices Windows lists.
pub fn detect(inputs: &[String], outputs: &[String]) -> Option<PcCable> {
    let mut sinks: Vec<&String> = outputs.iter().filter(|d| is_pc_cable(d)).collect();
    // Hi-Fi Cable first (the one Atlas Voice installs), then cables A, B, ...
    sinks.sort_by_key(|d| (!d.to_lowercase().contains("hi-fi"), d.to_lowercase()));
    for sink in sinks {
        let f = family(sink);
        if let Some(capture) = inputs.iter().find(|d| is_pc_cable(d) && family(d) == f) {
            return Some(PcCable { sink: sink.clone(), capture: capture.clone(), renamed: sink.starts_with(PC_NAME) });
        }
    }
    None
}

/// Where PC sound should go while Atlas Voice isn't routing it: the speakers Windows used before PC audio was
/// turned on, else your Monitor output (never the virtual cable itself).
fn real_speakers(cfg: &crate::config::NodeConfig) -> Option<String> {
    cfg.pc_audio_prev.clone().filter(|d| !is_pc_cable(d)).or_else(|| cfg.outputs.monitor.clone().filter(|d| !is_pc_cable(d)))
}

/// Atlas Voice is closing (or can't play right now) with PC audio on: Windows goes back to your real
/// speakers, so the PC is never left silent playing into a cable nobody is listening to.
pub fn give_back(cfg: &crate::config::NodeConfig) -> bool {
    let Some(sink) = &cfg.pc_audio_sink else { return false };
    let routed = crate::winvol::default_output().map(|d| crate::audio::same_device(&d, sink) || is_pc_cable(&d)).unwrap_or(false);
    if !routed { return false; }
    match real_speakers(cfg) { Some(b) => crate::winvol::set_default_output(&b).is_ok(), None => false }
}

/// Atlas Voice started (or can play again) with PC audio on: send PC sound back through it. Only if Windows
/// is on the speakers it was given back to (a different choice you made yourself is left alone).
pub fn take_over(cfg: &crate::config::NodeConfig) -> bool {
    let Some(sink) = &cfg.pc_audio_sink else { return false };
    let (_, outs) = crate::audio::list_devices();
    let Some(sink_now) = outs.iter().find(|d| crate::audio::same_device(d, sink)).cloned() else { return false };
    let cur = crate::winvol::default_output();
    let ok_to_switch = match (&cur, real_speakers(cfg)) {
        (Some(c), _) if crate::audio::same_device(c, &sink_now) => return true,
        (Some(c), Some(back)) => crate::audio::same_device(c, &back),
        (None, _) => true,
        (Some(_), None) => false,
    };
    ok_to_switch && crate::winvol::set_default_output(&sink_now).is_ok()
}
