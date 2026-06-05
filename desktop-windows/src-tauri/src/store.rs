//! Persistent state for the Tauri app.
//!
//! On-disk format is JSON at the platform app-config dir:
//!   - Windows: `%APPDATA%\com.localclip.win\state.json`
//!   - macOS dev: `~/Library/Application Support/com.localclip.win/state.json`
//!
//! ## Group code at rest
//! The group code is the only sensitive field (it derives the PSK). On
//! Windows it is encrypted with DPAPI (`CryptProtectData`, user-scope) per
//! docs/02-requirements.md N1, and stored as base64 under `group_code_enc`.
//! On non-Windows builds (the macOS dev preview) it falls back to plaintext
//! under `group_code` — acceptable because the dev preview isn't a shipping
//! artifact. The reader accepts either field on either platform, so legacy
//! plaintext files written before this change still load and are auto-
//! upgraded to DPAPI on the next save.

use std::path::PathBuf;
use std::sync::Mutex;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use localclip_core::crypto;

#[derive(Default, Serialize, Deserialize)]
struct Persisted {
    device_id: String,
    device_name: String,
    /// Plaintext group code. Used as a fallback for dev/legacy. Cleared on
    /// Windows once `group_code_enc` is populated.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    group_code: String,
    /// DPAPI-encrypted group code, base64. Windows-only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    group_code_enc: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    blocked: Vec<String>,
}

pub struct Store {
    path: PathBuf,
    state: Mutex<Persisted>,
}

impl Store {
    pub fn load(app: &AppHandle) -> anyhow::Result<Self> {
        let dir = app.path().app_config_dir()?;
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("state.json");

        let mut state: Persisted = if path.exists() {
            let raw = std::fs::read_to_string(&path)?;
            serde_json::from_str(&raw).unwrap_or_default()
        } else {
            Persisted::default()
        };

        // --- resolve / repair the group code ---
        let mut code = if !state.group_code_enc.is_empty() {
            // Decrypt the ciphertext if we can. If DPAPI decrypt fails (e.g.
            // user copied the file across accounts), fall back to a fresh
            // code rather than crashing.
            match decrypt_b64(&state.group_code_enc) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(error = %e, "DPAPI decrypt failed; regenerating code");
                    String::new()
                }
            }
        } else {
            state.group_code.clone()
        };
        // Normalize / validate.
        code = code.chars().filter(|c| c.is_ascii_digit()).collect();
        if code.len() != 6 {
            code = crypto::generate_group_code();
        }

        // --- device identity ---
        if state.device_id.is_empty() {
            state.device_id = random_device_id();
        }
        if state.device_name.is_empty() {
            state.device_name = default_device_name();
        }

        // Re-set the code through the canonical writer so DPAPI kicks in on
        // Windows and the legacy plaintext field gets cleared.
        let store = Self {
            path,
            state: Mutex::new(state),
        };
        store.set_group_code(&code);
        Ok(store)
    }

    fn save_locked(&self) -> anyhow::Result<()> {
        let s = self.state.lock().unwrap();
        let raw = serde_json::to_string_pretty(&*s)?;
        std::fs::write(&self.path, raw)?;
        Ok(())
    }

    pub fn snapshot(&self) -> (String, String, String, u16) {
        let s = self.state.lock().unwrap();
        let code = if !s.group_code_enc.is_empty() {
            decrypt_b64(&s.group_code_enc).unwrap_or_else(|_| s.group_code.clone())
        } else {
            s.group_code.clone()
        };
        (s.device_id.clone(), s.device_name.clone(), code, s.port)
    }

    pub fn device_id(&self) -> String { self.state.lock().unwrap().device_id.clone() }
    pub fn device_name(&self) -> String { self.state.lock().unwrap().device_name.clone() }
    pub fn group_code(&self) -> String {
        let s = self.state.lock().unwrap();
        if !s.group_code_enc.is_empty() {
            decrypt_b64(&s.group_code_enc).unwrap_or_else(|_| s.group_code.clone())
        } else {
            s.group_code.clone()
        }
    }
    pub fn blocked(&self) -> Vec<String> { self.state.lock().unwrap().blocked.clone() }

    /// Canonical group-code writer: encrypts via DPAPI on Windows, drops the
    /// plaintext field. On non-Windows builds keeps the plaintext field so
    /// the macOS dev preview keeps working.
    pub fn set_group_code(&self, code: &str) {
        let mut s = self.state.lock().unwrap();
        if let Some(enc_b64) = encrypt_b64(code) {
            s.group_code_enc = enc_b64;
            s.group_code.clear();
        } else {
            s.group_code = code.to_string();
            s.group_code_enc.clear();
        }
        drop(s);
        let _ = self.save_locked();
    }

    pub fn set_device_name(&self, name: &str) {
        self.state.lock().unwrap().device_name = name.to_string();
        let _ = self.save_locked();
    }

    pub fn set_port(&self, port: u16) {
        if port != 0 {
            self.state.lock().unwrap().port = port;
            let _ = self.save_locked();
        }
    }

    pub fn add_blocked(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        if !s.blocked.iter().any(|b| b == id) {
            s.blocked.push(id.to_string());
            drop(s);
            let _ = self.save_locked();
        }
    }
}

fn random_device_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:012x}", (nanos as u64) ^ ((std::process::id() as u64) << 32))
}

fn default_device_name() -> String {
    hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .unwrap_or_else(|| "Windows PC".to_string())
}

// ---- DPAPI (Windows only) ------------------------------------------------

/// Returns `Some(base64_ciphertext)` on Windows, `None` everywhere else.
/// The non-Windows branch is a no-op so the macOS dev preview keeps writing
/// the plaintext field.
#[cfg(windows)]
fn encrypt_b64(plain: &str) -> Option<String> {
    dpapi::encrypt(plain.as_bytes())
        .map_err(|e| tracing::warn!(error = %e, "DPAPI encrypt failed"))
        .ok()
        .map(|bytes| B64.encode(bytes))
}
#[cfg(not(windows))]
fn encrypt_b64(_plain: &str) -> Option<String> {
    let _ = B64.encode(b""); // keep base64 use marked; conditional unused-import suppression
    None
}

#[cfg(windows)]
fn decrypt_b64(enc_b64: &str) -> anyhow::Result<String> {
    let ct = B64.decode(enc_b64.as_bytes())?;
    let pt = dpapi::decrypt(&ct)?;
    Ok(String::from_utf8(pt)?)
}
#[cfg(not(windows))]
fn decrypt_b64(_enc_b64: &str) -> anyhow::Result<String> {
    // No DPAPI on macOS dev preview; ciphertext field is never produced here,
    // so this path is unreachable in practice. Return an error so the caller
    // falls back to the plaintext field.
    anyhow::bail!("DPAPI not available on this platform")
}

#[cfg(windows)]
mod dpapi {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };

    fn run<F>(input: &[u8], f: F) -> anyhow::Result<Vec<u8>>
    where
        F: FnOnce(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>,
    {
        // SAFETY: We never mutate `input`; CryptProtectData/CryptUnprotectData
        // take the blob as input-only. The output blob is allocated by the OS
        // and must be freed with LocalFree.
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        unsafe {
            f(&in_blob, &mut out_blob)
                .map_err(|e| anyhow::anyhow!("DPAPI call failed: {e}"))?;
            let bytes = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize)
                .to_vec();
            let _ = LocalFree(HLOCAL(out_blob.pbData as _));
            Ok(bytes)
        }
    }

    pub fn encrypt(plain: &[u8]) -> anyhow::Result<Vec<u8>> {
        run(plain, |i, o| unsafe {
            CryptProtectData(i, PCWSTR::null(), None, None, None, 0, o)
        })
    }

    pub fn decrypt(cipher: &[u8]) -> anyhow::Result<Vec<u8>> {
        run(cipher, |i, o| unsafe {
            CryptUnprotectData(i, None, None, None, None, 0, o)
        })
    }
}
