//! Contract items this crate implements (`STRATEGY.md` §3-5 schema-first three
//! layers, layer ② runtime).
//!
//! `stock-domain` owns the domain vocabulary and declares its own ids in
//! [`stock_domain::abi::contract_items`]; this crate owns the *compiler*
//! contracts. The two id sets are disjoint and `stock-py` publishes their union
//! (`rust/stock-py/src/lib.rs`), so a further crate declares its ids in its own
//! `abi` module instead of being appended to another crate's list — claiming
//! someone else's contract would make the declaration false.
//!
//! An id added here without the matching `IMPLEMENTED` entry in
//! `strategies/schema/semantic_abi.v1.json` fails
//! `tests/unit/test_stockcore_conformance.py` in both directions. That is the
//! point: schema and runtime may not drift apart silently.
//!
//! The registry ids belong here rather than to `stock-domain` even though that
//! crate owns their SQLite tables: the contract is *`VerifiedPackage`-only
//! activation*, and the type that makes it one lives in
//! [`crate::registry::store`]. Storage alone would let a caller promise it
//! verified the bytes.

use stock_domain::schema_status::{ContractItem, SchemaStatus};

/// Contract items this crate implements, all at [`SchemaStatus::Implemented`].
///
/// Ids are byte-identical to the corresponding `id` in
/// `strategies/schema/semantic_abi.v1.json`.
pub fn contract_items() -> Vec<ContractItem> {
    const IDS: [&str; 9] = [
        // `candidate_tags`: the tags a discovered candidate's screen decided
        // (`candidate_tags.v1`, `runtime.sqlite` generation 15) — measurement
        // input, read by no decision.
        "candidate.tags",
        // `runner_facts`: the sector cross-section the §3-3 grade reads, as
        // the grade book holds it for its basis session, with each
        // instrument's sector (`runner_sector_rs.v1`, `runtime.sqlite`
        // generation 17) — a display fact, read by no decision.
        "runner.sector_rs",
        // `runner_facts`: an instrument's latest `STRUCTURE.ZONES` fact as the
        // runner published it (`runner_structure_zone.v1`, generation 17) — a
        // display fact, read by no decision.
        "runner.structure_zone",
        // `runner_facts`: the X-1 floor the runner set for a session — KR one
        // per session, US one per instrument — with its basis and what it
        // read, or why not (`runner_session_floor.v1`, generation 17) — a
        // display fact, read by no decision.
        "runner.session_floor",
        // `capability_check` (stage 4) returns a verified manifest: every
        // declaration bound to the timeframe the registry resolved for it.
        "capability_manifest",
        // Immutable, content-addressed registration: `registry::store::register`.
        "package_record",
        // Immutable revisions behind one compare-and-swapped pointer:
        // `registry::store::{DeploymentSetDraft, activate, rollback_to}`.
        "deployment_set",
        // A strategy's deployed version handing its open candidates to a new
        // version: each closed `SUPERSEDED` by `lifecycle::CandidateRegistry`'s
        // own transition and linked to the new version's registered package
        // (`candidate_supersession`, `runtime.sqlite` generation 17) — the
        // operator path is `stock-host` `packages::supersede`.
        "candidate.supersession",
        // `expand_defaults` (stage 7) produces the fully expanded IR: no
        // `SAME_AS`, no inheritance, no hidden defaults, no unresolved refs.
        "strategy_ir",
    ];
    IDS.iter()
        .map(|id| ContractItem {
            id,
            status: SchemaStatus::Implemented,
        })
        .collect()
}
