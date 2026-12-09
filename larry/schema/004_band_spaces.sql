-- Larry schema v4: index spaces get a small integer id, so each band row stores a number instead
-- of the space name (the name repeated on every row made the index most of the database).
-- Keys stored under v3 are dropped; files get them again when they are next hashed.
CREATE TABLE band_spaces (
  id    INTEGER PRIMARY KEY,
  name  TEXT NOT NULL UNIQUE
);
DROP TABLE hash_bands;
CREATE TABLE hash_bands (
  space    INTEGER NOT NULL REFERENCES band_spaces(id),
  band     INTEGER NOT NULL,
  key      INTEGER NOT NULL,
  file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  PRIMARY KEY (space, band, key, file_id)
) WITHOUT ROWID;
CREATE INDEX hash_bands_file ON hash_bands(file_id, space);
