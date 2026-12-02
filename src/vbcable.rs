//! One-click VB-Audio Virtual Cable setup.
//!
//! VB-Cable's license doesn't allow bundling it inside another installer
//! without a redistribution license from VB-Audio, so instead Atlas Voice
//! fetches it from VB-Audio's own site when the user asks:
//!   1. read https://vb-audio.com/Cable/ to find the current driver pack (.zip)
//!   2. download it over https (only from vb-audio.com)
//!   3. unzip it and check VBCABLE_Setup_x64.exe is validly signed by VB-Audio
//!   4. open it with admin rights; the user clicks "Install Driver" once
//!
//! The same path installs VB-Audio's free Hi-Fi Cable, used for
//! "Atlas Voice PC Audio" (a second virtual device, so it doesn't clash with
//! the mic cable).

use crate::shared::lk;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const PAGE_URL: &str = "https://vb-audio.com/Cable/";
const FALLBACK_ZIP: &str = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip";
const HIFI_FALLBACK_ZIP: &str = "https://download.vb-audio.com/Download_CABLE/HiFiCableAsioBridgeSetup_v1007.zip";

/// Which VB-Audio driver to fetch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Product {
    /// VB-Audio Virtual Cable: the virtual mic.
    Cable,
    /// VB-Audio Hi-Fi Cable: "Atlas Voice PC Audio".
    HiFi,
}

impl Product {
    /// The file-name stem of its download on VB-Audio's page.
    fn stem(self) -> &'static str {
        match self {
            Product::Cable => "VBCABLE_Driver_Pack",
            Product::HiFi => "HiFiCableAsioBridgeSetup",
        }
    }
    fn fallback(self) -> &'static str {
        match self {
            Product::Cable => FALLBACK_ZIP,
            Product::HiFi => HIFI_FALLBACK_ZIP,
        }
    }
    fn folder(self) -> &'static str {
        match self {
            Product::Cable => "AtlasVoice-VBCable",
            Product::HiFi => "AtlasVoice-HiFiCable",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Idle,
    Finding,
    Downloading,
    Checking,
    /// VB-Cable's installer is open: waiting for the user to click Install Driver.
    InstallerOpen,
    Failed(String),
}

pub type Progress = Arc<Mutex<Step>>;

/// Find the driver pack link on VB-Audio's page (e.g. ".../VBCABLE_Driver_Pack45.zip").
#[cfg_attr(not(test), allow(dead_code))]
pub fn find_zip_url(html: &str) -> Option<String> {
    find_url(html, Product::Cable)
}

/// Find a product's newest download link on VB-Audio's page.
pub fn find_url(html: &str, product: Product) -> Option<String> {
    let stem = product.stem();
    let mut best: Option<(u32, String)> = None;
    for (i, _) in html.match_indices(stem) {
        let start = html[..i].rfind(|c| c == '"' || c == '\'' || c == '=').map(|p| p + 1).unwrap_or(i);
        let rest = &html[i..];
        // A mention without a .zip after it (plain text on the page) is skipped; it used to end the whole search,
        // so a good link found earlier was thrown away and the older built-in link was used instead.
        let Some(end) = rest.find(".zip").map(|e| i + e + 4) else { continue };
        let url = html[start..end].trim().to_string();
        let ver: u32 = rest[stem.len()..].trim_start_matches("_v").chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
        let url = if url.starts_with("http") { url } else { format!("https://download.vb-audio.com/Download_CABLE/{}", &html[i..end]) };
        if allowed(&url) && best.as_ref().map(|b| ver > b.0).unwrap_or(true) {
            best = Some((ver, url));
        }
    }
    best.map(|b| b.1)
}

/// Only ever download from VB-Audio over https.
pub fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split('/').next().unwrap_or("").to_lowercase();
    host == "vb-audio.com" || host.ends_with(".vb-audio.com")
}

fn work(product: Product) -> PathBuf {
    let d = std::env::temp_dir().join(product.folder());
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The installer to run from an unpacked download: VB-Cable's 64-bit setup,
/// or for other packs the setup program in it (64-bit one if there are two).
pub fn pick_setup(files: &[PathBuf], product: Product) -> Option<PathBuf> {
    let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if product == Product::Cable {
        return files.iter().find(|p| name(p) == "vbcable_setup_x64.exe").cloned();
    }
    let mut c: Vec<&PathBuf> = files.iter().filter(|p| name(p).ends_with(".exe") && name(p).contains("setup")).collect();
    c.sort_by_key(|p| !(name(p).contains("x64") || name(p).contains("64")));
    c.first().map(|p| (*p).clone())
}

fn all_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                all_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

/// Run the whole thing on a background thread, reporting progress.
pub fn start(progress: Progress) {
    start_product(progress, Product::Cable)
}

/// Same as `start`, for any VB-Audio product.
pub fn start_product(progress: Progress, product: Product) {
    std::thread::spawn(move || {
        let set = |s: Step| *lk(&progress) = s;
        set(Step::Finding);
        let dir = work(product);
        let page = dir.join("page.html");
        let url = match crate::updater::download(PAGE_URL, &page, 30) {
            Ok(200) => find_url(&std::fs::read_to_string(&page).unwrap_or_default(), product).unwrap_or_else(|| product.fallback().to_string()),
            _ => product.fallback().to_string(),
        };
        if !allowed(&url) {
            return set(Step::Failed("The download link wasn't on vb-audio.com, so it was skipped.".into()));
        }
        set(Step::Downloading);
        let zip = dir.join("download.zip");
        match crate::updater::download(&url, &zip, 300) {
            Ok(200) => {}
            Ok(code) => return set(Step::Failed(format!("VB-Audio's site answered {code}. Try again later, or use the link to download it yourself."))),
            Err(e) => return set(Step::Failed(e)),
        }
        set(Step::Checking);
        let out = dir.join("pack");
        let _ = std::fs::remove_dir_all(&out);
        if let Err(e) = unzip(&zip, &out) {
            return set(Step::Failed(format!("Couldn't unpack the download ({e})")));
        }
        let mut files = Vec::new();
        all_files(&out, &mut files);
        let Some(setup) = pick_setup(&files, product) else {
            return set(Step::Failed("The download didn't contain the installer.".into()));
        };
        match signer(&setup) {
            Some(name) if name.to_lowercase().contains("vb-audio") || name.to_lowercase().contains("burel") => {}
            Some(name) => return set(Step::Failed(format!("The installer is signed by \"{name}\", not VB-Audio, so it wasn't opened."))),
            None => return set(Step::Failed("The installer's digital signature isn't valid, so it wasn't opened.".into())),
        }
        match run_elevated(&setup) {
            Ok(()) => set(Step::InstallerOpen),
            Err(e) => set(Step::Failed(e)),
        }
    });
}

fn unzip(zip: &Path, out: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut a = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    for i in 0..a.len() {
        let mut entry = a.by_index(i).map_err(|e| e.to_string())?;
        // enclosed_name() refuses paths that would escape the folder ("../").
        let Some(rel) = entry.enclosed_name() else { continue };
        let path = out.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut w).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Name of whoever validly signed `file` (Authenticode), or None if unsigned/invalid.
#[cfg(windows)]
pub fn signer(file: &Path) -> Option<String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
    use windows::Win32::Security::WinTrust::*;
    let path = HSTRING::from(file.as_os_str());
    unsafe {
        let mut fi = WINTRUST_FILE_INFO { cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32, pcwszFilePath: PCWSTR(path.as_ptr()), hFile: HANDLE::default(), pgKnownSubject: std::ptr::null_mut() };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
            dwUnionChoice: WTD_CHOICE_FILE,
            Anonymous: WINTRUST_DATA_0 { pFile: &mut fi },
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..Default::default()
        };
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let ok = WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as *mut _) == 0;
        let mut name = None;
        if ok {
            let prov = WTHelperProvDataFromStateData(data.hWVTStateData);
            if !prov.is_null() {
                let sgnr = WTHelperGetProvSignerFromChain(prov, 0, false, 0);
                if !sgnr.is_null() && (*sgnr).csCertChain > 0 {
                    let cert = (*(*sgnr).pasCertChain).pCert;
                    let mut buf = vec![0u16; 256];
                    let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buf));
                    if n > 1 {
                        name = Some(String::from_utf16_lossy(&buf[..(n as usize - 1)]));
                    }
                }
            }
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, &mut data as *mut _ as *mut _);
        name
    }
}

#[cfg(not(windows))]
pub fn signer(_: &Path) -> Option<String> {
    None
}

#[cfg(windows)]
fn run_elevated(exe: &Path) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let dir = exe.parent().map(|p| p.as_os_str().to_owned()).unwrap_or_default();
    let r = unsafe { ShellExecuteW(None, &HSTRING::from("runas"), &HSTRING::from(exe.as_os_str()), None, &HSTRING::from(dir), SW_SHOWNORMAL) };
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err("The admin prompt was declined, so VB-Cable wasn't installed.".into())
    }
}

#[cfg(not(windows))]
fn run_elevated(_: &Path) -> Result<(), String> {
    Err("Windows only".into())
}
