use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Gaming,
    Streaming,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::Gaming => "Gaming PC",
            Role::Streaming => "Streaming PC",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceKind {
    /// A recording device (mic, interface input, virtual cable output).
    Input,
    /// Whatever is playing on an output device (WASAPI loopback).
    Loopback,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MicInput {
    First,
    Second,
    Mix,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum EffectKind {
    None,
    Deep,
    Chipmunk,
    Robot,
    Radio,
    Demon,
    Alien,
    Echo,
    Cave,
}

impl EffectKind {
    pub const ALL: [EffectKind; 9] = [
        EffectKind::None,
        EffectKind::Deep,
        EffectKind::Chipmunk,
        EffectKind::Robot,
        EffectKind::Radio,
        EffectKind::Demon,
        EffectKind::Alien,
        EffectKind::Echo,
        EffectKind::Cave,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            EffectKind::None => "Clean",
            EffectKind::Deep => "Deep",
            EffectKind::Chipmunk => "Chipmunk",
            EffectKind::Robot => "Robot",
            EffectKind::Radio => "Radio",
            EffectKind::Demon => "Demon",
            EffectKind::Alien => "Alien",
            EffectKind::Echo => "Echo",
            EffectKind::Cave => "Cave",
        }
    }
}

/// Per-channel settings. These are owned by the PC the device is plugged into,
/// but can be edited from either PC.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ChannelSettings {
    pub gain_db: f32,
    pub muted: bool,
    /// Goes into the Monitor (headphones) mix.
    pub to_monitor: bool,
    /// Goes into the Stream mix on the Streaming PC.
    pub to_stream: bool,
    /// Goes into the Voice output (virtual mic for Discord etc.).
    pub to_voice: bool,
    /// Treat as a mic: mono, noise gate and voice effects.
    pub is_mic: bool,
    pub mic_input: MicInput,
    pub effect: EffectKind,
    pub effect_mix: f32,
    pub gate_on: bool,
    pub gate_db: f32,
    /// Level of this source in each mix (Wave Link style), on top of gain_db.
    pub mon_db: f32,
    pub stream_db: f32,
    pub voice_db: f32,
    /// Noise cancellation on this mic (RNNoise). Adds 10 ms of delay.
    pub denoise: bool,
    /// Mic tone, in dB (-12..+12).
    pub eq_bass: f32,
    pub eq_mid: f32,
    pub eq_treble: f32,
}

impl Default for ChannelSettings {
    fn default() -> Self {
        Self {
            gain_db: 0.0,
            muted: false,
            to_monitor: true,
            to_stream: true,
            to_voice: false,
            is_mic: false,
            mic_input: MicInput::First,
            effect: EffectKind::None,
            effect_mix: 1.0,
            gate_on: false,
            gate_db: -45.0,
            mon_db: 0.0,
            stream_db: 0.0,
            voice_db: 0.0,
            denoise: false,
            eq_bass: 0.0,
            eq_mid: 0.0,
            eq_treble: 0.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct ChannelConfig {
    pub id: u32,
    pub name: String,
    pub device: String,
    pub kind: SourceKind,
    pub settings: ChannelSettings,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct OutputsConfig {
    /// Headphones / speakers on this PC.
    pub monitor: Option<String>,
    /// Device OBS captures (Streaming PC only).
    pub stream: Option<String>,
    /// Virtual mic device for Discord / games.
    pub voice: Option<String>,
}

/// What a global hotkey does. Mic actions apply to every mic on both PCs.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum HotkeyAction {
    Effect(EffectKind),
    NextEffect,
    PrevEffect,
    ToggleMicMute,
}

impl HotkeyAction {
    pub fn label(&self) -> String {
        match self {
            HotkeyAction::Effect(e) => format!("Effect: {}", e.label()),
            HotkeyAction::NextEffect => "Next effect".into(),
            HotkeyAction::PrevEffect => "Previous effect".into(),
            HotkeyAction::ToggleMicMute => "Mute / unmute mic".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Hotkey {
    /// e.g. "Ctrl+Alt+1". Empty = not set.
    pub combo: String,
    pub action: HotkeyAction,
}

pub fn default_hotkeys() -> Vec<Hotkey> {
    let mut v = vec![
        Hotkey { combo: "Ctrl+Alt+M".into(), action: HotkeyAction::ToggleMicMute },
        Hotkey { combo: "Ctrl+Alt+Right".into(), action: HotkeyAction::NextEffect },
        Hotkey { combo: "Ctrl+Alt+Left".into(), action: HotkeyAction::PrevEffect },
    ];
    for (i, e) in EffectKind::ALL.iter().enumerate() {
        v.push(Hotkey { combo: format!("Ctrl+Alt+{}", i + 1), action: HotkeyAction::Effect(*e) });
    }
    v
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct NodeConfig {
    pub node_id: u64,
    pub node_name: String,
    pub role: Role,
    pub room_code: String,
    pub data_port: u16,
    pub manual_peer: String,
    pub channels: Vec<ChannelConfig>,
    pub outputs: OutputsConfig,
    pub next_channel_id: u32,
    /// Global hotkeys work even when the window isn't focused.
    pub hotkeys_enabled: bool,
    pub hotkeys: Vec<Hotkey>,
    /// Check Atlas for updates in the background.
    pub auto_update: bool,
    /// Override for the update address (empty = the built-in Atlas URL).
    pub update_url: String,
    /// Install updates by themselves (right after opening, or when closing).
    pub auto_install: bool,
    /// Version that ran last time, to say "Updated to …" after an update.
    pub last_version: String,
    /// Version an update was trying to install (cleared on the next start).
    pub update_attempt: String,
    /// An update version that failed to install: not retried automatically.
    pub skip_auto_version: String,
    /// Master level and mute of each output mix.
    pub masters: Masters,
    /// Sound pads (soundboard).
    pub sounds: Vec<Sound>,
    pub next_sound_id: u32,
    /// The user's permission for sound pads and other non-mic sources to play
    /// through the virtual mic (Voice mix). None = decide from older settings.
    pub allow_into_mic: Option<bool>,
    /// Connect over the internet (STUN + UPnP + encrypted link).
    pub internet: bool,
    /// This PC's secret for encrypted internet links (base64, 32 bytes).
    pub net_secret: String,
    /// The connection code pasted from the other PC.
    pub remote_code: String,
    /// Smallest audio buffers (lowest delay; may crackle on slow PCs).
    pub low_latency: bool,
    /// Audio quality between the PCs: Opus kbps per input (0 = uncompressed).
    pub net_kbps: u32,
    /// Capture cards the user removed: not added again automatically.
    pub auto_dismissed: Vec<String>,
    /// Left-to-right order of the mix columns in the mixer.
    pub mix_order: Vec<MixSlot>,
    /// Built-in mixes (Monitor / Stream / Mic) the user deleted: hidden from
    /// the mixer and not played, but their output is remembered for "bring back".
    pub hidden_mixes: Vec<MixSlot>,
    /// "Atlas Voice PC Audio" is on: Windows plays everything into this
    /// virtual speaker and Atlas Voice records it as the "PC audio" input.
    /// Never used as an output for a mix (that would loop).
    pub pc_audio_sink: Option<String>,
    /// Windows' default speakers before PC audio was turned on (put back when it's turned off).
    pub pc_audio_prev: Option<String>,
    /// Mixes the user created (on top of Monitor, Stream and Mic).
    pub mixes: Vec<CustomMix>,
    pub next_mix_id: u32,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            node_id: random_u64(),
            node_name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "My PC".into()),
            role: Role::Gaming,
            room_code: "stream".into(),
            data_port: 47801,
            manual_peer: String::new(),
            channels: Vec::new(),
            outputs: OutputsConfig::default(),
            next_channel_id: 1,
            hotkeys_enabled: true,
            hotkeys: default_hotkeys(),
            auto_update: true,
            update_url: String::new(),
            auto_install: true,
            last_version: String::new(),
            update_attempt: String::new(),
            skip_auto_version: String::new(),
            masters: Masters::default(),
            sounds: Vec::new(),
            next_sound_id: 1,
            allow_into_mic: None,
            internet: false,
            net_secret: String::new(),
            remote_code: String::new(),
            low_latency: true,
            net_kbps: 128,
            auto_dismissed: Vec::new(),
            mix_order: Vec::new(),
            hidden_mixes: Vec::new(),
            pc_audio_sink: None,
            pc_audio_prev: None,
            mixes: Vec::new(),
            next_mix_id: 1,
        }
    }
}

pub fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    h.write_u128(nanos);
    h.write_u32(std::process::id());
    h.finish()
}

pub fn config_path(profile: &str) -> PathBuf {
    let base = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    base.join("AtlasVoice").join(format!("{profile}.json"))
}

/// The copy of the last settings that loaded fine, kept next to the settings file.
fn backup_path(path: &std::path::Path) -> PathBuf {
    path.with_extension("json.bak")
}

pub fn load(profile: &str) -> NodeConfig {
    let path = config_path(profile);
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<NodeConfig>(&s).ok());
    let cfg = match read(&path) {
        Some(c) => {
            // Loaded fine: this becomes the backup.
            let _ = std::fs::copy(&path, backup_path(&path));
            Some(c)
        }
        None if path.exists() => {
            // The settings file is damaged (the PC lost power or Atlas Voice was killed while saving). Keep the damaged
            // file for Atlas to look at, and use the backup instead of starting over with empty settings.
            let _ = std::fs::copy(&path, path.with_extension("json.broken"));
            crate::crash::note(&format!("settings file {} was damaged; using the backup", path.display()));
            read(&backup_path(&path))
        }
        None => {
            // Older builds kept settings under their old names; carry them over once.
            let base = path.parent().and_then(|p| p.parent()).map(|p| p.to_path_buf());
            ["DuoMix", "Atlas Audio Mixer", "AtlasAudioMixer"]
                .iter()
                .filter_map(|n| base.as_ref().map(|b| b.join(n).join(format!("{profile}.json"))))
                .find_map(|p| read(&p))
        }
    };
    let mut cfg = cfg.unwrap_or_default();
    cfg.migrate();
    // Persist immediately so the node id stays stable.
    save(profile, &cfg);
    cfg
}

/// Writes the settings safely: to a temporary file first, then swapped in, so a crash or power cut while saving
/// can never leave a half-written (unreadable) settings file behind. Returns false if it couldn't be written.
pub fn save(profile: &str, cfg: &NodeConfig) -> bool {
    match serde_json::to_string_pretty(cfg) {
        Ok(s) => save_text(&config_path(profile), &s),
        Err(_) => false,
    }
}

pub fn save_text(path: &std::path::Path, text: &str) -> bool {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()
    })();
    // rename() replaces the old file in one step on Windows (MoveFileEx with REPLACE_EXISTING).
    written.is_ok() && std::fs::rename(&tmp, path).is_ok()
}

/// Three-way merge of settings: `base` is what the window started its frame with, `mine` what the window made
/// of it, `theirs` what the settings became meanwhile (a hotkey, the Stream Deck or the other PC changed them).
/// Every field keeps whichever side changed it; when both changed the same field, the window wins (it's what the
/// user just did on screen). Lists of things with an id (inputs, mixes, sound pads) are matched by id.
pub fn merge3(base: &NodeConfig, mine: &NodeConfig, theirs: &NodeConfig) -> NodeConfig {
    use serde_json::{to_value, Value};
    fn ids(a: &[Value]) -> Option<Vec<Value>> {
        a.iter().map(|v| v.get("id").cloned()).collect()
    }
    fn merge(base: &Value, mine: &Value, theirs: &Value) -> Value {
        if mine == base {
            return theirs.clone();
        }
        if theirs == base || theirs == mine {
            return mine.clone();
        }
        match (base, mine, theirs) {
            (Value::Object(b), Value::Object(m), Value::Object(t)) => {
                let mut out = serde_json::Map::new();
                let mut keys: Vec<&String> = m.keys().chain(t.keys()).chain(b.keys()).collect();
                keys.dedup();
                let mut seen = std::collections::HashSet::new();
                for k in keys {
                    if !seen.insert(k) {
                        continue;
                    }
                    let (bv, mv, tv) = (b.get(k), m.get(k), t.get(k));
                    let v = if mv == bv {
                        tv.cloned()
                    } else if tv == bv {
                        mv.cloned()
                    } else {
                        match (bv, mv, tv) {
                            (Some(bv), Some(mv), Some(tv)) => Some(merge(bv, mv, tv)),
                            _ => mv.cloned(),
                        }
                    };
                    if let Some(v) = v {
                        out.insert(k.clone(), v);
                    }
                }
                Value::Object(out)
            }
            (Value::Array(b), Value::Array(m), Value::Array(t)) => match (ids(b), ids(m), ids(t)) {
                (Some(bi), Some(mi), Some(_)) => {
                    // Which items there are, and their order: from whichever side changed that (the window if both).
                    let order = if mi == bi { t } else { m };
                    let find = |a: &Vec<Value>, id: &Value| a.iter().find(|v| v.get("id") == Some(id)).cloned();
                    Value::Array(
                        order
                            .iter()
                            .map(|el| {
                                let id = el.get("id").cloned().unwrap_or(Value::Null);
                                match (find(b, &id), find(m, &id), find(t, &id)) {
                                    (Some(bv), Some(mv), Some(tv)) => merge(&bv, &mv, &tv),
                                    (_, Some(mv), _) if std::ptr::eq(order, m) => mv,
                                    (_, _, Some(tv)) => tv,
                                    _ => el.clone(),
                                }
                            })
                            .collect(),
                    )
                }
                _ if b.len() == m.len() && m.len() == t.len() => Value::Array(b.iter().zip(m).zip(t).map(|((b, m), t)| merge(b, m, t)).collect()),
                _ => mine.clone(),
            },
            _ => mine.clone(),
        }
    }
    let (Ok(b), Ok(m), Ok(t)) = (to_value(base), to_value(mine), to_value(theirs)) else { return mine.clone() };
    serde_json::from_value(merge(&b, &m, &t)).unwrap_or_else(|_| mine.clone())
}

/// The channel id used for the sound pads on each PC.
pub const SOUNDBOARD_ID: u32 = 0xFFFF_0001;
/// Device name marking the sound-pad channel (no real device behind it).
pub const SOUNDBOARD_DEV: &str = "@soundboard";

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Masters {
    pub mon_db: f32,
    pub stream_db: f32,
    pub voice_db: f32,
    pub mon_mute: bool,
    pub stream_mute: bool,
    pub voice_mute: bool,
}

impl Default for Masters {
    fn default() -> Self {
        Self { mon_db: 0.0, stream_db: 0.0, voice_db: 0.0, mon_mute: false, stream_mute: false, voice_mute: false }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Sound {
    pub id: u32,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub volume_db: f32,
}

impl NodeConfig {
    /// May non-mic sources (sound pads, game audio, music) go into the virtual mic?
    pub fn into_mic_allowed(&self) -> bool {
        self.allow_into_mic.unwrap_or(false)
    }

    /// Fill in settings added in newer versions so older config files keep working.
    pub fn migrate(&mut self) {
        self.cap_volumes();
        if self.allow_into_mic.is_none() {
            // Someone already sending a non-mic source to Voice chose that on purpose.
            let used = self.channels.iter().any(|c| !c.settings.is_mic && c.settings.to_voice && c.device != SOUNDBOARD_DEV);
            self.allow_into_mic = Some(used);
        }
        if self.net_secret.is_empty() {
            self.net_secret = crate::crypto::new_secret_b64();
        }
        if !self.channels.iter().any(|c| c.device == SOUNDBOARD_DEV) {
            let mut settings = ChannelSettings::default();
            settings.to_voice = false;
            self.channels.push(ChannelConfig {
                id: SOUNDBOARD_ID,
                name: "Sound pads".into(),
                device: SOUNDBOARD_DEV.into(),
                kind: SourceKind::Input,
                settings,
            });
        }
    }
}

/// Most custom mixes a PC can have.
pub const MAX_MIXES: usize = 6;

/// A mix the user created, played into its own output device on this PC.
/// Every input (from either PC) has its own on/off and level in it.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct CustomMix {
    pub id: u32,
    pub name: String,
    pub device: Option<String>,
    pub db: f32,
    pub mute: bool,
    /// Per input, keyed "node_id:channel_id". Missing = not in this mix.
    pub sends: std::collections::BTreeMap<String, MixSend>,
}

impl Default for CustomMix {
    fn default() -> Self {
        Self { id: 0, name: "New mix".into(), device: None, db: 0.0, mute: false, sends: Default::default() }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct MixSend {
    pub on: bool,
    pub db: f32,
}

impl Default for MixSend {
    fn default() -> Self {
        Self { on: false, db: 0.0 }
    }
}

pub fn send_key(node: u64, chan: u32) -> String {
    format!("{node}:{chan}")
}

/// The loudest any volume control goes: 0 dB, the level Windows plays it at.
/// Atlas Voice turns sound down, never louder (protects ears).
pub const VOL_MAX_DB: f32 = 0.0;

impl ChannelSettings {
    /// Input level and per-mix levels at most the normal level.
    pub fn cap_volumes(&mut self) {
        for v in [&mut self.gain_db, &mut self.mon_db, &mut self.stream_db, &mut self.voice_db] {
            *v = v.min(VOL_MAX_DB);
        }
    }
}

/// One column in the mixer: a built-in mix or one the user created.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum MixSlot {
    Monitor,
    Stream,
    Mic,
    Custom(u32),
}

impl NodeConfig {
    /// The mix order with every mix exactly once (adds new mixes at the end,
    /// drops deleted ones).
    pub fn mix_columns(&self) -> Vec<MixSlot> {
        let mut out: Vec<MixSlot> = Vec::new();
        let valid = |s: &MixSlot| match s {
            MixSlot::Custom(id) => self.mixes.iter().any(|m| m.id == *id),
            _ => !self.hidden_mixes.contains(s),
        };
        for s in &self.mix_order {
            if valid(s) && !out.contains(s) {
                out.push(*s);
            }
        }
        for s in [MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic].into_iter().chain(self.mixes.iter().map(|m| MixSlot::Custom(m.id))) {
            if valid(&s) && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// Bring every saved volume down to at most the normal level (older
    /// versions allowed boosting up to +12 dB).
    pub fn cap_volumes(&mut self) {
        let cap = |v: &mut f32| *v = v.min(VOL_MAX_DB);
        for c in self.channels.iter_mut() {
            c.settings.cap_volumes();
        }
        cap(&mut self.masters.mon_db);
        cap(&mut self.masters.stream_db);
        cap(&mut self.masters.voice_db);
        for m in self.mixes.iter_mut() {
            cap(&mut m.db);
            for s in m.sends.values_mut() {
                cap(&mut s.db);
            }
        }
        for s in self.sounds.iter_mut() {
            cap(&mut s.volume_db);
        }
    }

    /// Is this mix shown and played? (Built-in mixes can be deleted.)
    pub fn mix_on(&self, slot: MixSlot) -> bool {
        match slot {
            MixSlot::Custom(id) => self.mixes.iter().any(|m| m.id == id),
            _ => !self.hidden_mixes.contains(&slot),
        }
    }

    /// Delete a mix: the user's own mixes are removed for good; built-in
    /// ones are hidden and stop playing (bring them back with the + button).
    pub fn delete_mix(&mut self, slot: MixSlot) {
        match slot {
            MixSlot::Custom(id) => self.mixes.retain(|m| m.id != id),
            _ => {
                if !self.hidden_mixes.contains(&slot) {
                    self.hidden_mixes.push(slot);
                }
            }
        }
        self.mix_order.retain(|s| *s != slot);
    }

    /// Bring a deleted built-in mix back (at the end of the columns).
    pub fn restore_mix(&mut self, slot: MixSlot) {
        self.hidden_mixes.retain(|s| *s != slot);
        let mut cols = self.mix_columns();
        cols.retain(|s| *s != slot);
        cols.push(slot);
        self.mix_order = cols;
    }

    /// Move a mix column one step left (-1) or right (+1).
    pub fn move_mix(&mut self, slot: MixSlot, step: i32) {
        let mut cols = self.mix_columns();
        if let Some(i) = cols.iter().position(|s| *s == slot) {
            let j = i as i32 + step;
            if j >= 0 && (j as usize) < cols.len() {
                cols.swap(i, j as usize);
            }
        }
        self.mix_order = cols;
    }
}
