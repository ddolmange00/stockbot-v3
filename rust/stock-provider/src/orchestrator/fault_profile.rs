//! Fault profile: `provider x fault kind -> capability state transition`
//! (`plan/DAT.md` IN-0091, GPT-PROPOSAL-0001 §4).
//!
//! The table is **data**, not a `match` arm per provider: a new provider is a
//! row, the IN-0091 drill can load an alternative table from TOML/JSON, and
//! the expected-state comparison happens against data rather than code.
//!
//! Nothing in the table is provider-specific except two facts, and both are
//! declared rather than hard-coded:
//!
//! * [`ProviderAuth`] — an anonymous endpoint cannot have an "auth fail", so
//!   its `AUTH_FAIL` row is `UNSUPPORTED`; a keyed one is `MISSING`.
//!   `UNSUPPORTED` is never a generic error bucket, which is what keeps "this
//!   provider cannot supply this field" alive as a distinct fact.
//! * the recovery hysteresis, and whether a resync must close a sequence gap
//!   before any clean result counts.

use std::collections::BTreeMap;

use stock_domain::quality::Quality;

use crate::error::ProviderError;
use crate::orchestrator::registry::ProviderId;

provider_enum! {
    /// The seven fault classes the provider drill exercises (IN-0091).
    pub enum FaultKind {
        /// No response inside the deadline.
        Timeout => "TIMEOUT",
        /// Provider rejected the call for rate (HTTP 429 and equivalents).
        RateLimited => "RATE_LIMITED",
        /// Credentials rejected.
        AuthFail => "AUTH_FAIL",
        /// Response arrived but did not match the schema.
        Malformed => "MALFORMED",
        /// Only a cached value is available and it is past its freshness SLA.
        StaleCache => "STALE_CACHE",
        /// A batch returned, missing part of what was requested.
        PartialBatch => "PARTIAL_BATCH",
        /// Primary and fallback disagreed beyond tolerance.
        FallbackConflict => "FALLBACK_CONFLICT",
    }
}

provider_enum! {
    /// How much of the payload a fault damaged.
    ///
    /// Resolves the `D/M` row of GPT §4: row-level damage is `DEGRADED`, a
    /// batch that cannot be used at all is `MISSING`.
    pub enum DamageScope {
        /// Some rows are unusable, the rest are intact.
        Row => "ROW",
        /// The whole response is unusable.
        Batch => "BATCH",
    }
}

provider_enum! {
    /// Whether the provider contract involves credentials at all.
    pub enum ProviderAuth {
        /// Public endpoint. An "auth failure" is not a meaningful fault class
        /// for it (a 403 or a policy block is not a credential problem).
        Anonymous => "ANONYMOUS",
        /// App key / token / session. A rejected credential means no data.
        Keyed => "KEYED",
    }
}

impl ProviderAuth {
    /// State an `AUTH_FAIL` resolves to for this contract.
    pub const fn auth_fail_state(self) -> Quality {
        match self {
            ProviderAuth::Anonymous => Quality::Unsupported,
            ProviderAuth::Keyed => Quality::Missing,
        }
    }
}

/// What a fault row resolves to.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum FaultOutcome {
    /// A fixed canonical state.
    Fixed(Quality),
    /// GPT §4 `D->S`: `DEGRADED` while the last-good cache is inside its
    /// freshness SLA, `STALE` once it is not.
    DegradedUntilStale,
    /// GPT §4 `D/M`: `DEGRADED` for row-level damage, `MISSING` for a batch
    /// that cannot be used.
    DegradedOrMissing,
}

impl FaultOutcome {
    /// Resolves the outcome against the freshness of the last good response.
    ///
    /// `last_good_age_ns` is `None` when there has never been a good response:
    /// there is no cache to degrade to, so `D->S` resolves to `STALE`.
    pub fn resolve(
        self,
        scope: DamageScope,
        last_good_age_ns: Option<i64>,
        freshness_sla_ns: i64,
    ) -> Quality {
        match self {
            FaultOutcome::Fixed(state) => state,
            FaultOutcome::DegradedUntilStale => match last_good_age_ns {
                Some(age) if age <= freshness_sla_ns => Quality::Degraded,
                _ => Quality::Stale,
            },
            FaultOutcome::DegradedOrMissing => match scope {
                DamageScope::Row => Quality::Degraded,
                DamageScope::Batch => Quality::Missing,
            },
        }
    }
}

/// Per-provider recovery and fault behaviour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderFaultRow {
    outcomes: BTreeMap<FaultKind, FaultOutcome>,
    hysteresis_n: u32,
    requires_resync: bool,
}

impl ProviderFaultRow {
    /// Builds a row.
    ///
    /// Every one of the seven [`FaultKind`] values must be declared: a missing
    /// class would only be discovered when that fault actually happened, which
    /// is the worst moment to learn the table is incomplete. `hysteresis_n`
    /// below 1 is refused too — "zero clean results required" makes a single
    /// 200 response, stale body and all, look like a recovery.
    pub fn new(
        outcomes: BTreeMap<FaultKind, FaultOutcome>,
        hysteresis_n: u32,
        requires_resync: bool,
    ) -> Result<ProviderFaultRow, ProviderError> {
        if hysteresis_n == 0 {
            return Err(ProviderError::InvalidFaultProfile {
                reason: "hysteresis_n must require at least one clean result".to_string(),
            });
        }
        for kind in FaultKind::ALL {
            if !outcomes.contains_key(&kind) {
                return Err(ProviderError::InvalidFaultProfile {
                    reason: format!("fault kind {kind} has no declared outcome"),
                });
            }
        }
        Ok(ProviderFaultRow {
            outcomes,
            hysteresis_n,
            requires_resync,
        })
    }

    /// Builds the standard row shape: the six provider-independent outcomes of
    /// GPT §4 plus the `AUTH_FAIL` cell implied by `auth`.
    pub fn standard(
        auth: ProviderAuth,
        hysteresis_n: u32,
        requires_resync: bool,
    ) -> Result<ProviderFaultRow, ProviderError> {
        let outcomes = BTreeMap::from([
            (FaultKind::Timeout, FaultOutcome::DegradedUntilStale),
            (FaultKind::RateLimited, FaultOutcome::DegradedUntilStale),
            (
                FaultKind::AuthFail,
                FaultOutcome::Fixed(auth.auth_fail_state()),
            ),
            (FaultKind::Malformed, FaultOutcome::DegradedOrMissing),
            (FaultKind::StaleCache, FaultOutcome::Fixed(Quality::Stale)),
            (
                FaultKind::PartialBatch,
                FaultOutcome::Fixed(Quality::Degraded),
            ),
            (
                FaultKind::FallbackConflict,
                FaultOutcome::Fixed(Quality::Conflicted),
            ),
        ]);
        ProviderFaultRow::new(outcomes, hysteresis_n, requires_resync)
    }

    /// Outcome declared for `kind`.
    pub fn outcome(
        &self,
        provider: &ProviderId,
        kind: FaultKind,
    ) -> Result<FaultOutcome, ProviderError> {
        self.outcomes
            .get(&kind)
            .copied()
            .ok_or_else(|| ProviderError::MissingFaultRow {
                provider: provider.to_string(),
                kind,
            })
    }

    /// Consecutive clean results required for recovery.
    pub const fn hysteresis_n(&self) -> u32 {
        self.hysteresis_n
    }

    /// Whether a resync must complete before recovery may begin.
    pub const fn requires_resync(&self) -> bool {
        self.requires_resync
    }
}

/// Wire shape of one provider row.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderFaultRowWire {
    /// Whether the endpoint uses credentials.
    pub auth: ProviderAuth,
    /// Consecutive clean results required for recovery.
    pub hysteresis_n: u32,
    /// Whether a sequence gap must be closed before recovery may begin.
    pub requires_resync: bool,
    /// Per-kind overrides on top of the standard shape.
    #[serde(default)]
    pub overrides: BTreeMap<FaultKind, FaultOutcome>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FaultProfileDoc {
    provider: BTreeMap<ProviderId, ProviderFaultRowWire>,
}

/// The `provider x fault kind` table.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FaultProfile {
    rows: BTreeMap<ProviderId, ProviderFaultRow>,
}

impl FaultProfile {
    /// An empty profile; every lookup fails until rows are inserted.
    pub fn new() -> FaultProfile {
        FaultProfile::default()
    }

    /// Adds or replaces a provider row.
    pub fn insert(&mut self, provider: ProviderId, row: ProviderFaultRow) {
        self.rows.insert(provider, row);
    }

    /// Row for `provider`, or [`ProviderError::UnknownProvider`].
    pub fn row(&self, provider: &ProviderId) -> Result<&ProviderFaultRow, ProviderError> {
        self.rows
            .get(provider)
            .ok_or_else(|| ProviderError::UnknownProvider(provider.to_string()))
    }

    /// Providers with a row, in contract order.
    pub fn providers(&self) -> impl Iterator<Item = &ProviderId> {
        self.rows.keys()
    }

    /// Loads a drill profile from TOML (IN-0091: the expected-state table is
    /// data the drill can swap, not a rebuild).
    pub fn from_toml(source: &str) -> Result<FaultProfile, ProviderError> {
        let doc: FaultProfileDoc =
            toml::from_str(source).map_err(|err| ProviderError::ConfigParse(err.to_string()))?;
        FaultProfile::build(doc)
    }

    /// Loads a drill profile from JSON.
    pub fn from_json(source: &str) -> Result<FaultProfile, ProviderError> {
        let doc: FaultProfileDoc = serde_json::from_str(source)
            .map_err(|err| ProviderError::ConfigParse(err.to_string()))?;
        FaultProfile::build(doc)
    }

    fn build(doc: FaultProfileDoc) -> Result<FaultProfile, ProviderError> {
        let mut profile = FaultProfile::new();
        for (provider, wire) in doc.provider {
            let standard =
                ProviderFaultRow::standard(wire.auth, wire.hysteresis_n, wire.requires_resync)?;
            let mut outcomes = standard.outcomes;
            outcomes.extend(wire.overrides);
            profile.insert(
                provider,
                ProviderFaultRow::new(outcomes, wire.hysteresis_n, wire.requires_resync)?,
            );
        }
        Ok(profile)
    }
}

/// Recovery hysteresis for the reference-data providers (DART, KRX, SEC).
///
/// **S8 E design default**, not a provider-published guarantee
/// (GPT-PROPOSAL-0001 §4).
pub const HYSTERESIS_REFERENCE: u32 = 2;

/// Recovery hysteresis for the market/quote providers (KIS, Finnhub,
/// yfinance).
///
/// **S8 E design default**, not a provider-published guarantee
/// (GPT-PROPOSAL-0001 §4).
pub const HYSTERESIS_MARKET: u32 = 3;

/// Provider id of OpenDART.
pub const PROVIDER_DART: &str = "DART";
/// Provider id of the KRX reference/archive source.
pub const PROVIDER_KRX_REFERENCE: &str = "KRX_REFERENCE";
/// Provider id of the KIS REST API.
pub const PROVIDER_KIS_REST: &str = "KIS_REST";
/// Provider id of the KIS realtime websocket.
pub const PROVIDER_KIS_WS: &str = "KIS_WS";
/// Provider id of SEC/EDGAR.
pub const PROVIDER_SEC_EDGAR: &str = "SEC_EDGAR";
/// Provider id of Finnhub.
pub const PROVIDER_FINNHUB: &str = "FINNHUB";
/// Provider id of yfinance.
pub const PROVIDER_YFINANCE: &str = "YFINANCE";

/// The GPT-PROPOSAL-0001 §4 expectation table, as shipped defaults.
///
/// | provider | auth | hysteresis | resync gate |
/// |---|---|---|---|
/// | `DART` | keyed | 2 | no |
/// | `KRX_REFERENCE` | anonymous | 2 | no |
/// | `KIS_REST` | keyed | 3 | no |
/// | `KIS_WS` | keyed | 3 | **yes** |
/// | `SEC_EDGAR` | anonymous | 2 | no |
/// | `FINNHUB` | keyed | 3 | no |
/// | `YFINANCE` | anonymous | 3 | no |
pub fn default_profile() -> Result<FaultProfile, ProviderError> {
    let mut profile = FaultProfile::new();
    let rows = [
        (
            PROVIDER_DART,
            ProviderAuth::Keyed,
            HYSTERESIS_REFERENCE,
            false,
        ),
        (
            PROVIDER_KRX_REFERENCE,
            ProviderAuth::Anonymous,
            HYSTERESIS_REFERENCE,
            false,
        ),
        (
            PROVIDER_KIS_REST,
            ProviderAuth::Keyed,
            HYSTERESIS_MARKET,
            false,
        ),
        // Transport reconnection alone is not recovery for the websocket: the
        // sequence gap must be closed by snapshot + buffered contiguous replay
        // first (GPT §4).
        (
            PROVIDER_KIS_WS,
            ProviderAuth::Keyed,
            HYSTERESIS_MARKET,
            true,
        ),
        (
            PROVIDER_SEC_EDGAR,
            ProviderAuth::Anonymous,
            HYSTERESIS_REFERENCE,
            false,
        ),
        (
            PROVIDER_FINNHUB,
            ProviderAuth::Keyed,
            HYSTERESIS_MARKET,
            false,
        ),
        (
            PROVIDER_YFINANCE,
            ProviderAuth::Anonymous,
            HYSTERESIS_MARKET,
            false,
        ),
    ];
    for (id, auth, hysteresis_n, requires_resync) in rows {
        profile.insert(
            ProviderId::new(id)?,
            ProviderFaultRow::standard(auth, hysteresis_n, requires_resync)?,
        );
    }
    Ok(profile)
}
