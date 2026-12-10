# Sally — files

Sally owns all file management: she sorts files into place by her rules, never overwrites, keeps an
undo log, and is a dry run unless you say `--apply`.

```zsh
sally fallback                           # show where files go that match no rule
sally fallback "~/Windups Library/{century}/{decade}/{year}"   # set it (and --unsorted DIR)
sally <file-or-folder>                   # dry run: where each file would go, and by which rule
sally --apply <file-or-folder>           # move them
sally undo [--run ID] [--apply]          # reverse a run from the undo log
sally rules                              # list the rules in priority order
sally rules edit                         # edit the rules as TOML in your editor
sally rules test <file>                  # which rule matches a file, and where it would go
sally -h [-j]
```

- **Rules** live in `sally.db` in her folder, in priority order; the **first match wins**. She ships
  with **none**. A rule has optional conditions (`kind` including `unidentified`, `ext`, `name`
  pattern) and a destination template that must start with `/` or `~`.
- **Fallback:** files no rule matches go to the fallback. The first run in a terminal asks for it
  (suggesting `~/Windups Library/{century}/{decade}/{year}`); with no terminal and no fallback she
  refuses and prints the command that fixes it. A file whose template needs a year it doesn't have
  goes to the Unsorted folder.
- **Placeholders:** `{century}` (1900s) `{decade}` (1960s) `{year}` (the original production year if
  known, else the release year) `{title}` `{show}` `{season}` `{season:02}` `{episode}`
  `{episode:02}` `{kind}` `{ext}` `{filename}` `{stem}`. A template is a folder (the file keeps its
  name) unless its last part uses `{filename}`, `{stem}` or `{ext}`.
- **Never overwrites:** an occupied target, or a path Daniel already records, is skipped. A move to
  another disk copies, checks the size, then removes the original.
- **Locks:** she holds a hidden lock file beside a file while moving it and waits for Lauren's.
- **After a move** Daniel's record gets the new path and the move is appended to the undo log (JSON
  Lines). If Daniel can't be updated, the file is put back.
- Exit codes: 0 ok, 1 something failed, 2 usage.

Settings: `config/sally.toml`.
