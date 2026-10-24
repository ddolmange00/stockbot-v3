//! What the desk still reads off a candidate's or a position's decision tree
//! ([`read::decision_tree`], `decision_tape_link`, `stock_runtime::tape`): the playbook card of
//! the newest capital decision ([`insert_score_card`]), the lot's last stop raise
//! ([`insert_last_raise`]) and the capital action notes of a lot ([`insert_rebase_notes`]).
//! The whole-tree listing (`decision_evidence`, measurement only) is gone (FIX-1025 E8); these
//! move onto the runner's candidate and position documents with E11.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use stock_runtime::tape::NumericObservation;

use super::at_value;
use super::read::{self, TapeRow};
use crate::surface_http::blank;

/// `raw / 10^scale` as a decimal string, every digit kept (the tape's raw
/// range is `i64::MIN..=u64::MAX`, wider than [`read::decimal`]'s).
pub fn decimal_wide(raw: i128, scale: u8) -> String {
    let negative = raw < 0;
    let digits = raw.unsigned_abs().to_string();
    let scale = usize::from(scale);
    if scale == 0 {
        return format!("{}{digits}", if negative { "-" } else { "" });
    }
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
    } else {
        digits
    };
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{}{whole}.{fraction}", if negative { "-" } else { "" })
}

/// The decision instant an item id carries, where the runner's id format
/// states one: `…@<ns>` for a candidate transition (`<candidate_id>@<ns>`,
/// `entry-arm:<candidate_id>@<ns>`), a scenario revision
/// (`<scenario_id>@<revision>@<ns>`), an entry (`entry:<candidate_id>@<ns>`)
/// and a capital decision (`capital:<candidate_id>@<ns>`); `pm:<lot>:<cause>:<ns>`
/// for a PM decision (`composition/scan.rs`, `plan.rs`, `manage.rs` "Tape
/// links"). Other ids name an order, a fill or a position, not an instant.
fn decided_at_ns(kind: &str, id: &str) -> Option<i64> {
    let tail = match kind {
        "CANDIDATE_TRANSITION" | "SCENARIO_REVISION" | "CAPITAL_DECISION" => id.rsplit_once('@')?.1,
        "ENTRY_PM_INTENT" if id.starts_with("pm:") => id.rsplit_once(':')?.1,
        "ENTRY_PM_INTENT" if id.starts_with("entry:") => id.rsplit_once('@')?.1,
        _ => return None,
    };
    tail.parse::<i64>().ok().filter(|ns| *ns >= 0)
}

/// The label of a playbook stop raise's reason (`pm_reason_<code>`, value 1 at scale 0).
const PM_REASON: &str = "pm_reason_";

/// `score_card` (§15; STR-32 §0-2 — the desk's 판단 경로 '점수·등급'): the playbook card the runner
/// stamped on the newest `CAPITAL_DECISION` link of `rows` (a decision tree, newest first;
/// `composition/plan.rs` `card_record`): `{rule, playbook, link_id, decided_at, regime,
/// per_indicator[{group, id, raw, f, weight, status, state, cause, cause_number}], score,
/// coverage, grade, capped_by_coverage, cap_reason, risk_tier}`, ratios as numbers (the stamps'
/// ppm / 10⁶). Rows go in the order of the table's weight stamps (`score_w_<id>`, table order),
/// else of their first stamp. A row is `KNOWN` (`score_f_<id>`), `STATED` (`f` with
/// `score_state_<id>__<code>`), or not known by its stamped cause
/// (`score_missing_<id>__<CAUSE>` = the cause's number): `NO_PRODUCER` → `NOT_SUPPLIED`,
/// `NON_FINITE`, `DUPLICATE`, any other cause → `UNKNOWN` with it; a row the story counts while it
/// is in force (`score_counted_in_story_<id>__<item>`, rule .9) is `COUNTED_IN_STORY` with
/// `counted_in` = the story item.
///
/// **The combined score (T1.3a, rule `.9`, FLOW-1018 §1-3).** `score` is the card's `score_ppm` —
/// `C = w·S + (1 − w)·P` when the story is in force, else `P` — and `score_basis` says which:
/// `COMBINED` when the link stamps a story (`story_context_<code>`), `score_label`
/// "C(스토리 w · 플레이북)"; `PLAYBOOK_ONLY` for a link from before the story ("P(플레이북)").
/// `playbook_score` = `P` (`playbook_score_ppm`); `story` = `{context, rule, score (S,
/// story_score_ppm), coverage (story_coverage_ppm), coverage_low (story_coverage_low: C = P),
/// in_force, w (story_w_ppm), per_item[{id, f, status, state, cause, cause_number}]}` from the
/// `story_*` labels (`story_f_<item>`, `story_state_<item>__<code>`,
/// `story_missing_<item>__<CAUSE>`) — the stamps as stated, nothing combined here. Otherwise `null` and why: a
/// newer capital decision unreadable, none with a card in the tree, or none in the newest
/// [`read::TREE_CAP`] links.
pub fn insert_score_card(map: &mut Map<String, Value>, rows: &[TapeRow], cut: bool) {
    let mut found = None;
    for row in rows.iter().filter(|row| row.kind == "CAPITAL_DECISION") {
        let item = match &row.item {
            Ok(item) => item,
            Err(reason) => {
                found = Some(Err(blank::unjudgeable(
                    format!(
                        "더 새로운 자본 결정 링크 {} 의 항목을 읽지 못함 — {reason}",
                        row.link_id
                    ),
                    "runtime.sqlite decision_tape_link item_json",
                    "형식 오류",
                )));
                break;
            }
        };
        if let Some(card) = score_card_of(row, item.id(), item.numeric()) {
            found = Some(Ok(card));
            break;
        }
    }
    let (value, why) = match found {
        Some(Ok(card)) => (card, None),
        Some(Err(why)) => (Value::Null, Some(why)),
        None if cut => (
            Value::Null,
            Some(blank::unjudgeable(
                format!(
                    "결정 트리의 최근 {} 링크에 점수 카드를 실은 자본 결정 없음 — 더 오래된 링크는 읽지 않음",
                    read::TREE_CAP
                ),
                "runtime.sqlite decision_tape_link",
                "잘림",
            )),
        ),
        None => (
            Value::Null,
            Some(blank::not_applicable(
                "점수 카드를 실은 자본 결정 없음 — 아직 자본 결정 전이거나 플레이북 점수를 매기지 않는 결정",
            )),
        ),
    };
    map.insert("score_card".into(), value);
    if let Some(why) = why {
        map.insert("score_card_blank_reason".into(), why);
    }
}

/// The ratio a ppm stamp states (`raw / 10^scale`).
fn ratio(number: &NumericObservation) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let raw = number.raw() as f64;
    raw / 10f64.powi(i32::from(number.scale()))
}

/// One stamp of an indicator row ([`score_card_of`]).
enum Stamp<'a> {
    Weight(f64),
    F(f64),
    Raw(f64),
    State(&'a str),
    Cause(&'a str, i128),
    /// The story item that counts the row while the story is in force (rule .9).
    Counted(&'a str),
}

/// One indicator row of a card as its stamps state it ([`insert_score_card`]).
#[derive(Default)]
struct CardRow<'a> {
    weight: Option<f64>,
    f: Option<f64>,
    raw: Option<f64>,
    state: Option<&'a str>,
    cause: Option<(&'a str, i128)>,
    /// The story item that counts the row (`score_counted_in_story_<id>__<item>`).
    counted_in: Option<&'a str>,
}

/// The card a `CAPITAL_DECISION` link stamps, `None` when it stamps no grade (no card).
fn score_card_of(row: &TapeRow, item_id: &str, numbers: &[NumericObservation]) -> Option<Value> {
    let flag = |n: &NumericObservation| n.raw() == 1 && n.scale() == 0;
    let grade = numbers.iter().find_map(|n| {
        flag(n)
            .then(|| n.label().strip_prefix("score_grade_"))
            .flatten()
            .filter(|g| !g.is_empty())
            .map(str::to_ascii_uppercase)
    })?;
    let one_hot = |prefix: &str| {
        numbers.iter().find_map(|n| {
            flag(n)
                .then(|| n.label().strip_prefix(prefix))
                .flatten()
                .filter(|code| !code.is_empty() && !code.contains("__"))
                .map(str::to_ascii_uppercase)
        })
    };
    let value_of = |label: &str| numbers.iter().find(|n| n.label() == label);
    let playbook = one_hot("score_playbook_");
    let regime = one_hot("score_regime_");
    let regime_missing = numbers.iter().find_map(|n| {
        n.label()
            .strip_prefix("score_regime_missing__")
            .map(|cause| (cause, n.raw()))
    });
    let rule = numbers.iter().find_map(|n| {
        let tail = flag(n)
            .then(|| n.label().strip_prefix("score_rule_"))
            .flatten()?;
        let (date, rev) = tail.split_once('_')?;
        (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) && !rev.is_empty()).then(
            || {
                format!(
                    "playbook_score.{}-{}-{}.{rev}",
                    &date[..4],
                    &date[4..6],
                    &date[6..]
                )
            },
        )
    });
    // The rows in stamp order: the runner stamps every weight first (table order), so a link
    // with weights orders the rows by its table; an older one by each row's first reading.
    let mut order: Vec<&str> = Vec::new();
    let mut rows: BTreeMap<&str, CardRow<'_>> = BTreeMap::new();
    for n in numbers {
        let label = n.label();
        let split = |prefix: &str| {
            label
                .strip_prefix(prefix)
                .and_then(|rest| rest.split_once("__"))
        };
        let stamp = if let Some(id) = label.strip_prefix("score_w_") {
            (id, Stamp::Weight(ratio(n)))
        } else if let Some(id) = label.strip_prefix("score_f_") {
            (id, Stamp::F(ratio(n)))
        } else if let Some(id) = label.strip_prefix("score_raw_") {
            (id, Stamp::Raw(ratio(n)))
        } else if let Some((id, code)) = split("score_state_") {
            (id, Stamp::State(code))
        } else if let Some((id, code)) = split("score_missing_") {
            (id, Stamp::Cause(code, n.raw()))
        } else if let Some((id, item)) = split("score_counted_in_story_") {
            (id, Stamp::Counted(item))
        } else {
            continue;
        };
        let (id, stamp) = stamp;
        if !rows.contains_key(id) {
            order.push(id);
        }
        let row = rows.entry(id).or_default();
        match stamp {
            Stamp::Weight(w) => row.weight = Some(w),
            Stamp::F(f) => row.f = Some(f),
            Stamp::Raw(v) => row.raw = Some(v),
            Stamp::State(code) => row.state = Some(code),
            Stamp::Cause(code, number) => row.cause = Some((code, number)),
            Stamp::Counted(item) => row.counted_in = Some(item),
        }
    }
    let per_indicator: Vec<Value> = order
        .iter()
        .map(|id| indicator_json(id, &rows[id]))
        .collect();
    let capped = numbers
        .iter()
        .any(|n| flag(n) && n.label() == "score_coverage_low");
    let story = story_of(numbers);
    let combined = story.is_some();
    let mut card = json!({
        "rule": rule,
        "playbook": playbook,
        "link_id": row.link_id,
        "decided_at": at_value(decided_at_ns(&row.kind, item_id)),
        "regime": regime,
        "per_indicator": per_indicator,
        "score": value_of("score_ppm").map(ratio),
        "score_basis": if combined { "COMBINED" } else { "PLAYBOOK_ONLY" },
        "score_label": if combined { "C(스토리 w · 플레이북)" } else { "P(플레이북)" },
        "playbook_score": value_of("playbook_score_ppm").map(ratio),
        "story": story,
        "coverage": value_of("score_coverage_ppm").map(ratio),
        "grade": grade,
        "capped_by_coverage": capped,
        "cap_reason": capped.then_some("COVERAGE_LOW"),
        "risk_tier": value_of("risk_tier_ppm").map(ratio),
    });
    blank::reason_nulls(&mut card, |key| match key {
        "rule" => blank::not_applicable(format!(
            "러너가 결정 링크에 점수 규칙 판을 각인하지 않음 — 이 데스크 판의 규칙은 {}",
            stock_strategy::playbook::score::SCORE_RULE
        )),
        "playbook" => blank::not_applicable(
            "이 결정을 쓴 러너는 점수 표(플레이북)를 각인하지 않음 — 표 각인(c2 0847dff01) 전의 결정",
        ),
        "regime" => match regime_missing {
            Some((cause, number)) => blank::unjudgeable(
                format!("국면 표를 고르지 못해 기본 표로 점수 — 사유 {cause}({number})"),
                "국면 라벨(regime)",
                cause,
            ),
            None => blank::not_applicable(
                "이 결정을 쓴 러너는 점수 국면을 각인하지 않음 — 국면 각인 전의 결정",
            ),
        },
        "score" => blank::not_applicable("아는 지표가 없어 점수 없음 — 등급 D"),
        "playbook_score" if combined => {
            blank::not_applicable("아는 플레이북 지표가 없어 P 없음 — C 도 없음(등급 D)")
        }
        "playbook_score" => blank::not_applicable(
            "스토리 점수 전(규칙 .9 전)의 결정 — 점수가 플레이북 점수 P 그대로",
        ),
        "story" => blank::not_applicable(
            "이 결정을 쓴 러너는 스토리 점수를 각인하지 않음 — 결합 점수(규칙 .9) 전, 점수 = P",
        ),
        "cap_reason" => blank::not_applicable("플레이북 범위 0.5 이상 — 낮은 범위 기록 없음"),
        "decided_at" => blank::unjudgeable(
            "자본 결정 링크의 항목 id 에서 결정 시각(ns)을 읽지 못함",
            "runtime.sqlite decision_tape_link item id",
            "형식 오류",
        ),
        other => blank::unjudgeable(
            format!("러너가 이 결정에 {other} 를 각인하지 않음"),
            "runtime.sqlite decision_tape_link item_json",
            "각인 없음",
        ),
    });
    Some(card)
}

/// One story item as its stamps state it ([`story_of`]).
#[derive(Default)]
struct StoryRow<'a> {
    f: Option<f64>,
    state: Option<&'a str>,
    cause: Option<(&'a str, i128)>,
}

/// The card's story (`story_*` labels, `composition/plan.rs` `story_record`): `None` when the link
/// stamps no context — a card from before the combined score.
fn story_of(numbers: &[NumericObservation]) -> Option<Value> {
    let flag = |n: &NumericObservation| n.raw() == 1 && n.scale() == 0;
    let context = numbers.iter().find_map(|n| {
        flag(n)
            .then(|| n.label().strip_prefix("story_context_"))
            .flatten()
            .filter(|code| !code.is_empty())
            .map(str::to_ascii_uppercase)
    })?;
    let value_of = |label: &str| numbers.iter().find(|n| n.label() == label).map(ratio);
    let rule = numbers.iter().find_map(|n| {
        let tail = flag(n)
            .then(|| n.label().strip_prefix("story_rule_"))
            .flatten()?;
        let (date, rev) = tail.split_once('_')?;
        (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) && !rev.is_empty())
            .then(|| format!("story.{}-{}-{}.{rev}", &date[..4], &date[4..6], &date[6..]))
    });
    let low = numbers
        .iter()
        .any(|n| flag(n) && n.label() == "story_coverage_low");
    let mut order: Vec<&str> = Vec::new();
    let mut items: BTreeMap<&str, StoryRow<'_>> = BTreeMap::new();
    for n in numbers {
        let label = n.label();
        let split = |prefix: &str| {
            label
                .strip_prefix(prefix)
                .and_then(|rest| rest.split_once("__"))
        };
        let (id, stamp) = if let Some(id) = label.strip_prefix("story_f_") {
            (id, Stamp::F(ratio(n)))
        } else if let Some((id, code)) = split("story_state_") {
            (id, Stamp::State(code))
        } else if let Some((id, cause)) = split("story_missing_") {
            (id, Stamp::Cause(cause, n.raw()))
        } else {
            continue;
        };
        if !items.contains_key(id) {
            order.push(id);
        }
        let item = items.entry(id).or_default();
        match stamp {
            Stamp::F(f) => item.f = Some(f),
            Stamp::State(code) => item.state = Some(code),
            Stamp::Cause(cause, number) => item.cause = Some((cause, number)),
            Stamp::Weight(_) | Stamp::Raw(_) | Stamp::Counted(_) => {}
        }
    }
    let per_item: Vec<Value> = order
        .iter()
        .map(|id| story_item_json(id, &items[id]))
        .collect();
    let mut story = json!({
        "context": context,
        "rule": rule,
        "score": value_of("story_score_ppm"),
        "coverage": value_of("story_coverage_ppm"),
        "coverage_low": low,
        "in_force": !low,
        "w": value_of("story_w_ppm"),
        "per_item": per_item,
    });
    blank::reason_nulls(&mut story, |key| match key {
        "score" => blank::not_applicable("아는 스토리 항목이 없어 S 없음 — C = P"),
        "rule" => blank::unjudgeable(
            "러너가 결정 링크에 스토리 규칙 판을 각인하지 않음",
            "runtime.sqlite decision_tape_link item_json",
            "각인 없음",
        ),
        other => blank::unjudgeable(
            format!("러너가 이 결정의 스토리에 {other} 를 각인하지 않음"),
            "runtime.sqlite decision_tape_link item_json",
            "각인 없음",
        ),
    });
    Some(story)
}

/// One `story.per_item` row ([`story_of`]): its `f`, its status with the stamped state or cause.
fn story_item_json(id: &str, item: &StoryRow<'_>) -> Value {
    let status = match (item.f, item.state, item.cause) {
        (Some(_), Some(_), _) => "STATED",
        (Some(_), None, _) => "KNOWN",
        (None, _, Some(("NO_PRODUCER", _))) => "NOT_SUPPLIED",
        (None, _, Some(("NON_FINITE", _))) => "NON_FINITE",
        (None, _, Some(("DUPLICATE", _))) => "DUPLICATE",
        (None, _, _) => "UNKNOWN",
    };
    let mut json = json!({
        "id": id,
        "f": item.f,
        "status": status,
        "state": item.state,
        "cause": item.cause.map(|(cause, _)| cause),
        "cause_number": item.cause.map(|(_, number)| number.to_string()),
        "weight": null,
    });
    blank::reason_nulls(&mut json, |key| match key {
        "f" => blank::not_applicable(format!("아는 항목이 아님({status}) — 정규화 값 없음")),
        "state" => blank::not_applicable("상태로 아는 항목이 아님 — 상태 코드 없음"),
        "weight" => blank::not_applicable(
            "러너는 결정 링크에 스토리 항목 가중치를 각인하지 않음 — 스토리 가중은 w 하나(맥락)",
        ),
        "cause" | "cause_number" if item.f.is_some() => {
            blank::not_applicable("아는 항목 — 모르는 사유 없음")
        }
        _ => blank::unjudgeable(
            "러너가 이 스토리 항목의 사유를 각인하지 않음",
            "runtime.sqlite decision_tape_link item_json",
            "각인 없음",
        ),
    });
    json
}

/// One `per_indicator` row ([`score_card_of`]): its group (the score tables' — one per id), the
/// stamped weight, `f` and raw value, and its status with the stamped state or cause.
fn indicator_json(id: &str, row: &CardRow<'_>) -> Value {
    let status = match (row.f, row.state, row.cause) {
        _ if row.f.is_none() && row.counted_in.is_some() => "COUNTED_IN_STORY",
        (Some(_), Some(_), _) => "STATED",
        (Some(_), None, _) => "KNOWN",
        (None, _, Some(("NO_PRODUCER", _))) => "NOT_SUPPLIED",
        (None, _, Some(("NON_FINITE", _))) => "NON_FINITE",
        (None, _, Some(("DUPLICATE", _))) => "DUPLICATE",
        (None, _, _) => "UNKNOWN",
    };
    let mut json = json!({
        "group": stock_strategy::playbook::score::group_of(id),
        "id": id,
        "raw": row.raw,
        "f": row.f,
        "weight": row.weight,
        "status": status,
        "state": row.state,
        "cause": row.cause.map(|(cause, _)| cause),
        "cause_number": row.cause.map(|(_, number)| number.to_string()),
        "counted_in": row.counted_in,
    });
    let counted = status == "COUNTED_IN_STORY";
    blank::reason_nulls(&mut json, |key| match key {
        "f" | "cause" | "cause_number" if counted => blank::not_applicable(
            "스토리 점수가 이 신호를 세는 동안 P 에서 뺌 — 한 신호는 한 곳에서만(규칙 .9)",
        ),
        "counted_in" => blank::not_applicable("스토리가 세는 행이 아님"),
        "group" => blank::unjudgeable(
            "어느 점수 표에도 없는 지표 id — 지표 묶음 없음",
            "stock_strategy::playbook::score",
            "표에 없음",
        ),
        "raw" => blank::not_applicable(
            "러너는 결정 링크에 정규화 값(f)만 각인 — 원값은 싣지 않음(52주 고가 근접도만 원값 각인)",
        ),
        "f" => blank::not_applicable(format!("아는 값이 아님({status}) — 정규화 값 없음")),
        "weight" => blank::not_applicable(
            "이 결정을 쓴 러너는 표의 가중치를 각인하지 않음 — 가중치 각인(c2 0847dff01) 전의 결정",
        ),
        "state" => blank::not_applicable("상태로 아는 지표가 아님 — 상태 코드 없음"),
        "cause" | "cause_number" if row.f.is_some() => {
            blank::not_applicable("아는 지표 — 모르는 사유 없음")
        }
        _ => blank::unjudgeable(
            "러너가 이 지표의 사유를 각인하지 않음",
            "runtime.sqlite decision_tape_link item_json",
            "각인 없음",
        ),
    });
    json
}

/// `last_raise` of a position row (§15; TRADING-PIPELINE §12-1 "어느 존·근거·사유 코드"): the
/// lot's newest PM link (`ENTRY_PM_INTENT`) in `rows` (its decision tree, newest first) that
/// stamps a playbook stop raise's reason (`pm_reason_<code>`, `composition/manage.rs` STR-32 WP6
/// — the zone machine's raises included) — `{code, decided_at, link_id, level, zone}`: the code
/// upper-cased, the level the variant proposed before tick alignment (`pm_level`; the stop in
/// force is the row's `stop`) and, for a zone raise (`PM_ZONE_*`), the zone the runner named
/// (`zone_rev`, `zone_lo`, `zone_hi`, `zone_x`, `zone_m5_close_over_hi`). Otherwise `null` and
/// why: a newer PM link that does not read, none in the tree read, or none in the newest
/// [`read::TREE_CAP`] links (`cut`).
pub fn insert_last_raise(map: &mut Map<String, Value>, rows: &[TapeRow], cut: bool) {
    let mut found = None;
    for row in rows.iter().filter(|row| row.kind == "ENTRY_PM_INTENT") {
        let item = match &row.item {
            Ok(item) => item,
            Err(reason) => {
                found = Some(Err(blank::unjudgeable(
                    format!(
                        "더 새로운 PM 링크 {} 의 항목을 읽지 못함 — {reason}",
                        row.link_id
                    ),
                    "runtime.sqlite decision_tape_link item_json",
                    "형식 오류",
                )));
                break;
            }
        };
        let numbers = item.numeric();
        let Some(code) = numbers.iter().find_map(|n| {
            (n.raw() == 1 && n.scale() == 0)
                .then(|| n.label().strip_prefix(PM_REASON))
                .flatten()
                .filter(|code| !code.is_empty())
                .map(str::to_ascii_uppercase)
        }) else {
            continue;
        };
        let value = |label: &str| {
            numbers
                .iter()
                .find(|n| n.label() == label)
                .map(|n| (n.raw(), n.scale()))
        };
        let zone = code.starts_with("PM_ZONE").then(|| {
            let mut zone = json!({
                "rev": value("zone_rev").map(|(raw, scale)| decimal_wide(raw, scale)),
                "lo": value("zone_lo").map(|(raw, scale)| decimal_wide(raw, scale)),
                "hi": value("zone_hi").map(|(raw, scale)| decimal_wide(raw, scale)),
                "x": value("zone_x").map(|(raw, scale)| decimal_wide(raw, scale)),
                "m5_close_over_hi": value("zone_m5_close_over_hi").map(|(raw, _)| raw == 1),
            });
            blank::reason_nulls(&mut zone, |key| {
                blank::not_applicable(match key {
                    "lo" | "hi" => "러너가 이 상향에 존 띠를 싣지 않음 — 존 기계 기록에 사건 띠가 없었음",
                    "x" => "러너가 이 상향에 X 를 싣지 않음 — 로트에 X(entry_structure_lo)가 없었음",
                    "m5_close_over_hi" => {
                        "러너가 이 상향에 M5 종가 표지를 싣지 않음 — 돌파 때만, M5 봉이 있을 때만 기록"
                    }
                    _ => "러너가 이 상향에 존 개정 번호를 싣지 않음",
                })
            });
            zone
        });
        let mut raise = json!({
            "code": code,
            "decided_at": at_value(decided_at_ns(&row.kind, item.id())),
            "link_id": row.link_id,
            "level": value("pm_level").map(|(raw, scale)| decimal_wide(raw, scale)),
            "zone": zone,
        });
        blank::reason_nulls(&mut raise, |key| match key {
            "zone" => blank::not_applicable("존 기계의 상향이 아님(PM_ZONE_* 아님) — 띠 없음"),
            "level" => blank::not_applicable("러너가 이 상향에 제안 가격(pm_level)을 싣지 않음"),
            _ => blank::unjudgeable(
                "PM 링크 항목 id 에서 결정 시각(ns)을 읽지 못함",
                "runtime.sqlite decision_tape_link item id",
                "형식 오류",
            ),
        });
        found = Some(Ok(raise));
        break;
    }
    let (value, why) = match found {
        Some(Ok(raise)) => (raise, None),
        Some(Err(why)) => (Value::Null, Some(why)),
        None if cut => (
            Value::Null,
            Some(blank::unjudgeable(
                format!(
                    "결정 트리의 최근 {} 링크에 플레이북 손절 상향 링크 없음 — 더 오래된 링크는 읽지 않음",
                    read::TREE_CAP
                ),
                "runtime.sqlite decision_tape_link",
                "잘림",
            )),
        ),
        None => (
            Value::Null,
            Some(blank::not_applicable(
                "이 로트의 결정 트리에 플레이북 손절 상향(pm_reason) 링크 없음 — 아직 상향 전이거나 플레이북 관리 로트가 아님",
            )),
        ),
    };
    map.insert("last_raise".into(), value);
    if let Some(why) = why {
        map.insert("last_raise_blank_reason".into(), why);
    }
}

/// The capital-action records a person must see (T1.7, `ManageMemory::rebased`): their
/// take-profit line moved to the new basis or gone (`HUMAN_TP_REBASED`), and the management
/// memories that could not be priced on it (`PM_REBASE_MEMORY_DROPPED`).
pub const REBASE_NOTE_CODES: [&str; 2] = ["HUMAN_TP_REBASED", "PM_REBASE_MEMORY_DROPPED"];

/// The newest rebase notes a row carries — a lot meets few capital actions.
const REBASE_NOTES_CAP: i64 = 20;

/// `rebase_notes` of a position row: the lot's [`REBASE_NOTE_CODES`] records in
/// `manage_hold_record`, newest first, `{code, decided_at, text}` — `text` is the sentence
/// management stated (`detail_json.text`: the action id, the line before and after, or what was
/// dropped). An empty list = none recorded; a read that fails is `null` and why.
pub fn insert_rebase_notes(map: &mut Map<String, Value>, conn: &Connection, position_id: &str) {
    let read = || -> rusqlite::Result<Vec<Value>> {
        let mut statement = conn.prepare(
            "SELECT reason, decided_at_ns, detail_json FROM manage_hold_record \
             WHERE position_id = ?1 AND reason IN (?2, ?3) \
             ORDER BY decided_at_ns DESC, ordinal DESC LIMIT ?4",
        )?;
        let rows = statement.query_map(
            params![
                position_id,
                REBASE_NOTE_CODES[0],
                REBASE_NOTE_CODES[1],
                REBASE_NOTES_CAP
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        rows.map(|row| {
            row.map(|(code, at, detail)| {
                let text = serde_json::from_str::<Value>(&detail)
                    .ok()
                    .and_then(|detail| detail["text"].as_str().map(str::to_owned));
                let mut note =
                    json!({"code": code, "decided_at": at_value(Some(at)), "text": text});
                blank::reason_nulls(&mut note, |_| {
                    blank::unjudgeable(
                        "관리 기록에 문장(detail_json.text)이 없음",
                        "runtime.sqlite manage_hold_record detail_json",
                        "칸 없음",
                    )
                });
                note
            })
        })
        .collect()
    };
    match read() {
        Ok(notes) => {
            map.insert("rebase_notes".into(), Value::Array(notes));
        }
        Err(error) => {
            map.insert("rebase_notes".into(), Value::Null);
            map.insert(
                "rebase_notes_blank_reason".into(),
                blank::error(
                    "로트의 관리 기록을 읽지 못함 — 자본 행위 재기준 알림을 읽지 못함",
                    "runtime.sqlite manage_hold_record",
                    &error.to_string(),
                    None,
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use stock_runtime::tape::StepItem;

    use super::*;

    fn number(label: &str, raw: i128, scale: u8) -> NumericObservation {
        NumericObservation::new(label, raw, scale).unwrap()
    }

    #[test]
    fn rebase_notes_are_the_lots_capital_action_records_newest_first() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE manage_hold_record (position_id TEXT, decided_at_ns INTEGER, \
             ordinal INTEGER, cause TEXT, reason TEXT, detail_json TEXT);
             INSERT INTO manage_hold_record VALUES
              ('P1', 2000, 0, 'HUMAN_TP', 'HUMAN_TP_REBASED',
               '{\"text\": \"CA-1: the take-profit line 50000 moved to 10000 on the new basis\"}'),
              ('P1', 2000, 1, 'LATTICE', 'PM_REBASE_MEMORY_DROPPED', '{}'),
              ('P1', 1000, 0, 'HUMAN_ADD', 'RISK_BUDGET_SETTLED', '{\"text\": \"x\"}'),
              ('P2', 3000, 0, 'HUMAN_TP', 'HUMAN_TP_REBASED', '{\"text\": \"other lot\"}');",
        )
        .unwrap();
        let mut map = Map::new();
        insert_rebase_notes(&mut map, &conn, "P1");
        let notes = map["rebase_notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2, "another reason and another lot stay out");
        assert_eq!(notes[0]["code"], "PM_REBASE_MEMORY_DROPPED");
        assert_eq!(notes[0]["text"], Value::Null);
        assert!(notes[0]["text_blank_reason"].is_object());
        assert_eq!(notes[1]["code"], "HUMAN_TP_REBASED");
        assert!(
            notes[1]["text"]
                .as_str()
                .unwrap()
                .contains("moved to 10000")
        );
        let mut none = Map::new();
        insert_rebase_notes(&mut none, &conn, "P3");
        assert_eq!(none["rebase_notes"], json!([]));
        let empty = Connection::open_in_memory().unwrap();
        let mut failed = Map::new();
        insert_rebase_notes(&mut failed, &empty, "P1");
        assert_eq!(failed["rebase_notes"], Value::Null);
        assert!(failed["rebase_notes_blank_reason"].is_object());
    }

    #[test]
    fn wide_decimals_keep_every_digit() {
        assert_eq!(decimal_wide(1_250_000, 6), "1.250000");
        assert_eq!(decimal_wide(5, 3), "0.005");
        assert_eq!(decimal_wide(-5, 3), "-0.005");
        assert_eq!(decimal_wide(30, 0), "30");
        assert_eq!(decimal_wide(-30, 0), "-30");
        assert_eq!(decimal_wide(i128::from(u64::MAX), 0), u64::MAX.to_string());
        assert_eq!(decimal_wide(i128::from(i64::MIN), 0), i64::MIN.to_string());
        assert_eq!(
            decimal_wide(i128::from(u64::MAX), 2),
            "184467440737095516.15"
        );
    }

    fn row(account: &str, kind: stock_runtime::tape::StepKind, id: &str, seq: u64) -> TapeRow {
        let ordering = stock_domain::time::OrderingKey {
            engine_delivery_seq: seq,
            priority_class: 2,
            source_seq: seq,
            stable_id: id.to_string(),
        };
        let item = StepItem::new(
            kind,
            id,
            "c".repeat(64),
            ordering,
            vec![number("qty", 3, 0)],
        );
        TapeRow {
            run_id: format!("run-{account}"),
            account_id: account.to_string(),
            link_id: format!("{}:{id}", kind.code()),
            parent_link_id: Some("ENTRY_PM_INTENT:entry:c-1@1".to_string()),
            after_link_id: None,
            kind: kind.code().to_string(),
            engine_delivery_seq: i64::try_from(seq).unwrap(),
            item: item.map_err(|error| error.to_string()),
            market_fact_ids: Ok(Vec::new()),
        }
    }

    /// §15: the newest PM link stamping a raise reason is the row's last raise, a zone raise
    /// with its zone; a newer unreadable PM link, or none, is said.
    #[test]
    fn the_last_raise_is_the_newest_pm_link_with_a_reason() {
        use stock_runtime::tape::StepKind::{CapitalDecision, EntryPmIntent};
        let pm = |id: &str, seq: u64, numbers: Vec<NumericObservation>| {
            let mut link = row("KR-ACCT-1", EntryPmIntent, id, seq);
            link.item = StepItem::new(
                EntryPmIntent,
                id,
                "c".repeat(64),
                stock_domain::time::OrderingKey {
                    engine_delivery_seq: seq,
                    priority_class: 2,
                    source_seq: seq,
                    stable_id: id.to_string(),
                },
                numbers,
            )
            .map_err(|error| error.to_string());
            link
        };
        let zone = pm(
            "pm:lot-1:STRUCTURE_BREAKEVEN:30",
            3,
            vec![
                number("stop", 9_500, 0),
                number("pm_reason_pm_zone_breakout", 1, 0),
                number("pm_level", 9_500, 0),
                number("zone_rev", 2, 0),
                number("zone_lo", 9_800, 0),
                number("zone_hi", 9_900, 0),
                number("zone_x", 9_750, 0),
                number("zone_m5_close_over_hi", 1, 0),
            ],
        );
        let older = pm(
            "pm:lot-1:BREAKEVEN:20",
            2,
            vec![number("pm_reason_pm_breakeven_1r", 1, 0)],
        );
        let hold = pm("pm:lot-1:LATTICE:40", 4, vec![number("stop", 9_500, 0)]);
        let capital = row("KR-ACCT-1", CapitalDecision, "capital:c-1@50", 5);
        let read = |rows: &[TapeRow], cut: bool| {
            let mut map = Map::new();
            insert_last_raise(&mut map, rows, cut);
            Value::Object(map)
        };
        let got = read(&[capital.clone(), hold.clone(), zone, older.clone()], false);
        let raise = &got["last_raise"];
        assert_eq!(raise["code"], "PM_ZONE_BREAKOUT", "{got}");
        assert_eq!(raise["level"], "9500");
        assert_eq!(raise["zone"]["rev"], "2");
        assert_eq!(raise["zone"]["lo"], "9800");
        assert_eq!(raise["zone"]["m5_close_over_hi"], true);
        assert!(blank::reasonless_nulls(&got).is_empty(), "{got}");
        let got = read(std::slice::from_ref(&older), false);
        assert_eq!(got["last_raise"]["code"], "PM_BREAKEVEN_1R");
        assert_eq!(got["last_raise"]["level"], Value::Null);
        assert!(blank::reasonless_nulls(&got).is_empty(), "{got}");
        let mut unreadable = hold.clone();
        unreadable.item = Err("x".to_string());
        let got = read(&[unreadable, older], false);
        assert_eq!(got["last_raise"], Value::Null);
        assert_eq!(got["last_raise_blank_reason"]["code"], "UNJUDGEABLE");
        let got = read(std::slice::from_ref(&hold), true);
        assert_eq!(got["last_raise_blank_reason"]["code"], "UNJUDGEABLE");
        let got = read(&[hold], false);
        assert_eq!(got["last_raise_blank_reason"]["code"], "NOT_APPLICABLE");
    }

    /// §15: the card is the newest capital decision's stamps — grade, tier, score, coverage, the
    /// table's rows in weight order with their f or stamped cause; an older link without the
    /// table stamps says so per cell; no card is said.
    #[test]
    fn the_score_card_is_the_newest_capital_decisions_stamps() {
        use stock_runtime::tape::StepKind::CapitalDecision;
        let capital = |id: &str, seq: u64, numbers: Vec<NumericObservation>| {
            let mut link = row("KR-ACCT-1", CapitalDecision, id, seq);
            link.item = StepItem::new(
                CapitalDecision,
                id,
                "c".repeat(64),
                stock_domain::time::OrderingKey {
                    engine_delivery_seq: seq,
                    priority_class: 2,
                    source_seq: seq,
                    stable_id: id.to_string(),
                },
                numbers,
            )
            .map_err(|error| error.to_string());
            link
        };
        let card = capital(
            "capital:c-1@50",
            5,
            vec![
                number("score_regime_uptrend", 1, 0),
                number("score_grade_b", 1, 0),
                number("score_playbook_pb_brk", 1, 0),
                number("score_w_rvol_tod", 300_000, 6),
                number("score_w_base_contractions", 700_000, 6),
                number("risk_tier_ppm", 1_000_000, 6),
                number("score_ppm", 800_000, 6),
                number("score_coverage_ppm", 300_000, 6),
                number("score_coverage_low", 1, 0),
                number("score_f_rvol_tod", 800_000, 6),
                number("score_missing_base_contractions__NO_PRODUCER", 1, 0),
            ],
        );
        let read = |rows: &[TapeRow], cut: bool| {
            let mut map = Map::new();
            insert_score_card(&mut map, rows, cut);
            Value::Object(map)
        };
        let got = read(&[card], false);
        let c = &got["score_card"];
        assert_eq!(c["grade"], "B", "{got}");
        assert_eq!(c["playbook"], "PB_BRK");
        assert_eq!(c["regime"], "UPTREND");
        assert_eq!(c["risk_tier"], 1.0);
        assert_eq!(c["coverage"], 0.3);
        assert_eq!(c["capped_by_coverage"], true);
        assert_eq!(c["cap_reason"], "COVERAGE_LOW");
        let rows = c["per_indicator"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["id"], "rvol_tod");
        assert_eq!(rows[0]["status"], "KNOWN");
        assert_eq!(rows[0]["f"], 0.8);
        assert_eq!(rows[0]["weight"], 0.3);
        assert!(rows[0]["group"].is_string(), "{c}");
        assert_eq!(rows[1]["id"], "base_contractions");
        assert_eq!(rows[1]["status"], "NOT_SUPPLIED");
        assert_eq!(rows[1]["cause"], "NO_PRODUCER");
        assert!(blank::reasonless_nulls(&got).is_empty(), "{got}");
        // A link from before the table stamps: no playbook, no weights — each says so.
        let old = capital(
            "capital:c-1@40",
            4,
            vec![
                number("score_grade_c", 1, 0),
                number("score_f_rvol_tod", 400_000, 6),
            ],
        );
        let got = read(&[old], false);
        assert_eq!(got["score_card"]["playbook"], Value::Null);
        assert_eq!(
            got["score_card"]["per_indicator"][0]["weight_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        assert!(blank::reasonless_nulls(&got).is_empty(), "{got}");
        // No card on any capital decision; a truncated tree.
        let plain = capital("capital:c-1@30", 3, vec![number("qty", 3, 0)]);
        let got = read(std::slice::from_ref(&plain), false);
        assert_eq!(got["score_card_blank_reason"]["code"], "NOT_APPLICABLE");
        let got = read(&[plain], true);
        assert_eq!(got["score_card_blank_reason"]["code"], "UNJUDGEABLE");
    }

    /// T1.3a (rule .9): a card with a story is `COMBINED` — `score` is C as stamped, `P` and `S`
    /// beside it from their own labels, the story's context, rule, coverage, `w` and items as
    /// stamped (a known item, one known as a state, one missing with its cause, one with no
    /// producer); the playbook row the story counts is `COUNTED_IN_STORY`; a low story coverage
    /// says `C = P`; a card without the story labels is `PLAYBOOK_ONLY`. Nothing is computed.
    #[test]
    fn a_combined_card_states_c_with_its_s_and_p() {
        use stock_runtime::tape::StepKind::CapitalDecision;
        let capital = |id: &str, seq: u64, numbers: Vec<NumericObservation>| {
            let mut link = row("KR-ACCT-1", CapitalDecision, id, seq);
            link.item = StepItem::new(
                CapitalDecision,
                id,
                "c".repeat(64),
                stock_domain::time::OrderingKey {
                    engine_delivery_seq: seq,
                    priority_class: 2,
                    source_seq: seq,
                    stable_id: id.to_string(),
                },
                numbers,
            )
            .map_err(|error| error.to_string());
            link
        };
        let read = |rows: &[TapeRow]| {
            let mut map = Map::new();
            insert_score_card(&mut map, rows, false);
            Value::Object(map)
        };
        let stamps = |low: bool| {
            let mut numbers = vec![
                number("score_grade_b", 1, 0),
                number("score_playbook_pb_pull", 1, 0),
                number("score_w_rvol_tod", 500_000, 6),
                number("score_w_no_news_window", 500_000, 6),
                number("risk_tier_ppm", 1_000_000, 6),
                number("score_ppm", 620_000, 6),
                number("score_coverage_ppm", 500_000, 6),
                number("score_f_rvol_tod", 600_000, 6),
                number("score_counted_in_story_no_news_window__adverse_clear", 1, 0),
                number("story_context_pullback", 1, 0),
                number("story_rule_20261018_1", 1, 0),
                number("playbook_score_ppm", 600_000, 6),
                number("story_score_ppm", 666_666, 6),
                number("story_coverage_ppm", 650_000, 6),
                number("story_w_ppm", 300_000, 6),
                number("story_f_earn_growth", 800_000, 6),
                number("story_f_adverse_clear", 1_000_000, 6),
                number("story_f_theme_lead", 0, 6),
                number("story_state_theme_lead__NOT_IN_THEME", 1, 0),
                number("story_missing_earn_surprise__NO_CONSENSUS_SOURCE", 1, 0),
                number("story_missing_quality__NO_PRODUCER", 1, 0),
            ];
            if low {
                numbers.push(number("story_coverage_low", 1, 0));
            }
            numbers
        };
        let got = read(&[capital("capital:c-2@60", 6, stamps(false))]);
        let c = &got["score_card"];
        assert_eq!(c["score_basis"], "COMBINED", "{got}");
        assert_eq!(c["score_label"], "C(스토리 w · 플레이북)");
        assert_eq!(c["score"], 0.62);
        assert_eq!(c["playbook_score"], 0.6);
        let s = &c["story"];
        assert_eq!(s["context"], "PULLBACK");
        assert_eq!(s["rule"], "story.2026-10-18.1");
        assert_eq!(s["score"], 0.666_666);
        assert_eq!(s["coverage"], 0.65);
        assert_eq!(s["w"], 0.3);
        assert_eq!(
            (&s["coverage_low"], &s["in_force"]),
            (&json!(false), &json!(true))
        );
        let items = s["per_item"].as_array().unwrap();
        let item = |id: &str| items.iter().find(|i| i["id"] == id).unwrap().clone();
        assert_eq!(item("earn_growth")["status"], "KNOWN");
        assert_eq!(item("theme_lead")["status"], "STATED");
        assert_eq!(item("theme_lead")["state"], "NOT_IN_THEME");
        assert_eq!(item("earn_surprise")["status"], "UNKNOWN");
        assert_eq!(item("earn_surprise")["cause"], "NO_CONSENSUS_SOURCE");
        assert_eq!(item("quality")["status"], "NOT_SUPPLIED");
        let rows = c["per_indicator"].as_array().unwrap();
        assert_eq!(rows[1]["id"], "no_news_window");
        assert_eq!(rows[1]["status"], "COUNTED_IN_STORY");
        assert_eq!(rows[1]["counted_in"], "adverse_clear");
        assert!(blank::reasonless_nulls(&got).is_empty(), "{got}");

        let got = read(&[capital("capital:c-2@61", 7, stamps(true))]);
        let s = &got["score_card"]["story"];
        assert_eq!(
            (&s["coverage_low"], &s["in_force"]),
            (&json!(true), &json!(false))
        );

        let old = capital(
            "capital:c-2@50",
            5,
            vec![
                number("score_grade_c", 1, 0),
                number("score_ppm", 400_000, 6),
            ],
        );
        let got = read(&[old]);
        let c = &got["score_card"];
        assert_eq!(c["score_basis"], "PLAYBOOK_ONLY");
        assert_eq!(c["score_label"], "P(플레이북)");
        assert_eq!(c["story"], Value::Null);
        assert_eq!(c["story_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(c["playbook_score_blank_reason"]["code"], "NOT_APPLICABLE");
        assert!(blank::reasonless_nulls(&got).is_empty(), "{got}");
    }

    #[test]
    fn decision_instants_come_only_from_ids_that_state_one() {
        assert_eq!(decided_at_ns("CANDIDATE_TRANSITION", "c-1@42"), Some(42));
        assert_eq!(
            decided_at_ns("CANDIDATE_TRANSITION", "entry-arm:c-1@42"),
            Some(42)
        );
        assert_eq!(decided_at_ns("SCENARIO_REVISION", "scn-1@3@42"), Some(42));
        assert_eq!(
            decided_at_ns("CAPITAL_DECISION", "capital:c-1@42"),
            Some(42)
        );
        assert_eq!(decided_at_ns("ENTRY_PM_INTENT", "entry:c-1@42"), Some(42));
        assert_eq!(
            decided_at_ns("ENTRY_PM_INTENT", "pm:lot-1:RAISE_STOP:42"),
            Some(42)
        );
        assert_eq!(decided_at_ns("ORDER_INTENT", "i-1@42"), None);
        assert_eq!(decided_at_ns("FILL", "fill-1"), None);
        assert_eq!(decided_at_ns("ENTRY_PM_INTENT", "dec-W01"), None);
        assert_eq!(decided_at_ns("CAPITAL_DECISION", "capital:c-1@soon"), None);
    }
}
