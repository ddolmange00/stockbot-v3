//! Contract lifecycle status (`STRATEGY.md` §3-5 schema-first 3-layer contract).
//!
//! Only `IMPLEMENTED` or later may exist as a runtime enum; everything still on
//! the drawing board lives in the JSON schema alone.

code_enum! {
    /// Lifecycle of one contract item.
    pub enum SchemaStatus {
        /// Written down, not agreed.
        Proposed => "PROPOSED",
        /// Agreed as a target, not built.
        LockedTarget => "LOCKED_TARGET",
        /// Built in code.
        Implemented => "IMPLEMENTED",
        /// Built and proven by a conformance report.
        Verified => "VERIFIED",
        /// Retired.
        Deprecated => "DEPRECATED",
    }
}

/// One row of the schema <-> runtime conformance table.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct ContractItem {
    /// Matches the `id` of the same item in `strategies/schema/semantic_abi.v1.json`.
    pub id: &'static str,
    /// Status as implemented by this crate.
    pub status: SchemaStatus,
}
