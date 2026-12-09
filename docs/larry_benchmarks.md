# Larry benchmarks: hash kinds and methods

Each hash kind is benchmarked for accuracy against CPU, memory and storage cost on generated
samples. Fixtures are generated locally (PIL for images, ffmpeg for video and audio) and are not
committed. Times are from one Linux box (8 cores), release build; treat them as relative.

Columns: **recall** = share of true copies found; **FP** = false matches among different files.
A threshold is chosen at 0 false matches on the benchmark set unless noted.

## Images (card 2)

Fixtures: 12 procedural base pictures (1024x768: gradients, shapes, light noise). Each has 13
variants: resize to 50% and 25%; JPEG quality 30 and 10; centre crop removing 10%, 25% or 50% of
each side; brightness +30%; greyscale; rotate 5 degrees; Gaussian blur; letterbox (black bars,
4:3 in 16:9); horizontal mirror. 168 images. Positive pairs: a base and its variant (12 per
variant). Negative pairs: two different bases (66 unique pairs).

Algorithms, all from `image_hasher` (pure Rust; image decoding by the `image` crate, pure Rust):

| Method | ms/image incl. decode | Peak memory (streaming) | Stored bytes/image* | Core copies found (0 FP) | Crop 25% | Crop 50% | Letterbox | Mirror |
|---|---|---|---|---|---|---|---|---|
| dhash (64-bit), threshold 16 | 6.9 | 8 MB | ~176 | 105/108 | 4/12 | 1/12 | 0/12 | 0/12 |
| phash (64-bit, DCT), threshold 18 | 7.0 | 9 MB | ~176 | 106/108 | 3/12 | 0/12 | 9/12 | 0/12 |
| ahash (64-bit, mean), threshold 15 | 6.7 | 9 MB | ~176 | 106/108 | 11/12 | 4/12 | 0/12 | 2/12 |
| blockhash (64-bit), threshold 15 | 4.5 | 9 MB | ~176 | 97/108 | 11/12 | 5/12 | 0/12 | 1/12 |
| **dhash AND phash**, thresholds 20 / 24 | ~9 | 9 MB | ~350 | **108/108** | 4/12 | 0/12 | 5/12 | 0/12 |
| dhash AND phash, looser 24 / 28 | ~9 | 9 MB | ~350 | 108/108 | 10/12 | 1/12 | 10/12 | 0/12 |
| tile 2x2 dhash (4 x 64-bit) | 5.6 (hash only) | – | ~700 | worse than dhash on crops | 0/12 | 0/12 | 0/12 | 0/12 |
| tile 3x3 dhash (9 x 64-bit) | 5.7 (hash only) | – | ~1,600 | worse | 0/12 | 0/12 | 0/12 | 0/12 |

"Core copies" = resize 50/25, JPEG q30/q10, crop 10%, brightness, greyscale, blur, rotate 5
(9 variants x 12 = 108).
\*SQLite size of `files` + `hashes` rows and indexes for 10,000 images, divided by 10,000.

Findings:
- Every algorithm finds resized, recompressed, blurred, brightened and greyscale copies.
- **dhash AND phash** is the best trade: each can be looser than on its own because both must
  agree, so rotation (5 degrees) and letterboxing improve with no false match.
- The looser pair (24 / 28) also finds 10/12 of the 25% crops and 10/12 letterboxed copies at
  0 FP here, but 24 bits of 64 is loose and the negative set is small (66 pairs), so the default
  is the middle pair **dhash 20, phash 24**: core 108/108, crop 25% 4/12, letterbox 5/12.
- Heavy crops (50%) and mirrors are not found by any whole-image hash. Mirrors need a mirrored
  hash pass (below); heavy crops need local features (not planned: crop-resistant hashing is
  out of scope).
- Tile grids (crop-resistant idea) did worse than plain dhash on crops here (small tiles lose
  structure, and matching any tile to any tile raises noise). **Dropped.**

Decisions:
- **Keep:** dhash and phash, combined with AND; defaults `dhash = 20`, `phash = 24`
  (`[image.distance]`).
- **Keep available, off by default:** ahash (good on moderate crops, poor on letterbox).
- **Dropped:** blockhash (weakest on core copies and greyscale); tile grids.

### Mirrored-hash pass

When a file is recorded, Larry also hashes its left-right mirror and compares that with the
stored hashes (no extra storage: the mirror of a mirrored copy hashes like the original).
Fixtures: 12 procedural bases (1024x768) and 7 variants each: resized 50%, JPEG, brightened, and
mirrored, mirrored + resized, mirrored + JPEG, mirrored + brightened (96 images). Release build,
decode, hash, index lookup and store included
(`cargo test -p larry --release mirror_pass_benchmark -- --ignored --nocapture`):

| `[image] mirror` | ms/image | Unmirrored copies found | Mirrored copies found | False matches |
|---|---|---|---|---|
| false | 16.4 | 25/36 | 0/48 | 0 |
| true | 27.0 | 25/36 | 37/48 | 0 |

The misses in both rows are the brightened copies (+40 levels here, stronger than the +30% in
the main set), mirrored or not: the mirror pass finds every mirrored copy that the plain pass
would find unmirrored. Cost: about 10 ms (65%) more per image, mostly the second decode-free
hash, and no storage. **Kept, on by default**; `[image] mirror = false` turns it off on slow
devices. Video frames get the same pass (`[video] mirror`): each 64x64 sampled frame is also
hashed mirrored and aligned a second time only against the shortlisted videos; next to the
ffmpeg decode this is small (not timed separately). A left-right flipped 24 s test video is
found and marked mirrored (`vlookalike` tests).

### Still-picture videos

A video whose sampled frames are all within `[video] still_max_distance` (default 4) bits of the
first frame, for every algorithm, over at least `still_min_frames` (default 3) frames, is a
still picture with audio. Its picture is hashed once with the `[image]` settings and matched
against stored images (a song upload finds its cover art); its audio is matched by the audio
fingerprint pass as for any video; no frame sequence or frame clip offset is stored. Tested on an
8 s looped picture with a tone (`vlookalike` and `still` tests).

## Video (card 3)

Method: a local `ffmpeg` (optional, found at run time, never linked) samples about one frame per
second as a 64x64 RGB frame; each sampled frame gets the image perceptual hashes (dhash, phash).
The timed sequences are aligned in two steps: (1) the time shift with the lowest average bits
differing per overlapping frame (only shifts where at least half of the shorter video overlaps);
(2) at that shift, a frame pair matches when at least one algorithm is within its frame threshold
(`[video.frame_distance]`); the longest matched run gives each side's coverage, which decides
`possible_same`, `clip_of` (with offset) or `near_dup` ("close").

Fixtures (generated with ffmpeg, not committed): 6 base videos of 40 s, 640x360, each with a
moving timestamp and a moving box so the picture changes over time. Each base has 8 variants:
low re-encode (426x240, high CRF), HEVC re-encode, a clip from 12 s to 24 s, a clip from 0 s to
15 s, centre crop removing 30% then scaled back, letterbox, greyscale, 15 fps. 54 videos.
Positive pairs: a base and its variant (6 per variant). Negative pairs: a variant and each of the
other 5 bases (240 pairs).

| Frame hashes | Frame thresholds (bits of 64) | Re-encodes, fps, greyscale | Clip 0-15 s | Clip 12-24 s (offset right) | Letterbox | Crop 30% | FP |
|---|---|---|---|---|---|---|---|
| dhash only | 10 | 16-18/18 | 6/6 | 6/6 (6/6) | 4/6 | 2/6 | 0/240 |
| phash only | 20 | 18/18 | 6/6 | 6/6 (6/6) | 5/6 | 1/6 | 0/240 |
| **dhash + phash, either agrees** | **dhash 10, phash 20** | **18/18** | **6/6** | **6/6 (6/6)** | **6/6** | 2/6 | **0/240** |

Alignment method, same fixtures, dhash + phash:

| Offset choice | Clip 12-24 s offset right |
|---|---|
| Most agreeing frame pairs vote (tie to the shift nearest zero) | 4/6 |
| **Lowest average bits differing** | **6/6** |

The voting method lost because dhash barely changes over a video with a repetitive background,
so many shifts tied.

Findings:
- Sampling costs about 5-7 ms per sampled frame (mostly ffmpeg decoding), peak memory 4 MB
  (frames are read one at a time). Aligning two 40 s sequences takes well under 1 ms.
- Stored: 2 hashes x 8 bytes of value per second of video, plus SQLite row overhead (about 176
  bytes per hash row with indexes, from the image benchmark): roughly 0.4 KB per second, about
  1.3 MB per hour of video.
- **dhash + phash together** give the best result: phash fixes the offset on repetitive pictures
  where dhash is nearly constant, and dhash helps on crops and letterbox where phash alone is
  weak. Accepting a frame pair when either algorithm agrees catches letterboxed copies that
  requiring both misses (0/6 with AND).
- An earlier fixture set with a static colour-bar source and looping test patterns gave wrong
  offsets for every method: when the picture does not change over time, the offset cannot be
  known. Such videos can still be proposed as `possible_same`, but the offset is arbitrary.
- 30% crops are mostly missed, like heavy image crops. Later work.

Decisions:
- **Keep:** dhash + phash frame hashes at 1 fps, offset by lowest average distance, frame match
  when either algorithm agrees; defaults `dhash = 10`, `phash = 20` (`[video.frame_distance]`).
- **Dropped:** offset by vote count (wrong offsets on repetitive videos); requiring both
  algorithms per frame (misses letterbox).
- **Not solved:** heavy crops (30%); offset for videos whose picture does not change.

## Audio (card 4)

Method: decode the audio (pure Rust `symphonia`; the optional local ffmpeg only as a fallback for
codecs it cannot decode, for example Opus) and compute a Chromaprint fingerprint with the pure
Rust `rusty-chromaprint` (MIT): one 32-bit item about every 0.124 s. Two fingerprints are aligned
with its `match_fingerprints`, which returns similar segments with a score (0 = identical,
32 = unrelated). Segments above `[audio] max_segment_score` are ignored; the matched time gives
each side's coverage and so `possible_same`, `clip_of` (with offset) or `near_dup`.

Fixtures (generated, not committed): 6 base "songs" of 60 s (random melodies from different
scales, bass beats, pads; mono 44.1 kHz). Each has 7 variants: MP3 64 kbps, AAC 48 kbps, Ogg
Vorbis, a clip from 20 s to 40 s (MP3), volume -10 dB (FLAC), mono 22.05 kHz MP3, trimmed to the
first 45 s (FLAC). 48 files. Positive pairs: a base and its variant (6 per variant). Negative
pairs: files from two different bases (79 pairs, each counted once).

| Segment score limit | AAC / MP3 / Vorbis / quiet / mono 22k | Clip 20-40 s (offset right) | Trimmed to 45 s | FP |
|---|---|---|---|---|
| 6 | 6/6 each | 6/6 (6/6) | 6/6 | 0 |
| **8** | 6/6 each | 6/6 (6/6) | 6/6 | 0 |
| 9 | 6/6 each | 6/6 (6/6) | 6/6 | 0 |

The lowest segment score between two different songs was 9.4; matched copies scored 0.0 to 2.4.
The clip offset was found within 0.1 s (20.06 s).

Cost: about 39 ms per minute of audio (about 1,500 times real time), peak memory 9 MB with
streaming decode. Stored: 4 bytes per item, about 114 KB of fingerprint per hour of audio, stored
as hex (twice that in the database text), plus row overhead.

Decisions:
- **Keep:** Chromaprint fingerprints via `rusty-chromaprint` + `symphonia`, segment score limit
  **6** (`[audio] max_segment_score`; well below the 9.4 lowest negative, leaving margin for
  louder edits not in this set).
- **Not benchmarked:** speed changes, pitch shifts, different masters or live versions; Opus and
  other codecs that need the ffmpeg fallback.
- **Subtitle-text hashes:** left for card 5 (text similarity), which builds the text sketches they
  would reuse.

## Text, chunks and subtitles (card 5)

Fixtures (generated, not committed): 33 base texts (26 Markdown documents of 2.5 to 36 KB and 7
licence texts). Each has 9 edits: 1%, 5% and 20% of words with a typo, re-wrapped to 60
columns, a new paragraph inserted (10%), one 10% span deleted, 30% new text appended, the middle
40% as an excerpt, and paragraphs shuffled. Positive pairs: an edit and its base (33 per edit).
Negative pairs: an edit or base against every other base (9,504).

Text sketch (3-word shingles. 1-word shingles cannot separate different texts: overlap between
different texts reached Jaccard 0.59 and containment 1.0. With 5-word shingles the 20% typo texts
fell to Jaccard 0.21):

| Method | Typo 1% / 5% | Typo 20% | Re-wrap / reorder | Insert / delete / append | Excerpt 40% | FP |
|---|---|---|---|---|---|---|
| Simhash 64-bit, max 10 bits | 33/33, 23/33 | 4/33 | 33/33, 33/33 | 32/33, 30/33, 18/33 | 0/33 | 0 |
| Minhash 64 | 33/33 each | 27/33 | 33/33 each | 33/33 each | 33/33 (26 as excerpt) | 1 |
| **Minhash 128** | 33/33 each | 30/33 | 33/33 each | 33/33 each | 33/33 (32 as excerpt) | 0 |
| Minhash 256 | 33/33 each | 31/33 | 33/33 each | 33/33 each | 33/33 (33 as excerpt) | 0 |

(Simhash: the closest two different texts were 19 bits apart, the farthest edits 25 bits.)
Highest overlap seen between different texts: Jaccard 0.19, containment 0.59 (minhash 128). Cost: shingles + minhash 128 about 32 ms per MB of text (simhash 22 ms/MB,
minhash 256 64 ms/MB); stored 512 bytes per text (1 KB as hex).

Subtitles: 9 subtitle files of 60 to 400 cues made from the base texts, each with 8 variants:
shifted 2.5 s, WebVTT, SubStation (ASS), re-wrapped onto two lines with italics, 10% of cues with
a typo, a clip (30% to 60%, re-timed from 0), a frame-rate change (25 to 23.976 fps) and pairs of
cues merged. Negative pairs: 576.

| Variant | Cue hashes (offset) | Text sketch |
|---|---|---|
| Shifted / VTT / ASS / re-wrapped | 9/9 same each (offset exact, within 6 ms for ASS centiseconds) | 9/9 |
| 10% typos | 9/9 same (81 to 94% of cues) | 9/9 |
| Clip | 9/9 clip, offset right | 9/9 clip |
| Frame rate 25 to 23.976 | 0/9 with offset only; **9/9** with the straight-line fit | 9/9 |
| Cues merged in pairs | 0/9 (expected limit) | 9/9 |
| FP | 0/576 | 0/576 |

Cost: parse and hash 15 to 22 ms per MB of subtitles; one row per cue (about 60 bytes).

Chunks (FastCDC, BLAKE3 per chunk; share of the edited file's bytes found in unchanged chunks,
weighted by size; ideal is about 90% for insert/delete and 77% for append):

| min / avg / max bytes | Typo 1% | Insert 10% | Delete 10% | Append 30% | Rows per MB | Speed |
|---|---|---|---|---|---|---|
| **256 / 1024 / 4096** | 28% | 72% | 76% | 70% | 928 | 2.5 ms/MB |
| 512 / 2048 / 8192 | 14% | 56% | 61% | 66% | 513 | 1.9 ms/MB |
| 2048 / 8192 / 32768 | 1% | 31% | 32% | 33% | 181 | 1.3 ms/MB |

Insert, delete and append each came out as one changed range per file. Re-wrapping and
reordering reuse almost nothing (expected: every chunk's bytes change); the text sketch covers
those.

End to end (411 text and subtitle files, 4.0 MB, every file matched against all stored ones by
a full scan): 15.6 ms per file, peak memory 12 MB. Rows: text sketch 11%, chunks 12%, cues 13% of
the input size; the database file was 7.6 MB for 4 MB of text (the unique and value indexes
double the row bytes). With the sketch stored as a 516-byte binary blob instead of hex text, the
sketch rows fell to 6% of the input and the database file to 4.2 MB, with the same 2,537
look-alikes.

Decisions:
- **Keep:** minhash 128 over 3-word shingles (`[text]`), same at Jaccard 0.85, close at 0.5,
  excerpt at containment 0.6.
- **Drop:** simhash. It found nothing minhash missed and missed most excerpts and appends.
- **Keep:** chunks for text and subtitle files only, at 256 / 1024 / 4096 (`[chunk]`). They name
  the changed byte ranges for inserts, deletes and appends. Not used on images, audio or video,
  which are compressed and have their own fingerprints.
- **Keep:** subtitle cue hashes (`[subtitle]`) with offset and straight-line rate fit. They give
  the offset of a clip and a re-timed copy. Merged cues are matched by the text sketch only.
- **Decided (pending review):** minhash 128 stays, stored as a binary blob (little-endian u32s:
  shingle count, then the minimums).

## Look-alike index (card 6)

Each look-alike hash is cut into band keys (`hash_bands`). A new file is compared in full only
with stored files that share a key. The comparison itself is unchanged, so the index can only
lose matches, never add them.

Shortlist recall on the fixtures of cards 2 to 5. "Unrelated shortlisted" is the share of pairs
of different files that still get a full comparison.

| Hash | Setting | True matches shortlisted | Unrelated shortlisted |
|---|---|---|---|
| Image dhash + phash | 4 pieces of 16 bits | 357/362 | 0.2% |
| Image dhash + phash | **8 pieces of 8 bits** | **362/362** | 10.8% |
| Image dhash + phash | 16 pieces of 4 bits | 362/362 | 85% |
| Text minhash 128 | 128 bands of 1 | 1449/1449 | 20% |
| Text minhash 128 | **64 bands of 2** | **1448/1449** | 0.5% |
| Text minhash 128 | 32 bands of 4 | 1222/1449 | 0% |

Sequences give many keys per file; a stored file is shortlisted when it shares enough of them:
- Video frame hashes in 4 pieces: unrelated videos shared at most 3 keys, copies and clips 17 to
  291 (except 30% crops, which the full comparison mostly misses anyway). **Min 4 shared keys.**
  8 pieces let unrelated videos share up to 66.
- Audio items, one in 4 kept by value: unrelated songs shared 0 keys, copies and clips 6 to 101.
  **Min 2.** Keeping one in 8 dropped one copy to a single shared key. Indexing only the top 16
  bits let unrelated songs share up to 10.
- Subtitle cue hashes: **min 2 shared cues.**

End to end, with every fixture file recorded in order and the index on vs off:

| Media | Proposals, full scan | Proposals, index | Lost |
|---|---|---|---|
| Images (168) | 362 | 362 | 0 |
| Audio (48) | 168 | 168 | 0 |
| Video (54) | 183 | 183 | 0 |
| Text and subtitles (411) | 2,537 | 2,518 | 19 (0.75%) |

The 19 lost text proposals are all `clip_of` pairs where a short excerpt sits inside a much
longer text, so their word overlap (Jaccard) is too low for a shared band. For example, a
subtitle clip of 30% of the cues against its full source document. `[index] minhash_rows = 1`
keeps them at four times the shortlist. Text matching went from 14.1 to 6.2 ms per file.

Scale (synthetic, uniformly random image hashes, look-up of one real image including its ~7 ms
decode):

| Stored images | Full scan | Index | Database without / with index |
|---|---|---|---|
| 10,000 | 42 ms | 23 ms | - |
| 100,000 | 623 ms | 39 ms | 46.7 MB / 95.1 MB |

The first layout repeated the space name on every key row and made the database 187 MB at
100,000 images. Schema v4 stores a small integer per space instead. Index cost: about 480 bytes
per image (16 key rows) and 20% of the input size for text.

Decisions:
- **Keep:** the index, on by default (`[index]`): images in 8 pieces, text 64 bands of 2,
  video 4 pieces with 4 shared keys, audio one item in 4 with 2 shared, subtitles 2 shared cues.
- **Not indexed:** chunks (they are only diffed against an already matched file) and exact
  hashes (the existing value index finds them).
- **Recovery setting:** `[index] excerpt_recovery` (off by default) indexes every minhash value
  on its own. Measured on the 411 text files: all 2,537 look-alikes found (none lost), but index
  rows rose from 34,770 to 61,074 (21% to 37% of the input size), the database from 5.7 to
  6.8 MB, and matching time from 6.7 to 13.0 ms per file, the same as a full scan, because short
  excerpts share a band with many texts. It is only worth turning on for a library where
  excerpts matter. The band width is part of the index space name, so keys cut differently are
  never mixed; after changing the setting run `larry full-pass --reindex`.
- **Limit:** files recorded before schema v4 have no keys until they are hashed again. Short
  excerpts of long texts may be missed (above).

## Hash sync (card 7)

Sender: 681 fixture files from cards 2 to 5 (168 images, 48 audio, 54 video, 411 text and
subtitle files), larry.db 8.6 MB. Each file was synced in-process to a fresh peer store, 100
files per batch:

| Peer | JSON sent | Time | Receiver db | Dropped kinds |
|---|---|---|---|---|
| Older (no hello: core only) | 0.15 MB | 0.18 s (0.26 ms/file) | 0.4 MB | audio, chunk, perceptual, subtitle, text_sim |
| Lists perceptual + audio | 0.83 MB | 0.21 s | 1.9 MB | chunk, subtitle, text_sim |
| Current (all kinds) | 2.77 MB | 0.41 s (0.61 ms/file) | 5.9 MB | none |

JSON by kind (all kinds): exact 73 KB, audio 156 KB, text_sim 445 KB, perceptual 503 KB (mostly
video frames), chunk 646 KB, subtitle 791 KB. Sending the same files again stored nothing new.

Decisions:
- **Keep:** one JSON record per file with one object per hash; simple and readable. About 4 KB
  per file for all kinds.
- **Later, if sync volume matters:** a packed form for sequences (subtitle cues, chunks, video
  frames), where the repeated keys are most of the bytes. Not worth the extra format now.
- **Open:** received hashes are stored but not yet put into the look-alike index (the receiver
  db above has no index rows); the idle pass (card 8) can add them.

## Idle full-hash pass (card 8)

One 629 MB file with only a partial hash, run through the real pass (`larry full-pass`) on an
8-core box. The file was in the page cache, so the numbers show CPU cost, not disk speed.

| Read cap | Time | Throughput | CPU used | Peak memory |
|---|---|---|---|---|
| none | 0.20 s | 3,078 MB/s | 99% of one core | 8.5 MB |
| 200 MB/s | 3.15 s | 200 MB/s | 10% | 8.3 MB |
| **100 MB/s (default)** | 6.29 s | 100 MB/s | **5%** | 8.5 MB |
| 50 MB/s | 12.6 s | 50 MB/s | 3% | 8.5 MB |
| 25 MB/s | 25.2 s | 25 MB/s | 1% | 8.3 MB |

- **Memory:** the pass adds nothing to the process baseline at the default 1 MiB buffer (8.5 MB
  total, the same as before the run). A 64 KiB buffer was 8% slower uncapped, a 4 MiB buffer
  added 3 MB and was no faster. Default **1 MiB**.
- **Slowing the device:** a CPU-bound task pinned to the same core ran in 2.46 s alone, 2.48 s
  with the pass at 100 MB/s (+1%) and 2.87 s with an uncapped pass (the pass only lasted 0.2 s of
  that run). The cap is what keeps the pass out of the way; at 100 MB/s a 1 TB library takes
  about 2.8 hours of mostly idle time.
- **Idle detection overhead:** one `getloadavg` call 7.5 us, the battery check 1.6 us, both
  9.1 us. The pass asks before each file and every 64 MB of one, so at 100 MB/s that is about
  one ask per 0.6 s: 0.001% of a core. Both signals are free of side effects and need no
  background thread.
- **Limit:** the load average is a one-minute average, so a sudden burst of work is noticed
  after a few seconds to a minute. The read cap bounds the harm in between. Battery state is
  read on Linux only; where a signal is missing the pass treats the device as not busy.
- **Limit:** an interrupted file restarts from its beginning next run (smallest files first, so
  most get done); a file bigger than what fits between busy periods may wait.

Index backfill (same run): 411 text files recorded without index keys got them in 1.5 s total
(3.7 ms per file, 34,770 key rows, identical to the keys made at record time), and a new file
then found its look-alikes through them. Files received from a peer get their keys on arrival.

Decisions:
- **Keep:** the pass as built: idle only, 100 MB/s cap, 1 MiB buffer, smallest first, skip files
  that moved or changed.
- **Dropped:** nothing built then removed. Not added: a background thread (a command that a
  schedule or a login hook can start is enough), threaded hashing (blake3 runs at 3 GB/s on one
  core, far above the cap).

## Larry to Daniel sync (`larry sync`)

The same 681 fixture files (17,265 hashes: images, audio, video, text, subtitles, chunks; Larry's
store 8.6 MB) sent to a real Daniel over a Unix socket (release build, Daniel in a thread of the
same process).

| Peer | Files | JSON sent | Time | ms/file | Daniel storage |
|---|---|---|---|---|---|
| Current Daniel (all kinds) | 681 | 2.79 MB | 0.53 s | 0.78 | 3.7 MB (empty catalog 0.44 MB) |
| Older Daniel (no hello; core only) | 681 | 0.17 MB | 0.31 s | 0.46 | 0.8 MB |

- **Accuracy:** the receiver held every file and every hash that was sent (681 files, 17,265
  hashes; 681 for the older peer). The older peer lost only the five optional kinds, and the
  report named them (`audio`, `chunk`, `perceptual`, `subtitle`, `text_sim`).
- **Repeats:** the second run found nothing pending (sent 0 in 1.7 ms). A full resend
  (`--all`) took 0.48 s and left the same 681 files and 17,265 hashes: no duplicates.
- **Memory:** peak 23.6 MB for sender and receiver together, against 16.7 MB for Larry's own
  catalog work before the sync. Records are built one batch at a time (1 MiB by default).
- **Storage:** Daniel's tables cost 3.3 MB for 17,265 hashes (about 190 bytes per hash with the
  value indexes), less than half of Larry's own store because Larry's look-alike index is not
  sent: a peer rebuilds its own if it wants one.
- **Dropped as dead weight:** nothing built then removed. Not added: compression (a local
  socket, and the text sketches are already binary), per-hash change tracking (a file's whole
  record is resent when anything about it changes; records are small).
- **Limit:** a file's record is one request item, so a single record has to fit Daniel's frame
  limit (16 MiB); the biggest here is a few KB. Bigger ones are skipped and named.
- **Limit:** Larry's synced marker is per target name, so a rebuilt Daniel catalog needs
  `larry sync --all` once.

