//! The runner's decision evidence (`decision_evidence` of
//! `ui.runtime_candidate.v1` and `ui.runtime_position.v1`): what each link of
//! a candidate's or a position's decision tree ([`read::decision_tree`])
//! recorded on the decision tape (`decision_tape_link`,
//! `stock_runtime::tape`) — the named numbers the link produced
//! (`StepItem::numeric`: the `CAPITAL_DECISION` sizing of
//! `composition/plan.rs` "Tape links" — `final_mult`, the §5-3 axes,
//! `budget_1r`, `adv_cap_qty` — a PM decision's `stop`, `forecast_score`, …)
//! and the market facts its root read (`market_fact_ids_json`) — grouped by
//! the account the decision was made for, with the venue its stored facts
//! state ([`super::request_venue`]): a KIS paper account's decisions are never
//! merged into the Shadow book's.
//!
//! * **Every number, by its label.** No label is chosen or left out here:
//!   whatever the runner stamps is listed in the link's order — a label it
//!   adds later shows as it comes — as the exact decimal `raw / 10^scale`.
//!   A flag the runner stamps as a number — a label ending `_not_ready`,
//!   `_unobserved` or `_absent` with the value 1 at scale 0 (`adv_absent`,
//!   `spread_unobserved`, `vi_unobserved`, `designation_unobserved`, an axis'
//!   `<axis>_not_ready`) — is carried as a `state` of its `subject`
//!   (`NOT_READY` · `UNOBSERVED` · `ABSENT`), not as a value; a
//!   `<subject>_absent_<why>` flag (a starter's `supports_absent_<why>`) also
//!   names its `reason`. A one-hot label at 1 — the benchmark trend the
//!   regime axis sized on, `regime_bull` · `regime_sideways` · `regime_bear` —
//!   is a `category` of its subject, and so is a playbook stop raise's
//!   `pm_reason_<code>` (`composition/manage.rs`, `pm::RECORD_CODES`).
//!   Reason and category are the label's own words, upper-cased.
//! * **Facts by id.** A root names the market facts its decision read; the
//!   links under it name none (the path carries the root's). The facts'
//!   values are not in `runtime.sqlite`: the ids are what the runner kept.
//! * **What the runner does not stamp is a gap** ([`gaps`]), never a value
//!   read from somewhere else or inferred from a multiplier.

use std::collections::BTreeMap;

use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use stock_runtime::tape::NumericObservation;

use super::read::{self, TapeRow};
use super::{Venue, at_value, gap};
use crate::surface_http::blank;

/// Label suffixes the runner stamps a flag under (value 1, scale 0), and the
/// state each reads as.
const FLAGS: [(&str, &str); 3] = [
    ("_not_ready", "NOT_READY"),
    ("_unobserved", "UNOBSERVED"),
    ("_absent", "ABSENT"),
];

/// The infix of a flag that names why its subject is absent
/// (`<subject>_absent_<why>`, value 1, scale 0 — `composition/plan.rs`
/// `SUPPORTS_NO_KEY_LEVELS` …).
const ABSENT_BECAUSE: &str = "_absent_";

/// The infix of a reasoned blank the sector-context rows stamp in place of a value
/// (`<subject>_missing__<CODE>`, `stock_features::sector_context`): the subject is absent for the
/// cause `CODE`, and the number is that cause's own figure (bars held, sectors counted), kept
/// as the value.
const MISSING_BECAUSE: &str = "_missing__";

/// The sector index a sector row read (`sector_index_<id>`, value 1, scale 0 — an id of the
/// sector index tables, `xlk`, `kridx0013`); its value labels are not ids.
const SECTOR_INDEX: &str = "sector_index_";
const SECTOR_INDEX_VALUES: [&str; 1] = ["vs_sma200_pct"];

/// One-hot labels the runner stamps at value 1, scale 0, by subject: the KR
/// benchmark's trend label the regime axis sized on (`composition/plan.rs`
/// "Sizing": `regime_<state>`), and why a playbook lot's stop was raised
/// (`composition/manage.rs` STR-32 WP6: `pm_reason_<code>`, the codes of
/// `stock_strategy::playbook::pm::RECORD_CODES` lower-cased).
const CATEGORIES: [(&str, &[&str]); 17] = [
    ("regime", &["bull", "sideways", "bear"]),
    // The index `rs_3m_vs_market_pp` was read against (`composition/plan.rs`, SB-56): the
    // benchmarks file's market and board benchmarks, lower-cased.
    ("rs_benchmark", &["kospi", "kosdaq", "spy"]),
    // The structure tiers' alignment the score ranked (`composition/plan.rs`, rule .7).
    (
        "tiers_alignment",
        &[
            "aligned_up",
            "pullback_in_uptrend",
            "range",
            "counter_trend",
        ],
    ),
    // Which band the PB-PULL hold at E read (`composition/plan.rs`, rule .7, lead 46).
    ("zone_hold_at_e_basis", &["in_band", "side_band"]),
    // The sector context (`stock_features::sector_context`, 5a): which basis the two sector
    // rows read, and the sector index's trend label.
    ("sector_rows_basis", &["index", "members"]),
    ("sector_trend", &["bull", "sideways", "bear"]),
    // Why a request's scenario is a support scenario (TRADING-PIPELINE §7-3,
    // `composition/plan.rs` `setup_numbers`): the cause lower-cased.
    (
        "scenario_support",
        &["scenario_breakout_to_support", "scenario_next_support"],
    ),
    // The table that scored a card (`composition/plan.rs` `card_record`, ec's §15 card): the
    // playbook's code lower-cased.
    (
        "score_playbook",
        &[
            "pb_pull",
            "pb_brk",
            "pb_brk_pb",
            "pb_ret",
            "pb_rev",
            "pb_evt",
            "pb_mom",
        ],
    ),
    (
        "pm_reason",
        &[
            "pm_breakeven_1r",
            "pm_breakeven",
            "pm_breakeven_support_confirmed",
            "pm_structure_support_confirmed",
            "pm_swing_low_m3",
            "pm_swing_low_m15",
            "pm_ema10",
            "pm_ema21",
            "pm_moving_average",
            "pm_zone_breakout",
            "pm_zone_reject",
            "pm_mom_day_low",
            "pm_overheat_tighten",
            "pm_absorb_floor",
            "pm_invalid_brk_b2",
            "pm_invalid_rev_r2",
            "pm_invalid_mom_m2",
            // FLOW-1018 §1-7 '구현 10-18 — 프로필': the day break-evens, the swing D1 trail, a
            // swing lot's band-breakout floor and the day TP1 line.
            "pm_breakeven_day_structure",
            "pm_breakeven_day_surge",
            "pm_swing_low_d1",
            "pm_band_breakout_floor",
            "pm_tp1_line_set",
            // G2 strategy audit L2: the day intraday climax tighten.
            "pm_day_climax_tighten",
        ],
    ),
    // What triggered a playbook lot's add (`composition/manage.rs` `pm_add_<trigger>`, CODEMAP
    // A5: the trigger code lower-cased, its `PM_ADD_` once — the PM variants' adds and the zone
    // machine's).
    (
        "pm_add",
        &[
            "pullback_high_break",
            "breakout_pullback_reclaim",
            "new_high_on_volume",
            "zone_breakout",
            "zone_retest",
            "held_breakout_setup",
            "absorb_reclaim",
        ],
    ),
    // A held lot's zone event record (`composition/manage.rs` `ZoneMark`, CODEMAP A5).
    (
        "zone_event",
        &["watch", "breakout", "reject", "reject_noted", "retest"],
    ),
    // A held lot's zone revision (`SCENARIO_REVISION`, `composition/manage.rs`
    // `zone_revision_link`): its kind lower-cased.
    ("revision", &["scenario_strengthened", "scenario_weakened"]),
    // FLOW-1018 §1-7 '구현 10-18 — 프로필' (`composition/plan.rs` capital link): the setup's family,
    // the stock grade the story run gave and the management profile the table gives the lot —
    // lower-cased (an ungraded stock is `stock_grade_unjudged__<CAUSE>`, [`UNJUDGED_BECAUSE`]).
    (
        "setup_family",
        &["breakout", "pullback", "accumulation", "adverse_absorb"],
    ),
    ("stock_grade", &["s", "a", "b", "c"]),
    ("trade_profile", &["day", "swing"]),
    // V6 (T1.9, `composition/plan.rs` `RiskBudget::record`): the entry's setup risk type on the
    // type-tiered table, and its sector role (`plan/role.rs`).
    ("setup_risk_type", &["t_i", "t_ii", "t_iii"]),
    ("sector_role", &["leader", "follower"]),
];

/// The infix of a subject the runner could not judge, with why (`<subject>_unjudged__<CAUSE>`,
/// value 1 — `stock_grade_unjudged__STORY_COVERAGE_LOW`, `composition/plan.rs`): absent, with the
/// cause as its reason.
const UNJUDGED_BECAUSE: &str = "_unjudged__";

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

/// What a number the runner stamped at value 1, scale 0 marks instead of a
/// value: a state of its subject (with the reason a `<subject>_absent_<why>`
/// label names), or a category of it.
#[derive(Debug, PartialEq, Eq)]
struct Mark<'a> {
    subject: &'a str,
    state: Option<&'static str>,
    reason: Option<&'a str>,
    category: Option<&'a str>,
}

/// The mark a number is, if it is one ([`FLAGS`], [`ABSENT_BECAUSE`],
/// [`CATEGORIES`]).
fn mark(number: &NumericObservation) -> Option<Mark<'_>> {
    let label = number.label();
    // Any value: the cause's own figure ([`MISSING_BECAUSE`]).
    if let Some((subject, code)) = label
        .split_once(MISSING_BECAUSE)
        .filter(|(subject, code)| !subject.is_empty() && !code.is_empty())
    {
        return Some(Mark {
            subject,
            state: Some("ABSENT"),
            reason: Some(code),
            category: None,
        });
    }
    if number.raw() != 1 || number.scale() != 0 {
        return None;
    }
    let flag = FLAGS.iter().find_map(|(suffix, state)| {
        label
            .strip_suffix(suffix)
            .filter(|subject| !subject.is_empty())
            .map(|subject| (subject, *state))
    });
    if let Some((subject, state)) = flag {
        return Some(Mark {
            subject,
            state: Some(state),
            reason: None,
            category: None,
        });
    }
    if let Some((subject, reason)) = label
        .split_once(UNJUDGED_BECAUSE)
        .or_else(|| label.split_once(ABSENT_BECAUSE))
        .filter(|(subject, reason)| !subject.is_empty() && !reason.is_empty())
    {
        return Some(Mark {
            subject,
            state: Some("ABSENT"),
            reason: Some(reason),
            category: None,
        });
    }
    CATEGORIES
        .iter()
        .find_map(|&(subject, categories)| {
            let category = label.strip_prefix(subject)?.strip_prefix('_')?;
            categories.contains(&category).then_some(Mark {
                subject,
                state: None,
                reason: None,
                category: Some(category),
            })
        })
        .or_else(|| {
            // [`SECTOR_INDEX`]: any index id, its value labels excepted.
            let id = label.strip_prefix(SECTOR_INDEX)?;
            (!id.is_empty()
                && !SECTOR_INDEX_VALUES.contains(&id)
                && id.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then_some(Mark {
                subject: "sector_index",
                state: None,
                reason: None,
                category: Some(id),
            })
        })
}

fn number_json(number: &NumericObservation) -> Value {
    let mark = mark(number);
    let code = |word: Option<&str>| word.map(str::to_ascii_uppercase);
    let mut json = json!({
        "label": number.label(),
        "subject": mark.as_ref().map(|m| m.subject),
        "state": mark.as_ref().and_then(|m| m.state),
        "reason": code(mark.as_ref().and_then(|m| m.reason)),
        "category": code(mark.as_ref().and_then(|m| m.category)),
        "value": decimal_wide(number.raw(), number.scale()),
        "raw": number.raw().to_string(),
        "scale": number.scale(),
    });
    // SB-52: which kind of number left the mark cells blank ([`mark`]).
    let what = match &mark {
        None => "값으로 기록된 숫자",
        Some(m) if m.category.is_some() => "범주 표지(값 1)",
        Some(_) if number.label().contains(MISSING_BECAUSE) => {
            "사유 붙은 빈 값 표지(값 = 그 사유의 수치)"
        }
        Some(_) => "상태 표지(값 1)",
    };
    blank::reason_nulls(&mut json, |key| {
        blank::not_applicable(match key {
            "subject" => format!("{what} — 주체(subject)는 상태·범주 표지에만 있음"),
            "state" => format!("{what} — 상태(NOT_READY·UNOBSERVED·ABSENT) 표지 아님"),
            "reason" => format!("{what} — 부재 이유는 <주체>_absent_<이유> 표지에만 있음"),
            "category" => format!(
                "{what} — 범주는 원-핫 표지(regime·rs_benchmark·tiers_alignment·zone_hold_at_e_basis·pm_reason·setup_family·stock_grade·trade_profile 등)에만 있음"
            ),
            other => format!("{what} — {other} 칸 없음"),
        })
    });
    json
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

fn link_json(row: &TapeRow) -> Value {
    let mut defects: Vec<String> = Vec::new();
    let (item_id, numbers, decided) = match &row.item {
        Ok(item) => (
            Some(item.id()),
            Value::Array(item.numeric().iter().map(number_json).collect()),
            decided_at_ns(&row.kind, item.id()),
        ),
        Err(reason) => {
            defects.push(reason.clone());
            (None, Value::Null, None)
        }
    };
    let root = row.parent_link_id.is_none();
    let facts = match (&row.market_fact_ids, root) {
        (Ok(ids), true) => json!(ids),
        (Err(reason), true) => {
            defects.push(reason.clone());
            Value::Null
        }
        (_, false) => Value::Null,
    };
    let unread = defects.first().cloned();
    let mut link = json!({
        "run_id": row.run_id,
        "link_id": row.link_id,
        "parent_link_id": row.parent_link_id,
        "after_link_id": row.after_link_id,
        "kind": row.kind,
        "engine_delivery_seq": row.engine_delivery_seq,
        "item_id": item_id,
        "decided_at": at_value(decided),
        "root": root,
        "numbers": numbers,
        "market_fact_ids": facts,
        "defects": defects,
    });
    let item_read = row.item.is_ok();
    let item_unread = |text: &str| {
        blank::error(
            text,
            "runtime.sqlite decision_tape_link item_json",
            unread.as_deref().unwrap_or("항목을 읽지 못함"),
            None,
        )
    };
    blank::reason_nulls(&mut link, |key| match key {
        "parent_link_id" => blank::not_applicable("결정 트리의 뿌리 링크 — 부모 링크 없음"),
        "after_link_id" => blank::not_applicable(
            "경로 밖 선행 링크 없음 — 포지션 관리 결정만 그 포지션의 마지막 변경(POSITION_MUTATION)을 뒤따름",
        ),
        "item_id" | "numbers" => item_unread("링크 항목(item_json)을 읽지 못함 — defects 참조"),
        "decided_at" if !item_read => item_unread("링크 항목을 읽지 못해 결정 시각 없음"),
        "decided_at" if decision_kind(&row.kind) => blank::unjudgeable(
            "항목 id 에서 결정 시각(ns)을 읽지 못함",
            "runtime.sqlite decision_tape_link item id",
            "형식 오류",
        ),
        "decided_at" => blank::not_applicable(format!(
            "{} 링크 — 항목 id 가 결정 시각을 싣지 않는 종류(주문·체결·포지션)",
            row.kind
        )),
        "market_fact_ids" if !root => blank::not_applicable(
            "뿌리 링크만 시장 기록 id 를 실음 — 아래 링크는 경로 뿌리의 기록을 따름",
        ),
        "market_fact_ids" => blank::error(
            "뿌리 링크의 시장 기록 id(market_fact_ids_json)를 읽지 못함 — defects 참조",
            "runtime.sqlite decision_tape_link market_fact_ids_json",
            unread.as_deref().unwrap_or("시장 기록 id 를 읽지 못함"),
            None,
        ),
        other => blank::unjudgeable(
            format!("결정 링크 행에 {other} 값이 없음"),
            "runtime.sqlite decision_tape_link",
            "값 없음",
        ),
    });
    link
}

/// Whether a link of `kind` names its decision instant in its item id ([`decided_at_ns`]).
fn decision_kind(kind: &str) -> bool {
    matches!(
        kind,
        "CANDIDATE_TRANSITION" | "SCENARIO_REVISION" | "CAPITAL_DECISION" | "ENTRY_PM_INTENT"
    )
}

/// What the runner decides on but does not stamp on its decision links (the
/// trigger reads `SESSION.ACTIVITY` and the VI state and stamps neither), and
/// what a capital decision stamped before the sizing inputs were (the runner
/// of 2026-10-05, `plan.rs` "Sizing": `realized_vol_annual_pct`, `rsi_14`,
/// `regime_<state>` or `<axis>_not_ready`) does not carry: stated, never
/// filled from another source.
pub fn gaps() -> Vec<Value> {
    vec![
        gap(
            "axis_inputs_before",
            "2026-10-05 판본 전 러너의 자본 결정 링크에는 사이징 축 입력값(레짐 라벨·벤치마크 실현변동성·RSI)이 없음 — 그때는 곱수만 남김(그 뒤 결정은 입력값 또는 입력 준비 안 됨 표지를 남김)",
        ),
        gap(
            "session_activity",
            "진입 순간 RVOL·RVOL 구간·장중 누적 거래대금·거래대금 하한(SESSION.ACTIVITY) — 러너가 결정 링크에 남기지 않음, 결정이 읽은 시장 기록의 id 만 남김",
        ),
        gap(
            "vi_state",
            "진입 순간 VI 상태 — 러너가 결정 링크에 남기지 않음, VI 를 관측하지 못했을 때 vi_unobserved 표지만 남김",
        ),
        gap(
            "fact_values",
            "결정이 읽은 시장 기록의 값 — 러너 기록에 없음(러너는 기록 id 만 보관)",
        ),
    ]
}

/// `decision_evidence`: `rows` (newest first) grouped by account in order of
/// first appearance, each group with its venue; `cut` = the tree held more
/// than [`read::TREE_CAP`] links.
pub fn evidence_json(rows: &[TapeRow], cut: bool, venue: impl Fn(&str) -> Venue) -> Value {
    let mut groups: Vec<(&str, Vec<Value>)> = Vec::new();
    for row in rows {
        let link = link_json(row);
        match groups
            .iter_mut()
            .find(|(account, _)| *account == row.account_id)
        {
            Some((_, links)) => links.push(link),
            None => groups.push((row.account_id.as_str(), vec![link])),
        }
    }
    let groups: Vec<Value> = groups
        .into_iter()
        .map(|(account, links)| {
            let venue = venue(account);
            json!({
                "account_id": account,
                "venue_kind": venue.kind,
                "execution_mode": venue.execution_mode,
                "execution_mode_source": venue.source,
                "blank_reason": venue.reason,
                "links": links,
            })
        })
        .collect();
    json!({
        "groups": groups,
        "link_count": rows.len(),
        "truncated": cut,
        "cap": read::TREE_CAP,
        "gaps": gaps(),
    })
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

    #[test]
    fn a_flag_is_a_state_of_its_subject_and_only_at_one_scale_zero() {
        let state = |label: &str| {
            let number = number(label, 1, 0);
            mark(&number).map(|m| (m.subject.to_string(), m.state, m.reason.map(String::from)))
        };
        assert_eq!(
            state("vi_unobserved"),
            Some(("vi".into(), Some("UNOBSERVED"), None))
        );
        assert_eq!(
            state("adv_absent"),
            Some(("adv".into(), Some("ABSENT"), None))
        );
        assert_eq!(
            state("vol_mult_not_ready"),
            Some(("vol_mult".into(), Some("NOT_READY"), None))
        );
        assert_eq!(
            state("designation_unobserved"),
            Some(("designation".into(), Some("UNOBSERVED"), None))
        );
        // `<subject>_absent_<why>` names its reason.
        assert_eq!(
            state("supports_absent_no_key_levels"),
            Some((
                "supports".into(),
                Some("ABSENT"),
                Some("no_key_levels".into())
            ))
        );
        // A value under a flag-like label stays a value.
        assert_eq!(mark(&number("vi_unobserved", 2, 0)), None);
        assert_eq!(mark(&number("adv_absent", 1, 1)), None);
        assert_eq!(mark(&number("supports_absent_none_below", 1, 2)), None);
        // A plain number, a count at 1, and bare affixes with no subject or reason.
        assert_eq!(mark(&number("final_mult", 1, 0)), None);
        assert_eq!(mark(&number("supports_below", 1, 0)), None);
        assert_eq!(mark(&number("_absent", 1, 0)), None);
        assert_eq!(mark(&number("supports_absent_", 1, 0)), None);
        assert_eq!(mark(&number("_absent_why", 1, 0)), None);
    }

    #[test]
    fn the_sector_context_marks_read_as_categories_and_reasoned_blanks() {
        let category = |label: &str| {
            let number = number(label, 1, 0);
            mark(&number).map(|m| (m.subject.to_string(), m.category.map(String::from)))
        };
        assert_eq!(
            category("sector_trend_bull"),
            Some(("sector_trend".into(), Some("bull".into())))
        );
        assert_eq!(
            category("sector_rows_basis_members"),
            Some(("sector_rows_basis".into(), Some("members".into())))
        );
        assert_eq!(
            category("sector_index_kridx0013"),
            Some(("sector_index".into(), Some("kridx0013".into())))
        );
        // A value label under the prefix stays a value.
        assert_eq!(mark(&number("sector_index_vs_sma200_pct", 1, 0)), None);
        // `<subject>_missing__<CODE>`: absent for that cause, the number kept as the value.
        let short = number("sector_vs_market_pp_missing__MARKET_BASIS_SHORT", 12, 0);
        assert_eq!(
            mark(&short),
            Some(Mark {
                subject: "sector_vs_market_pp",
                state: Some("ABSENT"),
                reason: Some("MARKET_BASIS_SHORT"),
                category: None,
            })
        );
        let json = number_json(&short);
        assert_eq!(json["reason"], "MARKET_BASIS_SHORT");
        assert_eq!(json["value"], "12");
        assert_eq!(json["category_blank_reason"]["code"], "NOT_APPLICABLE");
    }

    #[test]
    fn a_one_hot_label_is_a_category_of_its_subject() {
        let sideways = number("regime_sideways", 1, 0);
        assert_eq!(
            mark(&sideways),
            Some(Mark {
                subject: "regime",
                state: None,
                reason: None,
                category: Some("sideways"),
            })
        );
        let json = number_json(&sideways);
        assert_eq!(json["category"], "SIDEWAYS");
        assert_eq!(json["subject"], "regime");
        assert_eq!(json["state"], Value::Null);
        // Only the named categories, only at 1 and scale 0.
        assert_eq!(mark(&number("regime_mult", 1, 0)), None);
        assert_eq!(mark(&number("regime_bull", 1_000_000, 6)), None);
        assert_eq!(mark(&number("regimes_bull", 1, 0)), None);
        let absent = number_json(&number("supports_absent_none_below", 1, 0));
        assert_eq!(absent["reason"], "NONE_BELOW");
        assert_eq!(absent["category"], Value::Null);
        let index = number_json(&number("rs_benchmark_kospi", 1, 0));
        assert_eq!(index["subject"], "rs_benchmark");
        assert_eq!(index["category"], "KOSPI");
        // The profile's capital-link marks (FLOW-1018 §1-7 '프로필'): family, grade, profile, and
        // an ungraded stock with its cause; the story score is a value, no mark.
        let numbers = [
            number("setup_family_adverse_absorb", 1, 0),
            number("stock_grade_b", 1, 0),
            number("trade_profile_day", 1, 0),
            number("stock_grade_unjudged__STORY_COVERAGE_LOW", 1, 0),
            number("stock_grade_story_ppm", 612_000, 6),
            number("setup_risk_type_t_iii", 1, 0),
            number("sector_role_follower", 1, 0),
        ];
        let family = mark(&numbers[0]).unwrap();
        assert_eq!(
            (family.subject, family.category),
            ("setup_family", Some("adverse_absorb"))
        );
        assert_eq!(mark(&numbers[1]).unwrap().category, Some("b"));
        assert_eq!(mark(&numbers[2]).unwrap().category, Some("day"));
        let ungraded = mark(&numbers[3]).unwrap();
        assert_eq!(
            (ungraded.subject, ungraded.state, ungraded.reason),
            ("stock_grade", Some("ABSENT"), Some("STORY_COVERAGE_LOW"))
        );
        assert_eq!(mark(&numbers[4]), None);
        // V6: the setup risk type and the sector role are categories.
        assert_eq!(mark(&numbers[5]).unwrap().category, Some("t_iii"));
        assert_eq!(
            (
                mark(&numbers[6]).unwrap().subject,
                mark(&numbers[6]).unwrap().category
            ),
            ("sector_role", Some("follower"))
        );
        let index = number_json(&number("rs_benchmark_kosdaq", 1, 0));
        assert_eq!(index["subject"], "rs_benchmark");
        assert_eq!(index["category"], "KOSDAQ");
        // Every playbook raise code reads as a `pm_reason` category.
        for code in stock_strategy::playbook::pm::RECORD_CODES {
            let json = number_json(&number(
                &format!("pm_reason_{}", code.to_ascii_lowercase()),
                1,
                0,
            ));
            assert_eq!(json["subject"], "pm_reason", "{code}");
            assert_eq!(json["category"], code);
        }
        // CODEMAP A5: every add trigger reads as a `pm_add` category (its `PM_ADD_` once), a zone
        // event as a `zone_event`, a holding revision's kind as a `revision`.
        use stock_strategy::playbook::pm::{
            ABSORB_ADD_CODE, AddTrigger, HELD_BREAKOUT_ADD_CODE, ZONE_ADD_BREAKOUT_CODE,
            ZONE_ADD_RETEST_CODE,
        };
        for code in [
            AddTrigger::PullbackHighBreak.code(),
            AddTrigger::BreakoutPullbackReclaim.code(),
            AddTrigger::NewHighOnVolume.code(),
            ZONE_ADD_BREAKOUT_CODE,
            ZONE_ADD_RETEST_CODE,
            HELD_BREAKOUT_ADD_CODE,
            ABSORB_ADD_CODE,
        ] {
            let trigger = code.strip_prefix("PM_ADD_").expect("an add code");
            let json = number_json(&number(
                &format!("pm_add_{}", trigger.to_ascii_lowercase()),
                1,
                0,
            ));
            assert_eq!(json["subject"], "pm_add", "{code}");
            assert_eq!(json["category"], trigger);
        }
        let event = number_json(&number("zone_event_reject_noted", 1, 0));
        assert_eq!(event["subject"], "zone_event");
        assert_eq!(event["category"], "REJECT_NOTED");
        let revision = number_json(&number("revision_scenario_weakened", 1, 0));
        assert_eq!(revision["subject"], "revision");
        assert_eq!(revision["category"], "SCENARIO_WEAKENED");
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

    /// A paper account's decisions stay in their own group with their own
    /// venue, however the links interleave; a document that does not read
    /// is the link's defect, with no numbers rather than none stamped.
    #[test]
    fn each_account_is_its_own_group_with_its_own_venue() {
        use stock_runtime::tape::StepKind::CapitalDecision;
        let mut unreadable = row("KR-ACCT-1", CapitalDecision, "capital:c-1@1", 1);
        unreadable.item = Err("item_json 을 결정 항목으로 읽지 못함 — x".to_string());
        let rows = vec![
            row("KR-ACCT-1", CapitalDecision, "capital:c-1@3", 3),
            row("KR-PAPER-1", CapitalDecision, "capital:c-1@2", 2),
            unreadable,
        ];
        let venue = |account: &str| {
            if account == "KR-PAPER-1" {
                Venue::stated("PAPER", "SHADOW_CONFIG")
            } else {
                Venue::stated("SHADOW", "ORDERS")
            }
        };
        let evidence = evidence_json(&rows, false, venue);
        let groups = evidence["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0]["account_id"], "KR-ACCT-1");
        assert_eq!(groups[0]["venue_kind"], "SHADOW");
        assert_eq!(groups[0]["links"].as_array().unwrap().len(), 2);
        assert_eq!(groups[1]["account_id"], "KR-PAPER-1");
        assert_eq!(groups[1]["venue_kind"], "KIS_PAPER");
        assert_eq!(groups[1]["execution_mode_source"], "SHADOW_CONFIG");
        let broken = &groups[0]["links"][1];
        assert_eq!(broken["numbers"], Value::Null);
        assert_eq!(broken["defects"].as_array().unwrap().len(), 1);
        assert_eq!(evidence["link_count"], 3);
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
