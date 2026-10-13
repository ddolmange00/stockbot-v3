//! Price-structure kernels: causal zigzag swings and the greedy level cluster
//! primitive.
//!
//! Both are pure over completed bars — no clock, no provider, no strategy
//! judgement (`plan/impl/IMP-20-KERNEL.md` §9). The Python originals are
//! `stockbot/structure/swings.py` and `stockbot/structure/cluster.py`.

//! On top of those two primitives sit the multi-timeframe confluence level map
//! ([`level_map`], from `stockbot/structure/level_map.py`) and the diagonal
//! trendline producer ([`trendline`], from `stockbot/structure/trendline.py`).
//! Both consume the swing detector and the cluster primitive rather than
//! re-deriving pivots or zones of their own.

//! [`breakout_geometry`] is the candidate-scoped breakout arithmetic the
//! Shadow runner evaluates against a candidate's frozen trigger
//! (`stockbot/entry/conditions.py`, `stockbot/scenario/invalidation.py`).

//! [`breakout`] ports the legacy daily breakout detectors the S04 discovery
//! rule runs (52-week momentum, rectangle; `stockbot/strategies/signals/specialists/`),
//! and [`key_levels`] assembles the level-map sources those setups stop on
//! (prior bars, weekly swings, moving averages, trendlines, detector levels)
//! and resolves the base low below an entry the way `trade_plan.py` does.

//! [`zones`] turns the same confirmed swing pivots into a ranked support /
//! resistance zone list with history (birth, confirmation delay, touches,
//! ACTIVE/BROKEN/FLIPPED) for the chart and the read models (STR-24).

//! [`market_structure`] and [`fvg`] are the observe-only market-structure
//! evidence of DAT-25 (BOS/CHoCH, order blocks, fair-value gaps incl. completed
//! higher-timeframe periods, equal highs/lows, liquidity sweeps, non-backpaint
//! trendline breaks), attached to the zones in a separate list.

//! [`level_engine`] folds per-timeframe zones, profile, VWAP, prior-period and
//! moving-average evidence into support/resistance bands (STR-32 §1-1).

//! [`volume_profile`] is the volume-at-price kernel (STR-32 §1-1 E2) shared by
//! the level engine's windows and the intraday developing profile.

pub mod breakout;
pub mod breakout_geometry;
pub mod cluster;
pub mod fvg;
pub mod intraday_bands;
pub mod key_levels;
pub mod level_engine;
pub mod level_map;
pub mod market_structure;
pub mod playbook_entry;
pub mod setup_entry;
pub mod swings;
pub mod tiers;
pub mod trendline;
pub mod volume_profile;
pub mod zones;

pub use cluster::cluster_levels;
pub use level_map::{
    AuthoritySource, KeyLevels, LevelFamily, LevelMap, LevelMapParams, LevelSource, LevelZone,
    RawLevel, SupportZoneSelection, Timeframe, ZoneAuthority, ZoneRole, ZoneSide, build_level_map,
    build_structures_below, nearest_support_zone, nearest_support_zone_below,
    select_pullback_support_zone, zone_entry_price,
};
pub use swings::{
    ConfirmedSwing, PivotTimeframe, Swing, SwingKind, SwingParams, contraction_depths,
    detect_confirmed_swings, detect_swings, nearest_swing_levels, pivot_params, reversal_threshold,
};
pub use trendline::{
    TRENDLINE_LEVEL_ABSENT, TRENDLINE_LEVEL_PRESENT, TRENDLINE_LEVEL_TAGS, TrendlineFit,
    TrendlineParams, TrendlineResult, TrendlineSide, compute_trendlines,
};
pub use zones::{
    ReactionDirection, Zone, ZoneParams, ZonePivot, ZoneReaction, ZoneSet, ZoneSource, ZoneState,
    build_zones,
};
