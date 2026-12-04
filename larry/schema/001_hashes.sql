-- Larry's own store (larry.db), schema v1: several hashes per file.
-- A file row is one path Larry has hashed. A hash row is one hash of that file, for one purpose
-- (kind) computed by one algorithm (algo) with one set of settings (params). Sequences (video
-- frames, audio windows) and chunks store where in the file they came from.

CREATE TABLE files (
  id          INTEGER PRIMARY KEY,
  path        TEXT NOT NULL UNIQUE,
  size        INTEGER,
  mtime       INTEGER,                 -- seconds since the epoch
  kind        TEXT NOT NULL DEFAULT 'other',  -- image | video | audio | text | other
  first_seen  INTEGER NOT NULL,
  last_hashed INTEGER
);

-- Append-only history of where a file was: a renamed or moved file keeps its row when its
-- content hash matches (see store.rs).
CREATE TABLE file_paths (
  file_id  INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  path     TEXT NOT NULL,
  seen_at  INTEGER NOT NULL,
  PRIMARY KEY (file_id, path)
);

CREATE TABLE hashes (
  id          INTEGER PRIMARY KEY,
  file_id     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  kind        TEXT NOT NULL,   -- exact | exact_partial | perceptual | audio | subtitle | text_sim | chunk
  algo        TEXT NOT NULL,   -- blake3 | dhash | phash | chromaprint | simhash | minhash | fastcdc | ...
  params      TEXT NOT NULL DEFAULT '',
  value       TEXT NOT NULL,
  start_ms    INTEGER,         -- where in a timed file (video/audio sequence)
  end_ms      INTEGER,
  start_byte  INTEGER,         -- where in the bytes (chunks)
  end_byte    INTEGER,
  computed_at INTEGER NOT NULL,
  -- NULL positions are coalesced to -1 so the same hash is not stored twice.
  UNIQUE (file_id, kind, algo, params, value, start_ms, end_ms, start_byte, end_byte)
);
CREATE INDEX hashes_file ON hashes(file_id);
CREATE INDEX hashes_value ON hashes(kind, algo, value);
