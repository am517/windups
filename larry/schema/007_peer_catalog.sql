-- Larry schema v7: the catalog id each sync target last reported and Larry acknowledged. A
-- different id in the target's hello means its catalog was rebuilt; `synced` is then stale and
-- `larry sync --all` is needed once. Larry only prints the hint.
CREATE TABLE peer_catalog (
  target     TEXT PRIMARY KEY,
  catalog_id TEXT NOT NULL,
  seen_at    INTEGER NOT NULL
);
