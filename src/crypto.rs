//! The pass: one slow Argon2id derivation (fixed app salt) gives three things:
//! - the host's iroh secret key, so everyone with the pass knows the host's node id and can dial it;
//! - the room id, used by the LAN probe;
//! - the XChaCha20-Poly1305 key every game frame is sealed with (fresh random nonce, room id as
//!   associated data). The iroh connection is encrypted on its own (QUIC TLS, a random key per
//!   joiner); this inner layer means only people with the pass can read or forge game frames,
//!   whichever relay or path carries them. A wrong pass gives another node id and another key.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

pub const MIN_PASS: usize = 8;
pub const MAX_PASS: usize = 128;
const SALT: &[u8] = b"altify-mp/v1/pass";
const NONCE: usize = 24;
/// Bytes a sealed frame adds: the nonce and the tag.
pub const OVERHEAD: usize = NONCE + 16;

#[derive(Clone)]
pub struct Keys {
    room: [u8; 16],
    host_secret: [u8; 32],
    aead: XChaCha20Poly1305,
}

/// Whether a pass is acceptable: 8..=128 characters, no control characters.
pub fn check_pass(pass: &str) -> Result<(), String> {
    let n = pass.chars().count();
    if n < MIN_PASS {
        return Err(format!("the pass needs at least {MIN_PASS} characters"));
    }
    if pass.len() > MAX_PASS {
        return Err(format!("the pass is longer than {MAX_PASS} bytes"));
    }
    if pass.chars().any(char::is_control) {
        return Err("the pass has control characters".into());
    }
    Ok(())
}

impl Keys {
    /// Slow on purpose (about 50 ms optimised): run it off the game threads.
    pub fn derive(pass: &str) -> Result<Keys, String> {
        check_pass(pass)?;
        let params = argon2::Params::new(19 * 1024, 2, 1, Some(80)).map_err(|e| e.to_string())?;
        let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut out = [0u8; 80];
        a.hash_password_into(pass.as_bytes(), SALT, &mut out).map_err(|e| e.to_string())?;
        let mut room = [0u8; 16];
        room.copy_from_slice(&out[32..48]);
        let mut host_secret = [0u8; 32];
        host_secret.copy_from_slice(&out[48..]);
        let aead = XChaCha20Poly1305::new_from_slice(&out[..32]).map_err(|e| e.to_string())?;
        out.fill(0);
        Ok(Keys { room, host_secret, aead })
    }

    /// The room id, 32 hex digits.
    pub fn room(&self) -> String {
        self.room.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn room_bytes(&self) -> [u8; 16] {
        self.room
    }

    /// The host's iroh secret key bytes (ed25519 seed).
    pub fn host_secret(&self) -> [u8; 32] {
        self.host_secret
    }

    pub fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).expect("no OS randomness");
        let ct = self.aead.encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: &self.room }).expect("seal");
        let mut out = Vec::with_capacity(NONCE + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    /// None when the frame was not sealed with this pass (or was changed on the way).
    pub fn open(&self, data: &[u8]) -> Option<Vec<u8>> {
        if data.len() < OVERHEAD {
            return None;
        }
        let (nonce, ct) = data.split_at(NONCE);
        self.aead.decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: &self.room }).ok()
    }
}

/// A random u32 (session ids).
pub fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("no OS randomness");
    u32::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_pass_same_room_and_key() {
        let (a, b) = (Keys::derive("correct horse").unwrap(), Keys::derive("correct horse").unwrap());
        assert_eq!(a.room(), b.room());
        assert_eq!(a.room().len(), 32);
        assert_eq!(a.host_secret(), b.host_secret());
        assert_ne!(&a.host_secret()[..16], &a.room_bytes()[..], "independent parts");
        let sealed = a.seal(b"hello");
        assert_eq!(b.open(&sealed).as_deref(), Some(&b"hello"[..]));
        assert_ne!(a.seal(b"hello"), sealed, "fresh nonce each time");
    }

    #[test]
    fn wrong_pass_cannot_read_or_forge() {
        let (a, w) = (Keys::derive("correct horse").unwrap(), Keys::derive("correct horsf").unwrap());
        assert_ne!(a.room(), w.room());
        assert_ne!(a.host_secret(), w.host_secret());
        assert_eq!(w.open(&a.seal(b"secret")), None);
        let mut t = a.seal(b"secret");
        let last = t.len() - 1;
        t[last] ^= 1;
        assert_eq!(a.open(&t), None, "tampered");
        assert_eq!(a.open(&[0; 10]), None, "short");
    }

    #[test]
    fn passes_are_checked() {
        assert!(check_pass("short").is_err());
        assert!(check_pass("eight ch").is_ok());
        assert!(check_pass("tab\there!").is_err());
        assert!(check_pass(&"x".repeat(129)).is_err());
        assert!(Keys::derive("1234567").is_err());
    }
}
