//! `symbols us-link` — fold a US security the history minted into the id that
//! continued it under the same ticker and the same issuer (`plan/DAT.md`
//! DAT-30 ⓓ, lead 2026-10-08).
//!
//! `symbols us-history` keys a security by its FIGI, so a holdco swap, a
//! redomicile or a 1:1 re-listing that left the ticker **and** the SEC CIK in
//! place but issued a new share-class FIGI became two ids, with the month
//! between the two snapshot sightings `Unknown`. The evidence file
//! (`scripts/research/us_same_issuer_links.py`) judges each such hand-over by
//! the lane's bars; this command acts only on its `LINK` rows (same CIK, the
//! lane continuous across the hand-over) and on `LINK_DECIDED` rows (a
//! cross-CIK pair the lead decided to link — it skips the shared-CIK check
//! only). Any row is refused when the old id is still listed after the
//! hand-over (a spin-off) or the survivor was listed under another ticker
//! beside it (a merger) — the latter unless a decided row carries
//! `override` = `side_by_side:<reason>`. Every other row is listed in the
//! report and left alone.
//!
//! The **later** id survives — it is the bootstrap id runner, lake and paper
//! keys use (gen-3 stays as it is). Each live window of the earlier (dead) id
//! is moved onto the survivor by a `MAPPING_CORRECTED` event that supersedes
//! it: same alias, same `valid_from`; its end is
//!
//! * trimmed to the survivor's first window of the same family when they would
//!   overlap (an open-ended class statement),
//! * filled up to that window when the dead id's window ended at the hand-over
//!   (the ticker and the CIK — the `Unknown` month goes away),
//! * kept otherwise (the old FIGI: the day the FIGI changed is not known).
//!
//! A family = the ticker for venue listings (any venue — an ADR on NAS, then
//! the ordinary share on NYS), the namespace for the class, the
//! namespace + code otherwise. A window the survivor already covers at its
//! start stays on the dead id (reported). The dead id keeps its mint row.
//!
//! Dry run by default; `--apply` needs the owner approval file and also places
//! the `--lane-cuts` file (the evidence's merged cuts, its `CUT` rows) with the
//! ledger, as `symbols us-history` does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_domain::market::MarketId;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::class::CLASS_NAMESPACE;
use stock_symbol::event::{EventKind, ListingEvent, NewListingEvent, RecordKind};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::{Listing, SymbolMaster};
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::IssuerScheme;

use crate::error::MigrateError;
use crate::retention::ApprovalToken;

/// Contract name of the report.
pub const REPORT_SCHEMA: &str = "symbols_us_link_report.v1";
/// File the report is written to.
pub const REPORT_FILE: &str = "symbols_us_link_report.v1.json";
/// `source_id` of the corrections.
pub const SOURCE_ID: &str = "us-link";
/// Provider of the listing windows.
pub const PROVIDER: &str = "kis";
/// Ledger partition (ingest year).
pub const PERIOD: &str = "2026";
/// Verdicts this command acts on.
pub const ACTED: [&str; 2] = ["LINK", "LINK_DECIDED"];

/// One row of the evidence file (the columns this command reads).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkRow {
    /// The lane ticker handed over.
    pub ticker: String,
    /// The earlier id (folded when acted on).
    pub old_id: String,
    /// The later id (the survivor).
    pub new_id: String,
    /// The day after the old id's last sighting (its window's end).
    pub old_end: NaiveDate,
    /// The new id's first window start.
    pub new_start: NaiveDate,
    /// The evidence's verdict (`LINK`, `LINK_DECIDED`, `CUT`, `CANDIDATE_*`, ...).
    pub verdict: String,
    /// The lane cut date of a jump verdict, else empty.
    pub cut_date: String,
    /// The evidence in words.
    pub reason: String,
    /// When the evidence was judged (the corrections' `ingested_at_ns`).
    pub evidence_at_ns: i64,
    /// An explicit override of a refusal (optional column `override`):
    /// `side_by_side:<reason>` lets a `LINK_DECIDED` row fold a survivor that was
    /// listed beside the old id. Empty = no override.
    pub override_reason: String,
}

/// The override that lifts the side-by-side (merger) refusal for a decided row.
pub const SIDE_BY_SIDE_OVERRIDE: &str = "side_by_side:";

/// The report.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// False only with `--apply`.
    pub dry_run: bool,
    /// sha256 of the evidence file's bytes.
    pub links_sha256: String,
    /// One line per linked hand-over: `ticker old -> new: n windows moved (k filled, j trimmed)`.
    pub links: Vec<String>,
    /// Every moved window: `old -> new alias [from..to] (filled|trimmed|kept)`.
    pub moved: Vec<String>,
    /// Windows left on a dead id (the survivor already covers their start).
    pub left: Vec<String>,
    /// Rows not acted on, by verdict: `VERDICT ticker old -> new new_start cut reason`.
    pub not_linked: BTreeMap<String, Vec<String>>,
    /// Post-replay checks that failed (any → `--apply` refuses).
    pub check_failures: Vec<String>,
    /// Counts.
    pub counts: BTreeMap<String, u64>,
    /// sha256 over the new events' wire rows.
    pub events_sha256: String,
    /// The lane-cut file to place with the ledger (`ticker@valid_from`).
    pub lane_cuts: Vec<String>,
    /// sha256 of the lane-cut file's bytes (`None` without `--lane-cuts`).
    pub lane_cuts_sha256: Option<String>,
    /// Committed generation, on `--apply`.
    pub generation: Option<u64>,
}

/// Splits one CSV line (RFC 4180 quoting, no embedded newline).
fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Parses the evidence file (header line first, columns by name).
pub fn parse_links(text: &str) -> Result<Vec<LinkRow>, MigrateError> {
    let mut lines = text.lines();
    let header = split_csv(lines.next().unwrap_or_default());
    let col = |name: &str| -> Result<usize, MigrateError> {
        header
            .iter()
            .position(|h| h.trim() == name)
            .ok_or_else(|| MigrateError::invalid("links", format!("no column {name}")))
    };
    let (ticker, old_id, new_id, old_end, new_start) = (
        col("ticker")?,
        col("old_id")?,
        col("new_id")?,
        col("old_end")?,
        col("new_start")?,
    );
    let over = header.iter().position(|h| h.trim() == "override");
    let (verdict, cut_date, reason, at) = (
        col("verdict")?,
        col("cut_date")?,
        col("reason")?,
        col("evidence_at_ns")?,
    );
    let mut out = Vec::new();
    for (n, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let c = split_csv(line);
        let bad = |what: &str| MigrateError::invalid("links", format!("line {}: {what}", n + 2));
        let get = |i: usize| c.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
        let day = |i: usize| {
            NaiveDate::parse_from_str(&get(i), "%Y-%m-%d").map_err(|_| bad("not a date"))
        };
        out.push(LinkRow {
            ticker: get(ticker),
            old_id: get(old_id),
            new_id: get(new_id),
            old_end: day(old_end)?,
            new_start: day(new_start)?,
            verdict: get(verdict),
            cut_date: get(cut_date),
            reason: get(reason),
            evidence_at_ns: get(at).parse().map_err(|_| bad("evidence_at_ns"))?,
            override_reason: over.map(get).unwrap_or_default(),
        });
    }
    Ok(out)
}

fn utc_midnight(day: NaiveDate) -> i64 {
    day.and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_utc().timestamp_nanos_opt())
        .unwrap_or(i64::MIN)
}

fn day(ns: i64) -> NaiveDate {
    chrono::DateTime::from_timestamp_nanos(ns).date_naive()
}

fn span(from: i64, to: Option<i64>) -> String {
    format!(
        "[{}..{}]",
        day(from),
        to.map_or_else(|| "open".to_string(), |t| day(t).to_string())
    )
}

/// The family a window's end is judged against (see the module docs).
fn family(listing: &Listing) -> (String, String, String) {
    let alias = listing.alias();
    match alias.record_kind() {
        RecordKind::Listing => (
            listing.provider_id().to_string(),
            "LISTING".to_string(),
            alias.value().to_string(),
        ),
        RecordKind::Class => (
            listing.provider_id().to_string(),
            CLASS_NAMESPACE.to_string(),
            String::new(),
        ),
        _ => (
            listing.provider_id().to_string(),
            alias.namespace().to_string(),
            alias.value().to_string(),
        ),
    }
}

fn ciks(master: &SymbolMaster, id: &CanonicalId) -> BTreeSet<String> {
    master
        .listings_of(id)
        .into_iter()
        .filter(|l| l.alias().namespace() == IssuerScheme::SecCik.code())
        .map(|l| l.symbol().to_string())
        .collect()
}

fn id(text: &str) -> Result<CanonicalId, MigrateError> {
    CanonicalId::parse(text.to_string()).map_err(|e| MigrateError::invalid("links", e.to_string()))
}

/// Derives the corrections for the acted rows of `rows` against `master`.
pub fn derive(
    rows: &[LinkRow],
    master: &SymbolMaster,
) -> Result<(Vec<ListingEvent>, Report), MigrateError> {
    let mut report = Report {
        schema_version: REPORT_SCHEMA,
        dry_run: true,
        ..Report::default()
    };
    let acted: Vec<&LinkRow> = rows
        .iter()
        .filter(|r| ACTED.contains(&r.verdict.as_str()))
        .collect();
    for r in rows.iter().filter(|r| !ACTED.contains(&r.verdict.as_str())) {
        report
            .not_linked
            .entry(r.verdict.clone())
            .or_default()
            .push(format!(
                "{} {} -> {} {} cut={} {}",
                r.ticker, r.old_id, r.new_id, r.new_start, r.cut_date, r.reason
            ));
    }
    // One dead id folds into one survivor, and a survivor is not itself folded (no chains).
    let olds: BTreeSet<&str> = acted.iter().map(|r| r.old_id.as_str()).collect();
    if olds.len() != acted.len() {
        return Err(MigrateError::invalid("links", "an old id is linked twice"));
    }
    if let Some(r) = acted.iter().find(|r| olds.contains(r.new_id.as_str())) {
        return Err(MigrateError::invalid(
            "links",
            format!(
                "{} {} is both folded and a survivor — chain links are not supported",
                r.ticker, r.new_id
            ),
        ));
    }
    // Never before what the ledger already holds (append-only in ingestion order).
    let ingested_at_ns = acted
        .iter()
        .map(|r| r.evidence_at_ns)
        .max()
        .unwrap_or(0)
        .max(crate::us_daily::ingestion_floor(master));
    let mut events: Vec<ListingEvent> = Vec::new();
    for r in &acted {
        let (dead, survivor) = (id(&r.old_id)?, id(&r.new_id)?);
        let dead_windows = master.listings_of(&dead);
        let kept_windows = master.listings_of(&survivor);
        if dead_windows.is_empty() || kept_windows.is_empty() {
            return Err(MigrateError::invalid(
                "links",
                format!(
                    "{}: {} or {} has no window in the ledger",
                    r.ticker, r.old_id, r.new_id
                ),
            ));
        }
        // The evidence's premises, re-checked on the ledger itself.
        let shared: Vec<String> = ciks(master, &dead)
            .intersection(&ciks(master, &survivor))
            .cloned()
            .collect();
        if r.verdict == "LINK" && shared.is_empty() {
            return Err(MigrateError::invalid(
                "links",
                format!(
                    "{}: {} and {} share no SEC CIK — only LINK_DECIDED links across issuers",
                    r.ticker, r.old_id, r.new_id
                ),
            ));
        }
        let hand_over = utc_midnight(r.old_end);
        if let Some(l) = dead_windows.iter().find(|l| {
            l.alias().record_kind() == RecordKind::Listing
                && l.valid_to_ns()
                    .is_none_or(|to| to > utc_midnight(r.new_start))
        }) {
            return Err(MigrateError::invalid(
                "links",
                format!(
                    "{}: {} is still listed as {} {} after the hand-over — a live security is never folded",
                    r.ticker,
                    r.old_id,
                    l.symbol(),
                    span(l.valid_from_ns(), l.valid_to_ns())
                ),
            ));
        }
        // The survivor listed under another ticker while the dead id was listed: two securities
        // side by side, a merger that took the target's ticker (CVCY took CWBC) — not one security.
        let dead_from = dead_windows
            .iter()
            .filter(|l| l.alias().record_kind() == RecordKind::Listing)
            .map(|l| l.valid_from_ns())
            .min()
            .unwrap_or(hand_over);
        // Lifted only by an explicit override on a decided row — a decision about issuers (the
        // shared-CIK check) never merges two co-listed securities by itself (lead 2026-10-08).
        let side_by_side_lifted =
            r.verdict == "LINK_DECIDED" && r.override_reason.starts_with(SIDE_BY_SIDE_OVERRIDE);
        if !side_by_side_lifted
            && let Some(l) = kept_windows.iter().find(|l| {
                l.alias().record_kind() == RecordKind::Listing
                    && l.symbol() != r.ticker
                    && l.valid_from_ns() < hand_over
                    && l.valid_to_ns().is_none_or(|to| to > dead_from)
            })
        {
            return Err(MigrateError::invalid(
                "links",
                format!(
                    "{}: {} was listed as {} {} beside {} — a merger, not one security",
                    r.ticker,
                    r.new_id,
                    l.symbol(),
                    span(l.valid_from_ns(), l.valid_to_ns()),
                    r.old_id
                ),
            ));
        }
        let (mut filled, mut trimmed, mut moved) = (0u64, 0u64, 0u64);
        for w in &dead_windows {
            let fam = family(w);
            let same: Vec<&&Listing> = kept_windows.iter().filter(|k| family(k) == fam).collect();
            if same.iter().any(|k| k.is_valid_at(w.valid_from_ns())) {
                report.left.push(format!(
                    "{} {} {} {} (the survivor covers its start)",
                    r.old_id,
                    w.alias().namespace(),
                    w.symbol(),
                    span(w.valid_from_ns(), w.valid_to_ns())
                ));
                continue;
            }
            let next = same
                .iter()
                .map(|k| k.valid_from_ns())
                .filter(|s| *s > w.valid_from_ns())
                .min();
            // The dead id's last window of the family ends at the hand-over → fill up to the survivor.
            let last_of_family = !dead_windows
                .iter()
                .any(|o| family(o) == fam && o.valid_from_ns() > w.valid_from_ns());
            let (to, how) = match (w.valid_to_ns(), next) {
                (None, Some(s)) => (Some(s), "trimmed"),
                (Some(t), Some(s)) if t > s => (Some(s), "trimmed"),
                (Some(t), Some(s)) if t < s && last_of_family && t >= hand_over => {
                    (Some(s), "filled")
                }
                (to, _) => (to, "kept"),
            };
            match how {
                "filled" => filled += 1,
                "trimmed" => trimmed += 1,
                _ => {}
            }
            moved += 1;
            report.moved.push(format!(
                "{} -> {} {} {} {} ({how})",
                r.old_id,
                r.new_id,
                w.alias().namespace(),
                w.symbol(),
                span(w.valid_from_ns(), to)
            ));
            let target = master
                .events()
                .iter()
                .find(|e| e.event_id() == w.event_id())
                .ok_or_else(|| {
                    MigrateError::invalid("ledger", format!("no event {}", w.event_id()))
                })?;
            let event = ListingEvent::new(NewListingEvent {
                event_id: format!("{SOURCE_ID}:{}:{}", r.new_id, w.event_id()),
                revision: 0,
                kind: EventKind::MappingCorrected,
                instrument: survivor.clone(),
                provider_id: w.provider_id().to_string(),
                alias: w.alias().clone(),
                valid_from_ns: w.valid_from_ns(),
                valid_to_ns: to,
                source_id: SOURCE_ID.to_string(),
                source_revision: format!("{SOURCE_ID}:{}->{} {}", r.old_id, r.new_id, r.verdict),
                occurred_at_ns: target.pit().occurred_at_ns(),
                available_at_ns: target.pit().available_at_ns(),
                ingested_at_ns: ingested_at_ns.max(target.pit().available_at_ns()),
                supersedes: Some(w.event_id().to_string()),
            })
            .map_err(|e| MigrateError::invalid("event", e.to_string()))?;
            events.push(event);
        }
        report.links.push(format!(
            "{} {} -> {}: {moved} windows moved ({filled} filled, {trimmed} trimmed) · CIK {}",
            r.ticker,
            r.old_id,
            r.new_id,
            shared.join(";")
        ));
    }
    // Post-replay checks: the ticker resolves to the survivor across the old window and the
    // former gap; the dead id answers nothing by ticker.
    let mut all = master.events().to_vec();
    all.extend(events.iter().cloned());
    let after =
        SymbolMaster::replay(all).map_err(|e| MigrateError::invalid("replay", e.to_string()))?;
    for r in &acted {
        let survivor = id(&r.new_id)?;
        let old_from = master
            .listings_of(&id(&r.old_id)?)
            .iter()
            .filter(|l| l.alias().record_kind() == RecordKind::Listing && l.symbol() == r.ticker)
            .map(|l| l.valid_from_ns())
            .min();
        let gap = (utc_midnight(r.old_end) + utc_midnight(r.new_start)) / 2;
        for at in old_from
            .into_iter()
            .chain([gap, utc_midnight(r.old_end) - 1])
        {
            let got = after.resolve(&ResolveQuery::any_venue(PROVIDER, &r.ticker, at));
            if got.instrument() != Some(&survivor) {
                report.check_failures.push(format!(
                    "{} @{} resolves {} (want {})",
                    r.ticker,
                    day(at),
                    match &got {
                        Resolution::Resolved { instrument, .. } => instrument.as_str().to_string(),
                        other => other.code().to_string(),
                    },
                    r.new_id
                ));
            }
        }
        if after
            .listings_of(&id(&r.old_id)?)
            .iter()
            .any(|l| l.alias().record_kind() == RecordKind::Listing)
        {
            report
                .check_failures
                .push(format!("{} still holds a listing window", r.old_id));
        }
    }
    let mut wire: Vec<String> = events
        .iter()
        .map(|e| serde_json::to_string(&e.to_wire()).unwrap_or_default())
        .collect();
    wire.sort();
    let mut hasher = Sha256::new();
    for row in &wire {
        hasher.update(row.as_bytes());
        hasher.update(b"\n");
    }
    report.events_sha256 = hex::encode(hasher.finalize());
    report.counts.insert("links".into(), acted.len() as u64);
    report.counts.insert("events".into(), events.len() as u64);
    report
        .counts
        .insert("left".into(), report.left.len() as u64);
    for (verdict, lines) in &report.not_linked {
        report
            .counts
            .insert(format!("not_linked_{verdict}"), lines.len() as u64);
    }
    Ok((events, report))
}

// ── files ───────────────────────────────────────────────────────────────────

/// What to read and whether to write.
#[derive(Clone, Debug)]
pub struct Options {
    /// The evidence file (`us_same_issuer_links.csv`).
    pub links: PathBuf,
    /// The merged lane-cut file to place with the ledger, optional.
    pub lane_cuts: Option<PathBuf>,
    /// Lake root.
    pub lake_root: PathBuf,
    /// Commit.
    pub apply: bool,
}

/// Loads, derives and on `apply` commits (and places the cuts).
pub fn run(options: &Options, approval: Option<&ApprovalToken>) -> Result<Report, MigrateError> {
    let bytes = std::fs::read(&options.links)
        .map_err(|e| MigrateError::invalid("links", format!("{}: {e}", options.links.display())))?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|e| MigrateError::invalid("links", e.to_string()))?;
    let rows = parse_links(&text)?;
    let master = crate::symbols::load_master(&options.lake_root, MarketId::Us)?;
    let (events, mut report) = derive(&rows, &master)?;
    report.links_sha256 = hex::encode(Sha256::digest(&bytes));
    let cuts_bytes = match &options.lane_cuts {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| {
                MigrateError::invalid("lane-cuts", format!("{}: {e}", path.display()))
            })?;
            let text = String::from_utf8(bytes.clone())
                .map_err(|e| MigrateError::invalid("lane-cuts", e.to_string()))?;
            let cuts = stock_lake::lane_cuts::LaneCuts::parse(&text).map_err(|e| {
                MigrateError::invalid("lane-cuts", format!("{}: {e}", path.display()))
            })?;
            report.lane_cuts = cuts
                .iter()
                .map(|(ticker, ns)| format!("{ticker}@{}", day(ns)))
                .collect();
            report.lane_cuts_sha256 = Some(hex::encode(Sha256::digest(&bytes)));
            Some(bytes)
        }
        None => None,
    };
    if !options.apply {
        return Ok(report);
    }
    if !report.check_failures.is_empty() {
        return Err(MigrateError::invalid(
            "links",
            format!(
                "post-replay checks failed: {}",
                report.check_failures.join("; ")
            ),
        ));
    }
    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "folding US ids in the symbol master needs --approval-file <path>".to_string(),
    })?;
    tracing::info!(approval = %approval.line, events = events.len(), sha = %report.events_sha256, "committing US links");
    if !events.is_empty() {
        let mut for_period: Vec<ListingEvent> = master.events().to_vec();
        for_period.extend(events);
        let expected_prev = arrow_io::current_generation(&options.lake_root, MarketId::Us, PERIOD)
            .map_err(|e| MigrateError::invalid("generation", e.to_string()))?
            .unwrap_or(0);
        let lineage = vec![
            format!("us-link:sha256:{}", report.links_sha256),
            format!("sha256:{}", report.events_sha256),
        ];
        let manifest = arrow_io::commit(&CommitLedger {
            root: &options.lake_root,
            market: MarketId::Us,
            period: PERIOD,
            events: &for_period,
            writer_id: crate::TOOL_ID,
            source_revisions: &lineage,
            expected_prev,
        })
        .map_err(|e| MigrateError::invalid("commit", e.to_string()))?;
        report.generation = Some(manifest.generation());
    }
    report.dry_run = false;
    if let Some(bytes) = cuts_bytes {
        let data_root = options
            .lake_root
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| MigrateError::invalid("lake-root", "has no data root above it"))?;
        let target = data_root.join(stock_lake::lane_cuts::relative_path(MarketId::Us));
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                MigrateError::invalid("lane-cuts", format!("{}: {e}", dir.display()))
            })?;
        }
        let tmp = target.with_extension("csv.tmp");
        std::fs::write(&tmp, &bytes)
            .map_err(|e| MigrateError::invalid("lane-cuts", format!("{}: {e}", tmp.display())))?;
        std::fs::rename(&tmp, &target).map_err(|e| {
            MigrateError::invalid("lane-cuts", format!("{}: {e}", target.display()))
        })?;
        tracing::info!(target = %target.display(), "lane cuts placed with the links");
    }
    Ok(report)
}

/// Writes the report into `out_dir`.
pub fn write_report(report: &Report, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| MigrateError::invalid("out", format!("{}: {e}", out_dir.display())))?;
    let path = out_dir.join(REPORT_FILE);
    let text = serde_json::to_string_pretty(report)
        .map_err(|e| MigrateError::invalid("report", e.to_string()))?;
    std::fs::write(&path, text + "\n")
        .map_err(|e| MigrateError::invalid("out", format!("{}: {e}", path.display())))?;
    Ok(path)
}
