//! Golden tests for the entry-guard VM (`src/eval`).
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — the guards of both declared-only accept fixtures compile
//!   from the real compiled IR and decide `True` and `False` on synthetic bars;
//! * **boundary** — the 27-row entry table, scale normalization at `>=` / `<`,
//!   the last rescale that fits `i64` and the first that does not, literal
//!   range, the nesting bound and the first nesting past it;
//! * **malformed / missing** — every refused construct, undeclared names,
//!   static and runtime type mismatches, absent / valueless / unhealthy inputs,
//!   malformed input names, and the canonical packages' own guards;
//! * **restart / duplicate** — recompiling gives the same program, input
//!   insertion order never reaches a verdict, repeated evaluation repeats, and
//!   a duplicate input name is refused.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::error::DomainError;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::compile;
use stock_strategy::error::CompileError;
use stock_strategy::eval::{
    Construct, EntryOutcome, EntryPrograms, EvalContext, EvalError, EvalInput, Guard, InputSlot,
    MAX_NESTING, Program, QualityOrMissing, UndecidableReason, UndeclaredCause, Value, ValueType,
    Verdict, evaluate_entry,
};
use stock_strategy::ir::{
    CompileContext, InvalidationGuard, NormalizedEntry, NormalizedStrategyIr, RawPackage,
};
use stock_strategy::parse::parse;
use stock_strategy::registry::capability::{self, CapabilityId, CapabilityRegistry};
use stock_strategy::registry::inputs;
use stock_strategy::schema::schema_validate;

// ----------------------------------------------------------------- fixtures

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

static CAPABILITIES: LazyLock<CapabilityRegistry> = LazyLock::new(capability::builtin);

/// Compiles an authoring package with the three builtin registries.
fn compile_ir(source: &str) -> NormalizedStrategyIr {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build");
    match compile(source, &ctx) {
        Ok(compiled) => compiled.frozen.ir,
        Err(error) => panic!(
            "declared-only fixture must compile: {} {error}",
            error.code()
        ),
    }
}

/// The declared-only accept fixtures: the two packages whose guards read only
/// declared inputs, compiled through the whole pipeline.
static S04: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    )))
});
static ACC: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&lf(include_str!(
        "fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    )))
});

fn s04() -> EvalContext<'static> {
    EvalContext::from_ir(&S04, &CAPABILITIES)
}

fn acc() -> EvalContext<'static> {
    EvalContext::from_ir(&ACC, &CAPABILITIES)
}

/// A canonical package through stages 1-2 only: its declarations and guard
/// texts, judged by the VM on their own (the whole pipeline is
/// `golden_acceptance_s04_acc.rs`'s).
fn canonical(source: &str) -> RawPackage {
    let parsed = parse(&lf(source)).expect("canonical package parses");
    schema_validate(&parsed).expect("canonical package is schema-valid")
}

fn canonical_context(package: &RawPackage) -> EvalContext<'static> {
    let contract = &package.data_contract;
    EvalContext {
        price_tf: None,
        trigger_tf: package
            .entry
            .trigger_tf
            .expect("canonical packages declare entry.trigger_tf"),
        registry: &CAPABILITIES,
        declared: contract
            .required
            .iter()
            .chain(contract.optional.iter().flatten())
            .map(|requirement| CapabilityId(requirement.capability.clone()))
            .collect(),
    }
}

fn ids<const N: usize>(ids: [&str; N]) -> BTreeSet<CapabilityId> {
    ids.into_iter()
        .map(|id| CapabilityId(id.to_owned()))
        .collect()
}

fn num(raw: i64, scale: u8) -> Value {
    Value::Number(Fixed::new(raw, scale).expect("scale within contract"))
}

fn code(text: &str) -> Value {
    Value::Code(text.to_owned())
}

fn healthy(value: Value) -> InputSlot {
    InputSlot {
        value: Some(value),
        quality: Quality::Healthy,
    }
}

fn stale(value: Value) -> InputSlot {
    InputSlot {
        value: Some(value),
        quality: Quality::Stale,
    }
}

fn empty(quality: Quality) -> InputSlot {
    InputSlot {
        value: None,
        quality,
    }
}

fn input<const N: usize>(slots: [(&str, InputSlot); N]) -> EvalInput {
    EvalInput::new(slots).expect("input names are identifiers")
}

fn program(expression: &str, ctx: &EvalContext<'_>) -> Program {
    Program::compile(expression, ctx)
        .unwrap_or_else(|error| panic!("{expression:?} must compile: {error}"))
}

fn refusal(expression: &str, ctx: &EvalContext<'_>) -> EvalError {
    match Program::compile(expression, ctx) {
        Ok(compiled) => panic!(
            "{expression:?} must be refused, compiled reading {:?}",
            compiled.inputs()
        ),
        Err(error) => error,
    }
}

fn undecidable<const N: usize>(reasons: [(&str, QualityOrMissing); N]) -> Verdict {
    Verdict::Undecidable(
        reasons
            .into_iter()
            .map(|(input, quality_or_missing)| UndecidableReason {
                input: input.to_owned(),
                quality_or_missing,
            })
            .collect(),
    )
}

fn unsupported(what: Construct, offset: usize) -> EvalError {
    EvalError::Unsupported { what, offset }
}

fn undeclared(identifier: &str, offset: usize, cause: UndeclaredCause) -> EvalError {
    EvalError::UndeclaredInput {
        identifier: identifier.to_owned(),
        offset,
        cause,
    }
}

fn not_declared(capability: &str) -> UndeclaredCause {
    UndeclaredCause::NotDeclared(CapabilityId(capability.to_owned()))
}

fn verdict_of(value: bool) -> Verdict {
    if value { Verdict::True } else { Verdict::False }
}

// ------------------------------------------------- happy path: the fixtures

/// ① S04 declared-only: `close > zone_hi` · `close > zone_hi AND volume > 0` ·
/// `close < zone_lo`, bound to `OHLCV.M15` and `STRUCTURE.ZONES`.
#[test]
fn s04_declared_only_guards_decide_both_ways_on_synthetic_bars() {
    let ctx = s04();
    assert_eq!(ctx.trigger_tf, Timeframe::M15);
    assert_eq!(
        ctx.declared,
        ids([
            "OHLCV.D1",
            "OHLCV.H1",
            "OHLCV.M15",
            "OHLCV.M30",
            "OHLCV.W1",
            "SECTOR_RS.MAP",
            "STRUCTURE.ZONES",
        ])
    );
    let programs = EntryPrograms::compile(&S04.entry, &ctx).expect("S04 guards compile");
    assert_eq!(programs.can_arm().source(), "close > zone_hi");
    assert_eq!(programs.can_arm().inputs(), ["close", "zone_hi"]);
    assert_eq!(
        programs.can_trigger().inputs(),
        ["close", "volume", "zone_hi"]
    );
    let invalidate = programs
        .invalidate()
        .expect("S04 declares entry.invalidate");
    assert_eq!(invalidate.inputs(), ["close", "zone_lo"]);

    // A 95.5 .. 100 zone and one M15 bar.
    let bar = |close: Value, volume: i64| {
        input([
            ("close", healthy(close)),
            ("volume", healthy(num(volume, 0))),
            ("zone_hi", healthy(num(100, 0))),
            ("zone_lo", healthy(num(955, 1))),
        ])
    };
    let (t, f) = (Verdict::True, Verdict::False);
    for (label, env, [invalidate, can_arm, can_trigger], outcome) in [
        (
            "breakout on volume",
            bar(num(10_050, 2), 1_200),
            [f.clone(), t.clone(), t.clone()],
            EntryOutcome::Triggered,
        ),
        (
            "above the zone, no volume",
            bar(num(10_050, 2), 0),
            [f.clone(), t.clone(), f.clone()],
            EntryOutcome::Armed,
        ),
        (
            "at the zone high: `>` is strict",
            bar(num(10_000, 2), 1_200),
            [f.clone(), f.clone(), f.clone()],
            EntryOutcome::Inert,
        ),
        (
            "inside the zone",
            bar(num(97, 0), 1_200),
            [f.clone(), f.clone(), f.clone()],
            EntryOutcome::Inert,
        ),
        (
            "below the zone low",
            bar(num(95, 0), 1_200),
            [t.clone(), f.clone(), f.clone()],
            EntryOutcome::Invalidated,
        ),
    ] {
        let decision = evaluate_entry(&S04.entry, &programs, &env).expect("typed bars evaluate");
        assert_eq!(decision.invalidate(), &invalidate, "{label}");
        assert_eq!(decision.can_arm(), &can_arm, "{label}");
        assert_eq!(decision.can_trigger(), &can_trigger, "{label}");
        assert_eq!(decision.outcome(), outcome, "{label}");
    }
}

/// ① ACC declared-only: `close > sma_20` · `close > sma_20 AND trading_days` ·
/// `close < sma_20`, bound to `OHLCV.D1`, `FEATURE.sma_20` and
/// `CALENDAR.TRADING_DAYS`. `trading_days` stands alone in a boolean position,
/// so the program reads it as `BOOL`. Supplying it as a `Bool` is a synthetic
/// shape: its real producer, `trading_days_between`
/// (`rust/stock-data/src/calendar/trading_days.rs:71`), yields a count, so real
/// data would be `INPUT_TYPE_MISMATCH` — asserted by
/// `a_mistyped_input_value_is_an_error_never_a_verdict` (⑧) in this file.
#[test]
fn acc_declared_only_guards_decide_both_ways_on_synthetic_days() {
    let ctx = acc();
    assert_eq!(ctx.trigger_tf, Timeframe::D1);
    assert_eq!(
        ctx.declared,
        ids([
            "CALENDAR.TRADING_DAYS",
            "FEATURE.sma_20",
            "OHLCV.D1",
            "OHLCV.W1",
            "SECTOR_RS.MAP",
        ])
    );
    let programs = EntryPrograms::compile(&ACC.entry, &ctx).expect("ACC guards compile");
    assert_eq!(programs.can_arm().inputs(), ["close", "sma_20"]);
    assert_eq!(
        programs.can_trigger().inputs(),
        ["close", "sma_20", "trading_days"]
    );
    let invalidate = programs
        .invalidate()
        .expect("ACC declares entry.invalidate");
    assert_eq!(invalidate.inputs(), ["close", "sma_20"]);

    let day = |close: Value, due: bool| {
        input([
            ("close", healthy(close)),
            ("sma_20", healthy(num(705_125, 1))),
            ("trading_days", healthy(Value::Bool(due))),
        ])
    };
    let (t, f) = (Verdict::True, Verdict::False);
    for (label, env, [invalidate, can_arm, can_trigger], outcome) in [
        (
            "above the average, tranche due",
            day(num(71_000, 0), true),
            [f.clone(), t.clone(), t.clone()],
            EntryOutcome::Triggered,
        ),
        (
            "above the average, not due",
            day(num(71_000, 0), false),
            [f.clone(), t.clone(), f.clone()],
            EntryOutcome::Armed,
        ),
        (
            "exactly at the average",
            day(num(705_125, 1), true),
            [f.clone(), f.clone(), f.clone()],
            EntryOutcome::Inert,
        ),
        (
            "below the average",
            day(num(70_000, 0), true),
            [t.clone(), f.clone(), f.clone()],
            EntryOutcome::Invalidated,
        ),
    ] {
        let decision = evaluate_entry(&ACC.entry, &programs, &env).expect("typed days evaluate");
        assert_eq!(decision.invalidate(), &invalidate, "{label}");
        assert_eq!(decision.can_arm(), &can_arm, "{label}");
        assert_eq!(decision.can_trigger(), &can_trigger, "{label}");
        assert_eq!(decision.outcome(), outcome, "{label}");
    }
}

// ------------------------------------------------- ② the entry table

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tri {
    T,
    F,
    U,
}

/// Guards over disjoint inputs, so each is driven to T / F / U on its own:
/// `invalidate = low < zone_lo`, `can_arm = close > zone_hi`,
/// `can_trigger = volume > 0`. Each undecidable guard is so for a different
/// reason (not supplied · STALE · no value).
fn row(invalidate: Tri, can_arm: Tri, can_trigger: Tri) -> EvalInput {
    let mut slots = vec![
        ("zone_lo", healthy(num(2, 0))),
        ("zone_hi", healthy(num(2, 0))),
    ];
    match invalidate {
        Tri::T => slots.push(("low", healthy(num(1, 0)))),
        Tri::F => slots.push(("low", healthy(num(3, 0)))),
        Tri::U => {}
    }
    slots.push((
        "close",
        match can_arm {
            Tri::T => healthy(num(3, 0)),
            Tri::F => healthy(num(1, 0)),
            Tri::U => stale(num(3, 0)),
        },
    ));
    slots.push((
        "volume",
        match can_trigger {
            Tri::T => healthy(num(5, 0)),
            Tri::F => healthy(num(0, 0)),
            Tri::U => empty(Quality::Missing),
        },
    ));
    EvalInput::new(slots).expect("row inputs are identifiers")
}

fn guard_verdict(tri: Tri, input: &str, cause: QualityOrMissing) -> Verdict {
    match tri {
        Tri::T => Verdict::True,
        Tri::F => Verdict::False,
        Tri::U => undecidable([(input, cause)]),
    }
}

fn table_entry(invalidate: InvalidationGuard) -> (NormalizedEntry, EntryPrograms) {
    let mut entry = S04.entry.clone();
    entry.invalidate = invalidate;
    entry.can_arm = "close > zone_hi".to_owned();
    entry.can_trigger = "volume > 0".to_owned();
    let programs = EntryPrograms::compile(&entry, &s04()).expect("table guards compile");
    (entry, programs)
}

#[test]
fn entry_outcome_follows_the_27_row_table() {
    use EntryOutcome::{Armed, Inert, Invalidated, Triggered, Undecidable};
    use Tri::{F, T, U};
    // The module-doc table, row for row.
    const TABLE: [(Tri, Tri, Tri, EntryOutcome); 27] = [
        (T, T, T, Invalidated),
        (T, T, F, Invalidated),
        (T, T, U, Invalidated),
        (T, F, T, Invalidated),
        (T, F, F, Invalidated),
        (T, F, U, Invalidated),
        (T, U, T, Invalidated),
        (T, U, F, Invalidated),
        (T, U, U, Invalidated),
        (F, T, T, Triggered),
        (F, T, F, Armed),
        (F, T, U, Undecidable),
        (F, F, T, Inert),
        (F, F, F, Inert),
        (F, F, U, Inert),
        (F, U, T, Undecidable),
        (F, U, F, Undecidable),
        (F, U, U, Undecidable),
        (U, T, T, Undecidable),
        (U, T, F, Undecidable),
        (U, T, U, Undecidable),
        (U, F, T, Undecidable),
        (U, F, F, Undecidable),
        (U, F, U, Undecidable),
        (U, U, T, Undecidable),
        (U, U, F, Undecidable),
        (U, U, U, Undecidable),
    ];
    // The table covers every combination once, and its shape is what the
    // propositions give: 9 · 1 · 1 · 3 · 13.
    let combinations: BTreeSet<String> = TABLE
        .iter()
        .map(|(i, a, t, _)| format!("{i:?}{a:?}{t:?}"))
        .collect();
    assert_eq!(combinations.len(), 27);
    let count = |outcome: EntryOutcome| TABLE.iter().filter(|row| row.3 == outcome).count();
    assert_eq!(
        [
            count(Invalidated),
            count(Triggered),
            count(Armed),
            count(Inert),
            count(Undecidable)
        ],
        [9, 1, 1, 3, 13]
    );

    let (entry, programs) = table_entry(InvalidationGuard::Expression("low < zone_lo".to_owned()));
    for (invalidate, can_arm, can_trigger, outcome) in TABLE {
        let label = format!("{invalidate:?} {can_arm:?} {can_trigger:?}");
        let decision = evaluate_entry(&entry, &programs, &row(invalidate, can_arm, can_trigger))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        assert_eq!(
            decision.invalidate(),
            &guard_verdict(invalidate, "low", QualityOrMissing::NotSupplied),
            "{label}"
        );
        assert_eq!(
            decision.can_arm(),
            &guard_verdict(
                can_arm,
                "close",
                QualityOrMissing::Unhealthy(Quality::Stale)
            ),
            "{label}"
        );
        assert_eq!(
            decision.can_trigger(),
            &guard_verdict(
                can_trigger,
                "volume",
                QualityOrMissing::NoValue(Quality::Missing)
            ),
            "{label}"
        );
        assert_eq!(decision.outcome(), outcome, "{label}");
    }
}

/// `InvalidationGuard::Absent` is an `invalidate` that is always `False` — even
/// when the data a guard would have read is missing.
#[test]
fn an_absent_invalidation_guard_is_false_and_never_invalidates() {
    use EntryOutcome::{Armed, Inert, Triggered, Undecidable};
    use Tri::{F, T, U};
    let (entry, programs) = table_entry(InvalidationGuard::Absent);
    assert!(programs.invalidate().is_none());
    for (can_arm, can_trigger, outcome) in [
        (T, T, Triggered),
        (T, F, Armed),
        (T, U, Undecidable),
        (F, T, Inert),
        (F, F, Inert),
        (F, U, Inert),
        (U, T, Undecidable),
        (U, F, Undecidable),
        (U, U, Undecidable),
    ] {
        let label = format!("{can_arm:?} {can_trigger:?}");
        // `low` is never supplied, and nothing reads it.
        let decision = evaluate_entry(&entry, &programs, &row(U, can_arm, can_trigger))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        assert_eq!(decision.invalidate(), &Verdict::False, "{label}");
        assert_eq!(decision.outcome(), outcome, "{label}");
    }
}

// ------------------------------------------------- ③ undecidable

#[test]
fn an_absent_valueless_or_unhealthy_input_is_undecidable_never_false() {
    let guard = program("close > zone_hi", &s04());
    let zone = || ("zone_hi", healthy(num(100, 0)));

    assert_eq!(
        guard.evaluate(&input([zone()])),
        Ok(undecidable([("close", QualityOrMissing::NotSupplied)]))
    );
    for quality in Quality::ALL {
        // No value, whatever the quality — HEALTHY included.
        assert_eq!(
            guard.evaluate(&input([zone(), ("close", empty(quality))])),
            Ok(undecidable([("close", QualityOrMissing::NoValue(quality))])),
            "{quality}"
        );
        // A value decides only when HEALTHY; DEGRADED is not enough.
        let slot = InputSlot {
            value: Some(num(101, 0)),
            quality,
        };
        let expected = if quality == Quality::Healthy {
            Verdict::True
        } else {
            undecidable([("close", QualityOrMissing::Unhealthy(quality))])
        };
        assert_eq!(
            guard.evaluate(&input([zone(), ("close", slot)])),
            Ok(expected),
            "{quality}"
        );
    }
    // Both operands undecidable: one reason each, sorted by identifier.
    assert_eq!(
        guard.evaluate(&input([("zone_hi", stale(num(100, 0)))])),
        Ok(undecidable([
            ("close", QualityOrMissing::NotSupplied),
            ("zone_hi", QualityOrMissing::Unhealthy(Quality::Stale)),
        ]))
    );
}

#[test]
fn connectives_follow_the_kleene_truth_table() {
    use Tri::{F, T, U};
    let ctx = s04();
    let and = program("close > 0 AND volume > 0", &ctx);
    let or = program("close > 0 OR volume > 0", &ctx);
    let not = program("NOT close > 0", &ctx);
    let atom = |name: &'static str, tri: Tri| {
        (
            name,
            match tri {
                T => healthy(num(1, 0)),
                F => healthy(num(0, 0)),
                U => stale(num(1, 0)),
            },
        )
    };
    let expect = |result: Tri, operands: [(&str, Tri); 2]| match result {
        T => Verdict::True,
        F => Verdict::False,
        U => Verdict::Undecidable(
            operands
                .into_iter()
                .filter(|(_, tri)| *tri == U)
                .map(|(name, _)| UndecidableReason {
                    input: name.to_owned(),
                    quality_or_missing: QualityOrMissing::Unhealthy(Quality::Stale),
                })
                .collect(),
        ),
    };
    // (a, b, a AND b, a OR b) — the module-doc table.
    for (a, b, a_and_b, a_or_b) in [
        (T, T, T, T),
        (T, F, F, T),
        (T, U, U, T),
        (F, T, F, T),
        (F, F, F, F),
        (F, U, F, U),
        (U, T, U, T),
        (U, F, F, U),
        (U, U, U, U),
    ] {
        let env = input([atom("close", a), atom("volume", b)]);
        let operands = [("close", a), ("volume", b)];
        assert_eq!(
            and.evaluate(&env),
            Ok(expect(a_and_b, operands)),
            "{a:?} AND {b:?}"
        );
        assert_eq!(
            or.evaluate(&env),
            Ok(expect(a_or_b, operands)),
            "{a:?} OR {b:?}"
        );
    }
    for (a, not_a) in [(T, F), (F, T), (U, U)] {
        let env = input([atom("close", a)]);
        assert_eq!(
            not.evaluate(&env),
            Ok(expect(not_a, [("close", a), ("volume", F)])),
            "NOT {a:?}"
        );
    }

    // Folds over more operands, repeated names and nested NOTs.
    let env = input([
        ("close", healthy(num(0, 0))),
        ("volume", stale(num(1, 0))),
        ("low", empty(Quality::Missing)),
    ]);
    let volume_u = undecidable([("volume", QualityOrMissing::Unhealthy(Quality::Stale))]);
    for (expression, expected) in [
        ("volume > 0 AND low > 0 AND close > 0", Verdict::False),
        ("volume > 0 OR low > 0 OR close < 1", Verdict::True),
        (
            "volume > 0 AND low > 0",
            undecidable([
                ("low", QualityOrMissing::NoValue(Quality::Missing)),
                ("volume", QualityOrMissing::Unhealthy(Quality::Stale)),
            ]),
        ),
        ("volume > 0 AND volume < 9", volume_u.clone()),
        ("NOT NOT volume > 0", volume_u.clone()),
        ("TRUE AND volume > 0", volume_u.clone()),
        ("FALSE AND volume > 0", Verdict::False),
        ("TRUE OR volume > 0", Verdict::True),
        ("(volume > 0) == TRUE", volume_u),
    ] {
        assert_eq!(
            program(expression, &ctx).evaluate(&env),
            Ok(expected),
            "{expression}"
        );
    }
}

// ------------------------------------------------- ④ determinism

fn permutations<X: Clone>(items: &[X]) -> Vec<Vec<X>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut all = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let mut rest = items.to_vec();
        rest.remove(index);
        for mut tail in permutations(&rest) {
            tail.insert(0, item.clone());
            all.push(tail);
        }
    }
    all
}

#[test]
fn a_verdict_ignores_insertion_order_and_repeats_after_recompiling() {
    let ctx = s04();
    let expression = "close > zone_hi AND volume > 0 OR low < zone_lo";
    let first = program(expression, &ctx);
    // A second compilation — a restart — is the same program.
    assert_eq!(program(expression, &ctx), first);
    assert_eq!(
        first.inputs(),
        ["close", "low", "volume", "zone_hi", "zone_lo"]
    );

    let slots = [
        ("zone_lo", healthy(num(2, 0))),
        ("volume", healthy(num(5, 0))),
        ("low", empty(Quality::Missing)),
        ("close", stale(num(3, 0))),
        ("zone_hi", healthy(num(2, 0))),
    ];
    let expected = undecidable([
        ("close", QualityOrMissing::Unhealthy(Quality::Stale)),
        ("low", QualityOrMissing::NoValue(Quality::Missing)),
    ]);
    let reference = EvalInput::new(slots.clone()).expect("identifiers");
    let orders = permutations(&slots);
    assert_eq!(orders.len(), 120);
    for order in orders {
        let env = EvalInput::new(order).expect("identifiers");
        assert_eq!(env, reference);
        for _ in 0..2 {
            assert_eq!(first.evaluate(&env), Ok(expected.clone()));
        }
    }
}

/// `inputs()` is sorted and distinct, and names exactly what stage 4 binds
/// (`registry::inputs::identifiers`) for every guard the VM accepts;
/// `bindings()` is, in the same order, the capability `registry::inputs::bind`
/// gives each name at the context's trigger timeframe.
#[test]
fn inputs_are_the_sorted_distinct_names_stage_4_binds() {
    let (s04_ctx, acc_ctx) = (s04(), acc());
    let (m15, zones) = ("OHLCV.M15", "STRUCTURE.ZONES");
    for (expression, ctx, bindings) in [
        ("close > zone_hi", &s04_ctx, vec![m15, zones]),
        (
            "zone_hi < close AND volume > 0 OR close > zone_lo",
            &s04_ctx,
            vec![m15, m15, zones, zones],
        ),
        (
            "NOT (zone_role == 'SUPPORT') AND close >= 1.50",
            &s04_ctx,
            vec![m15, zones],
        ),
        (
            "((low < zone_lo)) or not (volume != 0)",
            &s04_ctx,
            vec![m15, m15, zones],
        ),
        (
            "zone_role == \"RESISTANCE\" AND zone_role != 'x'",
            &s04_ctx,
            vec![zones],
        ),
        ("TRUE", &s04_ctx, vec![]),
        // ACC: bars on D1, a feature, a calendar capability.
        (
            "trading_days AND close > sma_20",
            &acc_ctx,
            vec!["OHLCV.D1", "FEATURE.sma_20", "CALENDAR.TRADING_DAYS"],
        ),
    ] {
        let compiled = program(expression, ctx);
        let mut names = inputs::identifiers(expression);
        names.sort_unstable();
        names.dedup();
        assert_eq!(compiled.inputs(), names, "{expression}");
        let expected: Vec<CapabilityId> = bindings
            .into_iter()
            .map(|id| CapabilityId(id.to_owned()))
            .collect();
        assert_eq!(compiled.bindings(), expected, "{expression}");
        // Name by name, what stage 4's own binding answers.
        for (name, capability) in compiled.inputs().iter().zip(compiled.bindings()) {
            assert_eq!(
                inputs::bind(name, Some(ctx.trigger_tf), ctx.registry),
                inputs::Binding::Capability(capability.clone()),
                "{expression}: {name}"
            );
        }
    }
}

// ------------------------------------------------- ⑤ numbers

#[test]
fn numbers_compare_on_their_common_scale() {
    let ctx = s04();
    for (expression, close, expected) in [
        // `2.0` (raw 20, scale 1) against raw 2 at scale 0.
        ("close == 2.0", num(2, 0), true),
        ("close >= 2.0", num(2, 0), true),
        ("close > 2.0", num(2, 0), false),
        ("close != 2.0", num(2, 0), false),
        // `1.50` (raw 150, scale 2) against 1.5 (raw 15, scale 1), both ways.
        ("close == 1.50", num(15, 1), true),
        ("close == 1.5", num(150, 2), true),
        // One ten-thousandth below the boundary, and on it.
        ("close < 2.0", num(19_999, 4), true),
        ("close >= 2.0", num(19_999, 4), false),
        ("close < 2.0", num(20_000, 4), false),
        ("close >= 2.0", num(20_000, 4), true),
        ("close <= 2.0", num(20_000, 4), true),
        ("close > 2.0", num(20_001, 4), true),
        // A negative input value compares; only a negative literal is refused.
        ("close < 0", num(-5, 1), true),
        ("close >= 0.000", num(0, 0), true),
    ] {
        let env = input([("close", healthy(close.clone()))]);
        assert_eq!(
            program(expression, &ctx).evaluate(&env),
            Ok(verdict_of(expected)),
            "{expression} with {close:?}"
        );
    }
}

#[test]
fn a_rescale_that_leaves_i64_is_refused_at_its_boundary() {
    let ctx = s04();
    let overflow = |offset: usize, scale: u8| EvalError::ScaleOverflow {
        offset,
        scale,
        reason: DomainError::NumericOverflow,
    };
    // close = 10^-18: every literal is raised to scale 18.
    let finest = input([("close", healthy(num(1, 18)))]);
    // 9 x 10^18 still fits i64 (max ~9.22 x 10^18) ...
    assert_eq!(
        program("close < 9", &ctx).evaluate(&finest),
        Ok(Verdict::True)
    );
    // ... 10 x 10^18 does not.
    assert_eq!(
        program("close < 10", &ctx).evaluate(&finest),
        Err(overflow(6, 18))
    );
    // The input side overflows the same way; at one scale nothing is raised.
    let largest = input([("close", healthy(num(i64::MAX, 0)))]);
    assert_eq!(
        program("close > 0.5", &ctx).evaluate(&largest),
        Err(overflow(6, 1))
    );
    assert_eq!(
        program("close > 1", &ctx).evaluate(&largest),
        Ok(Verdict::True)
    );
    // Two inputs.
    let pair = input([
        ("close", healthy(num(i64::MAX, 0))),
        ("zone_hi", healthy(num(1, 1))),
    ]);
    assert_eq!(
        program("close > zone_hi", &ctx).evaluate(&pair),
        Err(overflow(6, 1))
    );
    // No short-circuit: a false conjunct does not hide the overflow, in
    // either order.
    assert_eq!(
        program("close < 0 AND close < 10", &ctx).evaluate(&finest),
        Err(overflow(20, 18))
    );
    assert_eq!(
        program("close < 10 AND close < 0", &ctx).evaluate(&finest),
        Err(overflow(6, 18))
    );
}

#[test]
fn a_literal_must_fit_fixed() {
    let ctx = s04();
    // MAX_SCALE = 18 fraction digits fits; 19 does not.
    assert_eq!(
        program("close >= 0.000000000000000001", &ctx)
            .evaluate(&input([("close", healthy(num(1, 18)))])),
        Ok(Verdict::True)
    );
    assert_eq!(
        refusal("close >= 0.0000000000000000001", &ctx),
        unsupported(Construct::NumberOutOfRange, 9)
    );
    // i64::MAX is the largest raw; one more does not fit.
    assert_eq!(
        program("close <= 9223372036854775807", &ctx)
            .evaluate(&input([("close", healthy(num(i64::MAX, 0)))])),
        Ok(Verdict::True)
    );
    assert_eq!(
        refusal("close <= 9223372036854775808", &ctx),
        unsupported(Construct::NumberOutOfRange, 9)
    );
}

// ------------------------------------------------- ⑥ static refusals

#[test]
fn constructs_outside_the_grammar_are_refused_where_they_start() {
    let ctx = s04();
    for (expression, what, offset) in [
        ("", Construct::EmptyExpression, 0),
        ("   ", Construct::EmptyExpression, 0),
        ("break_of(zone_hi)", Construct::FunctionCall, 0),
        (
            "close > zone_hi AND break_of (zone_hi)",
            Construct::FunctionCall,
            20,
        ),
        ("close + 1 > zone_hi", Construct::Arithmetic, 6),
        ("close > zone_hi * 2", Construct::Arithmetic, 16),
        ("close - zone_hi > 0", Construct::Arithmetic, 6),
        ("close / 2 > 1", Construct::Arithmetic, 6),
        ("close > * 2", Construct::Arithmetic, 8),
        ("close > 1e5", Construct::Exponent, 8),
        ("close > 1E+5", Construct::Exponent, 8),
        ("close > 5bars", Construct::UnitSuffix, 8),
        ("close > 2.0x", Construct::UnitSuffix, 8),
        ("close > 1_000", Construct::UnitSuffix, 8),
        ("close > -1", Construct::Sign, 8),
        ("+1 < close", Construct::Sign, 0),
        ("NOT -close > 1", Construct::Sign, 4),
        ("close > 2.", Construct::MalformedNumber, 8),
        ("close > 1.2.3", Construct::MalformedNumber, 8),
        ("close > .5", Construct::MalformedNumber, 8),
        ("close == 'X", Construct::UnterminatedString, 9),
        ("close == \"X", Construct::UnterminatedString, 9),
        ("close == 'X\"", Construct::UnterminatedString, 9),
        ("(close > 1", Construct::UnbalancedParenthesis, 0),
        ("((close > 1)", Construct::UnbalancedParenthesis, 0),
        ("close > 1)", Construct::UnbalancedParenthesis, 9),
        ("close > > 1", Construct::ExpectedOperand, 8),
        ("close <> 1", Construct::ExpectedOperand, 7),
        (
            "close > 1 AND AND volume > 0",
            Construct::ExpectedOperand,
            14,
        ),
        ("close > 1 OR OR volume > 0", Construct::ExpectedOperand, 13),
        ("close > 1 AND", Construct::ExpectedOperand, 13),
        ("AND close > 1", Construct::ExpectedOperand, 0),
        ("NOT", Construct::ExpectedOperand, 3),
        ("()", Construct::ExpectedOperand, 1),
        ("close == NOT volume", Construct::ExpectedOperand, 9),
        ("1 < close < 2", Construct::ComparisonChain, 10),
        ("close == zone_hi == TRUE", Construct::ComparisonChain, 17),
        ("close zone_hi", Construct::MissingOperator, 6),
        ("(close > 1) (volume > 0)", Construct::MissingOperator, 12),
        ("close > 1 NOT volume > 0", Construct::MissingOperator, 10),
        ("TRUE (close)", Construct::MissingOperator, 5),
        ("close in zone_hi", Construct::Membership, 6),
        ("close IN zone_hi", Construct::Membership, 6),
        ("close > 1 ? TRUE : FALSE", Construct::Conditional, 10),
        ("close >= 1 # note", Construct::UnexpectedCharacter, 11),
        ("close = 1", Construct::UnexpectedCharacter, 6),
        ("close >= = 1", Construct::UnexpectedCharacter, 9),
        (
            "close > 1 && volume > 0",
            Construct::UnexpectedCharacter,
            10,
        ),
        (
            "close > 1 || volume > 0",
            Construct::UnexpectedCharacter,
            10,
        ),
        ("!(close > 1)", Construct::UnexpectedCharacter, 0),
        ("close.x > 1", Construct::UnexpectedCharacter, 5),
        ("close > 종가", Construct::UnexpectedCharacter, 8),
    ] {
        assert_eq!(
            refusal(expression, &ctx),
            unsupported(what, offset),
            "{expression:?}"
        );
    }
}

#[test]
fn a_name_that_binds_to_nothing_declared_is_refused() {
    let ctx = s04();
    for (expression, expected) in [
        // No producer answers to the name.
        (
            "close > rvol_confirm",
            undeclared("rvol_confirm", 8, UndeclaredCause::NoProducer),
        ),
        // A producer answers, but S04 declares no `SESSION.ACTIVITY`.
        (
            "close > tick_rvol",
            undeclared("tick_rvol", 8, not_declared("SESSION.ACTIVITY")),
        ),
        // A bare word is a name, never an enum literal.
        (
            "close == A",
            undeclared("A", 9, UndeclaredCause::NoProducer),
        ),
        // Names are case-sensitive; only the reserved words are not.
        (
            "CLOSE > 1",
            undeclared("CLOSE", 0, UndeclaredCause::NoProducer),
        ),
        // `in` where an operand belongs is just a name.
        ("in", undeclared("in", 0, UndeclaredCause::NoProducer)),
        // Bound, but S04 does not declare the capability.
        (
            "trend_state == 'UP'",
            undeclared("trend_state", 0, not_declared("REGIME.TREND")),
        ),
        (
            "close > sma_20",
            undeclared("sma_20", 8, not_declared("FEATURE.sma_20")),
        ),
        // The first undeclared name in source order, at its first use.
        (
            "tick_rvol > floor",
            undeclared("tick_rvol", 0, not_declared("SESSION.ACTIVITY")),
        ),
        (
            "zone_hi > floor AND tick_rvol > 0",
            undeclared("floor", 10, UndeclaredCause::NoProducer),
        ),
        (
            "floor > 1 OR floor < 0",
            undeclared("floor", 0, UndeclaredCause::NoProducer),
        ),
    ] {
        assert_eq!(refusal(expression, &ctx), expected, "{expression:?}");
    }

    // Syntax is judged before names, names before types.
    assert_eq!(
        refusal("tick_rvol > 1e5", &ctx),
        unsupported(Construct::Exponent, 12)
    );
    assert_eq!(
        refusal("tick_rvol > 'X'", &ctx),
        undeclared("tick_rvol", 0, not_declared("SESSION.ACTIVITY"))
    );

    // A bar field reads the bars of the context's trigger timeframe.
    let m5 = EvalContext {
        price_tf: None,
        trigger_tf: Timeframe::M5,
        ..s04()
    };
    assert_eq!(
        refusal("close > 1", &m5),
        undeclared("close", 0, not_declared("OHLCV.M5"))
    );
}

#[test]
fn operand_types_are_fixed_when_the_program_compiles() {
    use ValueType::{Bool, Code, Number};
    let ctx = s04();
    let mismatch = |offset: usize, expected: ValueType, found: ValueType| EvalError::TypeMismatch {
        offset,
        expected,
        found,
    };
    for (expression, expected) in [
        ("close > 'X'", mismatch(8, Number, Code)),
        ("'X' > close", mismatch(0, Number, Code)),
        ("TRUE < FALSE", mismatch(0, Number, Bool)),
        ("'A' == 1", mismatch(7, Code, Number)),
        ("TRUE == 1", mismatch(8, Bool, Number)),
        ("close > 1 AND 2", mismatch(14, Bool, Number)),
        ("2", mismatch(0, Bool, Number)),
        ("'X'", mismatch(0, Bool, Code)),
        ("NOT 'X'", mismatch(4, Bool, Code)),
        ("(close > 1) > 2", mismatch(0, Number, Bool)),
        // One input, two uses that disagree.
        ("close > 1 AND close", mismatch(14, Bool, Number)),
        ("close == 'X' AND close > 1", mismatch(17, Number, Code)),
        ("close == TRUE AND close > 1", mismatch(18, Number, Bool)),
        // Post-order: the parenthesized use fixes NUMBER first, so the use
        // refused is the one at offset 0 (the `bind.rs` `infer` doc example).
        ("close == (close > 1)", mismatch(0, Bool, Number)),
        // Two inputs compared with `==` share one type.
        (
            "close == zone_hi AND zone_hi == 'X' AND close > 1",
            mismatch(40, Number, Code),
        ),
    ] {
        assert_eq!(refusal(expression, &ctx), expected, "{expression:?}");
    }
}

/// A comparison right after a comparison is refused by the parser as
/// `COMPARISON_CHAIN`, wherever it stands. A parenthesized comparison is not a
/// chain: it is a `BOOL` operand, refused by typing when an ordering needs a
/// number, and the way to compare a comparison's result with `==` / `!=`.
#[test]
fn a_second_comparison_is_a_chain_and_a_parenthesized_one_an_operand() {
    let ctx = s04();
    assert_eq!(
        refusal("low < close < zone_hi", &ctx),
        unsupported(Construct::ComparisonChain, 12)
    );
    assert_eq!(
        refusal("volume AND close > zone_lo > zone_hi", &ctx),
        unsupported(Construct::ComparisonChain, 27)
    );
    assert_eq!(
        refusal("(close > low) > zone_hi", &ctx),
        EvalError::TypeMismatch {
            offset: 0,
            expected: ValueType::Number,
            found: ValueType::Bool,
        }
    );
    let bars = input([("close", healthy(num(3, 0))), ("low", healthy(num(1, 0)))]);
    assert_eq!(
        program("(close > low) == TRUE", &ctx).evaluate(&bars),
        Ok(Verdict::True)
    );
}

// ------------------------------------------------- entry-wide types

/// Builds an S04 entry with the three guards replaced.
fn entry_with(can_arm: &str, can_trigger: &str, invalidate: Option<&str>) -> NormalizedEntry {
    let mut entry = S04.entry.clone();
    entry.can_arm = can_arm.to_owned();
    entry.can_trigger = can_trigger.to_owned();
    entry.invalidate = match invalidate {
        Some(text) => InvalidationGuard::Expression(text.to_owned()),
        None => InvalidationGuard::Absent,
    };
    entry
}

fn guard_type_mismatch(
    guard: Guard,
    offset: usize,
    expected: ValueType,
    found: ValueType,
) -> EvalError {
    EvalError::InGuard {
        guard,
        error: Box::new(EvalError::TypeMismatch {
            offset,
            expected,
            found,
        }),
    }
}

/// The guards of an entry read one input, so a name has one type across them.
/// Each guard below compiles on its own; together, the later guard in field
/// order is refused at its own use of the name.
#[test]
fn a_name_has_one_type_across_the_guards_of_an_entry() {
    use ValueType::{Bool, Code, Number};
    let ctx = s04();
    for guard in [
        "volume > 0",
        "volume",
        "zone_role == 'SUPPORT'",
        "close < 0 OR zone_role > 1",
        "zone_hi > 1 AND zone_lo == 'X'",
        "zone_hi == zone_lo",
    ] {
        program(guard, &ctx);
    }
    for (label, entry, refused) in [
        (
            "NUMBER in can_arm, BOOL in can_trigger",
            entry_with("volume > 0", "volume", None),
            guard_type_mismatch(Guard::CanTrigger, 0, Bool, Number),
        ),
        (
            "the same pair the other way round",
            entry_with("volume", "volume > 0", None),
            guard_type_mismatch(Guard::CanTrigger, 0, Number, Bool),
        ),
        (
            "CODE in can_arm, NUMBER in invalidate",
            entry_with(
                "zone_role == 'SUPPORT'",
                "close > 1",
                Some("close < 0 OR zone_role > 1"),
            ),
            guard_type_mismatch(Guard::Invalidate, 13, Number, Code),
        ),
        (
            "can_trigger compares two names can_arm typed differently",
            entry_with("zone_hi > 1 AND zone_lo == 'X'", "zone_hi == zone_lo", None),
            guard_type_mismatch(Guard::CanTrigger, 11, Number, Code),
        ),
    ] {
        assert_eq!(
            EntryPrograms::compile(&entry, &ctx),
            Err(refused),
            "{label}"
        );
    }
}

/// A type fixed in one guard reaches every input another guard compares with
/// that name, across as many guards as the comparisons chain.
#[test]
fn a_type_fixed_in_one_guard_reaches_the_inputs_compared_with_it_in_another() {
    use ValueType::{Code, Number};
    let ctx = s04();
    let mistyped =
        |input: &str, expected: ValueType, actual: ValueType| EvalError::InputTypeMismatch {
            input: input.to_owned(),
            expected,
            actual,
        };

    // can_arm leaves `zone_hi` and `zone_lo` free; can_trigger fixes `zone_hi`
    // NUMBER, so `zone_lo` is NUMBER in can_arm too.
    let entry = entry_with("zone_hi == zone_lo", "zone_hi > 1", None);
    let programs = EntryPrograms::compile(&entry, &ctx).expect("the guards agree");
    // With no `zone_hi` value only the entry-wide type can refuse a CODE
    // `zone_lo`: the guard compiled alone reads it as undecidable ...
    let lone_code = input([("zone_lo", healthy(code("X")))]);
    assert_eq!(
        program("zone_hi == zone_lo", &ctx).evaluate(&lone_code),
        Ok(undecidable([("zone_hi", QualityOrMissing::NotSupplied)]))
    );
    // ... while in the entry `zone_lo` is NUMBER.
    assert_eq!(
        programs.can_arm().evaluate(&lone_code),
        Err(mistyped("zone_lo", Number, Code))
    );
    assert_eq!(
        evaluate_entry(&entry, &programs, &lone_code),
        Err(EvalError::InGuard {
            guard: Guard::CanArm,
            error: Box::new(mistyped("zone_lo", Number, Code)),
        })
    );
    assert_eq!(
        programs.can_arm().evaluate(&input([
            ("zone_hi", healthy(num(15, 1))),
            ("zone_lo", healthy(num(150, 2))),
        ])),
        Ok(Verdict::True)
    );

    // A chain through all three guards: `invalidate` fixes `zone_role` CODE,
    // `can_trigger` ties it to `zone_lo`, `can_arm` ties that to `zone_hi`.
    let entry = entry_with(
        "zone_hi == zone_lo",
        "zone_lo == zone_role",
        Some("zone_role == 'SUPPORT'"),
    );
    let programs = EntryPrograms::compile(&entry, &ctx).expect("the guards agree");
    assert_eq!(
        programs
            .can_arm()
            .evaluate(&input([("zone_hi", healthy(num(1, 0)))])),
        Err(mistyped("zone_hi", Code, Number))
    );
    assert_eq!(
        programs.can_arm().evaluate(&input([
            ("zone_hi", healthy(code("SUPPORT"))),
            ("zone_lo", healthy(code("SUPPORT"))),
        ])),
        Ok(Verdict::True)
    );

    // Two types reaching one class: can_trigger fixes it NUMBER through
    // `zone_hi`, invalidate CODE through `zone_lo` — invalidate is refused.
    assert_eq!(
        EntryPrograms::compile(
            &entry_with("zone_hi == zone_lo", "zone_hi > 1", Some("zone_lo == 'X'")),
            &ctx
        ),
        Err(guard_type_mismatch(Guard::Invalidate, 0, Code, Number))
    );
}

// ------------------------------------------------- ⑦ the canonical guards

/// The canonical packages' guards compile. S04's names are candidate-scoped
/// inputs over the declared `OHLCV.M15` and `SESSION.ACTIVITY` values; ACC's
/// read the §7-2 market-direction gate (`BENCHMARK.MA50_MA200`) and the four
/// ACCUMULATE capabilities registered ahead of their producers. ACC's grade
/// and gate words are quoted code literals: a bare `A` / `PASS` is a name like
/// any other and still refused (`GPT-AUTO-CHECK-0078`/`0079` — the quoting is
/// load-bearing, and producer absence was the only other reason a canonical
/// guard was refused).
#[test]
fn the_canonical_guards_of_both_packages_compile() {
    let s04 = canonical(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml"
    ));
    let acc = canonical(include_str!(
        "../../../strategies/packages/ACC_HIDDEN_GEM/1.0.0/strategy.toml"
    ));
    let (s04_ctx, acc_ctx) = (canonical_context(&s04), canonical_context(&acc));
    let s04_invalidate = s04.entry.invalidate.as_deref().expect("S04 invalidate");
    let acc_invalidate = acc.entry.invalidate.as_deref().expect("ACC invalidate");

    // Pinned, so an edit to a canonical guard re-opens this test.
    assert_eq!(
        s04.entry.can_arm,
        "level_respect AND (rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')"
    );
    assert_eq!(
        s04.entry.can_trigger,
        "resistance_break AND tick_rvol >= 2.0 AND session_turnover >= turnover_floor"
    );
    assert_eq!(s04_invalidate, "trigger_level_break_intraday");
    assert_eq!(
        acc.entry.can_arm,
        "hidden_gem_grade == 'A' OR promoted_from_swing"
    );
    assert_eq!(
        acc.entry.can_trigger,
        "market_direction_gate == 'PASS' AND next_tranche_due"
    );
    assert_eq!(acc_invalidate, "thesis_invalidation");

    // The bare enum words are names, bound to nothing.
    let no_producer = |identifier: &str, offset: usize| {
        undeclared(identifier, offset, UndeclaredCause::NoProducer)
    };
    for (text, expected) in [
        ("hidden_gem_grade == A", no_producer("A", 20)),
        ("market_direction_gate == PASS", no_producer("PASS", 25)),
        ("close == A", no_producer("A", 9)),
        ("close == PASS", no_producer("PASS", 9)),
    ] {
        assert_eq!(refusal(text, &acc_ctx), expected, "{text:?}");
    }

    // S04's three guards compile over the trigger timeframe's bars and the
    // session activity the package declares; ACC's over the gate and the four
    // ACCUMULATE capabilities. One binding per input, in input-name order.
    let m15 = CapabilityId("OHLCV.M15".to_owned());
    let activity = CapabilityId("SESSION.ACTIVITY".to_owned());
    let id = |text: &str| CapabilityId(text.to_owned());
    for (text, ctx, bindings) in [
        (
            s04.entry.can_arm.as_str(),
            &s04_ctx,
            vec![m15.clone(), activity.clone()],
        ),
        (
            s04.entry.can_trigger.as_str(),
            &s04_ctx,
            vec![m15.clone(), activity.clone(), activity.clone(), activity],
        ),
        (s04_invalidate, &s04_ctx, vec![m15]),
        (
            acc.entry.can_arm.as_str(),
            &acc_ctx,
            vec![id("HIDDEN_GEM.GRADE"), id("PROMOTION.SWING_TO_ACCUMULATE")],
        ),
        (
            acc.entry.can_trigger.as_str(),
            &acc_ctx,
            vec![id("BENCHMARK.MA50_MA200"), id("ACCUMULATION.TRANCHE_DUE")],
        ),
        (acc_invalidate, &acc_ctx, vec![id("THESIS.INVALIDATION")]),
    ] {
        assert_eq!(program(text, ctx).bindings(), bindings, "{text}");
    }

    // The §7-2 order "시장 방향 게이트 먼저": PASS lets a due tranche trigger,
    // FAIL holds it, and an unknown gate decides nothing — never a pass.
    let trigger = program(&acc.entry.can_trigger, &acc_ctx);
    let due = || ("next_tranche_due", healthy(Value::Bool(true)));
    assert_eq!(
        trigger.evaluate(&input([
            ("market_direction_gate", healthy(code("PASS"))),
            due()
        ])),
        Ok(Verdict::True)
    );
    assert_eq!(
        trigger.evaluate(&input([
            ("market_direction_gate", healthy(code("FAIL"))),
            due()
        ])),
        Ok(Verdict::False)
    );
    assert_eq!(
        trigger.evaluate(&input([due()])),
        Ok(undecidable([(
            "market_direction_gate",
            QualityOrMissing::NotSupplied
        )]))
    );
    // The grade reads its literal; with no producer there is no slot, and
    // nothing arms.
    let arm = program(&acc.entry.can_arm, &acc_ctx);
    assert_eq!(
        arm.evaluate(&input([
            ("hidden_gem_grade", healthy(code("B"))),
            ("promoted_from_swing", healthy(Value::Bool(false))),
        ])),
        Ok(Verdict::False)
    );
    assert_eq!(
        arm.evaluate(&input([])),
        Ok(undecidable([
            ("hidden_gem_grade", QualityOrMissing::NotSupplied),
            ("promoted_from_swing", QualityOrMissing::NotSupplied),
        ]))
    );
}

// ------------------------------------------------- ⑧ runtime type mismatch

#[test]
fn a_mistyped_input_value_is_an_error_never_a_verdict() {
    use ValueType::{Bool, Code, Number};
    let ctx = s04();
    let mismatch =
        |input: &str, expected: ValueType, actual: ValueType| EvalError::InputTypeMismatch {
            input: input.to_owned(),
            expected,
            actual,
        };

    let compare = program("close > zone_hi", &ctx);
    assert_eq!(
        compare.evaluate(&input([
            ("close", healthy(code("X"))),
            ("zone_hi", healthy(num(1, 0))),
        ])),
        Err(mismatch("close", Number, Code))
    );
    assert_eq!(
        compare.evaluate(&input([
            ("close", healthy(num(1, 0))),
            ("zone_hi", healthy(Value::Bool(true))),
        ])),
        Err(mismatch("zone_hi", Number, Bool))
    );
    // Quality exempts nothing: a STALE mistyped value is still refused ...
    assert_eq!(
        compare.evaluate(&input([("close", stale(code("X")))])),
        Err(mismatch("close", Number, Code))
    );
    // ... and so is one behind a conjunct that is already false.
    assert_eq!(
        program("close < 0 AND zone_role", &ctx).evaluate(&input([
            ("close", healthy(num(1, 0))),
            ("zone_role", healthy(code("SUPPORT"))),
        ])),
        Err(mismatch("zone_role", Bool, Code))
    );
    // A slot without a value has no type to check.
    assert_eq!(
        compare.evaluate(&input([
            ("close", empty(Quality::Missing)),
            ("zone_hi", healthy(num(1, 0))),
        ])),
        Ok(undecidable([(
            "close",
            QualityOrMissing::NoValue(Quality::Missing)
        )]))
    );
    // Equality with a literal fixes the input's type.
    assert_eq!(
        program("zone_role == 'SUPPORT'", &ctx)
            .evaluate(&input([("zone_role", healthy(num(1, 0)))])),
        Err(mismatch("zone_role", Code, Number))
    );
    // Two inputs compared only with each other: one type, set by the first, by
    // identifier, to carry a value (`zone_hi` < `zone_lo`).
    let pair = program("zone_hi == zone_lo", &ctx);
    assert_eq!(
        pair.evaluate(&input([
            ("zone_lo", healthy(code("X"))),
            ("zone_hi", healthy(num(1, 0))),
        ])),
        Err(mismatch("zone_lo", Number, Code))
    );
    // Without a value `zone_hi` sets nothing: no mismatch, just undecidable.
    assert_eq!(
        pair.evaluate(&input([
            ("zone_hi", empty(Quality::Missing)),
            ("zone_lo", healthy(code("X"))),
        ])),
        Ok(undecidable([(
            "zone_hi",
            QualityOrMissing::NoValue(Quality::Missing)
        )]))
    );
    for (zone_hi, zone_lo, expected) in [
        (num(15, 1), num(150, 2), Verdict::True),
        (code("X"), code("X"), Verdict::True),
        (Value::Bool(true), Value::Bool(false), Verdict::False),
    ] {
        assert_eq!(
            pair.evaluate(&input([
                ("zone_hi", healthy(zone_hi)),
                ("zone_lo", healthy(zone_lo)),
            ])),
            Ok(expected)
        );
    }

    // The ACC declared-only fixture reads `trading_days` as BOOL; its producer
    // (`calendar/trading_days.rs` `trading_days_between`) yields a count, and a
    // count is refused rather than read as a truth value.
    let programs = EntryPrograms::compile(&ACC.entry, &acc()).expect("ACC guards compile");
    let error = evaluate_entry(
        &ACC.entry,
        &programs,
        &input([
            ("close", healthy(num(71_000, 0))),
            ("sma_20", healthy(num(70_000, 0))),
            ("trading_days", healthy(num(5, 0))),
        ]),
    )
    .expect_err("a count is not a truth value");
    assert_eq!(
        error,
        EvalError::InGuard {
            guard: Guard::CanTrigger,
            error: Box::new(mismatch("trading_days", Bool, Number)),
        }
    );
}

// ------------------------------------------------- inputs and errors

#[test]
fn an_eval_input_takes_each_identifier_once() {
    for name in [
        "", "1close", "close-1", "close ", " close", "zone.hi", "종가", "and", "TRUE", "Not",
    ] {
        assert_eq!(
            EvalInput::new([(name, healthy(num(1, 0)))]),
            Err(EvalError::InvalidInputName {
                name: name.to_owned()
            }),
            "{name:?}"
        );
    }
    assert_eq!(
        EvalInput::new([("close", healthy(num(1, 0))), ("close", stale(num(2, 0))),]),
        Err(EvalError::DuplicateInput {
            name: "close".to_owned()
        })
    );
    // Case-sensitive, so two inputs; `_` and `in` are identifiers.
    let env = input([
        ("close", healthy(num(1, 0))),
        ("Close", healthy(num(2, 0))),
        ("_", empty(Quality::Missing)),
        ("in", empty(Quality::Missing)),
    ]);
    assert_eq!(env.get("close"), Some(&healthy(num(1, 0))));
    assert_eq!(env.get("Close"), Some(&healthy(num(2, 0))));
    assert_eq!(env.get("_"), Some(&empty(Quality::Missing)));
    assert_eq!(env.get("volume"), None);
}

#[test]
fn every_eval_error_has_a_distinct_code_and_says_where() {
    // Exhaustive: a new variant must be added here to compile.
    fn expected_code(error: &EvalError) -> &'static str {
        match error {
            EvalError::Unsupported { .. } => "UNSUPPORTED",
            EvalError::UndeclaredInput { .. } => "UNDECLARED_INPUT",
            EvalError::TypeMismatch { .. } => "TYPE_MISMATCH",
            EvalError::ScaleOverflow { .. } => "SCALE_OVERFLOW",
            EvalError::InputTypeMismatch { .. } => "INPUT_TYPE_MISMATCH",
            EvalError::InvalidInputName { .. } => "INVALID_INPUT_NAME",
            EvalError::DuplicateInput { .. } => "DUPLICATE_INPUT",
            EvalError::ColumnShape { .. } => "COLUMN_SHAPE",
            EvalError::InGuard { .. } => "IN_GUARD",
            EvalError::EntryMismatch { .. } => "ENTRY_MISMATCH",
        }
    }
    let samples = [
        (
            unsupported(Construct::FunctionCall, 0),
            "unsupported FUNCTION_CALL at offset 0",
        ),
        (
            undeclared("rvol_confirm", 8, UndeclaredCause::NoProducer),
            "undeclared input `rvol_confirm` at offset 8: no registered capability or feature answers to it",
        ),
        (
            undeclared("sma_20", 8, not_declared("FEATURE.sma_20")),
            "undeclared input `sma_20` at offset 8: it reads FEATURE.sma_20, which the package does not declare",
        ),
        (
            EvalError::TypeMismatch {
                offset: 8,
                expected: ValueType::Number,
                found: ValueType::Code,
            },
            "type mismatch at offset 8: expected NUMBER, found CODE",
        ),
        (
            EvalError::ScaleOverflow {
                offset: 6,
                scale: 18,
                reason: DomainError::NumericOverflow,
            },
            "comparison at offset 6 cannot raise its operands to scale 18: \
             integer tick arithmetic overflowed i64",
        ),
        (
            EvalError::InputTypeMismatch {
                input: "close".to_owned(),
                expected: ValueType::Number,
                actual: ValueType::Code,
            },
            "input `close` carries CODE; the program reads it as NUMBER",
        ),
        (
            EvalError::InvalidInputName {
                name: "1close".to_owned(),
            },
            "input name `1close` is not an identifier of the guard grammar",
        ),
        (
            EvalError::DuplicateInput {
                name: "close".to_owned(),
            },
            "input `close` is supplied more than once",
        ),
        (
            EvalError::ColumnShape {
                name: "a".to_owned(),
            },
            "column `a` does not fit the column input's subjects",
        ),
        (
            EvalError::InGuard {
                guard: Guard::CanTrigger,
                error: Box::new(unsupported(Construct::FunctionCall, 0)),
            },
            "entry.can_trigger: unsupported FUNCTION_CALL at offset 0",
        ),
        (
            EvalError::EntryMismatch {
                field: "entry.can_arm",
            },
            "entry programs do not match entry.can_arm",
        ),
    ];
    let mut codes = BTreeSet::new();
    for (error, display) in &samples {
        assert_eq!(error.code(), expected_code(error));
        assert!(
            error
                .code()
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte == b'_'),
            "{}",
            error.code()
        );
        assert_eq!(error.to_string(), *display);
        codes.insert(error.code());
    }
    // The samples cover every variant. The full set is read from the arms of
    // `EvalError::code` in the source (exhaustive, so one arm per variant): a
    // variant added without a sample here fails this assertion, while the
    // exhaustive match above stops compiling until it names the variant.
    let source = include_str!("../src/eval/mod.rs");
    let (_, body) = source
        .split_once("pub const fn code(&self) -> &'static str {")
        .expect("EvalError::code is defined in src/eval/mod.rs");
    let declared: BTreeSet<&str> = body
        .lines()
        .take_while(|line| line.trim_end() != "    }")
        .filter_map(|line| line.split_once("=> \""))
        .map(|(_, code)| code.trim_end().trim_end_matches(',').trim_end_matches('"'))
        .collect();
    assert_eq!(codes, declared);
}

#[test]
fn every_construct_has_a_distinct_code() {
    // Exhaustive: a new construct must be listed here to compile.
    fn position(construct: Construct) -> usize {
        match construct {
            Construct::EmptyExpression => 0,
            Construct::UnexpectedCharacter => 1,
            Construct::UnterminatedString => 2,
            Construct::MalformedNumber => 3,
            Construct::Exponent => 4,
            Construct::UnitSuffix => 5,
            Construct::NumberOutOfRange => 6,
            Construct::Sign => 7,
            Construct::Arithmetic => 8,
            Construct::FunctionCall => 9,
            Construct::Membership => 10,
            Construct::Conditional => 11,
            Construct::ComparisonChain => 12,
            Construct::ExpectedOperand => 13,
            Construct::MissingOperator => 14,
            Construct::UnbalancedParenthesis => 15,
            Construct::NestingTooDeep => 16,
        }
    }
    let all = [
        Construct::EmptyExpression,
        Construct::UnexpectedCharacter,
        Construct::UnterminatedString,
        Construct::MalformedNumber,
        Construct::Exponent,
        Construct::UnitSuffix,
        Construct::NumberOutOfRange,
        Construct::Sign,
        Construct::Arithmetic,
        Construct::FunctionCall,
        Construct::Membership,
        Construct::Conditional,
        Construct::ComparisonChain,
        Construct::ExpectedOperand,
        Construct::MissingOperator,
        Construct::UnbalancedParenthesis,
        Construct::NestingTooDeep,
    ];
    for (index, construct) in all.iter().enumerate() {
        assert_eq!(position(*construct), index);
        assert_eq!(construct.to_string(), construct.code());
    }
    let codes: BTreeSet<&str> = all.iter().map(|construct| construct.code()).collect();
    assert_eq!(codes.len(), all.len());
}

// ------------------------------------------------- entry wiring

#[test]
fn entry_programs_refuse_an_entry_they_were_not_compiled_from() {
    let ctx = s04();
    let programs = EntryPrograms::compile(&S04.entry, &ctx).expect("S04 guards compile");
    let bar = input([
        ("close", healthy(num(1, 0))),
        ("volume", healthy(num(1, 0))),
        ("zone_hi", healthy(num(2, 0))),
        ("zone_lo", healthy(num(0, 0))),
    ]);
    assert!(evaluate_entry(&S04.entry, &programs, &bar).is_ok());

    let mismatch = |field: &'static str| Err(EvalError::EntryMismatch { field });
    let mut entry = S04.entry.clone();
    entry.can_arm = "close >= zone_hi".to_owned();
    assert_eq!(
        evaluate_entry(&entry, &programs, &bar),
        mismatch("entry.can_arm")
    );
    let mut entry = S04.entry.clone();
    entry.can_trigger = "close > zone_hi".to_owned();
    assert_eq!(
        evaluate_entry(&entry, &programs, &bar),
        mismatch("entry.can_trigger")
    );
    let mut entry = S04.entry.clone();
    entry.invalidate = InvalidationGuard::Absent;
    assert_eq!(
        evaluate_entry(&entry, &programs, &bar),
        mismatch("entry.invalidate")
    );
    let mut entry = S04.entry.clone();
    entry.invalidate = InvalidationGuard::Expression("close <= zone_lo".to_owned());
    assert_eq!(
        evaluate_entry(&entry, &programs, &bar),
        mismatch("entry.invalidate")
    );
    let mut entry = S04.entry.clone();
    entry.trigger_tf = Timeframe::M30;
    assert_eq!(
        evaluate_entry(&entry, &programs, &bar),
        mismatch("entry.trigger_tf")
    );
    // Nor can a context for another timeframe compile the entry.
    let m30 = EvalContext {
        price_tf: None,
        trigger_tf: Timeframe::M30,
        ..s04()
    };
    assert_eq!(
        EntryPrograms::compile(&S04.entry, &m30),
        Err(EvalError::EntryMismatch {
            field: "entry.trigger_tf"
        })
    );
}

#[test]
fn a_guard_refusal_names_its_guard() {
    let ctx = s04();
    let in_guard = |guard: Guard, error: EvalError| EvalError::InGuard {
        guard,
        error: Box::new(error),
    };
    let mut entry = S04.entry.clone();
    entry.can_trigger = "break_of(zone_hi)".to_owned();
    assert_eq!(
        EntryPrograms::compile(&entry, &ctx),
        Err(in_guard(
            Guard::CanTrigger,
            unsupported(Construct::FunctionCall, 0)
        ))
    );
    // Compiled in field order: `can_arm` is reported first.
    entry.can_arm = "close >".to_owned();
    assert_eq!(
        EntryPrograms::compile(&entry, &ctx),
        Err(in_guard(
            Guard::CanArm,
            unsupported(Construct::ExpectedOperand, 7)
        ))
    );
    let mut entry = S04.entry.clone();
    entry.invalidate = InvalidationGuard::Expression("close < floor".to_owned());
    assert_eq!(
        EntryPrograms::compile(&entry, &ctx),
        Err(in_guard(
            Guard::Invalidate,
            undeclared("floor", 8, UndeclaredCause::NoProducer)
        ))
    );
    // Evaluation errors are tagged the same way; `invalidate` runs first.
    let programs = EntryPrograms::compile(&S04.entry, &ctx).expect("S04 guards compile");
    assert_eq!(
        evaluate_entry(
            &S04.entry,
            &programs,
            &input([("close", healthy(code("X")))])
        ),
        Err(in_guard(
            Guard::Invalidate,
            EvalError::InputTypeMismatch {
                input: "close".to_owned(),
                expected: ValueType::Number,
                actual: ValueType::Code,
            }
        ))
    );
}

// ------------------------------------------------- precedence and nesting

#[test]
fn comparison_binds_tighter_than_not_than_and_than_or() {
    let ctx = s04();
    let bars = input([
        ("close", healthy(num(3, 0))),
        ("zone_hi", healthy(num(2, 0))),
        ("volume", healthy(num(0, 0))),
        ("low", healthy(num(1, 0))),
    ]);
    let verdict = |expression: &str| program(expression, &ctx).evaluate(&bars);
    for (expression, expected, regrouped, regrouped_expected) in [
        // NOT (T) — `(NOT close) > zone_hi` would not even type.
        ("NOT close > zone_hi", false, "NOT (close > zone_hi)", false),
        // T OR (F AND F) = T, while (T OR F) AND F = F.
        (
            "close > 1 OR volume > 0 AND low > 5",
            true,
            "(close > 1 OR volume > 0) AND low > 5",
            false,
        ),
        // (NOT F) AND F = F, while NOT (F AND F) = T.
        (
            "NOT volume > 0 AND low > 5",
            false,
            "NOT (volume > 0 AND low > 5)",
            true,
        ),
        // (NOT T) OR T = T, while NOT (T OR T) = F.
        (
            "NOT close > 1 OR close > 2",
            true,
            "NOT (close > 1 OR close > 2)",
            false,
        ),
    ] {
        assert_eq!(
            verdict(expression),
            Ok(verdict_of(expected)),
            "{expression}"
        );
        assert_eq!(
            verdict(regrouped),
            Ok(verdict_of(regrouped_expected)),
            "{regrouped}"
        );
    }
    // Reserved words in any letter case; NOT repeats.
    for expression in [
        "close > 1 and low < 2",
        "close > 1 And low < 2",
        "true",
        "True",
        "not FALSE",
        "NOT NOT close > 1",
        "true and not false or FALSE",
    ] {
        assert_eq!(verdict(expression), Ok(Verdict::True), "{expression}");
    }
    // Every reserved word is grammar, never a name.
    for word in inputs::RESERVED_WORDS {
        for spelling in [word.to_owned(), word.to_ascii_uppercase()] {
            match Program::compile(&spelling, &ctx) {
                Ok(compiled) => assert!(compiled.inputs().is_empty(), "{spelling}"),
                Err(error) => assert_eq!(error.code(), "UNSUPPORTED", "{spelling}"),
            }
        }
    }
}

#[test]
fn nesting_is_bounded_and_flat_chains_are_not() {
    let ctx = s04();
    let none = EvalInput::default();
    let parens = |depth: usize| format!("{}TRUE{}", "(".repeat(depth), ")".repeat(depth));
    assert_eq!(
        program(&parens(MAX_NESTING), &ctx).evaluate(&none),
        Ok(Verdict::True)
    );
    assert_eq!(
        refusal(&parens(MAX_NESTING + 1), &ctx),
        unsupported(Construct::NestingTooDeep, MAX_NESTING)
    );
    let nots = |depth: usize| format!("{}TRUE", "NOT ".repeat(depth));
    assert_eq!(
        program(&nots(MAX_NESTING), &ctx).evaluate(&none),
        Ok(verdict_of(MAX_NESTING.is_multiple_of(2)))
    );
    assert_eq!(
        refusal(&nots(MAX_NESTING + 1), &ctx),
        unsupported(Construct::NestingTooDeep, 4 * MAX_NESTING)
    );
    // A flat chain of any length is one level.
    let chain = std::iter::repeat_n("close > 1", 10_000)
        .collect::<Vec<_>>()
        .join(" AND ");
    assert_eq!(
        program(&chain, &ctx).evaluate(&input([("close", healthy(num(2, 0)))])),
        Ok(Verdict::True)
    );
}

// ------------------------------------------------- ⑨ the S-4b guard inputs

/// S04-shaped guards over the S-4b bindings: three candidate-scoped names on
/// the trigger timeframe's bars and four `SESSION.ACTIVITY` keys.
const S4B_CAN_ARM: &str =
    "level_respect AND (rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')";
const S4B_CAN_TRIGGER: &str =
    "resistance_break AND tick_rvol >= 2.0 AND session_turnover >= turnover_floor";
const S4B_INVALIDATE: &str = "trigger_level_break_intraday";

/// The declared-only S04 fixture with the S-4b guards, and — when
/// `declare_activity` — a `SESSION.ACTIVITY` requirement (non-bar data: no
/// timeframe, no warmup).
fn s4b_source(declare_activity: bool) -> String {
    let source = lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
    .replace(
        r#"can_arm = "close > zone_hi""#,
        &format!("can_arm = \"{S4B_CAN_ARM}\""),
    )
    .replace(
        r#"can_trigger = "close > zone_hi AND volume > 0""#,
        &format!("can_trigger = \"{S4B_CAN_TRIGGER}\""),
    )
    .replace(
        r#"invalidate = "close < zone_lo""#,
        &format!("invalidate = \"{S4B_INVALIDATE}\""),
    );
    assert!(source.contains(S4B_CAN_ARM) && source.contains(S4B_CAN_TRIGGER));
    if !declare_activity {
        return source;
    }
    source.replacen(
        "[[data_contract.optional]]",
        "[[data_contract.required]]\n\
         capability = \"SESSION.ACTIVITY\"\n\
         max_staleness_ms = 1350000\n\
         authority = \"REQUIRED\"\n\
         trigger = \"EVENT\"\n\n\
         [[data_contract.optional]]",
        1,
    )
}

static S4B: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| compile_ir(&s4b_source(true)));

fn flag(value: bool) -> Value {
    Value::Bool(value)
}

/// One S-4b guard input: every slot `HEALTHY`; `rvol_band = None` leaves the
/// band out, as the producer does while the RVOL is unknown.
fn s4b_input(
    level_respect: bool,
    rvol_band: Option<&str>,
    resistance_break: bool,
    tick_rvol: Value,
    turnover: (i64, i64),
    trigger_break: bool,
) -> EvalInput {
    let mut slots = vec![
        ("level_respect", healthy(flag(level_respect))),
        ("resistance_break", healthy(flag(resistance_break))),
        ("tick_rvol", healthy(tick_rvol)),
        ("session_turnover", healthy(num(turnover.0, 0))),
        ("turnover_floor", healthy(num(turnover.1, 0))),
        ("trigger_level_break_intraday", healthy(flag(trigger_break))),
    ];
    if let Some(band) = rvol_band {
        slots.push(("rvol_band", healthy(code(band))));
    }
    input_vec(slots)
}

fn input_vec(slots: Vec<(&str, InputSlot)>) -> EvalInput {
    EvalInput::new(slots).expect("input names are identifiers")
}

const FLOOR: (i64, i64) = (6_000_000_000, 5_000_000_000);

#[test]
fn s4b_guards_compile_against_a_package_declaring_m15_and_session_activity() {
    let ctx = EvalContext::from_ir(&S4B, &CAPABILITIES);
    assert_eq!(ctx.trigger_tf, Timeframe::M15);
    assert!(
        ctx.declared
            .contains(&CapabilityId("SESSION.ACTIVITY".to_owned()))
    );
    let programs = EntryPrograms::compile(&S4B.entry, &ctx).expect("the S-4b guards compile");

    let (m15, activity) = (
        CapabilityId("OHLCV.M15".to_owned()),
        CapabilityId("SESSION.ACTIVITY".to_owned()),
    );
    assert_eq!(programs.can_arm().inputs(), ["level_respect", "rvol_band"]);
    assert_eq!(
        programs.can_arm().bindings(),
        [m15.clone(), activity.clone()]
    );
    assert_eq!(
        programs.can_trigger().inputs(),
        [
            "resistance_break",
            "session_turnover",
            "tick_rvol",
            "turnover_floor"
        ]
    );
    assert_eq!(
        programs.can_trigger().bindings(),
        [m15.clone(), activity.clone(), activity.clone(), activity]
    );
    let invalidate = programs
        .invalidate()
        .expect("S-4b declares entry.invalidate");
    assert_eq!(invalidate.inputs(), ["trigger_level_break_intraday"]);
    assert_eq!(invalidate.bindings(), [m15]);
}

#[test]
fn s4b_guards_decide_on_typed_inputs() {
    let ctx = EvalContext::from_ir(&S4B, &CAPABILITIES);
    let programs = EntryPrograms::compile(&S4B.entry, &ctx).expect("the S-4b guards compile");
    let rvol = |raw: i64| num(raw, 2);
    for (label, env, outcome) in [
        (
            "confirmed breakout",
            s4b_input(true, Some("CONFIRMED"), true, rvol(250), FLOOR, false),
            EntryOutcome::Triggered,
        ),
        (
            "soft zone arms like confirmed",
            s4b_input(true, Some("SOFT_ZONE"), true, rvol(250), FLOOR, false),
            EntryOutcome::Triggered,
        ),
        (
            "tick RVOL exactly 2.0",
            s4b_input(true, Some("CONFIRMED"), true, rvol(200), FLOOR, false),
            EntryOutcome::Triggered,
        ),
        (
            "tick RVOL one hundredth short",
            s4b_input(true, Some("CONFIRMED"), true, rvol(199), FLOOR, false),
            EntryOutcome::Armed,
        ),
        (
            "session turnover exactly the floor",
            s4b_input(
                true,
                Some("CONFIRMED"),
                true,
                rvol(250),
                (5_000_000_000, 5_000_000_000),
                false,
            ),
            EntryOutcome::Triggered,
        ),
        (
            "session turnover one won short",
            s4b_input(
                true,
                Some("CONFIRMED"),
                true,
                rvol(250),
                (4_999_999_999, 5_000_000_000),
                false,
            ),
            EntryOutcome::Armed,
        ),
        (
            "weak band",
            s4b_input(true, Some("WEAK"), true, rvol(250), FLOOR, false),
            EntryOutcome::Inert,
        ),
        (
            "level not respected",
            s4b_input(false, Some("CONFIRMED"), true, rvol(250), FLOOR, false),
            EntryOutcome::Inert,
        ),
        (
            "unknown RVOL band: never armed",
            s4b_input(true, None, true, rvol(250), FLOOR, false),
            EntryOutcome::Undecidable,
        ),
        (
            "failed breakout",
            s4b_input(true, Some("CONFIRMED"), true, rvol(250), FLOOR, true),
            EntryOutcome::Invalidated,
        ),
    ] {
        let decision = evaluate_entry(&S4B.entry, &programs, &env).expect("typed inputs evaluate");
        assert_eq!(decision.outcome(), outcome, "{label}");
    }

    // The unknown band is the reason, not a false.
    let decision = evaluate_entry(
        &S4B.entry,
        &programs,
        &s4b_input(true, None, true, rvol(250), FLOOR, false),
    )
    .expect("evaluates");
    assert_eq!(
        decision.can_arm(),
        &undecidable([("rvol_band", QualityOrMissing::NotSupplied)])
    );
}

/// The static types the guards give the S-4b names: `BOOL` for the three
/// candidate-scoped names, `CODE` for `rvol_band`, `NUMBER` for the rest.
#[test]
fn s4b_names_are_typed_bool_code_and_number() {
    use ValueType::{Bool, Code, Number};
    let ctx = EvalContext::from_ir(&S4B, &CAPABILITIES);
    let programs = EntryPrograms::compile(&S4B.entry, &ctx).expect("the S-4b guards compile");
    let base = || {
        vec![
            ("level_respect", healthy(flag(true))),
            ("rvol_band", healthy(code("CONFIRMED"))),
            ("resistance_break", healthy(flag(true))),
            ("tick_rvol", healthy(num(250, 2))),
            ("session_turnover", healthy(num(FLOOR.0, 0))),
            ("turnover_floor", healthy(num(FLOOR.1, 0))),
            ("trigger_level_break_intraday", healthy(flag(false))),
        ]
    };
    let mistyped = |name: &str, value: Value| {
        let slots = base()
            .into_iter()
            .map(|(slot_name, slot)| {
                if slot_name == name {
                    (slot_name, healthy(value.clone()))
                } else {
                    (slot_name, slot)
                }
            })
            .collect();
        evaluate_entry(&S4B.entry, &programs, &input_vec(slots))
    };
    let refused =
        |guard: Guard, input: &str, expected: ValueType, actual: ValueType| EvalError::InGuard {
            guard,
            error: Box::new(EvalError::InputTypeMismatch {
                input: input.to_owned(),
                expected,
                actual,
            }),
        };
    assert_eq!(
        mistyped("level_respect", num(1, 0)),
        Err(refused(Guard::CanArm, "level_respect", Bool, Number))
    );
    assert_eq!(
        mistyped("rvol_band", flag(true)),
        Err(refused(Guard::CanArm, "rvol_band", Code, Bool))
    );
    assert_eq!(
        mistyped("resistance_break", code("TRUE")),
        Err(refused(Guard::CanTrigger, "resistance_break", Bool, Code))
    );
    for name in ["tick_rvol", "session_turnover", "turnover_floor"] {
        assert_eq!(
            mistyped(name, code("2.0")),
            Err(refused(Guard::CanTrigger, name, Number, Code)),
            "{name}"
        );
    }
    assert_eq!(
        mistyped("trigger_level_break_intraday", num(0, 0)),
        Err(refused(
            Guard::Invalidate,
            "trigger_level_break_intraday",
            Bool,
            Number
        ))
    );
}

#[test]
fn s4b_guards_are_refused_when_their_capability_is_undeclared() {
    // The declared-only S04 declares `OHLCV.M15` but no `SESSION.ACTIVITY`.
    let ctx = s04();
    assert_eq!(
        refusal(S4B_CAN_ARM, &ctx),
        undeclared("rvol_band", 19, not_declared("SESSION.ACTIVITY"))
    );
    assert_eq!(
        refusal(S4B_CAN_TRIGGER, &ctx),
        undeclared("tick_rvol", 21, not_declared("SESSION.ACTIVITY"))
    );
    // The candidate-scoped name alone needs only the trigger bars.
    assert_eq!(program(S4B_INVALIDATE, &ctx).inputs(), [S4B_INVALIDATE]);
    // ... of the entry's own trigger timeframe: on M30 it reads `OHLCV.M30`,
    // here taken out of the declarations to make the binding visible.
    let mut m30 = EvalContext {
        price_tf: None,
        trigger_tf: Timeframe::M30,
        ..EvalContext::from_ir(&S4B, &CAPABILITIES)
    };
    assert!(m30.declared.remove(&CapabilityId("OHLCV.M30".to_owned())));
    assert_eq!(
        refusal(S4B_INVALIDATE, &m30),
        undeclared(S4B_INVALIDATE, 0, not_declared("OHLCV.M30"))
    );

    // The whole pipeline refuses the package at stage 4, on the first
    // undeclared name in field order.
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build");
    assert_eq!(
        compile(&s4b_source(false), &ctx).expect_err("SESSION.ACTIVITY is undeclared"),
        CompileError::CapabilityMissingRequired {
            capability: "SESSION.ACTIVITY (entry.can_arm rvol_band)".to_owned(),
        }
    );
}
