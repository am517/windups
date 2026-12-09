# Sync handshake

Each windup is loosely coupled to the others. A sender can count on a required core of information, but it does not assume how the receiver is set up. They learn what the other supports when they connect.

## Request

On connect, before any records, the sender may send:

```json
{"v":1,"op":"hello"}
```

## Reply

A receiver that knows `hello` answers with its protocol version, its catalog schema version, the fields it supports, and the reason codes it knows:

```json
{
  "v": 1,
  "hello": {
    "protocol": 1,
    "schema": 18,
    "fields": ["handoff.file", "handoff.entry", "handoff.from", "entry.title", "entry.*"],
    "reasons": ["no_match", "year_mismatch", "other"]
  }
}
```

`entry.*` and `handoff.*` mean the receiver keeps any key in that object (unknown entry keys stay in the stored raw JSON).

## Older peer

An older receiver does not know `hello`. It answers with an error such as `unsupported request` or `bad request`. That is not a sync failure. The sender treats the peer as older and sends only the required core.

## What is sent

Required core, always sent:

- top-level `file`, `entry`, `from`
- entry `kind`, `title`, `year`, `lifecycle`, `resolution`

Optional fields (for example `candidates`, `conflicts`, `caller`, `unresolved_reason`) are sent only when the peer lists them or lists the matching wildcard. The sender drops the others and notes which ones in the sync report (`dropped optional fields: …`).

## Unknown reasons and fields

The receiver never refuses a record because a field or a reason code is unknown.

- An unknown reason is stored as the catalog bucket `other`.
- The sender's exact text is kept in `unresolved.raw_reason` (schema v16).
- An unknown field is kept in the stored raw JSON.
- A record is refused only when required core data is missing or invalid (invalid JSON, or no file).

The sender's own reason vocabulary and the receiver's catalog list do not have to match for sync to succeed.

A timeout or a dropped connection during `hello` is not treated as an older peer. The sender reports the target as unreachable and does not sync. If the connection drops, the sender reconnects once and repeats that request. Daniel stores records with upserts, so a repeated request does not duplicate a record. If the retry also fails, the records stay unsynced for the next `jack sync`.

## Larry's hashes to Daniel (`larry sync`)

Larry sends the hashes it holds to Daniel over the same socket, hello first. Nothing else about the handshake changes; the records are different.

A Larry record has `"type":"larry.hashes"` (a handoff has none), the file's `path`, `size`, `mtime` and `kind`, and its hashes:

```json
{"v":1,"type":"larry.hashes",
 "file":{"path":"/media/a.jpg","size":104857,"mtime":1733700000,"kind":"image"},
 "hashes":[{"kind":"exact","algo":"blake3","value":"b3:…"},
           {"kind":"perceptual","algo":"dhash","value":"00ff00ff00ff00ff"},
           {"kind":"text_sim","algo":"minhash128","value":"…","blob_hex":"…"}]}
```

Daniel's hello lists `file.path`, `file.size`, `file.mtime`, `file.kind`, one `hash.<kind>` for every kind Larry has (`exact`, `exact_partial`, `perceptual`, `audio`, `subtitle`, `text_sim`, `chunk`) and `hash.*`. Larry's rules:

- **Core, always sent:** the file's `path` and its `exact` and `exact_partial` hashes. A peer that does not answer hello (older, or one that does not know the request) gets only these, and the sync report names the kinds left out.
- **Optional, only when listed:** every other hash kind, when the peer lists `hash.<kind>` or `hash.*`. Unknown `file.*` keys and hash keys Larry does not know are kept when it receives, and dropped when it sends to a peer that does not list them.
- **Unreachable:** a timeout or a missing socket is reported as unreachable. Nothing is marked sent and the next `larry sync` tries those files again.

Daniel's rules, as for handoffs: a kind or a field it does not know is **stored, never refused**. Kinds are kept under the sender's own name in `larry_hashes.kind`, and unknown fields as JSON in `larry_files.extras` (schema v17). A record is refused only for invalid JSON or a missing `file.path`. Sending the same path again replaces that file's hashes, so a retry or a resend (`larry sync --all`) never duplicates.

Larry remembers what each target acknowledged in its `synced` table (path plus the newest hash), so `larry sync` sends only files that are new or changed. Requests are cut by `[sync] batch_files` and `[sync] batch_bytes`; one record bigger than `[sync] max_record_bytes` (Daniel's frame limit) is skipped and named in the report. Costs: `docs/larry_benchmarks.md`.

## Catalog rebuilt (`larry sync --all` stays manual)

A rebuilt Daniel catalog (media.db deleted and made again) has lost Larry's hashes, while Larry still records them as sent. Daniel reports this in two places, and never asks Larry himself:

- **`daniel status`** adds the line `no Larry hashes yet: run larry sync --all` when Daniel holds no Larry hashes (`larry_files` is empty). Daniel cannot tell a new catalog from a rebuilt one, so he uses this wording; only Larry, who remembers earlier catalog ids, says `catalog rebuilt`. The JSON form adds `"catalog_rebuilt": true` and `"hint"`. Status stays read-only.
- **The hello reply** may carry two optional fields inside `hello`:
  - `catalog_id`: an id fixed when the catalog was created (schema v18, kept in `windup_state`). A rebuilt catalog gets a new id.
  - `catalog_rebuilt`: `true` when Daniel holds no Larry hashes.

```json
{"v":1,"hello":{"protocol":1,"schema":18,"fields":["…"],"reasons":["…"],"catalog_id":"3f9a…","catalog_rebuilt":true}}
```

Larry remembers the catalog id he last synced to (his `peer_catalog` table, schema v7). He prints `   catalog rebuilt: run larry sync --all` in the `larry sync` report when the id differs from the remembered one, and `   no Larry hashes yet: run larry sync --all` when Daniel says he holds no Larry hashes but Larry has no earlier id for him. The remembered id is updated after a first sync, or after a `larry sync --all` that finished, so the hint stays until the resend is done. The opt-in background job (`full-pass --then-sync`) asks hello even when nothing is pending, so it prints the hint too.

A `larry sync --all` that the peer acknowledges in full prints `   full resend finished: daniel holds all N file(s) again`; Daniel's stored hashes (path, kind, algo, value) then match Larry's exactly (tested in `daniel/tests/larry_sync.rs`). Nothing resends on its own: a plain `larry sync` and the background job only print the hint. FUTURE: Daniel asks Larry to resend without a person running it.

Older peers are safe: a hello without these fields never makes Larry hint, and a sender that does not know the fields ignores them (unknown JSON keys are skipped).

