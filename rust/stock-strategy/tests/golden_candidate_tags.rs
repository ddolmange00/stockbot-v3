//! Golden: the candidate tag record (`candidate_tags.v1`, `runtime.sqlite` generations 15–28; the
//! table went at generation 29 and the desk computes the tags on read) — the vocabulary and its
//! families, what a screen's tags are (present, undecided, absent), the document's wire shape, and
//! the status codes the table's CHECK listed.

use stock_data::screen::confluence::{ConfluenceZone, ScanBar};
use stock_data::screen::rs_rating::RsRating;
use stock_data::screen::screeners::{KR_LIMIT_UP_MCAP_CAP, KR_THEME_TURNOVER_FLOOR, ScreenContext};
use stock_data::screen::setups::{OBSERVE_ONLY, SETUP_TIMINGS};
use stock_data::screen::trend_state::TrendState;
use stock_data::screen::trend_template::{TrendTemplate, TrendTemplateGrade};
use stock_domain::family::Family;
use stock_strategy::candidate_grade::{
    EngineScreen, FactorReading, ReferenceReading, RsReading, ScreenFacts, SectorReading,
    ZoneReading,
};
use stock_strategy::candidate_tags::{
    CANDIDATE_TAGS_RULE, CANDIDATE_TAGS_SCHEMA, CandidateTagsDoc, LEVEL_CONFLUENCE_FAMILY,
    TagStatus, family_of, registry, screen_tags,
};

/// The registered vocabulary before the two setup families, family by family, in registry
/// order.
const HEAD: [(&str, &str); 57] = [
    ("TREND_TEMPLATE_PASS", "trend_template"),
    ("TREND_TEMPLATE_NEAR", "trend_template"),
    ("TREND_TEMPLATE_FAIL", "trend_template"),
    ("STOCK_TREND_UPTREND", "trend_state"),
    ("STOCK_TREND_DOWNTREND", "trend_state"),
    ("STOCK_TREND_SIDEWAYS", "trend_state"),
    ("RS_LEADER", "momentum"),
    ("COUNTER_TREND_LEADER", "momentum"),
    ("SECTOR_LEADING", "momentum"),
    ("VCP_DETECTED", "chart_pattern"),
    ("CUP_HANDLE_DETECTED", "chart_pattern"),
    ("MOMENTUM_52W_BREAKOUT_DETECTED", "breakout_volume"),
    ("VOLUME_DRYUP_PULLBACK_DETECTED", "breakout_volume"),
    ("VOLUME_MONEY_SURGE_DETECTED", "breakout_volume"),
    ("REVERSAL_CANDLE_CONFIRMED", "reversal_candle"),
    ("OVERHEAD_SUPPLY_HEAVY", "overhead_supply"),
    ("OVERHEAD_SUPPLY_LIGHT", "overhead_supply"),
    ("OVERHEAD_SUPPLY_CLEAR", "overhead_supply"),
    ("LIMIT_UP_NEAR", "limit_up"),
    ("LIMIT_UP_MID", "limit_up"),
    ("LIMIT_UP_FAR", "limit_up"),
    ("MPL_T1_DETECTED", "momentum_pullback"),
    ("MPL_T2_DETECTED", "momentum_pullback"),
    ("MPL_T3_DETECTED", "momentum_pullback"),
    ("CLOSE_STRONG", "close_strength"),
    ("SHORT_SURGE_RISK", "short_flow"),
    ("SHORT_SURGE_PROXY", "short_flow"),
    ("SCREENER_SWING_QUALITY", "screener"),
    ("SCREENER_SEPA_STAGE2", "screener"),
    ("SCREENER_MEGA_MULTIDAY", "screener"),
    ("SCREENER_MEGA_MULTIDAY_NEAR", "screener"),
    ("SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR", "screener"),
    ("SCREENER_PULLBACK_MOMENTUM_LEADER", "screener"),
    ("SCREENER_SUPPLY_LEADER", "screener"),
    ("SCREENER_SHORT_SQUEEZE_SETUP", "screener"),
    ("SCREENER_EARNINGS_SURPRISE_DRIFT", "screener"),
    ("SCREENER_52W_HIGH_LEADER", "screener"),
    ("SCREENER_SECTOR_ROTATION_LEADER", "screener"),
    ("SCREENER_THEME_LEADER", "screener"),
    ("SCREENER_LIMIT_UP_IMMINENT", "screener"),
    ("SWING_BREAKOUT", "candidate_type"),
    ("SWING_PULLBACK", "candidate_type"),
    ("GAP_FOLLOW", "candidate_type"),
    ("EVENT_DRIVEN", "candidate_type"),
    ("SCREENER_HIT", "grade_axis"),
    ("CANDIDATE_TYPES", "grade_axis"),
    ("SUPPORT_CONFLUENCE", "grade_axis"),
    ("LEADERSHIP", "grade_axis"),
    ("F01_TREND_CONTINUATION", "family"),
    ("F02_BREAKOUT_CONTINUATION", "family"),
    ("F03_BREAKOUT_FAILURE", "family"),
    ("F04_PULLBACK_CONTINUATION", "family"),
    ("F05_STRUCTURAL_BREAKDOWN", "family"),
    ("F06_REVERSAL", "family"),
    ("F07_RANGE_STATE", "family"),
    ("F08_RECLAIM_RECOVERY", "family"),
    ("UNRESOLVED", "family"),
];

/// The fired setup tags of rule `scan-setups.2026-10-04.2` — its 32 `SETUP_TIMINGS` pairs, in
/// that order. Rule `.3` (STR-31) keeps every one of them and their names.
const RULE_2_FIRED: [&str; 32] = [
    "SETUP_A1_52W_HIGH_T2",
    "SETUP_A2_BOX_BREAKOUT_T2",
    "SETUP_D1_BOX_BOTTOM_T4",
    "SETUP_A3_CUP_HANDLE_T2",
    "SETUP_A3_VCP_T2",
    "SETUP_A3_DOUBLE_BOTTOM_T2",
    "SETUP_A3_FLAT_BASE_T2",
    "SETUP_A4_TIGHT_AFTER_MOVE_T2",
    "SETUP_A5_HIGH_TIGHT_FLAG_T2",
    "SETUP_A5_HIGH_TIGHT_FLAG_T3",
    "SETUP_A6_DONCHIAN_20_T2",
    "SETUP_A7_DONCHIAN_55_T2",
    "SETUP_A8_STAGE2_WEEKLY_T3",
    "SETUP_A9_CONVERGING_LINES_T2",
    "SETUP_B1_PIVOT_RETEST_T4",
    "SETUP_B2_FLIP_RETEST_T4",
    "SETUP_D2_CONFLUENCE_ZONE_T4",
    "SETUP_C4_SUPPORT_ZONE_T4",
    "SETUP_C1_HOLY_GRAIL_T5",
    "SETUP_C2_EMA10_PULLBACK_T4",
    "SETUP_C2_EMA21_PULLBACK_T4",
    "SETUP_C3_SMA50_FIRST_TOUCH_T4",
    "SETUP_C5_H2_PULLBACK_T5",
    "SETUP_C6_SURGE_PULLBACK_T4",
    "SETUP_E1_SPRING_T3",
    "SETUP_E2_FAILED_BREAKDOWN_T3",
    "SETUP_E3_CRR_RECLAIM_T3",
    "SETUP_E3_CRR_RECLAIM_T6",
    "SETUP_E4_RSI2_OVERSOLD_T6",
    "SETUP_F1_EPISODIC_PIVOT_T1",
    "SETUP_F2_POST_GAP_PULLBACK_T4",
    "SETUP_F3_GAPDOWN_RECLAIM_T6",
];

/// The registered vocabulary after the two setup families, family by family, in registry
/// order.
const TAIL: [(&str, &str); 13] = [
    ("SELECT_QUALITY_JUDGED", "select_quality"),
    ("SELECT_QUALITY_TREND_CASH", "select_quality"),
    ("SELECT_QUALITY_HIGH_VALUE", "select_quality"),
    ("SUPPLY_FLOW_JUDGED", "supply_flow"),
    ("SUPPLY_FOREIGN_INST_STREAK", "supply_flow"),
    ("SUPPLY_ACCELERATING", "supply_flow"),
    ("FUNDAMENTALS_JUDGED", "fundamentals"),
    ("FUND_QUALITY_STRONG", "fundamentals"),
    ("SUE_EARNINGS_PREMIUM", "fundamentals"),
    ("D3_FILTER_JUDGED", "d3_filter"),
    ("D3_FILTER_HIT", "d3_filter"),
    ("D3_FILTER_DD756_DEEP", "d3_filter"),
    ("D3_FILTER_OPERATING_LOSS", "d3_filter"),
];

/// The two setup families in registry order, as the vocabulary is built from `stock-data`'s
/// lists: `SCAN_SETUP_SCANNED`, a fired tag per `SETUP_TIMINGS` pair, then a shaped tag per
/// pair whose setup the observe-only list leaves out.
fn setup_block() -> Vec<(String, String)> {
    let mut block = vec![("SCAN_SETUP_SCANNED".to_owned(), "scan_setup".to_owned())];
    for (setup, timing) in SETUP_TIMINGS {
        block.push((
            format!("SETUP_{setup}_{}", timing.short()),
            "scan_setup".to_owned(),
        ));
    }
    for (setup, timing) in SETUP_TIMINGS {
        if !OBSERVE_ONLY.contains(&setup) {
            block.push((
                format!("SETUP_{setup}_{}_SHAPED", timing.short()),
                "scan_setup_shaped".to_owned(),
            ));
        }
    }
    block
}

fn owned(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(tag, family)| ((*tag).to_owned(), (*family).to_owned()))
        .collect()
}

/// Every family but the two setup ones is pinned name by name; the setup block follows
/// `stock-data`'s pair list (its order is that list's), and its names are pinned by
/// `the_rule_2_setup_tags_keep_their_names` and `the_setup_families_are_rule_3s_67_tags`.
#[test]
fn the_vocabulary_and_its_families_are_pinned() {
    let registered: Vec<(String, String)> = registry()
        .into_iter()
        .map(|(tag, family)| (tag.to_owned(), family.to_owned()))
        .collect();
    let mut expected = owned(&HEAD);
    expected.extend(setup_block());
    expected.extend(owned(&TAIL));
    assert_eq!(registered, expected);
    assert_eq!(family_of("LEVEL_CONFLUENCE_4"), LEVEL_CONFLUENCE_FAMILY);
    assert_eq!(family_of("ENGINE_VOTE_NOBODY_EMITS"), "unregistered");
    assert_eq!(CANDIDATE_TAGS_SCHEMA, "candidate_tags.v1");
    assert_eq!(CANDIDATE_TAGS_RULE, "candidate-tags.2026-10-18.1");
}

/// Every setup tag of rule `scan-setups.2026-10-04.2` keeps its name and family under rule
/// `.3`: the 32 fired tags, and the 31 shaped tags of all but `C5_H2_PULLBACK` (which rule
/// `.3` shapes as well).
#[test]
fn the_rule_2_setup_tags_keep_their_names() {
    for fired in RULE_2_FIRED {
        assert_eq!(family_of(fired), "scan_setup", "{fired}");
        let shaped = format!("{fired}_SHAPED");
        if fired != "SETUP_C5_H2_PULLBACK_T5" {
            assert_eq!(family_of(&shaped), "scan_setup_shaped", "{shaped}");
        }
    }
    assert_eq!(family_of("SCAN_SETUP_SCANNED"), "scan_setup");
}

/// Rule `scan-setups.2026-10-11.3` (STR-31 §0, §7): `D3_DOWNTREND_SUPPORT_LADDER` on T4 joins
/// the pairs and `C5_H2_PULLBACK` leaves observe-only, so the two setup families hold
/// `1 + 33 + 33 = 67` tags (64 under rule `.2`) — what `candidate-tags.2026-10-11.1` names.
/// Rule `.8` (FLOW-1018 §1-2) appends five pairs: `1 + 38 + 38 = 77`
/// (`candidate-tags.2026-10-18.1`).
#[test]
fn the_setup_families_are_rule_3s_67_tags() {
    let setup: Vec<&str> = registry()
        .into_iter()
        .filter(|(_, family)| *family == "scan_setup" || *family == "scan_setup_shaped")
        .map(|(tag, _)| tag)
        .collect();
    assert_eq!(setup.len(), 77, "{setup:?}");
    for tag in [
        "SETUP_C7_FIB_618_RETRACE_T4",
        "SETUP_F4_ADVERSE_ABSORB_RECLAIM_T3_SHAPED",
        "SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4",
        "SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4_SHAPED",
        "SETUP_C5_H2_PULLBACK_T5_SHAPED",
    ] {
        assert!(setup.contains(&tag), "{tag}");
    }
}

fn zone(count: usize, at: f64) -> ConfluenceZone {
    ConfluenceZone {
        lo: at,
        hi: at + 10.0,
        center: at + 5.0,
        count,
    }
}

/// A KR screen: a RS leader on a passing trend template with a VCP, a 3-corroboration support
/// zone under the price, its residual-momentum map not built and its sector ranked.
fn screen() -> ScreenFacts {
    ScreenFacts {
        as_of_bar_ns: 0,
        blank_reasons: std::collections::BTreeMap::new(),
        close: 10_000.0,
        scan: Some(ScanBar {
            open: 9_900.0,
            high: 10_050.0,
            low: 9_850.0,
            close: 10_000.0,
            prior_high: 9_950.0,
            prior_low: 9_700.0,
            prior_close: 9_900.0,
            atr: 250.0,
            rvol: 2.0,
        }),
        trend_template: Some(TrendTemplate {
            grade: TrendTemplateGrade::Pass,
            criteria: [true; 7],
            criteria_met: 7,
        }),
        trend_state: Some(TrendState::Uptrend),
        momentum_52w: Some(false),
        rs: RsReading::Rated {
            rating: RsRating {
                rating: 92,
                weighted_score: 0.5,
                is_leader: true,
                is_laggard: false,
            },
            pool: 500,
        },
        residual: FactorReading::NoMap { why: "no map" },
        dynamic: FactorReading::Unrated { pool: 500 },
        sector: SectorReading::Rated {
            sector: "S".into(),
            rank: 1,
            n_sectors: 3,
            rs_pct: 2.0,
            pctile: Some(100.0),
            is_leading: true,
            is_lagging: false,
            members: 9,
        },
        reference: ReferenceReading::default(),
        engines: Some(EngineScreen {
            present: vec!["VCP_DETECTED".into(), "OVERHEAD_SUPPLY_LIGHT".into()],
            undecided: vec!["LIMIT_UP_NEAR".into()],
            voted: Vec::new(),
            support_zone: ZoneReading::Decided {
                zone: Some(zone(3, 9_500.0)),
            },
            resistance_zone: ZoneReading::Decided { zone: None },
        }),
        context: ScreenContext {
            turnover: Some(8e9),
            turnover_floor: Some(KR_THEME_TURNOVER_FLOOR),
            market_cap: None,
            market_cap_cap: Some(KR_LIMIT_UP_MCAP_CAP),
        },
        screener_layer: true,
        inputs: Default::default(),
    }
}

#[test]
fn a_screen_s_tags_are_what_its_producers_decided() {
    let tags = screen_tags(&screen(), Some(Family::F02BreakoutContinuation));
    for present in [
        "TREND_TEMPLATE_PASS",
        "STOCK_TREND_UPTREND",
        "RS_LEADER",
        "SECTOR_LEADING",
        "VCP_DETECTED",
        "OVERHEAD_SUPPLY_LIGHT",
        "LEVEL_CONFLUENCE_3",
        "SUPPORT_CONFLUENCE",
        "LEADERSHIP",
        "F02_BREAKOUT_CONTINUATION",
    ] {
        assert!(
            tags.present.iter().any(|t| t == present),
            "{present}: {tags:?}"
        );
    }
    for absent in [
        "TREND_TEMPLATE_FAIL",
        "CUP_HANDLE_DETECTED",
        "MOMENTUM_52W_BREAKOUT_DETECTED",
    ] {
        assert!(!tags.present.contains(&absent.to_string()), "{absent}");
        assert!(!tags.undecided.contains(&absent.to_string()), "{absent}");
    }
    // The residual-momentum map is not built and LIMIT_UP_NEAR is an engine's open question.
    for undecided in ["COUNTER_TREND_LEADER", "LIMIT_UP_NEAR"] {
        assert!(
            tags.undecided.iter().any(|t| t == undecided),
            "{undecided}: {tags:?}"
        );
    }
    // Every emitted tag is a producer's: registered, or a confluence count.
    for tag in tags.present.iter().chain(&tags.undecided) {
        assert_ne!(family_of(tag), "unregistered", "{tag}");
    }
    let mut sorted = tags.present.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, tags.present, "sorted, no repeats");

    // Without a Family the planner's classification is open, not absent.
    let open = screen_tags(&screen(), None);
    assert!(open.undecided.iter().any(|t| t == "UNRESOLVED"));
    assert!(!open.present.iter().any(|t| family_of(t) == "family"));
}

#[test]
fn the_short_surge_tags_are_recorded_and_move_no_screener() {
    // DAT-27: the proxy decided present, the KRX balance side undecided (no CSV).
    let mut with = screen();
    with.inputs
        .decided
        .insert("SHORT_SURGE_PROXY".to_string(), true);
    let tags = screen_tags(&with, Some(Family::F02BreakoutContinuation));
    assert!(tags.present.iter().any(|t| t == "SHORT_SURGE_PROXY"));
    assert!(tags.undecided.iter().any(|t| t == "SHORT_SURGE_RISK"));
    assert_eq!(family_of("SHORT_SURGE_PROXY"), "short_flow");
    // Nothing else moves: every other tag (screeners and grade axes included) is as without it.
    let without = screen_tags(&screen(), Some(Family::F02BreakoutContinuation));
    let strip = |v: &[String]| -> Vec<String> {
        v.iter()
            .filter(|t| !t.starts_with("SHORT_SURGE_"))
            .cloned()
            .collect()
    };
    assert_eq!(strip(&tags.present), strip(&without.present));
    assert_eq!(strip(&tags.undecided), strip(&without.undecided));
}

#[test]
fn the_supply_flow_tags_are_recorded_behind_their_gate_and_move_no_screener() {
    // Not read for the screen (US, or the run stale): both tags and the gate undecided.
    let open = screen_tags(&screen(), Some(Family::F02BreakoutContinuation));
    for tag in [
        "SUPPLY_FLOW_JUDGED",
        "SUPPLY_FOREIGN_INST_STREAK",
        "SUPPLY_ACCELERATING",
    ] {
        assert!(open.undecided.iter().any(|t| t == tag), "{tag}: {open:?}");
        assert!(!open.present.iter().any(|t| t == tag), "{tag}");
    }
    // Both decided: the gate present, the streak present, the acceleration a decided 0.
    let mut with = screen();
    with.inputs
        .decided
        .insert("SUPPLY_FOREIGN_INST_STREAK".to_string(), true);
    with.inputs
        .decided
        .insert("SUPPLY_ACCELERATING".to_string(), false);
    let tags = screen_tags(&with, Some(Family::F02BreakoutContinuation));
    assert!(tags.present.iter().any(|t| t == "SUPPLY_FLOW_JUDGED"));
    assert!(
        tags.present
            .iter()
            .any(|t| t == "SUPPLY_FOREIGN_INST_STREAK")
    );
    assert!(!tags.present.iter().any(|t| t == "SUPPLY_ACCELERATING"));
    assert!(!tags.undecided.iter().any(|t| t.starts_with("SUPPLY_")));
    // One decided, the other not: the gate stays undecided.
    let mut half = screen();
    half.inputs
        .decided
        .insert("SUPPLY_FOREIGN_INST_STREAK".to_string(), true);
    let tags_half = screen_tags(&half, Some(Family::F02BreakoutContinuation));
    assert!(
        tags_half
            .undecided
            .iter()
            .any(|t| t == "SUPPLY_FLOW_JUDGED")
    );
    // Recording reads the same input the screeners already read: SCREENER_SUPPLY_LEADER follows
    // the streak input with or without this family, so only the supply-flow tags are new here.
    let added: Vec<&String> = tags
        .present
        .iter()
        .filter(|t| !open.present.contains(t) && family_of(t) == "supply_flow")
        .collect();
    assert_eq!(added, ["SUPPLY_FLOW_JUDGED", "SUPPLY_FOREIGN_INST_STREAK"]);
}

/// Owner decision 2026-10-08: the two `scrin_fund` tags join tag edge (weight 0). Their gate is
/// present when either was decided — they go undecided one by one (no Piotroski score, no EPS
/// run) — and a tag undecided on a judged screen stays undecided, never absent.
#[test]
fn the_fundamentals_tags_are_recorded_behind_their_gate_and_move_no_screener() {
    const FUND: [&str; 3] = [
        "FUNDAMENTALS_JUDGED",
        "FUND_QUALITY_STRONG",
        "SUE_EARNINGS_PREMIUM",
    ];
    // Not read for the screen (not produced, stale, unresolved): the family undecided.
    let open = screen_tags(&screen(), Some(Family::F02BreakoutContinuation));
    for tag in FUND {
        assert!(open.undecided.iter().any(|t| t == tag), "{tag}: {open:?}");
        assert!(!open.present.iter().any(|t| t == tag), "{tag}");
    }
    // Both decided: the gate present, the quality present, the SUE premium a decided 0.
    let mut both = screen();
    both.inputs
        .decided
        .insert("FUND_QUALITY_STRONG".to_string(), true);
    both.inputs
        .decided
        .insert("SUE_EARNINGS_PREMIUM".to_string(), false);
    let tags = screen_tags(&both, Some(Family::F02BreakoutContinuation));
    assert!(tags.present.iter().any(|t| t == "FUNDAMENTALS_JUDGED"));
    assert!(tags.present.iter().any(|t| t == "FUND_QUALITY_STRONG"));
    assert!(!tags.present.iter().any(|t| t == "SUE_EARNINGS_PREMIUM"));
    for tag in FUND {
        assert!(!tags.undecided.iter().any(|t| t == tag), "{tag}: {tags:?}");
    }
    // Only the SUE decided (the Piotroski score short of evaluable criteria): the gate present,
    // the SUE premium present, the quality tag still undecided — never a decided 0.
    let mut sue_only = screen();
    sue_only
        .inputs
        .decided
        .insert("SUE_EARNINGS_PREMIUM".to_string(), true);
    let half = screen_tags(&sue_only, Some(Family::F02BreakoutContinuation));
    assert!(half.present.iter().any(|t| t == "FUNDAMENTALS_JUDGED"));
    assert!(half.present.iter().any(|t| t == "SUE_EARNINGS_PREMIUM"));
    assert!(half.undecided.iter().any(|t| t == "FUND_QUALITY_STRONG"));
    // Nothing outside the family moves except what already read the same input (the screeners'
    // FUND_QUALITY_STRONG / SUE_PREMIUM gates follow it with or without this record).
    let added: Vec<&String> = tags
        .present
        .iter()
        .filter(|t| !open.present.contains(t) && family_of(t) == "fundamentals")
        .collect();
    assert_eq!(added, ["FUNDAMENTALS_JUDGED", "FUND_QUALITY_STRONG"]);
}

#[test]
fn the_document_is_the_table_s_json_authority() {
    let tags = screen_tags(&screen(), Some(Family::F02BreakoutContinuation));
    let doc = CandidateTagsDoc::tagged("c", "005930", "KR", "S04_SWING_BREAKOUT", 10, 20, 5, &tags);
    let json = serde_json::to_value(&doc).unwrap();
    let keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "as_of_bar_ns",
            "candidate_id",
            "decided_at_ns",
            "instrument_id",
            "market",
            "rule",
            "schema",
            "screened_at_ns",
            "status",
            "strategy_id",
            "tags",
            "undecided",
            "why"
        ]
    );
    assert_eq!(json["status"], "TAGGED");
    assert_eq!(
        json["tags"][0]["family"],
        family_of(json["tags"][0]["tag"].as_str().unwrap())
    );
    let back: CandidateTagsDoc = serde_json::from_value(json).unwrap();
    assert_eq!(back, doc);

    // The table's CHECK (generations 15–28, frozen for the migration path) lists exactly these
    // statuses.
    let ddl = include_str!("../../stock-domain/migrations/frozen/candidate_tags_15.sql");
    let codes: Vec<&str> = TagStatus::ALL.iter().map(|s| s.code()).collect();
    assert!(ddl.contains(&format!("status IN ('{}')", codes.join("', '"))));
    let untagged = CandidateTagsDoc::untagged(
        "c",
        "005930",
        "KR",
        "S04_SWING_BREAKOUT",
        10,
        20,
        TagStatus::SessionPassed,
        Some(30),
        "passed",
    );
    assert!(untagged.tags.is_empty() && untagged.undecided.is_empty());
}
