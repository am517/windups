-- Larry's proposals (schema v2): possible matches between two stored files. A proposal is a hint
-- for the user or a judging windup; Larry never merges. One open proposal per pair and relation.
CREATE TABLE proposals (
  id         INTEGER PRIMARY KEY,
  a_file     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  b_file     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  relation   TEXT NOT NULL,            -- possible_same | near_dup | clip_of
  score      REAL NOT NULL,            -- 1 = identical evidence, 0 = unrelated
  offset_ms  INTEGER,                  -- where b starts inside a (clip_of)
  length_ms  INTEGER,
  evidence   TEXT NOT NULL DEFAULT '', -- which hashes agreed, and by how much
  created_at INTEGER NOT NULL,
  CHECK (a_file < b_file),
  UNIQUE (a_file, b_file, relation)
);
