# Daniel

The database windup: takes handoffs (`windups::handoff`), adds Larry's hash and Ruth's reference, stores them in media.db, then calls Walter if installed. See `PROFILE.toml` and `../windups/WINDUPS.md`.

The on-disk form is one versioned JSON object per entry (`"v": 1`; [`handoff_v1.md`](../windups/schema/handoff_v1.md)).

```zsh
daniel ingest [--db PATH] file.jack.json another.json
daniel ingest --db ~/.local/share/windups/media.db -
daniel accept file.jack.json   # alias of ingest
daniel -h [-j]
```

Purpose catalogs (media/reference in media.db; people, records, maps and photos beside it) are described in [`docs/daniel_spec.md`](../docs/daniel_spec.md). Word search over them:

```zsh
daniel find kyoto temples                 # media, people, maps, photos; 5 candidates at most
daniel find --catalog people --limit 10 ada
daniel find --catalog records -j receipt   # personal records only when named
daniel find --label podcast --has moving_video   # works a source calls a podcast, with video
```

```zsh
daniel connected Ada                      # related entities (2 hops) and mentions
daniel connected --id 4 --depth 1 -j      # several share a name: pick by id
```

`find` and `connected` only read: a catalog that doesn't exist yet is reported as skipped, never created.

`ingest` (and `accept`) print one line per file and exit non-zero if any file fails. Re-ingesting the same file updates its entry; it does not duplicate rows. A JSON whose `"v"` is not `1` is rejected.

```zsh
cargo test -p daniel --test ingest
cargo test --workspace
```

**Qualities and labels (schema 19, facts only).** `media_qualities` holds what a file was measured to contain, one row per file: `has_moving_video`, `has_still_image`, `has_audio`, `has_subtitles`, `has_text` (1, 0, or NULL when not measured), `duration_ms`, `probed_at` (filled by Jack from ffprobe) and `motion_fraction` (0 to 1, from Larry's full pass). `media_labels` holds `(media, label, source, source_id or url, fetched_at)`: a label is stored only when a source states it, one row per source, so a show a podcast directory calls a podcast and TheTVDB calls a series carries both. No label is guessed from qualities and no confidence is kept. The migration turns each settled row's old `kind` into a label with source `legacy` (search hits kept as candidates are not works and get none). `daniel find --label L` (repeatable, all must match, any source) and `--has Q` (moving_video, still_image, audio, subtitles, text; all must hold for one file) filter media; with no words they list the settled works that pass.

- `daniel status [--db PATH] [-j]`: read-only. Lists each file in media.db with its media row (`path`, `kind`, `title`, `year`, `lifecycle`; `-` when there is no media row), plus counts of files, media rows, candidates and files without media, and a second line with works per source-stated label, files probed and files with a motion fraction (on a catalog older than this build it says labels are not available yet, because status never upgrades; `daniel status --upgrade` upgrades the catalog first, then reports). media.db is opened read-only and never created or migrated. `-j` prints the same as JSON.
