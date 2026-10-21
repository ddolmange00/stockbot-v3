//! Guard-expression input bindings: **identifier → the capability that produces
//! it** (`STRATEGY.md:155` static reject 미선언 capability 사용).
//!
//! `entry.can_arm` / `can_trigger` / `invalidate` are guard expressions. Their
//! grammar is closed by [`crate::eval`]; the compiler stages themselves still
//! interpret no operator. What stage 4 decides is narrower and is
//! exactly the frozen reject: **every name a guard reads must be data the
//! platform produces, declared by this package's `data_contract`.** This table
//! is the only place where a name becomes such data.
//!
//! Three rules keep the table from becoming an invented vocabulary:
//!
//! 1. every entry names its producer, the same standard
//!    [`crate::registry::capability`] holds itself to: a `rust/stock-data`
//!    kernel with its `file:line`, or — for the S-4b rows registered ahead of
//!    their kernels — the kernel file and symbol; for the four ACCUMULATE rows
//!    registered ahead of any producer (`registry::capability` module doc),
//!    the canonical sentence that defines the value and "none yet", so their
//!    capability is declared but never available. A **candidate-scoped** entry
//!    ([`InputSource::Scenario`]) is legitimately produced by a `stock-data`
//!    geometry kernel that the host applies to one candidate's frozen
//!    trigger, not by a per-instrument fact;
//! 2. the identifier is spelled after the producer's own output (a `Bar` field,
//!    a `compute_*` result, a `LevelZone` field, a published fact key), or
//!    after the legacy guard name that producer ports (`level_respect`,
//!    `trigger_level_break_intraday`), lower_snake_case;
//! 3. a feature is *not* listed here. A feature id is already a registry key,
//!    so an identifier equal to one binds to `FEATURE.<id>` by lookup
//!    ([`bind`]) and the feature registry stays the single source of truth.
//!
//! An identifier that is in neither place is [`Binding::Unbound`] and stage 4
//! refuses the package with [`crate::error::CompileError::UndeclaredInput`].
//! Inventing an entry to make a package compile is the failure this table
//! exists to prevent.

use stock_domain::arrow_schema::Timeframe;

use crate::registry::capability::{CapabilityId, CapabilityRegistry, FEATURE_FAMILY, OHLCV_FAMILY};

/// Expression words that are grammar, not data. Compared case-insensitively
/// because the canonical packages write `AND` / `OR` in upper case
/// (`strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml` `entry.can_arm`).
pub const RESERVED_WORDS: [&str; 5] = ["and", "or", "not", "true", "false"];

/// What a bound identifier reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputSource {
    /// A field of the OHLCV bar. The capability is `OHLCV.<TF>` for the
    /// timeframe the expression is evaluated on, never a fixed timeframe.
    Bar,
    /// A **candidate-scoped** input: binds exactly like [`InputSource::Bar`] —
    /// to `OHLCV.<TF>` of the expression's timeframe, which the package must
    /// declare — but it is not a field of the instrument's bar. The host
    /// evaluates it per candidate, from that timeframe's completed bars,
    /// against the candidate's own frozen trigger
    /// (`scenario.coordinates().entry()`) and its `ready_at_ns`, so two
    /// candidates of one instrument can read different values at one instant.
    Scenario,
    /// A capability id that fixes its own producer.
    Capability(&'static str),
}

/// Outcome of binding one identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    /// The identifier reads this capability, which the package must declare.
    Capability(CapabilityId),
    /// A bar field or a candidate-scoped input in an expression whose
    /// timeframe the package did not declare. Stage 4 cannot name a capability
    /// here, and it does not invent one: `EXPAND_DEFAULTS` already refuses an
    /// undeclared `entry.trigger_tf` ([`crate::expand`]), so such a package
    /// cannot compile either way.
    BarWithoutTimeframe,
    /// No producer answers to this name.
    Unbound,
}

/// Identifiers that name data a registered capability produces.
///
/// | identifier(s) | capability | producer |
/// |---|---|---|
/// | `open` `high` `low` `close` `volume` `turnover` | `OHLCV.<TF>` | `stock-data/src/bar.rs:22` `Bar` |
/// | `level_respect` `resistance_break` `trigger_level_break_intraday` | `OHLCV.<TF>`, candidate-scoped | `structure/breakout_geometry.rs` `level_respect` · `resistance_break` · `touched` + `trigger_level_break` (S-4b), applied per candidate by `stock-host` `composition/scan.rs` |
/// | `setup_arm` `setup_fire` `setup_needs_rvol` `setup_x_broken` | `OHLCV.D1`, candidate-scoped ([`SETUP_INPUTS`]) | `structure/playbook_entry.rs` (rule `playbook-entry.2026-10-21.1`) and `structure/setup_entry.rs` (rule `setup-entry.2026-10-21.1`, STR-31 §4), applied per candidate by `stock-host` `composition/scan.rs` |
/// | `mom_arm` `mom_fire` `mom_x_broken` | `OHLCV.<TF>`, candidate-scoped | `structure/playbook_entry.rs` `Rule::Mom` and `setup_entry::x_broken` (STR-32 PB-MOM, rule `playbook-entry.2026-10-13.1`), applied per candidate by `stock-host` `composition/scan.rs` |
/// | `setup_hold` | `OHLCV.D1`, candidate-scoped ([`SETUP_INPUTS`]) | none: retired with the T4 entry hold (FIX-1021 §2-3, 2026-10-21) — a published version's guard still reads it, and the host supplies `FALSE` |
/// | `rvol_band` `session_turnover` `tick_rvol` `turnover_floor` | `SESSION.ACTIVITY` | `intraday.rs` `SessionAccumulator` · `rvol_pace` · `rvol_band` (S-4b), published by `stock-host` `composition/derive.rs` |
/// | `swing_high` `swing_low` | `STRUCTURE.SWINGS` | `structure/swings.rs:149` `detect_swings`, `:24` `SwingKind` |
/// | `zone_lo` `zone_hi` `zone_role` | `STRUCTURE.ZONES` | `structure/level_map.rs:1169` `build_level_map`, `:769` `LevelZone`, `:746` `ZoneRole` |
/// | `trendline` | `STRUCTURE.TRENDLINES` | `structure/trendline.rs:382` `compute_trendlines` |
/// | `trend_state` | `REGIME.TREND` | `regime.rs:809` `compute_trend_state`, `:108` `TrendState` |
/// | `market_posture` | `REGIME.POSTURE` | `regime.rs:885` `compute_market_posture`, `:185` `Posture` |
/// | `volatility_state` | `REGIME.VOLATILITY` | `regime.rs:1146` `compute_volatility_state`, `:285` `VolatilityState` |
/// | `composite_regime` | `REGIME.COMPOSITE` | `regime.rs:1230` `compute_composite_regime` |
/// | `kr_flow_state` | `REGIME.KR_FLOW` | `regime.rs:1305` `compute_kr_flow_state`, `:333` `FlowState` |
/// | `session_state` | `CALENDAR.SESSION` | `calendar/session.rs:410` `session_state_at` |
/// | `trading_days` | `CALENDAR.TRADING_DAYS` | `calendar/trading_days.rs:71` `trading_days_between` |
/// | `breadth_internals` | `BREADTH.INTERNALS` | `breadth.rs:1091` `compute_breadth_internals` |
/// | `sector_rs` | `SECTOR_RS.MAP` | `sector_rs.rs:251` `compute_sector_rs_map` |
/// | `residual_momentum` | `FACTOR.RESIDUAL_MOMENTUM` | `factor.rs:1179` `compute_residual_momentum_map` |
/// | `dynamic_momentum` | `FACTOR.DYNAMIC_MOMENTUM` | `factor.rs:1328` `compute_dynamic_momentum_map` |
/// | `market_risk` | `FACTOR.MARKET_RISK` | `factor.rs:1392` `compute_market_risk` |
/// | `event_window` | `EVENT.WINDOWS` | `event_windows.rs:984` `active_event_windows` |
/// | `bar_quality` | `QUALITY.BARS` | `quality.rs:309` `check_quality` |
/// | `daily_series_integrity` | `INTEGRITY.DAILY_SERIES` | `integrity.rs:417` `daily_series_integrity` |
/// | `market_direction_gate` | `BENCHMARK.MA50_MA200` | the market benchmark's completed `D1` closes (`STRATEGY.md` §7-2), published by `stock-host` `composition/derive_acc.rs` |
/// | `hidden_gem_grade` | `HIDDEN_GEM.GRADE` | `STRATEGY.md` §3-2 graded by `accumulate.rs`, published by `stock-host` `composition/derive_acc.rs` |
/// | `promoted_from_swing` | `PROMOTION.SWING_TO_ACCUMULATE` | none yet — `STRATEGY.md` §7-3 |
/// | `next_tranche_due` | `ACCUMULATION.TRANCHE_DUE` | `STRATEGY.md` §7-2 weekly tranches, `accumulate/tranche.rs`, published by `stock-host` `composition/derive_acc.rs` |
/// | `thesis_invalidation` | `THESIS.INVALIDATION` | `STRATEGY.md` §7-2 exit reason ①, `accumulate/thesis.rs`, published by `stock-host` `composition/derive_acc.rs` |
///
/// The candidate-scoped rows read the latest completed bar of the trigger
/// timeframe against the candidate's frozen trigger `T`: `level_respect` is
/// `close >= T × 1.001` (the legacy 0.1 % breakout buffer, without the legacy
/// support fallback — `stockbot/entry/activation/conditions.py:196-252`),
/// `resistance_break` is `close >= T`, and `trigger_level_break_intraday` is
/// `close < T × 0.995` (the legacy 0.5 % buffer,
/// `stockbot/scenario/invalidation.py:577-598`) once some completed bar since
/// the candidate's `ready_at_ns` has touched `high >= T` — before that touch it
/// is `FALSE` with the bar's quality, never missing, as the legacy queue
/// suppresses it pre-touch (`stockbot/entry/band_advance.py:134-181`).
///
/// The `setup_*` rows are a setup candidate's entry kernel
/// (`plan/impl/STR-31-setups.md` §4 table, `stock_data::structure::setup_entry`),
/// read against the candidate's frozen `E` (`scenario.coordinates().entry()`),
/// `X` (`structure_floor()`), `H` (`stop()`), its pair's timing (its structural
/// scope) and its `ready_at_ns`: `setup_arm` and `setup_fire` are the playbook
/// table's (a resting limit at `E` for PB-PULL · PB-RET · PB-REV · PB-BRK-PB, a
/// print at `E` for PB-BRK — FIX-1021 §2-2) or the timing's arm and fire
/// conditions, `setup_needs_rvol` is `TRUE` for a T2 pair only, and
/// `setup_x_broken` is a completed D1 close under
/// `X × (1 − invalidation_confirm_buffer_bps)`, a D1 low or a price-lane low at
/// or under `H` since `ready_at_ns`. They bind on the `OHLCV.D1` every setup
/// rule requires (`registry::policy::DiscoveryRule::required_capabilities`):
/// the intraday lanes they read are readings, not required capabilities. `setup_needs_rvol`
/// is a constant of the pair, so the host supplies it `HEALTHY` whatever the
/// bars' quality: a missing one leaves `NOT setup_needs_rvol` undecided, and with
/// it every non-T2 guard written `… AND (NOT setup_needs_rvol OR …)`.
///
/// The `SESSION.ACTIVITY` rows are one fact's keys: `tick_rvol` is the
/// regular-session RVOL pace
/// (`stockbot/strategies/signals/specialists/intraday_signals.py:430-458`),
/// `rvol_band` its band code (absent while the RVOL is unknown),
/// `session_turnover` the session's summed turnover and `turnover_floor` the
/// market's turnover floor. The bar field `turnover` stays one bar's value.
///
/// Sorted by identifier so a reader can find a name and a duplicate is visible.
pub const BINDINGS: [(&str, InputSource); 47] = [
    ("bar_quality", InputSource::Capability("QUALITY.BARS")),
    (
        "breadth_internals",
        InputSource::Capability("BREADTH.INTERNALS"),
    ),
    ("close", InputSource::Bar),
    (
        "composite_regime",
        InputSource::Capability("REGIME.COMPOSITE"),
    ),
    (
        "daily_series_integrity",
        InputSource::Capability("INTEGRITY.DAILY_SERIES"),
    ),
    (
        "dynamic_momentum",
        InputSource::Capability("FACTOR.DYNAMIC_MOMENTUM"),
    ),
    ("event_window", InputSource::Capability("EVENT.WINDOWS")),
    (
        "hidden_gem_grade",
        InputSource::Capability("HIDDEN_GEM.GRADE"),
    ),
    ("high", InputSource::Bar),
    ("kr_flow_state", InputSource::Capability("REGIME.KR_FLOW")),
    ("level_respect", InputSource::Scenario),
    ("low", InputSource::Bar),
    (
        "market_direction_gate",
        InputSource::Capability("BENCHMARK.MA50_MA200"),
    ),
    ("market_posture", InputSource::Capability("REGIME.POSTURE")),
    ("market_risk", InputSource::Capability("FACTOR.MARKET_RISK")),
    ("mom_arm", InputSource::Scenario),
    ("mom_fire", InputSource::Scenario),
    ("mom_x_broken", InputSource::Scenario),
    (
        "next_tranche_due",
        InputSource::Capability("ACCUMULATION.TRANCHE_DUE"),
    ),
    ("open", InputSource::Bar),
    (
        "promoted_from_swing",
        InputSource::Capability("PROMOTION.SWING_TO_ACCUMULATE"),
    ),
    (
        "residual_momentum",
        InputSource::Capability("FACTOR.RESIDUAL_MOMENTUM"),
    ),
    ("resistance_break", InputSource::Scenario),
    ("rvol_band", InputSource::Capability("SESSION.ACTIVITY")),
    ("sector_rs", InputSource::Capability("SECTOR_RS.MAP")),
    ("session_state", InputSource::Capability("CALENDAR.SESSION")),
    (
        "session_turnover",
        InputSource::Capability("SESSION.ACTIVITY"),
    ),
    ("setup_arm", InputSource::Scenario),
    ("setup_fire", InputSource::Scenario),
    ("setup_hold", InputSource::Scenario),
    ("setup_needs_rvol", InputSource::Scenario),
    ("setup_x_broken", InputSource::Scenario),
    ("swing_high", InputSource::Capability("STRUCTURE.SWINGS")),
    ("swing_low", InputSource::Capability("STRUCTURE.SWINGS")),
    (
        "thesis_invalidation",
        InputSource::Capability("THESIS.INVALIDATION"),
    ),
    ("tick_rvol", InputSource::Capability("SESSION.ACTIVITY")),
    (
        "trading_days",
        InputSource::Capability("CALENDAR.TRADING_DAYS"),
    ),
    ("trend_state", InputSource::Capability("REGIME.TREND")),
    ("trendline", InputSource::Capability("STRUCTURE.TRENDLINES")),
    ("trigger_level_break_intraday", InputSource::Scenario),
    ("turnover", InputSource::Bar),
    (
        "turnover_floor",
        InputSource::Capability("SESSION.ACTIVITY"),
    ),
    (
        "volatility_state",
        InputSource::Capability("REGIME.VOLATILITY"),
    ),
    ("volume", InputSource::Bar),
    ("zone_hi", InputSource::Capability("STRUCTURE.ZONES")),
    ("zone_lo", InputSource::Capability("STRUCTURE.ZONES")),
    ("zone_role", InputSource::Capability("STRUCTURE.ZONES")),
];

/// Whether `word` is grammar rather than a data name (case-insensitive).
pub fn is_reserved(word: &str) -> bool {
    RESERVED_WORDS
        .iter()
        .any(|reserved| word.eq_ignore_ascii_case(reserved))
}

/// The table entry for `identifier`, if there is one.
pub fn source(identifier: &str) -> Option<InputSource> {
    BINDINGS
        .iter()
        .find(|(name, _)| *name == identifier)
        .map(|(_, source)| *source)
}

/// Binds one identifier to the capability it reads.
///
/// `timeframe` is the timeframe the expression is evaluated on; `None` means the
/// package did not declare one, which is [`Binding::BarWithoutTimeframe`] for a
/// bar field or a candidate-scoped input and irrelevant for everything else.
///
/// The `FEATURE.<id>` fallback is a registry lookup, not a second table: the
/// feature registry decides what feature ids exist
/// (`crate::registry::capability::BUILTIN_FEATURES`), so this function cannot
/// bind a feature the platform does not produce.
pub fn bind(
    identifier: &str,
    timeframe: Option<Timeframe>,
    registry: &CapabilityRegistry,
) -> Binding {
    match source(identifier) {
        Some(InputSource::Bar | InputSource::Scenario) => match timeframe {
            Some(tf) => Binding::Capability(CapabilityId(format!("{OHLCV_FAMILY}.{}", tf.code()))),
            None => Binding::BarWithoutTimeframe,
        },
        Some(InputSource::Capability(id)) => Binding::Capability(CapabilityId(id.to_owned())),
        None => {
            let feature = CapabilityId(format!("{FEATURE_FAMILY}.{identifier}"));
            if registry.get(&feature).is_some() {
                Binding::Capability(feature)
            } else {
                Binding::Unbound
            }
        }
    }
}

/// A setup pair's candidate-scoped kernels (FIX-1021 §2-5, 2026-10-21): they bind on
/// `OHLCV.D1`, which every setup rule requires — the kernels read their intraday lanes themselves
/// (a resting limit at `E` needs none), so no minute bar is a required capability of a setup
/// entry and a missing one never makes the candidate `DATA_NOT_READY`.
pub const SETUP_INPUTS: [&str; 5] = [
    "setup_arm",
    "setup_fire",
    "setup_hold",
    "setup_needs_rvol",
    "setup_x_broken",
];

/// The candidate-scoped price conditions of PB-MOM (STR-32 WP2): they read the
/// package's `entry.price_tf` when it declares one.
pub const PRICE_INPUTS: [&str; 2] = ["mom_arm", "mom_fire"];

/// [`bind`] for an entry guard: a [`SETUP_INPUTS`] identifier binds on `D1`, a
/// [`PRICE_INPUTS`] one on `price_tf` when declared, every other one on
/// `trigger_tf`.
pub fn bind_entry(
    identifier: &str,
    trigger_tf: Option<Timeframe>,
    price_tf: Option<Timeframe>,
    registry: &CapabilityRegistry,
) -> Binding {
    let timeframe = if SETUP_INPUTS.contains(&identifier) {
        Some(Timeframe::D1)
    } else if PRICE_INPUTS.contains(&identifier) {
        price_tf.or(trigger_tf)
    } else {
        trigger_tf
    };
    bind(identifier, timeframe, registry)
}

/// Every identifier in `expression`, in source order, duplicates included.
///
/// This is lexing, not parsing: the compiler still does not interpret the
/// grammar's operators. Skipped are string literals (`'…'`, `"…"`), numbers —
/// including an exponent or a unit suffix, so `2.0` and `1e5` contribute
/// nothing — and the [`RESERVED_WORDS`]. Everything else that looks like a name
/// is a name.
pub fn identifiers(expression: &str) -> Vec<&str> {
    let bytes = expression.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\'' | b'"' => {
                let quote = byte;
                index += 1;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                // Past the closing quote, or at the end for an unterminated one.
                index = index.saturating_add(1);
            }
            b'0'..=b'9' => {
                // A numeric literal owns its whole alphanumeric run, so no
                // exponent or suffix is mistaken for a name.
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric()
                        || bytes[index] == b'_'
                        || bytes[index] == b'.')
                {
                    index += 1;
                }
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                let word = &expression[start..index];
                if !is_reserved(word) {
                    found.push(word);
                }
            }
            _ => index += 1,
        }
    }
    found
}
