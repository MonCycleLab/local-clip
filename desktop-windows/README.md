# LocalClip — Windows desktop client (Tauri 2)

Per `docs/04-tech-stack.md`: Tauri 2 (Rust backend + WebView2 frontend), with the
Svelte+TypeScript UI mirroring the macOS app, and the shared Rust core
(`../core/localclip-core`) linked into the Tauri backend in-process.

## How it talks to the clipboard
- Reads/writes via the `arboard` crate — Win32 clipboard on Windows,
  NSPasteboard on macOS — so the same source builds and runs both as a dev
  preview on this Mac and as the shipped Windows app.
- Change notification via the `clipboard-master` crate, which registers a
  native `AddClipboardFormatListener` on Windows (matches the path docs ask
  for) and observes NSPasteboard on macOS. No polling.
- Received images decoded from PNG to RGBA8 via the `image` crate, then
  written through `arboard::set_image`.
- The group code at rest is **encrypted with DPAPI (`CryptProtectData`,
  user-scope)** on Windows per `docs/02-requirements.md` N1. The on-disk
  field is `group_code_enc` (base64). On macOS dev the field stays plaintext
  (`group_code`) so this Mac preview keeps working. The loader auto-migrates
  any legacy plaintext file to DPAPI on the next save.

## Layout
```
desktop-windows/
├── package.json          # Tauri CLI + Svelte + Vite
├── svelte.config.js      # adapter-static (SPA in Tauri's webview)
├── vite.config.js
├── src/                  # Svelte UI
│   └── routes/+page.svelte
└── src-tauri/
    ├── Cargo.toml        # depends on ../../core/localclip-core
    ├── tauri.conf.json   # window 460x600, app id com.localclip.win
    └── src/
        ├── main.rs
        ├── lib.rs        # Controller + Tauri commands + event bridge
        └── store.rs      # JSON config persistence
```

## Build on Windows
Run `scripts\build_windows_app.bat` from the repo root, or:
```cmd
cd desktop-windows
npm install
npm run tauri build
```
Output MSI: `src-tauri\target\release\bundle\msi\LocalClip_*.msi`

### Prerequisites (one-time)
- Rust (https://rustup.rs)
- Node.js LTS (https://nodejs.org)
- Visual Studio Build Tools 2022 with **Desktop development with C++** workload
- WebView2 runtime (preinstalled on Win10 21H2+ / Win11)

## Dev preview on macOS
```bash
cd desktop-windows
npm install
npm run tauri build -- --bundles app
open src-tauri/target/release/bundle/macos/LocalClip.app
```
Or `npm run tauri dev` for hot-reload during UI work.

## Verified behavior (on this Mac)
- ✅ Cargo + frontend build clean
- ✅ Discovers and links to a CLI peer over LAN mDNS
- ✅ Text sync both directions through the native listener (clipboard-master)
- ✅ Image receive: real PNG sent over LAN decodes and lands as `PNGf` on the
  Mac clipboard
- ✅ State persistence: macOS plaintext fallback works; Windows DPAPI path
  compiles cleanly under `cfg(windows)` and uses `CryptProtectData`/
  `CryptUnprotectData` with proper `LocalFree` cleanup

## Not yet (follow-ups)
- Task tray icon (currently just a regular window)
- Optional: auto-updater (Tauri has one built-in)
