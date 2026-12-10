# Tammy — the ingest windup

Tammy is the super windup: she ingests new media by calling the others, as separate programs, never
doing their jobs herself. `tammy ingest` runs **Jack** (identify and catalog; Jack syncs to Daniel),
then **Lauren** (tags and cover art), then **Suzan** (move into the library).

```zsh
tammy ingest <folder>             # preview: Jack catalogs; Lauren and Suzan only show their plans
tammy ingest --apply <folder>     # also write tags and move the files into the library
tammy ingest --dry-run <folder>   # nothing is written anywhere, Jack included
tammy --diagnostics=<file.jsonl> ingest <folder>
tammy -h [-j]
```

- **Preview (default):** Jack identifies and catalogs the files for real (he never changes a media
  file), so Lauren's and Suzan's plans show where each file would go. Lauren and Suzan change nothing.
- **`--apply`:** Lauren writes tags and art, Suzan moves the files.
- **`--dry-run`:** nothing is written anywhere; Lauren and Suzan only see files Daniel already had.
- **Jack needs a sync target.** Add this to Jack's config (`jack status` shows where it is), or Tammy
  stops and says so:
  ```toml
  [relationships]
  database = "daniel"
  ```
- **Which programs:** `[jack]`, `[lauren]` and `[suzan]` in `config/tammy.toml`. A bare name is looked
  for beside Tammy first, then on PATH.
- Exit codes: 0 ok, 1 a step failed or could not start, 2 usage.
