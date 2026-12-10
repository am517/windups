-- The tasks queue: Daniel routes work between windups on every entry update; Walter runs the
-- tasks whose blockers are done. At most one open task per windup per entry (this replaces the
-- Suzan-only index). blocked_by: the task that must finish first. caused_by: the task whose
-- completion led to this one (a chain Daniel bounds, so routing cannot loop). claimed_at: when
-- Walter started it.
ALTER TABLE tasks ADD COLUMN blocked_by INTEGER REFERENCES tasks(id);
ALTER TABLE tasks ADD COLUMN caused_by INTEGER REFERENCES tasks(id);
ALTER TABLE tasks ADD COLUMN claimed_at TEXT;
UPDATE tasks
   SET status = 'failed',
       log = IFNULL(log, '') || ' (superseded: an older open task for the same windup and entry)',
       updated_at = CURRENT_TIMESTAMP, settled_at = CURRENT_TIMESTAMP
 WHERE status IN ('pending', 'logged') AND catalog IS NOT NULL AND record_id IS NOT NULL
   AND EXISTS (SELECT 1 FROM tasks o
                WHERE o.assigned_to = tasks.assigned_to AND o.catalog = tasks.catalog
                  AND o.record_id = tasks.record_id AND o.status IN ('pending', 'logged')
                  AND o.id < tasks.id);
DROP INDEX IF EXISTS tasks_one_open_suzan;
CREATE UNIQUE INDEX IF NOT EXISTS tasks_one_open ON tasks(assigned_to, catalog, record_id)
  WHERE status IN ('pending', 'logged');
CREATE INDEX IF NOT EXISTS tasks_blocked ON tasks(blocked_by);
