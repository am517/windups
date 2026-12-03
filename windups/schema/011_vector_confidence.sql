-- Low-confidence vectors (a compressed copy of the same model) are marked and later regenerated.
ALTER TABLE media_vectors ADD COLUMN confidence TEXT NOT NULL DEFAULT 'high';
