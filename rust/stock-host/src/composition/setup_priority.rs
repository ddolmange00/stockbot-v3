//! The capital priority of the setup packages (`plan/impl/STR-31-setups.md`
//! §5; 정민님 2026-10-11: capital goes by measured per-setup expectancy, a
//! preregistered order until measured, with a concurrency cap per setup).
//!
//! The table is `stockbot_setup_priority.v1`
//! (`strategies/capital/setup_priority.v1.json`, written by the L2 job, WP-F):
//! one row per runner pair and package — `(setup, timing, package)` — with the
//! pair's `rank` (authoritative; the producer writes it value descending, ties
//! by `prereg_rank`, unique across the table), its ranking value `value_ppm`
//! (ppm of 1R: the shrunk mean net R of a `MEASURED` row, else its group's
//! mean, 0 with none measured), `source`, `status`, `max_concurrent` and the
//! variant keys the measurement was made under (`cap_variant`, `pm`).
//!
//! Since contract v1.14 (decision c, 정민님 2026-10-12) the producer writes
//! `rank` by the S1 selection grade first — SELECTS, UNDECIDED, ADVERSE, A6
//! last — and by value within a grade, so `value_ppm` no longer gives the
//! order by itself. The planner reads `rank` either way.
//!
//! # The table is data
//!
//! `stockctl deploy init` reads the file (`paths.setup_priority`, by default
//! the repository's), checks it here ([`SetupPriorityTable::parse`]) and
//! writes it into the shadow config with the file's sha256
//! (`runner.derivations.setup_priority`), which the shadow config's own digest
//! then pins — only when a setup package is deployed. The runner never reads
//! the repository file: a change takes a new deployment, and a replay reads
//! the table it was deployed with.
//!
//! # What the planner reads
//!
//! [`planner_row`] — the row of a draft's pair in its package. A row whose
//! variant keys are not the deployed package's (its stop-width cap, its
//! fingerprint's PM axis — [`PriorityRow::matches`]) measured another
//! strategy and is read as no row: the pair ranks after every listed pair in
//! catalog order, stamped `priority_row_missing` (`plan.rs`, "Capital
//! priority"). The setup screen reads its `capital_rank` through the same
//! function (`plan::rank_of`). The free text (`contract`, `prereg`, `notes`,
//! `pm_axes`) and a row's `measurement` are carried, not read.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use stock_data::screen::setups::Timing;
use stock_runtime::config::digest;

/// Schema id of the table file.
pub const SETUP_PRIORITY_SCHEMA: &str = "stockbot_setup_priority.v1";
/// The table's place in the repository (`paths.repo`), the deployment's
/// default.
pub const SETUP_PRIORITY_FILE: &str = "strategies/capital/setup_priority.v1.json";
/// The six timings a row may name, by [`Timing::code`].
const TIMINGS: [Timing; 6] = [
    Timing::OpenRange,
    Timing::LineCross,
    Timing::CloseConfirm,
    Timing::LimitAtLine,
    Timing::SignalBar,
    Timing::AtClose,
];

// ── the file ────────────────────────────────────────────────────────────────

/// `stockbot_setup_priority.v1`, as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableFile {
    schema: String,
    #[serde(rename = "contract")]
    _contract: String,
    as_of: String,
    #[serde(rename = "prereg")]
    _prereg: PreregFile,
    #[serde(rename = "notes")]
    _notes: Vec<String>,
    #[serde(rename = "pm_axes")]
    _pm_axes: Vec<PmAxisFile>,
    rows: Vec<RowFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreregFile {
    #[serde(rename = "commit")]
    _commit: String,
    #[serde(rename = "document")]
    _document: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PmAxisFile {
    #[serde(rename = "pm")]
    _pm: String,
    #[serde(rename = "canonical_text")]
    _canonical_text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowFile {
    setup: String,
    timing: String,
    package: String,
    cap_variant: String,
    pm: String,
    source: String,
    status: String,
    prereg_rank: u32,
    rank: u32,
    value_ppm: i64,
    max_concurrent: u32,
    ladder_dependent: bool,
    /// Required, `null` included: a preregistered row states it has none.
    #[serde(deserialize_with = "stated")]
    measurement: Option<Value>,
}

/// A key that must be present, `null` included (an omitted `Option` would
/// otherwise read as `None`, and pass for a statement).
fn stated<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

// ── the table ───────────────────────────────────────────────────────────────

/// Where a row's ranking value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PrioritySource {
    /// The contract's prior order, not evidence (`value_ppm` the group mean).
    Preregistered,
    /// The L2 daily research harness.
    ResearchL2,
    /// Shadow's own forward trades (replaces the research row at n ≥ 100).
    ShadowForward,
    /// The paper account's forward trades (as Shadow's).
    PaperForward,
}

impl PrioritySource {
    /// The table's code.
    pub const fn code(self) -> &'static str {
        match self {
            PrioritySource::Preregistered => "PREREGISTERED",
            PrioritySource::ResearchL2 => "RESEARCH_L2",
            PrioritySource::ShadowForward => "SHADOW_FORWARD",
            PrioritySource::PaperForward => "PAPER_FORWARD",
        }
    }

    /// The decision link's label for it: `capital_source_<code, lower case>`.
    pub const fn link_label(self) -> &'static str {
        match self {
            PrioritySource::Preregistered => "capital_source_preregistered",
            PrioritySource::ResearchL2 => "capital_source_research_l2",
            PrioritySource::ShadowForward => "capital_source_shadow_forward",
            PrioritySource::PaperForward => "capital_source_paper_forward",
        }
    }

    fn of(code: &str) -> Option<PrioritySource> {
        [
            PrioritySource::Preregistered,
            PrioritySource::ResearchL2,
            PrioritySource::ShadowForward,
            PrioritySource::PaperForward,
        ]
        .into_iter()
        .find(|source| source.code() == code)
    }
}

/// Whether a row's value is a measurement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PriorityStatus {
    /// At least 100 DEV trades: the shrunk mean net R ranks it.
    Measured,
    /// Fewer: it ranks by its group's mean (the prior order breaks ties).
    MeasurementInsufficient,
    /// A pair whose trades the daily harness cannot measure (the T2 starters,
    /// the C4 · D2 · D3 ladders) until harness v2.
    LadderUnmeasurableV1,
}

impl PriorityStatus {
    /// The table's code.
    pub const fn code(self) -> &'static str {
        match self {
            PriorityStatus::Measured => "MEASURED",
            PriorityStatus::MeasurementInsufficient => "MEASUREMENT_INSUFFICIENT",
            PriorityStatus::LadderUnmeasurableV1 => "LADDER_UNMEASURABLE_V1",
        }
    }

    fn of(code: &str) -> Option<PriorityStatus> {
        [
            PriorityStatus::Measured,
            PriorityStatus::MeasurementInsufficient,
            PriorityStatus::LadderUnmeasurableV1,
        ]
        .into_iter()
        .find(|status| status.code() == code)
    }
}

/// One pair's priority in one package, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriorityRow {
    /// The `SETUP_TIMINGS` setup code (`A2_BOX_BREAKOUT`, …).
    pub setup: String,
    /// The pair's timing.
    pub timing: Timing,
    /// `ID@VERSION` of the package the row ranks the pair in.
    pub package: String,
    /// The stop-width cap the row was measured under, in ppm (`C8` = 80,000:
    /// 8 %).
    pub cap_ppm: u32,
    /// The PM axis of the package fingerprint the row was measured under
    /// (`4.0.0+SWING_PM_V4@1.0.0#<sha256>`).
    pub pm: String,
    /// Where `value_ppm` comes from.
    pub source: PrioritySource,
    /// Whether it is a measurement.
    pub status: PriorityStatus,
    /// The contract's prior position (the tie-break).
    pub prereg_rank: u32,
    /// The authoritative position: lower first.
    pub rank: u32,
    /// The ranking value, ppm of 1R (may be negative).
    pub value_ppm: i64,
    /// How many of the pair's lots and working entries an account may hold.
    pub max_concurrent: u32,
    /// Its trades depend on a ladder the daily harness does not model.
    pub ladder_dependent: bool,
}

impl PriorityRow {
    /// Whether the row measured the deployed package: the same stop-width
    /// cap (ppm) and the same fingerprint PM axis.
    pub fn matches(&self, cap_ppm: u32, pm: &str) -> bool {
        self.cap_ppm == cap_ppm && self.pm == pm
    }
}

/// The deployment's capital priority table (module doc), checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupPriorityTable {
    sha256: String,
    as_of: String,
    rows: Vec<PriorityRow>,
    by_pair: BTreeMap<(String, String, Timing), usize>,
}

impl SetupPriorityTable {
    /// The table of the file's `bytes`, its identity their sha256.
    ///
    /// # Errors
    ///
    /// Not JSON, or a table [`SetupPriorityTable::from_value`] refuses.
    pub fn parse(bytes: &[u8]) -> Result<SetupPriorityTable, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        SetupPriorityTable::from_value(&value, &digest(bytes))
    }

    /// The table of a parsed file, identified by `sha256` (the file's).
    ///
    /// # Errors
    ///
    /// A key outside the schema or one missing (a row's `measurement`
    /// included — `null` is a statement, absence is not); another schema; a
    /// blank `as_of`; no row; a blank setup or one not of `A-Z0-9_`; a timing
    /// that is no `Timing::code`; a package that is not `ID@VERSION`; a
    /// `cap_variant` that is not `C<whole percent>` (1–100); a blank `pm`; an
    /// unknown source or status; a `PREREGISTERED` row that states a
    /// measurement or `MEASURED`, another without a measurement object; a
    /// rank, prior rank or concurrency cap below 1; the same pair twice in a
    /// package, or one rank twice in a package; a `sha256` that is not 64
    /// lowercase hex digits.
    pub fn from_value(value: &Value, sha256: &str) -> Result<SetupPriorityTable, String> {
        let file = TableFile::deserialize(value).map_err(|error| error.to_string())?;
        if file.schema != SETUP_PRIORITY_SCHEMA {
            return Err(format!(
                "schema `{}` is not {SETUP_PRIORITY_SCHEMA}",
                file.schema
            ));
        }
        if sha256.len() != 64
            || !sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(format!("sha256 `{sha256}` is not 64 lowercase hex digits"));
        }
        if file.as_of.trim().is_empty() {
            return Err("a blank as_of".into());
        }
        if file.rows.is_empty() {
            return Err("no row".into());
        }
        let mut rows = Vec::with_capacity(file.rows.len());
        let mut by_pair = BTreeMap::new();
        let mut ranks: BTreeSet<(String, u32)> = BTreeSet::new();
        for (index, row) in file.rows.into_iter().enumerate() {
            let row = checked_row(row).map_err(|error| format!("rows[{index}]: {error}"))?;
            let pair = (row.package.clone(), row.setup.clone(), row.timing);
            if by_pair.insert(pair, index).is_some() {
                return Err(format!(
                    "rows[{index}]: {} {} is ranked twice in {}",
                    row.setup,
                    row.timing.code(),
                    row.package
                ));
            }
            if !ranks.insert((row.package.clone(), row.rank)) {
                return Err(format!(
                    "rows[{index}]: rank {} is taken twice in {}",
                    row.rank, row.package
                ));
            }
            rows.push(row);
        }
        Ok(SetupPriorityTable {
            sha256: sha256.to_owned(),
            as_of: file.as_of,
            rows,
            by_pair,
        })
    }

    /// The sha256 of the file the table was read from.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The producer's `as_of` (`YYYY-MM-DD`).
    pub fn as_of(&self) -> &str {
        &self.as_of
    }

    /// Every row, in the file's order.
    pub fn rows(&self) -> &[PriorityRow] {
        &self.rows
    }

    /// The row of `setup` on `timing` in `package` (`ID@VERSION`), whatever
    /// its variant keys ([`PriorityRow::matches`]).
    pub fn row(&self, package: &str, setup: &str, timing: Timing) -> Option<&PriorityRow> {
        self.by_pair
            .get(&(package.to_owned(), setup.to_owned(), timing))
            .map(|&index| &self.rows[index])
    }
}

/// The row the planner reads for `setup` on `timing` in `package`
/// (`ID@VERSION`) — `plan.rs` ("Capital priority") orders and caps a draft by
/// it and the setup screen shows its rank through it (`plan::rank_of`), so
/// the two cannot disagree: the pinned `table`'s row of the pair, read only
/// when it was measured under the package's own stop-width cap (`cap_ppm`)
/// and fingerprint PM axis (`pm`, the fingerprint's `pm_policy_version`) —
/// [`PriorityRow::matches`]. `None` = `priority_row_missing`: no table, no
/// row, a row of another variant, or a package without a §4-1 cap.
pub fn planner_row<'t>(
    table: Option<&'t SetupPriorityTable>,
    package: &str,
    setup: &str,
    timing: Timing,
    cap_ppm: Option<u32>,
    pm: &str,
) -> Option<&'t PriorityRow> {
    let cap_ppm = cap_ppm?;
    table?
        .row(package, setup, timing)
        .filter(|row| row.matches(cap_ppm, pm))
}

fn checked_row(row: RowFile) -> Result<PriorityRow, String> {
    if row.setup.is_empty()
        || !row
            .setup
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(format!("setup `{}` is not A-Z0-9_", row.setup));
    }
    let timing = TIMINGS
        .into_iter()
        .find(|timing| timing.code() == row.timing)
        .ok_or_else(|| format!("timing `{}` is not a Timing code", row.timing))?;
    match row.package.split_once('@') {
        Some((id, version))
            if !id.trim().is_empty() && !version.trim().is_empty() && !version.contains('@') => {}
        _ => return Err(format!("package `{}` is not ID@VERSION", row.package)),
    }
    let cap_ppm = row
        .cap_variant
        .strip_prefix('C')
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok())
        .filter(|percent| (1..=100).contains(percent))
        .map(|percent| percent * 10_000)
        .ok_or_else(|| {
            format!(
                "cap_variant `{}` is not C<whole percent 1-100>",
                row.cap_variant
            )
        })?;
    if row.pm.trim().is_empty() {
        return Err("a blank pm".into());
    }
    let source = PrioritySource::of(&row.source)
        .ok_or_else(|| format!("source `{}` is not a priority source", row.source))?;
    let status = PriorityStatus::of(&row.status)
        .ok_or_else(|| format!("status `{}` is not a priority status", row.status))?;
    match (source, &row.measurement) {
        (PrioritySource::Preregistered, Some(_)) => {
            return Err("a PREREGISTERED row states a measurement".into());
        }
        (PrioritySource::Preregistered, None) if status == PriorityStatus::Measured => {
            return Err("a PREREGISTERED row is MEASURED".into());
        }
        (PrioritySource::Preregistered, None) => {}
        (_, Some(Value::Object(_))) => {}
        (other, _) => {
            return Err(format!(
                "a {} row without a measurement object",
                other.code()
            ));
        }
    }
    if row.rank == 0 || row.prereg_rank == 0 {
        return Err("a rank below 1".into());
    }
    if row.max_concurrent == 0 {
        return Err("max_concurrent below 1".into());
    }
    Ok(PriorityRow {
        setup: row.setup,
        timing,
        package: row.package,
        cap_ppm,
        pm: row.pm,
        source,
        status,
        prereg_rank: row.prereg_rank,
        rank: row.rank,
        value_ppm: row.value_ppm,
        max_concurrent: row.max_concurrent,
        ladder_dependent: row.ladder_dependent,
    })
}
