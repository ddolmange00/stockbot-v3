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
//! * `NOT_JUDGED` — neither: `not_judged` = `RUNNER_BEHIND_SESSION` when the newest session the
//!   runner's rows of the market name is before `as_of`, else `NO_SIGNAL` (no detection reached the
//!   gate);
//! * no object — the runner's rows could not be read, or no deployment names the instrument; the
//!   reason says which.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;

use super::read::candidate_rows;
use super::{RuntimeConfig, at_ns, observations, open_all};
use crate::legacy_import::SourceStatus;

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

/// One gate row of an instrument at a session.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    at_ns: i64,
    strategy: Option<String>,
    /// `Some((code, detail))` for an exclusion, `None` for an admission.
    excluded: Option<(String, Option<String>)>,
}

/// What the runner's rows say about the gate, by `(market, runner instrument id)` and session.
#[derive(Clone, Debug, Default)]
pub struct GateBook {
    /// The newest row per instrument and session.
    seen: HashMap<(String, String), BTreeMap<NaiveDate, Seen>>,
    /// The newest session any row of a market names.
    latest: HashMap<String, NaiveDate>,
    /// Why the rows could not be read (`None` = read).
    blank: Option<String>,
}

impl GateBook {
    /// The book of `config`'s deployments: the newest [`GATE_FILE_DAYS`] observation file days and
    /// the candidates decided within [`CANDIDATE_WINDOW_NS`] of `now_ns`.
    pub fn load(config: &RuntimeConfig, now_ns: i64) -> GateBook {
        if !config.configured() {
            return GateBook::blank("러너 상태 폴더가 지정되지 않음 — 러너 관문 결과를 읽지 않음");
        }
        let opened = open_all(config);
        if !opened.instruments.configured() {
            return GateBook::blank("배포 설정(--shadow-config) 없음 — 러너 관문 결과를 잇지 못함");
        }
        let read = observations::read(config, GATE_FILE_DAYS);
        if read.files.iter().all(|f| f.status != SourceStatus::Ok) {
            return GateBook::blank("러너 관측 기록 파일 없음 — 러너 관문 결과를 모름");
        }
        let unread: Vec<String> = opened
            .files
            .iter()
            .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
            .filter_map(|f| f.blank_reason.clone())
            .collect();
        if !unread.is_empty() {
            return GateBook::blank(&unread.join("; "));
        }
        let mut book = GateBook::default();
        for row in &read.rows {
            if row.kind != "UNIVERSE_EXCLUDED" {
                continue;
            }
            let (Some(market), Some(instrument), Some(session)) =
                (&row.market, &row.instrument, row.session)
            else {
                continue;
            };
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
        let since = now_ns.saturating_sub(CANDIDATE_WINDOW_NS);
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
        let gate = match found {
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
        };
        (gate, None)
    }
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
        // Another market's rows say nothing of this one.
        let (g, _) = b.judge("US", &ids("003490"), date("2026-10-08"));
        assert_eq!(g["not_judged"], RUNNER_BEHIND_SESSION);
    }
}
