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
    "schema": 16,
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
