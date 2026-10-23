//! The runner's §2 universe gate as the runner recorded it (lead 46 2026-10-12, desk ↔ runner
//! audit `docs/research/2026-10-12-system-audit-scan.md` finding 1): what the setups screen's rows
//! and the chart's setup items say as `runner_gate`, and the eligibility code
//! [`RUNNER_GATE_EXCLUDED`]. Nothing here judges a gate: every value is a runner row.
//!
//! For one instrument (its runner ids) and one session `as_of`:
//!
//! * `EXCLUDED` — a `UNIVERSE_EXCLUDED` observation (`runner_observations.v1`) of the instrument at
//!   that session, any strategy (the gate reads the instrument, not the strategy); the newest one,
//!   its code and detail verbatim;
//! * `ADMITTED` — a candidate of the instrument (any state, any rule) whose detection's session is
//!   `as_of`: the runner keeps a detection only past the gate (`runner.rs` `gate_kr_discoveries`,
//!   `gate_us_discoveries`);
//! * both — the newer row wins (a gate input that became knowable later);
//! * `NOT_JUDGED` — neither: `not_judged` = [`SETUPS_NOT_HEALTHY`] when the runner recorded that
//!   its `STRUCTURE.SETUPS` fact of the instrument at that session was below `HEALTHY` (discovery
//!   skips such a lane; code = the fact's quality, detail verbatim — c2 2026-10-12); else
//!   `RUNNER_BEHIND_SESSION` when the newest session the runner's rows of the market name is
//!   before `as_of`; else `NO_SIGNAL` (no detection reached the gate);
//! * no object — the runner's rows could not be read, or no deployment names the instrument; the
//!   reason says which.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;

use super::read::candidate_rows;
use super::{RuntimeConfig, at_ns, open_all};
use crate::legacy_import::SourceStatus;
use crate::runner_observations::{self, DIR, Observation};
use crate::surface_http::blank;

/// The eligibility code of an instrument the runner's gate left out at the item's session.
pub const RUNNER_GATE_EXCLUDED: &str = "RUNNER_GATE_EXCLUDED";
/// Observation file days read (a weekend and a holiday between the session and the read).
pub const GATE_FILE_DAYS: usize = 5;
/// Candidate decisions read back, ns (the screen's sessions are days old at most).
const CANDIDATE_WINDOW_NS: i64 = 30 * 86_400 * 1_000_000_000;

/// `runner_gate.not_judged`: the runner's newest session of the market is before the item's.
pub const RUNNER_BEHIND_SESSION: &str = "RUNNER_BEHIND_SESSION";
/// `runner_gate.not_judged`: the runner judged the session but no detection of the instrument
/// reached the gate.
pub const NO_SIGNAL: &str = "NO_SIGNAL";
/// The observation kind (and `runner_gate.not_judged`) of a lane discovery skipped because its
/// `STRUCTURE.SETUPS` fact was below `HEALTHY` (`runner_observations.v1`, c2's row: code = the
/// fact's quality, detail = `STRUCTURE.SETUPS <q> as of <day>: worst bar …`).
pub const SETUPS_NOT_HEALTHY: &str = "SETUPS_NOT_HEALTHY";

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

/// One observation file's gate rows (the two kinds [`GateBook`] reads, in written order) as last
/// read, with the file's length and modification time then.
type HeldFile = (u64, Option<SystemTime>, Arc<Vec<Observation>>);

/// One observation file read: `(path, length, modified)`.
type FileSeen = (PathBuf, u64, Option<SystemTime>);

/// What a book was built from: every observation file read, the shadow configs (they place a
/// runner instrument in its market) and, per deployment, the candidates in its window `(count,
/// newest created_at_ns)` — the fields the book reads of a candidate never change once written
/// (`candidate_record` triggers).
type BookKey = (Vec<FileSeen>, Vec<FileSeen>, Vec<(i64, i64)>);

/// A built book by the state directories it was built for, with what it was built from.
type BookCache = Mutex<HashMap<Vec<PathBuf>, (BookKey, Arc<GateBook>, std::time::Instant)>>;

/// A book younger than this is answered as it is, without reading its files or the runner's DB
/// again: during a session the runner appends to its newest observation file every tick and opens
/// candidates, so the key moved on nearly every call and each one decoded the whole file (42 MB on
/// 2026-10-23) — the desk's warm-up, the quick view and the chart paid it every time.
const BOOK_MIN_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// The gate rows of every observation file read, by path ([`gate_rows`]).
fn file_cache() -> &'static Mutex<HashMap<PathBuf, HeldFile>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, HeldFile>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The newest book per set of state directories ([`GateBook::load`]).
fn book_cache() -> &'static BookCache {
    static CACHE: OnceLock<BookCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `(path, length, modified)` of `path` (zero and `None` when it cannot be read).
fn seen(path: PathBuf) -> FileSeen {
    let meta = std::fs::metadata(&path).ok();
    let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
    let modified = meta.and_then(|meta| meta.modified().ok());
    (path, len, modified)
}

/// The gate rows of each file of the newest [`GATE_FILE_DAYS`] file days under every state
/// directory (in listing order, each file's rows in written order), the files read, and whether
/// any directory held a file. A file is decoded again only when its length or modification time
/// moved: the runner appends to its newest file only, and decoding every file on every chart
/// request (2026-10-22: 180 k rows, 130 MB, one file day) held the chart's runner join 2–13 s.
fn gate_rows(config: &RuntimeConfig) -> (Vec<Arc<Vec<Observation>>>, Vec<FileSeen>, bool) {
    let mut listed_any = false;
    let mut wanted: Vec<FileSeen> = Vec::new();
    for state_dir in &config.state_dirs {
        let listed = runner_observations::list_files(&state_dir.join(DIR));
        listed_any |= !listed.is_empty();
        let mut dates: Vec<_> = listed.iter().map(|(date, _)| *date).collect();
        dates.dedup();
        let keep: Vec<_> = dates.iter().rev().take(GATE_FILE_DAYS).copied().collect();
        for (_, path) in listed.into_iter().filter(|(date, _)| keep.contains(date)) {
            wanted.push(seen(path));
        }
    }
    let mut cache = file_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|path, _| wanted.iter().any(|(kept, _, _)| kept == path));
    let mut files = Vec::new();
    for (path, len, modified) in &wanted {
        let held = match cache.get(path) {
            Some((held_len, held_modified, held))
                if held_len == len && held_modified == modified =>
            {
                Arc::clone(held)
            }
            _ => {
                let read: Vec<Observation> = runner_observations::read_file(path)
                    .rows
                    .into_iter()
                    .filter(|row| row.kind == "UNIVERSE_EXCLUDED" || row.kind == SETUPS_NOT_HEALTHY)
                    .collect();
                let read = Arc::new(read);
                cache.insert(path.clone(), (*len, *modified, Arc::clone(&read)));
                read
            }
        };
        files.push(held);
    }
    (files, wanted, listed_any)
}

impl GateBook {
    /// The book of `config`'s deployments: the newest [`GATE_FILE_DAYS`] observation file days and
    /// the candidates decided within [`CANDIDATE_WINDOW_NS`] of `now_ns`. The book built last is
    /// answered again while its files and its deployments' candidates in the window are unchanged
    /// ([`BookKey`]).
    pub fn load(config: &RuntimeConfig, now_ns: i64) -> Arc<GateBook> {
        if !config.configured() {
            return Arc::new(GateBook::blank(
                "러너 상태 폴더가 지정되지 않음 — 러너 관문 결과를 읽지 않음",
            ));
        }
        let dirs = config.state_dirs.clone();
        if let Some((_, book, built)) = book_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&dirs)
            && built.elapsed() < BOOK_MIN_AGE
        {
            return Arc::clone(book);
        }
        let opened = open_all(config);
        if !opened.instruments.configured() {
            return Arc::new(GateBook::blank(
                "배포 설정(--shadow-config) 없음 — 러너 관문 결과를 잇지 못함",
            ));
        }
        let (held, files, listed_any) = gate_rows(config);
        if !listed_any {
            return Arc::new(GateBook::blank(
                "러너 관측 기록 파일 없음 — 러너 관문 결과를 읽을 곳이 없음",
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
        let mut windows = Vec::new();
        for (_, runtime, _) in &opened.deployments {
            let Some(conn) = runtime else {
                continue;
            };
            match conn.query_row(
                "SELECT count(*), coalesce(max(created_at_ns), 0) FROM candidate_record \
                 WHERE created_at_ns >= ?1",
                [since],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            ) {
                Ok(window) => windows.push(window),
                Err(e) => return Arc::new(GateBook::blank(&format!("러너 DB 읽기 실패 — {e}"))),
            }
        }
        let configs = config.shadow_configs.iter().cloned().map(seen).collect();
        let key: BookKey = (files, configs, windows);
        if let Some((held_key, book, _)) = book_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&dirs)
            && *held_key == key
        {
            return Arc::clone(book);
        }
        let mut rows: Vec<&Observation> = held.iter().flat_map(|file| file.iter()).collect();
        rows.sort_by_key(|row| row.at_ns);
        let book = Arc::new(GateBook::build(&opened, &rows, since));
        // A book the runner's DB could not be read for is not kept: the next request reads again.
        if book.blank.is_none() {
            book_cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(dirs, (key, Arc::clone(&book), std::time::Instant::now()));
        }
        book
    }

    /// The book of `rows` (the gate rows, by instant; a file's own order kept within one) and the
    /// deployments' candidates created at or after `since`.
    fn build(opened: &super::Opened, rows: &[&Observation], since: i64) -> GateBook {
        let mut book = GateBook::default();
        for row in rows.iter().copied() {
            let (Some(market), Some(instrument), Some(session)) =
                (&row.market, &row.instrument, row.session)
            else {
                continue;
            };
            if row.kind == SETUPS_NOT_HEALTHY {
                let code = row.code.clone().unwrap_or_default();
                book.note_not_healthy(
                    market,
                    instrument,
                    session,
                    (row.at_ns, code, row.detail.clone()),
                );
                continue;
            }
            if row.kind != "UNIVERSE_EXCLUDED" {
                continue;
            }
            book.note(
                market,
                instrument,
                session,
                Seen {
                    at_ns: row.at_ns,
                    strategy: row.subject.clone(),
                    excluded: Some((row.code.clone().unwrap_or_default(), row.detail.clone())),
                },
            );
        }
        let sql = "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
                   WHERE created_at_ns >= ?1 ORDER BY created_at_ns, candidate_id";
        let mut defects = Vec::new();
        for (_, runtime, _) in &opened.deployments {
            let Some(conn) = runtime else {
                continue;
            };
            let rows = match candidate_rows(conn, sql, &[&since], &mut defects) {
                Ok(rows) => rows,
                Err(e) => return GateBook::blank(&format!("러너 DB 읽기 실패 — {e}")),
            };
            for candidate in rows {
                let Some(market) = opened.instruments.market(&candidate.instrument_id) else {
                    continue;
                };
                let Ok(id) = MarketId::from_code(market) else {
                    continue;
                };
                let occurred = candidate.record.created.occurred_at_ns();
                let session = local_datetime(occurred, market_tz(id)).date_naive();
                book.note(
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
        }
        book
    }

    fn blank(why: &str) -> GateBook {
        GateBook {
            blank: Some(why.to_string()),
            ..GateBook::default()
        }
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
                    Some((code, detail)) => (
                        "EXCLUDED",
                        Some(code.clone()),
                        detail.clone(),
                        "runner_observations.v1",
                    ),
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
                    "source": "runner_observations.v1",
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

/// Why a cell of a gate block ([`GateBook::judge`]) is blank, from the gate's own status: an
/// admission has no exclusion code or detail, an exclusion or a skipped lane may carry no detail
/// or strategy, a session the runner left without a gate row has none of a row's fields, and a
/// market none of the runner's rows names has no runner session.
fn reason_gate(gate: &mut Value) {
    let status = gate["status"].as_str().unwrap_or_default().to_string();
    let not_judged = gate["not_judged"].as_str().unwrap_or_default().to_string();
    let source = "runtime::gate::GateBook (runner_observations.v1 · candidate_record)";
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
            blank::not_applicable("러너 제외 관측(UNIVERSE_EXCLUDED)에 상세가 기록되지 않음")
        }
        ("strategy", "EXCLUDED") => blank::not_applicable(
            "러너 제외 관측에 전략(subject)이 기록되지 않음 — 관문은 종목 단위",
        ),
        ("strategy", _) if not_judged == SETUPS_NOT_HEALTHY => blank::not_applicable(
            "셋업 사실 품질 미달(SETUPS_NOT_HEALTHY) — 러너가 발굴에서 건너뛰어 판정한 전략 없음",
        ),
        ("detail", _) if not_judged == SETUPS_NOT_HEALTHY => {
            blank::not_applicable("품질 미달 관측에 상세가 기록되지 않음")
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
        assert_eq!(g["source"], "runner_observations.v1");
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
        assert_eq!(g["source"], "runner_observations.v1");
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

    /// The gate rows of an observation file are decoded once and kept while the file is
    /// unchanged; rows the runner appends are read when the file moves; other kinds are left out.
    #[test]
    fn a_files_gate_rows_are_kept_until_it_moves() {
        /// 2026-10-12 09:30 KST.
        const MON: i64 = 1_791_765_000_000_000_000;
        let row = |at_ns: i64, kind: &str, instrument: &str| Observation {
            at_ns,
            tick_seq: Some(7),
            market: Some("KR".to_string()),
            session: Some(date("2026-10-12")),
            kind: kind.to_string(),
            account: None,
            instrument: Some(instrument.to_string()),
            subject: Some("S04".to_string()),
            code: Some("BELOW_FLOOR".to_string()),
            detail: None,
        };
        let keep_all = |_: MarketId| Some(None);
        let dir = std::env::temp_dir().join(format!(
            "stock-host-gate-rows-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let config = RuntimeConfig {
            state_dirs: vec![dir.clone()],
            shadow_configs: Vec::new(),
        };
        let (none, files, listed) = gate_rows(&config);
        assert!(
            none.is_empty() && files.is_empty() && !listed,
            "no file yet"
        );

        let mut recorder = runner_observations::ObservationRecorder::new(&dir);
        recorder.record_rows(
            MON,
            vec![
                row(MON, "UNIVERSE_EXCLUDED", "005930"),
                row(MON, "ADD_BLOCK", "000660"),
                row(MON, SETUPS_NOT_HEALTHY, "000660"),
            ],
            &keep_all,
        );
        let (first, files, listed) = gate_rows(&config);
        assert!(listed);
        assert_eq!(files.len(), 1);
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0].iter().map(|r| r.kind.as_str()).collect::<Vec<_>>(),
            ["UNIVERSE_EXCLUDED", SETUPS_NOT_HEALTHY]
        );
        let (again, _, _) = gate_rows(&config);
        assert!(
            Arc::ptr_eq(&first[0], &again[0]),
            "unchanged file: kept rows"
        );

        recorder.record_rows(
            MON + 1,
            vec![row(MON + 1, "UNIVERSE_EXCLUDED", "000660")],
            &keep_all,
        );
        let (moved, _, _) = gate_rows(&config);
        assert!(
            !Arc::ptr_eq(&first[0], &moved[0]),
            "the file moved: read again"
        );
        assert_eq!(moved[0].len(), 3);
        assert_eq!(moved[0][2].instrument.as_deref(), Some("000660"));
        drop(recorder);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
