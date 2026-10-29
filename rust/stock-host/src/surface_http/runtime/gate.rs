//! The runner's §2 universe gate as the runner recorded it (lead 46 2026-10-12, desk ↔ runner
//! audit `docs/research/2026-10-12-system-audit-scan.md` finding 1): what the setups screen's rows
//! and the chart's setup items say as `runner_gate`, and the eligibility code
//! [`RUNNER_GATE_EXCLUDED`]. Nothing here judges a gate: every value is a runner row.
//!
//! The rows are the runner's day records (runtime generation 29, FIX-1025 E9 — the
//! `runner_observations` files are gone): `candidate_day_gate` holds each name the gate left out
//! at a session, the candidate itself (`candidate_record`) is an admission. Read from the runner's
//! database on each request — no file is decoded; between requests only the candidates' creation
//! instants are kept (`candidate_index`: facts the table never changes, read past the kept rows),
//! to find the few whose documents a one-instrument book ([`GateBook::load_for`]) must read.
//!
//! For one instrument (its runner ids) and one session `as_of`:
//!
//! * `EXCLUDED` — a `UNIVERSE_EXCLUDED` verdict of the instrument at that session
//!   (`candidate_day_gate`), any strategy (the gate reads the instrument, not the strategy); its
//!   code and detail verbatim;
//! * `ADMITTED` — a candidate of the instrument (any state, any rule) whose detection's session is
//!   `as_of`: the runner keeps a detection only past the gate (`runner.rs` `gate_kr_discoveries`,
//!   `gate_us_discoveries`);
//! * both — the newer row wins (a gate input that became knowable later);
//! * `NOT_JUDGED` — neither: `not_judged` = [`SETUPS_NOT_HEALTHY`] when the runner recorded that
//!   its `STRUCTURE.SETUPS` fact of the instrument at that session was below `HEALTHY` (discovery
//!   skips such a lane; code = the fact's quality, detail verbatim — c2 2026-10-12); else
//!   `RUNNER_BEHIND_SESSION` when the newest session the runner's day records of the market name
//!   is before `as_of`; else `NO_SIGNAL` (no detection reached the gate);
//! * no object — the runner's database could not be read, or no deployment names the instrument;
//!   the reason says which.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, ToSql};
use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records;

use super::read::{Candidate, InstrumentMap, candidate_rows};
use super::{RuntimeConfig, at_ns, open_all};
use crate::legacy_import::SourceStatus;
use crate::surface_http::blank;

/// The eligibility code of an instrument the runner's gate left out at the item's session.
pub const RUNNER_GATE_EXCLUDED: &str = "RUNNER_GATE_EXCLUDED";
/// Candidate decisions and gate verdicts read back, ns (the screen's sessions are days old at
/// most; the runner keeps a name verdict seven days — `day_records::ALERT_KEEP_NS`).
const CANDIDATE_WINDOW_NS: i64 = 30 * 86_400 * 1_000_000_000;

/// `runner_gate.not_judged`: the runner's newest session of the market is before the item's.
pub const RUNNER_BEHIND_SESSION: &str = "RUNNER_BEHIND_SESSION";
/// `runner_gate.not_judged`: the runner judged the session but no detection of the instrument
/// reached the gate.
pub const NO_SIGNAL: &str = "NO_SIGNAL";
/// The verdict kind (and `runner_gate.not_judged`) of a lane discovery skipped because its
/// `STRUCTURE.SETUPS` fact was below `HEALTHY` (`candidate_day_gate`, code = the fact's quality,
/// detail = `STRUCTURE.SETUPS <q> as of <day>: worst bar …`).
pub const SETUPS_NOT_HEALTHY: &str = "SETUPS_NOT_HEALTHY";
/// The verdict kind of a discovery the §2 gate excluded.
const UNIVERSE_EXCLUDED: &str = "UNIVERSE_EXCLUDED";
/// Where an exclusion or a skipped lane is read from.
const GATE_SOURCE: &str = "runtime.sqlite candidate_day_gate";

/// One gate row of an instrument at a session.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    at_ns: i64,
    strategy: Option<String>,
    /// `Some((code, detail))` for an exclusion, `None` for an admission.
    excluded: Option<(String, Option<String>)>,
}

/// A [`SETUPS_NOT_HEALTHY`] row: `(at_ns, code, detail)`.
type NotHealthy = (i64, String, Option<String>);

/// What the runner's rows say about the gate, by `(market, runner instrument id)` and session.
#[derive(Clone, Debug, Default)]
pub struct GateBook {
    /// The newest gate row (exclusion or admission) per instrument and session.
    seen: HashMap<(String, String), BTreeMap<NaiveDate, Seen>>,
    /// The newest [`SETUPS_NOT_HEALTHY`] row per instrument and session: `(at_ns, code, detail)`.
    not_healthy: HashMap<(String, String), BTreeMap<NaiveDate, NotHealthy>>,
    /// The newest session any row of a market names.
    latest: HashMap<String, NaiveDate>,
    /// Why the rows could not be read (`None` = read).
    blank: Option<String>,
}

impl GateBook {
    /// The book of `config`'s deployments: the gate verdicts and the candidates of the
    /// [`CANDIDATE_WINDOW_NS`] before `now_ns`, read from each runner database now.
    pub fn load(config: &RuntimeConfig, now_ns: i64) -> Arc<GateBook> {
        GateBook::read_each(config, now_ns, |book, _, conn, instruments, since| {
            book.read_verdicts(conn, since)
                .and_then(|()| book.read_admissions(conn, instruments, since))
        })
    }

    /// The book of one instrument of `market` — `ids` its runner ids — read from each runner
    /// database now: [`GateBook::judge`] of `market` and `ids` answers as it does on
    /// [`GateBook::load`]'s whole book, at any session (`read_instrument`).
    ///
    /// 2026-10-29 (desk): the chart's runner join read the whole book for its one instrument —
    /// every gate verdict and every candidate of the 30 days, each candidate document parsed,
    /// `candidate_record` scanned whole (no index on its creation) — 1.9 s alone, 4.3 s under
    /// load, on every daily chart.
    pub fn load_for(
        config: &RuntimeConfig,
        now_ns: i64,
        market: &str,
        ids: &[String],
    ) -> Arc<GateBook> {
        GateBook::read_each(config, now_ns, |book, dir, conn, instruments, since| {
            book.read_instrument(dir, conn, instruments, since, market, ids)
        })
    }

    /// `read` of each deployment's runner database into one book, or the blank book of why the
    /// databases could not be read.
    fn read_each(
        config: &RuntimeConfig,
        now_ns: i64,
        mut read: impl FnMut(
            &mut GateBook,
            &Path,
            &Connection,
            &InstrumentMap,
            i64,
        ) -> Result<(), String>,
    ) -> Arc<GateBook> {
        if !config.configured() {
            return Arc::new(GateBook::blank(
                "러너 상태 폴더가 지정되지 않음 — 러너 관문 결과를 읽지 않음",
            ));
        }
        let opened = open_all(config);
        if !opened.instruments.configured() {
            return Arc::new(GateBook::blank(
                "배포 설정(--shadow-config) 없음 — 러너 관문 결과를 잇지 못함",
            ));
        }
        let unread: Vec<String> = opened
            .files
            .iter()
            .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
            .filter_map(|f| f.blank_reason.clone())
            .collect();
        if !unread.is_empty() {
            return Arc::new(GateBook::blank(&unread.join("; ")));
        }
        let since = now_ns.saturating_sub(CANDIDATE_WINDOW_NS);
        let mut book = GateBook::default();
        for (dir, runtime, _) in &opened.deployments {
            let Some(conn) = runtime else {
                continue;
            };
            if let Err(why) = read(&mut book, dir, conn, &opened.instruments, since) {
                return Arc::new(GateBook::blank(&why));
            }
        }
        Arc::new(book)
    }

    /// The runner's gate verdicts on names that are no candidate (`candidate_day_gate`) since
    /// `since`, and the newest session each market's day records name.
    fn read_verdicts(&mut self, conn: &Connection, since: i64) -> Result<(), String> {
        let names = day_records::gate_names(conn, since)
            .map_err(|e| format!("러너 관문 기록(candidate_day_gate) 읽기 실패 — {e}"))?;
        for name in names {
            self.verdict(name);
        }
        // The sessions the runner judged: every session its day records name (an A/B card, a C/D
        // name, a gate verdict).
        let mut stmt = conn
            .prepare(
                "SELECT market, max(session) FROM ( \
                   SELECT market, session FROM candidate_day \
                   UNION ALL SELECT market, session FROM candidate_day_names \
                   UNION ALL SELECT market, session FROM candidate_day_gate) GROUP BY market",
            )
            .map_err(|e| format!("러너 일일 기록 읽기 실패 — {e}"))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
            .map_err(|e| format!("러너 일일 기록 읽기 실패 — {e}"))?;
        for (market, session) in rows {
            if let Ok(session) = NaiveDate::parse_from_str(&session, "%Y-%m-%d") {
                self.note_session(&market, session);
            }
        }
        Ok(())
    }

    /// The deployment's candidates created at or after `since`: each an admission at its
    /// detection's session.
    fn read_admissions(
        &mut self,
        conn: &Connection,
        instruments: &InstrumentMap,
        since: i64,
    ) -> Result<(), String> {
        let sql = "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
                   WHERE created_at_ns >= ?1 ORDER BY created_at_ns, candidate_id";
        let mut defects = Vec::new();
        let rows = candidate_rows(conn, sql, &[&since], &mut defects)
            .map_err(|e| format!("러너 DB 읽기 실패 — {e}"))?;
        for candidate in &rows {
            self.admit(instruments, candidate);
        }
        Ok(())
    }

    /// One deployment's rows of the instrument `ids` of `market`, in one read snapshot — what
    /// [`GateBook::judge`] reads of `market` and `ids` equal to the whole book's
    /// ([`GateBook::read_verdicts`] then [`GateBook::read_admissions`]):
    ///
    /// * the instrument's verdicts and admissions — the whole book's rows of `ids`, noted in the
    ///   same order (verdicts by instant, then admissions by creation), each map key's rows alone;
    /// * the market's newest session: the newest session each day-record table names for the
    ///   market (`newest_session`, by its key's leading `session`) — the whole book's
    ///   `max(session)`; a verdict names a session of `candidate_day_gate`, so no later one; and
    ///   any candidate of the market whose session is later. A candidate's session is its
    ///   discovery's market day, never after its decision's (`Pit4`: occurred ≤ decision, and the
    ///   decision is the row's `created_at_ns`, a CHECK of the table), so only the candidates whose
    ///   creation is on a later market day than the newest session noted are read and parsed —
    ///   found by the creation instants kept per database (`candidate_index`), newest first.
    fn read_instrument(
        &mut self,
        dir: &Path,
        conn: &Connection,
        instruments: &InstrumentMap,
        since: i64,
        market: &str,
        ids: &[String],
    ) -> Result<(), String> {
        let snapshot = conn
            .unchecked_transaction()
            .map_err(|e| format!("러너 DB 읽기 실패 — {e}"))?;
        let names = gate_names_of(&snapshot, since, market, ids)
            .map_err(|e| format!("러너 관문 기록(candidate_day_gate) 읽기 실패 — {e}"))?;
        for name in names {
            self.verdict(name);
        }
        let newest = newest_session(&snapshot, market)
            .map_err(|e| format!("러너 일일 기록 읽기 실패 — {e}"))?;
        match newest.map(|text| NaiveDate::parse_from_str(&text, "%Y-%m-%d")) {
            Some(Ok(session)) => self.note_session(market, session),
            // The newest session the records name is no date (the whole book skips it): the
            // market's verdicts name the sessions they do.
            Some(Err(_)) => {
                let names = day_records::gate_names(&snapshot, since)
                    .map_err(|e| format!("러너 관문 기록(candidate_day_gate) 읽기 실패 — {e}"))?;
                for name in names.into_iter().filter(|name| name.market == market) {
                    self.verdict_session(&name);
                }
            }
            None => {}
        }
        let mut defects = Vec::new();
        let read = |sql: &str, key: &dyn ToSql, defects: &mut Vec<_>| {
            candidate_rows(&snapshot, sql, &[key, &since as &dyn ToSql], defects)
                .map_err(|e| format!("러너 DB 읽기 실패 — {e}"))
        };
        let of_instrument = "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
                             WHERE instrument_id = ?1 AND created_at_ns >= ?2 \
                             ORDER BY created_at_ns, candidate_id";
        for id in ids {
            for candidate in &read(of_instrument, id as &dyn ToSql, &mut defects)? {
                self.admit(instruments, candidate);
            }
        }
        let Ok(tz) = MarketId::from_code(market).map(market_tz) else {
            return Ok(());
        };
        let noted = self.latest.get(market).copied();
        let index =
            candidate_index(dir, &snapshot).map_err(|e| format!("러너 DB 읽기 실패 — {e}"))?;
        let one = "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
                   WHERE candidate_id = ?1 AND created_at_ns >= ?2";
        for (created_at_ns, candidate_id, instrument_id) in index.by_created.iter().rev() {
            if *created_at_ns < since
                || noted.is_some_and(|day| local_datetime(*created_at_ns, tz).date_naive() <= day)
            {
                break;
            }
            if instruments.market(instrument_id) != Some(market) {
                continue;
            }
            let key: &str = candidate_id;
            for candidate in &read(one, &key, &mut defects)? {
                if let Some((market, session)) = admission_session(instruments, candidate) {
                    self.note_session(market, session);
                }
            }
        }
        Ok(())
    }

    /// A gate verdict row noted ([`GateBook::read_verdicts`]).
    fn verdict(&mut self, name: day_records::GateName) {
        let Ok(session) = NaiveDate::parse_from_str(&name.session, "%Y-%m-%d") else {
            return;
        };
        match name.kind.as_str() {
            UNIVERSE_EXCLUDED => self.note(
                &name.market,
                &name.symbol,
                session,
                Seen {
                    at_ns: name.at_ns,
                    strategy: name.strategy,
                    excluded: Some((name.code, name.detail)),
                },
            ),
            SETUPS_NOT_HEALTHY => self.note_not_healthy(
                &name.market,
                &name.symbol,
                session,
                (name.at_ns, name.code, name.detail),
            ),
            _ => {}
        }
    }

    /// The session a gate verdict row names, noted as [`GateBook::verdict`] notes it.
    fn verdict_session(&mut self, name: &day_records::GateName) {
        if matches!(name.kind.as_str(), UNIVERSE_EXCLUDED | SETUPS_NOT_HEALTHY)
            && let Ok(session) = NaiveDate::parse_from_str(&name.session, "%Y-%m-%d")
        {
            self.note_session(&name.market, session);
        }
    }

    /// A candidate noted as an admission at its detection's session.
    fn admit(&mut self, instruments: &InstrumentMap, candidate: &Candidate) {
        let Some((market, session)) = admission_session(instruments, candidate) else {
            return;
        };
        self.note(
            market,
            &candidate.instrument_id,
            session,
            Seen {
                at_ns: candidate.record.created.decision_at_ns(),
                strategy: Some(candidate.record.id.strategy_id().to_string()),
                excluded: None,
            },
        );
    }

    fn blank(why: &str) -> GateBook {
        GateBook {
            blank: Some(why.to_string()),
            ..GateBook::default()
        }
    }

    /// A session the runner's records name for `market`.
    fn note_session(&mut self, market: &str, session: NaiveDate) {
        let latest = self.latest.entry(market.to_string()).or_insert(session);
        *latest = (*latest).max(session);
    }

    fn note(&mut self, market: &str, instrument: &str, session: NaiveDate, seen: Seen) {
        let latest = self.latest.entry(market.to_string()).or_insert(session);
        *latest = (*latest).max(session);
        let held = self
            .seen
            .entry((market.to_string(), instrument.to_string()))
            .or_default()
            .entry(session)
            .or_insert_with(|| seen.clone());
        if seen.at_ns > held.at_ns {
            *held = seen;
        }
    }

    fn note_not_healthy(
        &mut self,
        market: &str,
        instrument: &str,
        session: NaiveDate,
        row: NotHealthy,
    ) {
        let latest = self.latest.entry(market.to_string()).or_insert(session);
        *latest = (*latest).max(session);
        let held = self
            .not_healthy
            .entry((market.to_string(), instrument.to_string()))
            .or_default()
            .entry(session)
            .or_insert_with(|| row.clone());
        if row.0 > held.0 {
            *held = row;
        }
    }

    /// `(runner_gate, runner_gate_blank_reason)` of an instrument of `market` — `ids` its runner
    /// ids (empty = no deployment names it) — at session `as_of` (module doc).
    pub fn judge(&self, market: &str, ids: &[String], as_of: NaiveDate) -> (Value, Option<String>) {
        if let Some(why) = &self.blank {
            return (Value::Null, Some(why.clone()));
        }
        if ids.is_empty() {
            return (
                Value::Null,
                Some("러너 유니버스 밖 종목 — 러너 관문에 오르지 않음".to_string()),
            );
        }
        let runner_session = self.latest.get(market).copied();
        let found = ids
            .iter()
            .filter_map(|id| {
                self.seen
                    .get(&(market.to_string(), id.clone()))
                    .and_then(|by| by.get(&as_of))
            })
            .max_by_key(|seen| seen.at_ns);
        let day = |d: Option<NaiveDate>| d.map(|d| d.format("%Y-%m-%d").to_string());
        let mut gate = match found {
            Some(seen) => {
                let (status, code, detail, source) = match &seen.excluded {
                    Some((code, detail)) => {
                        ("EXCLUDED", Some(code.clone()), detail.clone(), GATE_SOURCE)
                    }
                    None => ("ADMITTED", None, None, "candidate_record"),
                };
                json!({
                    "status": status,
                    "session": day(Some(as_of)),
                    "runner_session": day(runner_session),
                    "code": code,
                    "detail": detail,
                    "strategy": seen.strategy,
                    "observed_at": at_ns(seen.at_ns),
                    "source": source,
                    "not_judged": null,
                })
            }
            None => match ids
                .iter()
                .filter_map(|id| {
                    self.not_healthy
                        .get(&(market.to_string(), id.clone()))
                        .and_then(|by| by.get(&as_of))
                })
                .max_by_key(|row| row.0)
            {
                Some((at, code, detail)) => json!({
                    "status": "NOT_JUDGED",
                    "session": day(Some(as_of)),
                    "runner_session": day(runner_session),
                    "code": code,
                    "detail": detail,
                    "strategy": null,
                    "observed_at": at_ns(*at),
                    "source": GATE_SOURCE,
                    "not_judged": SETUPS_NOT_HEALTHY,
                }),
                None => json!({
                "status": "NOT_JUDGED",
                "session": day(Some(as_of)),
                "runner_session": day(runner_session),
                "code": null,
                "detail": null,
                "strategy": null,
                "observed_at": null,
                "source": null,
                "not_judged": if runner_session.is_some_and(|s| s >= as_of) {
                    NO_SIGNAL
                } else {
                    RUNNER_BEHIND_SESSION
                },
                }),
            },
        };
        reason_gate(&mut gate);
        (gate, None)
    }
}

/// The market and the session — the market day of its discovery — of a candidate the deployment's
/// map names ([`GateBook::admit`]).
fn admission_session<'a>(
    instruments: &'a InstrumentMap,
    candidate: &Candidate,
) -> Option<(&'a str, NaiveDate)> {
    let market = instruments.market(&candidate.instrument_id)?;
    let id = MarketId::from_code(market).ok()?;
    let occurred = candidate.record.created.occurred_at_ns();
    Some((market, local_datetime(occurred, market_tz(id)).date_naive()))
}

/// Every session `table` holds, newest first: each the largest below the last, found on the
/// table's key (it leads with `session`).
fn sessions_of(conn: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut top = conn.prepare(&format!("SELECT max(session) FROM {table}"))?;
    let mut below = conn.prepare(&format!(
        "SELECT max(session) FROM {table} WHERE session < ?1"
    ))?;
    let mut out = Vec::new();
    let mut next: Option<String> = top.query_row([], |r| r.get(0))?;
    while let Some(session) = next {
        next = below.query_row([&session], |r| r.get(0))?;
        out.push(session);
    }
    Ok(out)
}

/// [`day_records::gate_names`]'s rows of the instrument `ids` of `market`: each session's rows of
/// each id, found on the table's key (`session, market, symbol, kind`), in the same order.
fn gate_names_of(
    conn: &Connection,
    since: i64,
    market: &str,
    ids: &[String],
) -> rusqlite::Result<Vec<day_records::GateName>> {
    let mut rows = conn.prepare(
        "SELECT session, market, symbol, kind, code, detail, strategy, at_ns \
           FROM candidate_day_gate \
          WHERE session = ?1 AND market = ?2 AND symbol = ?3 AND at_ns >= ?4",
    )?;
    let mut out = Vec::new();
    for session in sessions_of(conn, "candidate_day_gate")? {
        for id in ids {
            let found = rows.query_map(rusqlite::params![session, market, id, since], |sql| {
                Ok(day_records::GateName {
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
            for name in found {
                out.push(name?);
            }
        }
    }
    out.sort_by(|a, b| {
        (a.at_ns, &a.market, &a.symbol, &a.kind).cmp(&(b.at_ns, &b.market, &b.symbol, &b.kind))
    });
    Ok(out)
}

/// The day-record tables, each keyed `(session, market, …)`.
const DAY_TABLES: [&str; 3] = ["candidate_day", "candidate_day_names", "candidate_day_gate"];

/// The newest session the day records name for `market` — the whole book's `max(session)` of the
/// market over [`DAY_TABLES`]: of each table, its sessions newest first until one holds a row of
/// the market (on the table's key), none older than one already found.
fn newest_session(conn: &Connection, market: &str) -> rusqlite::Result<Option<String>> {
    let mut newest: Option<String> = None;
    for table in DAY_TABLES {
        let mut top = conn.prepare(&format!("SELECT max(session) FROM {table}"))?;
        let mut below = conn.prepare(&format!(
            "SELECT max(session) FROM {table} WHERE session < ?1"
        ))?;
        let mut holds = conn.prepare(&format!(
            "SELECT EXISTS (SELECT 1 FROM {table} WHERE session = ?1 AND market = ?2)"
        ))?;
        let mut next: Option<String> = top.query_row([], |r| r.get(0))?;
        while let Some(session) = next {
            if newest.as_ref().is_some_and(|found| *found >= session) {
                break;
            }
            if holds.query_row(rusqlite::params![session, market], |r| r.get::<_, bool>(0))? {
                newest = Some(session);
                break;
            }
            next = below.query_row([&session], |r| r.get(0))?;
        }
    }
    Ok(newest)
}

/// A runner database's candidates by creation (`candidate_index`): `(created_at_ns,
/// candidate_id, instrument_id)` ascending, and `(rowid, candidate_id)` ascending.
#[derive(Debug, Default)]
struct CandidateIndex {
    by_created: Vec<(i64, Arc<str>, Arc<str>)>,
    by_rowid: Vec<(i64, Arc<str>)>,
}

/// The candidates of the runner database of `dir` by creation, kept per database and read on
/// `conn` (the request's snapshot) only past the kept rows. `candidate_record` is append-only —
/// no row is deleted (`candidate_record_no_delete`), the tick inserts each with the next rowid,
/// and a row's id, instrument and creation never move (`candidate_record_history_is_kept`) — so
/// the kept rows stand while the database's row at a rowid the index holds is the one it holds
/// there: at the database's last rowid when the index reaches it (a snapshot behind the index
/// reads the rows it has; a row the index holds past it is not found there), else at the index's
/// last rowid, and the rows past it are read alone. Anything else reads every row again. One read
/// of a database at a time; a concurrent request waits for it and takes it.
fn candidate_index(dir: &Path, conn: &Connection) -> rusqlite::Result<Arc<CandidateIndex>> {
    type Slot = Arc<Mutex<Option<Arc<CandidateIndex>>>>;
    static SLOTS: OnceLock<Mutex<HashMap<PathBuf, Slot>>> = OnceLock::new();
    let slot = Arc::clone(
        SLOTS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(dir.to_path_buf())
            .or_default(),
    );
    let mut kept = slot.lock().unwrap_or_else(PoisonError::into_inner);
    let last: Option<i64> =
        conn.query_row("SELECT max(rowid) FROM candidate_record", [], |r| r.get(0))?;
    let id_at = |rowid: i64| -> rusqlite::Result<Option<String>> {
        conn.query_row(
            "SELECT candidate_id FROM candidate_record WHERE rowid = ?1",
            [rowid],
            |r| r.get(0),
        )
        .optional()
    };
    let held_at = |index: &Arc<CandidateIndex>, rowid: i64| {
        index
            .by_rowid
            .binary_search_by_key(&rowid, |(at, _)| *at)
            .ok()
            .map(|i| Arc::clone(&index.by_rowid[i].1))
    };
    // The rowid past which the rows are read (`None` = every row again).
    let mut from: Option<i64> = None;
    if let Some(index) = kept.as_ref() {
        let reach = index.by_rowid.last().map(|(at, _)| *at);
        match (last, reach) {
            (None, None) => return Ok(Arc::clone(index)),
            (Some(last), Some(reach)) if last <= reach => {
                let held = held_at(index, last);
                if held.is_some() && held.as_deref() == id_at(last)?.as_deref() {
                    return Ok(Arc::clone(index));
                }
            }
            (Some(_), Some(reach)) => {
                let held = held_at(index, reach);
                if held.as_deref() == id_at(reach)?.as_deref() {
                    from = Some(reach);
                }
            }
            (Some(_), None) => from = Some(i64::MIN),
            (None, Some(_)) => {}
        }
    }
    let mut index = match (from, kept.as_ref()) {
        (Some(_), Some(index)) => CandidateIndex {
            by_created: index.by_created.clone(),
            by_rowid: index.by_rowid.clone(),
        },
        _ => CandidateIndex::default(),
    };
    let mut rows = conn.prepare(
        "SELECT rowid, candidate_id, instrument_id, created_at_ns FROM candidate_record \
          WHERE rowid > ?1 ORDER BY rowid",
    )?;
    let read = rows.query_map([from.unwrap_or(i64::MIN)], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let whole = from.is_none() || index.by_rowid.is_empty();
    for row in read {
        let (rowid, candidate_id, instrument_id, created_at_ns) = row?;
        let candidate_id: Arc<str> = Arc::from(candidate_id);
        index.by_rowid.push((rowid, Arc::clone(&candidate_id)));
        let entry = (created_at_ns, candidate_id, Arc::from(instrument_id));
        if whole {
            index.by_created.push(entry);
        } else {
            let at = index
                .by_created
                .partition_point(|(c, ..)| *c <= created_at_ns);
            index.by_created.insert(at, entry);
        }
        #[cfg(test)]
        tests::INDEX_READS.with(|n| n.set((n.get().0, n.get().1 + 1)));
    }
    if whole {
        index.by_created.sort_by_key(|(created, ..)| *created);
    }
    #[cfg(test)]
    tests::INDEX_READS.with(|n| n.set((n.get().0 + usize::from(from.is_none()), n.get().1)));
    let index = Arc::new(index);
    *kept = Some(Arc::clone(&index));
    Ok(index)
}

/// Why a cell of a gate block ([`GateBook::judge`]) is blank, from the gate's own status: an
/// admission has no exclusion code or detail, an exclusion or a skipped lane may carry no detail
/// or strategy, a session the runner left without a gate row has none of a row's fields, and a
/// market none of the runner's rows names has no runner session.
fn reason_gate(gate: &mut Value) {
    let status = gate["status"].as_str().unwrap_or_default().to_string();
    let not_judged = gate["not_judged"].as_str().unwrap_or_default().to_string();
    let source = "runtime::gate::GateBook (runtime.sqlite candidate_day_gate · candidate_record)";
    blank::reason_nulls(gate, |key: &str| match (key, status.as_str()) {
        ("not_judged", _) => blank::not_applicable(format!(
            "러너 관문 기록 있음({status}) — 판정 안 된 까닭 없음"
        )),
        ("runner_session", _) => {
            blank::not_applicable("러너 기록이 이 시장의 세션을 하나도 싣지 않음 — 러너 세션 없음")
        }
        ("observed_at", _) if gate_row_written(&status, &not_judged) => blank::unjudgeable(
            "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            source,
            "범위 밖",
        ),
        ("code" | "detail", "ADMITTED") => blank::not_applicable(
            "관문 통과(ADMITTED) — 러너가 이 세션의 검출로 후보를 열었음, 제외 코드·상세 없음",
        ),
        ("detail", "EXCLUDED") => {
            blank::not_applicable("러너 제외 기록(UNIVERSE_EXCLUDED)에 상세가 기록되지 않음")
        }
        ("strategy", "EXCLUDED") => {
            blank::not_applicable("러너 제외 기록에 전략이 기록되지 않음 — 관문은 종목 단위")
        }
        ("strategy", _) if not_judged == SETUPS_NOT_HEALTHY => blank::not_applicable(
            "셋업 사실 품질 미달(SETUPS_NOT_HEALTHY) — 러너가 발굴에서 건너뛰어 판정한 전략 없음",
        ),
        ("detail", _) if not_judged == SETUPS_NOT_HEALTHY => {
            blank::not_applicable("품질 미달 기록에 상세가 기록되지 않음")
        }
        (_, "NOT_JUDGED") if not_judged == RUNNER_BEHIND_SESSION => blank::not_ready(
            format!(
                "러너가 이 세션을 아직 판정하지 않음(RUNNER_BEHIND_SESSION) — 관문 행 없음, {key} 없음"
            ),
            None,
            None,
            "",
        ),
        (_, "NOT_JUDGED") if not_judged == NO_SIGNAL => blank::not_applicable(format!(
            "러너가 이 세션을 판정했으나 이 종목의 검출이 관문에 오지 않음(NO_SIGNAL) — 관문 행 없음, {key} 없음"
        )),
        _ => blank::unjudgeable(
            format!("{source} 의 {key} 값이 비어 있음"),
            source,
            "값 없음",
        ),
    });
}

/// Whether the gate block is a runner row's (an admission, an exclusion, a skipped lane), whose
/// instant a blank `observed_at` failed to write.
fn gate_row_written(status: &str, not_judged: &str) -> bool {
    status == "ADMITTED" || status == "EXCLUDED" || not_judged == SETUPS_NOT_HEALTHY
}

/// The eligibility codes and reason of one item or row given its `runner_gate` (module doc):
/// [`RUNNER_GATE_EXCLUDED`] first; `ELIGIBLE` is the caller's to state, only when this returns
/// `admitted`. Returns `(exclude, admitted, reason)`.
pub fn gate_terms(gate: &Value, blank: Option<&str>) -> (bool, bool, Option<String>) {
    match gate["status"].as_str() {
        Some("EXCLUDED") => (true, false, None),
        Some("ADMITTED") => (false, true, None),
        Some(_) => (
            false,
            false,
            Some(match gate["not_judged"].as_str() {
                Some(SETUPS_NOT_HEALTHY) => format!(
                    "셋업 판정 불가(사실 품질 미달: {}) — 러너가 이 종목을 발굴에서 건너뜀",
                    gate["code"].as_str().unwrap_or("?")
                ),
                Some(RUNNER_BEHIND_SESSION) => {
                    "러너가 이 세션을 아직 판정하지 않음 — 러너 관문 결과 없음".to_string()
                }
                _ => "러너가 이 세션에 이 종목을 관문에 올리지 않음(신호 없음)".to_string(),
            }),
        ),
        None => (false, false, blank.map(str::to_owned)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    fn book() -> GateBook {
        let mut b = GateBook::default();
        let excluded = |at_ns: i64, code: &str| Seen {
            at_ns,
            strategy: Some("S04_SWING_BREAKOUT".into()),
            excluded: Some((code.into(), Some(format!("{code} detail")))),
        };
        b.note(
            "KR",
            "000157",
            date("2026-10-08"),
            excluded(10, "BELOW_LIQUIDITY"),
        );
        b.note(
            "KR",
            "000157",
            date("2026-10-08"),
            excluded(5, "BELOW_MARKET_CAP"),
        );
        b.note(
            "KR",
            "003490",
            date("2026-10-08"),
            Seen {
                at_ns: 20,
                strategy: Some("S03S_SWING_PULLBACK_BUY".into()),
                excluded: None,
            },
        );
        b
    }

    /// SB-52: the gate's own blanks say why, by its status — an admission has no exclusion, a
    /// session the runner has not judged yet has no gate row (worker E's cases, moved here with
    /// the reasons).
    #[test]
    fn the_runner_gate_cells_say_why_they_are_blank() {
        let mut admitted = json!({
            "status": "ADMITTED", "session": "2026-10-12", "runner_session": "2026-10-12",
            "code": null, "detail": null, "strategy": "S04_SWING_BREAKOUT",
            "observed_at": "2026-10-12T07:00:00.000000Z", "source": "candidate_record",
            "not_judged": null,
        });
        reason_gate(&mut admitted);
        assert_eq!(admitted["code_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(
            admitted["not_judged_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        let mut behind = json!({
            "status": "NOT_JUDGED", "session": "2026-10-12", "runner_session": null,
            "code": null, "detail": null, "strategy": null, "observed_at": null, "source": null,
            "not_judged": RUNNER_BEHIND_SESSION,
        });
        reason_gate(&mut behind);
        assert_eq!(behind["source_blank_reason"]["code"], "NOT_READY");
        assert_eq!(
            behind["runner_session_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        for gate in [&admitted, &behind] {
            let unreasoned = crate::surface_http::blank::reasonless_nulls(gate);
            assert!(
                unreasoned.is_empty(),
                "runner gate: null without a reason at {unreasoned:?}"
            );
        }
    }

    #[test]
    fn the_gate_is_the_runners_newest_row_of_the_instrument_at_the_session() {
        let b = book();
        let ids = |id: &str| vec![id.to_string()];
        let (g, why) = b.judge("KR", &ids("000157"), date("2026-10-08"));
        assert_eq!(why, None);
        assert_eq!(g["status"], "EXCLUDED");
        assert_eq!(g["code"], "BELOW_LIQUIDITY", "the newer row wins");
        assert_eq!(g["detail"], "BELOW_LIQUIDITY detail");
        assert_eq!(g["source"], GATE_SOURCE);
        assert_eq!(gate_terms(&g, None), (true, false, None));

        let (g, _) = b.judge("KR", &ids("003490"), date("2026-10-08"));
        assert_eq!(g["status"], "ADMITTED");
        assert_eq!(g["strategy"], "S03S_SWING_PULLBACK_BUY");
        assert_eq!(g["source"], "candidate_record");
        assert_eq!(gate_terms(&g, None), (false, true, None));

        // The runner judged 10-08 but nothing of 005930 reached the gate.
        let (g, _) = b.judge("KR", &ids("005930"), date("2026-10-08"));
        assert_eq!(g["status"], "NOT_JUDGED");
        assert_eq!(g["not_judged"], NO_SIGNAL);
        assert_eq!(g["runner_session"], "2026-10-08");
        assert!(!gate_terms(&g, None).1);

        // A session after the runner's newest: behind, never "no signal".
        let (g, _) = b.judge("KR", &ids("003490"), date("2026-10-12"));
        assert_eq!(g["status"], "NOT_JUDGED");
        assert_eq!(g["not_judged"], RUNNER_BEHIND_SESSION);

        // Outside the universe, an unread book: no object, the reason.
        let (g, why) = b.judge("KR", &[], date("2026-10-08"));
        assert!(g.is_null() && why.is_some());
        let blank = GateBook::blank("읽지 못함");
        let (g, why) = blank.judge("KR", &ids("003490"), date("2026-10-08"));
        assert!(g.is_null());
        assert_eq!(why.as_deref(), Some("읽지 못함"));
        assert_eq!(
            gate_terms(&g, why.as_deref()).2.as_deref(),
            Some("읽지 못함")
        );
        // A lane discovery skipped for its fact's quality: the runner's code and text.
        let mut b = book();
        let text = "STRUCTURE.SETUPS DEGRADED as of 2026-10-08: worst bar 2026-09-03 DEGRADED \
                    (kr-d1 r0); 280/310 window bars below HEALTHY";
        b.note_not_healthy(
            "KR",
            "028300",
            date("2026-10-08"),
            (30, "DEGRADED".into(), Some(text.into())),
        );
        let (g, _) = b.judge("KR", &ids("028300"), date("2026-10-08"));
        assert_eq!(g["status"], "NOT_JUDGED");
        assert_eq!(g["not_judged"], SETUPS_NOT_HEALTHY);
        assert_eq!(g["code"], "DEGRADED");
        assert_eq!(g["detail"], text);
        assert_eq!(g["source"], GATE_SOURCE);
        let (exclude, admitted, reason) = gate_terms(&g, None);
        assert!(!exclude && !admitted);
        assert!(reason.is_some_and(|r| r.contains("사실 품질 미달: DEGRADED")));
        // A gate row of the same session outranks it (the gate ran).
        let (g, _) = b.judge("KR", &ids("003490"), date("2026-10-08"));
        assert_eq!(g["status"], "ADMITTED");
        // Another market's rows say nothing of this one.
        let (g, _) = b.judge("US", &ids("003490"), date("2026-10-08"));
        assert_eq!(g["not_judged"], RUNNER_BEHIND_SESSION);
    }

    /// FIX-1025 E9 (consumer): the book is the runner's day records — an exclusion and a skipped
    /// lane from `candidate_day_gate`, the runner's sessions from every day record — read from the
    /// database as written; a session the records name with no verdict of the instrument is
    /// `NO_SIGNAL`, a later one `RUNNER_BEHIND_SESSION`, never a blank.
    #[test]
    fn the_book_reads_the_runners_gate_rows() {
        let mut conn = Connection::open_in_memory().expect("memory");
        conn.execute_batch(stock_domain::sqlite::DAY_RECORDS_DDL)
            .expect("day records");
        let tx = conn.transaction().expect("tx");
        let name = |symbol: &str, kind: &str, code: &str, at_ns: i64| day_records::GateName {
            session: "2026-10-26".into(),
            market: "KR".into(),
            symbol: symbol.into(),
            kind: kind.into(),
            code: code.into(),
            detail: Some(format!("{code} as read")),
            strategy: (kind == UNIVERSE_EXCLUDED).then(|| "S04_SWING_BREAKOUT".to_string()),
            at_ns,
        };
        day_records::write_gate_name(&tx, &name("000157", UNIVERSE_EXCLUDED, "DESIGNATED", 10))
            .expect("excluded");
        day_records::write_gate_name(&tx, &name("028300", SETUPS_NOT_HEALTHY, "DEGRADED", 20))
            .expect("skipped");
        tx.commit().expect("commit");
        let mut book = GateBook::default();
        book.read_verdicts(&conn, 0).expect("read");
        let ids = |id: &str| vec![id.to_string()];
        let (g, why) = book.judge("KR", &ids("000157"), date("2026-10-26"));
        assert_eq!(why, None);
        assert_eq!(
            (
                &g["status"],
                &g["code"],
                &g["detail"],
                &g["strategy"],
                &g["source"]
            ),
            (
                &json!("EXCLUDED"),
                &json!("DESIGNATED"),
                &json!("DESIGNATED as read"),
                &json!("S04_SWING_BREAKOUT"),
                &json!(GATE_SOURCE)
            )
        );
        assert_eq!(gate_terms(&g, None), (true, false, None));
        let (g, _) = book.judge("KR", &ids("028300"), date("2026-10-26"));
        assert_eq!(g["not_judged"], SETUPS_NOT_HEALTHY);
        assert_eq!(g["code"], "DEGRADED");
        // No row of the instrument at a session the records name: no signal, said so.
        let (g, _) = book.judge("KR", &ids("005930"), date("2026-10-26"));
        assert_eq!(g["not_judged"], NO_SIGNAL);
        assert!(crate::surface_http::blank::reasonless_nulls(&g).is_empty());
        let (g, _) = book.judge("KR", &ids("005930"), date("2026-10-27"));
        assert_eq!(g["not_judged"], RUNNER_BEHIND_SESSION);
        assert!(crate::surface_http::blank::reasonless_nulls(&g).is_empty());
        // A database without the day records (an older runner): the reason, never an empty book.
        let old = Connection::open_in_memory().expect("memory");
        let why = GateBook::default()
            .read_verdicts(&old, 0)
            .expect_err("no table");
        assert!(why.contains("candidate_day_gate"), "{why}");
    }

    thread_local! {
        /// `(whole reads, rows read)` of `candidate_index` on this thread.
        pub(super) static INDEX_READS: std::cell::Cell<(usize, usize)> =
            const { std::cell::Cell::new((0, 0)) };
    }

    fn index_reads() -> (usize, usize) {
        INDEX_READS.with(std::cell::Cell::get)
    }

    /// UTC ns of `day` at `hour`:00.
    fn utc(day: &str, hour: u32) -> i64 {
        date(day)
            .and_hms_opt(hour, 0, 0)
            .expect("an hour")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("in range")
    }

    /// A candidate row as the durable tick inserts one; `parsed` = its document reads as
    /// `CandidateRecordWire` (else a document the table admits and the wire refuses).
    fn candidate(conn: &Connection, id: &str, occurred: i64, decision: i64, parsed: bool) {
        use stock_domain::candidate::{CandidateId, CandidateState};
        use stock_domain::discovery::DiscoveryAxis;
        use stock_strategy::lifecycle::CandidateRecordWire;
        let cid = CandidateId::parse(id).expect("candidate id");
        let document = if parsed {
            serde_json::to_string(&CandidateRecordWire {
                id: cid.clone(),
                state: CandidateState::Discovered,
                discovery_axis: DiscoveryAxis::Structural,
                created: stock_domain::time::Pit4::new(occurred, occurred, occurred, decision)
                    .expect("pit"),
                revision: 0,
                observing_at_ns: None,
                scenario: None,
                ready_at_ns: None,
                entry: None,
                last_step_at_ns: None,
                decision: None,
                last_why_not: None,
                order: None,
                terminal: None,
            })
            .expect("document")
        } else {
            json!({"id": id, "state": "DISCOVERED", "entry": null, "discovery_axis": "STRUCTURAL",
                   "created": {"decision_at_ns": decision}, "revision": 0, "terminal": null})
            .to_string()
        };
        conn.execute(
            "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, \
             strategy_version, structural_scope, horizon, discovery_epoch, state, entry_state, \
             discovery_axis, created_at_ns, revision, row_version, terminal_reason, ended_at_ns, \
             record_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'DISCOVERED', NULL, 'STRUCTURAL', \
             ?8, 0, 1, NULL, NULL, ?9)",
            rusqlite::params![
                cid.as_str(),
                cid.instrument_id(),
                cid.strategy_id(),
                cid.strategy_version(),
                cid.structural_scope(),
                cid.horizon().code(),
                cid.discovery_epoch(),
                decision,
                document
            ],
        )
        .expect("candidate");
    }

    /// The chart's book of one instrument (`GateBook::load_for` → `read_instrument`) judges every
    /// instrument at every session as the whole book does — the instrument's verdicts and
    /// admissions, the market's newest session from the day records, a later candidate's session
    /// (parsed) raising it and an unparsed one not, a newest session that is no date — and reads
    /// the candidates' creation index whole once, then only the rows past it.
    #[test]
    fn the_instruments_book_judges_as_the_whole_book() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("gate-for-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let config = dir.join("shadow_config.json");
        let names = [
            ("005930", "KR"),
            ("000157", "KR"),
            ("028300", "KR"),
            ("003490", "KR"),
            ("000660", "KR"),
            ("AAPL", "US"),
            ("NVDA", "US"),
        ];
        let listed: Vec<Value> = names
            .iter()
            .map(|(id, market)| {
                json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": id}})
            })
            .collect();
        std::fs::write(&config, json!({"instruments": listed}).to_string()).expect("config");
        let instruments = InstrumentMap::load(std::slice::from_ref(&config));
        // The deployment's runtime database, at the generation the desk reads.
        let mut conn = Connection::open(dir.join(super::super::read::RUNTIME_DB)).expect("file");
        conn.execute_batch(stock_domain::sqlite::RUNTIME_DDL)
            .expect("runtime");
        conn.pragma_update(
            None,
            "user_version",
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        )
        .expect("generation");
        conn.execute_batch(
            "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, \
               score_ppm, indicators_json, first_seen_ns, updated_ns) VALUES \
               ('2026-10-26', 'KR', '005930', 'S04@1', 'BREAKOUT', 'A', 500000, '[]', 1, 1), \
               ('2026-10-26', 'US', 'AAPL', 'S04@1', 'BREAKOUT', 'B', 400000, '[]', 1, 1); \
             INSERT INTO candidate_day_names (session, market, grade, symbols_json, updated_ns) \
               VALUES ('2026-10-27', 'KR', 'C', '[]', 1), ('2026-19-39', 'US', 'D', '[]', 1);",
        )
        .expect("day records");
        let tx = conn.transaction().expect("tx");
        let gate = |session: &str, market: &str, symbol: &str, kind: &str, at_ns: i64| {
            day_records::GateName {
                session: session.into(),
                market: market.into(),
                symbol: symbol.into(),
                kind: kind.into(),
                code: "CODE".into(),
                detail: Some("as read".into()),
                strategy: (kind == UNIVERSE_EXCLUDED).then(|| "S04_SWING_BREAKOUT".into()),
                at_ns,
            }
        };
        for name in [
            gate(
                "2026-10-27",
                "KR",
                "000157",
                UNIVERSE_EXCLUDED,
                utc("2026-10-27", 1),
            ),
            gate(
                "2026-10-27",
                "KR",
                "028300",
                SETUPS_NOT_HEALTHY,
                utc("2026-10-27", 1),
            ),
            gate(
                "2026-10-27",
                "KR",
                "003490",
                UNIVERSE_EXCLUDED,
                utc("2026-10-27", 5),
            ),
            gate(
                "2026-10-26",
                "US",
                "AAPL",
                UNIVERSE_EXCLUDED,
                utc("2026-10-26", 14),
            ),
            // Judged before the window.
            gate(
                "2026-09-01",
                "KR",
                "000157",
                UNIVERSE_EXCLUDED,
                utc("2026-09-01", 1),
            ),
        ] {
            day_records::write_gate_name(&tx, &name).expect("verdict");
        }
        tx.commit().expect("commit");
        // 003490 admitted at the instant its exclusion was judged (the verdict stands), and
        // before the window; 005930 discovered on 10-28 (KR) — after the newest day record — and
        // once on 10-27 though decided on 10-28; 000660 later still, unparsed; NVDA on 10-27
        // (New York, 10-28 in Seoul).
        candidate(
            &conn,
            "003490:S03S@1:BASE:DAYS:1",
            utc("2026-10-27", 5),
            utc("2026-10-27", 5),
            true,
        );
        candidate(
            &conn,
            "003490:S04@1:BASE:DAYS:1",
            utc("2026-09-01", 1),
            utc("2026-09-01", 1),
            true,
        );
        candidate(
            &conn,
            "005930:S04@1:BASE:DAYS:1",
            utc("2026-10-28", 0),
            utc("2026-10-28", 1),
            true,
        );
        candidate(
            &conn,
            "005930:S03S@1:BASE:DAYS:1",
            utc("2026-10-27", 5),
            utc("2026-10-28", 2),
            true,
        );
        candidate(
            &conn,
            "000660:S04@1:BASE:DAYS:1",
            utc("2026-10-29", 1),
            utc("2026-10-29", 1),
            false,
        );
        candidate(
            &conn,
            "NVDA:S04@1:BASE:DAYS:1",
            utc("2026-10-27", 15),
            utc("2026-10-27", 15),
            true,
        );
        let now = utc("2026-10-29", 6);
        let since = now - CANDIDATE_WINDOW_NS;
        let days: Vec<NaiveDate> = (0..14)
            .map(|i| date("2026-10-19") + chrono::Duration::days(i))
            .collect();
        let same = |conn: &Connection, round: &str| {
            let mut whole = GateBook::default();
            whole.read_verdicts(conn, since).expect("verdicts");
            whole
                .read_admissions(conn, &instruments, since)
                .expect("admissions");
            for (symbol, market) in names.iter().copied().chain([("NONE", "KR")]) {
                let ids = instruments.ids_of(market, symbol);
                let mut part = GateBook::default();
                part.read_instrument(&dir, conn, &instruments, since, market, &ids)
                    .expect("instrument");
                for day in &days {
                    assert_eq!(
                        part.judge(market, &ids, *day),
                        whole.judge(market, &ids, *day),
                        "{round}: {market}:{symbol} at {day}"
                    );
                }
            }
            whole
        };
        let before = index_reads();
        let whole = same(&conn, "first");
        assert_eq!(index_reads().0 - before.0, 1, "the index read whole once");
        assert_eq!(index_reads().1 - before.1, 6, "six rows");
        // What the case is about: KR's newest session is 005930's discovery (10-28), not the
        // unparsed 000660's; US's records name no date, NVDA's discovery names 10-27.
        let kr = whole.judge("KR", &["003490".into()], date("2026-10-27")).0;
        assert_eq!(kr["status"], "EXCLUDED");
        assert_eq!(kr["runner_session"], "2026-10-28");
        assert_eq!(
            whole.judge("US", &["NVDA".into()], date("2026-10-27")).0["runner_session"],
            "2026-10-27"
        );
        // A new candidate: the rows past the index alone are read.
        candidate(
            &conn,
            "028300:S04@1:BASE:DAYS:1",
            utc("2026-10-29", 2),
            utc("2026-10-29", 2),
            true,
        );
        let whole = same(&conn, "after an insert");
        assert_eq!(index_reads().0 - before.0, 1, "no whole read again");
        assert_eq!(index_reads().1 - before.1, 7, "the one new row");
        assert_eq!(
            whole.judge("KR", &["028300".into()], date("2026-10-29")).0["status"],
            "ADMITTED"
        );
        // Through the deployment as the chart reads it (`load_for` → `open_all` → the state
        // directory's database, read-only): the whole book's answers, the index not read again.
        let deployment = RuntimeConfig {
            state_dirs: vec![dir.clone()],
            shadow_configs: vec![config.clone()],
        };
        let loaded = GateBook::load(&deployment, now);
        assert!(loaded.blank.is_none(), "{:?}", loaded.blank);
        for (symbol, market) in names.iter().copied().chain([("NONE", "KR")]) {
            let ids = instruments.ids_of(market, symbol);
            let part = GateBook::load_for(&deployment, now, market, &ids);
            for day in &days {
                assert_eq!(
                    part.judge(market, &ids, *day),
                    loaded.judge(market, &ids, *day),
                    "deployment: {market}:{symbol} at {day}"
                );
            }
        }
        assert_eq!(
            index_reads().0 - before.0,
            1,
            "the deployment's index is the one kept"
        );
        assert_eq!(index_reads().1 - before.1, 7);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
