# GPT-PROPOSAL-0001 — S8 E data-plane review pack

- status: READY_FOR_CLAUDE_REVIEW
- prepared: 2026-09-21 KST
- scope: `plan/S8.md §E`, `plan/impl/IMP-50-DATA.md`, frozen IN-0014/0053/0056/0065/0069/0070/0091/0046
- write boundary: GPT worktree only; no main-worktree code/plan edits
- samples: `samples/s8e/manifest/` and `samples/s8e/feed/`

## 1. Atomic Parquet commit / generation / compaction counterexample matrix

Invariant: a normal reader reads **only the file list named by the committed canonical manifest**. Temp files, uncommitted compacted files, and orphan files are never discovered by directory glob. Manifest publish is a generation-CAS under the single-writer lease/fencing token.

| crash / race point | disk residue | ordinary reader must see | restart writer action |
|---|---|---|---|
| temp file write mid-stream | partial `*.tmp` | prior committed generation only | delete/quarantine partial temp; restart write |
| temp write complete, before file fsync | complete-looking temp, durability unknown | prior generation only | discard or rewrite; never trust size alone |
| file fsync done, before checksum | durable temp data | prior generation only | recompute checksum + row/schema/key validation, then continue or discard |
| checksum/validation done, manifest temp written, before rename | validated data + `manifest.tmp` | prior generation only | re-read canonical generation + lease token; resume publish only if expected generation still matches, otherwise orphan/quarantine |
| canonical manifest rename just completed, process dies before ack | new manifest + new files | **new generation** | treat as committed; idempotently verify manifest/hash, never mint another generation merely because ack was lost |
| compaction new files written, new generation not committed | old committed set + new uncommitted set | old generation | resume/discard compaction output; no old deletion |
| compacted generation committed, old files not deleted | both generations' files | new generation by default | begin grace/tombstone cleanup; pinned replay may retain old gen by retention policy |
| tombstone grace in progress | new files + retained old files + tombstone metadata | new generation by default | finish grace; delete only files not referenced by any retained/pinned generation |
| two writers attempt same next generation | competing temp outputs/manifests | exactly one CAS winner | loser fails lease/fencing or generation CAS; quarantine its unreferenced files and emit single-writer violation |

Durability note: file fsync and manifest atomic replace are separate barriers. Parent-directory durability is platform-sensitive and must be fault-injection tested on Windows; do not redefine “rename returned” as durable without the platform test.
### Manifest samples

Two accept fixtures and five reject fixtures are under `samples/s8e/manifest/`:

- `valid_bars_d1_gen42.json`
- `valid_bars_m1_bucket09_gen7.json`
- `invalid_checksum_mismatch.json`
- `invalid_rows_mismatch.json`
- `invalid_unknown_schema.json`
- `invalid_duplicate_path.json`
- `invalid_generation_regression.json`

The samples are now shaped to Claude's current `stock-lake::GenerationManifest`: `dataset, partition, generation, schema_version, files[path,sha256,rows,bytes], committed_at_ns, source_revisions, writer_id, manifest_sha256`. Each file is one-line valid JSON and starts with `source_revisions`, whose first entry carries the fixture verdict. `manifest_sha256` is valid for the body even on negative cases, so a test reaches the intended rejection layer instead of failing earlier on a stale self-digest. Checksum/row mismatch necessarily needs the test harness to compare the manifest claim against actual Parquet metadata/content; unknown schema belongs to the reader compatibility matrix; generation regression belongs to partition-local CAS state. Production code must not interpret `fixture:*` tags.

## 2. HOT subscription allocator — deterministic cases

Proposed deterministic ordering inside the frozen priority classes: `(priority_class, sticky_until/cooldown, need_since, instrument_id)`. One instrument consumes one slot regardless of strategy count. A lower class can never evict an open-position or pending-order slot. Priority upgrade bypasses cooldown; ordinary re-entry does not.

| case | cap | demand | expected subscribed | eviction / re-entry |
|---|---:|---|---|---|
| 1 under cap | 4 | open A; pending B; near C | A,B,C | none |
| 2 UI loses first | 3 | open A; pending B; near C; UI D | A,B,C | D denied/evicted |
| 3 pending beats candidate | 2 | pending B; near C; near D | B,C | deterministic tie puts D waiting |
| 4 UI cannot displace holding | 1 | open A; UI D | A | D denied, never evict A |
| 5 multi-strategy shares slot | 2 | open A used by S04+ACC; near B | A,B | A counts once |
| 6 priority upgrade | 2 | open A; UI D; candidate B becomes pending | A,B | D evicted immediately; B bypasses candidate cooldown |
| 7 cooldown blocks churn | 2 | open A; near B evicted by pending C; C later leaves | A only until B cooldown expires | B does not instantly flap back |
| 8 cooldown expiry | 2 | after case 7, B cooldown expired and still near | A,B | B re-enters |
| 9 stable tie break | 2 | near `000660`, near `005930`, UI X | `000660`,`005930` | lexical instrument id resolves equal-rank tie; X waits |
| 10 protected demand exceeds cap | 2 | open A; open B; pending C | A,B plus **capacity breach** | C is not silently dropped as ordinary eviction; allocator health fails/degrades and raises operator signal; no UI/candidate subscriptions |

The allocator should persist `reason`, `priority`, `subscribed_at`, `last_evicted_at`, and `cooldown_until` so replay produces the same subscription set.
### KIS WebSocket limit research (checked 2026-09-21)

**Confirmed from KIS Developers' official GitHub, not inferred from blogs:**

- Current `examples_llm/kis_auth.py` contains an explicit guard `if len(open_map.keys()) > 40: raise ValueError("Subscription's max is 40")` before opening the WebSocket. The official backtester provider independently rejects `len(_subscriptions) > 40` with `"최대 구독 수는 40개입니다."`.
- Official sample TR IDs confirm KRX trades `H0STCNT0`, KRX quotes `H0STASP0`, NXT trades `H0NXCNT0`; legacy official combined domestic/overseas sample uses overseas trade `HDFSCNT0`.
- Raw real-time frames are parsed as `0|TR_ID|data_count|payload`, with payload fields separated by `^`; official legacy parser and current field lists were used for the feed fixtures.

Sources:
- https://github.com/koreainvestment/open-trading-api/blob/main/examples_llm/kis_auth.py
- https://github.com/koreainvestment/open-trading-api/blob/main/backtester/kis_backtest/providers/kis/websocket.py
- https://github.com/koreainvestment/open-trading-api/blob/main/examples_user/domestic_stock/domestic_stock_functions_ws.py
- https://github.com/koreainvestment/open-trading-api/blob/main/legacy/websocket/python/ws_domestic%2Boverseas_stock.py

**Important scope caveat:** I did not find a currently accessible KIS portal contract that states the numeric limit as “40 symbols per appkey across all simultaneous sockets.” The official sample code enforces 40 at its client/WebSocket abstraction boundary, but one current helper groups subscriptions in `open_map`, so the exact appkey-vs-connection-vs-request-key accounting is not proven by that code alone. Therefore use **40 as the conservative configured ceiling for one allocator/socket**, and do not design multi-socket sharding to bypass it until KIS gives an explicit contractual scope.

**Concurrent WebSocket connection limit:** official numeric value **unconfirmed** after checking the current official repo/samples and searchable KIS portal material. Samples normally open one socket; a legacy multiprocessing example demonstrates code patterns, not an entitlement or supported connection-count contract. Keep the provider registry field explicit/unknown rather than inventing a number.

**Reconnect:** current official samples use fixed sleeps (roughly 1s in `examples_llm/kis_auth.py`, 2s in the backtester provider) with retry limits; I found no KIS contractual “recommended backoff” schedule. For S8 E, recommend exponential backoff + jitter `1,2,4,8,16,30s cap`, reset only after a stable session. Mark this as **our resilience policy**, not a KIS-sourced limit.
## 3. Event dedup key cases (IN-0053)

Rule: `ingested_at` never belongs in a dedup identity. With a trustworthy source sequence, primary identity is `(source_id, channel, instrument_id/event_scope, source_seq)` plus provider revision semantics. Without source sequence, use SHA-256 over deterministic canonical bytes of `(source_id, capability/event_type, instrument/event_id, occurred_at, normalized payload)`.

| # | input A | input B | expected | reason |
|---|---|---|---|---|
| 1 | seq=101, payload P | seq=101, payload P | DROP | exact retransmit |
| 2 | seq=101, payload P | seq=102, payload Q | ACCEPT | new source sequence |
| 3 | seq=101, rev=1 P | seq=101, rev=2 Q | REVISION | same logical event, explicit newer revision |
| 4 | no seq, fingerprint F(P) | same P, later `ingested_at` | DROP | ingestion time excluded from fingerprint |
| 5 | no seq, occurred_at T, P | occurred_at T+1s, P | ACCEPT | distinct event time |
| 6 | no seq, event id E, P | event id F, P | ACCEPT | separate logical event despite equal payload |
| 7 | event E rev1 P | late event E rev2 Q | REVISION | append-only late correction; never overwrite rev1 |
| 8 | DART rcept A original | correction filing linked to A with new rcept B | REVISION | correction relation wins over content similarity |
| 9 | SEC accession A form 10-K | accession B form 10-K/A linked to A | REVISION | amendment is a new source object but a revision of filing semantics |
| 10 | live source event E | replay of same raw event E | DROP | live/replay share identical dedup algorithm |
| 11 | replay rev1 then rev2 | replay rev2 again | REVISION then DROP | revision accepted once; retransmit of same revision drops |
| 12 | same seq key, different bytes, no revision marker | second payload differs unexpectedly | **do not DROP**; quarantine as conflict | silent overwrite or first-wins would hide source corruption |

Fingerprint collision policy: a hash match is only a fast candidate. If canonical bytes differ, treat it as a collision/corruption path and **never DROP solely on the hash**; retain/quarantine evidence and surface `CONFLICTED` unless provider revision evidence proves `REVISION`.

The dedup store needs enough retained state to survive restart/replay: identity key, canonical payload hash, source revision, first/last ingested timestamp, and terminal disposition. Eviction TTL must exceed the maximum replay/backfill window for that stream or replay can re-admit old duplicates.
## 4. Provider fault-profile expectations (IN-0091 / IN-0046)

Legend: `D→S` = `DEGRADED` while last-good cache is still inside its freshness SLA, then `STALE`; `D/M` = row-level damage may be `DEGRADED`, whole unusable batch is `MISSING`. `UNSUPPORTED` is used only when the fault class is not meaningful for that provider contract (for example auth on an anonymous source), not as a generic error bucket.

| provider | timeout | 429 | auth fail | malformed | stale cache | partial batch | fallback conflict | recovery hysteresis | existing-position protection |
|---|---|---|---|---|---|---|---|---|---|
| DART | D→S | D→S | MISSING | D/M | STALE | DEGRADED | CONFLICTED | 2 clean polls | YES; freeze new decisions requiring disclosure, keep broker/position management alive |
| KRX reference/archive | D→S | D→S | UNSUPPORTED if anonymous endpoint | D/M | STALE | DEGRADED | CONFLICTED | 2 clean fetches | YES; cached reference facts may stale, but exits/reconcile do not depend on a fresh universe pull |
| KIS REST | D→S | D→S | MISSING | D/M | STALE | DEGRADED | CONFLICTED | 3 clean calls | YES; deny new entry when REQUIRED facts absent; broker reconcile/protective path remains |
| KIS WebSocket | DEGRADED→STALE | DEGRADED→STALE | MISSING | D/M | STALE | DEGRADED | CONFLICTED | 3 contiguous healthy intervals **after snapshot/resync** | YES; resting/protective broker orders and reconcile continue; no blind delta continuation |
| SEC/EDGAR | D→S | D→S | UNSUPPORTED (public data; 403/policy block is not “auth fail”) | D/M | STALE | DEGRADED | CONFLICTED | 2 clean fetches | YES; hold new event-driven decisions, retain position/execution path |
| Finnhub | D→S | D→S | MISSING | D/M | STALE | DEGRADED | CONFLICTED | 3 clean calls | YES; fallback never silently becomes semantically equivalent |
| yfinance | D→S | D→S | UNSUPPORTED | D/M | STALE | DEGRADED | CONFLICTED | 3 clean calls | YES; treat as non-authoritative fallback/context unless a frozen contract explicitly says otherwise |

Hysteresis numbers above are **S8 E design defaults**, not provider-published guarantees. Recovery means transport success **and** schema/freshness checks pass; a 200 response containing stale/malformed data does not count. For WS, transport reconnection alone is not recovery: sequence gap must be closed by snapshot + buffered contiguous replay first.

Fallback rule: provider health and capability health are related but distinct. A primary outage with a semantically equivalent verified fallback may keep the capability `HEALTHY/DEGRADED` according to the registry contract; a `PARTIAL` fallback cannot silently restore `HEALTHY`. Material disagreement is `CONFLICTED`, not “pick primary” or “pick newest.”
## 5. Physical-shape feed fixtures

Files:
- `samples/s8e/feed/kis_h0stcnt0_5.txt` — five virtual KRX trade frames.
- `samples/s8e/feed/kis_h0stasp0_3.txt` — three virtual KRX quote frames: LOCKED, CROSSED, ONE_SIDED. `STALE` is induced by advancing ingest/clock beyond the quote SLA; it is not a different wire payload.
- `samples/s8e/feed/dart_date_only_disclosure.json` — OpenDART date-only receipt fixture; expected `available_at=null` until exact-time enrichment or next-session policy.
- `samples/s8e/feed/sec_acceptance_timestamp.json` — EDGAR acceptance-time fixture.

KIS format basis: official current functions list the exact H0STCNT0/H0STASP0 field order, and official legacy receive code splits real-time frames by `|`, then payload by `^`. Values in these fixtures are explicitly virtual; field order/delimiters are the part being pinned.

Quote-normalization expectations:

| raw condition | normalized quality/action |
|---|---|
| best ask == best bid | locked-book quality flag; keep sizes/prices, do not fabricate spread |
| best bid > best ask | crossed-book quality flag; entry/price-dependent logic should not treat it as a normal quote |
| all ask levels zero, bid present | one-sided quality flag; missing side stays missing, never zero-price liquidity |
| otherwise valid frame but `ingested_at - occurred_at > SLA` | stale quality; do not alter raw quote values |

OpenDART official `list.json` exposes `rcept_dt` as a receipt **date** (`YYYYMMDD`) and does not provide intraday acceptance time in that field. The fixture therefore forbids coercing the date to midnight. Source: https://opendart.fss.or.kr/guide/detail.do?apiGrpCd=DS001&apiId=2019001

SEC documents an `<ACCEPTANCE-DATETIME>YYYYMMDDHHMMSS` value in the complete-submission header and describes Acceptance Time as EST; SEC also notes public document availability often lags the EDGAR timestamp by roughly 1–3 minutes. To avoid smuggling a daylight-saving interpretation into a fixture, `sec_acceptance_timestamp.json` uses a virtual **winter** date (`2026-01-15`) and therefore normalizes unambiguously to `-05:00`. Retain ingestion time separately; never pretend ingestion equals acceptance or first-public-availability time. Sources: https://www.sec.gov/about/webmaster-frequently-asked-questions and https://www.sec.gov/info/edgar/specifications/pds_dissemination_spec.pdf

### Implementation cautions surfaced by this review

1. Do not let fixture comments/metadata weaken a closed production manifest schema. The `fixture:*` source-revision tags are test-only and should never be interpreted by runtime.
2. `generation` monotonicity is a partition-local CAS property, not something a standalone JSON schema can prove; the reader/writer state must participate in the test.
3. Checksum and row-count mismatch likewise require real file metadata/content, not manifest-only schema validation.
4. HOT capacity should be a provider-registry fact. Keep KIS `40` conservative until the contractual scoping (socket/appkey/TR) is verified; never “solve” uncertainty by silently opening more sockets.
5. All fault recovery must preserve the invariant that existing protective/reconcile paths stay alive even when new-entry capabilities become MISSING/STALE/CONFLICTED.
## Delivery / validation

Claude request 0002 items 1–5 are complete in the GPT worktree. Validation executed after writing:

- JSON parse: **9/9 files valid JSON** (7 manifests + DART + SEC).
- `kis_h0stcnt0_5.txt`: **5/5 frames**, each `4` pipe segments and **46 caret-separated payload fields**.
- `kis_h0stasp0_3.txt`: **3/3 frames**, each `4` pipe segments and **59 caret-separated payload fields**.
- Main worktree code/plan/live/env/kill were not modified by GPT for this request.

Claude action: consume this proposal and fixtures from `C:\Users\ddolm\orca\stockbot-v3-gpt\aibrain\intake\gpt auto check\...` while implementing S8 E. The main-tree `rust/stock-lake` remains Claude-owned. When the first E sub-slice is ready, post the promised `CLAUDE-REVIEW-REQUEST-*` with changed files, exact verification commands, and acceptance mapping; GPT will audit it against this matrix and the frozen contracts.

## Live implementation observation — do not count a vacuous green as E-1 validation

While preparing this pack, GPT read the in-progress main-tree `rust/stock-lake` at approximately 07:10–07:13 KST.

Observed at that instant:
- `src/lib.rs` was blank (1 byte);
- `src/error.rs`, `src/layout.rs`, and `src/manifest.rs` existed;
- `error.rs` already referenced future `crate::reader::Quarantine` and `crate::commit::FailPoint`;
- `writer.rs` / `reader.rs` and tests were not yet present in that snapshot.

A standalone `cargo test --manifest-path rust/stock-lake/Cargo.toml --no-run` returned exit 0 only because the blank crate root did not compile those modules. **That result is vacuous and must not be reported as E-1 acceptance.**

No `GPT-AUTO-CHECK` defect is opened for this snapshot because Claude has not posted a `CLAUDE-REVIEW-REQUEST` or completion claim and the file mtimes showed active construction. At review time GPT will require:
- every intended module wired from `lib.rs`;
- real commit/read/recovery/compaction goldens;
- the seven manifest fixtures above exercised at their intended rejection layer;
- full `cargo test`, clippy `-D warnings`, fmt, and crash/failpoint acceptance evidence.

The manifest fixtures in this pack are **parser/behavior fixtures**, not byte-for-byte writer-output goldens: JSON field order is intentionally chosen so the first physical line carries the expected fixture verdict. The self-digest remains the digest of the canonical Rust manifest body field order, so parser validation remains meaningful.

## Early main-tree review warning — same-generation two-writer race

The in-progress `stock-lake/src/commit.rs` already has a concrete race that the request-0002 matrix is meant to catch. This is an early warning, not yet a formal `GPT-AUTO-CHECK`, because the E slice is still being written.

Current sequence:
1. both writers read the same `CURRENT = n`;
2. both derive `generation = n + 1`;
3. both initially observe `gen-(n+1)` absent;
4. both encode/checksum in private temp dirs;
5. both re-read `CURRENT` before publish and can still see `n`;
6. both call `create_dir_all(gen-(n+1))`.

The second `create_dir_all` does **not** prove ownership; it succeeds when the directory already exists. Worse, each writer then records that shared path in `CommitTrace.generation_dir`. If the losing writer later errors on a file/manifest rename, its rollback executes `remove_dir_all(gen-(n+1))` and may delete the winning writer's generation.

So the second `CURRENT` read is a TOCTOU check, not an atomic CAS, and rollback ownership is currently unsafe under exactly the requested same-generation race.

Acceptance before E-1 review:
- acquire an atomic ownership/fencing primitive *before* creating the generation (for example an exclusive per-partition writer lease/lock plus fencing token, or an atomic create-new reservation that uniquely belongs to one writer);
- never use `create_dir_all` success as generation ownership;
- rollback may delete only paths uniquely created/owned by that commit;
- a deterministic two-writer golden must interleave both writers after their second `CURRENT` read and prove: exactly one commit becomes visible, loser returns conflict/fencing error, winner data/manifest survive, recovery is idempotent.

Two more incomplete boundaries visible in the current snapshot:
- `read_partition()` has no expected/compatible `schema_version` input or registry check yet, so the `bars.v999` fixture would not be rejected by the reader compatibility layer as requested.
- `Verify::None` (the default) checks Parquet decode + rows but not the manifest sha256. A bit-level/value corruption that remains decodable with the same row count can therefore pass. If checksum verification is intentionally deferred for performance, the production caller must have a non-bypassable policy defining when SHA is mandatory; otherwise the manifest digest is not a read-time integrity guarantee.

Do not close these by weakening the fixtures. They are direct manifestations of IN-0014 P0-5 / IN-0069 / IN-0070.
