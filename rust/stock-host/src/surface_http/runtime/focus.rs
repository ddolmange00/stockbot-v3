//! Which candidate rows a desk list carries in full (정민님 2026-10-22: "대기·후보를 전부 보일 필요
//! 없음 — 시나리오가 만들어졌고 진입선 가까이 온 것, 보유·주문 중인 것만; 나머지는 상태·사유별 개수").
//!
//! The US waiting list held 1,729 ready scenarios; the 1 MB envelope cut it to 194 rows and the
//! candidate list to none, with nothing on screen saying so. A row is carried when the runner
//! says it matters now — never by a rule of the desk's own:
//!
//! - its entry works (`entry_state` `ORDER_PENDING`, `ACTIVE`), or
//! - the runner's HOT demand (`<state-dir>/hot_demand.v1.json`, `stock_stream::hot_demand`, the
//!   document the collector allocates its socket from) puts its instrument within reach of the
//!   line — a lot or a working order, or a candidate within one ATR of its entry
//!   ([`HotDemandEntry::socket`], FIX-1021 §2-5: `|price − E| / ATR ≤ 1`).
//!
//! Every other row is counted by why it is not carried (`hidden`): farther than one ATR
//! (`FAR`), its distance not stated with the runner's own cause (`NO_LINE` · `NO_CLOSE` ·
//! `NO_ATR`), or no claim in the document (`NOT_CLAIMED`). Without a readable, current document
//! nothing is filtered: every row is carried (the envelope's cut, marked, is the bound) and
//! `blank_reason` says why the focus could not be applied.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Map, Value, json};
use stock_stream::hot_demand::{HOT_DEMAND_STALE_NS, HotDemandDocument, HotDemandEntry};

/// The runner's proximity claims of every deployment, by instrument id.
#[derive(Debug, Default)]
pub struct Focus {
    claims: BTreeMap<String, Claim>,
    /// Why no focus applies (no document, unreadable, stale) — every row is carried.
    blank_reason: Option<String>,
}

#[derive(Debug, Clone)]
struct Claim {
    within_reach: bool,
    distance_atr_milli: Option<u32>,
    cause: Option<String>,
}

/// Why a row is not carried, in the order `hidden.by_reason` states them.
const HIDDEN_ORDER: [(&str, &str); 6] = [
    ("FAR", "진입선에서 1 ATR 밖"),
    (
        "DISCOVERED",
        "발견 단계(진입선 전 — 러너가 HOT 으로 묻지 않음)",
    ),
    ("NO_LINE", "진입선 미게시"),
    ("NO_CLOSE", "현재가(완료봉) 없음"),
    ("NO_ATR", "ATR 없음"),
    ("NOT_CLAIMED", "러너 HOT 수요 문서에 없음"),
];

impl Focus {
    /// The documents of `state_dirs` as of `now_ns`.
    pub fn read(state_dirs: &[PathBuf], now_ns: i64) -> Focus {
        let mut documents = Vec::new();
        let mut problems = Vec::new();
        for dir in state_dirs {
            match HotDemandDocument::read(dir) {
                Ok(Some(document)) => documents.push(document),
                Ok(None) => problems.push("러너가 아직 쓰지 않음(파일 없음)".to_string()),
                Err(error) => problems.push(format!("{}: {error}", dir.display())),
            }
        }
        problems.dedup();
        Focus::of(&documents, &problems, now_ns)
    }

    fn of(documents: &[HotDemandDocument], problems: &[String], now_ns: i64) -> Focus {
        if documents.is_empty() {
            return Focus {
                claims: BTreeMap::new(),
                blank_reason: Some(if problems.is_empty() {
                    "러너 배포가 설정되지 않아 HOT 수요 문서(hot_demand.v1)를 읽지 않음 — 행 전부 게시".to_string()
                } else {
                    format!(
                        "러너 HOT 수요 문서(hot_demand.v1)를 읽지 못해 진입선 근접으로 거르지 않음 — 행 전부 게시 ({})",
                        problems.join("; ")
                    )
                }),
            };
        }
        let newest = documents
            .iter()
            .map(|d| d.produced_at_ns)
            .max()
            .unwrap_or(0);
        if now_ns.saturating_sub(newest) > HOT_DEMAND_STALE_NS {
            return Focus {
                claims: BTreeMap::new(),
                blank_reason: Some(format!(
                    "러너 HOT 수요 문서가 {}초 전 것(기준 {}초) — 진입선 근접으로 거르지 않음, 행 전부 게시",
                    now_ns.saturating_sub(newest) / 1_000_000_000,
                    HOT_DEMAND_STALE_NS / 1_000_000_000
                )),
            };
        }
        let mut claims: BTreeMap<String, Claim> = BTreeMap::new();
        for entry in documents.iter().flat_map(|d| d.entries.iter()) {
            let claim = claim_of(entry);
            claims
                .entry(entry.instrument_id.clone())
                .and_modify(|known| {
                    if claim.within_reach && !known.within_reach {
                        *known = claim.clone();
                    }
                })
                .or_insert(claim);
        }
        Focus {
            claims,
            blank_reason: None,
        }
    }

    /// Splits `rows` (candidate rows with `instrument_id` and `entry_state`) into the carried
    /// rows, in their order, and the `<key>_focus` block: the rule, the counts and why.
    pub fn split(&self, rows: Vec<Value>) -> (Vec<Value>, Value) {
        let verdicts = rows.iter().map(|row| self.row_verdict(row)).collect();
        self.split_judged(rows, verdicts)
    }

    /// Why a candidate is not carried ([`HIDDEN_ORDER`] code; `None` = carried), from what the
    /// split reads of its row: its instrument, its state and its entry state.
    pub fn verdict(
        &self,
        instrument_id: &str,
        state: &str,
        entry_state: Option<&str>,
    ) -> Option<&'static str> {
        self.why_hidden(Some(instrument_id), Some(state), entry_state)
    }

    fn row_verdict(&self, row: &Value) -> Option<&'static str> {
        self.why_hidden(
            row.get("instrument_id").and_then(Value::as_str),
            row.get("state").and_then(Value::as_str),
            row.get("entry_state").and_then(Value::as_str),
        )
    }

    /// [`Focus::split`] of `items` judged beforehand (`verdicts[i]` = [`Focus::verdict`] of
    /// `items[i]`): the carried items, in their order, and the `<key>_focus` block — so a list
    /// can build only the rows it carries ([`insert_built`]).
    pub fn split_judged<T>(
        &self,
        rows: Vec<T>,
        verdicts: Vec<Option<&'static str>>,
    ) -> (Vec<T>, Value) {
        let total = rows.len();
        let unapplied = |rows: Vec<T>, reason: &str| {
            (
                rows,
                json!({
                    "applied": false,
                    "total_count": total,
                    "shown_count": total,
                    "hidden_count": 0,
                    "by_reason": [],
                    "blank_reason": reason,
                }),
            )
        };
        if let Some(reason) = &self.blank_reason {
            return unapplied(rows, reason);
        }
        debug_assert_eq!(verdicts.len(), total, "one verdict a row");
        // The runner claims every SCENARIO_READY / OBSERVING candidate it holds: rows none of
        // which the document names say the two disagree on the id, not that nothing is near.
        let claimable = verdicts
            .iter()
            .filter(|v| **v != Some("DISCOVERED"))
            .count();
        let unnamed = verdicts
            .iter()
            .filter(|v| **v == Some("NOT_CLAIMED"))
            .count();
        if claimable > 0 && unnamed == claimable && !self.claims.is_empty() {
            return unapplied(
                rows,
                "러너 HOT 수요 문서가 이 목록의 종목을 하나도 이름하지 않음(종목 id 불일치 의심) — 진입선 근접으로 거르지 않음, 행 전부 게시",
            );
        }
        let mut shown = Vec::new();
        let mut hidden: BTreeMap<&'static str, usize> = BTreeMap::new();
        for (row, verdict) in rows.into_iter().zip(verdicts) {
            match verdict {
                None => shown.push(row),
                Some(code) => *hidden.entry(code).or_default() += 1,
            }
        }
        let by_reason: Vec<Value> = HIDDEN_ORDER
            .iter()
            .filter_map(|(code, text)| {
                hidden
                    .get(code)
                    .map(|count| json!({"code": code, "text": text, "count": count}))
            })
            .collect();
        let shown_count = shown.len();
        (
            shown,
            json!({
                "applied": true,
                "rule": "주문 진행 중이거나 러너 HOT 수요가 진입선 1 ATR 안으로 둔 종목만 행으로 — 나머지는 사유별 개수",
                "total_count": total,
                "shown_count": shown_count,
                "hidden_count": total - shown_count,
                "by_reason": by_reason,
                "blank_reason": Value::Null,
            }),
        )
    }

    /// `None` when a row of this instrument, state and entry state is carried; else the
    /// [`HIDDEN_ORDER`] code of why not.
    fn why_hidden(
        &self,
        instrument_id: Option<&str>,
        state: Option<&str>,
        entry_state: Option<&str>,
    ) -> Option<&'static str> {
        let working = matches!(entry_state, Some("ORDER_PENDING" | "ACTIVE"));
        if working {
            return None;
        }
        if state == Some("DISCOVERED") {
            return Some("DISCOVERED");
        }
        let Some(claim) = instrument_id.and_then(|id| self.claims.get(id)) else {
            return Some("NOT_CLAIMED");
        };
        if claim.within_reach {
            return None;
        }
        if claim.distance_atr_milli.is_some() {
            return Some("FAR");
        }
        Some(match claim.cause.as_deref() {
            Some("NO_LINE") => "NO_LINE",
            Some("NO_CLOSE") => "NO_CLOSE",
            Some("NO_ATR") => "NO_ATR",
            _ => "FAR",
        })
    }
}

fn claim_of(entry: &HotDemandEntry) -> Claim {
    Claim {
        within_reach: entry.socket(),
        distance_atr_milli: entry.distance_atr_milli,
        cause: entry.proximity_cause.clone(),
    }
}

/// Puts `rows` under `key` split by `focus`, with `<key>_focus` beside it. Without a focus
/// (no current document) the list is cut at `cap` as before, with `<key>_total_count` and
/// `<key>_truncated`.
pub fn insert(
    map: &mut Map<String, Value>,
    key: &str,
    rows: Vec<Value>,
    focus: &Focus,
    cap: usize,
) {
    let verdicts = rows.iter().map(|row| focus.row_verdict(row)).collect();
    insert_built(map, key, rows, verdicts, focus, cap, |row| row);
}

/// [`insert`] of `items` judged beforehand (`verdicts`, [`Focus::verdict`]) whose rows are
/// built (`build`) only for the items carried — the same list, the same `<key>_focus` and cut,
/// without building the rows the split leaves out (2026-11-04: the US waiting list built 2,093
/// rows a tick to carry 200).
pub fn insert_built<T>(
    map: &mut Map<String, Value>,
    key: &str,
    items: Vec<T>,
    verdicts: Vec<Option<&'static str>>,
    focus: &Focus,
    cap: usize,
    build: impl FnMut(T) -> Value,
) {
    let (mut shown, mut block) = focus.split_judged(items, verdicts);
    if block["applied"] == Value::Bool(false) && shown.len() > cap {
        map.insert(format!("{key}_total_count"), Value::from(shown.len()));
        map.insert(format!("{key}_truncated"), Value::Bool(true));
        shown.truncate(cap);
        block["shown_count"] = Value::from(cap);
    }
    map.insert(
        key.to_string(),
        Value::Array(shown.into_iter().map(build).collect()),
    );
    map.insert(format!("{key}_focus"), block);
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::market::MarketId;
    use stock_stream::hot_demand::DemandReason;

    fn entry(
        id: &str,
        reason: DemandReason,
        milli: Option<u32>,
        cause: Option<&str>,
    ) -> HotDemandEntry {
        HotDemandEntry {
            market: MarketId::Us,
            instrument_id: id.to_string(),
            reason,
            strategy_id: None,
            requested_at_ns: 1,
            priority: Some(1),
            distance_bp: None,
            band: None,
            setup_rank: None,
            distance_atr_milli: milli,
            proximity_cause: cause.map(str::to_string),
            watch_source: None,
        }
    }

    fn row(id: &str, entry_state: &str) -> Value {
        json!({"instrument_id": id, "entry_state": entry_state})
    }

    /// Near the line or working: carried in order; the rest counted by the runner's cause.
    #[test]
    fn rows_near_the_line_or_working_are_carried_the_rest_counted() {
        let now = 10_000_000_000;
        let document = HotDemandDocument::new(
            now,
            "test",
            vec![
                entry("NEAR", DemandReason::EntryNearCandidate, Some(400), None),
                entry("EDGE", DemandReason::EntryNearCandidate, Some(1_000), None),
                entry("FAR", DemandReason::EntryNearCandidate, Some(2_500), None),
                entry(
                    "NOATR",
                    DemandReason::EntryNearCandidate,
                    None,
                    Some("NO_ATR"),
                ),
                entry("LOT", DemandReason::OpenPosition, None, None),
            ],
            vec![],
        );
        let focus = Focus::of(&[document], &[], now);
        let (shown, block) = focus.split(vec![
            row("FAR", "WAITING"),
            row("NEAR", "WAITING"),
            row("UNSEEN", "WAITING"),
            row("UNSEEN2", "ORDER_PENDING"),
            row("NOATR", "WAITING"),
            row("EDGE", "ARMED"),
            row("LOT", "WAITING"),
        ]);
        let ids: Vec<&str> = shown
            .iter()
            .map(|r| r["instrument_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["NEAR", "UNSEEN2", "EDGE", "LOT"]);
        assert_eq!(block["applied"], true);
        assert_eq!(block["total_count"], 7);
        assert_eq!(block["shown_count"], 4);
        assert_eq!(block["hidden_count"], 3);
        assert_eq!(
            block["by_reason"],
            json!([
                {"code": "FAR", "text": "진입선에서 1 ATR 밖", "count": 1},
                {"code": "NO_ATR", "text": "ATR 없음", "count": 1},
                {"code": "NOT_CLAIMED", "text": "러너 HOT 수요 문서에 없음", "count": 1},
            ])
        );
    }

    /// Rows none of which the document names (ids that disagree) are carried whole with why;
    /// a DISCOVERED row is counted as such, not as unclaimed; an unapplied list past its cap
    /// says how many it carries.
    #[test]
    fn an_id_mismatch_filters_nothing_and_discovered_rows_are_named() {
        let now = 10_000_000_000;
        let document = HotDemandDocument::new(
            now,
            "test",
            vec![entry(
                "KR:005930",
                DemandReason::EntryNearCandidate,
                Some(100),
                None,
            )],
            vec![],
        );
        let focus = Focus::of(&[document], &[], now);
        let (shown, block) = focus.split(vec![row("005930", "WAITING"), row("000660", "WAITING")]);
        assert_eq!(shown.len(), 2);
        assert_eq!(block["applied"], false);
        let mut discovered = row("000660", "WAITING");
        discovered["state"] = json!("DISCOVERED");
        let (shown, block) = focus.split(vec![row("KR:005930", "WAITING"), discovered]);
        assert_eq!(shown.len(), 1);
        assert_eq!(block["by_reason"][0]["code"], "DISCOVERED");
        let mut map = Map::new();
        let none = Focus::of(&[], &[], now);
        insert(
            &mut map,
            "waiting",
            (0..5).map(|n| row(&n.to_string(), "W")).collect(),
            &none,
            3,
        );
        assert_eq!(map["waiting"].as_array().unwrap().len(), 3);
        assert_eq!(map["waiting_total_count"], 5);
        assert_eq!(map["waiting_focus"]["shown_count"], 3);
    }

    /// No document, or a stale one: nothing filtered, and it says why.
    #[test]
    fn without_a_current_document_every_row_is_carried_and_it_says_why() {
        let rows = vec![row("A", "WAITING"), row("B", "WAITING")];
        let none = Focus::of(&[], &["x 없음".to_string()], 1);
        let (shown, block) = none.split(rows.clone());
        assert_eq!(shown.len(), 2);
        assert_eq!(block["applied"], false);
        assert!(block["blank_reason"].as_str().unwrap().contains("x 없음"));
        let old = HotDemandDocument::new(1, "test", vec![], vec![]);
        let stale = Focus::of(&[old], &[], 1 + HOT_DEMAND_STALE_NS + 1);
        let (shown, block) = stale.split(rows);
        assert_eq!(shown.len(), 2);
        assert_eq!(block["applied"], false);
    }

    /// A list judged beforehand builds only the rows it carries — the same list, `_focus` and
    /// cut as [`insert`] over every row built (applied, unapplied past the cap).
    #[test]
    fn a_list_judged_beforehand_builds_only_the_rows_it_carries() {
        let now = 10_000_000_000;
        let document = HotDemandDocument::new(
            now,
            "test",
            vec![
                entry("NEAR", DemandReason::EntryNearCandidate, Some(400), None),
                entry("FAR", DemandReason::EntryNearCandidate, Some(2_500), None),
            ],
            vec![],
        );
        let applied = Focus::of(&[document], &[], now);
        let none = Focus::of(&[], &[], now);
        let items: Vec<(&str, &str, &str)> = vec![
            ("FAR", "SCENARIO_READY", "WAITING"),
            ("NEAR", "SCENARIO_READY", "WAITING"),
            ("UNSEEN", "SCENARIO_READY", "ORDER_PENDING"),
            ("GONE", "DISCOVERED", "WAITING"),
            ("UNSEEN2", "SCENARIO_READY", "WAITING"),
        ];
        let full = |(id, state, entry): (&str, &str, &str)| {
            json!({"instrument_id": id, "state": state, "entry_state": entry, "built": true})
        };
        for (focus, cap) in [(&applied, 10), (&none, 3)] {
            let mut whole = Map::new();
            insert(
                &mut whole,
                "waiting",
                items.iter().copied().map(full).collect(),
                focus,
                cap,
            );
            let mut built = Map::new();
            let mut builds = 0;
            let verdicts = items
                .iter()
                .map(|&(id, state, entry)| focus.verdict(id, state, Some(entry)))
                .collect();
            insert_built(
                &mut built,
                "waiting",
                items.clone(),
                verdicts,
                focus,
                cap,
                |item| {
                    builds += 1;
                    full(item)
                },
            );
            assert_eq!(whole, built, "cap {cap}");
            assert_eq!(builds, built["waiting"].as_array().unwrap().len());
        }
        let mut built = Map::new();
        let verdicts = items
            .iter()
            .map(|&(id, state, entry)| applied.verdict(id, state, Some(entry)))
            .collect();
        insert_built(
            &mut built,
            "waiting",
            items.clone(),
            verdicts,
            &applied,
            10,
            full,
        );
        // NEAR within reach, UNSEEN working: two of five built.
        assert_eq!(built["waiting"].as_array().unwrap().len(), 2);
        assert_eq!(built["waiting_focus"]["hidden_count"], 3);
    }
}
