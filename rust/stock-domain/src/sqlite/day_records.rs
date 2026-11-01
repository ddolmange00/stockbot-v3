//! The day's records (runtime generation 29, `migrations/day_records.sql`,
//! FIX-1025 B6): the A/B candidates of a session with their score, weights,
//! indicators and scenario (`candidate_day`, with the grade a name later fell
//! to: [`mark_candidate_dropped`]), the C/D names
//! (`candidate_day_names`), why a lot moved (`lot_note`), and the account as
//! the broker reported it at the close (`account_day`); the gate's verdicts
//! (`candidate_day.gate_*` of an A/B candidate — [`write_candidate_gate`] —,
//! `candidate_day_gate` of a name the §2 gate left out — [`write_gate_name`])
//! and the runner's alert instants no other fact keeps (`alert_event`,
//! [`write_alert_event`]), FIX-1025 E9 · E10; and, from generation 31, the
//! corrections of a recorded account close, append-only
//! (`account_day_restatement`, [`restate_account_day`] — the close's row
//! itself is never rewritten); and, from generation 32, the stock grade the
//! entry gate judged an A/B candidate's stock on, with its basis
//! (`candidate_day.stock_grade`, `stock_grade_json`, DESK-1101 P1-1).
//!
//! **Storage layer only.** The rows are built above this crate — the card
//! from `plan::preview_card` / the standing rank's basis, the lot note from
//! the manage pass, the account from the broker query — and stored verbatim;
//! this module checks shape (codes, ranges, JSON kinds), not meaning.
//!
//! Every write takes the tick commit's `&Transaction` and writes nothing when
//! the stored row already says the same, so judging the morning again after a
//! restart leaves the rows it found ([`Written::Unchanged`]).

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::DomainError;

/// What a write call did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// No row was in the slot; this call wrote it.
    Inserted,
    /// The slot held a row this call replaced.
    Updated,
    /// The slot already held what this call would write; nothing was written.
    Unchanged,
}

/// `candidate_day.grade`: the grades that get a row.
pub const CANDIDATE_DAY_GRADES: [&str; 2] = ["A", "B"];
/// `candidate_day_names.grade`: the grades kept as names only.
pub const CANDIDATE_NAME_GRADES: [&str; 2] = ["C", "D"];
/// `candidate_day.stock_grade` codes (generation 32): the stock's own grade, strongest first, or
/// `UNGRADED` when no item of the grade's table is known.
pub const STOCK_GRADES: [&str; 5] = ["S", "A", "B", "C", "UNGRADED"];
/// `lot_note.kind` codes.
pub const LOT_NOTE_KINDS: [&str; 3] = ["ENTRY", "EXIT", "STOP_RAISE"];
/// The markets these records are kept for.
pub const MARKETS: [&str; 2] = ["KR", "US"];
/// `account_day.currency` codes.
pub const CURRENCIES: [&str; 2] = ["KRW", "USD"];

const PPM_MAX: u32 = 1_000_000;

/// One A/B candidate of a session, as written.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CandidateDay {
    /// The session's market-local trading date, `YYYY-MM-DD`.
    pub session: String,
    /// `KR` or `US`.
    pub market: String,
    pub symbol: String,
    pub strategy: String,
    pub setup: String,
    /// One of [`CANDIDATE_DAY_GRADES`].
    pub grade: String,
    /// The card's score `C`, ppm.
    pub score_ppm: u32,
    /// The story score `S`, ppm (`None` = no story beside the card).
    pub s_ppm: Option<u32>,
    /// The playbook score `P`, ppm.
    pub p_ppm: Option<u32>,
    /// The story weight `w`, ppm.
    pub w_ppm: Option<u32>,
    /// The card's per-indicator readings, a JSON array.
    pub indicators_json: String,
    /// The candidate's scenario, a JSON object (`None` = no scenario).
    pub scenario_json: Option<String>,
    /// The stock's own grade the entry gate judged the candidate on (generation 32, DESK-1101
    /// P1-1): one of [`STOCK_GRADES`]; `None` = a row written before generation 32. A change of
    /// it is a rewrite of the row, as a change of `grade` is ([`write_candidate_day`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock_grade: Option<String>,
    /// The stock grade's basis, a JSON object — stated with `stock_grade`, `None` with it. Its
    /// drift within the same grade is no rewrite, as a score's within its grade is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stock_grade_json: Option<String>,
}

/// A stored [`CandidateDay`] with its first and last write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCandidateDay {
    pub row: CandidateDay,
    pub first_seen_ns: i64,
    pub updated_ns: i64,
    /// The grade the name fell to after it was judged A/B ([`mark_candidate_dropped`]), the
    /// latest one; `None` while it is A/B.
    pub last_grade: Option<String>,
    /// When it first fell out of A/B; `None` while it is A/B.
    pub downgraded_ns: Option<i64>,
    /// The gate preview's verdict of the candidate ([`write_candidate_gate`]); `None` until the
    /// runner previewed it.
    pub gate: Option<GateVerdict>,
}

/// `candidate_day.gate_verdict` codes.
pub const GATE_VERDICTS: [&str; 3] = ["PASS", "REFUSED", "NOT_PREVIEWED"];

/// The planner's gate preview of an A/B candidate (`candidate_day.gate_*`, FIX-1025 E9).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GateVerdict {
    /// One of [`GATE_VERDICTS`].
    pub verdict: String,
    /// The verdict without its numbers and words — what a change is judged on.
    pub codes: String,
    /// The verdict's words and numbers, the candidate and the account: a JSON object.
    pub detail_json: String,
    /// When the verdict was judged.
    pub at_ns: i64,
}

/// The gate verdict of the candidate in a `candidate_day` slot, as the tick states it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CandidateGate {
    pub session: String,
    pub market: String,
    pub symbol: String,
    pub strategy: String,
    pub gate: GateVerdict,
}

/// Writes the gate verdict of the slot's candidate: `None` when the slot holds no row (a name not
/// A/B that session — its verdict has no document), [`Written::Unchanged`] when the stored verdict
/// has the same codes (the numbers of a verdict that stays are not a new record), else the four
/// gate columns are replaced. The card's columns and `updated_ns` never move.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed verdict; [`DomainError::Sqlite`] for any other
/// SQLite failure.
pub fn write_candidate_gate(
    tx: &Transaction<'_>,
    gate: &CandidateGate,
) -> Result<Option<Written>, DomainError> {
    require_date(&gate.session, "candidate_day.session")?;
    require_code(&gate.market, &MARKETS, "candidate_day.market")?;
    require_code(
        &gate.gate.verdict,
        &GATE_VERDICTS,
        "candidate_day.gate_verdict",
    )?;
    require_text(&gate.gate.codes, 512, "candidate_day.gate_codes")?;
    require_json(
        tx,
        &gate.gate.detail_json,
        JsonKind::Object,
        "candidate_day.gate_detail_json",
    )?;
    require_instant(gate.gate.at_ns, "candidate_day.gate_at_ns")?;
    let stored: Option<Option<String>> = tx
        .query_row(
            "SELECT gate_codes FROM candidate_day
              WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND strategy = ?4",
            params![gate.session, gate.market, gate.symbol, gate.strategy],
            |sql| sql.get(0),
        )
        .optional()?;
    let Some(stored) = stored else {
        return Ok(None);
    };
    if stored.as_deref() == Some(gate.gate.codes.as_str()) {
        return Ok(Some(Written::Unchanged));
    }
    tx.execute(
        "UPDATE candidate_day
            SET gate_verdict = ?5, gate_codes = ?6, gate_detail_json = ?7, gate_at_ns = ?8
          WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND strategy = ?4",
        params![
            gate.session,
            gate.market,
            gate.symbol,
            gate.strategy,
            gate.gate.verdict,
            gate.gate.codes,
            gate.gate.detail_json,
            gate.gate.at_ns
        ],
    )?;
    Ok(Some(if stored.is_some() {
        Written::Updated
    } else {
        Written::Inserted
    }))
}

/// `candidate_day_gate.kind` codes.
pub const GATE_NAME_KINDS: [&str; 2] = ["UNIVERSE_EXCLUDED", "SETUPS_NOT_HEALTHY"];

/// The §2 gate's verdict of a session on a name that did not become a candidate
/// (`candidate_day_gate`, FIX-1025 E9).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GateName {
    pub session: String,
    pub market: String,
    /// The runner's instrument id.
    pub symbol: String,
    /// One of [`GATE_NAME_KINDS`].
    pub kind: String,
    /// The gate's code (an exclusion), or the fact's quality (a skipped lane).
    pub code: String,
    /// The gate's words, verbatim; `None` when it said none.
    pub detail: Option<String>,
    /// The package id the verdict was for; `None` when it named none.
    pub strategy: Option<String>,
    /// When it was judged.
    pub at_ns: i64,
}

/// Writes a name's verdict: inserted the first time the session sees it, rewritten when its code
/// moved, [`Written::Unchanged`] when the stored row has the same code (a repeat of the verdict
/// keeps the first instant and words).
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed row; [`DomainError::Sqlite`] for any other SQLite
/// failure.
pub fn write_gate_name(tx: &Transaction<'_>, name: &GateName) -> Result<Written, DomainError> {
    require_date(&name.session, "candidate_day_gate.session")?;
    require_code(&name.market, &MARKETS, "candidate_day_gate.market")?;
    require_text(&name.symbol, 32, "candidate_day_gate.symbol")?;
    require_code(&name.kind, &GATE_NAME_KINDS, "candidate_day_gate.kind")?;
    require_text(&name.code, 128, "candidate_day_gate.code")?;
    // The gate's words are kept as said, cut to the column's bound; none said is NULL.
    let detail = name
        .detail
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .map(|text| clip(text, 2000));
    if let Some(strategy) = &name.strategy {
        require_text(strategy, 128, "candidate_day_gate.strategy")?;
    }
    require_instant(name.at_ns, "candidate_day_gate.at_ns")?;
    let stored: Option<String> = tx
        .query_row(
            "SELECT code FROM candidate_day_gate
              WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND kind = ?4",
            params![name.session, name.market, name.symbol, name.kind],
            |sql| sql.get(0),
        )
        .optional()?;
    let written = match stored {
        Some(code) if code == name.code => return Ok(Written::Unchanged),
        Some(_) => Written::Updated,
        None => Written::Inserted,
    };
    tx.execute(
        "INSERT INTO candidate_day_gate
           (session, market, symbol, kind, code, detail, strategy, at_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (session, market, symbol, kind) DO UPDATE SET
           code = excluded.code, detail = excluded.detail, strategy = excluded.strategy,
           at_ns = excluded.at_ns",
        params![
            name.session,
            name.market,
            name.symbol,
            name.kind,
            name.code,
            detail,
            name.strategy,
            name.at_ns
        ],
    )?;
    Ok(written)
}

/// Every name verdict judged at or after `since_ns`, by instant (the newest last).
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn gate_names(conn: &Connection, since_ns: i64) -> Result<Vec<GateName>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT session, market, symbol, kind, code, detail, strategy, at_ns
           FROM candidate_day_gate WHERE at_ns >= ?1 ORDER BY at_ns, market, symbol, kind",
    )?;
    let rows = stmt.query_map(params![since_ns], |sql| {
        Ok(GateName {
            session: sql.get(0)?,
            market: sql.get(1)?,
            symbol: sql.get(2)?,
            kind: sql.get(3)?,
            code: sql.get(4)?,
            detail: sql.get(5)?,
            strategy: sql.get(6)?,
            at_ns: sql.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// `alert_event.kind` codes.
pub const ALERT_EVENT_KINDS: [&str; 4] = [
    "CANDIDATE_ARMED",
    "SCENARIO_REVISED",
    "JUNK_HEALTH",
    ALERT_LIVE_APPROVAL_KIND,
];
/// A live account's ON or OFF the runtime accepted (F25 LIVE-5): written with the runtime's
/// receipt of the `LIVE_ENABLE` / `LIVE_DISABLE`, subject = the account, code = `ON` / `OFF`,
/// `detail_json` its provenance.
pub const ALERT_LIVE_APPROVAL_KIND: &str = "LIVE_APPROVAL_CHANGED";
/// The kind whose one row a session holds, rewritten when it moves (the junk census).
pub const ALERT_CENSUS_KIND: &str = "JUNK_HEALTH";

/// One runner instant no other kept fact holds (`alert_event`, FIX-1025 E10).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AlertEvent {
    pub market: String,
    /// One of [`ALERT_EVENT_KINDS`].
    pub kind: String,
    /// The candidate id, or `market:session` of a census.
    pub subject: String,
    /// The runner's instrument id; `None` for a census.
    pub symbol: Option<String>,
    pub session: String,
    pub at_ns: i64,
    pub code: String,
    /// A JSON object.
    pub detail_json: String,
}

/// Writes one alert instant. An event is a slot `(kind, subject, at_ns)` written once — the same
/// event again is [`Written::Unchanged`]; a census ([`ALERT_CENSUS_KIND`]) is its subject's one
/// row, rewritten (at its new instant) when its code or counts moved.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed row; [`DomainError::Sqlite`] for any other SQLite
/// failure.
pub fn write_alert_event(tx: &Transaction<'_>, event: &AlertEvent) -> Result<Written, DomainError> {
    require_code(&event.market, &MARKETS, "alert_event.market")?;
    require_code(&event.kind, &ALERT_EVENT_KINDS, "alert_event.kind")?;
    require_text(&event.subject, 512, "alert_event.subject")?;
    if let Some(symbol) = &event.symbol {
        require_text(symbol, 32, "alert_event.symbol")?;
    }
    require_date(&event.session, "alert_event.session")?;
    require_instant(event.at_ns, "alert_event.at_ns")?;
    require_text(&event.code, 128, "alert_event.code")?;
    require_json(
        tx,
        &event.detail_json,
        JsonKind::Object,
        "alert_event.detail_json",
    )?;
    if event.kind == ALERT_CENSUS_KIND {
        let stored: Option<(String, String)> = tx
            .query_row(
                "SELECT code, detail_json FROM alert_event WHERE kind = ?1 AND subject = ?2",
                params![event.kind, event.subject],
                |sql| Ok((sql.get(0)?, sql.get(1)?)),
            )
            .optional()?;
        let written = match stored {
            Some((code, detail)) if code == event.code && detail == event.detail_json => {
                return Ok(Written::Unchanged);
            }
            Some(_) => Written::Updated,
            None => Written::Inserted,
        };
        tx.execute(
            "DELETE FROM alert_event WHERE kind = ?1 AND subject = ?2",
            params![event.kind, event.subject],
        )?;
        insert_alert_event(tx, event)?;
        return Ok(written);
    }
    let held: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM alert_event WHERE kind = ?1 AND subject = ?2 AND at_ns = ?3)",
        params![event.kind, event.subject, event.at_ns],
        |sql| sql.get(0),
    )?;
    if held {
        return Ok(Written::Unchanged);
    }
    insert_alert_event(tx, event)?;
    Ok(Written::Inserted)
}

fn insert_alert_event(tx: &Transaction<'_>, event: &AlertEvent) -> Result<(), DomainError> {
    tx.execute(
        "INSERT INTO alert_event (market, kind, subject, symbol, session, at_ns, code, detail_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            event.market,
            event.kind,
            event.subject,
            event.symbol,
            event.session,
            event.at_ns,
            event.code,
            event.detail_json
        ],
    )?;
    Ok(())
}

/// Every alert instant of `market` at or after `since_ns`, oldest first.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn alert_events(
    conn: &Connection,
    market: &str,
    since_ns: i64,
) -> Result<Vec<AlertEvent>, DomainError> {
    read_alert_events(
        conn,
        "SELECT market, kind, subject, symbol, session, at_ns, code, detail_json
           FROM alert_event WHERE market = ?1 AND at_ns >= ?2 ORDER BY at_ns, kind, subject",
        params![market, since_ns],
    )
}

/// The alert instants of one `kind` of `market` at or after `since_ns`, oldest first — what a
/// reader of one kind reads instead of the whole window (2026-10-28: the desk's data-health model
/// read both markets' ~96,000 instants on every importer tick to find their eight junk censuses).
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn alert_events_of(
    conn: &Connection,
    market: &str,
    kind: &str,
    since_ns: i64,
) -> Result<Vec<AlertEvent>, DomainError> {
    read_alert_events(
        conn,
        "SELECT market, kind, subject, symbol, session, at_ns, code, detail_json
           FROM alert_event WHERE market = ?1 AND kind = ?3 AND at_ns >= ?2
          ORDER BY at_ns, kind, subject",
        params![market, since_ns, kind],
    )
}

/// The `alert_event` rows `sql` selects (the columns in [`AlertEvent`]'s order).
fn read_alert_events(
    conn: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
) -> Result<Vec<AlertEvent>, DomainError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(args, |sql| {
        Ok(AlertEvent {
            market: sql.get(0)?,
            kind: sql.get(1)?,
            subject: sql.get(2)?,
            symbol: sql.get(3)?,
            session: sql.get(4)?,
            at_ns: sql.get(5)?,
            code: sql.get(6)?,
            detail_json: sql.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// How long the alert instants and the name verdicts are kept: the desk's alert window.
pub const ALERT_KEEP_NS: i64 = 7 * 86_400 * 1_000_000_000;

/// Deletes the alert instants and the name verdicts older than `before_ns` (the tick that sees a
/// market's close passes `now − ALERT_KEEP_NS`); returns how many of each went.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be deleted.
pub fn prune_before(tx: &Transaction<'_>, before_ns: i64) -> Result<(usize, usize), DomainError> {
    let events = tx.execute("DELETE FROM alert_event WHERE at_ns < ?1", [before_ns])?;
    let names = tx.execute(
        "DELETE FROM candidate_day_gate WHERE at_ns < ?1",
        [before_ns],
    )?;
    Ok((events, names))
}

/// `text` cut to at most `max` characters.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Writes `row` at `at_ns`. A new candidate is inserted; a stored one is
/// rewritten only when its grade, setup, scenario or stock grade changed
/// (`updated_ns` = `at_ns`, `first_seen_ns` kept) — a score that moved within
/// its grade, or a stock grade's basis within the same stock grade, is
/// [`Written::Unchanged`] and the morning's values stay. A row stored before
/// generation 32 (no stock grade) is rewritten by the first one that states it.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed row (a stock grade not in
/// [`STOCK_GRADES`], a basis that is no JSON object, or one of the two without
/// the other) or an `at_ns` before the stored row's first write;
/// [`DomainError::Sqlite`] for any other SQLite failure.
pub fn write_candidate_day(
    tx: &Transaction<'_>,
    row: &CandidateDay,
    at_ns: i64,
) -> Result<Written, DomainError> {
    require_date(&row.session, "candidate_day.session")?;
    require_code(&row.market, &MARKETS, "candidate_day.market")?;
    require_text(&row.symbol, 32, "candidate_day.symbol")?;
    require_text(&row.strategy, 128, "candidate_day.strategy")?;
    require_text(&row.setup, 128, "candidate_day.setup")?;
    require_code(&row.grade, &CANDIDATE_DAY_GRADES, "candidate_day.grade")?;
    require_ppm(Some(row.score_ppm), "candidate_day.score_ppm")?;
    require_ppm(row.s_ppm, "candidate_day.s_ppm")?;
    require_ppm(row.p_ppm, "candidate_day.p_ppm")?;
    require_ppm(row.w_ppm, "candidate_day.w_ppm")?;
    require_json(
        tx,
        &row.indicators_json,
        JsonKind::Array,
        "candidate_day.indicators_json",
    )?;
    if let Some(scenario) = &row.scenario_json {
        require_json(
            tx,
            scenario,
            JsonKind::Object,
            "candidate_day.scenario_json",
        )?;
    }
    match (&row.stock_grade, &row.stock_grade_json) {
        (None, None) => {}
        (Some(grade), Some(basis)) => {
            require_code(grade, &STOCK_GRADES, "candidate_day.stock_grade")?;
            require_json(
                tx,
                basis,
                JsonKind::Object,
                "candidate_day.stock_grade_json",
            )?;
        }
        (Some(_), None) | (None, Some(_)) => {
            return Err(invalid(
                "candidate_day.stock_grade_json",
                "the stock grade and its basis are stated together",
            ));
        }
    }
    require_instant(at_ns, "candidate_day.updated_ns")?;

    let stored = candidate_day(tx, &row.session, &row.market, &row.symbol, &row.strategy)?;
    let Some(stored) = stored else {
        tx.execute(
            "INSERT INTO candidate_day
               (session, market, symbol, strategy, setup, grade, score_ppm, s_ppm, p_ppm,
                w_ppm, indicators_json, scenario_json, first_seen_ns, updated_ns, stock_grade,
                stock_grade_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?14, ?15)",
            params![
                row.session,
                row.market,
                row.symbol,
                row.strategy,
                row.setup,
                row.grade,
                row.score_ppm,
                row.s_ppm,
                row.p_ppm,
                row.w_ppm,
                row.indicators_json,
                row.scenario_json,
                at_ns,
                row.stock_grade,
                row.stock_grade_json
            ],
        )?;
        return Ok(Written::Inserted);
    };
    // A name that had fallen out of A/B and is A/B again is a new judgment of it, whatever the
    // card says: the row is rewritten and the drop cleared.
    let same = stored.row.grade == row.grade
        && stored.row.setup == row.setup
        && stored.row.scenario_json == row.scenario_json
        && stored.row.stock_grade == row.stock_grade
        && stored.last_grade.is_none();
    if same {
        return Ok(Written::Unchanged);
    }
    if at_ns < stored.first_seen_ns {
        return Err(invalid(
            "candidate_day.updated_ns",
            "a rewrite cannot precede the row's first write",
        ));
    }
    tx.execute(
        "UPDATE candidate_day
            SET setup = ?5, grade = ?6, score_ppm = ?7, s_ppm = ?8, p_ppm = ?9, w_ppm = ?10,
                indicators_json = ?11, scenario_json = ?12, updated_ns = ?13,
                last_grade = NULL, downgraded_ns = NULL,
                stock_grade = ?14, stock_grade_json = ?15
          WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND strategy = ?4",
        params![
            row.session,
            row.market,
            row.symbol,
            row.strategy,
            row.setup,
            row.grade,
            row.score_ppm,
            row.s_ppm,
            row.p_ppm,
            row.w_ppm,
            row.indicators_json,
            row.scenario_json,
            at_ns,
            row.stock_grade,
            row.stock_grade_json
        ],
    )?;
    Ok(Written::Updated)
}

/// Records that the session's A/B candidate in the slot has fallen to `grade` (C or D) at
/// `at_ns`: the row stays as it was judged, `last_grade` becomes `grade` and `downgraded_ns`
/// the instant of the first fall (a later fall from C to D moves only `last_grade`). `None`
/// when the slot holds no row — a name never judged A/B that session has nothing to keep;
/// [`Written::Unchanged`] when the row already says `grade`.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed key, a `grade` that is not C or D, or an
/// `at_ns` before the row's first write; [`DomainError::Sqlite`] for any other SQLite failure.
pub fn mark_candidate_dropped(
    tx: &Transaction<'_>,
    session: &str,
    market: &str,
    symbol: &str,
    strategy: &str,
    grade: &str,
    at_ns: i64,
) -> Result<Option<Written>, DomainError> {
    require_date(session, "candidate_day.session")?;
    require_code(market, &MARKETS, "candidate_day.market")?;
    require_code(grade, &CANDIDATE_NAME_GRADES, "candidate_day.last_grade")?;
    require_instant(at_ns, "candidate_day.downgraded_ns")?;
    let Some(stored) = candidate_day(tx, session, market, symbol, strategy)? else {
        return Ok(None);
    };
    if stored.last_grade.as_deref() == Some(grade) {
        return Ok(Some(Written::Unchanged));
    }
    if at_ns < stored.first_seen_ns {
        return Err(invalid(
            "candidate_day.downgraded_ns",
            "a drop cannot precede the row's first write",
        ));
    }
    tx.execute(
        "UPDATE candidate_day
            SET last_grade = ?5, downgraded_ns = coalesce(downgraded_ns, ?6)
          WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND strategy = ?4",
        params![session, market, symbol, strategy, grade, at_ns],
    )?;
    Ok(Some(Written::Updated))
}

/// The stored candidate row in its slot, if any.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the row cannot be read.
pub fn candidate_day(
    conn: &Connection,
    session: &str,
    market: &str,
    symbol: &str,
    strategy: &str,
) -> Result<Option<StoredCandidateDay>, DomainError> {
    Ok(conn
        .query_row(
            &format!(
                "{CANDIDATE_DAY_SELECT} \
                 WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND strategy = ?4"
            ),
            params![session, market, symbol, strategy],
            candidate_day_row,
        )
        .optional()?)
}

/// The newest session's row of `(market, symbol, strategy)`, if any session holds one.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the row cannot be read.
pub fn newest_candidate_day(
    conn: &Connection,
    market: &str,
    symbol: &str,
    strategy: &str,
) -> Result<Option<StoredCandidateDay>, DomainError> {
    Ok(conn
        .query_row(
            &format!(
                "{CANDIDATE_DAY_SELECT} WHERE market = ?1 AND symbol = ?2 AND strategy = ?3 \
                 ORDER BY session DESC LIMIT 1"
            ),
            params![market, symbol, strategy],
            candidate_day_row,
        )
        .optional()?)
}

/// Every candidate row of `market`'s `session`, by symbol then strategy.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn candidate_days(
    conn: &Connection,
    session: &str,
    market: &str,
) -> Result<Vec<StoredCandidateDay>, DomainError> {
    let mut stmt = conn.prepare(&format!(
        "{CANDIDATE_DAY_SELECT} WHERE session = ?1 AND market = ?2 ORDER BY symbol, strategy"
    ))?;
    let rows = stmt.query_map(params![session, market], candidate_day_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

const CANDIDATE_DAY_SELECT: &str = "SELECT session, market, symbol, strategy, setup, grade, \
     score_ppm, s_ppm, p_ppm, w_ppm, indicators_json, scenario_json, first_seen_ns, updated_ns, \
     last_grade, downgraded_ns, gate_verdict, gate_codes, gate_detail_json, gate_at_ns, \
     stock_grade, stock_grade_json \
     FROM candidate_day";

fn candidate_day_row(sql: &rusqlite::Row<'_>) -> rusqlite::Result<StoredCandidateDay> {
    let gate = match (
        sql.get::<_, Option<String>>(16)?,
        sql.get::<_, Option<String>>(17)?,
        sql.get::<_, Option<String>>(18)?,
        sql.get::<_, Option<i64>>(19)?,
    ) {
        (Some(verdict), Some(codes), Some(detail_json), Some(at_ns)) => Some(GateVerdict {
            verdict,
            codes,
            detail_json,
            at_ns,
        }),
        // The table's CHECK keeps the four together.
        _ => None,
    };
    Ok(StoredCandidateDay {
        gate,
        row: CandidateDay {
            session: sql.get(0)?,
            market: sql.get(1)?,
            symbol: sql.get(2)?,
            strategy: sql.get(3)?,
            setup: sql.get(4)?,
            grade: sql.get(5)?,
            score_ppm: sql.get(6)?,
            s_ppm: sql.get(7)?,
            p_ppm: sql.get(8)?,
            w_ppm: sql.get(9)?,
            indicators_json: sql.get(10)?,
            scenario_json: sql.get(11)?,
            stock_grade: sql.get(20)?,
            stock_grade_json: sql.get(21)?,
        },
        first_seen_ns: sql.get(12)?,
        updated_ns: sql.get(13)?,
        last_grade: sql.get(14)?,
        downgraded_ns: sql.get(15)?,
    })
}

/// The C or D names of a session.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct CandidateNames {
    pub session: String,
    pub market: String,
    /// One of [`CANDIDATE_NAME_GRADES`].
    pub grade: String,
    /// The symbols; stored sorted and distinct whatever order they come in.
    pub symbols: Vec<String>,
}

/// Writes the names of one grade at `at_ns`: inserted, rewritten when the set
/// changed, [`Written::Unchanged`] when it is the stored set.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed row; [`DomainError::Sqlite`]
/// for any other SQLite failure.
pub fn write_candidate_names(
    tx: &Transaction<'_>,
    names: &CandidateNames,
    at_ns: i64,
) -> Result<Written, DomainError> {
    require_date(&names.session, "candidate_day_names.session")?;
    require_code(&names.market, &MARKETS, "candidate_day_names.market")?;
    require_code(
        &names.grade,
        &CANDIDATE_NAME_GRADES,
        "candidate_day_names.grade",
    )?;
    require_instant(at_ns, "candidate_day_names.updated_ns")?;
    let mut symbols = names.symbols.clone();
    for symbol in &symbols {
        require_text(symbol, 32, "candidate_day_names.symbols_json")?;
    }
    symbols.sort();
    symbols.dedup();
    let symbols_json = json_string_array(&symbols);
    let stored: Option<String> = tx
        .query_row(
            "SELECT symbols_json FROM candidate_day_names
              WHERE session = ?1 AND market = ?2 AND grade = ?3",
            params![names.session, names.market, names.grade],
            |sql| sql.get(0),
        )
        .optional()?;
    let written = match stored {
        Some(stored) if stored == symbols_json => return Ok(Written::Unchanged),
        Some(_) => Written::Updated,
        None => Written::Inserted,
    };
    tx.execute(
        "INSERT INTO candidate_day_names (session, market, grade, symbols_json, updated_ns)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (session, market, grade)
         DO UPDATE SET symbols_json = excluded.symbols_json, updated_ns = excluded.updated_ns",
        params![
            names.session,
            names.market,
            names.grade,
            symbols_json,
            at_ns
        ],
    )?;
    Ok(written)
}

/// The C and D names of `market`'s `session`, by grade.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read;
/// [`DomainError::InvalidField`] for a stored list that is not an array of
/// strings.
pub fn candidate_names(
    conn: &Connection,
    session: &str,
    market: &str,
) -> Result<Vec<CandidateNames>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT names.grade, symbol.type, symbol.value
           FROM candidate_day_names AS names
           LEFT JOIN json_each(names.symbols_json) AS symbol
          WHERE names.session = ?1 AND names.market = ?2
          ORDER BY names.grade, symbol.key",
    )?;
    let rows = stmt.query_map(params![session, market], |sql| {
        Ok((
            sql.get::<_, String>(0)?,
            sql.get::<_, Option<String>>(1)?,
            sql.get::<_, rusqlite::types::Value>(2)?,
        ))
    })?;
    let mut out: Vec<CandidateNames> = Vec::new();
    for row in rows {
        let (grade, kind, value) = row?;
        if out.last().is_none_or(|names| names.grade != grade) {
            out.push(CandidateNames {
                session: session.to_string(),
                market: market.to_string(),
                grade,
                symbols: Vec::new(),
            });
        }
        let Some(names) = out.last_mut() else {
            continue;
        };
        match (kind, value) {
            // An empty list: the grade's row joins no element.
            (None, _) => {}
            (_, rusqlite::types::Value::Text(symbol)) => names.symbols.push(symbol),
            (Some(kind), _) => {
                return Err(invalid(
                    "candidate_day_names.symbols_json",
                    &format!("holds a JSON {kind}, not a symbol"),
                ));
            }
        }
    }
    Ok(out)
}

/// One note on a lot: an entry's grounds, an exit's reason or a stop raise's.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LotNote {
    pub lot_id: String,
    pub account_id: String,
    pub market: String,
    pub symbol: String,
    pub strategy: String,
    /// One of [`LOT_NOTE_KINDS`].
    pub kind: String,
    pub at_ns: i64,
    /// The rule (and its version) that said it.
    pub rule: String,
    /// What it said, the lines the desk shows.
    pub text: String,
    /// The numbers the text cites, a JSON object (`{}` when none).
    pub values_json: String,
}

/// What [`record_lot_note`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noted {
    /// The note was appended.
    Inserted,
    /// The identical note was already on record; nothing was written.
    AlreadyRecorded,
}

/// Appends one lot note. The same note again is [`Noted::AlreadyRecorded`]; a
/// different note in the same `(lot_id, kind, at_ns)` slot is refused — a note
/// is what was said at its instant.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed note or a conflicting one in
/// its slot; [`DomainError::Sqlite`] for any other SQLite failure.
pub fn record_lot_note(tx: &Transaction<'_>, note: &LotNote) -> Result<Noted, DomainError> {
    require_text(&note.lot_id, 256, "lot_note.lot_id")?;
    require_text(&note.account_id, 128, "lot_note.account_id")?;
    require_code(&note.market, &MARKETS, "lot_note.market")?;
    require_text(&note.symbol, 32, "lot_note.symbol")?;
    require_text(&note.strategy, 128, "lot_note.strategy")?;
    require_code(&note.kind, &LOT_NOTE_KINDS, "lot_note.kind")?;
    require_instant(note.at_ns, "lot_note.at_ns")?;
    require_text(&note.rule, 128, "lot_note.rule")?;
    require_text(&note.text, 4000, "lot_note.text")?;
    require_json(
        tx,
        &note.values_json,
        JsonKind::Object,
        "lot_note.values_json",
    )?;
    let stored: Option<LotNote> = tx
        .query_row(
            &format!("{LOT_NOTE_SELECT} WHERE lot_id = ?1 AND kind = ?2 AND at_ns = ?3"),
            params![note.lot_id, note.kind, note.at_ns],
            lot_note_row,
        )
        .optional()?;
    if let Some(stored) = stored {
        return if stored == *note {
            Ok(Noted::AlreadyRecorded)
        } else {
            Err(invalid(
                "lot_note.at_ns",
                "this lot already has a different note of this kind at this instant",
            ))
        };
    }
    tx.execute(
        "INSERT INTO lot_note
           (lot_id, account_id, market, symbol, strategy, kind, at_ns, rule, text, values_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            note.lot_id,
            note.account_id,
            note.market,
            note.symbol,
            note.strategy,
            note.kind,
            note.at_ns,
            note.rule,
            note.text,
            note.values_json
        ],
    )?;
    Ok(Noted::Inserted)
}

/// Every note of `lot_id`, oldest first (ties by kind).
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn lot_notes(conn: &Connection, lot_id: &str) -> Result<Vec<LotNote>, DomainError> {
    let mut stmt = conn.prepare(&format!(
        "{LOT_NOTE_SELECT} WHERE lot_id = ?1 ORDER BY at_ns, kind"
    ))?;
    let rows = stmt.query_map(params![lot_id], lot_note_row)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

const LOT_NOTE_SELECT: &str = "SELECT lot_id, account_id, market, symbol, strategy, kind, at_ns, \
     rule, text, values_json FROM lot_note";

fn lot_note_row(sql: &rusqlite::Row<'_>) -> rusqlite::Result<LotNote> {
    Ok(LotNote {
        lot_id: sql.get(0)?,
        account_id: sql.get(1)?,
        market: sql.get(2)?,
        symbol: sql.get(3)?,
        strategy: sql.get(4)?,
        kind: sql.get(5)?,
        at_ns: sql.get(6)?,
        rule: sql.get(7)?,
        text: sql.get(8)?,
        values_json: sql.get(9)?,
    })
}

/// The account at a session's close, as the broker reported it in the session's
/// first complete read after the close. Money is `raw × 10^-scale` in
/// `currency`; `None` = the broker's answer does not carry the value (never
/// written as 0).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AccountDay {
    pub session: String,
    pub account_id: String,
    pub market: String,
    /// One of [`CURRENCIES`].
    pub currency: String,
    pub scale: u8,
    pub total_eval_raw: i64,
    pub cash_raw: i64,
    pub orderable_raw: Option<i64>,
    pub realized_pnl_raw: Option<i64>,
    pub fees_raw: Option<i64>,
    pub tax_raw: Option<i64>,
    pub nav_raw: Option<i64>,
    /// The broker answer it came from — or, for a total the broker states in
    /// pieces (KIS 모의 해외), the basis: which answers' figures were added.
    pub source: String,
    /// When the broker's values were as of.
    pub as_of_ns: i64,
}

/// Writes the account's session row once: inserted, [`Written::Unchanged`]
/// when it is the stored row. The session's row is its first complete read
/// after the close (10-26 KR: an evening read states the day's fees 0), so a
/// stored row is never replaced.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed row, or any other read of a
/// session that has its row; [`DomainError::Sqlite`] for any other SQLite
/// failure.
pub fn write_account_day(tx: &Transaction<'_>, row: &AccountDay) -> Result<Written, DomainError> {
    require_date(&row.session, "account_day.session")?;
    require_text(&row.account_id, 128, "account_day.account_id")?;
    require_code(&row.market, &MARKETS, "account_day.market")?;
    require_code(&row.currency, &CURRENCIES, "account_day.currency")?;
    if row.scale > 18 {
        return Err(invalid("account_day.scale", "must be 0..=18"));
    }
    require_text(&row.source, 128, "account_day.source")?;
    require_instant(row.as_of_ns, "account_day.as_of_ns")?;
    match account_day(tx, &row.session, &row.account_id, &row.market)? {
        Some(stored) if stored == *row => return Ok(Written::Unchanged),
        Some(_) => {
            return Err(invalid(
                "account_day.session",
                "the session's first read after the close stays; another read does not replace it",
            ));
        }
        None => {}
    }
    tx.execute(
        "INSERT INTO account_day
           (session, account_id, market, currency, scale, total_eval_raw, cash_raw,
            orderable_raw, realized_pnl_raw, fees_raw, tax_raw, nav_raw, source, as_of_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            row.session,
            row.account_id,
            row.market,
            row.currency,
            row.scale,
            row.total_eval_raw,
            row.cash_raw,
            row.orderable_raw,
            row.realized_pnl_raw,
            row.fees_raw,
            row.tax_raw,
            row.nav_raw,
            row.source,
            row.as_of_ns
        ],
    )?;
    Ok(Written::Inserted)
}

/// The account's row of `session`, if any.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the row cannot be read.
pub fn account_day(
    conn: &Connection,
    session: &str,
    account_id: &str,
    market: &str,
) -> Result<Option<AccountDay>, DomainError> {
    Ok(conn
        .query_row(
            "SELECT currency, scale, total_eval_raw, cash_raw, orderable_raw, realized_pnl_raw,
                    fees_raw, tax_raw, nav_raw, source, as_of_ns
               FROM account_day WHERE session = ?1 AND account_id = ?2 AND market = ?3",
            params![session, account_id, market],
            |sql| {
                Ok(AccountDay {
                    session: session.to_string(),
                    account_id: account_id.to_string(),
                    market: market.to_string(),
                    currency: sql.get(0)?,
                    scale: sql.get(1)?,
                    total_eval_raw: sql.get(2)?,
                    cash_raw: sql.get(3)?,
                    orderable_raw: sql.get(4)?,
                    realized_pnl_raw: sql.get(5)?,
                    fees_raw: sql.get(6)?,
                    tax_raw: sql.get(7)?,
                    nav_raw: sql.get(8)?,
                    source: sql.get(9)?,
                    as_of_ns: sql.get(10)?,
                })
            },
        )
        .optional()?)
}

/// A correction of an account's recorded close (generation 31,
/// `migrations/account_day_restatement.sql`), as asked for: the close's figures as they should
/// have been, at the recorded row's scale, who approved it and why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AccountDayCorrection {
    pub session: String,
    pub account_id: String,
    pub market: String,
    pub scale: u8,
    pub total_eval_raw: i64,
    pub cash_raw: i64,
    pub orderable_raw: Option<i64>,
    /// Who approved the correction, and when — one line.
    pub approval: String,
    /// Why the recorded close was wrong — one line.
    pub cause: String,
    pub applied_at_ns: i64,
}

/// A stored correction of an account's close: its number (1, 2, … per close; the highest is the
/// one the close's readers take) and what it said.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AccountDayRestatement {
    pub restatement_no: i64,
    #[serde(flatten)]
    pub correction: AccountDayCorrection,
}

/// Appends `correction` to its close's corrections: [`Written::Inserted`] as the next number,
/// [`Written::Unchanged`] (nothing written) when the newest correction already states the same
/// figures, approval and cause — so a resumed install writes nothing again. The close's own row
/// is never touched.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed correction, a close with no recorded row, or a
/// scale other than the recorded row's; [`DomainError::Sqlite`] for any other SQLite failure.
pub fn restate_account_day(
    tx: &Transaction<'_>,
    correction: &AccountDayCorrection,
) -> Result<(Written, i64), DomainError> {
    let row = correction;
    require_date(&row.session, "account_day_restatement.session")?;
    require_text(&row.account_id, 128, "account_day_restatement.account_id")?;
    require_code(&row.market, &MARKETS, "account_day_restatement.market")?;
    require_text(&row.approval, 256, "account_day_restatement.approval")?;
    require_text(&row.cause, 1000, "account_day_restatement.cause")?;
    require_instant(row.applied_at_ns, "account_day_restatement.applied_at_ns")?;
    let Some(recorded) = account_day(tx, &row.session, &row.account_id, &row.market)? else {
        return Err(invalid(
            "account_day_restatement.session",
            "the close has no recorded row to correct",
        ));
    };
    if recorded.scale != row.scale {
        return Err(invalid(
            "account_day_restatement.scale",
            &format!("must be the recorded row's scale {}", recorded.scale),
        ));
    }
    let newest = account_day_restatements(tx, &row.session, &row.account_id, &row.market)?.pop();
    if let Some(newest) = &newest {
        let said = &newest.correction;
        if (
            said.total_eval_raw,
            said.cash_raw,
            said.orderable_raw,
            &said.approval,
            &said.cause,
        ) == (
            row.total_eval_raw,
            row.cash_raw,
            row.orderable_raw,
            &row.approval,
            &row.cause,
        ) {
            return Ok((Written::Unchanged, newest.restatement_no));
        }
    }
    let number = newest.map_or(1, |newest| newest.restatement_no + 1);
    tx.execute(
        "INSERT INTO account_day_restatement
           (session, account_id, market, restatement_no, scale, total_eval_raw, cash_raw,
            orderable_raw, approval, cause, applied_at_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            row.session,
            row.account_id,
            row.market,
            number,
            row.scale,
            row.total_eval_raw,
            row.cash_raw,
            row.orderable_raw,
            row.approval,
            row.cause,
            row.applied_at_ns
        ],
    )?;
    Ok((Written::Inserted, number))
}

/// Every correction of the account's close of `session`, oldest first (the last is the one the
/// close's readers take); empty when it has none.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn account_day_restatements(
    conn: &Connection,
    session: &str,
    account_id: &str,
    market: &str,
) -> Result<Vec<AccountDayRestatement>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT restatement_no, scale, total_eval_raw, cash_raw, orderable_raw, approval, cause,
                applied_at_ns
           FROM account_day_restatement
          WHERE session = ?1 AND account_id = ?2 AND market = ?3
          ORDER BY restatement_no",
    )?;
    let rows = stmt.query_map(params![session, account_id, market], |sql| {
        Ok(AccountDayRestatement {
            restatement_no: sql.get(0)?,
            correction: AccountDayCorrection {
                session: session.to_string(),
                account_id: account_id.to_string(),
                market: market.to_string(),
                scale: sql.get(1)?,
                total_eval_raw: sql.get(2)?,
                cash_raw: sql.get(3)?,
                orderable_raw: sql.get(4)?,
                approval: sql.get(5)?,
                cause: sql.get(6)?,
                applied_at_ns: sql.get(7)?,
            },
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

#[derive(Clone, Copy)]
enum JsonKind {
    Array,
    Object,
}

/// Checks `value` with SQLite's own JSON reader — the one the table's CHECK uses — so a value
/// the writer admits is one the CHECK admits.
fn require_json(
    conn: &Connection,
    value: &str,
    kind: JsonKind,
    field: &str,
) -> Result<(), DomainError> {
    let (want, reason) = match kind {
        JsonKind::Array => ("array", "must be a JSON array"),
        JsonKind::Object => ("object", "must be a JSON object"),
    };
    let found: Option<String> = conn.query_row(
        "SELECT CASE WHEN json_valid(?1) THEN json_type(?1) END",
        params![value],
        |sql| sql.get(0),
    )?;
    if found.as_deref() != Some(want) {
        return Err(invalid(field, reason));
    }
    Ok(())
}

/// `values` as a JSON array of strings, each escaped as RFC 8259 requires.
fn json_string_array(values: &[String]) -> String {
    let mut out = String::from("[");
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        for ch in value.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                ch if u32::from(ch) < 0x20 => {
                    out.push_str(&format!("\\u{:04x}", u32::from(ch)));
                }
                ch => out.push(ch),
            }
        }
        out.push('"');
    }
    out.push(']');
    out
}

fn require_date(value: &str, field: &str) -> Result<(), DomainError> {
    if chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_err() || value.len() != 10 {
        return Err(invalid(field, "must be a YYYY-MM-DD date"));
    }
    Ok(())
}

fn require_code(value: &str, codes: &[&str], field: &str) -> Result<(), DomainError> {
    if !codes.contains(&value) {
        return Err(invalid(field, &format!("must be one of {codes:?}")));
    }
    Ok(())
}

fn require_text(value: &str, max: usize, field: &str) -> Result<(), DomainError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "must not be blank"));
    }
    if value.chars().count() > max {
        return Err(invalid(field, &format!("must be at most {max} characters")));
    }
    Ok(())
}

fn require_ppm(value: Option<u32>, field: &str) -> Result<(), DomainError> {
    if value.is_some_and(|ppm| ppm > PPM_MAX) {
        return Err(invalid(field, "must be 0..=1000000 ppm"));
    }
    Ok(())
}

fn require_instant(value: i64, field: &str) -> Result<(), DomainError> {
    if value < 0 {
        return Err(invalid(field, "must not be negative"));
    }
    Ok(())
}

fn invalid(field: &str, reason: &str) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.to_string(),
    }
}
