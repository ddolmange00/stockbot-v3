//! Deployment registry: the type gate that decides **what may be activated**.
//!
//! Storage is not re-implemented here. Every row is written through
//! [`stock_domain::sqlite::registry`], inside
//! [`WriterConnection::write_transaction`], so the compare-and-swap, the
//! immutability triggers and the writer-lease fencing are the ones
//! `stock-domain` already defines. What this module adds is the decision those
//! rows are not allowed to encode.
//!
//! # Why the gate lives in this crate and not in `stock-domain`
//!
//! [`VerifiedPackage`] is produced by [`load_spkg`](crate::load_spkg), which
//! recompiles the artifact's embedded `canonical_source` and compares the result
//! against the stored body. `stock-domain` depends on nothing from this crate
//! and cannot name that type, so an activation API placed there could only ask
//! callers to *promise* they verified the bytes. Here the promise is a type:
//! [`DeploymentSetDraft::insert`] accepts [`VerifiedPackage`] and nothing else,
//! so the output of [`decode_spkg`](crate::decode_spkg) —
//! [`StrategyPackageWire`](crate::StrategyPackageWire), which passes transport
//! integrity but proves nothing about the source (`GPT-AUTO-CHECK-0008`) — has
//! no path into a draft at all. It is a compile error, not a runtime rule.
//!
//! ```compile_fail
//! # use stock_strategy::ir::RuntimeState;
//! # use stock_strategy::registry::store::DeploymentSetDraft;
//! # use stock_strategy::StrategyPackageWire;
//! fn activate_a_merely_decoded_artifact(
//!     draft: &mut DeploymentSetDraft<'_>,
//!     decoded: StrategyPackageWire,
//! ) {
//!     // `insert` takes a `VerifiedPackage`; a decoded artifact is not one.
//!     let _ = draft.insert(decoded, RuntimeState::Active);
//! }
//! ```
//!
//! # The four refusals
//!
//! | refusal | where | what it stops |
//! |---|---|---|
//! | not source-bound | the type | a resealed forgery reaching activation |
//! | [`RegistryError::NotReady`] | [`DeploymentSetDraft::insert`] and [`activate`] | a package whose ABI window, execution semantics, feature contract or dependency pins do not match the runtime that would execute it (IN-0075) |
//! | [`RegistryError::RetireWithOpenPositions`] | [`DeploymentSetDraft::insert`] | `RETIRED` while lots are still owned by the strategy (IMP-30 §6: terminal only at zero owners) |
//! | [`RegistryError::Corrupt`] | [`register`], [`activate`], [`load_active`] and [`rollback_to`] | artifacts that are not the compilation's own, a registered row that does not hold the package it names, and a pointer, member or stored byte string that no longer agrees with itself |
//!
//! # A rollback is an activation
//!
//! [`rollback_to`] does not copy stored rows into a new revision. It re-reads
//! each member's artifact, puts it back through [`load_spkg`] under the context
//! that would execute it *now*, and re-enters it through
//! [`DeploymentSetDraft::insert`] — the same gate a fresh deployment passes. A
//! revision that was valid in the past is not evidence after the runtime ABI,
//! the feature or policy registries, or open-position ownership have moved
//! (`GPT-PROPOSAL-8c-0001` §1 rows 17–19). Discovering that after the pointer
//! has moved is too late, so the refusal happens before the swap and the
//! previously active set keeps running.
//!
//! # What this module never writes
//!
//! `open_positions` and its [`PositionPin`](stock_domain::package::PositionPin)
//! columns are **neither read for rewriting nor written** by any function here.
//! Swapping the active package for a strategy changes which package new entries
//! use; an open lot keeps the package it was entered under until an explicit
//! migration event exists (`STRATEGY.md` §3-5, GPT-0010 gate 5). That is also a
//! property of the database and not only of this module's restraint:
//! `open_positions_pin_is_immutable` in `migrations/runtime.sql` refuses an
//! `UPDATE` of any pin column outright.
//!
//! The one place open positions are *counted* is the `RETIRED` gate, and even
//! that is a caller-supplied [`OpenPositionCount`]: the table belongs to S8 D,
//! and inventing a query for it here would be a second definition of what an
//! open position is.
//!
//! # Two versions of one strategy
//!
//! A revision deploys one package per strategy as its *member* — the version new work uses —
//! and may *hold* older versions of the same strategy `NO_NEW` beside an `ACTIVE` member
//! (FIX-1025 C6(c), owner 2026-10-25): a version that still owns open lots or candidates when
//! the strategy is re-versioned keeps managing them on its own rules and discovers nothing,
//! while the new one takes the new entries. [`DeploymentSetDraft::insert`] admits a second
//! version of a strategy only as that pair; [`ActiveSet::held`] carries the held packages,
//! verified exactly as the members are.

use std::collections::BTreeMap;

use stock_domain::abi::ABI_VERSION;
use stock_domain::error::DomainError;
use stock_domain::sqlite::WriterConnection;
use stock_domain::sqlite::registry::{
    self, DeploymentDraftRow, DeploymentHeldRow, DeploymentMemberRow, PackageRecordRow,
    ResearchEventRow,
};
use thiserror::Error;

use crate::error::CompileError;
use crate::freeze::{
    DEP_COMPILER, DEP_ENGINE, DEP_FEATURE_CONTRACT, DEP_POLICY_PREFIX, DEP_STOCK_DOMAIN_ABI,
    feature_revision,
};
use crate::ir::{CompileContext, CompiledPackage, ResearchState, RuntimeState};
use crate::lower::{Artifacts, VerifiedPackage, load_spkg, lower};

/// Everything that can refuse a registration, an activation or a read-back.
///
/// `NotReady` and `RetireWithOpenPositions` are deliberately not
/// [`DomainError`] variants: they are decisions about strategy packages, and
/// `stock-domain` cannot see the types they are decided from.
#[derive(Debug, Error)]
pub enum RegistryError {
    /// The storage layer refused (stale revision, immutable row, duplicate
    /// identity, lost lease, ...).
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// A stored artifact did not compile, or did not reproduce its stored body,
    /// under the context it was checked against.
    #[error(transparent)]
    Compile(#[from] CompileError),

    /// The package is well-formed but must not execute here (IN-0075).
    ///
    /// Activation is refused as a whole; the previously active set keeps
    /// running. "Not ready" is never downgraded to "run it anyway".
    #[error("strategy {strategy_id} is not ready to activate: {reason}")]
    NotReady {
        /// Strategy whose member was refused.
        strategy_id: String,
        /// Which compatibility fact disagreed.
        reason: String,
    },

    /// `RETIRED` was requested while the strategy still owns open lots.
    #[error("strategy {strategy_id} cannot retire while it still owns {count} open position(s)")]
    RetireWithOpenPositions {
        /// Strategy that was asked to retire.
        strategy_id: String,
        /// How many lots are still owned by it.
        count: u64,
    },

    /// The ledger contradicts itself — a member naming a package that is not
    /// registered, or a `runtime_state` string outside the enum. Fail closed:
    /// the caller gets no active set rather than a partial one.
    #[error("strategy registry is inconsistent: {reason}")]
    Corrupt {
        /// What did not agree.
        reason: String,
    },
}

/// How many open lots a strategy still owns.
///
/// Implemented by `stock_host::packages::OpenLots` over
/// `runtime.sqlite.open_positions`: the rows whose `management_owner_strategy`
/// (the single owner a lot may have) is the strategy and whose `qty_raw` is not
/// zero — a closed lot keeps its row at zero shares. It is a parameter rather
/// than a query in this module so that "what counts as an open position" has
/// exactly one definition, beside the writer that owns the table.
///
/// There is no blanket implementation, and no default of zero: a caller that
/// cannot answer the question must not be able to retire a strategy by
/// omission.
pub trait OpenPositionCount {
    /// Lots still owned by `strategy_id`. An error propagates; it is never read
    /// as zero.
    fn open_positions(&self, strategy_id: &str) -> Result<u64, DomainError>;
}

/// `deployment_member.runtime_state` code for one [`RuntimeState`].
///
/// The vocabulary is `stock_domain::sqlite::registry::RUNTIME_STATE_CODES`; this
/// is the mapping from the enum that owns it, checked against that array by
/// `golden_registry_activation.rs` so the two cannot drift.
pub const fn runtime_state_code(state: RuntimeState) -> &'static str {
    match state {
        RuntimeState::Active => "ACTIVE",
        RuntimeState::NoNew => "NO_NEW",
        RuntimeState::Retired => "RETIRED",
    }
}

/// Inverse of [`runtime_state_code`]; `None` for a string the enum does not
/// have, which [`load_active`] reports as [`RegistryError::Corrupt`] rather than
/// guessing.
pub fn runtime_state_from_code(code: &str) -> Option<RuntimeState> {
    match code {
        "ACTIVE" => Some(RuntimeState::Active),
        "NO_NEW" => Some(RuntimeState::NoNew),
        "RETIRED" => Some(RuntimeState::Retired),
        _ => None,
    }
}

/// The `execution_requirements` generation this runtime implements.
///
/// `manifest.json`'s `runtime_compatibility.execution_semantics` is the
/// package's side of the same axis: `lower.rs` writes
/// `frozen.ir.execution_requirements.version` into it verbatim. That version
/// names the order-handling contract the strategy was authored and validated
/// against — which `order_types` exist, what a chase cap means, what a kill does
/// to resting orders — so a runtime implementing a different generation would
/// execute the package differently than anything that judged it.
///
/// One generation exists. Every package compiled so far declares `1.0.0` and no
/// second execution-semantics contract has been written, so this is an equality
/// and not a window; defining an ordering is for the slice that first has two
/// values to order (`GPT-AUTO-CHECK-8c-0001` P0-3, and the same reasoning
/// `RuntimeWindow::admits` applies to the ABI).
pub const RUNTIME_EXECUTION_SEMANTICS: &str = "1.0.0";

/// `package_research_event.state` code for one [`ResearchState`].
pub const fn research_state_code(state: ResearchState) -> &'static str {
    match state {
        ResearchState::Compiled => "COMPILED",
        ResearchState::Validated => "VALIDATED",
        ResearchState::ShadowActive => "SHADOW_ACTIVE",
        ResearchState::Promotable => "PROMOTABLE",
    }
}

/// Records a compiled package and its first research event.
///
/// The row is content-addressed (`package_id = package_hash`), and
/// `manifest_json` / `spkg_pb` are stored as [`lower`] produced them — bytes, not
/// a path, so the artifact cannot be swapped between registration and
/// activation (GPT-0010 gate 7, custody).
///
/// Idempotent by content (`IMP-CODE-RULES` §7): re-registering the identical
/// artifact returns the registered id and writes nothing, including no second
/// `COMPILED` event. `at_ns` and `actor` are provenance of the *first*
/// registration and are not compared, so a replay after a restart is a no-op
/// rather than a conflict. The same id carrying different content, or the same
/// `(strategy_id, version)` under a different id, is
/// [`DomainError::DuplicatePackage`] (IMP-30 §10).
///
/// `at_ns` is supplied by the caller because neither this crate nor
/// `stock-domain` reads a clock.
///
/// # Custody
///
/// `pkg` and `artifacts` arrive as two values, and the row built from them
/// takes its identity from the first and its bytes from the second. Nothing in
/// the signature makes them the same package, so this function proves it:
/// [`lower`] is pure and deterministic, so re-lowering `pkg` produces exactly
/// the bytes that may be stored under its content address. Artifacts that do
/// not reproduce are [`RegistryError::Corrupt`] and nothing is written —
/// a row whose `package_id` addresses someone else's bytes would be a dishonest
/// ledger entry that every later verification would trust
/// (`GPT-PROPOSAL-8c-0001` §1 row 26).
pub fn register(
    store: &mut WriterConnection,
    pkg: &CompiledPackage,
    artifacts: &Artifacts,
    at_ns: i64,
    actor: &str,
) -> Result<String, RegistryError> {
    let relowered = lower(pkg)?;
    if relowered.spkg_pb != artifacts.spkg_pb || relowered.manifest_json != artifacts.manifest_json
    {
        return Err(RegistryError::Corrupt {
            reason: "artifacts do not correspond to compiled package".to_owned(),
        });
    }

    // Decoding what we are about to store keeps a byte string that does not
    // even pass transport integrity out of the ledger; `ir_hash` is read from
    // the artifact rather than recomputed here, so the registry records the
    // digest the artifact carries.
    let decoded = crate::decode_spkg(&artifacts.spkg_pb)?;

    let row = PackageRecordRow {
        package_id: pkg.manifest.package_id.clone(),
        strategy_id: pkg.manifest.strategy_id.clone(),
        version: pkg.manifest.version.clone(),
        package_hash: pkg.package_hash.clone(),
        fingerprint: pkg.fingerprint.clone(),
        ir_hash: decoded.ir_hash.clone(),
        manifest_json: artifacts.manifest_json.clone(),
        spkg_pb: artifacts.spkg_pb.clone(),
        created_at_ns: at_ns,
    };
    let event = ResearchEventRow {
        event_id: format!(
            "{}:{}",
            row.package_id,
            research_state_code(ResearchState::Compiled)
        ),
        package_id: row.package_id.clone(),
        state: research_state_code(ResearchState::Compiled).to_owned(),
        recorded_at_ns: at_ns,
        actor: actor.to_owned(),
        evidence_ref: None,
    };

    let package_id = row.package_id.clone();
    store.write_transaction(|tx| {
        if let Some(existing) = registry::package_record(tx, &row.package_id)? {
            return if same_content(&existing, &row) {
                Ok(())
            } else {
                Err(DomainError::DuplicatePackage {
                    package_id: existing.package_id,
                })
            };
        }
        registry::insert_package_record(tx, &row)?;
        registry::append_research_event(tx, &event)
    })?;
    Ok(package_id)
}

/// Whether two package rows carry the same package, ignoring when it was first
/// registered. Registration time is provenance of the first write; a replay
/// carrying a later clock reading is still the same package.
fn same_content(left: &PackageRecordRow, right: &PackageRecordRow) -> bool {
    left.package_id == right.package_id
        && left.strategy_id == right.strategy_id
        && left.version == right.version
        && left.package_hash == right.package_hash
        && left.fingerprint == right.fingerprint
        && left.ir_hash == right.ir_hash
        && left.manifest_json == right.manifest_json
        && left.spkg_pb == right.spkg_pb
}

/// One proposed member of a deployment revision.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DraftMember {
    package_id: String,
    runtime_state: RuntimeState,
}

/// A deployment revision being assembled.
///
/// The revision number is not in here: [`activate`] computes it from the pointer
/// it observes inside the transaction, so a draft cannot carry a stale number
/// into the ledger.
///
/// The draft owns the [`CompileContext`] the members are judged against and the
/// [`OpenPositionCount`] the `RETIRED` gate asks, because both are properties of
/// *this* activation decision rather than of any one package.
pub struct DeploymentSetDraft<'a> {
    ctx: CompileContext<'a>,
    open_positions: &'a dyn OpenPositionCount,
    feature_revision: String,
    members: BTreeMap<String, DraftMember>,
    /// Older versions held `NO_NEW` beside their strategy's `ACTIVE` member, by `package_id`:
    /// the strategy each implements.
    held: BTreeMap<String, String>,
}

impl<'a> DeploymentSetDraft<'a> {
    /// Starts an empty draft judged against `ctx`.
    ///
    /// `ctx` is the runtime that would execute these packages — its policy
    /// registry, feature registry, compiler and engine versions. Every
    /// compatibility question below is "does the artifact agree with *this*",
    /// never "does the artifact agree with itself".
    pub fn new(ctx: CompileContext<'a>, open_positions: &'a dyn OpenPositionCount) -> Self {
        DeploymentSetDraft {
            ctx,
            open_positions,
            feature_revision: feature_revision(ctx.features),
            members: BTreeMap::new(),
            held: BTreeMap::new(),
        }
    }

    /// Adds one strategy's package to the draft.
    ///
    /// **Only a [`VerifiedPackage`] can be added.** That is the whole point of
    /// the signature: the value can be obtained from
    /// [`load_spkg`](crate::load_spkg) and from nowhere else, so an artifact
    /// that was merely decoded cannot reach an activation.
    ///
    /// Source-binding is therefore already proved when this runs. What is
    /// checked here is everything a verification against *some* context cannot
    /// answer — whether that context is the one that will execute the package
    /// (IN-0075):
    ///
    /// 1. the strategy is not already in this draft (one package per strategy
    ///    per revision, which the table's primary key also enforces) — except an older
    ///    version held `NO_NEW` beside the strategy's `ACTIVE` member (module doc, "Two
    ///    versions of one strategy"): a `NO_NEW` package of a strategy whose member is
    ///    `ACTIVE` is held, and an `ACTIVE` one of a strategy whose member is `NO_NEW` (and
    ///    holds none) becomes the member and holds the other; any other pairing, and the same
    ///    package twice, is refused;
    /// 2. `dependency_versions[compiler]` and `[engine]` equal `ctx`'s;
    /// 3. every `policy:<id>` pin exists at that exact version in
    ///    `ctx.policies` — a package frozen against a policy version this
    ///    runtime does not have would otherwise resolve to a different body;
    /// 4. the frozen feature-contract revision equals `ctx`'s;
    /// 5. the frozen `stock_domain_abi` pin equals the running
    ///    [`ABI_VERSION`], and the package's declared
    ///    `runtime_compatibility` window contains it;
    /// 6. the declared `runtime_compatibility.execution_semantics` equals
    ///    [`RUNTIME_EXECUTION_SEMANTICS`];
    /// 7. `RETIRED` is refused while the strategy still owns open lots.
    ///
    /// Any disagreement is [`RegistryError::NotReady`] and the draft is left
    /// unchanged, so a refused member cannot be half-added.
    ///
    /// # On the ABI window
    ///
    /// Exactly one semantic ABI exists today, so `min_runtime_abi` and
    /// `max_runtime_abi` are both [`ABI_VERSION`] (`lower.rs`) and check (5)
    /// cannot currently fail here. It is written anyway because the check had no
    /// owner: without it the second ABI version would be admitted silently. The
    /// non-tautological half of the same question — the window that the build
    /// which *registered* the package actually stored — is checked by
    /// [`activate`] against `package_record.manifest_json`.
    pub fn insert(
        &mut self,
        verified: VerifiedPackage,
        runtime_state: RuntimeState,
    ) -> Result<(), RegistryError> {
        let strategy_id = verified.compiled.manifest.strategy_id.clone();
        let refuse = |reason: String| RegistryError::NotReady {
            strategy_id: strategy_id.clone(),
            reason,
        };

        let package_id = verified.compiled.manifest.package_id.clone();
        let second = match self.members.get(&strategy_id) {
            None => None,
            Some(member)
                if member.package_id != package_id && !self.held.contains_key(&package_id) =>
            {
                let holds = self.held.values().any(|held| *held == strategy_id);
                match (member.runtime_state, runtime_state) {
                    (RuntimeState::Active, RuntimeState::NoNew) => Some(Second::Held),
                    (RuntimeState::NoNew, RuntimeState::Active) if !holds => Some(Second::Member),
                    _ => {
                        return Err(refuse(
                            "the draft already deploys a package for this strategy; a second \
                             version is held only NO_NEW beside an ACTIVE one"
                                .to_owned(),
                        ));
                    }
                }
            }
            Some(_) => {
                return Err(refuse(
                    "the draft already deploys a package for this strategy".to_owned(),
                ));
            }
        };

        let pins = &verified.compiled.frozen.dependency_versions;
        for (key, expected) in [
            (DEP_COMPILER, self.ctx.compiler_version),
            (DEP_ENGINE, self.ctx.engine_version),
            (DEP_FEATURE_CONTRACT, self.feature_revision.as_str()),
            (DEP_STOCK_DOMAIN_ABI, ABI_VERSION),
        ] {
            match pins.get(key) {
                Some(found) if found == expected => {}
                Some(found) => {
                    return Err(refuse(format!(
                        "dependency_versions[{key}] is '{found}', this runtime is '{expected}'"
                    )));
                }
                None => return Err(refuse(format!("dependency_versions[{key}] is absent"))),
            }
        }
        for (key, pinned) in pins {
            let Some(policy_id) = key.strip_prefix(DEP_POLICY_PREFIX) else {
                continue;
            };
            if self.ctx.policies.get(policy_id, pinned).is_none() {
                return Err(refuse(format!(
                    "policy '{policy_id}' version '{pinned}' is not in this runtime's registry"
                )));
            }
        }

        // The manifest is not carried inside `strategy.spkg.pb`, so the declared
        // window is re-derived from the verified compilation. That is sound
        // precisely because `load_spkg` proved the stored body *is* this
        // compilation's projection.
        let manifest = lower(&verified.compiled)?.manifest_json;
        let window = declared_window(&manifest).map_err(&refuse)?;
        window.admits(ABI_VERSION).map_err(&refuse)?;
        window.admits_execution_semantics().map_err(&refuse)?;
        if window.required_feature_contract != self.feature_revision {
            return Err(refuse(format!(
                "manifest requires feature contract '{}', this runtime is '{}'",
                window.required_feature_contract, self.feature_revision
            )));
        }

        if runtime_state == RuntimeState::Retired {
            let count = self.open_positions.open_positions(&strategy_id)?;
            if count != 0 {
                return Err(RegistryError::RetireWithOpenPositions { strategy_id, count });
            }
        }

        match second {
            Some(Second::Held) => {
                self.held.insert(package_id, strategy_id);
            }
            Some(Second::Member) => {
                let replaced = self.members.insert(
                    strategy_id.clone(),
                    DraftMember {
                        package_id,
                        runtime_state,
                    },
                );
                if let Some(old) = replaced {
                    self.held.insert(old.package_id, strategy_id);
                }
            }
            None => {
                self.members.insert(
                    strategy_id,
                    DraftMember {
                        package_id,
                        runtime_state,
                    },
                );
            }
        }
        Ok(())
    }

    /// Members in `strategy_id` order, as storage rows.
    fn rows(&self) -> Vec<DeploymentMemberRow> {
        self.members
            .iter()
            .map(|(strategy_id, member)| DeploymentMemberRow {
                strategy_id: strategy_id.clone(),
                package_id: member.package_id.clone(),
                runtime_state: runtime_state_code(member.runtime_state).to_owned(),
            })
            .collect()
    }

    /// Held packages in `(strategy_id, package_id)` order, as storage rows.
    fn held_rows(&self) -> Vec<DeploymentHeldRow> {
        let mut rows: Vec<DeploymentHeldRow> = self
            .held
            .iter()
            .map(|(package_id, strategy_id)| DeploymentHeldRow {
                strategy_id: strategy_id.clone(),
                package_id: package_id.clone(),
            })
            .collect();
        rows.sort_by(|a, b| {
            (a.strategy_id.as_str(), a.package_id.as_str())
                .cmp(&(b.strategy_id.as_str(), b.package_id.as_str()))
        });
        rows
    }
}

/// How [`DeploymentSetDraft::insert`] places a second version of a strategy already in the
/// draft.
enum Second {
    /// The new package is held `NO_NEW` beside the `ACTIVE` member.
    Held,
    /// The new `ACTIVE` package becomes the member; the `NO_NEW` one it replaces is held.
    Member,
}

/// Activates `draft` if — and only if — `expected_revision` is still active.
///
/// `None` means "nothing has ever been activated" and is the only value accepted
/// while the pointer has no row; the first revision is 1. The swap itself is
/// [`registry::activate_cas`]: the set, its members and the pointer become
/// visible together or not at all, and a stale expectation is
/// [`DomainError::StaleRevision`] with the previous set left running and no
/// revision number consumed.
///
/// Before the swap, every member is bound to the **registered** row and that
/// row is proved to hold the package it claims:
///
/// * a package that was never registered is [`RegistryError::NotReady`] rather
///   than a foreign-key abort, so the refusal names the strategy;
/// * the window stored in that row's `manifest.json` must contain the running
///   [`ABI_VERSION`], and its `required_feature_contract` must equal the draft
///   context's. Unlike the draft-time check, this reads what the *registering*
///   build wrote, so an artifact registered by an older ABI generation is
///   refused here;
/// * the row's stored `spkg_pb` goes through [`load_spkg`] and the proof is
///   compared back against the row by [`agrees_with_stored_artifact`]. The
///   draft was verified from *a* compilation; this is what the ledger will
///   actually hand the runtime. Without it a row whose identity and artifact
///   were substituted for each other would move the pointer and only be caught
///   at the next [`load_active`] — an activation that succeeded onto a set
///   nothing can execute (`GPT-AUTO-CHECK-0003` P0-1, IN-0014 P0-3: a failed
///   activation leaves the previous set running).
///
/// Activation is not idempotent: activating the same draft twice moves the
/// pointer once and then fails with [`DomainError::StaleRevision`], because the
/// second call plans against a revision that is no longer active. A deployment
/// decision is an event, not a desired state.
pub fn activate(
    store: &mut WriterConnection,
    expected_revision: Option<u64>,
    draft: DeploymentSetDraft<'_>,
    at_ns: i64,
    actor: &str,
    reason: &str,
) -> Result<u64, RegistryError> {
    let rows = draft.rows();
    let held = draft.held_rows();
    check_registered(store, &rows, &draft.ctx, &draft.feature_revision)?;
    check_registered(
        store,
        &held_as_members(&held),
        &draft.ctx,
        &draft.feature_revision,
    )?;
    swap(
        store,
        expected_revision.unwrap_or(0),
        rows,
        held,
        at_ns,
        actor,
        reason,
    )
}

/// Held rows as the `NO_NEW` members they are, for the checks and the read-back members and
/// held packages share.
fn held_as_members(held: &[DeploymentHeldRow]) -> Vec<DeploymentMemberRow> {
    held.iter()
        .map(|row| DeploymentMemberRow {
            strategy_id: row.strategy_id.clone(),
            package_id: row.package_id.clone(),
            runtime_state: runtime_state_code(RuntimeState::NoNew).to_owned(),
        })
        .collect()
}

/// Re-selects an earlier revision by **re-activating** its membership.
///
/// This is not a pointer restore. Each member of `target_revision` is read
/// back, re-verified with [`load_spkg`] against `ctx`, and re-entered through
/// [`DeploymentSetDraft::insert`], so a rollback passes exactly the gates a
/// fresh deployment passes — dependency and policy pins, the ABI window,
/// execution semantics, the feature contract, and `RETIRED` against
/// `open_positions`. Being valid when it was first activated proves nothing
/// after the runtime or the open lots have moved
/// (`GPT-PROPOSAL-8c-0001` §1 rows 17–19).
///
/// Every refusal happens **before** the compare-and-swap, so the pointer does
/// not move and the set that was running keeps running:
///
/// * a member no longer verifies under `ctx`, or a pin it froze is gone →
///   [`RegistryError::NotReady`];
/// * the target revision retires a strategy that still owns lots →
///   [`RegistryError::RetireWithOpenPositions`];
/// * the stored revision contradicts itself → [`RegistryError::Corrupt`];
/// * an unknown `target_revision` is [`DomainError::InvalidField`], never an
///   empty set — "this revision deployed nothing" and "there is no such
///   revision" are different answers.
///
/// Nothing is rewritten on the way: package rows are read (the table refuses an
/// edit) and no `PositionPin` is touched. The result is a new revision pointing
/// at old content rather than a decrement, so the ledger keeps saying what was
/// decided and when.
pub fn rollback_to<'a>(
    store: &mut WriterConnection,
    expected_revision: Option<u64>,
    target_revision: u64,
    ctx: CompileContext<'a>,
    open_positions: &'a dyn OpenPositionCount,
    at_ns: i64,
    actor: &str,
) -> Result<u64, RegistryError> {
    let rows = store.read(|conn| registry::members_of(conn, target_revision))?;
    let held = store.read(|conn| registry::held_of(conn, target_revision))?;
    let package_record =
        |package_id: &str| store.read(|conn| registry::package_record(conn, package_id));
    let restored = restore_members(&package_record, target_revision, rows, &ctx)?;
    let restored_held = restore_members(
        &package_record,
        target_revision,
        held_as_members(&held),
        &ctx,
    )?;

    let mut draft = DeploymentSetDraft::new(ctx, open_positions);
    for member in restored.into_iter().chain(restored_held) {
        draft.insert(member.verified, member.runtime_state)?;
    }

    activate(
        store,
        expected_revision,
        draft,
        at_ns,
        actor,
        &format!("rollback to revision {target_revision}"),
    )
}

/// The active set, with every member's stored bytes verified again.
///
/// `None` means nothing has ever been activated — distinct from an activated
/// revision that deploys no strategy.
///
/// Each member's `spkg_pb` goes back through [`load_spkg`] with `ctx`, so the
/// value a runtime receives is a [`VerifiedPackage`] on every boot and every hot
/// reload, not only at activation time. A stored artifact that no longer
/// reproduces its source under `ctx` — tampered bytes, or a runtime whose
/// registries have moved — is [`RegistryError::NotReady`]: the pointer is left
/// exactly where it is and the caller gets no set to execute. Refusing to run is
/// the safe half; silently running the rest of the set is not.
///
/// A production runtime builds `ctx` with [`CompileContext::builtin`], under
/// the compiler and engine versions its packages were activated with.
pub fn load_active(
    store: &WriterConnection,
    ctx: &CompileContext<'_>,
) -> Result<Option<ActiveSet>, RegistryError> {
    load_active_held_rows(
        || store.read(registry::active_revision),
        |revision| store.read(|conn| registry::members_of(conn, revision)),
        |revision| store.read(|conn| registry::held_of(conn, revision)),
        &|package_id| store.read(|conn| registry::package_record(conn, package_id)),
        ctx,
    )
}

/// [`load_active`] over rows read elsewhere — the same verification (every
/// member's bytes through [`load_spkg`], the row compared back against the
/// proof), the same refusals, for a reader that holds no writer connection:
/// the surface reads the active set through a read-only connection
/// (`registry::active_revision`, `registry::members_of`,
/// `registry::package_record` on it) to evaluate a package's scenario rule on
/// request, never to run it (`plan/UI.md` §17.1). That read is of the members — the versions
/// new work uses — so the set it returns holds no older version ([`ActiveSet::held`] empty);
/// [`load_active_held_rows`] reads both.
pub fn load_active_rows(
    active_revision: impl FnOnce() -> Result<Option<u64>, DomainError>,
    members_of: impl FnOnce(u64) -> Result<Vec<DeploymentMemberRow>, DomainError>,
    package_record: &dyn Fn(&str) -> Result<Option<PackageRecordRow>, DomainError>,
    ctx: &CompileContext<'_>,
) -> Result<Option<ActiveSet>, RegistryError> {
    load_active_held_rows(
        active_revision,
        members_of,
        |_| Ok(Vec::new()),
        package_record,
        ctx,
    )
}

/// [`load_active_rows`] with the revision's held packages too ([`ActiveSet::held`]), each
/// verified as a member is — what [`load_active`] returns to the runtime.
pub fn load_active_held_rows(
    active_revision: impl FnOnce() -> Result<Option<u64>, DomainError>,
    members_of: impl FnOnce(u64) -> Result<Vec<DeploymentMemberRow>, DomainError>,
    held_of: impl FnOnce(u64) -> Result<Vec<DeploymentHeldRow>, DomainError>,
    package_record: &dyn Fn(&str) -> Result<Option<PackageRecordRow>, DomainError>,
    ctx: &CompileContext<'_>,
) -> Result<Option<ActiveSet>, RegistryError> {
    let Some(revision) = active_revision()? else {
        return Ok(None);
    };

    // The pointer naming a revision that was never activated is the ledger
    // contradicting itself, not a caller asking for the wrong number, so it is
    // `Corrupt` here while `rollback_to` keeps reporting a bad argument as one.
    // Nothing repairs the pointer: a runtime that cannot say what it is running
    // must stop, and an automatic "fix" would erase the evidence of how it got
    // there (`GPT-PROPOSAL-8c-0001` §1 row 20).
    let rows = match members_of(revision) {
        Ok(rows) => rows,
        Err(DomainError::InvalidField { field, reason }) if field == "deployment_set.revision" => {
            return Err(RegistryError::Corrupt {
                reason: format!("the active pointer names revision {revision}, which {reason}"),
            });
        }
        Err(err) => return Err(err.into()),
    };

    let members: BTreeMap<String, ActiveMember> =
        restore_members(package_record, revision, rows, ctx)?
            .into_iter()
            .map(|member| {
                (
                    member.strategy_id,
                    ActiveMember {
                        package_id: member.package_id,
                        runtime_state: member.runtime_state,
                        verified: member.verified,
                    },
                )
            })
            .collect();
    let held_rows = held_of(revision)?;
    let mut held = BTreeMap::new();
    for member in restore_members(package_record, revision, held_as_members(&held_rows), ctx)? {
        // The ledger's own rule (`registry::activate_cas`): a held package sits beside a member
        // of its strategy, never as the member.
        match members.get(&member.strategy_id) {
            Some(owner) if owner.package_id != member.package_id => {}
            _ => {
                return Err(RegistryError::Corrupt {
                    reason: format!(
                        "revision {revision} holds package {} for {} beside no other member of \
                         that strategy",
                        member.package_id, member.strategy_id
                    ),
                });
            }
        }
        held.insert(
            member.package_id.clone(),
            ActiveMember {
                package_id: member.package_id,
                runtime_state: RuntimeState::NoNew,
                verified: member.verified,
            },
        );
    }
    Ok(Some(ActiveSet {
        revision,
        members,
        held,
    }))
}

/// One member of a stored revision, read back with its artifact re-verified.
struct RestoredMember {
    strategy_id: String,
    package_id: String,
    runtime_state: RuntimeState,
    verified: VerifiedPackage,
}

/// Reads a stored revision's membership back into verified packages.
///
/// Shared by [`load_active`] and [`rollback_to`] because both ask the same
/// question of stored rows — is this still a package this runtime can prove and
/// execute? — and two answers to it would be two definitions of a valid
/// revision.
///
/// The ledger disagreeing with itself is [`RegistryError::Corrupt`]: a member
/// naming an unregistered package, a `runtime_state` outside the enum, or a
/// package whose own `strategy_id` is not the one the member deploys it under.
/// Bytes that no longer reproduce their source under `ctx` are
/// [`RegistryError::NotReady`] — the ledger is honest, the runtime moved.
/// Either way the caller gets nothing rather than a partial set.
///
/// [`load_spkg`] proves the stored bytes are *some* honest package's projection;
/// it cannot know which package the row claims to hold. So the proof is then
/// compared back against the immutable row by
/// [`agrees_with_stored_artifact`] — identity and every content digest, and the
/// stored `manifest.json`'s own copy of them. Without that, a raw insert
/// carrying row identity A beside artifact B would read back as a deployable
/// member of A while executing B (`GPT-AUTO-CHECK-8c-0002`, S8 C residual).
fn restore_members(
    package_record: &dyn Fn(&str) -> Result<Option<PackageRecordRow>, DomainError>,
    revision: u64,
    rows: Vec<DeploymentMemberRow>,
    ctx: &CompileContext<'_>,
) -> Result<Vec<RestoredMember>, RegistryError> {
    let mut restored = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(record) = package_record(&row.package_id)? else {
            return Err(RegistryError::Corrupt {
                reason: format!(
                    "revision {revision} deploys package {} for {}, which is not registered",
                    row.package_id, row.strategy_id
                ),
            });
        };
        let Some(runtime_state) = runtime_state_from_code(&row.runtime_state) else {
            return Err(RegistryError::Corrupt {
                reason: format!(
                    "revision {revision} gives {} the runtime state '{}'",
                    row.strategy_id, row.runtime_state
                ),
            });
        };
        if record.strategy_id != row.strategy_id {
            return Err(RegistryError::Corrupt {
                reason: format!(
                    "revision {revision} deploys package {} as {}, but the package implements {}",
                    row.package_id, row.strategy_id, record.strategy_id
                ),
            });
        }
        let verified = load_spkg(&record.spkg_pb, ctx).map_err(|err| RegistryError::NotReady {
            strategy_id: row.strategy_id.clone(),
            reason: format!(
                "stored package {} no longer verifies against its source: {}",
                row.package_id,
                err.code()
            ),
        })?;
        agrees_with_stored_artifact(&record, &verified).map_err(|disagreement| {
            RegistryError::Corrupt {
                reason: format!(
                    "revision {revision} deploys package {} for {}: {disagreement}",
                    row.package_id, row.strategy_id
                ),
            }
        })?;
        restored.push(RestoredMember {
            strategy_id: row.strategy_id,
            package_id: row.package_id,
            runtime_state,
            verified,
        });
    }
    Ok(restored)
}

/// Refuses a `package_record` row whose identity or digests are not the ones the
/// artifact it stores actually proves.
///
/// `load_spkg` answers "are these bytes the projection of the source they
/// carry?". The row answers "which package is this?". Those are different
/// questions, and a raw insert — or any future writer that reaches
/// [`registry::insert_package_record`] without passing [`register`] — can make
/// them disagree: a row addressed `A` holding an artifact that honestly
/// compiles as `B` passes both a source-binding check and a foreign key. Every
/// field the row states about the package is therefore compared against the
/// verified compilation, and the stored `manifest.json` against the same, so no
/// half of the record can be substituted for another package's.
///
/// `created_at_ns` is deliberately not compared: it is provenance of the
/// registration, not a property of the artifact.
///
/// The disagreement is returned as a sentence rather than an error so that
/// [`activate`] and [`restore_members`] can each say *where* they found it
/// while sharing one definition of what agreement means. Two definitions would
/// be two answers to "is this row the package it says it is".
fn agrees_with_stored_artifact(
    record: &PackageRecordRow,
    verified: &VerifiedPackage,
) -> Result<(), String> {
    let manifest = &verified.compiled.manifest;
    let (stored_manifest_id, stored_manifest_ir_hash) = manifest_identity(&record.manifest_json)?;

    for (field, stored, proved) in [
        (
            "package_id",
            record.package_id.as_str(),
            manifest.package_id.as_str(),
        ),
        (
            "strategy_id",
            record.strategy_id.as_str(),
            manifest.strategy_id.as_str(),
        ),
        (
            "version",
            record.version.as_str(),
            manifest.version.as_str(),
        ),
        (
            "package_hash",
            record.package_hash.as_str(),
            verified.compiled.package_hash.as_str(),
        ),
        (
            "fingerprint",
            record.fingerprint.as_str(),
            verified.compiled.fingerprint.as_str(),
        ),
        (
            "ir_hash",
            record.ir_hash.as_str(),
            verified.wire.ir_hash.as_str(),
        ),
        (
            "manifest_json.package_id",
            stored_manifest_id.as_str(),
            manifest.package_id.as_str(),
        ),
        (
            "manifest_json.ir_hash",
            stored_manifest_ir_hash.as_str(),
            verified.wire.ir_hash.as_str(),
        ),
    ] {
        if stored != proved {
            return Err(format!(
                "the row states {field} '{stored}', but the artifact it stores proves '{proved}'"
            ));
        }
    }
    Ok(())
}

/// The identity a stored `manifest.json` claims: `(package_id, ir_hash)`.
///
/// Read as strings rather than through the manifest type, for the same reason
/// [`declared_window`] is: the document is stored verbatim and a rewritten or
/// truncated one must be refused, not repaired.
fn manifest_identity(manifest_json: &str) -> Result<(String, String), String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest_json)
        .map_err(|err| format!("stored manifest.json does not parse: {err}"))?;
    let field = |name: &str| -> Result<String, String> {
        manifest
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("stored manifest.json has no string {name}"))
    };
    Ok((field("package_id")?, field("ir_hash")?))
}

/// What the runtime is running: one immutable revision, re-verified.
#[derive(Clone, Debug, Default)]
pub struct ActiveSet {
    /// Revision the pointer names.
    pub revision: u64,
    /// Members by `strategy_id`: the version of each strategy new work uses.
    pub members: BTreeMap<String, ActiveMember>,
    /// Older versions held `NO_NEW` beside their strategy's member, by `package_id` (module
    /// doc, "Two versions of one strategy"): they manage the lots and candidates they still
    /// own and discover nothing.
    pub held: BTreeMap<String, ActiveMember>,
}

impl ActiveSet {
    /// Every package the set loads — the members, then the held versions: what manages a lot,
    /// whichever version it entered under.
    pub fn loaded(&self) -> impl Iterator<Item = &ActiveMember> {
        self.members.values().chain(self.held.values())
    }
}

/// One strategy's entry in an [`ActiveSet`].
#[derive(Clone, Debug)]
pub struct ActiveMember {
    /// Content address of the deployed package.
    pub package_id: String,
    /// Whether the strategy admits new entries (IMP-30 §6).
    pub runtime_state: RuntimeState,
    /// The stored artifact, verified against its embedded source again on this
    /// read.
    pub verified: VerifiedPackage,
}

/// Refuses any member whose package is not registered, whose registered
/// manifest does not admit this runtime, or whose registered row does not hold
/// the package it names.
///
/// The last of the three is what binds the *decision* to the *ledger*. The
/// draft proved a compilation; this proves that what the ledger will hand the
/// runtime under that `package_id` is the same package, by re-verifying the
/// stored bytes under `ctx` and comparing the result back against the immutable
/// row. It runs before the compare-and-swap, so a substituted or tampered row
/// leaves the pointer and the previously active set exactly where they were.
fn check_registered(
    store: &WriterConnection,
    rows: &[DeploymentMemberRow],
    ctx: &CompileContext<'_>,
    expected_feature_revision: &str,
) -> Result<(), RegistryError> {
    for row in rows {
        let refuse = |reason: String| RegistryError::NotReady {
            strategy_id: row.strategy_id.clone(),
            reason,
        };
        let Some(record) = store.read(|conn| registry::package_record(conn, &row.package_id))?
        else {
            return Err(refuse(format!(
                "package {} has not been registered",
                row.package_id
            )));
        };
        let window = declared_window(&record.manifest_json).map_err(&refuse)?;
        window.admits(ABI_VERSION).map_err(&refuse)?;
        window.admits_execution_semantics().map_err(&refuse)?;
        if window.required_feature_contract != expected_feature_revision {
            return Err(refuse(format!(
                "registered manifest requires feature contract '{}', this runtime is '{expected_feature_revision}'",
                window.required_feature_contract
            )));
        }

        let verified = load_spkg(&record.spkg_pb, ctx).map_err(|err| {
            refuse(format!(
                "registered package {} no longer verifies against its source: {}",
                row.package_id,
                err.code()
            ))
        })?;
        agrees_with_stored_artifact(&record, &verified).map_err(|disagreement| {
            RegistryError::Corrupt {
                reason: format!(
                    "package {} is being deployed for {}: {disagreement}",
                    row.package_id, row.strategy_id
                ),
            }
        })?;
    }
    Ok(())
}

/// Builds the draft row and performs the compare-and-swap.
fn swap(
    store: &mut WriterConnection,
    expected: u64,
    members: Vec<DeploymentMemberRow>,
    held: Vec<DeploymentHeldRow>,
    at_ns: i64,
    actor: &str,
    reason: &str,
) -> Result<u64, RegistryError> {
    let draft = DeploymentDraftRow {
        created_at_ns: at_ns,
        actor: actor.to_owned(),
        reason: reason.to_owned(),
        // Both stay absent until the release bundle exists (ladder 95); naming a
        // bundle that was never built would be a claim, not a record.
        config_hash: None,
        release_bundle_id: None,
        members,
        held,
    };
    let revision = store.write_transaction(|tx| registry::activate_cas(tx, expected, &draft))?;
    Ok(revision)
}

/// The IN-0075 compatibility matrix as `manifest.json` carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RuntimeWindow {
    min_runtime_abi: String,
    max_runtime_abi: String,
    required_feature_contract: String,
    execution_semantics: String,
}

impl RuntimeWindow {
    /// Whether `abi` is inside the declared window.
    ///
    /// With one ABI version in existence the window is a single point, so
    /// equality *is* the ordering question; when a second version appears, the
    /// comparison this returns is the decision site, and it fails closed until
    /// that ordering is defined rather than guessing at string order.
    fn admits(&self, abi: &str) -> Result<(), String> {
        if self.min_runtime_abi == abi && self.max_runtime_abi == abi {
            return Ok(());
        }
        Err(format!(
            "runtime ABI '{abi}' is outside the declared window [{}, {}]",
            self.min_runtime_abi, self.max_runtime_abi
        ))
    }

    /// Whether this runtime implements the execution semantics the package was
    /// authored against.
    ///
    /// `lower.rs` has emitted this axis since the manifest existed and nothing
    /// read it, so a package targeting execution semantics no runtime
    /// implements would have activated and then been executed under a contract
    /// it was never validated against (`GPT-AUTO-CHECK-8c-0001` P0-3).
    fn admits_execution_semantics(&self) -> Result<(), String> {
        if self.execution_semantics == RUNTIME_EXECUTION_SEMANTICS {
            return Ok(());
        }
        Err(format!(
            "manifest requires execution_semantics '{}', this runtime implements '{RUNTIME_EXECUTION_SEMANTICS}'",
            self.execution_semantics
        ))
    }
}

/// Reads the compatibility matrix out of a `manifest.json`.
///
/// A manifest that cannot be parsed, or that omits the matrix, is refused: an
/// absent compatibility claim is not an unconditional one.
fn declared_window(manifest_json: &str) -> Result<RuntimeWindow, String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest_json)
        .map_err(|err| format!("stored manifest.json does not parse: {err}"))?;
    let matrix = manifest
        .get("runtime_compatibility")
        .ok_or_else(|| "stored manifest.json has no runtime_compatibility".to_owned())?;

    let field = |name: &str| -> Result<String, String> {
        matrix
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("runtime_compatibility.{name} is absent or not a string"))
    };
    Ok(RuntimeWindow {
        min_runtime_abi: field("min_runtime_abi")?,
        max_runtime_abi: field("max_runtime_abi")?,
        required_feature_contract: field("required_feature_contract")?,
        execution_semantics: field("execution_semantics")?,
    })
}
