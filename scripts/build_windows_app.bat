@echo off
REM Build LocalClip Windows installer (MSI) from the desktop Tauri project.
REM Run this on your Windows machine. Prerequisites:
REM   1. Rust (rustup-init.exe from https://rustup.rs)
REM   2. Node.js LTS  (https://nodejs.org)
REM   3. Visual Studio Build Tools 2022 with "Desktop development with C++" workload
REM      (provides link.exe; Tauri needs it to link the Windows binary)
REM   4. WebView2 runtime — already preinstalled on Win10 21H2+ and Win11.
REM
REM Output: desktop\src-tauri\target\release\bundle\msi\LocalClip_*.msi
REM MSI only (no NSIS: only the MSI writes the firewall rules, plan 7.4 / D30).
REM Not signed in v0.4.0 (D23): SmartScreen has to be allowed by hand.

setlocal
pushd "%~dp0\..\desktop"

echo === installing npm deps ===
call npm ci
if errorlevel 1 goto :err

echo === building release MSI ===
call npx tauri build --bundles msi
if errorlevel 1 goto :err

echo.
echo === done ===
echo MSI is under: %CD%\src-tauri\target\release\bundle\msi\
dir /b src-tauri\target\release\bundle\msi\
goto :end

:err
echo BUILD FAILED.
exit /b 1

:end
popd
endlocal
