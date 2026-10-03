//! External context → `decision_feature_bundle.v1` and its shrink-only
//! authority (`STRATEGY.md` 데이터 정직성 계약: "외부 축은
//! `decision_feature_bundle.v1` 로만 판단에 들어간다").
//!
//! A rule-for-rule port of the Python originals (STR-25, 2026-10-03), which
//! were deleted with it:
//!
//! * `stockbot/analysis/external_context_policy.py`
//!   (`validate_external_context_policy`) → [`validate_policy`];
//! * `stockbot/analysis/decision_feature_bundle.py`
//!   (`build_decision_feature_bundle`, `evaluate_eligibility`,
//!   `DecisionFeatureBundle.to_dict`) → [`build_bundle`], [`eligibility`],
//!   [`DecisionFeatureBundle::to_json`];
//! * `stockbot/entry/entry_decider.py` (`decide_external_context_entry`,
//!   `evaluate_exit_with_external_context`) → [`decide_entry`], [`decide_exit`].
//!
//! Every value is pinned against the Python itself by
//! `tests/fixtures/external_context_parity.json`
//! (`gen_external_context_parity.py`, run on the last revision that had the
//! originals), including the bundle id — a SHA-256 over CPython's
//! `json.dumps(..., sort_keys=True, separators=(",", ":"))` text — so the float
//! arithmetic here keeps CPython's: `sum()` is Neumaier's compensated sum
//! (`py_sum`), `statistics.fmean(data, weights)` is `math.sumprod(data,
//! weights) / math.fsum(weights)` with `sumprod`'s triple-length accumulator,
//! `round(x, n)` rounds half-even on the exact value, and floats print as
//! `repr(float)`.
//!
//! # Scope
//!
//! Observation only, as the Python was: nothing in the runner calls this yet,
//! no producer of evidence rows exists after the legacy desk export's
//! `external_context_features` was retired (STR-25 S3), and the repository
//! policy (`config/external_context_policy.json`) is `SHADOW_DECISION`. The
//! entry decision can only shrink or veto an entry the baseline already
//! allowed, and only under paper/live authority; it never blocks a protective
//! exit. No weight here is new.
//!
//! Pure: no clock, no I/O, no environment.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use stock_data::quant::fsum;
use stock_data::screen::pyf::py_sum;

/// `DecisionFeatureBundle.to_dict()["schema"]`.
pub const BUNDLE_SCHEMA: &str = "decision_feature_bundle.v1";
/// The policy document's `schema`.
pub const POLICY_SCHEMA: &str = "external_context_policy.v1";

/// Who may act on a bundle (`FeatureAuthority`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FeatureAuthority {
    /// Display and measurement only.
    ObserveOnly,
    /// May rank and watchlist in Shadow.
    ShadowDecision,
    /// May shrink or veto paper/shadow entries.
    PaperDecision,
    /// May shrink or veto live entries too.
    LiveDecision,
}

impl FeatureAuthority {
    /// The wire value.
    pub const fn code(self) -> &'static str {
        match self {
            Self::ObserveOnly => "OBSERVE_ONLY",
            Self::ShadowDecision => "SHADOW_DECISION",
            Self::PaperDecision => "PAPER_DECISION",
            Self::LiveDecision => "LIVE_DECISION",
        }
    }

    /// Parses a wire value.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "OBSERVE_ONLY" => Some(Self::ObserveOnly),
            "SHADOW_DECISION" => Some(Self::ShadowDecision),
            "PAPER_DECISION" => Some(Self::PaperDecision),
            "LIVE_DECISION" => Some(Self::LiveDecision),
            _ => None,
        }
    }
}

/// One group's policy.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupPolicy {
    /// Non-negative finite weight.
    pub weight: f64,
    /// The group must be observed for an entry-grade bundle.
    pub mandatory_for_entry: bool,
}

/// A validated `external_context_policy.v1`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalContextPolicy {
    /// Trimmed, non-empty.
    pub version: String,
    /// The bundles' authority.
    pub authority: FeatureAuthority,
    /// Groups in name order (the order every sum runs in).
    pub groups: BTreeMap<String, GroupPolicy>,
    /// Coverage below this is `INSUFFICIENT_COVERAGE`.
    pub min_entry_coverage: f64,
    /// The LLM delta bound (validated, not used by the bundle).
    pub llm_max_abs_delta: f64,
    /// The raw `calibration` value (a mapping with `slope`/`intercept`, or not).
    pub calibration: Value,
}

/// Why a policy or an input was refused — the Python's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextError(pub String);

impl std::fmt::Display for ContextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ContextError {}

fn err<T>(message: impl Into<String>) -> Result<T, ContextError> {
    Err(ContextError(message.into()))
}

/// `validate_external_context_policy`.
pub fn validate_policy(source: &Value) -> Result<ExternalContextPolicy, ContextError> {
    let policy = source
        .as_object()
        .ok_or_else(|| ContextError("external context policy must be an object".into()))?;
    if policy.get("schema").and_then(Value::as_str) != Some(POLICY_SCHEMA) {
        return err("external context policy schema mismatch");
    }
    let authority = py_str(policy.get("authority"))
        .as_deref()
        .and_then(FeatureAuthority::parse)
        .ok_or_else(|| ContextError("unknown external context authority".into()))?;
    let version = match policy.get("version") {
        Some(Value::String(text)) if !py_strip(text).is_empty() => py_strip(text).to_string(),
        _ => return err("external context policy version must be a non-empty string"),
    };
    let groups = match policy.get("groups") {
        Some(Value::Object(groups)) if !groups.is_empty() => groups,
        _ => return err("external context policy groups are required"),
    };
    let mut total = 0.0_f64;
    let mut normalized = BTreeMap::new();
    // `sorted(groups.items())`: a JSON object's keys are unique strings.
    let mut names: Vec<&String> = groups.keys().collect();
    names.sort();
    for name in names {
        let Some(raw) = groups[name].as_object() else {
            return err(format!("group policy must be an object: {name}"));
        };
        let weight = py_float(raw.get("weight"))?;
        if !weight.is_finite() || weight < 0.0 {
            return err(format!(
                "group weight must be finite and non-negative: {name}"
            ));
        }
        total += weight;
        normalized.insert(
            name.clone(),
            GroupPolicy {
                weight,
                mandatory_for_entry: raw.get("mandatory_for_entry").is_some_and(truthy),
            },
        );
    }
    if total <= 0.0 {
        return err("external context group weights sum to zero");
    }
    let minimum = py_float(policy.get("min_entry_coverage"))?;
    if !minimum.is_finite() || !(0.0..=1.0).contains(&minimum) {
        return err("min_entry_coverage must be between 0 and 1");
    }
    let llm_limit = py_float(policy.get("llm_max_abs_delta"))?;
    if !llm_limit.is_finite() || llm_limit < 0.0 {
        return err("llm_max_abs_delta must be finite and non-negative");
    }
    Ok(ExternalContextPolicy {
        version,
        authority,
        groups: normalized,
        min_entry_coverage: minimum,
        llm_max_abs_delta: llm_limit,
        calibration: policy.get("calibration").cloned().unwrap_or(Value::Null),
    })
}

/// One group's feature (`DecisionFeature`).
#[derive(Clone, Debug, PartialEq)]
pub struct DecisionFeature {
    /// Group name.
    pub group: String,
    /// Confidence-weighted mean score in [-1, 1], rounded to 10 places;
    /// `None` when no row was accepted.
    pub score: Option<f64>,
    /// Mean confidence of the accepted rows (0 when none).
    pub confidence: f64,
    /// Accepted evidence ids, sorted.
    pub evidence_ids: Vec<String>,
    /// `OBSERVED` or `UNAVAILABLE`.
    pub status: &'static str,
    /// The latest accepted arrival, `isoformat()` in UTC.
    pub as_of_utc: Option<String>,
    /// Why rows were refused, sorted, each once.
    pub reason_codes: Vec<String>,
}

/// `decision_feature_bundle.v1`.
#[derive(Clone, Debug, PartialEq)]
pub struct DecisionFeatureBundle {
    /// `dfb_` + 24 hex of the canonical identity.
    pub bundle_id: String,
    /// Upper-cased market.
    pub market: String,
    /// Upper-cased symbol.
    pub symbol: String,
    /// The cutoff, `isoformat()` in UTC.
    pub pit_cutoff_utc: String,
    /// The policy's authority.
    pub authority: FeatureAuthority,
    /// The policy's version.
    pub policy_version: String,
    /// Observed weight / total weight, rounded to 10 places.
    pub coverage: f64,
    /// `USABLE` or `INSUFFICIENT_COVERAGE`.
    pub quality_status: &'static str,
    /// Every policy group, by name.
    pub features: BTreeMap<String, DecisionFeature>,
    /// `50 + 50 × Σ wᵢsᵢ / Σ wᵢ` over observed groups, rounded to 8 places.
    pub aggregate_score: Option<f64>,
    /// The policy calibration's logistic, rounded to 10 places.
    pub calibrated_probability: Option<f64>,
}

/// Evidence rows per group.
pub type Sources = BTreeMap<String, Vec<Value>>;

/// `build_decision_feature_bundle`.
pub fn build_bundle(
    symbol: &str,
    market: &str,
    pit_cutoff: &str,
    sources: &Sources,
    policy: &ExternalContextPolicy,
) -> Result<DecisionFeatureBundle, ContextError> {
    let cutoff = py_instant(pit_cutoff)
        .ok_or_else(|| ContextError("pit_cutoff must be an ISO-8601 instant".into()))?;
    let symbol = py_strip(symbol).to_uppercase();
    if symbol.is_empty() {
        return err("symbol is required");
    }
    let mut features = BTreeMap::new();
    for name in policy.groups.keys() {
        let rows: Vec<&Map<String, Value>> = sources
            .get(name)
            .map(|rows| rows.iter().filter_map(Value::as_object).collect())
            .unwrap_or_default();
        features.insert(name.clone(), feature(name, &rows, &symbol, cutoff)?);
    }
    let total_weight = py_sum(policy.groups.values().map(|g| g.weight));
    let observed_weight = py_sum(
        policy
            .groups
            .iter()
            .filter(|(name, _)| features[*name].score.is_some())
            .map(|(_, g)| g.weight),
    );
    let coverage = observed_weight / total_weight;
    let mandatory_missing = policy
        .groups
        .iter()
        .any(|(name, g)| g.mandatory_for_entry && features[name].score.is_none());
    let quality = if coverage < policy.min_entry_coverage || mandatory_missing {
        "INSUFFICIENT_COVERAGE"
    } else {
        "USABLE"
    };
    let weighted_score = py_sum(
        policy
            .groups
            .iter()
            .filter_map(|(name, g)| features[name].score.map(|score| g.weight * score)),
    );
    let aggregate = (observed_weight > 0.0)
        .then(|| py_round(50.0 + 50.0 * weighted_score / observed_weight, 8));
    let probability = match (&policy.calibration, aggregate) {
        (Value::Object(calibration), Some(aggregate)) => {
            match (
                finite(calibration.get("slope")),
                finite(calibration.get("intercept")),
            ) {
                (Some(slope), Some(intercept)) => {
                    let exponent = py_max(-700.0, py_min(700.0, -(intercept + slope * aggregate)));
                    Some(py_round(1.0 / (1.0 + exponent.exp()), 10))
                }
                _ => None,
            }
        }
        _ => None,
    };
    let mut bundle = DecisionFeatureBundle {
        bundle_id: String::new(),
        market: py_strip(market).to_uppercase(),
        symbol,
        pit_cutoff_utc: isoformat(cutoff),
        authority: policy.authority,
        policy_version: policy.version.clone(),
        coverage: py_round(coverage, 10),
        quality_status: quality,
        features,
        aggregate_score: aggregate,
        calibrated_probability: probability,
    };
    let canonical = Json::Object(vec![
        ("market", Json::Str(bundle.market.clone())),
        ("symbol", Json::Str(bundle.symbol.clone())),
        ("pit_cutoff_utc", Json::Str(bundle.pit_cutoff_utc.clone())),
        ("authority", Json::Str(bundle.authority.code().into())),
        ("policy_version", Json::Str(bundle.policy_version.clone())),
        ("coverage", Json::Float(bundle.coverage)),
        ("quality_status", Json::Str(bundle.quality_status.into())),
        ("features", features_json(&bundle.features)),
        ("aggregate_score", opt_float(bundle.aggregate_score)),
        (
            "calibrated_probability",
            opt_float(bundle.calibrated_probability),
        ),
    ]);
    let digest = Sha256::digest(canonical.dumps().as_bytes());
    bundle.bundle_id = format!("dfb_{}", &hex::encode(digest)[..24]);
    Ok(bundle)
}

impl DecisionFeatureBundle {
    /// `json.dumps(bundle.to_dict(), ensure_ascii=False, sort_keys=True,
    /// separators=(",", ":"))` — the persisted `decision_feature_bundle.v1`.
    pub fn to_json(&self) -> String {
        Json::Object(vec![
            ("bundle_id", Json::Str(self.bundle_id.clone())),
            ("market", Json::Str(self.market.clone())),
            ("symbol", Json::Str(self.symbol.clone())),
            ("pit_cutoff_utc", Json::Str(self.pit_cutoff_utc.clone())),
            ("authority", Json::Str(self.authority.code().into())),
            ("policy_version", Json::Str(self.policy_version.clone())),
            ("coverage", Json::Float(self.coverage)),
            ("quality_status", Json::Str(self.quality_status.into())),
            ("features", features_json(&self.features)),
            ("aggregate_score", opt_float(self.aggregate_score)),
            (
                "calibrated_probability",
                opt_float(self.calibrated_probability),
            ),
            ("schema", Json::Str(BUNDLE_SCHEMA.into())),
        ])
        .dumps()
    }
}

/// What a bundle may be used for (`DecisionEligibility`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eligibility {
    pub scan: bool,
    pub analysis: bool,
    pub rank: bool,
    pub watchlist: bool,
    pub entry: bool,
    pub reason_codes: Vec<String>,
}

/// `evaluate_eligibility`.
pub fn eligibility(bundle: &DecisionFeatureBundle) -> Eligibility {
    use FeatureAuthority::*;
    let usable = bundle.quality_status == "USABLE" && bundle.aggregate_score.is_some();
    let shadow_or_higher = matches!(
        bundle.authority,
        ShadowDecision | PaperDecision | LiveDecision
    );
    let entry = usable && matches!(bundle.authority, PaperDecision | LiveDecision);
    let mut reasons = Vec::new();
    if !usable {
        reasons.push(bundle.quality_status.to_string());
    }
    if !entry {
        reasons.push(format!("AUTHORITY_{}", bundle.authority.code()));
    }
    Eligibility {
        scan: bundle.aggregate_score.is_some(),
        analysis: bundle.aggregate_score.is_some(),
        rank: usable && shadow_or_higher,
        watchlist: usable && shadow_or_higher,
        entry,
        reason_codes: reasons,
    }
}

/// The identity a caller expects a bundle to carry (each part optional).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expected<'a> {
    pub symbol: Option<&'a str>,
    pub market: Option<&'a str>,
    pub bundle_id: Option<&'a str>,
}

/// `ExternalContextEntryDecision`.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryDecision {
    pub allowed: bool,
    pub applied_to_entry: bool,
    pub counterfactual_allowed: bool,
    pub size_multiplier: f64,
    pub reason_codes: Vec<String>,
    pub bundle_id: String,
    pub policy_version: String,
}

/// `decide_external_context_entry`: a shrink-only decision that never widens
/// the baseline entry authority. Context not applied in `mode` is
/// informational and can neither veto nor expand.
pub fn decide_entry(
    bundle: &DecisionFeatureBundle,
    mode: &str,
    invalidated: bool,
    expected: &Expected<'_>,
) -> EntryDecision {
    use FeatureAuthority::*;
    let identity_mismatch = expected
        .symbol
        .is_some_and(|s| s.to_uppercase() != bundle.symbol)
        || expected
            .market
            .is_some_and(|m| m.to_uppercase() != bundle.market)
        || expected.bundle_id.is_some_and(|id| id != bundle.bundle_id);
    let eligible = eligibility(bundle);
    let counterfactual = eligible.rank && !invalidated && !identity_mismatch;
    let mode = py_strip(mode).to_lowercase();
    let applied = (mode == "live" && bundle.authority == LiveDecision)
        || (matches!(mode.as_str(), "paper" | "shadow")
            && matches!(bundle.authority, PaperDecision | LiveDecision));
    let mut reasons = eligible.reason_codes.clone();
    if identity_mismatch {
        reasons.push("BUNDLE_IDENTITY_MISMATCH".into());
    }
    if invalidated {
        reasons.push("EXTERNAL_CONTEXT_INVALIDATED".into());
    }
    if !applied {
        reasons.push("EXTERNAL_CONTEXT_NOT_APPLIED".into());
    }
    let multiplier = match bundle.aggregate_score {
        Some(score) if applied && score < 50.0 => py_max(0.0, py_min(1.0, 0.5 + score / 100.0)),
        _ => 1.0,
    };
    let mut seen = BTreeSet::new();
    reasons.retain(|reason| seen.insert(reason.clone()));
    EntryDecision {
        allowed: !(applied && (invalidated || identity_mismatch || !eligible.entry)),
        applied_to_entry: applied,
        counterfactual_allowed: counterfactual,
        size_multiplier: multiplier,
        reason_codes: reasons,
        bundle_id: bundle.bundle_id.clone(),
        policy_version: bundle.policy_version.clone(),
    }
}

/// `evaluate_exit_with_external_context`: external context never blocks an
/// exit, and a protective exit says so.
pub fn decide_exit(_decision: &EntryDecision, protective_exit: bool) -> (bool, &'static str) {
    if protective_exit {
        (true, "PROTECTIVE_EXIT_INVARIANT")
    } else {
        (true, "EXTERNAL_CONTEXT_NO_EXIT_AUTHORITY")
    }
}

// ── one group ───────────────────────────────────────────────────────────────

const UNUSABLE_STATUS_TOKENS: [&str; 4] = ["STALE", "BROKEN", "ERROR", "UNAVAILABLE"];
const EVIDENCE_ID_KEYS: [&str; 5] = [
    "evidence_id",
    "event_id",
    "post_id",
    "relation_id",
    "signal_id",
];

fn feature(
    group: &str,
    rows: &[&Map<String, Value>],
    symbol: &str,
    cutoff: i64,
) -> Result<DecisionFeature, ContextError> {
    let mut accepted: Vec<(f64, f64, String, i64)> = Vec::new();
    let mut reasons: BTreeSet<&'static str> = BTreeSet::new();
    for row in rows {
        // The PIT cutoff is decided on arrival only: `as_of_utc` is the event
        // instant and can precede a post-cutoff arrival.
        let arrival = first_truthy(row.get("received_at_utc"), row.get("collected_at_utc"));
        let Some(received) = arrival
            .and_then(|v| py_str(Some(v)))
            .and_then(|t| py_instant(&t))
        else {
            reasons.insert("RECEIVED_AT_MISSING");
            continue;
        };
        if received > cutoff {
            reasons.insert("EVIDENCE_AFTER_CUTOFF");
            continue;
        }
        let mapped_symbol = row
            .get("symbol")
            .filter(|v| truthy(v))
            .and_then(|v| py_str(Some(v)))
            .map(|t| py_strip(&t).to_uppercase())
            .unwrap_or_default();
        let mapped = mapped_symbols(row.get("mapped_symbols"))?;
        if !mapped_symbol.is_empty()
            && mapped_symbol != symbol
            && !mapped.iter().any(|m| m == symbol)
        {
            reasons.insert("SYMBOL_MISMATCH");
            continue;
        }
        if status_unusable(row.get("status")) {
            reasons.insert("EVIDENCE_UNUSABLE");
            continue;
        }
        let score = finite(row.get("score"));
        let confidence = finite(row.get("confidence"));
        let evidence_id = EVIDENCE_ID_KEYS.iter().find_map(|key| {
            row.get(*key)
                .filter(|v| truthy(v))
                .and_then(|v| py_str(Some(v)))
                .map(|t| py_strip(&t).to_string())
                .filter(|t| !t.is_empty())
        });
        let Some(score) = score.filter(|s| (-1.0..=1.0).contains(s)) else {
            reasons.insert("SCORE_INVALID");
            continue;
        };
        let Some(confidence) = confidence.filter(|c| (0.0..=1.0).contains(c)) else {
            reasons.insert("CONFIDENCE_INVALID");
            continue;
        };
        if confidence == 0.0 {
            reasons.insert("CONFIDENCE_ZERO");
            continue;
        }
        let Some(evidence_id) = evidence_id else {
            reasons.insert("EVIDENCE_ID_MISSING");
            continue;
        };
        accepted.push((score, confidence, evidence_id, received));
    }
    let reason_codes: Vec<String> = reasons.into_iter().map(str::to_string).collect();
    if accepted.is_empty() {
        return Ok(DecisionFeature {
            group: group.to_string(),
            score: None,
            confidence: 0.0,
            evidence_ids: Vec::new(),
            status: "UNAVAILABLE",
            as_of_utc: None,
            reason_codes,
        });
    }
    let scores: Vec<f64> = accepted.iter().map(|a| a.0).collect();
    let confidences: Vec<f64> = accepted.iter().map(|a| a.1).collect();
    // statistics.fmean(scores, weights=confidences) = sumprod / fsum(weights).
    let score = sumprod(&scores, &confidences) / fsum(&confidences);
    let confidence = fsum(&confidences) / confidences.len() as f64;
    let mut ids: Vec<String> = accepted.iter().map(|a| a.2.clone()).collect();
    ids.sort();
    let latest = accepted.iter().map(|a| a.3).max().unwrap_or(cutoff);
    Ok(DecisionFeature {
        group: group.to_string(),
        score: Some(py_round(score, 10)),
        confidence: py_round(confidence, 10),
        evidence_ids: ids,
        status: "OBSERVED",
        as_of_utc: Some(isoformat(latest)),
        reason_codes,
    })
}

fn first_truthy<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    a.filter(|v| truthy(v)).or(b.filter(|v| truthy(v)))
}

/// `{str(v).strip().upper() for v in row.get("mapped_symbols") or []}` —
/// a list, a string (its characters) or an object (its keys); anything else
/// truthy is not iterable and fails the build as the Python's `TypeError` did.
fn mapped_symbols(value: Option<&Value>) -> Result<Vec<String>, ContextError> {
    let up = |t: &str| py_strip(t).to_uppercase();
    match value {
        None => Ok(Vec::new()),
        Some(v) if !truthy(v) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items
            .iter()
            .map(|item| up(&py_str(Some(item)).unwrap_or_default()))
            .collect()),
        Some(Value::String(text)) => Ok(text.chars().map(|c| up(&c.to_string())).collect()),
        Some(Value::Object(map)) => Ok(map.keys().map(|k| up(k)).collect()),
        Some(other) => err(format!("mapped_symbols is not iterable: {other}")),
    }
}

/// `_status_unusable`: an explicitly unusable status, case and suffix
/// families included (`stale_cache`, `ERROR-TIMEOUT`, `UNAVAILABLE_…`). A row
/// without a status is accepted.
fn status_unusable(value: Option<&Value>) -> bool {
    let text = value
        .filter(|v| truthy(v))
        .and_then(|v| py_str(Some(v)))
        .map(|t| py_strip(&t).to_uppercase())
        .unwrap_or_default();
    text.split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit()))
        .any(|token| UNUSABLE_STATUS_TOKENS.contains(&token))
}

// ── CPython arithmetic ──────────────────────────────────────────────────────

/// `round(value, ndigits)`: correctly rounded, ties to even on the exact value.
fn py_round(value: f64, ndigits: usize) -> f64 {
    if !value.is_finite() {
        return value;
    }
    format!("{value:.ndigits$}").parse().unwrap_or(value)
}

/// `min(a, b)`: `b` only when it compares less (a NaN `b` keeps `a`).
fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// `max(a, b)`: `b` only when it compares greater.
fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

#[derive(Clone, Copy)]
struct DoubleLength {
    hi: f64,
    lo: f64,
}

/// CPython `dl_sum` (error-free sum).
fn dl_sum(a: f64, b: f64) -> DoubleLength {
    let x = a + b;
    let z = x - a;
    let y = (a - (x - z)) + (b - z);
    DoubleLength { hi: x, lo: y }
}

/// CPython `dl_mul` (error-free product through a fused multiply-add).
fn dl_mul(x: f64, y: f64) -> DoubleLength {
    let z = x * y;
    let zz = x.mul_add(y, -z);
    DoubleLength { hi: z, lo: zz }
}

/// `math.sumprod` over floats: CPython 3.12's triple-length accumulator
/// (`tl_fma`, `tl_to_d`), operation for operation.
fn sumprod(p: &[f64], q: &[f64]) -> f64 {
    let (mut hi, mut lo, mut tiny) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&x, &y) in p.iter().zip(q) {
        let pr = dl_mul(x, y);
        let sm = dl_sum(hi, pr.hi);
        let r1 = dl_sum(lo, pr.lo);
        let r2 = dl_sum(r1.hi, sm.lo);
        let next_tiny = tiny + r1.lo + r2.lo;
        if sm.hi.is_finite() {
            hi = sm.hi;
            lo = r2.hi;
            tiny = next_tiny;
        }
    }
    let last = dl_sum(lo, hi);
    tiny + last.lo + last.hi
}

// ── CPython values ──────────────────────────────────────────────────────────

/// Python truthiness of a JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// `str(value)` of a JSON scalar (`None` for a missing value).
fn py_str(value: Option<&Value>) -> Option<String> {
    Some(match value? {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) if !n.is_f64() => i.to_string(),
            (_, Some(f)) => py_float_repr(f),
            _ => n.to_string(),
        },
        Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}

/// `str.strip()` with Python's whitespace set.
fn py_strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// `float(value)` for the policy's numbers: a number, a numeric string or a
/// bool. A missing value or another type is refused (the Python's
/// `TypeError`/`ValueError`).
fn py_float(value: Option<&Value>) -> Result<f64, ContextError> {
    match value {
        Some(Value::Number(n)) => n
            .as_f64()
            .ok_or_else(|| ContextError(format!("float() of {n}"))),
        Some(Value::Bool(b)) => Ok(if *b { 1.0 } else { 0.0 }),
        Some(Value::String(s)) => parse_py_float(s)
            .ok_or_else(|| ContextError(format!("could not convert string to float: '{s}'"))),
        Some(Value::Object(o)) if o.get("$float").and_then(Value::as_str) == Some("nan") => {
            Ok(f64::NAN)
        }
        other => err(format!(
            "float() argument must be a string or a real number, not {}",
            other.map_or("NoneType".to_string(), |v| v.to_string())
        )),
    }
}

/// `_finite(value)`: `float(value)` when it converts and is finite, else `None`.
fn finite(value: Option<&Value>) -> Option<f64> {
    py_float(value).ok().filter(|f| f.is_finite())
}

/// Python `float(str)` for the forms a JSON document carries: optional
/// whitespace and sign, digits with optional `_` separators, a fraction and an
/// exponent, or `inf`/`infinity`/`nan`.
fn parse_py_float(text: &str) -> Option<f64> {
    let t = py_strip(text);
    let lower = t.to_ascii_lowercase();
    let unsigned = lower.trim_start_matches(['+', '-']);
    if matches!(unsigned, "inf" | "infinity" | "nan") {
        return lower.parse::<f64>().ok().or_else(|| {
            let negative = lower.starts_with('-');
            Some(match unsigned {
                "nan" => f64::NAN,
                _ if negative => f64::NEG_INFINITY,
                _ => f64::INFINITY,
            })
        });
    }
    if t.contains("__") || t.starts_with('_') || t.ends_with('_') {
        return None;
    }
    t.replace('_', "").parse::<f64>().ok()
}

/// `repr(float)`.
pub(crate) fn py_float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_string();
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let decpt = exponent + 1;
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if decpt <= -4 || decpt > 16 {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let shown = decpt - 1;
        out.push('e');
        out.push(if shown < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", shown.unsigned_abs()));
    } else if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..decpt.unsigned_abs() {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let point = decpt.unsigned_abs() as usize;
        if digits.len() <= point {
            out.push_str(&digits);
            for _ in digits.len()..point {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..point]);
            out.push('.');
            out.push_str(&digits[point..]);
        }
    }
    out
}

// ── instants ────────────────────────────────────────────────────────────────

/// `_instant`: `datetime.fromisoformat(text.replace("Z", "+00:00"))`, naive =
/// UTC, as microseconds since the epoch. The forms CPython 3.12 accepts and a
/// feed writes: an extended (`YYYY-MM-DD`) or basic (`YYYYMMDD`) date, then
/// any one separator and `HH[[:]MM[[:]SS[(.|,)f…]]]` (fraction digits beyond
/// six truncated), then an optional `±HH[[:]MM[[:]SS[.f…]]]` offset.
fn py_instant(text: &str) -> Option<i64> {
    let text = py_strip(text).replace('Z', "+00:00");
    let chars: Vec<char> = text.chars().collect();
    let date_len = if chars.get(4) == Some(&'-') { 10 } else { 8 };
    if chars.len() < date_len {
        return None;
    }
    let date_text: String = chars[..date_len].iter().collect();
    let format = if date_len == 10 { "%Y-%m-%d" } else { "%Y%m%d" };
    if !date_text.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return None;
    }
    let date = NaiveDate::parse_from_str(&date_text, format).ok()?;
    let (time, offset) = if chars.len() == date_len {
        (NaiveTime::MIN, 0)
    } else {
        let rest: String = chars[date_len + 1..].iter().collect();
        parse_time_and_offset(&rest)?
    };
    let tz = FixedOffset::east_opt(offset)?;
    let aware: DateTime<FixedOffset> = tz
        .from_local_datetime(&NaiveDateTime::new(date, time))
        .single()?;
    Some(aware.with_timezone(&Utc).timestamp_micros())
}

/// `HH[[:]MM[[:]SS]]` → its fields; `None` on any other shape.
fn clock_fields(text: &str) -> Option<Vec<u32>> {
    let parts: Vec<String> = if text.contains(':') {
        text.split(':').map(str::to_string).collect()
    } else {
        if !text.len().is_multiple_of(2) {
            return None;
        }
        text.as_bytes()
            .chunks(2)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect()
    };
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    parts
        .iter()
        .map(|p| {
            (p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        })
        .collect()
}

/// `f…` → microseconds (first six digits, right-padded).
fn fraction_micros(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let six: String = text.chars().chain(std::iter::repeat('0')).take(6).collect();
    six.parse().ok()
}

fn parse_time_and_offset(rest: &str) -> Option<(NaiveTime, i32)> {
    let split = rest.find(['+', '-']).unwrap_or(rest.len());
    let (clock, offset) = rest.split_at(split);
    let (hms, fraction) = match clock.split_once(['.', ',']) {
        Some((hms, fraction)) => (hms, Some(fraction)),
        None => (clock, None),
    };
    let fields = clock_fields(hms)?;
    let micros = match fraction {
        None => 0,
        Some(f) if fields.len() == 3 => fraction_micros(f)?,
        Some(_) => return None,
    };
    let time = NaiveTime::from_hms_micro_opt(
        fields[0],
        fields.get(1).copied().unwrap_or(0),
        fields.get(2).copied().unwrap_or(0),
        micros,
    )?;
    let offset = if offset.is_empty() {
        0
    } else {
        let sign = if offset.starts_with('-') { -1 } else { 1 };
        let body = &offset[1..];
        let (body, _fraction) = match body.split_once('.') {
            Some((b, f)) => (b, Some(f)),
            None => (body, None),
        };
        let f = clock_fields(body)?;
        let seconds = f[0] as i32 * 3600
            + f.get(1).copied().unwrap_or(0) as i32 * 60
            + f.get(2).copied().unwrap_or(0) as i32;
        if seconds >= 86_400 {
            return None;
        }
        sign * seconds
    };
    Some((time, offset))
}

/// `datetime.isoformat()` of a UTC instant (microseconds since the epoch).
fn isoformat(micros: i64) -> String {
    let at = DateTime::<Utc>::from_timestamp_micros(micros).unwrap_or_default();
    let base = at.format("%Y-%m-%dT%H:%M:%S").to_string();
    let us = at.timestamp_subsec_micros();
    if us == 0 {
        format!("{base}+00:00")
    } else {
        format!("{base}.{us:06}+00:00")
    }
}

// ── CPython json.dumps(sort_keys=True, separators=(",", ":"), ensure_ascii=False)

enum Json {
    Null,
    Float(f64),
    Str(String),
    List(Vec<String>),
    Object(Vec<(&'static str, Json)>),
    Map(Vec<(String, Json)>),
}

fn opt_float(value: Option<f64>) -> Json {
    value.map_or(Json::Null, Json::Float)
}

fn features_json(features: &BTreeMap<String, DecisionFeature>) -> Json {
    Json::Map(
        features
            .iter()
            .map(|(name, f)| {
                (
                    name.clone(),
                    Json::Object(vec![
                        ("group", Json::Str(f.group.clone())),
                        ("score", opt_float(f.score)),
                        ("confidence", Json::Float(f.confidence)),
                        ("evidence_ids", Json::List(f.evidence_ids.clone())),
                        ("status", Json::Str(f.status.into())),
                        (
                            "as_of_utc",
                            f.as_of_utc.clone().map_or(Json::Null, Json::Str),
                        ),
                        ("reason_codes", Json::List(f.reason_codes.clone())),
                    ]),
                )
            })
            .collect(),
    )
}

impl Json {
    fn dumps(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Float(f) => out.push_str(&py_float_repr(*f)),
            Json::Str(s) => write_str(out, s),
            Json::List(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_str(out, item);
                }
                out.push(']');
            }
            Json::Object(fields) => {
                let mut sorted: Vec<(&str, &Json)> = fields.iter().map(|(k, v)| (*k, v)).collect();
                sorted.sort_by(|a, b| a.0.cmp(b.0));
                write_object(out, sorted);
            }
            Json::Map(fields) => {
                let mut sorted: Vec<(&str, &Json)> =
                    fields.iter().map(|(k, v)| (k.as_str(), v)).collect();
                sorted.sort_by(|a, b| a.0.cmp(b.0));
                write_object(out, sorted);
            }
        }
    }
}

fn write_object(out: &mut String, fields: Vec<(&str, &Json)>) {
    out.push('{');
    for (i, (key, value)) in fields.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_str(out, key);
        out.push(':');
        value.write(out);
    }
    out.push('}');
}

fn write_str(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_repr_follows_python() {
        for (value, text) in [
            (1.0, "1.0"),
            (65.0, "65.0"),
            (0.1, "0.1"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (1.5e16, "1.5e+16"),
            (1e16, "1e+16"),
            (123456789012345.6, "123456789012345.6"),
            (-2.5e-7, "-2.5e-07"),
        ] {
            assert_eq!(py_float_repr(value), text, "{value}");
        }
    }

    #[test]
    fn instants_parse_the_iso_forms_a_feed_writes() {
        let at = |t: &str| py_instant(t).map(isoformat);
        assert_eq!(
            at("2026-08-20T23:59:00Z").as_deref(),
            Some("2026-08-20T23:59:00+00:00")
        );
        assert_eq!(
            at("2026-08-20T10:00:00+09:00").as_deref(),
            Some("2026-08-20T01:00:00+00:00")
        );
        assert_eq!(
            at("2026-08-20").as_deref(),
            Some("2026-08-20T00:00:00+00:00")
        );
        assert_eq!(
            at("2026-08-20T01:02:03.5Z").as_deref(),
            Some("2026-08-20T01:02:03.500000+00:00")
        );
        assert_eq!(at("not-a-time"), None);
        assert_eq!(at(""), None);
    }
}
