//! `ui.setup_performance.v1` — `GET /api/v1/runtime/setup-performance?market=KR|US[&period=]`
//! (`plan/impl/DESK-1018.md` §3.6 셋업 성과판, contract C8): the review page's setup board, read on
//! request (`source.kind = RUNTIME`).
//!
//! # Two blocks, never one number (정민님 2026-10-12, lead 2026-10-18)
//!
//! A backtest measures **the search formula's selection power only**; entry and management
//! performance belong to minute bars and the Shadow forward. So the board leads with
//! `selection_power` — S1, the setup pair against a volatility-matched random sample — and then,
//! apart and labelled, the **real fills** of each runner account. The daily harness R
//! (`strategies/capital/setup_priority.v1.json` `value_ppm` / `measurement`, E1′) is never read
//! here: it is a daily-bar imitation of fills and management, not a strategy result.
//!
//! * **`selection_power`** — no backend contract states S1: the measurement exists only as a
//!   research run outside the repository's contracts (`scripts/research/s1_selection.py`,
//!   `docs/research/2026-10-12-selection-audit/RESULTS.md`, KR only). The block is `null` with its
//!   reason and the gap `SELECTION_POWER_CONTRACT`; `selection_power_method` names what the
//!   measure is and where the research lives (no number is copied from the document). The desk
//!   server never computes it.
//! * **`fills`** — every account of the market across the deployments
//!   ([`super::review::homes`]: Shadow · KIS paper · live, by what the account's own stored facts
//!   say it trades through), each read through the review attribution's one ledger reader
//!   ([`super::attribution::read_account`]: the `LotLedger` replay, the fill instants, the
//!   position states) and rolled up by the attribution kernel by entry path alone
//!   ([`kernel::build_by_path`] — a setup pair `C3_SMA50_FIRST_TOUCH_T4` is one row, the
//!   packages that traded it listed). Per row only the ledger's facts: closed lots, wins /
//!   losses / break-even, win rate, net R over the lot's frozen initial 1R (fees and tax
//!   deducted; a lot without a 1R has none), money net of fees per currency, held sessions, the
//!   sample-gated expectancy verdicts (`INSUFFICIENT_SAMPLE` below
//!   [`kernel::R_SAMPLE_MIN`] — the 표본 부족 chip). The kernel's daily-bar path figures (MFE /
//!   MAE upper bounds, exit capture, the alternative exits) are not carried — they stay in the
//!   review attribution table (gap `DAILY_PATH_FIGURES`).
//!
//! The candidates and refusals of a deployment carry no account, so they are read only to give
//! each lot its entry path (the setup pair from the candidate's structural scope, an S04
//! detector recomputed on the completed daily bars exactly as the attribution does); the board
//! has no funnel of its own.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use stock_domain::market::MarketId;

use super::attribution::{
    self, BarSource, LakeBars, PERIOD_BASIS, R_BASIS, Resolved, kernel, read_account, resolve,
};
use super::read::Defect;
use super::review::{self, homes};
use super::{Answer, NANOS_PER_MICRO, check_market, open_all};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;

/// `ui.setup_performance.v1`.
pub const SETUP_PERFORMANCE: &str = "ui.setup_performance.v1";

/// The verdicts of the board: the expectancy pair (`R_CLOSED` sample) of
/// [`kernel::VERDICT_TABLE`] — the others read daily-bar paths.
pub const VERDICTS: [&str; 2] = ["NEGATIVE_EXPECTANCY", "POSITIVE_EXPECTANCY"];

/// What the board says on screen where selection power would be.
pub const SELECTION_POWER_GAP: &str = "검색식 선정력 — 측정 결과 계약 없음";

/// The order accounts are listed in: Shadow, paper, then the live kinds, then the rest.
fn venue_rank(kind: &str) -> u8 {
    match kind {
        "SHADOW" => 0,
        "KIS_PAPER" => 1,
        "LIVE_DRY_RUN" => 2,
        "LIMITED_LIVE" => 3,
        "PRODUCTION_LIVE" => 4,
        "REPLAY" => 5,
        _ => 6,
    }
}

/// `selection_power_method`: what the measure is and where the research lives.
fn selection_method() -> Value {
    json!({
        "measure": "S1",
        "control": "VOL_MATCHED_RANDOM",
        "text": "셋업 쌍이 고른 종목과, 같은 결정일·같은 ATR% 10분위에서 뽑은 무작위 종목(변동성 짝 대조) 중 어느 쪽이 다음 날 시가에서 +10 % 를 −10 % 보다 먼저 닿는지(20세션)의 차 — 진입·관리는 재지 않음",
        "research": {
            "document": "docs/research/2026-10-12-selection-audit/RESULTS.md",
            "script": "scripts/research/s1_selection.py",
            "markets": ["KR"],
            "run": "2026-10-12",
        },
    })
}

/// What the board does not carry yet, and who owes it (`reason` = the screen's plain words,
/// `owed_by` = the development reference).
fn gaps() -> Vec<Value> {
    let gap = |field: &str, code: &str, reason: &str, owed_by: &str| json!({"field": field, "code": code, "reason": reason, "owed_by": owed_by});
    vec![
        gap(
            "selection_power",
            "SELECTION_POWER_CONTRACT",
            SELECTION_POWER_GAP,
            "S1 측정(scripts/research/s1_selection.py, 2026-10-12 국장만)이 연구 산출물(저장소 밖)로만 있음 — 셋업×타이밍×시장별 판정·우위·t·표본·대조 방식·창·출처 커밋을 실은 계약 산출물이 생기면 이 칸이 그 값을 읽음(미장은 측정 전)",
        ),
        gap(
            "daily_path_figures",
            "DAILY_PATH_FIGURES",
            "최대 역행 · 청산 효율 — 일봉 범위로 잰 상한 추정이라 성과판에 싣지 않음(복기·검증 귀속 표에 있음)",
            "분봉 경로 생산자 없음 — 체결 뒤 분봉 경로(MFE/MAE)가 생기면 이 판에",
        ),
        gap(
            "entry_day_axes",
            "ENTRY_DAY_AXES",
            "진입일 상대거래량 · 갭 구간별 나눔 — 다음 판",
            "DESK-1018 §1.6 C8 다음 판(진입일 상대거래량·갭 구간 축)",
        ),
    ]
}

/// `setup` and `timing` of a setup pair path (`C3_SMA50_FIRST_TOUCH_T4` → `C3_SMA50_FIRST_TOUCH`,
/// `T4`); a detector or discovery-axis path has neither.
fn pair_parts(path: &Value) -> (Value, Value) {
    if path["kind"] != "SETUP" {
        return (Value::Null, Value::Null);
    }
    match path["code"].as_str().and_then(|code| code.rsplit_once('_')) {
        Some((setup, timing)) if !setup.is_empty() && timing.starts_with('T') => {
            (json!(setup), json!(timing))
        }
        _ => (Value::Null, Value::Null),
    }
}

/// The board's part of one kernel group: its path, the setup pair, the packages, the ledger
/// performance and the expectancy verdicts.
fn board_row(group: &Value, packages: Vec<String>) -> Value {
    let (setup, timing) = pair_parts(&group["path"]);
    let verdicts: Vec<Value> = group["verdicts"]
        .as_array()
        .map(|all| {
            all.iter()
                .filter(|v| VERDICTS.iter().any(|code| v["code"] == *code))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let kind = group["path"]["kind"]
        .as_str()
        .unwrap_or("UNKNOWN")
        .to_string();
    let mut row = json!({
        "path": group["path"],
        "setup": setup,
        "timing": timing,
        "packages": packages,
        "performance": group["performance"],
        "verdicts": verdicts,
        "sample": group["sample"],
    });
    blank::reason_nulls(&mut row, |key: &str| match key {
        "setup" | "timing" if kind == "SETUP" => blank::unjudgeable(
            "셋업 경로 코드가 '셋업_타이밍' 꼴이 아님 — 쌍을 나누지 못함",
            "후보 구조 범위(structural scope)의 셋업 쌍",
            "형식 다름",
        ),
        "setup" | "timing" => blank::not_applicable(
            "셋업 쌍이 아닌 진입 경로(검출기·발굴 축·경로 기록 없음) — 셋업·타이밍 없음",
        ),
        _ => super::column_blank(key, "셋업 성과판 행"),
    });
    row
}

/// The rows of one account, the most closed lots first (then the path code).
fn ordered(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by(|a, b| {
        let closed = |v: &Value| v["performance"]["closed"].as_u64().unwrap_or(0);
        closed(b)
            .cmp(&closed(a))
            .then_with(|| a["path"]["code"].as_str().cmp(&b["path"]["code"].as_str()))
    });
    rows
}

/// `ui.setup_performance.v1` from the lake's daily bars.
pub fn setup_performance(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    period: Option<&str>,
    now_us: i64,
) -> Answer {
    setup_performance_with(config, names, market, period, now_us, &LakeBars { config })
}

/// [`setup_performance`] with the bars from `source`.
#[allow(clippy::too_many_lines)]
pub fn setup_performance_with(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    period: Option<&str>,
    now_us: i64,
    source: &dyn BarSource,
) -> Answer {
    let code = check_market(market)?;
    let market_id = if code == "KR" {
        MarketId::Kr
    } else {
        MarketId::Us
    };
    let markets = [market_id];
    let period_code = attribution::period_of(period)?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let window = attribution::window(period_code, &markets, now_ns);
    let since_ns = attribution::window_start_ns(&window);
    let opened = open_all(config);
    let mut defects: Vec<Defect> = Vec::new();

    // Every account's lots; the deployments' candidates once each (they carry no account).
    let found = homes(&opened, code)?;
    let mut heads: Vec<(Value, &'static str)> = Vec::new();
    let mut trades = Vec::new();
    let mut owner: Vec<usize> = Vec::new();
    let mut candidates = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (index, (home, kind)) in found.iter().enumerate() {
        let read = read_account(&opened, home, market_id, names, since_ns, &mut defects)?;
        owner.extend(std::iter::repeat_n(index, read.trades.len()));
        trades.extend(read.trades);
        for (candidate, occurred) in read.candidates {
            if seen.insert(candidate.candidate_id.clone()) {
                candidates.push((candidate, occurred));
            }
        }
        heads.push((read.account, *kind));
    }
    let Resolved { bars, bar_rows, .. } = resolve(
        &markets,
        source,
        now_ns,
        &mut trades,
        candidates,
        Vec::new(),
    );

    let mut per_account: Vec<Vec<kernel::TradeInput>> = vec![Vec::new(); heads.len()];
    for (trade, index) in trades.into_iter().zip(owner) {
        per_account[index].push(trade);
    }
    let mut accounts: Vec<(u8, String, Value)> = heads
        .into_iter()
        .zip(per_account)
        .map(|((head, kind), lots)| {
            let open_lots = lots.iter().filter(|t| !t.closed).count();
            let rolled = kernel::build_by_path(&markets, &window, &lots, &[], &[], &bars);
            let rows: Vec<Value> = rolled
                .groups
                .into_iter()
                .map(|(group, packages)| board_row(&group, packages))
                .collect();
            let total = rolled
                .totals
                .first()
                .map_or(Value::Null, |t| board_row(t, Vec::new()));
            let id = head["account_id"].as_str().unwrap_or_default().to_string();
            let mut account = json!({
                "account_id": head["account_id"],
                "venue": kind,
                "currency": head["currency"],
                "open_lots": open_lots,
                "closed_lots": rolled.trades_total,
                "total": total,
                "rows": ordered(rows),
            });
            blank::reason_nulls(&mut account, |key: &str| match key {
                "total" => blank::unjudgeable(
                    "이 계좌의 시장 합계 묶음이 없음",
                    "리뷰 귀속 커널 합계",
                    "없음",
                ),
                _ => super::column_blank(key, "셋업 성과판 계좌"),
            });
            (venue_rank(kind), id, account)
        })
        .collect();
    accounts.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let accounts: Vec<Value> = accounts.into_iter().map(|(_, _, a)| a).collect();

    let no_account = accounts.is_empty().then(|| {
        super::not_ready(&opened.files).unwrap_or_else(|| {
            format!(
                "{} 계좌가 열린 러너 배포 없음 — 실체결 원장 없음",
                super::market_word(code)
            )
        })
    });
    let mut fills = json!({
        "basis": "실체결 원장 — 러너 계좌마다 체결·청산된 로트(Shadow · 모의 · 실거래 따로). 일봉 하네스 R 이 아님",
        "r_basis": R_BASIS,
        "sample_gate": {"required": kernel::R_SAMPLE_MIN, "rule": kernel::VERDICT_RULE},
        "accounts": accounts,
        "accounts_blank_reason": no_account,
    });
    blank::reason_nulls(&mut fills, |key: &str| {
        super::column_blank(key, "셋업 성과판 실체결")
    });
    let mut data = json!({
        "market": code,
        "period": {
            "code": period_code,
            "dates": [attribution::window_row(&window, market_id)],
            "basis": PERIOD_BASIS,
        },
        "selection_power": null,
        "selection_power_method": selection_method(),
        "fills": fills,
        "bars": bar_rows,
        "gaps": gaps(),
        "row_defects": review::defects_json(&defects),
        "blank_reason": null,
    });
    blank::reason_nulls(&mut data, |key: &str| match key {
        "selection_power" => blank::not_ready(
            format!(
                "{SELECTION_POWER_GAP} — 변동성 짝 무작위 대비 선정력(S1)은 연구 실행으로만 있고 서버가 읽을 계약 산출물이 없음(gaps SELECTION_POWER_CONTRACT)"
            ),
            None,
            None,
            "",
        ),
        _ => super::column_blank(key, SETUP_PERFORMANCE),
    });
    Ok((data, opened.files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_path_splits_into_its_pair() {
        let (setup, timing) =
            pair_parts(&json!({"kind": "SETUP", "code": "C3_SMA50_FIRST_TOUCH_T4"}));
        assert_eq!(setup, json!("C3_SMA50_FIRST_TOUCH"));
        assert_eq!(timing, json!("T4"));
        let (setup, timing) = pair_parts(&json!({"kind": "DETECTOR", "code": "MOMENTUM_52W"}));
        assert!(setup.is_null() && timing.is_null());
    }

    #[test]
    fn a_board_row_keeps_only_the_expectancy_verdicts() {
        let group = json!({
            "path": {"kind": "SETUP", "code": "B2_FLIP_RETEST_T4", "basis": "STRUCTURAL_SCOPE", "blank_reason": null},
            "performance": {"closed": 3},
            "sample": {"eligible": 3, "required": 30},
            "verdicts": [
                {"code": "NEGATIVE_EXPECTANCY", "status": "INSUFFICIENT_SAMPLE"},
                {"code": "LOW_EXIT_CAPTURE", "status": "INSUFFICIENT_SAMPLE"},
                {"code": "POSITIVE_EXPECTANCY", "status": "INSUFFICIENT_SAMPLE"},
            ],
        });
        let row = board_row(&group, vec!["S04_SWING_RETEST".into()]);
        let codes: Vec<&str> = row["verdicts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["code"].as_str())
            .collect();
        assert_eq!(codes, VERDICTS);
        assert_eq!(row["packages"], json!(["S04_SWING_RETEST"]));
        assert!(blank::reasonless_nulls(&row).is_empty());
    }

    #[test]
    fn accounts_list_shadow_then_paper_then_live() {
        assert!(venue_rank("SHADOW") < venue_rank("KIS_PAPER"));
        assert!(venue_rank("KIS_PAPER") < venue_rank("LIMITED_LIVE"));
        assert!(venue_rank("PRODUCTION_LIVE") < venue_rank("UNKNOWN"));
    }

    #[test]
    fn the_board_never_names_the_harness_measure() {
        let text = serde_json::to_string(&(selection_method(), gaps())).unwrap();
        for word in ["value_ppm", "shrunk_mean_net_r", "E1"] {
            assert!(!text.contains(word), "{word}");
        }
    }
}
