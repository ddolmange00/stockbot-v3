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
//! opening_cash = { raw = 0, scale = 0 }
//! order_notional_cap_ppm = 300000                  # 30 % of the broker evaluation per order
//! daily_new_risk_cap_ppm = 1000000                 # 100 % of it per KST trade date
//! approved_by = "정민"
//! submit_wait_ms = 5000
//! cash_max_age_ms = 30000
//! cash_validity_ms = 60000
//! unknown_escalate_after_ms = 600000
//! backup_stop_buffer_bp = 300
//! ```
//!
//! Every key is required (`token_cache_dir` takes an explicit `null`), an
//! unknown key is refused. Each cap is stated in one of two forms
//! (`execution::live_caps`, "The caps' two forms"): an amount
//! (`order_notional_cap`, `daily_new_risk_cap`) or a share of the account's
//! broker evaluation in ppm (`order_notional_cap_ppm`, `daily_new_risk_cap_ppm`
//! — 정민님 2026-10-25: 30 % and 100 %), both caps in the same form. Validated
//! from the document alone, nothing read: the label its own (no Shadow or paper
//! account's, none twice), the venue `TOSS`, the currency the market's
//! (`KR`/`KRW`, `US`/`USD`), a market with a Shadow venue (its tape prices the
//! live preflight), every path absolute, an approver named, the opening and an
//! amount cap at one money scale — the market's price scale, KR 0 · US 4
//! ([`LIVE_MONEY_SCALE_MISMATCH`]) — a share in (0, 100 %], the per-order cap
//! within the daily, every period positive and the buffer inside (0, 100 %).
//! `same_principal` is no operator key: deploy writes it into the shadow
//! config from `[deployment] live_same_principal` (`safety::LiveSamePrincipal`),
//! so the declaration an ON is bound to carries the release.
//! Two accounts may name one env file: one Toss 종합매매 account trades KR and
//! US, and its one client id shares one token through the cache file — so
//! accounts naming one env file must each name a `token_cache_dir`, the same
//! one (safety audit MED: two caches, or none, would have each issue its own
//! token and Toss keeps one per client id). Env paths alone cannot say which
//! accounts share a client id — a live env file is a private copy — so
//! (re-audit 3) whenever a broker view is declared every account names the
//! directory the broker view is started with (`deploy`, which renders its
//! `--token-cache-dir`), and at venue open the live execd compares the
//! credentials' own fingerprints: two accounts of one client id in two
//! directories, or none, are refused ([`LIVE_TOKEN_CACHE_SPLIT`]), and a
//! directory another principal than the live execd's, the runtime's,
//! `SYSTEM` and `Administrators` may write is not used
//! ([`LIVE_TOKEN_CACHE_EXPOSED`]).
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
//! exemption covers paper keys alone and never these) — or 정민님's recorded
//! same-principal release (`safety::LiveSamePrincipal`, 2026-10-25), under which
//! it runs as the runtime's own user: still its own process, still no paper key,
//! and each account still OFF until its `LIVE_ENABLE`. The release is stamped on
//! every live declaration (`same_principal`), so an ON given before it, or after
//! it was withdrawn, reads OFF ([`LIVE_APPROVAL_DECLARATION_CHANGED`]); a
//! declaration whose stamp is not the manifest's opens nothing
//! ([`LIVE_SAME_PRINCIPAL_UNBOUND`]).
//!
//! Declared is not held (safety audit HIGH-1): the live execd opens no venue
//! unless the OS says it runs as its own declared principal (`--execd-sid`,
//! rendered from `identities.live_execd_sid`, and the same SID pinned in
//! `host_deployment.json` `live_identity` with the runtime's — re-audit 1c;
//! [`live_identity`], else every venue `DISABLED` [`LIVE_IDENTITY_MISMATCH`]),
//! opens none while a principal outside `SYSTEM`, `Administrators`,
//! `TrustedInstaller` and the pinned runtime principal may write an input that
//! decides what it does — its image, `stockctl.toml`, the shadow config, the
//! manifest, `human.sqlite`, `runtime.sqlite`, or their directories
//! ([`live_inputs_unwritable`], [`LIVE_INPUT_WRITABLE`], re-audit 1b) — and
//! reads an env file only when no principal but its own, `SYSTEM` and
//! `Administrators` may read or write it or re-grant itself access
//! ([`LIVE_ENV_EXPOSED`]). Its pipe admits the runtime's principal alone, and
//! the runtime's end admits the live execd's alone (`local.rs`). An account's
//! ON is bound to the credential it was first used under — its client-id
//! fingerprint, per `LIVE_ENABLE` command, in this execd's own state
//! directory — and reads OFF under another ([`LIVE_CREDENTIAL_CHANGED`],
//! `live_approval::CredentialBoundApproval`, re-audit 6c): the declaration
//! digest covers the env file's path, never its content.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use stock_domain::instrument::{InstrumentId, VenueSymbol};
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_execution::{BrokerVenue, FeeSchedule};

use crate::execution::live_approval::LiveApprovalSource;
use crate::execution::live_caps::CapRule;
use crate::execution::toss_venue::{
    HeldLot, LiveLotProtection, held_lots_from_rows, live_protection_from_rows,
};
use crate::execution::toss_venue::{
    LiveVenueStatus, TossBrokerIo, TossLiveVenue, TossLiveVenueConfig,
};
use crate::service::{HostError, Result, Time};

/// A declared live venue's code when this execd was built without the
/// `toss-live` feature (no Toss client linked): not opened, no env file read.
pub const LIVE_CLIENT_ABSENT: &str = "LIVE_CLIENT_ABSENT";
/// A declared live venue's code when the deployment declares neither the
/// isolated service identity a credential-holding execd needs nor 정민님's
/// same-principal release (`safety::LiveSamePrincipal`).
pub const LIVE_ISOLATION_REQUIRED: &str = "LIVE_ISOLATION_REQUIRED";
/// The shadow config's live declarations do not carry the same-principal
/// release `host_deployment.json` records (one stamped and the manifest
/// without it, or the other way round, or another approver or date): an ON
/// could be bound to a declaration the deployment does not run — no venue
/// opened, no env file read.
pub const LIVE_SAME_PRINCIPAL_UNBOUND: &str = "LIVE_SAME_PRINCIPAL_UNBOUND";
/// The account's env file was refused (missing, a key absent or foreign).
pub const LIVE_ENV_INVALID: &str = "LIVE_ENV_INVALID";
/// The venue refused its configuration.
pub const LIVE_VENUE_REFUSED: &str = "LIVE_VENUE_REFUSED";
/// The live execd does not run as its declared own principal (`--execd-sid`),
/// or that cannot be read: no venue opened, no env file read (HIGH-1).
pub const LIVE_IDENTITY_MISMATCH: &str = "LIVE_IDENTITY_MISMATCH";
/// The account's env file may be read or written (or its access re-granted)
/// by a principal other than the live execd's, `SYSTEM` and `Administrators`,
/// or its security cannot be read: not read (HIGH-1; writes since re-audit 1b).
pub const LIVE_ENV_EXPOSED: &str = "LIVE_ENV_EXPOSED";
/// An input that decides what the live execd does — its own image and the
/// image's directory, the `stockctl.toml` its task names, the shadow config,
/// the deployment manifest, the runtime's `human.sqlite` and `runtime.sqlite`,
/// the cold-boot inventory stockctl hands down (`supervisor::handoff`) and
/// their directory — may be written (data, append, `WRITE_DAC`,
/// `WRITE_OWNER`, `DELETE`, generic write or all; on a directory also add-file,
/// add-subdirectory, delete-child) or is owned by a principal outside
/// [`LIVE_INPUT_TRUSTED_SIDS`] and the runtime principal `host_deployment.json`
/// pins, or its security cannot be read: no venue opened, no env file read
/// (re-audit 1b). The detail names the path and the principal.
pub const LIVE_INPUT_WRITABLE: &str = "LIVE_INPUT_WRITABLE";
/// An account's ON was given for another `[[live]]` declaration than the one
/// this execd runs (`LiveVenueDecl::declaration_sha256`): it reads OFF until a
/// new `LIVE_ENABLE` names this one (safety audit MED).
pub const LIVE_APPROVAL_DECLARATION_CHANGED: &str = "LIVE_APPROVAL_DECLARATION_CHANGED";
/// An account's ON was first used under another Toss credential than the one
/// this execd opened (its client-id fingerprint, bound per `LIVE_ENABLE`
/// command — `live_approval::CredentialBoundApproval`, re-audit 6c): it reads
/// OFF until the owner turns the account OFF and ON again.
pub const LIVE_CREDENTIAL_CHANGED: &str = "LIVE_CREDENTIAL_CHANGED";
/// An account's ON has no credential binding in the live execd's own state
/// directory — the bindings file is gone, or holds no entry for that ON — and
/// was given before this execd opened the account's credential, so it may have
/// been used under another (`live_approval::CredentialBoundApproval`, safety
/// audit 3 LOW-2): it reads OFF until the owner turns the account OFF and ON
/// again (a new command, bound afresh). Never bound silently.
pub const LIVE_CREDENTIAL_BINDING_LOST: &str = "LIVE_CREDENTIAL_BINDING_LOST";
/// The token cache directory of a live account may be written by a principal
/// other than the live execd's, the runtime's (which runs the broker view),
/// `SYSTEM` and `Administrators`, or its security cannot be read: whoever may
/// write it may plant the token every process of the client id takes — not
/// opened (re-audit 3).
pub const LIVE_TOKEN_CACHE_EXPOSED: &str = "LIVE_TOKEN_CACHE_EXPOSED";
/// Two live accounts hold one Toss client id (their credentials' fingerprint,
/// not their env paths) but name different token cache directories, or none:
/// each would revoke the other's token — the later one not opened (re-audit 3).
pub const LIVE_TOKEN_CACHE_SPLIT: &str = "LIVE_TOKEN_CACHE_SPLIT";
/// A live account's money is stated at another scale than its market's price scale
/// (`MarketId::price_scale`: KR 0, US 4): the config is refused when it is read, naming the
/// account, the scale expected and the one given. A ledger at another scale would hold every
/// plan of the account (the planner's, an add's limit, execd's reservation all at the price
/// scale) only after the deploy, at its first entry.
pub const LIVE_MONEY_SCALE_MISMATCH: &str = "LIVE_MONEY_SCALE_MISMATCH";
/// The well-known principals that may read a live env file beside the live
/// execd's own: `SYSTEM`, `BUILTIN\Administrators`.
pub const LIVE_ENV_TRUSTED_SIDS: [&str; 2] = ["S-1-5-18", "S-1-5-32-544"];
/// The well-known principals that may write the live execd's inputs beside
/// the pinned runtime principal (re-audit 1b): `SYSTEM`,
/// `BUILTIN\Administrators`, `NT SERVICE\TrustedInstaller`.
pub const LIVE_INPUT_TRUSTED_SIDS: [&str; 3] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];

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
    /// The largest new-risk order (notional), at the opening's scale — the
    /// amount form ([`LiveVenueDecl::cap_rules`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_notional_cap: Option<Money>,
    /// The most new-risk notional per KST trade date, at the opening's scale —
    /// the amount form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_new_risk_cap: Option<Money>,
    /// The largest new-risk order as a share of the broker evaluation, ppm —
    /// the share form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_notional_cap_ppm: Option<u32>,
    /// The most new risk per KST trade date as a share of the broker
    /// evaluation, ppm — the share form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_new_risk_cap_ppm: Option<u32>,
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
    /// 정민님's same-principal release as deploy stamped it from `[deployment]
    /// live_same_principal` (module doc, "The live execd"); absent otherwise,
    /// and then the declaration serializes — and digests — as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_principal: Option<crate::safety::LiveSamePrincipal>,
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

/// Whether `cap` (KRW, at its scale) is below Toss's per-order maximum
/// (`toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW`, finding 7).
fn under_toss_max(cap: Money) -> bool {
    let max = i128::from(crate::execution::toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW);
    10_i128
        .checked_pow(u32::from(cap.scale()))
        .and_then(|factor| factor.checked_mul(max))
        .is_some_and(|limit| i128::from(cap.raw()) < limit)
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
        // One env file = one client id = one token: shared through one cache.
        if declared.iter().any(|other| {
            other.account_id != live.account_id
                && other.env_file == live.env_file
                && (live.token_cache_dir.is_none() || other.token_cache_dir != live.token_cache_dir)
        }) {
            return Err(refuse(
                "live config: accounts naming one env_file share its client id: each must name \
                 a token_cache_dir, the same one",
            ));
        }
        let Some((per_order, daily)) = live.cap_rules() else {
            return Err(refuse(
                "live config: each live account states both caps in one form - \
                 order_notional_cap and daily_new_risk_cap, or order_notional_cap_ppm and \
                 daily_new_risk_cap_ppm",
            ));
        };
        let scale = live.opening_cash.scale();
        // The account's money at its market's price scale (KR 0, US 4): every plan of the
        // account is priced there, so a ledger at another scale is refused here, not at the
        // first entry after a deploy.
        let expected = live.market.price_scale();
        if scale != expected {
            return Err(HostError::Domain(
                stock_domain::error::DomainError::InvalidField {
                    field: format!("live.{}.opening_cash.scale", live.account_id),
                    reason: format!(
                        "{LIVE_MONEY_SCALE_MISMATCH}: live account {} ({}) states its money at \
                         scale {scale}; the {} price scale is {expected} - opening_cash, \
                         order_notional_cap and daily_new_risk_cap must be stated at scale \
                         {expected}",
                        live.account_id,
                        live.market.code(),
                        live.market.code()
                    ),
                },
            ));
        }
        let within = match (per_order, daily) {
            (CapRule::Fixed(order), CapRule::Fixed(day)) => {
                order.scale() == scale
                    && day.scale() == scale
                    && order.raw() > 0
                    && day.raw() >= order.raw()
            }
            (CapRule::Ratio(order), CapRule::Ratio(day)) => {
                per_order.valid() && daily.valid() && order <= day
            }
            _ => false,
        };
        if live.opening_cash.raw() < 0 || !within {
            return Err(refuse(
                "live config: the opening and an amount cap share one scale, an amount is \
                 positive, a share is inside (0, 100 %] and the per-order cap is within the daily",
            ));
        }
        // Finding 7: Toss refuses an order of ₩30억 or more whatever its
        // confirmHighValueOrder (max-order-amount-exceeded); a KR per-order cap
        // at or over it would let new risk the broker refuses pass the venue. A
        // share is bounded below it where it is computed (`live_caps::cap_raw`).
        if let CapRule::Fixed(order) = per_order
            && live.market == MarketId::Kr
            && !under_toss_max(order)
        {
            return Err(refuse(
                "live config: a KR account's order_notional_cap must stay below Toss's per-order \
                 maximum of ₩30억 (max-order-amount-exceeded)",
            ));
        }
        if live
            .same_principal
            .as_ref()
            .is_some_and(|release| !release.is_stated())
        {
            return Err(refuse(
                "live config: a live account's same_principal release names no approver or date",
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

    /// The ON source the venue `declared` (just opened) reads: `approval` as it
    /// is, unless the opener binds an account's ON to the credential it opened
    /// it with ([`TossLiveOpener`], re-audit 6c).
    ///
    /// # Errors
    ///
    /// Why the venue may not open.
    fn approval_for(
        &mut self,
        declared: &LiveVenueDecl,
        approval: &Arc<dyn LiveApprovalSource>,
    ) -> std::result::Result<Arc<dyn LiveApprovalSource>, LiveOpenRefused> {
        let _ = declared;
        Ok(Arc::clone(approval))
    }

    /// The group of live accounts that are one Toss account to their caps (M3, F25): the
    /// client-id fingerprint of the credential `declared` (just opened) was opened with — the
    /// key [`token_cache_split`] holds accounts of one credential to — so they share one
    /// evaluation base and one daily new-risk tally. `None`: the opener states none, and the
    /// account stands alone.
    fn credential_group(&self, declared: &LiveVenueDecl) -> Option<String> {
        let _ = declared;
        None
    }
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

impl LiveVenueDecl {
    /// The lowercase hex sha256 an account's ON is bound to (safety audit
    /// MED): the whole declaration as the operator file states it and
    /// `shadow_config.v1` carries it — account, venue, market, currency, env
    /// file, token cache, fee schedule, opening cash, both caps in their form,
    /// approver, every period, the buffer and the same-principal release when
    /// stamped — under a domain tag. The `LIVE_ENABLE`
    /// writer records it in `live_account_approvals.declaration_sha256`; an ON
    /// row naming another reads OFF ([`LIVE_APPROVAL_DECLARATION_CHANGED`]).
    /// `None` when the declaration does not serialize (a non-UTF-8 path): no
    /// ON can match it.
    pub fn declaration_sha256(&self) -> Option<String> {
        use sha2::{Digest, Sha256};
        let body = serde_json::to_vec(self).ok()?;
        let mut hasher = Sha256::new();
        hasher.update(b"stockbot.live_declaration.v1\n");
        hasher.update(&body);
        Some(hex::encode(hasher.finalize()))
    }

    /// The two caps (per order, per KST trade date) as declared — both amounts
    /// or both shares; `None` when a cap is missing, stated twice, or the two
    /// are in different forms ([`validated_live`] refuses it).
    pub fn cap_rules(&self) -> Option<(CapRule, CapRule)> {
        match (
            self.order_notional_cap,
            self.daily_new_risk_cap,
            self.order_notional_cap_ppm,
            self.daily_new_risk_cap_ppm,
        ) {
            (Some(order), Some(day), None, None) => {
                Some((CapRule::Fixed(order), CapRule::Fixed(day)))
            }
            (None, None, Some(order), Some(day)) => {
                Some((CapRule::Ratio(order), CapRule::Ratio(day)))
            }
            _ => None,
        }
    }
}

/// What the production opener holds beside the live execd's own principal.
#[derive(Clone, Debug, Default)]
pub struct LiveOpenerContext {
    /// The runtime's principal (`host_deployment.json` `live_identity`): the
    /// broker view runs as it and shares the live accounts' token cache
    /// directory, so it may write that directory (re-audit 3).
    pub runtime_sid: Option<String>,
    /// The live execd's own state directory: each account's ON is bound to
    /// the credential it was first used under there (re-audit 6c).
    pub state_dir: Option<PathBuf>,
}

/// The production opener: `toss_venue::api::TossService` over the account's
/// env file and token cache, the env file read only when it is the live
/// execd's alone ([`env_file_private`]), the token cache directory used only
/// when no principal but the live execd's, the runtime's (the broker view's),
/// `SYSTEM` and `Administrators` may write it ([`LIVE_TOKEN_CACHE_EXPOSED`]),
/// and two accounts of one client id only through one directory
/// ([`LIVE_TOKEN_CACHE_SPLIT`]) — re-audit 3.
#[cfg(feature = "toss-live")]
#[derive(Debug)]
pub struct TossLiveOpener {
    /// The principal this process runs as, checked ([`live_identity`]).
    live_sid: String,
    /// The rest of what it holds.
    context: LiveOpenerContext,
    /// Each opened account's client-id fingerprint (the non-secret `fp16` its
    /// token cache file is named by) and token cache directory.
    opened: BTreeMap<String, (String, Option<PathBuf>)>,
}

#[cfg(feature = "toss-live")]
impl LiveBrokerOpener for TossLiveOpener {
    fn open(
        &mut self,
        declared: &LiveVenueDecl,
    ) -> std::result::Result<Box<dyn TossBrokerIo + Send>, LiveOpenRefused> {
        // A missing file is the client's to name (LIVE_ENV_INVALID); one that
        // exists is read only when it is private to this principal.
        if declared.env_file.exists() {
            env_file_private(&declared.env_file, &self.live_sid)
                .map_err(|why| LiveOpenRefused::new(LIVE_ENV_EXPOSED, why))?;
        }
        // Re-audit 3: whoever may write the token cache directory may plant
        // the token every process of the client id takes.
        if let Some(dir) = &declared.token_cache_dir {
            let mut writers = vec![self.live_sid.as_str()];
            writers.extend(LIVE_ENV_TRUSTED_SIDS);
            writers.extend(self.context.runtime_sid.as_deref());
            directory_unwritable(dir, &writers)
                .map_err(|why| LiveOpenRefused::new(LIVE_TOKEN_CACHE_EXPOSED, why))?;
        }
        // Re-audit 3: Toss keeps one token per client id and an issuance
        // revokes the last, so accounts of one client id share one directory —
        // judged by the credential itself, before this account's client could
        // issue (the env paths of two private copies say nothing).
        let fingerprint =
            crate::execution::toss_venue::api::client_fingerprint_of(&declared.env_file)
                .map_err(|why| LiveOpenRefused::new(LIVE_ENV_INVALID, why))?;
        token_cache_split(&self.opened, declared, &fingerprint)?;
        let service = crate::execution::toss_venue::api::TossService::start(
            &declared.env_file,
            declared.token_cache_dir.clone(),
            declared.market,
        )
        .map_err(|why| LiveOpenRefused::new(LIVE_ENV_INVALID, why))?;
        self.opened.insert(
            declared.account_id.clone(),
            (fingerprint, declared.token_cache_dir.clone()),
        );
        Ok(Box::new(service))
    }

    /// Re-audit 6c: the account's ON bound to the credential just opened (its
    /// client-id fingerprint), in the live execd's own state directory.
    fn approval_for(
        &mut self,
        declared: &LiveVenueDecl,
        approval: &Arc<dyn LiveApprovalSource>,
    ) -> std::result::Result<Arc<dyn LiveApprovalSource>, LiveOpenRefused> {
        let Some((fingerprint, _)) = self.opened.get(&declared.account_id) else {
            return Err(LiveOpenRefused::new(
                LIVE_VENUE_REFUSED,
                "the account's credential was not opened by this opener",
            ));
        };
        let Some(state_dir) = self.context.state_dir.as_deref() else {
            return Err(LiveOpenRefused::new(
                LIVE_VENUE_REFUSED,
                "no state directory to bind the account's ON to its credential in",
            ));
        };
        let bound = crate::execution::live_approval::CredentialBoundApproval::new(
            Arc::clone(approval),
            state_dir,
            fingerprint.clone(),
        );
        Ok(Arc::new(bound))
    }

    fn credential_group(&self, declared: &LiveVenueDecl) -> Option<String> {
        self.opened
            .get(&declared.account_id)
            .map(|(fingerprint, _)| fingerprint.clone())
    }
}

/// Whether `declared`, whose credentials' client-id fingerprint is
/// `fingerprint`, may open beside the accounts already `opened` (account →
/// fingerprint, token cache directory): one client id shares one token, so
/// accounts of one fingerprint must name one directory — not none (re-audit 3).
///
/// # Errors
///
/// [`LIVE_TOKEN_CACHE_SPLIT`], naming both accounts and both directories.
pub fn token_cache_split(
    opened: &BTreeMap<String, (String, Option<PathBuf>)>,
    declared: &LiveVenueDecl,
    fingerprint: &str,
) -> std::result::Result<(), LiveOpenRefused> {
    let named = |dir: Option<&PathBuf>| {
        dir.map_or_else(|| "none".to_string(), |dir| dir.display().to_string())
    };
    for (account, (other, dir)) in opened {
        if other == fingerprint
            && (declared.token_cache_dir.is_none() || *dir != declared.token_cache_dir)
        {
            return Err(LiveOpenRefused::new(
                LIVE_TOKEN_CACHE_SPLIT,
                format!(
                    "{} and {account} hold one Toss client id but name the token caches {} and \
                     {}: each would revoke the other's token - name one directory",
                    declared.account_id,
                    named(declared.token_cache_dir.as_ref()),
                    named(dir.as_ref()),
                ),
            ));
        }
    }
    Ok(())
}

/// The opener a live execd uses: the Toss client when this build links it,
/// the deployment permits a live credential (`credentials_permitted`: the
/// isolated identity, or 정민님's same-principal release —
/// `cutover::Deployment::permits_live_credentials`), this process holds its
/// pinned principal (`identity`, [`live_identity`]) and no principal outside
/// the allowlist may write its inputs (`inputs`, [`live_inputs_unwritable`],
/// re-audit 1b), otherwise a refusal that reads nothing (module doc, "The live
/// execd"). `context` is what the Toss opener holds beside
/// ([`LiveOpenerContext`]).
pub fn live_opener(
    credentials_permitted: bool,
    release: std::result::Result<(), String>,
    identity: std::result::Result<String, String>,
    inputs: std::result::Result<(), String>,
    context: LiveOpenerContext,
) -> Box<dyn LiveBrokerOpener> {
    if !TOSS_LIVE_LINKED {
        return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_CLIENT_ABSENT,
            "this stock-execd was built without the toss-live feature",
        )));
    }
    if !credentials_permitted {
        return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_ISOLATION_REQUIRED,
            "a live execd holds broker credentials and needs the isolated service identity \
             (deployment.execd_has_broker_credentials = true, isolated_service_identity = true) \
             or 정민님's recorded same-principal release (deployment.live_same_principal)",
        )));
    }
    if let Err(why) = release {
        return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_SAME_PRINCIPAL_UNBOUND,
            why,
        )));
    }
    let live_sid = match identity {
        Ok(sid) => sid,
        Err(why) => {
            return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
                LIVE_IDENTITY_MISMATCH,
                why,
            )));
        }
    };
    if let Err(why) = inputs {
        return Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_INPUT_WRITABLE,
            why,
        )));
    }
    #[cfg(feature = "toss-live")]
    {
        Box::new(TossLiveOpener {
            live_sid,
            context,
            opened: BTreeMap::new(),
        })
    }
    #[cfg(not(feature = "toss-live"))]
    {
        let _ = (live_sid, context);
        Box::new(RefusingLiveOpener(LiveOpenRefused::new(
            LIVE_CLIENT_ABSENT,
            "this stock-execd was built without the toss-live feature",
        )))
    }
}

/// Whether every live declaration carries the same-principal release the
/// deployment records (`release`, `host_deployment.json`) — the same approver
/// and date, or none where it records none ([`LIVE_SAME_PRINCIPAL_UNBOUND`]).
/// The release is in each declaration's digest, so an ON given under one
/// shape never reads ON under the other; this refuses the shape apart from the
/// manifest before anything opens. Why not, naming the account.
///
/// # Errors
///
/// The first declaration whose stamp is not the manifest's.
pub fn same_principal_bound(
    release: Option<&crate::safety::LiveSamePrincipal>,
    declared: &[LiveVenueDecl],
) -> std::result::Result<(), String> {
    for decl in declared {
        if decl.same_principal.as_ref() != release {
            return Err(format!(
                "live account {}: its declaration's same-principal release ({}) is not the one \
                 host_deployment.json records ({}) — redeploy so both come from one deploy.toml",
                decl.account_id,
                release_text(decl.same_principal.as_ref()),
                release_text(release),
            ));
        }
    }
    Ok(())
}

fn release_text(release: Option<&crate::safety::LiveSamePrincipal>) -> String {
    release.map_or_else(
        || "none".to_string(),
        |release| format!("{} {}", release.approved_by, release.decided_on),
    )
}

/// The two principals a live execd's command line names: its own
/// (`--execd-sid`) and the runtime's (`--runtime-sid`, its pipe's one peer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeclaredLiveIdentity<'a> {
    /// `--execd-sid`.
    pub execd_sid: &'a str,
    /// `--runtime-sid`.
    pub runtime_sid: &'a str,
}

/// The principal this process runs as, when it is the live execd's declared
/// own (`declared`, the command line) **and** the one `host_deployment.json`
/// pins (`pinned`, re-audit 1c) — OS evidence, the process token, never a
/// claim (HIGH-1). The command line's runtime principal (its pipe's one peer)
/// must be the pinned one too: a command line edited to name another
/// principal is refused before anything opens. Why not, otherwise.
///
/// # Errors
///
/// No principal declared or pinned, the command line and the pin apart, the
/// token unreadable, another principal, or a platform without one.
pub fn live_identity(
    declared: Option<DeclaredLiveIdentity<'_>>,
    pinned: Option<&crate::cutover::LiveIdentityPin>,
) -> std::result::Result<String, String> {
    let declared = declared.ok_or_else(|| {
        "the live execd's own principal is not declared (--pipe, --runtime-sid, --execd-sid)"
            .to_string()
    })?;
    let pinned = pinned.ok_or_else(|| {
        "host_deployment.json pins no live_identity: the live execd's principal is held to the \
         deployment's pin, and a deployment without one runs no live venue (deploy init writes it \
         while [[live]] is declared)"
            .to_string()
    })?;
    if declared.execd_sid != pinned.live_execd_sid {
        return Err(format!(
            "--execd-sid ({}) is not the live_execd_sid host_deployment.json pins ({})",
            declared.execd_sid, pinned.live_execd_sid
        ));
    }
    if declared.runtime_sid != pinned.runtime_sid {
        return Err(format!(
            "--runtime-sid ({}) is not the runtime_sid host_deployment.json pins ({}): the live \
             pipe would admit another principal",
            declared.runtime_sid, pinned.runtime_sid
        ));
    }
    #[cfg(windows)]
    {
        let running = stock_ipc::windows::process_user_sid(None)
            .map_err(|error| format!("this process's principal cannot be read: {error}"))?;
        if running == pinned.live_execd_sid {
            Ok(running)
        } else {
            Err(format!(
                "this process runs as {running}, not as the live execd's pinned principal \
                 ({}): the isolated identity is declared, not held - start it as that account",
                pinned.live_execd_sid
            ))
        }
    }
    #[cfg(not(windows))]
    {
        Err("the live execd's principal is verified on Windows only".to_string())
    }
}

/// Whether the env file at `path` is private to `live_sid` (HIGH-1): its
/// owner and every principal an allow entry lets read its data, write it or
/// re-grant access (`WRITE_DAC`, `WRITE_OWNER`, generic all) is `live_sid` or
/// one of [`LIVE_ENV_TRUSTED_SIDS`]; a NULL DACL, an allow entry of a type this
/// does not read, or a descriptor that cannot be read is refused. Inherit-only
/// and deny entries are passed over (they grant nothing on the file). Writes
/// count since re-audit 1b: a principal that may write the file may swap the
/// credential under an account's ON.
///
/// # Errors
///
/// Why not, naming the principal.
pub fn env_file_private(path: &Path, live_sid: &str) -> std::result::Result<(), String> {
    #[cfg(windows)]
    {
        let allowed = |sid: &str| sid == live_sid || LIVE_ENV_TRUSTED_SIDS.contains(&sid);
        acl::judge(
            path,
            acl::Judged::File {
                mask: acl::READ_OR_REGRANT | acl::WRITE_FILE,
                optional: false,
            },
            &allowed,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (path, live_sid);
        Err("an env file's readers are verified on Windows only".to_string())
    }
}

/// One input the live execd judges before it opens a venue (re-audit 1b).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LiveInput {
    /// The path.
    pub path: PathBuf,
    /// A directory: a principal that may add or delete in it may replace a
    /// file of it, so its own entries and the ones its files inherit count.
    pub directory: bool,
    /// A file that may not exist yet (a database before its first write, its
    /// write-ahead log): absent, it is judged by its directory, an input too.
    pub optional: bool,
}

/// The inputs of a live execd (re-audit 1b): its own image and the image's
/// directory; the `stockctl.toml` its task names (`stockctl`, an adopted live
/// execd's) and its directory; the shadow config, the deployment manifest and
/// their directories; the runtime's state directory (`shared_state`) and its
/// `human.sqlite` (the ON ledger) and `runtime.sqlite` (kills, lots), each with
/// its `-wal` and `-shm`; and, adopted, the cold-boot inventory stockctl hands
/// down there (`supervisor::handoff`). Each path once.
pub fn live_inputs(
    image: &Path,
    stockctl: Option<&Path>,
    shadow_config: &Path,
    deployment: &Path,
    shared_state: &Path,
) -> Vec<LiveInput> {
    execd_inputs(
        image,
        stockctl,
        shadow_config,
        deployment,
        shared_state,
        &[
            crate::execution::live_approval::HUMAN_DB,
            crate::packages::RUNTIME_DATABASE,
        ],
    )
}

/// The inputs of an isolated paper execd (owner decision 7,
/// `shadow_config::PAPER_INPUT_WRITABLE`), judged by the live execd's rule
/// ([`live_inputs_unwritable`]): [`live_inputs`]' list with the one runtime
/// database it reads — `runtime.sqlite` (the kill rows), with its `-wal` and
/// `-shm` — and no `human.sqlite` (the live ON ledger, which it never reads).
pub fn paper_inputs(
    image: &Path,
    stockctl: Option<&Path>,
    shadow_config: &Path,
    deployment: &Path,
    shared_state: &Path,
) -> Vec<LiveInput> {
    execd_inputs(
        image,
        stockctl,
        shadow_config,
        deployment,
        shared_state,
        &[crate::packages::RUNTIME_DATABASE],
    )
}

/// An execd's inputs: `image`, `stockctl`, `shadow_config` and `deployment`
/// with their directories, each of `databases` in `shared_state` with its
/// `-wal` and `-shm` (optional: a database before its first write), and
/// `shared_state` itself. An adopted execd (`stockctl` named) also takes its
/// cold-boot inventory from `shared_state` (`supervisor::handoff`): that file
/// decides whether it comes up, and it must exist — its cutover read it — so it
/// is not optional. Each path once.
fn execd_inputs(
    image: &Path,
    stockctl: Option<&Path>,
    shadow_config: &Path,
    deployment: &Path,
    shared_state: &Path,
    databases: &[&str],
) -> Vec<LiveInput> {
    let mut inputs = BTreeSet::new();
    let mut file = |path: &Path, optional: bool| {
        inputs.insert(LiveInput {
            path: path.to_path_buf(),
            directory: false,
            optional,
        });
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            inputs.insert(LiveInput {
                path: parent.to_path_buf(),
                directory: true,
                optional: false,
            });
        }
    };
    file(image, false);
    if let Some(stockctl) = stockctl {
        file(stockctl, false);
        file(&crate::supervisor::handoff::path(shared_state), false);
    }
    file(shadow_config, false);
    file(deployment, false);
    for database in databases {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = shared_state.join(database).into_os_string();
            name.push(suffix);
            file(Path::new(&name), true);
        }
    }
    inputs.insert(LiveInput {
        path: shared_state.to_path_buf(),
        directory: true,
        optional: false,
    });
    inputs.into_iter().collect()
}

/// Whether no principal but [`LIVE_INPUT_TRUSTED_SIDS`] and `runtime_sid` (the
/// one `host_deployment.json` pins) may write any of `inputs` or owns one
/// (re-audit 1b) — the env file's check ([`env_file_private`]) with a write
/// mask: write data, append, `WRITE_DAC`, `WRITE_OWNER`, `DELETE`, generic
/// write or all, and on a directory also add-file, add-subdirectory and
/// delete-child. An owner holds `WRITE_DAC` implicitly, so it must be allowed
/// too. Inherit-only entries grant nothing on the object itself and are passed
/// over; on a directory the entries a file created in it would inherit are
/// judged as that file's (a database's `-wal` is created there later) —
/// `CREATOR OWNER` / `CREATOR GROUP` aside: they become whoever creates, one
/// that may already write there.
///
/// # Errors
///
/// The first input refused, naming its path and the principal.
pub fn live_inputs_unwritable(
    inputs: &[LiveInput],
    runtime_sid: &str,
) -> std::result::Result<(), String> {
    #[cfg(windows)]
    {
        let allowed = |sid: &str| sid == runtime_sid || LIVE_INPUT_TRUSTED_SIDS.contains(&sid);
        for input in inputs {
            let judged = if input.directory {
                acl::Judged::Directory
            } else {
                acl::Judged::File {
                    mask: acl::WRITE_FILE,
                    optional: input.optional,
                }
            };
            acl::judge(&input.path, judged, &allowed)?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (inputs, runtime_sid);
        Err("the live execd's inputs are verified on Windows only".to_string())
    }
}

/// Whether no principal outside `allowed` may write the directory `dir` or a
/// file created in it, or owns it (re-audit 3: the token cache's directory —
/// a writer there may plant the token every process of the client id takes).
///
/// # Errors
///
/// Why not, naming the principal.
pub fn directory_unwritable(dir: &Path, allowed: &[&str]) -> std::result::Result<(), String> {
    #[cfg(windows)]
    {
        acl::judge(dir, acl::Judged::Directory, &|sid: &str| {
            allowed.contains(&sid)
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, allowed);
        Err("a directory's writers are verified on Windows only".to_string())
    }
}

/// The DACL reader behind [`env_file_private`], [`live_inputs_unwritable`] and
/// [`directory_unwritable`]: one walk of an object's owner and allow entries,
/// judged by an access mask.
#[cfg(windows)]
mod acl {
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, DACL_SECURITY_INFORMATION, GetAce,
        OWNER_SECURITY_INFORMATION,
    };

    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    /// `ACCESS_DENIED`, `_OBJECT`, `_CALLBACK`, `_CALLBACK_OBJECT`: grant nothing.
    const DENY_TYPES: [u8; 4] = [1, 6, 10, 12];
    /// Inherited by a file created in a directory.
    const OBJECT_INHERIT_ACE: u8 = 0x01;
    const INHERIT_ONLY_ACE: u8 = 0x08;
    /// `CREATOR OWNER`, `CREATOR GROUP`: placeholders a child's creator takes.
    const CREATOR_SIDS: [&str; 2] = ["S-1-3-0", "S-1-3-1"];
    /// `ERROR_FILE_NOT_FOUND`, `ERROR_PATH_NOT_FOUND`.
    const ABSENT: [u32; 2] = [2, 3];
    /// Reads the data, or lets its holder grant itself that.
    pub(super) const READ_OR_REGRANT: u32 = 0x0000_0001 // FILE_READ_DATA
        | 0x0004_0000 // WRITE_DAC
        | 0x0008_0000 // WRITE_OWNER
        | 0x0200_0000 // MAXIMUM_ALLOWED
        | 0x1000_0000 // GENERIC_ALL
        | 0x8000_0000; // GENERIC_READ
    /// Changes a file or lets it be replaced.
    pub(super) const WRITE_FILE: u32 = 0x0000_0002 // FILE_WRITE_DATA (dir: ADD_FILE)
        | 0x0000_0004 // FILE_APPEND_DATA (dir: ADD_SUBDIRECTORY)
        | 0x0001_0000 // DELETE
        | 0x0004_0000 // WRITE_DAC
        | 0x0008_0000 // WRITE_OWNER
        | 0x0200_0000 // MAXIMUM_ALLOWED
        | 0x1000_0000 // GENERIC_ALL
        | 0x4000_0000; // GENERIC_WRITE
    /// On a directory also `FILE_DELETE_CHILD`.
    pub(super) const WRITE_DIRECTORY: u32 = WRITE_FILE | 0x0000_0040;

    /// What one object is judged as.
    pub(super) enum Judged {
        /// A file, by `mask`; `optional` when it may be absent.
        File {
            /// The rights no outside principal may hold.
            mask: u32,
            /// Absent is no refusal.
            optional: bool,
        },
        /// A directory: [`WRITE_DIRECTORY`] on itself, [`WRITE_FILE`] on what
        /// its files inherit.
        Directory,
    }

    /// One LocalAlloc-family allocation the OS handed over.
    struct Local(*mut c_void);

    impl Drop for Local {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: a pointer the OS allocated with LocalAlloc and handed over.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    fn sid_text(sid: *mut c_void, label: &str) -> Result<String, String> {
        let mut text: *mut u16 = null_mut();
        // SAFETY: `sid` points into a live security descriptor; `text` is writable.
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 || text.is_null() {
            return Err(format!(
                "{label}: a principal of its security cannot be named"
            ));
        }
        let _text = Local(text.cast());
        let mut len = 0;
        // SAFETY: Windows returns a terminated UTF-16 string.
        unsafe {
            while *text.add(len) != 0 {
                len += 1;
            }
        }
        // SAFETY: `len` covers the initialized string without its terminator.
        String::from_utf16(unsafe { std::slice::from_raw_parts(text, len) })
            .map_err(|_| format!("{label}: a principal of its security cannot be named"))
    }

    /// `path`'s owner and allow entries against `allowed` (module doc).
    pub(super) fn judge(
        path: &Path,
        judged: Judged,
        allowed: &dyn Fn(&str) -> bool,
    ) -> Result<(), String> {
        use std::os::windows::ffi::OsStrExt;
        let label = path.display().to_string();
        let (mask, optional, directory) = match judged {
            Judged::File { mask, optional } => (mask, optional, false),
            Judged::Directory => (WRITE_DIRECTORY, false, true),
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut owner: *mut c_void = null_mut();
        let mut dacl = null_mut();
        let mut descriptor: *mut c_void = null_mut();
        // SAFETY: `wide` is terminated; every output is writable; the
        // descriptor the OS allocates is freed by `Local`, and `owner`/`dacl`
        // point into it.
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            )
        };
        if optional && ABSENT.contains(&status) {
            return Ok(());
        }
        if status != 0 {
            return Err(format!(
                "{label}: its security cannot be read (Windows error {status})"
            ));
        }
        let _descriptor = Local(descriptor);
        if owner.is_null() {
            return Err(format!("{label} has no owner"));
        }
        let owner = sid_text(owner, &label)?;
        if !allowed(&owner) {
            return Err(format!(
                "{label} is owned by another principal ({owner}): its owner may re-grant itself \
                 any access"
            ));
        }
        if dacl.is_null() {
            return Err(format!(
                "{label} has a NULL DACL: every principal has every access"
            ));
        }
        // SAFETY: a non-null DACL inside the live descriptor.
        let count = unsafe { (*dacl).AceCount };
        for index in 0..u32::from(count) {
            let mut ace = null_mut();
            // SAFETY: `index` is below the DACL's own count; `ace` is writable.
            if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
                return Err(format!("{label}: an access entry cannot be read"));
            }
            // SAFETY: every ACE starts with its header.
            let header = unsafe { &*ace.cast::<ACE_HEADER>() };
            if DENY_TYPES.contains(&header.AceType) {
                continue;
            }
            let inherit_only = header.AceFlags & INHERIT_ONLY_ACE != 0;
            let to_files = directory && header.AceFlags & OBJECT_INHERIT_ACE != 0;
            if inherit_only && !to_files {
                continue;
            }
            if header.AceType != ACCESS_ALLOWED_ACE_TYPE {
                return Err(format!(
                    "{label}: its DACL holds an allow entry of type {} this check does not read",
                    header.AceType
                ));
            }
            // SAFETY: an `ACCESS_ALLOWED_ACE_TYPE` entry has this layout.
            let entry = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
            let own = !inherit_only && entry.Mask & mask != 0;
            let inherited = to_files && entry.Mask & WRITE_FILE != 0;
            if !own && !inherited {
                continue;
            }
            let sid = sid_text(std::ptr::addr_of!(entry.SidStart).cast_mut().cast(), &label)?;
            if CREATOR_SIDS.contains(&sid.as_str()) || allowed(&sid) {
                continue;
            }
            return Err(if own {
                format!(
                    "{label} may be written (or read and re-granted) by another principal \
                     ({sid}): only the allowed principals may"
                )
            } else {
                format!(
                    "{label}: a file created in it would inherit write for another principal \
                     ({sid}): only the allowed principals may"
                )
            });
        }
        Ok(())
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
    let caps = declared
        .cap_rules()
        .ok_or_else(|| refuse("live config: the caps are not stated in one form"))?;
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
        order_notional_cap: caps.0,
        daily_new_risk_cap: caps.1,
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
    // M3: the live accounts of one Toss credential share one daily new-risk tally — in this
    // one process, which opens every declared live venue.
    let mut shared: BTreeMap<String, crate::execution::live_caps::SharedNewRisk> = BTreeMap::new();
    for live in declared {
        let built = inputs(live)
            .map_err(|error| LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string()))
            .and_then(|inputs| {
                let config = venue_config(live, inputs.fees, inputs.lot_size)
                    .map_err(|error| LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string()))?;
                let io = opener.open(live)?;
                // Re-audit 6c: the ON this venue reads is bound to the
                // credential just opened.
                let bound = opener.approval_for(live, approval)?;
                let mut venue = TossLiveVenue::new(config, io, bound)
                    .map_err(|error| LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string()))?
                    .with_ownership(ownership_ok);
                for (instrument, symbol) in inputs.symbols {
                    venue.declare_symbol(&instrument, symbol).map_err(|error| {
                        LiveOpenRefused::new(LIVE_VENUE_REFUSED, error.to_string())
                    })?;
                }
                let group = opener
                    .credential_group(live)
                    .unwrap_or_else(|| format!("account:{}", live.account_id));
                venue.share_new_risk(shared.entry(group).or_default().clone());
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

/// The argument vector of an execd its scheduled task started
/// (`<image> --stockctl-config <stockctl.toml>`, the task's one fixed action):
/// exactly what stockctl would have spawned — the adopted execd's state
/// directory, then its arguments — and `true` (adopted: its control channel is
/// the control pipe, not stdin/stdout). The table is the image's role's
/// (`live_image`, [`running_live_image`]): `stock-execd-live.exe` reads
/// `[live_execd]`, `stock-execd.exe` reads `[execd_task]` with `execd_state_dir`
/// and `execd_args` (owner decision 7: the Shadow / paper execd of a deployment
/// declaring the isolated service identity) — a file without it is refused:
/// that deployment's stockctl spawns execd, and no task may start a second one.
/// Any other vector is returned as it is with `false`. The task carries no
/// argument that changes with a release (the shadow config's digest does), so
/// it is registered once and a deploy never re-enters the account's password.
///
/// # Errors
///
/// `--stockctl-config` beside another argument, a file that does not read or
/// parse, no table for the image's role, or a state directory that is not
/// UTF-8.
pub fn adopted_argv(argv: Vec<String>, live_image: bool) -> Result<(Vec<String>, bool)> {
    let refused = |reason: String| {
        HostError::Domain(stock_domain::error::DomainError::InvalidField {
            field: "--stockctl-config".to_string(),
            reason,
        })
    };
    let Some(at) = argv.iter().position(|arg| arg == "--stockctl-config") else {
        return Ok((argv, false));
    };
    let only = "--stockctl-config <stockctl.toml> is an execd task's only argument";
    let [_, path] = argv.as_slice() else {
        return Err(refused(only.to_string()));
    };
    if at != 0 {
        return Err(refused(only.to_string()));
    }
    let text =
        std::fs::read_to_string(path).map_err(|error| refused(format!("{path}: {error}")))?;
    let config = crate::supervisor::config::Config::parse(&text)
        .map_err(|error| refused(format!("{path}: {error}")))?;
    use crate::supervisor::adopt::AdoptedRole;
    let (role, table) = if live_image {
        (AdoptedRole::Live, "[live_execd]")
    } else {
        (AdoptedRole::Primary, "[execd_task]")
    };
    let adopted = config.adopted(role).ok_or_else(|| {
        refused(format!(
            "{path}: no {table} table - this deployment's stockctl starts no such execd by its \
             task"
        ))
    })?;
    let state_dir = adopted
        .state_dir
        .to_str()
        .ok_or_else(|| refused(format!("{table} state directory is not UTF-8")))?
        .to_owned();
    let mut assembled = vec![state_dir];
    assembled.extend(adopted.args);
    Ok((assembled, true))
}

/// Whether this process runs the live execd image
/// (`crate::cutover::LIVE_EXECD_IMAGE`): only it may take the live role, and
/// it may take no other — the cold-boot inventory tells the two execds apart
/// by image name alone (`safety::AuthorityRole::LiveExecd`).
///
/// # Errors
///
/// The running image cannot be named.
pub fn running_live_image() -> Result<bool> {
    Ok(crate::cutover::is_live_execd_image(
        &std::env::current_exe()?
    ))
}

/// The role `requested` may run under the image it runs as (`live_image`).
///
/// # Errors
///
/// The live role off the live image, or another role on it.
pub fn role_for_image(requested: ExecdRole, live_image: bool) -> Result<ExecdRole> {
    match (requested, live_image) {
        (ExecdRole::Live, true) | (ExecdRole::Shadow, false) => Ok(requested),
        (ExecdRole::Live, false) => Err(refuse(
            "the live execd role runs as stock-execd-live.exe only: the inventory tells the \
             two execds apart by image name",
        )),
        (ExecdRole::Shadow, true) => Err(refuse(
            "stock-execd-live.exe runs the live execd role only (--execd-role live)",
        )),
    }
}

/// The session id the live link uses, from the runtime's own (`--session`):
/// the runtime's second durable session (`ipc_session_state` channel
/// `EXECUTION_LIVE`) and the live execd's only one carry it.
pub fn live_session_id(session_id: &str) -> String {
    format!("{session_id}{LIVE_SESSION_SUFFIX}")
}

/// What [`live_session_id`] appends.
pub const LIVE_SESSION_SUFFIX: &str = ".live";

/// The file under the live execd's state directory that states every declared
/// live account's status ([`LiveStatusFile`]) for the desk and the first-hour
/// check: ON/OFF with the command and since when, the venue's health, the
/// token's, the backup stops and the broker's last answers.
pub const LIVE_STATUS_FILE: &str = "live_venue_status.json";

/// [`LIVE_STATUS_FILE`]'s schema.
pub const LIVE_STATUS_SCHEMA: &str = "live_venue_status.v1";

/// How often [`LIVE_STATUS_FILE`] is restated with nothing changed: its
/// `produced_at_ns` is then the live execd's heartbeat a reader ages.
pub const LIVE_STATUS_HEARTBEAT_NS: i64 = 30_000_000_000;

#[derive(Serialize)]
struct LiveStatusDocument<'a> {
    schema: &'static str,
    produced_at_ns: i64,
    producer: String,
    venues: &'a [LiveVenueStatus],
}

/// The fields of a status that move with every broker answer — left out of
/// what makes a status "changed" for the file ([`LiveVenueLog::step_with_file`]),
/// kept in it.
fn steady(status: &LiveVenueStatus) -> LiveVenueStatus {
    let mut steady = status.clone();
    steady.account_answered_at_ns = None;
    steady.orders_listed_at_ns = None;
    steady.broker_cash = None;
    // The caps' figures move with every account answer; their form and a refusal's code
    // are what a change is.
    if let Some(caps) = steady.caps.as_mut() {
        caps.basis_raw = None;
        caps.basis_as_of_ns = None;
        caps.per_order_raw = None;
        caps.daily_raw = None;
        caps.daily_sent_raw = None;
        caps.refused_detail = None;
    }
    steady
}

/// What a `LIVE_VENUE_STATUS` line is written again for ([`LiveVenueLog`]): the
/// [`steady`] status with the caps' USD/KRW rate and its instant cleared too —
/// figures that move with every answer like the caps' others: the rate's instant
/// alone made ~5,770 of 5,789 lines in 4.3 h with every market closed (DESK-1101
/// P3-5, 2026-11-01 `stack.log`). The file is still restated on them, as before.
fn logged(status: &LiveVenueStatus) -> LiveVenueStatus {
    let mut logged = steady(status);
    if let Some(caps) = logged.caps.as_mut() {
        caps.usd_krw = None;
        caps.usd_krw_at_ns = None;
    }
    logged
}

/// The live execd's [`LIVE_STATUS_FILE`]: `{schema, produced_at_ns,
/// producer, venues}`, written whole (a staging file renamed over it) at boot,
/// when a status changes and every [`LIVE_STATUS_HEARTBEAT_NS`]. A write that
/// fails is tried again at the next step.
#[derive(Debug)]
pub struct LiveStatusFile {
    state_dir: PathBuf,
    producer: String,
    written_at_ns: Option<i64>,
    due: bool,
    last_error: Option<String>,
}

impl LiveStatusFile {
    /// The file under `state_dir`, due at the first step.
    pub fn new(state_dir: impl Into<PathBuf>) -> LiveStatusFile {
        LiveStatusFile {
            state_dir: state_dir.into(),
            producer: format!("stock-execd-live:{}", std::process::id()),
            written_at_ns: None,
            due: true,
            last_error: None,
        }
    }

    /// Writes `statuses` when they `changed`, a write is due or the heartbeat
    /// is. Returns a line the first time a write fails (once per failure).
    pub fn step(
        &mut self,
        statuses: &[LiveVenueStatus],
        changed: bool,
        now: Time,
    ) -> Option<String> {
        let heartbeat = self
            .written_at_ns
            .is_none_or(|at| now.unix_ns.saturating_sub(at) >= LIVE_STATUS_HEARTBEAT_NS);
        if !(changed || self.due || heartbeat) {
            return None;
        }
        self.due = true;
        match self.write(statuses, now) {
            Ok(()) => {
                self.due = false;
                self.written_at_ns = Some(now.unix_ns);
                self.last_error = None;
                None
            }
            Err(error) => {
                let reason = format!("live venue status file not written: {}", error.kind());
                let first = self.last_error.as_deref() != Some(reason.as_str());
                self.last_error = Some(reason.clone());
                first.then_some(reason)
            }
        }
    }

    fn write(&self, statuses: &[LiveVenueStatus], now: Time) -> std::io::Result<()> {
        use std::io::Write;
        let path = self.state_dir.join(LIVE_STATUS_FILE);
        let staging = self
            .state_dir
            .join(format!(".{LIVE_STATUS_FILE}.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(&LiveStatusDocument {
            schema: LIVE_STATUS_SCHEMA,
            produced_at_ns: now.unix_ns,
            producer: self.producer.clone(),
            venues: statuses,
        })
        .map_err(std::io::Error::other)?;
        {
            let mut file = std::fs::File::create(&staging)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        let mut last = None;
        for attempt in 0..3_u64 {
            match std::fs::rename(&staging, &path) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    last = Some(error);
                    std::thread::sleep(Duration::from_millis(20 * (attempt + 1)));
                }
            }
        }
        let _ = std::fs::remove_file(&staging);
        Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
    }
}

#[derive(Serialize)]
struct LiveVenueLine<'a> {
    event: &'static str,
    at_ns: i64,
    #[serde(flatten)]
    status: &'a LiveVenueStatus,
}

/// Each live venue's status as `LIVE_VENUE_STATUS` lines: one per account
/// when it first is and whenever what it says changes ([`logged`]).
#[derive(Debug, Default)]
pub struct LiveVenueLog {
    last: BTreeMap<String, LiveVenueStatus>,
    /// Each account's status as the file last judged it ([`steady`]).
    filed: BTreeMap<String, LiveVenueStatus>,
}

impl LiveVenueLog {
    /// A log with nothing seen yet.
    pub fn new() -> LiveVenueLog {
        LiveVenueLog::default()
    }

    /// The lines for `statuses` at `now`, in account order.
    ///
    /// # Errors
    ///
    /// A line that does not serialize.
    pub fn step(
        &mut self,
        statuses: &[LiveVenueStatus],
        now: Time,
    ) -> serde_json::Result<Vec<String>> {
        Ok(self.step_with_file(statuses, now)?.0)
    }

    /// [`LiveVenueLog::step`], and whether a status changed for the status file
    /// ([`LiveStatusFile::step`]'s `changed`): its [`steady`] part, which keeps the
    /// caps' rate — the file is restated on what it was restated on before the
    /// lines left the rate out.
    ///
    /// # Errors
    ///
    /// A line that does not serialize.
    pub fn step_with_file(
        &mut self,
        statuses: &[LiveVenueStatus],
        now: Time,
    ) -> serde_json::Result<(Vec<String>, bool)> {
        let mut lines = Vec::new();
        let mut changed = false;
        for status in statuses {
            let steady = steady(status);
            if self.filed.get(&status.account_id) != Some(&steady) {
                changed = true;
                self.filed.insert(status.account_id.clone(), steady);
            }
            let logged = logged(status);
            if self.last.get(&status.account_id) == Some(&logged) {
                continue;
            }
            lines.push(serde_json::to_string(&LiveVenueLine {
                event: "LIVE_VENUE_STATUS",
                at_ns: now.unix_ns,
                status,
            })?);
            self.last.insert(status.account_id.clone(), logged);
        }
        Ok((lines, changed))
    }
}

/// The file a forced stop of the live execd leaves in its state directory
/// (re-audit 4): the `BUY`s that may still have worked at the broker when its
/// task was ended — for a person, and for the next boot, which states it
/// ([`adopt_forced_stop`]) and restates every order that worked from its own
/// row before a fill is stepped (`TossLiveVenue::seat`).
pub const LIVE_FORCED_STOP_FILE: &str = "live_forced_stop.json";
/// [`LIVE_FORCED_STOP_FILE`]'s schema.
pub const LIVE_FORCED_STOP_SCHEMA: &str = "live_forced_stop.v1";
/// How long a stop waits, past its own deadline, while the live status file
/// states a `BUY` or a take-profit touch order whose cancel is in flight, or a
/// backup stop waiting to be placed again after one (re-audit 4; safety audit
/// #6 MED-2), before it ends the live execd's task — and how long the live
/// execd's own drain, whatever started it, holds on each such backup stop
/// before it writes it down and goes on (safety audit #7 F1,
/// `HostService::note_backup_restore_pending`). `[U]` prior: one minute.
pub const LIVE_BUY_CANCEL_GRACE: Duration = Duration::from_secs(60);

/// Every venue's `key` list in the live status file in `state_dir`, each
/// entry with its account: an object entry gains `account_id`, any other is
/// stated as `{account_id, <item>: entry}`.
///
/// # Errors
///
/// The file does not read, is not [`LIVE_STATUS_SCHEMA`], or a venue of it
/// states no `key` (an older execd's): what it would list is unknown.
fn status_listed(
    state_dir: &Path,
    key: &str,
    item: &str,
) -> std::result::Result<Vec<serde_json::Value>, String> {
    let path = state_dir.join(LIVE_STATUS_FILE);
    let label = path.display().to_string();
    let bytes = std::fs::read(&path).map_err(|error| format!("{label} does not read: {error}"))?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{label} does not parse: {error}"))?;
    if document["schema"] != LIVE_STATUS_SCHEMA {
        return Err(format!("{label} is not {LIVE_STATUS_SCHEMA}"));
    }
    let venues = document["venues"]
        .as_array()
        .ok_or_else(|| format!("{label} states no venues"))?;
    let mut entries = Vec::new();
    for venue in venues {
        let listed = venue[key]
            .as_array()
            .ok_or_else(|| format!("{label}: a venue states no {key}"))?;
        for entry in listed {
            let mut fields = match entry {
                serde_json::Value::Object(fields) => fields.clone(),
                other => {
                    let mut fields = serde_json::Map::new();
                    fields.insert(item.to_string(), other.clone());
                    fields
                }
            };
            fields.insert("account_id".to_string(), venue["account_id"].clone());
            entries.push(serde_json::Value::Object(fields));
        }
    }
    Ok(entries)
}

/// The `BUY`s the live status file in `state_dir` states may still work
/// (`venues[].working_buys`), each with its account (re-audit 4).
///
/// # Errors
///
/// The file does not read, is not [`LIVE_STATUS_SCHEMA`], or a venue of it
/// states no `working_buys` (an older execd's): what works is unknown.
pub fn status_working_buys(
    state_dir: &Path,
) -> std::result::Result<Vec<serde_json::Value>, String> {
    status_listed(state_dir, "working_buys", "buy")
}

/// The take-profit touch orders the live status file in `state_dir` states
/// may still work (`venues[].working_touch_orders`), each with its account
/// (safety audit #6 MED-2, lead 2026-10-15).
///
/// # Errors
///
/// As [`status_working_buys`]: a venue that states no `working_touch_orders`
/// (an older execd's) leaves what works unknown.
pub fn status_working_touch_orders(
    state_dir: &Path,
) -> std::result::Result<Vec<serde_json::Value>, String> {
    status_listed(state_dir, "working_touch_orders", "touch_order")
}

/// The symbols whose backup stop the live status file in `state_dir` states
/// waits to be placed again after a cancel of ours ended their take-profit
/// touch order (`venues[].backup_restore_pending`, safety audit #6 MED-2),
/// each as the venue states it — `{account_id, symbol, since_ns, lots,
/// backup}`, the drain-left record's shape (`toss_venue::BackupRestoreWait`,
/// safety audit #7 follow-up 3); an older execd's bare symbol is stated as
/// `{account_id, symbol}`, its lots unknown.
///
/// # Errors
///
/// As [`status_working_buys`].
pub fn status_backup_restore_pending(
    state_dir: &Path,
) -> std::result::Result<Vec<serde_json::Value>, String> {
    status_listed(state_dir, "backup_restore_pending", "symbol")
}

/// Whether the live status file in `state_dir` states a `BUY` whose cancel is
/// in flight (re-audit 4): a stop waits for it, bounded by
/// [`LIVE_BUY_CANCEL_GRACE`].
pub fn live_buy_cancel_in_flight(state_dir: &Path) -> bool {
    status_working_buys(state_dir)
        .is_ok_and(|buys| buys.iter().any(|buy| buy["cancel_sent"] == true))
}

/// Whether the live status file in `state_dir` states a take-profit touch
/// order whose cancel is in flight, or a backup stop waiting to be placed
/// again after one ended (safety audit #6 MED-2, lead 2026-10-15): a stop
/// waits for it as for a `BUY`'s cancel, within the same
/// [`LIVE_BUY_CANCEL_GRACE`].
pub fn live_touch_cancel_in_flight(state_dir: &Path) -> bool {
    status_working_touch_orders(state_dir)
        .is_ok_and(|orders| orders.iter().any(|order| order["cancel_sent"] == true))
        || status_backup_restore_pending(state_dir).is_ok_and(|pending| !pending.is_empty())
}

/// Writes `value` to `path` whole: a staging file synced, then renamed over.
fn write_whole(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    let staging = path.with_extension(format!("json.tmp-{}", std::process::id()));
    {
        let mut file = std::fs::File::create(&staging)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&staging, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&staging);
    })
}

/// Records what a forced stop of the live execd may leave working (re-audit
/// 4): [`LIVE_FORCED_STOP_FILE`] in its `state_dir` — who forced it, when, and
/// the `BUY`s its status file states, or why they are unknown — and, the same
/// way, its take-profit touch orders and the symbols whose backup stop was
/// not yet placed again after one (safety audit #6 MED-2, lead 2026-10-15),
/// each with its lots and the backup row the ledger held (safety audit #7
/// follow-up 3, [`status_backup_restore_pending`]). Returns the line to state
/// loudly (`LIVE_EXECD_FORCED_STOP`), which names every one.
pub fn record_forced_stop(state_dir: &Path, forced_by: &str, now_ns: i64) -> String {
    let buys = status_working_buys(state_dir);
    let touch = status_working_touch_orders(state_dir);
    let restore = status_backup_restore_pending(state_dir);
    let touch_unknown = touch.as_ref().err().or(restore.as_ref().err());
    let record = serde_json::json!({
        "schema": LIVE_FORCED_STOP_SCHEMA,
        "forced_by": forced_by,
        "forced_at_ns": now_ns,
        "working_buys": buys.as_ref().ok(),
        "unknown_reason": buys.as_ref().err(),
        "working_touch_orders": touch.as_ref().ok(),
        "backup_restore_pending": restore.as_ref().ok(),
        "touch_unknown_reason": touch_unknown,
    });
    let written = write_whole(&state_dir.join(LIVE_FORCED_STOP_FILE), &record);
    serde_json::json!({
        "event": "LIVE_EXECD_FORCED_STOP",
        "forced_by": forced_by,
        "working_buys": buys.as_ref().ok(),
        "unknown_reason": buys.as_ref().err(),
        "working_touch_orders": touch.as_ref().ok(),
        "backup_restore_pending": restore.as_ref().ok(),
        "touch_unknown_reason": touch_unknown,
        "recorded": written.is_ok(),
        "record_error": written.err().map(|error| error.to_string()),
        "note": "a BUY left working may fill while the stack is down, with no runtime lot and no \
                 backup stop until the next boot; a take-profit touch order left working keeps \
                 its lot's backup stop reduced, and a symbol whose backup was not placed again \
                 has none, until the next boot: check the broker screen now",
    })
    .to_string()
}

/// At a live execd's boot: the record a forced stop left (re-audit 4), stated
/// as a line (`LIVE_FORCED_STOP_RECORD`) and moved aside
/// (`live_forced_stop.<now_ns>.adopted.json`) so it is stated once. `None`
/// when there is none.
pub fn adopt_forced_stop(state_dir: &Path, now_ns: i64) -> Option<String> {
    let path = state_dir.join(LIVE_FORCED_STOP_FILE);
    let bytes = std::fs::read(&path).ok()?;
    let record: serde_json::Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|error| serde_json::json!({ "unparsed": error.to_string() }));
    let aside = state_dir.join(format!("live_forced_stop.{now_ns}.adopted.json"));
    let moved = std::fs::rename(&path, &aside);
    Some(
        serde_json::json!({
            "event": "LIVE_FORCED_STOP_RECORD",
            "record": record,
            "moved_aside": moved.is_ok(),
            "note": "every order that worked when the task was ended is restated from its own \
                     GET row before a fill is stepped",
        })
        .to_string(),
    )
}

/// How often [`LiveProtectionReader`] reads the runtime's lots.
pub const LIVE_PROTECTION_READ_NS: i64 = 5_000_000_000;

/// The backup stops' producer in the live execd: every
/// [`LIVE_PROTECTION_READ_NS`] it reads the runtime's `position_state` rows of
/// each live account — read only, from the runtime's `runtime.sqlite` — and
/// hands their open lots to the venue (`toss_venue::live_protection_from_rows`,
/// `ShadowExecd::set_live_protection`). A read that fails, or a row that does
/// not parse, hands nothing: the venue keeps the lots it last had and never
/// cancels a backup stop for want of a read.
pub type LiveProtectionReader = LotReader<LiveLotProtection>;

/// T2.3: every open lot of each disabled paper account, a stop or none
/// (`toss_venue::held_lots_from_rows` — an `ACCUMULATE` lot holds shares
/// without one), read the same way as [`LiveProtectionReader`]: what
/// `ShadowExecd::note_disabled_paper_lots` states unprotected.
pub type HeldLotsReader = LotReader<HeldLot>;

/// A read-only reader of the runtime's `position_state` rows of some accounts,
/// every [`LIVE_PROTECTION_READ_NS`], each account's rows parsed into `T`
/// ([`LiveProtectionReader`], [`HeldLotsReader`]).
/// A [`LotReader`]'s row parser: the lots, and the rows that did not parse.
pub type LotParse<T> = fn(&[(String, String)]) -> (Vec<T>, Vec<String>);

#[derive(Debug)]
pub struct LotReader<T> {
    path: PathBuf,
    accounts: Vec<String>,
    read_at_mono: Option<i64>,
    last_fault: Option<String>,
    /// The rows' parser: the lots, and the rows that did not parse.
    parse: LotParse<T>,
    /// The event a failed read is stated under.
    unread: &'static str,
}

impl LotReader<LiveLotProtection> {
    /// A reader of `runtime_db` for `accounts`.
    pub fn new(runtime_db: impl Into<PathBuf>, accounts: Vec<String>) -> LiveProtectionReader {
        LotReader {
            path: runtime_db.into(),
            accounts,
            read_at_mono: None,
            last_fault: None,
            parse: live_protection_from_rows,
            unread: "LIVE_PROTECTION_UNREAD",
        }
    }
}

impl LotReader<HeldLot> {
    /// A reader of every open lot of `accounts` in `runtime_db`, a stop or none.
    pub fn held(runtime_db: impl Into<PathBuf>, accounts: Vec<String>) -> HeldLotsReader {
        LotReader {
            path: runtime_db.into(),
            accounts,
            read_at_mono: None,
            last_fault: None,
            parse: held_lots_from_rows,
            unread: "HELD_LOTS_UNREAD",
        }
    }
}

impl<T> LotReader<T> {
    /// The lots of every account when a read is due, and a line when a read
    /// failed differently from the last time.
    pub fn step(&mut self, now: Time) -> (Vec<(String, Vec<T>)>, Option<String>) {
        if self
            .read_at_mono
            .is_some_and(|at| now.monotonic_ns.saturating_sub(at) < LIVE_PROTECTION_READ_NS)
        {
            return (Vec::new(), None);
        }
        self.read_at_mono = Some(now.monotonic_ns);
        match read_lots(&self.path, &self.accounts, self.parse) {
            Ok(lots) => {
                self.last_fault = None;
                (lots, None)
            }
            Err(fault) => {
                let first = self.last_fault.as_deref() != Some(fault.as_str());
                self.last_fault = Some(fault.clone());
                (
                    Vec::new(),
                    first.then(|| {
                        serde_json::json!({"event": self.unread, "detail": fault}).to_string()
                    }),
                )
            }
        }
    }
}

/// Every account's lots from `path`'s `position_state`, parsed by `parse`, or
/// why not.
#[allow(clippy::type_complexity)]
fn read_lots<T>(
    path: &Path,
    accounts: &[String],
    parse: LotParse<T>,
) -> std::result::Result<Vec<(String, Vec<T>)>, String> {
    use rusqlite::{Connection, OpenFlags};
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("{} does not open: {error}", path.display()))?;
    conn.busy_timeout(Duration::from_millis(250))
        .map_err(|error| error.to_string())?;
    let mut statement = conn
        .prepare(
            "SELECT position_id, state_json FROM position_state WHERE account_id = ?1 \
             ORDER BY position_id",
        )
        .map_err(|error| error.to_string())?;
    let mut lots = Vec::with_capacity(accounts.len());
    for account in accounts {
        let rows = statement
            .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))
            .and_then(|rows| rows.collect::<std::result::Result<Vec<(String, String)>, _>>())
            .map_err(|error| format!("{account}: {error}"))?;
        let (open, skipped) = parse(&rows);
        if !skipped.is_empty() {
            return Err(format!(
                "{account}: lots that do not parse, nothing handed: {}",
                skipped.join("; ")
            ));
        }
        lots.push((account.clone(), open));
    }
    Ok(lots)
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
            order_notional_cap: Some(Money::new(2_000_000, 0).unwrap()),
            daily_new_risk_cap: Some(Money::new(6_000_000, 0).unwrap()),
            order_notional_cap_ppm: None,
            daily_new_risk_cap_ppm: None,
            approved_by: "owner".to_string(),
            submit_wait_ms: 5_000,
            cash_max_age_ms: 30_000,
            cash_validity_ms: 60_000,
            unknown_escalate_after_ms: 600_000,
            backup_stop_buffer_bp: 300,
            same_principal: None,
        }
    }

    /// The install's form (정민님 2026-10-25): both caps a share of the broker evaluation.
    fn ratio_decl() -> LiveVenueDecl {
        LiveVenueDecl {
            opening_cash: Money::new(0, 0).unwrap(),
            order_notional_cap: None,
            daily_new_risk_cap: None,
            order_notional_cap_ppm: Some(300_000),
            daily_new_risk_cap_ppm: Some(1_000_000),
            ..decl()
        }
    }

    /// Both caps as shares validate (30 % / 100 %, a zero opening); a share outside
    /// (0, 100 %], a per-order share over the daily, the two forms mixed, a cap stated in both
    /// forms or missing, and a release with no approver are refused. The ratios, the form and
    /// the release are in the digest an ON is bound to; an amount declaration without a
    /// release digests as it always did (its JSON carries no new key).
    #[test]
    fn share_caps_validate_and_the_form_and_release_move_the_digest() {
        assert!(check(ratio_decl()).is_ok());
        assert_eq!(
            ratio_decl().cap_rules(),
            Some((CapRule::Ratio(300_000), CapRule::Ratio(1_000_000)))
        );
        let refused = [
            (
                "a zero share",
                LiveVenueDecl {
                    order_notional_cap_ppm: Some(0),
                    ..ratio_decl()
                },
            ),
            (
                "a share over 100 %",
                LiveVenueDecl {
                    daily_new_risk_cap_ppm: Some(1_000_001),
                    ..ratio_decl()
                },
            ),
            (
                "a per-order share over the daily",
                LiveVenueDecl {
                    order_notional_cap_ppm: Some(600_000),
                    daily_new_risk_cap_ppm: Some(500_000),
                    ..ratio_decl()
                },
            ),
            (
                "mixed forms",
                LiveVenueDecl {
                    daily_new_risk_cap_ppm: None,
                    ..ratio_decl()
                },
            ),
            (
                "one cap in both forms",
                LiveVenueDecl {
                    order_notional_cap: Some(Money::new(1_000, 0).unwrap()),
                    ..ratio_decl()
                },
            ),
            (
                "no cap",
                LiveVenueDecl {
                    order_notional_cap_ppm: None,
                    daily_new_risk_cap_ppm: None,
                    ..ratio_decl()
                },
            ),
            (
                "a nameless release",
                LiveVenueDecl {
                    same_principal: Some(crate::safety::LiveSamePrincipal {
                        approved_by: " ".into(),
                        decided_on: "2026-10-25".into(),
                    }),
                    ..ratio_decl()
                },
            ),
        ];
        for (why, live) in refused {
            assert!(check(live).is_err(), "must be refused: {why}");
        }
        let plain = serde_json::to_value(decl()).unwrap();
        for key in [
            "order_notional_cap_ppm",
            "daily_new_risk_cap_ppm",
            "same_principal",
        ] {
            assert!(plain.get(key).is_none(), "{key} in {plain}");
        }
        let released = LiveVenueDecl {
            same_principal: Some(crate::safety::LiveSamePrincipal {
                approved_by: "정민".into(),
                decided_on: "2026-10-25".into(),
            }),
            ..ratio_decl()
        };
        assert!(check(released.clone()).is_ok());
        let digests = [
            decl().declaration_sha256(),
            ratio_decl().declaration_sha256(),
            released.declaration_sha256(),
            LiveVenueDecl {
                order_notional_cap_ppm: Some(200_000),
                ..ratio_decl()
            }
            .declaration_sha256(),
        ];
        let distinct: BTreeSet<_> = digests.iter().flatten().collect();
        assert_eq!(distinct.len(), 4, "{digests:?}");
        // The shadow config round trip keeps the share form and the release.
        let text = serde_json::to_string(&released).unwrap();
        let read: LiveVenueDecl = serde_json::from_str(&text).unwrap();
        assert_eq!(read, released);
    }

    fn check(live: LiveVenueDecl) -> Result<Vec<LiveVenueDecl>> {
        let taken: BTreeSet<String> = ["KR-SHADOW-1".to_string(), "KR-PAPER-1".to_string()].into();
        let markets: BTreeSet<&str> = ["KR"].into();
        validated_live(vec![live], &taken, &markets)
    }

    /// `US-LIVE-1` at the US price scale 4: $10,000 opening, $2,000 per order, $6,000 a day.
    fn us_decl() -> LiveVenueDecl {
        LiveVenueDecl {
            account_id: "US-LIVE-1".to_string(),
            market: MarketId::Us,
            currency: "USD".to_string(),
            fee_schedule: "US-CASH-2026-04".to_string(),
            opening_cash: Money::new(100_000_000, 4).unwrap(),
            order_notional_cap: Some(Money::new(20_000_000, 4).unwrap()),
            daily_new_risk_cap: Some(Money::new(60_000_000, 4).unwrap()),
            ..decl()
        }
    }

    #[test]
    fn a_complete_live_declaration_validates() {
        assert!(check(decl()).is_ok());
    }

    /// A live account's money is at its market's price scale (KR 0, US 4) — refused when the
    /// config is read, by its code, naming the account, the scale expected and the one given,
    /// never left to the first entry after a deploy.
    #[test]
    fn a_live_accounts_money_is_at_its_markets_price_scale() {
        let taken: BTreeSet<String> = BTreeSet::new();
        let markets: BTreeSet<&str> = ["KR", "US"].into();
        let read = |live: LiveVenueDecl| validated_live(vec![live], &taken, &markets);
        assert!(read(decl()).is_ok(), "KR at 0");
        assert!(read(us_decl()).is_ok(), "US at 4");
        let cents = LiveVenueDecl {
            opening_cash: Money::new(1_000_000, 2).unwrap(),
            order_notional_cap: Some(Money::new(200_000, 2).unwrap()),
            daily_new_risk_cap: Some(Money::new(600_000, 2).unwrap()),
            ..us_decl()
        };
        let refused = read(cents).unwrap_err().to_string();
        for part in [
            LIVE_MONEY_SCALE_MISMATCH,
            "US-LIVE-1",
            "scale 2",
            "price scale is 4",
        ] {
            assert!(refused.contains(part), "{part:?} in {refused}");
        }
        let won = LiveVenueDecl {
            opening_cash: Money::new(1_000_000_000, 2).unwrap(),
            order_notional_cap: Some(Money::new(200_000_000, 2).unwrap()),
            daily_new_risk_cap: Some(Money::new(600_000_000, 2).unwrap()),
            ..decl()
        };
        let refused = read(won).unwrap_err().to_string();
        for part in [
            LIVE_MONEY_SCALE_MISMATCH,
            "KR-LIVE-1",
            "scale 2",
            "price scale is 0",
        ] {
            assert!(refused.contains(part), "{part:?} in {refused}");
        }
        // The opening at the price scale and a cap off it stays the one-scale rule's refusal.
        let cap_off = LiveVenueDecl {
            daily_new_risk_cap: Some(Money::new(6_000, 0).unwrap()),
            ..us_decl()
        };
        let refused = read(cap_off).unwrap_err().to_string();
        assert!(!refused.contains(LIVE_MONEY_SCALE_MISMATCH), "{refused}");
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
                    order_notional_cap: Some(Money::new(7_000_000, 0).unwrap()),
                    ..decl()
                },
            ),
            (
                "a cap at another scale",
                LiveVenueDecl {
                    daily_new_risk_cap: Some(Money::new(600_000_000, 2).unwrap()),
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
            (
                "a KR per-order cap at Toss's ₩30억 maximum",
                LiveVenueDecl {
                    order_notional_cap: Some(Money::new(3_000_000_000, 0).unwrap()),
                    daily_new_risk_cap: Some(Money::new(6_000_000_000, 0).unwrap()),
                    ..decl()
                },
            ),
        ];
        for (why, live) in cases {
            assert!(check(live).is_err(), "must be refused: {why}");
        }
        // Finding 7: just below Toss's maximum is a cap the broker takes.
        assert!(
            check(LiveVenueDecl {
                order_notional_cap: Some(Money::new(2_999_999_999, 0).unwrap()),
                daily_new_risk_cap: Some(Money::new(6_000_000_000, 0).unwrap()),
                ..decl()
            })
            .is_ok()
        );
        // One label twice.
        let taken = BTreeSet::new();
        let markets: BTreeSet<&str> = ["KR"].into();
        assert!(validated_live(vec![decl(), decl()], &taken, &markets).is_err());
    }

    /// The broker view's cache the renderer holds a shared client id to is the
    /// client's own default.
    #[cfg(feature = "toss-live")]
    #[test]
    fn the_broker_views_token_cache_is_the_clients_default() {
        assert_eq!(
            crate::deploy::BROKER_VIEW_TOKEN_CACHE_REL,
            stock_broker_toss::auth::TOKEN_CACHE_REL
        );
    }

    /// Safety audit MED: two accounts on one env file share one client id and
    /// so one token — only through one named cache.
    #[test]
    fn accounts_sharing_an_env_file_share_one_token_cache() {
        let taken = BTreeSet::new();
        let markets: BTreeSet<&str> = ["KR", "US"].into();
        let cache = |dir: Option<&str>| dir.map(PathBuf::from);
        let us = |token_cache_dir| LiveVenueDecl {
            token_cache_dir,
            ..us_decl()
        };
        let kr = |token_cache_dir| LiveVenueDecl {
            token_cache_dir,
            ..decl()
        };
        let shared = if cfg!(windows) {
            "C:/stock/data/state/toss_token"
        } else {
            "/stock/data/state/toss_token"
        };
        let other = if cfg!(windows) {
            "C:/stock/data/state/other"
        } else {
            "/stock/data/state/other"
        };
        for (why, pair) in [
            ("no cache at all", vec![kr(None), us(None)]),
            (
                "one without a cache",
                vec![kr(cache(Some(shared))), us(None)],
            ),
            (
                "two caches",
                vec![kr(cache(Some(shared))), us(cache(Some(other)))],
            ),
        ] {
            assert!(
                validated_live(pair, &taken, &markets).is_err(),
                "must be refused: {why}"
            );
        }
        assert!(
            validated_live(
                vec![kr(cache(Some(shared))), us(cache(Some(shared)))],
                &taken,
                &markets
            )
            .is_ok()
        );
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
        let mut opener = live_opener(
            false,
            Ok(()),
            Ok("S-1-5-21-1-2-3-1001".to_string()),
            Ok(()),
            LiveOpenerContext::default(),
        );
        let refused = match opener.open(&decl()) {
            Err(why) => why,
            Ok(_) => panic!("a live venue must not open without the isolated identity"),
        };
        assert!(
            [LIVE_CLIENT_ABSENT, LIVE_ISOLATION_REQUIRED].contains(&refused.code),
            "{refused:?}"
        );
        if !TOSS_LIVE_LINKED {
            let mut opener = live_opener(
                true,
                Ok(()),
                Ok("S-1-5-21-1-2-3-1001".to_string()),
                Ok(()),
                LiveOpenerContext::default(),
            );
            assert!(matches!(opener.open(&decl()), Err(why) if why.code == LIVE_CLIENT_ABSENT));
        }
    }

    /// The same-principal release binds both ways: declarations stamped with
    /// the manifest's release (or neither stamped nor recorded) are bound; a
    /// stamp the manifest lacks, a release the stamp lacks, or another
    /// approver or date is refused, naming the account, and the opener then
    /// opens nothing with LIVE_SAME_PRINCIPAL_UNBOUND.
    #[test]
    fn the_same_principal_release_binds_every_declaration_to_the_manifest() {
        let release = crate::safety::LiveSamePrincipal {
            approved_by: "정민".into(),
            decided_on: "2026-10-25".into(),
        };
        let mut stamped = decl();
        stamped.same_principal = Some(release.clone());
        assert!(same_principal_bound(None, &[decl()]).is_ok());
        assert!(same_principal_bound(Some(&release), &[stamped.clone()]).is_ok());
        assert!(same_principal_bound(Some(&release), &[]).is_ok());
        let unstamped = same_principal_bound(Some(&release), &[decl()]).unwrap_err();
        assert!(unstamped.contains("KR-LIVE-1"), "{unstamped}");
        assert!(same_principal_bound(None, &[stamped.clone()]).is_err());
        let other = crate::safety::LiveSamePrincipal {
            decided_on: "2026-10-26".into(),
            ..release.clone()
        };
        assert!(same_principal_bound(Some(&other), &[stamped]).is_err());
        let mut opener = live_opener(
            true,
            Err(unstamped),
            Ok("S-1-5-21-1-2-3-1001".to_string()),
            Ok(()),
            LiveOpenerContext::default(),
        );
        let refused = match opener.open(&decl()) {
            Err(why) => why,
            Ok(_) => panic!("a live venue must not open under an unbound release"),
        };
        let expected = if TOSS_LIVE_LINKED {
            LIVE_SAME_PRINCIPAL_UNBOUND
        } else {
            LIVE_CLIENT_ABSENT
        };
        assert_eq!(refused.code, expected, "{refused:?}");
    }

    /// HIGH-1: an identity declared but not held opens nothing — the venue
    /// is DISABLED with its own code, no env file read.
    #[test]
    fn the_live_opener_refuses_an_identity_not_held() {
        let mut opener = live_opener(
            true,
            Ok(()),
            Err("another principal".to_string()),
            Ok(()),
            LiveOpenerContext::default(),
        );
        let refused = match opener.open(&decl()) {
            Err(why) => why,
            Ok(_) => panic!("a live venue must not open as another principal"),
        };
        let expected = if TOSS_LIVE_LINKED {
            LIVE_IDENTITY_MISMATCH
        } else {
            LIVE_CLIENT_ABSENT
        };
        assert_eq!(refused.code, expected, "{refused:?}");
        let pin = crate::cutover::LiveIdentityPin {
            runtime_sid: "S-1-5-21-1-2-3-1001".to_string(),
            live_execd_sid: "S-1-5-21-1-2-3-999999".to_string(),
        };
        let declared = DeclaredLiveIdentity {
            execd_sid: "S-1-5-21-1-2-3-999999",
            runtime_sid: "S-1-5-21-1-2-3-1001",
        };
        assert!(
            live_identity(None, Some(&pin)).is_err(),
            "nothing declared, nothing held"
        );
        // Re-audit 1c: no pin, or a command line apart from the pin, is refused
        // before the token is read.
        let unpinned = live_identity(Some(declared), None).unwrap_err();
        assert!(unpinned.contains("pins no live_identity"), "{unpinned}");
        let other_execd = live_identity(
            Some(DeclaredLiveIdentity {
                execd_sid: "S-1-5-21-1-2-3-888888",
                ..declared
            }),
            Some(&pin),
        )
        .unwrap_err();
        assert!(other_execd.contains("--execd-sid"), "{other_execd}");
        let other_runtime = live_identity(
            Some(DeclaredLiveIdentity {
                runtime_sid: "S-1-5-21-1-2-3-777777",
                ..declared
            }),
            Some(&pin),
        )
        .unwrap_err();
        assert!(other_runtime.contains("--runtime-sid"), "{other_runtime}");
        // Whatever this test runs as, it is not this principal.
        assert!(live_identity(Some(declared), Some(&pin)).is_err());
    }

    /// Re-audit 1b: inputs another principal may write open nothing — the
    /// venue is DISABLED with its own code, the path and principal named, no
    /// env file read.
    #[test]
    fn the_live_opener_refuses_writable_inputs() {
        let why = "stockctl.toml may be written by another principal (S-1-5-11)";
        let mut opener = live_opener(
            true,
            Ok(()),
            Ok("S-1-5-21-1-2-3-1001".to_string()),
            Err(why.to_string()),
            LiveOpenerContext::default(),
        );
        let refused = match opener.open(&decl()) {
            Err(why) => why,
            Ok(_) => panic!("a live venue must not open over writable inputs"),
        };
        if TOSS_LIVE_LINKED {
            assert_eq!(refused.code, LIVE_INPUT_WRITABLE, "{refused:?}");
            assert!(refused.detail.contains("S-1-5-11"), "{refused:?}");
        } else {
            assert_eq!(refused.code, LIVE_CLIENT_ABSENT, "{refused:?}");
        }
    }

    /// Re-audit 1b: what the live execd judges — its image and every file the
    /// boot reads, with each one's directory, each once.
    #[test]
    fn the_live_inputs_are_every_file_that_decides_and_its_directory() {
        let root = PathBuf::from(if cfg!(windows) { "C:/stock" } else { "/stock" });
        let inputs = live_inputs(
            &root.join("bin").join("stock-execd-live.exe"),
            Some(&root.join("deploy").join("stockctl.toml")),
            &root.join("deploy").join("shadow_config.json"),
            &root.join("deploy").join("host_deployment.json"),
            &root.join("state"),
        );
        let has = |path: PathBuf, directory: bool| {
            inputs
                .iter()
                .any(|input| input.path == path && input.directory == directory)
        };
        assert!(has(root.join("bin").join("stock-execd-live.exe"), false));
        assert!(has(root.join("bin"), true));
        assert!(has(root.join("deploy").join("stockctl.toml"), false));
        assert!(has(root.join("deploy").join("shadow_config.json"), false));
        assert!(has(root.join("deploy").join("host_deployment.json"), false));
        assert!(has(root.join("deploy"), true));
        assert!(has(root.join("state"), true));
        for name in [
            "human.sqlite",
            "human.sqlite-wal",
            "human.sqlite-shm",
            "runtime.sqlite",
            "runtime.sqlite-wal",
            "runtime.sqlite-shm",
        ] {
            assert!(
                inputs
                    .iter()
                    .any(|input| input.path == root.join("state").join(name) && input.optional),
                "{name}: {inputs:?}"
            );
        }
        let mut paths: Vec<(&PathBuf, bool)> = inputs
            .iter()
            .map(|input| (&input.path, input.directory))
            .collect();
        let all = paths.len();
        paths.dedup();
        assert_eq!(paths.len(), all, "each input once");
        // Adopted: the cold-boot inventory stockctl hands down decides whether
        // it comes up, and its cutover read it - judged, and not optional.
        let handoff = crate::supervisor::handoff::path(&root.join("state"));
        assert!(
            inputs
                .iter()
                .any(|input| input.path == handoff && !input.directory && !input.optional),
            "{inputs:?}"
        );
        // Not adopted: no stockctl.toml to judge, and no handed-down inventory
        // (a spawned execd takes its own).
        let plain = live_inputs(
            &root.join("bin").join("stock-execd-live.exe"),
            None,
            &root.join("deploy").join("shadow_config.json"),
            &root.join("deploy").join("host_deployment.json"),
            &root.join("state"),
        );
        assert!(
            !plain
                .iter()
                .any(|input| input.path.ends_with("stockctl.toml"))
        );
        assert!(
            !plain.iter().any(|input| input.path == handoff),
            "{plain:?}"
        );
        // Owner decision 7: the isolated paper execd's are the same list with
        // the runtime database it reads alone - no live ON ledger.
        let paper = paper_inputs(
            &root.join("bin").join("stock-execd.exe"),
            Some(&root.join("deploy").join("stockctl.toml")),
            &root.join("deploy").join("shadow_config.json"),
            &root.join("deploy").join("host_deployment.json"),
            &root.join("state"),
        );
        let paper_has = |path: PathBuf| paper.iter().any(|input| input.path == path);
        assert!(paper_has(root.join("bin").join("stock-execd.exe")));
        assert!(paper_has(root.join("bin")));
        assert!(paper_has(root.join("deploy").join("stockctl.toml")));
        assert!(paper_has(root.join("deploy").join("host_deployment.json")));
        assert!(paper_has(root.join("state")));
        assert!(
            paper_has(handoff.clone()),
            "the adopted paper execd's handed-down inventory: {paper:?}"
        );
        for name in ["runtime.sqlite", "runtime.sqlite-wal", "runtime.sqlite-shm"] {
            assert!(paper_has(root.join("state").join(name)), "{name}");
        }
        assert!(
            !paper
                .iter()
                .any(|input| input.path.to_string_lossy().contains("human.sqlite")),
            "{paper:?}"
        );
    }

    /// Re-audit 1b: an input only the allowed principals may write passes; a
    /// write grant to another principal — on the file, on its directory, or
    /// one a file created in the directory would inherit — is refused naming
    /// the path and the principal, and a missing optional file is judged by
    /// its directory.
    #[cfg(windows)]
    #[test]
    fn an_input_another_principal_may_write_is_refused() {
        let own = stock_ipc::windows::process_user_sid(None).unwrap();
        let dir = std::env::temp_dir().join(format!("live-input-acl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let icacls = |path: &Path, args: &[&str]| {
            let status = std::process::Command::new("icacls")
                .arg(path)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "icacls {} {args:?}", path.display());
        };
        // The directory: inheritance off, this principal alone (the runtime's
        // place in the allowlist), its files inheriting the same.
        icacls(&dir, &["/inheritance:r"]);
        icacls(&dir, &["/grant:r", &format!("*{own}:(OI)(CI)F")]);
        icacls(&dir, &["/setowner", &format!("*{own}")]);
        let file = dir.join("stockctl.toml");
        std::fs::write(&file, "[live_execd]\n").unwrap();
        icacls(&file, &["/setowner", &format!("*{own}")]);
        let inputs = [
            LiveInput {
                path: dir.clone(),
                directory: true,
                optional: false,
            },
            LiveInput {
                path: file.clone(),
                directory: false,
                optional: false,
            },
            LiveInput {
                path: dir.join("human.sqlite-wal"),
                directory: false,
                optional: true,
            },
        ];
        assert_eq!(live_inputs_unwritable(&inputs, &own), Ok(()));
        // Read for everybody is no write.
        icacls(&file, &["/grant", "*S-1-1-0:R"]);
        assert_eq!(live_inputs_unwritable(&inputs, &own), Ok(()));
        // Everybody may modify the file: refused, naming both.
        icacls(&file, &["/grant", "*S-1-1-0:M"]);
        let refused = live_inputs_unwritable(&inputs, &own).unwrap_err();
        assert!(
            refused.contains("S-1-1-0") && refused.contains("stockctl.toml"),
            "{refused}"
        );
        icacls(&file, &["/remove:g", "*S-1-1-0"]);
        assert_eq!(live_inputs_unwritable(&inputs, &own), Ok(()));
        // A file created in the directory would inherit modify: refused too.
        icacls(&dir, &["/grant", "*S-1-1-0:(OI)(IO)M"]);
        let refused = live_inputs_unwritable(&inputs[..1], &own).unwrap_err();
        assert!(refused.contains("S-1-1-0"), "{refused}");
        icacls(&dir, &["/remove:g", "*S-1-1-0"]);
        // Authenticated Users may add files to the directory: refused.
        icacls(&dir, &["/grant", "*S-1-5-11:(AD)"]);
        let refused = live_inputs_unwritable(&inputs[..1], &own).unwrap_err();
        assert!(refused.contains("S-1-5-11"), "{refused}");
        icacls(&dir, &["/remove:g", "*S-1-5-11"]);
        // Another runtime principal: this one is not allowed, and it owns them.
        assert!(live_inputs_unwritable(&inputs, "S-1-5-21-1-2-3-999999").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Re-audit 3: two accounts of one client id — by the credentials'
    /// fingerprint, whatever their env files — open only through one token
    /// cache directory; another client id shares nothing.
    #[test]
    fn accounts_of_one_client_id_open_only_through_one_token_cache() {
        let shared = PathBuf::from(if cfg!(windows) {
            "C:/stock/state/toss_token"
        } else {
            "/stock/state/toss_token"
        });
        let fingerprint = "0123456789abcdef";
        let mut opened = BTreeMap::new();
        opened.insert(
            "KR-LIVE-1".to_string(),
            (fingerprint.to_string(), Some(shared.clone())),
        );
        let us = |token_cache_dir: Option<PathBuf>| LiveVenueDecl {
            account_id: "US-LIVE-1".to_string(),
            market: MarketId::Us,
            currency: "USD".to_string(),
            token_cache_dir,
            ..decl()
        };
        assert_eq!(
            token_cache_split(&opened, &us(Some(shared.clone())), fingerprint),
            Ok(())
        );
        let split =
            token_cache_split(&opened, &us(Some(shared.join("other"))), fingerprint).unwrap_err();
        assert_eq!(split.code, LIVE_TOKEN_CACHE_SPLIT);
        assert!(split.detail.contains("KR-LIVE-1"), "{split:?}");
        assert!(token_cache_split(&opened, &us(None), fingerprint).is_err());
        // Another client id: nothing is shared.
        assert_eq!(
            token_cache_split(&opened, &us(None), "fedcba9876543210"),
            Ok(())
        );
    }

    /// Re-audit 3: a token cache directory another principal may write is
    /// refused, naming it; one only the allowed principals may write passes.
    #[cfg(windows)]
    #[test]
    fn a_token_cache_directory_another_principal_may_write_is_refused() {
        let own = stock_ipc::windows::process_user_sid(None).unwrap();
        let dir = std::env::temp_dir().join(format!("live-cache-acl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let icacls = |args: &[&str]| {
            let status = std::process::Command::new("icacls")
                .arg(&dir)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "icacls {args:?}");
        };
        icacls(&["/inheritance:r"]);
        icacls(&["/grant:r", &format!("*{own}:(OI)(CI)F")]);
        icacls(&["/setowner", &format!("*{own}")]);
        assert_eq!(directory_unwritable(&dir, &[own.as_str()]), Ok(()));
        icacls(&["/grant", "*S-1-5-32-545:(OI)(CI)M"]);
        let refused = directory_unwritable(&dir, &[own.as_str()]).unwrap_err();
        assert!(refused.contains("S-1-5-32-545"), "{refused}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// HIGH-1: the env file's readers. A file only this process's principal
    /// may read passes; one a broad principal may read is refused.
    #[cfg(windows)]
    #[test]
    fn an_env_file_readable_by_others_is_refused() {
        let own = stock_ipc::windows::process_user_sid(None).unwrap();
        let dir = std::env::temp_dir().join(format!("live-env-acl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("toss-live.env");
        std::fs::write(&path, "TOSS_CLIENT_ID=x\n").unwrap();
        let icacls = |args: &[&str]| {
            let status = std::process::Command::new("icacls")
                .arg(&path)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "icacls {args:?}");
        };
        // Private: inheritance off, this principal alone.
        icacls(&["/inheritance:r"]);
        icacls(&["/grant:r", &format!("*{own}:F")]);
        icacls(&["/setowner", &format!("*{own}")]);
        assert_eq!(env_file_private(&path, &own), Ok(()));
        // Everyone may read it: refused, naming the principal.
        icacls(&["/grant", "*S-1-1-0:R"]);
        let refused = env_file_private(&path, &own).unwrap_err();
        assert!(refused.contains("S-1-1-0"), "{refused}");
        // Another principal than the one this process runs as: refused.
        icacls(&["/remove:g", "*S-1-1-0"]);
        assert!(env_file_private(&path, "S-1-5-21-1-2-3-999999").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The live execd task's one fixed argument becomes exactly the argv
    /// stockctl would have spawned; anything else passes unchanged.
    #[test]
    fn the_task_argument_reads_the_live_execd_table() {
        let dir = std::env::temp_dir().join(format!("live-argv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = if cfg!(windows) {
            "C:/stock/state/live-execd"
        } else {
            "/stock/state/live-execd"
        };
        let file = dir.join("stockctl.toml");
        std::fs::write(
            &file,
            format!(
                "[live_execd]\nstate_dir = '{state}'\nargs = [\"--execd-role\", \"live\"]\n\
                 task = '\\STOCK\\STOCK Live execd'\npipe_namespace = \"stock-live\"\n\
                 sid = \"S-1-5-21-1-2-3-1002\"\n"
            ),
        )
        .unwrap();
        let path = file.to_str().unwrap().to_owned();
        let (argv, adopted) =
            adopted_argv(vec!["--stockctl-config".to_owned(), path.clone()], true).unwrap();
        assert!(adopted);
        assert_eq!(argv, [state, "--execd-role", "live"]);
        // Anything else: unchanged, not adopted.
        let plain = vec![state.to_owned(), "--execd-role".to_owned()];
        assert_eq!(adopted_argv(plain.clone(), true).unwrap(), (plain, false));
        // The flag beside another argument, or a file without the table.
        assert!(
            adopted_argv(
                vec![
                    "--stockctl-config".to_owned(),
                    path.clone(),
                    "--execd-role".to_owned()
                ],
                true
            )
            .is_err()
        );
        // The Shadow / paper image reads [execd_task], which this file has not.
        let refused = adopted_argv(vec!["--stockctl-config".to_owned(), path], false)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("[execd_task]"), "{refused}");
        std::fs::write(&file, "").unwrap();
        assert!(
            adopted_argv(
                vec![
                    "--stockctl-config".to_owned(),
                    file.to_str().unwrap().to_owned()
                ],
                true
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Owner decision 7: `stock-execd.exe --stockctl-config <file>` — the
    /// isolated paper execd's task — becomes exactly the argv stockctl would
    /// have spawned it with (`execd_state_dir`, then `execd_args`), and only
    /// while the file carries `[execd_task]`: without it (a deployment that
    /// spawns execd, `isolated_service_identity = false`) it is refused.
    #[test]
    fn the_task_argument_reads_execds_own_table_only_when_it_is_adopted() {
        let dir = std::env::temp_dir().join(format!("paper-argv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = if cfg!(windows) {
            "C:/stock/state/paper-execd"
        } else {
            "/stock/state/paper-execd"
        };
        let spawned = format!(
            "execd_args = [\"--shared-state\", \"C:/stock/state\"]\nexecd_state_dir = '{state}'\n"
        );
        let file = dir.join("stockctl.toml");
        let path = file.to_str().unwrap().to_owned();
        let argv = || vec!["--stockctl-config".to_owned(), path.clone()];
        std::fs::write(&file, &spawned).unwrap();
        let refused = adopted_argv(argv(), false).unwrap_err().to_string();
        assert!(refused.contains("no [execd_task] table"), "{refused}");
        std::fs::write(
            &file,
            format!(
                "{spawned}\n[execd_task]\ntask = '\\STOCK\\STOCK Paper execd'\n\
                 pipe_namespace = \"stock\"\nsid = \"S-1-5-21-1-2-3-1002\"\n"
            ),
        )
        .unwrap();
        let (assembled, adopted) = adopted_argv(argv(), false).unwrap();
        assert!(adopted);
        assert_eq!(assembled, [state, "--shared-state", "C:/stock/state"]);
        // The live image does not take execd's table.
        assert!(adopted_argv(argv(), true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_role_spellings() {
        assert_eq!(ExecdRole::parse("live"), Some(ExecdRole::Live));
        assert_eq!(ExecdRole::parse("SHADOW"), Some(ExecdRole::Shadow));
        assert_eq!(ExecdRole::parse("paper"), None);
        assert_eq!(ExecdRole::default(), ExecdRole::Shadow);
        assert_eq!(ExecdRole::Live.code(), "LIVE");
    }

    /// The live role runs on the live image only, and the live image runs it
    /// only: the inventory tells the two execds apart by image name.
    #[test]
    fn the_live_role_and_the_live_image_go_together() {
        assert_eq!(
            role_for_image(ExecdRole::Live, true).ok(),
            Some(ExecdRole::Live)
        );
        assert_eq!(
            role_for_image(ExecdRole::Shadow, false).ok(),
            Some(ExecdRole::Shadow)
        );
        assert!(role_for_image(ExecdRole::Live, false).is_err());
        assert!(role_for_image(ExecdRole::Shadow, true).is_err());
        assert!(crate::cutover::is_live_execd_image(Path::new(
            "C:/stock/bin/stock-execd-live.exe"
        )));
        assert!(!crate::cutover::is_live_execd_image(Path::new(
            "C:/stock/bin/stock-execd.exe"
        )));
        assert_eq!(
            live_session_id("stock-host.execution.v1"),
            "stock-host.execution.v1.live"
        );
    }

    fn status(account: &str) -> LiveVenueStatus {
        LiveVenueStatus::disabled(account, LIVE_CLIENT_ABSENT, "built without toss-live")
    }

    fn at(unix_ns: i64) -> Time {
        Time {
            monotonic_ns: unix_ns,
            unix_ns,
        }
    }

    /// A broker answer's instant alone is no change (no line), a changed
    /// approval is; the file is restated on a change and on its heartbeat.
    #[test]
    fn the_status_log_and_file_follow_changes_and_the_heartbeat() {
        let mut log = LiveVenueLog::new();
        let first = status("KR-LIVE-1");
        assert_eq!(
            log.step(std::slice::from_ref(&first), at(1)).unwrap().len(),
            1
        );
        let mut answered = first.clone();
        answered.account_answered_at_ns = Some(5);
        answered.orders_listed_at_ns = Some(6);
        assert!(log.step(&[answered.clone()], at(2)).unwrap().is_empty());
        let mut on = answered;
        on.approval = "ON";
        on.approval_command_id = Some("CMD-1".to_string());
        on.approval_since_ns = Some(7);
        let lines = log.step(&[on.clone()], at(3)).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains("\"event\":\"LIVE_VENUE_STATUS\""),
            "{}",
            lines[0]
        );
        assert!(lines[0].contains("CMD-1"), "{}", lines[0]);

        let dir =
            std::env::temp_dir().join(format!("live-status-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = LiveStatusFile::new(&dir);
        assert_eq!(file.step(&[on.clone()], false, at(10)), None);
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(LIVE_STATUS_FILE)).unwrap()).unwrap();
        assert_eq!(written["schema"], LIVE_STATUS_SCHEMA);
        assert_eq!(written["produced_at_ns"], 10);
        assert_eq!(written["venues"][0]["approval_command_id"], "CMD-1");
        assert_eq!(written["venues"][0]["approval_since_ns"], 7);
        // The field the desk reads (`approval_reason_code`): null when ON.
        assert_eq!(
            written["venues"][0]["approval_code"],
            serde_json::Value::Null
        );
        // Nothing changed and the heartbeat not due: not written.
        assert_eq!(file.step(&[on.clone()], false, at(11)), None);
        let again: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(LIVE_STATUS_FILE)).unwrap()).unwrap();
        assert_eq!(again["produced_at_ns"], 10);
        // The heartbeat restates it.
        assert_eq!(
            file.step(&[on], false, at(10 + LIVE_STATUS_HEARTBEAT_NS)),
            None
        );
        let beat: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(LIVE_STATUS_FILE)).unwrap()).unwrap();
        assert_eq!(beat["produced_at_ns"], 10 + LIVE_STATUS_HEARTBEAT_NS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DESK-1101 P3-5: the caps' figures and instants moving with an account answer — the
    /// basis, its instant, the USD/KRW rate and its instant — are no change (no line); the
    /// caps' form, a refusal's code, and the account truth are. The file is restated on what
    /// it was before: the rate and its instant are a change for it, the basis is not.
    #[test]
    fn the_caps_figures_and_the_rate_alone_write_no_status_line() {
        let caps = |at: i64, rate: &str| crate::execution::toss_venue::LiveCapsStatus {
            money_scale: 4,
            per_order_ppm: Some(300_000),
            daily_ppm: Some(1_000_000),
            basis_raw: Some(156_993 + at),
            basis_as_of_ns: Some(at),
            per_order_raw: Some(47_097),
            daily_raw: Some(156_993),
            daily_sent_raw: Some(0),
            daily_shared_with: Vec::new(),
            usd_krw: Some(rate.to_string()),
            usd_krw_at_ns: Some(at),
            refused_code: None,
            refused_detail: None,
        };
        let with = |at: i64, rate: &str| {
            let mut status = status("US-LIVE-1");
            status.account_answered_at_ns = Some(at);
            status.account_truth = Some(stock_domain::quality::Quality::Healthy);
            status.caps = Some(caps(at, rate));
            status
        };
        let mut log = LiveVenueLog::new();
        assert_eq!(log.step(&[with(1, "1338.4")], at(1)).unwrap().len(), 1);
        assert!(
            log.step(&[with(2, "1338.4")], at(2)).unwrap().is_empty(),
            "the rate's instant alone"
        );
        assert!(
            log.step(&[with(3, "1339.1")], at(3)).unwrap().is_empty(),
            "the rate moving"
        );
        let mut stale = with(4, "1339.1");
        stale.account_truth = Some(stock_domain::quality::Quality::Stale);
        assert_eq!(log.step(&[stale], at(4)).unwrap().len(), 1, "truth STALE");
        let mut refused = with(5, "1339.1");
        refused.account_truth = Some(stock_domain::quality::Quality::Stale);
        if let Some(caps) = refused.caps.as_mut() {
            caps.refused_code = Some("LIVE_CAP_BASIS_MISSING");
        }
        assert_eq!(log.step(&[refused], at(5)).unwrap().len(), 1, "a refusal");
        let mut form = with(6, "1339.1");
        form.account_truth = Some(stock_domain::quality::Quality::Stale);
        if let Some(caps) = form.caps.as_mut() {
            caps.refused_code = Some("LIVE_CAP_BASIS_MISSING");
            caps.per_order_ppm = Some(200_000);
        }
        assert_eq!(log.step(&[form], at(6)).unwrap().len(), 1, "the form");

        // The file's own change test keeps the rate.
        let mut filed = LiveVenueLog::new();
        let first = filed.step_with_file(&[with(1, "1338.4")], at(1)).unwrap();
        assert_eq!((first.0.len(), first.1), (1, true));
        let mut basis = with(1, "1338.4");
        basis.account_answered_at_ns = Some(9);
        if let Some(caps) = basis.caps.as_mut() {
            caps.basis_raw = Some(1);
            caps.basis_as_of_ns = Some(9);
        }
        let quiet = filed.step_with_file(&[basis], at(2)).unwrap();
        assert_eq!((quiet.0.len(), quiet.1), (0, false), "the basis alone");
        let rate = filed.step_with_file(&[with(3, "1339.1")], at(3)).unwrap();
        assert_eq!((rate.0.len(), rate.1), (0, true), "the rate: a file");
    }

    /// Re-audit 4: a forced stop records the BUYs the status file states — or
    /// that they are unknown — and the next boot states the record once.
    #[test]
    fn a_forced_stop_is_recorded_and_stated_once_at_the_next_boot() {
        let dir =
            std::env::temp_dir().join(format!("live-forced-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        // No status file: unknown, and recorded as such.
        let line = record_forced_stop(&dir, "stockctl", 7);
        assert!(
            line.contains("LIVE_EXECD_FORCED_STOP") && line.contains("does not read"),
            "{line}"
        );
        assert!(!live_buy_cancel_in_flight(&dir));
        // A status file stating a BUY whose cancel is in flight.
        let mut status = LiveVenueStatus::disabled("KR-LIVE-1", LIVE_CLIENT_ABSENT, "x");
        status.working_buys = vec![crate::execution::toss_venue::LiveWorkingBuy {
            intent_id: "t-1".to_string(),
            order_id: Some("toss:ord-1".to_string()),
            state: "PENDING_CANCEL",
            cancel_sent: true,
        }];
        let mut file = LiveStatusFile::new(&dir);
        assert_eq!(file.step(&[status], true, at(1)), None);
        assert!(live_buy_cancel_in_flight(&dir));
        let line = record_forced_stop(&dir, "stockctl", 8);
        assert!(line.contains("t-1") && line.contains("KR-LIVE-1"), "{line}");
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(LIVE_FORCED_STOP_FILE)).unwrap())
                .unwrap();
        assert_eq!(record["schema"], LIVE_FORCED_STOP_SCHEMA);
        assert_eq!(record["working_buys"][0]["intent_id"], "t-1");
        // The next boot states it, once.
        let stated = adopt_forced_stop(&dir, 9).expect("stated");
        assert!(
            stated.contains("LIVE_FORCED_STOP_RECORD") && stated.contains("t-1"),
            "{stated}"
        );
        assert_eq!(adopt_forced_stop(&dir, 10), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Safety audit #6 MED-2 (lead 2026-10-15): a stop waits on a take-profit
    /// touch order whose cancel is in flight, and on a backup stop not yet
    /// placed again after one, as on a BUY's cancel; forced all the same, it
    /// records both beside the BUYs.
    #[test]
    fn a_forced_stop_waits_on_and_records_touch_orders_and_backups_to_restore() {
        let dir =
            std::env::temp_dir().join(format!("live-touch-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = LiveStatusFile::new(&dir);
        // Nothing working: nothing to wait on.
        let quiet = LiveVenueStatus::disabled("KR-LIVE-1", LIVE_CLIENT_ABSENT, "x");
        assert_eq!(file.step(std::slice::from_ref(&quiet), true, at(1)), None);
        assert!(!live_touch_cancel_in_flight(&dir));
        // A touch order whose cancel is in flight.
        let mut touching = quiet.clone();
        touching.working_touch_orders = vec![crate::execution::toss_venue::LiveWorkingTouchOrder {
            intent_id: "pm:lot-1:HUMAN_TP:1".to_string(),
            order_id: Some("toss:ord-tp".to_string()),
            state: "ACK",
            cancel_sent: true,
        }];
        assert_eq!(file.step(&[touching], true, at(2)), None);
        assert!(live_touch_cancel_in_flight(&dir));
        assert!(!live_buy_cancel_in_flight(&dir));
        // Its row ended it; the backup stop is not placed again yet — stated
        // with its lots and backup row (safety audit #7 follow-up 3).
        let mut restoring = quiet;
        restoring.backup_restore_pending = vec![crate::execution::toss_venue::BackupRestoreWait {
            account_id: "KR-LIVE-1".to_string(),
            symbol: "005930".to_string(),
            since_ns: 3,
            lots: vec![crate::execution::toss_venue::BackupRestoreLot {
                lot_key: "pos-1".to_string(),
                qty: "100".to_string(),
                stop: "70000".to_string(),
            }],
            backup: Some("WATCHING 40 share(s), trigger 67900".to_string()),
        }];
        assert_eq!(file.step(&[restoring], true, at(3)), None);
        assert!(live_touch_cancel_in_flight(&dir));
        let line = record_forced_stop(&dir, "stockctl", 4);
        assert!(
            line.contains("005930") && line.contains("KR-LIVE-1") && line.contains("pos-1"),
            "{line}"
        );
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(LIVE_FORCED_STOP_FILE)).unwrap())
                .unwrap();
        let restore = &record["backup_restore_pending"][0];
        assert_eq!(restore["symbol"], "005930");
        assert_eq!(restore["account_id"], "KR-LIVE-1");
        assert_eq!(restore["lots"][0]["lot_key"], "pos-1");
        assert_eq!(restore["lots"][0]["qty"], "100");
        assert_eq!(restore["lots"][0]["stop"], "70000");
        assert_eq!(restore["backup"], "WATCHING 40 share(s), trigger 67900");
        assert_eq!(record["working_touch_orders"], serde_json::json!([]));
        assert_eq!(record["working_buys"], serde_json::json!([]));
        assert_eq!(record["touch_unknown_reason"], serde_json::Value::Null);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The backup stops' producer hands nothing on a read that fails, and
    /// says so once.
    #[test]
    fn an_unreadable_runtime_file_hands_no_lots() {
        let missing = std::env::temp_dir().join(format!(
            "live-protection-{}-{}/runtime.sqlite",
            std::process::id(),
            line!()
        ));
        let mut reader = LiveProtectionReader::new(&missing, vec!["KR-LIVE-1".to_string()]);
        let (lots, line) = reader.step(at(1));
        assert!(lots.is_empty());
        assert!(line.is_some_and(|line| line.contains("LIVE_PROTECTION_UNREAD")));
        // Not due again yet: nothing read, nothing said.
        assert_eq!(reader.step(at(2)), (Vec::new(), None));
        // Due again, the same failure: not said twice.
        let (lots, line) = reader.step(at(2 + LIVE_PROTECTION_READ_NS));
        assert!(lots.is_empty());
        assert_eq!(line, None);
    }
}
