//! The selection batch's own store (`data/state/ai_selection.sqlite`, `ai_selection_store.v1`) —
//! every run and every answer with the facts it cited, which the desk reads (최종 후보 · 관심 · 제외
//! with their reasons and "근거 n") — and the runner's file of a market-session
//! (`data/state/ai_selection/<M>-<YYYY-MM-DD>.json`, `stock_strategy::playbook::ai_selection`),
//! written whole through a temporary file and a rename.

use std::path::{Path, PathBuf};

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
}
