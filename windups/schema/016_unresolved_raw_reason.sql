-- v16: a sender's unresolved reason is kept even when this catalog does not know the code.
-- unresolved.reason still references unresolved_reasons. Unknown codes are stored as the
-- catalog's 'other' row, and the sender's exact text is kept in unresolved.raw_reason.
INSERT OR IGNORE INTO unresolved_reasons(reason, kind, needs_windup, description) VALUES
  ('other', 'time', NULL, 'a reason this catalog does not know; see raw_reason');

ALTER TABLE unresolved ADD COLUMN raw_reason TEXT;
