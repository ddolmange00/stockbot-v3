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

use serde::{Deserialize, Serialize};
use stock_data::quant::candidate_grade::GradeAxis;
use stock_data::screen::confluence::candidate_types;
use stock_data::screen::screeners::{
    ALL_SCREENERS, SCREENER_TAGS, ScreenerVerdict, TagState, evaluate_in,
};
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
pub const CANDIDATE_TAGS_RULE: &str = "candidate-tags.2026-10-06.1";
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
    for tag in screen_vocab {
        match book.state(tag) {
            TagState::Present => present.push(tag.to_owned()),
            TagState::Unknown => undecided.push(tag.to_owned()),
            TagState::Absent => {}
        }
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
        assert_eq!(n, 3 + 3 + 3 + 15 + 1 + 2 + 13 + 4 + 4 + 9);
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
