//! Stage 8 — Normalize Units (`STRATEGY.md:147`, static reject "수치 단위 불일치").
//!
//! The canonical unit vocabulary is the six terms of IN-0032, carried in code by
//! [`Unit`]: `percent · bps · ratio · price · money · qty`. This pass puts every
//! unit-bearing value in the IR into one representation per unit, so that two
//! packages that mean the same thing normalize to the same bytes and the stage-10
//! fingerprint cannot differ on spelling alone.
//!
//! # Judgement is by field name, not by type
//!
//! `stock_domain::numeric` declares `Price`, `Qty` and `Money` as **aliases** of
//! [`Fixed`] (`numeric.rs:48-52`), so `Price` and `Qty` are the same Rust type and
//! the compiler cannot tell them apart. That was fixed in S8 A and this slice may
//! not change it (lead code map §6 S9). Unit judgement therefore keys off the
//! **field name**: a key ending in `_price` is a price, a key ending in `_bps` is
//! basis points, and so on. The suffix table is [`classify`].
//!
//! # What this pass does to each unit
//!
//! | unit | accepted | normalized representation |
//! |---|---|---|
//! | `bps` | integer, integral float, `{raw, scale}` | TOML integer (`normalize_to(0)`) |
//! | `percent` | integer, finite float | TOML float |
//! | `ratio` | integer, finite float | TOML float |
//! | `price` / `money` / `qty` | `{raw, scale}` | `{raw, scale}` at the class's canonical scale |
//!
//! `bps` unifies to an **integer**: `strategy_package.v1.json:251` types
//! `target_weight_bps` as an integer in `0..=10000`, and a fractional basis point
//! is a percent value written into a bps field, which is the mismatch this stage
//! exists to catch. (The feature *store* is a different layer: there a bps-unit
//! feature is a `RATIO` float, per `Unit::kind`.)
//!
//! A price-like value must be `{raw, scale}`. A bare float under a `_price` key
//! is refused — a float order price is exactly what `IMP-CODE-RULES.md` §3 and
//! `semantic_abi.v1.json:384` forbid.
//!
//! Within one package each fixed-point class is re-expressed at one canonical
//! scale, the largest scale declared in that class, using
//! [`Fixed::normalize_to`]. `semantic_abi.v1.json:384`: comparisons across
//! scales are legal only through that integer conversion and a loss is an error.
//! Domain rescale failures retain their typed reason inside
//! [`CompileError::RescaleFailed`], owned by NORMALIZE_UNITS.
//!
//! # Scope
//!
//! Closed IR: [`NormalizedStrategyIr::features`] (unit ↔ kind coherence) and
//! `capital_policy.target_weight_bps` bounds are owned exclusively by stage 2.
//! There is no repeated capital bound check here. `data_contract.warmup_bars` and
//! `max_staleness_ms` are already integer counts with the unit in the field name
//! and nothing to convert.
//!
//! Open sections: this pass reads the four open bodies to lint and re-represent
//! unit-bearing values. It never renames a key, never changes the real number a
//! key denotes, and never assigns runtime meaning to a body ([`OpenSection`]):
//! the position and exit grammars were checked at stage 6, their bodies were
//! expanded at stage 7, and they are read through [`crate::policy_params`],
//! which reads a re-spelled value to the same exact integer as the authored
//! one. A `_pct` key therefore stays a percent value;
//! converting it into basis points would require renaming it, and a unit change
//! with an unchanged name is the defect, not the fix.

use std::collections::BTreeMap;

use stock_data::feature_registry::Unit;
use stock_domain::error::DomainError;
use stock_domain::feature::FeatureValueKind;
use stock_domain::numeric::Fixed;

use crate::error::CompileError;
use crate::ir::{FeatureRequirement, NormalizedStrategyIr, OpenSection};

/// Field-name suffixes that declare a unit, longest first so that a longer
/// suffix is never shadowed by a shorter one.
const SUFFIXES: [(&str, Unit); 11] = [
    ("_notional", Unit::Money),
    ("_percent", Unit::Percent),
    ("_money", Unit::Money),
    ("_price", Unit::Price),
    ("_ratio", Unit::Ratio),
    ("_mult", Unit::Ratio),
    ("_atr", Unit::Ratio),
    ("_bps", Unit::Bps),
    ("_pct", Unit::Percent),
    ("_qty", Unit::Qty),
    ("_r", Unit::Ratio),
];

/// Normalizes every unit-bearing value in the IR.
///
/// The pass is idempotent: normalizing an already-normalized IR returns it
/// unchanged, which is what lets the stage-10 fingerprint be taken after it.
pub fn normalize_units(mut ir: NormalizedStrategyIr) -> Result<NormalizedStrategyIr, CompileError> {
    check_features(&ir.features)?;

    // Pass 1 validates every unit-tagged value, re-represents the dimensionless
    // ones and surveys the fixed-point scales in use.
    let mut scales: BTreeMap<&'static str, u8> = BTreeMap::new();
    for (name, section) in open_sections(&mut ir) {
        walk(name, &mut section.body, &mut |unit, field, value| {
            represent(unit, field, value, &mut scales)
        })?;
    }
    // Pass 2 moves every fixed-point value onto its class's canonical scale.
    for (name, section) in open_sections(&mut ir) {
        walk(name, &mut section.body, &mut |unit, field, value| {
            rescale(unit, field, value, &scales)
        })?;
    }
    Ok(ir)
}

/// The canonical contract string of a unit, as `feature_registry.rs` serializes it.
pub const fn unit_code(unit: Unit) -> &'static str {
    match unit {
        Unit::Percent => "percent",
        Unit::Bps => "bps",
        Unit::Ratio => "ratio",
        Unit::Price => "price",
        Unit::Money => "money",
        Unit::Qty => "qty",
    }
}

/// The unit a field name declares, or `None` when the name declares none.
pub fn classify(key: &str) -> Option<Unit> {
    SUFFIXES
        .iter()
        .find(|(suffix, _)| key.ends_with(suffix))
        .map(|(_, unit)| *unit)
}

/// A unit's value kind must agree with how the feature is stored.
///
/// Mirrors `FeatureSpec::validate`: `STAT` and `PROB` are legal storage for the
/// dimensionless units, because both are `f64` columns.
fn check_features(features: &[FeatureRequirement]) -> Result<(), CompileError> {
    for requirement in features {
        let expected = requirement.unit.kind();
        let stat_ok = matches!(
            (requirement.kind, expected),
            (FeatureValueKind::Stat, FeatureValueKind::Ratio)
                | (FeatureValueKind::Prob, FeatureValueKind::Ratio)
        );
        if requirement.kind != expected && !stat_ok {
            return Err(CompileError::UnitMismatch {
                field: format!(
                    "features[{}@{}].unit",
                    requirement.id.as_str(),
                    requirement.version
                ),
                from: unit_code(requirement.unit).to_owned(),
                to: requirement.kind.code().to_owned(),
            });
        }
    }
    Ok(())
}

fn open_sections(ir: &mut NormalizedStrategyIr) -> [(&'static str, &mut OpenSection); 4] {
    [
        ("position_policy", &mut ir.position_policy),
        ("exit_policy", &mut ir.exit_policy),
        ("execution_requirements", &mut ir.execution_requirements),
        ("validation_contract", &mut ir.validation_contract),
    ]
}

/// Visits every unit-tagged value in a body.
///
/// A key that declares a unit is handed to `visit` whole — the walk never
/// descends into it, so `{raw, scale}` arrives as one value. Keys that declare no
/// unit are descended into, so a nested table or an array of tables is covered.
fn walk(
    path: &str,
    table: &mut toml::Table,
    visit: &mut dyn FnMut(Unit, &str, &mut toml::Value) -> Result<(), CompileError>,
) -> Result<(), CompileError> {
    for (key, value) in table.iter_mut() {
        let field = format!("{path}.{key}");
        match classify(key) {
            Some(unit) => visit(unit, &field, value)?,
            None => match value {
                toml::Value::Table(inner) => walk(&field, inner, visit)?,
                toml::Value::Array(items) => {
                    for (index, item) in items.iter_mut().enumerate() {
                        if let toml::Value::Table(inner) = item {
                            walk(&format!("{field}[{index}]"), inner, visit)?;
                        }
                    }
                }
                _ => {}
            },
        }
    }
    Ok(())
}

/// Pass 1: check the value against its declared unit, re-represent the
/// dimensionless units and record the fixed-point scales in use.
fn represent(
    unit: Unit,
    field: &str,
    value: &mut toml::Value,
    scales: &mut BTreeMap<&'static str, u8>,
) -> Result<(), CompileError> {
    if let toml::Value::Array(items) = value {
        for (index, item) in items.iter_mut().enumerate() {
            represent(unit, &format!("{field}[{index}]"), item, scales)?;
        }
        return Ok(());
    }
    match unit {
        Unit::Bps => *value = toml::Value::Integer(integer_bps(field, value)?),
        Unit::Percent | Unit::Ratio => {
            *value = toml::Value::Float(dimensionless(unit, field, value)?)
        }
        Unit::Price | Unit::Money | Unit::Qty => {
            let fixed = read_fixed(unit, field, value)?;
            let slot = scales.entry(unit_code(unit)).or_insert(fixed.scale());
            *slot = (*slot).max(fixed.scale());
        }
    }
    Ok(())
}

/// Pass 2: move a fixed-point value onto its class's canonical scale.
fn rescale(
    unit: Unit,
    field: &str,
    value: &mut toml::Value,
    scales: &BTreeMap<&'static str, u8>,
) -> Result<(), CompileError> {
    if let toml::Value::Array(items) = value {
        for (index, item) in items.iter_mut().enumerate() {
            rescale(unit, &format!("{field}[{index}]"), item, scales)?;
        }
        return Ok(());
    }
    if !matches!(unit, Unit::Price | Unit::Money | Unit::Qty) {
        return Ok(());
    }
    let Some(&target) = scales.get(unit_code(unit)) else {
        return Ok(());
    };
    let fixed = read_fixed(unit, field, value)?
        .normalize_to(target)
        .map_err(|reason| rescale_error(field, reason))?;
    *value = write_fixed(fixed);
    Ok(())
}

/// Basis points as an integer. An integral float is a representation the author
/// chose; a fractional one is a percent value in a bps field.
fn integer_bps(field: &str, value: &toml::Value) -> Result<i64, CompileError> {
    match value {
        toml::Value::Integer(raw) => Ok(*raw),
        toml::Value::Float(number) => {
            let whole = number.trunc();
            if !number.is_finite()
                || *number != whole
                || !(i64::MIN as f64..=i64::MAX as f64).contains(number)
            {
                return Err(mismatch(field, Unit::Percent, Unit::Bps));
            }
            Ok(whole as i64)
        }
        toml::Value::Table(_) => Ok(read_fixed(Unit::Bps, field, value)?
            .normalize_to(0)
            .map_err(|reason| rescale_error(field, reason))?
            .raw()),
        other => Err(mismatch_from(field, toml_type(other), Unit::Bps)),
    }
}

/// A dimensionless value as a finite float.
fn dimensionless(unit: Unit, field: &str, value: &toml::Value) -> Result<f64, CompileError> {
    match value {
        toml::Value::Integer(raw) => Ok(*raw as f64),
        toml::Value::Float(number) if number.is_finite() => Ok(*number),
        toml::Value::Float(_) => Err(mismatch_from(field, "non-finite", unit)),
        other => Err(mismatch_from(field, toml_type(other), unit)),
    }
}

/// Reads a `{raw, scale}` pair. Anything else under a price-like key is refused:
/// a float price is the forbidden representation, not a convertible one.
fn read_fixed(unit: Unit, field: &str, value: &toml::Value) -> Result<Fixed, CompileError> {
    let toml::Value::Table(table) = value else {
        return Err(mismatch_from(field, toml_type(value), unit));
    };
    if table.len() != 2 {
        return Err(mismatch_from(field, "table", unit));
    }
    let (Some(raw), Some(scale)) = (
        table.get("raw").and_then(toml::Value::as_integer),
        table.get("scale").and_then(toml::Value::as_integer),
    ) else {
        return Err(mismatch_from(field, "table", unit));
    };
    let scale = u8::try_from(scale).map_err(|_| rescale_error(field, DomainError::InvalidScale))?;
    Fixed::new(raw, scale).map_err(|reason| rescale_error(field, reason))
}

fn write_fixed(fixed: Fixed) -> toml::Value {
    let mut table = toml::Table::new();
    table.insert("raw".to_owned(), toml::Value::Integer(fixed.raw()));
    table.insert(
        "scale".to_owned(),
        toml::Value::Integer(fixed.scale().into()),
    );
    toml::Value::Table(table)
}

fn mismatch(field: &str, from: Unit, to: Unit) -> CompileError {
    mismatch_from(field, unit_code(from), to)
}

fn mismatch_from(field: &str, from: &str, to: Unit) -> CompileError {
    CompileError::UnitMismatch {
        field: field.to_owned(),
        from: from.to_owned(),
        to: unit_code(to).to_owned(),
    }
}

const fn toml_type(value: &toml::Value) -> &'static str {
    match value {
        toml::Value::String(_) => "string",
        toml::Value::Integer(_) => "integer",
        toml::Value::Float(_) => "float",
        toml::Value::Boolean(_) => "boolean",
        toml::Value::Datetime(_) => "datetime",
        toml::Value::Array(_) => "array",
        toml::Value::Table(_) => "table",
    }
}

fn rescale_error(field: &str, reason: DomainError) -> CompileError {
    CompileError::RescaleFailed {
        field: field.to_owned(),
        reason,
    }
}
