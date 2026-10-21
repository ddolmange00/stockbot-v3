//! `ui.screener.v1` `markets.<M>.hidden_gem` — the `STRATEGY.md` §3-2
//! HIDDEN_GEM inputs as the producer last wrote them (`acc_inputs.v1`,
//! `data/state/acc_inputs/<MARKET>/`, `composition/acc_inputs.rs`) and the
//! four conditions **as the Rust kernel judges them** (`stock_strategy::
//! accumulate`) — the screen computes nothing.
//!
//! The snapshot shown is the latest one produced at or before the tick. It is
//! judged for the decision date `max(today in the market's zone, as_of + 1
//! day)` with the snapshot's `as_of_date` as the last trading day before it —
//! the day the runtime grades it for (`composition/derive_acc.rs`), so the
//! screen and the runner agree; the date is stated (`decision_date`).
//!
//! ④ 차트 (대표님 확정 2026-09-27) is judged by the runner from each
//! instrument's completed daily bars (`derive_acc.rs`); this screen reads no
//! bars, so here ④ is `UNKNOWN` with that stated ([`CHART_NOT_READ`]) and no
//! instrument shows `A` or `B` — the runner's `HIDDEN_GEM.GRADE` fact is the
//! grade a decision reads.
//!
//! The conditions' definitions are the kernel's (정민님 위임 결정 2026-10-21,
//! `stock_strategy::accumulate` module doc · `STRATEGY.md` §3-2): no list of
//! open owner rulings is sent — each row's `notes` name the input that is
//! missing for that instrument instead.
//!
//! Block: `snapshot{id, as_of_date, produced_at, instruments}`,
//! `decision_date`, `sources[]` (the producer's own runs; the KRX issuer-link
//! source's `detail` is its one count line, [`source_detail`]), `unsupported{input:
//! reason}` (what has no source in this market, and which source would make
//! it exist), `counts{instruments, grades{A,B,C}, undecided, met_any,
//! conditions{quality|neglect|catalyst|chart:{MET,NOT_MET,UNKNOWN}}}`,
//! `rows[{code, name, grade, met, unknown, conditions{…:{verdict, notes}}}]`
//! (instruments with at least one condition met, most met first, at most
//! [`ROWS`]; `rows_total`) and `refused_files[]`. Without a snapshot the block
//! is `null` and `hidden_gem_blank_reason` says why.

use std::path::Path;

use chrono::{Days, NaiveDate};
use serde_json::{Map, Value, json};
use stock_domain::market::MarketId;
use stock_strategy::accumulate::{self, DecisionDay, Input, Reading, Verdict};

use super::blank;
use super::briefing::{View, market_trading_date};
use super::envelope::SourceFile;
use crate::composition::acc_inputs::{AccInputBook, AccSnapshot};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// Repository-relative directory of the snapshots.
pub const ACC_INPUTS_DIR: &str = "data/state/acc_inputs";
/// Rows of the table.
pub const ROWS: usize = 200;
/// ④'s note on this screen (module doc).
pub const CHART_NOT_READ: &str = "러너가 완료 일봉으로 판정 — 이 화면은 계산하지 않음";
/// The producer's preferred-share → issuer link source (`ingest_acc_inputs.py`).
pub const LINK_SOURCE: &str = "krx_isin_issuer_link";
/// Where a snapshot written before 2026-10-21 starts the whole pair table in
/// that source's `detail`.
const LINK_PAIRS: &str = " · 우선주<발행사";

/// The book over `root`'s snapshot directory.
pub fn book(root: &Path) -> AccInputBook {
    AccInputBook::new(Some(root.join(ACC_INPUTS_DIR)))
}

fn market_id(market: &str) -> MarketId {
    if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The latest snapshot of `market` produced at or before `now_us`.
fn latest<'b>(book: &'b AccInputBook, market: &str, now_us: i64) -> Option<&'b AccSnapshot> {
    book.held(market_id(market))
        .iter()
        .rev()
        .find(|s| s.produced_at_ns / 1_000 <= now_us)
        .map(|s| s.as_ref())
}

/// `source.files` entry of one market's folder.
pub fn file(book: &AccInputBook, market: &str, now_us: i64) -> SourceFile {
    let path = format!("{ACC_INPUTS_DIR}/{market}");
    match latest(book, market, now_us) {
        Some(snapshot) => SourceFile {
            name: if market == "US" {
                "acc_inputs_us"
            } else {
                "acc_inputs_kr"
            },
            path,
            mtime: rfc3339_micros(snapshot.produced_at_ns / 1_000),
            status: SourceStatus::Ok,
            blank_reason: None,
        },
        None => SourceFile {
            name: if market == "US" {
                "acc_inputs_us"
            } else {
                "acc_inputs_kr"
            },
            path,
            mtime: None,
            status: SourceStatus::Missing,
            blank_reason: Some(format!(
                "꿀종목 입력 자료 없음 — 꿀종목 입력 수집 작업({market})이 아직 돌지 않음"
            )),
        },
    }
}

fn reading(reading: &Reading) -> Value {
    json!({"verdict": reading.verdict.code(), "notes": reading.notes})
}

/// The block and its blank reason.
pub fn block(view: &View<'_>, book: &AccInputBook, market: &str) -> (Value, Value) {
    let now_us = view.context().now_us;
    let Some(snapshot) = latest(book, market, now_us) else {
        return (
            Value::Null,
            json!(format!(
                "꿀종목 입력 스냅샷 없음 — 생산자 ingest_acc_inputs --market {market} 가 아직 쓰지 않음"
            )),
        );
    };
    let today = market_trading_date(market, now_us)
        .and_then(|text| NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok());
    let after = snapshot.as_of_date.checked_add_days(Days::new(1));
    let Some(date) = today.max(after) else {
        return (Value::Null, json!("판정일을 정할 수 없음(시계)"));
    };
    let day = DecisionDay {
        date,
        previous_session: snapshot.as_of_date,
    };
    let mut grades =
        Map::from_iter([("A", 0), ("B", 0), ("C", 0)].map(|(k, v)| (k.to_string(), json!(v))));
    let mut conditions = Map::new();
    for name in ["quality", "neglect", "catalyst", "chart"] {
        conditions.insert(
            name.to_string(),
            json!({"MET": 0, "NOT_MET": 0, "UNKNOWN": 0}),
        );
    }
    let bump = |map: &mut Map<String, Value>, name: &str, key: &str| {
        if let Some(Value::Object(inner)) = map.get_mut(name) {
            let next = inner.get(key).and_then(Value::as_u64).unwrap_or(0) + 1;
            inner.insert(key.to_string(), json!(next));
        }
    };
    let mut undecided = 0_u64;
    let mut met_any = 0_u64;
    let mut rows: Vec<(u8, String, Value)> = Vec::new();
    let chart = Reading::new(Verdict::Unknown).note(Verdict::Unknown, "차트", CHART_NOT_READ);
    for code in snapshot.instruments() {
        let evaluation = accumulate::evaluate(&snapshot.inputs(code), &chart, day);
        match evaluation.grade {
            Some(grade) => {
                let key = grade.code().to_string();
                let next = grades.get(&key).and_then(Value::as_u64).unwrap_or(0) + 1;
                grades.insert(key, json!(next));
            }
            None => undecided += 1,
        }
        for (name, r) in [
            ("quality", &evaluation.quality_condition),
            ("neglect", &evaluation.neglect),
            ("catalyst", &evaluation.catalyst),
            ("chart", &evaluation.chart),
        ] {
            bump(&mut conditions, name, r.verdict.code());
        }
        if evaluation.met == 0 {
            continue;
        }
        met_any += 1;
        let (name, name_why) = view.name(Some(market), Some(code), None);
        let mut row = json!({
            "code": code,
            "name": name,
            "grade": evaluation.grade.map(|g| g.code()),
            "met": evaluation.met,
            "unknown": evaluation.unknown,
            "conditions": {
                "quality": reading(&evaluation.quality_condition),
                "neglect": reading(&evaluation.neglect),
                "catalyst": reading(&evaluation.catalyst),
                "chart": reading(&evaluation.chart),
            },
        });
        let unknown = evaluation.unknown;
        blank::reason_nulls(&mut row, |key| match key {
            // `Evaluation::grade`: set when no open condition can change it.
            "grade" => blank::unjudgeable(
                format!("등급 미정 — 판정 안 된 조건 {unknown}개가 등급을 바꿀 수 있음"),
                "꿀종목 조건 판정(품질·소외·촉매·차트)",
                "조건 미판정",
            ),
            _ => blank::unjudgeable(
                name_why
                    .clone()
                    .unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
                "종목 사전",
                "이름 없음",
            ),
        });
        rows.push((evaluation.met, code.to_string(), row));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let rows_total = rows.len();
    let rows: Vec<Value> = rows.into_iter().take(ROWS).map(|(_, _, row)| row).collect();
    let defaults = snapshot.defaults();
    let mut unsupported = Map::new();
    for (name, why) in [
        ("financials", reason_of(&defaults.financials)),
        ("coverage", reason_of(&defaults.coverage)),
        ("holdings", reason_of(&defaults.holdings)),
        ("buybacks", reason_of(&defaults.catalyst.buybacks)),
        ("insider", reason_of(&defaults.catalyst.insider)),
        ("flows", reason_of(&defaults.catalyst.flows)),
        ("earnings", reason_of(&defaults.catalyst.earnings)),
        ("disclosures", reason_of(&defaults.disclosures)),
    ] {
        if let Some(why) = why {
            unsupported.insert(name.to_string(), json!(why));
        }
    }
    let prefix = format!("{market}/");
    let refused: Vec<Value> = book
        .refused()
        .iter()
        .filter(|(name, _)| name.starts_with(&prefix))
        .map(|(name, why)| json!({"file": name, "reason": why}))
        .collect();
    let block = json!({
        "snapshot": {
            "id": snapshot.id,
            "as_of_date": snapshot.as_of_date.to_string(),
            "produced_at": rfc3339_micros(snapshot.produced_at_ns / 1_000),
            "instruments": snapshot.len(),
        },
        "decision_date": date.to_string(),
        "sources": snapshot.sources.iter().map(|s| json!({
            "source_id": s.source_id,
            "status": s.status,
            "detail": source_detail(&s.source_id, s.detail.as_deref()),
        })).collect::<Vec<_>>(),
        "unsupported": unsupported,
        "counts": {
            "instruments": snapshot.len(),
            "grades": grades,
            "undecided": undecided,
            "met_any": met_any,
            "conditions": conditions,
        },
        "rows": rows,
        "rows_total": rows_total,
        "refused_files": refused,
    });
    (block, Value::Null)
}

/// A source's `detail` as the screen shows it. The issuer-link source of a
/// snapshot written before 2026-10-21 carries every pair and code list (the
/// full text stays in the snapshot file); the screen gets its counts in the
/// producer's current line: `우선주 연결 N · 발행사 미확인 M · 발행사 보통주
/// 불명 K (KRX 표본 D)`. Any other detail is shown as written.
pub fn source_detail(source_id: &str, detail: Option<&str>) -> Option<String> {
    let detail = detail?;
    if source_id != LINK_SOURCE || !detail.contains(LINK_PAIRS) {
        return Some(detail.to_string());
    }
    // The old line: `표준코드 발행체 · 표본 D · 연결 N · 발행사 스냅샷에 없음 M [...] ·
    // 발행사 보통주 불명 K [...] · 우선주<발행사 P<I ...`.
    let after = |label: &str| -> Option<String> {
        let rest = detail.split_once(label)?.1;
        let value: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        (!value.is_empty()).then_some(value)
    };
    match (
        after(" · 연결 "),
        after("발행사 스냅샷에 없음 "),
        after("발행사 보통주 불명 "),
    ) {
        (Some(linked), Some(absent), Some(unknown)) => Some(format!(
            "우선주 연결 {linked} · 발행사 미확인 {absent} · 발행사 보통주 불명 {unknown}{}",
            after("표본 ")
                .map(|day| format!(" (KRX 표본 {day})"))
                .unwrap_or_default()
        )),
        // Not the line this reader knows: everything before the pair table,
        // without the bracketed code lists.
        _ => {
            let head = detail.split(LINK_PAIRS).next().unwrap_or(detail);
            let mut out = String::with_capacity(head.len());
            let mut depth = 0_u32;
            for c in head.chars() {
                match c {
                    '[' => depth += 1,
                    ']' => depth = depth.saturating_sub(1),
                    _ if depth == 0 => out.push(c),
                    _ => {}
                }
            }
            Some(out.split_whitespace().collect::<Vec<_>>().join(" "))
        }
    }
}

/// An input every instrument takes from the snapshot's defaults as
/// unsupported, and why.
fn reason_of<T>(input: &Input<T>) -> Option<String> {
    match input {
        Input::Unsupported(why) => Some(why.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_issuer_link_detail_is_one_count_line_on_the_screen() {
        let old = concat!(
            "표준코드 발행체 · 표본 2026-10-19 · 연결 113 · 발행사 스냅샷에 없음 1 ['0220WL']",
            " · 발행사 보통주 불명 0 [] · 우선주<발행사 000087<000080 000105<000100"
        );
        assert_eq!(
            source_detail(LINK_SOURCE, Some(old)).as_deref(),
            Some("우선주 연결 113 · 발행사 미확인 1 · 발행사 보통주 불명 0 (KRX 표본 2026-10-19)")
        );
        // The producer's current line, and any other source, pass as written.
        let new = "우선주 연결 113 · 발행사 미확인 1 · 발행사 보통주 불명 0 (KRX 표본 2026-10-19)";
        assert_eq!(source_detail(LINK_SOURCE, Some(new)).as_deref(), Some(new));
        assert_eq!(
            source_detail("dart_list", Some("정기 2 · 우선주<발행사 x")).as_deref(),
            Some("정기 2 · 우선주<발행사 x")
        );
        assert_eq!(source_detail(LINK_SOURCE, None), None);
        // An unknown shape keeps its head without the code lists.
        assert_eq!(
            source_detail(
                LINK_SOURCE,
                Some("어떤 줄 ['A', 'B'] 끝 · 우선주<발행사 1<2")
            )
            .as_deref(),
            Some("어떤 줄 끝")
        );
    }
}
