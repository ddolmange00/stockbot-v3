//! Canonical source datasets — `fundamentals.v1`, `events.v1`,
//! `corporate_actions.v1`, `relations.v1`, `segments.v1` (`ARCHITECTURE.md` §6, `STRATEGY.md` §9,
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

use crate::arrow_schema::{
    corporate_actions_schema, daily_values_schema, events_schema, fundamentals_schema,
    investor_flows_schema, regular_session_values_schema, relations_schema, segments_schema,
};
use crate::error::DomainError;
use crate::market::MarketId;
use crate::numeric::MAX_SCALE;
use crate::quality::Quality;

mod break_verdicts;
pub use break_verdicts::{
    BREAK_VERDICT_CONFIDENCE, BREAK_VERDICT_KINDS, BREAK_VERDICT_RESOLUTIONS,
    BREAK_VERDICTS_DATASET, BreakVerdictRow, break_verdict_id, break_verdicts_batch,
    validate_break_verdict_row, validate_break_verdicts_batch, validate_break_verdicts_batches,
    visit_break_verdict_rows,
};
use break_verdicts::{BreakVerdictColumns, break_verdict_logical_key};

mod dart_list_receipts;
use dart_list_receipts::DartListReceiptColumns;
pub use dart_list_receipts::{
    DART_LIST_RECEIPTS_DATASET, DART_LIST_SOURCES, DART_LIST_TYPES, DartListReceiptRow,
    dart_list_receipt_day, dart_list_receipt_id, dart_list_receipts_batch,
    validate_dart_list_receipt_row, validate_dart_list_receipts_batches,
    visit_dart_list_receipt_rows,
};
mod nport_contributions;
pub use nport_contributions::{
    NPORT_CONTRIBUTIONS_DATASET, NPORT_ROW_KINDS, NportContributionRow, nport_contribution_id,
    nport_contributions_batch, validate_nport_contribution_row,
    validate_nport_contributions_batches, visit_nport_contribution_rows,
};
use nport_contributions::{NportContributionColumns, check_nport_contribution_partition};
mod sec_fetch_receipts;
use sec_fetch_receipts::SecFetchReceiptColumns;
pub use sec_fetch_receipts::{
    SEC_FETCH_RECEIPTS_DATASET, SEC_FETCH_SOURCES, SecFetchReceiptRow, sec_fetch_receipt_day,
    sec_fetch_receipt_id, sec_fetch_receipts_batch, validate_sec_fetch_receipt_row,
    validate_sec_fetch_receipts_batches, visit_sec_fetch_receipt_rows,
};

mod volume_profiles;
pub use volume_profiles::{
    VOLUME_PROFILE_BAR_SOURCES, VOLUME_PROFILE_MAX_BINS, VOLUME_PROFILES_DATASET, VolumeProfileRow,
    validate_volume_profile_row, validate_volume_profiles_batch, validate_volume_profiles_batches,
    visit_volume_profile_rows, volume_profile_id, volume_profiles_batch,
};
use volume_profiles::{VolumeProfileColumns, volume_profile_logical_key};

mod session_deltas;
pub use session_deltas::{
    SESSION_DELTA_APPROX_BARS, SESSION_DELTA_BAR_RESOLUTIONS, SESSION_DELTA_FLOW_RESOLUTION,
    SESSION_DELTA_FLOW_SIDE_SOURCES, SESSION_DELTA_MEASURED_FLOW, SESSION_DELTA_METHODS,
    SESSION_DELTA_SIDE_BAR_POLARITY, SESSION_DELTAS_DATASET, SessionDeltaRow, session_delta_id,
    session_deltas_batch, validate_session_delta_row, validate_session_deltas_batch,
    validate_session_deltas_batches, visit_session_delta_rows,
};
use session_deltas::{SessionDeltaColumns, session_delta_logical_key};

mod options_chain;
pub use options_chain::{
    KIS_BOARD_NOT_IN_SOURCE, KRX_DAILY_NOT_IN_SOURCE, OPTION_RIGHTS, OPTIONS_CHAIN_DATASET,
    OPTIONS_MAX_SCALE, OPTIONS_NULL_CODES, OPTIONS_SOURCE_KIS_BOARD, OPTIONS_SOURCE_KRX_DAILY,
    OPTIONS_SOURCES, OPTIONS_UNDERLYINGS, OPTIONS_VALUE_COLUMNS, OptionsChainRow, option_series_id,
    option_strike_text, options_chain_batch, options_chain_row_id, validate_options_chain_batch,
    validate_options_chain_batches, validate_options_chain_row, visit_options_chain_rows,
};
use options_chain::{OptionsChainColumns, options_chain_logical_key, options_chain_row_partition};

/// Dataset name of `fundamentals.v1` — the directory below `lake/canonical`.
pub const FUNDAMENTALS_DATASET: &str = "fundamentals";
/// Dataset name of `events.v1`.
pub const EVENTS_DATASET: &str = "events";
/// Dataset name of `corporate_actions.v1`.
pub const CORPORATE_ACTIONS_DATASET: &str = "corporate_actions";
/// Dataset name of `relations.v1` (company relationship edges, DAT-24).
pub const RELATIONS_DATASET: &str = "relations";
/// Dataset name of `segments.v1`: one company's breakdown of a metric by a
/// segment or product member for one fiscal period, as one filing stated it
/// (`crate::arrow_schema::segments_schema`).
///
/// # Observation only
///
/// Weight 0 until a promotion gate: the dataset records what a filing said,
/// and no selection, sizing or score reads it before that gate exists.
///
/// # Stated, never derived
///
/// `share_raw` is the percentage the filing prints, never a producer's
/// division of two amounts — a computed share stored here would be
/// indistinguishable from a stated one, and the filing's own rounding and
/// denominator would be lost. A row states an amount, a share, or both
/// ([`validate_segment_row`]).
///
/// # Clocks
///
/// A KR DART filing is date-only (`available_date` + `NEXT_SESSION`, the
/// receipt date in Seoul); a SEC filing is its acceptance instant (`EXACT`).
///
/// # Partitioned by source and fiscal year
///
/// `source=<source_id>/period=<YYYY of fiscal_end>`
/// (`crate::lake::segments_partition`), for the same reason as `relations`:
/// producers on unrelated clocks (DART tables, SEC XBRL) must not rewrite each
/// other's rows in one shared directory.
pub const SEGMENTS_DATASET: &str = "segments";
/// Dataset name of `daily_values.v1`: one source's statement of a per-session
/// value of one instrument — today the official traded value of a session
/// whose bar in `bars` does not carry one (4f-approved shape, 2026-10-05; KR
/// added 2026-10-06).
///
/// # Keyed by the ticker, not a permanent id
///
/// Every other canonical dataset is keyed by a permanent id
/// (`^(KR|US)-[0-9]{9}$`). This one is keyed like the `bars` it sits beside:
/// `instrument_id` is the raw ticker, `id_scheme` says so ([`ID_SCHEME_TICKER`])
/// and no reader may take it for a permanent id. The value exists to be joined
/// with a bar by (ticker, session), and the US symbol master's history begins
/// 2026-10-02 — a September session resolves to nothing there, so a
/// permanent-id key would need today's ticker for a past session, which is not
/// point-in-time. `permanent_id` is NULL until a point-in-time resolution
/// exists; it is never filled from today's master for a past session.
///
/// A ticker change inside a window (a rename, a class change) has the same
/// limit here as in `bars`: the rows of the old ticker stay under it.
///
/// # The value's basis
///
/// [`DAILY_VALUE_BASES`], one per market ([`daily_value_basis`]); a reader
/// knows the basis from the row, not from the source name. The codes are the
/// bars' volume-basis vocabulary (`stock_data::volume_basis::VolumeBasis`):
///
/// * US `CONSOLIDATED` — the KIS daily bar (`HHDFS76240000`, `tamt`) is the
///   consolidated session, closing auction included (the 10-05 volume-basis
///   note).
/// * KR `KRX_ONLY` — the KRX board's `ACC_TRDVAL` (`sto/stk_bydd_trd` ·
///   `sto/ksq_bydd_trd`) is the KRX venue's session, Nextrade excluded: the
///   same statement as the turnover of a `krx_openapi` bar, never a
///   consolidated KRX + NXT value (lead decision 2026-10-06).
pub const DAILY_VALUES_DATASET: &str = "daily_values";
/// The `id_scheme` of a `daily_values` row: the raw ticker ([`DAILY_VALUES_DATASET`]).
pub const ID_SCHEME_TICKER: &str = "TICKER";
/// The per-session values a `daily_values` row may state.
pub const DAILY_VALUE_METRICS: [&str; 1] = ["TRADED_VALUE"];
/// The bases a `daily_values` value may be stated on.
pub const DAILY_VALUE_BASES: [&str; 2] = ["CONSOLIDATED", "KRX_ONLY"];

/// The basis a `daily_values` value of `market` is stated on
/// ([`DAILY_VALUES_DATASET`], "The value's basis").
pub const fn daily_value_basis(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KRX_ONLY",
        MarketId::Us => "CONSOLIDATED",
    }
}

/// Dataset name of `regular_session_values.v1`: the regular-session day of one KR ticker as the
/// setup and screen kernels read it (`stock_data::volume_basis::kr_kernel_day`, owner decision
/// 2026-10-12 15:1x — the kernels' daily volume is the regular session only; lead 46 put it in a
/// dataset of its own so the `daily_values` readers and writers stay as they are).
///
/// # Why
///
/// From [`KRX_AFTER_MARKET_FIRST_SESSION`] the KRX daily bar (and KIS's with it) counts the KRX
/// after-market, 16:00–20:00 continuous matching (measured 2026-10-12: daily ÷ Σ regular minutes,
/// median 1.0007 before → 1.034 after, p90 1.015 → 1.137). A kernel reading the daily volume
/// would mix two definitions across the change and judge a same-day close on the evening's prints.
///
/// # A row
///
/// Keyed and point-in-time like [`DAILY_VALUES_DATASET`]: by the raw ticker
/// ([`ID_SCHEME_TICKER`]) and the market-local session, `market=KR/period=<YYYY>`, knowable from
/// `ingested_at_ns` plus the daily values' admission grace. `regular_volume` is the kernels'
/// volume; `derivation` says how it was made ([`REGULAR_SESSION_DERIVATIONS`]):
///
/// * `PRE_AFTER_MARKET` — a session before [`KRX_AFTER_MARKET_FIRST_SESSION`]: the daily bar's
///   own volume, unchanged (it counts the old after-hours markets — median 0.07 % of the day).
/// * `REGULAR_MINUTES` — Σ the `bars/…/tf=M1` minutes, 09:00–15:30 with both auctions. The KR
///   minute writer stores a regular session only when it received the whole of it
///   (`stockbot_io.providers.kis_minute`, `complete`), so the sum is the day's.
/// * `DAILY_LESS_AFTER` — the daily volume less Σ the after-close minutes, only where no regular
///   minute is committed: an upper bound, since prints the minutes never carry stay in it — by
///   estimate (not verified) the off-hours block and basket trades (to 20:00) and the 15:40–16:00
///   closing-price market.
///
/// Two writes a session (lead 46, 2026-10-12): the evening one right after the KR minute ingest
/// (20:05) states each REGULAR_MINUTES day from the minutes alone, `daily_volume` NULL — the
/// daily bar is committed only the next morning (08:15) — so a reader holds the session's
/// regular volume before the daily bar arrives; the morning one, right after the daily ingest,
/// restates the day as its next revision with `daily_volume` and `parts_gap`, and writes the
/// DAILY_LESS_AFTER days (no regular minute) and the PRE_AFTER_MARKET ones, which need the daily
/// bar. `daily_volume` is the daily bar's volume it was made beside and `parts_gap` = Σ regular +
/// Σ after-close minutes − `daily_volume` when both parts are known (exact integers; the ratio is
/// `parts_gap / daily_volume`). `regular_value` is Σ the regular minutes' turnover when every one
/// is stated, else NULL — the kernels' money tests are close × volume and do not read it.
/// Nothing is written for a day whose regular volume is unknown: a reader holds that day
/// unjudgeable, never at the daily volume and never at 0.
pub const REGULAR_SESSION_VALUES_DATASET: &str = "regular_session_values";
/// How a `regular_session_values` row's volume was derived
/// ([`REGULAR_SESSION_VALUES_DATASET`]; `stock_data::volume_basis::KernelDaySource` codes).
pub const REGULAR_SESSION_DERIVATIONS: [&str; 3] =
    ["PRE_AFTER_MARKET", "REGULAR_MINUTES", "DAILY_LESS_AFTER"];
/// The first KR session whose KRX daily bar counts the KRX after-market (KRX press release
/// 2026-09-09, "주식시장 애프터마켓 개설(9.14)").
pub const KRX_AFTER_MARKET_FIRST_SESSION: &str = "2026-09-14";

/// Dataset name of `investor_flows.v1`: one source's statement of a KR
/// session's trading by investor type for one instrument (`plan/DAT.md`
/// DAT-29, lead-approved 2026-10-06).
///
/// # Shape
///
/// One wide row per (ticker, session, revision): for each of the
/// [`INVESTOR_FLOW_GROUPS`] the bought and sold share counts (raw shares, never
/// adjusted for a corporate action — the volume the session traded), the bought
/// and sold amounts and the source's own net amount. Amounts are **KRW**: a
/// source stating them in millions (KIS `FHPTJ04160001` `*_tr_pbmn`) is
/// multiplied exactly at write and says so in `source_value_unit`
/// ([`INVESTOR_FLOW_VALUE_UNITS`]). The net share count is not stored — it is
/// buy − sell exactly for every group (measured 2026-10-06 over the 2010~
/// backfill); the net amount is, because the source rounds each amount to a
/// million on its own, so net − (buy − sell) may be one unit off.
///
/// # Keyed by the ticker
///
/// Like `daily_values` ([`DAILY_VALUES_DATASET`], "Keyed by the ticker, not a
/// permanent id"): `instrument_id` is the raw ticker ([`ID_SCHEME_TICKER`]),
/// `permanent_id` stays NULL until a point-in-time resolution exists.
///
/// # Partitioned by month
///
/// `market=KR/period=<YYYY-MM>` (`crate::lake::investor_flows_partition`), not
/// the year of the other canonical sources: a commit is a full snapshot of its
/// partition and the daily collection must not rewrite a year of wide rows.
///
/// # Acquisition
///
/// [`INVESTOR_FLOW_ACQUISITIONS`]: `DAILY` = the regular collection after the
/// session settled; `BACKFILL` = a later bulk fetch of past sessions, whose
/// values nobody held at the time. A live or replay reader reads every row by
/// its `ingested_at_ns` only; a research reader may place a `BACKFILL` row at
/// its session's settlement, and states that it did.
pub const INVESTOR_FLOWS_DATASET: &str = "investor_flows";
/// The investor groups of an `investor_flows` row, in column order.
pub const INVESTOR_FLOW_GROUPS: [&str; 15] = [
    "foreign",
    "foreign_registered",
    "foreign_unregistered",
    "individual",
    "institution",
    "securities",
    "investment_trust",
    "private_fund",
    "bank",
    "insurance",
    "merchant_bank",
    "pension",
    "other_financial",
    "other_corporation",
    "other",
];
/// The per-group fields of an `investor_flows` row, in column order
/// (`<group>_<field>`).
pub const INVESTOR_FLOW_FIELDS: [&str; 5] = [
    "buy_qty",
    "sell_qty",
    "buy_value",
    "sell_value",
    "net_value",
];
/// The units a source states its amounts in.
pub const INVESTOR_FLOW_VALUE_UNITS: [&str; 2] = ["KRW", "KRW_MILLION"];
/// How a row was acquired ([`INVESTOR_FLOWS_DATASET`], "Acquisition").
pub const INVESTOR_FLOW_ACQUISITIONS: [&str; 2] = ["DAILY", "BACKFILL"];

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
    /// names. Extending the vocabulary is a deliberate edit here (DAT-13
    /// 2026-10-03 added the last three: KR 무상증자·감자·인적분할 change the
    /// exchange reference price by a rule that is neither a split nor a
    /// dividend, and folding them into `SPLIT` would lose which rule applies).
    ///
    /// What `ratio_num / ratio_den` states depends on the kind, and is fixed
    /// here so every source spells it the same way:
    ///
    /// * share-count kinds (`SPLIT`, `REVERSE_SPLIT`, `BONUS_ISSUE`,
    ///   `CAPITAL_REDUCTION`, `RIGHTS`) — **shares outstanding of the class
    ///   after : before**, issuer level. For a split this equals the per-share
    ///   ratio; for a bonus issue or a reduction it can differ from one
    ///   holder's entitlement (treasury shares get no bonus shares, a reduction
    ///   can cancel one holder's shares outright), and the exchange reference
    ///   price follows the issuer count, not the entitlement;
    /// * `SPINOFF` — the fraction of value the continuing company keeps
    ///   (the KRX reference price of the re-listing), `≤ 1`;
    /// * `MERGER` — the conversion ratio of the absorbed company's shares.
    pub enum CorporateActionKind {
        /// Share split (par-value split, US forward split).
        Split => "SPLIT",
        /// Reverse split / consolidation (par-value consolidation).
        ReverseSplit => "REVERSE_SPLIT",
        /// Cash dividend. A dividend paid in shares changes the share count and
        /// is a `BONUS_ISSUE`.
        Dividend => "DIVIDEND",
        /// Rights issue to existing holders (a third-party placement or public
        /// offering moves no reference price and is not a corporate action of
        /// the holders).
        Rights => "RIGHTS",
        /// Merger.
        Merger => "MERGER",
        /// Name change.
        Rename => "RENAME",
        /// Delisting.
        Delist => "DELIST",
        /// Bonus issue / stock dividend (KR 무상증자): new shares for no payment.
        BonusIssue => "BONUS_ISSUE",
        /// Capital reduction without payment (KR 무상감자).
        CapitalReduction => "CAPITAL_REDUCTION",
        /// Spin-off to the holders (KR 인적분할). A spin-off into a wholly owned
        /// subsidiary (물적분할) changes no holder's position and is not one.
        Spinoff => "SPINOFF",
    }
}

code_enum! {
    /// Canonical kind of a relationship edge — the six of the instrument
    /// profile's `relation` column (`ARCHITECTURE.md` §2-c), read from `src`
    /// towards `dst`.
    ///
    /// Closed on purpose: the source's own label (`customer`, `TNIC3`,
    /// `VTNIC_UPSTREAM`, `N-PORT holding`) stays verbatim in
    /// `source_relation_kind`, and a kind that maps to none of these is `OTHER`
    /// with that token — never a seventh label invented at the adapter.
    pub enum RelationKind {
        /// `dst` buys from `src` (`src` sells to `dst`).
        Customer => "CUSTOMER",
        /// `dst` sells to `src` (`src` buys from `dst`).
        Supplier => "SUPPLIER",
        /// Declared partnership, joint venture, licence.
        Partner => "PARTNER",
        /// Product-market rival.
        Competitor => "COMPETITOR",
        /// `src` holds a stake in `dst` (a fund holding, an equity investment).
        Stake => "STAKE",
        /// Any other published relationship, labelled by `source_relation_kind`.
        Other => "OTHER",
    }
}

code_enum! {
    /// Which statement a `segments` row belongs to.
    ///
    /// A KR report states the same product table for the consolidated group
    /// and for the parent alone, and the two disagree by design; folding them
    /// into one logical row would make one silently restate the other.
    pub enum SegmentScope {
        /// The consolidated group.
        Consolidated => "CONSOLIDATED",
        /// The parent entity alone (KR 별도).
        Separate => "SEPARATE",
    }
}

code_enum! {
    /// Where in the filing a `segments` row was read from.
    ///
    /// The three are different claims: an XBRL dimension is a tagged fact, a
    /// disclosed table is a figure printed in the business description, and
    /// an operating-segment note is the audited segment footnote. A reader
    /// that compares members across filings needs to know which one it holds.
    pub enum SegmentBasis {
        /// An XBRL fact qualified by an axis/member pair (SEC).
        XbrlDimension => "XBRL_DIMENSION",
        /// A table printed in the report's business description (KR DART).
        DisclosedTable => "DISCLOSED_TABLE",
        /// The operating-segment note of the financial statements.
        OperatingSegmentNote => "OPERATING_SEGMENT_NOTE",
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

/// Days since the Unix epoch → `YYYY-MM-DD`, for a four-digit year.
///
/// Checked, and the range is the four-digit calendar this format can spell:
/// `Date32` is any `i32`, but `9999-12-31` is the last day `YYYY-MM-DD` can
/// state, and `i32::MAX` days is year 5,881,580 — a value that could only be
/// garbage. The arithmetic runs in `i64` so an out-of-range input is *reported*
/// rather than silently wrapping into a plausible-looking date.
pub fn date32_to_iso(days: i32) -> Result<String, DomainError> {
    let (year, month, day) = civil_from_days(i64::from(days));
    if !(1..=9999).contains(&year) {
        return Err(DomainError::InvalidDate);
    }
    Ok(format!("{year:04}-{month:02}-{day:02}"))
}

/// The calendar year of a `Date32`, for partition placement.
pub fn date32_year(days: i32) -> Result<i32, DomainError> {
    let (year, _, _) = civil_from_days(i64::from(days));
    if !(1..=9999).contains(&year) {
        return Err(DomainError::InvalidDate);
    }
    i32::try_from(year).map_err(|_| DomainError::InvalidDate)
}

/// Same date, rendered for a *rejection message*. The row is already refused, so
/// an unprintable day count is shown as the raw number instead of hiding the
/// reason behind a second error.
fn date_label(days: i32) -> String {
    match date32_to_iso(days) {
        Ok(iso) => iso,
        Err(_) => format!("date32:{days}"),
    }
}

/// Refuses a `Date32` this build cannot state as a calendar date.
fn require_date(field: &str, days: i32) -> Result<(), DomainError> {
    date32_to_iso(days).map(|_| ()).map_err(|_| {
        invalid(
            field,
            format!("day count {days} is outside the four-digit calendar (0001-01-01..9999-12-31)"),
        )
    })
}

/// The UTC calendar day a nanosecond instant falls on, as a day count.
///
/// Placement only (a partition's period, an instant with no market date to
/// compare against). A date column that states a market's own date — a
/// date-only availability, an ex-date — is compared with an instant on the
/// market's calendar instead ([`local_day_of_instant`]).
pub(crate) fn utc_day_of_instant(ns: i64) -> i64 {
    // Floor division: instants before 1970 must round down, not toward zero.
    ns.div_euclid(NS_PER_DAY)
}

/// Days from 0001-01-01 (day 1 in `chrono`'s count) to 1970-01-01.
const UNIX_EPOCH_DAYS_FROM_CE: i64 = 719_163;

/// The market-local calendar day a nanosecond instant falls on, as a day
/// count: the date a market's own sources state — a DART receipt date is a
/// Korean date, a US filing date a New York one — in the zones the trading
/// calendar keeps (`stock_data::calendar::market_tz`: Asia/Seoul,
/// America/New_York; the IANA rules, daylight saving included).
pub fn local_day_of_instant(market: MarketId, ns: i64) -> i64 {
    let local = chrono::DateTime::from_timestamp_nanos(ns);
    let date = match market {
        MarketId::Kr => local.with_timezone(&chrono_tz::Asia::Seoul).date_naive(),
        MarketId::Us => local
            .with_timezone(&chrono_tz::America::New_York)
            .date_naive(),
    };
    i64::from(chrono::Datelike::num_days_from_ce(&date)) - UNIX_EPOCH_DAYS_FROM_CE
}

/// The market a canonical instrument id is namespaced under (`KR-…`, `US-…`).
fn market_id_of(instrument_id: &str) -> Result<MarketId, DomainError> {
    MarketId::from_code(market_of(instrument_id)?)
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

/// Inverse of [`days_from_civil`], in `i64` so that no `i32` input can overflow
/// the `+ 719_468` shift and wrap into a different millennium.
pub(crate) fn civil_from_days(days: i64) -> (i64, u32, u32) {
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

/// One relationship edge (`relations.v1`, DAT-24).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationRow<'a> {
    /// Immutable edge/revision identity.
    pub edge_id: &'a str,
    /// Provider id (`[a-z0-9_]+`, also the partition's `source=` segment).
    pub source_id: &'a str,
    /// Provider-stable edge identity within the source.
    pub source_edge_id: &'a str,
    /// [`RelationKind`] code.
    pub relation_kind: &'a str,
    /// Provider-native relation label, verbatim.
    pub source_relation_kind: Option<&'a str>,
    /// Namespaced source node id of the edge's origin (`<ns>:<id>`).
    pub src_node: &'a str,
    /// Symbol-master id of `src_node`, when resolved.
    pub src_instrument_id: Option<&'a str>,
    /// Namespaced source node id of the edge's target.
    pub dst_node: &'a str,
    /// Symbol-master id of `dst_node`, when resolved.
    pub dst_instrument_id: Option<&'a str>,
    /// The period the source states the edge for (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`).
    pub period: &'a str,
    /// Exact scaled source number (score, share of assets).
    pub weight_raw: Option<i64>,
    /// Decimal scale of `weight_raw`.
    pub weight_scale: Option<u8>,
    /// Underlying filing/occurrence instant, if exact.
    pub occurred_at_ns: Option<i64>,
    /// Exact public availability (source or release publication).
    pub available_at_ns: Option<i64>,
    /// Public date when time precision is absent.
    pub available_date: Option<i32>,
    /// [`AvailabilityPolicy`] code.
    pub availability_policy: &'a str,
    /// Adapter receipt time.
    pub ingested_at_ns: i64,
    /// Edge revision.
    pub revision: u32,
    /// Prior `edge_id`.
    pub supersedes: Option<&'a str>,
    /// Canonical stable JSON projection of the remaining source fields.
    pub attrs_json: &'a str,
    /// SHA-256 of the canonical UTF-8 attrs bytes.
    pub attrs_sha256: &'a [u8],
    /// [`Quality`] code.
    pub quality: &'a str,
}

/// One segment/product member's figure of one company for one fiscal period,
/// as one filing stated it (`segments.v1`, [`SEGMENTS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentRow<'a> {
    /// Immutable row/revision identity.
    pub segment_row_id: &'a str,
    /// Provider id (`[a-z0-9]+(_[a-z0-9]+)*`, also the partition's `source=` segment).
    pub source_id: &'a str,
    /// Provider response / document lineage (`dart:document:<rcept>:<sha>`).
    pub source_revision: &'a str,
    /// Symbol-master id of the filer; its market dates a date-only availability.
    pub instrument_id: &'a str,
    /// Filing identity (SEC accession / DART `rcept_no`).
    pub filing_id: &'a str,
    /// Provider form / report type as written (`10-K`, `사업보고서`).
    pub form: &'a str,
    /// [`FiscalKind`] code.
    pub fiscal_kind: &'a str,
    /// Fiscal period start.
    pub fiscal_start: i32,
    /// Fiscal period end (the partition's year).
    pub fiscal_end: i32,
    /// [`SegmentScope`] code.
    pub scope: &'a str,
    /// [`SegmentBasis`] code.
    pub basis: &'a str,
    /// XBRL axis QName, or the KR table heading with its name columns' labels.
    pub axis: &'a str,
    /// The member as written (XBRL member QName, or the row's name cells joined).
    pub member_raw: &'a str,
    /// Display name as written.
    pub segment_name: &'a str,
    /// Provider-native metric as written (`us-gaap:Revenues`, `매출액`).
    pub metric_id: &'a str,
    /// Exact scaled amount, when the filing states one.
    pub value_raw: Option<i64>,
    /// Decimal scale of `value_raw`.
    pub value_scale: Option<u8>,
    /// ISO-4217 code of `value_raw`; present exactly when the amount is.
    pub currency: Option<&'a str>,
    /// The percentage exactly as the filing prints it (21.57% → 2157, scale 2).
    pub share_raw: Option<i64>,
    /// Decimal scale of `share_raw`.
    pub share_scale: Option<u8>,
    /// Exact public availability (SEC acceptance).
    pub available_at_ns: Option<i64>,
    /// Public date when time precision is absent (DART receipt date).
    pub available_date: Option<i32>,
    /// [`AvailabilityPolicy`] code.
    pub availability_policy: &'a str,
    /// Adapter receipt time.
    pub ingested_at_ns: i64,
    /// Row revision.
    pub revision: u32,
    /// Prior `segment_row_id`.
    pub supersedes: Option<&'a str>,
    /// Canonical stable JSON projection of the remaining source fields.
    pub attrs_json: &'a str,
    /// SHA-256 of the canonical UTF-8 attrs bytes.
    pub attrs_sha256: &'a [u8],
    /// [`Quality`] code.
    pub quality: &'a str,
}

/// One per-session value of one instrument (`daily_values.v1`,
/// [`DAILY_VALUES_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyValueRow<'a> {
    /// Immutable row identity ([`daily_value_id`]).
    pub value_id: &'a str,
    /// `KR` · `US`.
    pub market: &'a str,
    /// The raw ticker, as `bars` keys the session's bar.
    pub instrument_id: &'a str,
    /// [`ID_SCHEME_TICKER`].
    pub id_scheme: &'a str,
    /// The permanent id, only from a point-in-time resolution.
    pub permanent_id: Option<&'a str>,
    /// The market-local session the value is of.
    pub session_date: i32,
    /// One of [`DAILY_VALUE_METRICS`].
    pub metric_id: &'a str,
    /// The provider's own name of the value (`tamt`).
    pub source_metric_id: &'a str,
    /// Exact scaled value.
    pub value_raw: i64,
    /// Decimal scale of `value_raw`.
    pub value_scale: u8,
    /// The market's money (`USD`, `KRW`).
    pub currency: &'a str,
    /// One of [`DAILY_VALUE_BASES`].
    pub basis: &'a str,
    /// The source's own share count of the session, when it states one.
    pub volume: Option<i64>,
    /// Provider id (`[a-z0-9]+(_[a-z0-9]+)*`).
    pub source_id: &'a str,
    /// Digest-bearing identity of the response the value was read from.
    pub source_revision: &'a str,
    /// The session's completion.
    pub occurred_at_ns: i64,
    /// When the value was received.
    pub available_at_ns: i64,
    /// Our receipt / normalize time.
    pub ingested_at_ns: i64,
    /// [`Quality`] code.
    pub quality: &'a str,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `value_id` this row restates.
    pub supersedes: Option<&'a str>,
}

/// One KR ticker's regular-session day as the kernels read it (`regular_session_values.v1`,
/// [`REGULAR_SESSION_VALUES_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegularSessionValueRow<'a> {
    /// Immutable row identity ([`regular_session_value_id`]).
    pub row_id: &'a str,
    /// `KR`.
    pub market: &'a str,
    /// The raw ticker, as `bars` keys the session's bar.
    pub instrument_id: &'a str,
    /// [`ID_SCHEME_TICKER`].
    pub id_scheme: &'a str,
    /// The permanent id, only from a point-in-time resolution.
    pub permanent_id: Option<&'a str>,
    /// The market-local session.
    pub session_date: i32,
    /// The kernels' volume of the session, shares.
    pub regular_volume: i64,
    /// Σ the regular minutes' turnover at `value_scale`, when every one is stated.
    pub regular_value: Option<i64>,
    /// Decimal scale of `regular_value`.
    pub value_scale: u8,
    /// `KRW`.
    pub currency: &'a str,
    /// One of [`REGULAR_SESSION_DERIVATIONS`].
    pub derivation: &'a str,
    /// The daily bar's volume the row was made beside; `None` on a REGULAR_MINUTES day written from
    /// the minutes before the daily bar is committed (the evening write, restated in the morning).
    pub daily_volume: Option<i64>,
    /// Σ regular + Σ after-close minutes − `daily_volume`, when both parts are known.
    pub parts_gap: Option<i64>,
    /// Regular-session minutes with a row, when the regular partition names the ticker.
    pub regular_minutes: Option<i64>,
    /// Extended-session minutes with a row, when the extended partition holds the ticker.
    pub extended_minutes: Option<i64>,
    /// The rule version it was made under (`stock_data::volume_basis::KR_KERNEL_DAY_RULE`).
    pub rule: &'a str,
    /// Producer id (`[a-z0-9]+(_[a-z0-9]+)*`).
    pub source_id: &'a str,
    /// Digest-bearing identity of the inputs (the bar's row and the minute generations).
    pub source_revision: &'a str,
    /// The session's completion.
    pub occurred_at_ns: i64,
    /// When the producer made it.
    pub available_at_ns: i64,
    /// Our receipt / normalize time.
    pub ingested_at_ns: i64,
    /// [`Quality`] code.
    pub quality: &'a str,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `row_id` this row restates.
    pub supersedes: Option<&'a str>,
}

/// One investor group's trading of a session (`investor_flows.v1`); `None` =
/// the source left the field blank (never 0).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlowGroup {
    /// Shares bought.
    pub buy_qty: Option<i64>,
    /// Shares sold.
    pub sell_qty: Option<i64>,
    /// KRW bought.
    pub buy_value: Option<i64>,
    /// KRW sold.
    pub sell_value: Option<i64>,
    /// The source's own net KRW (bought − sold, each rounded by the source).
    pub net_value: Option<i64>,
}

impl FlowGroup {
    /// Net shares (bought − sold), when both are stated.
    pub fn net_qty(&self) -> Option<i64> {
        Some(self.buy_qty? - self.sell_qty?)
    }
}

/// One session of one instrument by investor type (`investor_flows.v1`,
/// [`INVESTOR_FLOWS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvestorFlowRow<'a> {
    /// Immutable row identity ([`investor_flow_id`]).
    pub flow_id: &'a str,
    /// `KR`.
    pub market: &'a str,
    /// The raw ticker, as `bars` keys the session's bar.
    pub instrument_id: &'a str,
    /// [`ID_SCHEME_TICKER`].
    pub id_scheme: &'a str,
    /// The permanent id, only from a point-in-time resolution.
    pub permanent_id: Option<&'a str>,
    /// The market-local session.
    pub session_date: i32,
    /// Provider id (`[a-z0-9]+(_[a-z0-9]+)*`).
    pub source_id: &'a str,
    /// The provider's request (TR id) the row was read from.
    pub source_request: &'a str,
    /// One of [`INVESTOR_FLOW_VALUE_UNITS`]: the unit the source stated.
    pub source_value_unit: &'a str,
    /// One of [`INVESTOR_FLOW_ACQUISITIONS`].
    pub acquisition: &'a str,
    /// Digest-bearing identity of the response the row was read from.
    pub source_revision: &'a str,
    /// The groups, in [`INVESTOR_FLOW_GROUPS`] order.
    pub groups: [FlowGroup; 15],
    /// The session's completion.
    pub occurred_at_ns: i64,
    /// When the response was received.
    pub available_at_ns: i64,
    /// Our receipt / normalize time.
    pub ingested_at_ns: i64,
    /// [`Quality`] code.
    pub quality: &'a str,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `flow_id` this row restates.
    pub supersedes: Option<&'a str>,
}

// ── shared checks ──────────────────────────────────────────────────────────

pub(crate) fn invalid(field: &str, reason: impl Into<String>) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.into(),
    }
}

/// Prefixes a field path with the row position, so a rejected commit names the
/// row the caller has to fix instead of just the rule it broke.
pub(crate) fn at_row(index: usize, err: DomainError) -> DomainError {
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
pub(crate) fn is_canonical_instrument_id(value: &str) -> bool {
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

pub(crate) fn codes(all: &[&str]) -> String {
    all.join("|")
}

/// ISO-4217 shape: exactly three uppercase ASCII letters.
fn looks_like_currency(value: &str) -> bool {
    value.len() == 3 && value.bytes().all(|b| b.is_ascii_uppercase())
}

/// ISO-4217: exactly three uppercase ASCII letters. A lowercase or padded code
/// would compare unequal to the same currency elsewhere in the lake.
fn require_currency(field: &str, value: &str) -> Result<(), DomainError> {
    if !looks_like_currency(value) {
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
    /// The market whose calendar a date-only availability is a date of — the
    /// instrument's; `None` for a row without an instrument.
    market: Option<MarketId>,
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
            if let Some(date) = date {
                require_date("available_date", date)?;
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
        (None, Some(date)) => {
            if policy != AvailabilityPolicy::NextSession {
                return Err(invalid(
                    "availability_policy",
                    "date-only availability is usable from the next session; EXACT claims an \
                     instant the source never gave",
                ));
            }
            require_date("available_date", date)?;
            // The instant columns are absent, so the ordering has to be checked
            // on the coarsest grain both sides share: the day — the market's
            // own, because that is whose date the source stated (a DART
            // receipt date is a Korean date; a Korean morning is the previous
            // UTC day). Without it a date-only row is the one shape where
            // `occurred > available` and `available > ingested` pass
            // unexamined.
            let Some(market) = av.market else {
                return Err(invalid(
                    "available_date",
                    "a date-only availability is a market's own date, and a row without an \
                     instrument names no market whose date it is — state the instrument or an \
                     exact instant",
                ));
            };
            let day = i64::from(date);
            let ingested_day = local_day_of_instant(market, av.ingested_at_ns);
            if day > ingested_day {
                return Err(invalid(
                    "available_date",
                    format!(
                        "available_date {} is after the ingest day {} — a row cannot be public \
                         after we received it",
                        date_label(date),
                        date_label(ingested_day as i32)
                    ),
                ));
            }
            if let Some(occurred) = av.occurred_at_ns {
                let occurred_day = local_day_of_instant(market, occurred);
                if occurred_day > day {
                    return Err(invalid(
                        av.occurred_field,
                        format!(
                            "{} falls on {}, after available_date {} — PIT order is \
                             occurred <= available <= ingested",
                            av.occurred_field,
                            date_label(occurred_day as i32),
                            date_label(date)
                        ),
                    ));
                }
                if occurred > av.ingested_at_ns {
                    return Err(invalid(
                        av.occurred_field,
                        format!(
                            "{} {occurred} is after ingested_at_ns {}",
                            av.occurred_field, av.ingested_at_ns
                        ),
                    ));
                }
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
/// The metric registry that would declare which metrics are monetary is not
/// frozen (`UNKNOWN-METRIC-VOCAB`), so while it is missing the **unit itself**
/// answers the question: a `unit` shaped like an ISO-4217 code (`^[A-Z]{3}$`)
/// is a monetary unit and therefore requires a `currency` equal to it. The
/// consequence is deliberate — a non-monetary unit may not be spelled as three
/// uppercase letters until the registry exists, because `KRW` with no currency
/// and `PCT` with no currency are indistinguishable from outside.
///
/// What is **not** checked here, because a single row does not carry the
/// evidence: whether a `TTM` row's inputs were public at its own availability
/// instant (needs the input facts), and whether two rows state the same logical
/// fact (see [`validate_fundamentals_batches`]).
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

    require_date("fiscal_end", row.fiscal_end)?;
    if let Some(start) = row.fiscal_start {
        require_date("fiscal_start", start)?;
        if start > row.fiscal_end {
            return Err(invalid(
                "fiscal_start",
                format!(
                    "fiscal_start {} is after fiscal_end {}",
                    date_label(start),
                    date_label(row.fiscal_end)
                ),
            ));
        }
    }

    validate_scaled_value("value_raw", "value_scale", row.value_raw, row.value_scale)?;
    if row.value_raw.is_none() {
        return Err(invalid(
            "value_raw",
            "a numeric metric with no value is not a fact — v1 refuses the row rather than \
             encoding text in a numeric metric",
        ));
    }

    match row.currency {
        Some(currency) => {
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
        None => {
            if looks_like_currency(row.unit) {
                return Err(invalid(
                    "currency",
                    format!(
                        "unit {:?} is an ISO-4217 code, so the fact is monetary and must state \
                         its currency — a money amount whose currency is only implied is not a \
                         fact anyone can add up",
                        row.unit
                    ),
                ));
            }
        }
    }

    validate_availability(&Availability {
        occurred_at_ns: row.occurred_at_ns,
        occurred_field: "occurred_at_ns",
        available_at_ns: row.available_at_ns,
        available_date: row.available_date,
        availability_policy: row.availability_policy,
        ingested_at_ns: row.ingested_at_ns,
        market: Some(market_id_of(row.instrument_id)?),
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
        market: row.instrument_id.map(market_id_of).transpose()?,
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

    for (field, date) in [
        ("ex_date", row.ex_date),
        ("record_date", row.record_date),
        ("pay_date", row.pay_date),
    ] {
        if let Some(date) = date {
            require_date(field, date)?;
        }
    }

    validate_ratio(row)?;
    validate_ratio_direction(row, action_kind)?;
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
        market: Some(market_id_of(row.instrument_id)?),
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
            ) {
                // The terms are copied onto the factor row, not optional: without
                // them the exactness check below has nothing to compare against
                // and a split factor of any value would be accepted as
                // "deterministic".
                let (Some(num), Some(den)) = (row.ratio_num, row.ratio_den) else {
                    return Err(invalid(
                        "ratio_num",
                        "a split/reverse-split ADJUSTMENT_FACTOR must carry the parent ratio — \
                         the factor is an exact function of it and cannot be audited without it",
                    ));
                };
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
            if matches!(
                action_kind,
                CorporateActionKind::BonusIssue | CorporateActionKind::CapitalReduction
            ) {
                // The issuer share count moves the reference price, so the price
                // factor is its exact reciprocal. The quantity factor is left
                // free on purpose: one holder's entitlement can differ from the
                // issuer ratio (treasury shares, a cancellation of one holder's
                // shares), and that number belongs to the account layer.
                let (Some(num), Some(den)) = (row.ratio_num, row.ratio_den) else {
                    return Err(invalid(
                        "ratio_num",
                        "a bonus-issue/capital-reduction ADJUSTMENT_FACTOR must carry the issuer \
                         share ratio it is the reciprocal of",
                    ));
                };
                if let Some((price_num, price_den)) = price_factor
                    && !same_ratio(price_num, price_den, den, num)
                {
                    return Err(invalid(
                        "factor_price_num",
                        format!(
                            "price factor {price_num}/{price_den} is not the reciprocal of the \
                             issuer share ratio {num}/{den}"
                        ),
                    ));
                }
            }
            if action_kind == CorporateActionKind::Spinoff {
                let (Some(num), Some(den)) = (row.ratio_num, row.ratio_den) else {
                    return Err(invalid(
                        "ratio_num",
                        "a spin-off ADJUSTMENT_FACTOR must carry the retained-value ratio it \
                         states",
                    ));
                };
                if let Some((price_num, price_den)) = price_factor
                    && !same_ratio(price_num, price_den, num, den)
                {
                    return Err(invalid(
                        "factor_price_num",
                        format!(
                            "price factor {price_num}/{price_den} is not the retained-value \
                             ratio {num}/{den}"
                        ),
                    ));
                }
                if qty_factor.is_some() {
                    return Err(invalid(
                        "factor_qty_num",
                        "a spin-off leaves every holder's share count unchanged; the new \
                         company's shares are an account mutation, not a quantity factor",
                    ));
                }
            }
            Ok(())
        }
    }
}

/// The direction a kind's ratio must have (see [`CorporateActionKind`]):
/// a bonus issue adds shares, a reduction removes them, a spin-off keeps at
/// most all of the value. A ratio on the wrong side of one is a different
/// action under the wrong name.
fn validate_ratio_direction(
    row: &CorporateActionRow<'_>,
    action_kind: CorporateActionKind,
) -> Result<(), DomainError> {
    let (Some(num), Some(den)) = (row.ratio_num, row.ratio_den) else {
        return Ok(());
    };
    let (num, den) = (i128::from(num), i128::from(den));
    let refused = match action_kind {
        CorporateActionKind::BonusIssue => {
            (num <= den).then_some("a BONUS_ISSUE adds shares: shares after : before must exceed 1")
        }
        CorporateActionKind::CapitalReduction => (num >= den)
            .then_some("a CAPITAL_REDUCTION removes shares: shares after : before must be below 1"),
        CorporateActionKind::Spinoff => (num > den).then_some(
            "a SPINOFF ratio is the value the continuing company keeps and cannot exceed 1",
        ),
        _ => None,
    };
    match refused {
        Some(reason) => Err(invalid("ratio_num", reason)),
        None => Ok(()),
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
    // The ex-date is the market's own date: compare on its calendar.
    let announced_day = local_day_of_instant(market_id_of(row.instrument_id)?, announced);
    if i64::from(ex_date) >= announced_day {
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
            date_label(ex_date),
            date_label(announced_day as i32),
            quality.code()
        ),
    ))
}

// ── relations ──────────────────────────────────────────────────────────────

/// `<ns>:<id>` — a lowercase namespace (`[a-z0-9_]+`) naming the source's own
/// identifier system, then a non-blank identifier. The namespace is what keeps
/// `gvkey:001690` and `cik:001690` from being one node.
fn require_node(field: &str, value: &str) -> Result<(), DomainError> {
    require_text(field, value)?;
    let Some((namespace, id)) = value.split_once(':') else {
        return Err(invalid(
            field,
            format!("{value:?} is not <namespace>:<id> — a bare identifier names no system"),
        ));
    };
    if !crate::lake::is_feature_set(namespace) {
        return Err(invalid(
            field,
            format!("namespace {namespace:?} is not [a-z0-9]+(_[a-z0-9]+)*"),
        ));
    }
    if id.trim().is_empty() || id.chars().any(char::is_control) {
        return Err(invalid(
            field,
            format!("{value:?} has a blank identifier or a control character"),
        ));
    }
    Ok(())
}

/// `YYYY`, `YYYY-MM` or `YYYY-MM-DD` — the period a source states an edge for.
/// Returns its year, which is the partition's `period=` segment.
pub fn relation_period_year(value: &str) -> Result<i32, DomainError> {
    let bad = || {
        invalid(
            "period",
            format!("{value:?} is not YYYY, YYYY-MM or YYYY-MM-DD"),
        )
    };
    let year_text = value.get(..4).ok_or_else(bad)?;
    if !year_text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let year: i32 = year_text.parse().map_err(|_| bad())?;
    match value.len() {
        4 => {}
        7 => {
            if value.as_bytes()[4] != b'-' {
                return Err(bad());
            }
            let month: u32 = value
                .get(5..7)
                .filter(|m| m.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|m| m.parse().ok())
                .ok_or_else(bad)?;
            if !(1..=12).contains(&month) {
                return Err(bad());
            }
        }
        10 => {
            date32_from_iso(value).map_err(|_| bad())?;
        }
        _ => return Err(bad()),
    }
    Ok(year)
}

/// The last instant a `relations.v1` `period` covers, as `(year, month, day)`
/// with day 31 standing for "the month's end" (`YYYY` = December's end,
/// `YYYY-MM` = that month's end): ordered like the calendar, so a period ends
/// on or before a quarter iff its key is `<=` the quarter's end
/// `(year, 3 × quarter, 31)`.
pub fn relation_period_end(value: &str) -> Result<(i32, u32, u32), DomainError> {
    let year = relation_period_year(value)?;
    let month = |text: &str| text.parse::<u32>().map_err(|_| DomainError::InvalidDate);
    Ok(match value.len() {
        4 => (year, 12, 31),
        7 => (year, month(&value[5..7])?, 31),
        _ => (year, month(&value[5..7])?, month(&value[8..10])?),
    })
}

/// Validates one `relations.v1` row.
///
/// The rules are the canonical ones (availability triple, append-only lineage,
/// exact numbers, digest of the projection) plus three of its own: the kind is
/// one of the six, a node names its identifier system, and an instrument id is
/// a symbol-master id or absent — a raw ticker in that column would be a node
/// that silently joins nothing.
pub fn validate_relation_row(row: &RelationRow<'_>) -> Result<(), DomainError> {
    require_text("edge_id", row.edge_id)?;
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!(
                "{:?} is not [a-z0-9]+(_[a-z0-9]+)* — it is the partition's source= segment",
                row.source_id
            ),
        ));
    }
    require_text("source_edge_id", row.source_edge_id)?;
    RelationKind::from_code(row.relation_kind).map_err(|_| {
        invalid(
            "relation_kind",
            format!(
                "unknown relation kind {:?} (one of {}) — the source's own label belongs in \
                 source_relation_kind",
                row.relation_kind,
                codes(&RelationKind::ALL.map(RelationKind::code))
            ),
        )
    })?;
    require_optional_text("source_relation_kind", row.source_relation_kind)?;
    require_node("src_node", row.src_node)?;
    require_node("dst_node", row.dst_node)?;
    if let Some(id) = row.src_instrument_id {
        require_instrument_id("src_instrument_id", id)?;
    }
    if let Some(id) = row.dst_instrument_id {
        require_instrument_id("dst_instrument_id", id)?;
    }
    relation_period_year(row.period)?;
    validate_scaled_value(
        "weight_raw",
        "weight_scale",
        row.weight_raw,
        row.weight_scale,
    )?;
    require_text("attrs_json", row.attrs_json)?;
    require_quality("quality", row.quality)?;

    let digest = Sha256::digest(row.attrs_json.as_bytes());
    if row.attrs_sha256 != digest.as_slice() {
        return Err(invalid(
            "attrs_sha256",
            format!(
                "does not hash attrs_json: recorded {}, computed {}",
                hex::encode(row.attrs_sha256),
                hex::encode(digest)
            ),
        ));
    }

    // A date-only availability is a market's own date; an edge names a market
    // only through a resolved node.
    let market = row
        .src_instrument_id
        .or(row.dst_instrument_id)
        .map(market_id_of)
        .transpose()?;
    validate_availability(&Availability {
        occurred_at_ns: row.occurred_at_ns,
        occurred_field: "occurred_at_ns",
        available_at_ns: row.available_at_ns,
        available_date: row.available_date,
        availability_policy: row.availability_policy,
        ingested_at_ns: row.ingested_at_ns,
        market,
    })?;
    validate_revision(row.edge_id, row.revision, row.supersedes)
}

/// A quarterly source's row against its partition
/// ([`crate::lake::QUARTERLY_RELATION_SOURCES`]): the partition is a filing
/// quarter of the row's source, and the row's period ends no later than that
/// quarter does — a report is never filed before its own date. Which quarter a
/// row was filed in is not a column (it is the filing's, in `attrs_json`), so
/// the writer is the one that places it; this is the bound a placement must
/// respect.
fn check_relation_quarter(partition: &str, row: &RelationRow<'_>) -> Result<(), DomainError> {
    let quarter = partition
        .strip_prefix(&format!("source={}/period=", row.source_id))
        .and_then(crate::lake::RelationsPeriod::parse);
    let Some(crate::lake::RelationsPeriod::Quarter { year, quarter }) = quarter else {
        return Err(invalid(
            "period",
            format!(
                "a {} row belongs in a filing-quarter partition source={}/period=YYYYqN, \
                 not {partition:?}",
                row.source_id, row.source_id
            ),
        ));
    };
    let end = relation_period_end(row.period)?;
    if end > (year, u32::from(quarter) * 3, 31) {
        return Err(invalid(
            "period",
            format!(
                "{} is reported for {}, after the end of the filing quarter {year}q{quarter} \
                 the commit addresses ({partition:?})",
                row.source_id, row.period
            ),
        ));
    }
    Ok(())
}

// ── segments ───────────────────────────────────────────────────────────────

/// Validates one `segments.v1` row ([`SEGMENTS_DATASET`]).
///
/// The canonical rules (availability triple, append-only lineage, exact
/// numbers, digest of the projection) plus the dataset's own: the scope and
/// basis are closed codes, the fiscal period is ordered, an amount carries its
/// currency and a currency its amount, and a row states an amount or a share —
/// a member with neither is a name, not a figure. The share's range is not
/// checked: a filing may print an elimination row's negative share or a
/// rounding total above 100, and the row records what it printed.
pub fn validate_segment_row(row: &SegmentRow<'_>) -> Result<(), DomainError> {
    require_text("segment_row_id", row.segment_row_id)?;
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!(
                "{:?} is not [a-z0-9]+(_[a-z0-9]+)* — it is the partition's source= segment",
                row.source_id
            ),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    require_instrument_id("instrument_id", row.instrument_id)?;
    require_text("filing_id", row.filing_id)?;
    require_text("form", row.form)?;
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
    require_date("fiscal_start", row.fiscal_start)?;
    require_date("fiscal_end", row.fiscal_end)?;
    if row.fiscal_start > row.fiscal_end {
        return Err(invalid(
            "fiscal_start",
            format!(
                "fiscal_start {} is after fiscal_end {}",
                date_label(row.fiscal_start),
                date_label(row.fiscal_end)
            ),
        ));
    }
    SegmentScope::from_code(row.scope).map_err(|_| {
        invalid(
            "scope",
            format!(
                "unknown segment scope {:?} (one of {})",
                row.scope,
                codes(&SegmentScope::ALL.map(SegmentScope::code))
            ),
        )
    })?;
    SegmentBasis::from_code(row.basis).map_err(|_| {
        invalid(
            "basis",
            format!(
                "unknown segment basis {:?} (one of {})",
                row.basis,
                codes(&SegmentBasis::ALL.map(SegmentBasis::code))
            ),
        )
    })?;
    require_text("axis", row.axis)?;
    require_text("member_raw", row.member_raw)?;
    require_text("segment_name", row.segment_name)?;
    require_text("metric_id", row.metric_id)?;

    validate_scaled_value("value_raw", "value_scale", row.value_raw, row.value_scale)?;
    match (row.value_raw, row.currency) {
        (Some(_), None) => {
            return Err(invalid(
                "currency",
                "an amount without a currency is not an amount — state the currency the filing \
                 prints",
            ));
        }
        (None, Some(_)) => {
            return Err(invalid(
                "currency",
                "a currency without an amount states nothing — a share-only row has no currency",
            ));
        }
        (Some(_), Some(currency)) => require_currency("currency", currency)?,
        (None, None) => {}
    }
    validate_scaled_value("share_raw", "share_scale", row.share_raw, row.share_scale)?;
    if row.value_raw.is_none() && row.share_raw.is_none() {
        return Err(invalid(
            "value_raw",
            "neither an amount nor a share — a member the filing gives no figure for is not a \
             row of this dataset",
        ));
    }

    require_text("attrs_json", row.attrs_json)?;
    require_quality("quality", row.quality)?;
    let digest = Sha256::digest(row.attrs_json.as_bytes());
    if row.attrs_sha256 != digest.as_slice() {
        return Err(invalid(
            "attrs_sha256",
            format!(
                "does not hash attrs_json: recorded {}, computed {}",
                hex::encode(row.attrs_sha256),
                hex::encode(digest)
            ),
        ));
    }

    // The filer's market dates a date-only availability (a DART receipt date
    // is a Seoul date).
    validate_availability(&Availability {
        occurred_at_ns: None,
        occurred_field: "occurred_at_ns",
        available_at_ns: row.available_at_ns,
        available_date: row.available_date,
        availability_policy: row.availability_policy,
        ingested_at_ns: row.ingested_at_ns,
        market: Some(market_id_of(row.instrument_id)?),
    })?;
    validate_revision(row.segment_row_id, row.revision, row.supersedes)
}

/// The `value_id` of a `daily_values` row: source, market, ticker, session,
/// metric and revision — the same fields always make the same id, so a
/// re-observation is the same row and a restatement a new one.
pub fn daily_value_id(
    source_id: &str,
    market: &str,
    instrument_id: &str,
    session_iso: &str,
    metric_id: &str,
    revision: u32,
) -> String {
    format!("{source_id}:{market}:{instrument_id}:{session_iso}:{metric_id}:{revision}")
}

/// A raw ticker as `bars` keys it: ASCII letters, digits, `.` and `-` only — a
/// provider's own spelling (KIS's `BRK/B`) is never stored.
fn require_ticker(field: &str, value: &str) -> Result<(), DomainError> {
    require_text(field, value)?;
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    {
        return Err(invalid(
            field,
            format!("{value:?} is not a ticker (ASCII letters, digits, '.', '-')"),
        ));
    }
    Ok(())
}

/// Validates one `daily_values.v1` row ([`DAILY_VALUES_DATASET`]).
pub fn validate_daily_value_row(row: &DailyValueRow<'_>) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    require_ticker("instrument_id", row.instrument_id)?;
    if row.id_scheme != ID_SCHEME_TICKER {
        return Err(invalid(
            "id_scheme",
            format!(
                "{:?} — a daily_values row is keyed by the ticker ({ID_SCHEME_TICKER})",
                row.id_scheme
            ),
        ));
    }
    if let Some(id) = row.permanent_id {
        require_instrument_id("permanent_id", id)?;
        if market_id_of(id)? != market {
            return Err(invalid(
                "permanent_id",
                format!("{id:?} is not an id of market {}", row.market),
            ));
        }
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    if !DAILY_VALUE_METRICS.contains(&row.metric_id) {
        return Err(invalid(
            "metric_id",
            format!(
                "unknown metric {:?} (one of {})",
                row.metric_id,
                codes(&DAILY_VALUE_METRICS)
            ),
        ));
    }
    require_text("source_metric_id", row.source_metric_id)?;
    if row.value_raw < 0 {
        return Err(invalid("value_raw", "a traded value is never negative"));
    }
    require_scale("value_scale", row.value_scale)?;
    let money = match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    };
    if row.currency != money {
        return Err(invalid(
            "currency",
            format!("{:?} — a {} value is in {money}", row.currency, row.market),
        ));
    }
    if !DAILY_VALUE_BASES.contains(&row.basis) {
        return Err(invalid(
            "basis",
            format!(
                "unknown basis {:?} (one of {})",
                row.basis,
                codes(&DAILY_VALUE_BASES)
            ),
        ));
    }
    let basis = daily_value_basis(market);
    if row.basis != basis {
        return Err(invalid(
            "basis",
            format!(
                "{:?} — a {} value is stated on {basis}",
                row.basis, row.market
            ),
        ));
    }
    if let Some(volume) = row.volume {
        if volume < 0 {
            return Err(invalid("volume", "a share count is never negative"));
        }
        if volume == 0 && row.value_raw != 0 {
            return Err(invalid(
                "value_raw",
                "a session without a share traded has no traded value",
            ));
        }
    }
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    if local_day_of_instant(market, row.occurred_at_ns) != i64::from(row.session_date) {
        return Err(invalid(
            "occurred_at_ns",
            format!("is not on the session {session_iso} (market-local)"),
        ));
    }
    if row.available_at_ns < row.occurred_at_ns {
        return Err(invalid(
            "available_at_ns",
            "received before the session completed",
        ));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was received"));
    }
    require_quality("quality", row.quality)?;
    validate_revision(row.value_id, row.revision, row.supersedes)?;
    let expected = daily_value_id(
        row.source_id,
        row.market,
        row.instrument_id,
        &session_iso,
        row.metric_id,
        row.revision,
    );
    if row.value_id != expected {
        return Err(invalid(
            "value_id",
            format!(
                "{:?} — the row's own fields make {expected:?}",
                row.value_id
            ),
        ));
    }
    Ok(())
}

/// The `row_id` of a `regular_session_values` row: producer, market, ticker, session and
/// revision — a re-derivation is the same row, a restatement a new one.
pub fn regular_session_value_id(
    source_id: &str,
    market: &str,
    instrument_id: &str,
    session_iso: &str,
    revision: u32,
) -> String {
    format!("{source_id}:{market}:{instrument_id}:{session_iso}:{revision}")
}

/// Validates one `regular_session_values.v1` row ([`REGULAR_SESSION_VALUES_DATASET`]).
pub fn validate_regular_session_value_row(
    row: &RegularSessionValueRow<'_>,
) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    if market != MarketId::Kr {
        return Err(invalid(
            "market",
            format!(
                "{:?} — the regular-session day is a KR rule (the KRX after-market)",
                row.market
            ),
        ));
    }
    require_ticker("instrument_id", row.instrument_id)?;
    if row.id_scheme != ID_SCHEME_TICKER {
        return Err(invalid(
            "id_scheme",
            format!(
                "{:?} — a regular_session_values row is keyed by the ticker ({ID_SCHEME_TICKER})",
                row.id_scheme
            ),
        ));
    }
    if let Some(id) = row.permanent_id {
        require_instrument_id("permanent_id", id)?;
        if market_id_of(id)? != market {
            return Err(invalid(
                "permanent_id",
                format!("{id:?} is not an id of market {}", row.market),
            ));
        }
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    if row.regular_volume < 0 {
        return Err(invalid("regular_volume", "a share count is never negative"));
    }
    if row.daily_volume.is_some_and(|volume| volume < 0) {
        return Err(invalid("daily_volume", "a share count is never negative"));
    }
    if row.parts_gap.is_some() && row.daily_volume.is_none() {
        return Err(invalid(
            "parts_gap",
            "a gap is measured against a daily volume the row states",
        ));
    }
    if let Some(value) = row.regular_value {
        if value < 0 {
            return Err(invalid("regular_value", "a traded value is never negative"));
        }
        if row.regular_volume == 0 && value != 0 {
            return Err(invalid(
                "regular_value",
                "a session without a share traded has no traded value",
            ));
        }
    }
    require_scale("value_scale", row.value_scale)?;
    if row.currency != "KRW" {
        return Err(invalid(
            "currency",
            format!("{:?} — a KR value is in KRW", row.currency),
        ));
    }
    for (field, count) in [
        ("regular_minutes", row.regular_minutes),
        ("extended_minutes", row.extended_minutes),
    ] {
        if count.is_some_and(|count| count < 0) {
            return Err(invalid(field, "a minute count is never negative"));
        }
    }
    if !REGULAR_SESSION_DERIVATIONS.contains(&row.derivation) {
        return Err(invalid(
            "derivation",
            format!(
                "unknown derivation {:?} (one of {})",
                row.derivation,
                codes(&REGULAR_SESSION_DERIVATIONS)
            ),
        ));
    }
    let before = session_iso.as_str() < KRX_AFTER_MARKET_FIRST_SESSION;
    match row.derivation {
        "PRE_AFTER_MARKET" => {
            if !before {
                return Err(invalid(
                    "derivation",
                    format!(
                        "PRE_AFTER_MARKET on {session_iso} — the daily bar counts the after-market \
                         from {KRX_AFTER_MARKET_FIRST_SESSION}"
                    ),
                ));
            }
            let Some(daily) = row.daily_volume else {
                return Err(invalid(
                    "daily_volume",
                    "a PRE_AFTER_MARKET day states the daily bar it is",
                ));
            };
            if row.regular_volume != daily {
                return Err(invalid(
                    "regular_volume",
                    "a PRE_AFTER_MARKET day is the daily bar's own volume",
                ));
            }
            if row.parts_gap.is_some() {
                return Err(invalid(
                    "parts_gap",
                    "a PRE_AFTER_MARKET day is not made from minutes",
                ));
            }
        }
        derivation => {
            if before {
                return Err(invalid(
                    "derivation",
                    format!(
                        "{derivation} on {session_iso} — before {KRX_AFTER_MARKET_FIRST_SESSION} \
                         the daily bar is the day (PRE_AFTER_MARKET)"
                    ),
                ));
            }
            if derivation == "REGULAR_MINUTES" {
                if row.regular_minutes.is_none() {
                    return Err(invalid(
                        "regular_minutes",
                        "a REGULAR_MINUTES day states the minutes it summed",
                    ));
                }
            } else {
                if row.extended_minutes.is_none() {
                    return Err(invalid(
                        "extended_minutes",
                        "a DAILY_LESS_AFTER day states the after-close minutes it subtracted",
                    ));
                }
                let Some(daily) = row.daily_volume else {
                    return Err(invalid(
                        "daily_volume",
                        "a DAILY_LESS_AFTER day states the daily bar it was made from",
                    ));
                };
                if row.regular_volume > daily {
                    return Err(invalid(
                        "regular_volume",
                        "the daily volume less the after-close minutes is not over the daily",
                    ));
                }
                if row.parts_gap.is_some() || row.regular_minutes.is_some() {
                    return Err(invalid(
                        "parts_gap",
                        "a DAILY_LESS_AFTER day has no regular minute",
                    ));
                }
            }
        }
    }
    require_text("rule", row.rule)?;
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    if local_day_of_instant(market, row.occurred_at_ns) != i64::from(row.session_date) {
        return Err(invalid(
            "occurred_at_ns",
            format!("is not on the session {session_iso} (market-local)"),
        ));
    }
    if row.available_at_ns < row.occurred_at_ns {
        return Err(invalid(
            "available_at_ns",
            "made before the session completed",
        ));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was made"));
    }
    require_quality("quality", row.quality)?;
    validate_revision(row.row_id, row.revision, row.supersedes)?;
    let expected = regular_session_value_id(
        row.source_id,
        row.market,
        row.instrument_id,
        &session_iso,
        row.revision,
    );
    if row.row_id != expected {
        return Err(invalid(
            "row_id",
            format!("{:?} — the row's own fields make {expected:?}", row.row_id),
        ));
    }
    Ok(())
}

/// The `flow_id` of an `investor_flows` row: source, market, ticker, session and
/// revision — a re-observation is the same row, a restatement a new one.
pub fn investor_flow_id(
    source_id: &str,
    market: &str,
    instrument_id: &str,
    session_iso: &str,
    revision: u32,
) -> String {
    format!("{source_id}:{market}:{instrument_id}:{session_iso}:{revision}")
}

/// KRW per one unit of `source_value_unit`.
fn flow_unit_krw(unit: &str) -> Option<i64> {
    match unit {
        "KRW" => Some(1),
        "KRW_MILLION" => Some(1_000_000),
        _ => None,
    }
}

/// Validates one `investor_flows.v1` row ([`INVESTOR_FLOWS_DATASET`]).
pub fn validate_investor_flow_row(row: &InvestorFlowRow<'_>) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    if market != MarketId::Kr {
        return Err(invalid(
            "market",
            "investor_flows states KR sessions only (no US source states trading by investor type)",
        ));
    }
    require_ticker("instrument_id", row.instrument_id)?;
    if row.id_scheme != ID_SCHEME_TICKER {
        return Err(invalid(
            "id_scheme",
            format!(
                "{:?} — an investor_flows row is keyed by the ticker ({ID_SCHEME_TICKER})",
                row.id_scheme
            ),
        ));
    }
    if let Some(id) = row.permanent_id {
        require_instrument_id("permanent_id", id)?;
        if market_id_of(id)? != market {
            return Err(invalid(
                "permanent_id",
                format!("{id:?} is not an id of market {}", row.market),
            ));
        }
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("source_request", row.source_request)?;
    let unit = flow_unit_krw(row.source_value_unit).ok_or_else(|| {
        invalid(
            "source_value_unit",
            format!(
                "unknown unit {:?} (one of {})",
                row.source_value_unit,
                codes(&INVESTOR_FLOW_VALUE_UNITS)
            ),
        )
    })?;
    if !INVESTOR_FLOW_ACQUISITIONS.contains(&row.acquisition) {
        return Err(invalid(
            "acquisition",
            format!(
                "unknown acquisition {:?} (one of {})",
                row.acquisition,
                codes(&INVESTOR_FLOW_ACQUISITIONS)
            ),
        ));
    }
    require_text("source_revision", row.source_revision)?;
    for (name, group) in INVESTOR_FLOW_GROUPS.iter().zip(&row.groups) {
        let field = |f: &str| format!("{name}_{f}");
        for (f, v) in [("buy_qty", group.buy_qty), ("sell_qty", group.sell_qty)] {
            if v.is_some_and(|v| v < 0) {
                return Err(invalid(&field(f), "a share count is never negative"));
            }
        }
        for (f, v) in [
            ("buy_value", group.buy_value),
            ("sell_value", group.sell_value),
            ("net_value", group.net_value),
        ] {
            let Some(v) = v else { continue };
            if f != "net_value" && v < 0 {
                return Err(invalid(
                    &field(f),
                    "an amount bought or sold is never negative",
                ));
            }
            if v % unit != 0 {
                return Err(invalid(
                    &field(f),
                    format!("{v} KRW is not a whole {}", row.source_value_unit),
                ));
            }
        }
        if let (Some(buy), Some(sell), Some(net)) =
            (group.buy_value, group.sell_value, group.net_value)
        {
            // The source rounds each amount by itself: one unit apart at most.
            if (net - (buy - sell)).abs() > unit {
                return Err(invalid(
                    &field("net_value"),
                    format!(
                        "{net} is more than one {} away from bought − sold ({})",
                        row.source_value_unit,
                        buy - sell
                    ),
                ));
            }
        }
    }
    if local_day_of_instant(market, row.occurred_at_ns) != i64::from(row.session_date) {
        return Err(invalid(
            "occurred_at_ns",
            format!("is not on the session {session_iso} (market-local)"),
        ));
    }
    if row.available_at_ns < row.occurred_at_ns {
        return Err(invalid(
            "available_at_ns",
            "received before the session completed",
        ));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was received"));
    }
    require_quality("quality", row.quality)?;
    validate_revision(row.flow_id, row.revision, row.supersedes)?;
    let expected = investor_flow_id(
        row.source_id,
        row.market,
        row.instrument_id,
        &session_iso,
        row.revision,
    );
    if row.flow_id != expected {
        return Err(invalid(
            "flow_id",
            format!("{:?} — the row's own fields make {expected:?}", row.flow_id),
        ));
    }
    Ok(())
}

// ── batch validation ───────────────────────────────────────────────────────

pub(crate) fn column<'a, T: 'static>(
    batch: &'a RecordBatch,
    name: &str,
) -> Result<&'a T, DomainError> {
    let array = batch
        .column_by_name(name)
        .ok_or_else(|| DomainError::MissingField(name.to_string()))?;
    array
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| invalid(name, "column does not have the contracted Arrow type"))
}

pub(crate) fn text<'a>(
    array: &'a StringArray,
    index: usize,
    name: &str,
) -> Result<&'a str, DomainError> {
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

pub(crate) fn number<T: ArrowPrimitiveType>(
    array: &PrimitiveArray<T>,
    index: usize,
    name: &str,
) -> Result<T::Native, DomainError> {
    if array.is_null(index) {
        return Err(invalid(name, "NULL in a non-nullable column"));
    }
    Ok(array.value(index))
}

pub(crate) fn opt_number<T: ArrowPrimitiveType>(
    array: &PrimitiveArray<T>,
    index: usize,
) -> Option<T::Native> {
    if array.is_null(index) {
        None
    } else {
        Some(array.value(index))
    }
}
/// Column handles of one `fundamentals.v1` batch, resolved once per batch
/// instead of once per row.
struct FundamentalsColumns<'a> {
    fact_id: &'a StringArray,
    instrument_id: &'a StringArray,
    fiscal_start: &'a Date32Array,
    fiscal_end: &'a Date32Array,
    fiscal_kind: &'a StringArray,
    metric_id: &'a StringArray,
    source_metric_id: &'a StringArray,
    value_raw: &'a Int64Array,
    value_scale: &'a UInt8Array,
    unit: &'a StringArray,
    currency: &'a StringArray,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    occurred_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    available_date: &'a Date32Array,
    availability_policy: &'a StringArray,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
    source_filing_id: &'a StringArray,
    source_form: &'a StringArray,
    source_fy: &'a Int32Array,
    source_fp: &'a StringArray,
}

impl<'a> FundamentalsColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(FundamentalsColumns {
            fact_id: column(batch, "fact_id")?,
            instrument_id: column(batch, "instrument_id")?,
            fiscal_start: column(batch, "fiscal_start")?,
            fiscal_end: column(batch, "fiscal_end")?,
            fiscal_kind: column(batch, "fiscal_kind")?,
            metric_id: column(batch, "metric_id")?,
            source_metric_id: column(batch, "source_metric_id")?,
            value_raw: column(batch, "value_raw")?,
            value_scale: column(batch, "value_scale")?,
            unit: column(batch, "unit")?,
            currency: column(batch, "currency")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            occurred_at_ns: column(batch, "occurred_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            available_date: column(batch, "available_date")?,
            availability_policy: column(batch, "availability_policy")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
            source_filing_id: column(batch, "source_filing_id")?,
            source_form: column(batch, "source_form")?,
            source_fy: column(batch, "source_fy")?,
            source_fp: column(batch, "source_fp")?,
        })
    }

    fn row(&self, index: usize) -> Result<FundamentalsRow<'a>, DomainError> {
        Ok(FundamentalsRow {
            fact_id: text(self.fact_id, index, "fact_id")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            fiscal_start: opt_number(self.fiscal_start, index),
            fiscal_end: number(self.fiscal_end, index, "fiscal_end")?,
            fiscal_kind: text(self.fiscal_kind, index, "fiscal_kind")?,
            metric_id: text(self.metric_id, index, "metric_id")?,
            source_metric_id: text(self.source_metric_id, index, "source_metric_id")?,
            value_raw: opt_number(self.value_raw, index),
            value_scale: opt_number(self.value_scale, index),
            unit: text(self.unit, index, "unit")?,
            currency: opt_text(self.currency, index),
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            occurred_at_ns: opt_number(self.occurred_at_ns, index),
            available_at_ns: opt_number(self.available_at_ns, index),
            available_date: opt_number(self.available_date, index),
            availability_policy: text(self.availability_policy, index, "availability_policy")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            quality: text(self.quality, index, "quality")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
            source_filing_id: text(self.source_filing_id, index, "source_filing_id")?,
            source_form: opt_text(self.source_form, index),
            source_fy: opt_number(self.source_fy, index),
            source_fp: opt_text(self.source_fp, index),
        })
    }
}

/// Column handles of one `events.v1` batch.
struct EventColumns<'a> {
    event_id: &'a StringArray,
    instrument_id: &'a StringArray,
    source_id: &'a StringArray,
    source_event_id: &'a StringArray,
    event_kind: &'a StringArray,
    source_event_kind: &'a StringArray,
    occurred_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    available_date: &'a Date32Array,
    availability_policy: &'a StringArray,
    ingested_at_ns: &'a Int64Array,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
    payload_json: &'a StringArray,
    payload_sha256: &'a FixedSizeBinaryArray,
    quality: &'a StringArray,
}

impl<'a> EventColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(EventColumns {
            event_id: column(batch, "event_id")?,
            instrument_id: column(batch, "instrument_id")?,
            source_id: column(batch, "source_id")?,
            source_event_id: column(batch, "source_event_id")?,
            event_kind: column(batch, "event_kind")?,
            source_event_kind: column(batch, "source_event_kind")?,
            occurred_at_ns: column(batch, "occurred_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            available_date: column(batch, "available_date")?,
            availability_policy: column(batch, "availability_policy")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
            payload_json: column(batch, "payload_json")?,
            payload_sha256: column(batch, "payload_sha256")?,
            quality: column(batch, "quality")?,
        })
    }

    fn row(&self, index: usize) -> Result<EventRow<'a>, DomainError> {
        if self.payload_sha256.is_null(index) {
            return Err(invalid("payload_sha256", "NULL in a non-nullable column"));
        }
        Ok(EventRow {
            event_id: text(self.event_id, index, "event_id")?,
            instrument_id: opt_text(self.instrument_id, index),
            source_id: text(self.source_id, index, "source_id")?,
            source_event_id: text(self.source_event_id, index, "source_event_id")?,
            event_kind: text(self.event_kind, index, "event_kind")?,
            source_event_kind: opt_text(self.source_event_kind, index),
            occurred_at_ns: opt_number(self.occurred_at_ns, index),
            available_at_ns: opt_number(self.available_at_ns, index),
            available_date: opt_number(self.available_date, index),
            availability_policy: text(self.availability_policy, index, "availability_policy")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
            payload_json: text(self.payload_json, index, "payload_json")?,
            payload_sha256: self.payload_sha256.value(index),
            quality: text(self.quality, index, "quality")?,
        })
    }
}

/// Column handles of one `corporate_actions.v1` batch.
struct CorporateActionColumns<'a> {
    action_row_id: &'a StringArray,
    action_id: &'a StringArray,
    record_kind: &'a StringArray,
    instrument_id: &'a StringArray,
    action_kind: &'a StringArray,
    ex_date: &'a Date32Array,
    record_date: &'a Date32Array,
    pay_date: &'a Date32Array,
    ratio_num: &'a Int64Array,
    ratio_den: &'a Int64Array,
    cash_amount_raw: &'a Int64Array,
    cash_amount_scale: &'a UInt8Array,
    currency: &'a StringArray,
    announced_at_ns: &'a Int64Array,
    effective_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    available_date: &'a Date32Array,
    availability_policy: &'a StringArray,
    ingested_at_ns: &'a Int64Array,
    factor_price_num: &'a Int64Array,
    factor_price_den: &'a Int64Array,
    factor_qty_num: &'a Int64Array,
    factor_qty_den: &'a Int64Array,
    factor_policy_version: &'a StringArray,
    derived_from_action_id: &'a StringArray,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
    quality: &'a StringArray,
}

impl<'a> CorporateActionColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(CorporateActionColumns {
            action_row_id: column(batch, "action_row_id")?,
            action_id: column(batch, "action_id")?,
            record_kind: column(batch, "record_kind")?,
            instrument_id: column(batch, "instrument_id")?,
            action_kind: column(batch, "action_kind")?,
            ex_date: column(batch, "ex_date")?,
            record_date: column(batch, "record_date")?,
            pay_date: column(batch, "pay_date")?,
            ratio_num: column(batch, "ratio_num")?,
            ratio_den: column(batch, "ratio_den")?,
            cash_amount_raw: column(batch, "cash_amount_raw")?,
            cash_amount_scale: column(batch, "cash_amount_scale")?,
            currency: column(batch, "currency")?,
            announced_at_ns: column(batch, "announced_at_ns")?,
            effective_at_ns: column(batch, "effective_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            available_date: column(batch, "available_date")?,
            availability_policy: column(batch, "availability_policy")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            factor_price_num: column(batch, "factor_price_num")?,
            factor_price_den: column(batch, "factor_price_den")?,
            factor_qty_num: column(batch, "factor_qty_num")?,
            factor_qty_den: column(batch, "factor_qty_den")?,
            factor_policy_version: column(batch, "factor_policy_version")?,
            derived_from_action_id: column(batch, "derived_from_action_id")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
            quality: column(batch, "quality")?,
        })
    }

    fn row(&self, index: usize) -> Result<CorporateActionRow<'a>, DomainError> {
        Ok(CorporateActionRow {
            action_row_id: text(self.action_row_id, index, "action_row_id")?,
            action_id: text(self.action_id, index, "action_id")?,
            record_kind: text(self.record_kind, index, "record_kind")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            action_kind: text(self.action_kind, index, "action_kind")?,
            ex_date: opt_number(self.ex_date, index),
            record_date: opt_number(self.record_date, index),
            pay_date: opt_number(self.pay_date, index),
            ratio_num: opt_number(self.ratio_num, index),
            ratio_den: opt_number(self.ratio_den, index),
            cash_amount_raw: opt_number(self.cash_amount_raw, index),
            cash_amount_scale: opt_number(self.cash_amount_scale, index),
            currency: opt_text(self.currency, index),
            announced_at_ns: opt_number(self.announced_at_ns, index),
            effective_at_ns: opt_number(self.effective_at_ns, index),
            available_at_ns: opt_number(self.available_at_ns, index),
            available_date: opt_number(self.available_date, index),
            availability_policy: text(self.availability_policy, index, "availability_policy")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            factor_price_num: opt_number(self.factor_price_num, index),
            factor_price_den: opt_number(self.factor_price_den, index),
            factor_qty_num: opt_number(self.factor_qty_num, index),
            factor_qty_den: opt_number(self.factor_qty_den, index),
            factor_policy_version: opt_text(self.factor_policy_version, index),
            derived_from_action_id: opt_text(self.derived_from_action_id, index),
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
            quality: text(self.quality, index, "quality")?,
        })
    }
}

/// Column handles of one `relations.v1` batch.
struct RelationColumns<'a> {
    edge_id: &'a StringArray,
    source_id: &'a StringArray,
    source_edge_id: &'a StringArray,
    relation_kind: &'a StringArray,
    source_relation_kind: &'a StringArray,
    src_node: &'a StringArray,
    src_instrument_id: &'a StringArray,
    dst_node: &'a StringArray,
    dst_instrument_id: &'a StringArray,
    period: &'a StringArray,
    weight_raw: &'a Int64Array,
    weight_scale: &'a UInt8Array,
    occurred_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    available_date: &'a Date32Array,
    availability_policy: &'a StringArray,
    ingested_at_ns: &'a Int64Array,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
    attrs_json: &'a StringArray,
    attrs_sha256: &'a FixedSizeBinaryArray,
    quality: &'a StringArray,
}

impl<'a> RelationColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(RelationColumns {
            edge_id: column(batch, "edge_id")?,
            source_id: column(batch, "source_id")?,
            source_edge_id: column(batch, "source_edge_id")?,
            relation_kind: column(batch, "relation_kind")?,
            source_relation_kind: column(batch, "source_relation_kind")?,
            src_node: column(batch, "src_node")?,
            src_instrument_id: column(batch, "src_instrument_id")?,
            dst_node: column(batch, "dst_node")?,
            dst_instrument_id: column(batch, "dst_instrument_id")?,
            period: column(batch, "period")?,
            weight_raw: column(batch, "weight_raw")?,
            weight_scale: column(batch, "weight_scale")?,
            occurred_at_ns: column(batch, "occurred_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            available_date: column(batch, "available_date")?,
            availability_policy: column(batch, "availability_policy")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
            attrs_json: column(batch, "attrs_json")?,
            attrs_sha256: column(batch, "attrs_sha256")?,
            quality: column(batch, "quality")?,
        })
    }

    fn row(&self, index: usize) -> Result<RelationRow<'a>, DomainError> {
        if self.attrs_sha256.is_null(index) {
            return Err(invalid("attrs_sha256", "NULL in a non-nullable column"));
        }
        Ok(RelationRow {
            edge_id: text(self.edge_id, index, "edge_id")?,
            source_id: text(self.source_id, index, "source_id")?,
            source_edge_id: text(self.source_edge_id, index, "source_edge_id")?,
            relation_kind: text(self.relation_kind, index, "relation_kind")?,
            source_relation_kind: opt_text(self.source_relation_kind, index),
            src_node: text(self.src_node, index, "src_node")?,
            src_instrument_id: opt_text(self.src_instrument_id, index),
            dst_node: text(self.dst_node, index, "dst_node")?,
            dst_instrument_id: opt_text(self.dst_instrument_id, index),
            period: text(self.period, index, "period")?,
            weight_raw: opt_number(self.weight_raw, index),
            weight_scale: opt_number(self.weight_scale, index),
            occurred_at_ns: opt_number(self.occurred_at_ns, index),
            available_at_ns: opt_number(self.available_at_ns, index),
            available_date: opt_number(self.available_date, index),
            availability_policy: text(self.availability_policy, index, "availability_policy")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
            attrs_json: text(self.attrs_json, index, "attrs_json")?,
            attrs_sha256: self.attrs_sha256.value(index),
            quality: text(self.quality, index, "quality")?,
        })
    }
}

/// Column handles of one `segments.v1` batch.
struct SegmentColumns<'a> {
    segment_row_id: &'a StringArray,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    instrument_id: &'a StringArray,
    filing_id: &'a StringArray,
    form: &'a StringArray,
    fiscal_kind: &'a StringArray,
    fiscal_start: &'a Date32Array,
    fiscal_end: &'a Date32Array,
    scope: &'a StringArray,
    basis: &'a StringArray,
    axis: &'a StringArray,
    member_raw: &'a StringArray,
    segment_name: &'a StringArray,
    metric_id: &'a StringArray,
    value_raw: &'a Int64Array,
    value_scale: &'a UInt8Array,
    currency: &'a StringArray,
    share_raw: &'a Int64Array,
    share_scale: &'a UInt8Array,
    available_at_ns: &'a Int64Array,
    available_date: &'a Date32Array,
    availability_policy: &'a StringArray,
    ingested_at_ns: &'a Int64Array,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
    attrs_json: &'a StringArray,
    attrs_sha256: &'a FixedSizeBinaryArray,
    quality: &'a StringArray,
}

impl<'a> SegmentColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(SegmentColumns {
            segment_row_id: column(batch, "segment_row_id")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            instrument_id: column(batch, "instrument_id")?,
            filing_id: column(batch, "filing_id")?,
            form: column(batch, "form")?,
            fiscal_kind: column(batch, "fiscal_kind")?,
            fiscal_start: column(batch, "fiscal_start")?,
            fiscal_end: column(batch, "fiscal_end")?,
            scope: column(batch, "scope")?,
            basis: column(batch, "basis")?,
            axis: column(batch, "axis")?,
            member_raw: column(batch, "member_raw")?,
            segment_name: column(batch, "segment_name")?,
            metric_id: column(batch, "metric_id")?,
            value_raw: column(batch, "value_raw")?,
            value_scale: column(batch, "value_scale")?,
            currency: column(batch, "currency")?,
            share_raw: column(batch, "share_raw")?,
            share_scale: column(batch, "share_scale")?,
            available_at_ns: column(batch, "available_at_ns")?,
            available_date: column(batch, "available_date")?,
            availability_policy: column(batch, "availability_policy")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
            attrs_json: column(batch, "attrs_json")?,
            attrs_sha256: column(batch, "attrs_sha256")?,
            quality: column(batch, "quality")?,
        })
    }

    fn row(&self, index: usize) -> Result<SegmentRow<'a>, DomainError> {
        if self.attrs_sha256.is_null(index) {
            return Err(invalid("attrs_sha256", "NULL in a non-nullable column"));
        }
        Ok(SegmentRow {
            segment_row_id: text(self.segment_row_id, index, "segment_row_id")?,
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            filing_id: text(self.filing_id, index, "filing_id")?,
            form: text(self.form, index, "form")?,
            fiscal_kind: text(self.fiscal_kind, index, "fiscal_kind")?,
            fiscal_start: number(self.fiscal_start, index, "fiscal_start")?,
            fiscal_end: number(self.fiscal_end, index, "fiscal_end")?,
            scope: text(self.scope, index, "scope")?,
            basis: text(self.basis, index, "basis")?,
            axis: text(self.axis, index, "axis")?,
            member_raw: text(self.member_raw, index, "member_raw")?,
            segment_name: text(self.segment_name, index, "segment_name")?,
            metric_id: text(self.metric_id, index, "metric_id")?,
            value_raw: opt_number(self.value_raw, index),
            value_scale: opt_number(self.value_scale, index),
            currency: opt_text(self.currency, index),
            share_raw: opt_number(self.share_raw, index),
            share_scale: opt_number(self.share_scale, index),
            available_at_ns: opt_number(self.available_at_ns, index),
            available_date: opt_number(self.available_date, index),
            availability_policy: text(self.availability_policy, index, "availability_policy")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
            attrs_json: text(self.attrs_json, index, "attrs_json")?,
            attrs_sha256: self.attrs_sha256.value(index),
            quality: text(self.quality, index, "quality")?,
        })
    }
}

struct DailyValueColumns<'a> {
    value_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    id_scheme: &'a StringArray,
    permanent_id: &'a StringArray,
    session_date: &'a Date32Array,
    metric_id: &'a StringArray,
    source_metric_id: &'a StringArray,
    value_raw: &'a Int64Array,
    value_scale: &'a UInt8Array,
    currency: &'a StringArray,
    basis: &'a StringArray,
    volume: &'a Int64Array,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    occurred_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> DailyValueColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(DailyValueColumns {
            value_id: column(batch, "value_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            id_scheme: column(batch, "id_scheme")?,
            permanent_id: column(batch, "permanent_id")?,
            session_date: column(batch, "session_date")?,
            metric_id: column(batch, "metric_id")?,
            source_metric_id: column(batch, "source_metric_id")?,
            value_raw: column(batch, "value_raw")?,
            value_scale: column(batch, "value_scale")?,
            currency: column(batch, "currency")?,
            basis: column(batch, "basis")?,
            volume: column(batch, "volume")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            occurred_at_ns: column(batch, "occurred_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    fn row(&self, index: usize) -> Result<DailyValueRow<'a>, DomainError> {
        Ok(DailyValueRow {
            value_id: text(self.value_id, index, "value_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            id_scheme: text(self.id_scheme, index, "id_scheme")?,
            permanent_id: opt_text(self.permanent_id, index),
            session_date: number(self.session_date, index, "session_date")?,
            metric_id: text(self.metric_id, index, "metric_id")?,
            source_metric_id: text(self.source_metric_id, index, "source_metric_id")?,
            value_raw: number(self.value_raw, index, "value_raw")?,
            value_scale: number(self.value_scale, index, "value_scale")?,
            currency: text(self.currency, index, "currency")?,
            basis: text(self.basis, index, "basis")?,
            volume: opt_number(self.volume, index),
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            occurred_at_ns: number(self.occurred_at_ns, index, "occurred_at_ns")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            quality: text(self.quality, index, "quality")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
        })
    }
}

struct RegularSessionValueColumns<'a> {
    row_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    id_scheme: &'a StringArray,
    permanent_id: &'a StringArray,
    session_date: &'a Date32Array,
    regular_volume: &'a Int64Array,
    regular_value: &'a Int64Array,
    value_scale: &'a UInt8Array,
    currency: &'a StringArray,
    derivation: &'a StringArray,
    daily_volume: &'a Int64Array,
    parts_gap: &'a Int64Array,
    regular_minutes: &'a Int64Array,
    extended_minutes: &'a Int64Array,
    rule: &'a StringArray,
    source_id: &'a StringArray,
    source_revision: &'a StringArray,
    occurred_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> RegularSessionValueColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(RegularSessionValueColumns {
            row_id: column(batch, "row_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            id_scheme: column(batch, "id_scheme")?,
            permanent_id: column(batch, "permanent_id")?,
            session_date: column(batch, "session_date")?,
            regular_volume: column(batch, "regular_volume")?,
            regular_value: column(batch, "regular_value")?,
            value_scale: column(batch, "value_scale")?,
            currency: column(batch, "currency")?,
            derivation: column(batch, "derivation")?,
            daily_volume: column(batch, "daily_volume")?,
            parts_gap: column(batch, "parts_gap")?,
            regular_minutes: column(batch, "regular_minutes")?,
            extended_minutes: column(batch, "extended_minutes")?,
            rule: column(batch, "rule")?,
            source_id: column(batch, "source_id")?,
            source_revision: column(batch, "source_revision")?,
            occurred_at_ns: column(batch, "occurred_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    fn row(&self, index: usize) -> Result<RegularSessionValueRow<'a>, DomainError> {
        Ok(RegularSessionValueRow {
            row_id: text(self.row_id, index, "row_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            id_scheme: text(self.id_scheme, index, "id_scheme")?,
            permanent_id: opt_text(self.permanent_id, index),
            session_date: number(self.session_date, index, "session_date")?,
            regular_volume: number(self.regular_volume, index, "regular_volume")?,
            regular_value: opt_number(self.regular_value, index),
            value_scale: number(self.value_scale, index, "value_scale")?,
            currency: text(self.currency, index, "currency")?,
            derivation: text(self.derivation, index, "derivation")?,
            daily_volume: opt_number(self.daily_volume, index),
            parts_gap: opt_number(self.parts_gap, index),
            regular_minutes: opt_number(self.regular_minutes, index),
            extended_minutes: opt_number(self.extended_minutes, index),
            rule: text(self.rule, index, "rule")?,
            source_id: text(self.source_id, index, "source_id")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            occurred_at_ns: number(self.occurred_at_ns, index, "occurred_at_ns")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            quality: text(self.quality, index, "quality")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
        })
    }
}

struct InvestorFlowColumns<'a> {
    flow_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    id_scheme: &'a StringArray,
    permanent_id: &'a StringArray,
    session_date: &'a Date32Array,
    source_id: &'a StringArray,
    source_request: &'a StringArray,
    source_value_unit: &'a StringArray,
    acquisition: &'a StringArray,
    source_revision: &'a StringArray,
    /// Per group, the [`INVESTOR_FLOW_FIELDS`] columns.
    groups: Vec<[&'a Int64Array; 5]>,
    occurred_at_ns: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> InvestorFlowColumns<'a> {
    fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        let mut groups = Vec::with_capacity(INVESTOR_FLOW_GROUPS.len());
        for group in INVESTOR_FLOW_GROUPS {
            let col = |f: &str| column::<Int64Array>(batch, &format!("{group}_{f}"));
            groups.push([
                col(INVESTOR_FLOW_FIELDS[0])?,
                col(INVESTOR_FLOW_FIELDS[1])?,
                col(INVESTOR_FLOW_FIELDS[2])?,
                col(INVESTOR_FLOW_FIELDS[3])?,
                col(INVESTOR_FLOW_FIELDS[4])?,
            ]);
        }
        Ok(InvestorFlowColumns {
            flow_id: column(batch, "flow_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            id_scheme: column(batch, "id_scheme")?,
            permanent_id: column(batch, "permanent_id")?,
            session_date: column(batch, "session_date")?,
            source_id: column(batch, "source_id")?,
            source_request: column(batch, "source_request")?,
            source_value_unit: column(batch, "source_value_unit")?,
            acquisition: column(batch, "acquisition")?,
            source_revision: column(batch, "source_revision")?,
            groups,
            occurred_at_ns: column(batch, "occurred_at_ns")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    fn row(&self, index: usize) -> Result<InvestorFlowRow<'a>, DomainError> {
        let mut groups = [FlowGroup::default(); 15];
        for (slot, cols) in groups.iter_mut().zip(&self.groups) {
            *slot = FlowGroup {
                buy_qty: opt_number(cols[0], index),
                sell_qty: opt_number(cols[1], index),
                buy_value: opt_number(cols[2], index),
                sell_value: opt_number(cols[3], index),
                net_value: opt_number(cols[4], index),
            };
        }
        Ok(InvestorFlowRow {
            flow_id: text(self.flow_id, index, "flow_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            id_scheme: text(self.id_scheme, index, "id_scheme")?,
            permanent_id: opt_text(self.permanent_id, index),
            session_date: number(self.session_date, index, "session_date")?,
            source_id: text(self.source_id, index, "source_id")?,
            source_request: text(self.source_request, index, "source_request")?,
            source_value_unit: text(self.source_value_unit, index, "source_value_unit")?,
            acquisition: text(self.acquisition, index, "acquisition")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            groups,
            occurred_at_ns: number(self.occurred_at_ns, index, "occurred_at_ns")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            quality: text(self.quality, index, "quality")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
        })
    }
}

// ── cross-row rules ────────────────────────────────────────────────────────

/// Length-framed join, so that two different field lists can never produce the
/// same key (`("ab","c")` and `("a","bc")` are different strings here).
fn logical_key(parts: &[&str]) -> String {
    let mut key = String::new();
    for part in parts {
        key.push_str(&part.len().to_string());
        key.push(':');
        key.push_str(part);
        key.push('|');
    }
    key
}

/// The logical fact a `fundamentals` row states, independent of its revision
/// (GPT-PROPOSAL-0004 §1 *"Suggested logical identity before revision"*, minus
/// `source_filing_id`: a restatement arrives under a **new** filing id, so
/// including it would make every correction a different logical fact).
fn fundamentals_logical_key(row: &FundamentalsRow<'_>) -> String {
    let fiscal_start = row.fiscal_start.map_or(String::new(), |d| d.to_string());
    logical_key(&[
        row.instrument_id,
        row.source_id,
        row.metric_id,
        &fiscal_start,
        &row.fiscal_end.to_string(),
        row.fiscal_kind,
        row.unit,
    ])
}

/// IN-0053 event identity, without the revision.
fn event_logical_key(row: &EventRow<'_>) -> String {
    logical_key(&[row.source_id, row.source_event_id, row.event_kind])
}

/// One layer of one corporate action.
fn corporate_action_logical_key(row: &CorporateActionRow<'_>) -> String {
    logical_key(&[row.action_id, row.record_kind])
}

/// One edge as its source identifies it, without the revision: a source that
/// re-states the edge (a new score, a newly resolved node) appends a revision
/// of the same logical edge.
fn relation_logical_key(row: &RelationRow<'_>) -> String {
    logical_key(&[row.source_id, row.source_edge_id, row.relation_kind])
}

/// One member's metric of one company's fiscal period and statement scope as
/// one source states it, without the revision. `filing_id` is not part of it:
/// an amended report arrives under a new filing id and restates the same
/// figure, so including it would make every correction a different fact.
fn segment_logical_key(row: &SegmentRow<'_>) -> String {
    logical_key(&[
        row.source_id,
        row.instrument_id,
        &row.fiscal_start.to_string(),
        &row.fiscal_end.to_string(),
        row.scope,
        row.axis,
        row.member_raw,
        row.metric_id,
    ])
}

/// One source's value of one metric of one ticker's session, without the
/// revision.
fn daily_value_logical_key(row: &DailyValueRow<'_>) -> String {
    logical_key(&[
        row.source_id,
        row.market,
        row.instrument_id,
        &row.session_date.to_string(),
        row.metric_id,
    ])
}

/// One producer's regular-session day of one ticker, without the revision.
fn regular_session_value_logical_key(row: &RegularSessionValueRow<'_>) -> String {
    logical_key(&[
        row.source_id,
        row.market,
        row.instrument_id,
        &row.session_date.to_string(),
    ])
}

/// One source's statement of one ticker's session by investor type, without
/// the revision.
fn investor_flow_logical_key(row: &InvestorFlowRow<'_>) -> String {
    logical_key(&[
        row.source_id,
        row.market,
        row.instrument_id,
        &row.session_date.to_string(),
    ])
}

/// Append-only lineage across the rows of one commit request.
///
/// `supersedes` names a **row id**, and the row it names may well live in an
/// already-committed generation; this build can only check the part that is in
/// front of it. Within the request the rule is exact: the target must state the
/// same logical fact and be exactly one revision older. A `supersedes` pointing
/// outside the request is not verified here — that needs the committed ledger
/// read back, which the lake commit does before it publishes a generation
/// (`stock_lake::commit`, with [`external_supersedes`] and
/// [`check_external_supersedes`]): an orphan correction is refused there.
struct Lineage<'a> {
    /// Row id → (logical key, revision, row position).
    by_id: HashMap<&'a str, (String, u32, usize)>,
    /// (logical key, revision) → row position. One logical fact has one row per
    /// revision; two rows claiming the same one disagree about a fact.
    by_logical: HashMap<(String, u32), usize>,
    /// (row position, own id, target id, own logical key, own revision).
    references: Vec<(usize, String, u32, &'a str)>,
}

impl<'a> Lineage<'a> {
    fn new() -> Lineage<'a> {
        Lineage {
            by_id: HashMap::new(),
            by_logical: HashMap::new(),
            references: Vec::new(),
        }
    }

    /// Records one row. `unique_logical` is false for datasets whose duplicate
    /// rule is stated differently (events: same key, same payload is idempotent).
    fn observe(
        &mut self,
        index: usize,
        id: &'a str,
        logical: String,
        revision: u32,
        supersedes: Option<&'a str>,
        unique_logical: bool,
    ) -> Result<(), DomainError> {
        if unique_logical
            && let Some(first) = self.by_logical.insert((logical.clone(), revision), index)
        {
            return Err(at_row(
                index,
                invalid(
                    "revision",
                    format!(
                        "rows[{first}] already states this logical fact at revision {revision} — \
                         two rows for one fact and revision cannot both be true; a correction is \
                         revision {} with supersedes",
                        revision + 1
                    ),
                ),
            ));
        }
        self.by_id.insert(id, (logical.clone(), revision, index));
        if let Some(target) = supersedes {
            self.references.push((index, logical, revision, target));
        }
        Ok(())
    }

    /// Checks every in-request `supersedes` reference.
    fn resolve(&self, id_column: &str) -> Result<(), DomainError> {
        for (index, logical, revision, target) in &self.references {
            let Some((target_logical, target_revision, target_index)) = self.by_id.get(target)
            else {
                // Outside this request: the lake commit proves it against
                // committed history (`check_external_supersedes`).
                continue;
            };
            if target_logical != logical {
                return Err(at_row(
                    *index,
                    invalid(
                        "supersedes",
                        format!(
                            "rows[{target_index}] ({id_column} {target:?}) states a different \
                             logical fact — a revision may only supersede an earlier revision of \
                             the same one"
                        ),
                    ),
                ));
            }
            if *target_revision + 1 != *revision {
                return Err(at_row(
                    *index,
                    invalid(
                        "supersedes",
                        format!(
                            "revision {revision} supersedes {target:?}, which is revision \
                             {target_revision} — lineage is one step at a time \
                             (expected revision {})",
                            revision.saturating_sub(1)
                        ),
                    ),
                ));
            }
        }
        Ok(())
    }
}

// ── batch validation ───────────────────────────────────────────────────────

/// Validates every row of a `fundamentals.v1` batch.
pub fn validate_fundamentals_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_fundamentals_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `fundamentals.v1` batch of one commit request,
/// plus the two rules that need more than one row: one row per (logical fact,
/// revision), and in-request `supersedes` lineage.
///
/// Row positions in the messages are counted **across the whole request**, in
/// batch order, because that is the sequence the caller handed in.
pub fn validate_fundamentals_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = FundamentalsColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_fundamentals_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.fact_id,
                fundamentals_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("fact_id")
}

/// Validates every row of an `events.v1` batch.
pub fn validate_events_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_events_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `events.v1` batch of one commit request, then
/// the IN-0053 dedup rule and the lineage rule across all of them.
///
/// The dedup key is source-scoped — `(source_id, source_event_id, revision,
/// event_kind)`. Two rows that share it and disagree on `payload_sha256` are a
/// conflict, not a last-write-wins: the second one is refused so the
/// disagreement is resolved upstream (as a new revision, or as `CONFLICTED`
/// evidence) instead of disappearing into the partition. Identical content
/// under the same key is one event delivered twice, whatever its `event_id`
/// or ingest instant say: the lake commit keeps its first receipt and reports
/// the copies it folded ([`event_duplicates`], `stock_lake::commit::collapse_rows`).
///
/// The check spans the **whole request**: one commit writes several batches into
/// one partition, so a per-batch check would let the conflict through by putting
/// the two rows in different batches.
pub fn validate_events_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut seen: HashMap<(String, u32), (&[u8], usize)> = HashMap::new();
    let mut index = 0;
    for batch in batches {
        let columns = EventColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_event_row(&row).map_err(|err| at_row(index, err))?;

            let logical = event_logical_key(&row);
            if let Some((digest, first)) = seen.get(&(logical.clone(), row.revision))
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
            seen.insert((logical.clone(), row.revision), (row.payload_sha256, index));
            lineage.observe(
                index,
                row.event_id,
                logical,
                row.revision,
                row.supersedes,
                false,
            )?;
            index += 1;
        }
    }
    lineage.resolve("event_id")
}

/// Hands every row of a committed `corporate_actions.v1` batch to `visit`, in
/// batch order, after the same per-row validation a commit runs.
///
/// The reader side of the dataset (DAT-13 price-adjustment chain): a consumer
/// gets the borrowed [`CorporateActionRow`] and converts what it needs, so the
/// column handles and the row rules stay in this module. A row that no longer
/// validates (a file written by a build with different rules) is an error,
/// never a silently skipped action.
pub fn visit_corporate_action_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&CorporateActionRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = CorporateActionColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_corporate_action_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of a `corporate_actions.v1` batch.
pub fn validate_corporate_actions_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_corporate_actions_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `corporate_actions.v1` batch of one commit
/// request, plus one row per (action layer, revision) and in-request lineage.
pub fn validate_corporate_actions_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = CorporateActionColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_corporate_action_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.action_row_id,
                corporate_action_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("action_row_id")
}

/// Validates every row of a `relations.v1` batch.
pub fn validate_relations_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_relations_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `relations.v1` batch of one commit request,
/// plus one row per (logical edge, revision) and in-request lineage.
pub fn validate_relations_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = RelationColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_relation_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.edge_id,
                relation_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("edge_id")
}

/// Validates every row of a `segments.v1` batch.
pub fn validate_segments_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_segments_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `segments.v1` batch of one commit request,
/// plus one row per (logical member figure, revision) and in-request lineage.
pub fn validate_segments_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = SegmentColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_segment_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.segment_row_id,
                segment_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("segment_row_id")
}

/// Hands every row of a committed `relations.v1` batch to `visit`, in batch order, after the same
/// per-row validation a commit runs (a row that no longer validates is an error, never skipped) —
/// a producer merging its next revisions onto the committed partition reads it this way.
pub fn visit_relation_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&RelationRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = RelationColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_relation_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Hands every row of a committed `segments.v1` batch to `visit`, as
/// [`visit_relation_rows`].
pub fn visit_segment_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&SegmentRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = SegmentColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_segment_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Hands every row of a committed `daily_values.v1` batch to `visit`, in
/// batch order, after the same per-row validation a commit runs — the
/// reader's side (a row that no longer validates is an error, never skipped).
pub fn visit_daily_value_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&DailyValueRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = DailyValueColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_daily_value_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Hands every row of a committed `regular_session_values.v1` batch to `visit`, in batch order,
/// after the same per-row validation a commit runs (a row that no longer validates is an error,
/// never skipped).
pub fn visit_regular_session_value_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&RegularSessionValueRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = RegularSessionValueColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_regular_session_value_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of a `regular_session_values.v1` batch.
pub fn validate_regular_session_values_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_regular_session_values_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `regular_session_values.v1` batch of one commit request, plus
/// one row per (logical day, revision) and in-request lineage.
pub fn validate_regular_session_values_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = RegularSessionValueColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_regular_session_value_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.row_id,
                regular_session_value_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("row_id")
}

/// Validates every row of a `daily_values.v1` batch.
pub fn validate_daily_values_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_daily_values_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `daily_values.v1` batch of one commit request,
/// plus one row per (logical value, revision) and in-request lineage.
pub fn validate_daily_values_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = DailyValueColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_daily_value_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.value_id,
                daily_value_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("value_id")
}

/// Hands every row of a committed `investor_flows.v1` batch to `visit`, in
/// batch order, after the per-row validation a commit runs.
pub fn visit_investor_flow_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&InvestorFlowRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = InvestorFlowColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_investor_flow_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of an `investor_flows.v1` batch.
pub fn validate_investor_flows_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_investor_flows_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `investor_flows.v1` batch of one commit
/// request, plus one row per (logical session, revision) and in-request lineage.
pub fn validate_investor_flows_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = InvestorFlowColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_investor_flow_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.flow_id,
                investor_flow_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("flow_id")
}

// ── lineage across generations ─────────────────────────────────────────────

/// A row of a commit request whose `supersedes` names a row the request does
/// not hold — a correction of a row an earlier generation committed. The
/// request's own rows cannot prove that row exists; the lake commit checks it
/// against committed history ([`check_external_supersedes`]) before the
/// generation is published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalSupersedes {
    /// Row position across the request.
    pub index: usize,
    /// The row's own id.
    pub id: String,
    /// Its logical fact.
    pub logical: String,
    /// Its revision.
    pub revision: u32,
    /// The row id it supersedes.
    pub target: String,
}

/// One row's lineage: its id, logical fact, revision and `supersedes`.
type LineageRow = (String, String, u32, Option<String>);

/// Whether rows of `dataset` carry `supersedes` lineage — the canonical
/// source datasets.
pub fn has_supersedes_lineage(dataset: &str) -> bool {
    matches!(
        dataset,
        FUNDAMENTALS_DATASET
            | EVENTS_DATASET
            | CORPORATE_ACTIONS_DATASET
            | RELATIONS_DATASET
            | SEGMENTS_DATASET
            | DAILY_VALUES_DATASET
            | REGULAR_SESSION_VALUES_DATASET
            | INVESTOR_FLOWS_DATASET
            | BREAK_VERDICTS_DATASET
            | VOLUME_PROFILES_DATASET
            | SESSION_DELTAS_DATASET
            | OPTIONS_CHAIN_DATASET
            | SEC_FETCH_RECEIPTS_DATASET
            | DART_LIST_RECEIPTS_DATASET
            | NPORT_CONTRIBUTIONS_DATASET
    )
}

/// The lineage of every row of `batches`, in order.
fn lineage_rows(dataset: &str, batches: &[RecordBatch]) -> Result<Vec<LineageRow>, DomainError> {
    let mut out = Vec::new();
    let mut index = 0;
    for batch in batches {
        match dataset {
            FUNDAMENTALS_DATASET => {
                let columns = FundamentalsColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.fact_id.to_owned(),
                        fundamentals_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            EVENTS_DATASET => {
                let columns = EventColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.event_id.to_owned(),
                        event_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            CORPORATE_ACTIONS_DATASET => {
                let columns = CorporateActionColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.action_row_id.to_owned(),
                        corporate_action_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            RELATIONS_DATASET => {
                let columns = RelationColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.edge_id.to_owned(),
                        relation_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            SEGMENTS_DATASET => {
                let columns = SegmentColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.segment_row_id.to_owned(),
                        segment_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            DAILY_VALUES_DATASET => {
                let columns = DailyValueColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.value_id.to_owned(),
                        daily_value_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            REGULAR_SESSION_VALUES_DATASET => {
                let columns = RegularSessionValueColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.row_id.to_owned(),
                        regular_session_value_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            INVESTOR_FLOWS_DATASET => {
                let columns = InvestorFlowColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.flow_id.to_owned(),
                        investor_flow_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            NPORT_CONTRIBUTIONS_DATASET => {
                // A filing's part is never restated: its own id is its logical key.
                let columns = NportContributionColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.contribution_id.to_owned(),
                        row.contribution_id.to_owned(),
                        0,
                        None,
                    ));
                    index += 1;
                }
            }
            SEC_FETCH_RECEIPTS_DATASET => {
                // A receipt is never restated: its own id is its logical key.
                let columns = SecFetchReceiptColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.receipt_id.to_owned(),
                        row.receipt_id.to_owned(),
                        0,
                        None,
                    ));
                    index += 1;
                }
            }
            DART_LIST_RECEIPTS_DATASET => {
                // A receipt is never restated: its own id is its logical key.
                let columns = DartListReceiptColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.receipt_id.to_owned(),
                        row.receipt_id.to_owned(),
                        0,
                        None,
                    ));
                    index += 1;
                }
            }
            BREAK_VERDICTS_DATASET => {
                let columns = BreakVerdictColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.verdict_id.to_owned(),
                        break_verdict_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            VOLUME_PROFILES_DATASET => {
                let columns = VolumeProfileColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.profile_id.to_owned(),
                        volume_profile_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            SESSION_DELTAS_DATASET => {
                let columns = SessionDeltaColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.delta_id.to_owned(),
                        session_delta_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            OPTIONS_CHAIN_DATASET => {
                let columns = OptionsChainColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    out.push((
                        row.row_id.to_owned(),
                        options_chain_logical_key(&row),
                        row.revision,
                        row.supersedes.map(str::to_owned),
                    ));
                    index += 1;
                }
            }
            other => {
                return Err(invalid(
                    "dataset",
                    format!("{other} carries no supersedes lineage"),
                ));
            }
        }
    }
    Ok(out)
}

/// The rows of a `dataset` commit request whose `supersedes` names a row
/// outside the request ([`ExternalSupersedes`]), in request order.
pub fn external_supersedes(
    dataset: &str,
    batches: &[RecordBatch],
) -> Result<Vec<ExternalSupersedes>, DomainError> {
    let rows = lineage_rows(dataset, batches)?;
    let held: std::collections::HashSet<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    Ok(rows
        .iter()
        .enumerate()
        .filter_map(|(index, (id, logical, revision, target))| {
            let target = target.as_deref()?;
            (!held.contains(target)).then(|| ExternalSupersedes {
                index,
                id: id.clone(),
                logical: logical.clone(),
                revision: *revision,
                target: target.to_owned(),
            })
        })
        .collect())
}

/// Row id → (logical fact, revision) of committed rows of `dataset` — one
/// generation's batches; a caller merges the generations it read.
pub fn committed_lineage(
    dataset: &str,
    batches: &[RecordBatch],
) -> Result<HashMap<String, (String, u32)>, DomainError> {
    Ok(lineage_rows(dataset, batches)?
        .into_iter()
        .map(|(id, logical, revision, _)| (id, (logical, revision)))
        .collect())
}

/// Proves every external `supersedes` against committed history (`history`:
/// row id → logical fact and revision, over every committed generation of the
/// dataset): the target exists, states the same logical fact and is exactly
/// one revision older (GPT-PROPOSAL-0004 §4, the in-request rule of
/// [`validate_fundamentals_batches`] and its siblings). A target no committed
/// generation holds is an orphan correction and is refused.
pub fn check_external_supersedes(
    references: &[ExternalSupersedes],
    history: &HashMap<String, (String, u32)>,
) -> Result<(), DomainError> {
    for reference in references {
        let Some((logical, revision)) = history.get(&reference.target) else {
            return Err(at_row(
                reference.index,
                invalid(
                    "supersedes",
                    format!(
                        "revision {} supersedes {:?}, which neither the request nor any committed \
                         generation of the dataset holds — an orphan correction",
                        reference.revision, reference.target
                    ),
                ),
            ));
        };
        if logical != &reference.logical {
            return Err(at_row(
                reference.index,
                invalid(
                    "supersedes",
                    format!(
                        "committed row {:?} states a different logical fact — a revision may \
                         only supersede an earlier revision of the same one",
                        reference.target
                    ),
                ),
            ));
        }
        if revision.checked_add(1) != Some(reference.revision) {
            return Err(at_row(
                reference.index,
                invalid(
                    "supersedes",
                    format!(
                        "revision {} supersedes committed {:?}, which is revision {revision} — \
                         lineage is one step at a time",
                        reference.revision, reference.target
                    ),
                ),
            ));
        }
    }
    Ok(())
}

// ── duplicate deliveries (IN-0053) ─────────────────────────────────────────

/// A row of an `events.v1` request that restates an earlier-received row:
/// the same IN-0053 identity — `(source_id, source_event_id, event_kind)` at
/// the same revision — and the same payload, under other delivery metadata
/// (another `event_id`, a later `ingested_at_ns`, another quality). One event
/// delivered twice is one event ([`event_duplicates`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventDuplicate {
    /// Row position across the request of the copy folded away.
    pub dropped: usize,
    /// Its `event_id`.
    pub dropped_event_id: String,
    /// Row position of the copy kept.
    pub kept: usize,
    /// Its `event_id`.
    pub kept_event_id: String,
}

/// The rows of an `events.v1` request that restate another row's IN-0053
/// identity and payload, each with the row kept in its place: of each such
/// group the first receipt (earliest `ingested_at_ns`, then the smallest
/// `event_id`, so the choice does not depend on the order rows arrive in) is
/// kept. Rows that share the identity and revision with **another** payload
/// are not duplicates — [`validate_events_batches`] refuses them as a
/// conflict. In order of the dropped row.
pub fn event_duplicates(batches: &[RecordBatch]) -> Result<Vec<EventDuplicate>, DomainError> {
    /// (IN-0053 identity, revision, payload digest).
    type Delivered = (String, u32, Vec<u8>);
    /// (row position, ingested_at_ns, event_id).
    type Receipt = (usize, i64, String);
    let mut groups: HashMap<Delivered, Vec<Receipt>> = HashMap::new();
    let mut index = 0;
    for batch in batches {
        let columns = EventColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            groups
                .entry((
                    event_logical_key(&row),
                    row.revision,
                    row.payload_sha256.to_vec(),
                ))
                .or_default()
                .push((index, row.ingested_at_ns, row.event_id.to_owned()));
            index += 1;
        }
    }
    let mut duplicates = Vec::new();
    for rows in groups.into_values() {
        let Some((kept, _, kept_event_id)) = rows
            .iter()
            .min_by(|left, right| (left.1, &left.2).cmp(&(right.1, &right.2)))
            .cloned()
        else {
            continue;
        };
        for (dropped, _, dropped_event_id) in rows {
            if dropped != kept {
                duplicates.push(EventDuplicate {
                    dropped,
                    dropped_event_id,
                    kept,
                    kept_event_id: kept_event_id.clone(),
                });
            }
        }
    }
    duplicates.sort_by_key(|duplicate| duplicate.dropped);
    Ok(duplicates)
}

// ── partition placement ────────────────────────────────────────────────────

/// Checks that every row belongs in `partition`.
///
/// A partition path is a **claim about the rows inside it** — `market=KR` says
/// every row is a KR instrument, `period=2025` says every row belongs to that
/// year. Nothing else in the commit re-derives those from the data, so a
/// mis-addressed write would land rows in a directory no reader of that market
/// or year ever opens, and the loss would look like missing data years later.
///
/// `partition` is the dataset-relative path (`market=KR/period=2025`). The two
/// axes are:
///
/// * **market** — the namespace of `instrument_id` (`KR-…`/`US-…`), or
///   [`crate::lake::MARKETWIDE`] for an `events` row with no instrument.
/// * **period** — the year of the dataset's own time axis
///   (GPT-PROPOSAL-0004 §4): `fiscal_end` for a fact, availability for an event,
///   ex/effective date for an action. These are the axes the readers of each
///   dataset filter on, and they are what [`crate::lake::fundamentals_partition`]
///   and its siblings build the path from.
/// * **source** (`events` only, DAT-24c) — the row's source family between the
///   two ([`crate::lake::events_source_family`]).
pub fn validate_partition(
    dataset: &str,
    partition: &str,
    batches: &[RecordBatch],
) -> Result<(), DomainError> {
    let mut index = 0;
    for batch in batches {
        match dataset {
            FUNDAMENTALS_DATASET => {
                let columns = FundamentalsColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    let market = market_of(row.instrument_id).map_err(|err| at_row(index, err))?;
                    check_partition(index, partition, market, row.fiscal_end, "fiscal_end")?;
                    index += 1;
                }
            }
            EVENTS_DATASET => {
                let columns = EventColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    let market = match row.instrument_id {
                        None => crate::lake::MARKETWIDE,
                        Some(id) => market_of(id).map_err(|err| at_row(index, err))?,
                    };
                    let (day, axis) = availability_day(row.available_date, row.available_at_ns)
                        .ok_or_else(|| {
                            at_row(
                                index,
                                invalid("available_date", "row states no availability"),
                            )
                        })?;
                    check_events_partition(index, partition, market, &row, day, axis)?;
                    index += 1;
                }
            }
            CORPORATE_ACTIONS_DATASET => {
                let columns = CorporateActionColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    let market = market_of(row.instrument_id).map_err(|err| at_row(index, err))?;
                    // Ex-date first: it is the day the action changes prices and
                    // quantities, which is the day a backtest and a live position
                    // both look it up by. An action with neither ex nor effective
                    // date (a rename) is placed by when it became knowable.
                    let (day, axis) = match (row.ex_date, row.effective_at_ns) {
                        (Some(ex_date), _) => (ex_date, "ex_date"),
                        (None, Some(effective)) => (
                            day_as_date32(utc_day_of_instant(effective))
                                .map_err(|err| at_row(index, err))?,
                            "effective_at_ns",
                        ),
                        (None, None) => availability_day(row.available_date, row.available_at_ns)
                            .ok_or_else(|| {
                            at_row(
                                index,
                                invalid("available_date", "row states no availability"),
                            )
                        })?,
                    };
                    check_partition(index, partition, market, day, axis)?;
                    index += 1;
                }
            }
            RELATIONS_DATASET => {
                let columns = RelationColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    if crate::lake::is_quarterly_relation_source(row.source_id) {
                        check_relation_quarter(partition, &row)
                            .map_err(|err| at_row(index, err))?;
                        index += 1;
                        continue;
                    }
                    let year =
                        relation_period_year(row.period).map_err(|err| at_row(index, err))?;
                    let expected = crate::lake::relations_partition_segment(row.source_id, year)
                        .map_err(|err| at_row(index, err))?;
                    if partition != expected {
                        return Err(at_row(
                            index,
                            invalid(
                                "period",
                                format!(
                                    "row belongs in partition {expected:?} (source = {}, period \
                                     = {}) but the commit addresses {partition:?}",
                                    row.source_id, row.period
                                ),
                            ),
                        ));
                    }
                    index += 1;
                }
            }
            SEGMENTS_DATASET => {
                let columns = SegmentColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    let year = date32_year(row.fiscal_end).map_err(|_| {
                        at_row(
                            index,
                            invalid(
                                "fiscal_end",
                                format!("day count {} has no calendar year", row.fiscal_end),
                            ),
                        )
                    })?;
                    let expected = crate::lake::segments_partition_segment(row.source_id, year)
                        .map_err(|err| at_row(index, err))?;
                    if partition != expected {
                        return Err(at_row(
                            index,
                            invalid(
                                "fiscal_end",
                                format!(
                                    "row belongs in partition {expected:?} (source = {}, \
                                     fiscal_end = {}) but the commit addresses {partition:?}",
                                    row.source_id,
                                    date_label(row.fiscal_end)
                                ),
                            ),
                        ));
                    }
                    index += 1;
                }
            }
            DAILY_VALUES_DATASET => {
                let columns = DailyValueColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_partition(
                        index,
                        partition,
                        row.market,
                        row.session_date,
                        "session_date",
                    )?;
                    index += 1;
                }
            }
            REGULAR_SESSION_VALUES_DATASET => {
                let columns = RegularSessionValueColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_partition(
                        index,
                        partition,
                        row.market,
                        row.session_date,
                        "session_date",
                    )?;
                    index += 1;
                }
            }
            INVESTOR_FLOWS_DATASET => {
                let columns = InvestorFlowColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_month_partition(index, partition, row.market, row.session_date)?;
                    index += 1;
                }
            }
            VOLUME_PROFILES_DATASET => {
                let columns = VolumeProfileColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_month_partition(index, partition, row.market, row.session_date)?;
                    index += 1;
                }
            }
            SESSION_DELTAS_DATASET => {
                let columns = SessionDeltaColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_session_delta_partition(index, partition, &row)?;
                    index += 1;
                }
            }
            OPTIONS_CHAIN_DATASET => {
                let columns = OptionsChainColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    // `market=KR/underlying=<U>/source=<S>/period=<month or day>`, rebuilt from the
                    // row (`crate::lake::options_chain_partition_segment`).
                    let expected = options_chain_row_partition(&row).ok_or_else(|| {
                        at_row(
                            index,
                            invalid(
                                "source_id",
                                format!(
                                    "{:?} on day {} has no partition period",
                                    row.source_id, row.session_date
                                ),
                            ),
                        )
                    })?;
                    if partition != expected {
                        return Err(at_row(
                            index,
                            invalid(
                                "session_date",
                                format!(
                                    "row belongs in partition {expected:?} (session_date = {}, \
                                     source = {}) but the commit addresses {partition:?}",
                                    date_label(row.session_date),
                                    row.source_id
                                ),
                            ),
                        ));
                    }
                    index += 1;
                }
            }
            NPORT_CONTRIBUTIONS_DATASET => {
                let columns = NportContributionColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_nport_contribution_partition(partition, &row)
                        .map_err(|err| at_row(index, err))?;
                    index += 1;
                }
            }
            SEC_FETCH_RECEIPTS_DATASET => {
                let columns = SecFetchReceiptColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    let day = sec_fetch_receipt_day(&row).map_err(|err| at_row(index, err))?;
                    check_day_partition(index, partition, row.market, day)?;
                    index += 1;
                }
            }
            DART_LIST_RECEIPTS_DATASET => {
                let columns = DartListReceiptColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    let day = dart_list_receipt_day(&row).map_err(|err| at_row(index, err))?;
                    check_day_partition(index, partition, row.market, day)?;
                    index += 1;
                }
            }
            BREAK_VERDICTS_DATASET => {
                let columns = BreakVerdictColumns::new(batch)?;
                for position in 0..batch.num_rows() {
                    let row = columns.row(position).map_err(|err| at_row(index, err))?;
                    check_partition(
                        index,
                        partition,
                        row.market,
                        row.session_date,
                        "session_date",
                    )?;
                    index += 1;
                }
            }
            other => {
                return Err(invalid(
                    "dataset",
                    format!("{other} has no canonical partition rule"),
                ));
            }
        }
    }
    Ok(())
}

/// Availability as a `Date32`: the source's own date when it gave one, otherwise
/// the UTC day of the exact instant.
fn availability_day(
    available_date: Option<i32>,
    available_at_ns: Option<i64>,
) -> Option<(i32, &'static str)> {
    match (available_date, available_at_ns) {
        (Some(date), _) => Some((date, "available_date")),
        (None, Some(instant)) => day_as_date32(utc_day_of_instant(instant))
            .ok()
            .map(|day| (day, "available_at_ns")),
        (None, None) => None,
    }
}

fn day_as_date32(day: i64) -> Result<i32, DomainError> {
    i32::try_from(day).map_err(|_| DomainError::InvalidDate)
}

/// The market segment a canonical instrument id belongs to.
fn market_of(instrument_id: &str) -> Result<&'static str, DomainError> {
    // `require_instrument_id` already proved the shape when the row was
    // validated; this is the projection, not a second parser.
    match instrument_id.get(..2) {
        Some("KR") => Ok("KR"),
        Some("US") => Ok("US"),
        _ => Err(invalid(
            "instrument_id",
            format!("{instrument_id:?} has no market namespace"),
        )),
    }
}

fn check_partition(
    index: usize,
    partition: &str,
    market: &str,
    day: i32,
    axis: &str,
) -> Result<(), DomainError> {
    let year = date32_year(day).map_err(|_| {
        at_row(
            index,
            invalid(axis, format!("day count {day} has no calendar year")),
        )
    })?;
    let expected = crate::lake::canonical_partition_segment(market, &format!("{year:04}"));
    if partition != expected {
        return Err(at_row(
            index,
            invalid(
                axis,
                format!(
                    "row belongs in partition {expected:?} ({axis} = {}, market = {market}) but \
                     the commit addresses {partition:?}",
                    date_label(day)
                ),
            ),
        ));
    }
    Ok(())
}

/// The `market=<M>/period=<YYYY-MM>` partition of an `investor_flows.v1` or
/// `volume_profiles.v1` row (`crate::lake::investor_flows_partition`,
/// `crate::lake::volume_profiles_partition`).
/// A day-partitioned row (`period=<YYYY-MM-DD>`, `sec_fetch_receipts.v1`,
/// `dart_list_receipts.v1`).
fn check_day_partition(
    index: usize,
    partition: &str,
    market: &str,
    day: i32,
) -> Result<(), DomainError> {
    let iso = date32_to_iso(day).map_err(|_| {
        at_row(
            index,
            invalid("fetched_at_ns", format!("day count {day} is not a date")),
        )
    })?;
    let expected = crate::lake::canonical_partition_segment(market, &iso);
    if partition != expected {
        return Err(at_row(
            index,
            invalid(
                "fetched_at_ns",
                format!(
                    "row belongs in partition {expected:?} (fetch day = {iso}, market = \
                     {market}) but the commit addresses {partition:?}"
                ),
            ),
        ));
    }
    Ok(())
}

fn check_month_partition(
    index: usize,
    partition: &str,
    market: &str,
    day: i32,
) -> Result<(), DomainError> {
    let iso = date32_to_iso(day).map_err(|_| {
        at_row(
            index,
            invalid("session_date", format!("day count {day} is not a date")),
        )
    })?;
    let expected = crate::lake::canonical_partition_segment(market, &iso[..7]);
    if partition != expected {
        return Err(at_row(
            index,
            invalid(
                "session_date",
                format!(
                    "row belongs in partition {expected:?} (session_date = {iso}, market = \
                     {market}) but the commit addresses {partition:?}"
                ),
            ),
        ));
    }
    Ok(())
}

/// A `session_deltas.v1` row's partition is
/// `market=<M>/period=<YYYY>/bucket=<NN>`
/// ([`crate::lake::session_deltas_partition_segment`]): the year of its session
/// and the bars' hash bucket of its ticker, rebuilt here from the row alone.
fn check_session_delta_partition(
    index: usize,
    partition: &str,
    row: &SessionDeltaRow<'_>,
) -> Result<(), DomainError> {
    let year = date32_year(row.session_date).map_err(|_| {
        at_row(
            index,
            invalid(
                "session_date",
                format!("day count {} has no calendar year", row.session_date),
            ),
        )
    })?;
    let expected = crate::lake::session_deltas_partition_segment(
        row.market,
        &format!("{year:04}"),
        row.instrument_id,
    );
    if partition != expected {
        return Err(at_row(
            index,
            invalid(
                "session_date",
                format!(
                    "row belongs in partition {expected:?} (session_date = {}, market = {}, \
                     instrument_id = {}) but the commit addresses {partition:?}",
                    date_label(row.session_date),
                    row.market,
                    row.instrument_id
                ),
            ),
        ));
    }
    Ok(())
}

/// An `events.v1` row's partition is `market=<M>/source=<family>/period=<YYYY>`
/// ([`crate::lake::events_partition_segment`]): the source family follows from
/// the row's `source_id` and `event_kind`, so the same rule the writer used is
/// rebuilt here from the row alone.
fn check_events_partition(
    index: usize,
    partition: &str,
    market: &str,
    row: &EventRow<'_>,
    day: i32,
    axis: &str,
) -> Result<(), DomainError> {
    let iso = date32_to_iso(day).map_err(|_| {
        at_row(
            index,
            invalid(axis, format!("day count {day} has no calendar date")),
        )
    })?;
    let family = crate::lake::events_source_family(row.source_id, row.event_kind)
        .map_err(|err| at_row(index, err))?;
    let expected = crate::lake::events_partition_segment(market, &family, &iso[..4]);
    if partition != expected {
        return Err(at_row(
            index,
            invalid(
                axis,
                format!(
                    "row belongs in partition {expected:?} ({axis} = {iso}, market = {market}, \
                     source = {}, event_kind = {}) but the commit addresses {partition:?}",
                    row.source_id, row.event_kind
                ),
            ),
        ));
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
    let encoded = batch(fundamentals_schema(), columns)?;
    // One logical fact per revision, and in-request lineage: rules that need
    // more than one row, so they run once over the finished batch.
    validate_fundamentals_batch(&encoded)?;
    Ok(encoded)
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
    let encoded = batch(corporate_actions_schema(), columns)?;
    validate_corporate_actions_batch(&encoded)?;
    Ok(encoded)
}

/// Validates `rows` and encodes them as one `relations.v1` batch.
pub fn relations_batch(rows: &[RelationRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_relation_row(row).map_err(|err| at_row(index, err))?;
    }
    let digests = FixedSizeBinaryArray::try_from_iter(rows.iter().map(|row| row.attrs_sha256))
        .map_err(|err| invalid("attrs_sha256", err.to_string()))?;
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.edge_id)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_edge_id)),
        utf8(rows.iter().map(|row| row.relation_kind)),
        opt_utf8(rows.iter().map(|row| row.source_relation_kind)),
        utf8(rows.iter().map(|row| row.src_node)),
        opt_utf8(rows.iter().map(|row| row.src_instrument_id)),
        utf8(rows.iter().map(|row| row.dst_node)),
        opt_utf8(rows.iter().map(|row| row.dst_instrument_id)),
        utf8(rows.iter().map(|row| row.period)),
        opt_i64(rows.iter().map(|row| row.weight_raw)),
        opt_u8(rows.iter().map(|row| row.weight_scale)),
        opt_i64(rows.iter().map(|row| row.occurred_at_ns)),
        opt_i64(rows.iter().map(|row| row.available_at_ns)),
        opt_date32(rows.iter().map(|row| row.available_date)),
        utf8(rows.iter().map(|row| row.availability_policy)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
        utf8(rows.iter().map(|row| row.attrs_json)),
        Arc::new(digests),
        utf8(rows.iter().map(|row| row.quality)),
    ];
    let encoded = batch(relations_schema(), columns)?;
    validate_relations_batch(&encoded)?;
    Ok(encoded)
}

/// Validates `rows` and encodes them as one `segments.v1` batch.
pub fn segments_batch(rows: &[SegmentRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_segment_row(row).map_err(|err| at_row(index, err))?;
    }
    let digests = FixedSizeBinaryArray::try_from_iter(rows.iter().map(|row| row.attrs_sha256))
        .map_err(|err| invalid("attrs_sha256", err.to_string()))?;
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.segment_row_id)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.filing_id)),
        utf8(rows.iter().map(|row| row.form)),
        utf8(rows.iter().map(|row| row.fiscal_kind)),
        date32(rows.iter().map(|row| row.fiscal_start)),
        date32(rows.iter().map(|row| row.fiscal_end)),
        utf8(rows.iter().map(|row| row.scope)),
        utf8(rows.iter().map(|row| row.basis)),
        utf8(rows.iter().map(|row| row.axis)),
        utf8(rows.iter().map(|row| row.member_raw)),
        utf8(rows.iter().map(|row| row.segment_name)),
        utf8(rows.iter().map(|row| row.metric_id)),
        opt_i64(rows.iter().map(|row| row.value_raw)),
        opt_u8(rows.iter().map(|row| row.value_scale)),
        opt_utf8(rows.iter().map(|row| row.currency)),
        opt_i64(rows.iter().map(|row| row.share_raw)),
        opt_u8(rows.iter().map(|row| row.share_scale)),
        opt_i64(rows.iter().map(|row| row.available_at_ns)),
        opt_date32(rows.iter().map(|row| row.available_date)),
        utf8(rows.iter().map(|row| row.availability_policy)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
        utf8(rows.iter().map(|row| row.attrs_json)),
        Arc::new(digests),
        utf8(rows.iter().map(|row| row.quality)),
    ];
    let encoded = batch(segments_schema(), columns)?;
    validate_segments_batch(&encoded)?;
    Ok(encoded)
}

/// Encodes `daily_values.v1` rows (validated first, then as a batch).
pub fn daily_values_batch(rows: &[DailyValueRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_daily_value_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.value_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.id_scheme)),
        opt_utf8(rows.iter().map(|row| row.permanent_id)),
        date32(rows.iter().map(|row| row.session_date)),
        utf8(rows.iter().map(|row| row.metric_id)),
        utf8(rows.iter().map(|row| row.source_metric_id)),
        i64(rows.iter().map(|row| row.value_raw)),
        Arc::new(UInt8Array::from_iter_values(
            rows.iter().map(|row| row.value_scale),
        )),
        utf8(rows.iter().map(|row| row.currency)),
        utf8(rows.iter().map(|row| row.basis)),
        opt_i64(rows.iter().map(|row| row.volume)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        i64(rows.iter().map(|row| row.occurred_at_ns)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        utf8(rows.iter().map(|row| row.quality)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
    ];
    let encoded = batch(daily_values_schema(), columns)?;
    validate_daily_values_batch(&encoded)?;
    Ok(encoded)
}

/// Encodes `regular_session_values.v1` rows (validated first, then as a batch).
pub fn regular_session_values_batch(
    rows: &[RegularSessionValueRow<'_>],
) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_regular_session_value_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.row_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.id_scheme)),
        opt_utf8(rows.iter().map(|row| row.permanent_id)),
        date32(rows.iter().map(|row| row.session_date)),
        i64(rows.iter().map(|row| row.regular_volume)),
        opt_i64(rows.iter().map(|row| row.regular_value)),
        Arc::new(UInt8Array::from_iter_values(
            rows.iter().map(|row| row.value_scale),
        )),
        utf8(rows.iter().map(|row| row.currency)),
        utf8(rows.iter().map(|row| row.derivation)),
        opt_i64(rows.iter().map(|row| row.daily_volume)),
        opt_i64(rows.iter().map(|row| row.parts_gap)),
        opt_i64(rows.iter().map(|row| row.regular_minutes)),
        opt_i64(rows.iter().map(|row| row.extended_minutes)),
        utf8(rows.iter().map(|row| row.rule)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_revision)),
        i64(rows.iter().map(|row| row.occurred_at_ns)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        utf8(rows.iter().map(|row| row.quality)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
    ];
    let encoded = batch(regular_session_values_schema(), columns)?;
    validate_regular_session_values_batch(&encoded)?;
    Ok(encoded)
}

/// Encodes `investor_flows.v1` rows (validated first, then as a batch).
pub fn investor_flows_batch(rows: &[InvestorFlowRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_investor_flow_row(row).map_err(|err| at_row(index, err))?;
    }
    let mut columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.flow_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.id_scheme)),
        opt_utf8(rows.iter().map(|row| row.permanent_id)),
        date32(rows.iter().map(|row| row.session_date)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.source_request)),
        utf8(rows.iter().map(|row| row.source_value_unit)),
        utf8(rows.iter().map(|row| row.acquisition)),
        utf8(rows.iter().map(|row| row.source_revision)),
    ];
    for g in 0..INVESTOR_FLOW_GROUPS.len() {
        columns.push(opt_i64(rows.iter().map(|row| row.groups[g].buy_qty)));
        columns.push(opt_i64(rows.iter().map(|row| row.groups[g].sell_qty)));
        columns.push(opt_i64(rows.iter().map(|row| row.groups[g].buy_value)));
        columns.push(opt_i64(rows.iter().map(|row| row.groups[g].sell_value)));
        columns.push(opt_i64(rows.iter().map(|row| row.groups[g].net_value)));
    }
    columns.extend([
        i64(rows.iter().map(|row| row.occurred_at_ns)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
        utf8(rows.iter().map(|row| row.quality)),
        u32(rows.iter().map(|row| row.revision)),
        opt_utf8(rows.iter().map(|row| row.supersedes)),
    ]);
    let encoded = batch(investor_flows_schema(), columns)?;
    validate_investor_flows_batch(&encoded)?;
    Ok(encoded)
}

pub(crate) fn require_rows(len: usize) -> Result<(), DomainError> {
    if len == 0 {
        return Err(invalid(
            "rows",
            "an empty batch states nothing; the caller decides whether to skip the commit",
        ));
    }
    Ok(())
}

pub(crate) fn batch(schema: Schema, columns: Vec<ArrayRef>) -> Result<RecordBatch, DomainError> {
    RecordBatch::try_new(Arc::new(schema), columns)
        .map_err(|err| invalid("rows", format!("arrow rejected the batch: {err}")))
}

pub(crate) fn utf8<'a>(values: impl Iterator<Item = &'a str>) -> ArrayRef {
    Arc::new(StringArray::from_iter_values(values))
}

fn opt_utf8<'a>(values: impl Iterator<Item = Option<&'a str>>) -> ArrayRef {
    Arc::new(values.collect::<StringArray>())
}

pub(crate) fn i64(values: impl Iterator<Item = i64>) -> ArrayRef {
    Arc::new(Int64Array::from_iter_values(values))
}

pub(crate) fn opt_i64(values: impl Iterator<Item = Option<i64>>) -> ArrayRef {
    Arc::new(values.collect::<Int64Array>())
}

pub(crate) fn opt_i32(values: impl Iterator<Item = Option<i32>>) -> ArrayRef {
    Arc::new(values.collect::<Int32Array>())
}

pub(crate) fn opt_u8(values: impl Iterator<Item = Option<u8>>) -> ArrayRef {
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
