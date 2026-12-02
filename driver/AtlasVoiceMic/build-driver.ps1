# Builds the Atlas Voice Mic driver (AtlasVoiceMic.sys + .inf + .cat) straight
# from the Windows Driver Kit NuGet packages with cl/link, so it works with any
# Visual Studio Build Tools (no WDK Visual Studio extension needed).
#
#   .\build-driver.ps1 -Wdk <folder with the extracted NuGet packages>
#
# The folder must contain microsoft.windows.wdk.x64 and microsoft.windows.sdk.cpp
# (+ .x64), version 10.0.26100.x. Output goes to .\out\. The .cat is NOT signed:
# see SIGNING.md for getting it signed by Microsoft.

param(
    [string]$Wdk = $env:ATLAS_WDK,
    [string]$Out = "$PSScriptRoot\out",
    [string]$Version = "1.0.0.0"
)
$ErrorActionPreference = 'Stop'
if (-not $Wdk) { throw "Pass -Wdk <folder> or set ATLAS_WDK" }
$kv = '10.0.26100.0'
$c = "$Wdk\microsoft.windows.wdk.x64\c"
$sdk = "$Wdk\microsoft.windows.sdk.cpp\c"
$kmdf = '1.15'

# Compiler environment from Visual Studio Build Tools (cl.exe, link.exe, rc.exe)
if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    # Pick a Visual Studio install that really has the C++ tools (vcvarsall.bat + MSVC).
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $roots = @()
    if (Test-Path $vswhere) { $roots += & $vswhere -all -products * -property installationPath }
    $roots += Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*", "$env:ProgramFiles\Microsoft Visual Studio\*\*" -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName }
    $vs = $roots | Where-Object { (Test-Path "$_\VC\Auxiliary\Build\vcvarsall.bat") -and (Test-Path "$_\VC\Tools\MSVC") } | Select-Object -First 1
    if (-not $vs) { throw "Visual Studio Build Tools with C++ not found" }
    $vcvars = "$vs\VC\Auxiliary\Build\vcvars64.bat"
    New-Item -ItemType Directory -Force $Out | Out-Null
    $envCmd = "$Out\vcvars-env.cmd"
    Set-Content $envCmd "@call `"$vcvars`" >nul`r`n@set"
    cmd /c $envCmd | ForEach-Object { if ($_ -match '^([^=]+)=(.*)$') { Set-Item "env:$($Matches[1])" $Matches[2] } }
}

$src = "$PSScriptRoot\Source"
$obj = "$Out\obj"
New-Item -ItemType Directory -Force $obj | Out-Null

$inc = @("$src\Inc", "$src", "$src\Main", "$src\Utilities", "$src\Filters",
         "$c\Include\$kv\km", "$c\Include\$kv\km\crt", "$c\Include\$kv\shared", "$c\Include\wdf\kmdf\$kmdf",
         "$sdk\Include\$kv\shared", "$sdk\Include\$kv\um") | ForEach-Object { "/I$_" }
$defs = @('_WIN64', '_AMD64_', 'AMD64', '_KERNEL_MODE=1', 'NTDDI_VERSION=0x0A00000C', 'WINVER=0x0A00', '_WIN32_WINNT=0x0A00',
          'WINNT=1', 'POOL_NX_OPTIN=1', 'POOL_ZERO_DOWN_LEVEL_SUPPORT=1', 'DEPRECATE_DDK_FUNCTIONS=1', 'KMDF_VERSION_MAJOR=1', 'KMDF_VERSION_MINOR=15',
          '_WIN32', 'UNICODE', '_UNICODE', 'PC_IMPLEMENTATION', '_USE_WAVERT_', '_USE_IPortClsRuntimePower', '_NEW_DELETE_OPERATORS_', 'DEBUG_LEVEL=DEBUGLVL_TERSE', 'NDEBUG') | ForEach-Object { "/D$_" }
$cflags = @('/c', '/nologo', '/kernel', '/Zi', '/W4', '/WX-', '/O2', '/Oi', '/GF', '/Gy', '/GS', '/Zp8', '/Gz', '/GR-', '/EHs-c-',
            '/Zc:wchar_t-', '/Zc:forScope', '/Zc:inline', '/fp:precise', '/wd4748', '/wd4603', '/wd4627', '/wd4986', '/wd4987', '/wd4996',
            "/Fd$obj\vc.pdb")

$files = Get-ChildItem "$src\Main", "$src\Utilities", "$src\Filters" -Filter *.cpp
foreach ($f in $files) {
    $log = & cl.exe @cflags @inc @defs "/Fo$obj\$($f.BaseName).obj" $f.FullName 2>&1
    if ($LASTEXITCODE) {
        $log | Where-Object { $_ -match ': (fatal )?error' } | Select-Object -First 15 | Write-Host
        throw "compile failed: $($f.Name)"
    }
}
# Version resource
& rc.exe /nologo @($inc) /DUNICODE /fo "$obj\AtlasVoiceMic.res" "$src\Main\AtlasVoiceMic.rc"
if ($LASTEXITCODE) { throw "rc failed" }

$lib = "$c\Lib\$kv\km\x64"
$libs = @("$lib\BufferOverflowFastFailK.lib", "$lib\ntoskrnl.lib", "$lib\hal.lib", "$lib\wmilib.lib", "$lib\portcls.lib", "$lib\stdunk.lib",
          "$lib\libcntpr.lib", "$lib\ks.lib", "$lib\ksguid.lib", "$c\Lib\wdf\kmdf\x64\$kmdf\WdfLdr.lib", "$c\Lib\wdf\kmdf\x64\$kmdf\WdfDriverEntry.lib")
$objs = Get-ChildItem $obj -Filter *.obj | ForEach-Object { $_.FullName }
& link.exe /nologo /DRIVER /SUBSYSTEM:NATIVE,10.00 /ENTRY:FxDriverEntry /NODEFAULTLIB /MANIFEST:NO /RELEASE /INCREMENTAL:NO `
    /OPT:REF /OPT:ICF /DEBUG /NXCOMPAT /DYNAMICBASE /MERGE:_TEXT=.text /SECTION:INIT,d /IGNORE:4198,4010,4037,4039,4065,4070,4078,4087,4089,4221,4108,4088,4218,4235 `
    "/OUT:$Out\AtlasVoiceMic.sys" "/PDB:$Out\AtlasVoiceMic.pdb" @objs "$obj\AtlasVoiceMic.res" @libs
if ($LASTEXITCODE) { throw "link failed" }

# INF (stamp version/date/KMDF) and an unsigned catalog
$bin = "$c\bin\$kv\x64"
Copy-Item "$src\Main\AtlasVoiceMic.inx" "$Out\AtlasVoiceMic.inf" -Force
& "$bin\stampinf.exe" -f "$Out\AtlasVoiceMic.inf" -d * -a amd64 -k $kmdf -v $Version -n | Out-Null
if ($LASTEXITCODE) { throw "stampinf failed" }
& "$c\tools\$kv\x64\infverif.exe" /w "$Out\AtlasVoiceMic.inf"
if ($LASTEXITCODE) { throw "infverif reported problems" }
$pkg = "$Out\package"
New-Item -ItemType Directory -Force $pkg | Out-Null
Copy-Item "$Out\AtlasVoiceMic.sys", "$Out\AtlasVoiceMic.inf" $pkg -Force
& "$c\bin\$kv\x86\Inf2Cat.exe" /driver:$pkg /os:10_VB_X64,10_CO_X64,10_NI_X64 /uselocaltime | Select-Object -Last 2
if ($LASTEXITCODE) { throw "inf2cat failed" }
Write-Host "Built: $pkg (AtlasVoiceMic.sys, .inf, .cat - unsigned)"
