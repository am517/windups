-- Sally's sorting rules, in priority order (the first rule that matches wins), and her settings
-- (the fallback for files no rule matches). She ships with no rules.
CREATE TABLE IF NOT EXISTS rules (
  id           INTEGER PRIMARY KEY,
  position     INTEGER NOT NULL UNIQUE,      -- lower runs first
  name         TEXT NOT NULL DEFAULT '',
  kind         TEXT,                         -- movie | episode | ... | unidentified; NULL = any
  ext          TEXT,                         -- comma-separated extensions; NULL = any
  name_glob    TEXT,                         -- * and ? on the file name; NULL = any
  destination  TEXT NOT NULL                 -- a folder (or full path) template
);
CREATE TABLE IF NOT EXISTS settings (
  key    TEXT PRIMARY KEY,
  value  TEXT NOT NULL
);
