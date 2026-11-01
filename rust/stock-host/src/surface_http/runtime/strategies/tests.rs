//! `ui.strategies.v1` over the packages the runner runs today (2026-11-01: revision 8 — 13 members
//! and 13 versions held `NO_NEW`), compiled from `strategies/packages/` and loaded as the runner
//! loads them (`lower` → `load_spkg`), with portfolio rows of the shape `ui.runtime_portfolio.v1`
//! carries.
//!
//! The rule words follow the code, not the package comments — the cases where they part (the
//! acceleration re-price no caller runs, the breakout that rests inside its base, the event
//! packages without a score card, the reversal and momentum variants without the weekly bound, the
//! momentum stop on the three-minute ATR) are each held here.
//!
//! Golden: `tests/fixtures/runtime/golden/strategies_kr.json` (`{data, files}` — the desk's vitest
//! and FIXTURE mode wrap it in the envelope). `STOCK_HOST_UPDATE_GOLDEN=1` rewrites it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Value, json};
use stock_strategy::ir::RuntimeState;
use stock_strategy::registry::store::{ActiveMember, ActiveSet};

use super::*;

/// The members of revision 8 (`stockctl packages list`, 2026-11-01).
const MEMBERS: [(&str, &str); 13] = [
    ("HUMAN_MANUAL", "1.0.0"),
    ("S03S_SWING_PULLBACK_BUY", "1.9.0"),
    ("S04_SWING_BREAKOUT", "1.14.0"),
    ("S04_SWING_RETEST", "1.8.0"),
    ("S06_SWING_TREND_FOLLOW", "1.9.0"),
    ("S07_EVENT_GAP_FILL", "1.5.0"),
    ("S08_EVENT_CONTINUATION", "1.5.0"),
    ("S09_VALUE_PULLBACK_BUY", "1.9.0"),
    ("S10_WYCKOFF_SPRING", "1.8.0"),
    ("S11_INTRADAY_MOMENTUM", "1.6.0"),
    ("S12_STRUCTURE_PULLBACK", "1.6.0"),
    ("S13_EARLY_UPTREND", "1.6.0"),
    ("S14_ADVERSE_ABSORB", "1.5.0"),
];

/// The versions revision 8 holds `NO_NEW` beside them.
const HELD: [(&str, &str); 13] = [
    ("S03S_SWING_PULLBACK_BUY", "1.5.0"),
    ("S03S_SWING_PULLBACK_BUY", "1.6.0"),
    ("S03S_SWING_PULLBACK_BUY", "1.7.0"),
    ("S04_SWING_BREAKOUT", "1.8.0"),
    ("S04_SWING_BREAKOUT", "1.9.0"),
    ("S04_SWING_BREAKOUT", "1.10.0"),
    ("S04_SWING_BREAKOUT", "1.11.0"),
    ("S04_SWING_RETEST", "1.4.0"),
    ("S04_SWING_RETEST", "1.5.0"),
    ("S06_SWING_TREND_FOLLOW", "1.5.0"),
    ("S09_VALUE_PULLBACK_BUY", "1.5.0"),
    ("S09_VALUE_PULLBACK_BUY", "1.6.0"),
    ("S12_STRUCTURE_PULLBACK", "1.4.0"),
];

fn source(id: &str, version: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages")
        .join(id)
        .join(version)
        .join("strategy.toml");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// `id@version` loaded as the runner loads a stored package: compiled, lowered to its artifact,
/// verified back from the bytes.
fn member(id: &str, version: &str, state: RuntimeState) -> ActiveMember {
    let ctx = crate::packages::context(0).expect("context");
    let compiled = stock_strategy::compile(&source(id, version), &ctx)
        .unwrap_or_else(|e| panic!("{id}@{version} compiles: {e}"));
    let artifacts = stock_strategy::lower(&compiled).expect("lower");
    let verified = stock_strategy::load_spkg(&artifacts.spkg_pb, &ctx).expect("load_spkg");
    ActiveMember {
        package_id: compiled.manifest.package_id.clone(),
        runtime_state: state,
        verified,
    }
}

fn deployed() -> ActiveSet {
    let members: BTreeMap<String, ActiveMember> = MEMBERS
        .iter()
        .map(|(id, v)| ((*id).to_owned(), member(id, v, RuntimeState::Active)))
        .collect();
    let held: BTreeMap<String, ActiveMember> = HELD
        .iter()
        .map(|(id, v)| {
            let m = member(id, v, RuntimeState::NoNew);
            (m.package_id.clone(), m)
        })
        .collect();
    ActiveSet {
        revision: 8,
        members,
        held,
    }
}

fn ir(id: &str, version: &str) -> stock_strategy::ir::NormalizedStrategyIr {
    member(id, version, RuntimeState::Active)
        .verified
        .compiled
        .frozen
        .ir
}

fn texts(id: &str, version: &str, held: bool) -> BTreeMap<String, String> {
    let rows = rules(&ir(id, version), &EntryGrades::default(), held);
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_owned(),
                r["text"]
                    .as_str()
                    .unwrap_or_else(|| {
                        panic!("{id}@{version} {} blank: {}", r["id"], r["blank_reason"])
                    })
                    .to_owned(),
            )
        })
        .collect()
}

#[test]
fn numbers_are_said_at_their_unit() {
    assert_eq!(rules::unit(1_500_000), "1.5");
    assert_eq!(rules::unit(250_000), "0.25");
    assert_eq!(rules::unit(3_000_000), "3");
    assert_eq!(rules::percent_of_bps(50), "0.5");
    assert_eq!(rules::percent_of_bps(30), "0.3");
    assert_eq!(rules::percent_of_bps(300), "3");
    assert_eq!(rules::percent_of_ppm(200_000), "20");
    assert_eq!(rules::percent_of_ppm(300_000), "30");
}

#[test]
fn every_deployed_version_says_every_rule() {
    for (id, version) in MEMBERS {
        let said = texts(id, version, false);
        assert_eq!(said.len(), RULE_IDS.len(), "{id}@{version}");
        let word = rules::entry_word(&ir(id, version));
        assert!(word.is_ok(), "{id}@{version} entry word: {word:?}");
        assert!(name_of(id).is_some(), "{id} has a name");
    }
    for (id, version) in HELD {
        let said = texts(id, version, true);
        assert_eq!(said.len(), RULE_IDS.len(), "{id}@{version}");
    }
}

#[test]
fn the_words_follow_the_code_not_the_package_comments() {
    // The acceleration re-price (`[entry] accel_*`) has no caller: no word of it.
    let s03 = texts("S03S_SWING_PULLBACK_BUY", "1.9.0", false);
    assert!(
        !s03["ENTRY"].contains("가속") && !s03["ENTRY"].contains("정정"),
        "{}",
        s03["ENTRY"]
    );
    assert!(s03["ENTRY"].contains("장 시작 전에"), "{}", s03["ENTRY"]);
    assert!(s03["ENTRY"].contains("1R 안"), "{}", s03["ENTRY"]);
    assert!(s03["STOP"].contains("일봉 ATR 1배 아래"), "{}", s03["STOP"]);
    assert!(s03["STOP"].contains("0.5%"), "{}", s03["STOP"]);
    // The profile pairs' 30 % beside the package's 20 %, and the weekly bound.
    assert!(s03["STOP"].contains("20–30%"), "{}", s03["STOP"]);
    assert!(s03["STOP"].contains("주봉 ATR 1.5배"), "{}", s03["STOP"]);
    assert!(s03["MANAGE"].contains("1/3"), "{}", s03["MANAGE"]);
    assert!(s03["MANAGE"].contains("최대 3번"), "{}", s03["MANAGE"]);
    assert!(s03["ADMIT"].contains("종목 등급 S·A"), "{}", s03["ADMIT"]);
    assert!(
        s03["ADMIT"].contains("AI 최종 후보(AI 판정이 없으면 규칙대로)만 받는다"),
        "{}",
        s03["ADMIT"]
    );

    // A breakout rests inside its base (2026-10-28), not a print at the pivot.
    let brk = ir("S04_SWING_BREAKOUT", "1.14.0");
    assert_eq!(rules::entry_word(&brk).unwrap(), "돌파 직전 지정가");
    let s04 = texts("S04_SWING_BREAKOUT", "1.14.0", false);
    assert!(s04["ENTRY"].contains("피벗 − 1 ATR"), "{}", s04["ENTRY"]);

    // A reversal is not under the weekly bound; its X is the setup's own.
    let s10 = texts("S10_WYCKOFF_SPRING", "1.8.0", false);
    assert!(!s10["STOP"].contains("주봉"), "{}", s10["STOP"]);
    assert!(
        s10["STOP"].contains("셋업 자신의 무효선"),
        "{}",
        s10["STOP"]
    );
    assert_eq!(
        rules::entry_word(&ir("S10_WYCKOFF_SPRING", "1.8.0")).unwrap(),
        "지정가 걸어두기"
    );

    // Momentum: the three-minute ATR, the VWAP buffer, the chase cap, the session-low raise.
    let s11 = texts("S11_INTRADAY_MOMENTUM", "1.6.0", false);
    assert!(
        s11["STOP"].contains("3분봉 ATR 1배 아래"),
        "{}",
        s11["STOP"]
    );
    assert!(s11["STOP"].contains("VWAP − 0.3%"), "{}", s11["STOP"]);
    assert!(!s11["STOP"].contains("주봉"), "{}", s11["STOP"]);
    assert!(s11["ENTRY"].contains("진입선 + 3%"), "{}", s11["ENTRY"]);
    assert!(s11["MANAGE"].contains("구조 저점"), "{}", s11["MANAGE"]);
    assert!(s11["FIND"].contains("KRX 순위"), "{}", s11["FIND"]);

    // The event packages: no score card, so no card-grade or AI gate; the V1 timing kernels.
    let s07 = texts("S07_EVENT_GAP_FILL", "1.5.0", false);
    assert!(
        s07["ADMIT"].contains("카드 등급 · AI 관문은 지나지 않는다"),
        "{}",
        s07["ADMIT"]
    );
    assert!(s07["ENTRY"].contains("첫 정규 세션"), "{}", s07["ENTRY"]);
    assert!(s07["ENTRY"].contains("진입선 + 1.5%"), "{}", s07["ENTRY"]);
    // The V2 tranche pin stages an event entry too (only momentum enters once).
    assert!(s07["ENTRY"].contains("두 몫"), "{}", s07["ENTRY"]);
    assert!(!s11["ENTRY"].contains("두 몫"), "{}", s11["ENTRY"]);
    assert!(!s07["STOP"].contains("주봉"), "{}", s07["STOP"]);
    let s08 = rules::entry_word(&ir("S08_EVENT_CONTINUATION", "1.5.0")).unwrap();
    assert_eq!(s08, "진입선 근처 지정가 · 개장 범위 돌파");

    // The adverse-absorb pair is always a day lot.
    let s14 = texts("S14_ADVERSE_ABSORB", "1.5.0", false);
    assert!(
        s14["MANAGE"].starts_with("단타로 관리한다"),
        "{}",
        s14["MANAGE"]
    );
    assert!(!s14["MANAGE"].contains("번 더 사고"), "{}", s14["MANAGE"]);

    // The person's package finds and enters nothing.
    let human = texts("HUMAN_MANUAL", "1.0.0", false);
    assert!(
        human["FIND"].starts_with("러너가 찾지 않는다"),
        "{}",
        human["FIND"]
    );
    assert!(
        human["ADMIT"].contains("사람이 낸 주문만"),
        "{}",
        human["ADMIT"]
    );

    // A held version on the V1 tranche pin (S04 1.8.0) has no pullback-low pyramid, and a held
    // version's X · H are the ones fixed at its lots' entry.
    let old = texts("S04_SWING_BREAKOUT", "1.8.0", true);
    assert!(!old["MANAGE"].contains("번 더 사고"), "{}", old["MANAGE"]);
    assert!(
        old["STOP"].starts_with("이 판 로트의 무효선 X 와 손절선 H 는 진입 때"),
        "{}",
        old["STOP"]
    );
    assert!(
        old["STOP"].contains("일봉 ATR 0.5배 아래"),
        "{}",
        old["STOP"]
    );
    assert!(
        old["FIND"].starts_with("새 후보를 찾지 않는다"),
        "{}",
        old["FIND"]
    );
}

/// A holding row of `ui.runtime_portfolio.v1`'s shape — the fields this answer reads.
#[allow(clippy::too_many_arguments)]
fn holding(
    position: &str,
    strategy: &str,
    version: &str,
    symbol: &str,
    name: &str,
    qty: i64,
    avg: &str,
    pnl: Option<(&str, &str)>,
    lots_of_symbol: i64,
) -> Value {
    let held = qty > 0;
    let mut row = json!({
        "position_id": position,
        "instrument_id": format!("KR:{symbol}"),
        "symbol": symbol,
        "name": name,
        "strategy": strategy,
        "package_version": version,
        "held": held,
        "qty": qty.to_string(),
        "avg_price": avg,
        "broker": if held { json!({"qty": qty, "avg_price": avg, "lots_of_symbol": lots_of_symbol, "external_qty": null}) } else { Value::Null },
    });
    if let Value::Object(map) = &mut row {
        match pnl {
            Some((amount, pct)) => {
                map.insert(
                    "pnl_row".into(),
                    json!({"instrument_id": format!("KR:{symbol}"), "symbol": symbol, "unrealized": amount, "unrealized_pct": pct}),
                );
            }
            None => {
                map.insert("pnl_row".into(), Value::Null);
                map.insert(
                    "pnl_row_blank_reason".into(),
                    if held {
                        blank::not_applicable(
                            "같은 종목의 첫 보유 줄에 종목 합으로 실음(증권사는 종목당 한 행)",
                        )
                    } else {
                        blank::not_applicable("체결 전 — 보유가 아님")
                    },
                );
            }
        }
    }
    row
}

/// KR lots: a member version's and a held version's of one strategy, a symbol held by two
/// versions of another, a person's lot, a lot not filled yet.
fn holdings_kr() -> Vec<Value> {
    vec![
        holding(
            "P1",
            "S03S_SWING_PULLBACK_BUY",
            "1.6.0",
            "008930",
            "한미사이언스",
            37,
            "41080",
            Some(("429200", "6.00")),
            1,
        ),
        holding(
            "P2",
            "S03S_SWING_PULLBACK_BUY",
            "1.5.0",
            "138040",
            "메리츠금융지주",
            54,
            "126300",
            Some(("372600", "5.46")),
            1,
        ),
        holding(
            "P3",
            "S12_STRUCTURE_PULLBACK",
            "1.6.0",
            "096530",
            "씨젠",
            223,
            "33301",
            Some(("-11200", "-0.15")),
            2,
        ),
        holding(
            "P4",
            "S12_STRUCTURE_PULLBACK",
            "1.4.0",
            "096530",
            "씨젠",
            111,
            "30700",
            None,
            2,
        ),
        holding(
            "P5",
            "HUMAN_MANUAL",
            "1.0.0",
            "068270",
            "셀트리온",
            38,
            "197519",
            Some(("-224900", "-3.00")),
            1,
        ),
        holding(
            "P6",
            "S09_VALUE_PULLBACK_BUY",
            "1.9.0",
            "096770",
            "SK이노베이션",
            0,
            "129165",
            None,
            1,
        ),
    ]
}

fn by_key<'a>(rows: &'a Value, key: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == key)
        .unwrap_or_else(|| panic!("{key} row"))
}

#[test]
fn the_rows_group_the_portfolio_lots_and_sum_what_can_be_split() {
    let set = deployed();
    let rows = holdings_kr();
    let data = answer("KR", Ok(&set), (&EntryGrades::default(), None), Ok(&rows));
    let strategies = &data["strategies"];
    assert_eq!(strategies.as_array().unwrap().len(), MEMBERS.len());
    // New entry first; the person's package manages only, last.
    let statuses: Vec<&str> = strategies
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses.last(), Some(&"MANAGE_ONLY"));
    assert_eq!(statuses.iter().filter(|s| **s == "NEW_ENTRY").count(), 12);
    let human = by_key(strategies, "HUMAN_MANUAL@1.0.0");
    assert_eq!(human["status"], "MANAGE_ONLY");
    assert_eq!(human["lots"], 1);
    assert_eq!(human["unrealized"], "-224900");

    // A strategy's row holds every version's lots: 1.6.0's and 1.5.0's.
    let s03 = by_key(strategies, "S03S_SWING_PULLBACK_BUY@1.9.0");
    assert_eq!(s03["name"], "스윙 눌림 매수");
    assert_eq!(s03["lots"], 2);
    assert_eq!(s03["unrealized"], "801800");
    assert_eq!(s03["holdings"][0]["source"], "BROKER");

    // One symbol, two versions of one strategy: the strategy's row sums the broker's one row; the
    // held version's row cannot take it alone.
    let s12 = by_key(strategies, "S12_STRUCTURE_PULLBACK@1.6.0");
    assert_eq!(s12["lots"], 2);
    assert_eq!(s12["unrealized"], "-11200");
    assert_eq!(
        s12["holdings"][0]["source"], "RUNNER",
        "two lots of one symbol"
    );
    let held = &data["held"];
    assert_eq!(held.as_array().unwrap().len(), HELD.len());
    let s12_old = by_key(held, "S12_STRUCTURE_PULLBACK@1.4.0");
    assert_eq!(s12_old["status"], "MANAGE_ONLY");
    assert_eq!(s12_old["lots"], 1);
    assert!(s12_old["unrealized"].is_null());
    assert!(s12_old["unrealized_blank_reason"].is_object());

    // A lot not filled yet is counted apart and carries no P&L.
    let s09 = by_key(strategies, "S09_VALUE_PULLBACK_BUY@1.9.0");
    assert_eq!(
        (s09["lots"].as_u64(), s09["waiting"].as_u64()),
        (Some(0), Some(1))
    );
    assert!(s09["unrealized"].is_null());

    // A held version's own lots only; newest version first within a strategy.
    let s03_keys: Vec<&str> = held
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["strategy_id"] == "S03S_SWING_PULLBACK_BUY")
        .map(|h| h["version"].as_str().unwrap())
        .collect();
    assert_eq!(s03_keys, ["1.7.0", "1.6.0", "1.5.0"]);
    assert_eq!(by_key(held, "S03S_SWING_PULLBACK_BUY@1.6.0")["lots"], 1);
    assert_eq!(by_key(held, "S03S_SWING_PULLBACK_BUY@1.7.0")["lots"], 0);
    assert!(data["outside"].as_array().unwrap().is_empty());
    let unreasoned = blank::reasonless_nulls(&data);
    assert!(
        unreasoned.is_empty(),
        "null without a reason at {unreasoned:?}"
    );
}

#[test]
fn us_amounts_sum_at_their_scale_and_a_set_that_does_not_read_is_said() {
    let set = deployed();
    let mut a = holding(
        "U1",
        "S04_SWING_BREAKOUT",
        "1.8.0",
        "IBM",
        "IBM",
        15,
        "251.0900",
        Some(("100.80000000", "2.68")),
        1,
    );
    let mut b = holding(
        "U2",
        "S04_SWING_BREAKOUT",
        "1.10.0",
        "TALO",
        "탈로스 에너지",
        181,
        "18.5900",
        Some(("-65.16000000", "-1.94")),
        1,
    );
    a["instrument_id"] = json!("US:IBM");
    b["instrument_id"] = json!("US:TALO");
    let rows = vec![a, b];
    let data = answer("US", Ok(&set), (&EntryGrades::default(), None), Ok(&rows));
    let s04 = by_key(&data["strategies"], "S04_SWING_BREAKOUT@1.14.0");
    assert_eq!(s04["unrealized"], "35.64000000");
    assert_eq!(s04["lots"], 2);

    let none = answer(
        "KR",
        Err("러너에 활성화된 패키지 없음(활성 포인터 없음)".into()),
        (&EntryGrades::default(), None),
        Ok(&[]),
    );
    assert!(none["strategies"].as_array().unwrap().is_empty());
    assert!(
        none["set_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("활성 포인터")
    );
    assert!(blank::reasonless_nulls(&none).is_empty());

    // The portfolio answer not read: the rows stand, their lots blank with why.
    let unread = answer(
        "KR",
        Ok(&set),
        (&EntryGrades::default(), None),
        Err(json!("계좌 장부를 읽지 못함")),
    );
    assert_eq!(unread["lots_blank_reason"], "계좌 장부를 읽지 못함");
    assert!(blank::reasonless_nulls(&unread).is_empty());
}

#[test]
fn golden_strategies_kr() {
    let set = deployed();
    let rows = holdings_kr();
    let mut data = answer("KR", Ok(&set), (&EntryGrades::default(), None), Ok(&rows));
    // The content addresses move with the compiler version; the golden keeps the shape.
    for list in ["strategies", "held"] {
        for row in data[list].as_array_mut().unwrap() {
            row["package_id"] = json!("<package_id>");
        }
    }
    let unreasoned = blank::reasonless_nulls(&data);
    assert!(
        unreasoned.is_empty(),
        "null without a reason at {unreasoned:?}"
    );
    let doc = json!({"data": data, "files": []});
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime/golden/strategies_kr.json");
    let text = format!("{}\n", serde_json::to_string_pretty(&doc).unwrap());
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let held = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "golden {} missing — run with STOCK_HOST_UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert_eq!(
        held.replace("\r\n", "\n"),
        text,
        "golden strategies_kr differs — rerun with STOCK_HOST_UPDATE_GOLDEN=1 and review"
    );
}
