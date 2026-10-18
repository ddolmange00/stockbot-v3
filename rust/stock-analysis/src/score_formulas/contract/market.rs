//! The price sections: `MarketSnapshot` (with its `CandidateAnalysisSource` and daily basis),
//! `SupplySnapshot`, `ShortInterestSnapshot` and `TechnicalSnapshot` — each `from_dict` +
//! `__post_init__`.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::basis::{Basis, parse_daily_basis};
use super::py::{
    Py, ca, calendar_date, finite, in_text_set, is_none, iso, nonblank, number, object,
    optional_text, positive, py_eq, strict_int, strptime_date, text,
};
use crate::py_compat::{Dumps, Layout, PyValue};

/// `_INTRADAY_PIN_INTERVALS`.
const INTRADAY_INTERVALS: [&str; 3] = ["1m", "5m", "15m"];
/// `_SHARES_BASES`.
pub(crate) const SHARES_BASES: [&str; 3] = [
    "COMMON_LISTED",
    "SEC_DILUTED_WAVG",
    "SEC_COMMON_OUTSTANDING",
];
/// `sorted(_SHARES_BASES)` as the messages print it.
pub(crate) const SHARES_BASES_TEXT: &str =
    "['COMMON_LISTED', 'SEC_COMMON_OUTSTANDING', 'SEC_DILUTED_WAVG']";
/// The keys of a v2 candidate's original input document.
const CANDIDATE_DOCUMENT_KEYS: [&str; 8] = [
    "candidate_id",
    "scan_run_id",
    "candidate_pit_cutoff",
    "bar_revision",
    "current_price",
    "current_price_asof",
    "market_cap_krw",
    "supply_snapshot",
];

/// A `strptime`-checked date of the price sections: the `_text` refusal inside the `try` becomes
/// the format refusal too (`ValueError` is caught there).
fn section_date(value: Option<&Value>, label: &str) -> Py<()> {
    let format = || ca(format!("{label} must be YYYY-MM-DD"));
    let found = nonblank(value).ok_or_else(format)?;
    let day = strptime_date(found).ok_or_else(format)?;
    if day.format("%Y-%m-%d").to_string() != found {
        return Err(ca(format!("{label} must be canonical")));
    }
    Ok(())
}

// ── the candidate source ───────────────────────────────────────────────────────────────────

/// A checked `CandidateAnalysisSource`.
pub(crate) struct Candidate<'a> {
    /// `candidate_id`.
    pub(crate) candidate_id: &'a str,
    /// `scan_run_id`.
    pub(crate) scan_run_id: &'a str,
    /// `input_revision`.
    pub(crate) input_revision: &'a str,
    /// `candidate_pit_cutoff`, µs.
    cutoff: i64,
    /// The v2 original input document, parsed.
    original: Option<Map<String, Value>>,
}

/// `CandidateAnalysisSource.from_dict` + `__post_init__`.
fn candidate_source(raw: &Value) -> Py<Candidate<'_>> {
    let doc = object(Some(raw), "candidate source must be an object")?;
    if [
        "candidate_id",
        "scan_run_id",
        "candidate_pit_cutoff",
        "input_revision",
        "interpretation",
        "schema_version",
    ]
    .iter()
    .any(|name| !doc.contains_key(*name))
    {
        return Err(ca("candidate source receipt is incomplete"));
    }
    let candidate_id = text(doc.get("candidate_id"), "candidate_id")?;
    let scan_run_id = text(doc.get("scan_run_id"), "scan_run_id")?;
    let input_revision = text(doc.get("input_revision"), "input_revision")?;
    let cutoff = iso(doc.get("candidate_pit_cutoff"), "candidate_pit_cutoff")?;
    let schema = doc.get("schema_version");
    if !in_text_set(
        schema,
        &[
            "candidate_analysis_source.v1",
            "candidate_analysis_source.v2",
        ],
    )? || doc.get("interpretation").and_then(Value::as_str)
        != Some("LATER_RESEARCH_FROM_CANDIDATE_INPUTS")
    {
        return Err(ca("unsupported candidate analysis source"));
    }
    if schema.and_then(Value::as_str) == Some("candidate_analysis_source.v1") {
        if !is_none(doc.get("input_document")) {
            return Err(ca(
                "v1 candidate source cannot claim a preserved input document",
            ));
        }
        return Ok(Candidate {
            candidate_id,
            scan_run_id,
            input_revision,
            cutoff,
            original: None,
        });
    }
    let stored = text(doc.get("input_document"), "candidate input_document")?;
    let Ok(document) = serde_json::from_str::<Value>(stored) else {
        return Err(ca("invalid candidate input document"));
    };
    let canonical = Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::from(&document));
    let Value::Object(document) = document else {
        return Err(ca("candidate input document must be a canonical object"));
    };
    if canonical != stored {
        return Err(ca("candidate input document must be a canonical object"));
    }
    let expected = format!(
        "candidate_pin_{}",
        &hex::encode(Sha256::digest(canonical.as_bytes()))[..24]
    );
    if input_revision != expected {
        return Err(ca("candidate input document fingerprint mismatch"));
    }
    if ["candidate_id", "scan_run_id", "candidate_pit_cutoff"]
        .iter()
        .any(|name| !py_eq(document.get(*name), doc.get(*name)))
    {
        return Err(ca("candidate input document identity mismatch"));
    }
    if document.len() != CANDIDATE_DOCUMENT_KEYS.len()
        || CANDIDATE_DOCUMENT_KEYS
            .iter()
            .any(|key| !document.contains_key(*key))
    {
        return Err(ca(
            "candidate input document pin fields are incomplete or unknown",
        ));
    }
    text(
        document.get("bar_revision"),
        "candidate original bar_revision",
    )?;
    iso(
        document.get("current_price_asof"),
        "candidate original price clock",
    )?;
    positive(document.get("current_price"), "candidate original price")?;
    if is_none(document.get("current_price")) {
        return Err(ca("candidate original price is required"));
    }
    if !is_none(document.get("market_cap_krw")) {
        positive(
            document.get("market_cap_krw"),
            "candidate original market cap",
        )?;
    }
    if let Some(supply) = document.get("supply_snapshot").filter(|v| !v.is_null()) {
        supply_snapshot(supply)?;
    }
    Ok(Candidate {
        candidate_id,
        scan_run_id,
        input_revision,
        cutoff,
        original: Some(document),
    })
}

// ── the market snapshot ────────────────────────────────────────────────────────────────────

/// A checked `MarketSnapshot` as the analysis reads it.
pub(crate) struct Market<'a> {
    /// `bar_revision`.
    pub(crate) bar_revision: &'a str,
    /// `intraday_bar_revision`.
    pub(crate) intraday_bar_revision: Option<&'a str>,
    /// `intraday_bar_revisions`, canonical order.
    pub(crate) intraday_pins: Vec<&'a str>,
    /// `daily_basis`.
    pub(crate) daily_basis: Option<Basis<'a>>,
    /// `candidate_source`.
    pub(crate) candidate: Option<Candidate<'a>>,
}

/// `MarketSnapshot.from_dict` + `__post_init__`.
pub(crate) fn market_snapshot(raw: &Value) -> Py<Market<'_>> {
    let doc = object(Some(raw), "market_snapshot must be an object")?;
    static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    let pins: &Map<String, Value> = match doc.get("intraday_bar_revisions") {
        None | Some(Value::Null) => &*EMPTY,
        Some(Value::Object(pins)) => pins,
        Some(_) => return Err(ca("intraday_bar_revisions must be an object")),
    };
    // `(*_INTRADAY_PIN_INTERVALS, *sorted(set(raw_pins) - set(_INTRADAY_PIN_INTERVALS)))`.
    let mut ordered: Vec<(&str, &Value)> = INTRADAY_INTERVALS
        .iter()
        .filter_map(|interval| pins.get(*interval).map(|pin| (*interval, pin)))
        .collect();
    ordered.extend(
        pins.iter()
            .filter(|(interval, _)| !INTRADAY_INTERVALS.contains(&interval.as_str()))
            .map(|(interval, pin)| (interval.as_str(), pin)),
    );
    let candidate = match doc.get("candidate_source").filter(|v| !v.is_null()) {
        Some(found) => Some(candidate_source(found)?),
        None => None,
    };
    let daily_basis = match doc.get("daily_basis").filter(|v| !v.is_null()) {
        Some(found) => Some(parse_daily_basis(found)?),
        None => None,
    };
    positive(doc.get("price"), "price")?;
    let price_at = iso(doc.get("price_as_of"), "price_as_of")?;
    let bar_revision = text(doc.get("bar_revision"), "bar_revision")?;
    if let Some(source) = &candidate {
        let Some(basis) = &daily_basis else {
            return Err(ca(
                "candidate source requires a completed daily basis receipt",
            ));
        };
        if source.cutoff > price_at {
            return Err(ca("candidate cutoff cannot follow its price observation"));
        }
        if let Some(original) = &source.original {
            if basis.market != "KR" {
                return Err(ca("candidate original input pin is KR-only"));
            }
            if !py_eq(
                original.get("bar_revision"),
                basis.raw.get("source_bar_revision"),
            ) || !py_eq(original.get("current_price_asof"), doc.get("price_as_of"))
                || !py_eq(original.get("current_price"), doc.get("price"))
            {
                return Err(ca("candidate original input differs from market/basis pin"));
            }
            if basis.cutoff > source.cutoff {
                return Err(ca(
                    "candidate chart input follows original candidate cutoff",
                ));
            }
        }
    }
    if let Some(basis) = &daily_basis {
        if !py_eq(doc.get("bar_revision"), Some(basis.expected_bar)) {
            return Err(ca("market bar revision differs from daily analysis basis"));
        }
        if basis.cutoff > price_at {
            return Err(ca("market daily basis is after price snapshot cutoff"));
        }
    }
    finite(doc.get("foreign_net_buy_krw"), "foreign_net_buy_krw")?;
    finite(
        doc.get("institution_net_buy_krw"),
        "institution_net_buy_krw",
    )?;
    let legacy_revision = doc.get("intraday_bar_revision");
    let legacy_interval = doc.get("intraday_interval");
    let mut intraday_bar_revision = None;
    let mut interval = None;
    if !is_none(legacy_revision) || !is_none(legacy_interval) {
        if is_none(legacy_revision) || is_none(legacy_interval) {
            return Err(ca(
                "intraday bar revision and interval must be all present or absent",
            ));
        }
        intraday_bar_revision = Some(text(legacy_revision, "intraday_bar_revision")?);
        interval = Some(text(legacy_interval, "intraday_interval")?);
    }
    let mut intraday_pins: Vec<&str> = Vec::with_capacity(ordered.len());
    for (name, pin) in &ordered {
        text(
            Some(&Value::String((*name).to_string())),
            "intraday pin interval",
        )?;
        intraday_pins.push(text(Some(*pin), "intraday pin revision")?);
        if !INTRADAY_INTERVALS.contains(name) {
            return Err(ca(
                "intraday pins support only supported intervals ('1m', '5m', '15m')",
            ));
        }
    }
    if let (Some(interval), Some(revision)) = (interval, intraday_bar_revision)
        && let Some(pin) = pins.get(interval)
        && pin.as_str() != Some(revision)
    {
        return Err(ca("legacy intraday pin must match the multi-interval pin"));
    }
    positive(doc.get("listed_shares"), "listed_shares")?;
    positive(doc.get("paid_in_capital_raw"), "paid_in_capital_raw")?;
    positive(doc.get("face_value"), "face_value")?;
    finite(doc.get("reference_pbr"), "reference_pbr")?;
    let shares_basis = doc.get("shares_basis");
    if !is_none(shares_basis) && !in_text_set(shares_basis, &SHARES_BASES)? {
        return Err(ca(format!(
            "shares_basis must be one of {SHARES_BASES_TEXT}"
        )));
    }
    let currency = doc.get("price_currency");
    if !is_none(currency) && !in_text_set(currency, &["KRW", "USD"])? {
        return Err(ca("price_currency must be one of ['KRW', 'USD']"));
    }
    for name in ["price_session", "expected_session"] {
        if !is_none(doc.get(name)) {
            text(doc.get(name), name)?;
        }
    }
    let status = doc.get("price_status");
    if !is_none(status) && !in_text_set(status, &["LIVE", "CLOSE", "REFERENCE"])? {
        return Err(ca(
            "price_status must be one of ['CLOSE', 'LIVE', 'REFERENCE']",
        ));
    }
    if !is_none(doc.get("price_source")) {
        text(doc.get("price_source"), "price_source")?;
    }
    if !is_none(doc.get("provider_asof")) {
        iso(doc.get("provider_asof"), "provider_asof")?;
    }
    positive(doc.get("regular_close"), "regular_close")?;
    positive(doc.get("completed_close"), "completed_close")?;
    if !is_none(doc.get("completed_close"))
        && daily_basis.as_ref().is_none_or(|basis| {
            basis.completed_bar.is_null()
                || basis.completed_through.is_null()
                || is_none(basis.raw.get("completed_at"))
        })
    {
        return Err(ca(
            "completed_close requires the completed daily series, its session and its instant",
        ));
    }
    if is_none(doc.get("listed_shares")) != is_none(shares_basis) {
        return Err(ca(
            "listed_shares and shares_basis must be all present or absent",
        ));
    }
    Ok(Market {
        bar_revision,
        intraday_bar_revision,
        intraday_pins,
        daily_basis,
        candidate,
    })
}

// ── supply and short interest ──────────────────────────────────────────────────────────────

/// `SupplySnapshot.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn supply_snapshot(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "supply_snapshot must be an object")?;
    section_date(doc.get("data_date"), "supply data_date")?;
    iso(doc.get("observed_at"), "supply observed_at")?;
    if !in_text_set(doc.get("source_unit"), &["KIS_TR_PBMN", "KRW"])? {
        return Err(ca("unsupported supply source_unit"));
    }
    let revision = text(doc.get("source_revision"), "supply source_revision")?;
    let foreign = finite(doc.get("foreign_net_buy"), "foreign_net_buy")?;
    let institution = finite(doc.get("institution_net_buy"), "institution_net_buy")?;
    if foreign.is_none() && institution.is_none() {
        return Err(ca("supply snapshot requires at least one net value"));
    }
    Ok(revision)
}

/// `ShortInterestSnapshot.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn short_interest(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "short_interest must be an object")?;
    section_date(doc.get("data_date"), "short data_date")?;
    iso(doc.get("observed_at"), "short observed_at")?;
    let revision = text(doc.get("source_revision"), "short source_revision")?;
    let ratio = finite(doc.get("short_ratio_pct"), "short_ratio_pct")?;
    if !ratio.is_some_and(|ratio| ratio >= 0.0) {
        return Err(ca("short_ratio_pct must be a finite non-negative number"));
    }
    if finite(doc.get("balance_qty"), "short balance_qty")?.is_some_and(|q| q < 0.0) {
        return Err(ca("short balance_qty must be non-negative when present"));
    }
    finite(doc.get("rel_change_pct"), "short rel_change_pct")?;
    let qty = doc.get("ratio_denominator_qty");
    if finite(qty, "short ratio_denominator_qty")?.is_some_and(|q| q <= 0.0) {
        return Err(ca(
            "short ratio_denominator_qty must be positive when present",
        ));
    }
    let date = doc.get("ratio_denominator_date");
    if !is_none(date) {
        calendar_date(date, "short ratio_denominator_date")?;
    }
    for name in ["ratio_denominator_basis", "change_basis"] {
        optional_text(doc.get(name), &format!("short {name}"))?;
    }
    let trio = [qty, date, doc.get("ratio_denominator_basis")];
    if trio.iter().any(|v| !is_none(*v)) && trio.iter().any(|v| is_none(*v)) {
        return Err(ca(
            "short ratio denominator qty/date/basis must travel together",
        ));
    }
    Ok(revision)
}

// ── technicals ─────────────────────────────────────────────────────────────────────────────

/// A checked `TechnicalSnapshot` as the analysis reads it.
pub(crate) struct Technicals<'a> {
    /// `bar_revision`.
    pub(crate) bar_revision: &'a str,
    /// `daily_basis`.
    pub(crate) daily_basis: Option<Basis<'a>>,
}

/// A checked number of the technicals (as `f64`).
fn num(doc: &Map<String, Value>, name: &str) -> Option<f64> {
    number(doc.get(name))
}

/// `TechnicalSnapshot.from_dict` + `__post_init__` (with `_check_levels` and
/// `_check_market_risk`).
pub(crate) fn technicals(raw: &Value) -> Py<Technicals<'_>> {
    let doc = object(Some(raw), "technicals must be an object")?;
    let daily_basis = match doc.get("daily_basis").filter(|v| !v.is_null()) {
        Some(found) => Some(parse_daily_basis(found)?),
        None => None,
    };
    let as_of = iso(doc.get("as_of"), "technical as_of")?;
    positive(doc.get("price"), "technical price")?;
    let bar_revision = text(doc.get("bar_revision"), "technical bar_revision")?;
    if let Some(basis) = &daily_basis {
        if basis.status == "NOT_READY"
            || !py_eq(Some(basis.completed_bar), doc.get("bar_revision"))
            || !py_eq(Some(basis.included_count), doc.get("bar_count"))
        {
            return Err(ca("technicals differ from completed daily basis"));
        }
        if basis.cutoff > as_of {
            return Err(ca("technical daily basis is after technical cutoff"));
        }
    }
    if !strict_int(doc.get("bar_count")).is_some_and(|count| count >= 1) {
        return Err(ca("technical bar_count must be a positive integer"));
    }
    positive(doc.get("atr14"), "technical atr14")?;
    if finite(doc.get("rsi14"), "technical rsi14")?.is_some_and(|rsi| !(0.0..=100.0).contains(&rsi))
    {
        return Err(ca("technical rsi14 must be within [0, 100]"));
    }
    for name in [
        "sma5", "sma20", "sma60", "sma120", "sma240", "bb_mid", "bb_upper", "high_252", "low_252",
    ] {
        positive(doc.get(name), &format!("technical {name}"))?;
    }
    finite(doc.get("bb_lower"), "technical bb_lower")?;
    let band = [
        num(doc, "bb_lower"),
        num(doc, "bb_mid"),
        num(doc, "bb_upper"),
    ];
    if band.iter().any(Option::is_some) {
        let [Some(lower), Some(mid), Some(upper)] = band else {
            return Err(ca("bollinger bands must be all present or all absent"));
        };
        if !(lower <= mid && mid <= upper) {
            return Err(ca("bollinger bands must be ordered lower<=mid<=upper"));
        }
    }
    if let (Some(high), Some(low)) = (num(doc, "high_252"), num(doc, "low_252"))
        && low > high
    {
        return Err(ca("high_252 must not be below low_252"));
    }
    check_levels(doc)?;
    check_market_risk(doc)?;
    Ok(Technicals {
        bar_revision,
        daily_basis,
    })
}

/// `TechnicalSnapshot._check_levels`.
fn check_levels(doc: &Map<String, Value>) -> Py<()> {
    for name in [
        "prior_high",
        "prior_low",
        "supply_zone_lo",
        "supply_zone_hi",
        "vp_poc",
        "vp_vah",
        "vp_val",
        "swing_support",
        "swing_resistance",
    ] {
        positive(doc.get(name), &format!("technical {name}"))?;
    }
    let prior = [num(doc, "prior_high"), num(doc, "prior_low")];
    if prior.iter().any(Option::is_some) {
        let [Some(high), Some(low)] = prior else {
            return Err(ca("prior day high/low must be all present or absent"));
        };
        if low > high {
            return Err(ca("prior_low must not be above prior_high"));
        }
    }
    let bucket = doc.get("supply_bucket");
    if !is_none(bucket) && !in_text_set(bucket, &["HEAVY", "LIGHT", "CLEAR"])? {
        return Err(ca(
            "technical supply_bucket must be one of ['CLEAR', 'HEAVY', 'LIGHT']",
        ));
    }
    if finite(
        doc.get("supply_zone_strength"),
        "technical supply_zone_strength",
    )?
    .is_some_and(|s| !(s > 0.0 && s <= 1.0))
    {
        return Err(ca("technical supply_zone_strength must be within (0, 1]"));
    }
    let zone = [
        num(doc, "supply_zone_lo"),
        num(doc, "supply_zone_hi"),
        num(doc, "supply_zone_strength"),
    ];
    let heavy_or_light = in_text_set(bucket, &["HEAVY", "LIGHT"])?;
    if zone.iter().any(Option::is_some) {
        let [Some(lo), Some(hi), Some(_)] = zone else {
            return Err(ca(
                "supply zone lo/hi/strength must be all present or absent",
            ));
        };
        if lo > hi {
            return Err(ca("supply_zone_lo must not be above supply_zone_hi"));
        }
        if !heavy_or_light {
            return Err(ca("supply zone requires a HEAVY or LIGHT bucket"));
        }
    } else if heavy_or_light {
        return Err(ca("HEAVY/LIGHT supply bucket requires a zone"));
    }
    let area = [num(doc, "vp_poc"), num(doc, "vp_vah"), num(doc, "vp_val")];
    if area.iter().any(Option::is_some) {
        let [Some(poc), Some(vah), Some(val)] = area else {
            return Err(ca("value area poc/vah/val must be all present or absent"));
        };
        if !(val <= poc && poc <= vah) {
            return Err(ca("value area must be ordered val<=poc<=vah"));
        }
    }
    if let (Some(support), Some(resistance)) =
        (num(doc, "swing_support"), num(doc, "swing_resistance"))
        && support > resistance
    {
        return Err(ca("swing_support must not be above swing_resistance"));
    }
    Ok(())
}

/// `TechnicalSnapshot._check_market_risk`.
fn check_market_risk(doc: &Map<String, Value>) -> Py<()> {
    finite(doc.get("beta"), "technical beta")?;
    for name in ["realized_vol_annual_pct", "residual_vol_annual_pct"] {
        if finite(doc.get(name), &format!("technical {name}"))?.is_some_and(|v| v < 0.0) {
            return Err(ca(format!("technical {name} must be non-negative")));
        }
    }
    for name in ["beta_window_days", "beta_sample"] {
        if !is_none(doc.get(name)) && !strict_int(doc.get(name)).is_some_and(|v| v >= 1) {
            return Err(ca(format!("technical {name} must be a positive integer")));
        }
    }
    optional_text(doc.get("beta_benchmark"), "technical beta_benchmark")?;
    let block = [
        doc.get("beta"),
        doc.get("beta_window_days"),
        doc.get("beta_sample"),
        doc.get("beta_benchmark"),
    ];
    if block.iter().any(|v| !is_none(*v)) && block.iter().any(|v| is_none(*v)) {
        return Err(ca(
            "technical beta requires window, sample and benchmark together",
        ));
    }
    if !is_none(doc.get("residual_vol_annual_pct")) && is_none(doc.get("beta")) {
        return Err(ca("technical residual volatility requires a beta"));
    }
    if let (Some(sample), Some(window)) = (
        strict_int(doc.get("beta_sample")),
        strict_int(doc.get("beta_window_days")),
    ) && sample > window
    {
        return Err(ca("technical beta_sample must not exceed beta_window_days"));
    }
    Ok(())
}
