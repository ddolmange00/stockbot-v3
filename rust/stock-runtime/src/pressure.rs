//! The resource degradation ladder (`aibrain/intake/IN-0042.md`,
//! `plan/OPS.md` OPS-15).
//!
//! > NORMAL → PRESSURE(research·full scan·optional enrichment 축소, HOT·PM·
//! > execution 유지) → CRITICAL(신규 위험 중단·보호/reconcile 최우선),
//! > OOM/저용량 직전 durable flush 1회.
//!
//! Three properties make this useful rather than decorative:
//!
//! * **It measures nothing itself.** RSS, free disk and queue occupancy arrive
//!   as a [`PressureInput`] value. There is no `SystemTime`, no `/proc`, no
//!   `GetProcessMemoryInfo` in this crate, so a ladder test is a fixture rather
//!   than a machine under load.
//! * **It only ever narrows.** [`Permits::for_level`] is monotone: stepping up
//!   a level never grants a permit the level below withheld, which is what makes
//!   "PRESSURE 에서 HOT·PM·execution 은 유지" and "CRITICAL 에서 보호/reconcile
//!   최우선" checkable instead of aspirational.
//! * **It comes down slowly.** [`PressureGate`] rises the instant an input says
//!   so and falls only after [`PressureThresholds::recover_after`] consecutive
//!   calmer observations, one level at a time, so a single quiet sample cannot
//!   re-enable full scans in the middle of an incident.
//!
//! Ratios are integer parts-per-million throughout. No `f64` enters a control
//! decision (`IMP-CODE-RULES` §3).

use crate::error::RuntimeError;

/// One part per million — the scale every ratio in this module uses.
pub const ONE_PPM: u64 = 1_000_000;

/// The three rungs of the ladder, ordered `Normal < Pressure < Critical`.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum PressureLevel {
    /// Everything runs.
    #[serde(rename = "NORMAL")]
    Normal,
    /// Research, full scan and optional enrichment stand down; hot market,
    /// position management and execution keep running.
    #[serde(rename = "PRESSURE")]
    Pressure,
    /// New risk stops; protection and reconciliation take priority.
    #[serde(rename = "CRITICAL")]
    Critical,
}

impl PressureLevel {
    /// Every level, calmest first.
    pub const ALL: [PressureLevel; 3] = [
        PressureLevel::Normal,
        PressureLevel::Pressure,
        PressureLevel::Critical,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            PressureLevel::Normal => "NORMAL",
            PressureLevel::Pressure => "PRESSURE",
            PressureLevel::Critical => "CRITICAL",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<PressureLevel, RuntimeError> {
        PressureLevel::ALL
            .into_iter()
            .find(|level| level.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }

    /// One rung calmer.
    pub const fn step_down(self) -> PressureLevel {
        match self {
            PressureLevel::Critical => PressureLevel::Pressure,
            PressureLevel::Pressure | PressureLevel::Normal => PressureLevel::Normal,
        }
    }

    /// The level these readings justify, with no hysteresis — the raw ladder.
    ///
    /// Three independent signals, worst one wins:
    ///
    /// * memory: `rss_bytes / rss_budget_bytes` against the RSS thresholds,
    /// * queues: the worst queue's high-water ratio against the queue thresholds,
    /// * disk: free space below [`PressureInput::disk_floor_bytes`] is CRITICAL,
    ///   below `floor × pressure_disk_multiple` is PRESSURE. A floor of `0`
    ///   disables the disk signal.
    pub fn assess(input: &PressureInput, thresholds: &PressureThresholds) -> PressureLevel {
        let rss_ppm = input.rss_ratio_ppm();
        let queue_ppm = u64::from(input.queue_high_water_ratio_ppm());

        let critical = rss_ppm >= u64::from(thresholds.critical_rss_ppm())
            || queue_ppm >= u64::from(thresholds.critical_queue_ppm())
            || input.disk_below_floor();
        if critical {
            return PressureLevel::Critical;
        }

        let pressure = rss_ppm >= u64::from(thresholds.pressure_rss_ppm())
            || queue_ppm >= u64::from(thresholds.pressure_queue_ppm())
            || input.disk_below_multiple(thresholds.pressure_disk_multiple());
        if pressure {
            return PressureLevel::Pressure;
        }
        PressureLevel::Normal
    }
}

impl core::fmt::Display for PressureLevel {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// One observation of the resources the ladder watches.
///
/// Every number is supplied by the caller. The kernel does not know how to read
/// an RSS figure and must not learn.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PressureInput {
    rss_bytes: u64,
    rss_budget_bytes: u64,
    free_disk_bytes: u64,
    disk_floor_bytes: u64,
    queue_high_water_ratio_ppm: u32,
}

impl PressureInput {
    /// Builds an observation.
    ///
    /// A budget of `0` is refused: a ratio against it is undefined, and
    /// answering `NORMAL` for an unknown budget would be exactly the
    /// "missing data ⇒ healthy" downgrade `IMP-CODE-RULES` §12 forbids. A
    /// disk floor of `0` is accepted and means the disk signal is off.
    pub fn new(
        rss_bytes: u64,
        rss_budget_bytes: u64,
        free_disk_bytes: u64,
        disk_floor_bytes: u64,
        queue_high_water_ratio_ppm: u32,
    ) -> Result<PressureInput, RuntimeError> {
        if rss_budget_bytes == 0 {
            return Err(RuntimeError::invalid(
                "PressureInput.rss_budget_bytes",
                "must be greater than zero",
            ));
        }
        if u64::from(queue_high_water_ratio_ppm) > ONE_PPM {
            return Err(RuntimeError::invalid(
                "PressureInput.queue_high_water_ratio_ppm",
                "must not exceed 1_000_000 (100 %)",
            ));
        }
        Ok(PressureInput {
            rss_bytes,
            rss_budget_bytes,
            free_disk_bytes,
            disk_floor_bytes,
            queue_high_water_ratio_ppm,
        })
    }

    /// Resident set size of the process.
    pub const fn rss_bytes(&self) -> u64 {
        self.rss_bytes
    }

    /// The RSS budget this process was given.
    pub const fn rss_budget_bytes(&self) -> u64 {
        self.rss_budget_bytes
    }

    /// Free bytes on the volume the durable state lives on.
    pub const fn free_disk_bytes(&self) -> u64 {
        self.free_disk_bytes
    }

    /// The free-space floor. `0` disables the disk signal.
    pub const fn disk_floor_bytes(&self) -> u64 {
        self.disk_floor_bytes
    }

    /// The worst queue's high-water occupancy, in ppm of its capacity.
    pub const fn queue_high_water_ratio_ppm(&self) -> u32 {
        self.queue_high_water_ratio_ppm
    }

    /// `rss_bytes / rss_budget_bytes` in ppm. Integer division; saturates
    /// instead of wrapping.
    pub const fn rss_ratio_ppm(&self) -> u64 {
        let scaled = (self.rss_bytes as u128) * (ONE_PPM as u128);
        let ratio = scaled / (self.rss_budget_bytes as u128);
        if ratio > u64::MAX as u128 {
            u64::MAX
        } else {
            ratio as u64
        }
    }

    /// Whether free space is under the floor.
    pub const fn disk_below_floor(&self) -> bool {
        self.disk_floor_bytes > 0 && self.free_disk_bytes < self.disk_floor_bytes
    }

    /// Whether free space is under `floor × multiple`.
    pub const fn disk_below_multiple(&self, multiple: u32) -> bool {
        if self.disk_floor_bytes == 0 {
            return false;
        }
        let threshold = (self.disk_floor_bytes as u128) * (multiple as u128);
        (self.free_disk_bytes as u128) < threshold
    }
}

/// Where each rung of the ladder starts.
///
/// There is no default. OPS-15 leaves the per-job RSS/CPU/IO budget table to
/// the runtime configuration, so inventing numbers here would put an unmeasured
/// constant into the control path.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PressureThresholds {
    pressure_rss_ppm: u32,
    critical_rss_ppm: u32,
    pressure_queue_ppm: u32,
    critical_queue_ppm: u32,
    pressure_disk_multiple: u32,
    recover_after: u32,
}

impl PressureThresholds {
    /// Builds a threshold table.
    ///
    /// Refuses a table that cannot express the ladder: a PRESSURE threshold at
    /// or above its CRITICAL threshold (the middle rung would be unreachable),
    /// a ratio above 100 %, a disk multiple below 1 (PRESSURE would trigger
    /// later than CRITICAL) or `recover_after == 0` (recovery with no
    /// hysteresis at all).
    pub fn new(
        pressure_rss_ppm: u32,
        critical_rss_ppm: u32,
        pressure_queue_ppm: u32,
        critical_queue_ppm: u32,
        pressure_disk_multiple: u32,
        recover_after: u32,
    ) -> Result<PressureThresholds, RuntimeError> {
        let ppm_max = ONE_PPM as u32;
        for (field, value) in [
            ("pressure_rss_ppm", pressure_rss_ppm),
            ("critical_rss_ppm", critical_rss_ppm),
            ("pressure_queue_ppm", pressure_queue_ppm),
            ("critical_queue_ppm", critical_queue_ppm),
        ] {
            if value == 0 || value > ppm_max {
                return Err(RuntimeError::invalid(
                    &format!("PressureThresholds.{field}"),
                    "must be in 1..=1_000_000",
                ));
            }
        }
        if pressure_rss_ppm >= critical_rss_ppm {
            return Err(RuntimeError::invalid(
                "PressureThresholds.pressure_rss_ppm",
                "must be below critical_rss_ppm",
            ));
        }
        if pressure_queue_ppm >= critical_queue_ppm {
            return Err(RuntimeError::invalid(
                "PressureThresholds.pressure_queue_ppm",
                "must be below critical_queue_ppm",
            ));
        }
        if pressure_disk_multiple < 1 {
            return Err(RuntimeError::invalid(
                "PressureThresholds.pressure_disk_multiple",
                "must be at least 1",
            ));
        }
        if recover_after == 0 {
            return Err(RuntimeError::invalid(
                "PressureThresholds.recover_after",
                "must be at least 1",
            ));
        }
        Ok(PressureThresholds {
            pressure_rss_ppm,
            critical_rss_ppm,
            pressure_queue_ppm,
            critical_queue_ppm,
            pressure_disk_multiple,
            recover_after,
        })
    }

    /// RSS ratio at which PRESSURE starts.
    pub const fn pressure_rss_ppm(&self) -> u32 {
        self.pressure_rss_ppm
    }

    /// RSS ratio at which CRITICAL starts.
    pub const fn critical_rss_ppm(&self) -> u32 {
        self.critical_rss_ppm
    }

    /// Queue high-water ratio at which PRESSURE starts.
    pub const fn pressure_queue_ppm(&self) -> u32 {
        self.pressure_queue_ppm
    }

    /// Queue high-water ratio at which CRITICAL starts.
    pub const fn critical_queue_ppm(&self) -> u32 {
        self.critical_queue_ppm
    }

    /// Multiple of the disk floor at which PRESSURE starts.
    pub const fn pressure_disk_multiple(&self) -> u32 {
        self.pressure_disk_multiple
    }

    /// Consecutive calmer observations required before stepping down one rung.
    pub const fn recover_after(&self) -> u32 {
        self.recover_after
    }
}

/// What a level allows to run.
///
/// The fields are the workloads `IN-0042` names, and nothing else: the ladder's
/// job is to say which of them stand down, not to describe the system.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Permits {
    /// Research jobs (P5, out of process).
    pub research: bool,
    /// Full universe scan.
    pub full_scan: bool,
    /// Enrichment that a decision can be made without.
    pub optional_enrichment: bool,
    /// Hot market ingestion. Stays on at every level — protection needs prices.
    pub hot_market: bool,
    /// Position management ticks.
    pub position_management: bool,
    /// Order execution and its reports.
    pub execution: bool,
    /// Opening *new* risk: new entries, adds, pyramiding.
    pub new_risk: bool,
    /// Protective action on open positions (stops, kill, forced exit).
    pub protection: bool,
    /// Broker reconciliation.
    pub reconcile: bool,
}

impl Permits {
    /// The permits of a level (`IN-0042`, OPS-15).
    ///
    /// | permit | NORMAL | PRESSURE | CRITICAL |
    /// |---|---|---|---|
    /// | `research` | yes | no | no |
    /// | `full_scan` | yes | no | no |
    /// | `optional_enrichment` | yes | no | no |
    /// | `hot_market` | yes | yes | yes |
    /// | `position_management` | yes | yes | yes |
    /// | `execution` | yes | yes | yes |
    /// | `new_risk` | yes | yes | **no** |
    /// | `protection` | yes | yes | yes |
    /// | `reconcile` | yes | yes | yes |
    pub const fn for_level(level: PressureLevel) -> Permits {
        match level {
            PressureLevel::Normal => Permits {
                research: true,
                full_scan: true,
                optional_enrichment: true,
                hot_market: true,
                position_management: true,
                execution: true,
                new_risk: true,
                protection: true,
                reconcile: true,
            },
            PressureLevel::Pressure => Permits {
                research: false,
                full_scan: false,
                optional_enrichment: false,
                hot_market: true,
                position_management: true,
                execution: true,
                new_risk: true,
                protection: true,
                reconcile: true,
            },
            PressureLevel::Critical => Permits {
                research: false,
                full_scan: false,
                optional_enrichment: false,
                hot_market: true,
                position_management: true,
                execution: true,
                new_risk: false,
                protection: true,
                reconcile: true,
            },
        }
    }

    /// Every permit as `(name, allowed)`, in declaration order — so a caller
    /// (and the goldens) can walk the whole set without naming each field.
    pub const fn as_pairs(&self) -> [(&'static str, bool); 9] {
        [
            ("research", self.research),
            ("full_scan", self.full_scan),
            ("optional_enrichment", self.optional_enrichment),
            ("hot_market", self.hot_market),
            ("position_management", self.position_management),
            ("execution", self.execution),
            ("new_risk", self.new_risk),
            ("protection", self.protection),
            ("reconcile", self.reconcile),
        ]
    }

    /// Whether `self` allows nothing that `wider` withholds — the monotonicity
    /// the ladder must never break.
    pub fn is_no_wider_than(&self, wider: &Permits) -> bool {
        self.as_pairs()
            .into_iter()
            .zip(wider.as_pairs())
            .all(|((_, mine), (_, theirs))| !mine || theirs)
    }
}

/// The outcome of one observation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PressureStep {
    /// The level in force after this observation (hysteresis applied).
    pub level: PressureLevel,
    /// What that level allows.
    pub permits: Permits,
    /// The raw reading, before hysteresis. Kept so an operator can see the
    /// machine is calmer than the gate is willing to admit yet.
    pub assessed: PressureLevel,
    /// `true` exactly once in this gate's life: on the first entry into
    /// CRITICAL. `IN-0042` asks for one durable flush before OOM/low disk and
    /// explicitly warns against making things worse with repeated flushes, so
    /// the flag is never re-armed — not on recovery, not on re-entry.
    pub durable_flush_once: bool,
}

/// The ladder with hysteresis and the one-shot durable flush.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PressureGate {
    thresholds: PressureThresholds,
    level: PressureLevel,
    calm_observations: u32,
    durable_flush_fired: bool,
}

impl PressureGate {
    /// A gate that starts at NORMAL.
    pub const fn new(thresholds: PressureThresholds) -> PressureGate {
        PressureGate {
            thresholds,
            level: PressureLevel::Normal,
            calm_observations: 0,
            durable_flush_fired: false,
        }
    }

    /// The level currently in force.
    pub const fn level(&self) -> PressureLevel {
        self.level
    }

    /// What the current level allows.
    pub const fn permits(&self) -> Permits {
        Permits::for_level(self.level)
    }

    /// The thresholds in use.
    pub const fn thresholds(&self) -> PressureThresholds {
        self.thresholds
    }

    /// Consecutive calmer observations counted so far.
    pub const fn calm_observations(&self) -> u32 {
        self.calm_observations
    }

    /// Whether the one durable flush has already been spent.
    pub const fn durable_flush_fired(&self) -> bool {
        self.durable_flush_fired
    }

    /// Folds one observation into the ladder.
    ///
    /// Up is immediate — a machine in trouble gets no grace period. Down takes
    /// [`PressureThresholds::recover_after`] consecutive calmer observations and
    /// moves one rung at a time, so CRITICAL → NORMAL passes through PRESSURE.
    pub fn observe(&mut self, input: &PressureInput) -> PressureStep {
        let assessed = PressureLevel::assess(input, &self.thresholds);
        let mut durable_flush_once = false;
        if assessed > self.level {
            self.level = assessed;
            self.calm_observations = 0;
            if self.level == PressureLevel::Critical && !self.durable_flush_fired {
                self.durable_flush_fired = true;
                durable_flush_once = true;
            }
        } else if assessed < self.level {
            self.calm_observations = self.calm_observations.saturating_add(1);
            if self.calm_observations >= self.thresholds.recover_after() {
                self.level = self.level.step_down();
                self.calm_observations = 0;
            }
        } else {
            self.calm_observations = 0;
        }
        PressureStep {
            level: self.level,
            permits: Permits::for_level(self.level),
            assessed,
            durable_flush_once,
        }
    }
}
