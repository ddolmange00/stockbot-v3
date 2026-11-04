//! One instrument's earnings schedule beside the consensus tab (`ui.instrument_overview.v1`
//! `section=consensus` → `data.earnings_events`, OVERHAUL-1103 O-17 · the stock detail's 소식
//! cells, 정민님 2026-11-03): the market's earnings events file
//! (`data/state/earnings_events/<M>.json`, `earnings_events.v1`,
//! [`stock_strategy::playbook::earnings`]) — the one source the runner's entry gate reads — for
//! the one instrument asked: its next event from the market-local day on (day, hour, source,
//! whether the day is an estimate, the fiscal quarter, the EPS · revenue consensus of the read, the
//! source's own words) with the calendar days to it, the consensus of that event as each stored
//! read stated it (oldest first) and the last reported quarters against their consensus.
//!
//! Read on request, read-only, nothing computed but the calendar days (the event's day less the
//! market-local date of the request — KR Asia/Seoul, US America/New_York) and whether the read is
//! older than the file's own `stale_after_days`. A file not written yet, one that does not read, an
//! instrument the file does not hold or no event from today on is `null` with why — never "no
//! earnings" (AGENTS §3).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_strategy::playbook::earnings::{EarningsEvent, EarningsFile, file_path};

use super::Instrument;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;

/// `source.files[].name` of the file.
pub const SOURCE: &str = "earnings_events";

/// Why the file is absent (`MISSING`).
pub const MISSING_WHY: &str =
    "실적 일정 파일 없음 — desk-collect 의 earnings_events 첫 실행 전 (실적이 없다는 뜻이 아님)";

fn rfc3339_ns(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(1_000))
}

/// The market-local calendar date at `now_ns`.
fn local_date(market: &str, now_ns: i64) -> NaiveDate {
    let market = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(now_ns.div_euclid(1_000))
        .unwrap_or_default()
        .with_timezone(&stock_data::calendar::market_tz(market))
        .date_naive()
}

/// One event as served, the calendar days from `today` beside it.
fn event_json(event: &EarningsEvent, today: NaiveDate) -> Value {
    let mut out = json!({
        "date": event.date.format("%Y-%m-%d").to_string(),
        "days": (event.date - today).num_days(),
        "hour": event.hour.code(),
        "hour_text": event.hour.ko(),
        "source": event.source.code(),
        "estimated": event.estimated,
        "fiscal": event.fiscal,
        "eps_estimate": event.eps_estimate,
        "revenue_estimate": event.revenue_estimate,
        "detail": event.detail,
    });
    let source = event.source.code();
    blank::reason_nulls(&mut out, |key| match key {
        "fiscal" => blank::not_applicable(format!("{source} 일정에 회계 분기가 적혀 있지 않음")),
        "eps_estimate" | "revenue_estimate" => {
            blank::not_applicable(if source == "FINNHUB_CALENDAR" {
                "Finnhub 일정 행에 이 컨센서스가 없음".to_string()
            } else {
                format!("{source} 일정은 컨센서스를 싣지 않음 (Finnhub 미장 일정만)")
            })
        }
        "detail" => blank::not_applicable(format!("{source} 일정에 원문 설명 없음")),
        _ => blank::unjudgeable(format!("실적 일정 행에 {key} 없음"), SOURCE, "값 없음"),
    });
    out
}

/// A file's `(length, modification time)`.
type Stamp = (u64, Option<SystemTime>);

/// The parsed files by path, each with the stamp it was read at: a market's file (thousands of
/// names) is parsed again only when its length or modification time moved, not on every detail
/// opened.
static PARSED: LazyLock<Mutex<HashMap<PathBuf, (Stamp, Arc<EarningsFile>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The file at `path` stamped `stamp`, parsed (from the cache when the stamp is the same).
fn parsed(path: &Path, stamp: Stamp) -> Result<Arc<EarningsFile>, String> {
    let kept = PARSED.lock().ok().and_then(|map| {
        map.get(path)
            .filter(|(at, _)| *at == stamp)
            .map(|(_, file)| Arc::clone(file))
    });
    if let Some(file) = kept {
        return Ok(file);
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let file = Arc::new(EarningsFile::parse(&text)?);
    if let Ok(mut map) = PARSED.lock() {
        map.insert(path.to_path_buf(), (stamp, Arc::clone(&file)));
    }
    Ok(file)
}

/// The market's earnings events file below `root` from the shared parse cache (`Ok(None)` = not
/// written yet) — the AI judgement's earnings line reads the same file (OVERHAUL-1103 O-17b).
///
/// # Errors
///
/// The file does not read or parse, in words.
pub fn market_file(root: &Path, market: &str) -> Result<Option<Arc<EarningsFile>>, String> {
    let path = file_path(&root.join("data").join("state"), market);
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    parsed(&path, (meta.len(), meta.modified().ok())).map(Some)
}

/// OVERHAUL-1103 O-17b (lead 11-04: the KR chart's earnings cell said "정보 없음" with a DART IR day
/// in the file while the US cell showed): the instrument's next event of the market's earnings
/// events file as an `upcoming_earnings` value — the cell's own words (`event_date`, `hour` as
/// `bmo` · `amc` · `dmh`, `eps_estimate`, `revenue_estimate`) with `source`, `source_words`,
/// `estimated` and `fiscal`; the first reacting event (announced, or a 잠정실적 pattern day) from the
/// market-local day on, else the first estimate. `None` = no file, the instrument not held, or no
/// event from today on — the stored cell's own reason then stands.
#[must_use]
pub fn upcoming_of(root: &Path, inst: &Instrument, now_ns: i64) -> Option<Value> {
    use stock_strategy::playbook::earnings::EarningsHour;
    let file = market_file(root, inst.market).ok()??;
    let row = file.instruments.get(&inst.symbol)?;
    let today = local_date(inst.market, now_ns);
    let ahead = || row.events.iter().filter(|event| event.date >= today);
    let event = ahead()
        .find(|event| event.reacts())
        .or_else(|| ahead().next())?;
    let hour = match event.hour {
        EarningsHour::Bmo => Some("bmo"),
        EarningsHour::Amc => Some("amc"),
        EarningsHour::During => Some("dmh"),
        EarningsHour::Unknown => None,
    };
    let source = event.source.code();
    let mut out = json!({
        "event_date": event.date.format("%Y-%m-%d").to_string(),
        "hour": hour,
        "eps_estimate": event.eps_estimate,
        "revenue_estimate": event.revenue_estimate,
        "source": source,
        "source_words": event.source.ko(),
        "estimated": event.estimated,
        "fiscal": event.fiscal,
        "from": SOURCE,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "hour" => blank::not_applicable(format!("{source} 일정에 발표 시각 구분 없음 (날짜만)")),
        "eps_estimate" | "revenue_estimate" => {
            blank::not_applicable(if source == "FINNHUB_CALENDAR" {
                "Finnhub 일정 행에 이 컨센서스가 없음".to_owned()
            } else {
                format!(
                    "{source} 일정은 컨센서스를 싣지 않음 (약관상 쓸 수 있는 국장 컨센서스 원천 없음)"
                )
            })
        }
        _ => blank::not_applicable(format!("{source} 일정에 {key} 없음")),
    });
    Some(out)
}

/// Why the rule's expectation has no verdict (`RuleExpectation::weak` `None`).
pub const RULE_NO_INPUT: &str =
    "RULE_EXPECTATION_NO_INPUT 지난 실적 반응도 발표 전 20세션 주가도 없어 규칙 기대치를 판단하지 않음";

/// The served past reactions' risk and the rule's expectation of `row` (OVERHAUL-1103 O-17b):
/// the same values the AI bundle states and the runner reads.
fn expectation_json(
    file: &EarningsFile,
    row: &stock_strategy::playbook::earnings::InstrumentEarnings,
    market: &str,
) -> Value {
    let rule = stock_strategy::playbook::earnings::rule_expectation(row, market);
    let risk = row.reaction_risk(market);
    let risk_json = risk.as_ref().map(|risk| {
        let mut out = json!({
            "gap_downs": risk.gap_downs,
            "measured": risk.measured,
            "p_big_gap_down_pct": risk.p_big_gap_down_pct,
            "words": risk.words(),
        });
        blank::reason_nulls(&mut out, |_| {
            blank::not_applicable("측정상 확률은 미장 · 지난 반응 4번 측정일 때만 (국장 표본 작음)")
        });
        out
    });
    let reactions: Vec<Value> = row
        .reactions
        .iter()
        .map(|reaction| {
            let mut out = json!({
                "filed": reaction.filed.format("%Y-%m-%d").to_string(),
                "hour": reaction.hour.code(),
            });
            if let Some(day) = reaction.session {
                out["session"] = json!(day.format("%Y-%m-%d").to_string());
            }
            match (reaction.gap_atr, &reaction.unmeasured) {
                (Some(gap), _) => out["gap_atr"] = json!(gap),
                (None, why) => out["unmeasured"] = json!(why.clone().unwrap_or_default()),
            }
            out
        })
        .collect();
    let mut out = json!({
        "reaction_risk": risk_json,
        "reactions": reactions,
        "change_20d_pct": row.change_20d.map(|(_, pct)| pct),
        "rule_expectation": {
            "weak": rule.weak,
            "verdict": rule.verdict_ko(),
            "reasons": rule.reasons,
        },
        // O-17b: the industry's reporters this season (a fact; no gate reads it).
        "sector_season": stock_strategy::playbook::earnings::sector_season(file, &row.symbol)
            .ok()
            .map(|read| read.words()),
    });
    if out["sector_season"].is_null()
        && let Err(why) = stock_strategy::playbook::earnings::sector_season(file, &row.symbol)
    {
        out["sector_season_blank_reason"] = blank::not_applicable(why);
    }
    // Every null of the block carries its reason (`blank::reasonless_nulls`).
    if out["rule_expectation"]["weak"].is_null() {
        out["rule_expectation"]["weak_blank_reason"] = blank::not_applicable(RULE_NO_INPUT);
    }
    let no_reactions = row.reactions_blank.clone();
    blank::reason_nulls(&mut out, |key| match key {
        "reaction_risk" => blank::not_applicable(
            no_reactions
                .clone()
                .unwrap_or_else(|| "측정된 지난 실적 반응 없음".to_owned()),
        ),
        "change_20d_pct" => blank::not_applicable("일봉 부족 또는 수정주가 단절".to_owned()),
        _ => blank::unjudgeable(format!("실적 일정 행에 {key} 없음"), SOURCE, "값 없음"),
    });
    out
}

/// `(earnings_events, earnings_events_blank_reason, source file)` of `inst` at `now_ns`.
pub fn read(root: &Path, inst: &Instrument, now_ns: i64) -> (Value, Value, SourceFile) {
    let rel = format!("data/state/earnings_events/{}.json", inst.market);
    let path = file_path(&root.join("data").join("state"), inst.market);
    let entry = |status: SourceStatus, why: Option<String>, mtime: Option<String>| SourceFile {
        name: SOURCE,
        path: rel.clone(),
        mtime,
        status,
        blank_reason: why,
    };
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Value::Null,
                blank::not_ready(MISSING_WHY, None, None, ""),
                entry(SourceStatus::Missing, Some(MISSING_WHY.into()), None),
            );
        }
        Err(error) => {
            let why = "실적 일정 파일을 읽지 못함".to_string();
            return (
                Value::Null,
                blank::error(why.clone(), SOURCE, &error.to_string(), None),
                entry(
                    SourceStatus::Unreadable,
                    Some(format!("{why} — {error}")),
                    None,
                ),
            );
        }
    };
    let modified = meta.modified().ok();
    let mtime = modified
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|at| i64::try_from(at.as_micros()).ok())
        .and_then(rfc3339_micros);
    let file = match parsed(&path, (meta.len(), modified)) {
        Ok(file) if file.market == inst.market => file,
        Ok(file) => {
            let why = format!(
                "실적 일정 파일의 시장이 {} — {} 이 아님",
                file.market, inst.market
            );
            return (
                Value::Null,
                blank::unjudgeable(why.clone(), SOURCE, "다른 시장"),
                entry(SourceStatus::Unreadable, Some(why), mtime),
            );
        }
        Err(error) => {
            let why = "실적 일정 파일이 earnings_events.v1 이 아님".to_string();
            return (
                Value::Null,
                blank::error(why.clone(), SOURCE, &error, None),
                entry(
                    SourceStatus::Unreadable,
                    Some(format!("{why} — {error}")),
                    mtime,
                ),
            );
        }
    };
    let ok = entry(SourceStatus::Ok, None, mtime);
    let problem = file.source_problem();
    let Some(row) = file.instruments.get(&inst.symbol) else {
        let why = match &problem {
            Some(problem) => format!(
                "실적 일정 파일에 {} 없음 — 원천 {problem} (실적이 없다는 뜻이 아님)",
                inst.symbol
            ),
            None => format!(
                "실적 일정 파일에 {} 없음 — 생산자가 이 종목의 일정 원천 행을 찾지 못함 (실적이 없다는 뜻이 아님)",
                inst.symbol
            ),
        };
        return (
            Value::Null,
            blank::unjudgeable(why, SOURCE, "종목 없음"),
            ok,
        );
    };
    let today = local_date(inst.market, now_ns);
    let stale = (now_ns - row.read_at_ns) / 86_400_000_000_000 > file.stale_after_days;
    let read_at = rfc3339_ns(row.read_at_ns);
    let upcoming: Vec<Value> = row
        .events
        .iter()
        .filter(|event| event.date >= today)
        .map(|event| event_json(event, today))
        .collect();
    let next = upcoming.first().cloned().unwrap_or(Value::Null);
    let revisions: Vec<Value> = row
        .revisions
        .iter()
        .map(|read| {
            let mut out = json!({
                "read_day": read.read_day.format("%Y-%m-%d").to_string(),
                "eps_estimate": read.eps_estimate,
                "revenue_estimate": read.revenue_estimate,
            });
            blank::reason_nulls(&mut out, |key| {
                blank::not_applicable(format!("이 날 읽은 일정에 {key} 없음"))
            });
            out
        })
        .collect();
    let reported: Vec<Value> = row
        .reported
        .iter()
        .map(|quarter| {
            let mut out = json!({
                "period": quarter.period,
                "actual": quarter.actual,
                "estimate": quarter.estimate,
                "surprise_pct": quarter.surprise_pct,
            });
            blank::reason_nulls(&mut out, |key| {
                blank::not_applicable(format!("저장된 분기 실적 행에 {key} 없음"))
            });
            out
        })
        .collect();
    let mut out = json!({
        "today": today.format("%Y-%m-%d").to_string(),
        "read_day": row.read_day.format("%Y-%m-%d").to_string(),
        "read_at": read_at,
        "stale": stale,
        "stale_after_days": file.stale_after_days,
        "produced_at": rfc3339_ns(file.produced_at_ns),
        "source_problem": problem,
        "next": next,
        "upcoming": upcoming,
        "revisions": revisions,
        "reported": reported,
        "reported_at": row.reported_at_ns.and_then(rfc3339_ns),
    });
    let market = inst.market;
    blank::reason_nulls(&mut out, |key| match key {
        "next" => blank::not_applicable(format!(
            "{} 이후 예정된 실적 일정이 파일에 없음 — 마지막 읽기 {} (실적이 없다는 뜻이 아님)",
            today.format("%Y-%m-%d"),
            row.read_day.format("%Y-%m-%d")
        )),
        "source_problem" => blank::not_applicable("원천 모두 읽음"),
        "reported_at" => blank::not_applicable(if market == "US" {
            "지난 분기 실적(Finnhub /stock/earnings)을 아직 읽지 않음"
        } else {
            "국장 일정 파일은 지난 분기 서프라이즈를 싣지 않음 (미장 Finnhub 만)"
        }),
        _ => blank::unjudgeable(format!("실적 일정 행에 {key} 없음"), SOURCE, "값 없음"),
    });
    // OVERHAUL-1103 O-17b: the past reactions and the rule's expectation (the AI bundle's values).
    out["expectation"] = expectation_json(&file, row, market);
    (out, Value::Null, ok)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_strategy::playbook::earnings::{
        EarningsEvent, EarningsFile, EarningsHour, EarningsSource, InstrumentEarnings, SCHEMA,
    };

    use super::*;

    fn event(date: &str, hour: EarningsHour, source: EarningsSource) -> EarningsEvent {
        EarningsEvent {
            date: NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("day"),
            hour,
            source,
            estimated: !matches!(source, EarningsSource::DartIr),
            reaction_proxy: false,
            window_from: None,
            window_to: None,
            fiscal: None,
            eps_estimate: None,
            revenue_estimate: None,
            detail: None,
        }
    }

    /// OVERHAUL-1103 O-17b (lead 11-04, 팬오션): the chart's empty `upcoming_earnings` takes the
    /// file's next event — an IR day before a periodic estimate, its hour in the cell's words; a
    /// name with only an estimate takes it, the hour blank with why; a name the file does not hold,
    /// and no file, give none (the stored cell's reason stands).
    #[test]
    fn the_next_event_of_the_file_fills_an_empty_upcoming_earnings() {
        let root = std::env::temp_dir().join(format!("upcoming-of-{}", std::process::id()));
        let row = |symbol: &str, events: Vec<EarningsEvent>| InstrumentEarnings {
            symbol: symbol.to_owned(),
            read_day: NaiveDate::from_ymd_opt(2026, 11, 4).expect("day"),
            read_at_ns: 1,
            events,
            revisions: vec![],
            reported: vec![],
            reported_at_ns: None,
            reactions: vec![],
            reactions_blank: None,
            change_20d: None,
        };
        let mut instruments = BTreeMap::new();
        instruments.insert(
            "028670".to_owned(),
            row(
                "028670",
                vec![
                    event("2026-11-06", EarningsHour::During, EarningsSource::DartIr),
                    event(
                        "2026-11-14",
                        EarningsHour::Unknown,
                        EarningsSource::KrPeriodicDeadline,
                    ),
                ],
            ),
        );
        instruments.insert(
            "000660".to_owned(),
            row(
                "000660",
                vec![event(
                    "2026-11-14",
                    EarningsHour::Unknown,
                    EarningsSource::KrPeriodicDeadline,
                )],
            ),
        );
        let file = EarningsFile {
            schema: SCHEMA.to_owned(),
            market: "KR".to_owned(),
            produced_at_ns: 1,
            stale_after_days: 3,
            sources: vec![],
            instruments,
            reaction_sources: vec![],
            sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
            inputs: BTreeMap::new(),
        };
        let path = file_path(&root.join("data").join("state"), "KR");
        std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
        std::fs::write(&path, serde_json::to_string(&file).expect("json")).expect("write");
        // 2026-11-04 12:00 KST.
        let now_ns = 1_793_761_200_000_000_000;
        let inst = |symbol: &str| Instrument {
            market: "KR",
            symbol: symbol.to_owned(),
        };
        let pan = upcoming_of(&root, &inst("028670"), now_ns).expect("an event");
        assert_eq!(pan["event_date"], "2026-11-06");
        assert_eq!(pan["hour"], "dmh");
        assert_eq!(pan["source"], "DART_IR");
        assert_eq!(pan["estimated"], false);
        let hynix = upcoming_of(&root, &inst("000660"), now_ns).expect("an estimate");
        assert_eq!(hynix["event_date"], "2026-11-14");
        assert!(hynix["hour"].is_null());
        assert!(hynix["hour_blank_reason"].is_object(), "{hynix}");
        assert_eq!(hynix["estimated"], true);
        assert!(upcoming_of(&root, &inst("005930"), now_ns).is_none());
        assert!(upcoming_of(&root.join("absent"), &inst("028670"), now_ns).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
