-- v18: a catalog id, fixed when the catalog is created or first migrated to v18. A rebuilt
-- catalog (media.db deleted and made again) gets a new id, so Larry can tell that what Daniel
-- holds is not what Larry last synced to. Kept in windup_state (no new table).
INSERT OR IGNORE INTO windup_state(windup, key, value)
VALUES ('daniel', 'catalog_id', lower(hex(randomblob(8))));
