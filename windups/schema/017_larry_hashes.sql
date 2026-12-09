-- v17: file hashes received from Larry (the hash windup), stored as sent.
-- larry_files has one row per path; sending the same path again replaces its hashes, so a
-- repeat never duplicates. larry_hashes.kind is the sender's own kind name, kept raw, so a kind
-- this catalog has never heard of is stored too. extras keeps fields this build does not know
-- (JSON), so a newer Larry loses nothing.
CREATE TABLE larry_files (
  id           INTEGER PRIMARY KEY,
  path         TEXT NOT NULL UNIQUE,
  size         INTEGER,
  mtime        INTEGER,
  kind         TEXT NOT NULL DEFAULT 'other',
  content_hash TEXT,
  extras       TEXT,
  first_seen   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL
);

CREATE TABLE larry_hashes (
  id         INTEGER PRIMARY KEY,
  file_id    INTEGER NOT NULL REFERENCES larry_files(id) ON DELETE CASCADE,
  kind       TEXT NOT NULL,
  algo       TEXT NOT NULL DEFAULT '',
  value      TEXT NOT NULL DEFAULT '',
  params     TEXT NOT NULL DEFAULT '',
  blob       BLOB,
  start_ms   INTEGER,
  end_ms     INTEGER,
  start_byte INTEGER,
  end_byte   INTEGER
);
CREATE INDEX larry_hashes_file ON larry_hashes(file_id);
CREATE INDEX larry_hashes_value ON larry_hashes(kind, value);
CREATE INDEX larry_files_content ON larry_files(content_hash);
