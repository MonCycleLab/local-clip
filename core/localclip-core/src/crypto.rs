use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Key, Nonce,
};
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use thiserror::Error;

/// Pre-shared key derived from the human-readable group code.
pub type Psk = [u8; 32];

/// Short identifier broadcast over mDNS so peers can tell at a glance whether
/// they belong to the same group without exposing the PSK itself.
pub type GroupFingerprint = [u8; 8];

/// Symmetric session key established after the per-connection handshake.
pub type SessionKey = [u8; 32];

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("group code is empty or malformed")]
    InvalidGroupCode,
    #[error("ciphertext authentication failed")]
    AuthFailed,
}

const CODE_LEN: usize = 6;

/// Generate a fresh random 6-digit group code, e.g. `"427315"`.
///
/// Six digits is intentionally low-entropy (~20 bits) — the threat model is
/// a small group of colleagues on the same LAN, not adversarial attackers,
/// and a short numeric code is easy to read aloud across the room. If the
/// threat model ever changes, swap to a slow KDF (Argon2) inside
/// [`derive_psk`] rather than lengthening the code.
pub fn generate_group_code() -> String {
    let mut rng = OsRng;
    let mut out = String::with_capacity(CODE_LEN);
    for _ in 0..CODE_LEN {
        let mut b = [0u8; 1];
        rng.fill_bytes(&mut b);
        out.push(char::from(b'0' + (b[0] % 10)));
    }
    out
}

/// Normalize a user-typed code: strip everything that isn't a digit.
pub fn normalize_group_code(input: &str) -> String {
    input.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Derive the group PSK from the human-readable code.
///
/// Uses HKDF-SHA256 with a fixed salt and protocol-versioned info string so
/// future protocol revisions can rotate keys cleanly.
pub fn derive_psk(code: &str) -> Result<Psk, CryptoError> {
    let normalized = normalize_group_code(code);
    if normalized.is_empty() {
        return Err(CryptoError::InvalidGroupCode);
    }
    let hk = Hkdf::<Sha256>::new(Some(b"localclip-group-v1"), normalized.as_bytes());
    let mut psk: Psk = [0u8; 32];
    hk.expand(b"psk", &mut psk).expect("32 bytes is valid HKDF length");
    Ok(psk)
}

/// Short fingerprint (first 8 bytes of SHA-256(PSK)). Safe to broadcast.
pub fn group_fingerprint(psk: &Psk) -> GroupFingerprint {
    let digest = Sha256::digest(psk);
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// Hex-encoded fingerprint for use in mDNS TXT records and logs.
pub fn fingerprint_hex(fp: &GroupFingerprint) -> String {
    hex::encode(fp)
}

/// Connection id (plan D36): the two handshake nonces, smaller first, as
/// 32 bytes. Both ends compute the same value, and it is the HKDF salt of
/// the session key. The nonces travel in clear, so exposing it costs nothing.
pub fn conn_id(nonce_a: &[u8; 16], nonce_b: &[u8; 16]) -> [u8; 32] {
    let (first, second) = if nonce_a <= nonce_b { (nonce_a, nonce_b) } else { (nonce_b, nonce_a) };
    let mut id = [0u8; 32];
    id[..16].copy_from_slice(first);
    id[16..].copy_from_slice(second);
    id
}

/// Derive a per-connection session key from PSK and both peers' handshake nonces.
///
/// Nonces are sorted before mixing so both peers derive the same key regardless
/// of who initiated the connection.
pub fn derive_session_key(psk: &Psk, nonce_a: &[u8; 16], nonce_b: &[u8; 16]) -> SessionKey {
    let salt = conn_id(nonce_a, nonce_b);
    let hk = Hkdf::<Sha256>::new(Some(&salt), psk);
    let mut key: SessionKey = [0u8; 32];
    hk.expand(b"session-v1", &mut key).expect("32 bytes is valid HKDF length");
    key
}

/// Encrypt a frame with ChaCha20-Poly1305 using a fresh random 12-byte nonce.
/// The returned bytes are `nonce || ciphertext`.
pub fn encrypt(key: &SessionKey, plaintext: &[u8]) -> Vec<u8> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = cipher.encrypt(nonce, plaintext).expect("encryption is infallible with valid key/nonce");
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    out
}

/// Decrypt a frame produced by [`encrypt`]. Returns `AuthFailed` if the
/// authentication tag does not verify.
pub fn decrypt(key: &SessionKey, frame: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if frame.len() < 12 + 16 {
        return Err(CryptoError::AuthFailed);
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = Nonce::from_slice(&frame[..12]);
    cipher.decrypt(nonce, &frame[12..]).map_err(|_| CryptoError::AuthFailed)
}

/// SHA-256 of arbitrary clipboard content, used for both deduplication and
/// loopback suppression.
pub fn content_hash(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_normalization() {
        assert_eq!(normalize_group_code(" 427-315 "), "427315");
        assert_eq!(normalize_group_code("abc427def315"), "427315");
    }

    #[test]
    fn generated_code_is_six_digits() {
        let code = generate_group_code();
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn same_code_yields_same_psk() {
        let a = derive_psk("427315").unwrap();
        let b = derive_psk(" 427-315 ").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn different_codes_yield_different_psks() {
        let a = derive_psk("427315").unwrap();
        let b = derive_psk("427316").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn session_key_is_symmetric() {
        let psk = derive_psk("427315").unwrap();
        let n_a = [1u8; 16];
        let n_b = [2u8; 16];
        assert_eq!(
            derive_session_key(&psk, &n_a, &n_b),
            derive_session_key(&psk, &n_b, &n_a)
        );
    }

    #[test]
    fn encrypt_then_decrypt_roundtrip() {
        let key = [7u8; 32];
        let frame = encrypt(&key, b"hello clipboard");
        let plain = decrypt(&key, &frame).unwrap();
        assert_eq!(plain, b"hello clipboard");
    }

    #[test]
    fn decrypt_rejects_tampered_frame() {
        let key = [7u8; 32];
        let mut frame = encrypt(&key, b"hello clipboard");
        let last = frame.len() - 1;
        frame[last] ^= 0x01;
        assert!(decrypt(&key, &frame).is_err());
    }

    #[test]
    fn fingerprint_is_stable() {
        let psk = derive_psk("427315").unwrap();
        let a = group_fingerprint(&psk);
        let b = group_fingerprint(&psk);
        assert_eq!(a, b);
    }
}
