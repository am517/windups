//! Vetted cryptography for windups. We never roll our own.
//!
//! Choices live in config and the crates are ordinary dependencies, easy to bump.
//! Keys are never logged (no Debug/Display of key material; errors never include a key).
pub mod cfg;
pub mod keys;
pub mod secret;
pub mod store;
pub mod traffic;

pub use cfg::CryptoCfg;
pub use keys::{Memory, Secret, Store};
pub use secret::{Aead, decrypt, encrypt};
pub use store::FileCipher;
