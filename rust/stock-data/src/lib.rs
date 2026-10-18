//! `stock-data` — STOCKBOT V3 **pure kernel** crate (S8 B, PLAN ladder 20 PURE KERNEL).
//!
//! Every function here is `input slice -> output value`: no provider call, no
//! filesystem, no clock, no strategy judgement, no capital sizing. The crate
//! carries the legacy Python math (`stockbot/shared/quant`, `stockbot/market_data`,
//! `stockbot/structure`, `stockbot/markets/{kr,us}`) into Rust **without changing
//! its meaning**; parity fixtures pin each port against the Python original.
//!
//! Contract carried over from `stock-domain`:
//!
//! * prices/quantities/money are integer ticks ([`stock_domain::numeric::Fixed`]);
//!   `f64` appears only in ratios and statistics;
//! * insufficient data is `Ok(None)` (warmup / MISSING), malformed input is
//!   `Err(KernelError)`; neither is ever `0`;
//! * session logic takes calendar facts as inputs — no hard-coded "09:00".
//!
//! Sources: `plan/impl/IMP-20-KERNEL.md`, `plan/S8.md` §B, `ARCHITECTURE.md` §3.

#![forbid(unsafe_code)]

pub mod adjust;
pub mod bar;
pub mod bars_ingest;
pub mod breadth;
pub mod calendar;
pub mod confirm;
pub mod cost;
pub mod edge;
pub mod error;
pub mod event_windows;
pub mod factor;
pub mod feature_registry;
pub mod indicators;
pub mod integrity;
pub mod intraday;
pub mod intraday_levels;
pub mod intraday_momentum;
pub mod kr_derive;
pub mod kr_status;
pub mod macro_window;
pub mod market_breadth;
pub mod official_value;
pub mod order_book;
pub mod order_price;
pub mod price_limit;
pub mod quality;
pub mod quant;
pub mod regime;
pub mod relative_strength;
pub mod resample;
pub mod rows_merge;
pub mod screen;
pub mod sector_rs;
pub mod structure;
pub mod tick;
pub mod volume_basis;
pub mod volume_delta;
