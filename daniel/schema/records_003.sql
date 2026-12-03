ALTER TABLE records_items ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'private'
    CHECK (sensitivity IN ('public', 'private', 'secret'));
