@echo off
rem Builds dist\AtlasVoice.exe (release) and then dist\AtlasVoice-Setup-<version>.exe.
setlocal
cd /d "%~dp0.."
call build.bat || exit /b 1
if not exist dist mkdir dist
set "TARGET=%CARGO_TARGET_DIR%"
if not defined TARGET set "TARGET=target"
copy /y "%TARGET%\release\AtlasVoice.exe" dist\AtlasVoice.exe >nul || exit /b 1

set "ISCC="
for %%P in (
  "%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
  "C:\Program Files (x86)\Inno Setup 6\ISCC.exe"
  "C:\Program Files\Inno Setup 6\ISCC.exe"
) do if not defined ISCC if exist %%P set "ISCC=%%~P"
if not defined ISCC (
  echo Inno Setup 6 not found. Install it: winget install JRSoftware.InnoSetup
  exit /b 1
)
"%ISCC%" /Q installer\atlas.iss || exit /b 1
echo Installer written to dist\
dir /b dist\AtlasVoice-Setup-*.exe
