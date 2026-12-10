# Suzan — intake

Suzan watches folders for new files and registers each one with Daniel, by path and name only. She
waits until a file has stopped growing, and ignores partial downloads and temp files. She moves
nothing: Daniel decides who acts next and Walter runs them (Sally moves files, Jack identifies them,
Lauren writes tags).

```zsh
suzan add <file-or-folder>...     # register what is there, once each file's size holds still
suzan watch                       # keep looking at the watch folders (every poll_secs)
suzan watch --once                # look once and exit
suzan -j add <folder>             # the result as JSON
suzan -h [-j]
```

- **Watch folders:** `[watch] folders` (none by default).
- **Stable size:** `stable_secs` (5): a file is registered only after its size and modification time
  stay the same that long. `suzan add` waits for a growing file up to `max_wait_secs` (600), then
  leaves it for later.
- **Ignored names:** `ignore` patterns (`*` and `?`, case-insensitive): `*.part`, `*.crdownload`,
  `*.download`, `*.partial`, `*.tmp`, `*.temp`, `~*` and hidden files.
- **Known files are left alone:** a path Daniel already records is not registered again.
- **After registering:** Daniel creates the first tasks (Sally moves the file to its fallback place,
  then Jack identifies it). `walter run --once` does them.
- Exit codes: 0 ok, 1 something failed, 2 usage.

Settings: `config/suzan.toml`. Spec: `docs/suzan_spec.md`.
