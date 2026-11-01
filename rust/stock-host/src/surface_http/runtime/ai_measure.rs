//! `ui.ai_measure.v1` — `GET /api/v1/ai/measure?market=KR|US` (`plan/DESK-1101.md` §4-9 · §5-6,
//! `plan/impl/DESK-1101-RUN.md` P1-9 · P2-6): what the AI final selection's verdicts were worth —
//! per horizon (3 · 5 · 10 sessions including the session), the final candidates beside the watched
//! and the rejected stock-grade S/A names (excess over the benchmark from the session's open, stop
//! rate, MFE), and the counterfactual of the AI's checked scenario picks against the scenario's own
//! coordinates. Read on request, read-only, from the analysis lake (`ai_selection_outcome.v1`, the
//! producer `stock-analysis ai-measure`).
//!
//! Nothing is measured or judged here: the rows are the producer's, the numbers its
//! [`ai_measure::summarize`] (the function its own log uses), the sample states (`SMALL` under
//! [`ai_measure::SMALL_SAMPLE_N`] observations or [`ai_measure::SMALL_SAMPLE_SESSIONS`] sessions)
//! its. The returns are before costs (`returns_basis`), the measurement round trip beside them
//! (`cost_mean`). Every blank says why (AGENTS §3): the producer never ran, the lake does not read,
//! no verdict file yet, a window not over, no benchmark bar, no entry touched.
//!
//! | status | when |
//! |---|---|
//! | `READY` | the run measured at least one verdict |
//! | `NO_VERDICTS` | the run found no verdict to measure (no file, or none in force at an open) |
//! | `NOT_RUN` | no committed run for the market |
//! | `UNREADABLE` | the partition does not read |

use std::path::Path;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};
use stock_analysis::ai_measure::{self, Head, StoredRun};
use stock_lake::analysis_schema::AI_SELECTION_OUTCOME_DATASET;

use super::{Answer, SOURCE_KIND, at_ns, check_market};
use crate::legacy_import::SourceStatus;
use crate::surface_http::analysis::{last, read_model};
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::server::AppState;

/// `ui.ai_measure.v1`.
pub const AI_MEASURE: &str = "ui.ai_measure.v1";

/// How the returns are stated: open → close, before costs (the round trip beside them).
pub const RETURNS_BASIS: &str = "GROSS_BEFORE_COSTS";

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn route(State(state): State<AppState>, query: QueryPairs, headers: HeaderMap) -> Response {
    read_model(
        state,
        query,
        headers,
        SOURCE_KIND,
        AI_MEASURE,
        |store, pairs, now_us| read(store.repo_root(), last(pairs, "market"), now_us),
    )
    .await
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/ai/measure", get(route))
}

fn lake_path(market: &str) -> String {
    format!(
        "data/{}/{AI_SELECTION_OUTCOME_DATASET}/market={market}",
        stock_analysis::ANALYSIS_LAKE
    )
}

fn source(market: &str, status: SourceStatus, why: Option<String>) -> Vec<SourceFile> {
    vec![SourceFile {
        name: "ai_selection_outcome",
        path: lake_path(market),
        mtime: None,
        status,
        blank_reason: why,
    }]
}

/// `ui.ai_measure.v1` of `market` (module doc); `root` = the repository root (`data/lake/analysis`
/// below it).
pub fn read(root: &Path, market: Option<&str>, _now_us: i64) -> Answer {
    let market = check_market(market)?;
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    match ai_measure::read_run(&lake, market) {
        Ok(Some(run)) => Ok((model(market, &run), source(market, SourceStatus::Ok, None))),
        Ok(None) => {
            let why = format!(
                "{market} AI 선정 측정이 아직 돌지 않음 — 예약 작업 STOCK Data ai_measure {market}(stock-analysis ai-measure) 기록 없음"
            );
            Ok((
                empty(
                    market,
                    "NOT_RUN",
                    blank::not_ready(why.clone(), None, None, ""),
                ),
                source(market, SourceStatus::Missing, Some(why)),
            ))
        }
        Err(e) => {
            let why = format!("{market} AI 선정 측정 기록을 읽지 못함 — {e}");
            Ok((
                empty(
                    market,
                    "UNREADABLE",
                    blank::error(why.clone(), "ai_selection_outcome", &e.to_string(), None),
                ),
                source(market, SourceStatus::Unreadable, Some(why)),
            ))
        }
    }
}

/// The answer without a run: every block blank with `why`.
fn empty(market: &str, status: &str, why: Value) -> Value {
    json!({
        "market": market,
        "status": status,
        "blank_reason": why.clone(),
        "rule": ai_measure::AI_MEASURE_RULE,
        "returns_basis": RETURNS_BASIS,
        "small_sample_n": ai_measure::SMALL_SAMPLE_N,
        "small_sample_sessions": ai_measure::SMALL_SAMPLE_SESSIONS,
        "horizons_measured": ai_measure::HORIZONS,
        "computed_at": null,
        "computed_at_blank_reason": why.clone(),
        "head": null,
        "head_blank_reason": why.clone(),
        "horizons": null,
        "horizons_blank_reason": why,
    })
}

fn head_json(head: &Head) -> Value {
    let mut out = json!({
        "benchmark": head.benchmark,
        "cost_basis": head.cost_basis,
        "last_session": head.last_session,
        "sessions": head.sessions.len(),
        "first_session": head.sessions.first(),
        "latest_session": head.sessions.last(),
        "files_unreadable": head.files_unreadable,
        "store": head.store.split(':').next().unwrap_or_default(),
        "store_detail": head.store.split_once(": ").map(|(_, why)| why),
        "verdicts": head.verdicts,
        "decided_after_open": head.decided_after_open,
        "not_reviewed": head.not_reviewed,
        "reviews_unread": head.reviews_unread,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "last_session" => blank::not_ready(
            "기준 지수 · 종목 일봉에서 확정 세션을 아직 읽지 못함",
            None,
            None,
            "",
        ),
        "first_session" | "latest_session" => {
            blank::not_ready("AI 선정 파일이 아직 없음", None, None, "")
        }
        "store_detail" if head.store == "OK" => blank::not_applicable("저장소를 정상으로 읽음"),
        "store_detail" => blank::not_applicable(
            "검수 저장소가 없음 — 이 컴퓨터에서 AI 선정 배치가 돈 적 없어 상세 없음",
        ),
        _ => blank::unjudgeable(
            format!("측정 기록에 {key} 없음"),
            "ai_selection_outcome",
            "값 없음",
        ),
    });
    out
}

/// Why a scenario statistic is blank: no row measured, or no entry touched.
fn reason_scenario(stats: &mut Value, none_why: &str) {
    let n = stats["n"].as_u64().unwrap_or(0);
    let filled = stats["filled"].as_u64().unwrap_or(0);
    blank::reason_nulls(stats, |_| {
        if n == 0 {
            blank::not_ready(none_why, None, None, "")
        } else if filled == 0 {
            blank::not_applicable(format!(
                "측정한 {n}건 모두 창 안에서 진입가에 닿지 않음 — 손절·목표·R 은 진입한 것만 셈"
            ))
        } else {
            blank::unjudgeable("값을 셀 수 없음", "ai_selection_outcome", "값 없음")
        }
    });
}

fn group_json(cell: &Value, horizon: u64, benchmark: &str) -> Value {
    let mut cell = cell.clone();
    let n = cell["n"].as_u64().unwrap_or(0);
    let excess_n = cell["excess_n"].as_u64().unwrap_or(0);
    let pending = cell["not_measured"]["PENDING"].as_u64().unwrap_or(0);
    let none_why = if pending > 0 {
        format!("{horizon}세션 창이 아직 끝나지 않음 — 기다리는 관측 {pending}건")
    } else {
        "이 묶음에 측정된 관측 없음".to_owned()
    };
    let scenario_none = if n == 0 {
        none_why.clone()
    } else {
        "시나리오 좌표(검수 저장본)를 읽은 관측 없음".to_owned()
    };
    reason_scenario(&mut cell["scenario"], &scenario_none);
    blank::reason_nulls(&mut cell, |key| match key {
        _ if n == 0 => blank::not_ready(none_why.clone(), Some(0), None, "건"),
        "excess_mean" | "excess_median" | "bench_mean" if excess_n == 0 => blank::unjudgeable(
            format!("측정한 {n}건 모두 기준 지수({benchmark}) 일봉이 창에 없음"),
            benchmark,
            "일봉 없음",
        ),
        _ => blank::unjudgeable("값을 셀 수 없음", "ai_selection_outcome", "값 없음"),
    });
    cell
}

fn horizons_json(run: &StoredRun) -> Value {
    let summary = ai_measure::summarize(&run.rows);
    let benchmark = run.head.benchmark.as_str();
    let horizons: Vec<Value> = summary
        .horizons
        .iter()
        .map(|h| {
            let value = serde_json::to_value(h).unwrap_or(Value::Null);
            let horizon = u64::from(h.horizon);
            let groups: Vec<Value> = value["groups"]
                .as_array()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|c| group_json(c, horizon, benchmark))
                        .collect()
                })
                .unwrap_or_default();
            let mut cf = value["counterfactual"].clone();
            let cf_none = "AI 가 시나리오를 바꿨고 그 조정이 검증을 통과한 관측이 아직 없음";
            reason_scenario(&mut cf["before"], cf_none);
            reason_scenario(&mut cf["after"], cf_none);
            let mut out = json!({
                "horizon": h.horizon,
                "groups": groups,
                "final_minus_rest": h.final_minus_rest,
                "counterfactual": cf,
            });
            blank::reason_nulls(&mut out, |_| {
                blank::not_ready(
                    "최종 후보와 관심 · 제외 양쪽에 기준 지수 대비 측정이 있어야 함",
                    None,
                    None,
                    "",
                )
            });
            out
        })
        .collect();
    Value::Array(horizons)
}

fn model(market: &str, run: &StoredRun) -> Value {
    let (status, why) = if run.head.verdicts > 0 {
        ("READY", Value::Null)
    } else if run.head.sessions.is_empty() {
        (
            "NO_VERDICTS",
            blank::not_ready(
                format!("{market} AI 선정 파일이 아직 없음 — 측정할 판정 없음"),
                None,
                None,
                "",
            ),
        )
    } else {
        (
            "NO_VERDICTS",
            blank::not_ready(
                format!(
                    "{market} AI 선정 파일 {}개에 세션 시가 전에 정해진 판정이 없음",
                    run.head.sessions.len()
                ),
                None,
                None,
                "",
            ),
        )
    };
    json!({
        "market": market,
        "status": status,
        "blank_reason": why,
        "rule": run.rule,
        "returns_basis": RETURNS_BASIS,
        "small_sample_n": ai_measure::SMALL_SAMPLE_N,
        "small_sample_sessions": ai_measure::SMALL_SAMPLE_SESSIONS,
        "horizons_measured": ai_measure::HORIZONS,
        "computed_at": at_ns(run.computed_at_ns),
        "computed_at_blank_reason": at_ns(run.computed_at_ns).is_none().then(|| {
            blank::unjudgeable(
                format!("측정 시각 값 {}ns 를 시각으로 바꾸지 못함", run.computed_at_ns),
                "ai_selection_outcome",
                "형식 오류",
            )
        }),
        "head": head_json(&run.head),
        "horizons": horizons_json(run),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_analysis::ai_measure::{MeasureRun, Measured};

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai-measure-desk-{name}-{}-{}",
            std::process::id(),
            crate::report::worker::now_us()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn obs(group: &str, session: i32, h: u32, variant: &str, excess: Option<f64>) -> Measured {
        Measured {
            session,
            symbol: format!("KRX:{group}{session}"),
            instrument_id: format!("{group}{session}"),
            setup: "PB_PULL".into(),
            grade: group.into(),
            confidence: "HIGH".into(),
            review_id: "r".into(),
            horizon: h,
            variant: variant.into(),
            status: "COMPLETE".into(),
            ret_pct: Some(1.0),
            excess_pct: excess,
            bench_ret_pct: excess.map(|e| 1.0 - e),
            bench_status: Some(
                if excess.is_some() {
                    "COMPLETE"
                } else {
                    "BAR_MISSING"
                }
                .into(),
            ),
            cost_pct: Some(0.3),
            mfe_pct: Some(4.0),
            mae_pct: Some(-2.0),
            ..Measured::default()
        }
    }

    #[test]
    fn a_market_never_measured_is_not_run_with_why() {
        let root = temp("none");
        let (data, files) = read(&root, Some("KR"), 1).expect("answer");
        assert_eq!(data["status"], "NOT_RUN");
        assert!(data["horizons"].is_null());
        assert!(blank::reasonless_nulls(&data).is_empty(), "{data}");
        assert_eq!(files[0].status, SourceStatus::Missing);
        assert!(read(&root, Some("JP"), 1).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_run_is_summarised_with_every_blank_reasoned() {
        let root = temp("run");
        let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
        let mut rows = vec![
            obs("FINAL", 20_400, 3, "OPEN", Some(2.0)),
            obs("FINAL", 20_401, 3, "OPEN", Some(1.0)),
            obs("WATCH", 20_400, 3, "OPEN", None),
            obs("REJECT", 20_400, 3, "OPEN", Some(-1.0)),
        ];
        let mut before = obs("FINAL", 20_400, 3, "SCENARIO_BEFORE", None);
        before.fill_price = Some(100.0);
        before.exit = Some("STOP".into());
        before.exit_r = Some(-1.0);
        before.mfe_r = Some(0.4);
        before.mae_r = Some(-1.0);
        let mut after = before.clone();
        after.variant = "SCENARIO_AFTER".into();
        after.exit = Some("TARGET".into());
        after.exit_r = Some(1.5);
        rows.extend([before, after]);
        let mut pending = obs("FINAL", 20_402, 5, "OPEN", None);
        pending.status = "PENDING".into();
        rows.push(pending);
        let run = MeasureRun {
            head: Head {
                rule: ai_measure::AI_MEASURE_RULE.into(),
                market: "KR".into(),
                benchmark: "KOSPI".into(),
                cost_basis: "c".into(),
                last_session: Some("2026-11-05".into()),
                sessions: vec!["2026-11-03".into(), "2026-11-04".into()],
                store: "OK".into(),
                verdicts: 4,
                ..Head::default()
            },
            rows,
        };
        ai_measure::commit(&lake, &run, 1_762_000_000_000_000_000).expect("commit");
        let (data, files) = read(&root, Some("KR"), 1).expect("answer");
        assert_eq!(files[0].status, SourceStatus::Ok);
        assert_eq!(data["status"], "READY");
        assert_eq!(data["returns_basis"], RETURNS_BASIS);
        assert_eq!(data["head"]["benchmark"], "KOSPI");
        assert_eq!(data["head"]["sessions"], 2);
        let h3 = &data["horizons"][0];
        assert_eq!(h3["horizon"], 3);
        let cell = |g: &str| {
            h3["groups"]
                .as_array()
                .expect("groups")
                .iter()
                .find(|c| c["group"] == g)
                .expect("cell")
                .clone()
        };
        assert_eq!(cell("FINAL")["n"], 2);
        assert_eq!(cell("FINAL")["sample"], "SMALL");
        assert_eq!(cell("FINAL")["excess_mean"], 1.5);
        assert_eq!(cell("FINAL")["scenario"]["stop_rate"], 1.0);
        // WATCH has a return but no benchmark window: the excess is blank with why.
        assert!(cell("WATCH")["excess_mean"].is_null());
        assert!(
            cell("WATCH")["excess_mean_blank_reason"]["text"]
                .as_str()
                .expect("why")
                .contains("KOSPI")
        );
        assert_eq!(h3["counterfactual"]["n"], 1);
        assert_eq!(h3["counterfactual"]["after"]["targets"], 1);
        // 5 sessions: one waiting, said so.
        let h5 = &data["horizons"][1];
        let final5 = h5["groups"][0].clone();
        assert_eq!(final5["n"], 0);
        assert!(
            final5["excess_mean_blank_reason"]["text"]
                .as_str()
                .expect("why")
                .contains("1건")
        );
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The producer reads the batch's store and its check across the crate boundary: the schema
    /// and the check's field names are the batch's own.
    #[test]
    fn the_producer_reads_the_batchs_store_and_check() {
        use crate::report::select::adjust;
        use crate::report::select::answer::{ScenarioAdjust, Sentence};
        use crate::report::select::facts::MenuItem;
        assert_eq!(
            ai_measure::STORE_SCHEMA,
            crate::report::select::store::STORE_SCHEMA
        );
        assert_eq!(
            Path::new("data/state").join(ai_measure::STORE_FILE),
            Path::new(crate::report::select::store::DB_FILE)
        );
        let menu = vec![MenuItem {
            id: "L01".into(),
            kind: "SUPPORT_BAND",
            label: "l".into(),
            price: 93.0,
            band: None,
        }];
        let scenario = json!({"coordinates": {
            "entry": {"raw": 100, "scale": 0}, "structure_floor": {"raw": 97, "scale": 0},
            "stop": {"raw": 95, "scale": 0}, "target": {"raw": 110, "scale": 0}}});
        let check = adjust::check(
            &ScenarioAdjust {
                entry: "KEEP".into(),
                invalidation: "KEEP".into(),
                stop: "L01".into(),
                targets: vec!["KEEP".into()],
                reason: Sentence {
                    text: String::new(),
                    evidence: Vec::new(),
                },
            },
            &scenario,
            &menu,
            Some(2.0),
            &adjust::WidthCap::fallback("test"),
        );
        let parsed = ai_measure::StoredAdjust::parse(&serde_json::to_string(&check).expect("json"))
            .expect("parse");
        assert_eq!(parsed.before.stop, Some(95.0));
        assert_eq!(parsed.after.stop, Some(93.0));
        assert_eq!(parsed.before.targets, vec![110.0]);
        assert_eq!(parsed.changed, vec!["stop".to_owned()]);
        assert!(parsed.valid);
        assert!(parsed.counterfactual());
    }
}
