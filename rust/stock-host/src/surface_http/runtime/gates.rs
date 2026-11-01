//! `ui.runtime_gates.v1` — the runner's gate preview now (desk <-> runner parity 5;
//! `composition::gate_preview`, kept on each A/B candidate's day row — `candidate_day.gate_*`,
//! FIX-1025 E9): `GET /api/v1/runtime/gates?market=KR|US`, read on request
//! (`source.kind = RUNTIME`).
//!
//! For each A/B candidate of the market's latest session that the runner previewed, what the
//! planner's own gates 0–5 made of it had it triggered at the verdict's instant, for the market's
//! Shadow account — alone, before arbitration (gate 6) and the order: the refusing gate, the §15
//! reason and the planner's condition verbatim; or the sized request; or why it could not be
//! previewed. Nothing here judges a gate again, scores or ranks: every value is the runner's row.
//! A C or D name has no day row (`candidate_day_names` keeps its name only), so its verdict is not
//! here — under the A·B entry rule (FIX-1025 D7) the gate refuses it by grade.
//!
//! * `preview` — `null` when no row of the session carries a verdict (with `blank_reason`: no day
//!   record of the market, or none previewed — never "nothing waits"); else:
//!   * `session` — the market's latest session of the day records;
//!   * `every_s` — the deployed interval (`runner.gate_preview_every_s` of the shadow config the
//!     desk reads, absent = 15 s); `null` with why when the file turns the preview off or does not
//!     read;
//!   * `written_at` — the newest verdict's instant. The runner previews every `every_s` but
//!     writes a candidate's verdict only when its codes change (the numbers of a verdict that stays
//!     are not written again), so an item's `at` is when its verdict was judged, not when it was
//!     last looked at;
//!   * `items[]` — one per previewed candidate, in (account, candidate) order: `candidate_id`,
//!     `account`, `instrument`, `symbol` (the deployment's venue symbol, as the runtime models
//!     state it — what the instrument page matches), `name`, `at`, `verdict` (`REFUSED` · `PASS` ·
//!     `NOT_PREVIEWED`), `codes` (the verdict's codes: `GATE_<n>`, the §15 reason, the
//!     condition's own code — or `PASS`, or `NOT_PREVIEWED` and its code), and `detail` = the
//!     runner's words and numbers as written (`GatePreview::detail`: `gate`, `reason`, `quality`,
//!     `condition`; or `qty`, `limit`, `sector`, `budget_1r`, `final_mult_ppm`, `axes_ppm`,
//!     `fee_budget`, `requested`, `exposure`, `loss`, `adv_cap_qty`, `unobserved`,
//!     `ladder_tranches`; or `code`, `why`), its `source_decided_at_ns` as `source_decided_at`
//!     (the waiting decision the draft was taken from);
//!   * `counts` — the items per verdict and per refusing gate (counted, not judged).

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::{Map, Value, json};
use stock_domain::sqlite::day_records::{self, StoredCandidateDay};

use super::read::InstrumentMap;
use super::{Answer, at_ns, check_market, named, open_all};
use crate::surface_http::briefing::NameIndex;

/// `ui.runtime_gates.v1`.
pub const RUNTIME_GATES: &str = "ui.runtime_gates.v1";
/// Where the verdicts are read from.
const SOURCE: &str = "runtime.sqlite candidate_day";

/// The answer for `market` (`KR` · `US`).
pub fn gates(config: &super::RuntimeConfig, names: &NameIndex, market: Option<&str>) -> Answer {
    let market = check_market(market)?;
    if !config.configured() {
        return Ok((
            blank(
                market,
                "러너 상태 디렉터리가 설정되지 않음 — 러너 관문 미리보기를 읽지 않음",
            ),
            Vec::new(),
        ));
    }
    let opened = open_all(config);
    // The deployed interval: `Ok(None)` = the file turns the preview off.
    let every = crate::surface_http::outlook::shadow(config)
        .map(|(shadow, _)| shadow.gate_preview_every_ns());
    let mut items: Vec<Value> = Vec::new();
    let mut sessions: Vec<String> = Vec::new();
    let mut rows_read = 0_usize;
    let mut unread: Vec<String> = Vec::new();
    for (dir, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else {
            continue;
        };
        match latest_rows(conn, market) {
            Ok(None) => {}
            Ok(Some((session, rows))) => {
                rows_read += rows.len();
                items.extend(
                    rows.iter()
                        .filter_map(|stored| item(stored, names, &opened.instruments)),
                );
                sessions.push(session);
            }
            Err(why) => unread.push(format!("{}: {why}", dir.display())),
        }
    }
    if !unread.is_empty() {
        return Ok((
            blank(
                market,
                &format!("러너 일일 후보 기록을 읽지 못함 — {}", unread.join("; ")),
            ),
            opened.files,
        ));
    }
    sessions.sort();
    let Some(session) = sessions.last().cloned() else {
        return Ok((
            blank(
                market,
                "러너 일일 후보 기록(candidate_day)에 이 시장의 세션이 없음 — 러너가 이 시장의 A·B 후보를 아직 기록하지 않음",
            ),
            opened.files,
        ));
    };
    if items.is_empty() {
        let why = match &every {
            Ok(None) => "배포 설정에서 관문 미리보기가 꺼져 있음(runner.gate_preview_every_s = 0)",
            _ => {
                "러너 미리보기가 이 세션에 아직 돌지 않았거나 꺼져 있음(runner.gate_preview_every_s = 0)"
            }
        };
        return Ok((
            blank(
                market,
                &format!(
                    "{session} 의 A·B 후보 {rows_read}개 중 관문 미리보기 판정이 기록된 후보 없음 — {why}"
                ),
            ),
            opened.files,
        ));
    }
    items.sort_by(|a, b| {
        let key = |v: &Value| {
            (
                v["account"].as_str().unwrap_or_default().to_string(),
                v["candidate_id"].as_str().unwrap_or_default().to_string(),
            )
        };
        key(a).cmp(&key(b))
    });
    let mut by_verdict: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_gate: BTreeMap<String, usize> = BTreeMap::new();
    for item in &items {
        if let Some(verdict) = item["verdict"].as_str() {
            *by_verdict.entry(verdict.to_string()).or_default() += 1;
        }
        if let Some(gate) = item["detail"]["gate"].as_str() {
            *by_gate.entry(gate.to_string()).or_default() += 1;
        }
    }
    let written = items
        .iter()
        .filter_map(|item| item["at"].as_str().map(str::to_string))
        .max();
    let mut preview = json!({
        "session": session,
        "written_at": written,
        "every_s": every.as_ref().ok().copied().flatten().map(|ns| ns / 1_000_000_000),
        "counts": {"by_verdict": by_verdict, "by_gate": by_gate},
        "items": items,
    });
    crate::surface_http::blank::reason_nulls(&mut preview, |key| match (key, &every) {
        ("every_s", Ok(_)) => crate::surface_http::blank::not_applicable(
            "배포 설정에서 관문 미리보기가 꺼져 있음(runner.gate_preview_every_s = 0) — 판정은 꺼지기 전 기록",
        ),
        ("every_s", Err(why)) => crate::surface_http::blank::unjudgeable(
            format!(
                "배포 설정을 읽지 못해 미리보기 박자(runner.gate_preview_every_s)를 읽지 못함 — {why}"
            ),
            "shadow_config runner.gate_preview_every_s",
            "읽지 못함",
        ),
        _ => crate::surface_http::blank::unjudgeable(
            "판정 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            SOURCE,
            "범위 밖",
        ),
    });
    let data = json!({
        "market": market,
        "preview": preview,
        "blank_reason": null,
    });
    Ok((data, opened.files))
}

fn blank(market: &str, why: &str) -> Value {
    json!({
        "market": market,
        "preview": null,
        "blank_reason": why,
    })
}

/// The market's latest session of the day records and its A/B rows; `None` when the records
/// name no session of the market.
fn latest_rows(
    conn: &Connection,
    market: &str,
) -> Result<Option<(String, Vec<StoredCandidateDay>)>, String> {
    let session: Option<String> = conn
        .query_row(
            "SELECT max(session) FROM candidate_day WHERE market = ?1",
            [market],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let Some(session) = session else {
        return Ok(None);
    };
    let rows = day_records::candidate_days(conn, &session, market).map_err(|e| e.to_string())?;
    Ok(Some((session, rows)))
}

/// One previewed candidate as the runner wrote it; `None` for a row without a verdict.
fn item(
    stored: &StoredCandidateDay,
    names: &NameIndex,
    instruments: &InstrumentMap,
) -> Option<Value> {
    let gate = stored.gate.as_ref()?;
    let mut detail: Map<String, Value> = serde_json::from_str::<Value>(&gate.detail_json)
        .ok()
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    let candidate = detail.remove("candidate_id");
    let account = detail.remove("account");
    let decided = detail.remove("source_decided_at_ns");
    let decided_at = decided
        .as_ref()
        .and_then(Value::as_i64)
        .and_then(at_ns)
        .map_or(Value::Null, Value::String);
    if decided_at.is_null() {
        detail.insert(
            "source_decided_at_blank_reason".to_string(),
            if decided.as_ref().is_some_and(Value::is_null) {
                crate::surface_http::blank::not_applicable(
                    "이 후보에는 초안을 만들 대기 판단이 없음(재기동 뒤 첫 대기 판단 전 등) — 결정 시각 없음",
                )
            } else {
                crate::surface_http::blank::unjudgeable(
                    "미리보기 detail 에 결정 시각(source_decided_at_ns)이 없거나 시각으로 쓰지 못함",
                    SOURCE,
                    "시각 없음",
                )
            },
        );
    }
    detail.insert("source_decided_at".to_string(), decided_at);
    let instrument = &stored.row.symbol;
    let symbol = instruments.symbol(instrument);
    let market = stored.row.market.as_str();
    let (name, name_why) = named(names, Some(market), symbol);
    let mut item = json!({
        "candidate_id": candidate,
        "account": account,
        "instrument": instrument,
        "symbol": symbol,
        "name": name,
        "at": at_ns(gate.at_ns),
        "verdict": gate.verdict,
        "codes": gate.codes.split(';').collect::<Vec<_>>(),
        "detail": Value::Object(detail),
    });
    crate::surface_http::blank::reason_nulls(&mut item, |key| match key {
        "symbol" | "name" => crate::surface_http::blank::unjudgeable(
            name_why
                .clone()
                .unwrap_or_else(|| "배포 설정 종목 지도에 이 종목이 없음".to_string()),
            "배포 설정 종목 지도 · 종목 사전",
            "없음",
        ),
        "at" => crate::surface_http::blank::unjudgeable(
            "판정 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            SOURCE,
            "범위 밖",
        ),
        _ => crate::surface_http::blank::unjudgeable(
            format!("관문 판정 기록에 {key} 값이 없음"),
            SOURCE,
            "값 없음",
        ),
    });
    Some(item)
}

#[cfg(test)]
mod tests {
    use stock_domain::sqlite::day_records::{CandidateDay, CandidateGate, GateVerdict};

    use super::*;

    /// FIX-1025 E9 (consumer): the route's items are the day rows' verdicts as the runner wrote
    /// them — codes split, the words and numbers verbatim, the decision instant as a time, the
    /// unmapped symbol said why; a row without a verdict is no item; a session without any
    /// verdict, or no session, is `null` with the exact reason.
    #[test]
    fn the_preview_is_the_day_rows_verdicts() {
        let mut conn = Connection::open_in_memory().expect("memory");
        conn.execute_batch(stock_domain::sqlite::DAY_RECORDS_DDL)
            .expect("day records");
        assert_eq!(latest_rows(&conn, "KR").expect("read"), None);
        let card = |symbol: &str| CandidateDay {
            session: "2026-10-26".into(),
            market: "KR".into(),
            symbol: symbol.into(),
            strategy: "S04_SWING_BREAKOUT@1.9.0".into(),
            setup: "PB-BRK".into(),
            grade: "A".into(),
            score_ppm: 800_000,
            s_ppm: None,
            p_ppm: Some(800_000),
            w_ppm: None,
            indicators_json: "[]".into(),
            scenario_json: None,
            stock_grade: None,
            stock_grade_json: None,
        };
        let tx = conn.transaction().expect("tx");
        day_records::write_candidate_day(&tx, &card("KRX:005930"), 1).expect("card");
        day_records::write_candidate_day(&tx, &card("KRX:000660"), 1).expect("card");
        tx.commit().expect("commit");
        let (session, rows) = latest_rows(&conn, "KR").expect("read").expect("a session");
        assert_eq!(session, "2026-10-26");
        let names = NameIndex::default();
        let instruments = InstrumentMap::default();
        assert!(
            rows.iter()
                .all(|row| item(row, &names, &instruments).is_none()),
            "no verdict yet: no item"
        );
        let detail = json!({
            "outcome": "REFUSED",
            "gate": "3",
            "reason": "SAFETY_DENY",
            "quality": "HEALTHY",
            "condition": "TRUTH_MISSING: broker truth of KRX:005930 is not MATCHED",
            "source_decided_at_ns": 1_791_765_000_000_000_000_i64,
            "candidate_id": "KRX:005930:S04_SWING_BREAKOUT@1.9.0:A2:DAYS:1",
            "account": "KR-PAPER-1",
        });
        let tx = conn.transaction().expect("tx");
        day_records::write_candidate_gate(
            &tx,
            &CandidateGate {
                session: "2026-10-26".into(),
                market: "KR".into(),
                symbol: "KRX:005930".into(),
                strategy: "S04_SWING_BREAKOUT@1.9.0".into(),
                gate: GateVerdict {
                    verdict: "REFUSED".into(),
                    codes: "GATE_3;SAFETY_DENY;TRUTH_MISSING".into(),
                    detail_json: detail.to_string(),
                    at_ns: 1_791_765_015_000_000_000,
                },
            },
        )
        .expect("verdict");
        tx.commit().expect("commit");
        let (_, rows) = latest_rows(&conn, "KR").expect("read").expect("a session");
        let items: Vec<Value> = rows
            .iter()
            .filter_map(|row| item(row, &names, &instruments))
            .collect();
        assert_eq!(items.len(), 1, "one previewed candidate");
        let kr = &items[0];
        assert_eq!(kr["verdict"], "REFUSED");
        assert_eq!(kr["account"], "KR-PAPER-1");
        assert_eq!(
            kr["codes"],
            json!(["GATE_3", "SAFETY_DENY", "TRUTH_MISSING"])
        );
        assert_eq!(kr["detail"]["gate"], "3");
        assert!(kr["detail"]["source_decided_at"].is_string());
        assert!(kr["detail"].get("source_decided_at_ns").is_none());
        assert!(kr["detail"].get("candidate_id").is_none());
        assert_eq!(kr["symbol_blank_reason"]["code"], "UNJUDGEABLE", "{kr}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(kr).is_empty(),
            "{kr}"
        );
    }
}
