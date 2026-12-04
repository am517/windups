# Tom's vector search options

**Recommendation:** do not pick a third-party vector library yet. The exact
packed flat scan now lives in `windups::vectors` and is used by both Tom and
Daniel: vectors for one model and version are loaded once, unit-normalized,
and searched with a portable (LLVM-vectorized) dot product. A sign-bit
binary prefilter was built and measured, then dropped: it is fast, but
recall@10 is too low for meaning search. The first later library, if one is
needed, is still sqlite-vec. Skip Faiss, LanceDB, and instant-distance.

## Do we still need to pick a library?

No. The bake-off is about which *embedding model* to use, not which *index*.
Search already works:

- Vectors are little-endian f32 blobs in the shared `embeddings` table, keyed
  by model id and version. A search never mixes models or versions, so it only
  scans one space.
- `windups::vectors::search` and Daniel's chunk search use that same packed
  matrix. A search packs the rows for one model and version once and reuses
  them until the database changes.
- The schema comment already says sqlite-vec can index the same blobs later
  without a schema change.

Tom still embeds through llama.cpp (the bake-off plus an `Embedder` trait). He
does not need an approximate index to start storing and searching vectors.

## How big will the data be?

This is a personal media library, including phones and other small devices.
Planned vectorizing (still proposed) stores passages, segments, and summaries,
plus descriptions and maybe image embeddings for photos and video frames.
Search is always one model and version at a time.

A mid-size library (tens of thousands of photos, a few hundred films or
recordings with subtitle windows, notes, and a modest book collection) lands
around **50,000–200,000** vectors. A large one (every photo, every subtitle
window, a big book set) can approach **500,000–1,000,000**. More than that is
unlikely for one person's library.

Raw storage (vectors only, no graph or SQLite overhead):

| Count | 384-d f32 | 1024-d f32 | 1024-d int8 | 1024-d binary |
| ----: | --------: | ---------: | ----------: | ------------: |
| 10k   | 15 MiB    | 39 MiB     | 10 MiB      | 1.3 MiB       |
| 100k  | 147 MiB   | 391 MiB    | 98 MiB      | 13 MiB        |
| 1M    | 1.4 GiB   | 3.8 GiB    | 977 MiB     | 128 MiB       |

384-d is the older small-model size (for example all-MiniLM / bge-small). The
proposed bake-off models are mostly 768-d or 1024-d. f32 at a million 1024-d
vectors is too big to hold in RAM on a phone; int8 is tight; binary is
comfortable. A normal computer is fine through 100k f32, and can hold 1M int8.

## What Tom builds now

The packed index lives in `windups/src/vectors/` (`packed.rs`, `dot.rs`).
Tom and Daniel both call it; Daniel does not depend on the Tom crate.
Settings live in `[search]` in `tom.toml`:

- `top_k` (default 10)
- `normalize` (default true): unit-normalize on load so a search is a dot
- `cache` (default true): reuse the packed matrix on the next query

The catalog blobs are not changed. A memory-mapped cache file was skipped: it
needs a file format and a crate or unsafe mmap, and the in-memory matrix is
enough through a mid-size library. Run the bench with
`tom bench-search [--count N] [--dim D] [--queries Q] [--k K] [-j]`.

## Local benchmark

A short exact-search bench was run on 2026-12-04, on an 8-core x86_64 Xeon
with AVX2, in release Rust. Vectors were random unit vectors. Each number is
the median time for one top-10 query. This is a server-class CPU; a phone is
likely a few times slower.

Meanings:

- **cosine** is the current formula (dot and both norms, every comparison).
- **dot** is the same scan with precomputed (unit) vectors, scalar loop.
- **avx2** is that dot with an explicit AVX2 kernel.
- **int8** and **binary** are scalar int8 dots and u64 Hamming. The int8
  path was *not* SIMD, so those times are conservative.
- **blob-decode** decodes a fresh f32 blob for every row, like today's
  SQLite path, without the SQL itself.

| Count | Dim | cosine | dot | avx2 | int8 | binary | blob-decode |
| ----: | --: | -----: | --: | ---: | ---: | -----: | ----------: |
| 10k   | 384 | 1.9 ms | 1.6 ms | 0.7 ms | 0.7 ms | 0.06 ms | 4.0 ms |
| 10k   | 768 | 3.9 ms | 3.6 ms | 1.4 ms | 1.3 ms | 0.09 ms | 8.0 ms |
| 10k   | 1024 | 5.2 ms | 4.9 ms | 1.8 ms | 1.8 ms | 0.12 ms | 10.8 ms |
| 100k  | 384 | 27 ms | 16 ms | 5.5 ms | 6.7 ms | 0.6 ms | 42 ms |
| 100k  | 768 | 62 ms | 56 ms | 26 ms | 13 ms | 0.9 ms | 94 ms |
| 100k  | 1024 | 78 ms | 69 ms | 34 ms | 18 ms | 1.2 ms | 123 ms |
| 1M    | 384 | 307 ms | 272 ms | 155 ms | 84 ms | 6.1 ms | — |
| 1M    | 768 | 644 ms | 554 ms | 311 ms | 177 ms | 11 ms | — |
| 1M    | 1024 | 922 ms | 809 ms | 467 ms | 241 ms | 15 ms | — |

Reading that:

- 10k is instant even with the current blob-decoding path.
- 100k is fine on a computer once the matrix is already in memory (tens of
  milliseconds). The older per-query blob decode (~0.12 s at 1024-d) was the
  slow path, not the lack of an ANN library; Tom and Daniel now share the
  packed scan.
- 1M f32 exact search is too slow to feel instant (~0.5 s with AVX2 at
  1024-d, worse on a phone). A sign-bit prefilter looks fast in isolation,
  but see below: it was measured and dropped. An approximate index or a
  better-quantized scan is only needed if a real library still misses the
  budget.

### Before and after, in Tom

The same machine, later on 2026-12-04, running a release `tom bench-search`
(five queries, top-10, median). **Before** is an in-memory cosine over the
unpacked rows (the older scan, without SQLite blob decoding). **After** is the
packed unit-vector index, already loaded. Rankings agreed in every run.

| Count | Dim | Before | After | Load |
| ----: | --: | -----: | ----: | ---: |
| 10k   | 384 | 3.82 ms | 1.22 ms | 20 ms |
| 10k   | 768 | 6.62 ms | 2.39 ms | 39 ms |
| 10k   | 1024 | 8.73 ms | 2.96 ms | 44 ms |
| 100k  | 384 | 61.3 ms | 29.4 ms | 177 ms |
| 100k  | 768 | 103 ms | 56.0 ms | 428 ms |
| 100k  | 1024 | 132 ms | 71.9 ms | 530 ms |
| 1M    | 384 | 754 ms | 356 ms | 3.0 s |
| 1M    | 768 | 1.33 s | 665 ms | 5.0 s |
| 1M    | 1024 | 1.46 s | 769 ms | 5.4 s |

The packed path is about two times faster than the older in-memory cosine
once loaded. It is still slower than the earlier explicit-AVX2 prototype,
because the shipped kernel stays portable. 100k is interactive on a computer.
1M f32 is still not instant.

### Binary prefilter (built, measured, dropped)

A sign-bit Hamming shortlist plus an exact f32 rescore of N = 20 × k was
built behind `prefilter = "binary"`. On 2026-12-04, a release `tom
bench-search` (ten queries, k=10, 1024-d, 8-core x86_64) compared it to the
exact packed scan. "Clustered" uses 64 centroids with 0.15 noise, then
unit-normalizes.

| Count | Sample | Exact packed | Binary | Recall@10 |
| ----: | ------ | -----------: | -----: | --------: |
| 100k  | random | 71.8 ms | 1.56 ms | 0.600 |
| 100k  | clustered | 71.2 ms | 1.54 ms | 0.650 |
| 1M    | random | 732 ms | 27.5 ms | 0.400 |
| 1M    | clustered | 683 ms | 39.5 ms | 0.540 |

Raising the shortlist to 80× and 200× on 100k clustered improved recall to
0.890 and 0.950, still missing true top-10 hits, for only a small extra
cost. Speed is real (~25–45×), but meaning search has to retrieve the right
passage. Missing a third to half of the exact top-10 at the default
shortlist is not acceptable, and even a 200× shortlist is not safe enough
to leave in the tree as a switch someone might turn on. The prefilter was
removed. If a later library is large and slow on a phone, try a method
measured on real embeddings (for example int8, or binary codes from a model
trained for them), not this raw sign-bit pass.

## Options

None of the libraries below are Chinese, and none phone home if you only use
them as a local library. LanceDB also has optional cloud and embedding-provider
features; those must stay off. If a later suggestion is a Chinese project
(for example Milvus / Zilliz), it is allowed only when using it gives no money
or support to China and it does not phone home.

### 1. Flat scan (what Tom has now), with a portable packed dot

- **Memory:** the table above. Tom keeps one in-memory packed matrix per
  model and version (when `[search] cache` is on).
- **Disk:** the existing SQLite blobs are unchanged. A memory-mapped sidecar
  is a later step if a device cannot hold the matrix.
- **Speed:** as in the `tom bench-search` table. Exact results. Rebuilding
  the index after a new vector is an append-and-rebuild of that model
  version's matrix (the cache can be invalidated).
- **Build size:** a few hundred lines in `windups::vectors`; no new dependency.
- **C/C++:** none.
- **Maintenance:** we own it. Tests check that rankings match a cosine scan
  and that a second load reuses the matrix.
- **License:** our own (project license).
- **Phone-home / China:** none.
- **Fit:** this is the right default. It matches "as few dependencies as
  necessary" and "the simplest thing that works."

### 2. sqlite-vec

C SQLite extension (Alex Garcia). MIT / Apache-2.0. Pre-v1, so APIs may still
change. No network, no extra deps. Stores float, int8, or binary vectors and
does exact KNN, reading chunk-by-chunk from disk so it need not hold the whole
matrix in RAM. Published numbers (M1 mini, 1M × 128-d, exact): about 17–35 ms
in-process; time grows with dimension, so 1024-d will be slower, in the same
band as a careful flat scan plus I/O. Small C add-on (tens to low hundreds of
KB). rusqlite can load it. This is the upgrade already anticipated in
`embeddings` and `windups::vectors`. Good when the set no longer fits
comfortably in RAM, or when a SQL-side KNN is convenient. Not an ANN index
(no HNSW), so 1M × 1024-d f32 will still be a full scan.

### 3. usearch

Apache-2.0, Unum. C++ engine with a Rust crate (`cxx`). HNSW plus exact and
quantized types (int8, binary, and others), memory or disk. Fast and well
maintained. The crate adds a C++ build and a larger binary. Recent releases
ask for a very new Rust and a C++23 toolchain, which is a poor match for
phones and for a modest toolchain. No phone-home in the library. A reasonable
ANN if a measured need appears *and* the toolchain constraint is acceptable;
not worth taking now.

### 4. hnsw_rs

MIT / Apache-2.0. Pure Rust HNSW, still maintained (0.3.x in 2026). No C/C++.
In-memory (can be serialized to disk). Approximate: recall is high but not
exact. Memory is the vectors plus a graph (on the order of 100–300 bytes extra
per vector at typical settings; about 100–300 MiB on top of the vectors at
1M). Fast queries once built; inserts are incremental but slower than an
append. Small-to-moderate Rust add-on. Better ANN plan-B than usearch today,
because it stays in Rust and builds on an ordinary toolchain.

### 5. instant-distance

MIT / Apache-2.0. Pure Rust HNSW. The repository is archived and the crate
was last published in 2023. Do not pick it.

### 6. LanceDB

Apache-2.0 embedded crate (LanceDB, US). Disk-native, fine at millions of
rows, but it pulls a large Arrow / DataFusion / Lance stack, needs a new
Rust, and compiles and ships a much bigger binary. Optional features talk to
cloud or embedding APIs; those must not be enabled. Far more machinery than a
personal library needs.

### 7. arroy

MIT, plus LMDB (OpenLDAP license). From Meilisearch. Memory-mapped, low RAM,
on-disk trees in the Annoy style. Approximate. Linking LMDB is a C
dependency. **You cannot add items after the tree is built**; a growing photo
or notes library would need regular rebuilds. That makes it a poor fit here.

### 8. Faiss (and faiss-rs)

Faiss is MIT (Meta), C++ with BLAS, and is the usual choice for huge
collections. The Rust bindings (MIT / Apache-2.0) need a matching Faiss build
or a heavy static compile, and they are version-sensitive. Large binary, hard
to ship on phones, more than this scale needs. No phone-home in the library
itself. Skip it.

## Recommendation

Stay with the exact flat scan. The packed matrix, unit vectors (or
precomputed norms if `normalize` is off), and portable dot product now live
in `windups::vectors`, and both Tom and Daniel use them. The sign-bit
binary prefilter was tried and dropped (recall@10 too low; numbers above).

A memory-mapped cache file is worth it only if the in-memory matrix does not
fit. If a real library later misses an interactive budget on a phone,
measure a better-quantized scan or an ANN on real embeddings before adding
one.

Revisit sqlite-vec when the set no longer fits in memory or a SQL-side scan
is clearly simpler. Revisit hnsw_rs (or usearch, if the toolchain allows) only
after those steps still miss the budget at a measured size. Do not take
Faiss, LanceDB, or instant-distance.
