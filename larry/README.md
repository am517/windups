# Larry — the hashing windup

Exact hash (BLAKE3; `b3p:` partial first, `b3:` full later as resources permit) and a placeholder
look-alike fingerprint behind the `Fingerprinter` trait. Daniel calls `larry::describe` when storing an
entry. Look-alike matches only open proposals. See `../windups/WINDUPS.md`.

```zsh
larry hash <video.mkv>            # partial hash (b3p:), a strong hint
larry hash --full -j <video.mkv>  # the whole file (b3:), proof of identical bytes
larry hash --store <video.mkv>    # also record it in larry.db
larry hash --lookalike <image.jpg> # image look-alike hashes (dhash, phash); propose similar images
larry -h [-j]
```

`hash` only reads unless `--store` or `--lookalike` is given; `--dry-run` never writes. Larry records in his own `larry.db` first. A look-alike match only opens a `possible_same` proposal, never a merge. Benchmarks: `docs/larry_benchmarks.md`.
