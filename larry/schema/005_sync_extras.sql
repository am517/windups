-- Larry schema v5: fields a peer sent that this build does not know, kept as given (JSON)
-- instead of refusing the record (docs/sync_handshake.md). Empty unless a newer peer sends some.
CREATE TABLE sync_extras (
  file_id      INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  raw          TEXT NOT NULL,
  received_at  INTEGER NOT NULL,
  PRIMARY KEY (file_id, raw)
);
