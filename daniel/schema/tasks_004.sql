-- A task may wait for a windup that is not installed yet (the date windup, say). Walter skips it,
-- without failing it, until that windup is installed.
ALTER TABLE tasks ADD COLUMN needs_windup TEXT;
