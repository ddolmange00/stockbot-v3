//! `investor_flow` and `supply_snapshot` (section `ownership`) — the canonical `investor_flows`
//! dataset read LIVE at the cutoff (`stock_lake::investor_flows::read_window`: a row knowable
//! fifteen minutes after its ingest), as the Python producer already read it (DAT-29 ②;
//! `investor_flow_loader`, `supply_loader`, KRP:755-823 and 1482-1548;
//! `investor_flows_dataset.series_rows`).
//!
//! * Sessions = the document's last [`SESSIONS`] completed daily bars (the price section's).
//! * A cell: a row → its fourteen contract groups (the dataset's fifteen without `other`) ·
//!   `NO_TRADE` (an acquisition covering the session tracked the ticker and wrote no row) → every
//!   group 0 · unknown (not ingested yet, or not asked) → not 0. The series = the unbroken run
//!   back from the newest known session; a group without a net quantity or value breaks it.
//! * Units: shares and KRW; `close`, `volume`, `trade_value` are not in the dataset — null.
//! * The supply snapshot = the newest real row with a foreign or institution net value; a
//!   no-trade session only when the window has no real row (0 · 0).
//! * One batch read ([`super::Batch::flows`]): the union of the batch's sessions for every ticker
//!   of the batch, each month partition decoded once.

use chrono::NaiveDate;
use stock_lake::investor_flows::{FlowCell, FlowWindow};

use crate::py_compat::{PyDict, PyValue};
use crate::time::date_of;

use super::{Evidence, Fail, Loaded, Request, revision};

/// The evidence source.
pub const SOURCE: &str = "investor_flows";
/// Completed sessions of the window (`_INVESTOR_FLOW_SESSIONS`).
pub const SESSIONS: usize = 30;
/// Calendar days back the batch window reaches (thirty sessions are about six weeks; a halted
/// name's reach further).
pub const WINDOW_DAYS: i32 = 200;
/// The contract's fourteen groups, in its field order (`INVESTOR_FLOW_METRIC_FIELDS`).
pub const GROUPS: [&str; 14] = [
    "foreign",
    "foreign_registered",
    "foreign_unregistered",
    "individual",
    "institution",
    "securities",
    "investment_trust",
    "private_fund",
    "bank",
    "insurance",
    "merchant_bank",
    "pension",
    "other_corporation",
    "other_financial",
];
/// No known session of the instrument (the Python's `SectionNoData`).
pub const NO_SESSION: &str =
    "investor_flows 에 이 종목의 아는 세션이 없음 — 적재 전(정기 수집 18:40)이거나 수집 대상 밖";

/// The two sections' outcome.
#[derive(Clone, Debug)]
pub struct Flows {
    /// `investor_flow` evidence.
    pub flow_evidence: Evidence,
    /// `investor_flow`.
    pub flow_payload: Option<PyValue>,
    /// `ownership` evidence (the supply snapshot's).
    pub supply_evidence: Evidence,
    /// `supply_snapshot`.
    pub supply_payload: Option<PyValue>,
}

/// One session's cell of the instrument.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// Not known.
    Unknown,
    /// Known not traded.
    NoTrade,
    /// A row: its id and, per [`GROUPS`], `(net qty, net KRW)`.
    Row(String, Vec<(Option<f64>, Option<f64>)>),
}

/// The instrument's cells of `sessions` in the batch window `window` (a session the window did
/// not read is unknown).
pub fn cells(window: &FlowWindow, symbol: &str, sessions: &[NaiveDate]) -> Vec<Cell> {
    let row = window.cells.get(symbol);
    sessions
        .iter()
        .map(|session| {
            let Some(i) = window.sessions.iter().position(|s| s == session) else {
                return Cell::Unknown;
            };
            match row.and_then(|r| r.get(i)) {
                Some(FlowCell::NoTrade) => Cell::NoTrade,
                Some(FlowCell::Flow(flow)) => Cell::Row(
                    flow.flow_id.clone(),
                    GROUPS
                        .iter()
                        .map(|g| {
                            flow.group(g).map_or((None, None), |g| {
                                (g.net_qty().map(|v| v as f64), g.net_value.map(|v| v as f64))
                            })
                        })
                        .collect(),
                ),
                _ => Cell::Unknown,
            }
        })
        .collect()
}

/// `series_rows`: the unbroken run back from the newest known session — `(rows (session, cell),
/// revision)`; `None` when no session is known.
pub fn series(
    sessions: &[NaiveDate],
    cells: &[Cell],
) -> Option<(Vec<(NaiveDate, PyValue)>, String)> {
    let newest = cells.iter().rposition(|c| *c != Cell::Unknown)?;
    let mut rows: Vec<(NaiveDate, PyValue)> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for i in (0..=newest).rev() {
        let session = sessions[i];
        let label = session.format("%Y-%m-%d").to_string();
        let values: Vec<(f64, f64)> = match &cells[i] {
            Cell::Unknown => break,
            Cell::NoTrade => vec![(0.0, 0.0); GROUPS.len()],
            Cell::Row(_, groups) => {
                let Some(values) = groups
                    .iter()
                    .map(|(q, v)| Some(((*q)?, (*v)?)))
                    .collect::<Option<Vec<_>>>()
                else {
                    break;
                };
                values
            }
        };
        let mut d = PyDict::new();
        d.set("date", label.as_str());
        d.set("close", PyValue::Null);
        d.set("volume", PyValue::Null);
        d.set("trade_value", PyValue::Null);
        for (group, (qty, value)) in GROUPS.iter().zip(values) {
            d.set(format!("{group}_net_qty"), qty);
            d.set(format!("{group}_net_value"), value);
        }
        rows.push((session, PyValue::Dict(d)));
        ids.push(match &cells[i] {
            Cell::Row(id, _) => id.clone(),
            _ => format!("NO_TRADE:{label}"),
        });
    }
    if rows.is_empty() {
        return None;
    }
    rows.reverse();
    ids.reverse();
    Some((rows, revision(&format!("{SOURCE}_"), &ids.join("|"))))
}

fn label(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

/// `investor_flow_loader` over `cells` of `sessions`.
pub fn investor_flow(request: &Request, sessions: &[NaiveDate], cells: &[Cell]) -> super::Outcome {
    let Some((rows, rev)) = series(sessions, cells) else {
        return Err(Fail::Empty(NO_SESSION.to_string()));
    };
    let first = rows[0].0;
    let last = rows[rows.len() - 1].0;
    let start = sessions.iter().position(|s| *s == first).unwrap_or(0);
    let end = sessions.iter().position(|s| *s == last).unwrap_or(0);
    let behind = sessions.len() - 1 - end;
    let mut gaps: Vec<String> = Vec::new();
    if behind > 0 {
        gaps.push(format!(
            "investor_flows {} 까지 — 그 뒤 완료 세션 {behind}개 적재 전",
            label(last)
        ));
    }
    if start > 0 {
        gaps.push(format!(
            "연속 구간 {}~{}({}/{}) — {} 의 {}",
            label(first),
            label(last),
            rows.len(),
            sessions.len(),
            label(sessions[start - 1]),
            match &cells[start - 1] {
                Cell::Row(..) => "investor_flows 행에 투자자군 순매수 칸 빈 곳 있음",
                _ => "investor_flows 행 없음(적재 전 또는 수집 대상 아님)",
            }
        ));
    }
    let evidence = Evidence::usable(
        "investor_flow",
        SOURCE,
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        behind > 0,
        Some(rows.len() as f64 / sessions.len() as f64),
        (!gaps.is_empty()).then(|| gaps.join(" · ")),
    );
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("source", SOURCE);
    d.set("decomposed", true);
    d.set("value_unit", "KRW");
    d.set("qty_unit", "SHARES");
    d.set(
        "rows",
        PyValue::List(rows.into_iter().map(|(_, row)| row).collect()),
    );
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

fn repr(v: Option<f64>) -> String {
    v.map_or_else(|| "None".to_string(), |v| PyValue::Float(v).py_str())
}

/// `supply_loader` over `cells` of `sessions` (module doc).
pub fn supply(request: &Request, sessions: &[NaiveDate], cells: &[Cell]) -> super::Outcome {
    if cells.iter().all(|c| *c == Cell::Unknown) {
        return Err(Fail::Empty(NO_SESSION.to_string()));
    }
    let at = |name: &str| GROUPS.iter().position(|g| *g == name).unwrap_or(0);
    let (fi, ii) = (at("foreign"), at("institution"));
    let mut chosen: Option<(usize, Option<f64>, Option<f64>)> = None;
    let mut no_trade_at: Option<usize> = None;
    for i in (0..cells.len()).rev() {
        match &cells[i] {
            Cell::Unknown => continue,
            Cell::NoTrade => {
                no_trade_at.get_or_insert(i);
            }
            Cell::Row(_, groups) => {
                let (foreign, institution) = (groups[fi].1, groups[ii].1);
                if foreign.is_none() && institution.is_none() {
                    continue;
                }
                chosen = Some((i, foreign, institution));
                break;
            }
        }
    }
    let mut notes: Vec<String> = Vec::new();
    let (index, foreign, institution) = match (chosen, no_trade_at) {
        (Some(found), _) => found,
        (None, Some(i)) => {
            notes.push(format!(
                "{} 거래 없음(순매수 0) — 창 안에 실제 행 없음",
                label(sessions[i])
            ));
            (i, Some(0.0), Some(0.0))
        }
        (None, None) => {
            return Err(Fail::Empty(format!(
                "investor_flows 최근 {}세션의 행 모두 외국인·기관 순매수 금액 칸 비어 있음",
                sessions.len()
            )));
        }
    };
    let session = label(sessions[index]);
    let later = &cells[index + 1..];
    let no_trade_later = later.iter().filter(|c| **c == Cell::NoTrade).count();
    let behind = later.len() - no_trade_later;
    if no_trade_later > 0 {
        notes.push(format!(
            "그 뒤 {no_trade_later}세션 거래 없음 — 마지막 실제 행 {session}"
        ));
    }
    if behind > 0 {
        notes.push(format!(
            "investor_flows {session} 까지 — 그 뒤 완료 세션 {behind}개 적재 전이거나 값 없음"
        ));
    }
    let rev = revision(
        "investor_flows_supply_",
        &format!(
            "{}|{session}|{}|{}|KRW",
            request.symbol,
            repr(foreign),
            repr(institution)
        ),
    );
    let evidence = Evidence::usable(
        "ownership",
        SOURCE,
        rev.clone(),
        vec![rev.clone()],
        &request.pit_cutoff,
        behind > 0,
        Some(1.0),
        (!notes.is_empty()).then(|| notes.join(" · ")),
    );
    let mut d = PyDict::new();
    d.set("data_date", session.as_str());
    d.set("observed_at", request.pit_cutoff.as_str());
    d.set("source_unit", "KRW");
    d.set("source_revision", rev.as_str());
    d.set(
        "foreign_net_buy",
        foreign.map_or(PyValue::Null, PyValue::Float),
    );
    d.set(
        "institution_net_buy",
        institution.map_or(PyValue::Null, PyValue::Float),
    );
    Ok(Loaded {
        evidence,
        payload: PyValue::Dict(d),
    })
}

/// Both sections of `request` from the batch window and the completed sessions `completed`
/// (`Date32`, ascending — the price section's).
pub fn load(
    request: &Request,
    window: &std::result::Result<FlowWindow, String>,
    completed: &[i32],
) -> Flows {
    let both = |fail: Fail| Flows {
        flow_evidence: fail.evidence("investor_flow", SOURCE),
        flow_payload: None,
        supply_evidence: fail.evidence("ownership", SOURCE),
        supply_payload: None,
    };
    if completed.is_empty() {
        return both(Fail::Unavailable(
            "완료 거래일 확인 불가 — 완료 일봉 없음(가격 구획)".to_string(),
        ));
    }
    let window = match window {
        Ok(window) => window,
        Err(why) => {
            return both(Fail::Unavailable(format!(
                "investor_flows 읽기 실패: {why}"
            )));
        }
    };
    let sessions: Vec<NaiveDate> = completed[completed.len().saturating_sub(SESSIONS)..]
        .iter()
        .filter_map(|d| date_of(*d))
        .collect();
    let cells = cells(window, &request.symbol, &sessions);
    let (flow_evidence, flow_payload) = super::settle(
        investor_flow(request, &sessions, &cells),
        "investor_flow",
        SOURCE,
    );
    let (supply_evidence, supply_payload) =
        super::settle(supply(request, &sessions, &cells), "ownership", SOURCE);
    Flows {
        flow_evidence,
        flow_payload,
        supply_evidence,
        supply_payload,
    }
}

/// The sessions the batch window reads: every day of `lanes`' bars within `days_back` calendar
/// days of `last_day` (`Date32`), ascending (each document's sessions are a subset).
pub fn window_sessions<'a>(
    lanes: impl Iterator<Item = &'a [crate::company_us::price::DayBar]>,
    last_day: i32,
    days_back: i32,
) -> Vec<NaiveDate> {
    let mut days: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();
    for bars in lanes {
        for bar in bars {
            if bar.day > last_day - days_back && bar.day <= last_day {
                days.insert(bar.day);
            }
        }
    }
    days.into_iter().filter_map(date_of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("day")
    }

    fn row(id: &str, foreign: f64) -> Cell {
        let mut groups = vec![(Some(1.0), Some(10.0)); GROUPS.len()];
        groups[0] = (Some(foreign), Some(foreign * 100.0));
        Cell::Row(id.to_string(), groups)
    }

    #[test]
    fn the_series_runs_back_from_the_newest_known_session_and_unknown_breaks_it() {
        let sessions = vec![
            day("2026-10-12"),
            day("2026-10-13"),
            day("2026-10-14"),
            day("2026-10-15"),
        ];
        let cells = vec![row("a", 1.0), Cell::Unknown, Cell::NoTrade, row("d", 2.0)];
        let request = Request::new("005930", 1_792_105_200_000_000_000);
        let done = investor_flow(&request, &sessions, &cells).expect("flow");
        assert_eq!(done.evidence.health, super::super::Health::Live);
        let rows = done
            .payload
            .as_dict()
            .and_then(|d| d.get("rows"))
            .and_then(PyValue::as_list)
            .expect("rows");
        assert_eq!(
            rows.len(),
            2,
            "the NO_TRADE and the newest row; the unknown breaks the run"
        );
        assert!(
            done.evidence
                .blank_reason
                .as_deref()
                .is_some_and(|r| r.contains("2026-10-13 의 investor_flows 행 없음"))
        );
        // The newest unknown: STALE; the supply snapshot takes the newest real row.
        let later = vec![row("a", 1.0), Cell::NoTrade, row("c", 3.0), Cell::Unknown];
        let flow = investor_flow(&request, &sessions, &later).expect("flow");
        assert_eq!(flow.evidence.health, super::super::Health::Stale);
        let supply = supply(&request, &sessions, &later).expect("supply");
        let d = supply.payload.as_dict().expect("dict");
        assert_eq!(
            d.get("data_date").and_then(PyValue::as_str),
            Some("2026-10-14")
        );
        assert_eq!(d.get("foreign_net_buy"), Some(&PyValue::Float(300.0)));
        assert_eq!(supply.evidence.health, super::super::Health::Stale);
        // Only no-trade sessions: 0 · 0 with the note.
        let quiet = vec![Cell::Unknown, Cell::NoTrade, Cell::Unknown, Cell::Unknown];
        let supply = supply_only(&request, &sessions, &quiet);
        assert!(supply.contains("거래 없음"));
    }

    fn supply_only(request: &Request, sessions: &[NaiveDate], cells: &[Cell]) -> String {
        supply(request, sessions, cells)
            .expect("supply")
            .evidence
            .blank_reason
            .unwrap_or_default()
    }
}
