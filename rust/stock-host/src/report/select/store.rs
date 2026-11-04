//! The selection batch's own store (`data/state/ai_selection.sqlite`, `ai_selection_store.v1`) —
//! every run and every answer with the facts it cited, which the desk reads (최종 후보 · 관심 · 제외
//! with their reasons and "근거 n") — and the runner's file of a market-session
//! (`data/state/ai_selection/<M>-<YYYY-MM-DD>.json`, `stock_strategy::playbook::ai_selection`),
//! written whole through a temporary file and a rename.
//!
//! The PM pass's verdict on each final candidate is kept per `(market, session, symbol, setup,
//! scenario id)` (`pm_verdicts`, [`put_pm_verdicts`]): a later run of the same session whose PM
//! pass gives no verdict (skipped or failed) carries a stored demotion instead of letting the
//! reused review's `FINAL` come back (11-02 audit). The table is added by the store's own `CREATE
//! … IF NOT EXISTS` on open; the schema stays `ai_selection_store.v1` (no reader of v1 reads it).
//!
//! **The AI's scenario adjustments, recorded for their counterfactual** (OVERHAUL-1103 O-28,
//! `ai_adjust_counterfactual`, [`put_counterfactual`]): one row per candidate review, written once
//! when it is decided — the scenario's own plan (`E`, `X′`, `H`, the legs, the ATR; TP1 is the
//! runner's at the lot's first fill, never the batch's) beside the plan the AI's picks make and
//! what the checker made of them. The rows are never rewritten; only the lot link (`lot_id`,
//! `fill_price`, `fill_at_us`, [`link_fills`]) is set once, from the runner's `ENTRY` note of the
//! candidate. Outcomes are computed offline from the lake for both plans. Added by `CREATE … IF
//! NOT EXISTS` as `pm_verdicts` was; the schema stays `ai_selection_store.v1`.
//!
//! One run of a market-session writes its runner file at a time: [`lock_day`] holds
//! `<M>-<YYYY-MM-DD>.lock` beside it, created exclusively and removed when the run ends; a lock
//! older than [`LOCK_STALE_S`] is a dead run's and is taken over.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use stock_strategy::playbook::ai_selection::AiSelectionFile;

/// The store below the repository root.
pub const DB_FILE: &str = "data/state/ai_selection.sqlite";
/// Its schema.
pub const STORE_SCHEMA: &str = "ai_selection_store.v1";
/// The runner files' directory below the repository root.
pub const DAY_DIR: &str = "data/state/ai_selection";

const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS runs (
  run_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  session TEXT NOT NULL,
  started_at_us INTEGER NOT NULL,
  finished_at_us INTEGER,
  status TEXT NOT NULL CHECK (status IN ('RUNNING', 'COMPLETE', 'PARTIAL', 'FAILED')),
  model TEXT NOT NULL,
  prompt_revision TEXT NOT NULL,
  summary_json TEXT CHECK (summary_json IS NULL OR json_valid(summary_json))
) STRICT;
CREATE TABLE IF NOT EXISTS reviews (
  review_id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('MARKET_READ', 'CANDIDATE_REVIEW', 'PM_PASS')),
  run_id TEXT NOT NULL,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  session TEXT NOT NULL,
  symbol TEXT NOT NULL,
  setup TEXT NOT NULL,
  scenario_id TEXT NOT NULL,
  scenario_rev INTEGER NOT NULL,
  facts_hash TEXT NOT NULL,
  model TEXT NOT NULL,
  prompt_revision TEXT NOT NULL,
  decided_at_us INTEGER NOT NULL,
  final_grade TEXT CHECK (final_grade IS NULL OR final_grade IN ('FINAL', 'WATCH', 'REJECT')),
  rank INTEGER,
  confidence TEXT CHECK (confidence IS NULL OR confidence IN ('HIGH', 'MEDIUM', 'LOW')),
  answer_json TEXT NOT NULL CHECK (json_valid(answer_json)),
  check_json TEXT NOT NULL CHECK (json_valid(check_json)),
  cited_json TEXT NOT NULL CHECK (json_valid(cited_json)),
  cost_usd REAL NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX IF NOT EXISTS reviews_key ON reviews
  (kind, market, symbol, setup, scenario_id, scenario_rev, prompt_revision, decided_at_us);
CREATE INDEX IF NOT EXISTS reviews_session ON reviews (market, session, kind, decided_at_us);
CREATE TABLE IF NOT EXISTS pm_verdicts (
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  session TEXT NOT NULL,
  symbol TEXT NOT NULL,
  setup TEXT NOT NULL,
  scenario_id TEXT NOT NULL,
  keep INTEGER NOT NULL CHECK (keep IN (0, 1)),
  review_id TEXT NOT NULL,
  pm_review_id TEXT NOT NULL,
  run_id TEXT NOT NULL,
  decided_at_us INTEGER NOT NULL,
  PRIMARY KEY (market, session, symbol, setup, scenario_id)
) STRICT;
CREATE TABLE IF NOT EXISTS bundles (
  facts_hash TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('MARKET_READ', 'CANDIDATE_REVIEW')),
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  session TEXT NOT NULL,
  symbol TEXT NOT NULL,
  setup TEXT NOT NULL,
  stored_at_us INTEGER NOT NULL,
  text TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS bundles_session ON bundles (market, session, kind);
CREATE TABLE IF NOT EXISTS prompt_texts (
  prompt_revision TEXT PRIMARY KEY,
  stored_at_us INTEGER NOT NULL,
  prompts_json TEXT NOT NULL CHECK (json_valid(prompts_json))
) STRICT;
CREATE TABLE IF NOT EXISTS ai_adjust_counterfactual (
  review_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  session TEXT NOT NULL,
  symbol TEXT NOT NULL,
  setup TEXT NOT NULL,
  scenario_id TEXT NOT NULL,
  scenario_rev INTEGER NOT NULL,
  candidate_id TEXT,
  decided_at_us INTEGER NOT NULL,
  checker_valid INTEGER NOT NULL CHECK (checker_valid IN (0, 1)),
  changed_json TEXT NOT NULL CHECK (json_valid(changed_json) AND json_type(changed_json) = 'array'),
  original_plan_json TEXT NOT NULL
    CHECK (json_valid(original_plan_json) AND json_type(original_plan_json) = 'object'),
  ai_plan_json TEXT NOT NULL CHECK (json_valid(ai_plan_json) AND json_type(ai_plan_json) = 'object'),
  lot_id TEXT,
  fill_price TEXT,
  fill_at_us INTEGER,
  CHECK ((lot_id IS NULL) = (fill_at_us IS NULL))
) STRICT;
CREATE INDEX IF NOT EXISTS ai_adjust_counterfactual_session
  ON ai_adjust_counterfactual (market, session);
CREATE INDEX IF NOT EXISTS ai_adjust_counterfactual_unlinked
  ON ai_adjust_counterfactual (candidate_id) WHERE lot_id IS NULL;
CREATE TRIGGER IF NOT EXISTS ai_adjust_counterfactual_once
  BEFORE UPDATE ON ai_adjust_counterfactual
  WHEN OLD.lot_id IS NOT NULL
    OR NEW.review_id IS NOT OLD.review_id OR NEW.market IS NOT OLD.market
    OR NEW.session IS NOT OLD.session OR NEW.symbol IS NOT OLD.symbol
    OR NEW.setup IS NOT OLD.setup OR NEW.scenario_id IS NOT OLD.scenario_id
    OR NEW.scenario_rev IS NOT OLD.scenario_rev OR NEW.candidate_id IS NOT OLD.candidate_id
    OR NEW.decided_at_us IS NOT OLD.decided_at_us OR NEW.checker_valid IS NOT OLD.checker_valid
    OR NEW.changed_json IS NOT OLD.changed_json
    OR NEW.original_plan_json IS NOT OLD.original_plan_json
    OR NEW.ai_plan_json IS NOT OLD.ai_plan_json
  BEGIN SELECT RAISE(ABORT, 'ai_adjust_counterfactual is written once; its lot link once'); END;
CREATE TRIGGER IF NOT EXISTS ai_adjust_counterfactual_kept
  BEFORE DELETE ON ai_adjust_counterfactual
  BEGIN SELECT RAISE(ABORT, 'ai_adjust_counterfactual is append-only'); END;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'ai_selection_store.v1');
";

/// Opens (and creates) the store below `root`.
///
/// # Errors
///
/// The file does not open, or holds another schema.
pub fn open(root: &Path) -> Result<Connection, String> {
    open_path(&root.join(DB_FILE))
}

/// [`open`] of a path.
///
/// # Errors
///
/// As [`open`].
pub fn open_path(path: &Path) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let conn =
        Connection::open(path).map_err(|e| format!("{}: 열지 못함 — {e}", path.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA journal_mode = WAL;")
        .map_err(|e| e.to_string())?;
    conn.execute_batch(DDL)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let schema: String = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
            r.get(0)
        })
        .map_err(|e| e.to_string())?;
    if schema != STORE_SCHEMA {
        return Err(format!(
            "{}: schema {schema} ≠ {STORE_SCHEMA}",
            path.display()
        ));
    }
    Ok(conn)
}

/// One stored answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewRow {
    /// `aisel-…`.
    pub review_id: String,
    /// `MARKET_READ` · `CANDIDATE_REVIEW` · `PM_PASS`.
    pub kind: String,
    /// The run.
    pub run_id: String,
    /// `KR` · `US`.
    pub market: String,
    /// `YYYY-MM-DD`.
    pub session: String,
    /// The symbol (`""` for a market read or a PM pass).
    pub symbol: String,
    /// The setup (`""` likewise).
    pub setup: String,
    /// The scenario reviewed (`""` likewise).
    pub scenario_id: String,
    /// Its revision.
    pub scenario_rev: i64,
    /// sha256 of the facts read.
    pub facts_hash: String,
    /// The model.
    pub model: String,
    /// The prompts' revision.
    pub prompt_revision: String,
    /// When decided (UTC µs).
    pub decided_at_us: i64,
    /// A candidate's verdict.
    pub final_grade: Option<String>,
    /// Its rank.
    pub rank: Option<i64>,
    /// Its confidence.
    pub confidence: Option<String>,
    /// The settled answer.
    pub answer: Value,
    /// The checker's failures and notes.
    pub check: Value,
    /// The cited evidence items (the desk's "근거 n").
    pub cited: Value,
    /// Its calls' cost.
    pub cost_usd: f64,
}

/// One bundle as it was sent (정민님 2026-11-03: a local model's verdict on the very input Opus
/// read, compared without asking Opus again): its text by its facts hash, once.
#[derive(Clone, Debug)]
pub struct BundleRow<'a> {
    pub facts_hash: &'a str,
    /// `MARKET_READ` or `CANDIDATE_REVIEW`.
    pub kind: &'a str,
    pub market: &'a str,
    pub session: &'a str,
    pub symbol: &'a str,
    pub setup: &'a str,
    pub stored_at_us: i64,
    pub text: &'a str,
}

/// Stores a bundle's text under its facts hash; one already stored is kept.
///
/// # Errors
///
/// The write fails.
pub fn save_bundle(conn: &Connection, row: &BundleRow<'_>) -> Result<(), String> {
    conn.execute(
        "INSERT OR IGNORE INTO bundles (facts_hash, kind, market, session, symbol, setup, \
         stored_at_us, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.facts_hash,
            row.kind,
            row.market,
            row.session,
            row.symbol,
            row.setup,
            row.stored_at_us,
            row.text,
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("bundles: {e}"))
}

/// Stores the prompt texts of `prompt_revision` (`SelectConfig::prompts`) once.
///
/// # Errors
///
/// The write fails.
pub fn save_prompts(
    conn: &Connection,
    prompt_revision: &str,
    at_us: i64,
    prompts: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let json = serde_json::to_string(prompts).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT OR IGNORE INTO prompt_texts (prompt_revision, stored_at_us, prompts_json) \
         VALUES (?1, ?2, ?3)",
        params![prompt_revision, at_us, json],
    )
    .map(|_| ())
    .map_err(|e| format!("prompt_texts: {e}"))
}

/// Stores `row`.
///
/// # Errors
///
/// The write fails.
pub fn insert_review(conn: &Connection, row: &ReviewRow) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO reviews (review_id, kind, run_id, market, session, symbol, setup, \
         scenario_id, scenario_rev, facts_hash, model, prompt_revision, decided_at_us, \
         final_grade, rank, confidence, answer_json, check_json, cited_json, cost_usd) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
         ?18, ?19, ?20)",
        params![
            row.review_id,
            row.kind,
            row.run_id,
            row.market,
            row.session,
            row.symbol,
            row.setup,
            row.scenario_id,
            row.scenario_rev,
            row.facts_hash,
            row.model,
            row.prompt_revision,
            row.decided_at_us,
            row.final_grade,
            row.rank,
            row.confidence,
            row.answer.to_string(),
            row.check.to_string(),
            row.cited.to_string(),
            row.cost_usd,
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("검수를 쓰지 못함 — {e}"))
}

/// One AI adjustment as decided (OVERHAUL-1103 O-28, module doc): the scenario's plan and the AI's,
/// written once when the review is decided.
#[derive(Clone, Debug, PartialEq)]
pub struct CounterfactualRow {
    /// The candidate review's id.
    pub review_id: String,
    /// `KR` · `US`.
    pub market: String,
    /// `YYYY-MM-DD`.
    pub session: String,
    /// The symbol.
    pub symbol: String,
    /// The setup.
    pub setup: String,
    /// The scenario reviewed.
    pub scenario_id: String,
    /// Its revision.
    pub scenario_rev: i64,
    /// The scenario's candidate (the runner's `ENTRY` note names it — the lot link's key).
    pub candidate_id: Option<String>,
    /// When decided (UTC µs).
    pub decided_at_us: i64,
    /// The checker passed the picks (`adjust::AdjustCheck::valid`).
    pub checker_valid: bool,
    /// The coordinates the picks moved (`entry` · `invalidation` · `stop` · `targets`; `[]` = none).
    pub changed: Value,
    /// The scenario's own plan: `{entry, x, stop, legs, atr, tp1, tp1_source, …}`.
    pub original_plan: Value,
    /// The plan the picks make: `{entry, x, stop, targets}`.
    pub ai_plan: Value,
}

/// Records `row` once: a review already recorded keeps its first row (a reused review is not
/// recorded again). Returns whether it was written.
///
/// # Errors
///
/// The write fails.
pub fn put_counterfactual(conn: &Connection, row: &CounterfactualRow) -> Result<bool, String> {
    conn.execute(
        "INSERT OR IGNORE INTO ai_adjust_counterfactual (review_id, market, session, symbol, \
         setup, scenario_id, scenario_rev, candidate_id, decided_at_us, checker_valid, \
         changed_json, original_plan_json, ai_plan_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            row.review_id,
            row.market,
            row.session,
            row.symbol,
            row.setup,
            row.scenario_id,
            row.scenario_rev,
            row.candidate_id,
            row.decided_at_us,
            i64::from(row.checker_valid),
            row.changed.to_string(),
            row.original_plan.to_string(),
            row.ai_plan.to_string(),
        ],
    )
    .map(|n| n > 0)
    .map_err(|e| format!("AI 조정 반사실 기록을 쓰지 못함 — {e}"))
}

/// A lot's first fill as the runner noted it (`lot_note` `ENTRY`): its candidate, lot, average
/// and instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryFill {
    /// The `ENTRY` note's `candidate`.
    pub candidate_id: String,
    /// The lot.
    pub lot_id: String,
    /// The `ENTRY` note's `avg` (a decimal string).
    pub fill_price: String,
    /// The note's instant (UTC µs).
    pub fill_at_us: i64,
}

/// Sets the lot link of every unlinked row whose candidate `fills` names, decided at or before
/// the fill (a review after the fill did not plan it) — once: a linked row is never relinked.
/// Returns the rows linked.
///
/// # Errors
///
/// The write fails.
pub fn link_fills(conn: &Connection, fills: &[EntryFill]) -> Result<usize, String> {
    let mut linked = 0;
    for fill in fills {
        linked += conn
            .execute(
                "UPDATE ai_adjust_counterfactual SET lot_id = ?1, fill_price = ?2, \
                 fill_at_us = ?3 WHERE candidate_id = ?4 AND lot_id IS NULL \
                 AND decided_at_us <= ?3",
                params![
                    fill.lot_id,
                    fill.fill_price,
                    fill.fill_at_us,
                    fill.candidate_id
                ],
            )
            .map_err(|e| format!("AI 조정 반사실에 로트를 잇지 못함 — {e}"))?;
    }
    Ok(linked)
}

/// How far back a row is still linked ([`unlinked_candidates`]): a scenario's entry lives 5
/// trading days (`queue_ttl_5_trading_days`) — 14 calendar days cover it with a margin.
pub const LINK_REACH_US: i64 = 14 * 24 * 3_600 * 1_000_000;

/// The candidates of the rows not yet linked to a lot, decided within [`LINK_REACH_US`] before
/// `now_us` (an older one's candidate has expired unfilled).
///
/// # Errors
///
/// The read fails.
pub fn unlinked_candidates(conn: &Connection, now_us: i64) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT candidate_id FROM ai_adjust_counterfactual \
             WHERE lot_id IS NULL AND candidate_id IS NOT NULL AND decided_at_us >= ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([now_us.saturating_sub(LINK_REACH_US)], |r| {
            r.get::<_, String>(0)
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReviewRow> {
    let json = |i: usize| -> rusqlite::Result<Value> {
        let text: String = r.get(i)?;
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    };
    Ok(ReviewRow {
        review_id: r.get(0)?,
        kind: r.get(1)?,
        run_id: r.get(2)?,
        market: r.get(3)?,
        session: r.get(4)?,
        symbol: r.get(5)?,
        setup: r.get(6)?,
        scenario_id: r.get(7)?,
        scenario_rev: r.get(8)?,
        facts_hash: r.get(9)?,
        model: r.get(10)?,
        prompt_revision: r.get(11)?,
        decided_at_us: r.get(12)?,
        final_grade: r.get(13)?,
        rank: r.get(14)?,
        confidence: r.get(15)?,
        answer: json(16)?,
        check: json(17)?,
        cited: json(18)?,
        cost_usd: r.get(19)?,
    })
}

const COLUMNS: &str = "review_id, kind, run_id, market, session, symbol, setup, scenario_id, \
    scenario_rev, facts_hash, model, prompt_revision, decided_at_us, final_grade, rank, \
    confidence, answer_json, check_json, cited_json, cost_usd";

/// The newest candidate review of the same `(market, symbol, setup, scenario id)` by the same model
/// and prompts — reused without a call (정민님 2026-11-01: "새로운 셋업 없을 때에는 ai해석 매번
/// 업데이트할 필요가 없기 때문. 무효화되지 않는 이상 ai해석 계속 남아도됨"). A new setup is another key and
/// an invalidated scenario's successor another scenario id; a revision of the same scenario
/// (strengthened, weakened, the next support) keeps the review.
///
/// # Errors
///
/// The read fails.
pub fn reusable(
    conn: &Connection,
    market: &str,
    symbol: &str,
    setup: &str,
    scenario_id: &str,
    model: &str,
    prompt_revision: &str,
) -> Result<Option<ReviewRow>, String> {
    conn.query_row(
        &format!(
            "SELECT {COLUMNS} FROM reviews WHERE kind = 'CANDIDATE_REVIEW' AND market = ?1 \
             AND symbol = ?2 AND setup = ?3 AND scenario_id = ?4 \
             AND model = ?5 AND prompt_revision = ?6 ORDER BY decided_at_us DESC LIMIT 1"
        ),
        params![market, symbol, setup, scenario_id, model, prompt_revision],
        row_of,
    )
    .optional()
    .map_err(|e| format!("검수를 읽지 못함 — {e}"))
}

/// The newest market read of `market`'s `session`.
///
/// # Errors
///
/// The read fails.
pub fn market_read(
    conn: &Connection,
    market: &str,
    session: &str,
) -> Result<Option<ReviewRow>, String> {
    conn.query_row(
        &format!(
            "SELECT {COLUMNS} FROM reviews WHERE kind = 'MARKET_READ' AND market = ?1 \
             AND session = ?2 ORDER BY decided_at_us DESC LIMIT 1"
        ),
        params![market, session],
        row_of,
    )
    .optional()
    .map_err(|e| format!("시장 판독을 읽지 못함 — {e}"))
}

/// The regime (`RISK_ON` · `NEUTRAL` · `RISK_OFF`) of `market`'s newest market read decided at or
/// before `at_us` — the read a candidate review of that instant was given (its facts carry the
/// session's read). `None` = no read then, or one without a regime.
///
/// # Errors
///
/// The read fails.
pub fn regime_at(conn: &Connection, market: &str, at_us: i64) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT answer_json FROM reviews WHERE kind = 'MARKET_READ' AND market = ?1 \
         AND decided_at_us <= ?2 ORDER BY decided_at_us DESC LIMIT 1",
        params![market, at_us],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(|e| format!("시장 판독을 읽지 못함 — {e}"))
    .map(|answer| {
        answer
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|answer| answer["regime"].as_str().map(str::to_owned))
    })
}

/// The market's newest market read, whatever its session (the desk's insight states the session
/// it read).
///
/// # Errors
///
/// The read fails.
pub fn newest_market_read(conn: &Connection, market: &str) -> Result<Option<ReviewRow>, String> {
    conn.query_row(
        &format!(
            "SELECT {COLUMNS} FROM reviews WHERE kind = 'MARKET_READ' AND market = ?1 \
             ORDER BY decided_at_us DESC LIMIT 1"
        ),
        params![market],
        row_of,
    )
    .optional()
    .map_err(|e| format!("시장 판독을 읽지 못함 — {e}"))
}

/// Records a run's start.
///
/// # Errors
///
/// The write fails.
pub fn start_run(
    conn: &Connection,
    run_id: &str,
    market: &str,
    session: &str,
    at_us: i64,
    model: &str,
    prompt_revision: &str,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO runs (run_id, market, session, started_at_us, status, model, prompt_revision) \
         VALUES (?1, ?2, ?3, ?4, 'RUNNING', ?5, ?6)",
        params![run_id, market, session, at_us, model, prompt_revision],
    )
    .map(|_| ())
    .map_err(|e| format!("실행을 쓰지 못함 — {e}"))
}

/// Records a run's end.
///
/// # Errors
///
/// The write fails.
pub fn finish_run(
    conn: &Connection,
    run_id: &str,
    at_us: i64,
    status: &str,
    summary: &Value,
) -> Result<(), String> {
    conn.execute(
        "UPDATE runs SET finished_at_us = ?2, status = ?3, summary_json = ?4 WHERE run_id = ?1",
        params![run_id, at_us, status, summary.to_string()],
    )
    .map(|_| ())
    .map_err(|e| format!("실행을 쓰지 못함 — {e}"))
}

// ── the desk's reads (read-only: the desk never creates or writes the store) ──

/// The store at `path` opened read-only for the desk, `None` when there is none (the batch never
/// ran on this machine — never created here, so "no run yet" stays visible).
///
/// # Errors
///
/// The file does not open, or holds another schema.
pub fn open_read(path: &Path) -> Result<Option<Connection>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{}: 열지 못함 — {e}", path.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    let schema: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    match schema.as_deref() {
        Some(STORE_SCHEMA) => Ok(Some(conn)),
        other => Err(format!(
            "{}: schema {} ≠ {STORE_SCHEMA}",
            path.display(),
            other.unwrap_or("(없음)")
        )),
    }
}

/// One run as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRow {
    /// The run.
    pub run_id: String,
    /// When it started (UTC µs).
    pub started_at_us: i64,
    /// When it ended (UTC µs), `None` while it runs (or when it died before its end).
    pub finished_at_us: Option<i64>,
    /// `RUNNING` · `COMPLETE` · `PARTIAL` · `FAILED`.
    pub status: String,
    /// Its end summary (`AI_SELECT_DONE`), when it ended.
    pub summary: Value,
}

/// The runs of `market`'s `session`, newest start first.
///
/// # Errors
///
/// The read fails.
pub fn runs(conn: &Connection, market: &str, session: &str) -> Result<Vec<RunRow>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT run_id, started_at_us, finished_at_us, status, summary_json FROM runs \
             WHERE market = ?1 AND session = ?2 ORDER BY started_at_us DESC, run_id DESC LIMIT 20",
        )
        .map_err(|e| format!("실행 기록을 읽지 못함 — {e}"))?;
    let rows = stmt
        .query_map(params![market, session], |r| {
            let summary: Option<String> = r.get(4)?;
            Ok(RunRow {
                run_id: r.get(0)?,
                started_at_us: r.get(1)?,
                finished_at_us: r.get(2)?,
                status: r.get(3)?,
                summary: summary
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Value::Null),
            })
        })
        .map_err(|e| format!("실행 기록을 읽지 못함 — {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("실행 기록을 읽지 못함 — {e}"))
}

/// The newest run of `market` of any session (`finished` = only one that ended), with its session.
///
/// # Errors
///
/// The read fails.
pub fn newest_run(
    conn: &Connection,
    market: &str,
    finished: bool,
) -> Result<Option<(String, RunRow)>, String> {
    let filter = if finished {
        "AND status <> 'RUNNING'"
    } else {
        ""
    };
    conn.query_row(
        &format!(
            "SELECT session, run_id, started_at_us, finished_at_us, status, summary_json FROM runs \
             WHERE market = ?1 {filter} ORDER BY started_at_us DESC, run_id DESC LIMIT 1"
        ),
        params![market],
        |r| {
            let summary: Option<String> = r.get(5)?;
            Ok((
                r.get::<_, String>(0)?,
                RunRow {
                    run_id: r.get(1)?,
                    started_at_us: r.get(2)?,
                    finished_at_us: r.get(3)?,
                    status: r.get(4)?,
                    summary: summary
                        .and_then(|text| serde_json::from_str(&text).ok())
                        .unwrap_or(Value::Null),
                },
            ))
        },
    )
    .optional()
    .map_err(|e| format!("실행 기록을 읽지 못함 — {e}"))
}

/// The stored answer `review_id`.
///
/// # Errors
///
/// The read fails.
pub fn review(conn: &Connection, review_id: &str) -> Result<Option<ReviewRow>, String> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM reviews WHERE review_id = ?1"),
        params![review_id],
        row_of,
    )
    .optional()
    .map_err(|e| format!("검수를 읽지 못함 — {e}"))
}

/// The list line (`one_line`) of each candidate review of `ids` that the store holds.
///
/// # Errors
///
/// The read fails.
pub fn one_lines(
    conn: &Connection,
    ids: &[&str],
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut out = std::collections::BTreeMap::new();
    let mut stmt = conn
        .prepare(
            "SELECT json_extract(answer_json, '$.review.one_line') FROM reviews \
             WHERE review_id = ?1 AND kind = 'CANDIDATE_REVIEW'",
        )
        .map_err(|e| format!("검수를 읽지 못함 — {e}"))?;
    for id in ids {
        let line: Option<Option<String>> = stmt
            .query_row(params![id], |r| r.get(0))
            .optional()
            .map_err(|e| format!("검수를 읽지 못함 — {e}"))?;
        if let Some(Some(line)) = line {
            out.insert((*id).to_owned(), line);
        }
    }
    Ok(out)
}

/// The newest PM pass of `market`'s `session` decided at or before `at_us` (the pass of the run
/// that wrote a verdict row ends before the row's instant).
///
/// # Errors
///
/// The read fails.
pub fn pm_pass_before(
    conn: &Connection,
    market: &str,
    session: &str,
    at_us: i64,
) -> Result<Option<ReviewRow>, String> {
    conn.query_row(
        &format!(
            "SELECT {COLUMNS} FROM reviews WHERE kind = 'PM_PASS' AND market = ?1 \
             AND session = ?2 AND decided_at_us <= ?3 ORDER BY decided_at_us DESC LIMIT 1"
        ),
        params![market, session, at_us],
        row_of,
    )
    .optional()
    .map_err(|e| format!("PM 검토를 읽지 못함 — {e}"))
}

/// The PM pass's verdict on one final candidate (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PmVerdict {
    /// `KR` · `US`.
    pub market: String,
    /// `YYYY-MM-DD`.
    pub session: String,
    /// The symbol.
    pub symbol: String,
    /// The setup.
    pub setup: String,
    /// The scenario of the review judged.
    pub scenario_id: String,
    /// Kept a final candidate (`false` = demoted to `WATCH`).
    pub keep: bool,
    /// The candidate review the pass judged.
    pub review_id: String,
    /// The PM pass (`PM_PASS` review).
    pub pm_review_id: String,
    /// Its run.
    pub run_id: String,
    /// When the pass decided (UTC µs).
    pub decided_at_us: i64,
}

/// Stores `rows`, each replacing the verdict held of its key (the latest pass decides).
///
/// # Errors
///
/// The write fails (nothing of `rows` is kept).
pub fn put_pm_verdicts(conn: &Connection, rows: &[PmVerdict]) -> Result<(), String> {
    let fail = |e: rusqlite::Error| format!("PM 판정을 쓰지 못함 — {e}");
    let tx = conn.unchecked_transaction().map_err(fail)?;
    for row in rows {
        tx.execute(
            "INSERT OR REPLACE INTO pm_verdicts (market, session, symbol, setup, scenario_id, \
             keep, review_id, pm_review_id, run_id, decided_at_us) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                row.market,
                row.session,
                row.symbol,
                row.setup,
                row.scenario_id,
                i64::from(row.keep),
                row.review_id,
                row.pm_review_id,
                row.run_id,
                row.decided_at_us,
            ],
        )
        .map_err(fail)?;
    }
    tx.commit().map_err(fail)
}

/// The verdict held of `(market, session, symbol, setup, scenario_id)`, `None` when no PM pass
/// judged it.
///
/// # Errors
///
/// The read fails.
pub fn pm_verdict(
    conn: &Connection,
    market: &str,
    session: &str,
    symbol: &str,
    setup: &str,
    scenario_id: &str,
) -> Result<Option<PmVerdict>, String> {
    conn.query_row(
        "SELECT market, session, symbol, setup, scenario_id, keep, review_id, pm_review_id, \
         run_id, decided_at_us FROM pm_verdicts WHERE market = ?1 AND session = ?2 \
         AND symbol = ?3 AND setup = ?4 AND scenario_id = ?5",
        params![market, session, symbol, setup, scenario_id],
        |r| {
            Ok(PmVerdict {
                market: r.get(0)?,
                session: r.get(1)?,
                symbol: r.get(2)?,
                setup: r.get(3)?,
                scenario_id: r.get(4)?,
                keep: r.get::<_, i64>(5)? != 0,
                review_id: r.get(6)?,
                pm_review_id: r.get(7)?,
                run_id: r.get(8)?,
                decided_at_us: r.get(9)?,
            })
        },
    )
    .optional()
    .map_err(|e| format!("PM 판정을 읽지 못함 — {e}"))
}

/// A run's lock older than this is a dead run's ([`lock_day`]) [U]: a run ends by its session's
/// deadline, and the evening and morning runs take minutes.
pub const LOCK_STALE_S: u64 = 2 * 60 * 60;

/// The lock beside the runner file `day` (`<M>-<YYYY-MM-DD>.lock`; the runner and the measurement
/// read only `<M>-<YYYY-MM-DD>.json`).
#[must_use]
pub fn lock_path(day: &Path) -> PathBuf {
    day.with_extension("lock")
}

/// One run's hold on a market-session's runner file ([`lock_day`]): removed when dropped — only
/// while it still holds this run's words (a lock taken over as stale is another run's).
#[derive(Debug)]
pub struct DayLock {
    path: PathBuf,
    owner: String,
}

impl DayLock {
    /// The lock file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for DayLock {
    fn drop(&mut self) {
        if std::fs::read_to_string(&self.path).is_ok_and(|text| text == self.owner) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// A stale lock [`lock_day`] took over: what it held and how old it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleLock {
    /// The dead run's words (`<run id> pid=<n>`).
    pub held: String,
    /// Its age, seconds.
    pub age_s: u64,
}

fn create_lock(path: &Path, owner: &str) -> std::io::Result<DayLock> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let written = file
        .write_all(owner.as_bytes())
        .and_then(|()| file.sync_all());
    // Closed before it is held: Windows removes no file a handle keeps open.
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(DayLock {
        path: path.to_owned(),
        owner: owner.to_owned(),
    })
}

/// Takes the lock of the runner file `day` for the run `owner` (module doc): created exclusively;
/// held by a run younger than [`LOCK_STALE_S`] = refused (`AI_SELECT_LOCKED`); older = taken over,
/// the [`StaleLock`] returned for the caller to say.
///
/// # Errors
///
/// `AI_SELECT_LOCKED: …` while another run holds it, or the lock file cannot be made.
pub fn lock_day(day: &Path, owner: &str) -> Result<(DayLock, Option<StaleLock>), String> {
    let path = lock_path(day);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let refused = |e: std::io::Error| format!("{}: 잠금을 만들지 못함 — {e}", path.display());
    match create_lock(&path, owner) {
        Ok(lock) => return Ok((lock, None)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(refused(e)),
    }
    let held = std::fs::read_to_string(&path).unwrap_or_default();
    let age = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(|at| at.elapsed().unwrap_or(Duration::ZERO));
    let Some(age) = age.filter(|age| age.as_secs() >= LOCK_STALE_S) else {
        return Err(format!(
            "AI_SELECT_LOCKED: {} — 같은 시장·세션의 다른 실행이 잡고 있음 ({}; {})",
            path.display(),
            held.trim(),
            age.map_or_else(
                || "잠금 시각을 읽지 못함".to_owned(),
                |age| format!("{}초 전", age.as_secs())
            )
        ));
    };
    std::fs::remove_file(&path)
        .map_err(|e| format!("{}: 낡은 잠금을 지우지 못함 — {e}", path.display()))?;
    match create_lock(&path, owner) {
        Ok(lock) => Ok((
            lock,
            Some(StaleLock {
                held: held.trim().to_owned(),
                age_s: age.as_secs(),
            }),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(format!(
            "AI_SELECT_LOCKED: {} — 낡은 잠금을 다른 실행이 먼저 이어받음",
            path.display()
        )),
        Err(e) => Err(refused(e)),
    }
}

/// The runner file of `market`'s `session` below `root` — the one path the runner reads
/// (`stock_strategy::playbook::ai_selection::file_path` under `<root>/data/state`).
#[must_use]
pub fn day_path(root: &Path, market: &str, session: &str) -> PathBuf {
    stock_strategy::playbook::ai_selection::file_path(
        &root.join("data").join("state"),
        market,
        session,
    )
}

/// The runner file as it stands, `None` when there is none.
///
/// # Errors
///
/// A file that does not read or parse.
pub fn read_day(path: &Path) -> Result<Option<AiSelectionFile>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => AiSelectionFile::parse(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes `file` whole at `path` through a temporary file and a rename (the runner reads it by
/// its modified time and never sees half of it).
///
/// # Errors
///
/// The file does not check or the write fails.
pub fn write_day(path: &Path, file: &AiSelectionFile) -> Result<(), String> {
    file.check()?;
    let dir = path
        .parent()
        .ok_or_else(|| format!("{}: 폴더 없음", path.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_strategy::playbook::ai_selection::{
        AiConfidence, AiFinalGrade, AiRunStatus, AiSelectionRow, SCHEMA,
    };

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aisel-store-{name}-{}-{}",
            std::process::id(),
            crate::report::worker::now_us()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn review(id: &str, rev: i64, prompt: &str, at: i64) -> ReviewRow {
        ReviewRow {
            review_id: id.into(),
            kind: "CANDIDATE_REVIEW".into(),
            run_id: "run".into(),
            market: "KR".into(),
            session: "2026-11-02".into(),
            symbol: "005930".into(),
            setup: "PB_PULL".into(),
            scenario_id: "SCN:x".into(),
            scenario_rev: rev,
            facts_hash: "h".into(),
            model: "claude-opus-5-5".into(),
            prompt_revision: prompt.into(),
            decided_at_us: at,
            final_grade: Some("FINAL".into()),
            rank: Some(1),
            confidence: Some("HIGH".into()),
            answer: serde_json::json!({"one_line": "x"}),
            check: serde_json::json!({}),
            cited: serde_json::json!([]),
            cost_usd: 0.07,
        }
    }

    /// 정민님 2026-11-03: the bundle sent and the prompt texts are kept once each, by their facts
    /// hash and prompt revision — the first stands.
    #[test]
    fn a_bundle_and_the_prompts_are_kept_once() {
        let dir = temp("bundles");
        let conn = open_path(&dir.join("s.sqlite")).expect("open");
        let row = |text: &'static str| BundleRow {
            facts_hash: "h1",
            kind: "CANDIDATE_REVIEW",
            market: "KR",
            session: "2026-11-03",
            symbol: "005930",
            setup: "PB_PULL",
            stored_at_us: 7,
            text,
        };
        save_bundle(&conn, &row("first")).expect("first");
        save_bundle(&conn, &row("second")).expect("again");
        let kept: (String, i64) = conn
            .query_row("SELECT text, count(*) FROM bundles", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .expect("row");
        assert_eq!(kept, ("first".to_owned(), 1));
        let prompts =
            std::collections::BTreeMap::from([("candidate_review".to_owned(), "do".to_owned())]);
        save_prompts(&conn, "ai-selection.abc", 7, &prompts).expect("prompts");
        save_prompts(&conn, "ai-selection.abc", 8, &prompts).expect("again");
        let stored: (String, i64) = conn
            .query_row("SELECT prompts_json, count(*) FROM prompt_texts", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .expect("prompts row");
        assert_eq!(stored, (r#"{"candidate_review":"do"}"#.to_owned(), 1));
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_review_is_reused_only_on_its_own_key_model_and_prompts() {
        let dir = temp("reuse");
        let conn = open_path(&dir.join("s.sqlite")).expect("open");
        insert_review(&conn, &review("a", 2, "p1", 10)).expect("a");
        insert_review(&conn, &review("b", 2, "p1", 20)).expect("b");
        // A later revision of the same scenario is the same key (정민님: not invalidated = kept).
        insert_review(&conn, &review("c", 3, "p1", 30)).expect("c");
        let hit = reusable(
            &conn,
            "KR",
            "005930",
            "PB_PULL",
            "SCN:x",
            "claude-opus-5-5",
            "p1",
        )
        .expect("read")
        .expect("hit");
        assert_eq!(hit.review_id, "c");
        assert_eq!(hit.answer["one_line"], "x");
        for (scenario, prompt, model) in [
            ("SCN:y", "p1", "claude-opus-5-5"),
            ("SCN:x", "p2", "claude-opus-5-5"),
            ("SCN:x", "p1", "claude-sonnet-5-5"),
        ] {
            assert!(
                reusable(&conn, "KR", "005930", "PB_PULL", scenario, model, prompt)
                    .expect("read")
                    .is_none()
            );
        }
        drop(conn);
        // Reopening keeps the schema.
        assert!(open_path(&dir.join("s.sqlite")).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_day_file_is_written_whole_and_reads_back() {
        let dir = temp("day");
        let path = day_path(&dir, "KR", "2026-11-02");
        // The runner's path (`ai_selection::file_path` under `data/state`) and this module's
        // directory name the same file.
        assert_eq!(path, dir.join(DAY_DIR).join("KR-2026-11-02.json"));
        assert!(read_day(&path).expect("none").is_none());
        let file = AiSelectionFile {
            schema: SCHEMA.into(),
            market: "KR".into(),
            session: "2026-11-02".into(),
            run_id: "run".into(),
            produced_at_ns: 5,
            model: "claude-opus-5-5".into(),
            prompt_revision: "p".into(),
            status: AiRunStatus::Complete,
            rows: vec![AiSelectionRow {
                symbol: "005930".into(),
                setup: "PB_PULL".into(),
                strategies: vec!["S06@1.6.0".into()],
                final_grade: AiFinalGrade::Final,
                rank: Some(1),
                confidence: AiConfidence::High,
                decided_at_ns: 5,
                review_id: "a".into(),
                bundle_hash: "h".into(),
                earnings_view: None,
            }],
            missing: vec![],
        };
        write_day(&path, &file).expect("write");
        assert_eq!(read_day(&path).expect("read"), Some(file.clone()));
        // A file that does not check is not written.
        let mut bad = file;
        bad.rows[0].rank = None;
        assert!(write_day(&path, &bad).is_err());
        assert!(read_day(&path).expect("read").is_some());
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().expect("p"))
            .expect("dir")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pm(symbol: &str, scenario: &str, keep: bool, at: i64) -> PmVerdict {
        PmVerdict {
            market: "KR".into(),
            session: "2026-11-03".into(),
            symbol: symbol.into(),
            setup: "PB_PULL".into(),
            scenario_id: scenario.into(),
            keep,
            review_id: format!("rv-{symbol}"),
            pm_review_id: format!("pm-{at}"),
            run_id: format!("run-{at}"),
            decided_at_us: at,
        }
    }

    /// 11-02 audit: the PM pass's verdict is kept per (market, session, symbol, setup, scenario);
    /// the latest pass replaces it; another scenario or session holds none.
    fn counterfactual(id: &str, candidate: &str, at: i64) -> CounterfactualRow {
        CounterfactualRow {
            review_id: id.into(),
            market: "US".into(),
            session: "2026-11-04".into(),
            symbol: "NVDA".into(),
            setup: "C2_MA20_PULLBACK".into(),
            scenario_id: "SCN:a".into(),
            scenario_rev: 2,
            candidate_id: Some(candidate.into()),
            decided_at_us: at,
            checker_valid: true,
            changed: serde_json::json!(["targets"]),
            original_plan: serde_json::json!({"entry": 100.0, "x": 95.0, "stop": 92.0,
                "legs": [98.0, 96.5], "targets": [], "atr": 3.0, "tp1": null,
                "tp1_source": "RUNNER_AT_FIRST_FILL"}),
            ai_plan: serde_json::json!({"entry": 100.0, "x": 95.0, "stop": 92.0,
                "targets": [110.0]}),
        }
    }

    /// OVERHAUL-1103 O-28: a review's counterfactual row is written once — the same review again
    /// (a reused one) keeps the first; its plans are never rewritten nor deleted; the lot link is
    /// set once, only for a fill at or after the decision, never relinked.
    #[test]
    fn the_adjustment_counterfactual_is_written_once_and_linked_once() {
        let dir = temp("cf");
        let conn = open_path(&dir.join("s.sqlite")).expect("open");
        let first = counterfactual("aisel-1", "CAND:a", 1_000);
        assert!(put_counterfactual(&conn, &first).expect("put"));
        let mut again = first.clone();
        again.ai_plan = serde_json::json!({"entry": 1.0});
        assert!(
            !put_counterfactual(&conn, &again).expect("put again"),
            "kept the first"
        );
        assert!(
            put_counterfactual(&conn, &counterfactual("aisel-2", "CAND:a", 5_000)).expect("put")
        );
        let plan: String = conn
            .query_row(
                "SELECT ai_plan_json FROM ai_adjust_counterfactual WHERE review_id = 'aisel-1'",
                [],
                |r| r.get(0),
            )
            .expect("row");
        assert!(plan.contains("110"), "{plan}");
        let rewrite = conn.execute(
            "UPDATE ai_adjust_counterfactual SET ai_plan_json = '{}' WHERE review_id = 'aisel-1'",
            [],
        );
        assert!(rewrite.is_err(), "the plan is written once");
        let delete = conn.execute("DELETE FROM ai_adjust_counterfactual", []);
        assert!(delete.is_err(), "append-only");
        assert_eq!(
            unlinked_candidates(&conn, 6_000).expect("unlinked"),
            ["CAND:a"]
        );
        assert!(
            unlinked_candidates(&conn, 6_000 + LINK_REACH_US)
                .expect("unlinked")
                .is_empty(),
            "past the reach"
        );

        // The fill at 3,000 links the review decided at 1,000, not the one decided after it.
        let fill = EntryFill {
            candidate_id: "CAND:a".into(),
            lot_id: "lot-1".into(),
            fill_price: "99.5".into(),
            fill_at_us: 3_000,
        };
        assert_eq!(
            link_fills(&conn, std::slice::from_ref(&fill)).expect("link"),
            1
        );
        let linked: (Option<String>, Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT lot_id, fill_price, fill_at_us FROM ai_adjust_counterfactual \
                 WHERE review_id = 'aisel-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("row");
        assert_eq!(
            linked,
            (Some("lot-1".into()), Some("99.5".into()), Some(3_000))
        );
        let later: Option<String> = conn
            .query_row(
                "SELECT lot_id FROM ai_adjust_counterfactual WHERE review_id = 'aisel-2'",
                [],
                |r| r.get(0),
            )
            .expect("row");
        assert_eq!(later, None, "decided after the fill");
        let relink = EntryFill {
            lot_id: "lot-2".into(),
            ..fill
        };
        assert_eq!(link_fills(&conn, &[relink]).expect("relink"), 0);
        let relinked = conn.execute(
            "UPDATE ai_adjust_counterfactual SET lot_id = 'lot-9' WHERE review_id = 'aisel-1'",
            [],
        );
        assert!(relinked.is_err(), "the lot link is set once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_pm_verdict_is_kept_per_key_and_the_latest_pass_decides() {
        let dir = temp("pm");
        let conn = open_path(&dir.join("s.sqlite")).expect("open");
        put_pm_verdicts(
            &conn,
            &[
                pm("005930", "SCN:a", false, 10),
                pm("000660", "SCN:b", true, 10),
            ],
        )
        .expect("put");
        let read = |symbol: &str, scenario: &str, session: &str| {
            pm_verdict(&conn, "KR", session, symbol, "PB_PULL", scenario).expect("read")
        };
        assert_eq!(
            read("005930", "SCN:a", "2026-11-03"),
            Some(pm("005930", "SCN:a", false, 10))
        );
        assert_eq!(read("005930", "SCN:z", "2026-11-03"), None);
        assert_eq!(read("005930", "SCN:a", "2026-11-04"), None);
        put_pm_verdicts(&conn, &[pm("005930", "SCN:a", true, 20)]).expect("put");
        assert!(read("005930", "SCN:a", "2026-11-03").expect("held").keep);
        drop(conn);
        // An existing store gains the table on open; its schema stays.
        let conn = open_path(&dir.join("s.sqlite")).expect("reopen");
        assert!(
            pm_verdict(&conn, "KR", "2026-11-03", "000660", "PB_PULL", "SCN:b")
                .expect("read")
                .is_some()
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 11-02 audit: one run of a market-session at a time — a second is refused while the first
    /// holds the lock, the lock goes when the run ends, a lock older than two hours is taken over
    /// (and said), and the run whose stale lock was taken over leaves the new holder's alone.
    #[test]
    fn one_run_of_a_session_holds_its_lock_and_a_stale_one_is_taken_over() {
        use std::time::SystemTime;
        let dir = temp("lock");
        let day = day_path(&dir, "KR", "2026-11-02");
        let lock = lock_path(&day);
        assert_eq!(lock, dir.join(DAY_DIR).join("KR-2026-11-02.lock"));
        let (first, stale) = lock_day(&day, "run-a pid=1").expect("first");
        assert!(stale.is_none());
        assert_eq!(first.path(), lock.as_path());
        let held = lock_day(&day, "run-b pid=2").expect_err("held");
        assert!(held.starts_with("AI_SELECT_LOCKED"), "{held}");
        drop(first);
        assert!(!lock.exists(), "removed at the run's end");

        let (second, stale) = lock_day(&day, "run-b pid=2").expect("free again");
        assert!(stale.is_none());
        std::fs::File::options()
            .write(true)
            .open(&lock)
            .expect("open")
            .set_modified(SystemTime::now() - Duration::from_secs(3 * 60 * 60))
            .expect("modified time");
        let (third, stale) = lock_day(&day, "run-c pid=3").expect("taken over");
        let stale = stale.expect("stale");
        assert_eq!(stale.held, "run-b pid=2");
        assert!(stale.age_s >= LOCK_STALE_S, "{stale:?}");
        drop(second);
        assert_eq!(
            std::fs::read_to_string(&lock).expect("still held"),
            "run-c pid=3"
        );
        drop(third);
        assert!(!lock.exists());
        // The runner file is not the lock: a garbage runner file reads as an error (the batch
        // refuses to write over it) and is left as it is.
        std::fs::write(&day, "{not json").expect("garbage");
        assert!(read_day(&day).is_err());
        assert_eq!(std::fs::read_to_string(&day).expect("kept"), "{not json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
