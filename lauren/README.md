# Lauren — the tagging windup

Lauren writes tags and cover art **into** media files, from what Daniel's catalog (media.db) already
knows, as a thin front end to [exiftool](https://exiftool.org). She never guesses: every tag is a value
Daniel holds. Renaming and moving files is Suzan's job.

```zsh
lauren <folder>                         # dry run: show what would be written
lauren --apply <folder>                 # write the tags (and cover art)
lauren --apply <file.mp4>               # one file
lauren -j <folder>                      # the plan or result as JSON
lauren --db <media.db> --config <lauren.toml> <folder>
lauren -h [-j]
```

- **Dry run by default.** Without `--apply` nothing is written; `--dry-run` wins over `--apply`.
- **Only resolved entries.** Files Daniel has as `not_identified`, `undetermined` or without a media row
  are skipped with the reason. Files in a folder listed under `[safety] read_only` are skipped too.
- **Formats.** MP4, M4V, MOV, M4A, M4B and 3GP get iTunes-style tags (title, date or year, genre,
  description, media type, show, season, episode, ids in the comment). Images (jpg, png, tif, heic,
  webp) get XMP. exiftool cannot write MKV, WebM, AVI or MP3, so those are skipped and named. The
  extension lists are in `[formats]`.
- **Cover art.** The poster in Daniel's record: a saved local file, or its URL downloaded to a
  temporary file (only for the MP4 family; JPEG or PNG only). `[art] fetch = false` turns downloads off.
- **Partial failures** are said plainly: `I saved the title, date and genre, but the cover art didn't
  work because the download failed (HTTP 404).`
- **Missing exiftool:** `--apply` stops with `E_TOOL_MISSING` (in `--diagnostics`) and says how to
  install it (macOS: `brew install exiftool`). A dry run still shows the plan.
- Exit codes: 0 ok, 1 something failed, 2 usage.

Settings: `config/lauren.toml` (every setting and its default). Her own file is `config.toml` in
Lauren's folder (see `windups/LAYOUT.md`).
