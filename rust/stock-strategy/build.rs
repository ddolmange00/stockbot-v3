//! Generates the `stock.strategy.v1` Protobuf types for [`stock_strategy::wire`].
//!
//! Two non-default settings, both required for byte-determinism of
//! `strategy.spkg.pb` and `strategy.spkg.json`:
//!
//! * `btree_map(["."])` — prost maps default to `HashMap`, whose iteration order
//!   varies per process, so the encoder would emit map entries in a different
//!   order on every run. `BTreeMap` fixes the order to the key order.
//! * `type_attribute(".", derive(Serialize))` — `strategy.spkg.json` is defined
//!   as the JSON projection of the *same* message, so it is serialized from the
//!   generated types rather than re-derived from the IR, which is what makes the
//!   two artifacts unable to drift apart.
//!
//! One field attribute keeps that projection stable across the one field added
//! after artifacts were pinned by digest: an absent `Discovery.policy_ref` is
//! omitted from `strategy.spkg.json` rather than written as `null`, so a package
//! that pins no discovery rule projects exactly as it did before the field
//! existed (its protobuf encoding needs no help: an absent message field has no
//! bytes).

use std::io::Result;

fn main() -> Result<()> {
    println!("cargo:rerun-if-changed=proto/stock_strategy.v1.proto");
    prost_build::Config::new()
        .btree_map(["."])
        .type_attribute(".", "#[derive(::serde::Serialize)]")
        .field_attribute(
            ".stock.strategy.v1.Discovery.policy_ref",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .compile_protos(&["proto/stock_strategy.v1.proto"], &["proto"])
}
