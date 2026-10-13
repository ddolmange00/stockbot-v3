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

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;

use super::read::candidate_rows;
use super::{RuntimeConfig, at_ns, observations, open_all};
use crate::legacy_import::SourceStatus;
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
            return GateBook::blank("러너 관측 기록 파일 없음 — 러너 관문 결과를 읽을 곳이 없음");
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
}
