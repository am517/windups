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

`hash` only reads unless `--store` or `--lookalike` is given; `--dry-run` never writes. Larry records in his own `larry.db` first. A look-alike match only opens a proposal (`possible_same`, `clip_of` with an offset, or `near_dup`), never a merge. Video look-alikes use a local ffmpeg when it is installed; without it they are skipped. Left-right mirrored copies of images and videos are found too (`[image] mirror`, `[video] mirror`; the mirror is hashed when a file is recorded, nothing extra is stored). A video whose picture never changes (`[video] still_max_distance`, `still_min_frames`) is handled as audio with cover art: its audio is matched by the audio fingerprint, its picture is hashed once as an image and compared with stored images, and no frame sequence or frame offset is kept. Benchmarks: `docs/larry_benchmarks.md`.

- `larry list [-j]`: read-only. Stored files with the hash kinds each has, then open proposals (`kind`, `pair`, `score`, `offset`). The proposals table has no closed state, so every stored proposal is listed as open. larry.db is opened read-only and never created or migrated. `-j` prints the same as JSON.

- `larry sync [--all] [--dry-run]`: sends the hashes Larry holds to Daniel over his socket (`daniel serve`), after asking what Daniel takes (`docs/sync_handshake.md`). Only files that are new or changed since Daniel last acknowledged them are sent; `--all` sends everything again (harmless, Daniel replaces by path). If Daniel is not running, nothing is lost and the next run sends it. Settings are in `[sync]` (set `target = "none"` to turn it off). Nothing leaves the device but this local socket.

- `larry full-pass [--force] [--reindex] [--max N] [--then-sync] [--dry-run]`: when the device is idle (low load, not on battery), gives files that only have a partial hash a whole-file hash (read at most `[full_pass] max_mb_per_sec`, default 100), and gives index keys to files that have none. It stops at once when the device is busy and picks up next time. `--force` skips the idle check; `--reindex` rebuilds every index key (after changing `[index] excerpt_recovery`). `--then-sync` then runs `larry sync` if the pass finished while the device was still idle.

### Run the full pass and the sync in the background (macOS, opt in)

Larry never installs anything. `launchd/com.windups.larry.fullpass.plist` runs `larry full-pass --then-sync` at login and every hour: the full pass, then `larry sync` to Daniel. Both are skipped when the device is busy, and the sync is also skipped quietly (exit 0, no output) when nothing is new or Daniel is not running. The path inside is the Homebrew one for Apple silicon (`/opt/homebrew/bin/larry`); on an Intel Mac change it to `/usr/local/bin/larry` first.

```zsh
# opt in (from the repository root)
cp larry/launchd/com.windups.larry.fullpass.plist ~/Library/LaunchAgents/ && launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.windups.larry.fullpass.plist
# opt out
launchctl bootout gui/$(id -u)/com.windups.larry.fullpass && rm ~/Library/LaunchAgents/com.windups.larry.fullpass.plist
```
