//! Larry's own vocabulary of hash kinds: what a hash is for. Larry keeps this list himself; a
//! peer learns which kinds Larry has from the handshake, and Larry stores a peer's unknown kind
//! under its raw name (read back as [`HashKind::Unknown`] with `raw_kind`; sync.rs).

/// What a stored hash is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HashKind {
    /// BLAKE3 of the whole file: proof of identical bytes (`b3:`).
    Exact,
    /// BLAKE3 of size plus start/middle/end chunks: a fast, strong hint (`b3p:`).
    ExactPartial,
    /// Look-alike hash of an image or video frame (pHash, dHash, ...).
    Perceptual,
    /// Audio fingerprint (Chromaprint-style).
    Audio,
    /// Subtitle text hashes.
    Subtitle,
    /// Text similarity sketch (minhash).
    TextSim,
    /// Content-defined chunk hash, for diffs.
    Chunk,
    /// Share of a video's sampled frames that change (0 to 1): a measurement, not a hash.
    Motion,
    /// A kind this build does not know (kept with its raw string).
    Unknown,
}

impl HashKind {
    /// Every kind this build knows, in a fixed order.
    pub const ALL: &'static [HashKind] = &[
        HashKind::Exact,
        HashKind::ExactPartial,
        HashKind::Perceptual,
        HashKind::Audio,
        HashKind::Subtitle,
        HashKind::TextSim,
        HashKind::Chunk,
        HashKind::Motion,
    ];

    /// The stored name of this kind.
    pub fn as_str(self) -> &'static str {
        match self {
            HashKind::Exact => "exact",
            HashKind::ExactPartial => "exact_partial",
            HashKind::Perceptual => "perceptual",
            HashKind::Audio => "audio",
            HashKind::Subtitle => "subtitle",
            HashKind::TextSim => "text_sim",
            HashKind::Chunk => "chunk",
            HashKind::Motion => "motion",
            HashKind::Unknown => "unknown",
        }
    }

    /// The kind named by `s`, or `None` when this build does not know it.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.as_str() == s)
    }

    /// The kind of an exact BLAKE3 string: `b3p:` is partial, `b3:` is whole.
    pub fn of_blake3(value: &str) -> Self {
        if value.starts_with("b3p:") {
            HashKind::ExactPartial
        } else {
            HashKind::Exact
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_and_unknown_is_not_invented() {
        for k in HashKind::ALL {
            assert_eq!(HashKind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(HashKind::parse("future_kind"), None);
        assert_eq!(HashKind::of_blake3("b3p:ab"), HashKind::ExactPartial);
        assert_eq!(HashKind::of_blake3("b3:ab"), HashKind::Exact);
    }
}
