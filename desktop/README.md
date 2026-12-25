# LocalClip — desktop app (macOS + Windows, Tauri 2)

Since v0.4.0 macOS and Windows run the same app from this directory: a tray /
menu bar icon with an on-demand panel. The Rust backend links the shared core
(`../core/localclip-core`) in-process, with no FFI. Design: `docs/v0.4.0/plan.md`,
`docs/04-tech-stack.md`, `docs/05-architecture.md`.

- Clipboard: macOS polls `NSPasteboard.changeCount` every 300 ms and checks
  `accessBehavior` (macOS 15.4+) before reading; Windows uses
  `AddClipboardFormatListener` through `clipboard-master`. Reads and writes go
  through `arboard`; images are decoded with `image`.
- Loopback guard: the host remembers the normalized hash of what it wrote, so
  a received clip isn't broadcast back (`src-tauri/src/clip.rs`).
- Group code: only in the macOS keychain or Windows DPAPI. `state.json` in the
  app config dir never holds the code.
- Panel: created when opened, destroyed 60 s after it is hidden, so an idle
  app has no WebView. All UI state lives in Rust; the Svelte front end renders
  `localclip://state` snapshots.

## Layout
```
desktop/
├── package.json            # Tauri CLI, Svelte 5, SvelteKit (adapter-static), Vite, vitest
├── src/
│   ├── routes/+page.svelte # the only route: main panel, settings, dialogs
│   └── lib/                # tokens.css (light + dark), ui.ts, components/, icons/
├── static/fonts/           # Inter, Geist Mono (OFL)
└── src-tauri/
    ├── tauri.conf.json     # identifier com.localclip.desktop
    ├── Info.plist          # macOS: Local Network usage text, Bonjour service type
    ├── wix/firewall.wxs    # MSI firewall rules (Private: TCP + UDP 5353)
    └── src/                # lib.rs, group.rs, clip.rs, watch.rs, perm.rs,
                            # netmon.rs, recent.rs, panel.rs, store.rs, secret.rs
```
Module notes: `docs/07-directory-structure.md`.

## Build

macOS (arm64 `.app` + `.dmg`, signed with an Apple Development identity, not notarized):
```bash
./scripts/build_macos_app.sh   # APPLE_SIGNING_IDENTITY optional
# desktop/src-tauri/target/release/bundle/{macos/LocalClip.app,dmg/LocalClip_*_aarch64.dmg}
```

Windows (unsigned MSI with the firewall rules), on a Windows machine:
```cmd
scripts\build_windows_app.bat
REM desktop\src-tauri\target\release\bundle\msi\LocalClip_*.msi
```
Prerequisites: Rust (MSVC toolchain), Node.js 22+, Visual Studio Build Tools
2022 with "Desktop development with C++", WebView2 runtime (preinstalled on
Windows 10 21H2+ / 11).

Development: `npm install && npm run tauri dev`.

## Tests
```bash
npm run check && npm test           # svelte-check + vitest
cd src-tauri && cargo test          # recent, store, perm, netmon, clip, UiState …
```
`cargo test -- --ignored clipboard_` reads and writes the **real system
clipboard** (round-trip tests). Run it only on a machine nobody is using;
CI runs it on its own runners.
