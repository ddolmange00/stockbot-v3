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

/// What one [`AlertLedger::raise`] call did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RaiseOutcome {
    /// Row the event landed on.
    pub alert_id: AlertId,
    /// `true` when this fingerprint had never been raised before.
    pub first: bool,
    /// How many times the cause has now been raised.
    pub count: u64,
    /// Severity the row carries after the call — the highest ever raised.
    pub severity: Severity,
    /// `true` when a resolved row was reopened by this recurrence.
    pub reopened: bool,
}

/// The durable alert ledger: one row per fingerprint, no delete.
///
/// `BTreeMap` rather than a hash map so iteration order is the id order on every
/// run — a storm report that reorders itself between two runs is not evidence.
#[derive(Clone, Debug, Default)]
pub struct AlertLedger {
    records: BTreeMap<AlertId, AlertRecord>,
    sink_failures: BTreeMap<AlertId, Vec<SinkFailure>>,
}

impl AlertLedger {
    /// An empty ledger.
    pub fn new() -> AlertLedger {
        AlertLedger::default()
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
    /// # Errors
    ///
    /// [`RuntimeError::InvalidField`] for a negative `now_ns`;
    /// [`RuntimeError::ClockRegression`] when `now_ns` is before the row's
    /// `last_seen_ns`. Both leave the ledger unchanged — a sighting recorded at
    /// an instant that precedes the last one would make the row's own window
    /// impossible.
    pub fn raise(
        &mut self,
        fingerprint: &Fingerprint,
        severity: Severity,
        evidence: &[EvidenceRef],
        now_ns: i64,
    ) -> Result<RaiseOutcome, RuntimeError> {
        let now_ns = unix_ns("AlertLedger.raise.now_ns", now_ns)?;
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
            return Ok(RaiseOutcome {
                alert_id,
                first: true,
                count: 1,
                severity,
                reopened: false,
            });
        };
        if now_ns < existing.last_seen_ns {
            return Err(RuntimeError::ClockRegression {
                field: "AlertRecord.last_seen_ns",
                now_ns,
                previous_ns: existing.last_seen_ns,
            });
        }
        existing.last_seen_ns = now_ns;
        existing.count = existing.count.saturating_add(1);
        if severity > existing.severity {
            existing.severity = severity;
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
        Ok(RaiseOutcome {
            alert_id,
            first: false,
            count: existing.count,
            severity: existing.severity,
            reopened,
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
