ALTER TABLE people_entities ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'private'
    CHECK (sensitivity IN ('public', 'private', 'secret'));
