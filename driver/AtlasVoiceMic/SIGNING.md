# Getting Atlas Voice Mic signed

Windows (10 and 11, with Secure Boot) only loads kernel drivers that Microsoft
has signed. For a driver like this, the usual route is **attestation signing**
through Microsoft's Partner Center. It's free on Microsoft's side; the cost is
the certificate.

## 1. Get an EV code-signing certificate

- Buy an **EV (Extended Validation) code-signing certificate** from a
  certificate authority Microsoft accepts, for example DigiCert, Sectigo,
  GlobalSign or SSL.com. Expect roughly **$250–400 per year**.
- EV certificates are issued to **organizations**, so you'll normally need a
  registered business (an LLC or a registered sole proprietorship). The CA
  checks your identity and business records; it takes a few days.
- The certificate comes on a hardware token or in a cloud signing service
  (that's required for EV). Keep it safe: anything signed with it carries your
  business's name.

## 2. Join the Windows Hardware Developer Program (free)

1. Go to Partner Center: <https://partner.microsoft.com/dashboard/registration/hardware>
2. Sign in with a Microsoft work account (Azure AD / Entra ID). Partner Center
   will offer to create one for your business if you don't have it.
3. Verify your company by signing a small file Microsoft gives you with your
   EV certificate, and upload it.

## 3. Build and package the driver

```powershell
.\build-driver.ps1 -Wdk C:\path\to\wdk-packages -Version 1.0.0.0
```

Put the package in a CAB file (makecab ships with Windows). Create
`AtlasVoiceMic.ddf`:

```
.OPTION EXPLICIT
.Set CabinetFileCountThreshold=0
.Set FolderFileCountThreshold=0
.Set FolderSizeThreshold=0
.Set MaxCabinetSize=0
.Set MaxDiskFileCount=0
.Set MaxDiskSize=0
.Set CompressionType=MSZIP
.Set Cabinet=on
.Set Compress=on
.Set CabinetNameTemplate=AtlasVoiceMic.cab
.Set DiskDirectoryTemplate=out
.Set DestinationDir=AtlasVoiceMic
out\package\AtlasVoiceMic.inf
out\package\AtlasVoiceMic.sys
```

```powershell
makecab /f AtlasVoiceMic.ddf
```

Sign the CAB with your EV certificate (signtool is in the WDK/SDK `bin` folder):

```powershell
signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /a out\AtlasVoiceMic.cab
```

## 4. Submit for attestation signing

1. Partner Center → **Hardware** → **Submit new hardware**.
2. Name it "Atlas Voice Mic 1.0.0.0", upload `AtlasVoiceMic.cab`.
3. Under **Requested signatures**, pick the Windows 10 and Windows 11 x64
   attestation options.
4. Submit. It usually finishes within a few hours to a couple of days.
5. Download the signed package. The `.sys` and `.cat` are now signed by
   "Microsoft Windows Hardware Compatibility Publisher". **Ship exactly those
   files**; don't rebuild or re-sign them.

Notes:
- Attestation-signed drivers install on Windows 10/11 desktops, not on
  Windows Server.
- Every new driver version needs a new submission.

## 5. Ship it with Atlas Voice

This driver is "root-enumerated" (there's no hardware to plug in), so
installing it means creating its device and then installing the driver on it.
`pnputil /add-driver` alone only stages the driver. When the signed package
is ready, the next step on the Atlas Voice side is:

- add the signed files to the installer, and
- add a small elevated helper that creates the `ROOT\AtlasVoiceMic` device
  (SetupAPI: `SetupDiCreateDeviceInfo` → `SetupDiCallClassInstaller(DIF_REGISTERDEVICE)`
  → `UpdateDriverForPlugAndPlayDevices`), plus removal on uninstall.

Installing a driver needs admin rights, so that step will show one Windows
admin prompt.

## Testing before it's signed (optional, test PC only)

You can load an unsigned/test-signed driver only with Windows **test mode**,
which turns off driver signature enforcement and requires Secure Boot to be
off. That weakens the PC's security, so only do it on a **spare PC or a
virtual machine**, never on the PC you game or stream on, and never ask users
to do it. Microsoft's guide:
<https://learn.microsoft.com/windows-hardware/drivers/install/the-testsigning-boot-configuration-option>
