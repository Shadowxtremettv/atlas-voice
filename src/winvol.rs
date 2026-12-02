//! Windows' own per-device controls (the same ones as in Sound settings):
//! a device's level, mute and live peak, and renaming the VB-Cable devices
//! to "Atlas Voice Mic". Devices are found by the name cpal reports, which is
//! Windows' PKEY_Device_FriendlyName.

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DevState {
    /// 0..1, as the slider in Windows Sound settings.
    pub level: f32,
    pub muted: bool,
    /// Live peak 0..1 (only moves while something has the device open).
    pub peak: f32,
}

/// Names the VB-Cable devices get when renamed.
pub const MIC_NAME: &str = "Atlas Voice Mic";
pub const FEED_NAME: &str = "Atlas Voice Mic feed";
/// Name the PC audio virtual speaker gets when renamed.
pub const PC_NAME: &str = "Atlas Voice PC Audio";

/// Which virtual devices to rename.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rename {
    /// VB-Cable -> "Atlas Voice Mic" / "Atlas Voice Mic feed".
    Mic,
    /// The PC audio cable's speaker side -> "Atlas Voice PC Audio".
    PcAudio,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::{BSTR, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName};
    use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
    use windows::Win32::Media::Audio::{eAll, eCapture, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED, STGM_READ, STGM_READWRITE};

    fn com() {
        // The window thread is already a COM apartment; this is a no-op there.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
    }

    fn friendly(d: &IMMDevice) -> Option<String> {
        unsafe {
            let store = d.OpenPropertyStore(STGM_READ).ok()?;
            let v = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            BSTR::try_from(&v).ok().map(|b| b.to_string())
        }
    }

    fn find(name: &str, capture: bool) -> Option<IMMDevice> {
        com();
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let list = en.EnumAudioEndpoints(if capture { eCapture } else { eRender }, DEVICE_STATE_ACTIVE).ok()?;
            for i in 0..list.GetCount().ok()? {
                let d = list.Item(i).ok()?;
                if friendly(&d).map(|f| crate::audio::same_device(&f, name)).unwrap_or(false) {
                    return Some(d);
                }
            }
        }
        None
    }

    /// The Windows audio device with this name (for low-level access).
    pub fn device(name: &str, capture: bool) -> Option<IMMDevice> {
        find(name, capture)
    }

    // Each device's level and peak readers, opened once and reused. Windows' audio engine (audiodg) keeps memory
    // for every reader opened, and the window used to open two new ones per device 4 times a second; over days
    // that added up to gigabytes, in audiodg and in Atlas Voice. They're reopened every 10 minutes (so a device
    // plugged back in gets fresh ones), or straight away if a read fails (device unplugged, Windows audio restarted).
    thread_local! {
        static READERS: std::cell::RefCell<std::collections::HashMap<(String, bool), (IAudioEndpointVolume, Option<IAudioMeterInformation>, std::time::Instant)>> = std::cell::RefCell::new(std::collections::HashMap::new());
        /// Devices just looked for and not found: not searched again for a few seconds (the window asks 4 times a
        /// second, and every search walks all of Windows' audio devices).
        static MISSING: std::cell::RefCell<std::collections::HashMap<(String, bool), std::time::Instant>> = std::cell::RefCell::new(std::collections::HashMap::new());
    }

    /// The cached level and peak readers for a device (opened if needed).
    fn readers(name: &str, capture: bool) -> Option<(IAudioEndpointVolume, Option<IAudioMeterInformation>)> {
        let key = (name.to_string(), capture);
        let cached = READERS.with(|r| r.borrow().get(&key).filter(|e| e.2.elapsed() < std::time::Duration::from_secs(600)).map(|e| (e.0.clone(), e.1.clone())));
        if cached.is_some() {
            return cached;
        }
        if MISSING.with(|m| m.borrow().get(&key).map(|t| t.elapsed() < std::time::Duration::from_secs(5)).unwrap_or(false)) {
            return None;
        }
        let Some(d) = find(name, capture) else {
            MISSING.with(|m| {
                let mut m = m.borrow_mut();
                if m.len() > 32 { m.clear(); }
                m.insert(key, std::time::Instant::now());
            });
            return None;
        };
        MISSING.with(|m| { m.borrow_mut().remove(&key); });
        let vol: IAudioEndpointVolume = unsafe { d.Activate(CLSCTX_ALL, None).ok()? };
        let meter: Option<IAudioMeterInformation> = unsafe { d.Activate(CLSCTX_ALL, None).ok() };
        READERS.with(|r| {
            let mut r = r.borrow_mut();
            if r.len() > 32 { r.clear(); }
            r.insert(key, (vol.clone(), meter.clone(), std::time::Instant::now()));
        });
        Some((vol, meter))
    }

    fn forget(name: &str, capture: bool) {
        READERS.with(|r| { r.borrow_mut().remove(&(name.to_string(), capture)); });
    }

    pub fn state(name: &str, capture: bool) -> Option<DevState> {
        let (vol, meter) = readers(name, capture)?;
        let read = unsafe {
            vol.GetMasterVolumeLevelScalar().ok().map(|level| DevState {
                level,
                muted: vol.GetMute().map(|b| b.as_bool()).unwrap_or(false),
                peak: meter.as_ref().and_then(|m| m.GetPeakValue().ok()).unwrap_or(0.0),
            })
        };
        if read.is_none() { forget(name, capture); }
        read
    }

    // Level and mute use the same cached reader: dragging the Windows level slider used to open a new connection
    // to Windows' audio engine on every frame of the drag (the kind of thing that filled up audiodg before).
    pub fn set_level(name: &str, capture: bool, level: f32) -> bool {
        let Some((vol, _)) = readers(name, capture) else { return false };
        let ok = unsafe { vol.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null()).is_ok() };
        if !ok { forget(name, capture); }
        ok
    }

    pub fn set_mute(name: &str, capture: bool, mute: bool) -> bool {
        let Some((vol, _)) = readers(name, capture) else { return false };
        let ok = unsafe { vol.SetMute(mute, std::ptr::null()).is_ok() };
        if !ok { forget(name, capture); }
        ok
    }

    /// The bit of PROPVARIANT needed for a VT_LPWSTR value.
    #[repr(C)]
    struct StrVariant {
        vt: u16,
        r: [u16; 3],
        ptr: *const u16,
        pad: usize,
    }
    const VT_LPWSTR: u16 = 31;

    /// Rename every VB-Audio Virtual Cable device: the recording side becomes
    /// "Atlas Voice Mic", the playback side "Atlas Voice Mic feed". Needs admin
    /// (Windows keeps device names in a protected place). Returns how many
    /// devices were renamed, or an error message.
    pub fn rename_cable() -> Result<usize, String> {
        rename_devices(Rename::Mic)
    }

    pub fn rename_devices(which: Rename) -> Result<usize, String> {
        com();
        let mut n = 0;
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.message().to_string())?;
            let list = en.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE).map_err(|e| e.message().to_string())?;
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(d) = list.Item(i) else { continue };
                let Some(name) = friendly(&d) else { continue };
                let ours = match which {
                    Rename::Mic => super::is_vb_cable(&name),
                    Rename::PcAudio => crate::pcaudio::is_pc_cable(&name),
                };
                if !ours {
                    continue;
                }
                // Recording endpoints have ids starting "{0.0.1." (capture), playback "{0.0.0.".
                let id: PWSTR = d.GetId().map_err(|e| e.message().to_string())?;
                let id_s = id.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(id.0 as _));
                let capture = id_s.starts_with("{0.0.1.");
                let new_name = match which {
                    Rename::Mic => if capture { MIC_NAME } else { FEED_NAME },
                    // Only the speaker side: that's the name people pick in Windows.
                    Rename::PcAudio if capture => continue,
                    Rename::PcAudio => PC_NAME,
                };
                let store = d.OpenPropertyStore(STGM_READWRITE).map_err(|_| "Windows needs admin permission to rename devices".to_string())?;
                let wide: Vec<u16> = new_name.encode_utf16().chain(std::iter::once(0)).collect();
                let var = StrVariant { vt: VT_LPWSTR, r: [0; 3], ptr: wide.as_ptr(), pad: 0 };
                store.SetValue(&PKEY_Device_DeviceDesc, &var as *const StrVariant as *const windows::core::PROPVARIANT).map_err(|e| e.message().to_string())?;
                store.Commit().map_err(|e| e.message().to_string())?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Every active recording and playback device, read with a brand-new connection to Windows audio.
    /// (cpal keeps one connection for the whole run, which can go stale after Windows Audio restarts.)
    pub fn list_fresh() -> Option<(Vec<String>, Vec<String>)> {
        com();
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let mut out = (Vec::new(), Vec::new());
            for (flow, list) in [(eCapture, &mut out.0), (eRender, &mut out.1)] {
                let l = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE).ok()?;
                for i in 0..l.GetCount().unwrap_or(0) {
                    if let Some(n) = l.Item(i).ok().and_then(|d| friendly(&d)) { list.push(n); }
                }
            }
            Some(out)
        }
    }

    /// Name of Windows' default playback device (what apps play to).
    pub fn default_output() -> Option<String> {
        com();
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let d = en.GetDefaultAudioEndpoint(eRender, windows::Win32::Media::Audio::eConsole).ok()?;
            friendly(&d)
        }
    }

    /// Make `name` Windows' default playback device (for apps, media and
    /// calls), like picking it in the taskbar's sound menu. Uses Windows'
    /// IPolicyConfig interface, the same one sound switchers use.
    pub fn set_default_output(name: &str) -> Result<(), String> {
        use windows::core::{Interface, IUnknown, GUID, HRESULT, PCWSTR};
        com();
        let dev = find(name, false).ok_or_else(|| format!("{name} isn't connected"))?;
        unsafe {
            let id: PWSTR = dev.GetId().map_err(|e| e.message().to_string())?;
            const CLSID_POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
            // Windows 7+ (IPolicyConfig: SetDefaultEndpoint is method 13) and the
            // Vista-era variant (IPolicyConfigVista: method 12); try both.
            const VARIANTS: [(GUID, usize); 2] = [
                (GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8), 13),
                (GUID::from_u128(0x568b9108_44bf_40b4_9006_86afe5b5a620), 12),
            ];
            let try_one = |iid: &GUID, slot: usize| -> Result<(), String> {
                let unk: IUnknown = CoCreateInstance(&CLSID_POLICY, None, CLSCTX_ALL).map_err(|e| e.message().to_string())?;
                let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
                unk.query(iid, &mut p).ok().map_err(|e| e.message().to_string())?;
                if p.is_null() {
                    return Err("not available".into());
                }
                let vt = *(p as *const *const usize);
                type SetDefault = unsafe extern "system" fn(*mut core::ffi::c_void, PCWSTR, i32) -> HRESULT;
                type Release = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
                let set: SetDefault = std::mem::transmute(*vt.add(slot));
                let release: Release = std::mem::transmute(*vt.add(2));
                let mut res = Ok(());
                for role in 0..3 {
                    // console (apps), multimedia, communications (calls)
                    let hr = set(p, PCWSTR(id.0), role);
                    // Only the main role must work; some devices can't be the calls device.
                    if hr.is_err() && role == 0 {
                        res = Err(format!("{} (0x{:08x})", windows::core::Error::from(hr).message(), hr.0 as u32));
                    }
                }
                release(p);
                res
            };
            let mut errs = Vec::new();
            let mut r = Err(String::new());
            for (iid, slot) in VARIANTS.iter() {
                match try_one(iid, *slot) {
                    Ok(()) => {
                        r = Ok(());
                        break;
                    }
                    Err(e) => errs.push(e),
                }
            }
            // The first variant's answer is the meaningful one (the other is for old Windows).
            let r = r.map_err(|_| errs.into_iter().next().unwrap_or_default());
            windows::Win32::System::Com::CoTaskMemFree(Some(id.0 as _));
            r
        }
    }

    /// Open Windows' Sound settings page.
    pub fn open_sound_settings() {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        unsafe {
            let _ = ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from("ms-settings:sound"), None, None, SW_SHOWNORMAL);
        }
    }

    /// Start this app again elevated, just to rename the devices.
    pub fn rename_cable_elevated() -> Result<(), String> {
        rename_elevated(Rename::Mic)
    }

    pub fn rename_elevated(which: Rename) -> Result<(), String> {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let r = unsafe { ShellExecuteW(None, &HSTRING::from("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(match which { Rename::Mic => "--rename-vmic", Rename::PcAudio => "--rename-pcaudio" }), None, SW_HIDE) };
        if r.0 as isize > 32 {
            Ok(())
        } else {
            Err("Windows didn't allow it (the admin prompt was declined)".into())
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn state(_: &str, _: bool) -> Option<DevState> { None }
    pub fn set_level(_: &str, _: bool, _: f32) -> bool { false }
    pub fn set_mute(_: &str, _: bool, _: bool) -> bool { false }
    pub fn rename_cable() -> Result<usize, String> { Err("Windows only".into()) }
    pub fn rename_cable_elevated() -> Result<(), String> { Err("Windows only".into()) }
    pub fn rename_devices(_: Rename) -> Result<usize, String> { Err("Windows only".into()) }
    pub fn rename_elevated(_: Rename) -> Result<(), String> { Err("Windows only".into()) }
    pub fn default_output() -> Option<String> { None }
    pub fn list_fresh() -> Option<(Vec<String>, Vec<String>)> { None }
    pub fn set_default_output(_: &str) -> Result<(), String> { Err("Windows only".into()) }
    pub fn open_sound_settings() {}
}

pub use imp::{default_output, list_fresh, open_sound_settings, rename_cable, rename_cable_elevated, rename_devices, rename_elevated, set_default_output, set_level, set_mute, state};
#[cfg(windows)]
pub use imp::device;

/// A device belonging to the free VB-Audio Virtual Cable (renamed or not).
pub fn is_vb_cable(name: &str) -> bool {
    name.contains("VB-Audio Virtual Cable")
}
