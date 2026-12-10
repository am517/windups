-- At most one open Suzan task per entry (suzan_spec §2). Older duplicates, if any, are failed
-- first (newest kept), so the unique index can be built on an existing tasks file.
UPDATE tasks SET status = 'failed', log = IFNULL(log, '') || ' superseded: one open Suzan task per entry',
       updated_at = CURRENT_TIMESTAMP, settled_at = CURRENT_TIMESTAMP
 WHERE kind = 'suzan' AND status IN ('pending', 'logged')
   AND id NOT IN (SELECT max(id) FROM tasks WHERE kind = 'suzan' AND status IN ('pending', 'logged')
                  GROUP BY catalog, record_id);
CREATE UNIQUE INDEX IF NOT EXISTS tasks_one_open_suzan ON tasks(catalog, record_id)
  WHERE kind = 'suzan' AND status IN ('pending', 'logged');
