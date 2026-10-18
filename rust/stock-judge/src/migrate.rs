//! The one conversion of a lot's management sidecar (`position_state.sidecar_json`, the
//! `ManageMemory` document of tag 96f3731d4) into the judgment layer's memory, and back
//! (preservation map §L, design §13). It reads and writes the document as JSON - the judgment
//! layer never depends on stock-host - and it is total or it refuses: every field of the
//! machines' part (map §L (1)) lands in exactly one place of [`JudgeMemory`], every other field
//! (the effector's and the ledger's, §L (2) and (3)) stays in the host's remainder untouched, and
//! [`to_manage_memory`] rebuilds the old document so a rehearsal proves the round trip equal
//! (the old bytes are also kept beside the new state by the installer).
//!
//! | old field | machine | where |
//! |---|---|---|
//! | `stage` | — | must be `INITIAL_RISK` (K3: no TP lattice moves it any more); anything else refuses |
//! | `high_water` `below_streak` `risk_anchor` `entry_structure_lo` `atr_at_entry` `target_at_entry` `entry_date` `first_fill_ns` `sessions_seen` `last_session` `ladder_wait_sessions` `ladder_add_pivot_ns` `last_bar_end_ns` `support_playbook` `focus` `unjudged` `held_setups_noted` `absorb_adds` `profile` `band` `day_surge` `day_climax` `rebuy` (FLOW-1018 §1-7 '프로필': the profile, the strong-band judgment, the surge, the intraday climax — G2 strategy audit L2 — the rebuy watch) | `pm` | values |
//! | `mom_day_low` · `breakout` · `protected_zone` | `pm` | frozen (`mom_day_low`, `breakout_bar`, `protected_zone` — FLOW-1018 §1-6) |
//! | `x_exit` · `ladder.exit_wanted` | `exit` | state: `EXIT_BY_AVG_STOP_LOSS` → XBrokenLoss, `EXIT_BY_AVG_TAKE_PROFIT` → XBrokenProfit, `EXIT_BAND_REJECT_TAKE_PROFIT` → BandRejected (FLOW-1018 §1-7 '프로필'), exit wanted → StarterExitWanted, else Holding |
//! | `x_confirm` · `x_not_ready` · `adverse_reduced` · `adverse_trims` (FLOW-1018 §1-5: the filings trimmed on, each trim's intent and registration day) | `exit` | values |
//! | `ext_unorderable` | `extended` | state BreachedUnorderable when true; absent = Quiet (the machine is held only while a breach waits, de 10-15) |
//! | `zone.{watch, touched}` | `zone.resist` | state Touched / Watching / Idle, args `watch` |
//! | `zone.{broken, retested}` | `zone.support` | state Retested / Broken / None, args `broken` |
//! | `zone.{pending_add, adds_at_pending}` | `zone.add` | state PendingBreakout / PendingRetest / None, args `adds_at_pending` |
//! | `tp` (FLOW-1018 §1-7: the TP lines and the TP1 machine's state) | `pm.tp1` | state `tp.state`, frozen `tp` (the rest of the object, as it is) |
//! | `zone.take_profit` (an older document's) | — | read and dropped: zone.tp retired (FLOW-1018 §1-7(g) — a rejection takes no profit) |
//! | `zone.{rev, cushion, last_m15_end_ns, last, m5_close_over_hi, noted, revision_link, revise}` | `zone.resist` | values (`revise`: D3's holding revision whose new legs wait, cb2c6bad0) |
//! | `invalid.{level, entry_bar_low, gap_mid}` | `invalid` | frozen |
//! | `invalid.held` | `invalid` | recorded (the lot's codes, each its `at_ns` and `detail`); a raise's `raise_to` frozen as `brk_b2_raise` / `rev_r2_raise` (PB-MOM's is the frozen `entry_bar_low`) |
//! | `ladder.{setup, horizon_ns, profile_leg_ttl_sessions}` | `ladder` | values |
//! | `ladder.rearm_off` | `ladder.rearm` | state OffKill / OffScenarioClosed / On |
//!
//! A machine the lot does not use is absent (no zone, no invalid, no ladder): the open Shadow
//! lots are V4 lots, so their conversion is `pm`, `exit` and, for a ladder lot, `ladder`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

/// The version of the [`JudgeMemory`] document.
pub const JUDGE_MEMORY_VERSION: u32 = 1;

/// A lot's judgment memory: each machine's state and memory, by machine id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeMemory {
    /// [`JUDGE_MEMORY_VERSION`].
    pub version: u32,
    /// Machine id (`pm`, `exit`, `zone.resist` …) to its memory.
    pub machines: BTreeMap<String, MachineMemory>,
}

/// One machine's state and memory for one lot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineMemory {
    /// The state's spelling (the machine's `states()`).
    pub state: String,
    /// The state's arguments (a watched band, an add's count at pending).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, Value>,
    /// Values the machine keeps (counters, marks, the effector-written facts it reads).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// Frozen levels and marks (`freeze`): read frozen once frozen.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub frozen: BTreeMap<String, Value>,
    /// The codes the machine recorded, by subject, each with what it kept (`record`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub recorded: BTreeMap<String, BTreeMap<String, Value>>,
}

/// Why a sidecar does not convert: the installer stops (map §L), the old bytes untouched.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum MigrateError {
    /// The document is not the shape this conversion knows.
    #[error("the sidecar is not a ManageMemory document: {0}")]
    Shape(String),
    /// A value the new machines cannot carry without changing what the lot does.
    #[error("the sidecar cannot be carried over: {0}")]
    Unrepresentable(String),
}

impl MigrateError {
    /// Stable diagnostic code, one per variant.
    pub const fn code(&self) -> &'static str {
        match self {
            MigrateError::Shape(_) => "SIDECAR_SHAPE",
            MigrateError::Unrepresentable(_) => "SIDECAR_UNREPRESENTABLE",
        }
    }
}

/// The lot subject's key in [`MachineMemory::recorded`].
pub const LOT_SUBJECT: &str = "lot";

const PM_VALUES: [&str; 23] = [
    "high_water",
    "below_streak",
    "risk_anchor",
    "entry_structure_lo",
    "atr_at_entry",
    "target_at_entry",
    "entry_date",
    "first_fill_ns",
    "sessions_seen",
    "last_session",
    "ladder_wait_sessions",
    "ladder_add_pivot_ns",
    "last_bar_end_ns",
    "support_playbook",
    "focus",
    "unjudged",
    "held_setups_noted",
    "absorb_adds",
    "profile",
    "band",
    "day_surge",
    "day_climax",
    "rebuy",
];
const ZONE_VALUES: [&str; 8] = [
    "rev",
    "cushion",
    "last_m15_end_ns",
    "last",
    "m5_close_over_hi",
    "noted",
    "revision_link",
    "revise",
];
const LADDER_VALUES: [&str; 3] = ["setup", "horizon_ns", "profile_leg_ttl_sessions"];
/// `Invalidation`'s order (stock-strategy playbook::pm): the order its conditions act in.
const INVALID_ORDER: [&str; 9] = [
    "PM_INVALID_BRK_B2",
    "PM_INVALID_BRKPB_P2",
    "PM_INVALID_RET_P2",
    "PM_INVALID_RET_P3",
    "PM_INVALID_PULL_L1",
    "PM_INVALID_PULL_L2",
    "PM_INVALID_REV_R2",
    "PM_INVALID_MOM_M2",
    "PM_INVALID_EVT_E2",
];

/// Splits the old sidecar into the judgment memory and the host's remainder (map §L).
pub fn from_manage_memory(old: &Value) -> Result<(JudgeMemory, Value), MigrateError> {
    let mut rest = old
        .as_object()
        .cloned()
        .ok_or_else(|| MigrateError::Shape("not an object".to_owned()))?;
    let mut machines = BTreeMap::new();

    match rest.remove("stage") {
        Some(Value::String(stage)) if stage == "INITIAL_RISK" => {}
        Some(other) => {
            return Err(MigrateError::Unrepresentable(format!(
                "stage {other} (only INITIAL_RISK: the TP lattice is retired, K3)"
            )));
        }
        None => return Err(MigrateError::Shape("no stage".to_owned())),
    }

    let mut pm = MachineMemory {
        state: "Live".to_owned(),
        ..MachineMemory::default()
    };
    for key in PM_VALUES {
        if let Some(value) = rest.remove(key) {
            pm.values.insert(key.to_owned(), value);
        }
    }
    if let Some(low) = rest.remove("mom_day_low") {
        pm.frozen.insert("mom_day_low".to_owned(), low);
    }
    if let Some(zone) = rest.remove("protected_zone") {
        pm.frozen.insert("protected_zone".to_owned(), zone);
    }
    if let Some(mark) = rest.remove("breakout") {
        pm.frozen.insert("breakout_bar".to_owned(), mark);
    }
    machines.insert("pm".to_owned(), pm);
    // FLOW-1018 §1-7: the TP1 machine — its state, and the lines as the host keeps them.
    if let Some(tp) = rest.remove("tp") {
        let mut tp = match tp {
            Value::Object(tp) => tp,
            other => return Err(MigrateError::Shape(format!("tp {other}"))),
        };
        let state = match tp.remove("state") {
            Some(Value::String(state)) => state,
            other => return Err(MigrateError::Shape(format!("tp.state {other:?}"))),
        };
        let mut tp1 = MachineMemory {
            state,
            ..MachineMemory::default()
        };
        tp1.frozen.insert("tp".to_owned(), Value::Object(tp));
        machines.insert("pm.tp1".to_owned(), tp1);
    }

    let mut ladder_rest = match rest.remove("ladder") {
        Some(Value::Object(ladder)) => Some(ladder),
        Some(other) => return Err(MigrateError::Shape(format!("ladder {other}"))),
        None => None,
    };
    let exit_wanted = match ladder_rest
        .as_mut()
        .map(|ladder| ladder.remove("exit_wanted"))
    {
        Some(Some(Value::Bool(wanted))) => wanted,
        Some(Some(other)) => return Err(MigrateError::Shape(format!("exit_wanted {other}"))),
        Some(None) => return Err(MigrateError::Shape("ladder without exit_wanted".to_owned())),
        None => false,
    };

    let x_exit = rest.remove("x_exit");
    let exit_state = match &x_exit {
        Some(Value::String(cause)) if cause == "EXIT_BY_AVG_STOP_LOSS" => "XBrokenLoss".to_owned(),
        Some(Value::String(cause)) if cause == "EXIT_BY_AVG_TAKE_PROFIT" => {
            "XBrokenProfit".to_owned()
        }
        Some(Value::String(cause)) if cause == "EXIT_BAND_REJECT_TAKE_PROFIT" => {
            "BandRejected".to_owned()
        }
        Some(other) => {
            return Err(MigrateError::Unrepresentable(format!("x_exit {other}")));
        }
        None if exit_wanted => "StarterExitWanted".to_owned(),
        None => "Holding".to_owned(),
    };
    let mut exit = MachineMemory {
        state: exit_state,
        ..MachineMemory::default()
    };
    if x_exit.is_some() && exit_wanted {
        // Both kept today: EXIT_BY_AVG owns the way out, the wanted starter exit waits beside.
        exit.values
            .insert("exit_wanted".to_owned(), Value::Bool(true));
    }
    for key in [
        "x_confirm",
        "x_not_ready",
        "adverse_reduced",
        "adverse_trims",
    ] {
        if let Some(value) = rest.remove(key) {
            exit.values.insert(key.to_owned(), value);
        }
    }
    machines.insert("exit".to_owned(), exit);

    // The extended machine (D6): held only while a breach the account could not order in
    // waits for the regular open; Quiet is its absence.
    match rest.remove("ext_unorderable") {
        None | Some(Value::Bool(false)) => {}
        Some(Value::Bool(true)) => {
            machines.insert(
                "extended".to_owned(),
                MachineMemory {
                    state: "BreachedUnorderable".to_owned(),
                    ..MachineMemory::default()
                },
            );
        }
        Some(other) => return Err(MigrateError::Shape(format!("ext_unorderable {other}"))),
    }

    if let Some(zone) = rest.remove("zone") {
        let zone = zone
            .as_object()
            .cloned()
            .ok_or_else(|| MigrateError::Shape("zone".to_owned()))?;
        split_zone(zone, &mut machines)?;
    }

    if let Some(invalid) = rest.remove("invalid") {
        let invalid = invalid
            .as_object()
            .cloned()
            .ok_or_else(|| MigrateError::Shape("invalid".to_owned()))?;
        machines.insert("invalid".to_owned(), split_invalid(invalid)?);
    }

    if let Some(mut ladder) = ladder_rest {
        let mut memory = MachineMemory {
            state: "Ladder".to_owned(),
            ..MachineMemory::default()
        };
        for key in LADDER_VALUES {
            if let Some(value) = ladder.remove(key) {
                memory.values.insert(key.to_owned(), value);
            }
        }
        let rearm = match ladder.remove("rearm_off") {
            None => "On",
            Some(Value::String(off)) if off == "KILL" => "OffKill",
            Some(Value::String(off)) if off == "SCENARIO_CLOSED" => "OffScenarioClosed",
            Some(other) => return Err(MigrateError::Shape(format!("rearm_off {other}"))),
        };
        machines.insert("ladder".to_owned(), memory);
        machines.insert(
            "ladder.rearm".to_owned(),
            MachineMemory {
                state: rearm.to_owned(),
                ..MachineMemory::default()
            },
        );
        rest.insert("ladder".to_owned(), Value::Object(ladder));
    }

    Ok((
        JudgeMemory {
            version: JUDGE_MEMORY_VERSION,
            machines,
        },
        Value::Object(rest),
    ))
}

fn split_zone(
    mut zone: Map<String, Value>,
    machines: &mut BTreeMap<String, MachineMemory>,
) -> Result<(), MigrateError> {
    let flag = |zone: &mut Map<String, Value>, key: &str| -> Result<bool, MigrateError> {
        match zone.remove(key) {
            None => Ok(false),
            Some(Value::Bool(flag)) => Ok(flag),
            Some(other) => Err(MigrateError::Shape(format!("zone.{key} {other}"))),
        }
    };
    let watch = zone.remove("watch");
    let touched = flag(&mut zone, "touched")?;
    let broken = zone.remove("broken");
    let retested = flag(&mut zone, "retested")?;
    // FLOW-1018 §1-7(g): zone.tp is retired — a rejection takes no profit — so an older document's
    // waiting take-profit is read (its shape checked) and dropped.
    flag(&mut zone, "take_profit")?;
    let pending_add = zone.remove("pending_add");
    let adds_at_pending = zone.remove("adds_at_pending");

    let resist_state = match (&watch, touched) {
        (Some(_), true) => "Touched",
        (Some(_), false) => "Watching",
        (None, false) => "Idle",
        (None, true) => {
            return Err(MigrateError::Unrepresentable(
                "zone touched with no band watched".to_owned(),
            ));
        }
    };
    let mut resist = MachineMemory {
        state: resist_state.to_owned(),
        ..MachineMemory::default()
    };
    if let Some(watch) = watch {
        resist.args.insert("watch".to_owned(), watch);
    }
    for key in ZONE_VALUES {
        if let Some(value) = zone.remove(key) {
            resist.values.insert(key.to_owned(), value);
        }
    }
    if let Some((key, _)) = zone.iter().next() {
        return Err(MigrateError::Shape(format!(
            "zone.{key} is not a field it knows"
        )));
    }

    let support_state = match (&broken, retested) {
        (Some(_), true) => "Retested",
        (Some(_), false) => "Broken",
        (None, false) => "None",
        (None, true) => {
            return Err(MigrateError::Unrepresentable(
                "zone retested with no band broken".to_owned(),
            ));
        }
    };
    let mut support = MachineMemory {
        state: support_state.to_owned(),
        ..MachineMemory::default()
    };
    if let Some(broken) = broken {
        support.args.insert("broken".to_owned(), broken);
    }

    let add_state = match &pending_add {
        None => "None",
        Some(Value::String(code)) if code == "PM_ADD_ZONE_BREAKOUT" => "PendingBreakout",
        Some(Value::String(code)) if code == "PM_ADD_ZONE_RETEST" => "PendingRetest",
        Some(other) => return Err(MigrateError::Shape(format!("zone.pending_add {other}"))),
    };
    let mut add = MachineMemory {
        state: add_state.to_owned(),
        ..MachineMemory::default()
    };
    if let Some(count) = adds_at_pending {
        add.args.insert("adds_at_pending".to_owned(), count);
    }

    machines.insert("zone.resist".to_owned(), resist);
    machines.insert("zone.support".to_owned(), support);
    machines.insert("zone.add".to_owned(), add);
    Ok(())
}

fn split_invalid(mut invalid: Map<String, Value>) -> Result<MachineMemory, MigrateError> {
    let mut memory = MachineMemory {
        state: "Watching".to_owned(),
        ..MachineMemory::default()
    };
    for key in ["level", "entry_bar_low", "gap_mid"] {
        if let Some(value) = invalid.remove(key) {
            memory.frozen.insert(key.to_owned(), value);
        }
    }
    let held = match invalid.remove("held") {
        None => Vec::new(),
        Some(Value::Array(held)) => held,
        Some(other) => return Err(MigrateError::Shape(format!("invalid.held {other}"))),
    };
    if let Some((key, _)) = invalid.iter().next() {
        return Err(MigrateError::Shape(format!(
            "invalid.{key} is not a field it knows"
        )));
    }
    let mut lot = BTreeMap::new();
    for mark in held {
        let mut mark = mark
            .as_object()
            .cloned()
            .ok_or_else(|| MigrateError::Shape("invalid.held mark".to_owned()))?;
        let code = match mark.remove("code") {
            Some(Value::String(code)) if INVALID_ORDER.contains(&code.as_str()) => code,
            other => return Err(MigrateError::Shape(format!("invalid.held code {other:?}"))),
        };
        let raise_to = mark.remove("raise_to");
        match (code.as_str(), raise_to) {
            (_, None) => {}
            ("PM_INVALID_BRK_B2", Some(level)) => {
                memory.frozen.insert("brk_b2_raise".to_owned(), level);
            }
            ("PM_INVALID_REV_R2", Some(level)) => {
                memory.frozen.insert("rev_r2_raise".to_owned(), level);
            }
            ("PM_INVALID_MOM_M2", Some(level)) => {
                if memory.frozen.get("entry_bar_low") != Some(&level) {
                    return Err(MigrateError::Unrepresentable(
                        "PM_INVALID_MOM_M2 raised to a level other than the frozen entry bar low"
                            .to_owned(),
                    ));
                }
            }
            (code, Some(_)) => {
                return Err(MigrateError::Unrepresentable(format!(
                    "{code} carries a raise level"
                )));
            }
        }
        if lot.insert(code.clone(), Value::Object(mark)).is_some() {
            return Err(MigrateError::Unrepresentable(format!("{code} held twice")));
        }
    }
    if !lot.is_empty() {
        memory.recorded.insert(LOT_SUBJECT.to_owned(), lot);
    }
    Ok(memory)
}

/// Rebuilds the old sidecar from the judgment memory and the host's remainder: the inverse of
/// [`from_manage_memory`] (the rehearsal's round trip).
pub fn to_manage_memory(memory: &JudgeMemory, rest: &Value) -> Result<Value, MigrateError> {
    let mut old = rest
        .as_object()
        .cloned()
        .ok_or_else(|| MigrateError::Shape("remainder not an object".to_owned()))?;
    let machine = |id: &str| memory.machines.get(id);
    old.insert("stage".to_owned(), Value::String("INITIAL_RISK".to_owned()));

    let pm = machine("pm").ok_or_else(|| MigrateError::Shape("no pm machine".to_owned()))?;
    for (key, value) in &pm.values {
        old.insert(key.clone(), value.clone());
    }
    if let Some(low) = pm.frozen.get("mom_day_low") {
        old.insert("mom_day_low".to_owned(), low.clone());
    }
    if let Some(zone) = pm.frozen.get("protected_zone") {
        old.insert("protected_zone".to_owned(), zone.clone());
    }
    if let Some(mark) = pm.frozen.get("breakout_bar") {
        old.insert("breakout".to_owned(), mark.clone());
    }
    if let Some(tp1) = machine("pm.tp1") {
        let mut tp = match tp1.frozen.get("tp") {
            Some(Value::Object(tp)) => tp.clone(),
            other => return Err(MigrateError::Shape(format!("pm.tp1 frozen tp {other:?}"))),
        };
        tp.insert("state".to_owned(), Value::String(tp1.state.clone()));
        old.insert("tp".to_owned(), Value::Object(tp));
    }

    let exit = machine("exit").ok_or_else(|| MigrateError::Shape("no exit machine".to_owned()))?;
    let mut exit_wanted = exit.state == "StarterExitWanted";
    match exit.state.as_str() {
        "XBrokenLoss" => {
            old.insert(
                "x_exit".to_owned(),
                Value::String("EXIT_BY_AVG_STOP_LOSS".to_owned()),
            );
        }
        "XBrokenProfit" => {
            old.insert(
                "x_exit".to_owned(),
                Value::String("EXIT_BY_AVG_TAKE_PROFIT".to_owned()),
            );
        }
        "BandRejected" => {
            old.insert(
                "x_exit".to_owned(),
                Value::String("EXIT_BAND_REJECT_TAKE_PROFIT".to_owned()),
            );
        }
        "Holding" | "StarterExitWanted" => {}
        other => return Err(MigrateError::Shape(format!("exit state {other}"))),
    }
    match machine("extended").map(|extended| extended.state.as_str()) {
        Some("BreachedUnorderable") => {
            old.insert("ext_unorderable".to_owned(), Value::Bool(true));
        }
        None | Some("Quiet") => {}
        Some(other) => return Err(MigrateError::Shape(format!("extended state {other}"))),
    }
    for (key, value) in &exit.values {
        if key == "exit_wanted" {
            exit_wanted = value == &Value::Bool(true);
        } else {
            old.insert(key.clone(), value.clone());
        }
    }

    if let Some(resist) = machine("zone.resist") {
        let mut zone = Map::new();
        for (key, value) in &resist.values {
            zone.insert(key.clone(), value.clone());
        }
        if let Some(watch) = resist.args.get("watch") {
            zone.insert("watch".to_owned(), watch.clone());
        }
        if resist.state == "Touched" {
            zone.insert("touched".to_owned(), Value::Bool(true));
        }
        if let Some(support) = machine("zone.support") {
            if let Some(broken) = support.args.get("broken") {
                zone.insert("broken".to_owned(), broken.clone());
            }
            if support.state == "Retested" {
                zone.insert("retested".to_owned(), Value::Bool(true));
            }
        }
        if let Some(add) = machine("zone.add") {
            match add.state.as_str() {
                "PendingBreakout" => {
                    zone.insert(
                        "pending_add".to_owned(),
                        Value::String("PM_ADD_ZONE_BREAKOUT".to_owned()),
                    );
                }
                "PendingRetest" => {
                    zone.insert(
                        "pending_add".to_owned(),
                        Value::String("PM_ADD_ZONE_RETEST".to_owned()),
                    );
                }
                _ => {}
            }
            if let Some(count) = add.args.get("adds_at_pending") {
                zone.insert("adds_at_pending".to_owned(), count.clone());
            }
        }
        old.insert("zone".to_owned(), Value::Object(zone));
    }

    if let Some(invalid) = machine("invalid") {
        let mut doc = Map::new();
        for key in ["level", "entry_bar_low", "gap_mid"] {
            if let Some(value) = invalid.frozen.get(key) {
                doc.insert(key.to_owned(), value.clone());
            }
        }
        let mut held: Vec<(i64, usize, Value)> = Vec::new();
        if let Some(lot) = invalid.recorded.get(LOT_SUBJECT) {
            for (code, kept) in lot {
                let mut mark = kept
                    .as_object()
                    .cloned()
                    .ok_or_else(|| MigrateError::Shape(format!("{code} record")))?;
                let raise_to = match code.as_str() {
                    "PM_INVALID_BRK_B2" => invalid.frozen.get("brk_b2_raise"),
                    "PM_INVALID_REV_R2" => invalid.frozen.get("rev_r2_raise"),
                    "PM_INVALID_MOM_M2" => invalid.frozen.get("entry_bar_low"),
                    _ => None,
                };
                if let Some(level) = raise_to {
                    mark.insert("raise_to".to_owned(), level.clone());
                }
                let at_ns = mark
                    .get("at_ns")
                    .and_then(Value::as_i64)
                    .unwrap_or(i64::MIN);
                let rank = INVALID_ORDER
                    .iter()
                    .position(|known| *known == code.as_str())
                    .ok_or_else(|| MigrateError::Shape(format!("{code} is no invalidation")))?;
                mark.insert("code".to_owned(), Value::String(code.clone()));
                held.push((at_ns, rank, Value::Object(mark)));
            }
        }
        held.sort_by_key(|(at_ns, rank, _)| (*at_ns, *rank));
        if !held.is_empty() {
            doc.insert(
                "held".to_owned(),
                Value::Array(held.into_iter().map(|(_, _, mark)| mark).collect()),
            );
        }
        old.insert("invalid".to_owned(), Value::Object(doc));
    }

    if let Some(ladder) = machine("ladder") {
        let mut doc = match old.remove("ladder") {
            Some(Value::Object(doc)) => doc,
            _ => {
                return Err(MigrateError::Shape(
                    "a ladder machine with no ladder remainder".to_owned(),
                ));
            }
        };
        for (key, value) in &ladder.values {
            doc.insert(key.clone(), value.clone());
        }
        doc.insert("exit_wanted".to_owned(), Value::Bool(exit_wanted));
        match machine("ladder.rearm").map(|rearm| rearm.state.as_str()) {
            Some("OffKill") => {
                doc.insert("rearm_off".to_owned(), Value::String("KILL".to_owned()));
            }
            Some("OffScenarioClosed") => {
                doc.insert(
                    "rearm_off".to_owned(),
                    Value::String("SCENARIO_CLOSED".to_owned()),
                );
            }
            Some("On") | None => {}
            Some(other) => return Err(MigrateError::Shape(format!("ladder.rearm state {other}"))),
        }
        old.insert("ladder".to_owned(), Value::Object(doc));
    }
    Ok(Value::Object(old))
}
