@echo off
rem Builds Atlas Voice using the Visual Studio Build Tools C++ environment.
rem Usage: build.bat            (release build)
rem        build.bat debug      (debug build)
setlocal
set "VCVARS="
for %%P in (
  "C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
  "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"
  "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
  "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
) do if not defined VCVARS if exist %%P set "VCVARS=%%~P"
if not defined VCVARS (
  echo Could not find Visual Studio C++ build tools. Install "Desktop development with C++".
  exit /b 1
)
call "%VCVARS%" >nul
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
if /i "%1"=="debug" (
  cargo build
) else (
  cargo build --release
)
