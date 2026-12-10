-- Release (or upload) date and original production date are separate facts, each with the source
-- that stated it. Sally sorts by the original date when it is known, else by the release date.
ALTER TABLE media ADD COLUMN original_date TEXT;
ALTER TABLE media ADD COLUMN original_date_source TEXT;
ALTER TABLE media ADD COLUMN date_source TEXT;
