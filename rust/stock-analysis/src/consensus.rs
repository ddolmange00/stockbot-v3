//! The analysts' consensus the company report reads (`consensus.v1`, RPT-N3 —
//! `docs/research/2026-10-14-report-gaps-design.md` "RPT-N3–N8"): one row per instrument ×
//! observation — a fiscal period's estimate of a metric (`ESTIMATE`), one firm's target price and
//! opinion (`TARGET`), the counts of opinions (`RECOMMENDATION`), a reported quarter against its
//! consensus (`SURPRISE`).
//!
//! * History is observation: a row's `observed_on` is the day its value describes, its
//!   `available_at_ns` when this system received it. A source that states an older day's value
//!   (Alpha Vantage's "30 days ago") gives that day's row, available from the response that
//!   stated it. A reader at an instant takes, per row key, of the values available by then the
//!   one received last ([`as_of`]).
//! * Partition `market=<M>/bucket=<NN>` = [`crate::statements::bucket_of`] of the instrument, the
//!   whole market's sources read into it each run (a partition replaced whole).
//! * US ([`alpha_vantage`]): Alpha Vantage `EARNINGS_ESTIMATES` responses the open-data job keeps
//!   verbatim in `events.v1` (`market=US/source=alpha_vantage`, `EARNINGS_ESTIMATE_SNAPSHOT`,
//!   keyed by the symbol master's permanent id) — the instrument is the ticker its listing window
//!   printed at the response's instant. The provider's terms allow personal research and no
//!   redistribution: the desk shows it, nothing republishes it.
//! * US surprises ([`finnhub`]): Finnhub's `/stock/earnings` reads `stock-filings
//!   finnhub-earnings` keeps in the provider cache (`source=finnhub`, `earnings_<ticker>_<day>`)
//!   — each fiscal quarter's EPS as reported, the estimate it is measured against and the
//!   surprise, observed on the read's day.
//! * US opinion counts ([`finnhub_recommendation`]): Finnhub's `/stock/recommendation` reads
//!   `stock-filings finnhub-pass` keeps in the provider cache (`source=finnhub`,
//!   `recommendation_<ticker>_<day>`, a week apart) — each month's count of strong buy, buy, hold,
//!   sell and strong sell opinions, observed on the read's day (company_analysis US port, 8f
//!   handover 2026-10-15). A count Finnhub does not state is no row — never a 0.
//! * KR targets ([`kis`]): the union of KIS `FHKST663300C0` opinions `stock-filings
//!   kis-consensus` keeps (`source=kis`, `opinions_<code>`) — each firm's opinion and target price
//!   of the day it was issued, available from when this system first saw it.
//! * KR estimates ([`kis_estimates`]): KIS `HHKST668300C0` 종목추정실적 snapshots the open-data
//!   job keeps as features (`set=kr_est`) — one house's dated estimate of the coming fiscal years,
//!   at the instrument's code at the receipt.
//! * A value a source does not state is not written — never a 0.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Array, Date32Array, Float64Array, Int64Array, StringArray};
use arrow::record_batch::RecordBatch;
use serde_json::Value;
use stock_lake::analysis_schema::{CONSENSUS_DATASET, CONSENSUS_V1, consensus_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::statements::{BUCKETS, bucket_of, partition};
use crate::table::{Cell, Table, column, opt_date, opt_str};

/// The producer's rule version.
pub const RULE_VERSION: &str = "consensus.2026-10-14.1";

/// The columns a row is one of (the commit's key): the instrument and [`row_key`] — the lake
/// refuses a NULL key column, and a target has no `period_end`, an estimate no `firm`.
const KEY_COLUMNS: [&str; 2] = ["instrument_id", "row_key"];

/// What a row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A fiscal period's consensus of a metric.
    Estimate,
    /// One firm's target price and opinion.
    Target,
    /// The counts of opinions.
    Recommendation,
    /// A reported quarter against its consensus.
    Surprise,
}

impl Kind {
    /// Its `kind` code.
    pub fn code(self) -> &'static str {
        match self {
            Kind::Estimate => "ESTIMATE",
            Kind::Target => "TARGET",
            Kind::Recommendation => "RECOMMENDATION",
            Kind::Surprise => "SURPRISE",
        }
    }

    /// The kind of a `kind` code.
    pub fn from_code(code: &str) -> Option<Kind> {
        [
            Kind::Estimate,
            Kind::Target,
            Kind::Recommendation,
            Kind::Surprise,
        ]
        .into_iter()
        .find(|kind| kind.code() == code)
    }
}

/// One row of `consensus.v1` (the schema's doc).
#[derive(Clone, Debug, PartialEq)]
pub struct ConsensusRow {
    /// Raw venue ticker (KR code, US ticker).
    pub instrument_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// What it is.
    pub kind: Kind,
    /// `FY` · `FQ` · `MONTH`; `None` for a firm's target.
    pub period_kind: Option<String>,
    /// The period's last day (Date32); `None` for a firm's target.
    pub period_end: Option<i32>,
    /// `eps`, `revenue`, `target_price`, `buy` …
    pub metric: String,
    /// `AVERAGE`, `HIGH`, `LOW`, `COUNT`, `UP_7D` …, `VALUE`.
    pub stat: String,
    /// The firm of a firm's row.
    pub firm: Option<String>,
    /// The number.
    pub value: Option<f64>,
    /// An opinion's words as the source states them.
    pub text: Option<String>,
    /// The day the value describes (Date32).
    pub observed_on: i32,
    /// When this system received it, UTC ns.
    pub available_at_ns: i64,
    /// The source.
    pub source_id: String,
    /// The response (event and revision, receipt) it came in.
    pub source_revision: String,
    /// ISO currency of an amount.
    pub currency: Option<String>,
    /// The producer's rule version.
    pub rule_version: String,
    /// When the producer ran, UTC ns.
    pub computed_at_ns: i64,
}

/// What a reader takes one value of ([`ConsensusRow::key`]): kind, period kind, period end,
/// metric, stat, firm, observed day.
pub type ObservationKey<'a> = (
    Kind,
    Option<&'a str>,
    Option<i32>,
    &'a str,
    &'a str,
    Option<&'a str>,
    i32,
);

impl ConsensusRow {
    /// What a reader takes one value of. `period_kind` is part of it: a fiscal year and its last
    /// quarter end on one day (Alpha Vantage states both), and each is its own estimate.
    pub fn key(&self) -> ObservationKey<'_> {
        (
            self.kind,
            self.period_kind.as_deref(),
            self.period_end,
            &self.metric,
            &self.stat,
            self.firm.as_deref(),
            self.observed_on,
        )
    }
}

/// The row's `row_key` (the schema's doc): [`ConsensusRow::key`] and the response it came in,
/// each absent part stated.
fn row_key(r: &ConsensusRow) -> String {
    let period_end = r.period_end.map(crate::time::date_label);
    let observed_on = crate::time::date_label(r.observed_on);
    crate::table::row_key(&[
        Some(r.kind.code()),
        r.period_kind.as_deref(),
        period_end.as_deref(),
        Some(r.metric.as_str()),
        Some(r.stat.as_str()),
        r.firm.as_deref(),
        Some(observed_on.as_str()),
        Some(r.source_revision.as_str()),
    ])
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses (no value and no text, a non-finite value).
pub fn batch(rows: &[ConsensusRow]) -> Result<RecordBatch> {
    let table = Table::new(consensus_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        if r.value.is_none() && r.text.is_none() {
            return Err(invalid(format!(
                "consensus: {} {} {} states nothing",
                r.instrument_id, r.metric, r.stat
            )));
        }
        if r.value.is_some_and(|v| !v.is_finite()) {
            return Err(invalid(format!(
                "consensus: {} {} {} is not finite",
                r.instrument_id, r.metric, r.stat
            )));
        }
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "instrument_id", s(&r.instrument_id))?;
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "kind", s(r.kind.code()))?;
        table.set(&mut c, "period_kind", Cell::opt_str(r.period_kind.clone()))?;
        table.set(&mut c, "period_end", Cell::opt_date(r.period_end))?;
        table.set(&mut c, "metric", s(&r.metric))?;
        table.set(&mut c, "stat", s(&r.stat))?;
        table.set(&mut c, "firm", Cell::opt_str(r.firm.clone()))?;
        table.set(&mut c, "value", r.value.map_or(Cell::Null, Cell::F64))?;
        table.set(&mut c, "text", Cell::opt_str(r.text.clone()))?;
        table.set(&mut c, "observed_on", Cell::Date(r.observed_on))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "source_id", s(&r.source_id))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "currency", Cell::opt_str(r.currency.clone()))?;
        table.set(&mut c, "rule_version", s(&r.rule_version))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        table.set(&mut c, "row_key", Cell::Str(row_key(r)))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have, or a kind it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<ConsensusRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let (instrument, market, kind, period_kind, metric, stat, firm, text) = (
        s("instrument_id")?,
        s("market")?,
        s("kind")?,
        s("period_kind")?,
        s("metric")?,
        s("stat")?,
        s("firm")?,
        s("text")?,
    );
    let (source, revision, currency, rule) = (
        s("source_id")?,
        s("source_revision")?,
        s("currency")?,
        s("rule_version")?,
    );
    let period_end = column::<Date32Array>(batch, "period_end")?;
    let value = column::<Float64Array>(batch, "value")?;
    let observed = column::<Date32Array>(batch, "observed_on")?;
    let available = column::<Int64Array>(batch, "available_at_ns")?;
    let computed = column::<Int64Array>(batch, "computed_at_ns")?;
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(ConsensusRow {
            instrument_id: instrument.value(i).to_owned(),
            market: market.value(i).to_owned(),
            kind: Kind::from_code(kind.value(i))
                .ok_or_else(|| invalid(format!("consensus: unknown kind {:?}", kind.value(i))))?,
            period_kind: opt_str(period_kind, i).map(str::to_owned),
            period_end: opt_date(period_end, i),
            metric: metric.value(i).to_owned(),
            stat: stat.value(i).to_owned(),
            firm: opt_str(firm, i).map(str::to_owned),
            value: (!value.is_null(i)).then(|| value.value(i)),
            text: opt_str(text, i).map(str::to_owned),
            observed_on: observed.value(i),
            available_at_ns: available.value(i),
            source_id: source.value(i).to_owned(),
            source_revision: revision.value(i).to_owned(),
            currency: opt_str(currency, i).map(str::to_owned),
            rule_version: rule.value(i).to_owned(),
            computed_at_ns: computed.value(i),
        });
    }
    Ok(out)
}

/// A row's identity in a commit: its instrument, [`ConsensusRow::key`] and the response it came in
/// — what [`row_key`] renders.
fn sort_key(row: &ConsensusRow) -> (&str, ObservationKey<'_>, &str) {
    (
        row.instrument_id.as_str(),
        row.key(),
        row.source_revision.as_str(),
    )
}

/// Commits one bucket's rows (the partition replaced whole; unchanged content, clock aside,
/// writes nothing). A row stated twice in one response keeps the first.
///
/// # Errors
///
/// The lake refused the commit.
pub fn commit(
    lake: &Path,
    market: &str,
    bucket: u32,
    mut rows: Vec<ConsensusRow>,
) -> Result<CommitReport> {
    rows.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    rows.dedup_by(|next, kept| sort_key(next) == sort_key(kept));
    commit_one(
        lake,
        CONSENSUS_DATASET,
        CONSENSUS_V1,
        &partition(market, bucket),
        batch(&rows)?,
        &KEY_COLUMNS,
        &[format!("rule:{RULE_VERSION}")],
    )
}

/// Every row of `instrument` in `market`; `None` when its bucket has none.
///
/// # Errors
///
/// The bucket cannot be read.
pub fn read(lake: &Path, market: &str, instrument: &str) -> Result<Option<Vec<ConsensusRow>>> {
    let Some((_, batches)) = read_committed(
        lake,
        CONSENSUS_DATASET,
        &partition(market, bucket_of(instrument)),
    )?
    else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for batch in &batches {
        let ids = column::<StringArray>(batch, "instrument_id")?;
        for i in 0..batch.num_rows() {
            if ids.value(i) == instrument {
                out.extend(rows_of(&batch.slice(i, 1))?);
            }
        }
    }
    Ok(Some(out))
}

/// The rows a reader at `at_ns` sees: per [`ConsensusRow::key`] of the values available by then,
/// the one received last.
pub fn as_of(rows: &[ConsensusRow], at_ns: i64) -> Vec<&ConsensusRow> {
    let mut latest: BTreeMap<_, &ConsensusRow> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.available_at_ns <= at_ns) {
        let key = row.key();
        if latest.get(&key).is_none_or(|held| {
            (row.available_at_ns, &row.source_revision)
                > (held.available_at_ns, &held.source_revision)
        }) {
            latest.insert(key, row);
        }
    }
    latest.into_values().collect()
}

pub mod alpha_vantage {
    //! Alpha Vantage `EARNINGS_ESTIMATES` (module doc of [`super`]): per estimate (`date` = the
    //! fiscal period's end, `horizon` `fiscal year` · `fiscal quarter`), the EPS consensus
    //! (average, high, low, analysts, the average 7 · 30 · 60 · 90 days before, the revisions up
    //! and down of the trailing 7 and 30 days) and the revenue consensus (average, high, low,
    //! analysts). Numbers come as text; `None` or an empty field is no value.

    use serde_json::Value;

    use super::{ConsensusRow, Kind, RULE_VERSION};
    use crate::time::parse_date;

    /// The source id of its rows.
    pub const SOURCE: &str = "alpha_vantage_earnings_estimates";

    /// The event kind the open-data job keeps the responses as.
    pub const EVENT_KIND: &str = "EARNINGS_ESTIMATE_SNAPSHOT";

    const DAY: i32 = 1;

    /// The rows of one response received at `available_at_ns` on `received_on` (Date32, the New
    /// York day), for `instrument`.
    pub fn rows(
        payload: &Value,
        instrument: &str,
        received_on: i32,
        available_at_ns: i64,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<ConsensusRow> {
        let mut out = Vec::new();
        for estimate in payload["estimates"].as_array().into_iter().flatten() {
            let Some(period_end) = estimate["date"].as_str().and_then(|d| parse_date(d).ok())
            else {
                continue;
            };
            let period_kind = match estimate["horizon"].as_str() {
                Some("fiscal year") => "FY",
                Some("fiscal quarter") => "FQ",
                _ => continue,
            };
            let number = |name: &str| -> Option<f64> {
                match &estimate[name] {
                    Value::String(text) => text.trim().parse::<f64>().ok(),
                    Value::Number(n) => n.as_f64(),
                    _ => None,
                }
                .filter(|v| v.is_finite())
            };
            let mut push =
                |metric: &str, stat: &str, field: &str, back_days: i32, currency: bool| {
                    if let Some(value) = number(field) {
                        out.push(ConsensusRow {
                            instrument_id: instrument.to_owned(),
                            market: "US".to_owned(),
                            kind: Kind::Estimate,
                            period_kind: Some(period_kind.to_owned()),
                            period_end: Some(period_end),
                            metric: metric.to_owned(),
                            stat: stat.to_owned(),
                            firm: None,
                            value: Some(value),
                            text: None,
                            observed_on: received_on - back_days * DAY,
                            available_at_ns,
                            source_id: SOURCE.to_owned(),
                            source_revision: revision.to_owned(),
                            currency: currency.then(|| "USD".to_owned()),
                            rule_version: RULE_VERSION.to_owned(),
                            computed_at_ns,
                        });
                    }
                };
            push("eps", "AVERAGE", "eps_estimate_average", 0, true);
            push("eps", "HIGH", "eps_estimate_high", 0, true);
            push("eps", "LOW", "eps_estimate_low", 0, true);
            push("eps", "COUNT", "eps_estimate_analyst_count", 0, false);
            for days in [7, 30, 60, 90] {
                push(
                    "eps",
                    "AVERAGE",
                    &format!("eps_estimate_average_{days}_days_ago"),
                    days,
                    true,
                );
            }
            for (stat, field) in [
                ("UP_7D", "eps_estimate_revision_up_trailing_7_days"),
                ("DOWN_7D", "eps_estimate_revision_down_trailing_7_days"),
                ("UP_30D", "eps_estimate_revision_up_trailing_30_days"),
                ("DOWN_30D", "eps_estimate_revision_down_trailing_30_days"),
            ] {
                push("eps", stat, field, 0, false);
            }
            push("revenue", "AVERAGE", "revenue_estimate_average", 0, true);
            push("revenue", "HIGH", "revenue_estimate_high", 0, true);
            push("revenue", "LOW", "revenue_estimate_low", 0, true);
            push(
                "revenue",
                "COUNT",
                "revenue_estimate_analyst_count",
                0,
                false,
            );
        }
        out
    }
}

pub mod finnhub {
    //! Finnhub `/stock/earnings` (module doc of [`super`]): per element, `period` = the fiscal
    //! quarter's end, `actual` / `estimate` the EPS, `surprise` their difference and
    //! `surprisePercent` it over the estimate, as Finnhub states them.

    use serde_json::Value;

    use super::{ConsensusRow, Kind, RULE_VERSION};
    use crate::time::parse_date;

    /// The source id of its rows.
    pub const SOURCE: &str = "finnhub_earnings";

    /// The ticker and day (`YYYYMMDD`) of a kept read's key (`earnings_<ticker>_<day>`).
    pub fn key_parts(key: &str) -> Option<(&str, &str)> {
        let (ticker, day) = key.strip_prefix("earnings_")?.rsplit_once('_')?;
        (day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit())).then_some((ticker, day))
    }

    /// The rows of one read observed on `observed_on` (Date32), received at `available_at_ns`.
    pub fn rows(
        payload: &Value,
        instrument: &str,
        observed_on: i32,
        available_at_ns: i64,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<ConsensusRow> {
        let mut out = Vec::new();
        for quarter in payload.as_array().into_iter().flatten() {
            let Some(period_end) = quarter["period"].as_str().and_then(|d| parse_date(d).ok())
            else {
                continue;
            };
            for (stat, field, currency) in [
                ("ACTUAL", "actual", true),
                ("ESTIMATE", "estimate", true),
                ("SURPRISE", "surprise", true),
                ("SURPRISE_PCT", "surprisePercent", false),
            ] {
                let Some(value) = quarter[field].as_f64().filter(|v| v.is_finite()) else {
                    continue;
                };
                out.push(ConsensusRow {
                    instrument_id: instrument.to_owned(),
                    market: "US".to_owned(),
                    kind: Kind::Surprise,
                    period_kind: Some("FQ".to_owned()),
                    period_end: Some(period_end),
                    metric: "eps".to_owned(),
                    stat: stat.to_owned(),
                    firm: None,
                    value: Some(value),
                    text: None,
                    observed_on,
                    available_at_ns,
                    source_id: SOURCE.to_owned(),
                    source_revision: revision.to_owned(),
                    currency: currency.then(|| "USD".to_owned()),
                    rule_version: RULE_VERSION.to_owned(),
                    computed_at_ns,
                });
            }
        }
        out
    }
}

pub mod finnhub_recommendation {
    //! Finnhub `/stock/recommendation` (module doc of [`super`]): per element, `period` = the
    //! month (`YYYY-MM-DD`, Finnhub's first day of it — refused when it is not that form, the
    //! contract's calendar date), `strongBuy` · `buy` · `hold` · `sell` · `strongSell` the counts
    //! of opinions that month. A count that is absent, not a number or negative is no row.

    use serde_json::Value;

    use super::{ConsensusRow, Kind, RULE_VERSION};
    use crate::time::parse_date;

    /// The source id of its rows.
    pub const SOURCE: &str = "finnhub_recommendation";

    /// The counts: Finnhub field → metric.
    pub const COUNTS: [(&str, &str); 5] = [
        ("strongBuy", "strong_buy"),
        ("buy", "buy"),
        ("hold", "hold"),
        ("sell", "sell"),
        ("strongSell", "strong_sell"),
    ];

    /// The ticker and day (`YYYYMMDD`) of a kept read's key (`recommendation_<ticker>_<day>`).
    pub fn key_parts(key: &str) -> Option<(&str, &str)> {
        let (ticker, day) = key.strip_prefix("recommendation_")?.rsplit_once('_')?;
        (day.len() == 8 && day.bytes().all(|b| b.is_ascii_digit())).then_some((ticker, day))
    }

    /// The rows of one read observed on `observed_on` (Date32), received at `available_at_ns`,
    /// and the number of elements refused (no `YYYY-MM-DD` period).
    pub fn rows(
        payload: &Value,
        instrument: &str,
        observed_on: i32,
        available_at_ns: i64,
        revision: &str,
        computed_at_ns: i64,
    ) -> (Vec<ConsensusRow>, usize) {
        let mut out = Vec::new();
        let mut refused = 0;
        for month in payload.as_array().into_iter().flatten() {
            let period = month["period"].as_str().unwrap_or_default();
            let calendar = period.len() == 10 && period.as_bytes()[4] == b'-';
            let Some(period_end) = calendar.then(|| parse_date(period).ok()).flatten() else {
                refused += 1;
                continue;
            };
            for (field, metric) in COUNTS {
                let Some(count) = month[field].as_f64().filter(|v| v.is_finite() && *v >= 0.0)
                else {
                    continue;
                };
                out.push(ConsensusRow {
                    instrument_id: instrument.to_owned(),
                    market: "US".to_owned(),
                    kind: Kind::Recommendation,
                    period_kind: Some("MONTH".to_owned()),
                    period_end: Some(period_end),
                    metric: metric.to_owned(),
                    stat: "COUNT".to_owned(),
                    firm: None,
                    value: Some(count),
                    text: None,
                    observed_on,
                    available_at_ns,
                    source_id: SOURCE.to_owned(),
                    source_revision: revision.to_owned(),
                    currency: None,
                    rule_version: RULE_VERSION.to_owned(),
                    computed_at_ns,
                });
            }
        }
        (out, refused)
    }
}

pub mod kis {
    //! KIS `FHKST663300C0` 종목투자의견 rows kept by `stock-filings kis-consensus` (module doc of
    //! [`super`]): `stck_bsop_date` the opinion's day, `mbcr_name` the firm, `invt_opnn` its
    //! opinion, `hts_goal_prc` its target price (0 or empty = none stated), `first_seen_at_ns`
    //! when this system first saw it.

    use serde_json::Value;

    use super::{ConsensusRow, Kind, RULE_VERSION};
    use crate::time::parse_date;

    /// The source id of its rows.
    pub const SOURCE: &str = "kis_invest_opinion";

    /// The `TARGET` rows of one instrument's kept opinions (`record` = the cache entry's JSON).
    pub fn rows(
        record: &Value,
        instrument: &str,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<ConsensusRow> {
        let mut out = Vec::new();
        for row in record["rows"].as_array().into_iter().flatten() {
            let text = |name: &str| row[name].as_str().map(str::trim).filter(|t| !t.is_empty());
            let Some(day) = text("stck_bsop_date")
                .filter(|d| d.len() == 8)
                .and_then(|d| parse_date(&format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..])).ok())
            else {
                continue;
            };
            let (Some(firm), Some(seen)) = (text("mbcr_name"), row["first_seen_at_ns"].as_i64())
            else {
                continue;
            };
            let target = text("hts_goal_prc")
                .and_then(|t| t.replace(',', "").parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0);
            let opinion = text("invt_opnn").map(str::to_owned);
            if target.is_none() && opinion.is_none() {
                continue;
            }
            out.push(ConsensusRow {
                instrument_id: instrument.to_owned(),
                market: "KR".to_owned(),
                kind: Kind::Target,
                period_kind: None,
                period_end: None,
                metric: "target_price".to_owned(),
                stat: "VALUE".to_owned(),
                firm: Some(firm.to_owned()),
                value: target,
                text: opinion,
                observed_on: day,
                available_at_ns: seen,
                source_id: SOURCE.to_owned(),
                source_revision: revision.to_owned(),
                currency: target.map(|_| "KRW".to_owned()),
                rule_version: RULE_VERSION.to_owned(),
                computed_at_ns,
            });
        }
        out
    }
}

pub mod kis_estimates {
    //! KIS `HHKST668300C0` 종목추정실적 as the open-data job keeps it (`stockbot_io`
    //! `kis_symbol_observe`, features `set=kr_est`, one snapshot per receipt; the cells
    //! `o<block>_r<row>_<field>`).
    //!
    //! * Columns: `data<k>` of a block row is the fiscal year `o4_r<k-1>_dt` states (year.month),
    //!   an estimate when its `o4_r<k-1>_dt_e` is 1 (the label's E mark — kept from 2026-10-14;
    //!   earlier snapshots dropped the estimate years' labels and give no rows). An actual year's
    //!   column is not an estimate and is not written.
    //! * One house's estimate, not a consensus average: about 200 instruments, each `o1_estdate`
    //!   after its own results (2026-10 snapshots: 2025-04 … 2026-08, none changed in nine days) —
    //!   stat `VALUE`, observed on `o1_estdate` (the day it was made), available from the receipt.
    //! * Rows read ([`METRICS`]), pinned 2026-10-14 against the lake's DART annual periods
    //!   (`fundamental_periods`, the actual-year columns of 196 instruments): revenue `o2_r00` (억원 —
    //!   95 % of 527 within 1 %), operating profit `o2_r02` (억원 — 92 % of 514), EPS `o3_r01`
    //!   (0.1 원 — 90 % of 460; growth rows in 0.1 %). The other rows are not pinned (net income on
    //!   another basis — 43 %; ROE, interest cover — no basis matched) and are not read.

    use std::collections::BTreeMap;

    use super::{ConsensusRow, Kind, RULE_VERSION};

    /// The source id of its rows.
    pub const SOURCE: &str = "kis_estimate_perform";
    /// The feature set.
    pub const SET: &str = "kr_est";
    /// The rows read (module doc): (metric, block row, scale to won).
    pub const METRICS: [(&str, &str, f64); 3] = [
        ("revenue", "o2_r00", 1e8),
        ("operating_profit", "o2_r02", 1e8),
        ("eps", "o3_r01", 0.1),
    ];
    /// Columns of a response.
    const COLUMNS: usize = 5;

    /// Whether [`rows`] reads the cell `name` (the feature id without the set).
    pub fn reads(name: &str) -> bool {
        name == "o1_estdate"
            || (name.starts_with("o4_r") && (name.ends_with("_dt") || name.ends_with("_dt_e")))
            || METRICS.iter().any(|(_, row, _)| {
                name.strip_prefix(row)
                    .is_some_and(|rest| rest.starts_with("_data"))
            })
    }

    /// The day (Date32) of a `YYYYMMDD` number.
    fn day_of(value: f64) -> Option<i32> {
        if !(value.is_finite() && value.fract() == 0.0 && (1e7..1e8).contains(&value)) {
            return None;
        }
        let n = value as i64;
        let date = chrono::NaiveDate::from_ymd_opt(
            i32::try_from(n / 10_000).ok()?,
            u32::try_from(n / 100 % 100).ok()?,
            u32::try_from(n % 100).ok()?,
        )?;
        Some(crate::time::date32(date))
    }

    /// The fiscal year's end (Date32) of a `year.month` label.
    fn year_end(label: f64) -> Option<i32> {
        if !label.is_finite() || label < 1900.0 {
            return None;
        }
        let year = label.trunc();
        let month = ((label - year) * 100.0).round();
        if !(1.0..=12.0).contains(&month) {
            return None;
        }
        crate::fiscal_calendar::period_end("KR", year as i32, None, month as u32)
            .map(crate::time::date32)
    }

    /// The `ESTIMATE` rows of one snapshot of `instrument` (`cells` = feature id without the set →
    /// value) received at `available_at_ns`; none without its estimate day.
    pub fn rows(
        cells: &BTreeMap<String, f64>,
        instrument: &str,
        available_at_ns: i64,
        revision: &str,
        computed_at_ns: i64,
    ) -> Vec<ConsensusRow> {
        let Some(observed_on) = cells.get("o1_estdate").copied().and_then(day_of) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for k in 1..=COLUMNS {
            let label = format!("o4_r{:02}", k - 1);
            if !cells
                .get(&format!("{label}_dt_e"))
                .is_some_and(|mark| *mark == 1.0)
            {
                continue;
            }
            let Some(period_end) = cells
                .get(&format!("{label}_dt"))
                .copied()
                .and_then(year_end)
            else {
                continue;
            };
            for (metric, row, scale) in METRICS {
                let Some(value) = cells
                    .get(&format!("{row}_data{k}"))
                    .map(|v| v * scale)
                    .filter(|v| v.is_finite())
                else {
                    continue;
                };
                out.push(ConsensusRow {
                    instrument_id: instrument.to_owned(),
                    market: "KR".to_owned(),
                    kind: Kind::Estimate,
                    period_kind: Some("FY".to_owned()),
                    period_end: Some(period_end),
                    metric: metric.to_owned(),
                    stat: "VALUE".to_owned(),
                    firm: None,
                    value: Some(value),
                    text: None,
                    observed_on,
                    available_at_ns,
                    source_id: SOURCE.to_owned(),
                    source_revision: revision.to_owned(),
                    currency: Some("KRW".to_owned()),
                    rule_version: RULE_VERSION.to_owned(),
                    computed_at_ns,
                });
            }
        }
        out
    }
}

/// Per (permanent id, receipt instant), the receipt and the cells ([`kr_est_snapshots`]).
type KrEstSnapshots = BTreeMap<(String, i64), (i64, BTreeMap<String, f64>)>;

/// The `kr_est` snapshots of the features lake `features` (`<data>/lake/features`): per
/// (permanent id, receipt instant), the receipt and the cells [`kis_estimates::rows`] reads.
fn kr_est_snapshots(features: &Path) -> Result<KrEstSnapshots> {
    let dataset = stock_domain::lake::FEATURES_DATASET;
    let set = format!("market=KR/scope=INSTRUMENT/set={}", kis_estimates::SET);
    let base = features.join(dataset).join(&set);
    let mut periods: Vec<String> = match std::fs::read_dir(&base) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with("period="))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    periods.sort();
    let prefix = format!("{}__", kis_estimates::SET);
    let mut out: BTreeMap<(String, i64), (i64, BTreeMap<String, f64>)> = BTreeMap::new();
    for period in periods {
        let Some((_, batches)) = read_committed(features, dataset, &format!("{set}/{period}"))?
        else {
            continue;
        };
        for batch in &batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            let instants = column::<Int64Array>(batch, "ts_ns")?;
            let names = column::<StringArray>(batch, "feature_id")?;
            let values = column::<Float64Array>(batch, "value")?;
            let available = column::<Int64Array>(batch, "available_at_ns")?;
            for i in 0..batch.num_rows() {
                if values.is_null(i) {
                    continue;
                }
                let Some(name) = names.value(i).strip_prefix(&prefix) else {
                    continue;
                };
                if !kis_estimates::reads(name) {
                    continue;
                }
                let snapshot = out
                    .entry((ids.value(i).to_owned(), instants.value(i)))
                    .or_insert_with(|| (available.value(i), BTreeMap::new()));
                snapshot.0 = snapshot.0.max(available.value(i));
                snapshot.1.insert(name.to_owned(), values.value(i));
            }
        }
    }
    Ok(out)
}

/// The venue listings `(ticker, from, to)` of permanent id `id` in `master`, for [`ticker_at`].
fn listing_windows(
    master: &stock_symbol::SymbolMaster,
    id: &str,
) -> Vec<(String, i64, Option<i64>)> {
    stock_symbol::CanonicalId::parse(id)
        .map(|canonical| {
            master
                .listings_of(&canonical)
                .into_iter()
                .filter(|listing| listing.venue().is_some())
                .map(|listing| {
                    (
                        listing.symbol().to_owned(),
                        listing.valid_from_ns(),
                        listing.valid_to_ns(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The KR run (module doc): the kept KIS opinions and the KIS estimate snapshots of the features
/// lake `features` (each at its instrument's code in the symbol master of the canonical lake
/// `canonical` at the receipt; a snapshot's row kept only when its value differs from the one its
/// key last held — a re-issued estimate keeps its first receipt), each instrument's in its
/// bucket, committed to the analysis lake `lake` one bucket at a time when `commit_rows`.
///
/// # Errors
///
/// A partition or the symbol master cannot be read, or a commit the lake refused.
pub fn produce_kr(
    canonical: &Path,
    features: &Path,
    lake: &Path,
    now_ns: i64,
    commit_rows: bool,
) -> Result<ConsensusRun> {
    let mut run = ConsensusRun::default();
    let mut by_bucket: BTreeMap<u32, Vec<ConsensusRow>> = BTreeMap::new();
    let mut instruments: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for cache_bucket in 0..crate::provider_cache::buckets_of("opinions") {
        let cache_partition = format!("source=kis/kind=opinions/bucket={cache_bucket:04}");
        let (_, cached) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &cache_partition,
        )?;
        for entry in cached {
            let Some(code) = entry.cache_key.strip_prefix("opinions_") else {
                continue;
            };
            run.responses += 1;
            let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
                run.unreadable += 1;
                continue;
            };
            let rows = kis::rows(&record, code, &entry.cache_key, now_ns);
            if !rows.is_empty() {
                instruments.insert(code.to_owned());
            }
            by_bucket.entry(bucket_of(code)).or_default().extend(rows);
        }
    }
    let master =
        stock_symbol::arrow_io::load_committed(canonical, stock_domain::market::MarketId::Kr)
            .map_err(|error| invalid(format!("symbol master KR: {error}")))?;
    let mut listings: HashMap<String, Vec<(String, i64, Option<i64>)>> = HashMap::new();
    let mut held: HashMap<(String, Option<i32>, String, i32), u64> = HashMap::new();
    for ((id, _), (at, cells)) in kr_est_snapshots(features)? {
        run.responses += 1;
        let windows = listings
            .entry(id.clone())
            .or_insert_with(|| listing_windows(&master, &id));
        let Some(code) = ticker_at(windows, at) else {
            run.unresolved += 1;
            continue;
        };
        let revision = format!("{}@{at}", kis_estimates::SET);
        for row in kis_estimates::rows(&cells, &code, at, &revision, now_ns) {
            let bits = row.value.map_or(0, f64::to_bits);
            let key = (
                code.clone(),
                row.period_end,
                row.metric.clone(),
                row.observed_on,
            );
            if held.insert(key, bits) == Some(bits) {
                continue;
            }
            instruments.insert(code.clone());
            by_bucket.entry(bucket_of(&code)).or_default().push(row);
        }
    }
    run.instruments = instruments.len();
    for bucket in 0..BUCKETS {
        let Some(rows) = by_bucket.remove(&bucket) else {
            continue;
        };
        run.rows += rows.len();
        if commit_rows && !rows.is_empty() {
            run.commits.push(commit(lake, "KR", bucket, rows)?);
        }
    }
    Ok(run)
}

/// What [`produce_us`] did.
#[derive(Clone, Debug, Default)]
pub struct ConsensusRun {
    /// Responses read.
    pub responses: usize,
    /// Responses whose permanent id no listing window named at their instant, or named twice.
    pub unresolved: usize,
    /// Responses that were not JSON.
    pub unreadable: usize,
    /// Recommendation months refused (a period that is not `YYYY-MM-DD`).
    pub refused_periods: usize,
    /// Instruments written.
    pub instruments: usize,
    /// Rows made.
    pub rows: usize,
    /// The bucket commits (empty on a dry run).
    pub commits: Vec<CommitReport>,
}

/// The ticker a permanent id printed under at `at_ns` among `listings` (`(ticker, from, to)`):
/// the one venue ticker whose window covers the instant; `None` for none or two.
pub fn ticker_at(listings: &[(String, i64, Option<i64>)], at_ns: i64) -> Option<String> {
    let mut found: Vec<&str> = listings
        .iter()
        .filter(|(_, from, to)| at_ns >= *from && to.is_none_or(|to| at_ns < to))
        .map(|(ticker, ..)| ticker.as_str())
        .collect();
    found.sort_unstable();
    found.dedup();
    match found.as_slice() {
        [one] => Some((*one).to_owned()),
        _ => None,
    }
}

/// The New York day (Date32) of an instant.
fn new_york_day(at_ns: i64) -> Option<i32> {
    let day = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(at_ns)
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    Some(crate::time::date32(day))
}

/// The US run (module doc): the Alpha Vantage responses of the canonical lake `canonical`, each
/// at its instrument's ticker, committed to the analysis lake `lake` one bucket at a time when
/// `commit`.
///
/// # Errors
///
/// A partition or the symbol master cannot be read, or a commit the lake refused.
pub fn produce_us(
    canonical: &Path,
    lake: &Path,
    now_ns: i64,
    commit_rows: bool,
) -> Result<ConsensusRun> {
    let mut run = ConsensusRun::default();
    let base = canonical
        .join("events")
        .join("market=US")
        .join("source=alpha_vantage");
    let mut periods: Vec<String> = match std::fs::read_dir(&base) {
        Ok(entries) => entries
            .filter_map(std::result::Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with("period="))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    periods.sort();
    let master =
        stock_symbol::arrow_io::load_committed(canonical, stock_domain::market::MarketId::Us)
            .map_err(|error| invalid(format!("symbol master US: {error}")))?;
    let mut listings: HashMap<String, Vec<(String, i64, Option<i64>)>> = HashMap::new();
    let mut by_bucket: BTreeMap<u32, Vec<ConsensusRow>> = BTreeMap::new();
    let mut instruments: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for period in periods {
        let partition = format!("market=US/source=alpha_vantage/{period}");
        let Some((_, batches)) = read_committed(canonical, "events", &partition)? else {
            continue;
        };
        for batch in &batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            let kinds = column::<StringArray>(batch, "event_kind")?;
            let payloads = column::<StringArray>(batch, "payload_json")?;
            let events = column::<StringArray>(batch, "event_id")?;
            let available = column::<Int64Array>(batch, "available_at_ns")?;
            let revisions = column::<arrow::array::UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                if kinds.value(i) != alpha_vantage::EVENT_KIND
                    || ids.is_null(i)
                    || available.is_null(i)
                {
                    continue;
                }
                run.responses += 1;
                let id = ids.value(i);
                let at = available.value(i);
                let windows = listings
                    .entry(id.to_owned())
                    .or_insert_with(|| listing_windows(&master, id));
                let (Some(ticker), Some(day)) = (ticker_at(windows, at), new_york_day(at)) else {
                    run.unresolved += 1;
                    continue;
                };
                let Ok(payload) = serde_json::from_str::<Value>(payloads.value(i)) else {
                    run.unreadable += 1;
                    continue;
                };
                let revision = format!("{}#{}", events.value(i), revisions.value(i));
                let rows = alpha_vantage::rows(&payload, &ticker, day, at, &revision, now_ns);
                instruments.insert(ticker.clone());
                by_bucket
                    .entry(bucket_of(&ticker))
                    .or_default()
                    .extend(rows);
            }
        }
    }
    // Finnhub's earnings reads, each its own observation.
    for cache_bucket in 0..crate::provider_cache::buckets_of("earnings") {
        let cache_partition = format!("source=finnhub/kind=earnings/bucket={cache_bucket:04}");
        let (_, cached) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &cache_partition,
        )?;
        for entry in cached {
            let Some((ticker, day)) = finnhub::key_parts(&entry.cache_key) else {
                continue;
            };
            let Ok(observed_on) =
                crate::time::parse_date(&format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]))
            else {
                continue;
            };
            run.responses += 1;
            let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
                run.unreadable += 1;
                continue;
            };
            let rows = finnhub::rows(
                &record["payload"],
                ticker,
                observed_on,
                entry.written_at_ns,
                &entry.cache_key,
                now_ns,
            );
            instruments.insert(ticker.to_owned());
            by_bucket.entry(bucket_of(ticker)).or_default().extend(rows);
        }
    }
    // Finnhub's recommendation reads, each its own observation (`stock-filings finnhub-pass`).
    for cache_bucket in 0..crate::provider_cache::buckets_of("recommendation") {
        let cache_partition =
            format!("source=finnhub/kind=recommendation/bucket={cache_bucket:04}");
        let (_, cached) = crate::docstore::read::<crate::provider_cache::CacheRow>(
            lake,
            &crate::provider_cache::CACHE_SPEC,
            &cache_partition,
        )?;
        for entry in cached {
            let Some((ticker, day)) = finnhub_recommendation::key_parts(&entry.cache_key) else {
                continue;
            };
            let Ok(observed_on) =
                crate::time::parse_date(&format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]))
            else {
                continue;
            };
            run.responses += 1;
            let Ok(record) = serde_json::from_str::<Value>(&entry.record) else {
                run.unreadable += 1;
                continue;
            };
            let (rows, refused) = finnhub_recommendation::rows(
                &record["payload"],
                ticker,
                observed_on,
                entry.written_at_ns,
                &entry.cache_key,
                now_ns,
            );
            run.refused_periods += refused;
            instruments.insert(ticker.to_owned());
            by_bucket.entry(bucket_of(ticker)).or_default().extend(rows);
        }
    }
    run.instruments = instruments.len();
    for bucket in 0..BUCKETS {
        let Some(rows) = by_bucket.remove(&bucket) else {
            continue;
        };
        run.rows += rows.len();
        if commit_rows && !rows.is_empty() {
            run.commits.push(commit(lake, "US", bucket, rows)?);
        }
    }
    Ok(run)
}

#[cfg(test)]
mod tests;
