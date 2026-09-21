//! Fill identity — re-exported, not redefined.
//!
//! The one definition lives in [`stock_position::fill`], beside the
//! [`FillId`](stock_position::FillId), [`OrderId`](stock_position::OrderId)
//! and [`Side`](stock_position::Side) a fill's facts are made of. Three
//! ledgers in this crate dedup fills — [`crate::order::OrderRecord`],
//! [`crate::attribution::FillAllocator`] and [`crate::lot::LotLedger`] — and
//! the position book dedups the same broker fills at the other end of the
//! pipeline. All four ask the identical question through this one type, so no
//! boundary can launder a contradiction another boundary would catch
//! (IN-0053, `GPT-AUTO-CHECK-0008` P1-2).
//!
//! Nothing is declared here. The module exists so that `crate::fill::…` keeps
//! naming the definition this crate uses.

pub use stock_position::fill::{
    FILL_FACT_FIELDS, FillFacts, FillFactsError, FillLedger, FillLedgerError, FillVerdict,
};
