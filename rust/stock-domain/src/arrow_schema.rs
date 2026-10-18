//! Arrow schemas for the canonical columnar layer (`ARCHITECTURE.md` §6).
//!
//! These are the in-memory canonical representation and, via Parquet, the
//! on-disk one. Two rules show up in every schema:
//!
//! * prices are `Int64` tick raw values with a companion `price_scale`, never
//!   `Float64`;
//! * a value that may genuinely be absent is `nullable` and is accompanied by a
//!   `quality` column, so `MISSING` is never written as `0`.

use std::collections::HashMap;

use arrow::datatypes::{DataType, Field, Schema};

code_enum! {
    /// Bar timeframe.
    ///
    /// Matches the playbook TF roles of `STRATEGY.md` §3-5 — swing runs 60m
    /// primary, 1D/1W context and 15m/30m trigger. The 4h bar was retired in the
    /// v2 answer key, so it is deliberately absent.
    pub enum Timeframe {
        /// One second (HOT stream aggregation).
        S1 => "S1",
        /// One minute.
        M1 => "M1",
        /// Five minutes.
        M5 => "M5",
        /// Fifteen minutes (trigger TF).
        M15 => "M15",
        /// Thirty minutes (trigger TF).
        M30 => "M30",
        /// One hour (swing primary TF).
        H1 => "H1",
        /// One day (context TF).
        D1 => "D1",
        /// One week (context TF).
        W1 => "W1",
    }
}

/// OHLCV bars for one timeframe — `bars.v1`.
///
/// `tf` is recorded in schema metadata under `timeframe`; the field layout is
/// identical across timeframes so one reader handles all of them.
///
/// There is no ingest column here: a `bars.v1` row records when the datum became
/// knowable and not when we received it. [`bars_schema_v2`] adds that clock, and
/// both versions stay readable — a partition keeps the version it was committed
/// under (`stock_lake::schema`).
pub fn bars_schema(tf: Timeframe) -> Schema {
    let fields = vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("open", DataType::Int64, false),
        Field::new("high", DataType::Int64, false),
        Field::new("low", DataType::Int64, false),
        Field::new("close", DataType::Int64, false),
        Field::new("price_scale", DataType::UInt8, false),
        Field::new("volume", DataType::Int64, false),
        // Not every provider reports traded value; absent stays absent.
        Field::new("turnover", DataType::Int64, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        // Bar identity = instrument/market/tf/interval/revision (IMP-50 §8): a late
        // tick inside the grace window re-issues the same interval as revision+1;
        // the same `ts_ns` can therefore carry more than one row and readers pick
        // the highest revision. Never overwrite a row that a decision already read.
        Field::new("revision", DataType::UInt32, false),
    ];
    let metadata = HashMap::from([("timeframe".to_string(), tf.code().to_string())]);
    Schema::new_with_metadata(fields, metadata)
}

/// `bars.v2` — [`bars_schema`] plus the row's own ingest clock.
///
/// The single added column is `ingested_at_ns`: the instant **this system
/// received** the row, as opposed to `pit_available_at_ns`, the instant the
/// datum became knowable. The two are different facts even when they coincide,
/// and only the first one reproduces delivery: without it a replay can age a
/// row solely from the generation manifest's `committed_at_ns`, which is one
/// number for every row of the generation — including rows a merge carried
/// over from an earlier commit — so "we could have known it and received it
/// late" is not reproducible (`STRATEGY.md` §3-6 `DELIVERY_REPLAY`).
///
/// It is `NOT NULL` on purpose. A writer that does not know when it received a
/// row keeps writing `bars.v1`; it does not write a v2 row with an invented
/// instant. `bars.v1` partitions stay readable and keep their own version —
/// this contract rewrites nothing.
///
/// Derived from [`bars_schema`] rather than re-listed, so the 14 shared columns
/// and the timeframe metadata cannot drift between the two versions.
pub fn bars_schema_v2(tf: Timeframe) -> Schema {
    let v1 = bars_schema(tf);
    let mut fields: Vec<Field> = v1.fields().iter().map(|field| (**field).clone()).collect();
    fields.push(Field::new("ingested_at_ns", DataType::Int64, false));
    Schema::new_with_metadata(fields, v1.metadata().clone())
}

/// Long-format feature values.
///
/// `value_kind` ([`crate::feature::FeatureValueKind`]) decides which value column
/// carries the number: `RATIO`/`STAT`/`PROB` use `value`, while `PRICE`/`MONEY`/
/// `QTY` use the integer pair `value_raw` + `value_scale` and leave `value` NULL.
/// A price-unit feature stored as `f64` can round differently in live and replay
/// and the drift reaches an order price (IN-0012 P1-3). The `feature_id -> kind`
/// registry and its compile-time check belong to the strategy compiler (S8 C).
///
/// Every value column is nullable: a feature that could not be computed is `NULL`
/// with a `quality` of `MISSING`/`UNSUPPORTED`, never `0.0`.
pub fn features_schema() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("feature_id", DataType::Utf8, false),
        Field::new("feature_version", DataType::Utf8, false),
        Field::new("value_kind", DataType::Utf8, false),
        Field::new("value", DataType::Float64, true),
        Field::new("value_raw", DataType::Int64, true),
        Field::new("value_scale", DataType::UInt8, true),
        Field::new("sample_n", DataType::Int32, true),
        Field::new("confidence", DataType::Float64, true),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
    ])
}

/// Candidate registry history. Display and measurement only — never an order signal.
///
/// `strategy_version`, `structural_scope`, `horizon` and `discovery_epoch` are
/// projected out of the candidate id (all six identity elements of
/// `STRATEGY.md:151`) so a scan can group discovery cycles without re-parsing
/// strings. `terminal_reason` and
/// `ended_at_engine_ns` are NULL while the candidate is live; once it closes they
/// are what lets replay and "why no trade" reconstruct the expiry instead of
/// finding a deleted row (IN-0013). `ended_at_engine_ns` is the **ENGINE** clock
/// — when the runtime judged the candidate over, not when the market moved.
pub fn candidates_schema() -> Schema {
    Schema::new(vec![
        Field::new("candidate_id", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("strategy_id", DataType::Utf8, false),
        Field::new("strategy_version", DataType::Utf8, false),
        Field::new("structural_scope", DataType::Utf8, false),
        Field::new("horizon", DataType::Utf8, false),
        Field::new("discovery_epoch", DataType::UInt32, false),
        Field::new("state", DataType::Utf8, false),
        Field::new("family", DataType::Utf8, false),
        Field::new("discovery_axis", DataType::Utf8, false),
        Field::new("created_at_ns", DataType::Int64, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("terminal_reason", DataType::Utf8, true),
        Field::new("ended_at_engine_ns", DataType::Int64, true),
    ])
}

/// Symbol-master ledger: one row is one immutable mapping event.
///
/// The dataset behind `STRATEGY.md` §2 *"전략은 ticker 문자열이 아니라 **영구
/// `instrument_id`** 를 소비"* and IN-0018's *"symbol master/instrument_id
/// 변경·상장·상폐·venue 이동 = revisioned event"*. The contract is owned here
/// because a `schema_version` has to resolve to a schema that both the writer
/// and the reader compare data against (`stock_lake::schema`); the ledger
/// semantics live in the `stock-symbol` crate.
///
/// Each row states *"between `valid_from_ns` and `valid_to_ns`, provider
/// `provider_id` called instrument `instrument_id` `alias` in namespace
/// `namespace`"*. `namespace` is a venue code (`KRX`, `NXT`, `NAS`, ...) for a
/// `record_kind` of `LISTING` and an issuer scheme (`DART_CORP_CODE`, ...) for
/// `ISSUER`; a filer is not a tradable security, so it is an alias beside the
/// venues rather than a component of the id.
///
/// There is deliberately **no `market` column**: the market is the namespace of
/// `instrument_id` (`KR-…` / `US-…`) and a second copy of it would be a column
/// that can contradict the id.
///
/// Only two columns are nullable and both are genuinely absent facts:
/// `valid_to_ns` is NULL while a mapping is current, and `supersedes` is NULL
/// unless the event corrects an earlier one.
pub fn symbol_master_schema() -> Schema {
    Schema::new(vec![
        Field::new("event_id", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("kind", DataType::Utf8, false),
        Field::new("record_kind", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("provider_id", DataType::Utf8, false),
        Field::new("namespace", DataType::Utf8, false),
        Field::new("alias", DataType::Utf8, false),
        Field::new("valid_from_ns", DataType::Int64, false),
        // NULL means "still current", which is not the same statement as a
        // window that ends at some instant.
        Field::new("valid_to_ns", DataType::Int64, true),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("occurred_at_ns", DataType::Int64, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// Canonical fundamentals facts — **long format**, one metric fact per row
/// (GPT-PROPOSAL-0004 §1).
///
/// Wide format was rejected: DART account ids and SEC taxonomy tags do not
/// cover the same set of concepts, so a column-per-metric layout changes shape
/// every time a provider adds one, and there is nowhere to hang the unit,
/// provenance and revision *of one fact*.
///
/// Three column groups carry the rules of [`crate::canonical`]:
///
/// * `value_raw` + `value_scale` — the provider's exact decimal. There is no
///   `Float64` value column: a revenue of `123456789000` must survive the round
///   trip digit for digit.
/// * `occurred_at_ns` / `available_at_ns` / `available_date` /
///   `availability_policy` / `ingested_at_ns` — the source clocks.
///   `available_at_ns` is **nullable** because DART publishes a receipt date
///   without a time; that case is `NULL` + `available_date` +
///   `NEXT_SESSION`, never midnight. There is deliberately **no `decision_at`
///   column** — that instant belongs to the consumer that makes a decision, and
///   a source row that carried one would let `ingested_at` be copied into it.
/// * `revision` + `supersedes` — restatements append, never overwrite.
///
/// `metric_id` is the canonical vocabulary and `source_metric_id` is the
/// provider's own key, kept verbatim so a mapping change stays auditable.
pub fn fundamentals_schema() -> Schema {
    Schema::new(vec![
        Field::new("fact_id", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        // Not every provider states the period start (SEC frames give the end).
        Field::new("fiscal_start", DataType::Date32, true),
        Field::new("fiscal_end", DataType::Date32, false),
        Field::new("fiscal_kind", DataType::Utf8, false),
        Field::new("metric_id", DataType::Utf8, false),
        Field::new("source_metric_id", DataType::Utf8, false),
        Field::new("value_raw", DataType::Int64, true),
        Field::new("value_scale", DataType::UInt8, true),
        Field::new("unit", DataType::Utf8, false),
        // NULL for shares/count/ratio metrics; required for monetary ones.
        Field::new("currency", DataType::Utf8, true),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("occurred_at_ns", DataType::Int64, true),
        Field::new("available_at_ns", DataType::Int64, true),
        Field::new("available_date", DataType::Date32, true),
        Field::new("availability_policy", DataType::Utf8, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
        Field::new("source_filing_id", DataType::Utf8, false),
        Field::new("source_form", DataType::Utf8, true),
        Field::new("source_fy", DataType::Int32, true),
        Field::new("source_fp", DataType::Utf8, true),
    ])
}

/// Canonical public events — disclosures, filings, marketwide notices
/// (GPT-PROPOSAL-0004 §2).
///
/// `instrument_id` is the only identity column that is nullable, and it is
/// genuinely absent: a marketwide notice affects no single security, and
/// attaching one would invent a subject.
///
/// `payload_json` is the normalized, stably serialized projection and
/// `payload_sha256` is its digest — the two together are what make the IN-0053
/// dedup key decidable: the same `(source_id, source_event_id, revision,
/// event_kind)` with a different digest is a conflict, not a duplicate. The
/// immutable provider body stays under `lake/raw` (`IMP-50-DATA.md` §4).
///
/// `event_kind` is the canonical semantic kind and `source_event_kind` keeps the
/// provider's own token (`8-K:2.02`, a DART disclosure code) verbatim.
pub fn events_schema() -> Schema {
    Schema::new(vec![
        Field::new("event_id", DataType::Utf8, false),
        // NULL = marketwide / non-security event.
        Field::new("instrument_id", DataType::Utf8, true),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_event_id", DataType::Utf8, false),
        Field::new("event_kind", DataType::Utf8, false),
        Field::new("source_event_kind", DataType::Utf8, true),
        Field::new("occurred_at_ns", DataType::Int64, true),
        Field::new("available_at_ns", DataType::Int64, true),
        Field::new("available_date", DataType::Date32, true),
        Field::new("availability_policy", DataType::Utf8, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
        Field::new("payload_json", DataType::Utf8, false),
        Field::new("payload_sha256", DataType::FixedSizeBinary(32), false),
        Field::new("quality", DataType::Utf8, false),
    ])
}

/// Corporate actions — layers 1 and 2 of the four-way split
/// (`STRATEGY.md` §2, `IMP-50-DATA.md` §14, GPT-PROPOSAL-0004 §3).
///
/// One dataset holds the raw event and the derived adjustment factor, told
/// apart by `record_kind`, so a factor can never be read without the terms it
/// came from. Layer 3 (strategy price policy) and layer 4 (account cash and
/// quantity mutation) are **not** columns here: a split has to reach the chart,
/// the position quantity, the resting orders and the stops through different
/// code paths, and merging them into one row is how one of the four silently
/// gets skipped.
///
/// Ratios and factors are exact integer pairs, never a decimal: a 3-for-2 split
/// is `3/2`, and `1.5` rounded into a price is a different order.
/// `factor_policy_version` and `derived_from_action_id` are what make a layer-2
/// row reproducible; a cash dividend has no universal rational factor, so that
/// combination is refused rather than guessed
/// ([`crate::canonical::validate_corporate_action_row`]).
pub fn corporate_actions_schema() -> Schema {
    Schema::new(vec![
        Field::new("action_row_id", DataType::Utf8, false),
        Field::new("action_id", DataType::Utf8, false),
        Field::new("record_kind", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("action_kind", DataType::Utf8, false),
        Field::new("ex_date", DataType::Date32, true),
        Field::new("record_date", DataType::Date32, true),
        Field::new("pay_date", DataType::Date32, true),
        Field::new("ratio_num", DataType::Int64, true),
        Field::new("ratio_den", DataType::Int64, true),
        Field::new("cash_amount_raw", DataType::Int64, true),
        Field::new("cash_amount_scale", DataType::UInt8, true),
        Field::new("currency", DataType::Utf8, true),
        Field::new("announced_at_ns", DataType::Int64, true),
        Field::new("effective_at_ns", DataType::Int64, true),
        Field::new("available_at_ns", DataType::Int64, true),
        Field::new("available_date", DataType::Date32, true),
        Field::new("availability_policy", DataType::Utf8, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        // Layer 2 only; NULL on every RAW_EVENT row.
        Field::new("factor_price_num", DataType::Int64, true),
        Field::new("factor_price_den", DataType::Int64, true),
        Field::new("factor_qty_num", DataType::Int64, true),
        Field::new("factor_qty_den", DataType::Int64, true),
        Field::new("factor_policy_version", DataType::Utf8, true),
        Field::new("derived_from_action_id", DataType::Utf8, true),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
        Field::new("quality", DataType::Utf8, false),
    ])
}

/// Company relationship edges from published sources — disclosed customers and
/// suppliers, text-based competitor networks, vertical-relatedness networks,
/// fund holdings (`plan/DAT.md` DAT-24 → DAT-19~21 sources, `ARCHITECTURE.md`
/// §2-c `relation`). Observation only: no consumer weights an edge before the
/// promotion gate.
///
/// An edge is a **claim a source published about a pair of nodes for a period**,
/// not a fact about the economy: `relation_kind` is the closed six-way vocabulary
/// of the profile contract (`CUSTOMER|SUPPLIER|PARTNER|COMPETITOR|STAKE|OTHER`,
/// direction from `src` to `dst`) and `source_relation_kind` keeps the source's
/// own token verbatim. A node is the source's own identifier, namespaced
/// (`gvkey:001690`, `cik:0000320193`, `nport_series:S000002277`,
/// `name:Hon Hai Precision`), and `*_instrument_id` is the symbol-master id only
/// when the master resolved it — an unresolved node keeps its edge, because a
/// named counterparty is data even without a listing.
///
/// `weight_raw` + `weight_scale` is the source's own number (a similarity score,
/// a share of net assets) as an exact decimal, never a float; `attrs_json` is
/// the normalized projection of the remaining source fields (accession, names,
/// filing dates) and `attrs_sha256` its digest. The availability triple is the
/// same as every canonical source dataset: when the source (or its release)
/// became public, never when the relationship began.
pub fn relations_schema() -> Schema {
    Schema::new(vec![
        Field::new("edge_id", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_edge_id", DataType::Utf8, false),
        Field::new("relation_kind", DataType::Utf8, false),
        Field::new("source_relation_kind", DataType::Utf8, true),
        Field::new("src_node", DataType::Utf8, false),
        // NULL = the symbol master did not resolve the node (yet).
        Field::new("src_instrument_id", DataType::Utf8, true),
        Field::new("dst_node", DataType::Utf8, false),
        Field::new("dst_instrument_id", DataType::Utf8, true),
        Field::new("period", DataType::Utf8, false),
        Field::new("weight_raw", DataType::Int64, true),
        Field::new("weight_scale", DataType::UInt8, true),
        Field::new("occurred_at_ns", DataType::Int64, true),
        Field::new("available_at_ns", DataType::Int64, true),
        Field::new("available_date", DataType::Date32, true),
        Field::new("availability_policy", DataType::Utf8, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
        Field::new("attrs_json", DataType::Utf8, false),
        Field::new("attrs_sha256", DataType::FixedSizeBinary(32), false),
        Field::new("quality", DataType::Utf8, false),
    ])
}

/// One company's breakdown of a metric (revenue, mostly) by a segment or
/// product member for one fiscal period, **as one filing stated it**
/// (`segments.v1`, `crate::canonical::SEGMENTS_DATASET`). Observation only: no
/// consumer weights a row before the promotion gate.
///
/// Two producers write it: KR DART business-report tables (`DISCLOSED_TABLE`,
/// the `사업의 내용` sales-by-product table) and US SEC XBRL dimensional facts
/// (`XBRL_DIMENSION`). `axis` and `member_raw` keep the filing's own words —
/// the XBRL axis and member QNames, or the KR table heading and the row's name
/// cells — and `segment_name` is the display name as written; nothing here maps
/// a member onto a sector taxonomy, because that mapping is a claim of ours and
/// not of the filing.
///
/// `value_raw` + `value_scale` is the stated amount as an exact decimal with its
/// `currency`; `share_raw` + `share_scale` is the percentage **exactly as the
/// filing prints it** (21.57% → `2157`, scale 2). A producer never computes a
/// share from two amounts: a derived ratio would look like a stated one, and
/// the filing's own rounding (or its own denominator) would be lost. A row
/// states at least one of the two.
///
/// The availability triple is the canonical one: a KR DART filing is
/// date-only (`available_date` + `NEXT_SESSION`), a SEC filing has its
/// acceptance instant (`EXACT`). `attrs_json` is the normalized projection of
/// the remaining source fields (table position, units as printed, context id)
/// and `attrs_sha256` its digest.
pub fn segments_schema() -> Schema {
    Schema::new(vec![
        Field::new("segment_row_id", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("filing_id", DataType::Utf8, false),
        Field::new("form", DataType::Utf8, false),
        Field::new("fiscal_kind", DataType::Utf8, false),
        Field::new("fiscal_start", DataType::Date32, false),
        Field::new("fiscal_end", DataType::Date32, false),
        Field::new("scope", DataType::Utf8, false),
        Field::new("basis", DataType::Utf8, false),
        Field::new("axis", DataType::Utf8, false),
        Field::new("member_raw", DataType::Utf8, false),
        Field::new("segment_name", DataType::Utf8, false),
        Field::new("metric_id", DataType::Utf8, false),
        // NULL = the filing states no amount for the member (a share-only row).
        Field::new("value_raw", DataType::Int64, true),
        Field::new("value_scale", DataType::UInt8, true),
        Field::new("currency", DataType::Utf8, true),
        // NULL = the filing prints no percentage; never filled by division.
        Field::new("share_raw", DataType::Int64, true),
        Field::new("share_scale", DataType::UInt8, true),
        Field::new("available_at_ns", DataType::Int64, true),
        Field::new("available_date", DataType::Date32, true),
        Field::new("availability_policy", DataType::Utf8, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
        Field::new("attrs_json", DataType::Utf8, false),
        Field::new("attrs_sha256", DataType::FixedSizeBinary(32), false),
        Field::new("quality", DataType::Utf8, false),
    ])
}

/// One source's statement of a per-session value of one instrument, beside
/// that session's bar (`daily_values.v1`, `crate::canonical` — the dataset's
/// rules and why it is keyed by the raw ticker).
pub fn daily_values_schema() -> Schema {
    Schema::new(vec![
        Field::new("value_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        // The raw ticker the `bars` dataset is keyed by (`id_scheme` = TICKER).
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("id_scheme", DataType::Utf8, false),
        // NULL until a point-in-time resolution exists.
        Field::new("permanent_id", DataType::Utf8, true),
        Field::new("session_date", DataType::Date32, false),
        Field::new("metric_id", DataType::Utf8, false),
        Field::new("source_metric_id", DataType::Utf8, false),
        Field::new("value_raw", DataType::Int64, false),
        Field::new("value_scale", DataType::UInt8, false),
        Field::new("currency", DataType::Utf8, false),
        Field::new("basis", DataType::Utf8, false),
        Field::new("volume", DataType::Int64, true),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("occurred_at_ns", DataType::Int64, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// One KR ticker's regular-session day as the setup and screen kernels read it
/// (`regular_session_values.v1`, `crate::canonical::REGULAR_SESSION_VALUES_DATASET` — why, the
/// derivations, and the point-in-time rule it shares with `daily_values`).
pub fn regular_session_values_schema() -> Schema {
    Schema::new(vec![
        Field::new("row_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        // The raw ticker the `bars` dataset is keyed by (`id_scheme` = TICKER).
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("id_scheme", DataType::Utf8, false),
        // NULL until a point-in-time resolution exists.
        Field::new("permanent_id", DataType::Utf8, true),
        Field::new("session_date", DataType::Date32, false),
        // The kernels' volume of the session, shares.
        Field::new("regular_volume", DataType::Int64, false),
        // Σ the regular minutes' turnover, NULL unless every one is stated.
        Field::new("regular_value", DataType::Int64, true),
        Field::new("value_scale", DataType::UInt8, false),
        Field::new("currency", DataType::Utf8, false),
        // PRE_AFTER_MARKET · REGULAR_MINUTES · DAILY_LESS_AFTER.
        Field::new("derivation", DataType::Utf8, false),
        // NULL on a REGULAR_MINUTES day written before the daily bar (the evening write).
        Field::new("daily_volume", DataType::Int64, true),
        // Σ regular + Σ after-close minutes − daily_volume, when both parts are known.
        Field::new("parts_gap", DataType::Int64, true),
        Field::new("regular_minutes", DataType::Int64, true),
        Field::new("extended_minutes", DataType::Int64, true),
        Field::new("rule", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("occurred_at_ns", DataType::Int64, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// One source's statement of a KR session by investor type for one instrument
/// (`investor_flows.v1`, `crate::canonical` — shape, units and acquisition).
/// Per group of `INVESTOR_FLOW_GROUPS`: `<group>_buy_qty` · `_sell_qty` (raw
/// shares) · `_buy_value` · `_sell_value` · `_net_value` (KRW), all nullable
/// (a blank source field is NULL, never 0).
pub fn investor_flows_schema() -> Schema {
    let mut fields = vec![
        Field::new("flow_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("id_scheme", DataType::Utf8, false),
        Field::new("permanent_id", DataType::Utf8, true),
        Field::new("session_date", DataType::Date32, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_request", DataType::Utf8, false),
        Field::new("source_value_unit", DataType::Utf8, false),
        Field::new("acquisition", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
    ];
    for group in crate::canonical::INVESTOR_FLOW_GROUPS {
        for field in crate::canonical::INVESTOR_FLOW_FIELDS {
            fields.push(Field::new(
                format!("{group}_{field}"),
                DataType::Int64,
                true,
            ));
        }
    }
    fields.extend([
        Field::new("occurred_at_ns", DataType::Int64, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ]);
    Schema::new(fields)
}

/// One fact-checked verdict on one session's close-ratio break of one
/// instrument (`break_verdicts.v1`, `crate::canonical::break_verdicts` — what a
/// verdict means to the price view, and its clocks).
pub fn break_verdicts_schema() -> Schema {
    Schema::new(vec![
        Field::new("verdict_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("ticker", DataType::Utf8, false),
        Field::new("id_resolved_at", DataType::Utf8, false),
        Field::new("session_date", DataType::Date32, false),
        Field::new("verdict", DataType::Utf8, false),
        Field::new("evidence_url", DataType::Utf8, false),
        Field::new("evidence_kind", DataType::Utf8, false),
        Field::new("evidence_summary", DataType::Utf8, false),
        Field::new("confidence", DataType::Utf8, false),
        Field::new("checker", DataType::Utf8, false),
        Field::new("notes", DataType::Utf8, true),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("checked_at_ns", DataType::Int64, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// One complete read of a KST day's DART filing list (`dart_list_receipts.v1`,
/// `crate::canonical::dart_list_receipts`): the types and pages read, DART's count, the clocks.
pub fn dart_list_receipts_schema() -> Schema {
    Schema::new(vec![
        Field::new("receipt_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("list_date", DataType::Date32, false),
        Field::new("list_types", DataType::Utf8, false),
        Field::new("pages", DataType::Int64, false),
        Field::new("rows_read", DataType::Int64, false),
        Field::new("total_count", DataType::Int64, false),
        Field::new("fetched_at_ns", DataType::Int64, false),
        Field::new("completed_at_ns", DataType::Int64, false),
        Field::new("source", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
    ])
}

/// What one SEC N-PORT filing reports for one issuer ticker, and an index row per filing
/// (`nport_contributions.v1`, `crate::canonical::NPORT_CONTRIBUTIONS_DATASET`, lead 6e
/// 2026-10-15): the parts the holdings aggregate as of an instant is summed from.
pub fn nport_contributions_schema() -> Schema {
    Schema::new(vec![
        Field::new("contribution_id", DataType::Utf8, false),
        Field::new("row_kind", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("accession", DataType::Utf8, false),
        Field::new("holder_key", DataType::Utf8, false),
        Field::new("series_id", DataType::Utf8, true),
        Field::new("holder_name", DataType::Utf8, true),
        Field::new("fund_instrument_id", DataType::Utf8, true),
        Field::new("net_assets_raw", DataType::Int64, true),
        Field::new("net_assets_scale", DataType::UInt8, true),
        Field::new("report_date", DataType::Date32, false),
        Field::new("filing_date", DataType::Date32, true),
        Field::new("ticker", DataType::Utf8, true),
        Field::new("instrument_id", DataType::Utf8, true),
        Field::new("holdings_n", DataType::Int64, false),
        Field::new("shares_raw", DataType::Int64, true),
        Field::new("shares_scale", DataType::UInt8, true),
        Field::new("shares_n", DataType::Int64, false),
        Field::new("value_raw", DataType::Int64, true),
        Field::new("value_scale", DataType::UInt8, true),
        Field::new("value_n", DataType::Int64, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
    ])
}

/// One SEC `submissions` read of one filer, per instrument it covers
/// (`sec_fetch_receipts.v1`, `crate::canonical::sec_fetch_receipts`, SB-54):
/// how far back `filings.recent` reached and whether pages were left unread.
pub fn sec_fetch_receipts_schema() -> Schema {
    Schema::new(vec![
        Field::new("receipt_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("ticker", DataType::Utf8, false),
        Field::new("cik", DataType::Int64, false),
        Field::new("fetched_at_ns", DataType::Int64, false),
        Field::new("recent_from_ns", DataType::Int64, true),
        Field::new("recent_count", DataType::Int64, false),
        Field::new("recent_truncated", DataType::Boolean, false),
        Field::new("since_date", DataType::Date32, false),
        Field::new("source", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
    ])
}

/// One instrument's regular-session volume at price for one session
/// (`volume_profiles.v1`, `crate::canonical::volume_profiles` — the grid, the
/// one list column and the clocks). `volumes` holds bin `first_bin + k` at
/// position `k`; its items are never NULL (the list field is declared
/// nullable only because that is Arrow's default list item field, so a
/// writer's list and the contract compare equal).
pub fn volume_profiles_schema() -> Schema {
    Schema::new(vec![
        Field::new("profile_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        // The raw ticker the `bars` dataset is keyed by (`id_scheme` = TICKER).
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("id_scheme", DataType::Utf8, false),
        Field::new("session_date", DataType::Date32, false),
        Field::new("bar_source", DataType::Utf8, false),
        Field::new("price_scale", DataType::UInt8, false),
        Field::new("bin_width", DataType::Int64, false),
        Field::new("first_bin", DataType::Int64, false),
        Field::new(
            "volumes",
            DataType::List(std::sync::Arc::new(Field::new_list_field(
                DataType::Int64,
                true,
            ))),
            false,
        ),
        Field::new("total_volume", DataType::Int64, false),
        Field::new("session_bars", DataType::UInt32, false),
        Field::new("first_bar_ns", DataType::Int64, false),
        Field::new("last_bar_ns", DataType::Int64, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// One instrument's regular-session volume delta for one session by one method
/// (`session_deltas.v1`, `crate::canonical::session_deltas` — the method and its
/// inputs, the signed volumes, the running path, the compared bar volume and the
/// clocks). Volumes are integer counts.
pub fn session_deltas_schema() -> Schema {
    Schema::new(vec![
        Field::new("delta_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        // The raw ticker the `bars` dataset is keyed by (`id_scheme` = TICKER).
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("id_scheme", DataType::Utf8, false),
        Field::new("session_date", DataType::Date32, false),
        Field::new("method", DataType::Utf8, false),
        Field::new("resolution", DataType::Utf8, false),
        Field::new("side_source", DataType::Utf8, false),
        Field::new("buy_volume", DataType::Int64, false),
        Field::new("sell_volume", DataType::Int64, false),
        Field::new("other_volume", DataType::Int64, false),
        Field::new("path_high", DataType::Int64, false),
        Field::new("path_low", DataType::Int64, false),
        Field::new("units", DataType::UInt32, false),
        Field::new("bars_volume", DataType::Int64, false),
        Field::new("first_unit_ns", DataType::Int64, false),
        Field::new("last_unit_ns", DataType::Int64, false),
        Field::new("rule", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// One option series' observation (`options_chain.v1`, `crate::canonical::options_chain` — the
/// series identity, the source and its observation, every value the source states as an exact
/// decimal at the row's one `decimal_scale`, the reason of every blank value and the clocks).
/// Volumes and open interest are integer contract counts.
pub fn options_chain_schema() -> Schema {
    Schema::new(vec![
        Field::new("row_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("underlying", DataType::Utf8, false),
        // The series id `<underlying>-<YYYYMM>-<C|P>-<strike>` (the logical key's instrument).
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("expiry_month", DataType::Utf8, false),
        Field::new("right", DataType::Utf8, false),
        Field::new("strike_milli", DataType::Int64, false),
        // The exchange's own option code as the source states it (KRX `ISU_CD`).
        Field::new("exchange_code", DataType::Utf8, true),
        Field::new("session_date", DataType::Date32, false),
        Field::new("source_id", DataType::Utf8, false),
        // A snapshot's instant; a daily row has none (the source names a date).
        Field::new("observed_at_ns", DataType::Int64, true),
        Field::new("decimal_scale", DataType::UInt8, false),
        Field::new("close_raw", DataType::Int64, true),
        Field::new("open_raw", DataType::Int64, true),
        Field::new("high_raw", DataType::Int64, true),
        Field::new("low_raw", DataType::Int64, true),
        Field::new("bid_raw", DataType::Int64, true),
        Field::new("ask_raw", DataType::Int64, true),
        Field::new("theoretical_raw", DataType::Int64, true),
        Field::new("iv_raw", DataType::Int64, true),
        Field::new("delta_raw", DataType::Int64, true),
        Field::new("gamma_raw", DataType::Int64, true),
        Field::new("vega_raw", DataType::Int64, true),
        Field::new("theta_raw", DataType::Int64, true),
        Field::new("rho_raw", DataType::Int64, true),
        Field::new("underlying_raw", DataType::Int64, true),
        Field::new("volume", DataType::Int64, true),
        Field::new("open_interest", DataType::Int64, true),
        Field::new("open_interest_change", DataType::Int64, true),
        // `column=CODE;…` — the reason of every blank value column, sorted by column.
        Field::new("null_reasons", DataType::Utf8, false),
        Field::new("source_revision", DataType::Utf8, false),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("ingested_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("supersedes", DataType::Utf8, true),
    ])
}

/// Durable decision transitions (`ARCHITECTURE.md` §8 event sourcing).
///
/// `ordering_seq` is the causal engine sequence; the four `pit_*` columns keep
/// the decision reconstructible from what was knowable at the time.
pub fn decisions_schema() -> Schema {
    Schema::new(vec![
        Field::new("decision_id", DataType::Utf8, false),
        Field::new("kind", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("scenario_id", DataType::Utf8, false),
        Field::new("scenario_revision", DataType::UInt32, false),
        Field::new("ordering_seq", DataType::UInt64, false),
        Field::new("pit_occurred_at_ns", DataType::Int64, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("pit_ingested_at_ns", DataType::Int64, false),
        Field::new("pit_decision_at_ns", DataType::Int64, false),
        Field::new("fingerprint", DataType::Utf8, false),
        Field::new("payload_json", DataType::Utf8, false),
    ])
}
