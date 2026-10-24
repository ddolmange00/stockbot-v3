-- data/state/runtime.sqlite (research evidence)  --  single writer = stock-runtime
-- IMP-70 §1 (immutable TrialSpec registry) / §12 (ReproCapsule) / IN-0098
-- (restore reference) / GPT-AUTO-CHECK-0027 (lake pins fail-safe).
--
-- Why these rows exist at all: `stock_runtime::lake_pins::produce_lake_pins`
-- turns registered trials and their capsules into `lake_pins.v1`, and lake GC
-- refuses to collect anything without that document. Until this file existed
-- the only input was an operator-authored evidence file, so the pin authority
-- was a human's copy of a registry that lived in one process's memory. These
-- tables are that registry, durable, on the writer that already owns
-- runtime.sqlite (ARCHITECTURE.md §6: one writer per file).
--
-- Applied as part of RUNTIME_DDL (generation 8), and only there. execution.sqlite
-- and human.sqlite have no trial registry: a trial is a runtime research fact.
--
-- Conventions are registry.sql's:
--
--   * every table here is immutable. UPDATE and DELETE are refused by a trigger
--     whose message is exactly '<table> is immutable', which error.rs turns into
--     DomainError::ImmutableRecord. STRATEGY.md §11 is the reason the refusal is
--     structural rather than advisory: *불변 trial registry(append-only, 해시 키)에
--     등록되지 않은 실행은 존재하지 않는 것으로 본다*, and a registry whose rows can
--     be edited or dropped would let a search of five hundred variants report
--     itself as one — and would let a pinned lake generation become unpinned
--     after the fact, which is a deletion of data a capsule still needs.
--   * the identity is the hash the kernel derived, not a row id. Re-recording
--     the same trial is therefore a no-op rather than a second row.
--
-- The JSON columns are the authority; the columns beside them are the keys an
-- operator and the exporter select on, and each is CHECKed against the field it
-- mirrors so a row that disagrees with its own JSON cannot be written.

-- One registered `stock_runtime::trial::TrialSpec`, keyed by its
-- `TrialSpecHash` (IMP-70 §1's eighteen axes plus the IN-0087/IN-0083
-- provenance axes; rule id `trial_spec_hash.v2`).
--
-- `execution_spec_hash` is the second key of the in-memory registry: rows that
-- differ only in lineage share one execution identity, and that group count —
-- not the row count — is the `N` the overfitting gate deflates by
-- (GPT-AUTO-CHECK-0020). It is stored so that count survives a restart.
CREATE TABLE IF NOT EXISTS trial_registry (
  trial_spec_hash         TEXT    NOT NULL PRIMARY KEY
                            CHECK (length(trial_spec_hash) = 64),
  execution_spec_hash     TEXT    NOT NULL CHECK (length(execution_spec_hash) = 64),
  trial_id                TEXT    NOT NULL,
  -- The §2 holdout this trial opens, NULL when it opens none. NULL is the
  -- honest representation of "this trial touched no FINAL_UNTOUCHED window",
  -- and it is distinguishable from a holdout named ''.
  holdout_id              TEXT,
  -- IN-0087: a changed label generator or price basis is a different trial, so
  -- both are queryable without parsing every stored spec.
  label_generator_version TEXT    NOT NULL,
  label_price_basis       TEXT    NOT NULL CHECK (label_price_basis IN ('RAW', 'ADJUSTED')),
  recorded_at_ns          INTEGER NOT NULL CHECK (recorded_at_ns >= 0),
  -- The whole TrialSpec as `serde_json` wrote it. This is what the exporter
  -- hands back to the kernel, which re-validates it through the same
  -- `TrialSpecDraft` conversion a fresh spec goes through.
  spec_json               TEXT    NOT NULL CHECK (json_valid(spec_json)),
  -- One id, one specification. `produce_lake_pins` refuses a snapshot in which
  -- two hashes claim one trial id, so without this a row written today would
  -- stop every later GC instead of failing at the registration that caused it.
  UNIQUE (trial_id),
  CHECK (trial_id = json_extract(spec_json, '$.trial_id')),
  CHECK (holdout_id IS json_extract(spec_json, '$.holdout_id')),
  CHECK (label_generator_version = json_extract(spec_json, '$.label_generator_version')),
  CHECK (label_price_basis = json_extract(spec_json, '$.label_price_basis'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_trial_registry_execution
  ON trial_registry (execution_spec_hash);

CREATE TRIGGER IF NOT EXISTS trial_registry_no_update
  BEFORE UPDATE ON trial_registry
  BEGIN SELECT RAISE(ABORT, 'trial_registry is immutable'); END;
CREATE TRIGGER IF NOT EXISTS trial_registry_no_delete
  BEFORE DELETE ON trial_registry
  BEGIN SELECT RAISE(ABORT, 'trial_registry is immutable'); END;

-- The lake addresses one trial read, decomposed (`lake_generation.v1`).
--
-- The authority for the pin set is still `spec_json.data_generations`: the
-- producer parses those ids and this table may not add to them, which the
-- trigger below enforces. What the decomposition buys is a query an operator
-- and a retention job can run — "is this partition pinned, and by whom?" —
-- without a JSON parser, and a structural refusal of an id whose dataset,
-- partition and generation were never written down.
CREATE TABLE IF NOT EXISTS trial_lake_pin (
  trial_spec_hash TEXT    NOT NULL REFERENCES trial_registry (trial_spec_hash),
  -- The canonical `lake_generation.v1` id exactly as the trial recorded it.
  generation_id   TEXT    NOT NULL,
  dataset         TEXT    NOT NULL,
  partition_key   TEXT    NOT NULL,
  generation      INTEGER NOT NULL CHECK (generation > 0),
  PRIMARY KEY (trial_spec_hash, generation_id)
) STRICT;
CREATE INDEX IF NOT EXISTS ix_trial_lake_pin_partition
  ON trial_lake_pin (dataset, partition_key, generation);

-- A pin that the trial never declared would widen retention silently.
CREATE TRIGGER IF NOT EXISTS trial_lake_pin_must_be_declared
  BEFORE INSERT ON trial_lake_pin
  WHEN NOT EXISTS (
    SELECT 1 FROM trial_registry AS t, json_each(t.spec_json, '$.data_generations') AS g
     WHERE t.trial_spec_hash = NEW.trial_spec_hash AND g.value = NEW.generation_id)
  BEGIN
    SELECT RAISE(ABORT, 'trial_lake_pin must name a generation the trial declared');
  END;
CREATE TRIGGER IF NOT EXISTS trial_lake_pin_no_update
  BEFORE UPDATE ON trial_lake_pin
  BEGIN SELECT RAISE(ABORT, 'trial_lake_pin is immutable'); END;
CREATE TRIGGER IF NOT EXISTS trial_lake_pin_no_delete
  BEFORE DELETE ON trial_lake_pin
  BEGIN SELECT RAISE(ABORT, 'trial_lake_pin is immutable'); END;

-- One `stock_runtime::replay::ReproCapsule` (IMP-70 §12): everything a fresh
-- temp workspace needs to re-run one trial.
--
-- The key is (trial_spec_hash, replay_mode) because §9 engraves the mode in
-- both the result and the manifest: the same trial replayed ideal-PIT and
-- shadow produces two capsules, and they are not interchangeable. The foreign
-- key is what makes "foreign or stale capsule trial hash" — the producer's own
-- refusal — impossible to write down in the first place.
CREATE TABLE IF NOT EXISTS repro_capsules (
  trial_spec_hash          TEXT    NOT NULL REFERENCES trial_registry (trial_spec_hash),
  replay_mode              TEXT    NOT NULL CHECK (replay_mode IN (
                             'IDEAL_PIT_REPLAY', 'DELIVERY_REPLAY', 'SHADOW_REPLAY')),
  release_bundle_id        TEXT    NOT NULL,
  -- IN-0098: a run that reached a live provider is not reproducible, and that
  -- fact is a column rather than a footnote so a promotion query can refuse it.
  input_snapshot           TEXT    NOT NULL CHECK (input_snapshot IN ('FIXED', 'LIVE_PROVIDER')),
  -- The tape seal: the two hashes §12 requires a fresh restore to reproduce.
  decision_tape_hash       TEXT    NOT NULL CHECK (length(decision_tape_hash) = 64),
  terminal_accounting_hash TEXT    NOT NULL CHECK (length(terminal_accounting_hash) = 64),
  recorded_at_ns           INTEGER NOT NULL CHECK (recorded_at_ns >= 0),
  capsule_json             TEXT    NOT NULL CHECK (json_valid(capsule_json)),
  PRIMARY KEY (trial_spec_hash, replay_mode),
  CHECK (trial_spec_hash = json_extract(capsule_json, '$.trial_spec_hash')),
  CHECK (replay_mode = json_extract(capsule_json, '$.replay_mode')),
  CHECK (release_bundle_id = json_extract(capsule_json, '$.release_bundle_id')),
  CHECK (input_snapshot = json_extract(capsule_json, '$.input_snapshot')),
  CHECK (decision_tape_hash = json_extract(capsule_json, '$.decision_tape_hash')),
  CHECK (terminal_accounting_hash = json_extract(capsule_json, '$.terminal_accounting_hash'))
) STRICT;

-- A capsule may not read a generation its trial never declared. The other
-- direction — the trial declaring a generation the capsule did not read — is
-- the producer's refusal (`produce_lake_pins`), because only it sees both
-- complete reference sets at once; storing a subset here would still pin
-- everything the trial declared, so retention stays conservative either way.
CREATE TRIGGER IF NOT EXISTS repro_capsules_read_declared_generations
  BEFORE INSERT ON repro_capsules
  WHEN EXISTS (
    SELECT 1 FROM json_each(NEW.capsule_json, '$.dataset_generation_ids') AS c
     WHERE c.value NOT IN (
       SELECT g.value FROM trial_registry AS t,
              json_each(t.spec_json, '$.data_generations') AS g
        WHERE t.trial_spec_hash = NEW.trial_spec_hash))
  BEGIN
    SELECT RAISE(ABORT, 'repro_capsules must not read a generation the trial never declared');
  END;
CREATE TRIGGER IF NOT EXISTS repro_capsules_no_update
  BEFORE UPDATE ON repro_capsules
  BEGIN SELECT RAISE(ABORT, 'repro_capsules is immutable'); END;
CREATE TRIGGER IF NOT EXISTS repro_capsules_no_delete
  BEFORE DELETE ON repro_capsules
  BEGIN SELECT RAISE(ABORT, 'repro_capsules is immutable'); END;
