//! STR-32 WP2 (lead 46, 2026-10-12): the entry's price and confirmation
//! timeframes. `entry.price_tf` moves PB-MOM's price conditions (`mom_arm`,
//! `mom_fire`) onto the HOT candidate's `M1` — a setup kernel binds on `D1`
//! (FIX-1021 §2-5) and reads its lanes itself; `entry.confirm_tf` names the
//! confirmation kernels' timeframe (`M5`, WP3); `entry.trigger_tf` stays the
//! management lattice. A package declaring neither compiles as before.

use stock_domain::arrow_schema::Timeframe;
use stock_strategy::compile;
use stock_strategy::error::CompileError;
use stock_strategy::eval::EvalContext;
use stock_strategy::ir::{CompileContext, CompiledPackage};
use stock_strategy::registry::capability::{self, CapabilityId};
use stock_strategy::registry::inputs::{Binding, bind_entry};

const S03S: &str =
    include_str!("../../../strategies/packages/S03S_SWING_PULLBACK_BUY/1.0.0/strategy.toml");

fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

/// S03S 1.0.0 with `price` and `confirm` under `[entry]` (after its
/// `trigger_tf = "M15"`) and the `OHLCV` requirements they name.
fn with_timeframes(price: Option<&str>, confirm: Option<&str>, bars: &[&str]) -> String {
    let source = S03S.replace("\r\n", "\n");
    let mut out = String::new();
    for line in source.lines() {
        out.push_str(line);
        out.push('\n');
        if line.starts_with("trigger_tf = \"M15\"") {
            if let Some(price) = price {
                out.push_str(&format!("price_tf = \"{price}\"\n"));
            }
            if let Some(confirm) = confirm {
                out.push_str(&format!("confirm_tf = \"{confirm}\"\n"));
            }
        }
    }
    let requirements: String = bars
        .iter()
        .map(|tf| {
            format!(
                "[[data_contract.required]]\ncapability = \"OHLCV.{tf}\"\ntimeframe = \"{tf}\"\n\
                 warmup_bars = 1\nmax_staleness_ms = 450000\nauthority = \"REQUIRED\"\n\
                 trigger = \"EVENT\"\n\n"
            )
        })
        .collect();
    out.replacen(
        "[data_contract.unknown_policy]",
        &format!("{requirements}[data_contract.unknown_policy]"),
        1,
    )
}

fn compiled(source: &str) -> Result<CompiledPackage, CompileError> {
    compile(source, &context())
}

/// Declared: both carried into the IR; PB-MOM's price conditions bind `OHLCV.M1`,
/// a setup kernel `OHLCV.D1` (FIX-1021 §2-5), every other input still `OHLCV.M15`.
#[test]
fn the_price_and_confirmation_timeframes_compile_and_bind() {
    let package = compiled(&with_timeframes(Some("M1"), Some("M5"), &["M1", "M5"]))
        .unwrap_or_else(|error| panic!("{} {error}", error.code()));
    let entry = &package.frozen.ir.entry;
    assert_eq!(entry.trigger_tf, Timeframe::M15);
    assert_eq!(entry.price_tf, Some(Timeframe::M1));
    assert_eq!(entry.confirm_tf, Some(Timeframe::M5));
    assert_eq!(entry.price_timeframe(), Timeframe::M1);
    let registry = capability::builtin();
    let context = EvalContext::from_ir(&package.frozen.ir, &registry);
    assert_eq!(context.price_tf, Some(Timeframe::M1));
    let bound = |identifier: &str| match bind_entry(
        identifier,
        Some(entry.trigger_tf),
        entry.price_tf,
        &registry,
    ) {
        Binding::Capability(CapabilityId(id)) => id,
        other => panic!("{identifier}: {other:?}"),
    };
    assert_eq!(bound("mom_fire"), "OHLCV.M1");
    assert_eq!(bound("mom_arm"), "OHLCV.M1");
    for setup in ["setup_arm", "setup_fire", "setup_x_broken", "setup_hold"] {
        assert_eq!(bound(setup), "OHLCV.D1", "{setup}");
    }
    assert_eq!(bound("close"), "OHLCV.M15", "a bar field reads the lattice");
}

/// Absent: the package means what it meant — no key in the IR, the price
/// conditions on `trigger_tf`, and the same package hash as the file itself.
#[test]
fn a_package_without_them_is_unchanged() {
    let plain = compiled(&S03S.replace("\r\n", "\n")).expect("S03S 1.0.0 compiles");
    let entry = &plain.frozen.ir.entry;
    assert_eq!((entry.price_tf, entry.confirm_tf), (None, None));
    assert_eq!(entry.price_timeframe(), Timeframe::M15);
    let ir = serde_json::to_string(&plain.frozen.ir.entry).expect("json");
    assert!(
        !ir.contains("price_tf") && !ir.contains("confirm_tf"),
        "{ir}"
    );
    let again = compiled(&with_timeframes(None, None, &[])).expect("the same text");
    assert_eq!(again.package_hash, plain.package_hash);
}

/// Refused by name: a calendar-bounded price timeframe, one coarser than the
/// lattice or not dividing it, a confirmation finer than the price or not a
/// multiple of it, and a declared timeframe whose bars the data contract
/// does not require.
#[test]
fn the_timeframes_are_refused_out_of_order() {
    let field_of = |source: String| match compiled(&source) {
        Err(CompileError::InvalidValue { field, .. }) => field,
        Err(error) => panic!("another refusal: {} {error}", error.code()),
        Ok(_) => panic!("compiled"),
    };
    assert_eq!(field_of(with_timeframes(Some("D1"), None, &[])), "price_tf");
    assert_eq!(
        field_of(with_timeframes(Some("M30"), None, &["M30"])),
        "price_tf"
    );
    assert_eq!(
        field_of(with_timeframes(Some("M5"), Some("M1"), &["M1", "M5"])),
        "confirm_tf",
        "finer than the price"
    );
    assert_eq!(
        field_of(with_timeframes(Some("M1"), Some("M30"), &["M1", "M30"])),
        "confirm_tf",
        "coarser than the lattice"
    );
    assert!(
        compiled(&with_timeframes(Some("M1"), None, &[])).is_err(),
        "OHLCV.M1 not required"
    );
}
