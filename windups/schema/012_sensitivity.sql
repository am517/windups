-- Every media record has a sensitivity level. Default private. Only the owner assigns it.
ALTER TABLE media ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'private'
    CHECK (sensitivity IN ('public', 'private', 'secret'));
