-- Operational tasks, apart from the catalogs: Suzan's planned actions and Julie's list.
-- Daniel records a pending task; the assignee acts and logs; Daniel settles it or marks it failed.
CREATE TABLE IF NOT EXISTS tasks (
  id              INTEGER PRIMARY KEY,
  kind            TEXT NOT NULL,                 -- suzan | julie | regeneration | ...
  assigned_to     TEXT NOT NULL,
  action          TEXT NOT NULL,
  catalog         TEXT,
  record_id       INTEGER,
  status          TEXT NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'logged', 'settled', 'failed')),
  dry_run         INTEGER NOT NULL DEFAULT 0 CHECK (dry_run IN (0, 1)),
  source          TEXT,                          -- who or what opened it (daniel, a warrant, ...)
  log             TEXT,
  created_at      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at      TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  settled_at      TEXT
);
CREATE INDEX IF NOT EXISTS tasks_status ON tasks(status, assigned_to);
CREATE INDEX IF NOT EXISTS tasks_record ON tasks(catalog, record_id);
