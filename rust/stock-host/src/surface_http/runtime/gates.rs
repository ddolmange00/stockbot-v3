//! `ui.runtime_gates.v1` — the runner's gate preview now (desk <-> runner parity 5;
//! `composition::gate_preview`, kept by [`crate::runner_observations`] as `GATE_PREVIEW`):
//! `GET /api/v1/runtime/gates?market=KR|US`, read on request (`source.kind = RUNTIME`).
//!
//! For each candidate waiting for its entry, what the planner's own gates 0–5 make of it if it
//! triggered at the preview's instant, for the market's Shadow account — alone, before
//! arbitration (gate 6) and the order: the refusing gate, the §15 reason and the planner's
//! condition verbatim; or the sized request; or why it could not be previewed. Nothing here
//! judges a gate again, scores or ranks: every value is the runner's row.
//!
//! * `preview` — `null` when no baseline was read in the window (unknown, never "nothing
//!   waits", with `blank_reason`); else:
//!   * `baseline_at` / `written_at` — the newest baseline's instant and the newest row
//!     written after it. The runner previews every `every_s` but writes a candidate only
//!     when its verdict changes (a passing one's numbers again every `refresh_s`), so an
//!     item's `at` is when its verdict was last written, not when it was last judged;
//!   * `items[]` — one per (account, candidate), in (account, candidate) order: `candidate_id`,
//!     `account`, `instrument`, `symbol` (the deployment's venue symbol, as the runtime models
//!     state it — what the instrument page matches), `name`, `at`, `verdict` (`REFUSED` · `PASS` ·
//!     `NOT_PREVIEWED`), `codes` (the verdict's codes: `GATE_<n>`, the §15 reason, the
//!     condition's own code — or `PASS`, or `NOT_PREVIEWED` and its code), and `detail` =
//!     the runner's words and numbers as written (`GatePreview::detail`: `gate`, `reason`,
//!     `quality`, `condition`; or `qty`, `limit`, `sector`, `budget_1r`, `final_mult_ppm`,
//!     `axes_ppm`, `fee_budget`, `requested`, `exposure`, `loss`, `adv_cap_qty`,
//!     `unobserved`, `ladder_tranches`; or `code`, `why`), its `source_decided_at_ns` as
//!     `source_decided_at` (the waiting decision the draft was taken from);
//!   * `counts` — the items per verdict and per refusing gate (counted, not judged).
//! * `recorder` — the newest `RECORDER` row (write failures since the writer started);
//!   `read` — files read, partial last messages ignored and counted, unreadable files named.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::read::InstrumentMap;
use super::{Answer, at_ns, check_market, named};
use crate::composition::gate_preview::PREVIEW_EVERY_NS;
use crate::legacy_import::SourceStatus;
use crate::runner_observations::{
    self, DIR, FileRead, Observation, PREVIEW_REFRESH_NS, preview_now,
};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// `ui.runtime_gates.v1`.
pub const RUNTIME_GATES: &str = "ui.runtime_gates.v1";
/// File days read: a baseline heads every file day the runner previewed in, so the newest
/// two hold the newest one (a preview just past midnight writes its day's baseline at once).
pub const DAYS: usize = 2;

/// The answer for `market` (`KR` · `US`).
pub fn gates(config: &super::RuntimeConfig, names: &NameIndex, market: Option<&str>) -> Answer {
    let market = check_market(market)?;
    if !config.configured() {
        return Ok((
            blank(market, "러너 상태 디렉터리가 설정되지 않음"),
            vec![unconfigured()],
        ));
    }
    let Read {
        rows,
        files,
        count,
        truncated,
        unreadable,
    } = read(config, DAYS);
    let read = json!({"files": count, "truncated": truncated, "unreadable": unreadable});
    let recorder = recorder(&rows);
    let Some(now) = preview_now(&rows) else {
        let mut data = blank(
            market,
            "읽은 기간에 게이트 미리보기 기준 기록 없음 — 러너가 미리보기를 아직 쓰지 않았거나 꺼져 있음",
        );
        data["read"] = read;
        data["recorder"] = recorder;
        return Ok((data, files));
    };
    let instruments = InstrumentMap::load_cached(&config.shadow_configs);
    let items: Vec<Value> = now
        .rows
        .iter()
        .filter(|row| row.market.as_deref() == Some(market))
        .map(|row| item(row, names, &instruments))
        .collect();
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
    let data = json!({
        "market": market,
        "preview": {
            "baseline_at": at_ns(now.baseline_at_ns),
            "written_at": at_ns(now.written_at_ns),
            "every_s": PREVIEW_EVERY_NS / 1_000_000_000,
            "refresh_s": PREVIEW_REFRESH_NS / 1_000_000_000,
            "counts": {"by_verdict": by_verdict, "by_gate": by_gate},
            "items": items,
        },
        "recorder": recorder,
        "read": read,
        "blank_reason": null,
    });
    Ok((data, files))
}

fn blank(market: &str, why: &str) -> Value {
    json!({
        "market": market,
        "preview": null,
        "recorder": null,
        "read": {"files": 0, "truncated": 0, "unreadable": []},
        "blank_reason": why,
    })
}

/// One previewed candidate as the runner wrote it.
fn item(row: &Observation, names: &NameIndex, instruments: &InstrumentMap) -> Value {
    let mut detail = row
        .detail
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default();
    let decided = detail.remove("source_decided_at_ns");
    let decided_at = decided
        .as_ref()
        .and_then(Value::as_i64)
        .and_then(at_ns)
        .map_or(Value::Null, Value::String);
    if decided_at.is_null() {
        // SB-52: the runner's preview detail (`GatePreview::detail`) names the instant.
        detail.insert(
            "source_decided_at_blank_reason".to_string(),
            crate::surface_http::blank::unjudgeable(
                "미리보기 detail 에 결정 시각(source_decided_at_ns)이 없거나 시각으로 쓰지 못함",
                "runner_observations GATE_PREVIEW detail",
                "시각 없음",
            ),
        );
    }
    detail.insert("source_decided_at".to_string(), decided_at);
    let verdict = detail.get("outcome").cloned().unwrap_or(Value::Null);
    let symbol = row
        .instrument
        .as_deref()
        .and_then(|instrument| instruments.symbol(instrument));
    let (name, name_why) = named(names, row.market.as_deref(), symbol);
    let mut item = json!({
        "candidate_id": row.subject,
        "account": row.account,
        "instrument": row.instrument,
        "symbol": symbol,
        "name": name,
        "at": at_ns(row.at_ns),
        "verdict": verdict,
        "codes": row.code.as_deref().map(|codes| codes.split(';').collect::<Vec<_>>()),
        "detail": Value::Object(detail),
    });
    // SB-52: the runner writes every preview row whole (`runner_observations::preview_row`);
    // a blank here is a row written otherwise, or a symbol the deployment does not map.
    crate::surface_http::blank::reason_nulls(&mut item, |key| match key {
        "symbol" | "name" => crate::surface_http::blank::unjudgeable(
            name_why
                .clone()
                .unwrap_or_else(|| "배포 설정 종목 지도에 이 종목이 없음".to_string()),
            "배포 설정 종목 지도 · 종목 사전",
            "없음",
        ),
        "verdict" => crate::surface_http::blank::unjudgeable(
            "미리보기 detail 에 결과(outcome)가 없음",
            "runner_observations GATE_PREVIEW detail",
            "값 없음",
        ),
        _ => crate::surface_http::blank::unjudgeable(
            format!("게이트 미리보기 관측 행에 {key} 값이 없음"),
            "runner_observations GATE_PREVIEW",
            "값 없음",
        ),
    });
    item
}

/// The source file of a surface run without `--runtime-state`.
fn unconfigured() -> SourceFile {
    SourceFile {
        name: "runner_observations",
        path: DIR.to_string(),
        mtime: None,
        status: SourceStatus::Missing,
        blank_reason: Some("stock-surface serve 에 --runtime-state 없음".to_string()),
    }
}

/// What [`read`] read.
struct Read {
    /// Every row of the files read, by instant (a file's own order kept within one).
    rows: Vec<Observation>,
    /// One source file per state directory.
    files: Vec<SourceFile>,
    /// Files read.
    count: usize,
    /// Partial last messages ignored.
    truncated: usize,
    /// Files that could not be read, and why.
    unreadable: Vec<Value>,
}

/// The rows of the newest `days` file days under every `--runtime-state` directory.
fn read(config: &super::RuntimeConfig, days: usize) -> Read {
    let mut files = Vec::new();
    let mut rows: Vec<Observation> = Vec::new();
    let mut read_count = 0_usize;
    let mut truncated = 0_usize;
    let mut unreadable = Vec::new();
    for state_dir in &config.state_dirs {
        let dir = state_dir.join(DIR);
        let listed = runner_observations::list_files(&dir);
        let mut dates: Vec<_> = listed.iter().map(|(date, _)| *date).collect();
        dates.dedup();
        let keep = dates.iter().rev().take(days).copied().collect::<Vec<_>>();
        let mut newest_mtime: Option<std::time::SystemTime> = None;
        for (_, path) in listed.iter().filter(|(date, _)| keep.contains(date)) {
            read_count += 1;
            if let Ok(modified) = std::fs::metadata(path).and_then(|meta| meta.modified()) {
                newest_mtime = Some(newest_mtime.map_or(modified, |held| held.max(modified)));
            }
            let FileRead {
                rows: file_rows,
                truncated: cut,
                unreadable: why,
            } = runner_observations::read_file(path);
            truncated += cut;
            if let Some(why) = why {
                unreadable.push(json!({"file": file_name(path), "reason": why}));
            }
            rows.extend(file_rows);
        }
        files.push(SourceFile {
            name: "runner_observations",
            path: dir.display().to_string(),
            mtime: newest_mtime.and_then(system_time_text),
            status: if listed.is_empty() {
                SourceStatus::Missing
            } else {
                SourceStatus::Ok
            },
            blank_reason: listed.is_empty().then(|| {
                "러너 관측 기록 파일 없음 — 기록기가 아직 쓰지 않았거나 이 러너가 아님".to_string()
            }),
        });
    }
    rows.sort_by_key(|row| row.at_ns);
    Read {
        rows,
        files,
        count: read_count,
        truncated,
        unreadable,
    }
}

/// The newest `RECORDER` row: the writer's failures since it started, or `null`.
fn recorder(rows: &[Observation]) -> Value {
    rows.iter()
        .rev()
        .find(|r| r.kind == "RECORDER")
        .map_or(Value::Null, |row| {
            let counts = row
                .detail
                .as_deref()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .unwrap_or(Value::Null);
            json!({"at": at_ns(row.at_ns), "counts": counts})
        })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn system_time_text(at: std::time::SystemTime) -> Option<String> {
    let ns = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    at_ns(i64::try_from(ns).ok()?)
}

#[cfg(test)]
mod tests {
    use stock_domain::candidate::CandidateId;
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;
    use stock_domain::scenario::Horizon;
    use stock_runtime::no_trade::NoTradeReason;

    use super::*;
    use crate::composition::gate_preview::{GatePreview, PreviewOutcome};
    use crate::runner_observations::{ObservationRecorder, preview_row};

    /// 2026-10-12 09:30 KST.
    const MON: i64 = 1_791_765_000_000_000_000;

    fn preview(instrument: &str, market: MarketId, outcome: PreviewOutcome) -> GatePreview {
        GatePreview {
            candidate_id: CandidateId::new(
                instrument,
                "S03S_SWING_PULLBACK_BUY",
                "1.0.0",
                "D1_SETUP_C4_SUPPORT_ZONE_T4",
                Horizon::Days,
                1,
            )
            .expect("candidate"),
            account_id: format!("SHADOW-{}", market.code()),
            instrument: instrument.to_string(),
            market,
            at_ns: MON,
            source_decided_at_ns: Some(MON - 1_000_000_000),
            outcome,
        }
    }

    #[test]
    fn the_preview_now_is_the_runners_rows_for_the_market() {
        let refused = preview(
            "KRX:005930",
            MarketId::Kr,
            PreviewOutcome::Refused {
                gate: "3",
                reason: NoTradeReason::SafetyDeny,
                quality: Quality::Healthy,
                condition: "TRUTH_MISSING: broker truth of KRX:005930 is not MATCHED and valid at 1 (no answer on record)".to_string(),
            },
        );
        let us = preview(
            "NASDAQ:NVDA",
            MarketId::Us,
            PreviewOutcome::NotPreviewed {
                code: "NO_WAITING_DECISION",
                why: "no decision of this process waited for the candidate yet".to_string(),
            },
        );
        let session = chrono::NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        let rows = vec![
            preview_row(&refused, MON, Some(3), session),
            preview_row(&us, MON, Some(3), session),
        ];
        let mut recorder = ObservationRecorder::new(std::path::Path::new("unused"));
        let written = recorder.select(MON, rows, false, true);
        let now = preview_now(&written).expect("a baseline");
        let names = NameIndex::default();
        let items: Vec<Value> = now
            .rows
            .iter()
            .filter(|row| row.market.as_deref() == Some("KR"))
            .map(|row| item(row, &names, &InstrumentMap::default()))
            .collect();
        assert_eq!(items.len(), 1, "the US row is the US answer's");
        let kr = &items[0];
        assert_eq!(
            kr["symbol"],
            Value::Null,
            "no deployment read: no venue symbol"
        );
        assert_eq!(kr["verdict"], "REFUSED");
        assert_eq!(
            kr["codes"],
            json!(["GATE_3", "SAFETY_DENY", "TRUTH_MISSING"])
        );
        assert_eq!(kr["detail"]["gate"], "3");
        assert!(
            kr["detail"]["condition"]
                .as_str()
                .unwrap()
                .starts_with("TRUTH_MISSING"),
            "verbatim"
        );
        assert!(kr["detail"]["source_decided_at"].is_string());
        assert!(kr["detail"].get("source_decided_at_ns").is_none());
        // SB-52: the unmapped symbol and name say why.
        assert_eq!(kr["symbol_blank_reason"]["code"], "UNJUDGEABLE", "{kr}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(kr).is_empty(),
            "{kr}"
        );
        assert!(preview_now(&[]).is_none(), "nothing read: unknown");
    }
}
