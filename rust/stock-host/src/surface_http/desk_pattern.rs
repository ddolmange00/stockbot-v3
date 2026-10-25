//! The desk pattern scenario (정민님 2026-10-13 04:1x: "종목검색했을때에는 그 종목은 검색식으로 나온게
//! 아니니까 그 종목 자체의 패턴을 파악해서 알아서 시나리오가 그려지게 하자 데스크에서도"; lead 46): for an
//! instrument the runner holds no candidate scenario of, the scenarios its own daily pattern draws
//! — `source = DESK_PATTERN`, display only (no order, no candidate, no registration).
//!
//! # The same kernels as the runner
//!
//! | step | kernel |
//! |---|---|
//! | verdict | `stock_data::screen::setups::scan_with_geometry_in` on the last bar's window, the chart's very input (`chart::setups::last_bar_scan`: the lake lane on the view's price basis, the kernels' regular-session volume, the market's money floor, F4's adverse-filing feed as the lake reads it) — shared with the chart overlays, judged once (`scan_cached`) |
//! | playbook | `stock_strategy::playbook::of_pair` of each pair the verdict names |
//! | package | the active set's scenario package whose discovery rule lists the pair and which pins `SETUP_SCENARIO_FACTORY_V2` (the deployed playbook versions) |
//! | scenario | `stock_strategy::lifecycle::setup_scenario_v2_at` — scope `rule.scope_of(pair)`, `E` and `X` at the setup fact's precision (six decimals, as the runner's `STRUCTURE.SETUPS` publishes them; the factory puts `E` on the tick by timing and `X` down), the judged bar's session completion as the detection, the request instant as the creation, the D1 ATR14 of the window, the last price below |
//! | levels | the runner's own bands (SB-55, runtime generation 23): its latest `STRUCTURE.CONFLUENCE` fact of the instrument as its display pass published it (`runner_structure_confluence`, `runtime::read::runner_confluence`), read as the runner's scenario factory reads it (`RunnerConfluenceDoc::level_input`, a `HEALTHY` fact only) — `levels.input` `RUNNER_CONFLUENCE`; otherwise `LevelInput::Absent` with why: `LEVEL_FACT_NOT_PUBLISHED` (the runner derives no confluence of it — not one of its instruments, or its first pass not run), `LEVEL_FACT_NOT_HEALTHY:<quality>`, `LEVEL_FACT_UNREADABLE:<why>` (the factory's band rule then falls back to the setup's `X`, as the runner's does without the fact) |
//!
//! # Last price
//!
//! The verdict stays the completed daily bar's; the price the scenario is drawn against is the
//! newest one that is newer than that bar's session end (lead 46 2026-10-13: intraday the D1
//! close is yesterday's), in this order — `last_price_basis`:
//!
//! | basis | read |
//! |---|---|
//! | `LIVE` | the collector's live cache: the regular-session quote's last price, else its newest regular minute (`InstrumentReads::live_regular_last`) |
//! | `M1_CLOSE` | the lake's newest `M1` minute on a day after the judged one (`chart::last_lake_minute`) |
//! | `D1_CLOSE` | the judged bar's close |
//!
//! The judged bar is the lane's last with a known regular-session volume (`last_bar_scan`): a KR
//! evening's newest session, whose regular volume arrives the next morning, is left out and the
//! block states it (`excluded_tail`: `{code: REGULAR_VOLUME_UNKNOWN, bars}`, null when none).
//!
//! `last_price_at_ns` is the chosen price's instant; `last_price_skipped` says why each higher
//! basis was not taken (`<BASIS>_ABSENT`, `<BASIS>_NOT_NEWER`, `<BASIS>_FINER_THAN_LANE` — a
//! price the D1 lane's scale cannot hold exactly — or the read's own code).
//!
//! Every pair is answered, in the kernel's order (no ranking is made here). A pair without a
//! scenario says why: `UNSUPPORTED_PLAYBOOK` (a `PB-EVT` pair — V1 only), `NO_V2_PACKAGE_FOR_PAIR`,
//! or the factory's refusal (`STOP_TOO_WIDE`, …). No pair at all is `NO_SETUP_MATCH` with the
//! count judged, and `nearest_setup` (SB-69, 정민님 2026-10-13 04:1x ③): of the pairs whose
//! structure stood on the judged bar but a guard dropped (`setups::scan_misses` — a close under
//! `X`, a low at `H`, a breakout line beyond its chase cap), the one whose close is nearest its
//! entry line in ATR, with the condition it missed; none stood = `NO_STRUCTURE` (no base, box,
//! pivot or zone of any pair formed by the judged bar); and `absent_setups`, every setup whose
//! structure did not form, with its detector's first failed precondition
//! (`setups::scan_explain_in` on the verdict's own context — F4's feed, so F4 states the lake's
//! cause — one of `ABSENT_CAUSES`, and the numbers read). No verdict is the scan's cause
//! (`D1_HISTORY_SHORT:n`, `NO_LAKE_D1`, …).
//!
//! # Priority
//!
//! A runner candidate's scenario comes first: the plan route fills this block only when its
//! coordinates are not the runner's (`symbol_plan::read`).

use serde_json::{Value, json};
use stock_data::calendar::MarketCalendar;
use stock_data::indicators::{AtrValue, wilder_atr};
use stock_data::resample::session_interval;
use stock_data::screen::setups::{SETUP_RULE, SETUP_TIMINGS};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_strategy::lifecycle::{
    FactoryRefusal, LevelInput, ScenarioFactory, SetupStage, V2Inputs, V2Source,
    setup_scenario_v2_at, weekly_stop_rule,
};
use stock_strategy::playbook::of_pair;

use super::analysis::chart::setups::LastBarScan;
use super::scenario::ScenarioPackage;

/// Rule version of this block (bump on any change of a step).
pub const DESK_PATTERN_RULE: &str = "desk-pattern.2026-10-19.5";
/// The block's source: the instrument's own pattern, not a runner candidate.
pub const DESK_PATTERN: &str = "DESK_PATTERN";

/// A price newer than the judged daily close, read for one basis (module doc, "Last price"):
/// `(price, at_ns)`, `Ok(None)` = none held, `Err((code, why))` = not readable.
pub(crate) type PriceRead = Result<Option<(Price, i64)>, (&'static str, String)>;

/// The last price the scenario is drawn against (module doc, "Last price"): the first of `newer`
/// (basis, read), in order, that is newer than `d1_at_ns` and exact at `lane`, else the D1 close.
/// Returns `(price, basis, at_ns, skipped causes)`.
fn pick_last_price(
    d1_close: Price,
    d1_at_ns: i64,
    newer: Vec<(&'static str, PriceRead)>,
    lane: u8,
) -> (Price, &'static str, i64, Vec<Value>) {
    let mut skipped = Vec::new();
    for (basis, read) in newer {
        match read {
            Err((code, why)) => skipped.push(cause(code, 1, why)),
            Ok(None) => skipped.push(cause(&format!("{basis}_ABSENT"), 0, "이 기준의 가격 없음")),
            Ok(Some((_, at))) if at <= d1_at_ns => skipped.push(cause(
                &format!("{basis}_NOT_NEWER"),
                at,
                "판정 일봉 마감보다 새롭지 않음",
            )),
            Ok(Some((price, at))) => match price.normalize_to(lane) {
                Ok(price) => return (price, basis, at, skipped),
                Err(_) => skipped.push(cause(
                    &format!("{basis}_FINER_THAN_LANE"),
                    i64::from(price.scale()),
                    format!(
                        "{} 을 일봉 축척 {lane} 으로 정확히 옮길 수 없음",
                        text(price)
                    ),
                )),
            },
        }
    }
    (d1_close, "D1_CLOSE", d1_at_ns, skipped)
}

/// FIX-1025 H1: the W1 ATR14 a weekly-stop package reads, as the runner reads it
/// (`discovery::weekly_atr`) — the completed weeks that began before the judged bar's week, at the
/// D1 ATR's scale. `Err` = which input is missing and why (the kernel records it unknown).
fn weekly_atr(
    scan: &LastBarScan,
    weeks: &[stock_data::bar::Bar],
    calendar: &dyn MarketCalendar,
    market: MarketId,
    atr_14: AtrValue,
) -> Result<AtrValue, String> {
    let judged = scan
        .bars
        .last()
        .ok_or_else(|| "판정한 일봉이 없어 주봉 ATR 을 낼 주를 정하지 못함".to_owned())?;
    let before = crate::composition::discovery::weeks_before(weeks, judged, calendar, market)
        .ok_or_else(|| "거래일 달력이 판정 일봉의 주를 몰라 주봉 ATR 을 내지 못함".to_owned())?;
    let atr = wilder_atr(before, 14)
        .map_err(|error| format!("주봉 ATR 계산이 거부됨 — {error}"))?
        .ok_or_else(|| {
            format!(
                "완료 주봉 {} 개 — 주봉 ATR14 에 15 개가 필요해 주봉 손절 폭 검사를 하지 못함",
                before.len()
            )
        })?;
    if atr.price_scale() != atr_14.price_scale() {
        return Err("주봉 가격 단위가 일봉과 달라 주봉 ATR 을 쓰지 않음".to_owned());
    }
    Ok(atr)
}

/// Why the factory drew no scenario, in the desk's words with the numbers it refused on (FIX-1025
/// E13: the kernel's own message is English and prints prices as structs).
fn refusal_words(refusal: &FactoryRefusal) -> String {
    let width = |entry: &Price, stop: &Price| {
        (entry.scale() == stop.scale())
            .then(|| Price::new(entry.raw() - stop.raw(), entry.scale()).ok())
            .flatten()
            .map_or_else(|| "—".to_owned(), text)
    };
    match refusal {
        FactoryRefusal::NoFactory => "패키지에 시나리오 생산자가 고정돼 있지 않음".to_owned(),
        FactoryRefusal::AmbiguousFactory { count } => {
            format!("패키지에 시나리오 생산자가 {count}개 고정돼 좌표를 정할 하나를 고를 수 없음")
        }
        FactoryRefusal::UnsupportedFactory { .. } => {
            "패키지가 고정한 시나리오 생산자를 이 빌드가 구현하지 않음".to_owned()
        }
        FactoryRefusal::UnsupportedLabel { coordinate, .. } => format!(
            "시나리오 생산자에 {} 좌표를 정하는 규칙이 없음",
            match *coordinate {
                "entry" => "진입",
                "stop" => "손절",
                "target" => "목표",
                "expiry" => "만료",
                _ => "이",
            }
        ),
        FactoryRefusal::CalendarMarketMismatch { .. } => {
            "거래일 달력이 다른 시장의 것이라 거래일을 셀 수 없음".to_owned()
        }
        FactoryRefusal::MixedScale { .. } => {
            "가격 단위가 서로 달라 시나리오를 그리지 않음".to_owned()
        }
        FactoryRefusal::NotPositive { .. } => "가격이 0 이하라 시나리오를 그리지 않음".to_owned(),
        FactoryRefusal::DegenerateEntry { breakout_level } => format!(
            "진입선 {} 이 호가 단위로 옮기면 0 이하",
            text(*breakout_level)
        ),
        FactoryRefusal::StaleBreakout { last, entry } => format!(
            "마지막 가격 {} 이 진입 {} 보다 10% 넘게 위 — 지난 돌파",
            text(*last),
            text(*entry)
        ),
        FactoryRefusal::EntryUnreachable { last, entry } => format!(
            "진입 {} 이 마지막 가격 {} 에서 닿을 거리 밖",
            text(*entry),
            text(*last)
        ),
        FactoryRefusal::ZoneAnchorMismatch { anchor, entry } => format!(
            "지지대를 고른 자리 {} 가 진입 {} 이 아님",
            text(*anchor),
            text(*entry)
        ),
        FactoryRefusal::SupportZoneInconsistent { .. } => {
            "지지대 하단 판정이 서로 맞지 않아 시나리오를 그리지 않음".to_owned()
        }
        FactoryRefusal::NoInvalidationStructure { .. } => {
            "진입 아래에 무효화선으로 쓸 지지 구조가 없음".to_owned()
        }
        FactoryRefusal::NoHardStopCushion => "패키지에 하드 손절 쿠션(ATR 배수)이 없음".to_owned(),
        FactoryRefusal::DegenerateStop { .. } => {
            "손절이 0 이하이거나 무효화선·진입 아래가 아님".to_owned()
        }
        FactoryRefusal::SetupNotLive { .. } => "이 셋업 쌍이 판정 봉에서 성립하지 않음".to_owned(),
        FactoryRefusal::StopTooWide {
            entry,
            hard_stop,
            cap_ppm,
        } => format!(
            "진입 {} − 손절 {} = {} 이 진입의 {}.{}% 를 넘어 진입하지 않음",
            text(*entry),
            text(*hard_stop),
            width(entry, hard_stop),
            cap_ppm / 10_000,
            (cap_ppm % 10_000) / 1_000
        ),
        FactoryRefusal::StopBeyondWeeklyRange {
            entry,
            hard_stop,
            bound,
        } => format!(
            "진입 {} − 손절 {} = {} 이 주봉 ATR 1.5 배 {} 보다 넓어 진입하지 않음",
            text(*entry),
            text(*hard_stop),
            width(entry, hard_stop),
            text(*bound)
        ),
        FactoryRefusal::CalendarUnknown { created_at_ns } => format!(
            "배포 설정의 거래일 달력이 판정 시각({}) 뒤 5번째 거래일까지 이어지지 않아 시나리오 만료 시각을 정하지 못함 — 달력 범위를 늘려야 함",
            crate::legacy_import::py::kst_text_or_raw(created_at_ns.div_euclid(1_000))
        ),
        FactoryRefusal::V2SourceMismatch { .. } => {
            "플레이북이 읽는 입력과 셋업 입력이 맞지 않음".to_owned()
        }
        FactoryRefusal::UnsupportedPlaybook { .. } => {
            "이 플레이북에는 셋업 시나리오(V2) 규칙이 없음".to_owned()
        }
        FactoryRefusal::MomAnchorStale { .. } => {
            "모멘텀 기준이 그 세션 마감 뒤에 관측됨".to_owned()
        }
        FactoryRefusal::Kernel(_) => "가격 계산 커널이 입력을 거부함".to_owned(),
    }
}

/// A price as text at its own scale.
fn text(price: Fixed) -> String {
    let scale = u32::from(price.scale());
    if scale == 0 {
        return price.raw().to_string();
    }
    let unit = 10_i64.pow(scale);
    let (raw, sign) = if price.raw() < 0 {
        (-price.raw(), "-")
    } else {
        (price.raw(), "")
    };
    format!(
        "{sign}{}.{:0width$}",
        raw / unit,
        raw % unit,
        width = scale as usize
    )
}

/// A setup line at the fact's precision (six decimals).
fn fact_price(value: f64) -> Option<Fixed> {
    let raw = (value * 1e6).round();
    (raw.is_finite() && raw.abs() < 9.0e18)
        .then(|| Fixed::new(raw as i64, 6).ok())
        .flatten()
}

/// The `nearest_setup` of a judged bar without a pair (module doc): the miss whose close is
/// nearest its entry line in ATR, with the guard that dropped it, or `NO_STRUCTURE`.
fn nearest_setup(misses: &[stock_data::screen::setups::SetupMiss]) -> Value {
    let Some(miss) = misses
        .iter()
        .filter(|miss| miss.atr.is_finite() && miss.atr > 0.0)
        .min_by(|a, b| a.distance_atr().abs().total_cmp(&b.distance_atr().abs()))
    else {
        return json!({
            "code": "NO_STRUCTURE",
            "text": "판정 봉까지 어느 쌍의 구조(베이스·박스·피벗·존)도 서지 않음",
        });
    };
    let missed = match miss.reason {
        "CLOSE_BELOW_X" => "종가가 무효선 X 아래 — 구조가 깨짐",
        "LOW_AT_H" => "판정 봉 저가가 손절선 H 에 닿음 — 그날 셋업이 무효",
        "BEYOND_CHASE_CAP" => "돌파선을 추격 상한 넘게 지나감 — 진입선이 이미 뒤에 있음",
        _ => "판정 가드에 걸림",
    };
    let round = |value: f64| (value * 100.0).round() / 100.0;
    json!({
        "code": "NEAREST_MISS",
        "setup": miss.setup,
        "timing": miss.timing.code(),
        "missed": miss.reason,
        "text": missed,
        "distance_atr": round(miss.distance_atr()),
        "entry": round(miss.entry),
        "invalidation": round(miss.invalidation),
        "hard_stop": round(miss.hard_stop),
        "close": round(miss.close),
        "misses": misses.len(),
    })
}

fn cause(code: &str, number: i64, text: impl Into<String>) -> Value {
    json!({"code": code, "number": number, "text": text.into()})
}

/// The block of the plan route (module doc, "Priority"): with a runner candidate's scenario
/// (`runner_first`), the runner's stands and nothing is computed here; else `compute`.
pub(crate) fn block_for(runner_first: bool, compute: impl FnOnce() -> Value) -> Value {
    if runner_first {
        return json!({
            "source": DESK_PATTERN,
            "rule": DESK_PATTERN_RULE,
            "status": "RUNNER_FIRST",
            "scenarios": [],
            "causes": [],
            "status_reason": "러너 후보 시나리오가 있어 그것을 먼저 보인다 — 종목 패턴 시나리오는 계산하지 않음",
        });
    }
    compute()
}

/// The block (module doc): `scan` the chart's last-bar verdict or why none, `newer` the prices
/// newer than its close by basis in order, given the judged day (module doc, "Last price"),
/// `packages` the active set's scenario packages, `calendar` the market's, `weeks` the instrument's
/// completed W1 bars on the same price basis (the weekly stop rule's ATR, FIX-1025 H1), `now_ns`
/// the request.
#[allow(clippy::too_many_arguments)]
pub(crate) fn desk_patterns(
    scan: Result<&LastBarScan, &(&'static str, i64, String)>,
    newer: impl FnOnce(chrono::NaiveDate) -> Vec<(&'static str, PriceRead)>,
    market: MarketId,
    instrument: &str,
    packages: &[ScenarioPackage<'_>],
    levels: Result<Option<&stock_strategy::runner_facts::RunnerConfluenceDoc>, &str>,
    calendar: &dyn MarketCalendar,
    weeks: &[stock_data::bar::Bar],
    now_ns: i64,
) -> Value {
    // The runner's bands, or why none (module doc, "levels").
    let (level_input, levels_block) = match levels {
        Ok(Some(doc)) if doc.quality == "HEALTHY" => (
            doc.level_input(),
            json!({
                "input": "RUNNER_CONFLUENCE",
                "bands": doc.bands.len(),
                // The nearest support band under the anchor (the company report's chart levels).
                "nearest_support": doc.bands.first().map(|band| json!({
                    "k": band.k, "lo": text(band.lo), "hi": text(band.hi), "state": band.state,
                })),
                "occurred_at_ns": doc.occurred_at_ns,
                "available_at_ns": doc.available_at_ns,
                "published_at_ns": doc.published_at_ns,
                "unreadable": doc.unreadable,
            }),
        ),
        Ok(Some(doc)) => (
            LevelInput::Absent,
            json!({"input": "ABSENT", "cause": format!("LEVEL_FACT_NOT_HEALTHY:{}", doc.quality)}),
        ),
        Ok(None) => (
            LevelInput::Absent,
            json!({"input": "ABSENT", "cause": "LEVEL_FACT_NOT_PUBLISHED"}),
        ),
        Err(why) => (
            LevelInput::Absent,
            json!({"input": "ABSENT", "cause": format!("LEVEL_FACT_UNREADABLE:{why}")}),
        ),
    };
    let mut block = json!({
        "source": DESK_PATTERN,
        "rule": DESK_PATTERN_RULE,
        "setup_rule": SETUP_RULE,
        "authority": "DISPLAY_ONLY",
        "status": "NONE",
        "scenarios": [],
        "causes": [],
        "levels": levels_block,
        "rounding": {"entry": "UP_BY_TIMING", "invalidation": "DOWN", "at": "the factory's tick grid"},
    });
    let scan = match scan {
        Ok(scan) => scan,
        Err((code, number, why)) => {
            block["causes"] = json!([cause(code, *number, why.clone())]);
            return block;
        }
    };
    let (Some(last), Some(day)) = (scan.bars.last(), scan.days.last()) else {
        block["causes"] = json!([cause("D1_HISTORY_SHORT", 0, "판정 봉 없음")]);
        return block;
    };
    let date = chrono::NaiveDate::from_num_days_from_ce_opt(*day + 719_163);
    let session = date.map(|date| session_interval(Timeframe::D1, calendar, date));
    let completed = match &session {
        Some(Ok(Some(interval))) => Some(interval.end_ns),
        _ => None,
    };
    block["as_of"] = json!(date.map(|date| date.to_string()));
    // The lane's trailing bars the verdict left out (regular-session volume not known yet —
    // `chart::setups::kernel_input`): `as_of` is then the last bar that has it.
    block["excluded_tail"] = if scan.excluded_tail == 0 {
        Value::Null
    } else {
        json!({
            "code": super::analysis::chart::setups::REGULAR_VOLUME_UNKNOWN,
            "bars": scan.excluded_tail,
        })
    };
    block["excluded_tail_blank_reason"] = if scan.excluded_tail == 0 {
        super::blank::not_applicable("마지막 봉까지 정규장 거래량이 있어 뺀 봉 없음")
    } else {
        Value::Null
    };
    block["last_price"] = json!(text(last.close()));
    block["last_price_basis"] = json!("D1_CLOSE");
    let (Some(date), Some(detected_at_ns)) = (date, completed) else {
        // Which of the three: the day number is no date, the calendar holds the day closed, or
        // it has no open/closed verdict for it (`KernelError::CalendarUnknown`).
        let why = match (date, &session) {
            (Some(date), Some(Ok(None))) => {
                format!("거래일 달력이 판정 봉 날짜 {date}를 휴장일로 실음")
            }
            (Some(date), _) => {
                format!("거래일 달력이 판정 봉 날짜 {date}의 개장 여부를 싣지 않음")
            }
            (None, _) => format!("판정 봉의 날짜 번호 {day}가 달력 날짜로 바뀌지 않음"),
        };
        block["causes"] = json!([cause("CALENDAR_UNKNOWN", 1, why)]);
        return block;
    };
    let (last_price, basis, at_ns, skipped) = pick_last_price(
        last.close(),
        detected_at_ns,
        newer(date),
        last.close().scale(),
    );
    block["last_price"] = json!(text(last_price));
    block["last_price_basis"] = json!(basis);
    block["last_price_at_ns"] = json!(at_ns);
    block["last_price_skipped"] = json!(skipped);
    let Some(atr_14) = wilder_atr(&scan.bars, 14).ok().flatten() else {
        block["causes"] = json!([cause(
            "D1_HISTORY_SHORT",
            i64::try_from(scan.bars.len()).unwrap_or(i64::MAX),
            "ATR14 을 셀 일봉이 모자람"
        )]);
        return block;
    };
    if scan.hits.is_empty() {
        block["causes"] = json!([cause(
            "NO_SETUP_MATCH",
            i64::try_from(SETUP_TIMINGS.len()).unwrap_or(i64::MAX),
            format!(
                "판정 봉({})에 맞는 셋업 쌍 없음 — {}개 쌍 판정",
                block["as_of"].as_str().unwrap_or("—"),
                SETUP_TIMINGS.len()
            )
        )]);
        // The verdict's own context (F4's adverse-filing feed), so a missing F4 states the
        // lake's cause (`EVENTS_UNSTATED` uncovered, `QUALITY_UNSTATED` covered).
        let (misses, absent) = stock_data::screen::setups::scan_explain_in(
            &scan.bars,
            &scan.days,
            stock_analysis::scan_setups::setup_money_floor(market.code()),
            &scan.context(),
        );
        block["nearest_setup"] = nearest_setup(&misses);
        // Why each setup that did not stand has no structure (SB-69 part 2): its first failed
        // precondition, a fixed code the desk words, with the numbers read.
        block["absent_setups"] = json!(
            absent
                .iter()
                .map(|absent| json!({
                    "setup": absent.setup,
                    "cause": absent.cause,
                    "detail": absent.detail,
                }))
                .collect::<Vec<_>>()
        );
        return block;
    }
    let mut scenarios = Vec::new();
    for geometry in scan.hits.iter() {
        let hit = &geometry.hit;
        let pair = (hit.setup, hit.timing);
        let mut row = json!({
            "setup": hit.setup,
            "timing": hit.timing.code(),
            "fired": hit.fired,
            "bucket": hit.bucket.code(),
        });
        let playbook = of_pair(hit.setup, hit.timing);
        row["playbook"] = json!(playbook.map(|p| p.code()));
        if playbook.and_then(|p| p.variant()).is_none() {
            row["status"] = json!("NO_SCENARIO");
            row["cause"] = cause(
                "UNSUPPORTED_PLAYBOOK",
                1,
                "PB-EVT 쌍은 플레이북 공장(V2)이 그리지 않음 — 러너는 V1 공장으로 그린다",
            );
            scenarios.push(row);
            continue;
        }
        let package = packages.iter().find(|(_, ir, rule, _)| {
            matches!(ScenarioFactory::of(ir), Ok(ScenarioFactory::SetupV2))
                && rule.pairs().contains(&pair)
        });
        let Some((strategy_id, ir, rule, _)) = package else {
            row["status"] = json!("NO_SCENARIO");
            row["cause"] = cause(
                "NO_V2_PACKAGE_FOR_PAIR",
                1,
                "활성 패키지 중 이 쌍을 덮는 플레이북(V2) 패키지가 없음",
            );
            scenarios.push(row);
            continue;
        };
        row["package"] = json!(format!("{strategy_id}@{}", ir.identity.version));
        let (Some(scope), Some(entry), Some(invalidation)) = (
            rule.scope_of(pair),
            fact_price(hit.entry),
            fact_price(hit.invalidation),
        ) else {
            row["status"] = json!("NO_SCENARIO");
            row["cause"] = cause("KERNEL_INPUT", 1, "셋업 선을 가격으로 옮길 수 없음");
            scenarios.push(row);
            continue;
        };
        // FIX-1025 H1: the W1 ATR14 a weekly-stop package reads, as the runner reads it
        // (`discovery::weekly_atr`): the weeks that began before the judged bar's week, at the D1
        // ATR's scale; none (too few weeks, a week the calendar cannot place) = recorded unknown.
        let weekly = weekly_stop_rule(ir);
        let (atr_w1, weekly_blank) = if weekly {
            match weekly_atr(scan, weeks, calendar, market, atr_14) {
                Ok(atr) => (Some(atr), None),
                Err(why) => (None, Some(why)),
            }
        } else {
            (None, None)
        };
        let inputs = V2Inputs {
            market,
            last_price,
            atr_14,
            atr_w1,
            source: V2Source::Setup {
                entry,
                invalidation,
                detected_at_ns,
                timing: hit.timing,
                // The runner's stage rule (`scan::after_breakout`) on the desk's daily bars.
                stage: if crate::composition::scan::after_breakout(
                    hit.setup,
                    hit.timing,
                    entry,
                    detected_at_ns,
                    &scan.bars,
                ) {
                    SetupStage::AfterBreakout
                } else {
                    SetupStage::First
                },
            },
            levels: level_input.clone(),
        };
        match setup_scenario_v2_at(
            ir,
            &scope,
            format!("desk:{instrument}:{scope}"),
            now_ns,
            &inputs,
            calendar,
        ) {
            Ok(drawn) => {
                let facts = &drawn.scenario.facts;
                row["status"] = json!("SCENARIO");
                row["variant"] = json!(drawn.variant.code());
                row["entry"] = json!(text(facts.entry_price));
                row["hard_stop"] = json!(facts.stop_price.map(text));
                row["invalidation"] = json!(facts.structure_floor.map(text));
                row["target"] = json!(facts.target_price.map(text));
                row["expiry_at_ns"] = json!(facts.expiry_at_ns);
                row["x_source"] = json!(drawn.x_source.code());
                row["stale_breakout"] = json!(drawn.stale_breakout);
                row["entry_unreachable"] = json!(drawn.entry_unreachable);
                // FIX-1025 H1: the weekly stop bound a V2-pinned package is held to, or why the
                // kernel recorded it unknown (no refusal).
                if weekly {
                    row["weekly_atr"] = json!(atr_w1.map(|atr| atr.stat()));
                    row["weekly_atr_blank_reason"] = json!(
                        drawn
                            .weekly_atr_unknown
                            .then(|| weekly_blank.clone())
                            .flatten()
                    );
                }
                row["ladder_legs"] = json!(
                    facts
                        .ladder_legs
                        .iter()
                        .map(|leg| text(*leg))
                        .collect::<Vec<_>>()
                );
            }
            Err(refusal) => {
                row["status"] = json!("NO_SCENARIO");
                row["cause"] = cause(refusal.code(), 1, refusal_words(&refusal));
            }
        }
        scenarios.push(row);
    }
    if scenarios.iter().any(|row| row["status"] == "SCENARIO") {
        block["status"] = json!("SCENARIOS");
    }
    block["scenarios"] = json!(scenarios);
    block
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use chrono::{Datelike, NaiveDate};
    use stock_data::bar::Bar;
    use stock_data::calendar::TradingDaySet;
    use stock_data::screen::setups::{
        Archetype, Bucket, GeometryHit, SetupGeometry, SetupHit, Timing,
    };
    use stock_strategy::ir::{NormalizedStrategyIr, RuntimeState};
    use stock_strategy::registry::policy::DiscoveryRule;

    use super::*;

    const S03S_120: &str =
        include_str!("../../../../strategies/packages/S03S_SWING_PULLBACK_BUY/1.2.0/strategy.toml");

    fn ir() -> NormalizedStrategyIr {
        let ctx = crate::packages::context(0).expect("context");
        stock_strategy::compile(S03S_120, &ctx)
            .expect("S03S 1.2.0 compiles")
            .frozen
            .ir
    }

    fn calendar() -> TradingDaySet {
        let (first, last) = (
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        );
        let open: BTreeSet<NaiveDate> = first
            .iter_days()
            .take_while(|day| *day <= last)
            .filter(|day| day.weekday().num_days_from_monday() < 5)
            .collect();
        TradingDaySet::kr(open, (first, last), "desk-pattern").expect("calendar")
    }

    /// Eighty weekday sessions to 2026-10-12, closes around 10,200 (ATR ≈ 200).
    fn scan(hits: Vec<GeometryHit>) -> LastBarScan {
        let days: Vec<NaiveDate> = NaiveDate::from_ymd_opt(2026, 6, 1)
            .unwrap()
            .iter_days()
            .take_while(|day| *day <= NaiveDate::from_ymd_opt(2026, 10, 12).unwrap())
            .filter(|day| day.weekday().num_days_from_monday() < 5)
            .collect();
        let days = &days[days.len() - 80..];
        let p = |raw: i64| Price::new(raw, 0).unwrap();
        let bars = days
            .iter()
            .enumerate()
            .map(|(k, day)| {
                let close = 10_200 + if k % 2 == 0 { 50 } else { -50 };
                let ts = day
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_nanos_opt()
                    .unwrap();
                Bar::new(
                    ts,
                    p(close),
                    p(close + 100),
                    p(close - 100),
                    p(close),
                    100_000,
                )
                .unwrap()
            })
            .collect();
        LastBarScan {
            bars,
            days: days
                .iter()
                .map(|day| {
                    i32::try_from((*day - NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days())
                        .unwrap()
                })
                .collect(),
            excluded_tail: 0,
            f4: None,
            hits: Arc::new(hits),
        }
    }

    fn c2_hit() -> GeometryHit {
        GeometryHit {
            hit: SetupHit {
                setup: "C2_EMA21_PULLBACK",
                archetype: Archetype::Pullback,
                playbook: "S03S",
                timing: Timing::LimitAtLine,
                entry: 10_000.0,
                invalidation: 9_700.0,
                hard_stop: 9_600.0,
                atr: 200.0,
                close: 10_150.0,
                fired: false,
                bucket: Bucket::Ready,
            },
            geometry: SetupGeometry {
                start: 0,
                as_of: 79,
                lines: Vec::new(),
                boxes: Vec::new(),
                pivots: Vec::new(),
            },
        }
    }

    /// 정민님 04:1x: a searched instrument the runner holds no candidate of gets the scenario its own
    /// pattern draws — the deployed V2 package of the pair, `source = DESK_PATTERN`, display only.
    #[test]
    fn a_non_candidate_gets_its_own_patterns_scenario() {
        let ir = ir();
        let rule = DiscoveryRule::of(ir.discovery.policy_ref.as_ref().unwrap()).unwrap();
        let packages = vec![("S03S_SWING_PULLBACK_BUY", &ir, rule, RuntimeState::Active)];
        let scan = scan(vec![c2_hit()]);
        let now = scan.bars.last().unwrap().ts_ns() + 86_400_000_000_000;
        let live = Price::new(10_100, 0).unwrap();
        let block = desk_patterns(
            Ok(&scan),
            |_| vec![("LIVE", Ok(Some((live, now))))],
            MarketId::Kr,
            "005930",
            &packages,
            Ok(None),
            &calendar(),
            &[],
            now,
        );
        assert_eq!(block["source"], DESK_PATTERN);
        assert_eq!(block["last_price_basis"], "LIVE");
        assert_eq!(block["last_price"], "10100");
        assert_eq!(block["authority"], "DISPLAY_ONLY");
        assert_eq!(block["status"], "SCENARIOS", "{block}");
        let row = &block["scenarios"][0];
        assert_eq!(row["status"], "SCENARIO", "{row}");
        assert_eq!(row["package"], "S03S_SWING_PULLBACK_BUY@1.2.0");
        assert_eq!(row["playbook"], "PB_PULL");
        assert_eq!(row["entry"], "10000");
    }

    /// No pair on the judged bar is a cause with the count judged, never a bare "no scenario".
    #[test]
    fn no_pair_says_why() {
        let ir = ir();
        let rule = DiscoveryRule::of(ir.discovery.policy_ref.as_ref().unwrap()).unwrap();
        let packages = vec![("S03S_SWING_PULLBACK_BUY", &ir, rule, RuntimeState::Active)];
        let scan = scan(Vec::new());
        let block = desk_patterns(
            Ok(&scan),
            |_| Vec::new(),
            MarketId::Kr,
            "005930",
            &packages,
            Ok(None),
            &calendar(),
            &[],
            0,
        );
        assert_eq!(block["status"], "NONE");
        assert_eq!(block["causes"][0]["code"], "NO_SETUP_MATCH");
        // Every setup that did not form says why (SB-69 part 2).
        let absent = block["absent_setups"].as_array().expect("absent setups");
        assert!(!absent.is_empty(), "{block}");
        assert!(absent.iter().all(|row| {
            row["cause"]
                .as_str()
                .is_some_and(|code| stock_data::screen::setups::ABSENT_CAUSES.contains(&code))
        }));
        assert_eq!(
            block["causes"][0]["number"],
            i64::try_from(SETUP_TIMINGS.len()).unwrap()
        );
    }

    /// Intraday the D1 close is yesterday's (lead 46): the first basis newer than the judged bar's
    /// session end and exact at the lane is drawn against — each one passed over says why.
    #[test]
    fn the_last_price_is_the_newest_after_the_close() {
        let p = |raw, scale| Price::new(raw, scale).unwrap();
        let (price, basis, at, skipped) = pick_last_price(
            p(10_200, 0),
            100,
            vec![
                ("LIVE", Ok(Some((p(103_505, 1), 300)))),
                ("M1_CLOSE", Ok(Some((p(10_300, 0), 200)))),
            ],
            0,
        );
        assert_eq!((price, basis, at), (p(10_300, 0), "M1_CLOSE", 200));
        assert_eq!(skipped[0]["code"], "LIVE_FINER_THAN_LANE");
        let (price, basis, _, skipped) = pick_last_price(
            p(10_200, 0),
            100,
            vec![
                ("LIVE", Ok(Some((p(10_400, 0), 90)))),
                ("M1_CLOSE", Ok(None)),
            ],
            0,
        );
        assert_eq!((price, basis), (p(10_200, 0), "D1_CLOSE"));
        assert_eq!(skipped[0]["code"], "LIVE_NOT_NEWER");
        assert_eq!(skipped[1]["code"], "M1_CLOSE_ABSENT");
    }

    /// A runner candidate's scenario comes first: nothing is computed for the desk.
    #[test]
    fn the_runners_scenario_comes_first() {
        let block = block_for(true, || panic!("computed although the runner holds one"));
        assert_eq!(block["status"], "RUNNER_FIRST");
        let computed = block_for(false, || json!({"status": "NONE"}));
        assert_eq!(computed["status"], "NONE");
    }

    /// SB-69: no pair on the judged bar names the miss nearest its entry in ATR, with the
    /// guard it missed; none stood is `NO_STRUCTURE`.
    #[test]
    fn the_nearest_miss_names_its_setup_and_the_condition_it_missed() {
        use stock_data::screen::setups::{SetupMiss, Timing};
        let miss = |setup: &'static str, close: f64, reason: &'static str| SetupMiss {
            setup,
            timing: Timing::LineCross,
            entry: 100.0,
            invalidation: 95.0,
            hard_stop: 93.0,
            close,
            atr: 4.0,
            reason,
        };
        let block = super::nearest_setup(&[
            miss("A2_BOX_BREAKOUT", 112.0, "BEYOND_CHASE_CAP"),
            miss("A3_VCP", 94.0, "CLOSE_BELOW_X"),
        ]);
        assert_eq!(block["code"], "NEAREST_MISS");
        assert_eq!(block["setup"], "A3_VCP");
        assert_eq!(block["missed"], "CLOSE_BELOW_X");
        assert_eq!(block["distance_atr"], -1.5);
        assert_eq!(block["misses"], 2);
        assert_eq!(super::nearest_setup(&[])["code"], "NO_STRUCTURE");
    }

    /// SB-55: the block reads the runner's published bands of a healthy fact; a fact of another
    /// quality, none published, or an unreadable one is no level input, and says which.
    #[test]
    fn the_levels_are_the_runners_published_bands_or_why_none() {
        use stock_strategy::runner_facts::{
            CONFLUENCE_CAPABILITY, ConfluenceBand, RUNNER_STRUCTURE_CONFLUENCE_SCHEMA,
            RunnerConfluenceDoc,
        };
        let ir = ir();
        let rule = DiscoveryRule::of(ir.discovery.policy_ref.as_ref().unwrap()).unwrap();
        let packages = vec![("S03S_SWING_PULLBACK_BUY", &ir, rule, RuntimeState::Active)];
        let scan = scan(vec![c2_hit()]);
        let now = scan.bars.last().unwrap().ts_ns() + 86_400_000_000_000;
        let doc = |quality: &str| RunnerConfluenceDoc {
            schema: RUNNER_STRUCTURE_CONFLUENCE_SCHEMA.to_owned(),
            capability: CONFLUENCE_CAPABILITY.to_owned(),
            instrument_id: "005930".to_owned(),
            market: "KR".to_owned(),
            route: "derived".to_owned(),
            provider: "HOST".to_owned(),
            occurred_at_ns: 1,
            available_at_ns: 1,
            ingested_at_ns: 1,
            revision: 0,
            quality: quality.to_owned(),
            anchor: Some(Price::new(10_000, 0).unwrap()),
            bands: vec![ConfluenceBand {
                k: 1,
                lo: Price::new(9_800, 0).unwrap(),
                hi: Price::new(9_900, 0).unwrap(),
                strength: 1_000,
                evidence_n: 2,
                state: "TESTED".to_owned(),
                tfs: "D1".to_owned(),
            }],
            unreadable: Vec::new(),
            published_at_ns: 2,
            playbook_zone: None,
        };
        let read = |levels: Result<Option<&RunnerConfluenceDoc>, &str>| {
            desk_patterns(
                Ok(&scan),
                |_| Vec::new(),
                MarketId::Kr,
                "005930",
                &packages,
                levels,
                &calendar(),
                &[],
                now,
            )["levels"]
                .clone()
        };
        let healthy = doc("HEALTHY");
        let levels = read(Ok(Some(&healthy)));
        assert_eq!(levels["input"], "RUNNER_CONFLUENCE", "{levels}");
        assert_eq!(levels["bands"], 1);
        let stale = doc("STALE");
        assert_eq!(
            read(Ok(Some(&stale)))["cause"],
            "LEVEL_FACT_NOT_HEALTHY:STALE"
        );
        assert_eq!(read(Ok(None))["cause"], "LEVEL_FACT_NOT_PUBLISHED");
        assert_eq!(
            read(Err("no table"))["cause"],
            "LEVEL_FACT_UNREADABLE:no table"
        );
    }

    /// S03S 1.2.0 re-pinned to `SWING_INVALIDATION_LADDER_V2` — the weekly stop rule (FIX-1025 H1).
    fn v2_ir() -> NormalizedStrategyIr {
        let weekly = S03S_120.replacen(
            r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V1""#,
            r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V2""#,
            1,
        );
        assert_ne!(weekly, S03S_120, "the tranche pin must really be replaced");
        let ctx = crate::packages::context(0).expect("context");
        stock_strategy::compile(&weekly, &ctx)
            .expect("S03S 1.2.0 on the V2 ladder compiles")
            .frozen
            .ir
    }

    /// Thirty completed weeks before the judged bar's week (2026-10-12), each `range` wide around
    /// 10,200 — W1 ATR14 = `range`; one more bar in the judged week, which is never read.
    fn weeks(range: i64) -> Vec<Bar> {
        let p = |raw: i64| Price::new(raw, 0).unwrap();
        let monday = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        (0..=30)
            .rev()
            .map(|back| {
                let day = monday - chrono::Duration::weeks(back);
                let ts = day
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp_nanos_opt()
                    .unwrap();
                // The judged week's own bar is wild: reading it would refuse every scenario.
                let half = if back == 0 { 5_000 } else { range / 2 };
                Bar::new(
                    ts,
                    p(10_200),
                    p(10_200 + half),
                    p(10_200 - half),
                    p(10_200),
                    500_000,
                )
                .unwrap()
            })
            .collect()
    }

    /// FIX-1025 H1 on the desk: a V2-pinned package's scenario reads the W1 ATR of the weeks
    /// before the judged week, as the runner does. Wide weeks hold E − H inside 1.5 W1 ATR (the
    /// scenario stands, the ATR shown); narrow weeks put it beyond (no entry, the cause in Korean
    /// with the numbers); no weeks = recorded unknown with which input is missing — and a V1 pin
    /// never reads the weeks.
    #[test]
    fn a_v2_pinned_scenario_is_held_to_one_and_a_half_weekly_atr() {
        let scan = scan(vec![c2_hit()]);
        let now = scan.bars.last().unwrap().ts_ns() + 86_400_000_000_000;
        let draw = |ir: &NormalizedStrategyIr, weeks: &[Bar]| {
            let rule = DiscoveryRule::of(ir.discovery.policy_ref.as_ref().unwrap()).unwrap();
            let packages = vec![("S03S_SWING_PULLBACK_BUY", ir, rule, RuntimeState::Active)];
            desk_patterns(
                Ok(&scan),
                |_| Vec::new(),
                MarketId::Kr,
                "005930",
                &packages,
                Ok(None),
                &calendar(),
                weeks,
                now,
            )["scenarios"][0]
                .clone()
        };
        let v2 = v2_ir();
        assert!(weekly_stop_rule(&v2));

        let wide = draw(&v2, &weeks(4_000));
        assert_eq!(wide["status"], "SCENARIO", "{wide}");
        let (entry, stop): (i64, i64) = (
            wide["entry"].as_str().unwrap().parse().unwrap(),
            wide["hard_stop"].as_str().unwrap().parse().unwrap(),
        );
        assert!(
            entry - stop > 150,
            "E − H {} must exceed 1.5 × 100",
            entry - stop
        );
        let atr = wide["weekly_atr"].as_f64().expect("the W1 ATR shown");
        assert!(
            (atr - 4_000.0).abs() < 1.0,
            "W1 ATR14 of 4,000-wide weeks: {atr}"
        );
        assert_eq!(wide["weekly_atr_blank_reason"], Value::Null);

        let narrow = draw(&v2, &weeks(100));
        assert_eq!(narrow["status"], "NO_SCENARIO", "{narrow}");
        assert_eq!(narrow["cause"]["code"], "SCENARIO_STOP_BEYOND_WEEKLY_RANGE");
        let said = narrow["cause"]["text"].as_str().unwrap();
        assert!(said.contains("주봉 ATR 1.5 배 150"), "{said}");
        assert!(said.contains(&format!("진입 {entry}")), "{said}");

        let none = draw(&v2, &[]);
        assert_eq!(
            none["status"], "SCENARIO",
            "unknown is recorded, never a refusal: {none}"
        );
        assert_eq!(none["weekly_atr"], Value::Null);
        assert!(
            none["weekly_atr_blank_reason"]
                .as_str()
                .is_some_and(|why| why.contains("완료 주봉 0 개")),
            "{none}"
        );

        // The V1 pin: off the weekly rule, the narrow weeks change nothing.
        let v1 = draw(&ir(), &weeks(100));
        assert_eq!(v1["status"], "SCENARIO", "{v1}");
        assert!(v1.get("weekly_atr").is_none(), "{v1}");
    }
}
