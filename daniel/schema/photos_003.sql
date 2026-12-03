ALTER TABLE photos_items ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'private'
    CHECK (sensitivity IN ('public', 'private', 'secret'));
