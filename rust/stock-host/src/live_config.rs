//! The live accounts of a deployment: the operator file's `[[live]]`, carried
//! into `shadow_config.v1` as its `live` list, and how a live execd opens their
//! venues (`plan/impl/STAGE-BOUNDARIES.md` §9-1, §9-5).
//!
//! # `[[live]]`
//!
//! One table per live account (`KR-LIVE-1`, `US-LIVE-1`) — confirmed by 정민님
//! at install, never defaulted:
//!
//! ```toml
//! [[live]]
//! account_id = "KR-LIVE-1"
//! venue = "TOSS"
//! market = "KR"
//! currency = "KRW"
//! env_file = "C:/stock/env/toss-live.env"          # TOSS_CLIENT_ID / TOSS_CLIENT_SECRET
//! token_cache_dir = "C:/stock/data/state/toss"     # the broker view's: one token per client id
//! fee_schedule = "KR-CASH-2026-01"
//! opening_cash = { raw = 10000000, scale = 0 }
//! order_notional_cap = { raw = 2000000, scale = 0 }
//! daily_new_risk_cap = { raw = 6000000, scale = 0 }
//! approved_by = "정민"
//! submit_wait_ms = 5000
//! cash_max_age_ms = 30000
//! cash_validity_ms = 60000
//! unknown_escalate_after_ms = 600000
//! backup_stop_buffer_bp = 300
//! ```
//!
//! Every key is required (`token_cache_dir` takes an explicit `null`), an
//! unknown key is refused. Validated from the document alone, nothing read: the
//! label its own (no Shadow or paper account's, none twice), the venue `TOSS`,
//! the currency the market's (`KR`/`KRW`, `US`/`USD`), a market with a Shadow
//! venue (its tape prices the live preflight), every path absolute, an approver
//! named, the opening and the two caps at one money scale, the per-order cap
//! within the daily, every period positive and the buffer inside (0, 100 %).
//! Two accounts may name one env file: one Toss 종합매매 account trades KR and
//! US, and its one client id shares one token through the cache file.
//!
//! The declaration is the deployment's half of the live lock
//! (`ApprovalEvidence::enable_trading`, with the order sender built); the
//! owner's half is the account's ON in `human.sqlite`
//! (`execution::live_approval`). No account number is a key here: the venue
//! resolves `accountSeq` from the credentials at boot.
//!
//! # The live execd (§9-5)
//!
//! Paper keys and live keys never share a process, so a live account is
//! owned by its own execd ([`ExecdRole::Live`]): the same binary, which books
//! no Shadow account, opens no paper venue and holds only the live accounts'
//! Toss credentials. An execd of the default role ([`ExecdRole::Shadow`])
//! ignores the `live` list entirely — it reads no live env file. The live
//! execd holds broker credentials, so its deployment must declare the isolated
//! service identity (`safety::CredentialOwnership`; the paper identity
//! exemption covers paper keys alone and never these).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_execution::{BrokerVenue, FeeSchedule};

use crate::execution::live_approval::LiveApprovalSource;
use crate::execution::toss_venue::{
    LiveVenueStatus, TossBrokerIo, TossLiveVenue, TossLiveVenueConfig,
};
use crate::service::{HostError, Result};

/// A declared live venue's code when this execd was built without the
/// `toss-live` feature (no Toss client linked): not opened, no env file read.
pub const LIVE_CLIENT_ABSENT: &str = "LIVE_CLIENT_ABSENT";
/// A declared live venue's code when the deployment does not declare the
/// isolated service identity a credential-holding execd needs.
pub const LIVE_ISOLATION_REQUIRED: &str = "LIVE_ISOLATION_REQUIRED";
/// The account's env file was refused (missing, a key absent or foreign).
pub const LIVE_ENV_INVALID: &str = "LIVE_ENV_INVALID";
/// The venue refused its configuration.
pub const LIVE_VENUE_REFUSED: &str = "LIVE_VENUE_REFUSED";

/// Whether this build links the Toss client (`toss-live`).
pub const TOSS_LIVE_LINKED: bool = cfg!(feature = "toss-live");

/// Which accounts an execd process owns (module doc, "The live execd").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExecdRole {
    /// The Shadow venues' accounts and the paper venues; no live account.
    #[default]
    Shadow,
    /// The live accounts only: Shadow venues for their tapes, no Shadow
    /// account booked, no paper venue, no paper key.
    Live,
}

impl ExecdRole {
    /// The contract spelling (`SHADOW`, `LIVE`).
    pub const fn code(self) -> &'static str {
        match self {
            ExecdRole::Shadow => "SHADOW",
            ExecdRole::Live => "LIVE",
        }
    }

    /// The role a command-line value names.
    pub fn parse(value: &str) -> Option<ExecdRole> {
        match value {
            "SHADOW" | "shadow" => Some(ExecdRole::Shadow),
            "LIVE" | "live" => Some(ExecdRole::Live),
            _ => None,
        }
    }
}

/// One live account (module doc, `[[live]]`), as the operator file states it
/// and `shadow_config.v1` carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveVenueDecl {
    /// The internal account label (never the broker account number).
    pub account_id: String,
    /// `TOSS` — the one live venue there is.
    pub venue: String,
    /// The account's market.
    pub market: MarketId,
    /// The account's currency (`KRW` for KR, `USD` for US).
    pub currency: String,
    /// The Toss credential env file (`TOSS_CLIENT_ID`, `TOSS_CLIENT_SECRET`),
    /// named explicitly — absolute; read by the live execd only.
    pub env_file: PathBuf,
    /// The token cache directory (absolute) — the broker view's, so one token
    /// per client id is shared — or `null` for none.
    #[serde(deserialize_with = "stated")]
    pub token_cache_dir: Option<PathBuf>,
    /// The fee schedule version the account's fills are booked at.
    pub fee_schedule: String,
    /// The capital the account's ledger opens with.
    pub opening_cash: Money,
    /// The largest new-risk order (notional), at the opening's scale.
    pub order_notional_cap: Money,
    /// The most new-risk notional per KST trade date, at the opening's scale.
    pub daily_new_risk_cap: Money,
    /// Who declared the account live at install (not the ON: that is a
    /// `LIVE_ENABLE`).
    pub approved_by: String,
    /// How long a write waits for its answer, ms.
    pub submit_wait_ms: u64,
    /// Past this age a cached account answer is `STALE`, ms.
    pub cash_max_age_ms: u64,
    /// How long the runner may use a cash observation, ms.
    pub cash_validity_ms: u64,
    /// How long an unmatched UNKNOWN waits before an operator is asked, ms.
    pub unknown_escalate_after_ms: u64,
    /// How far below a lot's stop the broker-side backup stop sits, bp
    /// (`toss_venue::BACKUP_STOP_BUFFER_BP`, `[U]`).
    pub backup_stop_buffer_bp: u32,
}

/// A key that must be present, `null` included.
fn stated<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

fn refuse(reason: &'static str) -> HostError {
    HostError::Contract(reason)
}

fn positive_ns(ms: u64) -> Option<i64> {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| ms.checked_mul(1_000_000))
        .filter(|ns| *ns > 0)
}

/// Validates the `live` list (module doc, `[[live]]`) against the labels
/// already taken (the Shadow and paper accounts) and the markets with a
/// Shadow venue. Reads nothing.
///
/// # Errors
///
/// The first rule a declaration breaks.
pub fn validated_live(
    declared: Vec<LiveVenueDecl>,
    taken: &BTreeSet<String>,
    venue_markets: &BTreeSet<&str>,
) -> Result<Vec<LiveVenueDecl>> {
    let mut ids = BTreeSet::new();
    for live in &declared {
        if live.account_id.trim().is_empty() || live.account_id.trim() != live.account_id {
            return Err(refuse("live config: a live account_id is blank or padded"));
        }
        if taken.contains(&live.account_id) || !ids.insert(live.account_id.as_str()) {
            return Err(refuse(
                "live config: a live account_id is another account's or declared twice",
            ));
        }
        if live.venue != BrokerVenue::Toss.code() {
            return Err(refuse("live config: a live venue is not TOSS"));
        }
        let currency = match live.market {
            MarketId::Kr => "KRW",
            MarketId::Us => "USD",
        };
        if live.currency != currency {
            return Err(refuse(
                "live config: a live account's currency is not its market's",
            ));
        }
        if !venue_markets.contains(live.market.code()) {
            return Err(refuse(
                "live config: a live account's market has no Shadow venue to price its preflight",
            ));
        }
        if !live.env_file.is_absolute()
            || live
                .token_cache_dir
                .as_ref()
                .is_some_and(|dir| !dir.is_absolute())
        {
            return Err(refuse(
                "live config: a live account's env_file and token_cache_dir must be absolute",
            ));
        }
        if live.approved_by.trim().is_empty() {
            return Err(refuse("live config: a live account names no approver"));
        }
        let scale = live.opening_cash.scale();
        if live.opening_cash.raw() < 0
            || live.order_notional_cap.scale() != scale
            || live.daily_new_risk_cap.scale() != scale
            || live.order_notional_cap.raw() <= 0
            || live.daily_new_risk_cap.raw() < live.order_notional_cap.raw()
        {
            return Err(refuse(
                "live config: the opening and both caps share one scale, the caps are positive and \
                 the per-order cap is within the daily",
            ));
        }
        if [
            live.submit_wait_ms,
            live.cash_max_age_ms,
            live.cash_validity_ms,
            live.unknown_escalate_after_ms,
        ]
        .into_iter()
        .any(|ms| positive_ns(ms).is_none())
            || live.backup_stop_buffer_bp == 0
            || live.backup_stop_buffer_bp >= 10_000
        {
            return Err(refuse(
                "live config: every live period must be a positive number of milliseconds and \
                 the backup buffer inside (0, 10000) bp",
            ));
        }
    }
    Ok(declared)
}

/// Why a declared live venue was not opened: a `LIVE_*` code and a detail
/// (paths and key names at most, never a value).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveOpenRefused {
    /// The code.
    pub code: &'static str,
    /// What exactly.
    pub detail: String,
}

impl LiveOpenRefused {
    /// A refusal.
    pub fn new(code: &'static str, detail: impl Into<String>) -> LiveOpenRefused {
        LiveOpenRefused {
            code,
            detail: detail.into(),
        }
    }
}

/// What opens a declared live account's broker I/O: [`TossLiveOpener`] in a
/// build with `toss-live`, a scripted one in the goldens.
pub trait LiveBrokerOpener {
    /// The account's I/O, its env file read by the path `declared` names.
    ///
    /// # Errors
    ///
    /// Why it was not opened.
    fn open(
        &mut self,
        declared: &LiveVenueDecl,
    ) -> std::result::Result<Box<dyn TossBrokerIo + Send>, LiveOpenRefused>;
}

/// The opener of a build or a deployment that may not open a live venue:
/// every declared venue `DISABLED` with the one refusal, no env file read.
pub struct RefusingLiveOpener(pub LiveOpenRefused);

impl LiveBrokerOpener for RefusingLiveOpener {
    fn open(
        &mut self,
        _declared: &LiveVenueDecl,
    ) -> std::result::Result<Box<dyn TossBrokerIo + Send>, LiveOpenRefused> {
        Err(self.0.clone())
    }
}

/// The production opener: `toss_venue::api::TossService` over the account's
/// env file and token cache.
#[cfg(feature = "toss-live")]
#[derive(Debug, Default)]
pub struct TossLiveOpener;

#[cfg(feature = "toss-live")]
impl LiveBrokerOpener for TossLiveOpener {
    fn open(
        &mut self,
        declared: &LiveVenueDecl,
    ) -> std::result::Result<Box<dyn TossBrokerIo + Send>, LiveOpenRefused> {
        crate::execution::toss_venue::api::TossService::start(
            &declared.env_file,
            declared.token_cache_dir.clone(),
            declared.market,
        )
        .map(|service| Box::new(service) as Box<dyn TossBrokerIo + Send>)
        .map_err(|why| LiveOpenRefused::new(LIVE_ENV_INVALID, why))
    }
}

/// The opener a live execd uses: the Toss client when this build links it and
/// the deployment declares the isolated identity, otherwise a refusal that reads
/// nothing (module doc, "The live execd").
pub fn live_opener(isolated_identity: bool) -> Box<dyn LiveBrokerOpener> {
    if !TOSS_LIVE_LINKED {
        return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_CLIENT_ABSENT,
            "this stock-execd was built without the toss-live feature",
        )));
    }
    if !isolated_identity {
        return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_ISOLATION_REQUIRED,
            "a live execd holds broker credentials and needs the isolated service identity \
             (deployment.execd_has_broker_credentials = true, isolated_service_identity = true)",
        )));
    }
    #[cfg(feature = "toss-live")]
    {
        Box::new(TossLiveOpener)
    }
    #[cfg(not(feature = "toss-live"))]
    {
        Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_CLIENT_ABSENT,
            "this stock-execd was built without the toss-live feature",
        )))
    }
}

/// The venue configuration of `declared` over `fees` (its `fee_schedule`) and
/// the market's Shadow venue `lot_size`.
///
/// # Errors
///
/// A period out of range.
pub fn venue_config(
    declared: &LiveVenueDecl,
    fees: FeeSchedule,
    lot_size: i64,
) -> Result<TossLiveVenueConfig> {
    let ns =
        |ms: u64| positive_ns(ms).ok_or_else(|| refuse("live config: a period is out of range"));
    Ok(TossLiveVenueConfig {
        account_id: declared.account_id.clone(),
        market: declared.market,
        money_scale: declared.opening_cash.scale(),
        lot_size,
        declared: true,
        submit_wait: Duration::from_millis(declared.submit_wait_ms),
        cash_max_age_ns: ns(declared.cash_max_age_ms)?,
        cash_validity_ns: ns(declared.cash_validity_ms)?,
        unknown_escalate_after_ns: ns(declared.unknown_escalate_after_ms)?,
        order_notional_cap: declared.order_notional_cap,
        daily_new_risk_cap: declared.daily_new_risk_cap,
        fees,
        backup_stop_buffer_bp: declared.backup_stop_buffer_bp,
    })
}

/// What a live execd needs of the deployment for one declared account: its
/// fee schedule, its market's Shadow lot, and every instrument of its market
/// with its symbol.
pub struct LiveVenueInputs {
    /// The account's fee schedule.
    pub fees: FeeSchedule,
    /// The market's Shadow venue lot.
    pub lot_size: i64,
    /// The market's instruments and their venue symbols.
    pub symbols: Vec<(InstrumentId, VenueSymbol)>,
}

/// Opens every declared live venue (module doc, "The live execd"): each
/// account's I/O through `opener`, its venue built over `inputs`, its ON read
/// from `approval`. A venue the opener or the venue refuses is left out **with
/// its status** (`DISABLED` and the code) — never silently.
pub fn open_live_venues(
    declared: &[LiveVenueDecl],
    opener: &mut dyn LiveBrokerOpener,
    approval: &Arc<dyn LiveApprovalSource>,
    ownership_ok: bool,
    inputs: &dyn Fn(&LiveVenueDecl) -> Result<LiveVenueInputs>,
) -> (Vec<TossLiveVenue>, Vec<LiveVenueStatus>) {
    let mut venues = Vec::new();
    let mut disabled = Vec::new();
    for live in declared {
        let built = inputs(live)
            .map_err(|error| LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string()))
            .and_then(|inputs| {
                let config = venue_config(live, inputs.fees, inputs.lot_size)
                    .map_err(|error| LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string()))?;
                let io = opener.open(live)?;
                let mut venue = TossLiveVenue::new(config, io, Arc::clone(approval))
                    .map_err(|error| LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string()))?
                    .with_ownership(ownership_ok);
                for (instrument, symbol) in inputs.symbols {
                    venue.declare_symbol(&instrument, symbol).map_err(|error| {
                        LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string())
                    })?;
                }
                Ok(venue)
            });
        match built {
            Ok(venue) => venues.push(venue),
            Err(why) => disabled.push(LiveVenueStatus::disabled(
                &live.account_id,
                why.code,
                &why.detail,
            )),
        }
    }
    (venues, disabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl() -> LiveVenueDecl {
        LiveVenueDecl {
            account_id: "KR-LIVE-1".to_string(),
            venue: "TOSS".to_string(),
            market: MarketId::Kr,
            currency: "KRW".to_string(),
            env_file: PathBuf::from(if cfg!(windows) {
                "C:/stock/env/toss-live.env"
            } else {
                "/stock/env/toss-live.env"
            }),
            token_cache_dir: None,
            fee_schedule: "KR-CASH-2026-01".to_string(),
            opening_cash: Money::new(10_000_000, 0).unwrap(),
            order_notional_cap: Money::new(2_000_000, 0).unwrap(),
            daily_new_risk_cap: Money::new(6_000_000, 0).unwrap(),
            approved_by: "owner".to_string(),
            submit_wait_ms: 5_000,
            cash_max_age_ms: 30_000,
            cash_validity_ms: 60_000,
            unknown_escalate_after_ms: 600_000,
            backup_stop_buffer_bp: 300,
        }
    }

    fn check(live: LiveVenueDecl) -> Result<Vec<LiveVenueDecl>> {
        let taken: BTreeSet<String> = ["KR-SHADOW-1".to_string(), "KR-PAPER-1".to_string()].into();
        let markets: BTreeSet<&str> = ["KR"].into();
        validated_live(vec![live], &taken, &markets)
    }

    #[test]
    fn a_complete_live_declaration_validates() {
        assert!(check(decl()).is_ok());
    }

    #[test]
    fn each_live_rule_refuses() {
        let cases: Vec<(&str, LiveVenueDecl)> = vec![
            (
                "a Shadow account's label",
                LiveVenueDecl {
                    account_id: "KR-SHADOW-1".into(),
                    ..decl()
                },
            ),
            (
                "a paper account's label",
                LiveVenueDecl {
                    account_id: "KR-PAPER-1".into(),
                    ..decl()
                },
            ),
            (
                "a padded label",
                LiveVenueDecl {
                    account_id: " KR-LIVE-1".into(),
                    ..decl()
                },
            ),
            (
                "another venue",
                LiveVenueDecl {
                    venue: "KIS_PAPER".into(),
                    ..decl()
                },
            ),
            (
                "another market's currency",
                LiveVenueDecl {
                    currency: "USD".into(),
                    ..decl()
                },
            ),
            (
                "a market without a Shadow venue",
                LiveVenueDecl {
                    market: MarketId::Us,
                    currency: "USD".into(),
                    ..decl()
                },
            ),
            (
                "a relative env file",
                LiveVenueDecl {
                    env_file: PathBuf::from("env/toss-live.env"),
                    ..decl()
                },
            ),
            (
                "no approver",
                LiveVenueDecl {
                    approved_by: "  ".into(),
                    ..decl()
                },
            ),
            (
                "a per-order cap over the daily",
                LiveVenueDecl {
                    order_notional_cap: Money::new(7_000_000, 0).unwrap(),
                    ..decl()
                },
            ),
            (
                "a cap at another scale",
                LiveVenueDecl {
                    daily_new_risk_cap: Money::new(600_000_000, 2).unwrap(),
                    ..decl()
                },
            ),
            (
                "a zero period",
                LiveVenueDecl {
                    submit_wait_ms: 0,
                    ..decl()
                },
            ),
            (
                "a 100 % buffer",
                LiveVenueDecl {
                    backup_stop_buffer_bp: 10_000,
                    ..decl()
                },
            ),
        ];
        for (why, live) in cases {
            assert!(check(live).is_err(), "must be refused: {why}");
        }
        // One label twice.
        let taken = BTreeSet::new();
        let markets: BTreeSet<&str> = ["KR"].into();
        assert!(validated_live(vec![decl(), decl()], &taken, &markets).is_err());
    }

    /// Every key is required: the token cache's explicit `null` included.
    #[test]
    fn an_omitted_key_is_refused() {
        let mut value = serde_json::to_value(decl()).unwrap();
        value.as_object_mut().unwrap().remove("token_cache_dir");
        assert!(serde_json::from_value::<LiveVenueDecl>(value).is_err());
        let mut value = serde_json::to_value(decl()).unwrap();
        value["surprise"] = serde_json::json!(1);
        assert!(serde_json::from_value::<LiveVenueDecl>(value).is_err());
    }

    /// A build without the client, or a deployment without the isolated
    /// identity, opens nothing and reads no env file.
    #[test]
    fn the_live_opener_refuses_without_client_or_isolation() {
        let mut opener = live_opener(false);
        let refused = match opener.open(&decl()) {
            Err(why) => why,
            Ok(_) => panic!("a live venue must not open without the isolated identity"),
        };
        assert!(
            [LIVE_CLIENT_ABSENT, LIVE_ISOLATION_REQUIRED].contains(&refused.code),
            "{refused:?}"
        );
        if !TOSS_LIVE_LINKED {
            let mut opener = live_opener(true);
            assert!(matches!(opener.open(&decl()), Err(why) if why.code == LIVE_CLIENT_ABSENT));
        }
    }

    #[test]
    fn the_role_spellings() {
        assert_eq!(ExecdRole::parse("live"), Some(ExecdRole::Live));
        assert_eq!(ExecdRole::parse("SHADOW"), Some(ExecdRole::Shadow));
        assert_eq!(ExecdRole::parse("paper"), None);
        assert_eq!(ExecdRole::default(), ExecdRole::Shadow);
        assert_eq!(ExecdRole::Live.code(), "LIVE");
    }
}
