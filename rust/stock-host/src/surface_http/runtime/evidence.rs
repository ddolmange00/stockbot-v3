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
//!   `spread_unobserved`, `vi_unobserved`, an axis' `<axis>_not_ready`) — is
//!   carried as a `state` of its `subject` (`NOT_READY` · `UNOBSERVED` ·
//!   `ABSENT`), not as a value.
//! * **Facts by id.** A root names the market facts its decision read; the
//!   links under it name none (the path carries the root's). The facts'
//!   values are not in `runtime.sqlite`: the ids are what the runner kept.
//! * **What the runner does not stamp is a gap** ([`gaps`]), never a value
//!   read from somewhere else or inferred from a multiplier.

use serde_json::{Value, json};
use stock_runtime::tape::NumericObservation;

use super::read::{self, TapeRow};
use super::{Venue, at_value, gap};

/// Label suffixes the runner stamps a flag under (value 1, scale 0), and the
/// state each reads as.
const FLAGS: [(&str, &str); 3] = [
    ("_not_ready", "NOT_READY"),
    ("_unobserved", "UNOBSERVED"),
    ("_absent", "ABSENT"),
];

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

/// The subject and state of a flag the runner stamped as a number, if it is
/// one.
fn flag(number: &NumericObservation) -> Option<(&str, &'static str)> {
    if number.raw() != 1 || number.scale() != 0 {
        return None;
    }
    FLAGS.iter().find_map(|(suffix, state)| {
        number
            .label()
            .strip_suffix(suffix)
            .filter(|subject| !subject.is_empty())
            .map(|subject| (subject, *state))
    })
}

fn number_json(number: &NumericObservation) -> Value {
    let (subject, state) = flag(number).unzip();
    json!({
        "label": number.label(),
        "subject": subject,
        "state": state,
        "value": decimal_wide(number.raw(), number.scale()),
        "raw": number.raw().to_string(),
        "scale": number.scale(),
    })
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
    json!({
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
    })
}

/// What the runner decides on but does not stamp on its decision links
/// (`plan.rs` `SizingContext` reads the regime label, the benchmark's realized
/// volatility and the RSI and stamps only the multipliers they give; the
/// trigger reads `SESSION.ACTIVITY` and the VI state and stamps neither):
/// stated, never filled from another source.
pub fn gaps() -> Vec<Value> {
    vec![
        gap(
            "regime_label",
            "레짐 라벨(KOSPI 추세 상승·횡보·하락) — 러너가 결정 링크에 남기지 않음, 그 라벨로 정한 regime_mult 곱수만 남김",
        ),
        gap(
            "realized_vol",
            "벤치마크 실현변동성(연율 %) — 러너가 결정 링크에 남기지 않음, 그 값으로 정한 vol_mult 곱수만 남김",
        ),
        gap(
            "rsi_14",
            "일봉 RSI(14) — 러너가 결정 링크에 남기지 않음, 그 값으로 정한 overheat_mult 곱수만 남김",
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
            "결정이 읽은 시장 기록의 값 — runtime.sqlite 에 없음(러너는 기록 id 만 보관)",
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

#[cfg(test)]
mod tests {
    use stock_runtime::tape::StepItem;

    use super::*;

    fn number(label: &str, raw: i128, scale: u8) -> NumericObservation {
        NumericObservation::new(label, raw, scale).unwrap()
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
        assert_eq!(
            flag(&number("vi_unobserved", 1, 0)),
            Some(("vi", "UNOBSERVED"))
        );
        assert_eq!(flag(&number("adv_absent", 1, 0)), Some(("adv", "ABSENT")));
        assert_eq!(
            flag(&number("vol_mult_not_ready", 1, 0)),
            Some(("vol_mult", "NOT_READY"))
        );
        // A value under a flag-like label stays a value.
        assert_eq!(flag(&number("vi_unobserved", 2, 0)), None);
        assert_eq!(flag(&number("adv_absent", 1, 1)), None);
        // A plain number, and a bare suffix with no subject.
        assert_eq!(flag(&number("final_mult", 1, 0)), None);
        assert_eq!(flag(&number("_absent", 1, 0)), None);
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
