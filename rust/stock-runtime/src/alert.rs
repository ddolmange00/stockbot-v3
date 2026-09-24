//! Durable alerts and the incident they belong to
//! (`plan/impl/IMP-60-HUMAN-OPS.md` §12, §13, `aibrain/intake/IN-0038.md`,
//! `plan/OPS.md` OPS-17).
//!
//! An alert here is not a copy of a log line. §12 makes it a durable row that
//! outlives every attempt to deliver it, and this module is built around the
//! two sentences that follow from that:
//!
//! * **"Telegram 은 sink."** [`AlertLedger`] never calls one. Delivery is
//!   something the executable does *after* the row exists, and the only thing
//!   this kernel records about it is that an attempt failed
//!   ([`AlertLedger::mark_sink_failed`]).
//! * **"전송 실패로 AlertRecord 삭제 금지."** There is no delete. The ledger
//!   exposes no `remove`, no `clear` and no `&mut AlertRecord`, so a delivery
//!   failure has nowhere to turn into a lost alert. A storm of a thousand
//!   identical events is one row with `count == 1000`
//!   (`IMP-60` Acceptance "alert storm dedup"), not a thousand rows and not one
//!   row that replaced the last.
//!
//! `IN-0038`'s other three axes — "fingerprint + cooldown 으로 dedup",
//! "escalation timeout" and "alert storm budget" — are [`AlertPolicy`]. The
//! storm budget is **derived from the nine axes §12 already stores** (how many
//! rows were born in the current window), so [`AlertLedger::admit`] restores it
//! exactly. The other two need what §12 does not store — when a row was last
//! delivered, and when its current run of recurrences began — and keep it
//! beside the rows, in memory, the way failed deliveries are kept. A restart
//! therefore restores them conservatively rather than exactly: it may hold a
//! reminder back by one cooldown or start an escalation over, and it can never
//! deliver twice inside a cooldown or page on a cause that has only just come
//! back ([`AlertLedger::admit`]).
//!
//! §13's incident is the other half: [`IncidentFsm`] walks
//! `Detected → Contained → Recovering → Resolved → Reviewed`, and the last step
//! is the one that cannot be taken by asserting it. [`ReviewGate`] must carry
//! all three §13 artefacts — the regression/fault fixture, the evidence bundle
//! and the root invariant gap — or the incident stays `Resolved`. "We looked at
//! it" is not a review.
//!
//! Purity matches the rest of the crate: no clock, no I/O, no floating point.
//! Every instant arrives as an explicit `now_ns` argument, and an instant that
//! runs backwards is a refusal ([`RuntimeError::ClockRegression`]) rather than a
//! negative age — the same rule `stock_domain::sqlite::LeasePolicy::age_ns`
//! applies to the writer lease.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::error::RuntimeError;
use crate::tape::framed;

/// Rule id that leads every [`AlertId`] derivation.
///
/// The id is derived from the fingerprint rather than minted, because §12's
/// dedup rule already says there is exactly one row per fingerprint. Changing
/// the framing or this string changes every derived id, so two rules can never
/// collide on one alert.
pub const ALERT_ID_RULE_ID: &str = "alert_id.v1";

/// The nine axes of §12's `Alert`, as they are serialized.
///
/// Exported so a golden can assert that the durable shape is exactly §12's
/// list — a tenth axis added here and forgotten in the document is how a record
/// contract drifts.
pub const ALERT_RECORD_AXES: [&str; 9] = [
    "alert_id",
    "fingerprint",
    "severity",
    "incident_id",
    "first_seen_ns",
    "last_seen_ns",
    "count",
    "state",
    "evidence_refs",
];

/// Rejects a blank or whitespace-only value.
fn non_blank(field: &str, value: String) -> Result<String, RuntimeError> {
    if value.trim().is_empty() {
        return Err(RuntimeError::invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// Rejects anything that is not 64 lower-case hex characters.
fn sha256_hex(field: &str, value: String) -> Result<String, RuntimeError> {
    let looks_right = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !looks_right {
        return Err(RuntimeError::invalid(
            field,
            "must be 64 lower-case hex characters",
        ));
    }
    Ok(value)
}

/// Rejects a negative instant.
fn unix_ns(field: &str, value: i64) -> Result<i64, RuntimeError> {
    if value < 0 {
        return Err(RuntimeError::invalid(
            field,
            "must be a unix instant at or after the epoch",
        ));
    }
    Ok(value)
}

/// A reference to the evidence behind a statement — a log span, a tape step, a
/// reconcile report, a capability reading.
///
/// It is a reference and never the evidence itself: `IMP-CODE-RULES` §9 keeps
/// credentials and raw payloads out of anything that can be routed to an
/// operator surface, and a reference can be resolved by someone with the right
/// to read it.
///
/// Shared with [`crate::lifecycle`], which uses the same type for the evidence a
/// readiness condition stands on, so the crate has one spelling of "here is
/// where you can check this".
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct EvidenceRef(String);

impl EvidenceRef {
    /// Rejects a blank reference.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when the reference is blank.
    pub fn new(value: impl Into<String>) -> Result<EvidenceRef, RuntimeError> {
        Ok(EvidenceRef(non_blank("EvidenceRef", value.into())?))
    }

    /// The validated reference.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for EvidenceRef {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        EvidenceRef::new(value)
    }
}

impl core::fmt::Display for EvidenceRef {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The root cause an alert is grouped by (`IN-0038`: "같은 root cause 의 반복
/// 알림은 fingerprint + cooldown 으로 dedup 하고 count 를 누적").
///
/// The kernel does not compute it — what makes two failures "the same cause" is
/// a producer's judgement, and pretending to derive it from a message string is
/// how a storm splits into a thousand near-identical rows.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct Fingerprint(String);

impl Fingerprint {
    /// Rejects a blank fingerprint.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when the fingerprint is blank.
    pub fn new(value: impl Into<String>) -> Result<Fingerprint, RuntimeError> {
        Ok(Fingerprint(non_blank("Fingerprint", value.into())?))
    }

    /// The validated fingerprint.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Fingerprint {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Fingerprint::new(value)
    }
}

impl core::fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identity of one §13 incident. Several fingerprints can point at one incident
/// — that is what "provider flapping 은 하나의 incident 로 묶고" (`IN-0038`)
/// means.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct IncidentId(String);

impl IncidentId {
    /// Rejects a blank id.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when the id is blank.
    pub fn new(value: impl Into<String>) -> Result<IncidentId, RuntimeError> {
        Ok(IncidentId(non_blank("IncidentId", value.into())?))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for IncidentId {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        IncidentId::new(value)
    }
}

impl core::fmt::Display for IncidentId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Which delivery channel an attempt was made on — `"TELEGRAM"`, `"UI"`, a
/// break-glass console.
///
/// A validated string rather than an enum: §12 names Telegram as *a* sink, and
/// closing the set here would mean this kernel has to be recompiled to record
/// that a channel it never heard of failed.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct SinkId(String);

impl SinkId {
    /// Rejects a blank sink id.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when the id is blank.
    pub fn new(value: impl Into<String>) -> Result<SinkId, RuntimeError> {
        Ok(SinkId(non_blank("SinkId", value.into())?))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SinkId {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        SinkId::new(value)
    }
}

impl core::fmt::Display for SinkId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identity of one alert row.
///
/// Derived from the fingerprint ([`AlertId::derive`]) rather than minted from a
/// counter or a clock: §12 keeps exactly one row per fingerprint, so a derived
/// id makes "which row does this event belong to?" answerable without a lookup
/// — and keeps this module free of the id generator a pure kernel cannot have.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct AlertId(String);

impl AlertId {
    /// Derives the id of the row a fingerprint belongs to.
    pub fn derive(fingerprint: &Fingerprint) -> AlertId {
        let mut buf = String::new();
        framed(&mut buf, ALERT_ID_RULE_ID);
        framed(&mut buf, fingerprint.as_str());
        AlertId(hex::encode(Sha256::digest(buf.as_bytes())))
    }

    /// Accepts a previously derived id.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for anything that is not 64 lower-case
    /// hex.
    pub fn parse(value: impl Into<String>) -> Result<AlertId, RuntimeError> {
        Ok(AlertId(sha256_hex("AlertId", value.into())?))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for AlertId {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        AlertId::parse(value)
    }
}

impl core::fmt::Display for AlertId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// How much attention an alert demands (`IN-0038`).
///
/// Ordered `INFO < WARN < CRITICAL < PAGING`, and the order is load-bearing:
/// [`AlertLedger::raise`] keeps the **highest** severity a fingerprint has ever
/// been raised at, so a late `INFO` repeat of a `CRITICAL` cause cannot quiet
/// the row. `IN-0038`'s acceptance is "CRITICAL 유실 0".
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Severity {
    /// Something happened worth recording. No action expected.
    #[serde(rename = "INFO")]
    Info,
    /// Something is off and someone should look before it matters.
    #[serde(rename = "WARN")]
    Warn,
    /// Trading correctness or safety is affected now.
    #[serde(rename = "CRITICAL")]
    Critical,
    /// Wake the operator.
    #[serde(rename = "PAGING")]
    Paging,
}

impl Severity {
    /// Every severity, calmest first.
    pub const ALL: [Severity; 4] = [
        Severity::Info,
        Severity::Warn,
        Severity::Critical,
        Severity::Paging,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Severity::Info => "INFO",
            Severity::Warn => "WARN",
            Severity::Critical => "CRITICAL",
            Severity::Paging => "PAGING",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no severity.
    pub fn from_code(code: &str) -> Result<Severity, RuntimeError> {
        Severity::ALL
            .into_iter()
            .find(|severity| severity.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for Severity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Where an alert stands with the operator (`IN-0038`: "operator ack, mute,
/// resolve 를 별도 상태로 기록하며 mute 가 safety action 을 비활성화하지 않는다").
///
/// Muting is a statement about *notification*, and this kernel has no safety
/// action to disable: the ladder that stops new risk is [`crate::pressure`], and
/// nothing here can reach it. That separation is the whole guarantee — a muted
/// alert is still a live row with a live severity.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum AlertState {
    /// Raised, nobody has looked yet.
    #[serde(rename = "OPEN")]
    Open,
    /// An operator has taken it.
    #[serde(rename = "ACKED")]
    Acked,
    /// Notification is suppressed. The row, the severity and the count keep
    /// moving.
    #[serde(rename = "MUTED")]
    Muted,
    /// The cause is believed gone. A recurrence reopens it
    /// ([`AlertLedger::raise`]).
    #[serde(rename = "RESOLVED")]
    Resolved,
}

impl AlertState {
    /// Every state, in declaration order.
    pub const ALL: [AlertState; 4] = [
        AlertState::Open,
        AlertState::Acked,
        AlertState::Muted,
        AlertState::Resolved,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            AlertState::Open => "OPEN",
            AlertState::Acked => "ACKED",
            AlertState::Muted => "MUTED",
            AlertState::Resolved => "RESOLVED",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no state.
    pub fn from_code(code: &str) -> Result<AlertState, RuntimeError> {
        AlertState::ALL
            .into_iter()
            .find(|state| state.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }

    /// Whether an operator may move an alert from `self` to `next`.
    ///
    /// Forward from `Open` into any of the three, and freely between `Acked`
    /// and `Muted`. `Resolved` is terminal **for the operator**: the only way
    /// out is a recurrence, which [`AlertLedger::raise`] performs, because
    /// silently reopening a resolved row by hand would lose the count of how
    /// many times the cause actually came back.
    pub const fn may_transition_to(self, next: AlertState) -> bool {
        matches!(
            (self, next),
            (AlertState::Open, AlertState::Acked)
                | (AlertState::Open, AlertState::Muted)
                | (AlertState::Open, AlertState::Resolved)
                | (AlertState::Acked, AlertState::Muted)
                | (AlertState::Acked, AlertState::Resolved)
                | (AlertState::Muted, AlertState::Acked)
                | (AlertState::Muted, AlertState::Resolved)
        )
    }
}

impl core::fmt::Display for AlertState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Serde form of [`AlertRecord`]. Every field is re-validated on the way in.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRecordWire {
    /// Derived id of the row.
    pub alert_id: String,
    /// Root cause this row groups.
    pub fingerprint: String,
    /// Highest severity the cause has been raised at.
    pub severity: Severity,
    /// The incident this alert belongs to, once one has been opened.
    pub incident_id: Option<String>,
    /// When the cause was first seen.
    pub first_seen_ns: i64,
    /// When it was last seen.
    pub last_seen_ns: i64,
    /// How many times it has been raised — at least once.
    pub count: u64,
    /// Where it stands with the operator.
    pub state: AlertState,
    /// References to the evidence behind it.
    pub evidence_refs: Vec<String>,
}

/// One durable alert row — the nine axes of `IMP-60` §12.
///
/// Fields are private and every mutation goes through [`AlertLedger`], because
/// the invariants are relations between fields rather than properties of any
/// one: `first_seen_ns` never moves, `last_seen_ns` never goes backwards,
/// `count` only rises, and `severity` only escalates. A caller holding a
/// `&mut AlertRecord` could break all four, so no caller ever holds one.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "AlertRecordWire", into = "AlertRecordWire")]
pub struct AlertRecord {
    alert_id: AlertId,
    fingerprint: Fingerprint,
    severity: Severity,
    incident_id: Option<IncidentId>,
    first_seen_ns: i64,
    last_seen_ns: i64,
    count: u64,
    state: AlertState,
    evidence_refs: Vec<EvidenceRef>,
}

impl AlertRecord {
    /// Derived id of this row.
    pub const fn alert_id(&self) -> &AlertId {
        &self.alert_id
    }

    /// Root cause this row groups.
    pub const fn fingerprint(&self) -> &Fingerprint {
        &self.fingerprint
    }

    /// Highest severity the cause has been raised at.
    pub const fn severity(&self) -> Severity {
        self.severity
    }

    /// The incident this alert belongs to, if one has been bound.
    pub const fn incident_id(&self) -> Option<&IncidentId> {
        self.incident_id.as_ref()
    }

    /// When the cause was first seen. Never moves.
    pub const fn first_seen_ns(&self) -> i64 {
        self.first_seen_ns
    }

    /// When the cause was last seen.
    pub const fn last_seen_ns(&self) -> i64 {
        self.last_seen_ns
    }

    /// How many times the cause has been raised.
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// Where the alert stands with the operator.
    pub const fn state(&self) -> AlertState {
        self.state
    }

    /// References to the evidence behind it, in the order they were added.
    pub fn evidence_refs(&self) -> &[EvidenceRef] {
        &self.evidence_refs
    }
}

impl TryFrom<AlertRecordWire> for AlertRecord {
    type Error = RuntimeError;

    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a blank axis, a `count` of zero, a
    /// negative instant, a `last_seen_ns` before `first_seen_ns`, or an
    /// `alert_id` that is not the one the fingerprint derives.
    fn try_from(wire: AlertRecordWire) -> Result<Self, Self::Error> {
        let fingerprint = Fingerprint::new(wire.fingerprint)?;
        let alert_id = AlertId::parse(wire.alert_id)?;
        if alert_id != AlertId::derive(&fingerprint) {
            return Err(RuntimeError::invalid(
                "AlertRecord.alert_id",
                "must be the id the fingerprint derives",
            ));
        }
        let first_seen_ns = unix_ns("AlertRecord.first_seen_ns", wire.first_seen_ns)?;
        let last_seen_ns = unix_ns("AlertRecord.last_seen_ns", wire.last_seen_ns)?;
        if last_seen_ns < first_seen_ns {
            return Err(RuntimeError::invalid(
                "AlertRecord.last_seen_ns",
                "must not be before first_seen_ns",
            ));
        }
        if wire.count == 0 {
            return Err(RuntimeError::invalid(
                "AlertRecord.count",
                "must be at least 1: the row exists because it was raised",
            ));
        }
        let incident_id = wire.incident_id.map(IncidentId::new).transpose()?;
        let mut evidence_refs: Vec<EvidenceRef> = Vec::with_capacity(wire.evidence_refs.len());
        for reference in wire.evidence_refs {
            let reference = EvidenceRef::new(reference)?;
            if !evidence_refs.contains(&reference) {
                evidence_refs.push(reference);
            }
        }
        Ok(AlertRecord {
            alert_id,
            fingerprint,
            severity: wire.severity,
            incident_id,
            first_seen_ns,
            last_seen_ns,
            count: wire.count,
            state: wire.state,
            evidence_refs,
        })
    }
}

impl From<AlertRecord> for AlertRecordWire {
    fn from(record: AlertRecord) -> Self {
        AlertRecordWire {
            alert_id: record.alert_id.as_str().to_string(),
            fingerprint: record.fingerprint.as_str().to_string(),
            severity: record.severity,
            incident_id: record
                .incident_id
                .as_ref()
                .map(|id| id.as_str().to_string()),
            first_seen_ns: record.first_seen_ns,
            last_seen_ns: record.last_seen_ns,
            count: record.count,
            state: record.state,
            evidence_refs: record
                .evidence_refs
                .iter()
                .map(|reference| reference.as_str().to_string())
                .collect(),
        }
    }
}

/// One failed delivery attempt, recorded **beside** the alert.
///
/// Beside rather than inside: §12's row has nine axes and delivery is not one of
/// them. What §12 does require is that a failed send cannot remove the row, so
/// the failure needs somewhere to live that is not the row — and an operator
/// asking "did anyone actually get told?" gets an answer either way.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SinkFailure {
    /// Channel the attempt was made on.
    pub sink: SinkId,
    /// Why it failed, as the sink reported it.
    pub reason: String,
    /// When the attempt failed.
    pub at_ns: i64,
}

/// Fingerprint of the one row a storm collapses into.
///
/// Reserved: [`AlertLedger::raise`] refuses it from a producer, because a
/// summary that a caller can also raise directly stops being a statement about
/// this ledger's own suppression.
pub const STORM_FINGERPRINT: &str = "alert.storm";

/// Prefix of the evidence reference the storm summary carries per collapsed
/// cause. The suffix is the collapsed [`Fingerprint`], so the summary's
/// evidence union *is* the list of fingerprints it is standing in for.
pub const STORM_SUPPRESSED_PREFIX: &str = "storm:suppressed:";

/// Cooldown window of [`AlertPolicy::v2`] — 10 min.
///
/// Derived from what an alarm flood is rather than from a sampling cadence.
/// ISA-18.2 gives more than ten alarms in ten minutes per operator as its
/// alarm-flood threshold. Under a 60 s cooldown one cause that will not clear
/// is re-delivered ten times in ten minutes — a flood on its own, before any
/// second cause exists. At 600 s the same cause is delivered once per ten
/// minutes, and the storm window, which has this same length
/// ([`STORM_BUDGET_V2`]), caps the *new* causes delivered in it at the flood
/// line. Prometheus Alertmanager's defaults (`group_interval` 5 min,
/// `repeat_interval` 4 h) put a still-failing group's re-notification in
/// minutes to hours as well, never in seconds.
///
/// `IN-0038` names the axis ("fingerprint + cooldown 으로 dedup") and gives no
/// number, so this is a **theoretical value, not a measurement** `[U]`
/// (owner decision 2026-09-24: the best theoretical values now). Calibrate it
/// against a recorded provider-outage storm (`IMP-90` §13 fault soak) before
/// anything calls it measured.
pub const COOLDOWN_NS_V2: i64 = 10 * 60 * 1_000_000_000;

/// Escalation timeout of [`AlertPolicy::v2`] — 30 min, three cooldown windows.
///
/// Not a new number: `IMP-40` §17 fixes "30m operator escalation" as the tier
/// at which a condition that has not cleared becomes an operator's problem,
/// and `stock_execution::preflight::ESCALATE_TIER_NS` is the same 30 minutes
/// for stale market data. A cause that will not clear is therefore delivered
/// at 0, 10 and 20 minutes and escalates at 30. `IN-0038` requires an
/// "escalation timeout" without naming one, so this is a **prior, not a
/// measurement** — unmeasured `[U]`.
pub const ESCALATION_TIMEOUT_NS_V2: i64 = 30 * 60 * 1_000_000_000;

/// Storm budget of [`AlertPolicy::v2`] — 10 new causes per cooldown window.
///
/// With the window at [`COOLDOWN_NS_V2`] this is ISA-18.2's flood line itself:
/// ten distinct causes delivered one by one inside ten minutes is the most an
/// operator is handed before the per-cause messages are a flood of their own,
/// so the eleventh collapses into the storm summary. `IN-0038` requires an
/// "alert storm budget" and names no number, so this is a **theoretical value,
/// not a measurement** `[U]`; the acceptance that would measure it —
/// `IN-0038`'s "provider outage/reconnect storm 에서 수천 건 이벤트가 한
/// incident 로 집약" — is a recorded storm, not a unit test.
pub const STORM_BUDGET_V2: u32 = 10;

/// Highest escalation step. Step *k* floors the severity at
/// [`ESCALATION_LADDER`]`[k]`, and the ladder ends at [`Severity::Paging`]
/// because there is nothing above waking the operator.
pub const MAX_ESCALATION_STEP: u32 = 3;

/// Severity floor per escalation step — the severity order itself.
///
/// Step 0 floors at [`Severity::Info`], which floors nothing: a cause that has
/// only just appeared keeps exactly the severity its producer raised it at.
pub const ESCALATION_LADDER: [Severity; 4] = Severity::ALL;

/// `IN-0038`'s three delivery rules as numbers: cooldown window, escalation
/// timeout, storm budget.
///
/// Every field is a duration or a count, never a clock or a callback, so a
/// policy is a value a test can write down and a run can be replayed against.
/// What it deliberately does **not** hold is per-row state — when a row was
/// last delivered, when its current recurrence began. That lives beside the
/// rows in [`AlertLedger`], and the policy turns it into decisions:
///
/// * **Cooldown** is counted from the row's last delivery, so two deliveries
///   of one cause are never closer than one cooldown.
/// * **Escalation** is counted over one *episode*: a run of sightings no two of
///   which are more than one escalation timeout apart. A cause that went quiet
///   for longer than a whole escalation step has cleared, and its next sighting
///   starts at step 0 — a row's age is not a recurrence.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct AlertPolicy {
    cooldown_ns: i64,
    escalation_timeout_ns: i64,
    storm_budget: u32,
}

impl AlertPolicy {
    /// The v2 constants: [`COOLDOWN_NS_V2`], [`ESCALATION_TIMEOUT_NS_V2`],
    /// [`STORM_BUDGET_V2`] — ten-minute windows, a 30-minute escalation step
    /// and ten new causes per window. All three are unmeasured `[U]`; see each
    /// constant for its derivation and for what would measure it.
    pub const fn v2() -> AlertPolicy {
        AlertPolicy {
            cooldown_ns: COOLDOWN_NS_V2,
            escalation_timeout_ns: ESCALATION_TIMEOUT_NS_V2,
            storm_budget: STORM_BUDGET_V2,
        }
    }

    /// Builds a policy, refusing the three shapes that would make it mean
    /// nothing.
    ///
    /// * A **storm budget of zero** would collapse every alert into the summary
    ///   and deliver no cause individually, ever.
    /// * An **escalation timeout shorter than the cooldown** would escalate on
    ///   sightings the same policy is suppressing — the step would count
    ///   suppressed repeats rather than a cause that would not clear.
    /// * A **negative** duration is not a duration.
    ///
    /// Zero is allowed for both durations and means "off": a zero cooldown
    /// delivers every sighting (nothing is suppressed for being too soon), and a
    /// zero escalation timeout holds every row at step 0.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for any of the three.
    pub fn new(
        cooldown_ns: i64,
        escalation_timeout_ns: i64,
        storm_budget: u32,
    ) -> Result<AlertPolicy, RuntimeError> {
        if cooldown_ns < 0 {
            return Err(RuntimeError::invalid(
                "AlertPolicy.cooldown_ns",
                "must not be negative",
            ));
        }
        if escalation_timeout_ns < 0 {
            return Err(RuntimeError::invalid(
                "AlertPolicy.escalation_timeout_ns",
                "must not be negative",
            ));
        }
        if storm_budget == 0 {
            return Err(RuntimeError::invalid(
                "AlertPolicy.storm_budget",
                "must be at least 1: a budget of zero collapses every alert into the summary",
            ));
        }
        if escalation_timeout_ns > 0 && escalation_timeout_ns < cooldown_ns {
            return Err(RuntimeError::invalid(
                "AlertPolicy.escalation_timeout_ns",
                "must not be shorter than the cooldown: a step would count suppressed repeats",
            ));
        }
        Ok(AlertPolicy {
            cooldown_ns,
            escalation_timeout_ns,
            storm_budget,
        })
    }

    /// How long one cooldown window lasts.
    pub const fn cooldown_ns(&self) -> i64 {
        self.cooldown_ns
    }

    /// How long a cause must keep recurring to take one escalation step.
    pub const fn escalation_timeout_ns(&self) -> i64 {
        self.escalation_timeout_ns
    }

    /// How many new causes one window delivers before the rest collapse.
    pub const fn storm_budget(&self) -> u32 {
        self.storm_budget
    }

    /// Whether a sighting `gap_ns` after the previous one continues the same
    /// recurrence episode. A gap longer than one escalation timeout is a cause
    /// that cleared for longer than it needs to escalate once.
    pub const fn continues_episode(&self, gap_ns: i64) -> bool {
        gap_ns <= self.escalation_timeout_ns
    }

    /// Whether a delivery `since_ns` after the row's last one is outside the
    /// cooldown.
    pub const fn cooldown_elapsed(&self, since_ns: i64) -> bool {
        since_ns >= self.cooldown_ns
    }

    /// The escalation step of a cause whose current episode has lasted
    /// `age_ns`, capped at [`MAX_ESCALATION_STEP`].
    pub fn escalation_step(&self, age_ns: i64) -> u32 {
        if self.escalation_timeout_ns <= 0 || age_ns <= 0 {
            return 0;
        }
        let steps = age_ns / self.escalation_timeout_ns;
        u32::try_from(steps)
            .unwrap_or(MAX_ESCALATION_STEP)
            .min(MAX_ESCALATION_STEP)
    }

    /// The severity step `step` floors a row at.
    pub fn severity_floor(step: u32) -> Severity {
        ESCALATION_LADDER[step.min(MAX_ESCALATION_STEP) as usize]
    }

    /// Which storm window an absolute instant falls in.
    ///
    /// Anchored at the epoch, because this one *is* shared: "how many new
    /// causes appeared at the same time" is a question about rows that have no
    /// first sighting in common.
    const fn storm_window(&self, now_ns: i64) -> i64 {
        if self.cooldown_ns <= 0 {
            return now_ns;
        }
        now_ns / self.cooldown_ns
    }
}

impl Default for AlertPolicy {
    fn default() -> AlertPolicy {
        AlertPolicy::v2()
    }
}

/// Why the policy delivered a sighting.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeliveryReason {
    /// This cause had never been seen.
    First,
    /// A resolved row was reopened by this recurrence — the operator believed
    /// the cause was gone.
    Reopened,
    /// The row's severity rose: an escalation step lifted its floor
    /// ([`AlertPolicy::escalation_step`]) or the producer raised it higher.
    /// Delivered through a mute and inside a cooldown — it got worse.
    Escalated,
    /// A full cooldown has passed since the row's last delivery.
    CooldownElapsed,
}

impl DeliveryReason {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            DeliveryReason::First => "FIRST",
            DeliveryReason::Reopened => "REOPENED",
            DeliveryReason::Escalated => "ESCALATED",
            DeliveryReason::CooldownElapsed => "COOLDOWN_ELAPSED",
        }
    }
}

/// Why the policy delivered nothing. The row moved either way.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SuppressionReason {
    /// The row was delivered less than one cooldown ago.
    WithinCooldown,
    /// An operator muted the row. Notification is what mute suppresses;
    /// severity, count and every safety ladder are untouched.
    Muted,
}

impl SuppressionReason {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            SuppressionReason::WithinCooldown => "WITHIN_COOLDOWN",
            SuppressionReason::Muted => "MUTED",
        }
    }
}

/// What the policy says should be *sent* about one sighting.
///
/// A decision, never a send: this kernel has no sink (`IN-0038` "Telegram 은
/// sink"), and the row is durable before anything reads this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Deliver this row now.
    Deliver(DeliveryReason),
    /// Deliver nothing. The row still took the sighting.
    Suppressed(SuppressionReason),
    /// The window is over budget, so this row's delivery was collapsed into the
    /// one storm summary row. The row itself is in the ledger, unchanged and
    /// undelivered — `IN-0038`'s storm 집약 is about *delivery*, and no
    /// information leaves the ledger.
    Storm {
        /// Row the summary lives on ([`STORM_FINGERPRINT`]).
        summary_alert_id: AlertId,
        /// How many deliveries the summary has now stood in for — its own
        /// `count`.
        suppressed_count: u64,
        /// Whether the sink should send the summary now: once per storm
        /// window, and again only when a collapsed cause raised the summary's
        /// severity. Every other collapse is counted on the summary, not sent.
        summary_delivered: bool,
    },
}

impl Delivery {
    /// Stable contract string.
    pub const fn code(&self) -> &'static str {
        match self {
            Delivery::Deliver(_) => "DELIVER",
            Delivery::Suppressed(_) => "SUPPRESSED",
            Delivery::Storm { .. } => "STORM",
        }
    }

    /// Whether a sink should send anything about this sighting — the row
    /// itself, or the storm summary standing in for it.
    pub const fn is_delivered(&self) -> bool {
        matches!(
            self,
            Delivery::Deliver(_)
                | Delivery::Storm {
                    summary_delivered: true,
                    ..
                }
        )
    }
}

/// What one [`AlertLedger::raise`] call did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaiseOutcome {
    /// Row the event landed on.
    pub alert_id: AlertId,
    /// `true` when this fingerprint had never been raised before.
    pub first: bool,
    /// How many times the cause has now been raised.
    pub count: u64,
    /// Severity the row carries after the call — the highest of every severity
    /// it was raised at and the floor its escalation step imposes.
    pub severity: Severity,
    /// `true` when a resolved row was reopened by this recurrence.
    pub reopened: bool,
    /// Escalation step the row's current episode stands at after this
    /// sighting.
    pub escalation_step: u32,
    /// What the policy says should be sent about it.
    pub delivery: Delivery,
}

/// What one sighting did to a row, before the delivery decision is taken.
struct Sighting {
    first: bool,
    count: u64,
    severity: Severity,
    severity_rose: bool,
    reopened: bool,
    state: AlertState,
    /// The row's last sighting before this one; `None` for a new row.
    previous_seen_ns: Option<i64>,
    step: u32,
    cooldown_elapsed: bool,
}

/// When a row was last delivered and when its current episode began — the
/// per-row policy state §12's nine axes have no slot for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cadence {
    episode_start_ns: i64,
    last_delivered_ns: Option<i64>,
}

impl Cadence {
    /// The cadence a row read back from storage resumes with: its last
    /// sighting stands for its last delivery and for the start of its current
    /// episode. Conservative in both directions that matter — a reminder can
    /// be held back by one cooldown, an escalation can start over, and neither
    /// can come early.
    const fn restored(last_seen_ns: i64) -> Cadence {
        Cadence {
            episode_start_ns: last_seen_ns,
            last_delivered_ns: Some(last_seen_ns),
        }
    }
}

/// The durable alert ledger: one row per fingerprint, no delete.
///
/// `BTreeMap` rather than a hash map so iteration order is the id order on every
/// run — a storm report that reorders itself between two runs is not evidence.
///
/// `new_in_window` is not a second truth: it is exactly
/// `#{ row | policy.storm_window(row.first_seen_ns) == window }` over the rows
/// below, kept incrementally so a raise costs a lookup instead of a scan, and
/// rebuilt by [`AlertLedger::admit`] from the rows it restores. `cadence` is
/// the per-row delivery state beside the rows ([`AlertPolicy`]).
#[derive(Clone, Debug, Default)]
pub struct AlertLedger {
    policy: AlertPolicy,
    records: BTreeMap<AlertId, AlertRecord>,
    sink_failures: BTreeMap<AlertId, Vec<SinkFailure>>,
    new_in_window: BTreeMap<i64, u32>,
    cadence: BTreeMap<AlertId, Cadence>,
}

impl AlertLedger {
    /// An empty ledger under [`AlertPolicy::v2`], the default policy.
    pub fn new() -> AlertLedger {
        AlertLedger::default()
    }

    /// An empty ledger under an explicit policy.
    pub fn with_policy(policy: AlertPolicy) -> AlertLedger {
        AlertLedger {
            policy,
            ..AlertLedger::default()
        }
    }

    /// The policy this ledger applies.
    pub const fn policy(&self) -> &AlertPolicy {
        &self.policy
    }

    /// How many causes were first seen inside the storm window `now_ns` falls
    /// in. The summary row is not one of them.
    pub fn new_in_window(&self, now_ns: i64) -> u32 {
        self.new_in_window
            .get(&self.policy.storm_window(now_ns))
            .copied()
            .unwrap_or(0)
    }

    /// Counts a newly created row towards its storm window.
    fn note_new_row(&mut self, fingerprint: &Fingerprint, first_seen_ns: i64) {
        if fingerprint.as_str() == STORM_FINGERPRINT {
            return;
        }
        let window = self.policy.storm_window(first_seen_ns);
        let counted = self.new_in_window.entry(window).or_insert(0);
        *counted = counted.saturating_add(1);
    }

    /// Applies one sighting to the row a fingerprint owns, creating it if it is
    /// new. Refuses before it mutates anything.
    fn sight(
        &mut self,
        fingerprint: &Fingerprint,
        severity: Severity,
        evidence: &[EvidenceRef],
        now_ns: i64,
    ) -> Result<Sighting, RuntimeError> {
        let alert_id = AlertId::derive(fingerprint);
        let Some(existing) = self.records.get_mut(&alert_id) else {
            let mut evidence_refs: Vec<EvidenceRef> = Vec::new();
            for reference in evidence {
                if !evidence_refs.contains(reference) {
                    evidence_refs.push(reference.clone());
                }
            }
            let record = AlertRecord {
                alert_id: alert_id.clone(),
                fingerprint: fingerprint.clone(),
                severity,
                incident_id: None,
                first_seen_ns: now_ns,
                last_seen_ns: now_ns,
                count: 1,
                state: AlertState::Open,
                evidence_refs,
            };
            self.records.insert(alert_id.clone(), record);
            self.note_new_row(fingerprint, now_ns);
            self.cadence.insert(
                alert_id,
                Cadence {
                    episode_start_ns: now_ns,
                    last_delivered_ns: None,
                },
            );
            return Ok(Sighting {
                first: true,
                count: 1,
                severity,
                severity_rose: false,
                reopened: false,
                state: AlertState::Open,
                previous_seen_ns: None,
                step: 0,
                cooldown_elapsed: true,
            });
        };
        if now_ns < existing.last_seen_ns {
            return Err(RuntimeError::ClockRegression {
                field: "AlertRecord.last_seen_ns",
                now_ns,
                previous_ns: existing.last_seen_ns,
            });
        }
        let previous_seen_ns = existing.last_seen_ns;
        let cadence = self
            .cadence
            .entry(alert_id)
            .or_insert_with(|| Cadence::restored(previous_seen_ns));
        if !self.policy.continues_episode(now_ns - previous_seen_ns) {
            cadence.episode_start_ns = now_ns;
        }
        let step = self
            .policy
            .escalation_step(now_ns - cadence.episode_start_ns);
        let cooldown_elapsed = cadence
            .last_delivered_ns
            .is_none_or(|delivered| self.policy.cooldown_elapsed(now_ns - delivered));
        let severity_before = existing.severity;
        existing.last_seen_ns = now_ns;
        existing.count = existing.count.saturating_add(1);
        if severity > existing.severity {
            existing.severity = severity;
        }
        let floor = AlertPolicy::severity_floor(step);
        if floor > existing.severity {
            existing.severity = floor;
        }
        for reference in evidence {
            if !existing.evidence_refs.contains(reference) {
                existing.evidence_refs.push(reference.clone());
            }
        }
        let reopened = existing.state == AlertState::Resolved;
        if reopened {
            existing.state = AlertState::Open;
        }
        Ok(Sighting {
            first: false,
            count: existing.count,
            severity: existing.severity,
            severity_rose: existing.severity > severity_before,
            reopened,
            state: existing.state,
            previous_seen_ns: Some(previous_seen_ns),
            step,
            cooldown_elapsed,
        })
    }

    /// Records that a row was delivered, or accounted for by the storm summary,
    /// at `now_ns`.
    fn note_delivered(&mut self, alert_id: &AlertId, now_ns: i64) {
        if let Some(cadence) = self.cadence.get_mut(alert_id) {
            cadence.last_delivered_ns = Some(now_ns);
        }
    }

    /// Records one collapsed delivery on the single storm summary row, and
    /// decides whether the summary itself is sent.
    ///
    /// The summary carries the collapsed cause's fingerprint as an evidence
    /// reference (a union, so a cause that storms twice is named once) and the
    /// highest severity it has swallowed, so "what did I stop telling you
    /// about?" is answerable from the row.
    ///
    /// It is sent at the first collapse of each storm window — a storm is one
    /// message, not one per collapsed cause — and again inside the window only
    /// when a collapsed cause raised its severity: a `CRITICAL` swallowed after
    /// a `WARN` summary went out is news (`IN-0038` "CRITICAL 유실 0"). A muted
    /// summary is sent only for such a rise.
    fn summarize_storm(
        &mut self,
        collapsed: &Fingerprint,
        severity: Severity,
        now_ns: i64,
    ) -> Result<(AlertId, u64, bool), RuntimeError> {
        let summary = Fingerprint::new(STORM_FINGERPRINT)?;
        let marker = EvidenceRef::new(format!("{STORM_SUPPRESSED_PREFIX}{collapsed}"))?;
        let sighting = self.sight(&summary, severity, &[marker], now_ns)?;
        let new_window = sighting.previous_seen_ns.is_none_or(|previous| {
            self.policy.storm_window(previous) < self.policy.storm_window(now_ns)
        });
        let delivered = sighting.first
            || sighting.reopened
            || sighting.severity_rose
            || (new_window && sighting.state != AlertState::Muted);
        let summary_id = AlertId::derive(&summary);
        if delivered {
            self.note_delivered(&summary_id, now_ns);
        }
        Ok((summary_id, sighting.count, delivered))
    }

    /// Raises a cause: a new row, or one more sighting of a row that exists.
    ///
    /// Dedup is §12's rule and `IMP-60`'s "alert storm dedup" acceptance: the
    /// same fingerprint bumps `count` and `last_seen_ns` and leaves
    /// `first_seen_ns` where it was. Three further rules, each because the
    /// alternative loses information:
    ///
    /// * **Severity escalates, never falls.** A `CRITICAL` cause that repeats as
    ///   `INFO` stays `CRITICAL` (`IN-0038` "CRITICAL 유실 0").
    /// * **Evidence is a union.** New references are appended, references
    ///   already present are not repeated, so a thousand identical events do not
    ///   grow the row a thousand times.
    /// * **A recurrence reopens.** Raising a `RESOLVED` row puts it back to
    ///   `OPEN`; `ACKED` and `MUTED` are left alone, because they are an
    ///   operator's standing decision about a cause that was already known to be
    ///   repeating.
    ///
    /// On top of that the call decides what should be *sent*
    /// ([`RaiseOutcome::delivery`]), which is the rest of `IN-0038` and the
    /// reason the count above may move without anyone being told:
    ///
    /// * **Within one cooldown of the last delivery, nothing is delivered.**
    ///   The row still takes the sighting — "count 를 누적" is the
    ///   requirement, and a policy that suppressed the count as well as the
    ///   message would answer "how many times did this happen?" with "how many
    ///   times did we mention it".
    /// * **A cause that will not clear escalates.** Every
    ///   [`AlertPolicy::escalation_timeout_ns`] of one unbroken episode raises
    ///   the step and, with it, the severity floor
    ///   ([`AlertPolicy::severity_floor`]) — monotonically, because severity
    ///   here only ever rises. A rise in severity is always delivered, mute and
    ///   cooldown included: mute is a decision about the cause as it stood, and
    ///   "it got worse" is new. A step that does not raise the severity — a
    ///   `CRITICAL` row reaching the `WARN` floor — is not news and does not
    ///   pierce a mute.
    /// * **Past the storm budget, deliveries collapse into one row.** When more
    ///   than [`AlertPolicy::storm_budget`] causes are first seen inside one
    ///   window, the ones over budget are recorded exactly as any other alert
    ///   and their *delivery* is replaced by a sighting on the single
    ///   [`STORM_FINGERPRINT`] row, which is itself sent once per storm window
    ///   (and again when a collapsed cause raises its severity). No row is
    ///   dropped, merged or rewritten.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a negative `now_ns` or for
    /// [`STORM_FINGERPRINT`], which only the policy may raise;
    /// [`RuntimeError::ClockRegression`] when `now_ns` is before the row's
    /// `last_seen_ns` or before the summary row's. All three leave the ledger
    /// unchanged — a sighting recorded at an instant that precedes the last one
    /// would make the row's own window impossible.
    pub fn raise(
        &mut self,
        fingerprint: &Fingerprint,
        severity: Severity,
        evidence: &[EvidenceRef],
        now_ns: i64,
    ) -> Result<RaiseOutcome, RuntimeError> {
        let now_ns = unix_ns("AlertLedger.raise.now_ns", now_ns)?;
        if fingerprint.as_str() == STORM_FINGERPRINT {
            return Err(RuntimeError::invalid(
                "AlertLedger.raise.fingerprint",
                "the storm summary row is raised by the policy, not by a producer",
            ));
        }
        let alert_id = AlertId::derive(fingerprint);
        // Decided, and the summary sighted, before the new row exists: the
        // budget counts the causes the window already had, and a summary that
        // refuses the instant must refuse the whole call rather than leave a
        // row behind that nobody was told about and nothing summarized.
        let storm = if self.records.contains_key(&alert_id)
            || self.new_in_window(now_ns) < self.policy.storm_budget
        {
            None
        } else {
            Some(self.summarize_storm(fingerprint, severity, now_ns)?)
        };
        let sighting = self.sight(fingerprint, severity, evidence, now_ns)?;
        let delivery = match storm {
            Some((summary_alert_id, suppressed_count, summary_delivered)) => Delivery::Storm {
                summary_alert_id,
                suppressed_count,
                summary_delivered,
            },
            None if sighting.first => Delivery::Deliver(DeliveryReason::First),
            None if sighting.reopened => Delivery::Deliver(DeliveryReason::Reopened),
            None if sighting.severity_rose => Delivery::Deliver(DeliveryReason::Escalated),
            None if !sighting.cooldown_elapsed => {
                Delivery::Suppressed(SuppressionReason::WithinCooldown)
            }
            None if sighting.state == AlertState::Muted => {
                Delivery::Suppressed(SuppressionReason::Muted)
            }
            None => Delivery::Deliver(DeliveryReason::CooldownElapsed),
        };
        // A collapsed row counts as told: the summary stood in for it, and its
        // own recurrences wait out a cooldown like any delivered row's.
        if matches!(delivery, Delivery::Deliver(_) | Delivery::Storm { .. }) {
            self.note_delivered(&alert_id, now_ns);
        }
        Ok(RaiseOutcome {
            alert_id,
            first: sighting.first,
            count: sighting.count,
            severity: sighting.severity,
            reopened: sighting.reopened,
            escalation_step: sighting.step,
            delivery,
        })
    }

    /// Re-admits a durable row exactly as it was stored.
    ///
    /// This is the restart path, and it is deliberately not [`raise`]: rebuilding
    /// a row by replaying `count` sightings re-derives it from scratch, and a
    /// re-derived row is not the stored one. `raise` creates every row `OPEN`
    /// with no incident, so an `ACKED`, `MUTED` or `RESOLVED` row came back
    /// unacknowledged, an alert bound to an incident lost the binding, and a
    /// single-sighting row took the replay instant as its own `first_seen_ns`.
    /// An operator's standing decision is evidence; a restart may not edit it.
    ///
    /// Every axis of the row — state, incident binding, severity, count,
    /// `first_seen_ns`, `last_seen_ns` and the evidence references — is the one
    /// that was read back. Nothing is manufactured and no sighting is added.
    ///
    /// The storm budget comes back exactly: it is a function of the rows. The
    /// delivery cadence does not, because §12's nine axes do not hold it: a
    /// re-admitted row's next sighting treats its last stored sighting as both
    /// its last delivery and the start of its current episode. That may hold a
    /// reminder back by at most one cooldown and start an escalation over; it
    /// cannot deliver twice inside a cooldown, and it cannot page on a cause
    /// the moment it comes back. The escalated severity itself is an axis and
    /// survives.
    ///
    /// [`raise`]: AlertLedger::raise
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when the ledger already holds this row —
    /// admitting over a live row would discard one of the two — or when the row
    /// contradicts itself (an id the fingerprint does not derive, a `count` of
    /// zero, a negative instant or a window that ends before it starts). The
    /// last four cannot come from [`AlertRecord`]'s own constructors and are
    /// checked here anyway, because this is the door a stored byte string comes
    /// through.
    pub fn admit(&mut self, record: AlertRecord) -> Result<(), RuntimeError> {
        if self.records.contains_key(&record.alert_id) {
            return Err(RuntimeError::invalid(
                "AlertLedger.admit",
                "the ledger already holds this alert; a restore cannot overwrite a live row",
            ));
        }
        if record.alert_id != AlertId::derive(&record.fingerprint) {
            return Err(RuntimeError::invalid(
                "AlertRecord.alert_id",
                "must be the id the fingerprint derives",
            ));
        }
        if record.count == 0 {
            return Err(RuntimeError::invalid(
                "AlertRecord.count",
                "must be at least 1: the row exists because it was raised",
            ));
        }
        let first_seen_ns = unix_ns("AlertRecord.first_seen_ns", record.first_seen_ns)?;
        let last_seen_ns = unix_ns("AlertRecord.last_seen_ns", record.last_seen_ns)?;
        if last_seen_ns < first_seen_ns {
            return Err(RuntimeError::invalid(
                "AlertRecord.last_seen_ns",
                "must not be before first_seen_ns",
            ));
        }
        self.note_new_row(&record.fingerprint, record.first_seen_ns);
        self.records.insert(record.alert_id.clone(), record);
        Ok(())
    }

    /// Records that a delivery attempt failed. The row is untouched.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownAlert`] when no such row exists — a delivery
    /// failure for an alert that was never raised is a wiring fault, not
    /// something to create a row from; [`RuntimeError::InvalidField`] for a
    /// blank reason or a negative instant.
    pub fn mark_sink_failed(
        &mut self,
        alert_id: &AlertId,
        sink: &SinkId,
        reason: &str,
        at_ns: i64,
    ) -> Result<(), RuntimeError> {
        if !self.records.contains_key(alert_id) {
            return Err(RuntimeError::UnknownAlert(alert_id.as_str().to_string()));
        }
        let reason = non_blank("SinkFailure.reason", reason.to_string())?;
        let at_ns = unix_ns("SinkFailure.at_ns", at_ns)?;
        self.sink_failures
            .entry(alert_id.clone())
            .or_default()
            .push(SinkFailure {
                sink: sink.clone(),
                reason,
                at_ns,
            });
        Ok(())
    }

    /// Moves an alert through the operator states.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownAlert`] for an unknown row;
    /// [`RuntimeError::IllegalTransition`] for a move
    /// [`AlertState::may_transition_to`] does not allow. Neither changes the
    /// ledger.
    pub fn transition(
        &mut self,
        alert_id: &AlertId,
        next: AlertState,
    ) -> Result<AlertState, RuntimeError> {
        let record = self
            .records
            .get_mut(alert_id)
            .ok_or_else(|| RuntimeError::UnknownAlert(alert_id.as_str().to_string()))?;
        if !record.state.may_transition_to(next) {
            return Err(RuntimeError::IllegalTransition {
                machine: "AlertState",
                from: record.state.code(),
                to: next.code(),
            });
        }
        record.state = next;
        Ok(next)
    }

    /// Binds an alert to the incident it belongs to.
    ///
    /// Binding the same incident twice is a no-op; rebinding to a different one
    /// is refused, because an alert that changed incidents mid-flight would take
    /// its count with it and leave the first incident's evidence short.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownAlert`] for an unknown row;
    /// [`RuntimeError::InvalidField`] when the row is already bound elsewhere.
    pub fn bind_incident(
        &mut self,
        alert_id: &AlertId,
        incident_id: &IncidentId,
    ) -> Result<(), RuntimeError> {
        let record = self
            .records
            .get_mut(alert_id)
            .ok_or_else(|| RuntimeError::UnknownAlert(alert_id.as_str().to_string()))?;
        if let Some(bound) = record.incident_id.as_ref() {
            if bound == incident_id {
                return Ok(());
            }
            return Err(RuntimeError::invalid(
                "AlertRecord.incident_id",
                "is already bound to a different incident",
            ));
        }
        record.incident_id = Some(incident_id.clone());
        Ok(())
    }

    /// The row with this id, if the ledger holds one.
    pub fn get(&self, alert_id: &AlertId) -> Option<&AlertRecord> {
        self.records.get(alert_id)
    }

    /// Every row, in id order.
    pub fn records(&self) -> impl Iterator<Item = &AlertRecord> {
        self.records.values()
    }

    /// How many rows the ledger holds. Never falls: there is no delete.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the ledger holds no rows.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Failed delivery attempts recorded for one row.
    pub fn sink_failures(&self, alert_id: &AlertId) -> &[SinkFailure] {
        self.sink_failures
            .get(alert_id)
            .map_or(&[], |failures| failures.as_slice())
    }

    /// Every row bound to one incident, in id order.
    pub fn of_incident<'a>(
        &'a self,
        incident_id: &'a IncidentId,
    ) -> impl Iterator<Item = &'a AlertRecord> {
        self.records
            .values()
            .filter(move |record| record.incident_id.as_ref() == Some(incident_id))
    }
}

/// The five states of `IMP-60` §13.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum IncidentState {
    /// Something is wrong and it has a name.
    #[serde(rename = "DETECTED")]
    Detected,
    /// The blast radius is bounded — new risk stopped, the failing path fenced.
    #[serde(rename = "CONTAINED")]
    Contained,
    /// Service is coming back.
    #[serde(rename = "RECOVERING")]
    Recovering,
    /// The cause is gone and the system is running normally.
    #[serde(rename = "RESOLVED")]
    Resolved,
    /// The three §13 artefacts exist. Only [`IncidentFsm::review`] gets here.
    #[serde(rename = "REVIEWED")]
    Reviewed,
}

impl IncidentState {
    /// Every state, in §13 order.
    pub const ALL: [IncidentState; 5] = [
        IncidentState::Detected,
        IncidentState::Contained,
        IncidentState::Recovering,
        IncidentState::Resolved,
        IncidentState::Reviewed,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            IncidentState::Detected => "DETECTED",
            IncidentState::Contained => "CONTAINED",
            IncidentState::Recovering => "RECOVERING",
            IncidentState::Resolved => "RESOLVED",
            IncidentState::Reviewed => "REVIEWED",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::UnknownCode`] for a string that names no state.
    pub fn from_code(code: &str) -> Result<IncidentState, RuntimeError> {
        IncidentState::ALL
            .into_iter()
            .find(|state| state.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for IncidentState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// The three artefacts `IMP-60` §13 requires before an incident may be marked
/// reviewed.
///
/// A struct with a validating constructor rather than three optional fields on
/// the incident: the gate is the *only* way into [`IncidentState::Reviewed`], so
/// "reviewed without a regression fixture" has to be unrepresentable, not merely
/// discouraged.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ReviewGateWire")]
pub struct ReviewGate {
    regression_fixture_ref: EvidenceRef,
    evidence_bundle_ref: EvidenceRef,
    invariant_gap: String,
}

/// Serde form of [`ReviewGate`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewGateWire {
    /// The regression or fault-injection fixture this incident produced.
    pub regression_fixture_ref: String,
    /// The evidence bundle gathered for it.
    pub evidence_bundle_ref: String,
    /// Which root invariant was missing, in words.
    pub invariant_gap: String,
}

impl ReviewGate {
    /// Builds the gate, refusing a missing artefact.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when any of the three is blank.
    pub fn new(
        regression_fixture_ref: EvidenceRef,
        evidence_bundle_ref: EvidenceRef,
        invariant_gap: impl Into<String>,
    ) -> Result<ReviewGate, RuntimeError> {
        Ok(ReviewGate {
            regression_fixture_ref,
            evidence_bundle_ref,
            invariant_gap: non_blank("ReviewGate.invariant_gap", invariant_gap.into())?,
        })
    }

    /// The regression/fault fixture this incident produced.
    pub const fn regression_fixture_ref(&self) -> &EvidenceRef {
        &self.regression_fixture_ref
    }

    /// The evidence bundle gathered for it.
    pub const fn evidence_bundle_ref(&self) -> &EvidenceRef {
        &self.evidence_bundle_ref
    }

    /// Which root invariant was missing.
    pub fn invariant_gap(&self) -> &str {
        &self.invariant_gap
    }
}

impl TryFrom<ReviewGateWire> for ReviewGate {
    type Error = RuntimeError;

    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] when any of the three artefacts is blank.
    fn try_from(wire: ReviewGateWire) -> Result<Self, Self::Error> {
        ReviewGate::new(
            EvidenceRef::new(wire.regression_fixture_ref)?,
            EvidenceRef::new(wire.evidence_bundle_ref)?,
            wire.invariant_gap,
        )
    }
}

impl From<&ReviewGate> for ReviewGateWire {
    fn from(gate: &ReviewGate) -> Self {
        ReviewGateWire {
            regression_fixture_ref: gate.regression_fixture_ref.as_str().to_string(),
            evidence_bundle_ref: gate.evidence_bundle_ref.as_str().to_string(),
            invariant_gap: gate.invariant_gap.clone(),
        }
    }
}

/// Serde form of [`IncidentFsm`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncidentFsmWire {
    /// Identity of the incident.
    pub incident_id: String,
    /// State it is in.
    pub state: IncidentState,
    /// When it was opened.
    pub opened_at_ns: i64,
    /// When it last moved.
    pub last_transition_ns: i64,
    /// The review gate, once the incident has been reviewed.
    pub review: Option<ReviewGateWire>,
}

/// One incident walking `IMP-60` §13.
///
/// Forward one step at a time. There is no "back to Contained": a relapse is a
/// new sighting on the alert rows ([`AlertLedger::raise`]) or a new incident,
/// and letting an incident walk backwards would make its own timeline unreadable
/// — which of the three `Recovering` stretches produced the evidence bundle?
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "IncidentFsmWire", into = "IncidentFsmWire")]
pub struct IncidentFsm {
    incident_id: IncidentId,
    state: IncidentState,
    opened_at_ns: i64,
    last_transition_ns: i64,
    review: Option<ReviewGate>,
}

impl IncidentFsm {
    /// Opens an incident in [`IncidentState::Detected`].
    ///
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a negative instant.
    pub fn open(incident_id: IncidentId, now_ns: i64) -> Result<IncidentFsm, RuntimeError> {
        let now_ns = unix_ns("IncidentFsm.opened_at_ns", now_ns)?;
        Ok(IncidentFsm {
            incident_id,
            state: IncidentState::Detected,
            opened_at_ns: now_ns,
            last_transition_ns: now_ns,
            review: None,
        })
    }

    /// Identity of this incident.
    pub const fn incident_id(&self) -> &IncidentId {
        &self.incident_id
    }

    /// State it is in.
    pub const fn state(&self) -> IncidentState {
        self.state
    }

    /// When it was opened.
    pub const fn opened_at_ns(&self) -> i64 {
        self.opened_at_ns
    }

    /// When it last moved.
    pub const fn last_transition_ns(&self) -> i64 {
        self.last_transition_ns
    }

    /// The review gate, if the incident has been reviewed.
    pub const fn review_gate(&self) -> Option<&ReviewGate> {
        self.review.as_ref()
    }

    /// Moves one step forward along `Detected → Contained → Recovering →
    /// Resolved`.
    ///
    /// [`IncidentState::Reviewed`] is deliberately unreachable from here — it
    /// needs the §13 artefacts, so it has its own door
    /// ([`IncidentFsm::review`]).
    ///
    /// # Errors
    ///
    /// [`RuntimeError::IllegalTransition`] for a skipped, repeated, backwards or
    /// `Reviewed` target; [`RuntimeError::ClockRegression`] for an instant
    /// before the last transition; [`RuntimeError::InvalidField`] for a negative
    /// instant. The incident is unchanged in every case.
    pub fn advance(
        &mut self,
        next: IncidentState,
        now_ns: i64,
    ) -> Result<IncidentState, RuntimeError> {
        let now_ns = unix_ns("IncidentFsm.last_transition_ns", now_ns)?;
        let allowed = matches!(
            (self.state, next),
            (IncidentState::Detected, IncidentState::Contained)
                | (IncidentState::Contained, IncidentState::Recovering)
                | (IncidentState::Recovering, IncidentState::Resolved)
        );
        if !allowed {
            return Err(RuntimeError::IllegalTransition {
                machine: "IncidentFsm",
                from: self.state.code(),
                to: next.code(),
            });
        }
        if now_ns < self.last_transition_ns {
            return Err(RuntimeError::ClockRegression {
                field: "IncidentFsm.last_transition_ns",
                now_ns,
                previous_ns: self.last_transition_ns,
            });
        }
        self.state = next;
        self.last_transition_ns = now_ns;
        Ok(next)
    }

    /// Marks the incident reviewed, against the §13 artefacts.
    ///
    /// Only from [`IncidentState::Resolved`]: reviewing an incident that is
    /// still recovering would close the loop on a system that has not come back
    /// yet.
    ///
    /// # Errors
    ///
    /// [`RuntimeError::IllegalTransition`] from any other state;
    /// [`RuntimeError::ClockRegression`] for an instant before the last
    /// transition; [`RuntimeError::InvalidField`] for a negative instant. The
    /// incident is unchanged in every case.
    pub fn review(&mut self, gate: ReviewGate, now_ns: i64) -> Result<IncidentState, RuntimeError> {
        let now_ns = unix_ns("IncidentFsm.last_transition_ns", now_ns)?;
        if self.state != IncidentState::Resolved {
            return Err(RuntimeError::IllegalTransition {
                machine: "IncidentFsm",
                from: self.state.code(),
                to: IncidentState::Reviewed.code(),
            });
        }
        if now_ns < self.last_transition_ns {
            return Err(RuntimeError::ClockRegression {
                field: "IncidentFsm.last_transition_ns",
                now_ns,
                previous_ns: self.last_transition_ns,
            });
        }
        self.state = IncidentState::Reviewed;
        self.last_transition_ns = now_ns;
        self.review = Some(gate);
        Ok(IncidentState::Reviewed)
    }
}

impl TryFrom<IncidentFsmWire> for IncidentFsm {
    type Error = RuntimeError;

    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a blank id, a negative instant, a
    /// `last_transition_ns` before `opened_at_ns`, a reviewed incident with no
    /// gate, or a gate on an incident that is not reviewed.
    fn try_from(wire: IncidentFsmWire) -> Result<Self, Self::Error> {
        let incident_id = IncidentId::new(wire.incident_id)?;
        let opened_at_ns = unix_ns("IncidentFsm.opened_at_ns", wire.opened_at_ns)?;
        let last_transition_ns =
            unix_ns("IncidentFsm.last_transition_ns", wire.last_transition_ns)?;
        if last_transition_ns < opened_at_ns {
            return Err(RuntimeError::invalid(
                "IncidentFsm.last_transition_ns",
                "must not be before opened_at_ns",
            ));
        }
        let review = wire.review.map(ReviewGate::try_from).transpose()?;
        match (wire.state, review.is_some()) {
            (IncidentState::Reviewed, false) => Err(RuntimeError::invalid(
                "IncidentFsm.review",
                "a reviewed incident must carry its review gate",
            )),
            (state, true) if state != IncidentState::Reviewed => Err(RuntimeError::invalid(
                "IncidentFsm.review",
                "only a reviewed incident carries a review gate",
            )),
            _ => Ok(IncidentFsm {
                incident_id,
                state: wire.state,
                opened_at_ns,
                last_transition_ns,
                review,
            }),
        }
    }
}

impl From<IncidentFsm> for IncidentFsmWire {
    fn from(fsm: IncidentFsm) -> Self {
        IncidentFsmWire {
            incident_id: fsm.incident_id.as_str().to_string(),
            state: fsm.state,
            opened_at_ns: fsm.opened_at_ns,
            last_transition_ns: fsm.last_transition_ns,
            review: fsm.review.as_ref().map(ReviewGateWire::from),
        }
    }
}
