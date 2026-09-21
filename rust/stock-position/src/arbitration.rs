//! Deterministic capital arbitration (`plan/impl/IMP-70-VALIDATION.md` §8).
//!
//! §8 freezes four properties for concurrent capital requests:
//!
//! > 동시 request: stable ordering · account snapshot 하나 ·
//! > concentration/pending exposure 반영 · one transaction commit.
//! > permutation test: input request 순서를 랜덤하게 바꿔도 allocation hash 동일.
//!
//! Each one is carried by a type here rather than by a convention:
//!
//! * **stable ordering** — [`ArbitrationRequest::ordering_key`] is
//!   [`stock_domain::time::OrderingKey`], the one ordering rule `IN-0021`
//!   froze. [`arbitrate`] sorts by it and by nothing else; two requests that
//!   share a key are [`PositionError::AmbiguousOrdering`], not a coin flip
//!   broken by `request_id`. Breaking the tie on some other field would make
//!   the batch order depend on a value `IN-0021` says is not an ordering axis.
//! * **account snapshot 하나** — [`arbitrate`] takes exactly one
//!   [`AccountSnapshot`] by reference. There is no overload, no `Vec`, and no
//!   per-strategy equity field anywhere in this module, so IMP-70's 금지
//!   "independent strategy equity 합산" is unexpressible rather than merely
//!   discouraged:
//!
//!   ```compile_fail
//!   # use stock_position::arbitration::{AccountSnapshot, ConcentrationLimits, arbitrate};
//!   # fn demo(kr: &AccountSnapshot, us: &AccountSnapshot, limits: &ConcentrationLimits) {
//!   // Two books cannot be handed to one arbitration.
//!   let _ = arbitrate(kr, us, &[], limits);
//!   # }
//!   ```
//!
//!   The snapshot is also the *only* denominator: [`AccountSnapshot::capital_base`]
//!   is computed once, before the first grant, and every limit in the batch is
//!   measured against that one number. A grant therefore never enlarges the
//!   base it is checked against.
//! * **concentration / pending exposure 반영** — [`ConcentrationLimits`], in
//!   integer parts per million. No threshold is hard-coded: `STRATEGY.md` §6
//!   fixes "포지션 notional 캡 20% 계좌자본" and the ACCUMULATE line "단일 ≤ 10%
//!   계좌자본", i.e. the same axis carries different numbers per sleeve, so the
//!   number is a caller input and only the *axes* are named here.
//! * **one transaction commit** — [`Allocation`] is the atomic unit. Its fields
//!   are private, there is no constructor that takes a single [`Grant`] and no
//!   API that applies one row, so a caller cannot commit half a batch. An
//!   [`Err`] from [`arbitrate`] returns no `Allocation` at all and the snapshot
//!   it borrowed is unchanged — refusal is total.
//!   Stored documents are non-authoritative [`AllocationRecord`] values;
//!   only [`Allocation::verify`] can restore the whole atomic `Allocation`.
//!
//! # Denial axes and the No-Trade code
//!
//! [`DenialReason`] names the four refusals precisely. IMP-70 §15 freezes the
//! *No-Trade memory* vocabulary, where every one of them is the single stable
//! reason `CAPITAL_DENY` — [`DenialReason::no_trade_reason`] is that mapping, so
//! this module keeps the precise cause without minting a second vocabulary next
//! to §15.
//!
//! # Hash framing
//!
//! [`Allocation::allocation_hash`] is lower-case sha256 over an explicit ASCII
//! framing, rule id [`CAPITAL_ALLOCATION_HASH_RULE_ID`]. `stock-domain` already
//! fixes this project's framing — `<utf8 byte length>:<value>` per value, one
//! `key=` prefix per field, newline separated (`stock_domain::package`'s
//! `framed`, used by `package_hash` and `decision_semantic_fingerprint.v1`) —
//! but that helper is `pub(crate)` there and unreachable from this crate, so
//! [`framed`] re-implements the same rule. `stock-runtime`'s `tape` module did
//! the same for the identical reason.
//!
//! [`AllocationRecord::input_digest`] uses rule id
//! [`CAPITAL_ARBITRATION_INPUT_RULE_ID`] and covers the snapshot identity and
//! money, the limits, and every request (including its complete sizing body)
//! in [`OrderingKey`] order. The allocation hash covers that input digest and
//! every grant in decided order. Verification recomputes both from the supplied
//! inputs and compares the complete grants before returning authority.
//! Permutation invariance is therefore structural — the input order never
//! reaches the buffer.
//!
//! # SPEC_CONFLICT — all-or-nothing grants
//!
//! IMP-70 §8 lists no partial allocation, and `STRATEGY.md` §6 sizes a request
//! from a fixed 1R budget, so cutting a request down would silently resize a
//! plan the sizer already produced. [`Grant`] is therefore the full requested
//! occupancy or zero with a [`DenialReason`]; a partial figure is not
//! expressible. If the owner later wants partial fills of a capital request,
//! that is a contract change in §8, not a change here.
//!
//! # SPEC_CONFLICT — the sector axis
//!
//! `STRATEGY.md` §6 calls the cluster line a warning, not a cap: "상관 클러스터
//! … 클러스터별 노출 25% = **표시·회고 의제 경고선**(상한·차단·곱수 아님, §8)".
//! IMP-70 §8 nevertheless requires "concentration … 반영" in arbitration. The
//! resolution kept here is to expose the axis and take its number from the
//! caller: [`ConcentrationLimits::per_sector_ppm`] set to
//! [`PPM_DENOMINATOR`] (100% of the capital base) is non-binding, which is the
//! §6 reading, and any smaller number makes it a cap, which is the §8 reading.
//! This module picks neither number.
//!
//! # Purity
//!
//! No clock, no I/O, no environment and no `f64`. Money is
//! [`stock_domain::numeric::Money`] integers throughout, every sum is
//! `checked_*`, and the only division is the ppm limit, taken in `i128` and
//! floored on a non-negative numerator.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use stock_domain::capital::{CapitalRequest, CapitalRequestBody};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Money;
use stock_domain::time::OrderingKey;

use crate::error::PositionError;

/// Contract id of the allocation-hash rule implemented by [`arbitrate`].
pub const CAPITAL_ALLOCATION_HASH_RULE_ID: &str = "capital_allocation_hash.v1";

/// Contract id for the digest of all framed arbitration inputs.
pub const CAPITAL_ARBITRATION_INPUT_RULE_ID: &str = "capital_arbitration_input.v1";

/// Denominator of every limit in [`ConcentrationLimits`]. A limit equal to this
/// is 100% of the capital base, i.e. non-binding.
pub const PPM_DENOMINATOR: u32 = 1_000_000;

// ── identifiers ──────────────────────────────────────────────────────────────

/// Declares a validated non-blank string identifier.
///
/// `state.rs` has the same shape in its `string_id!`, but a `macro_rules!`
/// definition is scoped to the module that declares it and `state.rs` is not
/// this worker's file, so it cannot be called from here. Promoting that macro
/// to the crate root would remove this copy; it is left as a follow-up rather
/// than an edit to a file this change does not own.
macro_rules! arb_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        ///
        /// Serde routes both directions through the constructor, so a blank id
        /// cannot arrive from a stored allocation any more than from a call site.
        #[derive(
            Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord,
            serde::Serialize, serde::Deserialize
        )]
        #[serde(into = "String", try_from = "String")]
        pub struct $name(String);

        impl $name {
            /// Rejects a blank id.
            pub fn new(id: impl Into<String>) -> Result<$name, PositionError> {
                let id = id.into();
                if id.trim().is_empty() {
                    return Err(PositionError::invalid_field($field, "must not be blank"));
                }
                Ok($name(id))
            }

            /// The validated id.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = PositionError;

            fn try_from(id: String) -> Result<$name, PositionError> {
                $name::new(id)
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

arb_id!(
    /// The account whose book this arbitration runs on.
    ///
    /// `STRATEGY.md` §1 keeps KR and US books completely independent, so this
    /// id is the boundary of one arbitration and never a pair.
    AccountId,
    "account_snapshot.account_id"
);
arb_id!(
    /// Concentration bucket a position and a request belong to.
    ///
    /// Sector membership is decided upstream; arbitration only counts exposure
    /// per bucket.
    SectorId,
    "sector_id"
);
arb_id!(
    /// Identity of one capital request inside a batch.
    RequestId,
    "arbitration_request.request_id"
);

// ── inputs ───────────────────────────────────────────────────────────────────

/// One instrument's exposure already standing in the account.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "PositionExposureWire")]
pub struct PositionExposure {
    instrument: InstrumentId,
    sector: SectorId,
    notional: Money,
}

/// Untrusted shape of [`PositionExposure`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionExposureWire {
    instrument: InstrumentId,
    sector: SectorId,
    notional: Money,
}

impl TryFrom<PositionExposureWire> for PositionExposure {
    type Error = PositionError;

    fn try_from(wire: PositionExposureWire) -> Result<Self, Self::Error> {
        PositionExposure::new(wire.instrument, wire.sector, wire.notional)
    }
}

impl PositionExposure {
    /// Builds an exposure row. A negative notional is refused: a short book is
    /// not expressible in `STRATEGY.md` §7 (long-only), and a negative figure
    /// would quietly buy back concentration headroom.
    pub fn new(
        instrument: InstrumentId,
        sector: SectorId,
        notional: Money,
    ) -> Result<PositionExposure, PositionError> {
        if notional.raw() < 0 {
            return Err(PositionError::invalid_field(
                "position_exposure.notional",
                "must not be negative",
            ));
        }
        Ok(PositionExposure {
            instrument,
            sector,
            notional,
        })
    }

    /// Instrument the exposure belongs to.
    pub const fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// Concentration bucket the instrument belongs to.
    pub const fn sector(&self) -> &SectorId {
        &self.sector
    }

    /// Market exposure currently standing.
    pub const fn notional(&self) -> Money {
        self.notional
    }
}

/// The **one** account picture an arbitration runs against.
///
/// `IMP-40-LIFECYCLE.md` §6 `CapitalAccount` is the persisted shape; this is the
/// read-only projection arbitration needs, pinned to
/// [`AccountSnapshot::snapshot_revision`] (§6 `revision`) so two arbitrations
/// against different pictures cannot produce the same
/// [`Allocation::allocation_hash`].
///
/// Field mapping onto `STRATEGY.md` §1 and IMP-40 §6:
///
/// | field | contract |
/// |---|---|
/// | `cash_available` | §1 "가용현금 = 계좌 현금 − hard_reserved" — already net of hard reservations, which is exactly [`crate::capital::hard_reserved_notional`] |
/// | `pending_exposure` | §6 `cash_reserved` — the sum of reservations already standing |
/// | `positions[].notional` | §6 `deployed_cost` broken out per instrument, because a concentration limit needs the breakdown |
///
/// `capital_base = cash_available + pending_exposure + Σ notional` is therefore a
/// partition of the account with no double count, and it is the single
/// denominator of every limit in the batch.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "AccountSnapshotWire")]
pub struct AccountSnapshot {
    account_id: AccountId,
    snapshot_revision: u64,
    cash_available: Money,
    pending_exposure: Money,
    positions: Vec<PositionExposure>,
}

/// Untrusted shape of [`AccountSnapshot`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountSnapshotWire {
    account_id: AccountId,
    snapshot_revision: u64,
    cash_available: Money,
    pending_exposure: Money,
    positions: Vec<PositionExposure>,
}

impl TryFrom<AccountSnapshotWire> for AccountSnapshot {
    type Error = PositionError;

    fn try_from(wire: AccountSnapshotWire) -> Result<Self, Self::Error> {
        AccountSnapshot::new(
            wire.account_id,
            wire.snapshot_revision,
            wire.cash_available,
            wire.pending_exposure,
            wire.positions,
        )
    }
}

impl AccountSnapshot {
    /// Builds a snapshot, enforcing one money scale, non-negative money and one
    /// row per instrument.
    ///
    /// Two rows for the same instrument would be two answers to "how much of it
    /// do we hold", so they are refused rather than summed. The rows are sorted
    /// by instrument id, which is what makes the hash input independent of the
    /// order the caller happened to read them in.
    pub fn new(
        account_id: AccountId,
        snapshot_revision: u64,
        cash_available: Money,
        pending_exposure: Money,
        positions: Vec<PositionExposure>,
    ) -> Result<AccountSnapshot, PositionError> {
        let scale = cash_available.scale();
        if pending_exposure.scale() != scale {
            return Err(PositionError::ScaleMismatch(
                "account_snapshot.pending_exposure",
            ));
        }
        if cash_available.raw() < 0 {
            return Err(PositionError::invalid_field(
                "account_snapshot.cash_available",
                "must not be negative",
            ));
        }
        if pending_exposure.raw() < 0 {
            return Err(PositionError::invalid_field(
                "account_snapshot.pending_exposure",
                "must not be negative",
            ));
        }
        let mut positions = positions;
        for position in &positions {
            if position.notional.scale() != scale {
                return Err(PositionError::ScaleMismatch(
                    "account_snapshot.positions.notional",
                ));
            }
        }
        positions.sort_by(|left, right| left.instrument.as_str().cmp(right.instrument.as_str()));
        for pair in positions.windows(2) {
            if pair[0].instrument == pair[1].instrument {
                return Err(PositionError::invalid_field(
                    "account_snapshot.positions.instrument",
                    "holds one row per instrument",
                ));
            }
        }
        let snapshot = AccountSnapshot {
            account_id,
            snapshot_revision,
            cash_available,
            pending_exposure,
            positions,
        };
        // Reject at construction rather than at the first limit computation.
        snapshot.capital_base()?;
        Ok(snapshot)
    }

    /// Account the snapshot belongs to.
    pub const fn account_id(&self) -> &AccountId {
        &self.account_id
    }

    /// Revision of the account picture this snapshot was taken at.
    pub const fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision
    }

    /// Cash free of hard reservations (`STRATEGY.md` §1).
    pub const fn cash_available(&self) -> Money {
        self.cash_available
    }

    /// Reservations already standing against the account.
    pub const fn pending_exposure(&self) -> Money {
        self.pending_exposure
    }

    /// Exposure rows, sorted by instrument id.
    pub fn positions(&self) -> &[PositionExposure] {
        &self.positions
    }

    /// Money scale shared by every amount in the snapshot.
    pub const fn scale(&self) -> u8 {
        self.cash_available.scale()
    }

    /// `cash_available + pending_exposure + Σ notional` — the single denominator
    /// of every limit in a batch.
    pub fn capital_base(&self) -> Result<Money, PositionError> {
        let mut total = self.cash_available.raw();
        total = total
            .checked_add(self.pending_exposure.raw())
            .ok_or(PositionError::Overflow("account_snapshot.capital_base"))?;
        for position in &self.positions {
            total = total
                .checked_add(position.notional.raw())
                .ok_or(PositionError::Overflow("account_snapshot.capital_base"))?;
        }
        Ok(Money::new(total, self.scale())?)
    }
}

/// The concentration and pending-exposure ceilings, in integer parts per
/// million of [`AccountSnapshot::capital_base`].
///
/// The axes are named by `STRATEGY.md` §6; the numbers are not. §6 gives
/// "포지션 notional 캡 20% 계좌자본" for a SWING position and "단일 ≤ 10%
/// 계좌자본" for an ACCUMULATE one, so a single hard-coded constant would be
/// wrong for one of them. Every number arrives from the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ConcentrationLimitsWire")]
pub struct ConcentrationLimits {
    per_instrument_ppm: u32,
    per_sector_ppm: u32,
    pending_exposure_ppm: u32,
}

/// Untrusted shape of [`ConcentrationLimits`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ConcentrationLimitsWire {
    per_instrument_ppm: u32,
    per_sector_ppm: u32,
    pending_exposure_ppm: u32,
}

impl TryFrom<ConcentrationLimitsWire> for ConcentrationLimits {
    type Error = PositionError;

    fn try_from(wire: ConcentrationLimitsWire) -> Result<Self, Self::Error> {
        ConcentrationLimits::new(
            wire.per_instrument_ppm,
            wire.per_sector_ppm,
            wire.pending_exposure_ppm,
        )
    }
}

impl ConcentrationLimits {
    /// Builds the limit set. A limit above [`PPM_DENOMINATOR`] is refused: a
    /// ceiling larger than the whole account is not a ceiling, and accepting it
    /// would hide a caller that fed basis points into a ppm field.
    pub fn new(
        per_instrument_ppm: u32,
        per_sector_ppm: u32,
        pending_exposure_ppm: u32,
    ) -> Result<ConcentrationLimits, PositionError> {
        for (field, ppm) in [
            (
                "concentration_limits.per_instrument_ppm",
                per_instrument_ppm,
            ),
            ("concentration_limits.per_sector_ppm", per_sector_ppm),
            (
                "concentration_limits.pending_exposure_ppm",
                pending_exposure_ppm,
            ),
        ] {
            if ppm > PPM_DENOMINATOR {
                return Err(PositionError::invalid_field(
                    field,
                    "must not exceed 1_000_000 ppm of the capital base",
                ));
            }
        }
        Ok(ConcentrationLimits {
            per_instrument_ppm,
            per_sector_ppm,
            pending_exposure_ppm,
        })
    }

    /// Ceiling on one instrument's exposure.
    pub const fn per_instrument_ppm(&self) -> u32 {
        self.per_instrument_ppm
    }

    /// Ceiling on one sector's exposure. See the module's sector SPEC_CONFLICT
    /// note for why [`PPM_DENOMINATOR`] here means "warning line only".
    pub const fn per_sector_ppm(&self) -> u32 {
        self.per_sector_ppm
    }

    /// Ceiling on the total of reservations standing against the account.
    pub const fn pending_exposure_ppm(&self) -> u32 {
        self.pending_exposure_ppm
    }
}

/// One concurrent request for account capital.
///
/// The amounts are not re-declared here: they are read from
/// [`stock_domain::capital::CapitalRequest`], which `STRATEGY.md` §3-5 already
/// makes the runtime instance of a sizing decision.
///
/// * [`CapitalRequest::requested_capital`] ("capital occupancy being asked for")
///   is what the grant takes from [`AccountSnapshot::cash_available`] and what
///   it adds to [`AccountSnapshot::pending_exposure`] — occupying cash *is*
///   becoming a reservation.
/// * [`CapitalRequest::exposure_notional`] ("market exposure the position would
///   carry") is what the per-instrument and per-sector ceilings count, because
///   §6's caps are stated on notional, not on cash.
///
/// `stock_domain::capital::CapitalPolicy` is deliberately **not** an input: it
/// is the authoring-side declaration and carries no money at all (its own module
/// docs: "Typed references only, no money"), so arbitration has nothing to read
/// from it. The sizing mode still reaches the hash, through
/// `CapitalRequest::body`'s tag.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ArbitrationRequestWire")]
pub struct ArbitrationRequest {
    request_id: RequestId,
    ordering_key: OrderingKey,
    instrument: InstrumentId,
    sector: SectorId,
    request: CapitalRequest,
}

/// Untrusted shape of [`ArbitrationRequest`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ArbitrationRequestWire {
    request_id: RequestId,
    ordering_key: OrderingKey,
    instrument: InstrumentId,
    sector: SectorId,
    request: CapitalRequest,
}

impl TryFrom<ArbitrationRequestWire> for ArbitrationRequest {
    type Error = PositionError;

    fn try_from(wire: ArbitrationRequestWire) -> Result<Self, Self::Error> {
        ArbitrationRequest::new(
            wire.request_id,
            wire.ordering_key,
            wire.instrument,
            wire.sector,
            wire.request,
        )
    }
}

impl ArbitrationRequest {
    /// Builds a request.
    ///
    /// The money invariants are re-checked even though
    /// [`CapitalRequest::new`] enforces them, because that struct's fields are
    /// public and a struct literal bypasses its constructor. A blank
    /// `ordering_key.stable_id` is refused for the same reason `IN-0021` calls
    /// it "the final determinism guarantee": a blank final tie-break cannot
    /// distinguish two requests.
    pub fn new(
        request_id: RequestId,
        ordering_key: OrderingKey,
        instrument: InstrumentId,
        sector: SectorId,
        request: CapitalRequest,
    ) -> Result<ArbitrationRequest, PositionError> {
        if ordering_key.stable_id.trim().is_empty() {
            return Err(PositionError::invalid_field(
                "arbitration_request.ordering_key.stable_id",
                "must not be blank",
            ));
        }
        if request.scenario_id.trim().is_empty() {
            return Err(PositionError::invalid_field(
                "arbitration_request.request.scenario_id",
                "must not be blank",
            ));
        }
        request.body.validate()?;
        for (field, amount) in [
            (
                "arbitration_request.request.requested_capital",
                request.requested_capital,
            ),
            (
                "arbitration_request.request.exposure_notional",
                request.exposure_notional,
            ),
        ] {
            if amount.raw() < 0 {
                return Err(PositionError::invalid_field(field, "must not be negative"));
            }
        }
        if request.requested_capital.scale() != request.exposure_notional.scale() {
            return Err(PositionError::ScaleMismatch("arbitration_request.request"));
        }
        Ok(ArbitrationRequest {
            request_id,
            ordering_key,
            instrument,
            sector,
            request,
        })
    }

    /// Identity of the request inside its batch.
    pub const fn request_id(&self) -> &RequestId {
        &self.request_id
    }

    /// The only ordering axis (`IN-0021`).
    pub const fn ordering_key(&self) -> &OrderingKey {
        &self.ordering_key
    }

    /// Instrument the capital would be deployed into.
    pub const fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// Concentration bucket the instrument belongs to.
    pub const fn sector(&self) -> &SectorId {
        &self.sector
    }

    /// The domain request this arbitration reads its amounts from.
    pub const fn request(&self) -> &CapitalRequest {
        &self.request
    }

    /// Capital occupancy asked for — the cash and pending-exposure axis.
    pub const fn requested(&self) -> Money {
        self.request.requested_capital
    }

    /// Market exposure the position would carry — the concentration axis.
    pub const fn exposure(&self) -> Money {
        self.request.exposure_notional
    }
}

// ── outputs ──────────────────────────────────────────────────────────────────

code_enum! {
    /// Why a request was refused.
    ///
    /// All four map onto the single IMP-70 §15 No-Trade reason `CAPITAL_DENY`
    /// ([`DenialReason::no_trade_reason`]); the split exists so the batch can
    /// say *which* ceiling bound, which §15's coarse code cannot.
    pub enum DenialReason {
        /// The request wanted more occupancy than the remaining
        /// [`AccountSnapshot::cash_available`] left in this batch.
        InsufficientCash => "INSUFFICIENT_CASH",
        /// Granting would push total standing reservations past
        /// [`ConcentrationLimits::pending_exposure_ppm`].
        PendingExposureLimit => "PENDING_EXPOSURE_LIMIT",
        /// Granting would push this instrument past
        /// [`ConcentrationLimits::per_instrument_ppm`].
        InstrumentConcentration => "INSTRUMENT_CONCENTRATION",
        /// Granting would push this sector past
        /// [`ConcentrationLimits::per_sector_ppm`].
        SectorConcentration => "SECTOR_CONCENTRATION",
    }
}

impl DenialReason {
    /// The IMP-70 §15 No-Trade memory reason every capital denial records.
    ///
    /// §15 freezes eight stable reasons and `CAPITAL_DENY` is the one for
    /// capital; this module does not add a ninth.
    pub const fn no_trade_reason(self) -> &'static str {
        "CAPITAL_DENY"
    }
}

/// One request's outcome inside an [`Allocation`].
///
/// Granted is all or nothing (see the module's all-or-nothing SPEC_CONFLICT):
/// `denial.is_some()` implies `granted == 0`, and `denial.is_none()` means the
/// full [`ArbitrationRequest::requested`] was granted — which may itself be zero
/// for a claim that only reserves. These guarantees apply inside a verified
/// [`Allocation`]; a deserialized grant in an [`AllocationRecord`] is untrusted.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    request_id: RequestId,
    granted: Money,
    denial: Option<DenialReason>,
}

impl Grant {
    /// Request this outcome belongs to.
    pub const fn request_id(&self) -> &RequestId {
        &self.request_id
    }

    /// Capital occupancy granted. Zero whenever [`Grant::denial`] is set.
    pub const fn granted(&self) -> Money {
        self.granted
    }

    /// Why the request was refused, if it was.
    pub const fn denial(&self) -> Option<DenialReason> {
        self.denial
    }

    /// Whether the request was granted.
    pub const fn is_granted(&self) -> bool {
        self.denial.is_none()
    }
}

/// The atomic result of one arbitration — IMP-70 §8's "one transaction commit".
///
/// There is no API that applies, extracts or amends a single [`Grant`]: a caller
/// either commits this value or commits nothing. The fields are private and the
/// only creation paths are [`arbitrate`] and [`Allocation::verify`]. A stored
/// document cannot become authoritative without replay against its inputs.
///
/// ```compile_fail,E0277
/// use stock_position::Allocation;
/// let _ = serde_json::from_str::<Allocation>("{}");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Allocation {
    account_id: AccountId,
    snapshot_revision: u64,
    grants: Vec<Grant>,
    allocation_hash: String,
    input_digest: String,
}

/// Non-authoritative stored/wire document for an entire allocation.
///
/// Deserialization and [`AllocationRecord::validate`] check only shape, never
/// whether these grants were produced by arbitration. Call [`Allocation::verify`]
/// with the original inputs to obtain authority; this document is not a commit.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationRecord {
    /// Claimed account identity, checked against the supplied snapshot.
    pub account_id: AccountId,
    /// Claimed snapshot revision, checked against the supplied snapshot.
    pub snapshot_revision: u64,
    /// Claimed outcomes in decided order; untrusted until verification.
    pub grants: Vec<Grant>,
    /// Claimed `capital_allocation_hash.v1` digest.
    pub allocation_hash: String,
    /// Claimed `capital_arbitration_input.v1` digest of the complete inputs.
    pub input_digest: String,
}

impl AllocationRecord {
    /// Checks document shape only; success is NON-authoritative.
    ///
    /// Checks digest syntax, unique request ids, a common money scale,
    /// non-negative grants and zero grants on denials. It cannot establish
    /// that a grant matches the request or either digest matches its inputs.
    pub fn validate(&self) -> Result<(), PositionError> {
        for (field, digest) in [
            ("allocation.allocation_hash", &self.allocation_hash),
            ("allocation.input_digest", &self.input_digest),
        ] {
            if digest.len() != 64
                || !digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err(PositionError::invalid_field(
                    field,
                    "must be a lower-case sha256 hex digest",
                ));
            }
        }
        let mut seen: BTreeMap<&str, ()> = BTreeMap::new();
        let mut scale: Option<u8> = None;
        for grant in &self.grants {
            if seen.insert(grant.request_id.as_str(), ()).is_some() {
                return Err(PositionError::invalid_field(
                    "allocation.grants.request_id",
                    "must appear once per allocation",
                ));
            }
            match scale {
                None => scale = Some(grant.granted.scale()),
                Some(scale) if scale != grant.granted.scale() => {
                    return Err(PositionError::ScaleMismatch("allocation.grants.granted"));
                }
                Some(_) => {}
            }
            if grant.granted.raw() < 0 {
                return Err(PositionError::invalid_field(
                    "allocation.grants.granted",
                    "must not be negative",
                ));
            }
            if grant.denial.is_some() && grant.granted.raw() != 0 {
                return Err(PositionError::invalid_field(
                    "allocation.grants.granted",
                    "a denied request is granted nothing",
                ));
            }
        }
        Ok(())
    }
}

impl Allocation {
    /// Verifies a non-authoritative record by replaying the complete batch.
    ///
    /// Mismatches are checked in order: input digest (including the claimed
    /// account/revision), allocation hash, then grants. Shape checks alone
    /// never authorize a record. Invalid arbitration inputs retain their
    /// normal errors. Every error returns no allocation and mutates no input.
    pub fn verify(
        record: AllocationRecord,
        snapshot: &AccountSnapshot,
        requests: &[ArbitrationRequest],
        limits: &ConcentrationLimits,
    ) -> Result<Allocation, PositionError> {
        let ordered = ordered_requests(snapshot, requests)?;
        if record.input_digest != hash_inputs(snapshot, limits, &ordered)
            || record.account_id != snapshot.account_id
            || record.snapshot_revision != snapshot.snapshot_revision
        {
            return Err(PositionError::AllocationForged {
                axis: "input_digest",
            });
        }
        let allocation = arbitrate(snapshot, requests, limits)?;
        if record.allocation_hash != allocation.allocation_hash {
            return Err(PositionError::AllocationForged {
                axis: "allocation_hash",
            });
        }
        if record.grants != allocation.grants {
            return Err(PositionError::AllocationForged { axis: "grants" });
        }
        Ok(allocation)
    }

    /// Copies the complete allocation into a non-authoritative wire document.
    pub fn record(&self) -> AllocationRecord {
        AllocationRecord {
            account_id: self.account_id.clone(),
            snapshot_revision: self.snapshot_revision,
            grants: self.grants.clone(),
            allocation_hash: self.allocation_hash.clone(),
            input_digest: self.input_digest.clone(),
        }
    }

    /// Account the allocation belongs to.
    pub const fn account_id(&self) -> &AccountId {
        &self.account_id
    }

    /// Revision of the snapshot the allocation was decided against.
    pub const fn snapshot_revision(&self) -> u64 {
        self.snapshot_revision
    }

    /// Outcomes, in decided order (ascending [`OrderingKey`]).
    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    /// The `capital_allocation_hash.v1` digest.
    pub fn allocation_hash(&self) -> &str {
        &self.allocation_hash
    }

    /// Total occupancy the batch grants.
    pub fn total_granted(&self, scale: u8) -> Result<Money, PositionError> {
        let mut total: i64 = 0;
        for grant in &self.grants {
            if grant.granted.scale() != scale {
                return Err(PositionError::ScaleMismatch("allocation.total_granted"));
            }
            total = total
                .checked_add(grant.granted.raw())
                .ok_or(PositionError::Overflow("allocation.total_granted"))?;
        }
        Ok(Money::new(total, scale)?)
    }
}

// ── arbitration ──────────────────────────────────────────────────────────────

/// Allocates one account's capital across concurrent requests
/// (`plan/impl/IMP-70-VALIDATION.md` §8).
///
/// Order of work:
///
/// 1. Every request's money scale must equal the snapshot's, and no
///    `request_id` may repeat — a batch is a set, not a bag.
/// 2. Sort by [`OrderingKey`] alone. Two requests sharing a key are
///    [`PositionError::AmbiguousOrdering`]: `IN-0021` makes the key the whole
///    ordering rule, so there is no second field to break the tie with, and
///    picking one anyway would make the result depend on input order — the
///    exact thing §8's permutation test forbids.
/// 3. Compute [`AccountSnapshot::capital_base`] **once** and derive the three
///    ceilings from it. They do not move as grants are made.
/// 4. Walk the sorted batch, granting in full or refusing. The refusal order is
///    fixed — cash, pending exposure, instrument, sector — so the reported
///    cause is a function of the request and not of which check ran first.
/// 5. Frame and hash the whole decided batch.
///
/// # Errors
///
/// Any [`Err`] is total: no partial [`Allocation`] is produced and the borrowed
/// snapshot is untouched. A *denial* is not an error — it is a
/// [`Grant`] inside a successful allocation.
pub fn arbitrate(
    snapshot: &AccountSnapshot,
    requests: &[ArbitrationRequest],
    limits: &ConcentrationLimits,
) -> Result<Allocation, PositionError> {
    let scale = snapshot.scale();
    let ordered = ordered_requests(snapshot, requests)?;
    let input_digest = hash_inputs(snapshot, limits, &ordered);

    let base = snapshot.capital_base()?.raw();
    let instrument_cap = ppm_of(
        "arbitrate.per_instrument_limit",
        base,
        limits.per_instrument_ppm,
    )?;
    let sector_cap = ppm_of("arbitrate.per_sector_limit", base, limits.per_sector_ppm)?;
    let pending_cap = ppm_of(
        "arbitrate.pending_exposure_limit",
        base,
        limits.pending_exposure_ppm,
    )?;

    let mut cash = snapshot.cash_available.raw();
    let mut pending = snapshot.pending_exposure.raw();
    let mut by_instrument: BTreeMap<String, i64> = BTreeMap::new();
    let mut by_sector: BTreeMap<String, i64> = BTreeMap::new();
    for position in &snapshot.positions {
        by_instrument.insert(
            position.instrument.as_str().to_string(),
            position.notional.raw(),
        );
        let bucket = by_sector
            .entry(position.sector.as_str().to_string())
            .or_insert(0);
        *bucket = bucket
            .checked_add(position.notional.raw())
            .ok_or(PositionError::Overflow("arbitrate.sector_exposure"))?;
    }

    let zero = Money::new(0, scale)?;
    let mut grants = Vec::with_capacity(ordered.len());
    for request in ordered {
        let want_cash = request.requested().raw();
        let want_exposure = request.exposure().raw();
        let instrument_key = request.instrument.as_str().to_string();
        let sector_key = request.sector.as_str().to_string();
        let instrument_after = by_instrument
            .get(&instrument_key)
            .copied()
            .unwrap_or(0)
            .checked_add(want_exposure)
            .ok_or(PositionError::Overflow("arbitrate.instrument_exposure"))?;
        let sector_after = by_sector
            .get(&sector_key)
            .copied()
            .unwrap_or(0)
            .checked_add(want_exposure)
            .ok_or(PositionError::Overflow("arbitrate.sector_exposure"))?;
        let pending_after = pending
            .checked_add(want_cash)
            .ok_or(PositionError::Overflow("arbitrate.pending_exposure"))?;

        let denial = if want_cash > cash {
            Some(DenialReason::InsufficientCash)
        } else if pending_after > pending_cap {
            Some(DenialReason::PendingExposureLimit)
        } else if instrument_after > instrument_cap {
            Some(DenialReason::InstrumentConcentration)
        } else if sector_after > sector_cap {
            Some(DenialReason::SectorConcentration)
        } else {
            None
        };

        let granted = match denial {
            Some(_) => zero,
            None => {
                cash -= want_cash;
                pending = pending_after;
                by_instrument.insert(instrument_key, instrument_after);
                by_sector.insert(sector_key, sector_after);
                request.requested()
            }
        };
        grants.push(Grant {
            request_id: request.request_id.clone(),
            granted,
            denial,
        });
    }

    let allocation_hash = hash_allocation(&input_digest, &grants);
    Ok(Allocation {
        account_id: snapshot.account_id.clone(),
        snapshot_revision: snapshot.snapshot_revision,
        grants,
        allocation_hash,
        input_digest,
    })
}

/// Validates batch invariants and applies the sole IN-0021 ordering rule.
fn ordered_requests<'a>(
    snapshot: &AccountSnapshot,
    requests: &'a [ArbitrationRequest],
) -> Result<Vec<&'a ArbitrationRequest>, PositionError> {
    let mut seen: BTreeMap<&str, ()> = BTreeMap::new();
    for request in requests {
        if request.requested().scale() != snapshot.scale()
            || request.exposure().scale() != snapshot.scale()
        {
            return Err(PositionError::ScaleMismatch(
                "arbitrate.request.money_scale",
            ));
        }
        if seen.insert(request.request_id.as_str(), ()).is_some() {
            return Err(PositionError::invalid_field(
                "arbitrate.requests.request_id",
                "must appear once per batch",
            ));
        }
    }
    let mut ordered: Vec<&ArbitrationRequest> = requests.iter().collect();
    ordered.sort_by(|left, right| left.ordering_key.cmp(&right.ordering_key));
    for pair in ordered.windows(2) {
        if pair[0].ordering_key == pair[1].ordering_key {
            return Err(PositionError::AmbiguousOrdering {
                stable_id: pair[0].ordering_key.stable_id.clone(),
            });
        }
    }
    Ok(ordered)
}

/// `floor(base * ppm / 1_000_000)` in `i128`, for a non-negative `base`.
///
/// `base` is the sum of three non-negative figures, so the floor is also the
/// truncation and the result cannot be negative.
fn ppm_of(field: &'static str, base: i64, ppm: u32) -> Result<i64, PositionError> {
    let product = i128::from(base) * i128::from(ppm);
    let limit = product / i128::from(PPM_DENOMINATOR);
    i64::try_from(limit).map_err(|_| PositionError::Overflow(field))
}

// ── hashing ──────────────────────────────────────────────────────────────────

/// Appends `<utf8 byte length>:<value>` — the framing that keeps a value
/// containing a separator from impersonating the next field.
///
/// See the module docs for why this re-implements `stock_domain::package`'s
/// `framed` rather than calling it.
pub fn framed(buf: &mut String, value: &str) {
    buf.push_str(&value.len().to_string());
    buf.push(':');
    buf.push_str(value);
}

/// Appends a field line `key=<framed value>\n`.
fn field(buf: &mut String, key: &str, value: &str) {
    buf.push_str(key);
    buf.push('=');
    framed(buf, value);
    buf.push('\n');
}

/// Builds the `capital_arbitration_input.v1` digest from the complete inputs.
///
/// The input contains the snapshot identity and money, the limits, and every
/// request in validated OrderingKey order. The caller's order is never written, so
/// permutation invariance is a property of the framing rather than of a test.
fn hash_inputs(
    snapshot: &AccountSnapshot,
    limits: &ConcentrationLimits,
    ordered: &[&ArbitrationRequest],
) -> String {
    let mut buf = String::new();
    buf.push_str(CAPITAL_ARBITRATION_INPUT_RULE_ID);
    buf.push('\n');
    field(&mut buf, "account_id", snapshot.account_id.as_str());
    field(
        &mut buf,
        "snapshot_revision",
        &snapshot.snapshot_revision.to_string(),
    );
    field(&mut buf, "scale", &snapshot.scale().to_string());
    field(
        &mut buf,
        "cash_available",
        &snapshot.cash_available.raw().to_string(),
    );
    field(
        &mut buf,
        "pending_exposure",
        &snapshot.pending_exposure.raw().to_string(),
    );
    for position in &snapshot.positions {
        buf.push_str("position=");
        framed(&mut buf, position.instrument.as_str());
        buf.push('=');
        framed(&mut buf, position.sector.as_str());
        buf.push('=');
        framed(&mut buf, &position.notional.raw().to_string());
        buf.push('\n');
    }
    field(
        &mut buf,
        "per_instrument_ppm",
        &limits.per_instrument_ppm.to_string(),
    );
    field(
        &mut buf,
        "per_sector_ppm",
        &limits.per_sector_ppm.to_string(),
    );
    field(
        &mut buf,
        "pending_exposure_ppm",
        &limits.pending_exposure_ppm.to_string(),
    );
    for request in ordered {
        let key = &request.ordering_key;
        field(&mut buf, "grant.request_id", request.request_id.as_str());
        field(
            &mut buf,
            "grant.engine_delivery_seq",
            &key.engine_delivery_seq.to_string(),
        );
        field(
            &mut buf,
            "grant.priority_class",
            &key.priority_class.to_string(),
        );
        field(&mut buf, "grant.source_seq", &key.source_seq.to_string());
        field(&mut buf, "grant.stable_id", &key.stable_id);
        field(&mut buf, "grant.instrument", request.instrument.as_str());
        field(&mut buf, "grant.sector", request.sector.as_str());
        field(&mut buf, "grant.scenario_id", &request.request.scenario_id);
        field(
            &mut buf,
            "grant.scenario_revision",
            &request.request.scenario_revision.to_string(),
        );
        field(&mut buf, "grant.horizon", request.request.horizon.code());
        field(
            &mut buf,
            "grant.body_kind",
            request.request.body.kind_code(),
        );
        field(
            &mut buf,
            "grant.requested",
            &request.requested().raw().to_string(),
        );
        field(
            &mut buf,
            "grant.exposure",
            &request.exposure().raw().to_string(),
        );
        match &request.request.body {
            CapitalRequestBody::RiskBased {
                loss_at_invalidation,
                planned_tranches,
            } => {
                amount_field(
                    &mut buf,
                    "request.loss_at_invalidation",
                    *loss_at_invalidation,
                );
                field(
                    &mut buf,
                    "request.planned_tranches",
                    &planned_tranches.to_string(),
                );
            }
            CapitalRequestBody::TargetWeight {
                target_weight_bps,
                accumulation_plan,
                remaining_bps,
                pending_qty,
            } => {
                field(
                    &mut buf,
                    "request.target_weight_bps",
                    &target_weight_bps.to_string(),
                );
                field(&mut buf, "request.accumulation_plan", accumulation_plan);
                field(
                    &mut buf,
                    "request.remaining_bps",
                    &remaining_bps.to_string(),
                );
                amount_field(&mut buf, "request.pending_qty", *pending_qty);
            }
            CapitalRequestBody::FixedNotional { notional } => {
                amount_field(&mut buf, "request.notional", *notional);
            }
        }
    }
    hex::encode(Sha256::digest(buf.as_bytes()))
}

/// Frames an amount with its scale, including request-body money and quantity.
fn amount_field(buf: &mut String, key: &str, amount: Money) {
    buf.push_str(key);
    buf.push('=');
    framed(buf, &amount.raw().to_string());
    buf.push('=');
    framed(buf, &amount.scale().to_string());
    buf.push('\n');
}

/// Binds every decided grant to the digest of the complete arbitration inputs.
fn hash_allocation(input_digest: &str, grants: &[Grant]) -> String {
    let mut buf = String::new();
    buf.push_str(CAPITAL_ALLOCATION_HASH_RULE_ID);
    buf.push('\n');
    field(&mut buf, "input_digest", input_digest);
    for grant in grants {
        field(&mut buf, "grant.request_id", grant.request_id.as_str());
        amount_field(&mut buf, "grant.granted", grant.granted);
        field(
            &mut buf,
            "grant.denial",
            grant.denial.map_or("-", DenialReason::code),
        );
    }
    hex::encode(Sha256::digest(buf.as_bytes()))
}
