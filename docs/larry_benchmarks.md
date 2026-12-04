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
  hash pass; heavy crops need local features. Both are later work.
- Tile grids (crop-resistant idea) did worse than plain dhash on crops here (small tiles lose
  structure, and matching any tile to any tile raises noise). **Dropped.**

Decisions:
- **Keep:** dhash and phash, combined with AND; defaults `dhash = 20`, `phash = 24`
  (`[image.distance]`).
- **Keep available, off by default:** ahash (good on moderate crops, poor on letterbox).
- **Dropped:** blockhash (weakest on core copies and greyscale); tile grids.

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
