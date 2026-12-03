//! Secrets-table overlay: a vetted AEAD chosen in config. AES-256-GCM or XChaCha20-Poly1305
//! (RustCrypto). The nonce is stored in front of the ciphertext.
use super::keys::Secret;
use aes_gcm::aead::{Aead as AeadTrait, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aead {
    Aes256Gcm,
    XChaCha20Poly1305,
}

impl Aead {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "aes-256" | "aes-256-gcm" => Ok(Self::Aes256Gcm),
            "chacha20" | "xchacha20" | "xchacha20poly1305" => Ok(Self::XChaCha20Poly1305),
            _ => Err(format!("unknown secrets_cipher: {name}")),
        }
    }
}

fn fill_random(buf: &mut [u8]) -> Result<(), String> {
    rustls::crypto::aws_lc_rs::default_provider()
        .secure_random
        .fill(buf)
        .map_err(|_| "random_failed".to_string())
}

/// Encrypt `plain`. Returns nonce || ciphertext (the nonce length depends on the AEAD).
pub fn encrypt(aead: Aead, key: &Secret, plain: &[u8]) -> Result<Vec<u8>, String> {
    match aead {
        Aead::Aes256Gcm => {
            let mut nonce = [0u8; 12];
            fill_random(&mut nonce)?;
            let c = Aes256Gcm::new_from_slice(key.as_bytes()).map_err(|_| "aead_failed")?;
            let mut out = nonce.to_vec();
            out.extend(
                c.encrypt(Nonce::from_slice(&nonce), plain)
                    .map_err(|_| "aead_failed")?,
            );
            Ok(out)
        }
        Aead::XChaCha20Poly1305 => {
            let mut nonce = [0u8; 24];
            fill_random(&mut nonce)?;
            let c = XChaCha20Poly1305::new_from_slice(key.as_bytes()).map_err(|_| "aead_failed")?;
            let mut out = nonce.to_vec();
            out.extend(
                c.encrypt(XNonce::from_slice(&nonce), plain)
                    .map_err(|_| "aead_failed")?,
            );
            Ok(out)
        }
    }
}

pub fn decrypt(aead: Aead, key: &Secret, packed: &[u8]) -> Result<Vec<u8>, String> {
    match aead {
        Aead::Aes256Gcm => {
            if packed.len() < 12 {
                return Err("ciphertext_short".into());
            }
            let (nonce, rest) = packed.split_at(12);
            let c = Aes256Gcm::new_from_slice(key.as_bytes()).map_err(|_| "aead_failed")?;
            c.decrypt(Nonce::from_slice(nonce), rest)
                .map_err(|_| "aead_failed".into())
        }
        Aead::XChaCha20Poly1305 => {
            if packed.len() < 24 {
                return Err("ciphertext_short".into());
            }
            let (nonce, rest) = packed.split_at(24);
            let c = XChaCha20Poly1305::new_from_slice(key.as_bytes()).map_err(|_| "aead_failed")?;
            c.decrypt(XNonce::from_slice(nonce), rest)
                .map_err(|_| "aead_failed".into())
        }
    }
}

/// Wrap a pairing bundle with a pre-shared key (offline pairing only).
pub fn wrap_pairing(psk: &Secret, bundle: &[u8]) -> Result<Vec<u8>, String> {
    encrypt(Aead::XChaCha20Poly1305, psk, bundle)
}

pub fn unwrap_pairing(psk: &Secret, packed: &[u8]) -> Result<Vec<u8>, String> {
    decrypt(Aead::XChaCha20Poly1305, psk, packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_aeads_round_trip_and_fail_with_the_wrong_key() {
        let key = Secret::random().unwrap();
        let other = Secret::random().unwrap();
        for aead in [Aead::Aes256Gcm, Aead::XChaCha20Poly1305] {
            let c = encrypt(aead, &key, b"a secret value").unwrap();
            assert_eq!(decrypt(aead, &key, &c).unwrap(), b"a secret value");
            assert!(decrypt(aead, &other, &c).is_err());
        }
        assert!(Aead::parse("rc4").is_err());
    }
}
