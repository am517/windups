# Kate — functional spec (DRAFT)
Kate is the image windup. Drafted Nov 26, 2026 from existing sources only; updated Nov 27 with review direction. **Open questions** are things neither says; they stay open until decided in review.

## 1. Purpose
- Name: Kate · Personality: Utilitarian (NAMES.md)
- Function: converts artwork: JPEG for embedding in media files, JPEG XL for the archive (PROFILE.toml; QUESTIONS.md answer 3, Oct 28).
- Workspace: own folder, one binary, one encrypted DB `kate.db` (coding_guidelines §4). Saved files follow the user-accessible-files rule.

## 2. Rules (from the sources)
- Embedded art is JPEG that common players read (PROFILE success check 1).
- Archived art is JPEG XL, lossless from JPEG sources (success check 2; QUESTIONS.md answer 3: "lossless JPEG recompression").
- The original image is never altered or lost (success check 3).
- She converts Jack's art (TODO.md).
- **She may link libjxl (C++)** for lossless JPEG → JPEG XL (direction, Nov 27). C/C++ libraries are fine as dependencies when no Rust version exists; all new code is Rust (coding_guidelines §3).
- Code today: `kate/src/lib.rs` has `Target { EmbedJpeg, ArchiveJxl }`, a `Converter` trait and a refusing stub.

## 3. Open questions
1. **Non-JPEG sources** (PNG, WebP): **Grok Bot decided (interim, for review):** lossless JPEG XL from pixels, behind `[archive] pixel_lossless`, default off.
2. **Embed JPEG**: **Grok Bot decided (interim, for review):** JPEG quality 90, longest side 1000 px, PNG sources converted to JPEG. Config: `[embed] jpeg_quality`, `max_side`, `png_to_jpeg`.
3. **Where the archive lives.** **DECIDED (2026-12-03):** the JPEG XL archive lives in Kate's own folder by default, and the location and folder structure are configurable. Files stay user-accessible (coding_guidelines §4).
4. **Who calls her**: Jack after fetching art, Lauren before embedding, or both?

## 4. What exists now
- Binary `kate` with `archive [--config PATH] [--dry-run] FILE...`.
- JPEG sources only, lossless JPEG recompression via local `cjxl` (`--lossless_jpeg=1`). Nothing is downloaded.
- Archive folder: `[archive] dir`, default `<kate data folder>/archive/`.
- A Homebrew formula `Formula/kate.rb` (depends on jpeg-xl) is drafted in the local tap checkout only and is not pushed.

- `kate list [--config PATH] [-j]`: read-only. Lists the `.jxl` files in the archive folder (`[archive] dir`, else `<kate folder>/archive`) with size in bytes. Kate does not record the source of an archived copy, so `source` is `not recorded`. A missing archive folder is listed as empty, not created.
