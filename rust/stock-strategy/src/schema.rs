//! Stage 2 — schema validation against `strategies/schema/strategy_package.v1.json`.
//!
//! The pass walks the parsed table section by section rather than parsing
//! serde's error text, so every refusal carries its own diagnostic instead of
//! one collapsed message. The derived `deny_unknown_fields` shapes in [`crate::ir`]
//! stay authoritative for the wire format; `golden_schema.rs` asserts that this
//! pass and those derives accept exactly the same documents.
//!
//! Diagnostics distinguish missing fields, enum vocabulary, value constraints,
//! array cardinality and empty open bodies. InvalidEnum is reserved for unknown
//! enum codes; wrong types and numeric/string bounds are InvalidValue.
//!
//! Enum vocabularies come from `stock_domain`'s `from_code`; this file keeps no
//! second copy of a value list. Section and key names mirror the schema, which
//! is the only place they are declared.
//!
//! `scenario.coordinates.stop` / `target` keep the authoring `"NONE"` sentinel
//! as a plain string here. Mapping it to JSON null is expansion's work.

use stock_domain::arrow_schema::Timeframe;
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::scenario::{Horizon, InvalidationKind};
use toml::Value;

use crate::error::CompileError;
use crate::ir::{
    EntryAccel, OpenSection, ParsedSource, RawCapabilityRequirement, RawCapitalPolicy,
    RawCoordinates, RawDataContract, RawDiscovery, RawEntry, RawIdentity, RawInvalidation,
    RawPackage, RawScenario, RawUnknownPolicy,
};
use crate::policy_params::EntryHold;

/// The ten required top-level sections, in schema order.
pub const SECTIONS: [&str; 10] = [
    "identity",
    "data_contract",
    "discovery",
    "scenario",
    "entry",
    "capital_policy",
    "position_policy",
    "exit_policy",
    "execution_requirements",
    "validation_contract",
];

/// Sections whose keys are fully declared (`additionalProperties: false`).
pub const CLOSED_SECTIONS: [&str; 6] = [
    "identity",
    "data_contract",
    "discovery",
    "scenario",
    "entry",
    "capital_policy",
];

/// Sections open at the schema layer: version plus body keys this stage does
/// not type. In the JSON Schema, `execution_requirements` and
/// `validation_contract` are `open_policy_section` (`x-open-until: "S8 C"`);
/// `position_policy` and `exit_policy` are `compiler_closed_policy_section`,
/// whose grammar the compiler applies one layer up ([`crate::policy_params`]).
pub const OPEN_SECTIONS: [&str; 4] = [
    "position_policy",
    "exit_policy",
    "execution_requirements",
    "validation_contract",
];

/// Declared keys of each closed table, copied from the schema's `properties`.
/// `golden_schema.rs` compares every list below with its schema definition, so
/// a key added to the schema and not here fails the build rather than silently
/// becoming an `UnknownKey`.
pub const IDENTITY_KEYS: &[&str] = &["strategy_id", "version"];
pub const DATA_CONTRACT_KEYS: &[&str] = &["required", "optional", "forbidden", "unknown_policy"];
pub const UNKNOWN_POLICY_KEYS: &[&str] = &["on_required_missing", "on_optional_missing"];
pub const CAPABILITY_REQUIREMENT_KEYS: &[&str] = &[
    "capability",
    "timeframe",
    "warmup_bars",
    "max_staleness_ms",
    "authority",
    "trigger",
];
pub const DISCOVERY_KEYS: &[&str] = &[
    "discovery_axis",
    "primary_tf",
    "context_tf",
    "trigger_tf",
    "policy_ref",
];
pub const SCENARIO_KEYS: &[&str] = &[
    "horizon",
    "coordinates",
    "entry_opportunities",
    "invalidation",
    "policy_refs",
    "policy_version",
    "score_policy_ref",
];
pub const COORDINATES_KEYS: &[&str] = &["entry", "stop", "target", "wait_label", "expiry"];
pub const INVALIDATION_KEYS: &[&str] = &["kind", "spec", "markets", "markets_setups"];
/// The one invalidation spec a `markets` scope may sit on (OVERHAUL-1103 O-27): the close-confirmed
/// break of `X` (`STRATEGY.md` §4-1 → EXIT_BY_AVG). The hard stop and the event invalidation are
/// protective and judged in every market.
pub const CLOSE_BREAK_SPEC: &str = "invalidation_line_close_break";
pub const ENTRY_KEYS: &[&str] = &[
    "can_arm",
    "can_trigger",
    "invalidate",
    "trigger_tf",
    "eligible_families",
    "price_tf",
    "confirm_tf",
    "t4_hold",
    "t4_hold_zone_atr",
    "accel_drop_atr",
    "accel_window_s",
    "accel_turnover_x",
    "stock_grades",
    "d3_filter_markets",
];
/// `capital_policy` is a tagged `oneOf`; each branch declares its own keys.
pub const CAPITAL_RISK_BASED_KEYS: &[&str] = &[
    "kind",
    "risk_budget_policy_ref",
    "tranche_policy_ref",
    "loss_definition_ref",
];
pub const CAPITAL_TARGET_WEIGHT_KEYS: &[&str] =
    &["kind", "target_weight_bps", "accumulation_plan_ref"];
pub const CAPITAL_FIXED_NOTIONAL_KEYS: &[&str] = &["kind", "notional_policy_ref"];

/// Label for the document root in `UnknownKey`, matching the schema title.
const ROOT: &str = "strategy_package.v1";

/// Validates one parsed document and returns the schema-shaped authoring data.
pub fn schema_validate(source: &ParsedSource) -> Result<RawPackage, CompileError> {
    let root = &source.table;
    for key in root.keys() {
        if !SECTIONS.contains(&key.as_str()) {
            return Err(CompileError::UnknownKey {
                section: ROOT.to_owned(),
                key: key.clone(),
            });
        }
    }
    let identity = identity(section(root, "identity")?)?;
    let data_contract = data_contract(section(root, "data_contract")?)?;
    let discovery = discovery(section(root, "discovery")?)?;
    let scenario = scenario(section(root, "scenario")?)?;
    let entry = entry(section(root, "entry")?)?;
    let capital_policy = capital_policy(section(root, "capital_policy")?)?;
    let position_policy = open_section(root, "position_policy")?;
    let exit_policy = open_section(root, "exit_policy")?;
    let execution_requirements = open_section(root, "execution_requirements")?;
    let validation_contract = open_section(root, "validation_contract")?;
    Ok(RawPackage {
        identity,
        data_contract,
        discovery,
        scenario,
        entry,
        capital_policy,
        position_policy,
        exit_policy,
        execution_requirements,
        validation_contract,
    })
}

fn identity(table: &toml::Table) -> Result<RawIdentity, CompileError> {
    const SECTION: &str = "identity";
    reject_unknown(table, SECTION, IDENTITY_KEYS)?;
    Ok(RawIdentity {
        strategy_id: require_string(table, SECTION, "strategy_id")?,
        version: require_string(table, SECTION, "version")?,
    })
}

fn data_contract(table: &toml::Table) -> Result<RawDataContract, CompileError> {
    const SECTION: &str = "data_contract";
    reject_unknown(table, SECTION, DATA_CONTRACT_KEYS)?;
    let required = requirements(table, SECTION, "required")?
        .ok_or_else(|| missing_field(SECTION, "required"))?;
    let optional = requirements(table, SECTION, "optional")?;
    let forbidden = string_array(table, SECTION, "forbidden")?;
    let unknown_policy = unknown_policy(
        nested(table, SECTION, "unknown_policy")?
            .ok_or_else(|| missing_field(SECTION, "unknown_policy"))?,
    )?;
    Ok(RawDataContract {
        required,
        optional,
        forbidden,
        unknown_policy,
    })
}

fn unknown_policy(table: &toml::Table) -> Result<RawUnknownPolicy, CompileError> {
    const SECTION: &str = "data_contract.unknown_policy";
    reject_unknown(table, SECTION, UNKNOWN_POLICY_KEYS)?;
    Ok(RawUnknownPolicy {
        on_required_missing: require_string(table, SECTION, "on_required_missing")?,
        on_optional_missing: optional_string(table, SECTION, "on_optional_missing")?,
    })
}

fn requirements(
    table: &toml::Table,
    section: &str,
    field: &str,
) -> Result<Option<Vec<RawCapabilityRequirement>>, CompileError> {
    let Some(values) = array(table, section, field)? else {
        return Ok(None);
    };
    let mut items = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let path = format!("{section}.{field}[{index}]");
        let item = value
            .as_table()
            .ok_or_else(|| invalid_value(&path, String::new(), value, "type = object"))?;
        reject_unknown(item, &path, CAPABILITY_REQUIREMENT_KEYS)?;
        items.push(RawCapabilityRequirement {
            capability: require_string(item, &path, "capability")?,
            timeframe: optional_enum(item, &path, "timeframe", Timeframe::from_code)?,
            warmup_bars: optional_integer(item, &path, "warmup_bars", u32::MAX.into())?
                .map(|bars| u32::try_from(bars).unwrap_or(u32::MAX)),
            max_staleness_ms: optional_integer(item, &path, "max_staleness_ms", i64::MAX)?,
            authority: optional_enum(item, &path, "authority", DataAuthority::from_code)?,
            trigger: optional_enum(item, &path, "trigger", DataTrigger::from_code)?,
        });
    }
    Ok(Some(items))
}

/// `policy_ref` is optional and typed like every other `policy_ref`
/// (`$defs/policy_ref`: a non-empty string). Whether it names a registered
/// discovery policy is stage 3's question, not this one's.
fn discovery(table: &toml::Table) -> Result<RawDiscovery, CompileError> {
    const SECTION: &str = "discovery";
    reject_unknown(table, SECTION, DISCOVERY_KEYS)?;
    Ok(RawDiscovery {
        discovery_axis: require_enum(table, SECTION, "discovery_axis", DiscoveryAxis::from_code)?,
        primary_tf: require_enum(table, SECTION, "primary_tf", Timeframe::from_code)?,
        context_tf: enum_array(table, SECTION, "context_tf", Timeframe::from_code, false)?,
        trigger_tf: enum_array(table, SECTION, "trigger_tf", Timeframe::from_code, false)?,
        policy_ref: optional_string(table, SECTION, "policy_ref")?,
    })
}

fn scenario(table: &toml::Table) -> Result<RawScenario, CompileError> {
    const SECTION: &str = "scenario";
    reject_unknown(table, SECTION, SCENARIO_KEYS)?;
    let horizon = require_enum(table, SECTION, "horizon", Horizon::from_code)?;
    let coordinates = coordinates(
        nested(table, SECTION, "coordinates")?
            .ok_or_else(|| missing_field(SECTION, "coordinates"))?,
    )?;
    let entry_opportunities = string_array(table, SECTION, "entry_opportunities")?;
    let invalidation =
        invalidations(table, SECTION)?.ok_or_else(|| missing_field(SECTION, "invalidation"))?;
    let policy_refs = string_array(table, SECTION, "policy_refs")?;
    Ok(RawScenario {
        horizon,
        coordinates,
        entry_opportunities,
        invalidation,
        policy_refs,
        policy_version: require_string(table, SECTION, "policy_version")?,
        score_policy_ref: optional_string(table, SECTION, "score_policy_ref")?,
    })
}

fn coordinates(table: &toml::Table) -> Result<RawCoordinates, CompileError> {
    const SECTION: &str = "scenario.coordinates";
    reject_unknown(table, SECTION, COORDINATES_KEYS)?;
    Ok(RawCoordinates {
        entry: require_string(table, SECTION, "entry")?,
        stop: require_string(table, SECTION, "stop")?,
        target: require_string(table, SECTION, "target")?,
        wait_label: require_string(table, SECTION, "wait_label")?,
        expiry: require_string(table, SECTION, "expiry")?,
    })
}

fn invalidations(
    table: &toml::Table,
    section: &str,
) -> Result<Option<Vec<RawInvalidation>>, CompileError> {
    let Some(values) = array(table, section, "invalidation")? else {
        return Ok(None);
    };
    if values.is_empty() {
        return Err(empty_array(section, "invalidation"));
    }
    let mut items = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let path = format!("{section}.invalidation[{index}]");
        let item = value
            .as_table()
            .ok_or_else(|| invalid_value(&path, String::new(), value, "type = object"))?;
        reject_unknown(item, &path, INVALIDATION_KEYS)?;
        let spec = require_string(item, &path, "spec")?;
        // OVERHAUL-1103 O-27 (정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"): the markets
        // the close break is judged in; on the close break alone (the protective ones are never
        // scoped off).
        let markets = market_codes(item, &path, "markets")?;
        if markets.is_some() && spec != CLOSE_BREAK_SPEC {
            return Err(CompileError::InvalidValue {
                section: path.clone(),
                field: "markets".to_owned(),
                value: spec,
                constraint: format!("markets only on spec = \"{CLOSE_BREAK_SPEC}\""),
            });
        }
        // OVERHAUL-1103 O-27 (lead 11-04 11:4x): the setups that scope binds — only beside it.
        let markets_setups = string_codes(item, &path, "markets_setups")?;
        if markets_setups.is_some() && markets.is_none() {
            return Err(CompileError::InvalidValue {
                section: path.clone(),
                field: "markets_setups".to_owned(),
                value: spec,
                constraint: "markets_setups only beside markets".to_owned(),
            });
        }
        items.push(RawInvalidation {
            kind: require_enum(item, &path, "kind", InvalidationKind::from_code)?,
            spec,
            markets,
            markets_setups,
        });
    }
    Ok(Some(items))
}

fn entry(table: &toml::Table) -> Result<RawEntry, CompileError> {
    const SECTION: &str = "entry";
    reject_unknown(table, SECTION, ENTRY_KEYS)?;
    let eligible_families =
        enum_array(table, SECTION, "eligible_families", Family::from_code, true)?;
    if let Some(families) = &eligible_families {
        for (index, family) in families.iter().enumerate() {
            if families[..index].contains(family) {
                return Err(CompileError::InvalidValue {
                    section: SECTION.to_owned(),
                    field: "eligible_families".to_owned(),
                    value: family.code().to_owned(),
                    constraint: "uniqueItems = true".to_owned(),
                });
            }
        }
    }
    Ok(RawEntry {
        can_arm: require_string(table, SECTION, "can_arm")?,
        can_trigger: require_string(table, SECTION, "can_trigger")?,
        invalidate: optional_string(table, SECTION, "invalidate")?,
        trigger_tf: optional_enum(table, SECTION, "trigger_tf", Timeframe::from_code)?,
        eligible_families,
        price_tf: optional_enum(table, SECTION, "price_tf", Timeframe::from_code)?,
        confirm_tf: optional_enum(table, SECTION, "confirm_tf", Timeframe::from_code)?,
        t4_hold: optional_hold(table, SECTION)?,
        t4_hold_zone_atr_ppm: hold_zone(table, SECTION)?,
        accel: accel(table, SECTION)?,
        stock_grades: stock_grades(table, SECTION)?,
        d3_filter_markets: d3_filter_markets(table, SECTION)?,
    })
}

/// `entry.d3_filter_markets` (OVERHAUL-1103 O-18, 정민님 2026-11-03 23:0x "D3 유지 · 3년 고점 대비 −54 %
/// 초과 하락 또는 영업이익 적자면 신규 진입 없음"): the markets (`KR` `US`) in which a new entry on the
/// package's `D3_DOWNTREND_SUPPORT_LADDER` pair reads the D3 filter — a non-empty array, each market
/// once; absent = no D3 filter (the versions published before the rule).
fn d3_filter_markets(
    table: &toml::Table,
    section: &str,
) -> Result<Option<Vec<String>>, CompileError> {
    market_codes(table, section, "d3_filter_markets")
}

/// A non-empty array of strings `field` of `table`, each once; absent = `None`
/// (`scenario.invalidation[].markets_setups` O-27 — the setups are checked against the package's
/// discovery pairs where the package is checked whole, `registry::policy::check_discovery_fit`).
fn string_codes(
    table: &toml::Table,
    section: &str,
    field: &'static str,
) -> Result<Option<Vec<String>>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| invalid_value(section, field.to_owned(), value, "a non-empty array"))?;
    let mut codes: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let code = item
            .as_str()
            .filter(|code| !code.is_empty())
            .ok_or_else(|| invalid_value(section, field.to_owned(), item, "type = string"))?;
        if codes.iter().any(|held| held == code) {
            return Err(CompileError::InvalidValue {
                section: section.to_owned(),
                field: field.to_owned(),
                value: code.to_owned(),
                constraint: "uniqueItems = true".to_owned(),
            });
        }
        codes.push(code.to_owned());
    }
    Ok(Some(codes))
}

/// A market-code array `field` of `table` (`KR` `US`): non-empty, each market once; absent = `None`
/// (`entry.d3_filter_markets` O-18, `scenario.invalidation[].markets` O-27).
fn market_codes(
    table: &toml::Table,
    section: &str,
    field: &'static str,
) -> Result<Option<Vec<String>>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| invalid_value(section, field.to_owned(), value, "a non-empty array"))?;
    let mut markets: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let code = item
            .as_str()
            .ok_or_else(|| invalid_value(section, field.to_owned(), item, "type = string"))?;
        if !matches!(code, "KR" | "US") {
            return Err(CompileError::InvalidEnum {
                field: join(section, field),
                value: code.to_owned(),
            });
        }
        if markets.iter().any(|held| held == code) {
            return Err(CompileError::InvalidValue {
                section: section.to_owned(),
                field: field.to_owned(),
                value: code.to_owned(),
                constraint: "uniqueItems = true".to_owned(),
            });
        }
        markets.push(code.to_owned());
    }
    Ok(Some(markets))
}

/// `entry.stock_grades` (정민님 2026-10-28 "S,A급 종목 골라서 들어가게 하자 … B등급은 굳이"): the stock
/// grades (`playbook::profile::StockGrade` codes `S` `A` `B` `C`) a new entry is admitted at — a
/// non-empty array, each code once; absent = no stock grade gate.
fn stock_grades(table: &toml::Table, section: &str) -> Result<Option<Vec<String>>, CompileError> {
    const FIELD: &str = "stock_grades";
    let Some(value) = table.get(FIELD) else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| invalid_value(section, FIELD.to_owned(), value, "a non-empty array"))?;
    let mut grades: Vec<String> = Vec::with_capacity(items.len());
    for item in items {
        let code = item
            .as_str()
            .ok_or_else(|| invalid_value(section, FIELD.to_owned(), item, "type = string"))?;
        if crate::playbook::profile::StockGrade::from_code(code).is_none() {
            return Err(CompileError::InvalidEnum {
                field: join(section, FIELD),
                value: code.to_owned(),
            });
        }
        if grades.iter().any(|held| held == code) {
            return Err(CompileError::InvalidValue {
                section: section.to_owned(),
                field: FIELD.to_owned(),
                value: code.to_owned(),
                constraint: "uniqueItems = true".to_owned(),
            });
        }
        grades.push(code.to_owned());
    }
    Ok(Some(grades))
}

/// `entry.accel_drop_atr` · `accel_window_s` · `accel_turnover_x` (FIX-1021 §2-3): one
/// declaration — all three or none. The fall is an ATR multiple `0 < v <= 10` and the turnover a
/// multiple `0 < v <= 100`, read exactly as ppm (`policy_params` "Exact values"); the window whole
/// seconds `1..=3600`.
fn accel(table: &toml::Table, section: &str) -> Result<Option<EntryAccel>, CompileError> {
    const DROP: &str = "accel_drop_atr";
    const WINDOW: &str = "accel_window_s";
    const TURNOVER: &str = "accel_turnover_x";
    let declared = (table.get(DROP), table.get(WINDOW), table.get(TURNOVER));
    let (drop, window, turnover) = match declared {
        (None, None, None) => return Ok(None),
        (Some(drop), Some(window), Some(turnover)) => (drop, window, turnover),
        _ => {
            return Err(CompileError::DefaultExpansionAmbiguous(
                "entry.accel_drop_atr, entry.accel_window_s and entry.accel_turnover_x are \
                 declared together or not at all"
                    .to_owned(),
            ));
        }
    };
    let window_s = window
        .as_integer()
        .filter(|seconds| (1..=3_600).contains(seconds))
        .and_then(|seconds| u32::try_from(seconds).ok())
        .ok_or_else(|| {
            invalid_value(
                section,
                WINDOW.to_owned(),
                window,
                "type = integer, 1 <= value <= 3600",
            )
        })?;
    Ok(Some(EntryAccel {
        drop_atr_ppm: accel_ppm(section, DROP, drop, crate::policy_params::MAX_ATR_PPM)?,
        window_s,
        turnover_x_ppm: accel_ppm(section, TURNOVER, turnover, 100 * crate::policy_params::PPM)?,
    }))
}

/// An `entry.accel_*` multiple read exactly as ppm, `0 < ppm <= maximum`.
fn accel_ppm(section: &str, field: &str, value: &Value, maximum: u32) -> Result<u32, CompileError> {
    let ppm = crate::policy_params::exact_ppm(value)
        .map_err(|fault| invalid_value(section, field.to_owned(), value, fault))?;
    if ppm == 0 || ppm > maximum {
        let constraint = format!("0 < value <= {}", maximum / crate::policy_params::PPM);
        return Err(invalid_value(section, field.to_owned(), value, &constraint));
    }
    Ok(ppm)
}

/// `entry.t4_hold` (FLOW-1018 §1-9): `ON` or `OBSERVE`.
fn optional_hold(table: &toml::Table, section: &str) -> Result<Option<EntryHold>, CompileError> {
    const FIELD: &str = "t4_hold";
    let Some(value) = table.get(FIELD) else {
        return Ok(None);
    };
    let code = value
        .as_str()
        .ok_or_else(|| invalid_value(section, FIELD.to_owned(), value, "type = string"))?;
    EntryHold::from_code(code)
        .map(Some)
        .ok_or_else(|| CompileError::InvalidEnum {
            field: join(section, FIELD),
            value: code.to_owned(),
        })
}

/// `entry.t4_hold_zone_atr` (FLOW-1018 §1-9): an ATR multiple, `0 < v <= 10`, read exactly as
/// ppm (`policy_params` "Exact values").
fn hold_zone(table: &toml::Table, section: &str) -> Result<Option<u32>, CompileError> {
    const FIELD: &str = "t4_hold_zone_atr";
    let Some(value) = table.get(FIELD) else {
        return Ok(None);
    };
    let ppm = crate::policy_params::exact_ppm(value)
        .map_err(|constraint| invalid_value(section, FIELD.to_owned(), value, constraint))?;
    if ppm == 0 || ppm > crate::policy_params::MAX_ATR_PPM {
        return Err(invalid_value(
            section,
            FIELD.to_owned(),
            value,
            "0 < value <= 10",
        ));
    }
    Ok(Some(ppm))
}

fn capital_policy(table: &toml::Table) -> Result<RawCapitalPolicy, CompileError> {
    const SECTION: &str = "capital_policy";
    let kind = require_string(table, SECTION, "kind")?;
    match kind.as_str() {
        "RISK_BASED" => {
            reject_unknown(table, SECTION, CAPITAL_RISK_BASED_KEYS)?;
            Ok(RawCapitalPolicy::RiskBased {
                risk_budget_policy_ref: require_string(table, SECTION, "risk_budget_policy_ref")?,
                tranche_policy_ref: optional_string(table, SECTION, "tranche_policy_ref")?,
                loss_definition_ref: require_string(table, SECTION, "loss_definition_ref")?,
            })
        }
        "TARGET_WEIGHT" => {
            reject_unknown(table, SECTION, CAPITAL_TARGET_WEIGHT_KEYS)?;
            let bps = optional_integer(table, SECTION, "target_weight_bps", 10_000)?
                .ok_or_else(|| missing_field(SECTION, "target_weight_bps"))?;
            Ok(RawCapitalPolicy::TargetWeight {
                target_weight_bps: u32::try_from(bps).unwrap_or(u32::MAX),
                accumulation_plan_ref: optional_string(table, SECTION, "accumulation_plan_ref")?,
            })
        }
        "FIXED_NOTIONAL" => {
            reject_unknown(table, SECTION, CAPITAL_FIXED_NOTIONAL_KEYS)?;
            Ok(RawCapitalPolicy::FixedNotional {
                notional_policy_ref: require_string(table, SECTION, "notional_policy_ref")?,
            })
        }
        other => Err(CompileError::InvalidEnum {
            field: format!("{SECTION}.kind"),
            value: other.to_owned(),
        }),
    }
}

/// Open sections keep every body key verbatim for the package hash. Nothing here
/// interprets them; only a usable `version` and one further key are required.
fn open_section(root: &toml::Table, name: &str) -> Result<OpenSection, CompileError> {
    let table = section(root, name)?;
    if !table.contains_key("version") {
        return Err(CompileError::OpenSectionMissingVersion(name.to_owned()));
    }
    let version = require_string(table, name, "version")?;
    let mut body = table.clone();
    body.remove("version");
    if body.is_empty() {
        return Err(CompileError::OpenSectionEmptyBody(name.to_owned()));
    }
    Ok(OpenSection { version, body })
}

fn section<'a>(root: &'a toml::Table, name: &str) -> Result<&'a toml::Table, CompileError> {
    let value = root
        .get(name)
        .ok_or_else(|| CompileError::MissingSection(name.to_owned()))?;
    value
        .as_table()
        .ok_or_else(|| invalid_value(name, String::new(), value, "type = object"))
}

fn nested<'a>(
    table: &'a toml::Table,
    section: &str,
    field: &str,
) -> Result<Option<&'a toml::Table>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    value
        .as_table()
        .map(Some)
        .ok_or_else(|| invalid_value(section, field.to_owned(), value, "type = object"))
}

fn reject_unknown(
    table: &toml::Table,
    section: &str,
    declared: &[&str],
) -> Result<(), CompileError> {
    for key in table.keys() {
        if !declared.contains(&key.as_str()) {
            return Err(CompileError::UnknownKey {
                section: section.to_owned(),
                key: key.clone(),
            });
        }
    }
    Ok(())
}

fn require_string(table: &toml::Table, section: &str, field: &str) -> Result<String, CompileError> {
    optional_string(table, section, field)?.ok_or_else(|| missing_field(section, field))
}

/// Accepts any non-empty string: the schema's `minLength: 1` does not trim.
fn optional_string(
    table: &toml::Table,
    section: &str,
    field: &str,
) -> Result<Option<String>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    match value.as_str() {
        Some(text) if !text.is_empty() => Ok(Some(text.to_owned())),
        Some(_) => Err(invalid_value(
            section,
            field.to_owned(),
            value,
            "minLength = 1",
        )),
        None => Err(invalid_value(
            section,
            field.to_owned(),
            value,
            "type = string",
        )),
    }
}

fn require_enum<T>(
    table: &toml::Table,
    section: &str,
    field: &str,
    parse: fn(&str) -> Result<T, DomainError>,
) -> Result<T, CompileError> {
    optional_enum(table, section, field, parse)?.ok_or_else(|| missing_field(section, field))
}

fn optional_enum<T>(
    table: &toml::Table,
    section: &str,
    field: &str,
    parse: fn(&str) -> Result<T, DomainError>,
) -> Result<Option<T>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    let code = value
        .as_str()
        .ok_or_else(|| invalid_value(section, field.to_owned(), value, "type = string"))?;
    parse(code)
        .map(Some)
        .map_err(|_| CompileError::InvalidEnum {
            field: join(section, field),
            value: code.to_owned(),
        })
}

fn optional_integer(
    table: &toml::Table,
    section: &str,
    field: &str,
    maximum: i64,
) -> Result<Option<u64>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    match value.as_integer() {
        Some(number) if (0..=maximum).contains(&number) => Ok(Some(number.unsigned_abs())),
        Some(number) => Err(invalid_value(
            section,
            field.to_owned(),
            value,
            &if number < 0 {
                "minimum = 0".to_owned()
            } else {
                format!("maximum = {maximum}")
            },
        )),
        None => Err(invalid_value(
            section,
            field.to_owned(),
            value,
            "type = integer",
        )),
    }
}

fn string_array(
    table: &toml::Table,
    section: &str,
    field: &str,
) -> Result<Option<Vec<String>>, CompileError> {
    let Some(values) = array(table, section, field)? else {
        return Ok(None);
    };
    let mut items = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        match value.as_str() {
            Some(text) if !text.is_empty() => items.push(text.to_owned()),
            _ => {
                return Err(invalid_value(
                    section,
                    format!("{field}[{index}]"),
                    value,
                    if value.is_str() {
                        "minLength = 1"
                    } else {
                        "type = string"
                    },
                ));
            }
        }
    }
    Ok(Some(items))
}

fn enum_array<T>(
    table: &toml::Table,
    section: &str,
    field: &str,
    parse: fn(&str) -> Result<T, DomainError>,
    non_empty: bool,
) -> Result<Option<Vec<T>>, CompileError> {
    let Some(values) = array(table, section, field)? else {
        return Ok(None);
    };
    if non_empty && values.is_empty() {
        return Err(empty_array(section, field));
    }
    let mut items = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        let indexed = format!("{field}[{index}]");
        let code = value
            .as_str()
            .ok_or_else(|| invalid_value(section, indexed.clone(), value, "type = string"))?;
        items.push(parse(code).map_err(|_| CompileError::InvalidEnum {
            field: join(section, &indexed),
            value: code.to_owned(),
        })?);
    }
    Ok(Some(items))
}

fn array<'a>(
    table: &'a toml::Table,
    section: &str,
    field: &str,
) -> Result<Option<&'a Vec<Value>>, CompileError> {
    let Some(value) = table.get(field) else {
        return Ok(None);
    };
    value
        .as_array()
        .map(Some)
        .ok_or_else(|| invalid_value(section, field.to_owned(), value, "type = array"))
}

fn missing_field(section: &str, field: &str) -> CompileError {
    CompileError::MissingRequiredField {
        section: section.to_owned(),
        field: field.to_owned(),
    }
}

fn empty_array(section: &str, field: &str) -> CompileError {
    CompileError::CardinalityViolation {
        section: section.to_owned(),
        field: field.to_owned(),
        min: 1,
        actual: 0,
    }
}

/// An empty field names the section itself, used for array elements.
fn invalid_value(section: &str, field: String, value: &Value, constraint: &str) -> CompileError {
    CompileError::InvalidValue {
        section: section.to_owned(),
        field,
        value: render(value),
        constraint: constraint.to_owned(),
    }
}

fn join(section: &str, field: &str) -> String {
    format!("{section}.{field}")
}

/// Renders a rejected value without relying on TOML serialization: a string
/// keeps its own text, other kinds show their value or their type. Shared with
/// [`crate::policy_params`], whose refusals render values the same way.
pub(crate) fn render(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Boolean(flag) => flag.to_string(),
        Value::Datetime(stamp) => stamp.to_string(),
        Value::Array(_) => "<array>".to_owned(),
        Value::Table(_) => "<table>".to_owned(),
    }
}
