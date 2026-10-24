//! Golden: what may be activated, and what happens when it may not
//! (`plan/S8.md` §C "2차 슬라이스 ② 감사 게이트", GPT-AUTO-CHECK-0010, IMP-30 §5/§6).
//!
//! `stock-domain`'s `golden_registry_sqlite.rs` already defends the storage
//! layer: immutable rows, a compare-and-swap that moves the pointer with its set
//! or not at all, a rollback that re-selects instead of rewriting. This file
//! defends the layer above it — the *decision*:
//!
//! 1. **Only a verified package can be deployed.** The gate is the signature of
//!    `DeploymentSetDraft::insert`, not a rule someone has to remember. A
//!    `decode_spkg` result passes transport integrity while proving nothing
//!    about the source (`GPT-AUTO-CHECK-0008`), and it has no path into a draft.
//! 2. **Registration is content-addressed, idempotent and in custody.** A replay
//!    writes nothing; different content under the same identity is refused; and
//!    artifacts that are not the compilation's own are refused before the row
//!    exists (`GPT-PROPOSAL-8c-0001` §1 row 26).
//! 3. **Compatibility fails closed.** ABI pin, execution semantics, feature
//!    contract, policy pins, compiler/engine versions and registration itself
//!    each refuse with `NOT_READY` rather than being admitted and discovered
//!    later.
//! 4. **A retired strategy owns nothing.** `RETIRED` is refused while lots are
//!    still owned (IMP-30 §6 terminal condition).
//! 5. **Reading the active set re-verifies it, and checks *which* package it
//!    verified.** Stored bytes go back through `load_spkg` on every read, so an
//!    artifact that no longer proves its source is refused at boot, with the
//!    pointer left untouched; and the proof is compared back against the
//!    immutable row, so a row addressed `A` holding `B`'s honest artifact is
//!    refused too. A ledger that contradicts itself is `Corrupt`, and nothing
//!    repairs it silently.
//! 6. **Activation is an event, not a desired state.** Activating one draft
//!    twice moves the pointer once; the second attempt is `StaleRevision`.
//! 7. **A rollback is an activation.** The target revision's members are
//!    re-verified and re-gated against the runtime that would execute them now,
//!    before the pointer moves (`GPT-PROPOSAL-8c-0001` §1 rows 17–19).
//! 8. **The storage primitives have one production caller each.**
//!    `activate_cas`, `insert_package_record` and `append_research_event` have
//!    no opinion about verification or custody, so `store.rs` is the only place
//!    above `stock-domain` that reaches them, inside a lease-fenced write
//!    transaction; the repository-wide half of that boundary is
//!    `tests/unit/test_registry_call_boundary.py`.
//!
//! The declared-only fixtures are used for the same reason the other golden
//! files use them: the canonical packages read inputs whose producers do not
//! exist yet (S8 E), so they are deterministic compile-stage refusals.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use prost::Message;
use sha2::{Digest, Sha256};
use stock_data::feature_registry::{FeatureRegistry, builtin_registry};
use stock_domain::abi::ABI_VERSION;
use stock_domain::error::DomainError;
use stock_domain::sqlite::registry::{
    self, DeploymentDraftRow, DeploymentMemberRow, PackageRecordRow, RESEARCH_STATE_CODES,
    RUNTIME_STATE_CODES,
};
use stock_domain::sqlite::{self, WriterConnection, WriterId};
use stock_strategy::ir::{CompileContext, CompiledPackage, ResearchState, RuntimeState};
use stock_strategy::lower::Artifacts;
use stock_strategy::registry::policy::{self, PolicyRegistry};
use stock_strategy::registry::store::{
    self, ActiveSet, DeploymentSetDraft, OpenPositionCount, RegistryError, research_state_code,
    runtime_state_code, runtime_state_from_code,
};
use stock_strategy::{StrategyPackageWire, compile_and_lower, decode_spkg, load_spkg};

// ------------------------------------------------------------------ fixtures

/// Normalizes line endings, so a CRLF checkout cannot change an artifact.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

static S04: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
});
static ACC: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    ))
});

const AT_NS: i64 = 1_758_400_000_000_000_000;
const ACTOR: &str = "owner";

/// The version axes a context is built under; the registries are always the
/// builtin ones ([`CompileContext::builtin`]). A test moves a version by
/// editing a field.
struct Registries {
    compiler_version: String,
    engine_version: String,
}

impl Registries {
    fn new() -> Registries {
        Registries {
            compiler_version: "0.1.0".to_string(),
            engine_version: "0.1.0".to_string(),
        }
    }

    fn context(&self) -> CompileContext<'_> {
        CompileContext::builtin(&self.compiler_version, &self.engine_version, AT_NS)
            .expect("the builtin registries build")
    }
}

/// The builtin context under this file's versions and clock — the base a test
/// replaces one registry of to stand for a runtime whose registries moved.
fn builtin() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", AT_NS).expect("the builtin registries build")
}

fn compiled(source: &str) -> (CompiledPackage, Artifacts) {
    let registries = Registries::new();
    compile_and_lower(source, &registries.context())
        .unwrap_or_else(|error| panic!("fixture must compile and lower: {} {error}", error.code()))
}

// ------------------------------------------------------------------ scratch db

/// Session-scoped scratch database; removed on drop (including -wal/-shm).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-strategy-activation-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn open(&self) -> WriterConnection {
        sqlite::open_with_wal(
            self.path(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl applies")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

/// An `OpenPositionCount` whose answers are fixed by the test.
struct Owned(BTreeMap<String, u64>);

impl Owned {
    fn none() -> Owned {
        Owned(BTreeMap::new())
    }

    fn of(strategy_id: &str, count: u64) -> Owned {
        Owned(BTreeMap::from([(strategy_id.to_string(), count)]))
    }
}

impl OpenPositionCount for Owned {
    fn open_positions(&self, strategy_id: &str) -> Result<u64, DomainError> {
        Ok(self.0.get(strategy_id).copied().unwrap_or(0))
    }
}

fn register_fixture(db: &mut WriterConnection, source: &str) -> String {
    let (package, artifacts) = compiled(source);
    store::register(db, &package, &artifacts, AT_NS, ACTOR).expect("package registers")
}

fn verified(source: &str, ctx: &CompileContext<'_>) -> stock_strategy::VerifiedPackage {
    let (_, artifacts) = compiled(source);
    load_spkg(&artifacts.spkg_pb, ctx).expect("the fixture artifact verifies against its source")
}

fn count(db: &WriterConnection, table: &str) -> i64 {
    db.read(|conn| Ok(conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?))
        .expect("countable")
}

// ------------------------------------------------- ① verified-only activation

/// The gate is the type. `insert` accepts a `VerifiedPackage` and nothing else,
/// so the transport-only product of `decode_spkg` cannot reach an activation
/// even by a caller who believes it is enough.
///
/// Asserting the function's type — rather than only calling it — is what makes
/// a later widening of the parameter a failing test instead of a silent
/// weakening. The module's `compile_fail` doctest states the same fact from the
/// call site's side.
#[test]
fn only_a_verified_package_can_enter_a_draft() {
    fn the_gate_takes_a_verified_package<'a>(
        insert: fn(
            &mut DeploymentSetDraft<'a>,
            stock_strategy::VerifiedPackage,
            RuntimeState,
        ) -> Result<(), RegistryError>,
    ) {
        let _ = insert;
    }
    the_gate_takes_a_verified_package(DeploymentSetDraft::insert);

    // And the value `decode_spkg` returns is a different type entirely: it
    // carries no compilation, so there is nothing to hand the gate.
    let (_, artifacts) = compiled(&S04);
    let decoded: StrategyPackageWire = decode_spkg(&artifacts.spkg_pb).expect("artifact decodes");
    assert!(
        !decoded.canonical_source.is_empty(),
        "the decoded artifact is a real one; it is refused for what it fails to prove, \
         not for being malformed"
    );

    // The same bytes, verified, do produce the value the gate accepts.
    let registries = Registries::new();
    let ctx = registries.context();
    let verified = load_spkg(&artifacts.spkg_pb, &ctx).expect("the same bytes verify");
    assert_eq!(
        verified.wire, decoded,
        "verification does not change the artifact; it proves where it came from"
    );
}

// ---------------------------------------------------------- ② registration

/// Registering the same artifact twice writes one row and one `COMPILED` event.
/// A restart that replays its registration must not fail and must not rewrite
/// (`IMP-CODE-RULES` §7).
#[test]
fn registering_the_same_artifact_twice_writes_one_row() {
    let scratch = Scratch::new("register-idempotent");
    let mut db = scratch.open();
    let (package, artifacts) = compiled(&S04);

    let first = store::register(&mut db, &package, &artifacts, AT_NS, ACTOR).expect("registers");
    let again = store::register(
        &mut db,
        &package,
        &artifacts,
        AT_NS + 5_000,
        "another-operator",
    )
    .expect("a replayed registration is a no-op, not a conflict");

    assert_eq!(first, again, "the content address is the registration key");
    assert_eq!(
        first, package.package_hash,
        "package_id is the package hash"
    );
    assert_eq!(count(&db, "package_record"), 1);
    assert_eq!(count(&db, "package_research_event"), 1);

    let event = db
        .read(|conn| {
            registry::research_event(
                conn,
                &format!("{first}:{}", research_state_code(ResearchState::Compiled)),
            )
        })
        .expect("readable")
        .expect("the first registration recorded COMPILED");
    assert_eq!(event.actor, ACTOR, "provenance is the first writer's");
    assert_eq!(event.recorded_at_ns, AT_NS);
}

/// Two different packages under one `(strategy_id, version)` are refused: the
/// identity is not free to mean two things (IMP-30 §10).
#[test]
fn a_second_package_under_one_identity_is_refused() {
    let scratch = Scratch::new("register-duplicate");
    let mut db = scratch.open();
    let (package, artifacts) = compiled(&S04);
    let registered = store::register(&mut db, &package, &artifacts, AT_NS, ACTOR).expect("first");

    // Same identity, different bytes. A comment would not do: `package_hash` is
    // comment- and key-order-invariant by contract, so the second package has to
    // differ in *content* — here, every declared warmup window by one bar.
    let mutated = S04.replace("warmup_bars = 200", "warmup_bars = 201");
    assert_ne!(mutated, *S04, "the fixture must contain the edited field");
    let (other, other_artifacts) = compiled(&mutated);
    assert_ne!(
        other.package_hash, package.package_hash,
        "a content edit must move the content address"
    );
    assert_eq!(
        other.manifest.strategy_id, package.manifest.strategy_id,
        "the rewritten source still claims the same identity"
    );

    let refusal = store::register(&mut db, &other, &other_artifacts, AT_NS, ACTOR)
        .expect_err("one identity cannot hold two packages");
    match refusal {
        RegistryError::Domain(DomainError::DuplicatePackage { package_id }) => {
            assert_eq!(package_id, registered, "the refusal names the incumbent");
        }
        other => panic!("expected DuplicatePackage, got {other:?}"),
    }
    assert_eq!(count(&db, "package_record"), 1);
}

/// Registration takes custody: it does not store the artifacts it was handed
/// until it has proved they are this compilation's own.
///
/// The row's identity comes from the `CompiledPackage` and its bytes from the
/// `Artifacts`, and nothing in the signature ties the two together. A mismatched
/// pair would produce a `package_id` addressing someone else's artifact — a row
/// that every later verification, including `load_active`'s, would take at face
/// value (`GPT-PROPOSAL-8c-0001` §1 row 26).
#[test]
fn artifacts_belonging_to_another_package_are_refused() {
    let scratch = Scratch::new("register-custody");
    let mut db = scratch.open();
    let (s04, s04_artifacts) = compiled(&S04);
    let (_, acc_artifacts) = compiled(&ACC);
    assert_ne!(
        s04_artifacts.spkg_pb, acc_artifacts.spkg_pb,
        "the two fixtures must lower to different artifacts"
    );

    let refusal = store::register(&mut db, &s04, &acc_artifacts, AT_NS, ACTOR)
        .expect_err("a package and someone else's bytes are not one registration");
    match &refusal {
        RegistryError::Corrupt { reason } => {
            assert_eq!(reason, "artifacts do not correspond to compiled package");
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(
        count(&db, "package_record"),
        0,
        "a refused registration is not durable"
    );
    assert_eq!(count(&db, "package_research_event"), 0);

    // The honest pairing still registers, so the check refuses mismatches and
    // not registration itself.
    store::register(&mut db, &s04, &s04_artifacts, AT_NS, ACTOR)
        .expect("a package and its own artifacts register");
    assert_eq!(count(&db, "package_record"), 1);
}

// ------------------------------------------------------------ ③ activation

/// `CompileContext::builtin` is the three builtin registries, built once per
/// process, under the caller's versions and clock: the context `load_active`
/// needs in production. Every test in this file verifies through it.
#[test]
fn the_builtin_context_is_the_three_builtin_registries() {
    let first = CompileContext::builtin("0.1.0", "0.2.0", 7).expect("builds");
    assert_eq!(*first.policies, policy::builtin());
    assert_eq!(
        *first.capabilities,
        stock_strategy::registry::capability::builtin()
    );
    assert_eq!(*first.features, builtin_registry().expect("builds"));
    assert_eq!(
        (
            first.compiler_version,
            first.engine_version,
            first.created_at_ns
        ),
        ("0.1.0", "0.2.0", 7)
    );
    // Built once: a second context borrows the same registries.
    let second = builtin();
    assert!(std::ptr::eq(first.policies, second.policies));
    assert!(std::ptr::eq(first.capabilities, second.capabilities));
    assert!(std::ptr::eq(first.features, second.features));
}

/// A first activation writes revision 1, its members, and moves the pointer.
#[test]
fn a_first_activation_publishes_one_revision_and_its_members() {
    let scratch = Scratch::new("activate-first");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let s04 = register_fixture(&mut db, &S04);
    let acc = register_fixture(&mut db, &ACC);

    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("S04 is deployable");
    draft
        .insert(verified(&ACC, &ctx), RuntimeState::NoNew)
        .expect("ACC may be deployed as no-new");

    let revision = store::activate(&mut db, None, draft, AT_NS, ACTOR, "first deployment")
        .expect("activation succeeds");
    assert_eq!(revision, 1, "revisions start at 1");

    let active = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("something is active");
    assert_eq!(active.revision, 1);
    assert_eq!(active.members.len(), 2);

    let s04_member = &active.members["S04_SWING_BREAKOUT"];
    assert_eq!(s04_member.package_id, s04);
    assert_eq!(s04_member.runtime_state, RuntimeState::Active);
    assert_eq!(
        active.members["ACC_HIDDEN_GEM"].package_id, acc,
        "each strategy runs the package it was given"
    );
    assert_eq!(
        active.members["ACC_HIDDEN_GEM"].runtime_state,
        RuntimeState::NoNew
    );
}

/// The S04 fixture at another version: the same strategy, a different package.
static S04_NEXT: LazyLock<String> = LazyLock::new(|| {
    let next = S04.replacen("version = \"1.0.0\"", "version = \"1.1.0\"", 1);
    assert_ne!(next, *S04, "the fixture states its version");
    next
});

/// FIX-1025 C6(c): an older version is held `NO_NEW` beside the strategy's `ACTIVE` member —
/// in either insertion order — the load reads both back verified, a rollback re-selects the
/// pair, and every other pairing of two versions is refused as one package per strategy was
/// before (two `ACTIVE`, two `NO_NEW`, a `RETIRED` beside one, the same package twice).
#[test]
fn an_older_version_is_held_no_new_beside_the_active_one() {
    let scratch = Scratch::new("activate-held");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();
    let old = register_fixture(&mut db, &S04);
    let new = register_fixture(&mut db, &S04_NEXT);
    assert_ne!(old, new);

    for (first, second) in [
        (RuntimeState::Active, RuntimeState::Active),
        (RuntimeState::NoNew, RuntimeState::NoNew),
        (RuntimeState::Active, RuntimeState::Retired),
        (RuntimeState::Retired, RuntimeState::Active),
    ] {
        let mut draft = DeploymentSetDraft::new(ctx, &owned);
        draft
            .insert(verified(&S04, &ctx), first)
            .expect("the first version enters");
        match draft.insert(verified(&S04_NEXT, &ctx), second) {
            Err(RegistryError::NotReady { reason, .. }) => assert!(
                reason.contains("already deploys a package for this strategy"),
                "{first:?} + {second:?}: {reason}"
            ),
            other => panic!("{first:?} + {second:?} must be refused, got {other:?}"),
        }
    }
    let mut twice = DeploymentSetDraft::new(ctx, &owned);
    twice
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("enters");
    assert!(matches!(
        twice.insert(verified(&S04, &ctx), RuntimeState::NoNew),
        Err(RegistryError::NotReady { .. })
    ));

    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("the old version alone");
    let first = store::activate(&mut db, None, draft, AT_NS, ACTOR, "old").expect("activates");

    // The old version first, NO_NEW; the new one then takes the member's place.
    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::NoNew)
        .expect("old NO_NEW");
    draft
        .insert(verified(&S04_NEXT, &ctx), RuntimeState::Active)
        .expect("new ACTIVE beside it");
    let second = store::activate(&mut db, Some(first), draft, AT_NS, ACTOR, "handover")
        .expect("the pair activates");
    let active = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active");
    assert_eq!(active.revision, second);
    assert_eq!(active.members.len(), 1);
    let member = &active.members["S04_SWING_BREAKOUT"];
    assert_eq!(member.package_id, new);
    assert_eq!(member.runtime_state, RuntimeState::Active);
    assert_eq!(active.held.len(), 1);
    assert_eq!(active.held[&old].runtime_state, RuntimeState::NoNew);
    assert_eq!(active.held[&old].verified.compiled.package_hash, old);
    assert_eq!(active.loaded().count(), 2);
    assert_eq!(count(&db, "deployment_held"), 1);

    // The other insertion order makes the same revision rows.
    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04_NEXT, &ctx), RuntimeState::Active)
        .expect("new ACTIVE");
    draft
        .insert(verified(&S04, &ctx), RuntimeState::NoNew)
        .expect("old held");
    let third = store::activate(&mut db, Some(second), draft, AT_NS, ACTOR, "again")
        .expect("activates");
    let again = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active");
    assert_eq!(again.members["S04_SWING_BREAKOUT"].package_id, new);
    assert_eq!(again.held.keys().collect::<Vec<_>>(), [&old]);

    // A rollback to the old version alone drops the held row; one back to the pair restores it.
    let back = store::rollback_to(&mut db, Some(third), first, ctx, &owned, AT_NS, ACTOR)
        .expect("rolls back");
    let alone = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active");
    assert_eq!(alone.members["S04_SWING_BREAKOUT"].package_id, old);
    assert!(alone.held.is_empty());
    store::rollback_to(&mut db, Some(back), second, ctx, &owned, AT_NS, ACTOR)
        .expect("rolls forward to the pair");
    let pair = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active");
    assert_eq!(pair.members["S04_SWING_BREAKOUT"].package_id, new);
    assert_eq!(pair.held.keys().collect::<Vec<_>>(), [&old]);
}

/// The state vocabulary the draft writes is the one the DDL's `CHECK` accepts.
/// Two files naming the same three strings is exactly how they drift, so the
/// mapping is compared instead of restated.
#[test]
fn the_runtime_state_codes_match_the_storage_vocabulary() {
    let from_enum = [
        runtime_state_code(RuntimeState::Active),
        runtime_state_code(RuntimeState::NoNew),
        runtime_state_code(RuntimeState::Retired),
    ];
    assert_eq!(from_enum, RUNTIME_STATE_CODES);
    for code in RUNTIME_STATE_CODES {
        assert!(
            runtime_state_from_code(code).is_some(),
            "{code} must decode back into the enum"
        );
    }
    assert!(runtime_state_from_code("ACTIVE_").is_none());

    let research = [
        research_state_code(ResearchState::Compiled),
        research_state_code(ResearchState::Validated),
        research_state_code(ResearchState::ShadowActive),
        research_state_code(ResearchState::Promotable),
    ];
    assert_eq!(research, RESEARCH_STATE_CODES);
}

// -------------------------------------------------------- ④ stale expectation

/// An activation planned against a revision that has moved is refused whole, and
/// the set that was running keeps running.
#[test]
fn a_stale_expectation_leaves_the_previous_set_active() {
    let scratch = Scratch::new("activate-stale");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let s04 = register_fixture(&mut db, &S04);
    register_fixture(&mut db, &ACC);

    let mut first = DeploymentSetDraft::new(ctx, &owned);
    first
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("deployable");
    assert_eq!(
        store::activate(&mut db, None, first, AT_NS, ACTOR, "first").expect("activates"),
        1
    );

    // A planner that still believes nothing is deployed.
    let mut stale = DeploymentSetDraft::new(ctx, &owned);
    stale
        .insert(verified(&ACC, &ctx), RuntimeState::Active)
        .expect("deployable");
    let refusal = store::activate(&mut db, None, stale, AT_NS + 1, ACTOR, "stale plan")
        .expect_err("a stale expectation cannot activate");
    match refusal {
        RegistryError::Domain(DomainError::StaleRevision { expected, actual }) => {
            assert_eq!((expected, actual), (0, 1));
        }
        other => panic!("expected StaleRevision, got {other:?}"),
    }

    let active = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("something is still active");
    assert_eq!(active.revision, 1, "the pointer did not move");
    assert_eq!(
        active.members["S04_SWING_BREAKOUT"].package_id, s04,
        "the previous set is intact"
    );
    assert!(
        !active.members.contains_key("ACC_HIDDEN_GEM"),
        "no half of the refused set landed"
    );
    assert_eq!(
        count(&db, "deployment_set"),
        1,
        "a refused activation consumes no revision number"
    );
}

// ------------------------------------------------------------- ⑤ rollback

/// Rolling back re-selects an earlier revision's membership. The package rows
/// are read, never rewritten: the stored bytes are byte-identical before and
/// after, and no position pin is touched.
#[test]
fn a_rollback_reselects_the_earlier_members_without_rewriting_them() {
    let scratch = Scratch::new("rollback");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let s04 = register_fixture(&mut db, &S04);
    let acc = register_fixture(&mut db, &ACC);
    let bytes_before = db
        .read(|conn| registry::package_record(conn, &s04))
        .expect("readable")
        .expect("registered")
        .spkg_pb;

    let mut first = DeploymentSetDraft::new(ctx, &owned);
    first
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, None, first, AT_NS, ACTOR, "r1").expect("activates");

    let mut second = DeploymentSetDraft::new(ctx, &owned);
    second
        .insert(verified(&ACC, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, Some(1), second, AT_NS + 1, ACTOR, "r2").expect("activates");

    let revision =
        store::rollback_to(&mut db, Some(2), 1, ctx, &owned, AT_NS + 2, ACTOR).expect("rolls back");
    assert_eq!(
        revision, 3,
        "a rollback is a new revision pointing at old content, not a decrement"
    );

    let active = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active");
    assert_eq!(active.revision, 3);
    assert_eq!(active.members.len(), 1);
    assert_eq!(
        active.members["S04_SWING_BREAKOUT"].package_id, s04,
        "revision 3 deploys exactly what revision 1 deployed"
    );
    assert!(!active.members.contains_key("ACC_HIDDEN_GEM"));

    let bytes_after = db
        .read(|conn| registry::package_record(conn, &s04))
        .expect("readable")
        .expect("registered")
        .spkg_pb;
    assert_eq!(bytes_before, bytes_after, "no artifact was rewritten");
    assert!(
        db.read(|conn| registry::package_record(conn, &acc))
            .expect("readable")
            .is_some(),
        "the package that stopped being deployed is still registered"
    );
    assert_eq!(
        count(&db, "open_positions"),
        0,
        "nothing in this path writes a position pin"
    );
}

/// A rollback is an activation, so it re-runs the `RETIRED` gate against
/// *today's* open lots.
///
/// The old revision retired a strategy at a moment when it owned nothing. If it
/// owns lots now, re-selecting that revision would leave them managed by a
/// terminal member (IMP-30 §6), so the rollback is refused before the pointer
/// moves — not discovered after (`GPT-PROPOSAL-8c-0001` §1 row 17).
#[test]
fn a_rollback_to_a_revision_that_retires_an_owned_strategy_is_refused() {
    let scratch = Scratch::new("rollback-retired");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();

    register_fixture(&mut db, &S04);
    register_fixture(&mut db, &ACC);

    // Revision 1 retires S04 — at the time, nothing owned it.
    let nothing_owned = Owned::none();
    let mut first = DeploymentSetDraft::new(ctx, &nothing_owned);
    first
        .insert(verified(&S04, &ctx), RuntimeState::Retired)
        .expect("retirement is allowed at zero owners");
    store::activate(&mut db, None, first, AT_NS, ACTOR, "retire S04").expect("activates");

    // Revision 2 brings S04 back, and lots are opened under it.
    let mut second = DeploymentSetDraft::new(ctx, &nothing_owned);
    second
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, Some(1), second, AT_NS + 1, ACTOR, "un-retire S04")
        .expect("activates");

    let now_owned = Owned::of("S04_SWING_BREAKOUT", 2);
    let refusal = store::rollback_to(&mut db, Some(2), 1, ctx, &now_owned, AT_NS + 2, ACTOR)
        .expect_err("revision 1 would retire a strategy that now owns lots");
    match refusal {
        RegistryError::RetireWithOpenPositions { strategy_id, count } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert_eq!(count, 2);
        }
        other => panic!("expected RetireWithOpenPositions, got {other:?}"),
    }

    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(2),
        "the pointer did not move"
    );
    assert_eq!(
        count(&db, "deployment_set"),
        2,
        "a refused rollback consumes no revision number"
    );
}

/// A rollback re-verifies the stored bytes under the context that would execute
/// them, before the pointer moves.
///
/// The old revision's artifact is tampered with in place of the honest one, so
/// re-selecting that revision would put a package into the active set that
/// cannot be shown to be its own source. `load_active` would catch it on the
/// next read, but only after the pointer had already been moved to it
/// (`GPT-PROPOSAL-8c-0001` §1 row 18).
#[test]
fn a_rollback_to_a_revision_whose_bytes_no_longer_verify_is_refused() {
    let scratch = Scratch::new("rollback-unverifiable");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    // A forged S04: transport-valid, source-unbound. Registered through the
    // storage API, because `store::register` now proves custody and refuses it.
    let (package, artifacts) = compiled(&S04);
    let forged_id = format!("{}-forged", package.manifest.package_id);
    let forged_bytes = forge(&artifacts.spkg_pb);
    db.write_transaction(|tx| {
        registry::insert_package_record(
            tx,
            &PackageRecordRow {
                package_id: forged_id.clone(),
                strategy_id: package.manifest.strategy_id.clone(),
                version: package.manifest.version.clone(),
                package_hash: forged_id.clone(),
                fingerprint: package.fingerprint.clone(),
                ir_hash: decode_spkg(&forged_bytes).expect("decodes").ir_hash,
                manifest_json: artifacts.manifest_json.clone(),
                spkg_pb: forged_bytes,
                created_at_ns: AT_NS,
            },
        )
    })
    .expect("the storage layer stores what it is given");
    register_fixture(&mut db, &ACC);

    // Revision 1 deploys the forged row. Only the storage primitive can do
    // this — the typed gate has no `VerifiedPackage` to be given — which is why
    // the raw call lives in a test and `test_registry_call_boundary.py` keeps it
    // out of production code.
    db.write_transaction(|tx| {
        registry::activate_cas(
            tx,
            0,
            &DeploymentDraftRow {
                created_at_ns: AT_NS,
                actor: ACTOR.to_string(),
                reason: "storage-level activation, bypassing the type gate".to_string(),
                config_hash: None,
                release_bundle_id: None,
                members: vec![DeploymentMemberRow {
                    strategy_id: package.manifest.strategy_id.clone(),
                    package_id: forged_id,
                    runtime_state: runtime_state_code(RuntimeState::Active).to_string(),
                }],
                held: Vec::new(),
            },
        )
    })
    .expect("the storage layer has no opinion about verification");

    // Revision 2 is an honest deployment, so the rollback target is the forged
    // revision 1 and nothing else.
    let mut second = DeploymentSetDraft::new(ctx, &owned);
    second
        .insert(verified(&ACC, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, Some(1), second, AT_NS + 1, ACTOR, "honest set").expect("activates");

    let refusal = store::rollback_to(&mut db, Some(2), 1, ctx, &owned, AT_NS + 2, ACTOR)
        .expect_err("a revision whose bytes no longer verify cannot be re-selected");
    match &refusal {
        RegistryError::NotReady {
            strategy_id,
            reason,
        } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert!(
                reason.contains("no longer verifies"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected NotReady, got {other:?}"),
    }
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(2),
        "the pointer did not move"
    );
    assert_eq!(count(&db, "deployment_set"), 2);
}

/// A rollback is judged against the registry the runtime holds *now*.
///
/// Publishing a newer version of a policy the package pinned moves what the
/// embedded source compiles to, so the stored artifact stops being that
/// source's projection. Blindly restoring the earlier pointer would run a
/// package against a policy body it was never frozen with
/// (`GPT-PROPOSAL-8c-0001` §1 row 19).
#[test]
fn a_rollback_under_a_moved_policy_registry_is_refused() {
    let scratch = Scratch::new("rollback-policy-moved");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    register_fixture(&mut db, &S04);
    register_fixture(&mut db, &ACC);

    let mut first = DeploymentSetDraft::new(ctx, &owned);
    first
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, None, first, AT_NS, ACTOR, "r1").expect("activates");

    let mut second = DeploymentSetDraft::new(ctx, &owned);
    second
        .insert(verified(&ACC, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, Some(1), second, AT_NS + 1, ACTOR, "r2").expect("activates");

    // The runtime's policy registry gains a newer version of a policy S04
    // pinned. Nothing was removed; resolution simply no longer lands on the
    // version the artifact was frozen against.
    let mut policies = policy::builtin();
    let pinned = pinned_policy(&S04, &ctx);
    let mut republished = policies
        .get(&pinned, policy::BUILTIN_VERSION)
        .expect("the pinned version is in the builtin registry")
        .clone();
    republished.reference.version = "2.0.0".to_string();
    policies.register(republished).expect("registers");

    let moved = CompileContext {
        policies: &policies,
        ..builtin()
    };

    let refusal = store::rollback_to(&mut db, Some(2), 1, moved, &owned, AT_NS + 2, ACTOR)
        .expect_err("the target revision is not deployable under this registry");
    assert!(
        matches!(refusal, RegistryError::NotReady { .. }),
        "expected NotReady, got {refusal:?}"
    );
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(2),
        "the pointer did not move"
    );
    assert_eq!(count(&db, "deployment_set"), 2);

    // Under the unchanged registry the same rollback is still allowed, so the
    // refusal above is the registry move and not the rollback path itself.
    assert_eq!(
        store::rollback_to(&mut db, Some(2), 1, ctx, &owned, AT_NS + 3, ACTOR)
            .expect("the original context still verifies revision 1"),
        3
    );
}

/// The `policy:<id>` a fixture pins, read from its own frozen dependency set
/// rather than restated here.
fn pinned_policy(source: &str, ctx: &CompileContext<'_>) -> String {
    verified(source, ctx)
        .compiled
        .frozen
        .dependency_versions
        .keys()
        .find_map(|key| key.strip_prefix("policy:").map(str::to_owned))
        .expect("the fixture pins at least one policy")
}

// ------------------------------------------------ ⑥ compatibility fail-closed

/// A package frozen against another compiler version is not ready here.
#[test]
fn a_package_from_another_compiler_is_not_ready() {
    let mut registries = Registries::new();
    let artifact = {
        let ctx = registries.context();
        verified(&S04, &ctx)
    };
    registries.compiler_version = "0.2.0".to_string();
    let ctx = registries.context();
    let owned = Owned::none();
    let mut draft = DeploymentSetDraft::new(ctx, &owned);

    assert_not_ready(
        draft.insert(artifact, RuntimeState::Active),
        "dependency_versions[compiler]",
    );
}

/// The same for the engine the package targets.
#[test]
fn a_package_targeting_another_engine_is_not_ready() {
    let mut registries = Registries::new();
    let artifact = {
        let ctx = registries.context();
        verified(&S04, &ctx)
    };
    registries.engine_version = "0.2.0".to_string();
    let ctx = registries.context();
    let owned = Owned::none();
    let mut draft = DeploymentSetDraft::new(ctx, &owned);

    assert_not_ready(
        draft.insert(artifact, RuntimeState::Active),
        "dependency_versions[engine]",
    );
}

/// A runtime whose feature registry has moved does not run a package frozen
/// against the older contract (IN-0032: a producer change promotes the feature
/// version, and the package was type-checked against the old one).
#[test]
fn a_package_whose_feature_contract_moved_is_not_ready() {
    let registries = Registries::new();
    let artifact = {
        let ctx = registries.context();
        verified(&S04, &ctx)
    };

    // A registry missing one feature is a different contract revision.
    let full = builtin_registry().expect("builds");
    let dropped = full
        .iter()
        .next()
        .expect("the builtin registry declares features")
        .clone();
    let mut thinned = FeatureRegistry::new();
    for spec in full.iter() {
        if spec.id == dropped.id && spec.version == dropped.version {
            continue;
        }
        thinned.register(spec.clone()).expect("re-registers");
    }
    assert_eq!(thinned.len(), full.len() - 1);

    let ctx = CompileContext {
        features: &thinned,
        ..builtin()
    };
    let owned = Owned::none();
    let mut draft = DeploymentSetDraft::new(ctx, &owned);

    assert_not_ready(
        draft.insert(artifact, RuntimeState::Active),
        "dependency_versions[feature_contract]",
    );
}

/// A policy pinned at a version this runtime's registry does not hold is not
/// ready: resolving it anyway would run a different policy body under the name
/// the package froze.
#[test]
fn a_policy_pin_this_runtime_does_not_hold_is_not_ready() {
    let registries = Registries::new();
    let artifact = {
        let ctx = registries.context();
        verified(&S04, &ctx)
    };
    let pinned_policy = artifact
        .compiled
        .frozen
        .dependency_versions
        .keys()
        .find_map(|key| key.strip_prefix("policy:").map(str::to_owned))
        .expect("the fixture pins at least one policy");

    // Same ids, one of them republished at a version the package was not frozen
    // against. Everything else about the context is unchanged, so the refusal
    // can only come from the pin.
    let mut policies = PolicyRegistry::default();
    for spec in policy::builtin().specs.values() {
        let mut spec = spec.clone();
        if spec.reference.id == pinned_policy {
            spec.reference.version = "9.9.9".to_string();
        }
        policies.register(spec).expect("registers");
    }
    let ctx = CompileContext {
        policies: &policies,
        ..builtin()
    };
    let owned = Owned::none();
    let mut draft = DeploymentSetDraft::new(ctx, &owned);

    assert_not_ready(
        draft.insert(artifact, RuntimeState::Active),
        &format!("policy '{pinned_policy}'"),
    );
}

/// A package that was never registered cannot be activated, and the refusal
/// names the strategy rather than surfacing as a foreign-key abort.
#[test]
fn an_unregistered_package_is_not_ready() {
    let scratch = Scratch::new("activate-unregistered");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("the artifact itself is fine");

    let refusal = store::activate(&mut db, None, draft, AT_NS, ACTOR, "never registered")
        .expect_err("an unregistered package cannot be deployed");
    match &refusal {
        RegistryError::NotReady {
            strategy_id,
            reason,
        } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert!(
                reason.contains("has not been registered"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected NotReady, got {other:?}"),
    }
    assert_eq!(count(&db, "deployment_set"), 0);
    assert!(
        store::load_active(&db, &ctx).expect("readable").is_none(),
        "nothing was ever activated"
    );
}

/// The declared ABI window is read from the row the *registering* build wrote,
/// so an artifact whose stored manifest does not admit this runtime is refused
/// at activation even though it verifies against its source.
#[test]
fn a_stored_window_that_excludes_this_runtime_is_not_ready() {
    let scratch = Scratch::new("activate-abi-window");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    // Registered by a build whose ABI generation was not this one. The row is
    // written through the storage API directly, because `store::register`
    // necessarily writes this build's manifest.
    let (package, artifacts) = compiled(&S04);
    let narrowed = artifacts
        .manifest_json
        .replace(ABI_VERSION, "semantic_abi.v0");
    assert_ne!(
        narrowed, artifacts.manifest_json,
        "the window was rewritten"
    );
    let row = PackageRecordRow {
        package_id: package.manifest.package_id.clone(),
        strategy_id: package.manifest.strategy_id.clone(),
        version: package.manifest.version.clone(),
        package_hash: package.package_hash.clone(),
        fingerprint: package.fingerprint.clone(),
        ir_hash: decode_spkg(&artifacts.spkg_pb).expect("decodes").ir_hash,
        manifest_json: narrowed,
        spkg_pb: artifacts.spkg_pb.clone(),
        created_at_ns: AT_NS,
    };
    db.write_transaction(|tx| registry::insert_package_record(tx, &row))
        .expect("the storage layer stores what it is given");

    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("this build's own compilation is inside this build's window");

    assert_not_ready(
        store::activate(&mut db, None, draft, AT_NS, ACTOR, "old abi").map(|_| ()),
        "outside the declared window",
    );
    assert_eq!(count(&db, "deployment_set"), 0);
}

/// `runtime_compatibility.execution_semantics` is the order-handling contract
/// the strategy was authored against. `lower.rs` has written it since the
/// manifest existed and nothing read it, so a package targeting semantics this
/// runtime does not implement would have activated and then been executed under
/// rules it was never validated against (`GPT-AUTO-CHECK-8c-0001` P0-3).
///
/// Every other axis in the stored manifest is left exactly as this build wrote
/// it, so the refusal can only come from this one.
#[test]
fn a_stored_manifest_with_other_execution_semantics_is_not_ready() {
    let scratch = Scratch::new("activate-execution-semantics");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let (package, artifacts) = compiled(&S04);
    let before = format!(
        "\"execution_semantics\":\"{}\"",
        store::RUNTIME_EXECUTION_SEMANTICS
    );
    assert!(
        artifacts.manifest_json.contains(&before),
        "the manifest must declare the axis this test rewrites"
    );
    let retargeted = artifacts
        .manifest_json
        .replace(&before, "\"execution_semantics\":\"2.0.0\"");

    let row = PackageRecordRow {
        package_id: package.manifest.package_id.clone(),
        strategy_id: package.manifest.strategy_id.clone(),
        version: package.manifest.version.clone(),
        package_hash: package.package_hash.clone(),
        fingerprint: package.fingerprint.clone(),
        ir_hash: decode_spkg(&artifacts.spkg_pb).expect("decodes").ir_hash,
        manifest_json: retargeted,
        spkg_pb: artifacts.spkg_pb.clone(),
        created_at_ns: AT_NS,
    };
    db.write_transaction(|tx| registry::insert_package_record(tx, &row))
        .expect("the storage layer stores what it is given");

    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("this build's own compilation targets this build's semantics");

    assert_not_ready(
        store::activate(&mut db, None, draft, AT_NS, ACTOR, "other semantics").map(|_| ()),
        "execution_semantics",
    );
    assert_eq!(count(&db, "deployment_set"), 0);
    assert!(
        store::load_active(&db, &ctx).expect("readable").is_none(),
        "the pointer never moved"
    );
}

// -------------------------------------------------------------- ⑦ retirement

/// `RETIRED` is terminal, so it is refused while the strategy still owns lots
/// (IMP-30 §6). The count comes from the caller: this crate does not define what
/// an open position is.
#[test]
fn retiring_a_strategy_that_still_owns_positions_is_refused() {
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::of("S04_SWING_BREAKOUT", 3);
    let mut draft = DeploymentSetDraft::new(ctx, &owned);

    let refusal = draft
        .insert(verified(&S04, &ctx), RuntimeState::Retired)
        .expect_err("a strategy with open lots cannot retire");
    match refusal {
        RegistryError::RetireWithOpenPositions { strategy_id, count } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert_eq!(count, 3);
        }
        other => panic!("expected RetireWithOpenPositions, got {other:?}"),
    }

    // NO_NEW is the state that exists for exactly this situation: no new
    // entries, existing lots keep running on their pinned package.
    draft
        .insert(verified(&S04, &ctx), RuntimeState::NoNew)
        .expect("stopping new entries is always allowed");

    // Once nothing is owned, the same request is accepted.
    let empty = Owned::none();
    let mut later = DeploymentSetDraft::new(ctx, &empty);
    later
        .insert(verified(&S04, &ctx), RuntimeState::Retired)
        .expect("retirement is allowed at zero owners");
}

// ------------------------------------------------------- ⑧ read re-verifies

/// A forged artifact can be *stored*, and still has no path to an activation.
///
/// The forgery is `GPT-AUTO-CHECK-0008`'s: empty the capability list the runtime
/// must have, then reseal `ir_hash` over the new body with the artifact's own
/// documented construction. Transport integrity accepts it; only source
/// binding — recompiling the embedded source — refuses it. Because
/// `DeploymentSetDraft::insert` takes a `VerifiedPackage` and `load_spkg` is the
/// only way to obtain one, a byte string that cannot be verified cannot be named
/// by any deployment the typed API builds.
#[test]
fn a_forged_artifact_never_becomes_a_deployable_package() {
    let scratch = Scratch::new("load-forged");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();

    let (package, artifacts) = compiled(&S04);
    let forged_bytes = forge(&artifacts.spkg_pb);
    assert!(
        decode_spkg(&forged_bytes).is_ok(),
        "the resealed artifact must still pass transport integrity, or this test \
         would be proving the wrong refusal"
    );

    let error =
        load_spkg(&forged_bytes, &ctx).expect_err("the body is not its source's projection");
    assert_eq!(error.code(), "SOURCE_PROJECTION_MISMATCH");

    // Registration refuses the pair outright: the artifacts are not the ones
    // this compilation lowers to.
    let forged_artifacts = Artifacts {
        spkg_pb: forged_bytes,
        ..artifacts.clone()
    };
    match store::register(&mut db, &package, &forged_artifacts, AT_NS, ACTOR) {
        Err(RegistryError::Corrupt { reason }) => {
            assert_eq!(reason, "artifacts do not correspond to compiled package");
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(count(&db, "package_record"), 0);
    assert!(
        store::load_active(&db, &ctx).expect("readable").is_none(),
        "nothing was activated, and nothing repaired itself into existence"
    );
}

/// Reading the active set re-verifies the stored bytes against the context that
/// would execute them. A runtime whose registries have moved refuses to run what
/// it can no longer prove, and the pointer is left exactly where it is — a
/// deployment decision is not retracted by the inability to execute it.
///
/// Nothing is tampered with here: the set was activated honestly through the
/// typed gate, and only the reading runtime differs.
#[test]
fn a_moved_runtime_refuses_the_active_set_and_the_pointer_does_not_move() {
    let scratch = Scratch::new("load-moved-runtime");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    register_fixture(&mut db, &S04);
    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, None, draft, AT_NS, ACTOR, "honest deployment").expect("activates");
    store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active under the context that activated it");

    let mut moved_registries = Registries::new();
    moved_registries.compiler_version = "0.2.0".to_string();
    let moved = moved_registries.context();

    let refusal = store::load_active(&db, &moved)
        .expect_err("the stored bytes are not this compiler's projection");
    match &refusal {
        RegistryError::NotReady {
            strategy_id,
            reason,
        } => {
            assert_eq!(strategy_id, "S04_SWING_BREAKOUT");
            assert!(
                reason.contains("no longer verifies"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected NotReady, got {other:?}"),
    }
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(1),
        "refusing to run does not retract the deployment decision"
    );
}

/// The pointer naming a revision that was never activated is the ledger
/// contradicting itself. The runtime gets nothing to execute, and the pointer is
/// left where the corruption put it: repairing it silently would destroy the
/// evidence of how it got there (`GPT-PROPOSAL-8c-0001` §1 row 20).
#[test]
fn a_pointer_naming_a_missing_revision_is_corrupt_and_is_not_repaired() {
    let scratch = Scratch::new("load-dangling-pointer");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();

    // The foreign key exists precisely to make this unreachable; a hostile or
    // broken writer that disabled it is the case being defended against.
    db.read(|conn| Ok(conn.pragma_update(None, "foreign_keys", "OFF")?))
        .expect("pragma applies");
    db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO active_pointer (id, revision) VALUES (1, 99)",
            [],
        )?;
        Ok(())
    })
    .expect("the hostile write lands with the guard removed");

    match store::load_active(&db, &ctx) {
        Err(RegistryError::Corrupt { reason }) => assert!(
            reason.contains("99"),
            "the refusal must name the dangling revision: {reason}"
        ),
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(99),
        "a failed read repairs nothing"
    );
}

/// A `runtime_state` outside the enum is refused as corruption rather than
/// guessed at, and the rest of the set is not executed around it
/// (`GPT-PROPOSAL-8c-0001` §1 row 21).
#[test]
fn a_member_state_outside_the_vocabulary_is_corrupt() {
    let scratch = Scratch::new("load-bogus-state");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let s04 = register_fixture(&mut db, &S04);
    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, None, draft, AT_NS, ACTOR, "honest deployment").expect("activates");

    // The CHECK constraint exists precisely to make this unreachable; the case
    // being defended against is a writer that turned it off.
    db.read(|conn| Ok(conn.pragma_update(None, "ignore_check_constraints", "ON")?))
        .expect("pragma applies");
    db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO deployment_member (revision, strategy_id, package_id, runtime_state)
             VALUES (1, 'AAA_HOSTILE', ?1, 'SOMETIMES')",
            [&s04],
        )?;
        Ok(())
    })
    .expect("the hostile write lands with the guard removed");

    match store::load_active(&db, &ctx) {
        Err(RegistryError::Corrupt { reason }) => assert!(
            reason.contains("SOMETIMES"),
            "the refusal must name the state it will not guess at: {reason}"
        ),
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(1),
        "a failed read repairs nothing"
    );
}

/// A row whose identity is one package and whose artifact is another is refused
/// **before the pointer moves**, so the substitution never becomes an activated
/// revision.
///
/// This is the substitution `store::register` exists to prevent — it re-lowers
/// the compilation and refuses artifacts that are not its own — reached through
/// the raw storage primitive instead. Both halves are individually honest: the
/// row satisfies every constraint the schema states, and the artifact really is
/// the deterministic projection of the source it carries, so `load_spkg`
/// returns a `VerifiedPackage` for it. Only comparing the proof back against
/// the row catches it (`GPT-AUTO-CHECK-8c-0002`, S8 C residual).
///
/// The window checks alone do not: they read `manifest_json`, which is S04's
/// own and admits this runtime. Refusing only at the next `load_active` would
/// be a successful activation onto a set nothing can execute, which
/// `GPT-AUTO-CHECK-0003` P0-1 names as the IN-0014 P0-3 violation — a failed
/// activation must leave the previous set running, and here the previous set is
/// "nothing has ever been activated".
#[test]
fn a_substituted_artifact_is_refused_before_the_pointer_moves() {
    let scratch = Scratch::new("activate-substituted-artifact");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let package_id = substitute_artifact(&mut db);

    let mut draft = DeploymentSetDraft::new(ctx, &owned);
    draft
        .insert(verified(&S04, &ctx), RuntimeState::Active)
        .expect("this build's own compilation is deployable");

    match store::activate(&mut db, None, draft, AT_NS, ACTOR, "substituted") {
        Err(RegistryError::Corrupt { reason }) => {
            assert!(
                reason.contains("the artifact it stores proves"),
                "the refusal must name the field that disagreed and both values: {reason}"
            );
            assert!(
                reason.contains(&package_id),
                "the refusal must name the package it will not deploy: {reason}"
            );
        }
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(count(&db, "deployment_set"), 0, "no revision was consumed");
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        None,
        "the pointer never moved"
    );
}

/// The same row is refused on read and on rollback, because both re-verify a
/// stored revision's membership rather than trusting that it was checked once.
///
/// Activation can no longer put the substituted member into a revision, so a
/// writer that bypassed the gate entirely plants the `deployment_member` row
/// directly — the case a defence-in-depth read check exists for. The honest
/// member of the same revision is not executed around it: the whole set is
/// refused.
#[test]
fn a_planted_substituted_member_is_corrupt_on_read_and_on_rollback() {
    let scratch = Scratch::new("rollback-substituted-artifact");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let substituted = substitute_artifact(&mut db);
    register_fixture(&mut db, &ACC);
    let mut honest = DeploymentSetDraft::new(ctx, &owned);
    honest
        .insert(verified(&ACC, &ctx), RuntimeState::Active)
        .expect("deployable");
    store::activate(&mut db, None, honest, AT_NS, ACTOR, "honest").expect("activates");

    // The gate above `activate_cas` exists precisely to make this unreachable;
    // a writer that reached the storage layer directly is the case being
    // defended against. Both foreign keys are satisfied, so no pragma is off.
    db.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO deployment_member (revision, strategy_id, package_id, runtime_state)
             VALUES (1, 'S04_SWING_BREAKOUT', ?1, 'ACTIVE')",
            [&substituted],
        )?;
        Ok(())
    })
    .expect("the raw write lands");

    match store::load_active(&db, &ctx) {
        Err(RegistryError::Corrupt { reason }) => assert!(
            reason.contains("the artifact it stores proves"),
            "the refusal must name the field that disagreed: {reason}"
        ),
        other => panic!("expected Corrupt, got {other:?}"),
    }

    match store::rollback_to(&mut db, Some(1), 1, ctx, &owned, AT_NS + 1, ACTOR) {
        Err(RegistryError::Corrupt { reason }) => assert!(
            reason.contains("revision 1"),
            "the refusal must name the revision it will not re-select: {reason}"
        ),
        other => panic!("expected Corrupt, got {other:?}"),
    }
    assert_eq!(count(&db, "deployment_set"), 1, "no revision was consumed");
    assert_eq!(
        db.read(registry::active_revision).expect("readable"),
        Some(1),
        "a failed read or rollback repairs nothing and moves nothing"
    );
}

/// Stores S04's identity, digests and `manifest.json` beside ACC's artifact, and
/// returns the `package_id` the row claims.
///
/// Written through the storage primitive because `store::register` refuses it:
/// that refusal is the custody gate this row is built to bypass. No pragma is
/// disabled — `package_record` has no foreign key and the row satisfies its
/// `CHECK (package_hash = package_id)`, which is exactly why a raw insert is a
/// real hole and not a hypothetical one.
fn substitute_artifact(db: &mut WriterConnection) -> String {
    let (s04, s04_artifacts) = compiled(&S04);
    let (_, acc_artifacts) = compiled(&ACC);
    assert_ne!(
        s04_artifacts.spkg_pb, acc_artifacts.spkg_pb,
        "the two fixtures must be different artifacts"
    );

    let row = PackageRecordRow {
        package_id: s04.manifest.package_id.clone(),
        strategy_id: s04.manifest.strategy_id.clone(),
        version: s04.manifest.version.clone(),
        package_hash: s04.package_hash.clone(),
        fingerprint: s04.fingerprint.clone(),
        ir_hash: decode_spkg(&s04_artifacts.spkg_pb)
            .expect("decodes")
            .ir_hash,
        manifest_json: s04_artifacts.manifest_json.clone(),
        // The one substituted column.
        spkg_pb: acc_artifacts.spkg_pb.clone(),
        created_at_ns: AT_NS,
    };
    let package_id = row.package_id.clone();
    db.write_transaction(|tx| registry::insert_package_record(tx, &row))
        .expect("the storage layer stores what it is given");

    let registries = Registries::new();
    assert!(
        load_spkg(&row.spkg_pb, &registries.context()).is_ok(),
        "the substituted artifact must itself be honest, or the row would be \
         refused for a reason this test is not about"
    );
    package_id
}

// --------------------------------------------- ⑧-b the single storage caller

/// `activate_cas` writes rows and moves the pointer; it has no opinion about
/// verification, which is exactly why production code must not reach it except
/// through the gate above it. This crate's single call site is
/// `registry::store::swap`, inside a `write_transaction` so the writer lease
/// fences it (`GPT-PROPOSAL-8c-0001` implication 3).
///
/// This asserts the rule inside `store.rs`. The cross-crate half — that no other
/// production file in the repository calls it — is
/// `tests/unit/test_registry_call_boundary.py`, because a Rust test can only
/// `include_str!` its own crate's sources.
#[test]
fn the_storage_primitive_has_exactly_one_caller_in_this_crate() {
    let call_sites = call_lines(STORE_SOURCE, "activate_cas(");
    assert_eq!(
        call_sites.len(),
        1,
        "expected one activate_cas call site in store.rs, found {call_sites:?}"
    );
    assert!(
        call_sites[0].1.contains("write_transaction"),
        "the call must be inside a lease-fenced write transaction: {}",
        call_sites[0].1
    );
}

/// The same boundary for the two primitives that write the **package** rows.
///
/// `insert_package_record` stores an identity beside a byte string and has no
/// opinion about whether they are the same package; `append_research_event`
/// records what research believes about an id that may not be the one it
/// describes. `store::register` is what makes them honest — it re-lowers the
/// compilation and refuses artifacts that are not its own — so a second
/// production caller would be a custody hole even though every row it wrote
/// would satisfy the schema (`GPT-AUTO-CHECK-8c-0002`, S8 C residual).
///
/// Both calls sit in one `write_transaction`, so the record and its first
/// `COMPILED` event are fenced by the writer lease and become visible together.
/// The repository-wide half is `tests/unit/test_registry_call_boundary.py`.
#[test]
fn the_raw_package_writers_have_exactly_one_caller_in_this_crate() {
    let spans = write_transaction_spans(STORE_SOURCE);
    assert!(
        !spans.is_empty(),
        "no write_transaction call was found, so the containment check below proves nothing"
    );

    for primitive in ["insert_package_record(", "append_research_event("] {
        let call_sites = call_lines(STORE_SOURCE, primitive);
        assert_eq!(
            call_sites.len(),
            1,
            "expected one {primitive} call site in store.rs, found {call_sites:?}"
        );
        let (line_no, text) = call_sites[0];
        assert!(
            spans.iter().any(|span| span.contains(&line_no)),
            "the call must be inside a lease-fenced write transaction: {text}"
        );
    }
}

const STORE_SOURCE: &str = include_str!("../src/registry/store.rs");

/// `(0-based line number, text)` of every line calling `needle`.
fn call_lines<'a>(source: &'a str, needle: &str) -> Vec<(usize, &'a str)> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(needle))
        .collect()
}

/// The 0-based line range each `write_transaction(...)` call covers.
///
/// The extent is found by balancing the parentheses of the call itself, so a
/// call whose closure spans several lines contains those lines. Line-based
/// because the assertion it serves is line-based; a token-accurate parser would
/// be a second compiler for one containment question.
fn write_transaction_spans(source: &str) -> Vec<std::ops::RangeInclusive<usize>> {
    const CALL: &str = "write_transaction(";
    let lines: Vec<&str> = source.lines().collect();
    let mut spans = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let Some(at) = line.find(CALL) else {
            continue;
        };
        let mut depth: i32 = 0;
        for (offset, current) in lines[start..].iter().enumerate() {
            let scan = if offset == 0 {
                &current[at + CALL.len() - 1..]
            } else {
                *current
            };
            for character in scan.chars() {
                match character {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            if depth <= 0 {
                spans.push(start..=start + offset);
                break;
            }
        }
    }
    spans
}

// ------------------------------------------------------------ ⑨ restart

/// Reopening the database reads back the same active set. Nothing that matters
/// lived in the process that activated it.
#[test]
fn a_restart_reads_back_the_same_active_set() {
    let scratch = Scratch::new("restart");
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();

    let (before, s04) = {
        let mut db = scratch.open();
        let s04 = register_fixture(&mut db, &S04);
        register_fixture(&mut db, &ACC);
        let mut draft = DeploymentSetDraft::new(ctx, &owned);
        draft
            .insert(verified(&S04, &ctx), RuntimeState::Active)
            .expect("deployable");
        draft
            .insert(verified(&ACC, &ctx), RuntimeState::Retired)
            .expect("deployable");
        store::activate(&mut db, None, draft, AT_NS, ACTOR, "before restart").expect("activates");
        (
            store::load_active(&db, &ctx)
                .expect("readable")
                .expect("active"),
            s04,
        )
    };

    let db = scratch.open();
    let after = store::load_active(&db, &ctx)
        .expect("readable")
        .expect("active");
    assert_eq!(after.revision, before.revision);
    assert_eq!(summary(&after), summary(&before));
    assert_eq!(after.members["S04_SWING_BREAKOUT"].package_id, s04);
    assert_eq!(
        after.members["ACC_HIDDEN_GEM"].runtime_state,
        RuntimeState::Retired,
        "the runtime state survives a restart too"
    );
}

fn summary(set: &ActiveSet) -> Vec<(String, String, &'static str)> {
    set.members
        .iter()
        .map(|(strategy_id, member)| {
            (
                strategy_id.clone(),
                member.package_id.clone(),
                runtime_state_code(member.runtime_state),
            )
        })
        .collect()
}

// -------------------------------------------------- ⑩ activation is an event

/// The same deployment applied twice moves the pointer once. Activation is not
/// idempotent by design: the second call plans against a revision that is no
/// longer active, and saying so is how two operators deploying at once is
/// detected instead of silently ordered.
#[test]
fn the_same_deployment_applied_twice_activates_once() {
    let scratch = Scratch::new("activate-twice");
    let mut db = scratch.open();
    let registries = Registries::new();
    let ctx = registries.context();
    let owned = Owned::none();
    register_fixture(&mut db, &S04);

    let build = || {
        let mut draft = DeploymentSetDraft::new(ctx, &owned);
        draft
            .insert(verified(&S04, &ctx), RuntimeState::Active)
            .expect("deployable");
        draft
    };

    assert_eq!(
        store::activate(&mut db, None, build(), AT_NS, ACTOR, "deploy").expect("activates"),
        1
    );
    let refusal = store::activate(&mut db, None, build(), AT_NS + 1, ACTOR, "deploy")
        .expect_err("the second application is planned against a revision that has moved");
    match refusal {
        RegistryError::Domain(DomainError::StaleRevision { expected, actual }) => {
            assert_eq!((expected, actual), (0, 1));
        }
        other => panic!("expected StaleRevision, got {other:?}"),
    }
    assert_eq!(count(&db, "deployment_set"), 1);
    assert_eq!(count(&db, "deployment_member"), 1);
}

// --------------------------------------------------------------- helpers

#[track_caller]
fn assert_not_ready(result: Result<(), RegistryError>, expected_reason: &str) {
    match result {
        Err(RegistryError::NotReady { reason, .. }) => assert!(
            reason.contains(expected_reason),
            "expected a reason mentioning '{expected_reason}', got '{reason}'"
        ),
        Err(other) => panic!("expected NotReady({expected_reason}), got {other:?}"),
        Ok(()) => panic!("expected NotReady({expected_reason}), the package was admitted"),
    }
}

/// `GPT-AUTO-CHECK-0008`'s forgery, in one place because three tests pose it:
/// empty the capability list the runtime must have, then reseal `ir_hash` over
/// the new body. The result passes transport integrity and fails source binding.
fn forge(spkg_pb: &[u8]) -> Vec<u8> {
    let mut forged = decode_spkg(spkg_pb).expect("decodes");
    let contract = forged
        .data_contract
        .as_mut()
        .expect("the fixture declares a data contract");
    assert!(!contract.required.is_empty());
    contract.required.clear();
    forged.ir_hash = reseal(&forged);
    forged.encode_to_vec()
}

/// The `ir_hash` construction, restated exactly as `GPT-AUTO-CHECK-0008`
/// restated it and as `golden_lower.rs` does: sha256 over the domain label, then
/// `<len>:<prost encoding>` of the message with its three digest fields cleared.
///
/// Reimplementing it is the point — a forger reproduces the public construction
/// rather than calling the compiler's private sealing function.
/// [`the_reseal_restatement_matches_the_emitted_digest`] keeps it honest.
fn reseal(package: &StrategyPackageWire) -> String {
    let mut body = package.clone();
    body.ir_hash = String::new();
    body.fingerprint = String::new();
    body.package_hash = String::new();

    let encoded = body.encode_to_vec();
    let mut hasher = Sha256::new();
    hasher.update(b"strategy_ir_hash.v1\n");
    hasher.update(encoded.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(&encoded);
    hex::encode(hasher.finalize())
}

/// Without this, a refused forgery might only mean the digest was computed
/// wrongly rather than that the body was forged.
#[test]
fn the_reseal_restatement_matches_the_emitted_digest() {
    for source in [&*S04, &*ACC] {
        let package = decode_spkg(&compiled(source).1.spkg_pb).expect("decodes");
        assert_eq!(reseal(&package), package.ir_hash);
    }
}
