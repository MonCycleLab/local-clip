@echo off
REM Build LocalClip Windows installer (MSI) from the desktop-windows Tauri project.
REM Run this on your Windows machine. Prerequisites:
REM   1. Rust (rustup-init.exe from https://rustup.rs)
REM   2. Node.js LTS  (https://nodejs.org)
REM   3. Visual Studio Build Tools 2022 with "Desktop development with C++" workload
REM      (provides link.exe; Tauri needs it to link the Windows binary)
REM   4. WebView2 runtime — already preinstalled on Win10 21H2+ and Win11.
REM
REM Output: desktop-windows\src-tauri\target\release\bundle\msi\LocalClip_*.msi

setlocal
pushd "%~dp0\..\desktop-windows"

echo === installing npm deps ===
call npm install
if errorlevel 1 goto :err

echo === building release MSI ===
call npm run tauri build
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
