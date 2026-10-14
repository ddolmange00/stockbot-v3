//! Section `market`'s chart tables (layout `chart`, `chart_levels`): the desk's own pattern
//! block on the last completed D1 bar ([`crate::report::bundle::chart`]) — the setups that stand
//! and the scenario each one's playbook draws (display only, never the bot's input), the nearest
//! setup that did not stand, the runner's support bands.

use serde_json::Value;
use stock_analysis::report::contract::{Cause, Grade, Unit};
use stock_domain::market::MarketId;

use super::{b_id, currency};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, Num, cause, row, table};

const A: Grade = Grade::A;

/// Scenario rows the chart table holds at most.
const CHART_SCENARIOS_MAX: usize = 8;

/// A price the pattern block wrote: decimal text (the factory's grid) or a number.
fn pattern_price(value: &Value) -> Option<f64> {
    value
        .as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .or_else(|| value.as_f64())
        .filter(|v| v.is_finite() && *v > 0.0)
}

/// The chart facts (decision a, `bundle::chart`): the desk's own pattern block on the last
/// completed D1 bar — the setups that stand and the scenario each active package's playbook draws
/// on them (entry, stop, structure floor, target: our playbook's rules, grade D, display only), or
/// the nearest setup that did not stand with its lines and its distance in ATR (grade A, computed
/// from the exchange bars), the count of setups whose structure did not form, and the runner's
/// CONFLUENCE band count (the bands stay the runner's).
pub(super) fn fill(b: &mut Builder, s: &Sources) {
    match &s.pattern {
        Ok(pattern) => chart_facts(b, pattern, s.market, s.as_of_ns),
        Err(c) => b.missing("chart", &c.code, c.detail.clone()),
    }
}

/// [`chart`] of one pattern block (`bundle::chart::pattern_facts`) as of `at`.
fn chart_facts(b: &mut Builder, pattern: &Value, market: MarketId, at: i64) {
    let unit = currency(market);
    let decimals = if market == MarketId::Us { 2 } else { 0 };
    let rule = pattern["rule"]
        .as_str()
        .unwrap_or("DESK_PATTERN")
        .to_owned();
    let fact_source = format!("lake D1 완료 봉 · {rule}");
    let judged = pattern["as_of"].as_str().map(str::to_owned);
    if let Some(date) = &judged {
        b.text(
            "CHART-ASOF".into(),
            "chart",
            "판정 봉 날짜 (완료 D1)".into(),
            date,
            Unit::Date,
            A,
            fact_source.clone(),
            None,
            at,
        );
    }
    if let Some(price) = pattern_price(&pattern["last_price"]) {
        b.number(Num {
            id: "CHART-LAST".into(),
            input: "chart",
            label: "판정 가격 (판정 봉 종가)".into(),
            value: price,
            unit,
            decimals,
            grade: A,
            source: fact_source.clone(),
            available_ns: at,
        });
    }
    let mut rows = Vec::new();
    let lines = [
        ("entry", "ENTRY", "진입"),
        ("hard_stop", "STOP", "손절"),
        ("invalidation", "FLOOR", "구조 무효"),
        ("target", "TARGET", "목표"),
    ];
    let scenarios = pattern["scenarios"].as_array().cloned().unwrap_or_default();
    for (i, scenario) in scenarios.iter().take(CHART_SCENARIOS_MAX).enumerate() {
        let field = |key: &str| scenario.get(key).and_then(Value::as_str).unwrap_or("—");
        let mut name = format!(
            "{} · {} · {}",
            field("setup"),
            field("timing"),
            field("playbook")
        );
        if let Some(variant) = scenario.get("variant").and_then(Value::as_str) {
            name.push_str(&format!(" · {variant}"));
        }
        let mut cells = vec![
            b.text(
                format!("CHART-S{i}-SETUP"),
                "chart",
                "판정 봉에서 선 셋업 · 타이밍 · 플레이북".into(),
                &name,
                Unit::Text,
                A,
                fact_source.clone(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "셋업")),
        ];
        let drawn = pattern_price(&scenario["entry"]).is_some();
        let why_none = || match scenario.get("cause") {
            Some(c) => cause(
                c["code"].as_str().unwrap_or("NO_SCENARIO"),
                c["text"].as_str().unwrap_or("시나리오를 그리지 않음"),
            ),
            None => cause("NO_SCENARIO", "시나리오를 그리지 않음"),
        };
        for (key, suffix, label) in lines {
            cells.push(match pattern_price(&scenario[key]) {
                Some(price) => b
                    .number(Num {
                        id: format!("CHART-S{i}-{suffix}"),
                        input: "chart",
                        label: format!("{name} 시나리오 {label} (플레이북 규칙)"),
                        value: price,
                        unit,
                        decimals,
                        grade: Grade::D,
                        source: format!(
                            "데스크 패턴 시나리오 · {rule} (표시 전용, 매매 입력 아님)"
                        ),
                        available_ns: at,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", label)),
                None if drawn => Err(cause("NOT_STATED", format!("시나리오에 {label} 없음"))),
                None => Err(why_none()),
            });
        }
        rows.push(row(&format!("s{i}"), &name, cells));
    }
    let mut notes = vec![format!(
        "판정 = 완료 D1 봉 {} · 시나리오 가격은 우리 플레이북 규칙(등급 D, 표시 전용 — 봇의 매매 입력 아님)",
        judged.as_deref().unwrap_or("—")
    )];
    if scenarios.len() > CHART_SCENARIOS_MAX {
        notes.push(format!(
            "셋업 {}개 중 앞 {CHART_SCENARIOS_MAX}개만 (커널 순서)",
            scenarios.len()
        ));
    }
    let near = &pattern["nearest_setup"];
    if near["code"] == "NEAREST_MISS" {
        let name = format!(
            "{} · {} — {}",
            near["setup"].as_str().unwrap_or("—"),
            near["timing"].as_str().unwrap_or("—"),
            near["text"].as_str().unwrap_or("판정 가드에 걸림")
        );
        let mut cells = vec![
            b.text(
                "CHART-NEAR-SETUP".into(),
                "chart",
                "가장 가까운 셋업 (서지 않음) · 걸린 조건".into(),
                &name,
                Unit::Text,
                A,
                fact_source.clone(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "가장 가까운 셋업")),
        ];
        for (key, suffix, label) in &lines[..3] {
            cells.push(match pattern_price(&near[*key]) {
                Some(price) => b
                    .number(Num {
                        id: format!("CHART-NEAR-{suffix}"),
                        input: "chart",
                        label: format!("가장 가까운 셋업의 {label} 선"),
                        value: price,
                        unit,
                        decimals,
                        grade: A,
                        source: fact_source.clone(),
                        available_ns: at,
                    })
                    .ok_or_else(|| cause("NOT_COMPUTABLE", *label)),
                None => Err(cause("NOT_STATED", format!("{label} 선 없음"))),
            });
        }
        cells.push(Err(cause(
            "NOT_STANDING",
            "셋업이 서지 않아 시나리오·목표 없음",
        )));
        rows.push(row("nearest", "가장 가까운 셋업 (서지 않음)", cells));
        if let Some(distance) = near["distance_atr"].as_f64() {
            b.number(Num {
                id: "CHART-NEAR-DIST".into(),
                input: "chart",
                label: "가장 가까운 셋업의 진입선까지 거리 (ATR14 배수, 음수 = 진입선 아래)".into(),
                value: distance,
                unit: Unit::Multiple,
                decimals: 2,
                grade: A,
                source: fact_source.clone(),
                available_ns: at,
            });
        }
    } else if let Some(text) = near["text"].as_str() {
        notes.push(format!(
            "{}: {text}",
            near["code"].as_str().unwrap_or("NEAREST")
        ));
    }
    if let Some(absent) = pattern["absent_setups"]
        .as_array()
        .filter(|a| !a.is_empty())
    {
        b.number(Num {
            id: "CHART-ABSENT".into(),
            input: "chart",
            label: "판정 봉까지 구조가 서지 않은 셋업 수".into(),
            value: absent.len() as f64,
            unit: Unit::Count,
            decimals: 0,
            grade: A,
            source: fact_source.clone(),
            available_ns: at,
        });
    }
    let levels = &pattern["levels"];
    let levels_absent = cause(
        levels["cause"]
            .as_str()
            .unwrap_or("LEVEL_FACT_NOT_PUBLISHED"),
        "러너 CONFLUENCE 띠 없음 (시나리오 띠 규칙은 셋업의 X 로 대체)",
    );
    match (levels["input"].as_str(), levels["bands"].as_f64()) {
        (Some("RUNNER_CONFLUENCE"), Some(bands)) => {
            b.number(Num {
                id: "CHART-BANDS".into(),
                input: "chart",
                label: "지지 CONFLUENCE 띠 수 (러너 구조 사실)".into(),
                value: bands,
                unit: Unit::Count,
                decimals: 0,
                grade: A,
                source: "러너 STRUCTURE.CONFLUENCE (HEALTHY)".into(),
                available_ns: at,
            });
            let nearest = &levels["nearest_support"];
            for (edge, suffix, label) in [("hi", "HI", "상단"), ("lo", "LO", "하단")] {
                if let Some(price) = pattern_price(&nearest[edge]) {
                    b.number(Num {
                        id: format!("CHART-SUPPORT-{suffix}"),
                        input: "chart",
                        label: format!("가까운 지지 띠 {label} (러너 구조 사실)"),
                        value: price,
                        unit,
                        decimals,
                        grade: A,
                        source: "러너 STRUCTURE.CONFLUENCE (HEALTHY)".into(),
                        available_ns: at,
                    });
                }
            }
        }
        _ => notes.push(format!(
            "CONFLUENCE 띠 없음 — {} (시나리오 띠 규칙은 셋업의 X 로 대체)",
            levels["cause"]
                .as_str()
                .unwrap_or("데스크 패턴 블록의 levels 에 input·cause 가 둘 다 없음")
        )),
    }
    for c in pattern["causes"].as_array().into_iter().flatten() {
        notes.push(format!(
            "{}: {}",
            c["code"].as_str().unwrap_or("CAUSE"),
            c["text"].as_str().unwrap_or("")
        ));
    }
    // No setup stood and none came near: the verdict itself is the row (an empty table is
    // dropped, and its note with it).
    if rows.is_empty() {
        let verdict: Vec<String> = pattern["causes"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(near))
            .filter_map(|c| {
                let code = c["code"].as_str()?;
                Some(format!("{code} — {}", c["text"].as_str().unwrap_or("")))
            })
            .collect();
        let verdict = if verdict.is_empty() {
            "판정 결과 없음".to_owned()
        } else {
            verdict.join(" · ")
        };
        let mut cells = vec![
            b.text(
                "CHART-VERDICT".into(),
                "chart",
                "판정 봉의 셋업 판정".into(),
                &verdict,
                Unit::Text,
                A,
                fact_source.clone(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "셋업 판정")),
        ];
        cells.extend((0..4).map(|_| Err(cause("NO_SETUP", "선 셋업이 없어 시나리오 없음"))));
        rows.push(row("verdict", "셋업 판정", cells));
    }
    b.ok("chart");
    b.table(table(
        "chart",
        "market",
        "차트 패턴 (데스크 DESK_PATTERN)",
        &["chart"],
        vec![
            ("setup".into(), "셋업 · 타이밍 · 플레이북".into()),
            ("entry".into(), "진입".into()),
            ("hard_stop".into(), "손절".into()),
            ("invalidation".into(), "구조 무효".into()),
            ("target".into(), "목표".into()),
        ],
        rows,
        Some(notes.join(" · ")),
    ));
    // The levels: the judged bar, its price, the runner's support bands, the nearest miss.
    let support_absent = if levels["input"] == "RUNNER_CONFLUENCE" {
        cause("NO_SUPPORT_BAND", "러너 CONFLUENCE 사실에 지지 띠가 없음")
    } else {
        levels_absent.clone()
    };
    let fact = |b: &Builder, id: &str, why: Cause| b_id(b, id, why);
    let not_stated = |what: &str| cause("NOT_STATED", format!("데스크 패턴 블록에 {what} 없음"));
    let levels_rows = vec![
        row(
            "judged_on",
            "판정 봉",
            vec![fact(b, "CHART-ASOF", not_stated("판정 봉 날짜"))],
        ),
        row(
            "last_close",
            "판정 가격",
            vec![fact(b, "CHART-LAST", not_stated("판정 가격"))],
        ),
        row(
            "support_bands",
            "지지 띠 수 (러너 CONFLUENCE)",
            vec![fact(b, "CHART-BANDS", levels_absent)],
        ),
        row(
            "support_hi",
            "가까운 지지 띠 상단",
            vec![fact(b, "CHART-SUPPORT-HI", support_absent.clone())],
        ),
        row(
            "support_lo",
            "가까운 지지 띠 하단",
            vec![fact(b, "CHART-SUPPORT-LO", support_absent)],
        ),
        row(
            "nearest_distance",
            "가장 가까운 셋업 진입선까지 (ATR 배)",
            vec![fact(
                b,
                "CHART-NEAR-DIST",
                cause("NO_NEAREST_MISS", "서지 않은 가장 가까운 셋업이 없음"),
            )],
        ),
        row(
            "absent_setups",
            "구조가 서지 않은 셋업 수",
            vec![fact(
                b,
                "CHART-ABSENT",
                cause("NOT_APPLICABLE", "판정 봉에 선 셋업이 있어 목록 없음"),
            )],
        ),
    ];
    b.table(table(
        "chart_levels",
        "market",
        "차트 레벨",
        &["chart"],
        vec![("value".into(), "값".into())],
        levels_rows,
        None,
    ));
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use stock_analysis::report::contract::{Cell, EvidenceValue};

    use super::*;

    fn blank_code(cell: &Cell) -> &str {
        match cell {
            Cell::Blank { blank } => &blank.code,
            Cell::Evidence { evidence_id } => panic!("an evidence cell {evidence_id}"),
        }
    }

    #[test]
    fn the_pattern_block_becomes_evidence_graded_by_what_it_is() {
        let at = 10_000_000_000;
        let mut b = Builder::new("KR", "005930", at);
        let pattern = json!({
            "rule": "desk-pattern.v1", "as_of": "2026-10-13", "last_price": "71300",
            "levels": {"input": "RUNNER_CONFLUENCE", "bands": 3},
            "causes": [],
            "scenarios": [
                {"setup": "A2", "timing": "T2", "playbook": "PB-BRK", "variant": "BREAKOUT",
                 "entry": "72400", "hard_stop": "69800", "invalidation": "70100", "target": null},
                {"setup": "C3", "timing": "T4", "playbook": "PB-PULL",
                 "cause": {"code": "NO_V2_PACKAGE_FOR_PAIR", "number": 1, "text": "없음"}}
            ]
        });
        chart_facts(&mut b, &pattern, MarketId::Kr, at);
        let bundle = b.finish().unwrap();
        let ev = |id: &str| {
            bundle
                .evidence
                .iter()
                .find(|e| e.id == id)
                .unwrap_or_else(|| panic!("{id}"))
        };
        assert_eq!(ev("CHART-LAST").display, "71,300원");
        assert_eq!(ev("CHART-LAST").grade, Grade::A);
        assert_eq!(ev("CHART-ASOF").unit, Unit::Date);
        // The setup that stood is a fact; the scenario's lines are our playbook's (grade D).
        assert_eq!(ev("CHART-S0-SETUP").grade, Grade::A);
        assert_eq!(ev("CHART-S0-ENTRY").grade, Grade::D);
        assert_eq!(ev("CHART-S0-ENTRY").display, "72,400원");
        assert_eq!(ev("CHART-BANDS").value, EvidenceValue::Number(3.0));
        let table = bundle.tables.iter().find(|t| t.id == "chart").unwrap();
        assert_eq!(table.rows.len(), 2);
        // The drawn scenario without a target says so; the pair without one says why.
        assert_eq!(blank_code(&table.rows[0].cells[4]), "NOT_STATED");
        assert_eq!(
            blank_code(&table.rows[1].cells[1]),
            "NO_V2_PACKAGE_FOR_PAIR"
        );
        assert!(
            bundle
                .inputs
                .iter()
                .any(|i| i.id == "chart" && i.status == "OK")
        );
    }

    #[test]
    fn no_setup_is_the_verdict_row_and_the_nearest_miss_its_distance() {
        let at = 10_000_000_000;
        let mut b = Builder::new("US", "AAPL", at);
        let pattern = json!({
            "rule": "desk-pattern.v1", "as_of": "2026-10-13", "last_price": "231.50",
            "levels": {"input": "ABSENT", "cause": "LEVEL_FACT_NOT_PUBLISHED"},
            "causes": [{"code": "NO_SETUP_MATCH", "number": 30, "text": "맞는 셋업 쌍 없음"}],
            "scenarios": [],
            "nearest_setup": {"code": "NEAREST_MISS", "setup": "A2", "timing": "T2",
                              "text": "돌파선을 추격 상한 넘게 지나감", "distance_atr": -0.42,
                              "entry": 228.1, "invalidation": 221.0, "hard_stop": 219.5},
            "absent_setups": [{"setup": "B1", "cause": "NO_BASE", "detail": ""}]
        });
        chart_facts(&mut b, &pattern, MarketId::Us, at);
        let bundle = b.finish().unwrap();
        let ev = |id: &str| {
            bundle
                .evidence
                .iter()
                .find(|e| e.id == id)
                .map(|e| e.display.clone())
        };
        assert_eq!(ev("CHART-NEAR-DIST").as_deref(), Some("-0.42배"));
        assert!(ev("CHART-NEAR-ENTRY").is_some());
        assert!(ev("CHART-ABSENT").is_some());
        assert!(ev("CHART-BANDS").is_none());
        let table = bundle.tables.iter().find(|t| t.id == "chart").unwrap();
        assert_eq!(table.rows[0].id, "nearest");
        assert!(
            table
                .note
                .as_deref()
                .unwrap()
                .contains("LEVEL_FACT_NOT_PUBLISHED")
        );

        // Nothing stood or came near: the verdict row keeps the table.
        let mut b = Builder::new("KR", "000001", at);
        let pattern = json!({
            "rule": "desk-pattern.v1", "as_of": "2026-10-13", "last_price": "5000",
            "levels": {"input": "ABSENT", "cause": "LEVEL_FACT_NOT_PUBLISHED"},
            "causes": [{"code": "NO_SETUP_MATCH", "number": 30, "text": "맞는 셋업 쌍 없음"}],
            "scenarios": [],
            "nearest_setup": {"code": "NO_STRUCTURE", "text": "어느 쌍의 구조도 서지 않음"}
        });
        chart_facts(&mut b, &pattern, MarketId::Kr, at);
        let bundle = b.finish().unwrap();
        let table = bundle.tables.iter().find(|t| t.id == "chart").unwrap();
        assert_eq!(table.rows[0].id, "verdict");
        let verdict = bundle
            .evidence
            .iter()
            .find(|e| e.id == "CHART-VERDICT")
            .unwrap();
        assert!(
            verdict.display.contains("NO_SETUP_MATCH"),
            "{}",
            verdict.display
        );
        assert!(
            verdict.display.contains("NO_STRUCTURE"),
            "{}",
            verdict.display
        );
    }
}
