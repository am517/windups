# Jack — functional spec
Jack is the metadata windup.

## 1. Purpose
- Name: Jack
- Personality: Curiosity
- Function: Given a media file or folder, he finds out exactly what each file is from user input (flags), the file's own facts, and free online sources. He replaces the lookup half of iVI4 Pro.
- Workspace: He keeps everything in `jack.db`, and syncs records to Daniel.
- Constraints:
 - Jack returns facts only
 - Jack only gets metadata
 - He doesn't second-guess it or act on it
 - He uses global functions like saving to his own DB and answering requests.
 - He distinguishes facts (title, year, ids, cast) from truths (subjective text such as summaries)
 - Jack syncs facts with Daniel
 - Jack records truths for future reference but doesn't sync them outside his personal database

## 2. Identification rules
- Search context
 - The user can provide flags such as `--name` and `--year`
 - The file's embedded tags (i.e., id, name, date, etc.) count as user input and can be used to "fill in" the flags using the file's metadata.
 - Id flags can take a URL or an id and intelligently use either
- Fact
 - Saved in jack.db and synced with Daniel
 - Must be agreed upon by all sources
 - Flags such as `--name` and `--year` only filter the results but do not determine facts on their own.
 - An id flag (`--tmdb`, `--thetvdb`/`--tvdb`, `--imdb`, `--wikidata`, `--wikipedia`, `--tvmaze`, `--itunes`) anchors identity; Jack still looks the work up on the other sources to fill in ids and facts.
 - Id kinds: when a source keeps movies and TV under separate lookups (TMDB `/movie` and `/tv`; TheTVDB `/movies` and `/series`), the source lists them in its definition (`Provider::id_kinds`). Jack tries a user-supplied id under each kind before treating it as a failure. The order is: a forced `--type` alone; otherwise the hinted kind first (a season or episode means TV); otherwise the source's own order (TheTVDB: series, then movies; TMDB: movie, then TV). He moves on only on a 404. When every kind is a 404, he reports it clearly (`id_not_found`) and does not fall back to a title search on any source.
 - `--year` from the user: a found record more than `[matching] user_year_tolerance` years away (default 1; 0 = exact) is a different work, and the file stays unresolved (`year_mismatch`). Search lists are only candidates; a wrong year there is dropped, not counted as dissent.
 - Decided (Nov 27): the `--year` tolerance is ±1 (`user_year_tolerance = 1`). The id-kind order is: a forced `--type` alone, then the hinted kind, then the source's own order (TheTVDB series then movies; TMDB movie then TV). When the same number is a record of more than one kind and the first is the wrong work, the answer is `--type movie` or `--type tv`.
 - Evidence ranking (Nov 27): ids the user gives > sources found from those ids > the file's embedded tags. With a user id, the file's tags fill nothing: they don't pick the jack.db record or a lookup, and they are never looked up. Tags that disagree with every found source holding the same field are reported as "file tags look wrong", and are not used or counted as a source. Without a user id, embedded ids still count, as the only ids there are, unless the filename contradicts them (see below). An earlier jack.db record is reused with a user id only if it settled and carries that id; otherwise Jack looks the file up again.
- **DECIDED (2026-12-03):** If the filename names a different title from the file's embedded tags (similarity under `[matching] fuzzy_threshold`; a generic stem such as "video" does not count), those tags look wrong: they do not seed the search or the scores, they are not counted as a source, and an earlier jack.db record built from them is not reused. After a user pick, or when the IDs of the chosen work agree, the pick and those ids beat the file's year and date; the earliest-year rule still applies.
 - Consensus: a match is accepted when at least `[matching] min_confirming` found sources (default 1) confirm it and no found source dissents, i.e. names a different work (`sources_disagree`). Sources that found nothing don't count either way. This holds with a user id too.
 - Jack never writes to a media file. Writing tags is Lauren's job. She may write only an entry Jack marked resolved, never one that is `unresolved` or needs judgment. To repair a file an older build tagged wrongly, see [repair_wrong_tags.md](repair_wrong_tags.md).
- Truth
 - Can vary between sources (summaries, images, etc.)
 - Saved in jack.db but not synced with Daniel
- Process
 - Check `jack.db` and file metadata first
 - Use free sources only, as defined in [coding_guidelines.md §3](coding_guidelines.md#3-language-dependencies-performance). Tools like yt-dlp and exiftool reading a site's or file's own metadata are allowed; Jack doesn't write his own scrapers.
 - Uses fuzzy matching to sort results by similarity, considering available context from metadata and user flags
 - Fuzzy matching threshold goes in config
 - Every decision records its score
 - Use a well-made crate for fuzzy matching (strsim)
 - Use traditional algorithmic decision-making processes to determine the correct result, even if Sammy is available
 - If using Sammy, provide her with the algorithmic analysis
- Result evaluation
 - Act like an experienced adult: deduce, don't assume, don't give up.
 - Must be the only result above 90% similarity
 - Use intelligent algorithms in reasoning
 - If using Sammy, provide her with algorithmic reasoning as well as search context and results list

## 3. When Jack can't decide
| Caller | Sammy available | Behavior |
|---|---|---|
| another windup (over rustls) | no | Return the unresolved result (status 1 with reason fields); nothing else. |
| another windup (over rustls) | yes | Talk it through with the caller like a normal agent (via Sammy). |
| person | no | Show the top `[candidates] page_size` (default 10) of the combined list and ask. "more" shows the next page. With one clearly best merged multi-source entry that matches the filename: `Best match: #1 (N sources agree). Pick a number, Enter to keep #1, or type more…`. Say `Sources disagree` only when there is a real conflict. The per-file report records the pick, not a yes/no question. After a user pick, or if a pick prompt already ran, the later "see the candidates I chose from?" review is skipped (the chosen entry is confirmed in one line). `--dry-run` uses the same prompts and only skips writing. Not on a terminal, the first page is printed once with a hint to use `--pick`. |
| person | yes | Talk like a normal agent (via Sammy). |

- Candidate picks (Nov 27): picked candidates count as confirming sources; unpicked ones are ignored. The picks then go through the same consensus rule, so picks naming different works settle nothing. `--pick "N ..."` gives the picks without a prompt, using the numbers in the list (spaces, commas, or both, e.g. `--pick "1 6"` or `--pick 5,23`). Config `[candidates]`: `ask` (default true; asks on a terminal only), `per_source` (search hits kept per source, default 5) and `more` (default 5).
- Decided (Nov 27): the "Would you like to see candidates (y/n)?" question comes first, before the list.
- A picked search hit carries only a name, a year and an id. Jack fetches its full record from its own source by that id before consensus. If the fetch fails, or the source has no id lookup, he says so (`pick_fetch_failed`) and accepts nothing.
- Decided (Nov 27): `more` means one more page per service (a source's search returns one page; Jack doesn't page further).
- TVmaze and iTunes hits can be picked: Jack looks a pick up by its own id (TVmaze `/shows/{id}`; iTunes Lookup API, the configured search URL with `/search` swapped for `/lookup`) and fetches it in full like any other source (`pick::details`). `[candidates] unpickable` stays available to leave a source out. **DECIDED (2026-11-27):** id lookups for TVmaze and iTunes; no `--tvmaze`/`--itunes` flags yet (a follow-up if wanted). **Amazon, checked 2026-12-08: skipped.** Amazon's only catalog API is the Creators API (the old Product Advertising API 5 is deprecated and returns 403); it needs an Associates account with at least 10 qualifying sales in the past 30 days plus registered credentials, so there is no usable free API. Scraping Amazon pages is against its terms and is not done. Revisit if Adam has an eligible Associates account.
- **PROPOSED (2026-11-27), mention flow:** Daniel sends Jack a mention; Jack only fetches metadata (for papers, references resolved by DOI first) and returns the results to Daniel. He neither knows nor cares whether the item is owned. Daniel then activates the other windups. See daniel_spec §8a.
- **PROPOSED (2026-11-27, agreed):** Jack also reads photo EXIF and other in-file metadata (for Daniel's photos catalog); Lauren only writes it.
- When Jack chooses a match himself, a person on a terminal is asked "Would you like to see the candidates I chose from (y/n)?". On yes, the list is labelled `Sources agree; showing for review`, with the agreeing sources marked `*`. Nothing is picked there. `--dry-run` does not change this, apart from writing nothing.
- **DECIDED (2026-12-03, redesign):** One combined candidate list. Each source gives one full page; `[candidates] per_source` is unlimited by default (0). Merge by shared ids in rounds: IMDb first, then any newly linked ids (tmdb, thetvdb, wikidata, ...), until a fixed point. Never merge on contradicting ids. Score merged entries against the filename, best first. Exactly one entry above `[candidates] confident_above` (default 0.90): Jack says he is more confident and still asks. A choice never goes against the filename. Asking stays the default; leave Sampy for later (not built). Earliest year when ids agree; other years are notes. Format:
  ```
  1. Name (years) - score
     ids: imdb ..., tmdb ..., thetvdb ..., wikidata ...
     director: ...
     description: ...
     note: ... (only if any)
  ```
  The pick prompt picks merged-entry numbers. The post-pick review shows only the picked entry. Wikidata: labels and descriptions in the user's language with English fallback; year is the earliest P577; director from P57 labels; TheTVDB movie id P12196.
- **DECIDED (2026-12-03):** Sources are queried concurrently (scoped std threads, no async runtime) with a per-source timeout (`[providers] source_timeout_secs`, default 20 in the shipped config, 0 = no limit; optional `[providers] source_timeouts`). HTTP responses are cached for the run. Full details are fetched only for the entries on the page being shown, and for the picked item.
- **DECIDED (2026-12-03):** The combined list is paged: `[candidates] page_size = 10`. The prompt is like "Pick a number, or type more to see the next 10". "more" shows the next page of the list already built (it does not search again).
- **DECIDED (2026-12-03):** Wikidata title search uses CirrusSearch with a P31 film/TV filter (`action=query&list=search&srsearch=<title> haswbstatement:P31=Q11424|…` for the configured classes), then a SPARQL `P31/P279*` check, then labels and claims (including P345, the IMDb id) for only those hits. Configurable: `[providers.wikidata] film_tv_classes` and `sparql_url`. Plain `wbsearchentities` is not used for title search (it can miss the work, e.g. the 2017 film Mountain).
- **DECIDED (2026-12-03):** Candidate scores are a weighted blend of title similarity, year match (filename or folder year, else the consensus source year), media type, agreeing sources, and ids. Weights are in `[candidates.score]`. A title-only, yearless, single-source item cannot tie a fully merged multi-source match.
- **DECIDED (2026-12-03):** The per-file report does not echo "Would you like to see candidates (y/n)?". The pick prompt says "Sources disagree" only on a real conflict. With one clearly best merged multi-source entry that matches the filename: "Best match: #1 (3 sources agree). Pick a number, Enter to keep #1, or type more." Still asks; never chooses against the filename.
- **DECIDED (2026-12-03):** The candidate list has a blank line between service groups and between entries. The disagree prompt accepts numbers separated by spaces, commas, or both. `[candidates] per_source` (default 5; `--limit N` for one run) is how many title-search hits each source keeps, including TheTVDB, OMDb and Wikidata.
- **DECIDED (2026-12-03):** After a user pick, a review list (if shown) includes only the picked or agreeing candidates, labelled `Your picks and agreeing sources; showing for review`, with picked rows marked `* user pick` and scored 1.00. A user pick plus agreeing ids beats embedded year and date. There is one clear result per file (no leftover "needs attention" from the pre-pick disagreement).
- **DECIDED (2026-12-03):** If sources disagree on year but the IDs agree (clearly the same work), Jack always keeps the earliest year. Other years are notes, for example `note: also listed as 2018 (omdb), likely a different country or release format`, not conflicts, and he never prompts for a year-only disagreement. Real disagreements on non-year fields, and ID disagreements, are still shown as `disagreements: …`.
- More results: typing `more` at the prompt searches again with `more` extra hits per source and shows the new list. `--limit N` sets the hits per source for one run.
- `-j` carries the full candidate list for each item (`candidates`: groups by source, with the same numbers; see `windups/schema/handoff_v1.md`), so Sammy or a calling windup can use it. A windup never gets a prompt.
- In the list, sources whose rows have no title and no id show as one `no data: ...` line, and they count neither way. A row with ids but no title says `no title or year` (never `? (?)`).

## 4. Responses
- Every response is concise but descriptive
- Jack says what was done and why
- Partial results are named, e.g. "I saved the TheTVDB key, but the TMDB key didn't work because TMDB rejected it (401)."
- With Sammy available, Jack can phrase this more fluidly by providing Sammy the full output
- Jack is never silent.
- Exit codes:
 - 0 ok
 - 1 failed / unresolved / nothing processed
 - 2 usage or config error

## 5. Proposed flags
Global flags and commands are in [windups_base_spec.md](windups_base_spec.md); these are Jack's own.

| Flag | Meaning |
|---|---|
| `--tmdb`, `--thetvdb` (`--tvdb`), `--imdb`, `--youtube`, `--omdb` ID\|URL | Trusted ids; every source flag takes a link or an id |
| `--wikidata`, `--wikipedia` ID\|URL | Trusted ids |
| `--tvmaze`, `--itunes` ID\|URL | Trusted ids (added Dec 8, pending review). A TVmaze id is fetched first and its IMDb and TheTVDB ids are handed to the other sources; an iTunes id (digits, or an apple.com link ending in `id123`) is looked up by the iTunes Lookup API. Per file, so `--set` does not save them |
| `--x` ID\|URL | X (twitter) post: media downloaded from X is identified by its post id. Mostly social media, but keep it. Accepts a bare status id or any `x.com`/`twitter.com/<user or i>/status/<id>` link |
| `--name`, `--year`, `--type tv\|movie\|auto`, `--tv`, `--movie` | Search filters |
| `--pick "N ..."` | Candidate picks by list number, at most one per source; no prompt (see §3) |
| `--limit N` | Search-list hits kept per source for this run (default `[candidates] per_source`, 0 = one full page) |
| `--providers a,b,c` | Source order |
| `--tmdb-key` (alias `--tmdb-token`), `--tvdb-key`, `--tvdb-pin`, `--omdb-key` VALUE | Set keys (value required; several per command; per-key report). `--tmdb-key` takes either TMDB credential (v3 key or read token) |
| `-p, --print` | Show the results (merged facts). Without it Jack still always says what he did (a status), but not the results |
| `--recursive` / `--no-recursive` | Folder walk |
| `ask summaries\|images [--file F] [--id ID]` | Truths/subjective data (Jack's own command) |

## 6. Modules (`jack/src/`, one job per file)
- CLI / settings: `cli`, `config`, `setcfg`, `setflags`, `secrets`, `universal`, `main`
- Scan / file facts: `scan`, `filemeta`, `facts`, `online/{embedded,filename,info_json,urls,youtube_video,crossover}`
- Sources: `providers` (TMDB, TheTVDB, OMDb), `sources/{tvmaze,wikidata,wikipedia,itunes,youtube,enrich}`, `fetch`
- Matching / decision: `matcher`, `candidates`, `resolver`, `decide`, `settle`, `conflicts`, `completeness`, `stage`, `review`, `reuse`, `escalate`
- Records / sync: `archive`, `handoff`, `objective`, `sync`, `to_daniel` (the generic parts — own-DB save, sync, answering requests — belong in the shared core; Jack keeps only his record shape)
- Output: `print`, `explain`, `profile`
- Truths: `ask`
- Secrets: `secrets` (encrypted in `jack.db`, only this instance; see identity_and_security.md)

## 7. Config, data, keys
- Folder: macOS `~/Library/Application Support/Windups/jack`, Linux `~/.local/share/windups/jack`; holds `jack` and `jack.db`. Backups go to George, the backup windup. The master key is **not** in the folder: it's in the OS keychain or `~/.config/windups/keys/jack.key` (see [identity_and_security.md](identity_and_security.md)).
- Settings, relationships and secrets are stored in proper tables in `jack.db`, laid out in [windups_base_spec.md](windups_base_spec.md) §5 (the same for every windup).
- Jack-specific table: `records`, one per file (id, created_at, file, handoff JSON v1, synced_at). Only facts are synced to Daniel; how truths (summaries, images) are laid out is still to be designed.
- TMDB: one `--tmdb-key VALUE` takes either credential (v3 key = 32 hex characters; read token = long `eyJ…` JWT), with `--tmdb-token` as an alias. TMDB's docs say both give the same access, so only one is ever needed.

## 8. Interactions
- Startup lookup through assistant (Flora) → matchmaker (Oliver) → database (Daniel) + llm (Sammy), falling back to isolation.
- Daniel: objective-only (facts) sync, per-record acks.
- **DECIDED (2026-12-03):** If `[relationships] database` is empty (and not explicitly `"none"`) and the store is enabled, Jack falls back to Daniel's default socket when that socket file exists, using the socket transport, and prints once that he is using it because no target is configured. `"none"` in `[relationships] database` or a legacy `[archive] sync_target` opts out. If the socket is absent, the existing "no sync target configured" message also hints to start `daniel serve` or set `[relationships] database`. A configured `database = "daniel"` with `sync_transport = "library"` is unchanged.
- **DECIDED (2026-12-03):** When the target refuses a record, the sync report lists `refused: <file> - <reason>` for each, capped by `[archive] refusal_notes` (default 5, 0 = all) with the rest summarized. `daniel serve` prints the reason to stderr. The last reason is stored on the jack.db record and shown by `jack status`. The first-run notice that `~/.local/bin/jack` was left alone (not ours) is shown once; a marker in Jack's data folder remembers it.

- All windup-to-windup traffic (Daniel sync included) uses rustls (X25519+ML-KEM), same machine too.
- Sammy: needs_judgment, the can't-decide conversations (§3) and fluid phrasing (§4).
- Lauren: takes over tagging, art and sorting later.
- Walter: audits `jack.db` read-only.

- `jack status [-j]` lists each record under the summary: `file`, `created`, and `synced` (a UTC time, or `not yet synced`). It is read-only: it skips first-run setup and opens jack.db read-only, so a missing jack.db is reported, not created. `-j` prints the same as JSON.


## Qualities and source-stated labels (added Dec 8, pending review)

Facts only. With each handoff Jack sends what he can state as fact:

- **Qualities.** ffprobe's streams give `has_moving_video`, `has_still_image` (cover art, a photo), `has_audio`, `has_subtitles` and `duration_ms`. `has_text` stays unknown (ffprobe cannot say). If ffprobe is missing, the qualities are skipped and the run says "qualities skipped: ffprobe not found"; it does not fail. Daniel stamps `probed_at` on receipt.
- **Labels.** A label is sent only when a provider states it in its own answer: iTunes (its kind, e.g. podcast), TheTVDB (series or movie), TVmaze (show, plus its stated type), TMDB (movie or tv), OMDb (its Type). Each is kept as that source words it, with the source and its id; Daniel stamps `fetched_at`. A show a podcast directory calls a podcast and TheTVDB calls a series carries both. Nothing is guessed from the filename or the qualities, no confidence is kept, and providers are still picked from the filename and existing ids, not from labels. Unresolved entries send none.

Decisions for review: (1) words are not mapped between sources, so TMDB's "tv" and TheTVDB's "series" are different labels; (2) Jack sends no timestamps (a re-run does not change his archive), Daniel stamps them on receipt; (3) labels are sent only for resolved entries.
