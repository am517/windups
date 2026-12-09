-- Larry schema v6: what has been sent to a sync target, so a sync sends only new work. A file
-- is pending for a target until a row says the same path with the same newest hash was acked.
CREATE TABLE synced (
  file_id     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  target      TEXT NOT NULL,
  path        TEXT NOT NULL,
  max_hash_id INTEGER NOT NULL,
  synced_at   INTEGER NOT NULL,
  PRIMARY KEY (file_id, target)
);
