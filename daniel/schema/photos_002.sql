-- Low-confidence vectors are marked and later regenerated (coding_guidelines §1).
ALTER TABLE photos_vectors ADD COLUMN confidence TEXT NOT NULL DEFAULT 'high';
