//! The 13 named screeners of the legacy layer
//! (`stockbot/strategies/ranking/screeners.py` `_SPECS`) as the ordered AND of
//! named gates it declares: same tags, same gate names, same order. The §5-2
//! starter reads three of them (`SWING_QUALITY`, `SEPA_STAGE2`,
//! `MEGA_MULTIDAY`); the §3-3 `SCREENER_HIT` axis reads all 13.
//!
//! # Three-valued tags
//!
//! The legacy reads one bag of tags that every specialist has already voted
//! into, so a missing tag is an observed absence. Here a tag has three states
//! ([`TagState`]): `Present`, `Absent` (its producer ran and did not emit it),
//! or `Unknown` (no producer ran — the Rust runner has none, e.g. the supply,
//! short-interest, fundamentals and theme enrichers). A gate is an OR over its
//! tags: any `Present` passes it, all `Absent` fails it, otherwise it is
//! undecided; a "none of" gate (`NOT_LIMIT_UP_NEAR`) and the two numeric gates
//! of `THEME_LEADER` / `LIMIT_UP_IMMINENT` ([`ScreenContext`]) are three-valued
//! the same way. A screener ([`evaluate_in`]):
//!
//! * fails (`DIED_AT`) at the first gate that fails, whatever an earlier
//!   undecided gate would have said — every gate must pass, so one failed gate
//!   decides; `after_undecided` says the legacy receipt could have named an
//!   earlier gate;
//! * matches when every gate passes;
//! * is otherwise `UNDECIDED` at its first undecided gate — never a match and
//!   never a miss.

use std::collections::BTreeMap;

use serde::Serialize;

/// `SCREENER_SWING_QUALITY`.
pub const SCREENER_SWING_QUALITY: &str = "SCREENER_SWING_QUALITY";
/// `SCREENER_SEPA_STAGE2`.
pub const SCREENER_SEPA_STAGE2: &str = "SCREENER_SEPA_STAGE2";
/// `SCREENER_MEGA_MULTIDAY`.
pub const SCREENER_MEGA_MULTIDAY: &str = "SCREENER_MEGA_MULTIDAY";

/// Every screener tag of the legacy layer (`SCREENER_TAGS`, 13), in its order:
/// the §3-3 `SCREENER_HIT` axis vocabulary.
pub const SCREENER_TAGS: [&str; 13] = [
    "SCREENER_SWING_QUALITY",
    "SCREENER_SEPA_STAGE2",
    "SCREENER_MEGA_MULTIDAY",
    "SCREENER_MEGA_MULTIDAY_NEAR",
    "SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR",
    "SCREENER_PULLBACK_MOMENTUM_LEADER",
    "SCREENER_SUPPLY_LEADER",
    "SCREENER_SHORT_SQUEEZE_SETUP",
    "SCREENER_EARNINGS_SURPRISE_DRIFT",
    "SCREENER_52W_HIGH_LEADER",
    "SCREENER_SECTOR_ROTATION_LEADER",
    "SCREENER_THEME_LEADER",
    "SCREENER_LIMIT_UP_IMMINENT",
];

/// The condition tags the screeners read (the legacy literals).
pub mod tags {
    pub const STOCK_TREND_UPTREND: &str = "STOCK_TREND_UPTREND";
    pub const LEVEL_CONFLUENCE_PREFIX: &str = "LEVEL_CONFLUENCE_";
    pub const VOLUME_DRYUP_PULLBACK: &str = "VOLUME_DRYUP_PULLBACK_DETECTED";
    pub const VCP: &str = "VCP_DETECTED";
    pub const MOMENTUM_52W: &str = "MOMENTUM_52W_BREAKOUT_DETECTED";
    pub const VOLUME_MONEY_SURGE: &str = "VOLUME_MONEY_SURGE_DETECTED";
    pub const FUND_QUALITY_STRONG: &str = "FUND_QUALITY_STRONG";
    pub const REVERSAL_CONFIRMED: &str = "REVERSAL_CANDLE_CONFIRMED";
    pub const RS_LEADER: &str = "RS_LEADER";
    pub const TREND_TEMPLATE_PASS: &str = "TREND_TEMPLATE_PASS";
    pub const TREND_TEMPLATE_NEAR: &str = "TREND_TEMPLATE_NEAR";
    pub const LIMIT_UP_FAR: &str = "LIMIT_UP_FAR";
    pub const LIMIT_UP_MID: &str = "LIMIT_UP_MID";
    pub const LIMIT_UP_NEAR: &str = "LIMIT_UP_NEAR";
    pub const OVERHEAD_SUPPLY_CLEAR: &str = "OVERHEAD_SUPPLY_CLEAR";
    pub const OVERHEAD_SUPPLY_LIGHT: &str = "OVERHEAD_SUPPLY_LIGHT";
    pub const CLOSE_STRONG: &str = "CLOSE_STRONG";
    pub const MPL_T1: &str = "MPL_T1_DETECTED";
    pub const MPL_T2: &str = "MPL_T2_DETECTED";
    pub const MPL_T3: &str = "MPL_T3_DETECTED";
    pub const THEME_CLUSTER_MEMBER: &str = "THEME_CLUSTER_MEMBER";
    pub const THEME_LEADER_CANDIDATE: &str = "THEME_LEADER_CANDIDATE";
    pub const SUPPLY_STREAK: &str = "SUPPLY_FOREIGN_INST_STREAK";
    pub const SUPPLY_ACCEL: &str = "SUPPLY_ACCELERATING";
    pub const SHORT_COVER: &str = "SHORT_COVER_CANDIDATE";
    /// The KRX balance rule's surge side (`inputs::short_surge`) — observed, no gate reads it.
    pub const SHORT_SURGE_RISK: &str = "SHORT_SURGE_RISK";
    /// The KIS lending/short-sale proxy of that surge (`inputs::short_surge_proxy_tag`,
    /// `plan/DAT.md` DAT-27) — observed, no gate reads it.
    pub const SHORT_SURGE_PROXY: &str = "SHORT_SURGE_PROXY";
    pub const SUE_PREMIUM: &str = "SUE_EARNINGS_PREMIUM";
    pub const SECTOR_LEADING: &str = "SECTOR_LEADING";
}

/// One tag as the screen knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TagState {
    Present,
    Absent,
    Unknown,
}

/// The tags one instrument's screen decided. A tag the map does not hold is
/// [`TagState::Unknown`]; a prefix family (`LEVEL_CONFLUENCE_`) is keyed by
/// its prefix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagBook {
    known: BTreeMap<String, bool>,
}

impl TagBook {
    /// Records `tag` as decided: emitted or not.
    pub fn decide(&mut self, tag: &str, present: bool) {
        self.known.insert(tag.to_owned(), present);
    }

    /// Records `tag` in `state` (`Unknown` forgets a decision).
    pub fn set(&mut self, tag: &str, state: TagState) {
        match state {
            TagState::Present => self.decide(tag, true),
            TagState::Absent => self.decide(tag, false),
            TagState::Unknown => {
                self.known.remove(tag);
            }
        }
    }

    /// The tag's state.
    pub fn state(&self, tag: &str) -> TagState {
        match self.known.get(tag) {
            Some(true) => TagState::Present,
            Some(false) => TagState::Absent,
            None => TagState::Unknown,
        }
    }

    /// Every tag decided present, in tag order.
    pub fn present(&self) -> Vec<String> {
        self.known
            .iter()
            .filter(|(_, present)| **present)
            .map(|(tag, _)| tag.clone())
            .collect()
    }
}

/// The per-candidate numbers the two numeric screeners read
/// (`ScreenerContext`): `None` = not known to this screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct ScreenContext {
    /// The as-of session's traded value, in the market's money.
    pub turnover: Option<f64>,
    /// `theme_leader_turnover_floor_krw` in the same money (50억 KRW on KR);
    /// `None` = the market states none.
    pub turnover_floor: Option<f64>,
    /// Market capitalisation in the market's money.
    pub market_cap: Option<f64>,
    /// `limit_up_imminent_mcap_cap_krw` in the same money (2조 KRW on KR).
    pub market_cap_cap: Option<f64>,
}

/// `theme_leader_turnover_floor_krw`.
pub const KR_THEME_TURNOVER_FLOOR: f64 = 5e9;
/// `limit_up_imminent_mcap_cap_krw`.
pub const KR_LIMIT_UP_MCAP_CAP: f64 = 2e12;

/// What a gate tests.
#[derive(Clone, Copy, Debug)]
pub enum GateTest {
    /// Any of the tags present.
    AnyOf(&'static [&'static str]),
    /// None of the tags present.
    NoneOf(&'static [&'static str]),
    /// `turnover >= turnover_floor` (`_turnover_gate`).
    TurnoverFloor,
    /// `0 < market_cap <= market_cap_cap` (`MCAP_CAP`).
    MarketCapCap,
}

/// One gate: its legacy name and its test.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub name: &'static str,
    pub test: GateTest,
}

/// One screener: its tag and its ordered gates.
#[derive(Clone, Copy, Debug)]
pub struct ScreenerSpec {
    pub tag: &'static str,
    pub gates: &'static [Gate],
}

const fn any(name: &'static str, tags: &'static [&'static str]) -> Gate {
    Gate {
        name,
        test: GateTest::AnyOf(tags),
    }
}

const G_RS_LEADER: Gate = any("RS_LEADER", &[tags::RS_LEADER]);
const G_TREND_TEMPLATE_PASS: Gate = any("TREND_TEMPLATE_PASS", &[tags::TREND_TEMPLATE_PASS]);
const G_BASE_BREAKOUT: Gate = any("BASE_BREAKOUT", &[tags::VCP, tags::MOMENTUM_52W]);
const G_VOLUME_SUPPORT: Gate = any(
    "VOLUME_SUPPORT",
    &[tags::VOLUME_DRYUP_PULLBACK, tags::VOLUME_MONEY_SURGE],
);
const G_OVERHEAD_NOT_HEAVY: Gate = any(
    "OVERHEAD_NOT_HEAVY",
    &[tags::OVERHEAD_SUPPLY_CLEAR, tags::OVERHEAD_SUPPLY_LIGHT],
);
const G_CLOSE_STRONG: Gate = any("CLOSE_STRONG", &[tags::CLOSE_STRONG]);
const G_UPSIDE_ROOM: Gate = any("UPSIDE_ROOM", &[tags::LIMIT_UP_FAR, tags::LIMIT_UP_MID]);

/// `_SPEC_SWING_QUALITY`.
pub const SWING_QUALITY: ScreenerSpec = ScreenerSpec {
    tag: SCREENER_SWING_QUALITY,
    gates: &[
        any("TREND_UPTREND", &[tags::STOCK_TREND_UPTREND]),
        any("SUPPORT_CONFLUENCE", &[tags::LEVEL_CONFLUENCE_PREFIX]),
        any("VOLUME_DRYUP_PULLBACK", &[tags::VOLUME_DRYUP_PULLBACK]),
        any("FUND_QUALITY_STRONG", &[tags::FUND_QUALITY_STRONG]),
        any("REVERSAL_CONFIRMED", &[tags::REVERSAL_CONFIRMED]),
        G_RS_LEADER,
    ],
};

/// `_SPEC_SEPA_STAGE2`.
pub const SEPA_STAGE2: ScreenerSpec = ScreenerSpec {
    tag: SCREENER_SEPA_STAGE2,
    gates: &[G_TREND_TEMPLATE_PASS, G_RS_LEADER],
};

/// `_SPEC_MEGA_MULTIDAY`.
pub const MEGA_MULTIDAY: ScreenerSpec = ScreenerSpec {
    tag: SCREENER_MEGA_MULTIDAY,
    gates: &[
        G_TREND_TEMPLATE_PASS,
        G_BASE_BREAKOUT,
        G_VOLUME_SUPPORT,
        G_RS_LEADER,
        G_OVERHEAD_NOT_HEAVY,
        G_UPSIDE_ROOM,
    ],
};

/// `_SPEC_MEGA_MULTIDAY_NEAR`.
pub const MEGA_MULTIDAY_NEAR: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_MEGA_MULTIDAY_NEAR",
    gates: &[
        G_TREND_TEMPLATE_PASS,
        G_BASE_BREAKOUT,
        G_VOLUME_SUPPORT,
        G_RS_LEADER,
        G_OVERHEAD_NOT_HEAVY,
        any(
            "UPSIDE_ROOM_NEAR_OK",
            &[tags::LIMIT_UP_FAR, tags::LIMIT_UP_MID, tags::LIMIT_UP_NEAR],
        ),
    ],
};

/// `_SPEC_MEGA_MULTIDAY_TEMPLATE_NEAR`.
pub const MEGA_MULTIDAY_TEMPLATE_NEAR: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR",
    gates: &[
        any(
            "TREND_TEMPLATE_PASS_OR_NEAR",
            &[tags::TREND_TEMPLATE_PASS, tags::TREND_TEMPLATE_NEAR],
        ),
        G_BASE_BREAKOUT,
        G_VOLUME_SUPPORT,
        G_RS_LEADER,
        G_OVERHEAD_NOT_HEAVY,
        G_UPSIDE_ROOM,
    ],
};

/// `_SPEC_PULLBACK_MOMENTUM_LEADER`.
pub const PULLBACK_MOMENTUM_LEADER: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_PULLBACK_MOMENTUM_LEADER",
    gates: &[
        any("PULLBACK_TIER", &[tags::MPL_T1, tags::MPL_T2, tags::MPL_T3]),
        any(
            "LEADER_RS_OR_THEME",
            &[tags::RS_LEADER, tags::THEME_LEADER_CANDIDATE],
        ),
    ],
};

/// `_SPEC_SUPPLY_LEADER`.
pub const SUPPLY_LEADER: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_SUPPLY_LEADER",
    gates: &[
        any("SUPPLY_STREAK", &[tags::SUPPLY_STREAK]),
        any(
            "RS_LEADER_OR_SUPPLY_ACCEL",
            &[tags::RS_LEADER, tags::SUPPLY_ACCEL],
        ),
    ],
};

/// `_SPEC_SHORT_SQUEEZE_SETUP`.
pub const SHORT_SQUEEZE_SETUP: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_SHORT_SQUEEZE_SETUP",
    gates: &[
        any("SHORT_COVER_FUEL", &[tags::SHORT_COVER]),
        any(
            "PRICE_IGNITION",
            &[tags::CLOSE_STRONG, tags::VOLUME_MONEY_SURGE],
        ),
    ],
};

/// `_SPEC_EARNINGS_SURPRISE_DRIFT`.
pub const EARNINGS_SURPRISE_DRIFT: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_EARNINGS_SURPRISE_DRIFT",
    gates: &[
        any("SUE_PREMIUM", &[tags::SUE_PREMIUM]),
        any(
            "DRIFT_DIRECTION",
            &[tags::STOCK_TREND_UPTREND, tags::RS_LEADER],
        ),
    ],
};

/// `_SPEC_52W_HIGH_LEADER`.
pub const HIGH_52W_LEADER: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_52W_HIGH_LEADER",
    gates: &[
        any("MOMENTUM_52W_BREAKOUT", &[tags::MOMENTUM_52W]),
        G_RS_LEADER,
        G_OVERHEAD_NOT_HEAVY,
    ],
};

/// `_SPEC_SECTOR_ROTATION_LEADER`.
pub const SECTOR_ROTATION_LEADER: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_SECTOR_ROTATION_LEADER",
    gates: &[any("SECTOR_LEADING", &[tags::SECTOR_LEADING]), G_RS_LEADER],
};

/// `_SPEC_THEME_LEADER`.
pub const THEME_LEADER: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_THEME_LEADER",
    gates: &[
        any("THEME_CLUSTER_MEMBER", &[tags::THEME_CLUSTER_MEMBER]),
        any("THEME_LEADER_CANDIDATE", &[tags::THEME_LEADER_CANDIDATE]),
        Gate {
            name: "TURNOVER_FLOOR",
            test: GateTest::TurnoverFloor,
        },
        Gate {
            name: "NOT_LIMIT_UP_NEAR",
            test: GateTest::NoneOf(&[tags::LIMIT_UP_NEAR]),
        },
    ],
};

/// `_SPEC_LIMIT_UP_IMMINENT`.
pub const LIMIT_UP_IMMINENT: ScreenerSpec = ScreenerSpec {
    tag: "SCREENER_LIMIT_UP_IMMINENT",
    gates: &[
        any("VOLUME_MONEY_SURGE", &[tags::VOLUME_MONEY_SURGE]),
        G_CLOSE_STRONG,
        G_OVERHEAD_NOT_HEAVY,
        any(
            "LIMIT_UP_PROXIMITY",
            &[tags::LIMIT_UP_NEAR, tags::LIMIT_UP_MID],
        ),
        Gate {
            name: "MCAP_CAP",
            test: GateTest::MarketCapCap,
        },
    ],
};

/// The three the §5-2 starter reads, in the legacy evaluation order.
pub const STARTER_SCREENERS: [ScreenerSpec; 3] = [SWING_QUALITY, SEPA_STAGE2, MEGA_MULTIDAY];

/// All 13, in the legacy evaluation order (`_SPECS`).
pub const ALL_SCREENERS: [ScreenerSpec; 13] = [
    SWING_QUALITY,
    SEPA_STAGE2,
    MEGA_MULTIDAY,
    MEGA_MULTIDAY_NEAR,
    MEGA_MULTIDAY_TEMPLATE_NEAR,
    PULLBACK_MOMENTUM_LEADER,
    SUPPLY_LEADER,
    SHORT_SQUEEZE_SETUP,
    EARNINGS_SURPRISE_DRIFT,
    HIGH_52W_LEADER,
    SECTOR_ROTATION_LEADER,
    THEME_LEADER,
    LIMIT_UP_IMMINENT,
];

/// A screener's answer (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "verdict", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScreenerVerdict {
    Match,
    DiedAt {
        gate: &'static str,
        /// An earlier gate was undecided.
        after_undecided: bool,
    },
    Undecided {
        /// The first undecided gate.
        gate: &'static str,
        /// Every undecided gate, in order.
        undecided: Vec<&'static str>,
    },
}

impl ScreenerVerdict {
    /// `Some(true)` matched, `Some(false)` died, `None` undecided.
    pub fn decided(&self) -> Option<bool> {
        match self {
            ScreenerVerdict::Match => Some(true),
            ScreenerVerdict::DiedAt { .. } => Some(false),
            ScreenerVerdict::Undecided { .. } => None,
        }
    }

    /// The legacy receipt `SCREENER_<NAME>_DIED_AT_<GATE>` of a death.
    pub fn death_tag(&self, spec: &ScreenerSpec) -> Option<String> {
        match self {
            ScreenerVerdict::DiedAt { gate, .. } => Some(format!("{}_DIED_AT_{gate}", spec.tag)),
            _ => None,
        }
    }
}

fn any_state(any_of: &[&str], book: &TagBook) -> TagState {
    let mut undecided = false;
    for tag in any_of {
        match book.state(tag) {
            TagState::Present => return TagState::Present,
            TagState::Unknown => undecided = true,
            TagState::Absent => {}
        }
    }
    if undecided {
        TagState::Unknown
    } else {
        TagState::Absent
    }
}

/// `Present` = the gate passes, `Absent` = it fails.
fn gate_state(gate: &Gate, book: &TagBook, ctx: &ScreenContext) -> TagState {
    let pass = |v: bool| {
        if v {
            TagState::Present
        } else {
            TagState::Absent
        }
    };
    match gate.test {
        GateTest::AnyOf(tags) => any_state(tags, book),
        GateTest::NoneOf(tags) => match any_state(tags, book) {
            TagState::Present => TagState::Absent,
            TagState::Absent => TagState::Present,
            TagState::Unknown => TagState::Unknown,
        },
        // `turnover is not None and turnover >= floor`: an unknown turnover
        // fails in the legacy (no number, no match — the 43 null-turnover
        // receipts of `candidate_grade_parity.json` hold it); an unknown
        // floor is undecided here. The host never hands this gate an unknown
        // turnover: its KR context reads the bar's official value, else the
        // one observed beside it (`daily_values`), else the legacy
        // `close × volume` proxy (`stock-host` `derive_grade.rs`,
        // `resolve_turnover_krw`), so `None` reaches here only from a caller
        // that states none.
        GateTest::TurnoverFloor => match (ctx.turnover_floor, ctx.turnover) {
            (None, _) => TagState::Unknown,
            (Some(_), None) => TagState::Absent,
            (Some(floor), Some(t)) => pass(t >= floor),
        },
        // `market_cap > 0 and market_cap <= cap`.
        GateTest::MarketCapCap => match (ctx.market_cap_cap, ctx.market_cap) {
            (Some(cap), Some(m)) => pass(m > 0.0 && m <= cap),
            _ => TagState::Unknown,
        },
    }
}

/// `spec` over `book` and `ctx` (module doc).
pub fn evaluate_in(spec: &ScreenerSpec, book: &TagBook, ctx: &ScreenContext) -> ScreenerVerdict {
    let mut undecided = Vec::new();
    for gate in spec.gates {
        match gate_state(gate, book, ctx) {
            TagState::Present => {}
            TagState::Absent => {
                return ScreenerVerdict::DiedAt {
                    gate: gate.name,
                    after_undecided: !undecided.is_empty(),
                };
            }
            TagState::Unknown => undecided.push(gate.name),
        }
    }
    match undecided.first() {
        None => ScreenerVerdict::Match,
        Some(&gate) => ScreenerVerdict::Undecided { gate, undecided },
    }
}

/// `spec` over `book` with no numeric context (the three starter screeners
/// have no numeric gate).
pub fn evaluate(spec: &ScreenerSpec, book: &TagBook) -> ScreenerVerdict {
    evaluate_in(spec, book, &ScreenContext::default())
}
