//! The three named screeners the §5-2 starter reads — `SWING_QUALITY`,
//! `SEPA_STAGE2`, `MEGA_MULTIDAY` — as the ordered AND of named gates the
//! legacy declares (`stockbot/strategies/ranking/screeners.py`
//! `_SPEC_SWING_QUALITY`, `_SPEC_SEPA_STAGE2`, `_SPEC_MEGA_MULTIDAY`): same
//! tags, same gate names, same order.
//!
//! # Three-valued tags
//!
//! The legacy reads one bag of tags that every specialist has already voted
//! into, so a missing tag is an observed absence. Here a tag has three states
//! ([`TagState`]): `Present`, `Absent` (its producer ran and did not emit it),
//! or `Unknown` (no producer ran — the Rust runner has not ported it). A gate
//! is an OR over its tags: any `Present` passes it, all `Absent` fails it,
//! otherwise it is undecided. A screener ([`evaluate`]):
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

/// The condition tags the three screeners read (the legacy literals).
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
    pub const LIMIT_UP_FAR: &str = "LIMIT_UP_FAR";
    pub const LIMIT_UP_MID: &str = "LIMIT_UP_MID";
    pub const OVERHEAD_SUPPLY_CLEAR: &str = "OVERHEAD_SUPPLY_CLEAR";
    pub const OVERHEAD_SUPPLY_LIGHT: &str = "OVERHEAD_SUPPLY_LIGHT";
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

/// One gate: its legacy name and the tags it ORs.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub name: &'static str,
    pub any_of: &'static [&'static str],
}

/// One screener: its tag and its ordered gates.
#[derive(Clone, Copy, Debug)]
pub struct ScreenerSpec {
    pub tag: &'static str,
    pub gates: &'static [Gate],
}

const G_RS_LEADER: Gate = Gate {
    name: "RS_LEADER",
    any_of: &[tags::RS_LEADER],
};
const G_TREND_TEMPLATE_PASS: Gate = Gate {
    name: "TREND_TEMPLATE_PASS",
    any_of: &[tags::TREND_TEMPLATE_PASS],
};

/// `_SPEC_SWING_QUALITY`.
pub const SWING_QUALITY: ScreenerSpec = ScreenerSpec {
    tag: SCREENER_SWING_QUALITY,
    gates: &[
        Gate {
            name: "TREND_UPTREND",
            any_of: &[tags::STOCK_TREND_UPTREND],
        },
        Gate {
            name: "SUPPORT_CONFLUENCE",
            any_of: &[tags::LEVEL_CONFLUENCE_PREFIX],
        },
        Gate {
            name: "VOLUME_DRYUP_PULLBACK",
            any_of: &[tags::VOLUME_DRYUP_PULLBACK],
        },
        Gate {
            name: "FUND_QUALITY_STRONG",
            any_of: &[tags::FUND_QUALITY_STRONG],
        },
        Gate {
            name: "REVERSAL_CONFIRMED",
            any_of: &[tags::REVERSAL_CONFIRMED],
        },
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
        Gate {
            name: "BASE_BREAKOUT",
            any_of: &[tags::VCP, tags::MOMENTUM_52W],
        },
        Gate {
            name: "VOLUME_SUPPORT",
            any_of: &[tags::VOLUME_DRYUP_PULLBACK, tags::VOLUME_MONEY_SURGE],
        },
        G_RS_LEADER,
        Gate {
            name: "OVERHEAD_NOT_HEAVY",
            any_of: &[tags::OVERHEAD_SUPPLY_CLEAR, tags::OVERHEAD_SUPPLY_LIGHT],
        },
        Gate {
            name: "UPSIDE_ROOM",
            any_of: &[tags::LIMIT_UP_FAR, tags::LIMIT_UP_MID],
        },
    ],
};

/// The three, in the legacy evaluation order.
pub const STARTER_SCREENERS: [ScreenerSpec; 3] = [SWING_QUALITY, SEPA_STAGE2, MEGA_MULTIDAY];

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

fn gate_state(gate: &Gate, book: &TagBook) -> TagState {
    let mut undecided = false;
    for tag in gate.any_of {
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

/// `spec` over `book` (module doc).
pub fn evaluate(spec: &ScreenerSpec, book: &TagBook) -> ScreenerVerdict {
    let mut undecided = Vec::new();
    for gate in spec.gates {
        match gate_state(gate, book) {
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
