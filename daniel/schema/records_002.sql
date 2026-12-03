-- Low-confidence vectors are marked and later regenerated (coding_guidelines §1).
ALTER TABLE records_vectors ADD COLUMN confidence TEXT NOT NULL DEFAULT 'high';
