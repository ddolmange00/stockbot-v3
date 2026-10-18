//! The US cross-sectional core screen (`core_screen.v1`, market `US`) — the port of
//! `scripts/run_us_core_screen.py` and `stockbot/strategies/us_core_screen.py` (removed with this
//! port; the golden they produced is `tests/fixtures/us_core_screen_parity.json`).
//!
//! One run, `stock-analysis core-screen --market US`:
//!
//! 1. inputs from disk — the universe master (`<data>/state/us_universe_master.json`), the day
//!    cache of the US sector and cap sources (sector + USD market cap,
//!    `<us observe>/universe/`[`crate::compute::us_reference_cache`]: the NASDAQ screener's
//!    `nasdaq_screener.json`, or after the T4.12 switch `us_open_reference.json` — SEC SIC sectors
//!    and SEC count × KIS close caps; a cache dated before the screen's session is refused), the SEC
//!    compact facts the Python collector stores (`<us observe>/sec_facts/<SYMBOL>.json`, its receipt's
//!    `refresh_date` = `value_asof`) and the lake `D1` bars (`bars/market=US/tf=D1`), read here — the
//!    520-session × ~5,600-name panel never crosses into Python;
//! 2. the screen as the Python computed it, rule for rule and float for float: the listing date is
//!    the latest **completed** NYSE session (no back-dating option, as before — the facts cache has no
//!    point-in-time history); E/P, B/P (market-cap denominators), GP/A, OCF/A (total-asset
//!    denominators) behind the PIT gate `period_filed ≤ session`; 12-1 momentum anchored on the
//!    exchange calendar (`[t-252, t-21]`, ±5 sessions, ≥ 175 bars; a `|ln| ≥ 0.4` jump only names the
//!    omission); the 60-session median `close × volume`; percentiles inside a sector of ≥ 10 names
//!    (≥ 30 market-wide; ties share the average rank; a degenerate cross-section ranks nobody), the
//!    available-weight family mean, the 0.35 / 0.35 / 0.20 composite, the display flags, the realized
//!    exposure and the notes;
//! 3. the document validated as `CoreScreenSnapshot.from_dict` would (a contract violation fails the
//!    run, as the Python constructor raised) and written through [`crate::core_screen::put`] — the
//!    text is `json.dumps(snapshot.to_dict(), ensure_ascii=False)` byte for byte, so every reader
//!    (`CoreScreenSnapshot.from_dict`, the US CORE rebalance, the desk) sees nothing change;
//! 4. the forward register + settle ([`crate::us_core_screen_forward`]) on the same JSON ledger.
//!
//! Unknown never becomes 0: a missing input leaves its axis `None` with the reason in
//! `blank_reasons`, and a symbol short of two families is an exclusion with its reasons.
//! Network 0, credentials 0, orders 0.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{Days, NaiveDate};
use stock_data::bars_ingest::panel::{DailyPanel, ticks_to_f64};
use stock_data::calendar::{MarketCalendar, UsRuleCalendar};
use stock_domain::market::MarketId;

use crate::core_screen::{self, PutOutcome};
use crate::daily_view::read_daily_panel;
use crate::py_compat::{
    Dumps, PyDict, PyValue, loads, median, py_fixed, py_float, py_round, py_strip, py_sum,
};
use crate::us_core_screen_forward::{self as forward, Settled};

/// The market this screen covers.
pub const MARKET: &str = "US";
/// The document schema.
pub const SCHEMA: &str = "core_screen.v1";

/// The axes (file keys), in the producer's order: E/P, B/P, GP/A, OCF/A, 12-1 momentum.
pub const US_AXES: [&str; 5] = [
    "earnings_yield_ttm",
    "book_to_price",
    "gross_profit_to_assets",
    "operating_cash_flow_to_assets",
    "momentum_12_1",
];
/// The families, in the producer's order.
pub const US_FAMILIES: [&str; 3] = ["value", "quality", "momentum"];
/// Axis indexes of each family (value = E/P + B/P, quality = GP/A + OCF/A, momentum = 12-1).
const FAMILY_AXES: [&[usize]; 3] = [&[0, 1], &[2, 3], &[4]];
/// The exposure buckets (`ALL_EXPOSURES`).
pub const EXPOSURES: [&str; 3] = ["price_yield", "quality_non_price", "momentum"];
/// The design axis this screen cannot compute (asset growth needs two balance sheets).
pub const MISSING_DESIGN_AXES: [&str; 1] = ["investment_asset_growth_0.10"];
/// `|ln(close / previous)|` from which an adjacent-session move is named a corporate-action jump.
pub const CORPORATE_ACTION_LOG_RETURN_LIMIT: f64 = 0.4;
/// Calendar days scanned for the session axis (≈ 368 sessions; 253 are needed).
pub const CALENDAR_LOOKBACK_DAYS: u64 = 520;
/// The calendar revision this run's session verdicts come from.
const CALENDAR_REVISION: &str = "nyse-rule7.2+adhoc";

const BASIS_SECTOR: &str = "SECTOR";
const BASIS_MARKET: &str = "MARKET";
const BASIS_SECTOR_WITH_MARKET_FALLBACK: &str = "SECTOR_WITH_MARKET_FALLBACK";
const FLAG_STALE_FISCAL: &str = "stale_fiscal_vintage";
const FLAG_TTM_INCOMPLETE: &str = "ttm_incomplete";
const FLAG_BP_EQUITY_NEWER: &str = "bp_equity_newer_than_anchor";
const FLAG_THIN_LIQUIDITY: &str = "thin_liquidity";

/// The snapshot notes the producer always writes.
pub const SNAPSHOT_NOTES: [&str; 10] = [
    "us_scout/us_scan 랭킹·family_pctiles·candidate 주입 0(forward 측정 전 — 단타/스윙 진입 경로는 이 점수를 모른다).",
    "소비자 1곳(W7·2026-09-05~) = 미장 CORE 슬리브 월 1회 리밸런스(stockbot/shared/manage/us_core_rebalance.py → us_core_book.json · shadow 반사실 체결 · 실주문 0). 그 레인은 이 스냅샷의 상위 N 을 등가중으로 담고, 등재 거래일이 체결일보다 **앞선** 스냅샷만 쓴다(look-ahead 차단 = us_core_book.UsCoreFill.screen_asof 계약).",
    "재무 = SEC companyfacts 정본 TTM(직전 FY + 당기 누적 - 전년 동기 누적). 분기 ×4 외삽 없음.",
    "퀄리티 = GP/A·OCF/A 정본(분모 = 총자산 → 가격과 무관). KR 1층의 ROE·OP/P 프록시와 다르다.",
    "모멘텀 = 12-1 skip-month(t-252~t-21) — us_scout 와 같은 창. 미장은 가격 제한폭이 없으므로 대형 갭만으로 기업행동을 단정해 봉이나 모멘텀을 누락시키지 않는다.",
    "설계 노출 = 가격yield 38.9% · 가격무관 퀄리티 38.9% · 모멘텀 22.2%(설계 의도 39/39/22) = effective_axis_exposure. **이 단면이 실제로 무엇에 노출됐나는 realized_axis_exposure** (결측 축을 반영한 실현 기여)가 정본이다 — 둘은 결측률만큼 갈린다.",
    "복합점수는 percentile 가중평균(0~100)이지 기대수익률이 아니다.",
    "PIT — 앵커 기간 filing 접수일이 등재 세션보다 늦은 종목은 재무 축을 쓰지 않는다(financials_filed_after_session 사유로 남는다).",
    "family 가중·표본 하한·모멘텀 최소봉은 KR 1층에서 가져온 **미측정 출발점**이며 us_core_screen_forward 표본이 쌓인 뒤 보정 대상이다.",
    "유동성 = 최근 60 완료 세션의 일 거래대금(close×volume) 중앙값(USD) — 점수·등재 하한이 아닌 표시 축이며, 미장 체결 가능성 하드컷은 스캔의 20일 평균 ADV 하한 (US_SCAN_MIN_ADV_USD)이 계속 소유한다.",
];

/// The snapshot's last note: where the sector came from ([`crate::compute::us_reference_label`]).
pub fn sector_note() -> &'static str {
    if crate::compute::us_reference_is_screener() {
        "섹터 = NASDAQ screener 12분류 라벨(코드 체계가 없어 sector_code 도 같은 라벨이다)."
    } else {
        "섹터 = SEC SIC 코드를 선언 표(config/us_sic_sector.v1.json)로 옮긴 12분류 라벨(sector_code 도 같은 라벨이다 — SIC 코드는 섹터가 아니라 세부 업종의 코드다)."
    }
}

/// The screen's parameters (`UsCoreScreenParams`; every value an unmeasured starting point taken
/// from the KR first layer, recalibrated once the forward ledger has samples).
#[derive(Clone, Debug, PartialEq)]
pub struct UsCoreScreenParams {
    /// Momentum window start, sessions back (`t-252`).
    pub momentum_start_days: usize,
    /// Momentum window end, sessions back (`t-21`, the skipped month).
    pub momentum_end_days: usize,
    /// Sessions an anchor bar may lag its calendar anchor.
    pub momentum_anchor_tolerance_days: usize,
    /// Minimum bars inside the momentum window.
    pub momentum_min_bars: usize,
    /// Sessions of the dollar-volume window.
    pub liquidity_window_days: usize,
    /// Minimum bars for the dollar-volume median.
    pub liquidity_min_bars: usize,
    /// Minimum sector size for a sector percentile.
    pub min_sector_group: usize,
    /// Minimum market-wide sample for a percentile.
    pub min_market_obs: usize,
    /// Minimum live families for a ranked row.
    pub min_families: usize,
    /// Length of the listed top prefix.
    pub top_n: usize,
    /// Days between the fiscal period end and the price date from which the row is stale.
    pub stale_fiscal_days: i64,
    /// Dollar-volume median below which the row carries `thin_liquidity` (display only).
    pub thin_liquidity_usd: f64,
    /// Momentum missing rate above which the notes state the realized exposure.
    pub max_momentum_missing_rate: f64,
    /// Family weights (value, quality, momentum).
    pub weights: [f64; 3],
}

impl Default for UsCoreScreenParams {
    fn default() -> UsCoreScreenParams {
        UsCoreScreenParams {
            momentum_start_days: 252,
            momentum_end_days: 21,
            momentum_anchor_tolerance_days: 5,
            momentum_min_bars: 175,
            liquidity_window_days: 60,
            liquidity_min_bars: 30,
            min_sector_group: 10,
            min_market_obs: 30,
            min_families: 2,
            top_n: 50,
            stale_fiscal_days: 275,
            thin_liquidity_usd: 10e6,
            max_momentum_missing_rate: 0.2,
            weights: [0.35, 0.35, 0.20],
        }
    }
}

impl UsCoreScreenParams {
    /// Completed sessions one screen needs (the longer of the momentum and liquidity windows).
    pub fn required_trading_days(&self) -> usize {
        (self.momentum_start_days + 1).max(self.liquidity_window_days)
    }
}

/// Where a run reads and writes.
#[derive(Clone, Debug)]
pub struct ScreenPaths {
    /// The canonical lake (`<data>/lake/canonical`, the `D1` bars).
    pub canonical_lake: PathBuf,
    /// The analysis lake (`<data>/lake/analysis`, where the screen is stored).
    pub analysis_lake: PathBuf,
    /// `<data>/state` (`us_universe_master.json`).
    pub state_dir: PathBuf,
    /// `<data>/us/observe` (`sec_facts/`, `universe/<`[`crate::compute::us_reference_cache`]`>`).
    pub observe_dir: PathBuf,
    /// `<data>/us/learning` (`us_core_screen_forward.json`).
    pub learning_dir: PathBuf,
}

impl ScreenPaths {
    /// The paths below one data root, as the data job lays them out.
    pub fn under(data_root: &Path) -> ScreenPaths {
        ScreenPaths {
            canonical_lake: data_root.join("lake").join("canonical"),
            analysis_lake: data_root.join("lake").join("analysis"),
            state_dir: data_root.join("state"),
            observe_dir: data_root.join("us").join("observe"),
            learning_dir: data_root.join("us").join("learning"),
        }
    }
}

/// How a run behaves.
#[derive(Clone, Debug)]
pub struct ScreenOptions {
    /// Length of the listed top prefix (`--top-n`).
    pub top_n: usize,
    /// Rows printed after the summary (`--print-top`, 0 = none).
    pub print_top: usize,
    /// Store the screen only; leave the forward ledger alone (`--skip-forward`).
    pub skip_forward: bool,
}

impl Default for ScreenOptions {
    fn default() -> ScreenOptions {
        ScreenOptions {
            top_n: UsCoreScreenParams::default().top_n,
            print_top: 20,
            skip_forward: false,
        }
    }
}

/// Why a run did not complete.
#[derive(Debug)]
pub enum ScreenError {
    /// An input was absent, unreadable or broke its contract (exit 2).
    Input(String),
    /// The lake or the ledger could not be written (exit 3).
    Write(String),
}

impl ScreenError {
    /// The process exit code (`stock-analysis` convention: 2 input, 3 write).
    pub fn exit_code(&self) -> u8 {
        match self {
            ScreenError::Input(_) => 2,
            ScreenError::Write(_) => 3,
        }
    }

    /// The message.
    pub fn message(&self) -> &str {
        match self {
            ScreenError::Input(text) | ScreenError::Write(text) => text,
        }
    }
}

/// What one run did.
#[derive(Debug)]
pub struct ScreenRun {
    /// The `core_screen.v1` text handed to the lake.
    pub document: String,
    /// The lake's account of the write.
    pub put: PutOutcome,
    /// Where the screen lives (`<analysis root>/core_screen market=US date=<D>`).
    pub locator: String,
    /// The forward settlement (`None` with `--skip-forward`).
    pub forward: Option<Settled>,
}

// ── inputs ───────────────────────────────────────────────────────────────────────────────

/// One universe entry.
#[derive(Clone, Debug, PartialEq)]
struct UniverseEntry {
    symbol: String,
    name: String,
    exchange: String,
}

/// `str(row.get(key) or "")`.
fn str_or_empty(row: &PyDict, key: &str) -> String {
    match row.get(key) {
        Some(value) if value.truthy() => value.py_str(),
        _ => String::new(),
    }
}

/// The universe master → entries sorted by symbol (`_load_universe`); absent or broken = empty.
fn load_universe(path: &Path) -> Vec<UniverseEntry> {
    let Some(raw) = read_text(path).and_then(|text| loads(&text).ok()) else {
        return Vec::new();
    };
    let Some(rows) = raw
        .as_dict()
        .and_then(|d| d.get("symbols"))
        .and_then(PyValue::as_list)
    else {
        return Vec::new();
    };
    let mut out: BTreeMap<String, UniverseEntry> = BTreeMap::new();
    for row in rows {
        let Some(row) = row.as_dict() else {
            continue;
        };
        let symbol = py_strip(&str_or_empty(row, "symbol")).to_uppercase();
        if symbol.is_empty() {
            continue;
        }
        out.insert(
            symbol.clone(),
            UniverseEntry {
                symbol,
                name: str_or_empty(row, "name"),
                exchange: str_or_empty(row, "exchange"),
            },
        );
    }
    out.into_values().collect()
}

/// One screener row (`UsSectorRow`).
#[derive(Clone, Debug, PartialEq)]
struct SectorRow {
    sector: String,
    market_cap_usd: Option<f64>,
}

/// `_parse_market_cap`: `"37807046104.00"` → USD; empty, zero, negative or not a number → `None`.
fn parse_market_cap(raw: &PyValue) -> Option<f64> {
    if *raw == PyValue::Null {
        return None;
    }
    let text = py_strip(&raw.py_str()).replace([',', '$'], "");
    if text.is_empty() {
        return None;
    }
    py_float(&text).filter(|value| *value > 0.0)
}

/// The screener cache → (symbol → row, `fetched_date`) (`_load_screener` + `parse_screener_rows`).
fn load_screener(path: &Path) -> std::result::Result<(HashMap<String, SectorRow>, String), String> {
    let text = std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| String::from_utf8(bytes).map_err(|e| e.to_string()))?;
    let raw = loads(&text).map_err(|e| e.to_string())?;
    let shape = || format!("screener 캐시 형태 미준수: {}", path_text(path));
    let doc = raw.as_dict().ok_or_else(shape)?;
    let rows = doc
        .get("rows")
        .and_then(PyValue::as_list)
        .ok_or_else(shape)?;
    let fetched = str_or_empty(doc, "fetched_date");
    let mut out = HashMap::new();
    for row in rows {
        let row = row
            .as_dict()
            .ok_or_else(|| format!("screener row is not a mapping: {}", row.py_repr()))?;
        let missing: Vec<&str> = ["symbol", "sector", "industry", "marketCap"]
            .into_iter()
            .filter(|key| row.get(key).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(format!("screener row missing key(s) {missing:?}"));
        }
        let get = |key: &str| row.get(key).cloned().unwrap_or(PyValue::Null);
        let symbol = py_strip(&get("symbol").py_str())
            .to_uppercase()
            .replace('/', ".");
        if symbol.is_empty() || out.contains_key(&symbol) {
            continue;
        }
        out.insert(
            symbol,
            SectorRow {
                sector: py_strip(&get("sector").py_str()).to_string(),
                market_cap_usd: parse_market_cap(&get("marketCap")),
            },
        );
    }
    Ok((out, fetched))
}

/// The facts collector's receipt `refresh_date` as `YYYYMMDD` (`_value_asof`); absent = `""`.
fn value_asof(observe_dir: &Path) -> String {
    read_text(&observe_dir.join("sec_facts").join("_receipt.json"))
        .and_then(|text| loads(&text).ok())
        .and_then(|raw| raw.as_dict().map(|d| str_or_empty(d, "refresh_date")))
        .unwrap_or_default()
        .replace('-', "")
}

/// The compact SEC facts the screen reads (`UsSecFacts`, the fields it uses).
#[derive(Clone, Debug, PartialEq)]
struct SecFacts {
    fiscal_period_end: String,
    period_filed: String,
    newer_quarter_available: bool,
    ttm_gross_profit: Option<f64>,
    ttm_net_income: Option<f64>,
    ttm_operating_cash_flow: Option<f64>,
    total_assets: Option<f64>,
    total_equity: Option<f64>,
    total_equity_asof: String,
    shares_asof: String,
    blank_reasons: Vec<String>,
}

/// `UsSecFacts.from_dict`: schema mismatch or shape violation = `None`.
fn facts_from(raw: &PyValue) -> Option<SecFacts> {
    let doc = raw.as_dict()?;
    if !doc
        .get("schema")
        .is_some_and(|s| s.as_str() == Some("us_sec_facts.v1"))
    {
        return None;
    }
    if !doc
        .get("symbol")
        .and_then(PyValue::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        return None;
    }
    if !matches!(doc.get("cik"), Some(PyValue::Int(_) | PyValue::Bool(_))) {
        return None;
    }
    let number = |key: &str| doc.get(key).and_then(PyValue::as_number);
    let text = |key: &str| {
        doc.get(key)
            .and_then(PyValue::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(SecFacts {
        fiscal_period_end: text("fiscal_period_end"),
        period_filed: text("period_filed"),
        newer_quarter_available: doc
            .get("newer_quarter_available")
            .is_some_and(PyValue::truthy),
        ttm_gross_profit: number("ttm_gross_profit"),
        ttm_net_income: number("ttm_net_income"),
        ttm_operating_cash_flow: number("ttm_operating_cash_flow"),
        total_assets: number("total_assets"),
        total_equity: number("total_equity"),
        total_equity_asof: text("total_equity_asof"),
        shares_asof: text("shares_asof"),
        blank_reasons: doc
            .get("blank_reasons")
            .and_then(PyValue::as_list)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// `load_us_sec_facts`: absent, unreadable or refused = `None`.
fn load_facts(observe_dir: &Path, symbol: &str) -> Option<SecFacts> {
    let text = read_text(&observe_dir.join("sec_facts").join(format!("{symbol}.json")))?;
    facts_from(&loads(&text).ok()?)
}

fn read_text(path: &Path) -> Option<String> {
    String::from_utf8(std::fs::read(path).ok()?).ok()
}

/// `str(Path(p))`: Windows writes its own separator.
pub(crate) fn path_text(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) {
        text.replace('/', "\\")
    } else {
        text
    }
}

// ── 1. facts → axis values ─────────────────────────────────────────────────────────────────

/// `numerator / denominator`; no denominator or one ≤ 0 = `None`.
fn ratio(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64> {
    match (numerator, denominator) {
        (Some(n), Some(d)) if d > 0.0 => Some(n / d),
        (Some(_), Some(d)) if d.is_nan() => Some(f64::NAN),
        _ => None,
    }
}

/// The four financial axes + their blank reasons (`us_axis_values_from_facts`). The PIT gate: facts
/// first filed after the session, or with no filed date, are not used at all.
fn axis_values_from_facts(
    facts: Option<&SecFacts>,
    market_cap_usd: Option<f64>,
    trading_date: &str,
) -> ([Option<f64>; 4], Vec<String>) {
    let Some(facts) = facts else {
        return ([None; 4], vec!["sec_facts_missing".to_string()]);
    };
    if facts.period_filed.is_empty() {
        let mut reasons = vec!["financials_filed_date_unknown".to_string()];
        reasons.extend(facts.blank_reasons.iter().cloned());
        return ([None; 4], reasons);
    }
    if facts.period_filed.as_str() > trading_date {
        let mut reasons = vec![format!(
            "financials_filed_after_session:{}",
            facts.period_filed
        )];
        reasons.extend(facts.blank_reasons.iter().cloned());
        return ([None; 4], reasons);
    }
    let mut reasons = facts.blank_reasons.clone();
    if market_cap_usd.is_none() {
        reasons.push("market_cap_missing".to_string());
    }
    let values = [
        ratio(facts.ttm_net_income, market_cap_usd),
        ratio(facts.total_equity, market_cap_usd),
        ratio(facts.ttm_gross_profit, facts.total_assets),
        ratio(facts.ttm_operating_cash_flow, facts.total_assets),
    ];
    for (axis, value) in US_AXES.iter().zip(values) {
        if value.is_none() {
            reasons.push(format!("{axis}_unavailable"));
        }
    }
    (values, reasons)
}

// ── 2. price derivations ─────────────────────────────────────────────────────────────────────

/// One completed daily bar as the legacy reader gave it (`DailyBar`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bar {
    pub(crate) date: String,
    pub(crate) open: f64,
    pub(crate) close: f64,
    pub(crate) volume: f64,
}

/// `daily_bar_issue_values` is not `None`: a bar the legacy reader left out.
fn ohlcv_refused(open: f64, high: f64, low: f64, close: f64, volume: f64) -> bool {
    let prices = [open, high, low, close];
    if prices.iter().any(|p| !p.is_finite()) || prices.iter().any(|p| *p <= 0.0) {
        return true;
    }
    if !volume.is_finite() || volume < 0.0 {
        return true;
    }
    let tol = 1e-9 * high.abs().max(low.abs()).max(1.0);
    high < open.max(close) - tol || low > open.min(close) + tol || high < low - tol
}

/// `UsLakeDailyBars.bar_series` of one instrument over `[start, end]` (`YYYYMMDD`).
pub(crate) fn bars_of(panel: &DailyPanel, symbol: &str, start: &str, end: &str) -> Vec<Bar> {
    let Some(list) = panel.bars.get(symbol) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|bar| {
            let date = bar.day.format("%Y%m%d").to_string();
            if date.as_str() < start || date.as_str() > end {
                return None;
            }
            let scale = i64::from(bar.price_scale);
            let (open, high, low, close) = (
                ticks_to_f64(bar.open, scale),
                ticks_to_f64(bar.high, scale),
                ticks_to_f64(bar.low, scale),
                ticks_to_f64(bar.close, scale),
            );
            let volume = bar.volume as f64;
            (!ohlcv_refused(open, high, low, close, volume)).then_some(Bar {
                date,
                open,
                close,
                volume,
            })
        })
        .collect()
}

/// Is there an adjacent-session move `|ln(close / previous)| ≥ limit` (`has_corporate_action_jump`)?
pub(crate) fn has_corporate_action_jump(series: &[(&str, f64)], limit: f64) -> bool {
    let mut previous: Option<f64> = None;
    for (_, close) in series {
        if *close <= 0.0 {
            previous = None;
            continue;
        }
        if let Some(p) = previous
            && (close / p).ln().abs() >= limit
        {
            return true;
        }
        previous = Some(*close);
    }
    false
}

/// 12-1 momentum = last close / first close − 1 over the window, anchored (`intermediate_momentum`
/// without its diagnostic guard — the screen never passed one).
fn intermediate_momentum(
    series: &[(&str, f64)],
    start_deadline: &str,
    end_floor: &str,
    min_bars: usize,
) -> Option<f64> {
    if series.len() < min_bars {
        return None;
    }
    let (first_date, first_close) = *series.first()?;
    let (last_date, last_close) = *series.last()?;
    if first_date > start_deadline || last_date < end_floor {
        return None;
    }
    if first_close <= 0.0 || last_close <= 0.0 {
        return None;
    }
    Some(last_close / first_close - 1.0)
}

/// Median of `close × volume` over the window, `None` below `min_bars` (`median_dollar_volume_usd`).
fn median_dollar_volume(bars: &[&Bar], min_bars: usize) -> Option<f64> {
    let values: Vec<f64> = bars
        .iter()
        .filter(|bar| bar.close > 0.0 && bar.volume >= 0.0)
        .map(|bar| bar.close * bar.volume)
        .collect();
    if values.len() < min_bars {
        return None;
    }
    median(&values)
}

// ── 3. cross-sectional percentiles ──────────────────────────────────────────────────────────

/// `us_scout.percentile_ranks`: 0–100 per value, ties share the average rank, a lone value is 50,
/// `None`/non-finite stays `None`.
pub fn percentile_ranks(values: &[Option<f64>]) -> Vec<Option<f64>> {
    let mut present: Vec<(f64, usize)> = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.filter(|x| x.is_finite()).map(|x| (x, i)))
        .collect();
    present.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    let mut out = vec![None; values.len()];
    let n = present.len();
    if n == 0 {
        return out;
    }
    if n == 1 {
        out[present[0].1] = Some(50.0);
        return out;
    }
    let mut idx = 0;
    while idx < n {
        let mut j = idx;
        while j + 1 < n && present[j + 1].0 == present[idx].0 {
            j += 1;
        }
        let avg_rank = (idx + j) as f64 / 2.0;
        let pct = avg_rank / (n - 1) as f64 * 100.0;
        for item in &present[idx..=j] {
            out[item.1] = Some(pct);
        }
        idx = j + 1;
    }
    out
}

/// `normalize_batch`: percentiles, or all `None` when fewer than `min_obs` finite values or every
/// finite value is the same.
fn normalize_batch(values: &[Option<f64>], min_obs: usize) -> Vec<Option<f64>> {
    let finite: Vec<f64> = values
        .iter()
        .filter_map(|v| v.filter(|x| x.is_finite()))
        .collect();
    let degenerate = finite.len() < min_obs || {
        let max = finite.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let min = finite.iter().copied().fold(f64::INFINITY, f64::min);
        max == min
    };
    if degenerate {
        return vec![None; values.len()];
    }
    percentile_ranks(values)
}

/// A float error of the available-weight mean clamped back into `[0, 100]` (`_clamp_percentile`).
fn clamp_percentile(value: f64) -> f64 {
    value.clamp(0.0, 100.0)
}

// ── 4. the screen ───────────────────────────────────────────────────────────────────────────

/// One assembled symbol (`UsScreenInput`).
#[derive(Clone, Debug)]
struct ScreenInput {
    symbol: String,
    name: String,
    exchange: String,
    sector: String,
    market_cap_usd: Option<f64>,
    /// In [`US_AXES`] order.
    axis_values: [Option<f64>; 5],
    median_dollar_volume_usd: Option<f64>,
    close: Option<f64>,
    close_date: String,
    fiscal_period_end: String,
    total_equity_asof: String,
    shares_asof: String,
    ttm_available: bool,
    ttm_incomplete: bool,
    blank_reasons: Vec<String>,
}

/// One ranked row.
#[derive(Clone, Debug)]
struct RankedRow {
    input: usize,
    composite: f64,
    families: [Option<f64>; 3],
    axis_percentiles: [Option<f64>; 5],
    basis: &'static str,
    group_size: usize,
    flags: Vec<&'static str>,
    blank_reasons: Vec<String>,
}

/// The screen of one session, before serialization.
#[derive(Clone, Debug)]
struct Snapshot {
    trading_date: String,
    generated_at_utc: String,
    price_asof: String,
    value_asof: String,
    sector_asof: String,
    momentum_window: (String, String),
    weights: [f64; 3],
    universe_count: usize,
    top_n: usize,
    effective: [f64; 3],
    realized: [f64; 3],
    family_counts: [usize; 3],
    vintage_counts: Vec<(String, usize)>,
    rows: Vec<RankedRow>,
    exclusions: Vec<(String, String, Vec<String>)>,
    notes: Vec<String>,
}

fn dedupe(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

/// `effective_axis_exposure`: the design weights split by what each axis is a function of.
fn effective_exposure(weights: &[f64; 3]) -> [f64; 3] {
    let positive: Vec<f64> = weights.iter().copied().filter(|w| *w > 0.0).collect();
    let total = py_sum(&positive);
    if total <= 0.0 {
        return [0.0; 3];
    }
    let mut buckets = [0.0f64; 3];
    for (family, axes) in FAMILY_AXES.iter().enumerate() {
        let weight = weights[family];
        if weight <= 0.0 || axes.is_empty() {
            continue;
        }
        let per_axis = weight / axes.len() as f64;
        for &axis in *axes {
            buckets[exposure_of(axis)] += per_axis;
        }
    }
    buckets.map(|value| value / total)
}

fn exposure_of(axis: usize) -> usize {
    match axis {
        0 | 1 => 0,
        2 | 3 => 1,
        _ => 2,
    }
}

/// `_days_between`: whole days from `earlier` to `later` (`YYYYMMDD`), `None` when unreadable.
fn days_between(earlier: &str, later: &str) -> Option<i64> {
    let start = NaiveDate::parse_from_str(earlier, "%Y%m%d").ok()?;
    let end = NaiveDate::parse_from_str(later, "%Y%m%d").ok()?;
    Some((end - start).num_days())
}

/// `row_flags`: why a value deserves doubt (display only).
fn row_flags(
    row: &ScreenInput,
    price_asof: &str,
    params: &UsCoreScreenParams,
) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if !row.fiscal_period_end.is_empty()
        && !price_asof.is_empty()
        && days_between(&row.fiscal_period_end, price_asof)
            .is_some_and(|age| age >= params.stale_fiscal_days)
    {
        flags.push(FLAG_STALE_FISCAL);
    }
    if row.ttm_incomplete {
        flags.push(FLAG_TTM_INCOMPLETE);
    }
    if row.axis_values[1].is_some()
        && !row.total_equity_asof.is_empty()
        && !row.fiscal_period_end.is_empty()
        && row.total_equity_asof > row.fiscal_period_end
    {
        flags.push(FLAG_BP_EQUITY_NEWER);
    }
    if row
        .median_dollar_volume_usd
        .is_some_and(|v| v < params.thin_liquidity_usd)
    {
        flags.push(FLAG_THIN_LIQUIDITY);
    }
    flags
}

/// `_vintage_label`: `20260331` → `2026Q1`, `20251231` → `2025FY`, other months `YYYYMmm`.
fn vintage_label(fiscal_period_end: &str) -> String {
    if fiscal_period_end.len() != 8 || !fiscal_period_end.bytes().all(|b| b.is_ascii_digit()) {
        return "unknown".to_string();
    }
    let year = &fiscal_period_end[..4];
    let month: u32 = fiscal_period_end[4..6].parse().unwrap_or(0);
    match month {
        12 => format!("{year}FY"),
        3 | 6 | 9 => format!("{year}Q{}", month / 3),
        _ => format!("{year}M{month:02}"),
    }
}

struct BuildArgs<'a> {
    trading_date: &'a str,
    generated_at_utc: &'a str,
    price_asof: &'a str,
    momentum_window: (&'a str, &'a str),
    value_asof: &'a str,
    sector_asof: &'a str,
    params: &'a UsCoreScreenParams,
}

/// `build_us_core_screen`: the inputs (sorted by symbol, unique) → the ranked snapshot.
fn build(inputs: &[ScreenInput], args: &BuildArgs<'_>) -> Snapshot {
    let p = args.params;
    let n = inputs.len();
    // Sector groups (a blank sector forms none).
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    let mut group_order: Vec<String> = Vec::new();
    for (i, row) in inputs.iter().enumerate() {
        let key = py_strip(&row.sector).to_string();
        groups
            .entry(key.clone())
            .or_insert_with(|| {
                group_order.push(key);
                Vec::new()
            })
            .push(i);
    }
    let mut basis = vec![BASIS_MARKET; n];
    let mut group_size = vec![0usize; n];
    for key in &group_order {
        let members = &groups[key];
        let eligible = !key.is_empty() && members.len() >= p.min_sector_group;
        for &i in members {
            basis[i] = if eligible { BASIS_SECTOR } else { BASIS_MARKET };
            group_size[i] = if key.is_empty() { 0 } else { members.len() };
        }
    }
    let mut percentiles = vec![[None; 5]; n];
    let mut fallbacks: Vec<Vec<String>> = vec![Vec::new(); n];
    for (axis, axis_name) in US_AXES.iter().enumerate() {
        let values: Vec<Option<f64>> = inputs.iter().map(|r| r.axis_values[axis]).collect();
        let market_scores = normalize_batch(&values, p.min_market_obs);
        for key in &group_order {
            let members = &groups[key];
            let eligible = !key.is_empty() && members.len() >= p.min_sector_group;
            let sector_scores = if eligible {
                let member_values: Vec<Option<f64>> = members.iter().map(|&i| values[i]).collect();
                normalize_batch(&member_values, p.min_sector_group)
            } else {
                Vec::new()
            };
            for (pos, &i) in members.iter().enumerate() {
                let mut score = sector_scores.get(pos).copied().flatten();
                if score.is_none() && eligible && values[i].is_some() {
                    score = market_scores[i];
                    if score.is_some() {
                        fallbacks[i].push(format!("axis_market_fallback:{axis_name}"));
                    }
                } else if !eligible {
                    score = market_scores[i];
                }
                percentiles[i][axis] = score;
            }
        }
    }
    // Families (available-axis equal weight) and the composite (available-family weight).
    let families: Vec<[Option<f64>; 3]> = percentiles
        .iter()
        .map(|axes| {
            let mut out = [None; 3];
            for (family, members) in FAMILY_AXES.iter().enumerate() {
                let present: Vec<f64> = members.iter().filter_map(|&a| axes[a]).collect();
                out[family] = (!present.is_empty())
                    .then(|| clamp_percentile(py_sum(&present) / present.len() as f64));
            }
            out
        })
        .collect();
    let composite: Vec<Option<f64>> = families
        .iter()
        .map(|scores| {
            let mut numerator = 0.0f64;
            let mut available = 0.0f64;
            for (family, weight) in p.weights.iter().enumerate() {
                if *weight <= 0.0 {
                    continue;
                }
                if let Some(value) = scores[family] {
                    numerator += weight * value;
                    available += weight;
                }
            }
            (available > 0.0).then(|| clamp_percentile(numerator / available))
        })
        .collect();

    let mut rows = Vec::new();
    let mut exclusions = Vec::new();
    for (i, source) in inputs.iter().enumerate() {
        let family_scores = families[i];
        let available = family_scores.iter().filter(|v| v.is_some()).count();
        let score = match composite[i] {
            Some(score) if available >= p.min_families => score,
            _ => {
                let mut reasons = vec![format!(
                    "insufficient_families:{available}<{}",
                    p.min_families
                )];
                for (family, name) in US_FAMILIES.iter().enumerate() {
                    if family_scores[family].is_none() {
                        reasons.push(format!("family_missing:{name}"));
                    }
                }
                reasons.extend(source.blank_reasons.iter().cloned());
                exclusions.push((source.symbol.clone(), source.name.clone(), dedupe(reasons)));
                continue;
            }
        };
        rows.push(RankedRow {
            input: i,
            composite: score,
            families: family_scores,
            axis_percentiles: percentiles[i],
            basis: if basis[i] == BASIS_SECTOR && !fallbacks[i].is_empty() {
                BASIS_SECTOR_WITH_MARKET_FALLBACK
            } else {
                basis[i]
            },
            group_size: group_size[i],
            flags: row_flags(source, args.price_asof, p),
            blank_reasons: dedupe(
                source
                    .blank_reasons
                    .iter()
                    .cloned()
                    .chain(fallbacks[i].iter().cloned()),
            ),
        });
    }
    // Ties by symbol ascending — the same inputs always rank the same.
    rows.sort_by(|a, b| {
        b.composite
            .partial_cmp(&a.composite)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| inputs[a.input].symbol.cmp(&inputs[b.input].symbol))
    });

    let mut vintage: HashMap<String, usize> = HashMap::new();
    for row in &rows {
        *vintage
            .entry(vintage_label(&inputs[row.input].fiscal_period_end))
            .or_insert(0) += 1;
    }
    let mut vintage_counts: Vec<(String, usize)> = vintage.into_iter().collect();
    vintage_counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    // Realized exposure: the same renormalization that made each row's score, averaged over rows.
    let mut buckets = [0.0f64; 3];
    let mut counted = 0usize;
    for row in &rows {
        let mut row_weights = [0.0f64; 3];
        let mut available = 0.0f64;
        for (family, axes) in FAMILY_AXES.iter().enumerate() {
            let weight = p.weights[family];
            if weight <= 0.0 {
                continue;
            }
            let present: Vec<usize> = axes
                .iter()
                .copied()
                .filter(|&a| row.axis_percentiles[a].is_some())
                .collect();
            if present.is_empty() {
                continue;
            }
            available += weight;
            for &axis in &present {
                row_weights[exposure_of(axis)] += weight / present.len() as f64;
            }
        }
        if available <= 0.0 {
            continue;
        }
        counted += 1;
        for (bucket, value) in buckets.iter_mut().zip(row_weights) {
            *bucket += value / available;
        }
    }
    let realized = if counted == 0 {
        [0.0; 3]
    } else {
        buckets.map(|value| value / counted as f64)
    };
    let mut family_counts = [0usize; 3];
    for row in &rows {
        for (family, count) in family_counts.iter_mut().enumerate() {
            if row.families[family].is_some() {
                *count += 1;
            }
        }
    }
    let effective = effective_exposure(&p.weights);

    let mut notes: Vec<String> = SNAPSHOT_NOTES.iter().map(|s| s.to_string()).collect();
    notes.push(sector_note().to_string());
    if !args.value_asof.is_empty()
        && !args.price_asof.is_empty()
        && args.value_asof > args.price_asof
    {
        notes.push(format!(
            "재무 수집 as-of({})가 가격 as-of({})보다 늦다 — 행별 PIT 게이트(period_filed ≤ 등재 세션)가 미래 공시를 이미 막지만, 이 간격 자체는 각인한다.",
            args.value_asof, args.price_asof
        ));
    }
    if !rows.is_empty() {
        let momentum_rows = family_counts[2];
        let missing_rate = 1.0 - momentum_rows as f64 / rows.len() as f64;
        if missing_rate > p.max_momentum_missing_rate {
            notes.push(format!(
                "모멘텀 축 결측률 {}% (등재 {}행 중 {}행만 보유) — 이 단면의 실현 노출은 모멘텀 {}% 로, 설계값 {}% 와 다르다. realized_axis_exposure 가 이 단면의 정본이다.",
                py_fixed(missing_rate * 100.0, 1),
                rows.len(),
                momentum_rows,
                py_fixed(realized[2] * 100.0, 1),
                py_fixed(effective[2] * 100.0, 1),
            ));
        }
    }

    Snapshot {
        trading_date: args.trading_date.to_string(),
        generated_at_utc: args.generated_at_utc.to_string(),
        price_asof: args.price_asof.to_string(),
        value_asof: args.value_asof.to_string(),
        sector_asof: args.sector_asof.to_string(),
        momentum_window: (
            args.momentum_window.0.to_string(),
            args.momentum_window.1.to_string(),
        ),
        weights: p.weights,
        universe_count: n,
        top_n: p.top_n.min(rows.len()),
        effective,
        realized,
        family_counts,
        vintage_counts,
        rows,
        exclusions,
        notes,
    }
}

fn round_map(keys: &[&str], values: &[Option<f64>], digits: usize) -> PyDict {
    let mut out = PyDict::new();
    for (key, value) in keys.iter().zip(values) {
        out.set(*key, value.map(|v| py_round(v, digits)));
    }
    out
}

/// `CoreScreenSnapshot.to_dict()` of the snapshot (`CoreScreenRow.to_dict()` per row).
fn document(snapshot: &Snapshot, inputs: &[ScreenInput]) -> PyValue {
    let mut doc = PyDict::new();
    doc.set("schema", SCHEMA);
    doc.set("market", MARKET);
    doc.set("trading_date", snapshot.trading_date.as_str());
    doc.set("generated_at_utc", snapshot.generated_at_utc.as_str());
    doc.set("price_asof", snapshot.price_asof.as_str());
    doc.set("value_asof", snapshot.value_asof.as_str());
    doc.set("sector_asof", snapshot.sector_asof.as_str());
    doc.set(
        "momentum_window",
        PyValue::str_list(&[&snapshot.momentum_window.0, &snapshot.momentum_window.1]),
    );
    doc.set(
        "weights",
        round_map(&US_FAMILIES, &snapshot.weights.map(Some), 6),
    );
    doc.set(
        "design_weight_covered",
        py_round(py_sum(&snapshot.weights), 6),
    );
    doc.set(
        "effective_axis_exposure",
        round_map(&EXPOSURES, &snapshot.effective.map(Some), 6),
    );
    let mut vintage = PyDict::new();
    for (label, count) in &snapshot.vintage_counts {
        vintage.set(label.as_str(), *count);
    }
    doc.set("fiscal_vintage_counts", vintage);
    doc.set(
        "missing_design_axes",
        PyValue::str_list(&MISSING_DESIGN_AXES),
    );
    doc.set("universe_count", snapshot.universe_count);
    doc.set("ranked_count", snapshot.rows.len());
    doc.set("top_n", snapshot.top_n);
    doc.set("notes", PyValue::str_list(&snapshot.notes));
    let mut reason_counts: HashMap<&str, usize> = HashMap::new();
    for (_, _, reasons) in &snapshot.exclusions {
        for reason in reasons {
            *reason_counts.entry(reason.as_str()).or_insert(0) += 1;
        }
    }
    let mut reason_counts: Vec<(&str, usize)> = reason_counts.into_iter().collect();
    reason_counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut counts = PyDict::new();
    for (reason, count) in reason_counts {
        counts.set(reason, count);
    }
    doc.set("exclusion_reason_counts", counts);
    let rows: Vec<PyValue> = snapshot
        .rows
        .iter()
        .map(|row| row_document(row, &inputs[row.input]))
        .collect();
    doc.set("rows", rows);
    let exclusions: Vec<PyValue> = snapshot
        .exclusions
        .iter()
        .map(|(symbol, name, reasons)| {
            let mut item = PyDict::new();
            item.set("symbol", symbol.as_str());
            item.set("name", name.as_str());
            item.set("reasons", PyValue::str_list(reasons));
            PyValue::Dict(item)
        })
        .collect();
    doc.set("exclusions", exclusions);
    doc.set(
        "realized_axis_exposure",
        round_map(&EXPOSURES, &snapshot.realized.map(Some), 6),
    );
    let mut families = PyDict::new();
    for (family, count) in [("momentum", 2), ("quality", 1), ("value", 0)] {
        families.set(family, snapshot.family_counts[count]);
    }
    doc.set("family_row_counts", families);
    PyValue::Dict(doc)
}

fn row_document(row: &RankedRow, source: &ScreenInput) -> PyValue {
    let mut out = PyDict::new();
    out.set("symbol", source.symbol.as_str());
    out.set("name", source.name.as_str());
    out.set("board", "");
    out.set("sector", source.sector.as_str());
    // The sector label is the code: NASDAQ's taxonomy has none, and a SIC code is the industry's
    // (no invented code).
    out.set("sector_code", source.sector.as_str());
    out.set("percentile_basis", row.basis);
    out.set("sector_group_size", row.group_size);
    out.set("composite_score", py_round(row.composite, 2));
    out.set("family_scores", round_map(&US_FAMILIES, &row.families, 2));
    out.set(
        "axis_percentiles",
        round_map(&US_AXES, &row.axis_percentiles, 2),
    );
    out.set("axis_values", round_map(&US_AXES, &source.axis_values, 6));
    out.set("market_cap_100m", PyValue::Null);
    out.set("median_turnover_krw", PyValue::Null);
    out.set("close", source.close);
    out.set("close_date", source.close_date.as_str());
    out.set("fiscal_period_end", source.fiscal_period_end.as_str());
    out.set(
        "months_accumulated",
        if source.ttm_available {
            PyValue::Int(12)
        } else {
            PyValue::Null
        },
    );
    out.set("flags", PyValue::str_list(&row.flags));
    out.set("blank_reasons", PyValue::str_list(&row.blank_reasons));
    out.set("market", MARKET);
    if !source.exchange.is_empty() {
        out.set("exchange", source.exchange.as_str());
    }
    if let Some(cap) = source.market_cap_usd {
        out.set("market_cap_usd", cap);
    }
    if let Some(volume) = source.median_dollar_volume_usd {
        out.set("median_dollar_volume_usd", py_round(volume, 0));
    }
    if !source.total_equity_asof.is_empty() {
        out.set("total_equity_asof", source.total_equity_asof.as_str());
    }
    if !source.shares_asof.is_empty() {
        out.set("shares_asof", source.shares_asof.as_str());
    }
    PyValue::Dict(out)
}

// ── 5. the document contract (`CoreScreenSnapshot.from_dict` + `__post_init__`) ───────────

/// What the forward settlement needs of a stored screen.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenDocument {
    /// `market`.
    pub market: String,
    /// `trading_date` (`YYYY-MM-DD`).
    pub trading_date: String,
    /// `price_asof` (`YYYYMMDD`).
    pub price_asof: String,
    /// `top_n`.
    pub top_n: usize,
    /// The ranked rows, in rank order.
    pub rows: Vec<DocumentRow>,
}

/// One ranked row as the forward settlement reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentRow {
    /// `symbol`.
    pub symbol: String,
    /// `composite_score` (as stored, two decimals).
    pub composite_score: f64,
    /// `close` on `close_date`.
    pub close: Option<f64>,
    /// `close_date` (`YYYYMMDD` or empty).
    pub close_date: String,
}

type Check<T> = std::result::Result<T, String>;

const KR_AXES: [&str; 6] = [
    "earnings_yield",
    "sales_yield",
    "book_to_price",
    "roe_pct",
    "operating_yield",
    "momentum_12_7",
];
const KR_FAMILIES: [&str; 3] = ["value", "quality_proxy", "momentum"];
const ALL_BASES: [&str; 3] = [
    BASIS_SECTOR,
    BASIS_MARKET,
    BASIS_SECTOR_WITH_MARKET_FALLBACK,
];
const ALL_FLAGS: [&str; 6] = [
    "annualization_tail",
    FLAG_BP_EQUITY_NEWER,
    "consolidated_scale_suspect",
    FLAG_STALE_FISCAL,
    FLAG_THIN_LIQUIDITY,
    FLAG_TTM_INCOMPLETE,
];

fn axes_for(market: &str) -> Check<(&'static [&'static str], &'static [&'static str])> {
    match market {
        "KR" => Ok((&KR_AXES, &KR_FAMILIES)),
        "US" => Ok((&US_AXES, &US_FAMILIES)),
        other => Err(format!(
            "unknown market {} — known markets: ['KR', 'US']",
            PyValue::Str(other.to_string()).py_repr()
        )),
    }
}

fn c_text(value: Option<&PyValue>, name: &str) -> Check<String> {
    match value {
        Some(PyValue::Str(s)) if !py_strip(s).is_empty() => Ok(s.clone()),
        _ => Err(format!("{name} must be a non-empty string")),
    }
}

fn c_optional_text(value: Option<&PyValue>, name: &str) -> Check<String> {
    match value {
        None | Some(PyValue::Null) => Ok(String::new()),
        Some(PyValue::Str(s)) => Ok(s.clone()),
        _ => Err(format!("{name} must be a string when present")),
    }
}

fn c_finite(value: Option<&PyValue>, name: &str) -> Check<f64> {
    value
        .and_then(PyValue::as_number)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{name} must be finite"))
}

fn c_optional_finite(value: Option<&PyValue>, name: &str) -> Check<Option<f64>> {
    match value {
        None | Some(PyValue::Null) => Ok(None),
        some => c_finite(some, name).map(Some),
    }
}

fn c_percentile(value: Option<&PyValue>, name: &str) -> Check<Option<f64>> {
    match c_optional_finite(value, name)? {
        Some(v) if !(0.0..=100.0).contains(&v) => Err(format!(
            "{name} must be within [0, 100] (got {})",
            stock_data::bars_ingest::pyrepr::float_repr(v)
        )),
        other => Ok(other),
    }
}

fn c_non_negative_int(value: Option<&PyValue>, name: &str) -> Check<i64> {
    match value {
        Some(PyValue::Int(i)) if *i >= 0 => Ok(*i),
        _ => Err(format!("{name} must be a non-negative integer")),
    }
}

fn digits_shape(text: &str, shape: &[bool]) -> bool {
    text.len() == shape.len()
        && text.bytes().zip(shape).all(|(b, digit)| {
            if *digit {
                b.is_ascii_digit()
            } else {
                b == b'-'
            }
        })
}

const YMD_DASHED: [bool; 10] = [true, true, true, true, false, true, true, false, true, true];

fn c_trading_date(value: Option<&PyValue>, name: &str) -> Check<String> {
    let text = c_text(value, name)?;
    if digits_shape(&text, &YMD_DASHED) {
        Ok(text)
    } else {
        Err(format!("{name} must be YYYY-MM-DD"))
    }
}

fn c_yyyymmdd_text(text: &str, name: &str) -> Check<()> {
    if !py_strip(text).is_empty() && digits_shape(text, &[true; 8]) {
        Ok(())
    } else {
        Err(format!("{name} must be YYYYMMDD"))
    }
}

fn c_reasons(value: Option<&PyValue>, name: &str) -> Check<Vec<String>> {
    match value {
        None | Some(PyValue::Null) => Ok(Vec::new()),
        Some(PyValue::List(items)) => items.iter().map(|item| c_text(Some(item), name)).collect(),
        // Iterating a `dict` yields its keys.
        Some(PyValue::Dict(d)) => d
            .entries()
            .iter()
            .map(|(k, _)| c_text(Some(&PyValue::Str(k.clone())), name))
            .collect(),
        _ => Err(format!("{name} must be a sequence of strings")),
    }
}

fn c_axis_map(
    value: Option<&PyValue>,
    name: &str,
    keys: &[&str],
    validator: fn(Option<&PyValue>, &str) -> Check<Option<f64>>,
) -> Check<Vec<Option<f64>>> {
    let map = match value {
        None | Some(PyValue::Null) => return Ok(vec![None; keys.len()]),
        Some(PyValue::Dict(d)) => d,
        _ => return Err(format!("{name} must be a mapping")),
    };
    if let Some((unknown, _)) = map
        .entries()
        .iter()
        .find(|(k, _)| !keys.contains(&k.as_str()))
    {
        return Err(format!("{name} has unknown key {unknown}"));
    }
    keys.iter()
        .map(|key| validator(map.get(key), name))
        .collect()
}

/// One row (`CoreScreenRow.from_dict(raw, market=…)` and its constructor's checks).
fn check_row(raw: &PyValue, market: &str) -> Check<(String, String, DocumentRow)> {
    let row = raw.as_dict().ok_or("row must be a mapping")?;
    let row_market = match c_optional_text(row.get("market"), "market")? {
        text if text.is_empty() => market.to_string(),
        text => text,
    };
    let (axes, families) = axes_for(&row_market)?;
    let symbol = c_text(row.get("symbol"), "symbol")?;
    c_optional_text(row.get("name"), "name")?;
    let board = c_optional_text(row.get("board"), "board")?;
    c_optional_text(row.get("sector"), "sector")?;
    c_optional_text(row.get("sector_code"), "sector_code")?;
    let basis = c_text(row.get("percentile_basis"), "percentile_basis")?;
    c_non_negative_int(row.get("sector_group_size"), "sector_group_size")?;
    let composite = c_finite(row.get("composite_score"), "composite_score")?;
    let family_scores = c_axis_map(
        row.get("family_scores"),
        "family_scores",
        families,
        c_percentile,
    )?;
    c_axis_map(
        row.get("axis_percentiles"),
        "axis_percentiles",
        axes,
        c_percentile,
    )?;
    c_axis_map(
        row.get("axis_values"),
        "axis_values",
        axes,
        c_optional_finite,
    )?;
    if !matches!(row.get("market_cap_100m"), None | Some(PyValue::Null)) {
        c_non_negative_int(row.get("market_cap_100m"), "market_cap_100m")?;
    }
    let turnover = c_optional_finite(row.get("median_turnover_krw"), "median_turnover_krw")?;
    let close = c_optional_finite(row.get("close"), "close")?;
    let close_date = c_optional_text(row.get("close_date"), "close_date")?;
    let fiscal = c_optional_text(row.get("fiscal_period_end"), "fiscal_period_end")?;
    let months = match row.get("months_accumulated") {
        None | Some(PyValue::Null) => None,
        some => Some(c_non_negative_int(some, "months_accumulated")?),
    };
    let flags = c_reasons(row.get("flags"), "flags")?;
    c_reasons(row.get("blank_reasons"), "blank_reasons")?;
    let exchange = c_optional_text(row.get("exchange"), "exchange")?;
    let usd_cap = match row.get("market_cap_usd") {
        None | Some(PyValue::Null) => None,
        some => Some(c_finite(some, "market_cap_usd")?),
    };
    let dollar = c_optional_finite(
        row.get("median_dollar_volume_usd"),
        "median_dollar_volume_usd",
    )?;
    let equity_asof = c_optional_text(row.get("total_equity_asof"), "total_equity_asof")?;
    let shares_asof = c_optional_text(row.get("shares_asof"), "shares_asof")?;
    // __post_init__
    if row_market == "KR" {
        c_text(Some(&PyValue::Str(board)), "board")?;
    } else {
        c_text(Some(&PyValue::Str(exchange)), "exchange")?;
    }
    if !ALL_BASES.contains(&basis.as_str()) {
        return Err("percentile_basis must be one of the bases".to_string());
    }
    if !(0.0..=100.0).contains(&composite) {
        return Err("composite_score must be within [0, 100]".to_string());
    }
    if usd_cap.is_some_and(|v| v < 0.0) {
        return Err("market_cap_usd must be >= 0 when present".to_string());
    }
    if dollar.is_some_and(|v| v < 0.0) {
        return Err("median_dollar_volume_usd must be >= 0 when present".to_string());
    }
    if turnover.is_some_and(|v| v < 0.0) {
        return Err("median_turnover_krw must be >= 0".to_string());
    }
    if close.is_some_and(|v| v <= 0.0) {
        return Err("close must be > 0 when present".to_string());
    }
    for (text, name) in [
        (&close_date, "close_date"),
        (&fiscal, "fiscal_period_end"),
        (&equity_asof, "total_equity_asof"),
        (&shares_asof, "shares_asof"),
    ] {
        if !text.is_empty() {
            c_yyyymmdd_text(text, name)?;
        }
    }
    if months.is_some_and(|m| !(1..=12).contains(&m)) {
        return Err("months_accumulated must be within [1, 12] when present".to_string());
    }
    if let Some(flag) = flags.iter().find(|f| !ALL_FLAGS.contains(&f.as_str())) {
        return Err(format!("unknown flag {flag}"));
    }
    if family_scores.iter().all(Option::is_none) {
        return Err("a ranked row must have at least one family score".to_string());
    }
    Ok((
        row_market,
        symbol.clone(),
        DocumentRow {
            symbol,
            composite_score: composite,
            close,
            close_date,
        },
    ))
}

fn check_exclusion(raw: &PyValue) -> Check<()> {
    let item = raw.as_dict().ok_or("exclusion must be a mapping")?;
    c_text(item.get("symbol"), "symbol")?;
    c_optional_text(item.get("name"), "name")?;
    if c_reasons(item.get("reasons"), "reasons")?.is_empty() {
        return Err("an exclusion must carry at least one reason".to_string());
    }
    Ok(())
}

fn c_number_map(value: Option<&PyValue>, name: &str) -> Check<Vec<(String, f64)>> {
    match value {
        Some(v) if !v.truthy() => Ok(Vec::new()),
        None => Ok(Vec::new()),
        Some(PyValue::Dict(d)) => d
            .entries()
            .iter()
            .map(|(k, v)| c_finite(Some(v), name).map(|f| (k.clone(), f)))
            .collect(),
        Some(_) => Err(format!("{name} must be a mapping")),
    }
}

fn c_count_map(value: Option<&PyValue>, name: &str) -> Check<Vec<(String, i64)>> {
    match value {
        Some(v) if !v.truthy() => Ok(Vec::new()),
        None => Ok(Vec::new()),
        Some(PyValue::Dict(d)) => d
            .entries()
            .iter()
            .map(|(k, v)| c_non_negative_int(Some(v), name).map(|n| (k.clone(), n)))
            .collect(),
        Some(_) => Err(format!("{name} must be a mapping")),
    }
}

fn check_exposure(entries: &[(String, f64)], name: &str) -> Check<()> {
    if entries.is_empty() {
        return Ok(());
    }
    let keys: BTreeSet<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
    if keys != EXPOSURES.iter().copied().collect::<BTreeSet<_>>() {
        return Err(format!("{name} keys must be exactly the exposures"));
    }
    if entries.iter().any(|(_, v)| !(0.0..=1.0).contains(v)) {
        return Err(format!("{name} values must be within [0, 1]"));
    }
    Ok(())
}

/// A stored screen read through the contract (`CoreScreenSnapshot.from_dict`): what the forward
/// settlement uses, or why the document is refused.
///
/// # Errors
///
/// The contract violation, named.
pub fn read_document(raw: &PyValue) -> Check<ScreenDocument> {
    let doc = raw.as_dict().ok_or("snapshot must be a mapping")?;
    if doc.get("schema").and_then(PyValue::as_str) != Some(SCHEMA) {
        return Err(format!("unsupported schema (want {SCHEMA:?})"));
    }
    let window = match doc.get("momentum_window") {
        Some(PyValue::List(items)) if items.len() == 2 => (items[0].py_str(), items[1].py_str()),
        _ => return Err("momentum_window must be a (start, end) pair".to_string()),
    };
    let weights = match doc.get("weights") {
        Some(PyValue::Dict(d)) => d.clone(),
        _ => return Err("weights must be a mapping".to_string()),
    };
    let list_or_empty = |key: &str| -> Check<Vec<PyValue>> {
        match doc.get(key) {
            Some(v) if !v.truthy() => Ok(Vec::new()),
            None => Ok(Vec::new()),
            Some(PyValue::List(items)) => Ok(items.clone()),
            Some(_) => Err("rows/exclusions must be lists".to_string()),
        }
    };
    let rows_raw = list_or_empty("rows")?;
    let exclusions_raw = list_or_empty("exclusions")?;
    let market = c_text(doc.get("market"), "market")?;
    let trading_date = c_trading_date(doc.get("trading_date"), "trading_date")?;
    c_text(doc.get("generated_at_utc"), "generated_at_utc")?;
    let price_asof = c_text(doc.get("price_asof"), "price_asof")?;
    c_yyyymmdd_text(&price_asof, "price_asof")?;
    c_optional_text(doc.get("value_asof"), "value_asof")?;
    c_optional_text(doc.get("sector_asof"), "sector_asof")?;
    let weight_values: Vec<(String, f64)> = weights
        .entries()
        .iter()
        .map(|(k, v)| c_finite(Some(v), "weights").map(|f| (k.clone(), f)))
        .collect::<Check<_>>()?;
    c_reasons(doc.get("missing_design_axes"), "missing_design_axes")?;
    c_non_negative_int(doc.get("universe_count"), "universe_count")?;
    let top_n = c_non_negative_int(doc.get("top_n"), "top_n")?;
    let effective = c_number_map(
        doc.get("effective_axis_exposure"),
        "effective_axis_exposure",
    )?;
    let vintage = c_count_map(doc.get("fiscal_vintage_counts"), "fiscal_vintage_counts")?;
    let mut rows = Vec::with_capacity(rows_raw.len());
    let mut row_markets = BTreeSet::new();
    for raw_row in &rows_raw {
        let (row_market, _, row) = check_row(raw_row, &market)?;
        row_markets.insert(row_market);
        rows.push(row);
    }
    for raw_exclusion in &exclusions_raw {
        check_exclusion(raw_exclusion)?;
    }
    c_reasons(doc.get("notes"), "notes")?;
    let realized = c_number_map(doc.get("realized_axis_exposure"), "realized_axis_exposure")?;
    let family_counts = c_count_map(doc.get("family_row_counts"), "family_row_counts")?;
    // __post_init__
    let (_, families) = axes_for(&market)?;
    c_yyyymmdd_text(&window.0, "momentum_window[0]")?;
    c_yyyymmdd_text(&window.1, "momentum_window[1]")?;
    if window.0 >= window.1 {
        return Err("momentum_window start must precede end".to_string());
    }
    let weight_keys: BTreeSet<&str> = weight_values.iter().map(|(k, _)| k.as_str()).collect();
    if weight_keys != families.iter().copied().collect::<BTreeSet<_>>() {
        return Err("weights keys must be exactly the families".to_string());
    }
    if weight_values.iter().any(|(_, w)| *w <= 0.0) {
        return Err("weights must be > 0".to_string());
    }
    check_exposure(&effective, "effective_axis_exposure")?;
    check_exposure(&realized, "realized_axis_exposure")?;
    if family_counts
        .iter()
        .any(|(k, _)| !families.contains(&k.as_str()))
    {
        return Err("family_row_counts keys must be within the families".to_string());
    }
    for (period, _) in &vintage {
        c_text(
            Some(&PyValue::Str(period.clone())),
            "fiscal_vintage_counts key",
        )?;
    }
    if rows
        .windows(2)
        .any(|pair| pair[0].composite_score < pair[1].composite_score)
    {
        return Err("rows must be sorted by composite_score descending".to_string());
    }
    let symbols: HashSet<&str> = rows.iter().map(|r| r.symbol.as_str()).collect();
    if symbols.len() != rows.len() {
        return Err("rows must not repeat a symbol".to_string());
    }
    if row_markets.iter().any(|m| *m != market) {
        return Err(format!("rows must all carry market {market:?}"));
    }
    Ok(ScreenDocument {
        market,
        trading_date,
        price_asof,
        top_n: usize::try_from(top_n).unwrap_or(usize::MAX),
        rows,
    })
}

// ── 6. the run ───────────────────────────────────────────────────────────────────────────────

/// Sessions available as a market cross-section (`UsLakeDailyBars.load_cached_trading_days`):
/// an exchange session in `[start, end]` that a `coverage:D1` marker says was collected and on which
/// at least half of `reference` instruments had a bar.
pub(crate) fn available_sessions(
    panel: &DailyPanel,
    calendar: &UsRuleCalendar,
    start: NaiveDate,
    end: NaiveDate,
    reference: usize,
) -> std::result::Result<Vec<NaiveDate>, String> {
    if start > end {
        return Ok(Vec::new());
    }
    let floor = if reference > 0 {
        reference.div_ceil(2)
    } else {
        1
    };
    let trading: BTreeSet<NaiveDate> = calendar
        .trading_days_in(start, end)
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    Ok(panel
        .session_rows
        .iter()
        .filter(|(day, count)| {
            **day >= start
                && **day <= end
                && trading.contains(*day)
                && panel.covered.contains(*day)
                && **count >= floor
        })
        .map(|(day, _)| *day)
        .collect())
}

pub(crate) fn ymd(day: NaiveDate) -> String {
    day.format("%Y%m%d").to_string()
}

fn input_err(message: impl Into<String>) -> ScreenError {
    ScreenError::Input(message.into())
}

/// One run at `now_ns` (the listing session is the latest one completed by then): the screen
/// stored, then (unless `skip_forward`) the forward ledger registered and settled. Progress goes
/// to `log`, one line per call.
///
/// # Errors
///
/// [`ScreenError::Input`] when an input is absent, unreadable or breaks its contract (the
/// Python producer's `return 1` and its raised contract errors), [`ScreenError::Write`] when the
/// lake or the ledger refuses the write.
pub fn run(
    paths: &ScreenPaths,
    options: &ScreenOptions,
    now_ns: i64,
    log: &mut dyn FnMut(&str),
) -> std::result::Result<ScreenRun, ScreenError> {
    let params = UsCoreScreenParams {
        top_n: options.top_n,
        ..UsCoreScreenParams::default()
    };
    if params.top_n < 1 {
        return Err(input_err("top_n must be >= 1"));
    }
    let generated_at = crate::py_compat::isoformat_utc(now_ns);

    let universe_path = paths.state_dir.join("us_universe_master.json");
    let universe = load_universe(&universe_path);
    if universe.is_empty() {
        let message = format!(
            "US 유니버스 마스터 부재/손상({}) — 분석 워커의 일 1회 갱신 뒤 재실행.",
            path_text(&universe_path)
        );
        log(&message);
        return Err(input_err(message));
    }
    let source = crate::compute::us_reference_label();
    let screener_path = paths
        .observe_dir
        .join("universe")
        .join(crate::compute::us_reference_cache());
    if !screener_path.exists() {
        let message = format!(
            "US_SECTOR_CACHE_MISSING — {source} 섹터·시총 캐시 부재({}) — 섹터·시총 없이는 산업내 percentile 을 만들 수 없다. 그 캐시를 쓰는 작업이 한 번 돌아야 한다.",
            path_text(&screener_path)
        );
        log(&message);
        return Err(input_err(message));
    }
    let (sector_rows, sector_asof) = load_screener(&screener_path).map_err(|e| {
        let message = format!(
            "US_SECTOR_CACHE_UNREADABLE — {source} 캐시 판독 실패({}): {e}",
            path_text(&screener_path)
        );
        log(&message);
        input_err(message)
    })?;

    let calendar = UsRuleCalendar::nyse(CALENDAR_REVISION).map_err(|e| input_err(e.to_string()))?;
    let latest = calendar
        .latest_completed_session(now_ns)
        .map_err(|e| input_err(e.to_string()))?
        .ok_or_else(|| {
            let message = "최신 완료 미장 세션을 판정할 수 없다 — 캘린더 확인 필요.";
            log(message);
            input_err(message)
        })?;
    let lookback_start = latest
        .checked_sub_days(Days::new(CALENDAR_LOOKBACK_DAYS))
        .ok_or_else(|| input_err("calendar lookback leaves the date range"))?;
    let sessions = calendar
        .trading_days_in(lookback_start, latest)
        .map_err(|e| input_err(e.to_string()))?;
    if sessions.len() < params.required_trading_days() {
        let message = format!(
            "거래소 캘린더 세션 {} < 필요 {} — 조회 폭 확대 필요.",
            sessions.len(),
            params.required_trading_days()
        );
        log(&message);
        return Err(input_err(message));
    }
    let last = sessions.len() - 1;
    let mom_start_day = sessions[last - params.momentum_start_days];
    let mom_start = ymd(mom_start_day);
    let mom_end = ymd(sessions[last - params.momentum_end_days]);
    let start_deadline =
        ymd(sessions[last - params.momentum_start_days + params.momentum_anchor_tolerance_days]);
    let end_floor =
        ymd(sessions[last - params.momentum_end_days - params.momentum_anchor_tolerance_days]);
    let liquidity_start = ymd(sessions[last + 1 - params.liquidity_window_days]);
    let price_asof = ymd(latest);
    let trading_date = latest.format("%Y-%m-%d").to_string();
    // A cache written before the screen's session states an older market (a stale sector or cap
    // set): refused with the cause, never read as the session's (T4.12).
    if c_yyyymmdd_text(&sector_asof, "fetched_date").is_err() || sector_asof < price_asof {
        let message = format!(
            "{} — {source} 캐시({})의 fetched_date {:?} 가 등재 세션 {price_asof} 보다 앞서거나 없다 — 그 캐시를 쓰는 작업이 이 세션 뒤에 다시 돌아야 한다.",
            if sector_asof.is_empty() {
                "US_SECTOR_CACHE_UNDATED"
            } else {
                "US_SECTOR_CACHE_STALE"
            },
            path_text(&screener_path),
            sector_asof
        );
        log(&message);
        return Err(input_err(message));
    }

    // One read of the D1 month partitions: the session counts of every instrument and the bars of
    // the universe (the legacy reader read the same rows twice).
    let wanted: HashSet<String> = universe.iter().map(|u| u.symbol.clone()).collect();
    let read = read_daily_panel(
        &paths.canonical_lake,
        MarketId::Us,
        mom_start_day,
        latest,
        Some(wanted),
        None,
    )
    .map_err(|e| input_err(format!("D1 bars: {e}")))?;
    let panel = read.panel;
    let ledger_days = available_sessions(&panel, &calendar, mom_start_day, latest, universe.len())
        .map_err(input_err)?;
    let value_asof = value_asof(&paths.observe_dir);

    let mut inputs: Vec<ScreenInput> = Vec::with_capacity(universe.len());
    let mut facts_found = 0usize;
    let mut liquidity_found = 0usize;
    let mut corporate_action_suspect = 0usize;
    for entry in &universe {
        let mut reasons: Vec<String> = Vec::new();
        let facts = load_facts(&paths.observe_dir, &entry.symbol);
        if facts.is_some() {
            facts_found += 1;
        }
        let sector_row = sector_rows.get(&entry.symbol);
        match sector_row {
            None => reasons.push("screener_row_missing".to_string()),
            Some(row) if row.sector.is_empty() => reasons.push("sector_blank".to_string()),
            Some(_) => {}
        }
        let market_cap = sector_row.and_then(|row| row.market_cap_usd);
        let (financial, axis_reasons) =
            axis_values_from_facts(facts.as_ref(), market_cap, &trading_date);
        reasons.extend(axis_reasons);

        let symbol_bars = if ledger_days.is_empty() {
            Vec::new()
        } else {
            bars_of(&panel, &entry.symbol, &mom_start, &price_asof)
        };
        let series: Vec<(&str, f64)> = symbol_bars
            .iter()
            .filter(|bar| bar.date <= mom_end)
            .map(|bar| (bar.date.as_str(), bar.close))
            .collect();
        let momentum = intermediate_momentum(
            &series,
            &start_deadline,
            &end_floor,
            params.momentum_min_bars,
        );
        if momentum.is_none() {
            if !series.is_empty()
                && has_corporate_action_jump(&series, CORPORATE_ACTION_LOG_RETURN_LIMIT)
            {
                corporate_action_suspect += 1;
                reasons.push("corporate_action_suspect".to_string());
            } else if series.is_empty() {
                reasons.push("momentum_history_missing".to_string());
            } else {
                reasons.push("momentum_window_unusable".to_string());
            }
        }
        let liquidity_bars: Vec<&Bar> = symbol_bars
            .iter()
            .filter(|bar| bar.date >= liquidity_start)
            .collect();
        let dollar_volume = median_dollar_volume(&liquidity_bars, params.liquidity_min_bars);
        match dollar_volume {
            None if liquidity_bars.is_empty() => {
                reasons.push("liquidity_history_missing".to_string());
            }
            None => reasons.push("liquidity_window_unusable".to_string()),
            Some(_) => liquidity_found += 1,
        }
        let latest_bar = symbol_bars.iter().rev().find(|bar| bar.date == price_asof);
        let used_financials = financial.iter().any(Option::is_some);
        // The facts' as-of fields only when a financial axis was used.
        let used = facts.as_ref().filter(|_| used_financials);
        inputs.push(ScreenInput {
            symbol: entry.symbol.clone(),
            name: entry.name.clone(),
            exchange: entry.exchange.clone(),
            sector: sector_row.map(|row| row.sector.clone()).unwrap_or_default(),
            market_cap_usd: market_cap,
            axis_values: [
                financial[0],
                financial[1],
                financial[2],
                financial[3],
                momentum,
            ],
            median_dollar_volume_usd: dollar_volume,
            close: latest_bar.map(|bar| bar.close),
            close_date: latest_bar.map(|bar| bar.date.clone()).unwrap_or_default(),
            fiscal_period_end: used
                .map(|f| f.fiscal_period_end.clone())
                .unwrap_or_default(),
            total_equity_asof: used
                .map(|f| f.total_equity_asof.clone())
                .unwrap_or_default(),
            shares_asof: used.map(|f| f.shares_asof.clone()).unwrap_or_default(),
            ttm_available: used_financials,
            ttm_incomplete: facts
                .as_ref()
                .is_some_and(|f| used_financials && f.newer_quarter_available),
            blank_reasons: dedupe(reasons),
        });
    }
    // The bars are done with; the session counts and coverage stay for the settlement's
    // availability (the settlement range is inside this read's).
    let sessions_panel = DailyPanel {
        session_rows: panel.session_rows,
        covered: panel.covered,
        ..DailyPanel::default()
    };

    let snapshot = build(
        &inputs,
        &BuildArgs {
            trading_date: &trading_date,
            generated_at_utc: &generated_at,
            price_asof: &price_asof,
            momentum_window: (&mom_start, &mom_end),
            value_asof: &value_asof,
            sector_asof: &sector_asof,
            params: &params,
        },
    );
    let doc = document(&snapshot, &inputs);
    read_document(&doc).map_err(|e| input_err(format!("core screen contract: {e}")))?;
    let text = Dumps::DEFAULT.text(&doc);
    let put = core_screen::put(&paths.analysis_lake, &text, wall_ns())
        .map_err(|e| ScreenError::Write(format!("core screen lake: {e}")))?;
    let locator = format!(
        "{}/core_screen market={MARKET} date={trading_date}",
        path_text(&paths.analysis_lake)
    );

    log(&format!(
        "us core screen {trading_date}: 유니버스 {} · 재무보유 {facts_found} · 랭킹 {} · 제외 {} · 모멘텀창 {mom_start}~{mom_end} · 유동성 {liquidity_found}종목({liquidity_start}~{price_asof}) · 가격원장 {}세션 · 재무 asof {} · 섹터 asof {} → {locator}",
        snapshot.universe_count,
        snapshot.rows.len(),
        snapshot.exclusions.len(),
        ledger_days.len(),
        if value_asof.is_empty() {
            "—"
        } else {
            value_asof.as_str()
        },
        if sector_asof.is_empty() {
            "—"
        } else {
            sector_asof.as_str()
        },
    ));
    if ledger_days.len() < params.required_trading_days() {
        log(&format!(
            "  주의: 가격 원장 {}세션 < 필요 {} — 모멘텀 축은 축적 전까지 전량 결측이다(밸류·퀄리티만으로 등재).",
            ledger_days.len(),
            params.required_trading_days()
        ));
    }
    if corporate_action_suspect > 0 {
        log(&format!(
            "  모멘텀 omit(corporate_action_suspect) {corporate_action_suspect}종 — 창 안에 조정기준 불연속 의심 점프(인접 세션 로그수익 |Δ| ≥ 0.4)."
        ));
    }
    log(&format!(
        "  실현 노출: 가격yield {}% · 퀄리티 {}% · 모멘텀 {}% (설계 38.9/38.9/22.2) · family 등재 {{'momentum': {}, 'quality': {}, 'value': {}}}",
        py_fixed(snapshot.realized[0] * 100.0, 1),
        py_fixed(snapshot.realized[1] * 100.0, 1),
        py_fixed(snapshot.realized[2] * 100.0, 1),
        snapshot.family_counts[2],
        snapshot.family_counts[1],
        snapshot.family_counts[0],
    ));
    if let Some(PyValue::Dict(counts)) =
        doc.as_dict().and_then(|d| d.get("exclusion_reason_counts"))
        && !counts.is_empty()
    {
        let top: Vec<String> = counts
            .entries()
            .iter()
            .take(6)
            .map(|(k, v)| format!("{k} {}", v.py_str()))
            .collect();
        log(&format!("  제외 사유 상위: {}", top.join(", ")));
    }
    if options.print_top > 0 && !snapshot.rows.is_empty() {
        print_top(&snapshot, &inputs, options.print_top, log);
    }

    if options.skip_forward {
        log("forward 등록 생략(--skip-forward)");
        return Ok(ScreenRun {
            document: text,
            put,
            locator,
            forward: None,
        });
    }
    let registration = forward::RegistrationSource {
        screen_date: trading_date.clone(),
        generated_at_utc: generated_at.clone(),
        price_asof: price_asof.clone(),
        universe_count: snapshot.universe_count,
        ranked_count: snapshot.rows.len(),
        top_n: snapshot.top_n,
        top_symbols: snapshot.rows[..snapshot.top_n]
            .iter()
            .map(|row| inputs[row.input].symbol.clone())
            .collect(),
        family_counts: snapshot.family_counts,
    };
    let settled = forward::register_and_settle(
        &forward::ForwardContext {
            learning_dir: &paths.learning_dir,
            analysis_lake: &paths.analysis_lake,
            canonical_lake: &paths.canonical_lake,
            calendar: &calendar,
            latest,
            reference: universe.len(),
            generated_at_utc: &generated_at,
            screen_sessions: Some((mom_start_day, &sessions_panel)),
        },
        &registration,
        &locator,
        log,
    )?;
    log(&format!(
        "forward 등록: 등재일 {trading_date} · 상위 {} 예측 (primary +21거래일 NEXT_OPEN rank-IC) · 정산 {}셀 · 대기 {}셀 → {}",
        snapshot.top_n,
        settled.measured_cell_count,
        settled.pending_cell_count,
        path_text(&settled.path)
    ));
    Ok(ScreenRun {
        document: text,
        put,
        locator,
        forward: Some(settled),
    })
}

/// `_print_top`: the first `count` rows as a fixed-width table.
fn print_top(snapshot: &Snapshot, inputs: &[ScreenInput], count: usize, log: &mut dyn FnMut(&str)) {
    let header = format!(
        "{:>3} {:<8} {:<7} {:<24} {:>6} {:>6} {:>7} {:>5} {:>12}",
        "#", "symbol", "exch", "sector", "score", "value", "quality", "mom", "cap($M)"
    );
    log(&header);
    log(&"-".repeat(header.chars().count()));
    for (rank, row) in snapshot.rows.iter().take(count).enumerate() {
        let source = &inputs[row.input];
        let cell = |family: usize| {
            row.families[family]
                .map_or_else(|| "—".to_string(), |v| format!("{:>5}", py_fixed(v, 0)))
        };
        let sector: String = if source.sector.is_empty() {
            "—".to_string()
        } else {
            source.sector.chars().take(24).collect()
        };
        let cap = source
            .market_cap_usd
            .filter(|c| *c != 0.0)
            .map_or(0.0, |c| c / 1e6);
        log(&format!(
            "{:>3} {:<8} {:<7} {:<24} {:>6} {} {} {} {:>12}",
            rank + 1,
            source.symbol,
            source.exchange,
            sector,
            py_fixed(row.composite, 1),
            cell(0),
            cell(1),
            cell(2),
            thousands(&py_fixed(cap, 0)),
        ));
    }
}

/// `format(x, ',.0f')` from the `.0f` text: a comma every three digits.
fn thousands(fixed: &str) -> String {
    let (sign, digits) = fixed
        .strip_prefix('-')
        .map_or(("", fixed), |rest| ("-", rest));
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

fn wall_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_ranks_share_ties_and_skip_unknown() {
        let out = percentile_ranks(&[Some(3.0), None, Some(1.0), Some(1.0), Some(f64::INFINITY)]);
        assert_eq!(out, vec![Some(100.0), None, Some(25.0), Some(25.0), None]);
        assert_eq!(percentile_ranks(&[Some(7.0)]), vec![Some(50.0)]);
    }

    #[test]
    fn a_thin_or_flat_cross_section_ranks_nobody() {
        let flat = vec![Some(1.0); 40];
        assert!(normalize_batch(&flat, 30).iter().all(Option::is_none));
        let thin: Vec<Option<f64>> = (0..5).map(|i| Some(f64::from(i))).collect();
        assert!(normalize_batch(&thin, 30).iter().all(Option::is_none));
    }

    #[test]
    fn momentum_is_anchored_and_jumps_only_name_the_omission() {
        let series = [("20250820", 100.0), ("20260723", 130.0)];
        assert!(
            intermediate_momentum(&series, "20250827", "20260716", 2)
                .is_some_and(|m| (m - 0.3).abs() < 1e-12)
        );
        let drifted = [("20251001", 100.0), ("20260723", 130.0)];
        assert_eq!(
            intermediate_momentum(&drifted, "20250827", "20260716", 2),
            None
        );
        let split = [("a", 100.0), ("b", 100.0), ("c", 25.0), ("d", 37.0)];
        assert!(has_corporate_action_jump(
            &split,
            CORPORATE_ACTION_LOG_RETURN_LIMIT
        ));
        let normal = [("a", 100.0), ("b", 72.0)];
        assert!(!has_corporate_action_jump(
            &normal,
            CORPORATE_ACTION_LOG_RETURN_LIMIT
        ));
    }

    #[test]
    fn vintage_labels_and_thousands() {
        assert_eq!(vintage_label("20260331"), "2026Q1");
        assert_eq!(vintage_label("20251231"), "2025FY");
        assert_eq!(vintage_label("20260430"), "2026M04");
        assert_eq!(vintage_label(""), "unknown");
        assert_eq!(thousands("1234567"), "1,234,567");
        assert_eq!(thousands("12"), "12");
    }

    #[test]
    fn market_caps_parse_like_the_screener_reader() {
        assert_eq!(parse_market_cap(&PyValue::from("$1,234.50")), Some(1234.5));
        assert_eq!(parse_market_cap(&PyValue::from("0.00")), None);
        assert_eq!(parse_market_cap(&PyValue::from("abc")), None);
        assert_eq!(parse_market_cap(&PyValue::Null), None);
        assert_eq!(parse_market_cap(&PyValue::Float(5e9)), Some(5e9));
    }
}
