//! The sidecar conversion (`stock_judge::migrate`, preservation map §L): a V4 lot (the four open
//! Shadow lots' shape), a playbook lot with its zone, core invalidation, breakout mark and ladder,
//! and a starter lot whose EXIT_BY_AVG and wanted exit stand together - each split into the
//! machines' memory and the host's remainder and rebuilt equal; then the refusals.

use serde_json::{Value, json};
use stock_judge::migrate::{LOT_SUBJECT, MigrateError, from_manage_memory, to_manage_memory};

fn price(raw: i64) -> Value {
    json!({ "raw": raw, "scale": 0 })
}

/// The effector's and the ledger's fields (map §L (2), (3)): they must come back untouched.
fn host_fields() -> Value {
    json!({
        "market": "KR",
        "book": "SWING",
        "candidate_id": "S04@1.0.0:005930:D1_SETUP_B2_T4:SWING",
        "entry": { "intent_id": "entry-1", "filled": true },
        "buys": { "entry-1": { "state": "FILLED" } },
        "exits": {},
        "last_mutation_link": "link-9",
        "breach_facts": [],
        "last_hold": null,
        "protect_commands": {},
        "deferred": [],
        "backoff": null,
        "ledger_behind": false,
        "reconcile_stuck": false,
        "contradicted": false,
        "closed": false,
        "trigger_entries": { "entry-1": 5 }
    })
}

fn merged(extra: Value) -> Value {
    let mut doc = host_fields();
    let (Some(doc_map), Value::Object(extra)) = (doc.as_object_mut(), extra) else {
        panic!("objects");
    };
    doc_map.extend(extra);
    doc
}

#[test]
fn a_v4_lot_splits_into_pm_and_exit_and_comes_back_equal() {
    let old = merged(json!({
        "stage": "INITIAL_RISK",
        "high_water": price(10_500),
        "first_fill_ns": 100,
        "sessions_seen": 3,
        "last_session": "2026-10-13",
        "entry_date": "2026-10-08",
        "atr_at_entry": price(300),
        "target_at_entry": null,
        "entry_structure_lo": price(9_700),
        "below_streak": 1,
        "last_bar_end_ns": 900,
        "risk_anchor": price(9_800)
    }));
    let (memory, rest) = from_manage_memory(&old).expect("converts");
    let pm = &memory.machines["pm"];
    assert_eq!(pm.state, "Live");
    assert_eq!(pm.values["high_water"], price(10_500));
    assert_eq!(pm.values["below_streak"], json!(1));
    assert_eq!(memory.machines["exit"].state, "Holding");
    assert!(!memory.machines.contains_key("zone.resist"));
    assert!(!memory.machines.contains_key("ladder"));
    assert_eq!(rest, host_fields());
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilds"), old);
}

#[test]
fn a_playbook_lot_with_its_zone_invalidation_and_ladder_comes_back_equal() {
    let band = |lo: i64, hi: i64| json!({ "lo": price(lo), "hi": price(hi), "at_ns": 7 });
    let old = merged(json!({
        "stage": "INITIAL_RISK",
        "high_water": price(10_200),
        "first_fill_ns": 100,
        "sessions_seen": 2,
        "last_session": "2026-10-13",
        "entry_date": "2026-10-10",
        "atr_at_entry": price(250),
        "target_at_entry": null,
        "entry_structure_lo": price(9_800),
        "last_bar_end_ns": 950,
        "support_playbook": "PB_PULL",
        "mom_day_low": price(9_850),
        "breakout": { "pivot": price(10_000), "bar": { "Found": { "low": price(9_900), "end_ns": 80 } } },
        "unjudged": { "BREAKOUT_BAR": 70 },
        "zone": {
            "rev": 2,
            "cushion": 150,
            "watch": band(10_400, 10_450),
            "touched": true,
            "broken": band(10_100, 10_150),
            "retested": true,
            "pending_add": "PM_ADD_ZONE_BREAKOUT",
            "adds_at_pending": 1,
            "last_m15_end_ns": 940,
            "noted": "ZONE_REJECT_BEFORE_START",
            "revision_link": "zone:sc@2@900"
        },
        "invalid": {
            "level": price(10_050),
            "entry_bar_low": price(9_870),
            "held": [
                { "code": "PM_INVALID_RET_P2", "at_ns": 500, "detail": "p2 | SCENARIO_NEXT_SUPPORT" },
                { "code": "PM_INVALID_RET_P3", "at_ns": 500, "detail": "p3 | SCENARIO_NEXT_SUPPORT" },
                { "code": "PM_INVALID_MOM_M2", "at_ns": 600, "raise_to": price(9_870), "detail": "m2" }
            ]
        },
        "ladder": {
            "setup": true,
            "main_intent": null,
            "main_filled": false,
            "main_settled": false,
            "exit_wanted": false,
            "horizon_ns": 99_000,
            "leg_sent_on": { "leg-1": "2026-10-12" },
            "rearm_off": "KILL",
            "profile_leg_ttl_sessions": 5
        }
    }));
    let (memory, rest) = from_manage_memory(&old).expect("converts");
    let state = |id: &str| memory.machines[id].state.as_str();
    assert_eq!(state("zone.resist"), "Touched");
    assert_eq!(state("zone.support"), "Retested");
    assert_eq!(state("zone.add"), "PendingBreakout");
    assert!(
        !memory.machines.contains_key("zone.tp"),
        "zone.tp is retired"
    );
    assert_eq!(state("invalid"), "Watching");
    assert_eq!(state("ladder.rearm"), "OffKill");
    assert_eq!(state("exit"), "Holding");
    let invalid = &memory.machines["invalid"];
    assert_eq!(invalid.frozen["entry_bar_low"], price(9_870));
    assert_eq!(invalid.recorded[LOT_SUBJECT].len(), 3);
    assert_eq!(memory.machines["pm"].frozen["mom_day_low"], price(9_850));
    assert!(memory.machines["pm"].frozen.contains_key("breakout_bar"));
    // The ladder's effector fields stay with the host; its judgment fields left.
    assert_eq!(
        rest["ladder"],
        json!({
            "main_intent": null,
            "main_filled": false,
            "main_settled": false,
            "leg_sent_on": { "leg-1": "2026-10-12" }
        })
    );
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilds"), old);

    // FLOW-1018 §1-7(g): an older document's waiting take-profit (zone.tp, retired) is read and
    // dropped - the same memory, rebuilt without it.
    let mut waiting = old.clone();
    waiting["zone"]["take_profit"] = json!(true);
    let (dropped, rest) = from_manage_memory(&waiting).expect("converts");
    assert_eq!(dropped, memory);
    assert_eq!(to_manage_memory(&dropped, &rest).expect("rebuilds"), old);
}

/// FLOW-1018 §1-7: a playbook lot's TP lines and TP1 state (`tp`) are the `pm.tp1` machine's -
/// its state, and the rest of the object frozen as it is - and come back equal.
#[test]
fn the_tp1_lines_and_state_are_the_tp1_machines_and_come_back_equal() {
    let old = merged(json!({
        "stage": "INITIAL_RISK",
        "first_fill_ns": 100,
        "tp": {
            "state": "Guarded",
            "tp1": price(10_790),
            "tp2": price(11_590),
            "tp1_basis": "STRONG_BAND",
            "tp2_basis": "STRONG_BAND"
        }
    }));
    let (memory, rest) = from_manage_memory(&old).expect("converts");
    let tp1 = &memory.machines["pm.tp1"];
    assert_eq!(tp1.state, "Guarded");
    assert_eq!(tp1.frozen["tp"]["tp1"], price(10_790));
    assert!(
        tp1.frozen["tp"].get("state").is_none(),
        "the state is the machine's"
    );
    assert!(rest.get("tp").is_none());
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilds"), old);
}

/// D3 (cb2c6bad0): a zone breakout's holding revision whose new legs wait (`zone.revise`) is
/// the zone's own memory - carried in `zone.resist`'s values and rebuilt equal, never refused
/// as an unknown field (a refusal here would refuse the lot's every commit once the sidecar is
/// written through the conversion).
#[test]
fn a_zone_revision_waiting_to_lay_its_legs_comes_back_equal() {
    let band = |lo: i64, hi: i64| json!({ "lo": price(lo), "hi": price(hi), "at_ns": 7 });
    let old = merged(json!({
        "stage": "INITIAL_RISK",
        "high_water": price(10_600),
        "first_fill_ns": 100,
        "sessions_seen": 2,
        "last_session": "2026-10-14",
        "entry_date": "2026-10-13",
        "atr_at_entry": price(250),
        "target_at_entry": null,
        "entry_structure_lo": price(9_800),
        "last_bar_end_ns": 960,
        "zone": {
            "rev": 3,
            "cushion": 150,
            "broken": band(10_400, 10_450),
            "adds_at_pending": 0,
            "last_m15_end_ns": 950,
            "revision_link": "zone:sc@3@950",
            "revise": {
                "link": "zone:sc@3@950",
                "rev": 3,
                "entry": price(10_450),
                "x": price(10_300),
                "waiting": "LEGS_LIVE"
            }
        }
    }));
    let (memory, rest) = from_manage_memory(&old).expect("converts");
    let resist = &memory.machines["zone.resist"];
    assert_eq!(resist.state, "Idle");
    assert_eq!(resist.values["revise"]["waiting"], json!("LEGS_LIVE"));
    assert_eq!(memory.machines["zone.support"].state, "Broken");
    assert_eq!(rest, host_fields());
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilds"), old);
}

#[test]
fn a_starter_with_exit_by_avg_and_a_wanted_exit_keeps_both() {
    let old = merged(json!({
        "stage": "INITIAL_RISK",
        "first_fill_ns": 100,
        "sessions_seen": 1,
        "last_session": "2026-10-13",
        "entry_date": "2026-10-13",
        "atr_at_entry": price(200),
        "target_at_entry": null,
        "entry_structure_lo": price(9_900),
        "high_water": null,
        "last_bar_end_ns": null,
        "x_exit": "EXIT_BY_AVG_STOP_LOSS",
        "x_confirm": { "date": "2026-10-13", "closes_before": 1, "broken": true },
        "ladder": {
            "main_intent": "main-1",
            "main_filled": false,
            "main_settled": false,
            "exit_wanted": true
        }
    }));
    let (memory, rest) = from_manage_memory(&old).expect("converts");
    let exit = &memory.machines["exit"];
    assert_eq!(exit.state, "XBrokenLoss");
    assert_eq!(exit.values["exit_wanted"], json!(true));
    assert_eq!(memory.machines["ladder.rearm"].state, "On");
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilds"), old);
}

#[test]
fn what_the_machines_cannot_carry_refuses() {
    let stage = merged(json!({ "stage": "TP1_LOCKED" }));
    assert!(matches!(
        from_manage_memory(&stage),
        Err(MigrateError::Unrepresentable(_))
    ));
    let touched = merged(json!({
        "stage": "INITIAL_RISK",
        "zone": { "rev": 1, "cushion": 10, "adds_at_pending": 0, "touched": true }
    }));
    assert!(matches!(
        from_manage_memory(&touched),
        Err(MigrateError::Unrepresentable(_))
    ));
    let raised = merged(json!({
        "stage": "INITIAL_RISK",
        "invalid": {
            "level": price(10_000),
            "entry_bar_low": price(9_900),
            "held": [{ "code": "PM_INVALID_MOM_M2", "at_ns": 1, "raise_to": price(9_800), "detail": "" }]
        }
    }));
    assert!(matches!(
        from_manage_memory(&raised),
        Err(MigrateError::Unrepresentable(_))
    ));
    let unknown = merged(json!({
        "stage": "INITIAL_RISK",
        "zone": { "rev": 1, "cushion": 10, "adds_at_pending": 0, "mystery": 1 }
    }));
    assert!(matches!(
        from_manage_memory(&unknown),
        Err(MigrateError::Shape(_))
    ));
}

/// Lead 6e 10-15: the extended machine's waiting breach (`ext_unorderable`, D6) is the judgment
/// layer's `extended` machine in `BreachedUnorderable`, and back; a lot without one carries no
/// `extended` machine (Quiet) and rebuilds without the key.
#[test]
fn an_unorderable_extended_breach_is_the_extended_machines_state() {
    let old = merged(json!({ "stage": "INITIAL_RISK", "ext_unorderable": true }));
    let (memory, rest) = from_manage_memory(&old).expect("split");
    assert_eq!(memory.machines["extended"].state, "BreachedUnorderable");
    assert!(rest.get("ext_unorderable").is_none(), "the machine owns it");
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilt"), old);

    let quiet = merged(json!({ "stage": "INITIAL_RISK" }));
    let (memory, rest) = from_manage_memory(&quiet).expect("split");
    assert!(
        !memory.machines.contains_key("extended"),
        "Quiet is its absence"
    );
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilt"), quiet);
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필': a lot whose strong band's rejection decided its whole
/// take-profit is the exit machine's BandRejected, and its profile, band judgment, surge, intraday
/// climax (G2 strategy audit L2) and rebuy watch are the pm machine's values — each split and
/// rebuilt equal.
#[test]
fn a_profiled_lot_with_its_band_rejection_comes_back_equal() {
    let old = merged(json!({
        "stage": "INITIAL_RISK",
        "first_fill_ns": 100,
        "x_exit": "EXIT_BAND_REJECT_TAKE_PROFIT",
        "profile": {
            "profile": "SWING",
            "family": "BREAKOUT",
            "grade": "A",
            "story_ppm": 612_000,
            "story_session": 20_261_016,
            "source": "FIRST_BAR",
            "set_at_ns": 200
        },
        "band": {
            "last_judged_end_ns": 900,
            "passed": [price(10_400)],
            "reject_due": true
        },
        "day_surge": {
            "at_ns": 300,
            "close": price(11_000),
            "prior_close": price(10_000),
            "atr": price(400)
        },
        "day_climax": {
            "bar_end_ns": 800,
            "low": price(10_700),
            "atr": price(60),
            "volume": 9_000,
            "expected": 2_500,
            "basis": "TOD_RVOL",
            "at_ns": 800
        },
        "rebuy": {
            "exit_price": price(10_900),
            "exit_day": 20_261_016,
            "until_day": 20_261_023,
            "grade": "A",
            "band_lo": price(11_000),
            "band_hi": price(11_200),
            "armed_at_ns": 900
        }
    }));
    let (memory, rest) = from_manage_memory(&old).expect("converts");
    assert_eq!(memory.machines["exit"].state, "BandRejected");
    let pm = &memory.machines["pm"];
    for key in ["profile", "band", "day_surge", "day_climax", "rebuy"] {
        assert!(pm.values.contains_key(key), "{key}");
    }
    assert_eq!(rest, host_fields());
    assert_eq!(to_manage_memory(&memory, &rest).expect("rebuilds"), old);
}
