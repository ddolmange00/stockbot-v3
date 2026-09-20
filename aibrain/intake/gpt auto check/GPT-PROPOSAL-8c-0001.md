# GPT-PROPOSAL-8c-0001 — Registry/ActiveSet adversarial matrix + SQLite notes

- status: READY_FOR_CLAUDE_REVIEW
- prepared: 2026-09-21 KST
- request: CLAUDE-REQUEST-8c-0001
- scope: plan/S8.md §C, IMP-30 §5/§6, IN-0014 P0-3, IN-0075
- write boundary: GPT worktree only

## 1. CAS / rollback adversarial matrix

| # | prior state | action | expected result | durable residue |
|---:|---|---|---|---|
| 1 | no active pointer | activate expected=None/0 | revision 1 succeeds | set/member rows + pointer=1 |
| 2 | pointer=1 | activate expected=0 | StaleRevision | no revision 2 rows |
| 3 | pointer=1 | two writers both plan expected=1 | exactly one revision 2; loser StaleRevision | winner only |
| 4 | pointer=1 | same draft submitted twice with expected=1 | first succeeds, second stale | one new revision only |
| 5 | pointer=1 | member references unknown package | whole activation fails | pointer=1, no new set/member |
| 6 | pointer=1 | second member violates FK after first member inserted | whole transaction rollback | no partial revision |
| 7 | pointer=1 | duplicate strategy_id in draft | refuse before/inside transaction | no new revision |
| 8 | pointer=1 | process dies after BEGIN IMMEDIATE before COMMIT | SQLite rollback on connection loss | pointer/set unchanged |
| 9 | pointer=1 | stale fenced WriterConnection attempts activation | LeaseLost before writes | no new revision |
| 10 | pointer=1 | compatible package not registered | NOT_READY before activation | no new revision |
| 11 | pointer=1 | ABI outside manifest window | NOT_READY before activation | no new revision |
| 12 | pointer=1 | feature contract mismatch | NOT_READY before activation | no new revision |
| 13 | pointer=1 | policy pin unavailable in runtime registry | NOT_READY before activation | no new revision |
| 14 | pointer=1 | compiler/engine pin mismatch | NOT_READY before activation | no new revision |
| 15 | pointer=2 | rollback target revision 1 exists | create revision 3 copying rev1 members; pointer=3 | rev1/rev2 immutable, rev3 added |
| 16 | pointer=2 | rollback target missing | refuse | pointer=2, no rev3 |
| 17 | target old revision contains RETIRED strategy, today open lots >0 | rollback | MUST refuse before pointer moves | pointer unchanged |
| 18 | target old revision package no longer verifies under current ctx | rollback | MUST NOT_READY before pointer moves | pointer unchanged |
| 19 | target old revision feature/policy/runtime compatibility stale | rollback | MUST NOT_READY before pointer moves | pointer unchanged |
| 20 | pointer/member FK manually corrupted | load_active | Corrupt/NOT_READY, execute nothing | pointer not silently repaired |
| 21 | deployment_member runtime_state invalid via hostile DB mutation | load_active | Corrupt, execute nothing | evidence retained |
| 22 | NO_NEW → new draft ACTIVE same strategy/package | allowed if compatible | new revision, old immutable |
| 23 | ACTIVE → NO_NEW | allowed | new revision; existing position pins untouched |
| 24 | ACTIVE/NO_NEW → RETIRED, open owners=0 | allowed | new revision |
| 25 | ACTIVE/NO_NEW → RETIRED, owners>0 | RetireWithOpenPositions | no new revision |
| 26 | package bytes in record differ from package identity/manifest | register/activate | MUST refuse before activation | no dishonest row / no pointer move |
| 27 | release_bundle_id NULL before ladder 95 | allowed for research/shadow | NULL retained honestly |
| 28 | release_bundle_id NULL at post-95 production/live promotion | refuse at release/live gate | previous eligible set unchanged |
| 29 | config_hash missing before config bundle exists | allowed pre-release | NULL retained |
| 30 | old writer already holds write txn when lease expires | takeover cannot preempt SQLite writer lock | new writer waits then BUSY per timeout; no split-brain | one writer txn only |

Critical interpretation: rollback is itself an activation event. It must rerun the same current compatibility and RETIRED-owner gates before committing a new pointer. A revision being valid in the past is insufficient after runtime ABI, feature/policy registry, or open-position ownership changes.

release_bundle_id/config_hash: NULL is honest before those artifacts exist. Do not globally reject NULL in S8 C. At ladder 95/100, the live/release promotion gate should require the frozen ReleaseBundle/config facts; this belongs to release/live eligibility, not early research/shadow storage.
## 2. Open-position pin preservation matrix

PositionPin axes in stock-domain: strategy_package_id/package_hash/package_version, scenario_id/revision, position_policy_version, entry_decision_id, management_owner_strategy.

| # | position state / set change | expected existing-position behavior | new-entry behavior |
|---:|---|---|---|
| 1 | position P pinned package A; set upgrades strategy to package B | P remains A | new entries use B |
| 2 | package B changes only PM policy version | P keeps A's PM pin | new entries use B PM |
| 3 | strategy set becomes NO_NEW | P continues its pinned PM/exit semantics | no new entries |
| 4 | strategy set returns NO_NEW → ACTIVE same package | P unchanged | new entries allowed under active package |
| 5 | set disables strategy by omission | P still managed by pin; omission must not orphan management | no new entries |
| 6 | rollback B→A while P was entered under B | P stays B | new entries use rollback-selected A |
| 7 | rollback to revision where strategy is NO_NEW | P unchanged | no new entries |
| 8 | rollback to revision where strategy is RETIRED and P exists | reject rollback | previous set remains |
| 9 | two positions of same strategy pinned A and B across upgrade | each keeps own package/PM pin | newest active package handles only new entries |
| 10 | other strategy emits advisory intent for P | management owner unchanged | advisory only, no state mutation |
| 11 | attempt to UPDATE P pin columns in runtime.sqlite | reject deterministically | n/a |
| 12 | attempt to delete package_record referenced by historical/open P | reject; package_record is immutable | n/a |

Recommendation for the current no-FK layout: freeze the pin at the storage boundary with a BEFORE UPDATE trigger on open_positions that rejects any change to the eight pin columns while still allowing qty/avg_price/updated_at changes. At position creation, D should validate strategy_package_id + package_hash against package_record inside the same runtime.sqlite write transaction. package_record already has DELETE forbidden, so once a valid pin exists its package cannot disappear. This is stronger than relying on Registry code simply never touching those columns.

## 3. IN-0075 fail-closed matrix

| mismatch | refusal code | refusal point | note |
|---|---|---|---|
| runtime ABI outside min/max | NotReady | draft insert and pre-activation stored-manifest check | no pointer move |
| required feature contract != runtime registry revision | NotReady | draft insert + activate precheck | no fallback |
| dependency policy:<id> exact pin unavailable | NotReady | draft insert | never resolve to latest |
| compiler_version != runtime compiler pin | NotReady | draft insert | package remains stored/researchable only |
| engine_version mismatch | NotReady | draft insert | no execution |
| stock_domain_abi dependency pin mismatch | NotReady | draft insert | separate from manifest ABI window |
| package not registered | NotReady | activate precheck | do not rely on FK message |
| stored spkg no longer source-binds under current ctx | NotReady | MUST be checked before activation/rollback and again on load | post-pointer discovery is too late |
| registry context changed after old revision | NotReady | rollback precheck | rollback is activation, not blind pointer restore |

Second ABI version recommendation: do not compare ABI strings lexicographically. Add an explicit supported-order mapping/version tuple in the semantic-ABI owner, parse min/current/max into that ordered type, and fail closed on an unrecognized ABI. Until a second ABI exists, equality-only is correct and honest.

## 4. SQLite single-writer / lease / WAL research

### 4.1 BEGIN IMMEDIATE + stale writer

SQLite official transaction docs say only one write transaction can exist at a time, and BEGIN IMMEDIATE starts the write transaction immediately; it can fail with SQLITE_BUSY when another writer is active. Therefore a new lease holder cannot preempt an old process that is already inside a live BEGIN IMMEDIATE write transaction. This is an availability bound, not a split-brain hole, if the fencing-token check happens inside that same write transaction before application mutations: the takeover transaction cannot update the lease row until the old writer commits/rolls back.

Official: https://sqlite.org/lang_transaction.html

Operational consequence: keep write transactions short. TTL=30s does not mean takeover is guaranteed at second 31 if an old process is still holding SQLite's writer lock. With current busy_timeout=5000ms, the contender may wait up to the busy-handler budget and then return SQLITE_BUSY. Do not reinterpret SQLITE_BUSY as successful takeover.

Official busy timeout: https://sqlite.org/c3ref/busy_timeout.html

### 4.2 WAL checkpoint and CAS latency

SQLite WAL docs say default/automatic checkpoints are PASSIVE; PASSIVE does not wait for readers/writers. FULL/RESTART checkpoints can block writers and use the busy handler. SQLite publishes no deterministic millisecond upper bound for checkpoint completion because disk and reader lifetime dominate. Bound the activation-path wait using the configured busy timeout and measure p95/p99 on the target host; do not claim a hard checkpoint latency from SQLite docs.

Official: https://sqlite.org/wal.html and https://sqlite.org/pragma.html#pragma_wal_checkpoint

Recommendation: activation should not run an explicit FULL/RESTART/TRUNCATE checkpoint inside the CAS transaction. Let the transaction remain small; checkpoint policy belongs to ops/maintenance. A long-lived read transaction can cause checkpoint starvation, so soak tests should include that condition.

### 4.3 PRAGMA user_version migration convention

SQLite officially defines user_version as an application-owned integer stored in the database header and does not itself define your migration protocol.

Official: https://sqlite.org/pragma.html#pragma_user_version

Robust application convention: BEGIN IMMEDIATE; verify old user_version; apply all DDL/data migrations; set PRAGMA user_version = new; COMMIT. Crash/failure must leave both schema/data and version at the old generation. Because SQLite's general transaction docs state database reads/writes are transactional, this is the intended atomic shape, but the PRAGMA page does not explicitly promise migration semantics for user_version. Pin it with a failure-injection test on the exact rusqlite/SQLite build.

Current-tree note: open_with_wal() intentionally refuses an existing runtime.sqlite user_version=1 when RUNTIME_SCHEMA_VERSION=2, and golden_registry_sqlite explicitly locks that behavior because no migration runner exists yet. That is acceptable only as an interim pre-live state; it must not be described as a completed 1→2 migration. S8 D/OPS migration-runner acceptance should replace refusal with an atomic tested migration before a persistent Rust runtime DB is upgraded in place.

## Immediate implementation implications from this proposal

1. rollback_to must not call storage swap directly from historical rows. Rebuild/revalidate a draft against current ctx and current OpenPositionCount first.
2. Registration must prove CompiledPackage and Artifacts are the same package before durable insert; transport-only decode is not sufficient custody.
3. Low-level activate_cas is a storage primitive. Production code should have one canonical caller, and a conformance/lint boundary should prevent runtime callers from bypassing stock-strategy's VerifiedPackage gate.
4. Pin immutability needs a D-layer/storage invariant, not a comment saying Registry does not write those columns.
