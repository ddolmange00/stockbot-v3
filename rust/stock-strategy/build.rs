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
//! Field attributes keep that projection stable across the fields added after
//! artifacts were pinned by digest: an absent `Discovery.policy_ref`, an absent
//! `Entry.price_tf` / `Entry.confirm_tf` (STR-32 WP2a), and an absent `Entry.t4_hold` /
//! `Entry.t4_hold_zone_atr_ppm` (FLOW-1018 §1-9, the V6 round), and an absent `Entry.accel`
//! (FIX-1021 §2-3), and an absent `Entry.stock_grades` (2026-10-28), and an absent
//! `Entry.d3_filter_markets` (OVERHAUL-1103 O-18), and an absent `Invalidation.markets` /
//! `Invalidation.markets_setups` (OVERHAUL-1103 O-27), are omitted from
//! `strategy.spkg.json` rather than written as `null`, so a package that does
//! not use them projects exactly as it did before they existed (its protobuf
//! encoding needs no help: an absent optional field has no bytes).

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
        .field_attribute(
            ".stock.strategy.v1.Entry.price_tf",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Entry.confirm_tf",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Entry.t4_hold",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Entry.t4_hold_zone_atr_ppm",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Entry.accel",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Entry.stock_grades",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Entry.d3_filter_markets",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Invalidation.markets",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .field_attribute(
            ".stock.strategy.v1.Invalidation.markets_setups",
            "#[serde(skip_serializing_if = \"::core::option::Option::is_none\")]",
        )
        .compile_protos(&["proto/stock_strategy.v1.proto"], &["proto"])
}
