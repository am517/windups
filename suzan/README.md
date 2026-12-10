# Suzan — the file windup

Suzan renames, moves and organizes files into the library, using what Daniel's catalog (media.db)
knows about each file. She never overwrites, keeps an undo log, and has at most one open Suzan task
per entry (Daniel's tasks database enforces it). Tags inside files are Lauren's job.

```zsh
suzan <folder>                    # dry run: show where each file would go
suzan --apply <folder>            # move the files into the library
suzan undo                        # dry run: what the last run would reverse
suzan undo --apply                # put the last run's files back
suzan undo --run <id> --apply     # reverse one run (the id is printed after --apply)
suzan -j <folder>                 # the plan or result as JSON
suzan -h [-j]
```

- **Library root:** `~/Windups Library` by default (macOS and Linux), changeable in `[library] root`.
- **Layout** (`[layout]`): movies `Movies/{title} ({year})/{title} ({year}).{ext}`, episodes
  `TV/{show}/Season {season:02}/{show} - S{season:02}E{episode:02} - {title}.{ext}`, other identified
  files `Other/{kind}/...`. Files Jack could not identify are still ingested, into
  `Unsorted/{filename}`; an empty `unidentified` pattern leaves them where they are. Characters a disk
  refuses are replaced, and a missing value leaves no empty brackets.
- **Never overwrites:** if something is already at the target (or Daniel has a file recorded there),
  the file is skipped and reported. A move to another disk copies the file, checks the size and only
  then removes the original.
- **After a move** Daniel's record gets the new path, the task is settled, and the move is appended to
  the undo log (JSON Lines, one line per move). If Daniel's record cannot be updated, the file is put
  back.
- **Undo log:** `undo.jsonl` in Suzan's folder by default (`[undo] log`). `suzan undo` reverses the
  newest run that has not been undone, newest move first, and records the reversal in the log.
- Exit codes: 0 ok, 1 something failed, 2 usage.

Settings: `config/suzan.toml`.
