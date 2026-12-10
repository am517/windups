# Windups roster

Drafted Nov 20, 2026 by Grok Bot. Every name and role is taken from the repo's name registry (`windups/NAMES.md` and each `PROFILE.toml`, `main` @ bd74f45), the handoffs, and the owner's notes. No role is invented. The grouping into categories is my proposal, open to adjustment. Build position is from NAMES.md (— means outside the numbered sequence).

## Core / infrastructure (the critical windups named in the coding guidelines)
| Name | Role | Personality | Status | Pos. |
|---|---|---|---|---|
| Flora | The only windup that talks to humans when windups work as a swarm; receptionist. The windup tells Flora, and Flora tells the user. She installs other windups and introduces them. | Kindness | stub | 18 |
| Oliver | Matchmaker: breaks requests down and decides which windups team up; tells windups where the database and LLM windups are; asks Ben to fetch a missing windup; revokes compromised keys and runs the 90-day key rotation (identity_and_security.md) | Friendly | stub | 17 |
| Margaret | Directory of windups and their capabilities | Matchmaker | stub | 16 |
| Daniel | Record keeper: owns the shared catalog (media.db), its schema and all writes to it | Meticulous | active | 2 |
| Walter | Auditor and queue runner (walter run drains Daniel's ready tasks): reads every windup's DB read-only and sends windups back to fix gaps, unsynced records and stale backups | Data Fiend | active | 11 |
| Sammy | Shared LLM thinking service: critical thinking, talking with other windups, answering a person's direct requests | Smart | stub | 12 |
| George | Backup windup: receives each windup's checked snapshots and is in charge of organizing and caring for backups, stored outside the windup folders | TBD | not created | TBD |

## Core support (infrastructure, not in the guidelines list)
| Name | Role | Personality | Status | Pos. |
|---|---|---|---|---|
| Ben | Rebuilds windups for new platforms (cross-compile, package); fetches and installs a windup when Oliver asks | Handy | stub | — |
| John | Device group: pair, list and remove devices, keys, trust checks | Guarded | stub | 10 |
| Rover | Refines other windups within their profiles; proposes and tests, never applies unreviewed | Restless | stub | — |
| Beth | Trains LoRAs from each windup's training phrases and parameters (later) | Empathetic | stub | — |

## Media
| Name | Role | Personality | Status | Pos. |
|---|---|---|---|---|
| Jack | Gets metadata (facts only) for a media file; keeps it in jack.db and syncs to Daniel | Curiosity | active | 1 |
| Lauren | Writes tags and embeds art from the database; gets Jack's file-editing code later | Artistic | active | 3 |
| Suzan | Intake: watches folders and registers new files with Daniel | Persistent | active | 4 |
| Mary | Short summaries of entries; runs before Tom, never blocks Larry | Articulate | stub | 5 |
| Kate | Image conversion: JPEG to embed, JPEG XL to archive | Utilitarian | stub | 6 |
| Tom | Vectors/embeddings for meaning search | Analytical | stub | 7 |
| Larry | Hashing: exact BLAKE3 plus a perceptual fingerprint | Exacting | active (library) | 8 |
| Julie | Verifies entries against evidence; calls Sammy for judgment | Skeptical | stub | 9 |
| Ruth | APA 7 work reference and work key | Academic | active (library) | — |
| Steve | Searches the database (genres, people, dates, full text, meaning) | Eager | stub | 13 |
| Sally | Owns file management: rules-based sorting, fallback, undo | Orderly | active | 14 |
| Tammy | Retired 2026-12-09: no workflow windup; Daniel's tasks and Walter route the work | Media Buff | retired | — |
| George | Backups: owns backups and checked snapshots, outside the windup folders (#28, unmerged) | Wily | proposed | — |
| Charles | Downloads material on demand, only with an outstanding warrant; Daniel ingests first (PROPOSED, `docs/charles_spec.md`) | TBD | proposed | — |
| Olivia | Timestamped subtitles by speech-to-text when missing (`docs/olivia_spec.md`) | Perky | stub | — |

## Counts and TBDs
- 23 windups in the NAMES.md Registry, plus 2 under "Proposed names" (George, named Nov 20, personality Wily; Charles, Nov 27) = 25.
- TBD: George's build position (personality Wily, Nov 27). Categories are a proposal; Steve, Ruth and Tammy could arguably be "data" rather than "media".
- Not windups: Sampy/Dory (a display model). Unnamed ideas (a refusal monitor, a profile-managing windup) stay out until they are named (NAMES.md).
- All personalities: set Nov 10, "work in progress" (the owner may switch to Inside Out-style emotion names).
