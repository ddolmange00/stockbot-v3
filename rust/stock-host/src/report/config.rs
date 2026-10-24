//! The report's configuration (`config/company_report.v1.json`): engine, budget, the entry
//! opinion's call, prices, worker limits and the valuation assumptions (grade D in the report,
//! `[U]` until the owner confirms).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The configuration file below the repository root.
pub const CONFIG_FILE: &str = "config/company_report.v1.json";
/// Its schema.
pub const CONFIG_SCHEMA: &str = "company_report_config.v1";
/// The efforts `output_config.effort` takes.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// The models' output ceiling per call (128K; the engine streams, so any size up to it is safe).
pub const MAX_TOKENS_CEILING: u32 = 128_000;

/// The whole file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportConfig {
    /// [`CONFIG_SCHEMA`].
    pub schema: String,
    /// The engine.
    pub engine: EngineSettings,
    /// The budget (per request, per month).
    pub budget: BudgetSettings,
    /// The entry opinion's call (FIX-1025 E15).
    pub opinion: OpinionSettings,
    /// The price table.
    pub prices: PriceTable,
    /// The worker's limits.
    pub worker: WorkerSettings,
    /// The valuation assumptions.
    pub valuation: ValuationAssumptions,
}

/// The engine settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngineSettings {
    /// The model that writes.
    pub model: String,
    /// The models the file may name.
    pub models_allowed: Vec<String>,
    /// The Messages API endpoint.
    pub endpoint: String,
    /// The `anthropic-version` header.
    pub anthropic_version: String,
    /// `output_config.effort` ([`EFFORTS`]).
    pub effort: String,
    /// Whether a policy decline is re-run server-side (`fallbacks: "default"`, Claude API only).
    pub server_side_fallback: bool,
    /// Output tokens at most per call (thinking included).
    pub max_tokens: u32,
    /// One call's hard limit, the whole stream.
    pub request_timeout_s: u64,
    /// A stalled stream's limit: no byte for this long fails the call.
    pub idle_timeout_s: u64,
    /// The key file below the repository root.
    pub env_file: String,
    /// The one name read from it.
    pub key_name: String,
}

/// The budget (정민님 2026-10-25, FIX-1025 E15): one request — a company report or an entry
/// opinion, all its calls — costs at most `request_cap_usd`, and the KST month's calls together
/// at most `monthly_cap_usd` (the month's API top-up). A call whose worst case would pass either
/// is not made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BudgetSettings {
    /// USD per request at most.
    pub request_cap_usd: f64,
    /// USD per KST calendar month at most.
    pub monthly_cap_usd: f64,
    /// Always `KST`.
    pub month: String,
    /// Whose decision, when.
    #[serde(default)]
    pub decision: Option<String>,
}

/// The entry opinion's call: the engine's model and key, its own effort and output bound.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpinionSettings {
    /// `output_config.effort` ([`EFFORTS`]).
    pub effort: String,
    /// Output tokens at most (thinking included).
    pub max_tokens: u32,
    /// What it is.
    #[serde(default)]
    pub note: Option<String>,
}

/// One model's prices, USD per million tokens.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelPrices {
    /// Uncached input.
    pub input: f64,
    /// A five-minute cache write.
    pub cache_write_5m: f64,
    /// A cache read.
    pub cache_read: f64,
    /// Output.
    pub output: f64,
}

/// The price table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PriceTable {
    /// Its revision (date and source).
    pub revision: String,
    /// Per model.
    pub usd_per_mtok: BTreeMap<String, ModelPrices>,
}

/// The worker's limits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkerSettings {
    /// Queue poll interval.
    pub poll_ms: u64,
    /// The resident-set cap: above it the worker finishes its request and exits.
    pub rss_cap_mb: u64,
}

/// One scenario's DCF shifts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DcfShift {
    /// Added to the explicit-years growth, %p.
    pub growth_shift_pct: f64,
    /// Added to the WACC, %p.
    pub wacc_shift_pct: f64,
}

/// A per-scenario value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scenarios<T> {
    /// Bear.
    pub bear: T,
    /// Base.
    pub base: T,
    /// Bull.
    pub bull: T,
}

/// Where a market's risk-free rate is read: a `features.v1` series, as of the bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskFreeSource {
    /// The feature id (`kr_rate_ktb_10y`).
    pub feature: String,
    /// The source as the cover's assumption table states it.
    pub source: String,
}

/// A per-market percentage with its source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourcedPct {
    /// Per market, %.
    pub pct: BTreeMap<String, f64>,
    /// The source (one text, or per market).
    pub source: Value,
    /// The source's address, when one.
    #[serde(default)]
    pub url: Option<String>,
    /// The source's addresses per market, when several.
    #[serde(default)]
    pub urls: Option<BTreeMap<String, String>>,
    /// When the source was read.
    #[serde(default)]
    pub read_at: Option<String>,
    /// The rule that bounds it, when one.
    #[serde(default)]
    pub rule: Option<String>,
    /// What else the table shows beside it.
    #[serde(default)]
    pub effective: Option<String>,
}

/// The valuation assumptions (lead 46 2026-10-14: from data and dated sources; printed on the
/// cover's assumption table).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValuationAssumptions {
    /// Their revision.
    pub revision: String,
    /// What the table says about them.
    #[serde(default)]
    pub note: Option<String>,
    /// The risk-free series per market.
    pub risk_free: BTreeMap<String, RiskFreeSource>,
    /// The equity risk premium per market.
    pub equity_premium: SourcedPct,
    /// Terminal growth per market.
    pub terminal_growth: SourcedPct,
    /// The statutory tax rate per market.
    pub tax_rate: SourcedPct,
    /// How the cost of debt is taken.
    pub debt_cost: String,
    /// Cost of debt over the risk-free rate where no interest cost is filed, %p.
    pub debt_spread_pct: f64,
    /// DCF explicit years.
    pub dcf_years: u32,
    /// How the explicit-years growth is taken.
    pub dcf_growth: String,
    /// The explicit-years growth cap, %.
    pub dcf_growth_cap_pct: f64,
    /// The explicit-years growth floor, %.
    pub dcf_growth_floor_pct: f64,
    /// Weekly returns in the beta window.
    pub beta_weeks: usize,
    /// Weekly returns at least.
    pub beta_min_weeks: usize,
    /// The index each board's beta is measured against.
    pub beta_index: BTreeMap<String, String>,
    /// S-RIM persistence per scenario.
    pub rim_persistence: Scenarios<f64>,
    /// DCF shifts per scenario.
    pub dcf_scenarios: Scenarios<DcfShift>,
    /// Years of the multiple bands.
    pub band_years: u32,
    /// Band quantiles per scenario.
    pub band_quantiles: Scenarios<f64>,
}

impl ReportConfig {
    /// Reads and checks the file below `root`.
    pub fn load(root: &Path) -> Result<ReportConfig, String> {
        let path = root.join(CONFIG_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("{}: 읽지 못함 — {e}", path.display()))?;
        let config: ReportConfig = serde_json::from_str(&text)
            .map_err(|e| format!("{}: 형식 오류 — {e}", path.display()))?;
        config.check()?;
        Ok(config)
    }

    /// The model's prices, or why the configured model has none.
    pub fn model_prices(&self) -> Result<ModelPrices, String> {
        self.prices
            .usd_per_mtok
            .get(&self.engine.model)
            .copied()
            .ok_or_else(|| format!("단가표에 모델 {} 이 없음", self.engine.model))
    }

    fn check(&self) -> Result<(), String> {
        if self.schema != CONFIG_SCHEMA {
            return Err(format!("schema {:?} ≠ {CONFIG_SCHEMA}", self.schema));
        }
        if !self.engine.models_allowed.contains(&self.engine.model) {
            return Err(format!("허용되지 않은 모델 {}", self.engine.model));
        }
        if !EFFORTS.contains(&self.engine.effort.as_str()) {
            return Err(format!(
                "effort {:?} 가 {EFFORTS:?} 중 하나가 아님",
                self.engine.effort
            ));
        }
        if self.engine.max_tokens == 0 || self.engine.max_tokens > MAX_TOKENS_CEILING {
            return Err(format!(
                "max_tokens {} 가 1..={MAX_TOKENS_CEILING} 밖",
                self.engine.max_tokens
            ));
        }
        if self.engine.idle_timeout_s == 0
            || self.engine.idle_timeout_s > self.engine.request_timeout_s
        {
            return Err("idle_timeout_s 는 0 보다 크고 request_timeout_s 이하".to_owned());
        }
        if self.engine.key_name != "ANTHROPIC_API_KEY" {
            return Err("키 이름은 ANTHROPIC_API_KEY 하나만".to_owned());
        }
        if !self.engine.endpoint.starts_with("https://") {
            return Err("엔드포인트는 https 만".to_owned());
        }
        let caps = [self.budget.request_cap_usd, self.budget.monthly_cap_usd];
        if !caps.iter().all(|cap| cap.is_finite() && *cap >= 0.0) {
            return Err("요청당·월 상한이 0 이상 유한값이 아님".to_owned());
        }
        if self.budget.request_cap_usd > self.budget.monthly_cap_usd {
            return Err("요청당 상한이 월 상한보다 큼".to_owned());
        }
        if self.budget.month != "KST" {
            return Err("예산의 달은 KST 만".to_owned());
        }
        if !EFFORTS.contains(&self.opinion.effort.as_str()) {
            return Err(format!(
                "진입 조언 effort {:?} 가 {EFFORTS:?} 중 하나가 아님",
                self.opinion.effort
            ));
        }
        if self.opinion.max_tokens == 0 || self.opinion.max_tokens > MAX_TOKENS_CEILING {
            return Err(format!(
                "진입 조언 max_tokens {} 가 1..={MAX_TOKENS_CEILING} 밖",
                self.opinion.max_tokens
            ));
        }
        self.model_prices().map(|_| ())
    }
}

/// The cost of one call by `prices`, USD.
pub fn cost_usd(
    prices: &ModelPrices,
    input: u64,
    cache_write: u64,
    cache_read: u64,
    output: u64,
) -> f64 {
    (input as f64 * prices.input
        + cache_write as f64 * prices.cache_write_5m
        + cache_read as f64 * prices.cache_read
        + output as f64 * prices.output)
        / 1_000_000.0
}

/// The most a call can cost before it is made: every input token at the dearer of the input and
/// cache-write prices, plus `max_tokens` of output.
pub fn worst_case_usd(prices: &ModelPrices, input_tokens_estimate: u64, max_tokens: u32) -> f64 {
    let input_price = prices.input.max(prices.cache_write_5m);
    (input_tokens_estimate as f64 * input_price + f64::from(max_tokens) * prices.output)
        / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_file_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let config = ReportConfig::load(&root).expect("config/company_report.v1.json");
        // 정민님 2026-10-14 01:5x: Sonnet 5.5 at effort xhigh.
        assert_eq!(config.engine.model, "claude-sonnet-5-5");
        assert_eq!(config.engine.effort, "xhigh");
        assert!(config.engine.server_side_fallback);
        assert_eq!(config.engine.max_tokens, 64_000);
        // 정민님 2026-10-25: $10 per request, $200 a month.
        assert!((config.budget.request_cap_usd - 10.0).abs() < 1e-9);
        assert!((config.budget.monthly_cap_usd - 200.0).abs() < 1e-9);
        assert_eq!(config.budget.month, "KST");
        assert_eq!(config.opinion.effort, "high");
        let prices = config.model_prices().unwrap();
        // 1M input + 1M output on Sonnet 5.5 = $2 + $10.
        assert!((cost_usd(&prices, 1_000_000, 0, 0, 1_000_000) - 12.0).abs() < 1e-9);
        // 100k input tokens worst case at the cache-write price ($2.50), 64k output ($10).
        assert!((worst_case_usd(&prices, 100_000, 64_000) - (0.25 + 0.64)).abs() < 1e-9);
        // The server-side fallback's target (Sonnet 5) is priced too.
        assert!(config.prices.usd_per_mtok.contains_key("claude-sonnet-5"));
        let valuation = &config.valuation;
        assert_eq!(valuation.risk_free["KR"].feature, "kr_rate_ktb_10y");
        assert_eq!(valuation.equity_premium.pct["KR"], 4.87);
        assert_eq!(valuation.tax_rate.pct["US"], 25.57);
    }
}
