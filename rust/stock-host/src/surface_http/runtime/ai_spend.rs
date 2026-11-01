//! `ui.ai_spend.v1` — `GET /api/v1/ai/spend` (`plan/DESK-1101.md` §4-11 · §4-12, `plan/impl/DESK-1101-RUN.md`
//! P1-8; 정민님 2026-11-01: 월 $200, 하루 국장+미장 약 $10): the 시스템 › 상태 line — today's AI final
//! selection spend against the day's cap, this month's spend of every call against the month's cap, and
//! each market's last selection run. Read on request, read-only.
//!
//! | what | source |
//! |---|---|
//! | today (KST) | the report queue's usage ledger (`data/state/report_requests.sqlite` `usage`): the selection's calls (`aisel-…`) of the KST day — [`queue::spent_selection_on_day`], the reading the batch's own cap holds |
//! | this month (KST) | the same ledger, every call of the month ([`queue::spent_in_month`] — the month's cap counts every kind) |
//! | the caps | `config/ai_selection.v1.json` `budget` ([`SelectConfig`]) |
//! | the runs | the batch's store (`data/state/ai_selection.sqlite` `runs`, read-only): per market the newest run that ended and a newer one still `RUNNING` (`STALLED` past [`RUN_STALLED_AFTER_US`] from its start — the batch writes no end when it dies) |
//!
//! `status` per cap: `OK` under it, `REACHED` at or past it (the batch then gives the rest
//! `AI_BUDGET_EXHAUSTED` and the runner trades the rule). No threshold of this page's own.

use std::path::Path;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};

use super::ai_selection::{RUN_STALLED_AFTER_US, run_json};
use super::{Answer, SOURCE_KIND};
use crate::legacy_import::SourceStatus;
use crate::report::queue;
use crate::report::select::config::{CONFIG_FILE, SelectConfig};
use crate::report::select::store;
use crate::surface_http::analysis::read_model;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::server::AppState;

/// `ui.ai_spend.v1`.
pub const AI_SPEND: &str = "ui.ai_spend.v1";

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn route(State(state): State<AppState>, query: QueryPairs, headers: HeaderMap) -> Response {
    read_model(
        state,
        query,
        headers,
        SOURCE_KIND,
        AI_SPEND,
        |store, _pairs, now_us| read(store.repo_root(), now_us),
    )
    .await
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/ai/spend", get(route))
}

fn file(name: &'static str, path: &str, status: SourceStatus, why: Option<String>) -> SourceFile {
    SourceFile {
        name,
        path: path.to_owned(),
        mtime: None,
        status,
        blank_reason: why,
    }
}

fn cap_status(spent: Option<f64>, cap: Option<f64>) -> Value {
    match (spent, cap) {
        (Some(s), Some(c)) if s >= c => json!("REACHED"),
        (Some(_), Some(_)) => json!("OK"),
        _ => Value::Null,
    }
}

fn runs_json(root: &Path, now_us: i64, files: &mut Vec<SourceFile>) -> (Value, Option<String>) {
    let path = root.join(store::DB_FILE);
    let conn = match store::open_read(&path) {
        Ok(Some(conn)) => {
            files.push(file(
                "ai_selection_store",
                store::DB_FILE,
                SourceStatus::Ok,
                None,
            ));
            conn
        }
        Ok(None) => {
            let why =
                "AI 선정 저장소 없음 — 이 컴퓨터에서 AI 선정 배치가 아직 돈 적 없음".to_owned();
            files.push(file(
                "ai_selection_store",
                store::DB_FILE,
                SourceStatus::Missing,
                Some(why.clone()),
            ));
            return (Value::Null, Some(why));
        }
        Err(e) => {
            let why = format!("AI 선정 저장소를 읽지 못함 — {e}");
            files.push(file(
                "ai_selection_store",
                store::DB_FILE,
                SourceStatus::Unreadable,
                Some(why.clone()),
            ));
            return (Value::Null, Some(why));
        }
    };
    let mut out = Vec::new();
    for market in ["KR", "US"] {
        let finished = store::newest_run(&conn, market, true);
        let newest = store::newest_run(&conn, market, false);
        let (finished, newest) = match (finished, newest) {
            (Ok(f), Ok(n)) => (f, n),
            (Err(e), _) | (_, Err(e)) => {
                let mut row = json!({"market": market, "last": null, "running": null});
                row["last_blank_reason"] = blank::error(
                    format!("{market} AI 선정 실행 기록을 읽지 못함"),
                    "ai_selection_store",
                    &e,
                    None,
                );
                row["running_blank_reason"] = row["last_blank_reason"].clone();
                out.push(row);
                continue;
            }
        };
        let after = finished.as_ref().map_or(i64::MIN, |(_, r)| r.started_at_us);
        let running = newest.filter(|(_, r)| r.status == "RUNNING" && r.started_at_us > after);
        let run_value = |(session, run): &(String, store::RunRow)| {
            let mut v = run_json(run);
            v["session"] = json!(session);
            v
        };
        let mut row = json!({
            "market": market,
            "last": finished.as_ref().map(run_value),
            "running": running.as_ref().map(|r| {
                let mut v = run_value(r);
                let stalled = now_us.saturating_sub(r.1.started_at_us) > RUN_STALLED_AFTER_US;
                v["stalled"] = json!(stalled);
                v
            }),
        });
        blank::reason_nulls(&mut row, |key| match key {
            "last" => blank::not_ready(
                format!("{market} AI 선정이 끝까지 돈 기록 없음"),
                None,
                None,
                "",
            ),
            _ => blank::not_applicable(format!("{market} 지금 도는 AI 선정 없음")),
        });
        out.push(row);
    }
    (Value::Array(out), None)
}

/// `ui.ai_spend.v1` at `now_us` (module doc); `root` = the repository root.
pub fn read(root: &Path, now_us: i64) -> Answer {
    let day = queue::day_kst(now_us);
    let month = queue::month_kst(now_us);
    let mut files = Vec::new();
    let (caps, caps_why) = match SelectConfig::load(root) {
        Ok(c) => {
            files.push(file(
                "ai_selection_config",
                CONFIG_FILE,
                SourceStatus::Ok,
                None,
            ));
            (Some(c.budget), None)
        }
        Err(e) => {
            let why = format!("AI 선정 설정을 읽지 못함 — {e}");
            files.push(file(
                "ai_selection_config",
                CONFIG_FILE,
                SourceStatus::Unreadable,
                Some(why.clone()),
            ));
            (None, Some(why))
        }
    };
    let (today, month_spent, ledger_why) = match queue::open_read(root) {
        Ok(Some(conn)) => {
            let today = queue::spent_selection_on_day(&conn, &day);
            let spent = queue::spent_in_month(&conn, &month);
            match (today, spent) {
                (Ok(t), Ok(m)) => {
                    files.push(file("report_usage", queue::DB_FILE, SourceStatus::Ok, None));
                    (Some(t), Some(m), None)
                }
                (Err(e), _) | (_, Err(e)) => {
                    let why = format!("AI 사용량 장부를 읽지 못함 — {e}");
                    files.push(file(
                        "report_usage",
                        queue::DB_FILE,
                        SourceStatus::Unreadable,
                        Some(why.clone()),
                    ));
                    (None, None, Some(why))
                }
            }
        }
        // No ledger: no call was ever recorded on this machine — nothing spent, said so.
        Ok(None) => {
            files.push(file(
                "report_usage",
                queue::DB_FILE,
                SourceStatus::Missing,
                Some("AI 사용량 장부 없음 — 이 컴퓨터에서 AI 호출이 아직 없음".to_owned()),
            ));
            (Some((0.0, 0)), Some((0.0, 0)), None)
        }
        Err(e) => {
            let why = format!("AI 사용량 장부를 열지 못함 — {e}");
            files.push(file(
                "report_usage",
                queue::DB_FILE,
                SourceStatus::Unreadable,
                Some(why.clone()),
            ));
            (None, None, Some(why))
        }
    };
    let daily_cap = caps.as_ref().map(|b| b.daily_cap(&day));
    let monthly_cap = caps.as_ref().map(|b| b.monthly_usd);
    let (runs, runs_why) = runs_json(root, now_us, &mut files);
    let mut out = json!({
        "day_kst": day,
        "month_kst": month,
        "selection_today_usd": today.map(|t| t.0),
        "selection_today_calls": today.map(|t| t.1),
        "daily_cap_usd": daily_cap,
        "day_status": cap_status(today.map(|t| t.0), daily_cap),
        "month_usd": month_spent.map(|m| m.0),
        "month_calls": month_spent.map(|m| m.1),
        "monthly_cap_usd": monthly_cap,
        "month_status": cap_status(month_spent.map(|m| m.0), monthly_cap),
        "month_scope": "ALL_CALLS",
        "runs": runs,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "daily_cap_usd" | "monthly_cap_usd" => blank::unjudgeable(
            caps_why.clone().unwrap_or_default(),
            CONFIG_FILE,
            "읽지 못함",
        ),
        "day_status" | "month_status" if ledger_why.is_none() => blank::unjudgeable(
            caps_why.clone().unwrap_or_default(),
            CONFIG_FILE,
            "읽지 못함",
        ),
        "runs" => blank::not_ready(runs_why.clone().unwrap_or_default(), None, None, ""),
        _ => blank::unjudgeable(
            ledger_why.clone().unwrap_or_default(),
            queue::DB_FILE,
            "읽지 못함",
        ),
    });
    Ok((out, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::queue::UsageRow;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ai-spend-desk-{name}-{}-{}",
            std::process::id(),
            crate::report::worker::now_us()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn usage(request_id: &str, day: &str, cost: f64) -> UsageRow {
        UsageRow {
            call_id: format!("{request_id}#1"),
            request_id: request_id.to_owned(),
            day_kst: day.to_owned(),
            at_us: 1,
            model: "claude-opus-5-5".into(),
            purpose: "WRITE".into(),
            http_status: Some(200),
            outcome: "OK".into(),
            input_tokens: 1,
            output_tokens: 1,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
            cost_usd: cost,
            fallback_from: None,
            cost_note: None,
            price_revision: "p".into(),
        }
    }

    /// 2026-11-01 12:00 KST.
    const NOW_US: i64 = 1_793_502_000_000_000;

    #[test]
    fn nothing_on_this_machine_is_said_so() {
        let root = temp("none");
        let (data, files) = read(&root, NOW_US).expect("answer");
        assert_eq!(data["day_kst"], "2026-11-01");
        // No ledger = nothing spent (no call ever made here); no configuration = no caps, with why.
        assert_eq!(data["selection_today_usd"], 0.0);
        assert!(data["daily_cap_usd"].is_null());
        assert!(data["runs"].is_null());
        assert!(blank::reasonless_nulls(&data).is_empty(), "{data}");
        assert!(files.iter().any(|f| f.status == SourceStatus::Missing));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_days_selection_and_the_months_calls_against_the_caps() {
        let root = temp("spend");
        // The repository's own configuration and prompts.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::create_dir_all(root.join("config/ai_selection")).expect("dir");
        std::fs::copy(repo.join(CONFIG_FILE), root.join(CONFIG_FILE)).expect("config");
        // The caps this test states (the repository's day cap moves with the owner's day decisions).
        let mut config: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(CONFIG_FILE)).expect("read"))
                .expect("json");
        config["budget"]["daily_usd"] = serde_json::json!(10.0);
        std::fs::write(root.join(CONFIG_FILE), config.to_string()).expect("write");
        for prompt in ["market_read", "candidate_review", "pm_pass", "insight"] {
            let rel = format!("config/ai_selection/{prompt}.md");
            std::fs::copy(repo.join(&rel), root.join(&rel)).expect("prompt");
        }
        let conn = queue::open(&root, true).expect("open").expect("conn");
        for row in [
            usage("aisel-KR-2026-11-02-a", "2026-11-01", 6.0),
            usage("aisel-US-2026-11-02-b", "2026-11-01", 4.5),
            usage("rq-company-report", "2026-11-01", 20.0),
            usage("aisel-KR-2026-10-31-c", "2026-10-31", 3.0),
        ] {
            queue::record_usage(&conn, &row).expect("usage");
        }
        drop(conn);
        let sel = store::open(&root).expect("store");
        store::start_run(
            &sel,
            "run-a",
            "KR",
            "2026-11-02",
            NOW_US - 6 * 3_600_000_000,
            "m",
            "p",
        )
        .expect("start");
        store::finish_run(
            &sel,
            "run-a",
            NOW_US - 5 * 3_600_000_000,
            "PARTIAL",
            &json!({"eligible": 40, "reviewed": 38, "reused": 0, "missing": 2}),
        )
        .expect("finish");
        // A newer run, started 4 h ago with no end since: stalled.
        store::start_run(
            &sel,
            "run-b",
            "KR",
            "2026-11-03",
            NOW_US - 4 * 3_600_000_000,
            "m",
            "p",
        )
        .expect("start b");
        drop(sel);
        let (data, _) = read(&root, NOW_US).expect("answer");
        assert_eq!(data["selection_today_usd"], 10.5);
        assert_eq!(data["selection_today_calls"], 2);
        assert_eq!(data["daily_cap_usd"], 10.0);
        assert_eq!(data["day_status"], "REACHED");
        assert_eq!(data["month_usd"], 30.5);
        assert_eq!(data["monthly_cap_usd"], 200.0);
        assert_eq!(data["month_status"], "OK");
        let kr = &data["runs"][0];
        assert_eq!(kr["market"], "KR");
        assert_eq!(kr["last"]["status"], "PARTIAL");
        assert_eq!(kr["last"]["session"], "2026-11-02");
        assert_eq!(kr["last"]["missing"], 2);
        assert_eq!(kr["running"]["stalled"], true);
        let us = &data["runs"][1];
        assert!(us["last"].is_null());
        assert!(blank::reasonless_nulls(&data).is_empty(), "{data}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
