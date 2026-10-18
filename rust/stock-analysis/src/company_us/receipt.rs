//! The `company-us --json` receipt: the batch receipt of [`crate::analysis_receipt`] (one format for
//! both markets, lead 2026-10-18) under the US schema.

pub use crate::analysis_receipt::Receipt;

/// The US receipt's schema (on its first line).
pub const SCHEMA: &str = "company_us_receipt.v2";
