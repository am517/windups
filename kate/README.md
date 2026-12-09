# Kate

Kate converts artwork: JPEG for embedding in media files, JPEG XL for the archive.

## Commands

```
kate archive [--config PATH] [--dry-run] FILE...
kate -h [-j]
kate -V
```

`archive` stores each JPEG as lossless JPEG XL with a local `cjxl` (from jpeg-xl). The source file is never changed. If `cjxl` is missing, Kate says so and writes nothing. A non-JPEG source is refused, because how to archive PNG or WebP is still open.

The archive folder defaults to `<kate data folder>/archive/` (macOS: `~/Library/Application Support/Windups/kate/archive/`, Linux: `~/.local/share/windups/kate/archive/`). Set `[archive] dir` in Kate's config to choose another folder. Saved files stay user-accessible.

See `PROFILE.toml`, `config/kate.toml`, and `docs/kate_spec.md`.

- `kate list [--config PATH] [-j]`: read-only. Lists the `.jxl` files in the archive folder (`[archive] dir`, else `<kate folder>/archive`) with size in bytes. Kate does not record the source of an archived copy, so `source` is `not recorded`. A missing archive folder is listed as empty, not created.
