-- v15: unresolved_reasons is seeded from windups::unresolved::Reason in Rust
-- (unresolved::seed) when the catalog is opened. This migration only advances
-- user_version; do not list reasons here.
SELECT 1;
