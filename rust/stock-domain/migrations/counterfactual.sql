-- data/state/runtime.sqlite (entry-policy counterfactual arms)  --  single writer = stock-runtime
-- STRATEGY.md §15 U5 ("스타터 1/3 vs 전량 대기 — 놓친 기회 vs 스타터 손실"),
-- plan/MEA.md MEA-16 U5, plan/UI.md §18 `entry_arms`. Generation 14.
--
-- What these rows are: an observation ledger. For one candidate the Shadow
-- runner discovered, three ways of entering it are followed on completed
-- daily bars under one fill rule, one §7-1 management lattice and one fee
-- schedule (`stock-host/src/composition/counterfactual.rs`,
-- generator `entry_arms_d1.v1`):
--
--   IMMEDIATE     1R at the first session open after the candidate and its
--                 plan's stop were known (hypothetical);
--   ACTIVE_RULE   the runner's own entry fills for the candidate, under the
--                 package version that took them (1.0.0 one tranche, 1.1.0
--                 starter + ladder) — or NOT_ENTERED when it took none;
--   STARTER_ONLY  the starter third alone: the runner's starter fills when it
--                 took one, otherwise a third of IMMEDIATE.
--
-- Nothing on the decision side reads this table. The runner writes a row once
-- the arm is decided (CLOSED, NOT_ENTERED, CENSORED) and never again: an arm
-- still running is recomputed from the bars on each pass and not written.
-- Like no_trade_outcome, a row is immutable — UPDATE and DELETE are refused.
--
-- The JSON column is the authority; the columns beside it are the keys a
-- reader selects on, each CHECKed against the field it mirrors with `IS`
-- (lifecycle.sql's convention).
--
-- Applied as part of RUNTIME_DDL, and only there.
CREATE TABLE IF NOT EXISTS counterfactual_arm (
  candidate_id      TEXT    NOT NULL,
  arm               TEXT    NOT NULL CHECK (arm IN ('IMMEDIATE', 'ACTIVE_RULE', 'STARTER_ONLY')),
  market            TEXT    NOT NULL CHECK (market IN ('KR', 'US')),
  strategy_id       TEXT    NOT NULL,
  status            TEXT    NOT NULL CHECK (status IN ('CLOSED', 'NOT_ENTERED', 'CENSORED')),
  -- The candidate's discovery instant: the decision every arm is measured from.
  decided_at_ns     INTEGER NOT NULL CHECK (decided_at_ns >= 0),
  -- The availability of the last bar the arm read: strictly after the decision.
  observed_at_ns    INTEGER NOT NULL CHECK (observed_at_ns > decided_at_ns),
  labeled_at_ns     INTEGER NOT NULL CHECK (labeled_at_ns >= observed_at_ns),
  generator_version TEXT    NOT NULL,
  arm_json          TEXT    NOT NULL CHECK (json_valid(arm_json)),
  PRIMARY KEY (candidate_id, arm),
  CHECK (candidate_id IS json_extract(arm_json, '$.candidate_id')),
  CHECK (arm IS json_extract(arm_json, '$.arm')),
  CHECK (market IS json_extract(arm_json, '$.market')),
  CHECK (strategy_id IS json_extract(arm_json, '$.strategy_id')),
  CHECK (status IS json_extract(arm_json, '$.status')),
  CHECK (decided_at_ns IS json_extract(arm_json, '$.decided_at_ns')),
  CHECK (observed_at_ns IS json_extract(arm_json, '$.observed_at_ns')),
  CHECK (labeled_at_ns IS json_extract(arm_json, '$.labeled_at_ns')),
  CHECK (generator_version IS json_extract(arm_json, '$.rule'))
) STRICT;
CREATE INDEX IF NOT EXISTS ix_counterfactual_arm_market
  ON counterfactual_arm (market, decided_at_ns);
CREATE TRIGGER IF NOT EXISTS counterfactual_arm_no_update
  BEFORE UPDATE ON counterfactual_arm
  BEGIN SELECT RAISE(ABORT, 'counterfactual_arm is immutable'); END;
CREATE TRIGGER IF NOT EXISTS counterfactual_arm_no_delete
  BEFORE DELETE ON counterfactual_arm
  BEGIN SELECT RAISE(ABORT, 'counterfactual_arm is immutable'); END;
