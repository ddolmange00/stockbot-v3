//! Normalized facts crossing the stream/common-truth boundary.
//!
//! A fact carries its datum as named values in one of three maps — `values`
//! (fixed-point numbers), `codes` (categorical text) and `flags` (booleans) —
//! the three value types a strategy guard reads (`NUMBER`, `CODE`, `BOOL`,
//! `stock_strategy::eval`). A name lives in exactly one map, so a consumer that
//! looks it up never has to choose between two answers.
//!
//! `codes` and `flags` are absent from the wire when empty, so a fact that
//! carries numbers only serializes to exactly the bytes it did before either
//! map existed: every recorded journal, every digest taken over a fact and every
//! fact id stays what it was.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use stock_domain::{
    market::MarketId,
    numeric::Fixed,
    quality::Quality,
    time::{Clock, Pit4},
};
use stock_provider::orchestrator::registry::ProviderId;

/// A source revision, before common truth selects a serving provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalizedFact {
    /// Registered source, never chosen by the consumer.
    pub provider: ProviderId,
    /// ProviderRegistry capability route.
    pub route: String,
    /// Permanent instrument identity supplied by the stream adapter.
    pub instrument: String,
    /// Exchange calendar to apply.
    pub market: MarketId,
    /// Event timestamp (bar facts use interval end).
    pub occurred_at_ns: i64,
    /// First availability; a replay must not move this earlier.
    pub available_at_ns: i64,
    /// Instant this process received the datum. Distinct from
    /// [`NormalizedFact::available_at_ns`]: a source can publish on time and
    /// still reach us late, and only this clock reproduces that delay
    /// (`STRATEGY.md` §3-6 `DELIVERY_REPLAY`).
    pub ingested_at_ns: i64,
    /// Monotone correction revision within an event timestamp.
    pub revision: u32,
    /// Datum quality, distinct from transport health.
    pub quality: Quality,
    /// Normalized named fixed-point fields. No provider-specific response body.
    pub values: BTreeMap<String, Fixed>,
    /// Normalized named categorical fields — a guard's `CODE` input, compared
    /// byte for byte. Stored verbatim: never trimmed, case-folded or mapped.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub codes: BTreeMap<String, String>,
    /// Normalized named boolean fields — a guard's `BOOL` input.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flags: BTreeMap<String, bool>,
}

/// Most named fields one fact may carry, across `values`, `codes` and `flags`. 256 (was 128,
/// lead a2 2026-10-20): the runner's `STRUCTURE.CONFLUENCE` carries eleven bands of nine or ten
/// keys plus the hold, profile, trend and anchor context (≈145 at its largest), and over the old
/// bound every derived batch holding one was refused whole — 349 ticks on 10-19, no setups read.
pub const MAX_FIELDS: usize = 256;
/// Longest field name, in bytes.
const MAX_NAME_BYTES: usize = 128;
/// Longest route, instrument or code value, in bytes.
pub const MAX_TEXT_BYTES: usize = 256;

impl NormalizedFact {
    /// Validate even typed/injected inputs before admitting them to truth.
    ///
    /// `decision_at_ns` is the instant the caller is deciding at; the four PIT
    /// clocks must satisfy `occurred <= available <= ingested <= decision`
    /// ([`Pit4`]), so no path can admit a datum from the future or one whose
    /// publication is claimed to precede the event it reports.
    ///
    /// The datum itself:
    ///
    /// * at least one and at most [`MAX_FIELDS`] named fields across the three maps — a
    ///   fact that states nothing is not an observation;
    /// * every name non-blank and at most 128 bytes, and in one map only;
    /// * every code value non-blank, at most 256 bytes, and spellable as a
    ///   guard string literal. A literal is the text between one kind of quote
    ///   with no escapes (`'…'` or `"…"`), so a value holding both quote
    ///   characters is one no guard could ever compare against. An empty code
    ///   is refused rather than read: absence is the missing key, never an
    ///   empty string.
    pub fn validate(&self, decision_at_ns: i64) -> Result<(), String> {
        let fields = self.values.len() + self.codes.len() + self.flags.len();
        if self.route.trim().is_empty()
            || self.instrument.trim().is_empty()
            || self.route.len() > MAX_TEXT_BYTES
            || self.instrument.len() > MAX_TEXT_BYTES
            || self.occurred_at_ns < 0
            || fields == 0
            || fields > MAX_FIELDS
        {
            // Name the bound that failed: "invalid normalized fact" alone took a night to place.
            return Err(format!(
                "invalid normalized fact {} {}: fields={fields}/{MAX_FIELDS} route_bytes={} instrument_bytes={} occurred_at_ns={}",
                self.route,
                self.instrument,
                self.route.len(),
                self.instrument.len(),
                self.occurred_at_ns
            ));
        }
        let mut names = BTreeSet::new();
        for name in self
            .values
            .keys()
            .chain(self.codes.keys())
            .chain(self.flags.keys())
        {
            if name.trim().is_empty() || name.len() > MAX_NAME_BYTES {
                return Err("invalid normalized fact field name".into());
            }
            if !names.insert(name) {
                return Err(format!("field {name:?} is carried under two value types"));
            }
        }
        for (name, code) in &self.codes {
            if code.trim().is_empty()
                || code.len() > MAX_TEXT_BYTES
                || (code.contains('\'') && code.contains('"'))
            {
                return Err(format!(
                    "code {name:?} is not a value a guard can compare ({} {}: {}/{MAX_TEXT_BYTES} bytes)",
                    self.route,
                    self.instrument,
                    code.len()
                ));
            }
        }
        Pit4::new(
            self.occurred_at_ns,
            self.available_at_ns,
            self.ingested_at_ns,
            decision_at_ns,
        )
        .map_err(|error| format!("invalid PIT clocks: {error}"))?;
        Ok(())
    }

    /// The instant this fact is aged from on `clock`.
    ///
    /// Which clock applies is a property of the source, declared by the
    /// capability binding — not a single formula: a disclosure feed reports
    /// events that are hours old the moment they are published, and a stream
    /// whose risk is our own delivery lag is aged from ingest.
    pub const fn clock_ns(&self, clock: Clock) -> i64 {
        match clock {
            Clock::Event => self.occurred_at_ns,
            Clock::Knowledge => self.available_at_ns,
            Clock::Engine => self.ingested_at_ns,
        }
    }

    /// Whether two facts are the same datum.
    ///
    /// Everything except [`NormalizedFact::ingested_at_ns`], which records
    /// **when we received it**: re-receiving one datum after a reconnect or in
    /// a replay is a duplicate, not a disagreement. Same rule as
    /// `stock_feed::DedupStore`, whose fingerprint also excludes the ingest
    /// clock, and `BarRow::same_bar`.
    ///
    /// Destructured so that a field added later fails to compile here instead
    /// of silently dropping out of the comparison.
    pub fn same_datum(&self, other: &Self) -> bool {
        let Self {
            provider,
            route,
            instrument,
            market,
            occurred_at_ns,
            available_at_ns,
            ingested_at_ns: _,
            revision,
            quality,
            values,
            codes,
            flags,
        } = self;
        provider == &other.provider
            && route == &other.route
            && instrument == &other.instrument
            && market == &other.market
            && occurred_at_ns == &other.occurred_at_ns
            && available_at_ns == &other.available_at_ns
            && revision == &other.revision
            && quality == &other.quality
            && values == &other.values
            && codes == &other.codes
            && flags == &other.flags
    }

    /// Consume exactly the bar rows produced by `Pipeline::take_ready`.
    /// No second parser, resampler or dashboard data path exists here.
    ///
    /// `ingested_at_ns` is the instant this process admitted the row, supplied
    /// by the caller's clock rather than read here, so a replay that feeds the
    /// recorded frame with its recorded instant reproduces the same delivery.
    pub fn from_bar(
        row: &crate::pipeline::BarRow,
        provider: ProviderId,
        route: String,
        ingested_at_ns: i64,
    ) -> Result<Self, String> {
        Self::from_bar_of(row, 1_000_000_000, provider, route, ingested_at_ns)
    }

    /// [`NormalizedFact::from_bar`] of a bar `width_ns` wide — a minute
    /// tape's `M1` row ends a minute after its label, not a second.
    pub fn from_bar_of(
        row: &crate::pipeline::BarRow,
        width_ns: i64,
        provider: ProviderId,
        route: String,
        ingested_at_ns: i64,
    ) -> Result<Self, String> {
        let fixed = |raw| Fixed::new(raw, row.price_scale).map_err(|e| e.to_string());
        let mut values = BTreeMap::from([
            ("open".into(), fixed(row.open)?),
            ("high".into(), fixed(row.high)?),
            ("low".into(), fixed(row.low)?),
            ("close".into(), fixed(row.close)?),
            (
                "volume".into(),
                Fixed::new(row.volume, 0).map_err(|e| e.to_string())?,
            ),
        ]);
        let market = MarketId::from_code(&row.market).map_err(|e| e.to_string())?;
        // A re-derived source's turnover only when it agrees with the bar
        // (`stock_data::volume_basis::trusted_turnover`, lead 46 2026-10-13).
        if let Some(turnover) = stock_data::volume_basis::trusted_turnover(
            market,
            &row.source_id,
            row.low,
            row.high,
            row.volume,
            row.turnover,
        ) {
            values.insert("turnover".into(), fixed(turnover)?);
        }
        // A KIS US REST-tape / minute-history row, or a KR one (2026-10-26), is
        // taken at the quality its values earn, not at its label: US rows written
        // before 2026-10-05 carry a blanket DEGRADED, a KR minute without its
        // turnover a DEGRADED that says only that (`stock_data::volume_basis`).
        // Every other row keeps its label.
        let quality = stock_data::volume_basis::effective_bar_quality(
            market,
            &row.source_id,
            Quality::from_code(&row.quality).map_err(|e| e.to_string())?,
            row.low,
            row.high,
            row.volume,
            row.turnover,
        );
        let fact = Self {
            provider,
            route,
            instrument: row.instrument_id.clone(),
            market,
            occurred_at_ns: row.ts_ns.checked_add(width_ns).ok_or("bar end overflow")?,
            available_at_ns: row.pit_available_at_ns,
            ingested_at_ns,
            revision: row.revision,
            quality,
            values,
            codes: BTreeMap::new(),
            flags: BTreeMap::new(),
        };
        fact.validate(ingested_at_ns)?;
        Ok(fact)
    }
}
