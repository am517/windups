# Larry — the hashing windup

Exact hash (BLAKE3; `b3p:` partial first, `b3:` full later as resources permit) and a placeholder
look-alike fingerprint behind the `Fingerprinter` trait. Daniel calls `larry::describe` when storing an
entry. Look-alike matches only open proposals. See `../windups/WINDUPS.md`.

```zsh
larry hash <video.mkv>            # partial hash (b3p:), a strong hint
larry hash --full -j <video.mkv>  # the whole file (b3:), proof of identical bytes
larry hash --store <video.mkv>    # also record it in larry.db
larry hash --lookalike <image.jpg> # image look-alike hashes (dhash, phash); propose similar images
larry hash --lookalike <video.mkv> # video frame-hash sequence (1 frame/s, needs ffmpeg); propose same, clip or close
larry hash --lookalike <song.mp3>  # audio fingerprint (Chromaprint); propose same, clip or close
larry -h [-j]
```

`hash` only reads unless `--store` or `--lookalike` is given; `--dry-run` never writes. Larry records in his own `larry.db` first. A look-alike match only opens a proposal (`possible_same`, `clip_of` with an offset, or `near_dup`), never a merge. Video look-alikes use a local ffmpeg when it is installed; without it they are skipped. Benchmarks: `docs/larry_benchmarks.md`.

- `larry list [-j]`: read-only. Stored files with the hash kinds each has, then open proposals (`kind`, `pair`, `score`, `offset`). The proposals table has no closed state, so every stored proposal is listed as open. larry.db is opened read-only and never created or migrated. `-j` prints the same as JSON.
