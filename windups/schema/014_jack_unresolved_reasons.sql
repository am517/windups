-- v14: unresolved reasons Jack can record that were missing from the seed list.
-- unresolved.reason references unresolved_reasons; a missing parent row fails the FK
-- with only "FOREIGN KEY constraint failed" (SQLite does not name the table).
INSERT OR IGNORE INTO unresolved_reasons VALUES
  ('needs_judgment',    'resource', 'sammy', 'needs a judgement (the same work, or a source-only hit)'),
  ('pick_fetch_failed', 'time',     NULL,    'the picked candidate could not be fetched in full');
