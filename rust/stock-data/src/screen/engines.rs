//! The legacy daily specialist layer (`stockbot/strategies/signals/route/specialist_runner.py`
//! `_ENGINES` with the adapters of `stockbot/strategies/signals/specialists/adapters/`)
//! over one instrument's completed daily bars: every engine whose vote the
//! §3-3 grade, the S04 playbook score or a named screener reads — its tags and
//! the plain `support` / `resistance` levels it stamps.
//!
//! | engine | levels | tags read downstream |
//! |---|---|---|
//! | 17 chart patterns (VCP · cup-and-handle · rectangle · ascending / descending / symmetrical triangle · bull flag · bull pennant · falling wedge · double bottom · triple bottom · inverse H&S · rounding bottom · island bottom · double top · H&S top · price channel) | `resistance` · `support` | `VCP_DETECTED` · `CUP_HANDLE_DETECTED` (base structure) |
//! | 52-week momentum · BB squeeze | `resistance` | `MOMENTUM_52W_BREAKOUT_DETECTED` |
//! | 52-week pullback | both | — |
//! | oversold reversal · gap-down reclaim · TTM squeeze · money surge · volume dry-up · surge-day pullback · Wyckoff spring · CRR · anchored VWAP | `support` | `VOLUME_MONEY_SURGE_DETECTED` · `VOLUME_DRYUP_PULLBACK_DETECTED` · `MPL_T*` |
//! | reversal candle · overhead supply · limit-up distance · close strength | — | `REVERSAL_CANDLE_CONFIRMED` · `OVERHEAD_SUPPLY_*` · `LIMIT_UP_*` · `CLOSE_STRONG` |
//!
//! Engines whose votes nothing downstream reads (pocket pivot, gap-up
//! continuation, tail reversion, Connors RSI tags, MTF, the namespaced level
//! engines) are not run. Intraday levels (`orb_*`, `premarket_*`, VWAP) do not
//! exist on a daily screen.
//!
//! # Worlds
//!
//! An engine is **decided** (one outcome) or, when an input it gates on is
//! unknown (a market without a stated money floor, `patterns::daily`), carries
//! every outcome that input allows. A tag is present when every world of its
//! engine has it, absent when none has it, unknown otherwise; a confluence
//! zone is decided when every combination of worlds yields the same zone.

use serde::Serialize;

use crate::bar::Bar;
use crate::error::KernelError;
use crate::screen::confluence::{ConfluenceZone, level_confluence};
use crate::screen::context::{limit_up, overhead_supply};
use crate::screen::patterns::{bases, daily, flags, lines, reversals};
use crate::screen::pyf::{Ohlcv, wilder_atr};
use crate::screen::screeners::TagState;
use crate::structure::breakout::{momentum_52w_facts, rectangle_facts};

/// One engine run (`SpecialistVote`, the part read downstream).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "run", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EngineRun {
    /// `<PREFIX>_NOT_EVALUATED:*` — the detector refused the history.
    NotEvaluated,
    /// `<PREFIX>_EVALUATED_FALSE`.
    EvaluatedFalse,
    /// Tags and levels.
    Voted {
        tags: Vec<String>,
        support: Option<f64>,
        resistance: Option<f64>,
    },
}

impl EngineRun {
    fn voted(tags: Vec<&str>, support: Option<f64>, resistance: Option<f64>) -> EngineRun {
        EngineRun::Voted {
            tags: tags.into_iter().map(str::to_owned).collect(),
            support: support.filter(|v| *v > 0.0),
            resistance: resistance.filter(|v| *v > 0.0),
        }
    }

    fn has(&self, tag: &str) -> bool {
        matches!(self, EngineRun::Voted { tags, .. } if tags.iter().any(|t| t == tag))
    }

    fn support(&self) -> Option<f64> {
        match self {
            EngineRun::Voted { support, .. } => *support,
            _ => None,
        }
    }

    fn resistance(&self) -> Option<f64> {
        match self {
            EngineRun::Voted { resistance, .. } => *resistance,
            _ => None,
        }
    }
}

/// One engine and its possible runs (one when decided).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EngineReport {
    pub engine: &'static str,
    pub worlds: Vec<EngineRun>,
}

/// What a market states that the engines gate on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineMarket {
    /// The KRW money floor of the money surge and the surge day; `None` = the
    /// market states none (worlds).
    pub money_floor: Option<f64>,
    /// Whether the market has the KRX ±30 % daily limit the limit-up distance
    /// measures; without it the engine is not evaluated.
    pub krx_limits: bool,
}

impl EngineMarket {
    /// The KR market: the legacy floors.
    pub const KR: EngineMarket = EngineMarket {
        money_floor: Some(daily::KRW_MONEY_FLOOR),
        krx_limits: true,
    };
    /// A market with neither (the legacy layer never ran there).
    pub const UNSTATED: EngineMarket = EngineMarket {
        money_floor: None,
        krx_limits: false,
    };
}

/// The daily engine layer of one instrument at its as-of bar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DailyEngines {
    pub engines: Vec<EngineReport>,
    /// `wilder_atr(history, 14)` — the overhead supply's ATR.
    pub history_atr: Option<f64>,
}

fn decided(engine: &'static str, run: EngineRun) -> EngineReport {
    EngineReport {
        engine,
        worlds: vec![run],
    }
}

fn breakout(
    engine: &'static str,
    prefix: &str,
    detected: bool,
    near: bool,
    resistance: f64,
    support: f64,
) -> EngineReport {
    let run = if detected {
        let tag = format!("{prefix}_DETECTED");
        EngineRun::voted(vec![tag.as_str()], Some(support), Some(resistance))
    } else if near {
        let tag = format!("{prefix}_NEAR_BREAKOUT");
        EngineRun::voted(vec![tag.as_str()], Some(support), Some(resistance))
    } else {
        EngineRun::EvaluatedFalse
    };
    decided(engine, run)
}

fn not_evaluated(engine: &'static str) -> EngineReport {
    decided(engine, EngineRun::NotEvaluated)
}

/// Runs the engine layer over `bars` (completed, oldest first — the history
/// the legacy hands `completed_daily_history`) and its float view `f`.
///
/// # Errors
///
/// A [`KernelError`] of the two Bar-native detectors (mixed scale, overflow).
pub fn run_engines(
    bars: &[Bar],
    f: &[Ohlcv],
    trend_down: Option<bool>,
    market: EngineMarket,
) -> Result<DailyEngines, KernelError> {
    let mut out: Vec<EngineReport> = Vec::new();

    // ── chart patterns ──
    out.push(match bases::detect_vcp(f) {
        None => not_evaluated("vcp_engine"),
        Some(r) if !r.is_vcp => decided("vcp_engine", EngineRun::EvaluatedFalse),
        Some(r) => {
            let mut tags = vec!["VCP_DETECTED", r.state.tag()];
            if r.near_pivot {
                tags.push("VCP_NEAR_PIVOT");
            }
            decided(
                "vcp_engine",
                EngineRun::voted(tags, Some(r.base_low), Some(r.pivot_price)),
            )
        }
    });
    out.push(match bases::detect_cup_handle(f) {
        None => not_evaluated("cup_handle_engine"),
        Some(r) if !r.is_cup_handle => decided("cup_handle_engine", EngineRun::EvaluatedFalse),
        Some(r) => {
            let mut tags = vec!["CUP_HANDLE_DETECTED"];
            if r.near_pivot {
                tags.push("CUP_HANDLE_NEAR_PIVOT");
            }
            decided(
                "cup_handle_engine",
                EngineRun::voted(tags, Some(r.handle_low), Some(r.pivot_price)),
            )
        }
    });
    out.push(match rectangle_facts(bars, None)? {
        None => not_evaluated("rectangle_breakout_engine"),
        Some(r) => breakout(
            "rectangle_breakout_engine",
            "RECTANGLE",
            r.is_rectangle_breakout,
            r.near_breakout,
            r.box_top.stat(),
            r.box_bottom.stat(),
        ),
    });
    out.push(match lines::detect_ascending_triangle(f) {
        None => not_evaluated("ascending_triangle_engine"),
        Some(r) => breakout(
            "ascending_triangle_engine",
            "ASC_TRIANGLE",
            r.is_ascending_triangle,
            r.near_resistance,
            r.resistance,
            r.support,
        ),
    });
    out.push(match flags::detect_bull_flag(f) {
        None => not_evaluated("bull_flag_engine"),
        Some(r) => breakout(
            "bull_flag_engine",
            "BULL_FLAG",
            r.detected,
            r.near_breakout,
            r.upper,
            r.lower,
        ),
    });
    out.push(match lines::detect_falling_wedge(f) {
        None => not_evaluated("falling_wedge_engine"),
        Some(r) => breakout(
            "falling_wedge_engine",
            "FALLING_WEDGE",
            r.is_falling_wedge,
            r.near_breakout,
            r.upper_line_now,
            r.lower_line_now,
        ),
    });
    out.push(match reversals::detect_double_bottom(f) {
        None => not_evaluated("double_bottom_engine"),
        Some(r) => breakout(
            "double_bottom_engine",
            "DOUBLE_BOTTOM",
            r.detected,
            r.near,
            r.resistance,
            r.support,
        ),
    });
    out.push(match lines::detect_symmetrical_triangle(f) {
        None => not_evaluated("symmetrical_triangle_engine"),
        Some(r) if !r.is_symmetrical_triangle => {
            decided("symmetrical_triangle_engine", EngineRun::EvaluatedFalse)
        }
        Some(r) => {
            let mut tags = vec!["SYM_TRIANGLE_DETECTED"];
            match r.breakout_direction {
                Some(lines::LineBreak::Up) => tags.push("SYM_TRIANGLE_BREAKOUT_UP"),
                Some(lines::LineBreak::Down) => tags.push("SYM_TRIANGLE_BREAKOUT_DOWN"),
                None => {}
            }
            decided(
                "symmetrical_triangle_engine",
                EngineRun::voted(tags, Some(r.lower_line_now), Some(r.upper_line_now)),
            )
        }
    });
    out.push(match flags::detect_bull_pennant(f) {
        None => not_evaluated("bull_pennant_engine"),
        Some(r) => breakout(
            "bull_pennant_engine",
            "BULL_PENNANT",
            r.detected,
            r.near_breakout,
            r.upper,
            r.lower,
        ),
    });
    out.push(match reversals::detect_inverse_head_shoulders(f) {
        None => not_evaluated("inverse_head_shoulders_engine"),
        Some(r) => breakout(
            "inverse_head_shoulders_engine",
            "INVERSE_HS",
            r.detected,
            r.near,
            r.resistance,
            r.support,
        ),
    });
    out.push(match reversals::detect_triple_bottom(f) {
        None => not_evaluated("triple_bottom_engine"),
        Some(r) => breakout(
            "triple_bottom_engine",
            "TRIPLE_BOTTOM",
            r.detected,
            r.near,
            r.resistance,
            r.support,
        ),
    });
    out.push(match bases::detect_rounding_bottom(f) {
        None => not_evaluated("rounding_bottom_engine"),
        Some(r) => breakout(
            "rounding_bottom_engine",
            "ROUNDING_BOTTOM",
            r.is_rounding_bottom,
            r.near_rim,
            r.left_rim,
            r.saucer_low,
        ),
    });
    out.push(match lines::detect_descending_triangle(f) {
        None => not_evaluated("descending_triangle_engine"),
        Some(r) if !r.is_descending_triangle => {
            decided("descending_triangle_engine", EngineRun::EvaluatedFalse)
        }
        Some(r) => {
            let mut tags = vec!["DESC_TRIANGLE_DETECTED"];
            if r.breakdown {
                tags.push("DESC_TRIANGLE_BREAKDOWN");
            } else if r.near_support {
                tags.push("DESC_TRIANGLE_NEAR_SUPPORT");
            }
            decided(
                "descending_triangle_engine",
                EngineRun::voted(tags, Some(r.support), Some(r.resistance)),
            )
        }
    });
    for (engine, prefix, result) in [
        (
            "double_top_engine",
            "DOUBLE_TOP",
            reversals::detect_double_top(f),
        ),
        (
            "head_shoulders_top_engine",
            "HS_TOP",
            reversals::detect_head_shoulders_top(f),
        ),
    ] {
        out.push(match result {
            None => not_evaluated(engine),
            Some(r) if !r.detected => decided(engine, EngineRun::EvaluatedFalse),
            Some(r) => {
                let mut tags = vec![format!("{prefix}_DETECTED")];
                if r.near {
                    tags.push(format!("{prefix}_NEAR_NECKLINE"));
                }
                decided(
                    engine,
                    EngineRun::voted(
                        tags.iter().map(String::as_str).collect(),
                        Some(r.support),
                        Some(r.resistance),
                    ),
                )
            }
        });
    }
    out.push(match lines::detect_price_channel(f) {
        None => not_evaluated("price_channel_engine"),
        Some(r) if !r.is_price_channel => {
            decided("price_channel_engine", EngineRun::EvaluatedFalse)
        }
        Some(r) => decided(
            "price_channel_engine",
            EngineRun::voted(
                vec![r.channel_type.tag()],
                Some(r.lower_line_now),
                Some(r.upper_line_now),
            ),
        ),
    });
    out.push(match reversals::detect_island_bottom(f) {
        None => not_evaluated("island_bottom_engine"),
        Some(r) => breakout(
            "island_bottom_engine",
            "ISLAND_BOTTOM",
            r.detected,
            r.near,
            r.resistance,
            r.support,
        ),
    });

    // ── breakout / volume / pullback ──
    out.push(match daily::detect_oversold_reversal(f) {
        None => not_evaluated("oversold_reversal_engine"),
        Some(r) if !r.is_setup => decided("oversold_reversal_engine", EngineRun::EvaluatedFalse),
        Some(r) => {
            let mut tags = vec!["OVERSOLD_REVERSAL_DETECTED"];
            if r.via_connors && !r.via_classic {
                tags.push("OVERSOLD_CONNORS");
            }
            decided(
                "oversold_reversal_engine",
                EngineRun::voted(tags, Some(r.recent_low), None),
            )
        }
    });
    out.push(match daily::detect_gapdown_reclaim(f) {
        None => not_evaluated("gapdown_reclaim_engine"),
        Some(false) => decided("gapdown_reclaim_engine", EngineRun::EvaluatedFalse),
        Some(true) => decided(
            "gapdown_reclaim_engine",
            EngineRun::voted(
                vec!["GAPDOWN_RECLAIM_DETECTED"],
                f.last().map(|b| b.low),
                None,
            ),
        ),
    });
    out.push(match momentum_52w_facts(bars, None)? {
        None => not_evaluated("momentum_breakout_engine"),
        Some(r) if !r.is_breakout => decided("momentum_breakout_engine", EngineRun::EvaluatedFalse),
        Some(r) => decided(
            "momentum_breakout_engine",
            EngineRun::voted(
                vec!["MOMENTUM_52W_BREAKOUT_DETECTED"],
                None,
                Some(crate::bar::to_f64(r.high_52w)),
            ),
        ),
    });
    out.push(match daily::detect_bb_squeeze(f) {
        None => not_evaluated("bb_squeeze_engine"),
        Some((false, _)) => decided("bb_squeeze_engine", EngineRun::EvaluatedFalse),
        Some((true, upper)) => decided(
            "bb_squeeze_engine",
            EngineRun::voted(vec!["BB_SQUEEZE_BREAKOUT_DETECTED"], None, Some(upper)),
        ),
    });
    out.push(match daily::detect_ttm_squeeze(f) {
        None => not_evaluated("ttm_squeeze_engine"),
        Some((false, _)) => decided("ttm_squeeze_engine", EngineRun::EvaluatedFalse),
        Some((true, mid)) => decided(
            "ttm_squeeze_engine",
            EngineRun::voted(vec!["TTM_SQUEEZE_FIRE_DETECTED"], Some(mid), None),
        ),
    });
    out.push(
        match daily::detect_volume_money_surge(f, market.money_floor) {
            None => not_evaluated("volume_money_surge_engine"),
            Some(outcome) => {
                let run = |r: &daily::MoneySurge| {
                    if r.is_money_surge {
                        EngineRun::voted(
                            vec!["VOLUME_MONEY_SURGE_DETECTED"],
                            Some(r.surge_low),
                            None,
                        )
                    } else {
                        EngineRun::EvaluatedFalse
                    }
                };
                EngineReport {
                    engine: "volume_money_surge_engine",
                    worlds: match outcome {
                        daily::Outcome::Decided(r) => vec![run(&r)],
                        daily::Outcome::Possible(rs) => rs.iter().map(run).collect(),
                    },
                }
            }
        },
    );
    let dryup = daily::detect_volume_dryup(f);
    let qs = daily::detect_qs_pullback(f);
    out.push(if dryup.is_none() && qs.is_none() {
        not_evaluated("volume_dryup_engine")
    } else {
        let dry_ok = dryup.is_some_and(|(ok, _)| ok);
        let qs_ok = qs.is_some_and(|(ok, _)| ok);
        if !dry_ok && !qs_ok {
            decided("volume_dryup_engine", EngineRun::EvaluatedFalse)
        } else {
            let mut tags = vec!["VOLUME_DRYUP_PULLBACK_DETECTED"];
            // `if dryup_ok and ma20 > 0 … elif qs_ok and upleg_low > 0`.
            let ma20 = dryup.map_or(0.0, |(_, v)| v);
            let low = qs.map_or(0.0, |(_, v)| v);
            let support = if dry_ok && ma20 > 0.0 {
                Some(ma20)
            } else if qs_ok && low > 0.0 {
                Some(low)
            } else {
                None
            };
            if qs_ok && !dry_ok {
                tags.push("QS_PULLBACK");
            }
            decided("volume_dryup_engine", EngineRun::voted(tags, support, None))
        }
    });
    out.push(match daily::detect_52w_high_pullback(f) {
        None => not_evaluated("pullback_52w_engine"),
        Some(r) if !r.is_pullback_buy => decided("pullback_52w_engine", EngineRun::EvaluatedFalse),
        Some(r) => decided(
            "pullback_52w_engine",
            EngineRun::voted(
                vec!["PULLBACK_52W_DETECTED"],
                Some(r.ma_fast),
                Some(r.high_52w),
            ),
        ),
    });
    out.push(
        match daily::detect_momentum_pullback(f, market.money_floor) {
            None => not_evaluated("momentum_pullback_engine"),
            Some(outcome) => {
                let run = |r: &daily::MomentumPullback| {
                    let mut tags: Vec<&str> = Vec::new();
                    if r.surge_idx.is_some() {
                        tags.push(daily::MPL_SURGE_DAY);
                    }
                    let mut support = None;
                    if r.is_pullback {
                        tags.push(daily::MPL_TIER_TAGS[usize::from(r.tier) - 1]);
                        let tier_ma = match r.tier {
                            1 => r.sma_fast,
                            2 => r.sma_slow,
                            _ => None,
                        };
                        support = tier_ma.filter(|v| *v > 0.0);
                    }
                    if tags.is_empty() {
                        EngineRun::EvaluatedFalse
                    } else {
                        EngineRun::voted(tags, support, None)
                    }
                };
                EngineReport {
                    engine: "momentum_pullback_engine",
                    worlds: match outcome {
                        daily::Outcome::Decided(r) => vec![run(&r)],
                        daily::Outcome::Possible(rs) => rs.iter().map(run).collect(),
                    },
                }
            }
        },
    );
    out.push(match daily::detect_wyckoff_spring(f) {
        None => not_evaluated("wyckoff_spring_engine"),
        Some(r) if !r.detected => decided("wyckoff_spring_engine", EngineRun::EvaluatedFalse),
        Some(r) => {
            let mut tags = vec!["WYCKOFF_SPRING_DETECTED"];
            if r.tested {
                tags.push("WYCKOFF_SPRING_TESTED");
            }
            decided(
                "wyckoff_spring_engine",
                EngineRun::voted(tags, Some(r.support), None),
            )
        }
    });
    out.push(match daily::detect_crr(f, trend_down) {
        None => not_evaluated("crr_engine"),
        Some(r) if !r.is_crr => decided("crr_engine", EngineRun::EvaluatedFalse),
        Some(r) => decided(
            "crr_engine",
            EngineRun::voted(vec!["CRR_RECLAIM_CONFIRMED"], Some(r.reclaim_ref), None),
        ),
    });
    out.push(match daily::compute_anchored_vwap(f) {
        None => not_evaluated("anchored_vwap_engine"),
        Some(r) if r.signal == daily::VwapSignal::Neutral => {
            decided("anchored_vwap_engine", EngineRun::EvaluatedFalse)
        }
        Some(r) => {
            let mut tags = Vec::new();
            let mut support = None;
            match r.signal {
                daily::VwapSignal::NearHighAnchorSupport => {
                    tags.push("ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT");
                    support = r.high_vwap;
                }
                daily::VwapSignal::NearLowAnchorReversal => {
                    tags.push("ANCHORED_VWAP_LOW_ANCHOR_REVERSAL");
                    support = r.low_vwap;
                }
                daily::VwapSignal::AboveBoth => tags.push("ANCHORED_VWAP_ABOVE_BOTH"),
                daily::VwapSignal::BelowBoth => tags.push("ANCHORED_VWAP_BELOW_BOTH"),
                daily::VwapSignal::Neutral => {}
            }
            if r.reclaimed {
                tags.push("ANCHORED_VWAP_RECLAIM");
            }
            decided(
                "anchored_vwap_engine",
                EngineRun::voted(tags, support, None),
            )
        }
    });

    // ── context tags ──
    out.push(match daily::reversal_signal(f, 2.0) {
        None => not_evaluated("reversal_confirmation_engine"),
        Some((reversal, capitulation)) => {
            let mut tags = vec![if reversal {
                "REVERSAL_CANDLE_CONFIRMED"
            } else {
                "NO_REVERSAL_CANDLE"
            }];
            if capitulation {
                tags.push("CAPITULATION_VOLUME");
            }
            decided(
                "reversal_confirmation_engine",
                EngineRun::voted(tags, None, None),
            )
        }
    });
    let history_atr = wilder_atr(f, 14);
    out.push(
        match history_atr.and_then(|atr| overhead_supply(f, f.last()?.close, atr)) {
            None => not_evaluated("overhead_supply_engine"),
            Some(bucket) => decided(
                "overhead_supply_engine",
                EngineRun::voted(vec![bucket.tag()], None, None),
            ),
        },
    );
    out.push(if market.krx_limits {
        match limit_up(f) {
            None => not_evaluated("limit_up_engine"),
            Some(bucket) => decided(
                "limit_up_engine",
                EngineRun::voted(vec![bucket.tag()], None, None),
            ),
        }
    } else {
        not_evaluated("limit_up_engine")
    });
    Ok(DailyEngines {
        engines: out,
        history_atr,
    })
}

impl DailyEngines {
    /// The engine named `engine`.
    pub fn engine(&self, engine: &str) -> Option<&EngineReport> {
        self.engines.iter().find(|e| e.engine == engine)
    }

    /// `tag` across the engines (module doc, "Worlds").
    pub fn tag_state(&self, tag: &str) -> TagState {
        let mut unknown = false;
        for e in &self.engines {
            let hits = e.worlds.iter().filter(|w| w.has(tag)).count();
            if hits == e.worlds.len() && hits > 0 {
                return TagState::Present;
            }
            if hits > 0 {
                unknown = true;
            }
        }
        if unknown {
            TagState::Unknown
        } else {
            TagState::Absent
        }
    }

    /// Whether an engine produced `tag` in some world (the engine's vocabulary
    /// was decided for it).
    pub fn tags_present(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in &self.engines {
            for w in &e.worlds {
                if let EngineRun::Voted { tags, .. } = w {
                    for t in tags {
                        if !out.contains(t) && self.tag_state(t) == TagState::Present {
                            out.push(t.clone());
                        }
                    }
                }
            }
        }
        out
    }

    /// The nearest support and resistance confluence zones at `price` with the
    /// scan bar's `atr`: `Ok` when every combination of worlds agrees, `Err(())`
    /// when they do not (or there are too many to enumerate).
    #[allow(clippy::result_unit_err)]
    pub fn confluence(
        &self,
        price: f64,
        atr: f64,
    ) -> (
        Result<Option<ConfluenceZone>, ()>,
        Result<Option<ConfluenceZone>, ()>,
    ) {
        const MAX_COMBINATIONS: usize = 256;
        let total: usize = self
            .engines
            .iter()
            .map(|e| e.worlds.len().max(1))
            .try_fold(1usize, |acc, n| acc.checked_mul(n))
            .unwrap_or(usize::MAX);
        if total > MAX_COMBINATIONS {
            return (Err(()), Err(()));
        }
        let mut first: Option<(Option<ConfluenceZone>, Option<ConfluenceZone>)> = None;
        let (mut support_agrees, mut resistance_agrees) = (true, true);
        let mut choice = vec![0usize; self.engines.len()];
        loop {
            let mut supports = Vec::new();
            let mut resistances = Vec::new();
            for (e, &c) in self.engines.iter().zip(&choice) {
                if let Some(w) = e.worlds.get(c) {
                    if let Some(s) = w.support() {
                        supports.push(s);
                    }
                    if let Some(r) = w.resistance() {
                        resistances.push(r);
                    }
                }
            }
            let support = level_confluence(&supports, price, atr).0;
            let resistance = level_confluence(&resistances, price, atr).1;
            match &first {
                None => first = Some((support, resistance)),
                Some((s, r)) => {
                    support_agrees &= *s == support;
                    resistance_agrees &= *r == resistance;
                }
            }
            // Next combination (odometer).
            let mut k = 0;
            loop {
                if k == choice.len() {
                    let (s, r) = first.unwrap_or((None, None));
                    return (
                        if support_agrees { Ok(s) } else { Err(()) },
                        if resistance_agrees { Ok(r) } else { Err(()) },
                    );
                }
                choice[k] += 1;
                if choice[k] < self.engines[k].worlds.len() {
                    break;
                }
                choice[k] = 0;
                k += 1;
            }
        }
    }
}
