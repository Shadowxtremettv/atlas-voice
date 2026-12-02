//! Embeds Windows resources into AtlasVoice.exe: the icon, version info
//! (publisher, description, version) and an app manifest (runs as the normal
//! user, Windows 10/11). Files without these look anonymous, and antivirus
//! heuristics treat anonymous programs with more suspicion.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts: Vec<u32> = ver.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let commas = parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/");
    let out = std::env::var("OUT_DIR").unwrap();

    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Atlas.AtlasVoice" version="VERSION" processorArchitecture="amd64"/>
  <description>Atlas Voice</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#
    .replace("VERSION", &parts.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("."));
    let manifest_path = format!("{out}/app.manifest");
    std::fs::write(&manifest_path, manifest).unwrap();

    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{dir}/installer/atlas.ico"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Atlas"
      VALUE "FileDescription", "Atlas Voice - streaming audio mixer and voice changer"
      VALUE "FileVersion", "{ver}"
      VALUE "InternalName", "AtlasVoice"
      VALUE "LegalCopyright", "Atlas"
      VALUE "OriginalFilename", "AtlasVoice.exe"
      VALUE "ProductName", "Atlas Voice"
      VALUE "ProductVersion", "{ver}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        manifest = manifest_path.replace('\\', "/"),
    );
    let rc_path = format!("{out}/atlasvoice.rc");
    std::fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE);
    println!("cargo:rerun-if-changed=installer/atlas.ico");
    println!("cargo:rerun-if-changed=build.rs");
}
