//! EB-3 WaitBetter — inside the entry band, wait for a better fill or take a
//! loose one: a weighted sum of `[0, 1]` wait hints against a family
//! threshold.
//!
//! A rule-for-rule port of `stockbot/entry/wait_better.py` (STR-25,
//! 2026-10-03; the Python was deleted with it), pinned against the Python's
//! own outputs by `tests/fixtures/wait_better_parity.json`
//! (`gen_wait_better_parity.py`):
//!
//! * the composition is a **weighted sum**, never an AND cascade;
//! * a missing, non-finite or non-numeric hint contributes **0** (the axis is
//!   skipped, not the whole verdict) and a value is clamped into `[0, 1]`;
//! * no hint at all → score 0 → a **loose fill**, not a wait;
//! * a disabled policy (the scalp family) always fills loose;
//! * invalidation is a hard gate **outside** this sum (not here), and an edge
//!   force (`band_advance`) wins over it.
//!
//! The family priors (weights summing to 1, thresholds 0.35–0.50) are the
//! legacy's unmeasured priors, carried over unchanged — nothing here is a new
//! weight. Observation scope only: no runner path calls this yet.
//!
//! Pure: no clock, no I/O, no environment.

use std::collections::BTreeMap;

/// `WB-RVOL-DECAY`: relative volume decaying from its peak.
pub const WB_RVOL_DECAY: &str = "WB-RVOL-DECAY";
/// `WB-ATR-EXT`: not over-extended from the level in ATRs.
pub const WB_ATR_EXT: &str = "WB-ATR-EXT";
/// `WB-LEVEL-GAP`: the ideal level not reached yet.
pub const WB_LEVEL_GAP: &str = "WB-LEVEL-GAP";
/// `WB-HOLD-N`: hold count.
pub const WB_HOLD_N: &str = "WB-HOLD-N";
/// `WB-SPREAD`: spread.
pub const WB_SPREAD: &str = "WB-SPREAD";
/// `WB-TIME-MIN`: minimum time in band.
pub const WB_TIME_MIN: &str = "WB-TIME-MIN";
/// `WB-RETEST-TOUCH`: retest touch.
pub const WB_RETEST_TOUCH: &str = "WB-RETEST-TOUCH";

/// Every known hint id (`KNOWN_WB_SIGNALS`).
pub const KNOWN_SIGNALS: [&str; 7] = [
    WB_ATR_EXT,
    WB_HOLD_N,
    WB_LEVEL_GAP,
    WB_RETEST_TOUCH,
    WB_RVOL_DECAY,
    WB_SPREAD,
    WB_TIME_MIN,
];

/// The scenario-template family vocabulary the policies are keyed by.
pub const FAMILY_SUPPORT: &str = "FIXED_SUPPORT";
pub const FAMILY_RETEST: &str = "RETEST";
pub const FAMILY_OPEN: &str = "OPEN_UPSIDE";
pub const FAMILY_ORB: &str = "ORB";
pub const FAMILY_RECLAIM: &str = "RECLAIM";
pub const FAMILY_SCALP: &str = "IMMEDIATE_SCALP";
pub const FAMILY_EVENT: &str = "EVENT";
pub const FAMILY_DEFAULT: &str = "DEFAULT_CONSERVATIVE";

/// Why a policy or a scaler parameter was refused — the Python's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitError(pub String);

impl std::fmt::Display for WaitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WaitError {}

/// One family's wait policy (`WaitBetterPolicy`).
#[derive(Clone, Debug, PartialEq)]
pub struct WaitPolicy {
    family: String,
    signals: Vec<(&'static str, f64)>,
    thr: f64,
    enabled: bool,
}

impl WaitPolicy {
    /// A validated policy: a non-empty family, known hint ids with finite
    /// non-negative weights (equal lengths), a finite non-negative threshold.
    pub fn new(
        family: &str,
        signal_ids: &[&str],
        weights: &[f64],
        thr: f64,
        enabled: bool,
    ) -> Result<WaitPolicy, WaitError> {
        if family.trim().is_empty() {
            return Err(WaitError(
                "WaitBetterPolicy.family must be non-empty".into(),
            ));
        }
        if signal_ids.len() != weights.len() {
            return Err(WaitError(format!(
                "signal_ids/weights length mismatch: {} vs {}",
                signal_ids.len(),
                weights.len()
            )));
        }
        let mut signals = Vec::with_capacity(signal_ids.len());
        for id in signal_ids {
            let Some(known) = KNOWN_SIGNALS.iter().find(|k| *k == id) else {
                return Err(WaitError(format!("unknown wait signal id: '{id}'")));
            };
            signals.push((*known, 0.0));
        }
        for (slot, &w) in signals.iter_mut().zip(weights) {
            if !(w.is_finite() && w >= 0.0) {
                return Err(WaitError(format!(
                    "weight must be finite >= 0, got {}",
                    repr(w)
                )));
            }
            slot.1 = w;
        }
        if !(thr.is_finite() && thr >= 0.0) {
            return Err(WaitError(format!(
                "thr must be finite >= 0, got {}",
                repr(thr)
            )));
        }
        Ok(WaitPolicy {
            family: family.to_string(),
            signals,
            thr,
            enabled,
        })
    }

    /// The family.
    pub fn family(&self) -> &str {
        &self.family
    }

    /// `(hint id, weight)` in policy order.
    pub fn signals(&self) -> &[(&'static str, f64)] {
        &self.signals
    }

    /// The wait threshold.
    pub fn thr(&self) -> f64 {
        self.thr
    }

    /// Whether the policy can wait at all.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// The same policy with `enabled` replaced (`dataclasses.replace`).
    pub fn with_enabled(mut self, enabled: bool) -> WaitPolicy {
        self.enabled = enabled;
        self
    }
}

/// `evaluate_wait_better`'s verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitVerdict {
    /// `Σ wᵢ sᵢ`.
    pub score: f64,
    /// Wait inside the band (`enabled ∧ score ≥ thr`).
    pub wait_better: bool,
    /// Fill loosely (the complement of `wait_better`).
    pub loose_fill: bool,
    /// The policy threshold.
    pub thr: f64,
    /// The policy family.
    pub family: String,
    /// `(id, sᵢ, wᵢsᵢ)` in policy order (empty when disabled).
    pub contributions: Vec<(&'static str, f64, f64)>,
}

/// `evaluate_wait_better`. `features` maps a hint id to its value; a missing
/// id, a non-finite value (and, upstream, any non-number) contributes 0, a
/// finite value is clamped into `[0, 1]`. `None` = every hint missing.
pub fn evaluate(features: Option<&BTreeMap<String, f64>>, policy: &WaitPolicy) -> WaitVerdict {
    if !policy.enabled {
        return WaitVerdict {
            score: 0.0,
            wait_better: false,
            loose_fill: true,
            thr: policy.thr,
            family: policy.family.clone(),
            contributions: Vec::new(),
        };
    }
    let mut score = 0.0_f64;
    let mut contributions = Vec::with_capacity(policy.signals.len());
    for &(id, w) in &policy.signals {
        let s = features
            .and_then(|f| f.get(id))
            .copied()
            .filter(|v| v.is_finite())
            .map_or(0.0, clamp01);
        let c = w * s;
        score += c;
        contributions.push((id, s, c));
    }
    let wait = score >= policy.thr;
    WaitVerdict {
        score,
        wait_better: wait,
        loose_fill: !wait,
        thr: policy.thr,
        family: policy.family.clone(),
        contributions,
    }
}

/// `_clamp01`: not `f64::clamp`, which keeps a `-0.0` the Python returns as `0.0`.
#[allow(clippy::manual_clamp)]
fn clamp01(x: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else if x >= 1.0 {
        1.0
    } else {
        x
    }
}

// ── optional raw → [0, 1] scalers ───────────────────────────────────────────

/// `score_rvol_decay`: 1 when the current relative volume is at or below
/// `k` × its peak (decelerating = a wait hint), 0 at or above the peak,
/// linear between. `Ok(None)` when an input is missing or unusable.
pub fn score_rvol_decay(
    now: Option<f64>,
    peak: Option<f64>,
    k: f64,
) -> Result<Option<f64>, WaitError> {
    let (Some(now), Some(peak)) = (now, peak) else {
        return Ok(None);
    };
    if !(now.is_finite() && peak.is_finite() && peak > 0.0) {
        return Ok(None);
    }
    if !(k.is_finite() && 0.0 < k && k <= 1.0) {
        return Err(WaitError(format!("k must be in (0,1], got {}", repr(k))));
    }
    let ratio = now / peak;
    if ratio >= 1.0 {
        return Ok(Some(0.0));
    }
    if ratio <= k {
        return Ok(Some(1.0));
    }
    Ok(Some(clamp01((1.0 - ratio) / (1.0 - k))))
}

/// `score_level_gap`: 0 within `eps_frac` of the ideal level, 1 at twice it
/// or more, linear between.
pub fn score_level_gap(
    mark: Option<f64>,
    level: Option<f64>,
    eps_frac: f64,
) -> Result<Option<f64>, WaitError> {
    let (Some(mark), Some(level)) = (mark, level) else {
        return Ok(None);
    };
    if !(mark.is_finite() && level.is_finite() && level > 0.0 && mark > 0.0) {
        return Ok(None);
    }
    if !(eps_frac.is_finite() && eps_frac > 0.0) {
        return Err(WaitError(format!(
            "eps_frac must be > 0, got {}",
            repr(eps_frac)
        )));
    }
    let dist = (mark - level).abs() / level;
    if dist <= eps_frac {
        return Ok(Some(0.0));
    }
    Ok(Some(clamp01((dist - eps_frac) / eps_frac)))
}

/// `score_atr_ext`: 1 at the level, falling to 0 at `thr_atr` ATRs away.
pub fn score_atr_ext(
    mark: Option<f64>,
    level: Option<f64>,
    atr: Option<f64>,
    thr_atr: f64,
) -> Result<Option<f64>, WaitError> {
    let (Some(mark), Some(level), Some(atr)) = (mark, level, atr) else {
        return Ok(None);
    };
    if ![mark, level, atr].iter().all(|x| x.is_finite()) || atr <= 0.0 {
        return Ok(None);
    }
    if !(thr_atr.is_finite() && thr_atr > 0.0) {
        return Err(WaitError(format!(
            "thr_atr must be > 0, got {}",
            repr(thr_atr)
        )));
    }
    let ext = (mark - level).abs() / atr;
    if ext >= thr_atr {
        return Ok(Some(0.0));
    }
    Ok(Some(clamp01(1.0 - ext / thr_atr)))
}

/// `score_time_min`: a weak time hint — 1 up to `t0` seconds in the band,
/// falling to 0 at `2·t0`.
pub fn score_time_min(t_in_band_sec: Option<f64>, t0_sec: f64) -> Result<Option<f64>, WaitError> {
    let Some(t) = t_in_band_sec else {
        return Ok(None);
    };
    if !t.is_finite() || t < 0.0 {
        return Ok(None);
    }
    if !(t0_sec.is_finite() && t0_sec > 0.0) {
        return Err(WaitError(format!(
            "t0_sec must be > 0, got {}",
            repr(t0_sec)
        )));
    }
    if t <= 0.0 {
        return Ok(Some(1.0));
    }
    if t >= 2.0 * t0_sec {
        return Ok(Some(0.0));
    }
    if t <= t0_sec {
        return Ok(Some(1.0));
    }
    Ok(Some(clamp01(1.0 - (t - t0_sec) / t0_sec)))
}

// ── family priors ───────────────────────────────────────────────────────────

fn prior(family: &str, ids: &[&str], weights: &[f64], thr: f64, enabled: bool) -> WaitPolicy {
    WaitPolicy::new(family, ids, weights, thr, enabled).expect("the priors are valid")
}

/// `policy_for_family`: the family's prior; an unknown, empty or missing
/// family is `DEFAULT_CONSERVATIVE`.
pub fn policy_for_family(family: Option<&str>) -> WaitPolicy {
    let Some(family) = family.filter(|f| !f.trim().is_empty()) else {
        return default_policy();
    };
    match family {
        FAMILY_SUPPORT => prior(
            FAMILY_SUPPORT,
            &[WB_LEVEL_GAP, WB_RVOL_DECAY, WB_TIME_MIN],
            &[0.50, 0.30, 0.20],
            0.35,
            true,
        ),
        FAMILY_RETEST => prior(
            FAMILY_RETEST,
            &[WB_RETEST_TOUCH, WB_HOLD_N, WB_LEVEL_GAP],
            &[0.45, 0.30, 0.25],
            0.45,
            true,
        ),
        FAMILY_OPEN => prior(
            FAMILY_OPEN,
            &[WB_RVOL_DECAY, WB_ATR_EXT],
            &[0.55, 0.45],
            0.35,
            true,
        ),
        FAMILY_ORB => prior(
            FAMILY_ORB,
            &[WB_RETEST_TOUCH, WB_RVOL_DECAY, WB_HOLD_N],
            &[0.40, 0.35, 0.25],
            0.40,
            true,
        ),
        FAMILY_RECLAIM => prior(
            FAMILY_RECLAIM,
            &[WB_LEVEL_GAP, WB_HOLD_N],
            &[0.55, 0.45],
            0.40,
            true,
        ),
        FAMILY_SCALP => prior(FAMILY_SCALP, &[], &[], 1.0, false),
        FAMILY_EVENT => prior(FAMILY_EVENT, &[WB_TIME_MIN], &[1.0], 0.50, true),
        _ => default_policy(),
    }
}

fn default_policy() -> WaitPolicy {
    prior(
        FAMILY_DEFAULT,
        &[WB_LEVEL_GAP, WB_RVOL_DECAY],
        &[0.60, 0.40],
        0.40,
        true,
    )
}

/// `repr(float)` for the messages.
fn repr(value: f64) -> String {
    crate::external_context::py_float_repr(value)
}
