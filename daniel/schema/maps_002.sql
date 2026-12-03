ALTER TABLE maps_features ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'private'
    CHECK (sensitivity IN ('public', 'private', 'secret'));
