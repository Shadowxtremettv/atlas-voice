//! Which virtual mic is available: Atlas Voice's own driver, or the free
//! VB-Audio Virtual Cable (renamed to "Atlas Voice Mic" or not).

use crate::winvol::{is_vb_cable, MIC_NAME};

#[derive(Clone, Debug, PartialEq)]
pub enum VMic {
    None,
    /// Atlas Voice Mic driver: play into `feed`, Discord picks `mic`.
    Driver { feed: String, mic: String },
    /// VB-Cable: play into `feed` (CABLE Input), Discord picks `mic` (CABLE Output).
    Cable { feed: String, mic: String, renamed: bool },
}

impl VMic {
    pub fn feed(&self) -> Option<&str> {
        match self {
            VMic::None => None,
            VMic::Driver { feed, .. } | VMic::Cable { feed, .. } => Some(feed),
        }
    }
    pub fn mic(&self) -> Option<&str> {
        match self {
            VMic::None => None,
            VMic::Driver { mic, .. } | VMic::Cable { mic, .. } => Some(mic),
        }
    }
    /// What to pick in Discord, as Discord lists it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn discord_name(&self) -> Option<&str> {
        self.mic()
    }
}

pub fn detect(inputs: &[String], outputs: &[String]) -> VMic {
    let drv_feed = outputs.iter().find(|d| d.contains("Atlas Voice Mic (feed)"));
    let drv_mic = inputs.iter().find(|d| d.contains("(Atlas Voice Mic)"));
    if let (Some(f), Some(m)) = (drv_feed, drv_mic) {
        return VMic::Driver { feed: f.clone(), mic: m.clone() };
    }
    // Prefer the plain cable over its 16-channel variant if both show up.
    let pick = |list: &[String]| -> Option<String> {
        let mut c: Vec<&String> = list.iter().filter(|d| is_vb_cable(d)).collect();
        c.sort_by_key(|d| d.contains("16ch"));
        c.first().map(|s| s.to_string())
    };
    match (pick(outputs), pick(inputs)) {
        (Some(feed), Some(mic)) => {
            let renamed = mic.starts_with(MIC_NAME);
            VMic::Cable { feed, mic, renamed }
        }
        _ => VMic::None,
    }
}
