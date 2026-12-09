# Larry — functional spec (DRAFT)
Larry is the hashing windup. Drafted Nov 26, 2026 from existing sources only; updated Nov 27 with review direction. **Open questions** are things neither says; they stay open until decided in review.

## 1. Purpose
- Name: Larry · Personality: Exacting (NAMES.md)
- Function: fingerprints files: an exact BLAKE3 hash (partial first, full later) to re-find renamed or moved files, and a look-alike fingerprint that only proposes possible duplicates (PROFILE.toml). Look-alikes include left-right mirrored copies; a still-picture video is matched by its audio and by its picture as one image.
- **He is a full hashing windup, a peer of Tom (the vector windup)** (direction, Nov 27): his own folder, `larry.db`, the plain-word commands.
- Today he is a library Daniel calls (`larry::describe`) when storing an entry (larry/README.md; WINDUPS.md round 6).

## 2. Rules (from the sources)
- Same bytes, same hash; different bytes, a different one (tested).
- Partial hashing by default (size + start/middle/end chunks); full on request; files under `full_below_bytes` are hashed whole (`larry/config/larry.toml`; tested).
- Look-alike fingerprints only propose (`possible_same`); they never merge (tested). He never merges entries or decides what a file is (PROFILE `never`).
- Real fingerprint (later): align by audio first, then compare frames at matching times; sampled-frame pHashes via ffmpeg, optional Chromaprint; tune `max_distance` (WINDUPS.md round 6; TODO.md).
- Text hash: `larry::hash::text_hash` (always whole, `b3:`) gives each of Daniel's chunks its content hash, so Tom re-embeds only changed text (#44, #47).
- A full-hash pass over partial-hashed files as resources permit (TODO.md).

## 3. Open questions
1. **Full-hash pass**: who starts it and when ("as resources permit": Walter, a person, idle time)? What counts as enough resources?
2. **Perceptual fingerprint tools**: ffmpeg (external, detected at runtime) and Chromaprint (`fpcalc`) are OK as optional local tools?
3. **Where hashes live**: as a full windup, `larry.db` first (own records first, coding_guidelines §4) then synced to Daniel? And does Daniel keep calling him while storing, or does Larry get files another way?

- `larry list [-j]`: read-only. Stored files with the hash kinds each has, then open proposals (`kind`, `pair`, `score`, `offset`). The proposals table has no closed state, so every stored proposal is listed as open. larry.db is opened read-only and never created or migrated. `-j` prints the same as JSON.

## Motion fraction (added Dec 8, pending review)

While Larry samples a video's frames for the look-alike pass (about one per second), he also records the **motion fraction**: the share of sampled frames that changed from the frame before it (0 = a still picture, 1 = changes every sample; none when under two frames were sampled). A frame counts as changed when, for any algorithm, it differs from the previous one by more than `[video] motion_change_distance` bits (default 4, config). It is stored as a whole-file hash of kind `motion` (algo `fraction`, value like `0.4231`, params `change_distance=4`), so it syncs to Daniel with the other hashes and needs no new wire field. Daniel copies it into `media_qualities.motion_fraction` for the file at that path, from whichever side arrives last (Larry's sync or Jack's handoff). Still-picture videos record 0. It is a measurement, not a label; nothing is inferred from it. Decision for review: "the full pass" is read as the video look-alike pass that samples frames (the idle full-hash pass reads no frames).
