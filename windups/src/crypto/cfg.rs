//! Crypto choices: algorithm names only, never a key.
use serde::Deserialize;

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct CryptoCfg {
    /// rustls with hybrid post-quantum X25519+ML-KEM.
    pub traffic: String,
    /// "psk" = a pre-shared key is used only for offline pairing.
    pub pairing: String,
    /// Whole-database-file cipher: "aes-256" (SQLCipher) or "chacha20".
    pub file_cipher: String,
    /// Secrets-table overlay: "chacha20" (XChaCha20-Poly1305) or "aes-256" (AES-256-GCM).
    pub secrets_cipher: String,
}

impl Default for CryptoCfg {
    fn default() -> Self {
        Self {
            traffic: "rustls-x25519-mlkem".into(),
            pairing: "psk".into(),
            file_cipher: "aes-256".into(),
            secrets_cipher: "chacha20".into(),
        }
    }
}

impl CryptoCfg {
    pub fn from_toml(text: &str) -> Result<Self, String> {
        let v: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
        match v.get("crypto") {
            Some(c) => c.clone().try_into().map_err(|e| format!("[crypto]: {e}")),
            None => Ok(Self::default()),
        }
    }
}
