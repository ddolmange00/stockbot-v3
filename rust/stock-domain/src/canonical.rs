//! Canonical source datasets — `fundamentals.v1`, `events.v1`,
//! `corporate_actions.v1` (`ARCHITECTURE.md` §6, `STRATEGY.md` §9,
//! `plan/impl/IMP-50-DATA.md` §2/§13/§14/§15, GPT-PROPOSAL-0004 §1~§6).
//!
//! [`crate::arrow_schema`] owns the column layout; this module owns the rules a
//! row has to satisfy before it may be committed. The two are deliberately
//! separate files for the same reason the lake keeps `schema` apart from
//! `commit`: a column list is a shape, and a shape cannot say that an
//! adjustment factor without a parent action is not a fact.
//!
//! Four rules run through every one of the three datasets:
//!
//! * **Exact integers.** A provider value is `value_raw` + `value_scale`, never
//!   `f64` — a cash dividend of `0.1` that becomes `0.09999999999999999` is a
//!   different amount than the filing states.
//! * **Three clocks, no fabrication.** `occurred` / `available` / `ingested`
//!   belong to the source row; `decision_at` is stamped by the consumer that
//!   makes a decision and is therefore **not a column here**. A source that
//!   publishes a date without a time gets `available_at_ns = NULL` +
//!   `available_date` + `availability_policy = NEXT_SESSION`; stamping that date
//!   as midnight would claim an instant the provider never gave
//!   (`IMP-50-DATA.md` §13, `STRATEGY.md` §9 DAT-11).
//! * **Append-only revisions.** A restatement is `revision + 1` with
//!   `supersedes` pointing at the row it replaces, never an overwrite.
//! * **Provider-native codes are preserved, canonical codes are closed.**
//!   `source_metric_id` / `source_event_kind` keep the provider's own key
//!   verbatim, and a canonical code this build does not know is refused rather
//!   than mapped to something plausible.
//!
//! Vocabularies that the frozen documents do not yet fix — the canonical metric
//! list (`UNKNOWN-METRIC-VOCAB`), the canonical event-kind list
//! (`UNKNOWN-EVENT-KIND-VOCAB`), the KR corporate-action provider authority
//! matrix (`UNKNOWN-PROVIDER-AUTHORITY-KR-CA`) and the cash-dividend adjustment
//! policy (`UNKNOWN-DIVIDEND-FACTOR-POLICY`) — are validated structurally only,
//! and the one case where guessing would produce a number out of nothing (a
//! dividend adjustment factor) is refused outright.

use std::collections::HashMap;
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, Date32Array, FixedSizeBinaryArray, Int32Array, Int64Array, PrimitiveArray,
    RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use arrow::datatypes::{ArrowPrimitiveType, Schema};
use sha2::{Digest, Sha256};

use crate::arrow_schema::{corporate_actions_schema, events_schema, fundamentals_schema};
use crate::error::DomainError;
use crate::numeric::MAX_SCALE;
use crate::quality::Quality;

/// Dataset name of `fundamentals.v1` — the directory below `lake/canonical`.
pub const FUNDAMENTALS_DATASET: &str = "fundamentals";
/// Dataset name of `events.v1`.
pub const EVENTS_DATASET: &str = "events";
/// Dataset name of `corporate_actions.v1`.
pub const CORPORATE_ACTIONS_DATASET: &str = "corporate_actions";

/// Nanoseconds in one day. Used only to recognise a fabricated midnight and to
/// place a nanosecond instant on the UTC calendar.
const NS_PER_DAY: i64 = 86_400 * 1_000_000_000;

code_enum! {
    /// Period a fundamentals fact covers (GPT-PROPOSAL-0004 §1 `fiscal_kind`).
    ///
    /// `TTM` is a canonical derivation, not a provider period: it may only be
    /// built from quarters that were already public at the row's own
    /// availability, which is why it carries its own `source_revision`.
    pub enum FiscalKind {
        /// Full fiscal year.
        Fy => "FY",
        /// Quarter.
        Q => "Q",
        /// Half year.
        H => "H",
        /// Trailing twelve months (canonical derivation).
        Ttm => "TTM",
    }
}

code_enum! {
    /// How exactly the source states public availability
    /// (GPT-PROPOSAL-0004 §4).
    ///
    /// `NEXT_SESSION` is the *only* honest answer for a date-only source: the
    /// filing is public somewhere inside that day, so the first instant a
    /// decision may use it is the next session. `EXACT` requires a real
    /// instant — SEC acceptance, or a DART receipt time when one is present.
    pub enum AvailabilityPolicy {
        /// Source gave an instant; `available_at_ns` is that instant.
        Exact => "EXACT",
        /// Source gave a date only; usable from the next session.
        NextSession => "NEXT_SESSION",
    }
}

code_enum! {
    /// Which of the four corporate-action layers a row states
    /// (`STRATEGY.md` §2 four-way split, `IMP-50-DATA.md` §14,
    /// GPT-PROPOSAL-0004 §3).
    ///
    /// Layer 1 and layer 2 share a dataset so that a factor can never be read
    /// without the terms it was derived from; they are told apart by this
    /// column rather than by which columns happen to be filled. Layers 3
    /// (strategy price policy) and 4 (account cash/quantity mutation) are not
    /// in this dataset at all.
    pub enum CorporateActionRecordKind {
        /// Layer 1 — the source's own terms.
        RawEvent => "RAW_EVENT",
        /// Layer 2 — a deterministic factor derived from a layer-1 row.
        AdjustmentFactor => "ADJUSTMENT_FACTOR",
    }
}

code_enum! {
    /// Canonical corporate-action kind (GPT-PROPOSAL-0004 §3 `action_kind`).
    ///
    /// The frozen table lists these seven and then `...`; the list is therefore
    /// **not** closed upstream. This build closes it: a provider kind that maps
    /// to none of these is refused, because the alternative — inventing a
    /// canonical label at the adapter — is how one action ends up with two
    /// names. Extending the vocabulary is a deliberate edit here.
    pub enum CorporateActionKind {
        /// Share split.
        Split => "SPLIT",
        /// Reverse split / consolidation.
        ReverseSplit => "REVERSE_SPLIT",
        /// Cash or stock dividend.
        Dividend => "DIVIDEND",
        /// Rights issue.
        Rights => "RIGHTS",
        /// Merger.
        Merger => "MERGER",
        /// Name change.
        Rename => "RENAME",
        /// Delisting.
        Delist => "DELIST",
    }
}

// ── date helpers ───────────────────────────────────────────────────────────

/// `YYYY-MM-DD` → days since the Unix epoch (the Arrow `Date32` encoding).
///
/// Calendar-exact, including leap years: a shape check alone would accept
/// `2026-02-30` and place it one day past February.
pub fn date32_from_iso(value: &str) -> Result<i32, DomainError> {
    let bytes = value.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return Err(DomainError::InvalidDate);
    }
    let year: i32 = value[..4].parse().map_err(|_| DomainError::InvalidDate)?;
    let month: u32 = value[5..7].parse().map_err(|_| DomainError::InvalidDate)?;
    let day: u32 = value[8..].parse().map_err(|_| DomainError::InvalidDate)?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return Err(DomainError::InvalidDate);
    }
    Ok(days_from_civil(year, month, day))
}

/// Days since the Unix epoch → `YYYY-MM-DD`.
pub fn date32_to_iso(days: i32) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The UTC calendar date a nanosecond instant falls on.
///
/// UTC, not a market-local calendar: this is used to compare a date column with
/// an instant column of the *same* row (ex-date against announcement), and a
/// second timezone rule here would be a second calendar the trading-day
/// calendar does not own.
fn date32_of_instant(ns: i64) -> i32 {
    // Floor division: instants before 1970 must round down, not toward zero.
    (ns.div_euclid(NS_PER_DAY)) as i32
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Howard Hinnant's `days_from_civil`: era-based, exact for the whole `i32`
/// range and free of any lookup table.
fn days_from_civil(year: i32, month: u32, day: u32) -> i32 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = month as i32;
    let day = day as i32;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`].
fn civil_from_days(days: i32) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

// ── row contracts ──────────────────────────────────────────────────────────

/// One canonical fundamentals fact (GPT-PROPOSAL-0004 §1, long format).
///
/// Borrowed rather than owned: the batch validator reads straight out of the
/// Arrow arrays, and copying 25 strings per row to check them would allocate
/// more than the commit itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FundamentalsRow<'a> {
    /// Immutable row identity (source identity + revision).
    pub fact_id: &'a str,
    /// Permanent canonical security id, never a raw ticker.
    pub instrument_id: &'a str,
    /// Fiscal period start, when the source states one.
    pub fiscal_start: Option<i32>,
    /// Fiscal period end.
    pub fiscal_end: i32,
    /// [`FiscalKind`] code.
    pub fiscal_kind: &'a str,
    /// Canonical metric vocabulary id.
    pub metric_id: &'a str,
    /// Unmodified provider taxonomy key.
    pub source_metric_id: &'a str,
    /// Exact scaled numeric value.
    pub value_raw: Option<i64>,
    /// Decimal scale of `value_raw`.
    pub value_scale: Option<u8>,
    /// Canonical dimensional unit.
    pub unit: &'a str,
    /// ISO-4217 code for monetary facts.
    pub currency: Option<&'a str>,
    /// Provider id / version.
    pub source_id: &'a str,
    /// Immutable upstream payload generation.
    pub source_revision: &'a str,
    /// Filing/event occurrence, if exact.
    pub occurred_at_ns: Option<i64>,
    /// Exact public availability, if the source gives an instant.
    pub available_at_ns: Option<i64>,
    /// Public date, when the source gives no intraday time.
    pub available_date: Option<i32>,
    /// [`AvailabilityPolicy`] code.
    pub availability_policy: &'a str,
    /// Our receipt / normalize time.
    pub ingested_at_ns: i64,
    /// [`Quality`] code.
    pub quality: &'a str,
    /// Logical-fact revision, starting at 0.
    pub revision: u32,
    /// Prior `fact_id` this row restates.
    pub supersedes: Option<&'a str>,
    /// Filing identity (DART `rcept_no` / SEC accession).
    pub source_filing_id: &'a str,
    /// Provider form / report type.
    pub source_form: Option<&'a str>,
    /// Source fiscal year.
    pub source_fy: Option<i32>,
    /// Source fiscal period token.
    pub source_fp: Option<&'a str>,
}

/// One canonical public event (GPT-PROPOSAL-0004 §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow<'a> {
    /// Immutable event/revision identity.
    pub event_id: &'a str,
    /// Affected security; `None` for a marketwide or non-security event.
    pub instrument_id: Option<&'a str>,
    /// Provider id / version.
    pub source_id: &'a str,
    /// Provider-stable event id.
    pub source_event_id: &'a str,
    /// Canonical semantic kind.
    pub event_kind: &'a str,
    /// Provider-native kind, preserved verbatim.
    pub source_event_kind: Option<&'a str>,
    /// Event occurrence, if the source knows it.
    pub occurred_at_ns: Option<i64>,
    /// Exact public availability.
    pub available_at_ns: Option<i64>,
    /// Public date when time precision is absent.
    pub available_date: Option<i32>,
    /// [`AvailabilityPolicy`] code.
    pub availability_policy: &'a str,
    /// Adapter receipt time.
    pub ingested_at_ns: i64,
    /// Event revision.
    pub revision: u32,
    /// Prior `event_id`.
    pub supersedes: Option<&'a str>,
    /// Canonical stable JSON projection of the payload.
    pub payload_json: &'a str,
    /// SHA-256 of the canonical UTF-8 payload bytes.
    pub payload_sha256: &'a [u8],
    /// [`Quality`] code.
    pub quality: &'a str,
}

/// One corporate-action row — layer 1 or layer 2 (GPT-PROPOSAL-0004 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorporateActionRow<'a> {
    /// Immutable row identity.
    pub action_row_id: &'a str,
    /// Logical corporate-action identity shared by its layers.
    pub action_id: &'a str,
    /// [`CorporateActionRecordKind`] code.
    pub record_kind: &'a str,
    /// Permanent canonical security id.
    pub instrument_id: &'a str,
    /// [`CorporateActionKind`] code.
    pub action_kind: &'a str,
    /// Ex-date.
    pub ex_date: Option<i32>,
    /// Record date.
    pub record_date: Option<i32>,
    /// Payment date.
    pub pay_date: Option<i32>,
    /// Exact action ratio numerator.
    pub ratio_num: Option<i64>,
    /// Exact action ratio denominator.
    pub ratio_den: Option<i64>,
    /// Exact scaled cash amount.
    pub cash_amount_raw: Option<i64>,
    /// Decimal scale of `cash_amount_raw`.
    pub cash_amount_scale: Option<u8>,
    /// ISO-4217 cash currency.
    pub currency: Option<&'a str>,
    /// Exact announcement / public time.
    pub announced_at_ns: Option<i64>,
    /// Action-effective instant, if exact.
    pub effective_at_ns: Option<i64>,
    /// Exact PIT availability.
    pub available_at_ns: Option<i64>,
    /// Date-only availability.
    pub available_date: Option<i32>,
    /// [`AvailabilityPolicy`] code.
    pub availability_policy: &'a str,
    /// Our receipt / derivation time.
    pub ingested_at_ns: i64,
    /// Layer-2 exact price factor numerator.
    pub factor_price_num: Option<i64>,
    /// Layer-2 exact price factor denominator.
    pub factor_price_den: Option<i64>,
    /// Layer-2 exact quantity factor numerator.
    pub factor_qty_num: Option<i64>,
    /// Layer-2 exact quantity factor denominator.
    pub factor_qty_den: Option<i64>,
    /// Deterministic layer-2 algorithm / version.
    pub factor_policy_version: Option<&'a str>,
    /// Layer-2 parent logical action.
    pub derived_from_action_id: Option<&'a str>,
    /// Provider or canonical deriver id.
    pub source_id: &'a str,
    /// Immutable upstream / derivation revision.
    pub source_revision: &'a str,
    /// Logical action-row revision.
    pub revision: u32,
    /// Prior `action_row_id`.
    pub supersedes: Option<&'a str>,
    /// [`Quality`] code.
    pub quality: &'a str,
}

// ── shared checks ──────────────────────────────────────────────────────────

fn invalid(field: &str, reason: impl Into<String>) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.into(),
    }
}

/// Prefixes a field path with the row position, so a rejected commit names the
/// row the caller has to fix instead of just the rule it broke.
fn at_row(index: usize, err: DomainError) -> DomainError {
    match err {
        DomainError::InvalidField { field, reason } => DomainError::InvalidField {
            field: format!("rows[{index}].{field}"),
            reason,
        },
        other => other,
    }
}

fn require_text(field: &str, value: &str) -> Result<(), DomainError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "required identity/source field is blank"));
    }
    Ok(())
}

fn require_optional_text(field: &str, value: Option<&str>) -> Result<(), DomainError> {
    match value {
        Some(text) if text.trim().is_empty() => Err(invalid(
            field,
            "present but blank — an absent fact is NULL, not an empty string",
        )),
        _ => Ok(()),
    }
}

/// `^(KR|US)-[0-9]{9}$` — the opaque permanent id minted by the symbol master
/// (`semantic_abi.v1.json` `arrow.symbol_master.instrument_id_format`).
///
/// Checked here rather than trusted because the failure it prevents is a raw
/// provider ticker landing in the identity column: `005930` would then be a
/// different "instrument" from the one every other dataset means, and the
/// mistake would only surface as silently missing joins.
fn is_canonical_instrument_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 12
        && (value.starts_with("KR-") || value.starts_with("US-"))
        && bytes[3..].iter().all(u8::is_ascii_digit)
}

fn require_instrument_id(field: &str, value: &str) -> Result<(), DomainError> {
    require_text(field, value)?;
    if !is_canonical_instrument_id(value) {
        return Err(invalid(
            field,
            format!(
                "{value:?} is not a canonical instrument id (^(KR|US)-[0-9]{{9}}$) — \
                 an unresolved provider ticker must be resolved by the symbol master first"
            ),
        ));
    }
    Ok(())
}

fn require_quality(field: &str, value: &str) -> Result<Quality, DomainError> {
    Quality::from_code(value).map_err(|_| {
        invalid(
            field,
            format!(
                "unknown quality code {value:?} (one of {})",
                codes(&Quality::ALL.map(Quality::code))
            ),
        )
    })
}

fn codes(all: &[&str]) -> String {
    all.join("|")
}

/// ISO-4217: exactly three uppercase ASCII letters. A lowercase or padded code
/// would compare unequal to the same currency elsewhere in the lake.
fn require_currency(field: &str, value: &str) -> Result<(), DomainError> {
    let ok = value.len() == 3 && value.bytes().all(|b| b.is_ascii_uppercase());
    if !ok {
        return Err(invalid(
            field,
            format!("{value:?} is not an ISO-4217 code (three uppercase letters)"),
        ));
    }
    Ok(())
}

fn require_scale(field: &str, scale: u8) -> Result<(), DomainError> {
    if scale > MAX_SCALE {
        return Err(invalid(
            field,
            format!("decimal scale {scale} is outside 0..={MAX_SCALE}"),
        ));
    }
    Ok(())
}

/// The three source clocks and the availability policy that describes them
/// (GPT-PROPOSAL-0004 §4, `IMP-50-DATA.md` §13).
struct Availability<'a> {
    occurred_at_ns: Option<i64>,
    occurred_field: &'a str,
    available_at_ns: Option<i64>,
    available_date: Option<i32>,
    availability_policy: &'a str,
    ingested_at_ns: i64,
}

fn validate_availability(av: &Availability<'_>) -> Result<(), DomainError> {
    let policy = AvailabilityPolicy::from_code(av.availability_policy).map_err(|_| {
        invalid(
            "availability_policy",
            format!(
                "unknown availability policy {:?} (one of {})",
                av.availability_policy,
                codes(&AvailabilityPolicy::ALL.map(AvailabilityPolicy::code))
            ),
        )
    })?;

    match (av.available_at_ns, av.available_date) {
        (Some(instant), date) => {
            if policy != AvailabilityPolicy::Exact {
                return Err(invalid(
                    "availability_policy",
                    "an exact available_at_ns must be declared EXACT; NEXT_SESSION says the \
                     source gave no instant",
                ));
            }
            if date.is_some() && instant.rem_euclid(NS_PER_DAY) == 0 {
                return Err(invalid(
                    "available_at_ns",
                    "midnight exactly, beside a date-only available_date — a date stamped as \
                     00:00 is a fabricated instant; leave available_at_ns NULL and use \
                     NEXT_SESSION",
                ));
            }
            if instant > av.ingested_at_ns {
                return Err(invalid(
                    "available_at_ns",
                    format!(
                        "available_at_ns {instant} is after ingested_at_ns {} — a row cannot be \
                         public after we received it",
                        av.ingested_at_ns
                    ),
                ));
            }
            if let Some(occurred) = av.occurred_at_ns
                && occurred > instant
            {
                return Err(invalid(
                    av.occurred_field,
                    format!(
                        "{} {occurred} is after available_at_ns {instant} — PIT order is \
                         occurred <= available <= ingested",
                        av.occurred_field
                    ),
                ));
            }
        }
        (None, Some(_)) => {
            if policy != AvailabilityPolicy::NextSession {
                return Err(invalid(
                    "availability_policy",
                    "date-only availability is usable from the next session; EXACT claims an \
                     instant the source never gave",
                ));
            }
            if let Some(occurred) = av.occurred_at_ns
                && occurred > av.ingested_at_ns
            {
                return Err(invalid(
                    av.occurred_field,
                    format!(
                        "{} {occurred} is after ingested_at_ns {}",
                        av.occurred_field, av.ingested_at_ns
                    ),
                ));
            }
        }
        (None, None) => {
            return Err(invalid(
                "available_at_ns",
                "neither an exact availability instant nor an available_date — a row with no \
                 statement of when it became public cannot be used for a decision",
            ));
        }
    }
    Ok(())
}

/// Append-only lineage: revision 0 supersedes nothing, every later revision
/// names the row it replaces (GPT-PROPOSAL-0004 §4).
fn validate_revision(
    own_id: &str,
    revision: u32,
    supersedes: Option<&str>,
) -> Result<(), DomainError> {
    match (revision, supersedes) {
        (0, Some(prior)) => Err(invalid(
            "supersedes",
            format!("revision 0 is the first row of a logical fact but supersedes {prior:?}"),
        )),
        (n, None) if n > 0 => Err(invalid(
            "supersedes",
            format!("revision {n} is a correction and must name the row it replaces"),
        )),
        (_, Some(prior)) => {
            require_text("supersedes", prior)?;
            if prior == own_id {
                return Err(invalid(
                    "supersedes",
                    "a row cannot supersede itself — lineage must point at the prior revision",
                ));
            }
            Ok(())
        }
        (_, None) => Ok(()),
    }
}

/// Both halves of an exact decimal, or neither.
fn validate_scaled_value(
    raw_field: &str,
    scale_field: &str,
    raw: Option<i64>,
    scale: Option<u8>,
) -> Result<(), DomainError> {
    match (raw, scale) {
        (Some(_), Some(scale)) => require_scale(scale_field, scale),
        (Some(_), None) => Err(invalid(
            scale_field,
            format!("{raw_field} is present without a scale — the value has no interpretation"),
        )),
        (None, Some(_)) => Err(invalid(
            raw_field,
            format!("{scale_field} is present without a value"),
        )),
        (None, None) => Ok(()),
    }
}

/// Exact rational equality `a_num/a_den == b_num/b_den` by cross product in
/// `i128`, so no division and no overflow.
fn same_ratio(a_num: i64, a_den: i64, b_num: i64, b_den: i64) -> bool {
    i128::from(a_num) * i128::from(b_den) == i128::from(b_num) * i128::from(a_den)
}

// ── fundamentals ───────────────────────────────────────────────────────────

/// Validates one `fundamentals.v1` row (GPT-PROPOSAL-0004 §1 rules, §5
/// machine-invalid list).
///
/// What is **not** checked here, because a single row does not carry the
/// evidence: whether a `TTM` row's inputs were public at its own availability
/// instant (needs the input facts), and whether `unit` is monetary according to
/// a metric registry that the frozen documents have not yet fixed
/// (`UNKNOWN-METRIC-VOCAB`). The half that is decidable from the row — a
/// currency that does not agree with the unit — is enforced.
pub fn validate_fundamentals_row(row: &FundamentalsRow<'_>) -> Result<(), DomainError> {
    require_text("fact_id", row.fact_id)?;
    require_instrument_id("instrument_id", row.instrument_id)?;
    require_text("metric_id", row.metric_id)?;
    require_text("source_metric_id", row.source_metric_id)?;
    require_text("unit", row.unit)?;
    require_text("source_id", row.source_id)?;
    require_text("source_revision", row.source_revision)?;
    require_text("source_filing_id", row.source_filing_id)?;
    require_optional_text("source_form", row.source_form)?;
    require_optional_text("source_fp", row.source_fp)?;

    FiscalKind::from_code(row.fiscal_kind).map_err(|_| {
        invalid(
            "fiscal_kind",
            format!(
                "unknown fiscal kind {:?} (one of {})",
                row.fiscal_kind,
                codes(&FiscalKind::ALL.map(FiscalKind::code))
            ),
        )
    })?;
    require_quality("quality", row.quality)?;

    if let Some(start) = row.fiscal_start
        && start > row.fiscal_end
    {
        return Err(invalid(
            "fiscal_start",
            format!(
                "fiscal_start {} is after fiscal_end {}",
                date32_to_iso(start),
                date32_to_iso(row.fiscal_end)
            ),
        ));
    }

    validate_scaled_value("value_raw", "value_scale", row.value_raw, row.value_scale)?;
    if row.value_raw.is_none() {
        return Err(invalid(
            "value_raw",
            "a numeric metric with no value is not a fact — v1 refuses the row rather than \
             encoding text in a numeric metric",
        ));
    }

    if let Some(currency) = row.currency {
        require_currency("currency", currency)?;
        if currency != row.unit {
            return Err(invalid(
                "currency",
                format!(
                    "currency {currency:?} does not agree with unit {:?} — a monetary fact \
                     states its currency as its unit, and provider units are never silently \
                     coerced",
                    row.unit
                ),
            ));
        }
    }

    validate_availability(&Availability {
        occurred_at_ns: row.occurred_at_ns,
        occurred_field: "occurred_at_ns",
        available_at_ns: row.available_at_ns,
        available_date: row.available_date,
        availability_policy: row.availability_policy,
        ingested_at_ns: row.ingested_at_ns,
    })?;
    validate_revision(row.fact_id, row.revision, row.supersedes)
}

// ── events ─────────────────────────────────────────────────────────────────

/// Validates one `events.v1` row (GPT-PROPOSAL-0004 §2 rules, §5).
///
/// The canonical `event_kind` vocabulary is **not frozen**
/// (`UNKNOWN-EVENT-KIND-VOCAB`), so it is checked structurally — non-blank and
/// without whitespace — while the provider's own code stays verbatim in
/// `source_event_kind`. The dedup rule of IN-0053, which needs more than one
/// row, lives in [`validate_events_batch`].
pub fn validate_event_row(row: &EventRow<'_>) -> Result<(), DomainError> {
    require_text("event_id", row.event_id)?;
    require_text("source_id", row.source_id)?;
    require_text("source_event_id", row.source_event_id)?;
    require_text("event_kind", row.event_kind)?;
    require_optional_text("source_event_kind", row.source_event_kind)?;
    require_text("payload_json", row.payload_json)?;
    require_quality("quality", row.quality)?;

    if row.event_kind.chars().any(char::is_whitespace) {
        return Err(invalid(
            "event_kind",
            format!(
                "{:?} contains whitespace — a canonical code is a single token",
                row.event_kind
            ),
        ));
    }
    if let Some(instrument_id) = row.instrument_id {
        require_instrument_id("instrument_id", instrument_id)?;
    }

    let digest = Sha256::digest(row.payload_json.as_bytes());
    if row.payload_sha256 != digest.as_slice() {
        return Err(invalid(
            "payload_sha256",
            format!(
                "does not hash payload_json: recorded {}, computed {}",
                hex::encode(row.payload_sha256),
                hex::encode(digest)
            ),
        ));
    }

    validate_availability(&Availability {
        occurred_at_ns: row.occurred_at_ns,
        occurred_field: "occurred_at_ns",
        available_at_ns: row.available_at_ns,
        available_date: row.available_date,
        availability_policy: row.availability_policy,
        ingested_at_ns: row.ingested_at_ns,
    })?;
    validate_revision(row.event_id, row.revision, row.supersedes)
}

// ── corporate actions ──────────────────────────────────────────────────────

/// Validates one `corporate_actions.v1` row (GPT-PROPOSAL-0004 §3 rules, §5).
///
/// Two refusals deserve their reason spelled out:
///
/// * An `ADJUSTMENT_FACTOR` for a `DIVIDEND` is refused. A cash amount alone
///   does not determine a historical price factor — that needs a frozen
///   adjustment policy and its reference price, which no current contract fixes
///   (`UNKNOWN-DIVIDEND-FACTOR-POLICY`). The honest record is the `RAW_EVENT`
///   with the factor capability reported `MISSING`/`UNSUPPORTED`, not a guessed
///   rational.
/// * An ex-date before the announcement is **not** erased as a schema error.
///   It is source truth and may be committed, but only as `DEGRADED` or
///   `CONFLICTED` evidence — asserting it `HEALTHY` would claim the provider
///   contract allows it.
pub fn validate_corporate_action_row(row: &CorporateActionRow<'_>) -> Result<(), DomainError> {
    require_text("action_row_id", row.action_row_id)?;
    require_text("action_id", row.action_id)?;
    require_instrument_id("instrument_id", row.instrument_id)?;
    require_text("source_id", row.source_id)?;
    require_text("source_revision", row.source_revision)?;
    require_optional_text("factor_policy_version", row.factor_policy_version)?;
    require_optional_text("derived_from_action_id", row.derived_from_action_id)?;

    let record_kind = CorporateActionRecordKind::from_code(row.record_kind).map_err(|_| {
        invalid(
            "record_kind",
            format!(
                "unknown record kind {:?} (one of {})",
                row.record_kind,
                codes(&CorporateActionRecordKind::ALL.map(CorporateActionRecordKind::code))
            ),
        )
    })?;
    let action_kind = CorporateActionKind::from_code(row.action_kind).map_err(|_| {
        invalid(
            "action_kind",
            format!(
                "unknown canonical action kind {:?} (one of {}) — keep the provider code and \
                 map it in the Provider Registry rather than inventing a label",
                row.action_kind,
                codes(&CorporateActionKind::ALL.map(CorporateActionKind::code))
            ),
        )
    })?;
    let quality = require_quality("quality", row.quality)?;

    validate_ratio(row)?;
    validate_cash(row)?;
    validate_layers(row, record_kind, action_kind)?;
    validate_action_dates(row, quality)?;

    validate_availability(&Availability {
        occurred_at_ns: row.announced_at_ns,
        occurred_field: "announced_at_ns",
        available_at_ns: row.available_at_ns,
        available_date: row.available_date,
        availability_policy: row.availability_policy,
        ingested_at_ns: row.ingested_at_ns,
    })?;
    validate_revision(row.action_row_id, row.revision, row.supersedes)
}

fn validate_ratio(row: &CorporateActionRow<'_>) -> Result<(), DomainError> {
    match (row.ratio_num, row.ratio_den) {
        (Some(num), Some(den)) => {
            if den <= 0 {
                return Err(invalid(
                    "ratio_den",
                    format!("ratio denominator {den} must be positive"),
                ));
            }
            if num <= 0 {
                return Err(invalid(
                    "ratio_num",
                    format!("ratio numerator {num} must be positive"),
                ));
            }
            Ok(())
        }
        (Some(_), None) => Err(invalid(
            "ratio_den",
            "ratio numerator without a denominator",
        )),
        (None, Some(_)) => Err(invalid(
            "ratio_num",
            "ratio denominator without a numerator",
        )),
        (None, None) => Ok(()),
    }
}

fn validate_cash(row: &CorporateActionRow<'_>) -> Result<(), DomainError> {
    validate_scaled_value(
        "cash_amount_raw",
        "cash_amount_scale",
        row.cash_amount_raw,
        row.cash_amount_scale,
    )?;
    match (row.cash_amount_raw, row.currency) {
        (Some(_), None) => Err(invalid(
            "currency",
            "a cash amount without a currency is not an amount",
        )),
        (_, Some(currency)) => require_currency("currency", currency),
        (None, None) => Ok(()),
    }
}

fn validate_layers(
    row: &CorporateActionRow<'_>,
    record_kind: CorporateActionRecordKind,
    action_kind: CorporateActionKind,
) -> Result<(), DomainError> {
    let price_factor = factor_pair("factor_price", row.factor_price_num, row.factor_price_den)?;
    let qty_factor = factor_pair("factor_qty", row.factor_qty_num, row.factor_qty_den)?;

    match record_kind {
        CorporateActionRecordKind::RawEvent => {
            if price_factor.is_some() || qty_factor.is_some() {
                return Err(invalid(
                    "factor_price_num",
                    "a RAW_EVENT states the source's terms only; a factor is a derived layer-2 \
                     row with its own record_kind",
                ));
            }
            if row.factor_policy_version.is_some() {
                return Err(invalid(
                    "factor_policy_version",
                    "a RAW_EVENT is not derived, so it has no derivation policy",
                ));
            }
            if row.derived_from_action_id.is_some() {
                return Err(invalid(
                    "derived_from_action_id",
                    "a RAW_EVENT has no layer-2 parent",
                ));
            }
            if matches!(
                action_kind,
                CorporateActionKind::Split | CorporateActionKind::ReverseSplit
            ) && row.ratio_num.is_none()
            {
                return Err(invalid(
                    "ratio_num",
                    "a split/reverse-split RAW_EVENT without its ratio states nothing",
                ));
            }
            Ok(())
        }
        CorporateActionRecordKind::AdjustmentFactor => {
            if action_kind == CorporateActionKind::Dividend {
                return Err(invalid(
                    "record_kind",
                    "a cash dividend has no universal rational price factor — the adjustment \
                     policy and its reference price are not frozen \
                     (UNKNOWN-DIVIDEND-FACTOR-POLICY), so keep the RAW_EVENT and report the \
                     factor capability MISSING/UNSUPPORTED",
                ));
            }
            let Some(parent) = row.derived_from_action_id else {
                return Err(invalid(
                    "derived_from_action_id",
                    "an ADJUSTMENT_FACTOR must name the layer-1 action it was derived from",
                ));
            };
            require_text("derived_from_action_id", parent)?;
            let Some(policy) = row.factor_policy_version else {
                return Err(invalid(
                    "factor_policy_version",
                    "an ADJUSTMENT_FACTOR must name the deterministic algorithm that produced it",
                ));
            };
            require_text("factor_policy_version", policy)?;
            if price_factor.is_none() && qty_factor.is_none() {
                return Err(invalid(
                    "factor_price_num",
                    "an ADJUSTMENT_FACTOR with no factor is an empty claim",
                ));
            }
            if matches!(
                action_kind,
                CorporateActionKind::Split | CorporateActionKind::ReverseSplit
            ) && let (Some(num), Some(den)) = (row.ratio_num, row.ratio_den)
            {
                // The share ratio is the quantity factor and the price factor is
                // its reciprocal (frozen chart convention, GPT-PROPOSAL-0004 §3).
                if let Some((qty_num, qty_den)) = qty_factor
                    && !same_ratio(qty_num, qty_den, num, den)
                {
                    return Err(invalid(
                        "factor_qty_num",
                        format!(
                            "quantity factor {qty_num}/{qty_den} is not the share ratio \
                             {num}/{den}"
                        ),
                    ));
                }
                if let Some((price_num, price_den)) = price_factor
                    && !same_ratio(price_num, price_den, den, num)
                {
                    return Err(invalid(
                        "factor_price_num",
                        format!(
                            "price factor {price_num}/{price_den} is not the reciprocal of the \
                             share ratio {num}/{den}"
                        ),
                    ));
                }
            }
            Ok(())
        }
    }
}

fn factor_pair(
    name: &str,
    num: Option<i64>,
    den: Option<i64>,
) -> Result<Option<(i64, i64)>, DomainError> {
    match (num, den) {
        (Some(num), Some(den)) => {
            if num <= 0 {
                return Err(invalid(
                    &format!("{name}_num"),
                    format!("factor numerator {num} must be positive"),
                ));
            }
            if den <= 0 {
                return Err(invalid(
                    &format!("{name}_den"),
                    format!("factor denominator {den} must be positive"),
                ));
            }
            Ok(Some((num, den)))
        }
        (Some(_), None) => Err(invalid(
            &format!("{name}_den"),
            "factor numerator without a denominator",
        )),
        (None, Some(_)) => Err(invalid(
            &format!("{name}_num"),
            "factor denominator without a numerator",
        )),
        (None, None) => Ok(None),
    }
}

fn validate_action_dates(
    row: &CorporateActionRow<'_>,
    quality: Quality,
) -> Result<(), DomainError> {
    let (Some(ex_date), Some(announced)) = (row.ex_date, row.announced_at_ns) else {
        return Ok(());
    };
    if ex_date >= date32_of_instant(announced) {
        return Ok(());
    }
    if matches!(quality, Quality::Degraded | Quality::Conflicted) {
        return Ok(());
    }
    Err(invalid(
        "quality",
        format!(
            "ex_date {} precedes the announcement on {} — the evidence is kept, but it cannot be \
             asserted as {}; record it DEGRADED or CONFLICTED",
            date32_to_iso(ex_date),
            date32_to_iso(date32_of_instant(announced)),
            quality.code()
        ),
    ))
}

// ── batch validation ───────────────────────────────────────────────────────

fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T, DomainError> {
    let array = batch
        .column_by_name(name)
        .ok_or_else(|| DomainError::MissingField(name.to_string()))?;
    array
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| invalid(name, "column does not have the contracted Arrow type"))
}

fn text<'a>(array: &'a StringArray, index: usize, name: &str) -> Result<&'a str, DomainError> {
    if array.is_null(index) {
        return Err(invalid(name, "NULL in a non-nullable column"));
    }
    Ok(array.value(index))
}

fn opt_text(array: &StringArray, index: usize) -> Option<&str> {
    if array.is_null(index) {
        None
    } else {
        Some(array.value(index))
    }
}

fn number<T: ArrowPrimitiveType>(
    array: &PrimitiveArray<T>,
    index: usize,
    name: &str,
) -> Result<T::Native, DomainError> {
    if array.is_null(index) {
        return Err(invalid(name, "NULL in a non-nullable column"));
    }
    Ok(array.value(index))
}

fn opt_number<T: ArrowPrimitiveType>(array: &PrimitiveArray<T>, index: usize) -> Option<T::Native> {
    if array.is_null(index) {
        None
    } else {
        Some(array.value(index))
    }
}

/// Validates every row of a `fundamentals.v1` batch.
pub fn validate_fundamentals_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    let fact_id: &StringArray = column(batch, "fact_id")?;
    let instrument_id: &StringArray = column(batch, "instrument_id")?;
    let fiscal_start: &Date32Array = column(batch, "fiscal_start")?;
    let fiscal_end: &Date32Array = column(batch, "fiscal_end")?;
    let fiscal_kind: &StringArray = column(batch, "fiscal_kind")?;
    let metric_id: &StringArray = column(batch, "metric_id")?;
    let source_metric_id: &StringArray = column(batch, "source_metric_id")?;
    let value_raw: &Int64Array = column(batch, "value_raw")?;
    let value_scale: &UInt8Array = column(batch, "value_scale")?;
    let unit: &StringArray = column(batch, "unit")?;
    let currency: &StringArray = column(batch, "currency")?;
    let source_id: &StringArray = column(batch, "source_id")?;
    let source_revision: &StringArray = column(batch, "source_revision")?;
    let occurred_at_ns: &Int64Array = column(batch, "occurred_at_ns")?;
    let available_at_ns: &Int64Array = column(batch, "available_at_ns")?;
    let available_date: &Date32Array = column(batch, "available_date")?;
    let availability_policy: &StringArray = column(batch, "availability_policy")?;
    let ingested_at_ns: &Int64Array = column(batch, "ingested_at_ns")?;
    let quality: &StringArray = column(batch, "quality")?;
    let revision: &UInt32Array = column(batch, "revision")?;
    let supersedes: &StringArray = column(batch, "supersedes")?;
    let source_filing_id: &StringArray = column(batch, "source_filing_id")?;
    let source_form: &StringArray = column(batch, "source_form")?;
    let source_fy: &Int32Array = column(batch, "source_fy")?;
    let source_fp: &StringArray = column(batch, "source_fp")?;

    for index in 0..batch.num_rows() {
        let row = FundamentalsRow {
            fact_id: text(fact_id, index, "fact_id").map_err(|e| at_row(index, e))?,
            instrument_id: text(instrument_id, index, "instrument_id")
                .map_err(|e| at_row(index, e))?,
            fiscal_start: opt_number(fiscal_start, index),
            fiscal_end: number(fiscal_end, index, "fiscal_end").map_err(|e| at_row(index, e))?,
            fiscal_kind: text(fiscal_kind, index, "fiscal_kind").map_err(|e| at_row(index, e))?,
            metric_id: text(metric_id, index, "metric_id").map_err(|e| at_row(index, e))?,
            source_metric_id: text(source_metric_id, index, "source_metric_id")
                .map_err(|e| at_row(index, e))?,
            value_raw: opt_number(value_raw, index),
            value_scale: opt_number(value_scale, index),
            unit: text(unit, index, "unit").map_err(|e| at_row(index, e))?,
            currency: opt_text(currency, index),
            source_id: text(source_id, index, "source_id").map_err(|e| at_row(index, e))?,
            source_revision: text(source_revision, index, "source_revision")
                .map_err(|e| at_row(index, e))?,
            occurred_at_ns: opt_number(occurred_at_ns, index),
            available_at_ns: opt_number(available_at_ns, index),
            available_date: opt_number(available_date, index),
            availability_policy: text(availability_policy, index, "availability_policy")
                .map_err(|e| at_row(index, e))?,
            ingested_at_ns: number(ingested_at_ns, index, "ingested_at_ns")
                .map_err(|e| at_row(index, e))?,
            quality: text(quality, index, "quality").map_err(|e| at_row(index, e))?,
            revision: number(revision, index, "revision").map_err(|e| at_row(index, e))?,
            supersedes: opt_text(supersedes, index),
            source_filing_id: text(source_filing_id, index, "source_filing_id")
                .map_err(|e| at_row(index, e))?,
            source_form: opt_text(source_form, index),
            source_fy: opt_number(source_fy, index),
            source_fp: opt_text(source_fp, index),
        };
        validate_fundamentals_row(&row).map_err(|err| at_row(index, err))?;
    }
    Ok(())
}

/// The IN-0053 event dedup key: `(source_id, source_event_id, revision,
/// event_kind)`. Source-scoped on purpose — two providers may publish the same
/// filing and both statements are kept.
type DedupKey<'a> = (&'a str, &'a str, u32, &'a str);

/// Validates every row of an `events.v1` batch, then the IN-0053 dedup rule
/// across the batch.
///
/// The dedup key is source-scoped — `(source_id, source_event_id, revision,
/// event_kind)`. Two rows that share it and disagree on `payload_sha256` are a
/// conflict, not a last-write-wins: the second one is refused so the
/// disagreement is resolved upstream (as a new revision, or as `CONFLICTED`
/// evidence) instead of disappearing into the partition.
pub fn validate_events_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    let event_id: &StringArray = column(batch, "event_id")?;
    let instrument_id: &StringArray = column(batch, "instrument_id")?;
    let source_id: &StringArray = column(batch, "source_id")?;
    let source_event_id: &StringArray = column(batch, "source_event_id")?;
    let event_kind: &StringArray = column(batch, "event_kind")?;
    let source_event_kind: &StringArray = column(batch, "source_event_kind")?;
    let occurred_at_ns: &Int64Array = column(batch, "occurred_at_ns")?;
    let available_at_ns: &Int64Array = column(batch, "available_at_ns")?;
    let available_date: &Date32Array = column(batch, "available_date")?;
    let availability_policy: &StringArray = column(batch, "availability_policy")?;
    let ingested_at_ns: &Int64Array = column(batch, "ingested_at_ns")?;
    let revision: &UInt32Array = column(batch, "revision")?;
    let supersedes: &StringArray = column(batch, "supersedes")?;
    let payload_json: &StringArray = column(batch, "payload_json")?;
    let payload_sha256: &FixedSizeBinaryArray = column(batch, "payload_sha256")?;
    let quality: &StringArray = column(batch, "quality")?;

    let mut seen: HashMap<DedupKey<'_>, (&[u8], usize)> = HashMap::new();
    for index in 0..batch.num_rows() {
        if payload_sha256.is_null(index) {
            return Err(at_row(
                index,
                invalid("payload_sha256", "NULL in a non-nullable column"),
            ));
        }
        let row = EventRow {
            event_id: text(event_id, index, "event_id").map_err(|e| at_row(index, e))?,
            instrument_id: opt_text(instrument_id, index),
            source_id: text(source_id, index, "source_id").map_err(|e| at_row(index, e))?,
            source_event_id: text(source_event_id, index, "source_event_id")
                .map_err(|e| at_row(index, e))?,
            event_kind: text(event_kind, index, "event_kind").map_err(|e| at_row(index, e))?,
            source_event_kind: opt_text(source_event_kind, index),
            occurred_at_ns: opt_number(occurred_at_ns, index),
            available_at_ns: opt_number(available_at_ns, index),
            available_date: opt_number(available_date, index),
            availability_policy: text(availability_policy, index, "availability_policy")
                .map_err(|e| at_row(index, e))?,
            ingested_at_ns: number(ingested_at_ns, index, "ingested_at_ns")
                .map_err(|e| at_row(index, e))?,
            revision: number(revision, index, "revision").map_err(|e| at_row(index, e))?,
            supersedes: opt_text(supersedes, index),
            payload_json: text(payload_json, index, "payload_json")
                .map_err(|e| at_row(index, e))?,
            payload_sha256: payload_sha256.value(index),
            quality: text(quality, index, "quality").map_err(|e| at_row(index, e))?,
        };
        validate_event_row(&row).map_err(|err| at_row(index, err))?;

        let key = (
            row.source_id,
            row.source_event_id,
            row.revision,
            row.event_kind,
        );
        if let Some((digest, first)) = seen.get(&key)
            && *digest != row.payload_sha256
        {
            return Err(at_row(
                index,
                invalid(
                    "payload_sha256",
                    format!(
                        "dedup key (source_id, source_event_id, revision, event_kind) = \
                         ({:?}, {:?}, {}, {:?}) already appears at rows[{first}] with a \
                         different payload — a correction is a new revision, never a rewrite",
                        row.source_id, row.source_event_id, row.revision, row.event_kind
                    ),
                ),
            ));
        }
        seen.insert(key, (row.payload_sha256, index));
    }
    Ok(())
}

/// Validates every row of a `corporate_actions.v1` batch.
pub fn validate_corporate_actions_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    let action_row_id: &StringArray = column(batch, "action_row_id")?;
    let action_id: &StringArray = column(batch, "action_id")?;
    let record_kind: &StringArray = column(batch, "record_kind")?;
    let instrument_id: &StringArray = column(batch, "instrument_id")?;
    let action_kind: &StringArray = column(batch, "action_kind")?;
    let ex_date: &Date32Array = column(batch, "ex_date")?;
    let record_date: &Date32Array = column(batch, "record_date")?;
    let pay_date: &Date32Array = column(batch, "pay_date")?;
    let ratio_num: &Int64Array = column(batch, "ratio_num")?;
    let ratio_den: &Int64Array = column(batch, "ratio_den")?;
    let cash_amount_raw: &Int64Array = column(batch, "cash_amount_raw")?;
    let cash_amount_scale: &UInt8Array = column(batch, "cash_amount_scale")?;
    let currency: &StringArray = column(batch, "currency")?;
    let announced_at_ns: &Int64Array = column(batch, "announced_at_ns")?;
    let effective_at_ns: &Int64Array = column(batch, "effective_at_ns")?;
    let available_at_ns: &Int64Array = column(batch, "available_at_ns")?;
    let available_date: &Date32Array = column(batch, "available_date")?;
    let availability_policy: &StringArray = column(batch, "availability_policy")?;
    let ingested_at_ns: &Int64Array = column(batch, "ingested_at_ns")?;
    let factor_price_num: &Int64Array = column(batch, "factor_price_num")?;
    let factor_price_den: &Int64Array = column(batch, "factor_price_den")?;
    let factor_qty_num: &Int64Array = column(batch, "factor_qty_num")?;
    let factor_qty_den: &Int64Array = column(batch, "factor_qty_den")?;
    let factor_policy_version: &StringArray = column(batch, "factor_policy_version")?;
    let derived_from_action_id: &StringArray = column(batch, "derived_from_action_id")?;
    let source_id: &StringArray = column(batch, "source_id")?;
    let source_revision: &StringArray = column(batch, "source_revision")?;
    let revision: &UInt32Array = column(batch, "revision")?;
    let supersedes: &StringArray = column(batch, "supersedes")?;
    let quality: &StringArray = column(batch, "quality")?;

    for index in 0..batch.num_rows() {
        let row = CorporateActionRow {
            action_row_id: text(action_row_id, index, "action_row_id")
                .map_err(|e| at_row(index, e))?,
            action_id: text(action_id, index, "action_id").map_err(|e| at_row(index, e))?,
            record_kind: text(record_kind, index, "record_kind").map_err(|e| at_row(index, e))?,
            instrument_id: text(instrument_id, index, "instrument_id")
                .map_err(|e| at_row(index, e))?,
            action_kind: text(action_kind, index, "action_kind").map_err(|e| at_row(index, e))?,
            ex_date: opt_number(ex_date, index),
            record_date: opt_number(record_date, index),
            pay_date: opt_number(pay_date, index),
            ratio_num: opt_number(ratio_num, index),
            ratio_den: opt_number(ratio_den, index),
            cash_amount_raw: opt_number(cash_amount_raw, index),
            cash_amount_scale: opt_number(cash_amount_scale, index),
            currency: opt_text(currency, index),
            announced_at_ns: opt_number(announced_at_ns, index),
            effective_at_ns: opt_number(effective_at_ns, index),
            available_at_ns: opt_number(available_at_ns, index),
            available_date: opt_number(available_date, index),
            availability_policy: text(availability_policy, index, "availability_policy")
                .map_err(|e| at_row(index, e))?,
            ingested_at_ns: number(ingested_at_ns, index, "ingested_at_ns")
                .map_err(|e| at_row(index, e))?,
            factor_price_num: opt_number(factor_price_num, index),
            factor_price_den: opt_number(factor_price_den, index),
            factor_qty_num: opt_number(factor_qty_num, index),
            factor_qty_den: opt_number(factor_qty_den, index),
            factor_policy_version: opt_text(factor_policy_version, index),
            derived_from_action_id: opt_text(derived_from_action_id, index),
            source_id: text(source_id, index, "source_id").map_err(|e| at_row(index, e))?,
            source_revision: text(source_revision, index, "source_revision")
                .map_err(|e| at_row(index, e))?,
            revision: number(revision, index, "revision").map_err(|e| at_row(index, e))?,
            supersedes: opt_text(supersedes, index),
            quality: text(quality, index, "quality").map_err(|e| at_row(index, e))?,
        };
        validate_corporate_action_row(&row).map_err(|err| at_row(index, err))?;
    }
    Ok(())
}

// ── row -> Arrow ───────────────────────────────────────────────────────────

/// Validates `rows` and encodes them as one `fundamentals.v1` batch.
///
/// Building and validating are one call on purpose: a batch that reached Arrow
/// unchecked would then be checked at the lake boundary, which is far enough
/// from the producer that the row index in the message no longer means anything
/// to whoever wrote it.
pub fn fundamentals_batch(rows: &[FundamentalsRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_fundamentals_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.fact_id)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        opt_date32(rows.iter().map(|row| row.fiscal_start)),
        date32(rows.iter().map(|row| row.fiscal_end)),
        utf8(rows.iter().map(|row| row.fiscal_kind)),
        utf8(rows.iter().map(|row| row.metric_id)),
        utf8(rows.iter().map(|row| row.source_metric_id)),
        opt_i64(rows.iter().map(|row| row.value_raw)),
        opt_u8(rows.iter().map(|row| row.value_scale)),
        utf8(rows.iter().map(|row| row.unit)),
        opt_utf8(rows.iter().map(|row| row.currency)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        opt_i64(rows.iter().map(|row| row.occurred_at_ns)),
        opt_i64(rows.iter().map(|row| row.available_at_ns)),
        opt_date32(rows.iter().map(|row| row.available_date)),
        utf8(rows.iter().map(|row| row.availability_policy)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        utf8(rows.iter().map(|row| row.quality)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
        utf8(rows.iter().map(|row| row.source_filing_id)),
        opt_utf8(rows.iter().map(|row| row.source_form)),
        opt_i32(rows.iter().map(|row| row.source_fy)),
        opt_utf8(rows.iter().map(|row| row.source_fp)),
    ];
    batch(fundamentals_schema(), columns)
}

/// Validates `rows` (including the IN-0053 dedup rule) and encodes them as one
/// `events.v1` batch.
pub fn events_batch(rows: &[EventRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_event_row(row).map_err(|err| at_row(index, err))?;
    }
    let digests = FixedSizeBinaryArray::try_from_iter(rows.iter().map(|row| row.payload_sha256))
        .map_err(|err| invalid("payload_sha256", err.to_string()))?;
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.event_id)),
        opt_utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_event_id)),
        utf8(rows.iter().map(|row| row.event_kind)),
        opt_utf8(rows.iter().map(|row| row.source_event_kind)),
        opt_i64(rows.iter().map(|row| row.occurred_at_ns)),
        opt_i64(rows.iter().map(|row| row.available_at_ns)),
        opt_date32(rows.iter().map(|row| row.available_date)),
        utf8(rows.iter().map(|row| row.availability_policy)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
        utf8(rows.iter().map(|row| row.payload_json)),
        Arc::new(digests),
        utf8(rows.iter().map(|row| row.quality)),
    ];
    let encoded = batch(events_schema(), columns)?;
    // The dedup rule needs more than one row, so it runs once over the batch.
    validate_events_batch(&encoded)?;
    Ok(encoded)
}

/// Validates `rows` and encodes them as one `corporate_actions.v1` batch.
pub fn corporate_actions_batch(
    rows: &[CorporateActionRow<'_>],
) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_corporate_action_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.action_row_id)),
        utf8(rows.iter().map(|row| row.action_id)),
        utf8(rows.iter().map(|row| row.record_kind)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.action_kind)),
        opt_date32(rows.iter().map(|row| row.ex_date)),
        opt_date32(rows.iter().map(|row| row.record_date)),
        opt_date32(rows.iter().map(|row| row.pay_date)),
        opt_i64(rows.iter().map(|row| row.ratio_num)),
        opt_i64(rows.iter().map(|row| row.ratio_den)),
        opt_i64(rows.iter().map(|row| row.cash_amount_raw)),
        opt_u8(rows.iter().map(|row| row.cash_amount_scale)),
        opt_utf8(rows.iter().map(|row| row.currency)),
        opt_i64(rows.iter().map(|row| row.announced_at_ns)),
        opt_i64(rows.iter().map(|row| row.effective_at_ns)),
        opt_i64(rows.iter().map(|row| row.available_at_ns)),
        opt_date32(rows.iter().map(|row| row.available_date)),
        utf8(rows.iter().map(|row| row.availability_policy)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        opt_i64(rows.iter().map(|row| row.factor_price_num)),
        opt_i64(rows.iter().map(|row| row.factor_price_den)),
        opt_i64(rows.iter().map(|row| row.factor_qty_num)),
        opt_i64(rows.iter().map(|row| row.factor_qty_den)),
        opt_utf8(rows.iter().map(|row| row.factor_policy_version)),
        opt_utf8(rows.iter().map(|row| row.derived_from_action_id)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
        utf8(rows.iter().map(|row| row.quality)),
    ];
    batch(corporate_actions_schema(), columns)
}

fn require_rows(len: usize) -> Result<(), DomainError> {
    if len == 0 {
        return Err(invalid(
            "rows",
            "an empty batch states nothing; the caller decides whether to skip the commit",
        ));
    }
    Ok(())
}

fn batch(schema: Schema, columns: Vec<ArrayRef>) -> Result<RecordBatch, DomainError> {
    RecordBatch::try_new(Arc::new(schema), columns)
        .map_err(|err| invalid("rows", format!("arrow rejected the batch: {err}")))
}

fn utf8<'a>(values: impl Iterator<Item = &'a str>) -> ArrayRef {
    Arc::new(StringArray::from_iter_values(values))
}

fn opt_utf8<'a>(values: impl Iterator<Item = Option<&'a str>>) -> ArrayRef {
    Arc::new(values.collect::<StringArray>())
}

fn i64(values: impl Iterator<Item = i64>) -> ArrayRef {
    Arc::new(Int64Array::from_iter_values(values))
}

fn opt_i64(values: impl Iterator<Item = Option<i64>>) -> ArrayRef {
    Arc::new(values.collect::<Int64Array>())
}

fn opt_i32(values: impl Iterator<Item = Option<i32>>) -> ArrayRef {
    Arc::new(values.collect::<Int32Array>())
}

fn opt_u8(values: impl Iterator<Item = Option<u8>>) -> ArrayRef {
    Arc::new(values.collect::<UInt8Array>())
}

fn u32(values: impl Iterator<Item = u32>) -> ArrayRef {
    Arc::new(UInt32Array::from_iter_values(values))
}

fn date32(values: impl Iterator<Item = i32>) -> ArrayRef {
    Arc::new(Date32Array::from_iter_values(values))
}

fn opt_date32(values: impl Iterator<Item = Option<i32>>) -> ArrayRef {
    Arc::new(values.collect::<Date32Array>())
}
