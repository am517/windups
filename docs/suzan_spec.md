# Suzan — functional spec (DRAFT)
Suzan is the write-to-file windup. Drafted Nov 26, 2026 from existing sources only; updated Nov 27 with review direction. **Open questions** are things neither says; they stay open until decided in review.

## 1. Purpose
- Name: Suzan · Personality: Persistent (NAMES.md)
- Function: writes pending changes to the file, with at most one open Suzan task per entry (PROFILE.toml; NAMES.md).
- **She does the filesystem writes: rename, move, organize** (direction, Nov 27). Metadata inside files is Lauren's, so the two are not redundant.
- Workspace: her own folder, one binary, one encrypted DB `suzan.db` (coding_guidelines §4).

## 2. Rules (from the sources)
- Writes only what the task says to write (PROFILE success check 2).
- Any task that changes an entry adds a Suzan task; at most one open Suzan task per entry (WINDUPS.md, "Daniel tasks table", Nov 1).
- That tasks table is **DECIDED (2026-11-27):** it lives in the separate operational tasks database (see question 1 below).
- **Read-only trees (Nov 27):** she never renames, moves or writes in a tree marked read-only, such as the personal-records source folder (`docs/daniel_spec.md` §9).
- Records first, kept after the action; acts only on sure decisions (coding_guidelines §1, §4).

## 3. Responses, flags, commands
Global only (base spec). Her own commands: **I don't know**.

## 4. Open questions
1. **Tasks**: **DECIDED (2026-11-27), the flow:** Daniel records the planned action as pending; Suzan acts and logs it; she reports back; Daniel settles it or marks it failed. **DECIDED (2026-11-27):** tasks live in their own separate operational database, apart from the catalogs. `--dry-run` is recorded on the task (base spec §1).
2. **Suzan vs Sally**: NAMES.md and the roster give Sally "organizes files (rename, move, sort)", and she takes over Jack's sorting. With Suzan now doing rename/move/organize, what is left for Sally (for example, deciding *where* things go while Suzan does the writing)?
3. **Failure and retry**: a write fails (file busy, read-only disk). Keep the task open for Walter to send her back?
4. **Originals**: back up the file (or its tag block) before writing, or rely on George's snapshots (which cover DBs, not media)?


## 5. Built (Dec 9, 2026): redesigned as intake

**Redesign (Dec 9, 2026, approved by Adam).** Suzan is intake. Moving and undo went to Sally
(`sally/README.md`); Tammy is retired. Daniel owns a tasks queue and decides who acts next; Walter
runs the ready tasks. Suzan's old "write pending changes" role and the one-open-Suzan-task rule are
superseded by: at most one open task per windup per entry (`daniel/schema/tasks_003.sql`).

- `suzan add PATH...` and `suzan watch [--once]`; code `suzan/src/{cli,config,intake}.rs`, settings
  `suzan/config/suzan.toml` (`[watch]`: folders, stable_secs, poll_secs, max_wait_secs, ignore).
- She registers a file with Daniel by path and name only, after its size and mtime hold still for
  `stable_secs`; `.part`, `.crdownload` and temp files are ignored; a known path is left alone.
- Daniel's routing (`daniel/src/routing.rs`): a new file gets a Sally task (move to the fallback) and a
  Jack task blocked by it; when Jack finishes well, Lauren writes tags and Sally sorts (blocked by
  Lauren); when Jack's information is weak, Sally sorts as best she can.
- Coding Bot decided, pending Adam's review: the ignore list and timings; Suzan opens no tasks of her
  own and never touches the file.
- Open question 2 (Suzan vs Sally) is answered: Sally owns all file work, Suzan only registers.
