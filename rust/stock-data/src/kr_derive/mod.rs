//! KR market-context derivations over the lake (STR-25 S6; the Rust ports of
//! `python/stockbot_io/derive/kr_highs_lows.py` and `kr_fear_greed.py`).
//!
//! The collection jobs keep the source calls and the calendar (the exchange calendar is a Python
//! source); the computation is here. `tests/golden_kr_derive.rs` replays
//! `tests/fixtures/kr_derive_parity.json`, which the Python originals produced.

pub mod fear_greed;
pub mod highs_lows;
