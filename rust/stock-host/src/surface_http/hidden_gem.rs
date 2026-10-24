//! The `STRATEGY.md` §3-2 HIDDEN_GEM side of the 종목 발굴 screen
//! (`ui.screener.v1` `markets.<M>.discover`, joined in `discover.rs`): the
//! inputs as the producer last wrote them (`acc_inputs.v1`,
//! `data/state/acc_inputs/<MARKET>/`, `composition/acc_inputs.rs`) and the
//! four conditions **as the Rust kernel judges them** (`stock_strategy::
//! accumulate`) — the screen computes nothing.
//!
//! The snapshot shown is the latest one produced at or before the tick. It is
//! judged for the decision date `max(today in the market's zone, as_of + 1
//! day)` with the snapshot's `as_of_date` as the last trading day before it —
//! the day the runtime grades it for (`composition/derive_acc.rs`), so the
//! screen and the runner agree; the date is stated (`decision_date`).
//!
//! ④ 차트 (대표님 확정 2026-09-27) is the runner's own judgement
//! (`derive_acc::chart_of`) over the same completed daily bars
//! (`scenario::history_with`, the boot backfill) for **every** instrument the
//! screen lists — computed once per daily-bar generation set and market-local
//! date, off the materializer thread ([`ChartBook`]), never per request. Until
//! the first batch of a market is done, ④ says so; a newer generation is judged
//! in the background while the last batch stays shown (each part dated by its
//! latest bar). A grade (`A` | `B` | `C`) is the kernel's, shown only when no
//! open condition can change it.
//!
//! Every condition carries its parts' evidence (`stock_strategy::accumulate::
//! Part`): value, source, as-of; the ① parts take the statements' filing and
//! period end from the snapshot (`AccSnapshot::statements`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::{Days, NaiveDate};
use serde_json::{Map, Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_strategy::accumulate::{self, DecisionDay, Evaluation, Input, Part, Reading, Verdict};
use stock_strategy::registry::store::ActiveSet;

use super::briefing::market_trading_date;
use super::envelope::SourceFile;
use super::runtime::RuntimeConfig;
use crate::composition::acc_inputs::{AccInputBook, AccSnapshot, Statements};
use crate::composition::derive_acc;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// Repository-relative directory of the snapshots.
pub const ACC_INPUTS_DIR: &str = "data/state/acc_inputs";
/// The producer's preferred-share → issuer link source (`ingest_acc_inputs.py`).
pub const LINK_SOURCE: &str = "krx_isin_issuer_link";
/// Where a snapshot written before 2026-10-21 starts the whole pair table in
/// that source's `detail`.
const LINK_PAIRS: &str = " · 우선주<발행사";
/// Instruments per daily-history read of the ④ batch (one bar store at a time
/// — the desk's memory, 2026-10-21 04:50 OOM).
pub const CHART_CHUNK: usize = 1_000;
/// How often a market's daily-bar generation set is re-listed (ns).
const CHART_CHECK_NS: i64 = 60_000_000_000;

/// The book over `root`'s snapshot directory.
pub fn book(root: &Path) -> AccInputBook {
    AccInputBook::new(Some(root.join(ACC_INPUTS_DIR)))
}

fn market_id(market: &str) -> MarketId {
    if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The latest snapshot of `market` produced at or before `now_us`.
pub fn latest<'b>(book: &'b AccInputBook, market: &str, now_us: i64) -> Option<&'b AccSnapshot> {
    book.held(market_id(market))
        .iter()
        .rev()
        .find(|s| s.produced_at_ns / 1_000 <= now_us)
        .map(|s| s.as_ref())
}

/// `source.files` entry of one market's folder.
pub fn file(book: &AccInputBook, market: &str, now_us: i64) -> SourceFile {
    let path = format!("{ACC_INPUTS_DIR}/{market}");
    let name = if market == "US" {
        "acc_inputs_us"
    } else {
        "acc_inputs_kr"
    };
    match latest(book, market, now_us) {
        Some(snapshot) => SourceFile {
            name,
            path,
            mtime: rfc3339_micros(snapshot.produced_at_ns / 1_000),
            status: SourceStatus::Ok,
            blank_reason: None,
        },
        None => SourceFile {
            name,
            path,
            mtime: None,
            status: SourceStatus::Missing,
            blank_reason: Some(format!(
                "꿀종목 입력 자료 없음 — 꿀종목 입력 수집 작업({market})이 아직 돌지 않음"
            )),
        },
    }
}

// ── ④ for every listed instrument ───────────────────────────────────────────

/// One finished ④ batch of a market.
#[derive(Debug)]
pub struct ChartBatch {
    /// `<local date>|<D1 generation set>|<instruments asked>`.
    pub key: String,
    /// The market-local date it was judged on.
    pub date: NaiveDate,
    /// Instrument → ④ as `derive_acc::chart_of` reads it.
    pub readings: BTreeMap<String, Reading>,
    /// Why the whole batch could not be judged (no deployment, …).
    pub refused: Option<String>,
    /// A daily-history read that failed, with the instruments it held.
    pub failures: Vec<String>,
}

#[derive(Debug, Default)]
struct ChartSlot {
    done: Option<Arc<ChartBatch>>,
    running: Option<String>,
    checked_ns: i64,
}

/// ④ of every instrument the screen lists, per market (module doc).
#[derive(Clone, Debug, Default)]
pub struct ChartBook {
    slots: Arc<Mutex<BTreeMap<&'static str, ChartSlot>>>,
}

impl ChartBook {
    /// The last finished batch of `market`, and whether a newer one is running.
    pub fn batch(&self, market: MarketId) -> (Option<Arc<ChartBatch>>, bool) {
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.get(market.code()).map_or((None, false), |slot| {
            (slot.done.clone(), slot.running.is_some())
        })
    }

    /// Waits until no batch runs, at most `timeout` (a test reading a settled
    /// screen); whether none runs.
    pub fn settle(&self, timeout: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        loop {
            let running = self
                .slots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .values()
                .any(|slot| slot.running.is_some());
            if !running {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Starts the batch of `market` over `wanted` when the deployment's daily
    /// bars, the date or the instruments changed since the last one (checked
    /// at most every [`CHART_CHECK_NS`]); judged on its own thread. Without a
    /// deployment the batch is refused at once, with the reason.
    pub fn refresh(
        &self,
        runtime: &RuntimeConfig,
        market: MarketId,
        wanted: &BTreeSet<String>,
        now_ns: i64,
    ) {
        {
            let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            let slot = slots.entry(market.code()).or_default();
            if slot.running.is_some()
                || (slot.done.is_some() && now_ns.saturating_sub(slot.checked_ns) < CHART_CHECK_NS)
            {
                return;
            }
            slot.checked_ns = now_ns;
        }
        let date = local_datetime(now_ns, market_tz(market)).date_naive();
        let (shadow, _) = match super::outlook::shadow(runtime) {
            Ok(found) => found,
            Err(reason) => {
                let key = format!("refused|{reason}");
                let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
                let slot = slots.entry(market.code()).or_default();
                if slot.done.as_ref().is_none_or(|done| done.key != key) {
                    slot.done = Some(Arc::new(ChartBatch {
                        key,
                        date,
                        readings: BTreeMap::new(),
                        refused: Some(reason),
                        failures: Vec::new(),
                    }));
                }
                return;
            }
        };
        let key = format!(
            "{date}|{:?}|{}",
            super::outlook::generations(shadow.lake_root(), market),
            wanted.len()
        );
        {
            let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            let slot = slots.entry(market.code()).or_default();
            if slot.done.as_ref().is_some_and(|done| done.key == key) || slot.running.is_some() {
                return;
            }
            slot.running = Some(key.clone());
        }
        let config_path = runtime
            .shadow_configs
            .first()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let instruments: Vec<String> = wanted.iter().cloned().collect();
        let slots = Arc::clone(&self.slots);
        let job_key = key.clone();
        let spawned = std::thread::Builder::new()
            .name("screener-chart".to_string())
            .spawn(move || {
                let batch = judge_charts(&shadow, &config_path, market, &instruments, now_ns);
                let mut slots = slots.lock().unwrap_or_else(PoisonError::into_inner);
                let slot = slots.entry(market.code()).or_default();
                slot.done = Some(Arc::new(ChartBatch {
                    key: job_key,
                    date,
                    ..batch
                }));
                slot.running = None;
            });
        if let Err(error) = spawned {
            let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            let slot = slots.entry(market.code()).or_default();
            slot.running = None;
            slot.done = Some(Arc::new(ChartBatch {
                key,
                date,
                readings: BTreeMap::new(),
                refused: Some(format!("차트 일괄 판정 스레드를 띄우지 못함 — {error}")),
                failures: Vec::new(),
            }));
        }
    }
}

/// ④ of `instruments`, [`CHART_CHUNK`] at a time, each chunk read as the
/// runner's boot backfill reads it (`scenario::history_with`) and judged by
/// `derive_acc::chart_batch`.
fn judge_charts(
    shadow: &crate::shadow_config::ShadowConfig,
    config_path: &str,
    market: MarketId,
    instruments: &[String],
    now_ns: i64,
) -> ChartBatch {
    // No package's lane depth: the store's D1 capacity is the capability
    // registry's (≥ the chart's 252 sessions).
    let none = ActiveSet {
        revision: 0,
        held: Default::default(),
        members: BTreeMap::new(),
    };
    let mut readings = BTreeMap::new();
    let mut failures = Vec::new();
    for chunk in instruments.chunks(CHART_CHUNK) {
        let set: BTreeSet<String> = chunk.iter().cloned().collect();
        let judged = super::scenario::history_with(
            shadow,
            config_path.to_string(),
            &none,
            market,
            set,
            now_ns,
        )
        .and_then(|history| {
            derive_acc::chart_batch(
                &history.store,
                market,
                chunk.iter().map(String::as_str),
                now_ns,
            )
            .map_err(|error| error.to_string())
        });
        match judged {
            Ok(found) => readings.extend(found.into_iter().map(|(code, (r, _))| (code, r))),
            Err(error) => failures.push(format!(
                "{} ~ {} {}종목: {error}",
                chunk.first().map_or("", String::as_str),
                chunk.last().map_or("", String::as_str),
                chunk.len()
            )),
        }
    }
    ChartBatch {
        key: String::new(),
        date: local_datetime(now_ns, market_tz(market)).date_naive(),
        readings,
        refused: None,
        failures,
    }
}

/// ④ of `code` from the market's batch, or why there is none.
fn chart_reading(batch: Option<&ChartBatch>, running: bool, code: &str) -> Reading {
    let unknown = |why: String| {
        Reading::new(Verdict::Unknown).with(
            Part::new("chart", "차트", Verdict::Unknown, why).from(&["bars.d1"], "완료 일봉"),
        )
    };
    match batch {
        None if running => unknown(
            "완료 일봉 차트 일괄 판정 계산 중(러너와 같은 판정 함수 · 첫 배치)".to_string(),
        ),
        None => unknown("완료 일봉 차트 일괄 판정이 아직 시작되지 않음".to_string()),
        Some(batch) => {
            if let Some(reason) = &batch.refused {
                return unknown(format!("차트 일괄 판정 불가 — {reason}"));
            }
            match batch.readings.get(code) {
                Some(reading) => reading.clone(),
                None if batch.failures.is_empty() => {
                    unknown("차트 일괄 판정에 이 종목이 없음(배치 뒤 목록에 들어옴)".to_string())
                }
                None => unknown(format!(
                    "일봉 이력 읽기 실패 — {}",
                    batch.failures.join("; ")
                )),
            }
        }
    }
}

/// The batch's head for the block: its date, size and state.
pub fn chart_head(charts: &ChartBook, market: MarketId) -> Value {
    let (batch, running) = charts.batch(market);
    match batch {
        None => json!({
            "status": if running { "RUNNING" } else { "NOT_STARTED" },
            "judged_on": null,
            "judged_on_blank_reason": if running {
                "완료 일봉 차트 일괄 판정 계산 중(첫 배치)"
            } else {
                "완료 일봉 차트 일괄 판정이 아직 시작되지 않음"
            },
            "instruments": 0,
        }),
        Some(batch) => {
            let mut head = json!({
                "status": if batch.refused.is_some() {
                    "REFUSED"
                } else if batch.failures.is_empty() {
                    "OK"
                } else {
                    "PARTIAL"
                },
                "judged_on": batch.date.to_string(),
                "instruments": batch.readings.len(),
                "refreshing": running,
            });
            if let Some(reason) = &batch.refused {
                head["reason"] = json!(reason);
            }
            if !batch.failures.is_empty() {
                head["failures"] = json!(batch.failures);
            }
            head
        }
    }
}

// ── the judged snapshot ─────────────────────────────────────────────────────

/// One market's snapshot as the kernel judges it on the screen's decision day.
pub struct Judged<'b> {
    pub snapshot: &'b AccSnapshot,
    pub decision_date: NaiveDate,
    /// Instrument → its evaluation (the snapshot's instruments and the extra
    /// codes asked — an instrument the snapshot does not list has every input
    /// missing).
    pub evaluations: BTreeMap<String, Evaluation>,
}

/// The latest snapshot of `market` judged for the screen's decision day, over
/// its instruments and `extra`, with ④ from the batch — or why not.
pub fn judge<'b>(
    book: &'b AccInputBook,
    charts: &ChartBook,
    market: &str,
    now_us: i64,
    extra: &BTreeSet<String>,
) -> Result<Judged<'b>, String> {
    let Some(snapshot) = latest(book, market, now_us) else {
        return Err(format!(
            "꿀종목 입력 스냅샷 없음 — 생산자 ingest_acc_inputs --market {market} 가 아직 쓰지 않음"
        ));
    };
    let today = market_trading_date(market, now_us)
        .and_then(|text| NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok());
    let after = snapshot.as_of_date.checked_add_days(Days::new(1));
    let Some(date) = today.max(after) else {
        return Err("판정일을 정할 수 없음(시계)".to_string());
    };
    let day = DecisionDay {
        date,
        previous_session: snapshot.as_of_date,
    };
    let (batch, running) = charts.batch(market_id(market));
    let codes: BTreeSet<&str> = snapshot
        .instruments()
        .chain(extra.iter().map(String::as_str))
        .collect();
    let evaluations = codes
        .into_iter()
        .map(|code| {
            let chart = chart_reading(batch.as_deref(), running, code);
            (
                code.to_string(),
                accumulate::evaluate(&snapshot.inputs(code), &chart, day),
            )
        })
        .collect();
    Ok(Judged {
        snapshot,
        decision_date: date,
        evaluations,
    })
}

impl Judged<'_> {
    /// `{id, as_of_date, produced_at, instruments, decision_date}`.
    pub fn head(&self) -> Value {
        json!({
            "id": self.snapshot.id,
            "as_of_date": self.snapshot.as_of_date.to_string(),
            "produced_at": rfc3339_micros(self.snapshot.produced_at_ns / 1_000),
            "instruments": self.snapshot.len(),
            "decision_date": self.decision_date.to_string(),
        })
    }

    /// The producer's own source runs (the KRX issuer-link source's `detail`
    /// as its one count line, [`source_detail`]).
    pub fn sources(&self) -> Value {
        Value::Array(
            self.snapshot
                .sources
                .iter()
                .map(|s| {
                    json!({
                        "source_id": s.source_id,
                        "status": s.status,
                        "detail": source_detail(&s.source_id, s.detail.as_deref()),
                    })
                })
                .collect(),
        )
    }

    /// What has no source in this market for every instrument, and which
    /// source would make it exist.
    pub fn unsupported(&self) -> Value {
        let defaults = self.snapshot.defaults();
        let mut out = Map::new();
        for (name, why) in [
            ("financials", reason_of(&defaults.financials)),
            ("coverage", reason_of(&defaults.coverage)),
            ("turnover", reason_of(&defaults.turnover)),
            ("buybacks", reason_of(&defaults.catalyst.buybacks)),
            ("insider", reason_of(&defaults.catalyst.insider)),
            ("flows", reason_of(&defaults.catalyst.flows)),
            ("earnings", reason_of(&defaults.catalyst.earnings)),
            ("disclosures", reason_of(&defaults.disclosures)),
        ] {
            if let Some(why) = why {
                out.insert(name.to_string(), json!(why));
            }
        }
        Value::Object(out)
    }

    /// One condition of `code` with its parts' evidence (module doc).
    pub fn condition(&self, code: &str, reading: &Reading) -> Value {
        let statements = self.snapshot.statements(code);
        json!({
            "verdict": reading.verdict.code(),
            "parts": reading.parts.iter().map(|p| part(p, statements)).collect::<Vec<_>>(),
        })
    }
}

/// One part as the screen shows it: an absent as-of is left out (never a
/// `null`); a ① part names the statements it read.
fn part(part: &Part, statements: Option<&Statements>) -> Value {
    let mut out = json!({
        "id": part.id,
        "part": part.part,
        "verdict": part.verdict.code(),
        "value": part.value,
        "inputs": part.inputs,
        "source": part.source,
    });
    let mut as_of = part.as_of;
    if part.inputs.iter().any(|i| i == "financials")
        && let Some(s) = statements
    {
        out["source"] = json!(format!(
            "{} · {} 기말 · 제출 {} · {}",
            part.source, s.period_end, s.available_date, s.source_id
        ));
        as_of = Some(s.period_end);
    }
    if let Some(day) = as_of {
        out["as_of"] = json!(day.to_string());
    }
    out
}

/// Files of `market` the book refused.
pub fn refused(book: &AccInputBook, market: &str) -> Value {
    let prefix = format!("{market}/");
    Value::Array(
        book.refused()
            .iter()
            .filter(|(name, _)| name.starts_with(&prefix))
            .map(|(name, why)| json!({"file": name, "reason": why}))
            .collect(),
    )
}

/// A source's `detail` as the screen shows it. The issuer-link source of a
/// snapshot written before 2026-10-21 carries every pair and code list (the
/// full text stays in the snapshot file); the screen gets its counts in the
/// producer's current line: `우선주 연결 N · 발행사 미확인 M · 발행사 보통주
/// 불명 K (KRX 표본 D)`. Any other detail is shown as written.
pub fn source_detail(source_id: &str, detail: Option<&str>) -> Option<String> {
    let detail = detail?;
    if source_id != LINK_SOURCE || !detail.contains(LINK_PAIRS) {
        return Some(detail.to_string());
    }
    // The old line: `표준코드 발행체 · 표본 D · 연결 N · 발행사 스냅샷에 없음 M [...] ·
    // 발행사 보통주 불명 K [...] · 우선주<발행사 P<I ...`.
    let after = |label: &str| -> Option<String> {
        let rest = detail.split_once(label)?.1;
        let value: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        (!value.is_empty()).then_some(value)
    };
    match (
        after(" · 연결 "),
        after("발행사 스냅샷에 없음 "),
        after("발행사 보통주 불명 "),
    ) {
        (Some(linked), Some(absent), Some(unknown)) => Some(format!(
            "우선주 연결 {linked} · 발행사 미확인 {absent} · 발행사 보통주 불명 {unknown}{}",
            after("표본 ")
                .map(|day| format!(" (KRX 표본 {day})"))
                .unwrap_or_default()
        )),
        // Not the line this reader knows: everything before the pair table,
        // without the bracketed code lists.
        _ => {
            let head = detail.split(LINK_PAIRS).next().unwrap_or(detail);
            let mut out = String::with_capacity(head.len());
            let mut depth = 0_u32;
            for c in head.chars() {
                match c {
                    '[' => depth += 1,
                    ']' => depth = depth.saturating_sub(1),
                    _ if depth == 0 => out.push(c),
                    _ => {}
                }
            }
            Some(out.split_whitespace().collect::<Vec<_>>().join(" "))
        }
    }
}

/// An input every instrument takes from the snapshot's defaults as
/// unsupported, and why.
fn reason_of<T>(input: &Input<T>) -> Option<String> {
    match input {
        Input::Unsupported(why) => Some(why.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_issuer_link_detail_is_one_count_line_on_the_screen() {
        let old = concat!(
            "표준코드 발행체 · 표본 2026-10-19 · 연결 113 · 발행사 스냅샷에 없음 1 ['0220WL']",
            " · 발행사 보통주 불명 0 [] · 우선주<발행사 000087<000080 000105<000100"
        );
        assert_eq!(
            source_detail(LINK_SOURCE, Some(old)).as_deref(),
            Some("우선주 연결 113 · 발행사 미확인 1 · 발행사 보통주 불명 0 (KRX 표본 2026-10-19)")
        );
        // The producer's current line, and any other source, pass as written.
        let new = "우선주 연결 113 · 발행사 미확인 1 · 발행사 보통주 불명 0 (KRX 표본 2026-10-19)";
        assert_eq!(source_detail(LINK_SOURCE, Some(new)).as_deref(), Some(new));
        assert_eq!(
            source_detail("dart_list", Some("정기 2 · 우선주<발행사 x")).as_deref(),
            Some("정기 2 · 우선주<발행사 x")
        );
        assert_eq!(source_detail(LINK_SOURCE, None), None);
        // An unknown shape keeps its head without the code lists.
        assert_eq!(
            source_detail(
                LINK_SOURCE,
                Some("어떤 줄 ['A', 'B'] 끝 · 우선주<발행사 1<2")
            )
            .as_deref(),
            Some("어떤 줄 끝")
        );
    }

    #[test]
    fn without_a_deployment_the_chart_batch_is_refused_at_once_with_the_reason() {
        let charts = ChartBook::default();
        let wanted = BTreeSet::from(["005930".to_string()]);
        charts.refresh(&RuntimeConfig::default(), MarketId::Kr, &wanted, 1);
        let (batch, running) = charts.batch(MarketId::Kr);
        assert!(!running, "no thread without a deployment");
        let batch = batch.expect("a refused batch");
        assert!(
            batch
                .refused
                .as_deref()
                .is_some_and(|r| r.contains("--shadow-config"))
        );
        let reading = chart_reading(Some(&batch), false, "005930");
        assert_eq!(reading.verdict, Verdict::Unknown);
        assert!(
            reading.notes[0].contains("차트 일괄 판정 불가"),
            "{:?}",
            reading.notes
        );
        assert_eq!(chart_head(&charts, MarketId::Kr)["status"], "REFUSED");
    }

    #[test]
    fn a_batch_reading_is_the_instruments_own_and_a_missing_one_says_why() {
        let met = Reading::new(Verdict::Met).with(Part::new(
            "chart.box",
            "80거래일 박스",
            Verdict::Met,
            "박스",
        ));
        let batch = ChartBatch {
            key: "k".into(),
            date: NaiveDate::from_ymd_opt(2026, 10, 21).expect("date"),
            readings: BTreeMap::from([("005930".to_string(), met.clone())]),
            refused: None,
            failures: vec!["000001 ~ 000999 999종목: 읽기 실패".into()],
        };
        assert_eq!(chart_reading(Some(&batch), false, "005930"), met);
        let other = chart_reading(Some(&batch), false, "000660");
        assert!(
            other.notes[0].contains("일봉 이력 읽기 실패 — 000001 ~ 000999"),
            "{other:?}"
        );
        assert!(chart_reading(None, true, "005930").notes[0].contains("계산 중"));
    }
}
