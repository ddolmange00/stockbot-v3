//! The tags a candidate carried when it was discovered — the Rust runner's
//! counterpart of the legacy scan's per-candidate `engine_votes`, and the
//! input of the tag-edge measurement (`stock-analysis` `tag_edge`).
//!
//! # What a tag is here
//!
//! Only what this build's producers decide about the instrument from its
//! completed daily bars and the market's cross-section — nothing is invented
//! for the measurement:
//!
//! | family | tags | producer |
//! |---|---|---|
//! | `trend_template` | `TREND_TEMPLATE_PASS/NEAR/FAIL` | `stock_data::screen::trend_template` |
//! | `trend_state` | `STOCK_TREND_UPTREND/DOWNTREND/SIDEWAYS` | `stock_data::screen::trend_state` |
//! | `momentum` | `RS_LEADER` · `COUNTER_TREND_LEADER` · `SECTOR_LEADING` | RS rating · residual momentum down-day partition · sector RS |
//! | `chart_pattern` · `breakout_volume` · `reversal_candle` · `overhead_supply` · `limit_up` · `momentum_pullback` | the 15 [`ENGINE_TAGS`] | `stock_data::screen::engines` |
//! | `close_strength` | `CLOSE_STRONG` | `stock_data::screen::context::close_strength` |
//! | `level_confluence` | `LEVEL_CONFLUENCE_<n>` (n = the nearest support zone's corroborations) | the engines' support confluence |
//! | `screener` | the 13 `SCREENER_*` matched | `stock_data::screen::screeners` |
//! | `candidate_type` | `SWING_BREAKOUT` · `SWING_PULLBACK` · `GAP_FOLLOW` · `EVENT_DRIVEN` | `stock_data::screen::confluence::candidate_types` |
//! | `grade_axis` | `SCREENER_HIT` · `CANDIDATE_TYPES` · `SUPPORT_CONFLUENCE` · `LEADERSHIP` hit | [`grade_candidate`] (the four axes that do not read the scenario trigger) |
//! | `family` | the instrument's Family (`F01_…` … `UNRESOLVED`) | the discovery planner's `classify_family_v0` |
//! | `scan_setup` | `SCAN_SETUP_SCANNED` · `SETUP_<setup>_<Tn>` (fired, any bucket) | `stock-analysis setup-facts` (`plan/impl/IMP-50-DATA.md` §19 A), read by the runner ([`SetupReading`]) |
//! | `scan_setup_shaped` | `SETUP_<setup>_<Tn>_SHAPED` (bucket READY ∧ `proximity_ok` ∧ not `observe_only`) | the same |
//! | `select_quality` | `SELECT_QUALITY_JUDGED` · `SELECT_QUALITY_TREND_CASH` (rule ⓐ) · `SELECT_QUALITY_HIGH_VALUE` (rule ⓑ) | `stock-analysis screen-inputs` set `scrin_select` (`STRATEGY.md` §3-2a, PLAN STR-30), read by the runner ([`SelectReading`]) |
//! | `supply_flow` | `SUPPLY_FLOW_JUDGED` · `SUPPLY_FOREIGN_INST_STREAK` · `SUPPLY_ACCELERATING` | the screen's input tags (`stock-analysis screen-inputs` set `scrin_flow`, KR) |
//! | `fundamentals` | `FUNDAMENTALS_JUDGED` · `FUND_QUALITY_STRONG` · `SUE_EARNINGS_PREMIUM` | the screen's input tags (`stock-analysis screen-inputs` set `scrin_fund`, KR and US) |
//! | `d3_filter` | `D3_FILTER_JUDGED` · `D3_FILTER_HIT` · `D3_FILTER_DD756_DEEP` · `D3_FILTER_OPERATING_LOSS` | `stock-analysis screen-inputs` set `scrin_select` fields `d3f_hit` · `dd756` · `op_profit_pos` (SB-16), read by the runner with the selection axis ([`SelectReading`]) |
//!
//! # Scan setups (weight 0)
//!
//! The §19 setup facts are recorded so tag edge measures each setup among the runner's
//! candidates (owner decision 2026-10-06 ④: base rates first, weighting only after). They are
//! observations: no discovery, gate, grade, rank or size reads them — they reach this record only.
//! `SETUP_<ID>` = the setup fired on the as-of session, whatever its bucket, proximity or
//! observe-only flag; `SETUP_<ID>_SHAPED` = it is candidate-shaped (§19 consumer boundary:
//! READY ∧ within 0.5 ATR of its entry line ∧ not observe-only — never for an observe-only setup,
//! whose shaped tag is not registered). Judged with nothing fired = every setup tag absent and
//! `SCAN_SETUP_SCANNED` present; not judged, stale, `MISSING`, unresolved = every setup tag
//! undecided.
//!
//! The vocabulary follows `stock_data::screen::setups::SETUP_TIMINGS` and `OBSERVE_ONLY`. Rule
//! `scan-setups.2026-10-11.3` (STR-31, `plan/impl/STR-31-setups.md` §0, §7) lists
//! `D3_DOWNTREND_SUPPORT_LADDER` on T4 and takes `C5_H2_PULLBACK` out of observe-only: one fired
//! tag and two shaped tags more (64 → 67 in the two setup families), hence rule
//! `candidate-tags.2026-10-11.1`. Rule `scan-setups.2026-10-11.4` keeps the 67 tags and changes
//! what they mean (the setups' definitions), hence `candidate-tags.2026-10-11.2`. Rule
//! `scan-setups.2026-10-12.5` moves only the zone setups' invalidation, which no tag reads (which
//! pairs fire and are shaped is unchanged), so the tag rule stays. Rules
//! `scan-setups.2026-10-13.6` (the A3 bases from the ATR zigzag) and `.7` (review A A1-1..3: no
//! setup on a bar whose low reached `H`, E1's spring low through the judged bar, swing lows of
//! the whole series' zigzag) change which pairs fire and what they mean, hence
//! `candidate-tags.2026-10-13.1` — one step for both, a meaning group apart from `.5`'s rows
//! (`stock-analysis` `tag_edge`: a row of another tag rule loses its setup-family tags). The tags stay
//! weight 0 here; the setup packages trade on the `STRUCTURE.SETUPS` fact, not on this record.
//! Rule `scan-setups.2026-10-18.8` (`plan/impl/FLOW-1018.md` §1-2) appends five pairs (C7, C8, D4,
//! E5, F4): one fired and one shaped tag each more (67 → 77), hence `candidate-tags.2026-10-18.1`
//! — the 33 older pairs keep `.7`'s meaning, but a row of the earlier rule never judged the five,
//! so the two are not pooled.
//!
//! # Selection quality (weight 0)
//!
//! The §3-2a selection-quality axis (owner approval 2026-10-07) is recorded the same way, so tag
//! edge measures its two rules among the runner's candidates before any weight (§11 promotion,
//! then a Shadow re-measure): no discovery, gate, grade, rank or size reads it.
//! `SELECT_QUALITY_TREND_CASH` = rule ⓐ (`near_high + trend_tpl + cash_quality`, top 10 %) is 1,
//! `SELECT_QUALITY_HIGH_VALUE` = rule ⓑ (`near_high + earn_yield`, top 10 %) is 1, each on the
//! screen's as-of session. A rule the producer left `MISSING` (outside the population, no annual
//! statement, its financial input missing) is undecided, never absent. `SELECT_QUALITY_JUDGED` is
//! the gate the measurement needs (as `SCAN_SETUP_SCANNED` is for the setups): present = the
//! producer's run for that session holds the instrument, so a rule tag's absence on such a row is
//! a decided 0; a row without it (stale, not produced, unresolved, US — the axis is KR only)
//! leaves all three undecided, and a row recorded before the axis existed has none of them.
//!
//! # Supply flow (weight 0)
//!
//! The two `scrin_flow` input tags (owner decision 2026-10-07: measure them) are recorded from the
//! screen's input tags, as the short-surge tags are, and no screener gate or grade axis reads them
//! through this record. `SUPPLY_FLOW_JUDGED` is their gate (as `SELECT_QUALITY_JUDGED` is for the
//! selection rules): present = both tags were decided for the screen's session, so an absent tag
//! on such a row is a decided 0; a row without it (a tag undecided, US — the variant is KR only —
//! or a row recorded before rule `.2`) leaves the family out of both measurement arms.
//!
//! # Fundamentals (weight 0)
//!
//! The two `scrin_fund` input tags (owner decision 2026-10-08, "태그 엣지 측정 대상에
//! FUND_QUALITY_STRONG·SUE_EARNINGS_PREMIUM 추가 — 측정만, 가중 0") are recorded from the
//! screen's input tags as the supply-flow tags are; the `FUND_QUALITY_STRONG` screener and the
//! grade read the same input as before, and nothing reads it through this record. Unlike the
//! supply-flow pair the two go undecided one by one — the Piotroski score without enough
//! evaluable criteria, the SUE without consecutive annual EPS — so their gate
//! `FUNDAMENTALS_JUDGED` is present when **either** was decided for the screen's session (the
//! producer judged the name), and each tag's own undecided entry keeps that tag out of both
//! measurement arms (tag edge's per-tag `judged_for`, as for the selection rules). A row
//! without the gate (neither decided, not produced, or recorded before rule `2026-10-08.1`)
//! leaves the family out of both arms. Both markets: the runner adopts `scrin_fund` for KR and
//! US (`stock_host` `runner_inputs::SCREEN_TAGS`).
//!
//! # D3 filter (weight 0)
//!
//! The D3 filter of `docs/research/2026-10-12-d3-filter-forward/PREREGISTRATION.md` (S1 hypothesis:
//! a three-year drawdown at or below −54.3 % **or** an annual operating loss — supports of such names
//! broke more often) is recorded so its forward test can read it among the runner's candidates.
//! Observation only (lead 97 SB-16, owner decision a pending): no discovery, gate, grade, rank or
//! size reads it — the D3 package trades as before. It is an instrument fact, so every candidate
//! carries it (the D3 measurement selects the D3 candidates by their scope, and the other setups get
//! the same fact for free). `D3_FILTER_HIT` = the producer's `d3f_hit` is 1; `D3_FILTER_DD756_DEEP`
//! = `dd756` ≤ −0.543; `D3_FILTER_OPERATING_LOSS` = `op_profit_pos` is 0. `D3_FILTER_JUDGED` is the
//! family's gate: present = `d3f_hit` was decided for the screen's session; each leg undecided by
//! itself stays undecided. A run before the producer had the fields (rule `screen-inputs.2026-10-09.1`
//! and older) leaves the family undecided, as an unknown selection reading does.
//!
//! The tag strings are the legacy `engine_votes` strings where the legacy had
//! the same tag (`LEVEL_CONFLUENCE_<n>` included), so a reader of both sees one
//! vocabulary. `PLAYBOOK_SCORE` is left out on purpose: it reads the
//! scenario's trigger, which a candidate does not have at discovery.
//!
//! # Present, undecided, absent
//!
//! A tag is **present** (decided and emitted), **undecided** (an input the
//! producer needs is not knowable — an RS cross-section without its pool, an
//! engine layer short of history) or absent. The record lists the first two;
//! a measurement must not read an undecided tag as absent.
//!
//! # The record (`candidate_tags.v1`)
//!
//! [`CandidateTagsDoc`] is one row of `runtime.sqlite` `candidate_tag`
//! (generation 15), written once per candidate by the runner's display pass
//! and never read by a decision. `screened_at_ns` is the instant the screen was
//! computed at — every input it read was knowable then — so a forward
//! measurement anchored there cannot see the future.

use std::sync::LazyLock;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_data::quant::candidate_grade::GradeAxis;
use stock_data::screen::confluence::candidate_types;
use stock_data::screen::screeners::{
    ALL_SCREENERS, SCREENER_TAGS, ScreenerVerdict, TagState, evaluate_in,
};
use stock_data::screen::setups::{OBSERVE_ONLY, SETUP_TIMINGS, Timing};
use stock_data::screen::trend_state::TrendState;
use stock_data::screen::trend_template::TrendTemplateGrade;
use stock_domain::family::Family;

use crate::candidate_grade::{
    AxisOutcome, ENGINE_TAGS, ScreenFacts, TAG_COUNTER_TREND_LEADER, TAG_SECTOR_LEADING,
    ZoneReading, grade_candidate,
};

/// Document schema of one row.
pub const CANDIDATE_TAGS_SCHEMA: &str = "candidate_tags.v1";
/// Identity of the tag assembly above; a change of what a tag means moves it.
/// `2026-10-06.2`: the scan setup tags (module doc, "Scan setups"); `2026-10-07.1`: the
/// selection-quality tags (module doc, "Selection quality"); `2026-10-07.2`: the supply-flow
/// tags; `2026-10-08.1`: the fundamentals tags (module doc, "Fundamentals"); `2026-10-11.1`:
/// the setup vocabulary of rule `scan-setups.2026-10-11.3` — `D3_DOWNTREND_SUPPORT_LADDER`
/// listed, `C5_H2_PULLBACK` shaped (module doc, "Scan setups"); `2026-10-11.2`: rule
/// `scan-setups.2026-10-11.4` — the same tags, new meanings (the setups' gates, lines and
/// proximity bounds; `docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md`);
/// `2026-10-12.1`: the D3 filter tags (module doc, "D3 filter") — no existing tag changes meaning,
/// so the setup tags keep the meaning of `2026-10-11.2` ([`setup_meaning`]).
/// `2026-10-13.1`: rules `scan-setups.2026-10-13.6` and `.7` — the same tags, the A3 bases and
/// review A's A1-1..3 definitions (module doc, "Scan setups"). `2026-10-18.1`: rule
/// `scan-setups.2026-10-18.8` — five pairs' tags appended (module doc, "Scan setups").
pub const CANDIDATE_TAGS_RULE: &str = "candidate-tags.2026-10-18.1";

/// The setup-rule meaning the setup tags of a candidate-tags `rule` carry — two rules with the same
/// meaning record the same setup tags, so a measurement may pool their rows (`tag_edge`
/// `judged_tags`). `None` = a rule this build does not know.
///
/// An explicit list (lead 97, SB-16): a rule it does not name has no meaning and never pools —
/// a new candidate-tags rule is added here only after checking that its setup tags mean what an
/// earlier rule's do.
pub fn setup_meaning(rule: &str) -> Option<&'static str> {
    match rule {
        "candidate-tags.2026-10-11.2" | "candidate-tags.2026-10-12.1" => {
            Some("scan-setups.2026-10-11.4")
        }
        "candidate-tags.2026-10-11.1" => Some("scan-setups.2026-10-11.3"),
        // `.6`/`.7` (the A3 bases, review A A1-1..3) change what the setup tags mean: never pooled
        // with the rules above.
        "candidate-tags.2026-10-13.1" => Some("scan-setups.2026-10-13.7"),
        // `.8` appends five pairs: the older rows never judged them, so no pooling.
        "candidate-tags.2026-10-18.1" => Some("scan-setups.2026-10-18.8"),
        _ => None,
    }
}
/// The prefix of the support-confluence corroboration tags.
pub const LEVEL_CONFLUENCE_PREFIX: &str = "LEVEL_CONFLUENCE_";
/// Family of a `LEVEL_CONFLUENCE_<n>` tag.
pub const LEVEL_CONFLUENCE_FAMILY: &str = "level_confluence";
/// Family of a string no producer here emits.
pub const UNREGISTERED: &str = "unregistered";

/// The four grade axes recorded as tags (module doc).
pub const TAGGED_GRADE_AXES: [GradeAxis; 4] = [
    GradeAxis::ScreenerHit,
    GradeAxis::CandidateTypes,
    GradeAxis::SupportConfluence,
    GradeAxis::Leadership,
];

/// The short-surge tags of `plan/DAT.md` DAT-27 (the KRX balance rule and its
/// KIS lending proxy), recorded so tag edge measures them side by side. They
/// come from the screen's input tags; no screener gate or grade axis reads them.
pub const SHORT_FLOW_TAGS: [&str; 2] = [
    stock_data::screen::screeners::tags::SHORT_SURGE_RISK,
    stock_data::screen::screeners::tags::SHORT_SURGE_PROXY,
];

/// Family of the supply-flow tags (module doc, "Supply flow").
pub const SUPPLY_FLOW_FAMILY: &str = "supply_flow";
/// Present = both supply-flow tags were decided for the screen's session.
pub const SUPPLY_FLOW_JUDGED: &str = "SUPPLY_FLOW_JUDGED";
/// The `scrin_flow` input tags recorded for tag edge (module doc, "Supply flow").
pub const SUPPLY_FLOW_TAGS: [&str; 2] = [
    stock_data::screen::screeners::tags::SUPPLY_STREAK,
    stock_data::screen::screeners::tags::SUPPLY_ACCEL,
];

/// Family of the fundamentals tags (module doc, "Fundamentals").
pub const FUNDAMENTALS_FAMILY: &str = "fundamentals";
/// Present = either fundamentals tag was decided for the screen's session.
pub const FUNDAMENTALS_JUDGED: &str = "FUNDAMENTALS_JUDGED";
/// The `scrin_fund` input tags recorded for tag edge (module doc, "Fundamentals").
pub const FUNDAMENTALS_TAGS: [&str; 2] = [
    stock_data::screen::screeners::tags::FUND_QUALITY_STRONG,
    stock_data::screen::screeners::tags::SUE_PREMIUM,
];

/// Family of `SCAN_SETUP_SCANNED` and the fired setup tags (module doc, "Scan setups").
pub const SCAN_SETUP_FAMILY: &str = "scan_setup";
/// Family of the candidate-shaped setup tags.
pub const SCAN_SETUP_SHAPED_FAMILY: &str = "scan_setup_shaped";
/// Present = the setup facts judged the instrument on the screen's as-of session.
pub const SCAN_SETUP_SCANNED: &str = "SCAN_SETUP_SCANNED";

/// Family of the selection-quality tags (module doc, "Selection quality").
pub const SELECT_QUALITY_FAMILY: &str = "select_quality";
/// Present = the selection-quality run of the screen's as-of session holds the instrument.
pub const SELECT_QUALITY_JUDGED: &str = "SELECT_QUALITY_JUDGED";
/// Rule ⓐ (`scrin_select__rule_a_trend_cash` = 1).
pub const SELECT_QUALITY_TREND_CASH: &str = "SELECT_QUALITY_TREND_CASH";
/// Rule ⓑ (`scrin_select__rule_b_high_value` = 1).
pub const SELECT_QUALITY_HIGH_VALUE: &str = "SELECT_QUALITY_HIGH_VALUE";
/// The family's tags, in registry order.
pub const SELECT_QUALITY_TAGS: [&str; 3] = [
    SELECT_QUALITY_JUDGED,
    SELECT_QUALITY_TREND_CASH,
    SELECT_QUALITY_HIGH_VALUE,
];

/// Family of the D3 filter tags (module doc, "D3 filter").
pub const D3_FILTER_FAMILY: &str = "d3_filter";
/// Present = the D3 filter (`scrin_select__d3f_hit`) was decided for the screen's session.
pub const D3_FILTER_JUDGED: &str = "D3_FILTER_JUDGED";
/// `scrin_select__d3f_hit` = 1.
pub const D3_FILTER_HIT: &str = "D3_FILTER_HIT";
/// `scrin_select__dd756` ≤ −0.543.
pub const D3_FILTER_DD756_DEEP: &str = "D3_FILTER_DD756_DEEP";
/// `scrin_select__op_profit_pos` = 0.
pub const D3_FILTER_OPERATING_LOSS: &str = "D3_FILTER_OPERATING_LOSS";
/// The family's tags, in registry order.
pub const D3_FILTER_TAGS: [&str; 4] = [
    D3_FILTER_JUDGED,
    D3_FILTER_HIT,
    D3_FILTER_DD756_DEEP,
    D3_FILTER_OPERATING_LOSS,
];

/// The D3 filter as the runner read it from the selection run (module doc, "D3 filter"): each
/// part decided or `None` (the producer left it `MISSING`, or the run predates the fields).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3Filter {
    /// `d3f_hit`.
    pub hit: Option<bool>,
    /// `dd756` ≤ −0.543.
    pub dd756_deep: Option<bool>,
    /// `op_profit_pos` = 0.
    pub operating_loss: Option<bool>,
}

/// The selection-quality axis of one instrument as the runner read it for one screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectReading {
    /// The run of `session` holds the instrument: each rule decided (1 → `true`, 0 → `false`) or
    /// `None` = the producer left it `MISSING`; the same run's D3 filter.
    Judged {
        session: NaiveDate,
        rule_a: Option<bool>,
        rule_b: Option<bool>,
        d3f: D3Filter,
    },
    /// Not produced, stale, unresolved, not a KR instrument — and why. Never "no rule".
    Unknown(String),
}

/// The tags of a selection-quality reading (module doc, "Selection quality").
pub fn select_tags(reading: &SelectReading) -> ScreenTags {
    let mut tags = ScreenTags::default();
    match reading {
        SelectReading::Unknown(_) => {
            tags.undecided
                .extend(SELECT_QUALITY_TAGS.iter().map(|t| (*t).to_owned()));
        }
        SelectReading::Judged { rule_a, rule_b, .. } => {
            tags.present.push(SELECT_QUALITY_JUDGED.to_owned());
            for (rule, tag) in [
                (rule_a, SELECT_QUALITY_TREND_CASH),
                (rule_b, SELECT_QUALITY_HIGH_VALUE),
            ] {
                match rule {
                    Some(true) => tags.present.push(tag.to_owned()),
                    Some(false) => {}
                    None => tags.undecided.push(tag.to_owned()),
                }
            }
        }
    }
    tags.normalize();
    tags
}

/// The D3 filter tags of a selection reading (module doc, "D3 filter").
pub fn d3_filter_tags(reading: &SelectReading) -> ScreenTags {
    let mut tags = ScreenTags::default();
    match reading {
        SelectReading::Unknown(_) => {
            tags.undecided
                .extend(D3_FILTER_TAGS.iter().map(|t| (*t).to_owned()));
        }
        SelectReading::Judged { d3f, .. } => {
            match d3f.hit {
                Some(hit) => {
                    tags.present.push(D3_FILTER_JUDGED.to_owned());
                    if hit {
                        tags.present.push(D3_FILTER_HIT.to_owned());
                    }
                }
                None => {
                    tags.undecided.push(D3_FILTER_JUDGED.to_owned());
                    tags.undecided.push(D3_FILTER_HIT.to_owned());
                }
            }
            for (part, tag) in [
                (d3f.dd756_deep, D3_FILTER_DD756_DEEP),
                (d3f.operating_loss, D3_FILTER_OPERATING_LOSS),
            ] {
                match part {
                    Some(true) => tags.present.push(tag.to_owned()),
                    Some(false) => {}
                    None => tags.undecided.push(tag.to_owned()),
                }
            }
        }
    }
    tags.normalize();
    tags
}

/// The tags of one [`SETUP_TIMINGS`] pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupTagNames {
    pub setup: &'static str,
    pub timing: Timing,
    /// `SETUP_<setup>_<Tn>`.
    pub fired: &'static str,
    /// `SETUP_<setup>_<Tn>_SHAPED`; `None` for an observe-only setup.
    pub shaped: Option<&'static str>,
}

static SETUP_TAG_NAMES: LazyLock<Vec<SetupTagNames>> = LazyLock::new(|| {
    let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
    SETUP_TIMINGS
        .iter()
        .map(|&(setup, timing)| {
            let fired = leak(format!("SETUP_{setup}_{}", timing.short()));
            SetupTagNames {
                setup,
                timing,
                fired,
                shaped: (!OBSERVE_ONLY.contains(&setup)).then(|| leak(format!("{fired}_SHAPED"))),
            }
        })
        .collect()
});

/// Every setup pair's tags, in [`SETUP_TIMINGS`] order (built once).
pub fn setup_tag_names() -> &'static [SetupTagNames] {
    &SETUP_TAG_NAMES
}

/// One setup that fired on the as-of session, as the runner read its §19 flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupFired {
    /// A [`SETUP_TIMINGS`] pair.
    pub setup: &'static str,
    pub timing: Timing,
    /// `bucket` = 1 (READY).
    pub ready: bool,
    /// Within the timing's reach of the entry line (owner decision ①, 0.5 ATR).
    pub proximity_ok: bool,
    /// Weight 0 (owner decision ②).
    pub observe_only: bool,
}

impl SetupFired {
    /// The §19 consumer boundary: READY ∧ `proximity_ok` ∧ not `observe_only`. Recorded, never
    /// acted on (module doc, "Scan setups").
    pub fn candidate_shaped(&self) -> bool {
        self.ready && self.proximity_ok && !self.observe_only
    }
}

/// The scan setup facts of one instrument as the runner read them for one screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupReading {
    /// Judged on `as_of`; `fired` empty = judged, nothing fired.
    Scanned {
        as_of: NaiveDate,
        fired: Vec<SetupFired>,
    },
    /// Not judged, stale, `MISSING`, unresolved — and why. Never "no setup".
    Unknown(String),
}

/// The tags of a setup reading (module doc, "Scan setups").
pub fn setup_tags(reading: &SetupReading) -> ScreenTags {
    let names = setup_tag_names();
    let mut tags = ScreenTags::default();
    match reading {
        SetupReading::Unknown(_) => {
            tags.undecided.push(SCAN_SETUP_SCANNED.to_owned());
            for name in names {
                tags.undecided.push(name.fired.to_owned());
                tags.undecided.extend(name.shaped.map(str::to_owned));
            }
        }
        SetupReading::Scanned { fired, .. } => {
            tags.present.push(SCAN_SETUP_SCANNED.to_owned());
            for hit in fired {
                let Some(name) = names
                    .iter()
                    .find(|n| n.setup == hit.setup && n.timing == hit.timing)
                else {
                    continue; // a SetupFired names a listed pair by construction
                };
                tags.present.push(name.fired.to_owned());
                if hit.candidate_shaped()
                    && let Some(shaped) = name.shaped
                {
                    tags.present.push(shaped.to_owned());
                }
            }
        }
    }
    tags.normalize();
    tags
}

/// The candidate types `candidate_types` can return.
pub const CANDIDATE_TYPE_TAGS: [&str; 4] = [
    "SWING_BREAKOUT",
    "SWING_PULLBACK",
    "GAP_FOLLOW",
    "EVENT_DRIVEN",
];

/// The family of each engine tag, in [`ENGINE_TAGS`] order.
const ENGINE_FAMILIES: [&str; 15] = [
    "chart_pattern",     // VCP_DETECTED
    "chart_pattern",     // CUP_HANDLE_DETECTED
    "breakout_volume",   // MOMENTUM_52W_BREAKOUT_DETECTED
    "breakout_volume",   // VOLUME_DRYUP_PULLBACK_DETECTED
    "breakout_volume",   // VOLUME_MONEY_SURGE_DETECTED
    "reversal_candle",   // REVERSAL_CANDLE_CONFIRMED
    "overhead_supply",   // OVERHEAD_SUPPLY_HEAVY
    "overhead_supply",   // OVERHEAD_SUPPLY_LIGHT
    "overhead_supply",   // OVERHEAD_SUPPLY_CLEAR
    "limit_up",          // LIMIT_UP_NEAR
    "limit_up",          // LIMIT_UP_MID
    "limit_up",          // LIMIT_UP_FAR
    "momentum_pullback", // MPL_T1_DETECTED
    "momentum_pullback", // MPL_T2_DETECTED
    "momentum_pullback", // MPL_T3_DETECTED
];

/// The fixed vocabulary, `(tag, family)` in family order — the measurement
/// family the tag-edge stratified layer tests (every tag whose value varies
/// between instruments on one day). `LEVEL_CONFLUENCE_<n>` is open-ended and
/// not listed (its family is [`family_of`]'s prefix rule).
pub fn registry() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&'static str, &'static str)> = Vec::with_capacity(64);
    for grade in [
        TrendTemplateGrade::Pass,
        TrendTemplateGrade::Near,
        TrendTemplateGrade::Fail,
    ] {
        out.push((grade.tag(), "trend_template"));
    }
    for state in [
        TrendState::Uptrend,
        TrendState::Downtrend,
        TrendState::Sideways,
    ] {
        out.push((state.tag(), "trend_state"));
    }
    out.push((stock_data::screen::rs_rating::TAG_RS_LEADER, "momentum"));
    out.push((TAG_COUNTER_TREND_LEADER, "momentum"));
    out.push((TAG_SECTOR_LEADING, "momentum"));
    for (tag, family) in ENGINE_TAGS.iter().zip(ENGINE_FAMILIES) {
        out.push((tag, family));
    }
    out.push((
        stock_data::screen::screeners::tags::CLOSE_STRONG,
        "close_strength",
    ));
    for tag in SHORT_FLOW_TAGS {
        out.push((tag, "short_flow"));
    }
    for tag in SCREENER_TAGS {
        out.push((tag, "screener"));
    }
    for tag in CANDIDATE_TYPE_TAGS {
        out.push((tag, "candidate_type"));
    }
    for axis in TAGGED_GRADE_AXES {
        out.push((axis.code(), "grade_axis"));
    }
    for family in Family::ALL {
        out.push((family.code(), "family"));
    }
    out.push((SCAN_SETUP_SCANNED, SCAN_SETUP_FAMILY));
    for name in setup_tag_names() {
        out.push((name.fired, SCAN_SETUP_FAMILY));
    }
    for name in setup_tag_names() {
        if let Some(shaped) = name.shaped {
            out.push((shaped, SCAN_SETUP_SHAPED_FAMILY));
        }
    }
    for tag in SELECT_QUALITY_TAGS {
        out.push((tag, SELECT_QUALITY_FAMILY));
    }
    out.push((SUPPLY_FLOW_JUDGED, SUPPLY_FLOW_FAMILY));
    for tag in SUPPLY_FLOW_TAGS {
        out.push((tag, SUPPLY_FLOW_FAMILY));
    }
    out.push((FUNDAMENTALS_JUDGED, FUNDAMENTALS_FAMILY));
    for tag in FUNDAMENTALS_TAGS {
        out.push((tag, FUNDAMENTALS_FAMILY));
    }
    for tag in D3_FILTER_TAGS {
        out.push((tag, D3_FILTER_FAMILY));
    }
    out
}

/// The family of `tag`: the registry's, the `LEVEL_CONFLUENCE_` prefix rule,
/// else [`UNREGISTERED`].
pub fn family_of(tag: &str) -> &'static str {
    if let Some((_, family)) = registry().into_iter().find(|(t, _)| *t == tag) {
        return family;
    }
    // `LEVEL_CONFLUENCE_<n>`, or the bare prefix when the confluence is undecided.
    if tag
        .strip_prefix(LEVEL_CONFLUENCE_PREFIX)
        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
    {
        return LEVEL_CONFLUENCE_FAMILY;
    }
    UNREGISTERED
}

/// What one screen decided (module doc): tags present and undecided, each
/// sorted and without repeats.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenTags {
    pub present: Vec<String>,
    pub undecided: Vec<String>,
}

impl ScreenTags {
    /// Both lists sorted, without repeats.
    fn normalize(&mut self) {
        self.present.sort_unstable();
        self.present.dedup();
        self.undecided.sort_unstable();
        self.undecided.dedup();
    }

    /// `self` with `other`'s tags added (the setup tags beside a screen's).
    pub fn merge(&mut self, other: ScreenTags) {
        self.present.extend(other.present);
        self.undecided.extend(other.undecided);
        self.normalize();
    }
}

/// The tags of `screen` (and the instrument's `family`, when the planner has
/// classified it at or before the screen's instant).
pub fn screen_tags(screen: &ScreenFacts, family: Option<Family>) -> ScreenTags {
    let mut present: Vec<String> = Vec::new();
    let mut undecided: Vec<String> = Vec::new();
    let book = screen.tags();
    // The screen's own tags: every registered one the book holds a verdict on.
    let mut screen_vocab: Vec<&str> = Vec::new();
    for grade in [
        TrendTemplateGrade::Pass,
        TrendTemplateGrade::Near,
        TrendTemplateGrade::Fail,
    ] {
        screen_vocab.push(grade.tag());
    }
    for state in [
        TrendState::Uptrend,
        TrendState::Downtrend,
        TrendState::Sideways,
    ] {
        screen_vocab.push(state.tag());
    }
    screen_vocab.extend([
        stock_data::screen::rs_rating::TAG_RS_LEADER,
        TAG_COUNTER_TREND_LEADER,
        TAG_SECTOR_LEADING,
    ]);
    screen_vocab.extend(ENGINE_TAGS);
    screen_vocab.push(stock_data::screen::screeners::tags::CLOSE_STRONG);
    screen_vocab.extend(SHORT_FLOW_TAGS);
    screen_vocab.extend(SUPPLY_FLOW_TAGS);
    screen_vocab.extend(FUNDAMENTALS_TAGS);
    for tag in screen_vocab {
        match book.state(tag) {
            TagState::Present => present.push(tag.to_owned()),
            TagState::Unknown => undecided.push(tag.to_owned()),
            TagState::Absent => {}
        }
    }
    // The supply-flow gate (module doc, "Supply flow"): both tags decided.
    if SUPPLY_FLOW_TAGS
        .iter()
        .all(|tag| !matches!(book.state(tag), TagState::Unknown))
    {
        present.push(SUPPLY_FLOW_JUDGED.to_owned());
    } else {
        undecided.push(SUPPLY_FLOW_JUDGED.to_owned());
    }
    // The fundamentals gate (module doc, "Fundamentals"): either tag decided.
    if FUNDAMENTALS_TAGS
        .iter()
        .any(|tag| !matches!(book.state(tag), TagState::Unknown))
    {
        present.push(FUNDAMENTALS_JUDGED.to_owned());
    } else {
        undecided.push(FUNDAMENTALS_JUDGED.to_owned());
    }
    // The support confluence, with its corroboration count as the legacy wrote it.
    match screen.engines.as_ref().map(|engines| engines.support_zone) {
        Some(ZoneReading::Decided { zone: Some(zone) }) => {
            present.push(format!("{LEVEL_CONFLUENCE_PREFIX}{}", zone.count));
        }
        Some(ZoneReading::Decided { zone: None }) => {}
        Some(ZoneReading::Undecided) | None => {
            undecided.push(LEVEL_CONFLUENCE_PREFIX.to_owned());
        }
    }
    // The screeners, where the market runs the layer.
    if screen.screener_layer {
        for spec in ALL_SCREENERS {
            match evaluate_in(&spec, &book, &screen.context) {
                ScreenerVerdict::Match => present.push(spec.tag.to_owned()),
                ScreenerVerdict::Undecided { .. } => undecided.push(spec.tag.to_owned()),
                ScreenerVerdict::DiedAt { .. } => {}
            }
        }
    }
    // The candidate types of the scan bar.
    match &screen.scan {
        Some(scan) => present.extend(candidate_types(scan).into_iter().map(str::to_owned)),
        None => undecided.extend(CANDIDATE_TYPE_TAGS.iter().map(|t| (*t).to_owned())),
    }
    // The grade axes that do not read the trigger.
    let report = grade_candidate(screen, None, None);
    for axis in TAGGED_GRADE_AXES {
        if report.axes_hit.contains(&axis) {
            present.push(axis.code().to_owned());
        } else if report
            .axes_missing
            .iter()
            .any(|m| m.axis == axis && m.outcome == AxisOutcome::Undecided)
        {
            undecided.push(axis.code().to_owned());
        }
    }
    if let Some(family) = family {
        present.push(family.code().to_owned());
    } else {
        undecided.extend(Family::ALL.iter().map(|f| f.code().to_owned()));
    }
    present.sort_unstable();
    present.dedup();
    undecided.sort_unstable();
    undecided.dedup();
    ScreenTags { present, undecided }
}

/// Why a candidate's row carries no tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TagStatus {
    /// The screen was computed on the session the candidate was discovered on.
    Tagged,
    /// A later daily session became knowable before the screen could be
    /// computed: the screen at hand describes another session, so none is
    /// recorded.
    SessionPassed,
    /// No screen: no knowable completed daily bar, or a market the runner
    /// cannot place the instrument in.
    NoScreen,
}

impl TagStatus {
    /// Every status, in code order.
    pub const ALL: [TagStatus; 3] = [
        TagStatus::Tagged,
        TagStatus::SessionPassed,
        TagStatus::NoScreen,
    ];

    /// Stable code (the table's CHECK list).
    pub const fn code(self) -> &'static str {
        match self {
            TagStatus::Tagged => "TAGGED",
            TagStatus::SessionPassed => "SESSION_PASSED",
            TagStatus::NoScreen => "NO_SCREEN",
        }
    }

    /// The status of a code.
    pub fn from_code(code: &str) -> Option<TagStatus> {
        TagStatus::ALL.into_iter().find(|s| s.code() == code)
    }
}

/// One tag and its family.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagEntry {
    pub tag: String,
    pub family: String,
}

impl TagEntry {
    fn of(tag: &str) -> TagEntry {
        TagEntry {
            tag: tag.to_owned(),
            family: family_of(tag).to_owned(),
        }
    }
}

/// One `candidate_tag` row (`candidate_tags.v1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateTagsDoc {
    pub schema: String,
    pub rule: String,
    pub candidate_id: String,
    pub instrument_id: String,
    pub market: String,
    pub strategy_id: String,
    /// The candidate's discovery instant.
    pub decided_at_ns: i64,
    /// The instant the screen was computed at (≥ the discovery).
    pub screened_at_ns: i64,
    pub status: TagStatus,
    /// The completed daily bar the screen is as of (its session label).
    pub as_of_bar_ns: Option<i64>,
    pub tags: Vec<TagEntry>,
    pub undecided: Vec<TagEntry>,
    /// Why there are no tags (`SESSION_PASSED`, `NO_SCREEN`).
    pub why: Option<String>,
}

impl CandidateTagsDoc {
    /// A `TAGGED` row.
    #[allow(clippy::too_many_arguments)]
    pub fn tagged(
        candidate_id: &str,
        instrument_id: &str,
        market: &str,
        strategy_id: &str,
        decided_at_ns: i64,
        screened_at_ns: i64,
        as_of_bar_ns: i64,
        tags: &ScreenTags,
    ) -> CandidateTagsDoc {
        CandidateTagsDoc {
            schema: CANDIDATE_TAGS_SCHEMA.to_owned(),
            rule: CANDIDATE_TAGS_RULE.to_owned(),
            candidate_id: candidate_id.to_owned(),
            instrument_id: instrument_id.to_owned(),
            market: market.to_owned(),
            strategy_id: strategy_id.to_owned(),
            decided_at_ns,
            screened_at_ns,
            status: TagStatus::Tagged,
            as_of_bar_ns: Some(as_of_bar_ns),
            tags: tags.present.iter().map(|t| TagEntry::of(t)).collect(),
            undecided: tags.undecided.iter().map(|t| TagEntry::of(t)).collect(),
            why: None,
        }
    }

    /// A row without tags, and why.
    #[allow(clippy::too_many_arguments)]
    pub fn untagged(
        candidate_id: &str,
        instrument_id: &str,
        market: &str,
        strategy_id: &str,
        decided_at_ns: i64,
        screened_at_ns: i64,
        status: TagStatus,
        as_of_bar_ns: Option<i64>,
        why: impl Into<String>,
    ) -> CandidateTagsDoc {
        CandidateTagsDoc {
            schema: CANDIDATE_TAGS_SCHEMA.to_owned(),
            rule: CANDIDATE_TAGS_RULE.to_owned(),
            candidate_id: candidate_id.to_owned(),
            instrument_id: instrument_id.to_owned(),
            market: market.to_owned(),
            strategy_id: strategy_id.to_owned(),
            decided_at_ns,
            screened_at_ns,
            status,
            as_of_bar_ns,
            tags: Vec::new(),
            undecided: Vec::new(),
            why: Some(why.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_names_each_tag_once() {
        let reg = registry();
        let mut tags: Vec<&str> = reg.iter().map(|(t, _)| *t).collect();
        let n = tags.len();
        tags.sort_unstable();
        tags.dedup();
        assert_eq!(tags.len(), n, "a tag is listed twice");
        // The two setup families follow `SETUP_TIMINGS` and `OBSERVE_ONLY` (module doc).
        let pairs = SETUP_TIMINGS.len();
        let shaped = SETUP_TIMINGS
            .iter()
            .filter(|(setup, _)| !OBSERVE_ONLY.contains(setup))
            .count();
        assert_eq!(
            n,
            3 + 3 + 3 + 15 + 1 + 2 + 13 + 4 + 4 + 9 + 1 + pairs + shaped + 3 + 3 + 3 + 4
        );
    }

    /// Judged: the gate present, a rule at 1 present, at 0 absent, `MISSING` undecided; unknown
    /// leaves all three undecided, none absent; the family is its own.
    #[test]
    fn select_readings_become_tags() {
        let session = NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
        let a_only = select_tags(&SelectReading::Judged {
            session,
            rule_a: Some(true),
            rule_b: Some(false),
            d3f: D3Filter::default(),
        });
        assert_eq!(
            a_only.present,
            vec![SELECT_QUALITY_JUDGED, SELECT_QUALITY_TREND_CASH]
        );
        assert!(a_only.undecided.is_empty());

        let missing = select_tags(&SelectReading::Judged {
            session,
            rule_a: None,
            rule_b: Some(true),
            d3f: D3Filter::default(),
        });
        assert_eq!(
            missing.present,
            vec![SELECT_QUALITY_HIGH_VALUE, SELECT_QUALITY_JUDGED]
        );
        assert_eq!(missing.undecided, vec![SELECT_QUALITY_TREND_CASH]);

        let unknown = select_tags(&SelectReading::Unknown("stale".into()));
        assert!(unknown.present.is_empty());
        assert_eq!(unknown.undecided.len(), 3);

        for tag in SELECT_QUALITY_TAGS {
            assert_eq!(family_of(tag), SELECT_QUALITY_FAMILY, "{tag}");
        }
        assert_ne!(SELECT_QUALITY_FAMILY, SCAN_SETUP_FAMILY);
    }

    /// The D3 filter: decided `hit` = the gate (and `HIT` when true), each leg its own; an
    /// undecided `hit` leaves the gate and `HIT` undecided; unknown leaves all four undecided; a run
    /// before the fields (all `None`) is undecided too, never clear. The family is its own.
    #[test]
    fn d3_filter_readings_become_tags() {
        let session = NaiveDate::from_ymd_opt(2026, 10, 13).unwrap();
        let judged = |d3f: D3Filter| SelectReading::Judged {
            session,
            rule_a: None,
            rule_b: None,
            d3f,
        };
        let hit = d3_filter_tags(&judged(D3Filter {
            hit: Some(true),
            dd756_deep: Some(false),
            operating_loss: Some(true),
        }));
        assert_eq!(
            hit.present,
            vec![D3_FILTER_HIT, D3_FILTER_JUDGED, D3_FILTER_OPERATING_LOSS]
        );
        assert!(hit.undecided.is_empty());

        let clear = d3_filter_tags(&judged(D3Filter {
            hit: Some(false),
            dd756_deep: Some(false),
            operating_loss: Some(false),
        }));
        assert_eq!(clear.present, vec![D3_FILTER_JUDGED]);

        let deep_only = d3_filter_tags(&judged(D3Filter {
            hit: Some(true),
            dd756_deep: Some(true),
            operating_loss: None,
        }));
        assert_eq!(
            deep_only.present,
            vec![D3_FILTER_DD756_DEEP, D3_FILTER_HIT, D3_FILTER_JUDGED]
        );
        assert_eq!(deep_only.undecided, vec![D3_FILTER_OPERATING_LOSS]);

        let before = d3_filter_tags(&judged(D3Filter::default()));
        assert!(before.present.is_empty());
        assert_eq!(before.undecided.len(), 4);

        let unknown = d3_filter_tags(&SelectReading::Unknown("stale".into()));
        assert!(unknown.present.is_empty());
        assert_eq!(unknown.undecided.len(), 4);

        for tag in D3_FILTER_TAGS {
            assert_eq!(family_of(tag), D3_FILTER_FAMILY, "{tag}");
        }
        // The selection tags do not move with the filter.
        assert_eq!(
            select_tags(&judged(D3Filter::default())).present,
            vec![SELECT_QUALITY_JUDGED]
        );
    }

    /// The setup tags keep their meaning from `2026-10-11.2` to this rule (the D3 filter adds tags,
    /// changes none), and an unknown rule has none.
    #[test]
    fn the_setup_meaning_carries_over_the_d3_filter_rule() {
        // The D3 filter rule (`2026-10-12.1`) carries `.2`'s meaning over; the current rule
        // (`2026-10-13.1`, setups `.6`/`.7`) has a meaning of its own.
        assert_eq!(
            setup_meaning("candidate-tags.2026-10-12.1"),
            setup_meaning("candidate-tags.2026-10-11.2")
        );
        assert!(setup_meaning(CANDIDATE_TAGS_RULE).is_some());
        assert_ne!(
            setup_meaning(CANDIDATE_TAGS_RULE),
            setup_meaning("candidate-tags.2026-10-11.2")
        );
        assert_ne!(
            setup_meaning("candidate-tags.2026-10-11.1"),
            setup_meaning(CANDIDATE_TAGS_RULE)
        );
        assert_eq!(setup_meaning("candidate-tags.2026-10-08.1"), None);
    }

    fn fired(setup: &'static str, timing: Timing, ready: bool, near: bool) -> SetupFired {
        SetupFired {
            setup,
            timing,
            ready,
            proximity_ok: near,
            observe_only: OBSERVE_ONLY.contains(&setup),
        }
    }

    /// Judged with nothing fired: only `SCAN_SETUP_SCANNED`; a fired setup is recorded, and
    /// shaped only when READY, near its line and not observe-only; unknown leaves every setup
    /// tag undecided, none absent.
    #[test]
    fn setup_readings_become_tags() {
        let as_of = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        let none = setup_tags(&SetupReading::Scanned {
            as_of,
            fired: Vec::new(),
        });
        assert_eq!(none.present, vec![SCAN_SETUP_SCANNED.to_owned()]);
        assert!(none.undecided.is_empty());

        // An observe-only hit is recorded and never shaped, whichever setup the list names.
        let observe_only = SetupFired {
            observe_only: true,
            ..fired("C5_H2_PULLBACK", Timing::SignalBar, true, true)
        };
        let some = setup_tags(&SetupReading::Scanned {
            as_of,
            fired: vec![
                fired("A1_52W_HIGH", Timing::LineCross, true, true),
                fired("A3_VCP", Timing::LineCross, true, false),
                fired("B1_PIVOT_RETEST", Timing::LimitAtLine, false, true),
                observe_only,
            ],
        });
        assert_eq!(
            some.present,
            vec![
                "SCAN_SETUP_SCANNED",
                "SETUP_A1_52W_HIGH_T2",
                "SETUP_A1_52W_HIGH_T2_SHAPED",
                "SETUP_A3_VCP_T2",
                "SETUP_B1_PIVOT_RETEST_T4",
                "SETUP_C5_H2_PULLBACK_T5",
            ]
        );
        for tag in &some.present {
            assert_ne!(family_of(tag), UNREGISTERED, "{tag}");
        }
        assert_eq!(
            family_of("SETUP_A1_52W_HIGH_T2_SHAPED"),
            SCAN_SETUP_SHAPED_FAMILY
        );
        // A shaped tag is registered exactly for a setup the observe-only list leaves out.
        let c5_shaped = if OBSERVE_ONLY.contains(&"C5_H2_PULLBACK") {
            UNREGISTERED
        } else {
            SCAN_SETUP_SHAPED_FAMILY
        };
        assert_eq!(family_of("SETUP_C5_H2_PULLBACK_T5_SHAPED"), c5_shaped);

        let unknown = setup_tags(&SetupReading::Unknown("stale".into()));
        assert!(unknown.present.is_empty());
        let shaped = SETUP_TIMINGS
            .iter()
            .filter(|(setup, _)| !OBSERVE_ONLY.contains(setup))
            .count();
        assert_eq!(unknown.undecided.len(), 1 + SETUP_TIMINGS.len() + shaped);
    }

    #[test]
    fn every_producer_constant_is_registered() {
        for tag in ENGINE_TAGS.iter().chain(SCREENER_TAGS.iter()) {
            assert_ne!(family_of(tag), UNREGISTERED, "{tag}");
        }
        assert_eq!(family_of("LEVEL_CONFLUENCE_3"), LEVEL_CONFLUENCE_FAMILY);
        assert_eq!(family_of("LEVEL_CONFLUENCE_"), LEVEL_CONFLUENCE_FAMILY);
        assert_eq!(family_of("LEVEL_CONFLUENCE_X"), UNREGISTERED);
        assert_eq!(family_of("SOMETHING_ELSE"), UNREGISTERED);
        assert_eq!(family_of("F02_BREAKOUT_CONTINUATION"), "family");
    }

    #[test]
    fn statuses_round_trip() {
        for status in TagStatus::ALL {
            assert_eq!(TagStatus::from_code(status.code()), Some(status));
        }
    }
}
