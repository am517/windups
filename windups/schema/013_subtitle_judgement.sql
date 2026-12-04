-- Olivia's subtitle judgement, written only by Daniel: language (existing column),
-- language_confidence, speaker_count, and speaker_confidence. Applied once via
-- PRAGMA user_version, so reopen is a no-op.
ALTER TABLE media ADD COLUMN language_confidence REAL
    CHECK (language_confidence IS NULL OR (language_confidence >= 0 AND language_confidence <= 1));
ALTER TABLE media ADD COLUMN speaker_count INTEGER
    CHECK (speaker_count IS NULL OR speaker_count >= 0);
ALTER TABLE media ADD COLUMN speaker_confidence REAL
    CHECK (speaker_confidence IS NULL OR (speaker_confidence >= 0 AND speaker_confidence <= 1));
