//! Where the group code lives (plan §5.4, D7). Never in `state.json`.
//!
//! - macOS: login Keychain via `keyring` (service `com.localclip.desktop`,
//!   account `group-code`).
//! - Windows: user-scope DPAPI ciphertext in `secret.bin` next to
//!   `state.json`, written atomically.
//!
//! Errors are reported, never papered over with a fresh code.

use std::path::PathBuf;

pub const SERVICE: &str = "com.localclip.desktop";
pub const ACCOUNT: &str = "group-code";

pub trait SecretStore: Send + Sync {
    /// `Ok(None)`: nothing stored.
    fn get(&self) -> anyhow::Result<Option<String>>;
    fn set(&self, code: &str) -> anyhow::Result<()>;
    /// Removing an absent entry is not an error.
    fn delete(&self) -> anyhow::Result<()>;
}

/// The platform store for this build.
pub fn platform_store(config_dir: PathBuf) -> Box<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    {
        let _ = config_dir;
        Box::new(Keychain { service: SERVICE.to_string() })
    }
    #[cfg(windows)]
    {
        Box::new(Dpapi { path: config_dir.join("secret.bin") })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = config_dir;
        Box::new(Unsupported)
    }
}

#[cfg(target_os = "macos")]
pub struct Keychain {
    pub service: String,
}

#[cfg(target_os = "macos")]
impl Keychain {
    fn entry(&self) -> anyhow::Result<keyring::Entry> {
        Ok(keyring::Entry::new(&self.service, ACCOUNT)?)
    }
}

#[cfg(target_os = "macos")]
impl SecretStore for Keychain {
    fn get(&self) -> anyhow::Result<Option<String>> {
        match self.entry()?.get_password() {
            Ok(c) => Ok(Some(c)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn set(&self, code: &str) -> anyhow::Result<()> {
        Ok(self.entry()?.set_password(code)?)
    }
    fn delete(&self) -> anyhow::Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(windows)]
pub struct Dpapi {
    pub path: PathBuf,
}

#[cfg(windows)]
impl SecretStore for Dpapi {
    fn get(&self) -> anyhow::Result<Option<String>> {
        let ct = match std::fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        Ok(Some(String::from_utf8(dpapi::decrypt(&ct)?)?))
    }
    fn set(&self, code: &str) -> anyhow::Result<()> {
        let ct = dpapi::encrypt(code.as_bytes())?;
        crate::store::write_atomic(&self.path, &ct)?;
        Ok(())
    }
    fn delete(&self) -> anyhow::Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub struct Unsupported;

#[cfg(not(any(target_os = "macos", windows)))]
impl SecretStore for Unsupported {
    fn get(&self) -> anyhow::Result<Option<String>> {
        anyhow::bail!("no secret store on this platform")
    }
    fn set(&self, _code: &str) -> anyhow::Result<()> {
        anyhow::bail!("no secret store on this platform")
    }
    fn delete(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

/// In-memory store with switchable failures, for the §5.7 fault-injection
/// tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemorySecret {
    pub value: std::sync::Mutex<Option<String>>,
    pub fail_get: std::sync::atomic::AtomicBool,
    pub fail_set: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl SecretStore for std::sync::Arc<MemorySecret> {
    fn get(&self) -> anyhow::Result<Option<String>> {
        if self.fail_get.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("injected: secret read failed");
        }
        Ok(self.value.lock().unwrap().clone())
    }
    fn set(&self, code: &str) -> anyhow::Result<()> {
        if self.fail_set.load(std::sync::atomic::Ordering::SeqCst) {
            anyhow::bail!("injected: secret write failed");
        }
        *self.value.lock().unwrap() = Some(code.to_string());
        Ok(())
    }
    fn delete(&self) -> anyhow::Result<()> {
        *self.value.lock().unwrap() = None;
        Ok(())
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Real DPAPI round trip (runs on the windows-latest CI runner).
    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_and_file_is_not_plaintext() {
        let dir = std::env::temp_dir().join(format!("lc-dpapi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Dpapi { path: dir.join("secret.bin") };
        assert_eq!(s.get().unwrap(), None);
        s.set("135790").unwrap();
        let raw = std::fs::read(dir.join("secret.bin")).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"135790"), "ciphertext contains the code");
        assert_eq!(s.get().unwrap().as_deref(), Some("135790"));
        // Tampered ciphertext is an error, not a silent fallback.
        let mut bad = raw.clone();
        let n = bad.len();
        bad[n - 1] ^= 0xff;
        std::fs::write(dir.join("secret.bin"), &bad).unwrap();
        assert!(s.get().is_err());
        s.delete().unwrap();
        assert_eq!(s.get().unwrap(), None);
        s.delete().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Real Keychain round trip. Ignored by default (CI has no login
    /// keychain to rely on, plan §9 TC); run locally with `--ignored`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn keychain_round_trip() {
        // Own service name: never touches the app's real entry.
        let k = Keychain { service: format!("{SERVICE}.test") };
        k.delete().unwrap();
        assert_eq!(k.get().unwrap(), None);
        k.set("246801").unwrap();
        assert_eq!(k.get().unwrap().as_deref(), Some("246801"));
        k.delete().unwrap();
        assert_eq!(k.get().unwrap(), None);
    }
}
