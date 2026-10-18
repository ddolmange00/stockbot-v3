//! `stock-migrate` — command line over [`stock_migrate`].
//!
//! ```text
//! stock-migrate inventory --observe-root <dir> --out <dir> [--rules <file>]
//! stock-migrate bars      --observe-root <dir> --lake-root <dir> --out <dir>
//!                         [--market KR|US] [--since YYYY-MM-DD] [--limit N] [--apply]
//!                         [--symbol-master <lake-root>] [--symbol-provider <id>] [--supersede]
//! stock-migrate symbols bootstrap --from <universe.json | etp_universe.json> --market KR|US
//!                         --out <dir> [--provider <id>]
//!                         [--lake-root <dir> --apply --approval-file <file>]
//! stock-migrate symbols listing-dates --from <listing_dates.json> --market KR --lake-root <dir>
//!                         --out <dir> [--provider <id>] [--apply --approval-file <file>]
//! stock-migrate symbols history --market KR --lake-root <dir> --out <dir>
//!                         (--listing-history <kr_listing_history.json> | --observed-at <RFC3339>)
//!                         [--provider <id>] [--apply --approval-file <file>]
//! stock-migrate retention --observe-root <dir> --out <dir>
//!                         [--archive-root <dir>] [--dart-ttl-days N] [--tmp-age-days N]
//!                         [--as-of <RFC3339>] [--apply --approval-file <file>]
//! stock-migrate retention --resume <journal> --approval-file <file>
//! ```
//!
//! Dry run is the default everywhere: without `--apply` the tools read and write
//! their report, nothing else. `retention --apply` additionally requires
//! `--approval-file` (`.claude/rules/workflow.md` §7).
//!
//! Exit codes: `0` done, `1` a verification mismatch the operator must look at,
//! `2` a usage error or a failure that stopped the run, `6` the standing
//! `symbols us-daily` run held a day at a gate (nothing written for it) — also when
//! the days after the held one are reported skipped behind it. A day the standing
//! run skipped (`SKIPPED_UNJUDGEABLE`: its directory copy replaced, or not kept while
//! a held day's copy was protected) is not an exit code of its own: its report and a
//! warning name it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use chrono::{DateTime, NaiveDate};
use stock_domain::market::MarketId;
use stock_migrate::error::MigrateError;
use stock_migrate::{bars, history, inventory, retention, symbols};

/// Printed by `--help` and by every usage error.
const USAGE: &str = "\
stock-migrate — data/observe JSON retirement tools (S8 E-4b)

  stock-migrate inventory --observe-root <dir> --out <dir> [--rules <file>]
  stock-migrate bars      --observe-root <dir> --lake-root <dir> --out <dir>
                          [--market KR|US] [--since YYYY-MM-DD] [--limit N] [--apply]
                          [--symbol-master <lake-root>] [--symbol-provider <id>] [--supersede]
  stock-migrate symbols bootstrap --from <universe.json | etp_universe.json> --market KR|US
                          --out <dir> [--provider <id>]
                          [--lake-root <dir> --apply --approval-file <file>]
  stock-migrate symbols listing-dates --from <listing_dates.json> --market KR
                          --lake-root <dir> --out <dir> [--provider <id>]
                          [--apply --approval-file <file>]
  stock-migrate symbols history --market KR --lake-root <dir> --out <dir>
                          (--listing-history <kr_listing_history.json> | --observed-at <RFC3339>)
                          [--provider <id>] [--apply --approval-file <file>]
  stock-migrate retention --observe-root <dir> --out <dir> [--archive-root <dir>]
                          [--dart-ttl-days N] [--tmp-age-days N] [--as-of <RFC3339>]
                          [--apply --approval-file <file>]
  stock-migrate retention --resume <journal> --approval-file <file>

  stock-migrate symbols us-daily --archive <dir> --lake-root <dir> --out <dir> [--day YYYY-MM-DD]
                          [--inactive <parquet>] [--evidence <csv>] [--daily-dir <dir>]
                          [--analysis-lake <dir>] [--kis-dictionary <symbol_dictionary.json>]
                          [--apply --approval-file <file>]
  stock-migrate symbols us-daily --standing --archive <dir> --lake-root <dir> --daily-dir <dir>
                          --universe-dir <dir> [--lists-dir <dir>]
                          [--analysis-lake <dir>] [--kis-dictionary <symbol_dictionary.json>]
                          (--standing-approval <file> | --max-events N --max-closes N)

Dry run is the default. --apply writes; `retention --apply` and
`symbols bootstrap|listing-dates|history|us-history|us-daily|us-link --apply` also need an owner
approval file containing exactly `APPROVED-BY-OWNER <YYYY-MM-DD>`, dated today or yesterday (KST).
`symbols us-daily --standing` judges every archived day after the last one taken in; with
--standing-approval (APPROVED-BY-OWNER-STANDING, scope symbols-us-daily, expires, caps) a day whose
gates all pass is committed, a held day stops the run with exit 6; without it the first pending day
is judged under the given caps and nothing is written. A day whose exchange directory copy a later
day's archive replaced is reported SKIPPED_UNJUDGEABLE (DIRECTORY_COPY_REPLACED) and passed over;
later reports name it in skipped_days. A held day writes <archive>/nasdaqtrader.hold.json first, so
archive_us_identity keeps its copy (the days after it are reported SKIPPED_UNJUDGEABLE,
DIRECTORY_COPY_HELD) until the day is taken in — by a later standing run or a one-shot --apply,
which removes the marker. Retention additionally runs a read-only
preflight over the whole plan first and journals every candidate so an
interrupted run can be finished with --resume.

`symbols history` reads the KR D1 board appearances (and, with
--listing-history, the ISIN behind each code); --apply requires
--listing-history, because ids minted without the ISIN could never be joined.

`bars --symbol-master` resolves the legacy ticker through the committed symbol
master and writes canonical opaque ids; an unresolved or ambiguous ticker is a
SKIPPED file, never a guessed id. Without it the raw ticker stays the id.

`bars` never writes a bar whose file `as_of` precedes that date's session
completion (INCOMPLETE_SESSION, counted per file). `bars --supersede` commits a
partition's plan as the next generation when the committed one differs from it
by exactly those dropped rows, and refuses any other difference; a dry run
reports what --apply would do. The superseded generation stays on disk.
";

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();
    match run() {
        Ok(code) => code,
        Err(err) => {
            tracing::error!("{err}");
            ExitCode::from(2)
        }
    }
}

/// Parsed command line.
struct Args {
    command: String,
    /// Positional word after the command, when the command takes one
    /// (`symbols bootstrap`). `None` for the single-word commands.
    subcommand: Option<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(raw: Vec<String>) -> Result<Option<Args>, MigrateError> {
        let mut iter = raw.into_iter().skip(1);
        let Some(command) = iter.next() else {
            return Ok(None);
        };
        if command == "--help" || command == "-h" {
            return Ok(None);
        }
        let mut flags = Vec::new();
        let mut pending = iter.collect::<Vec<_>>().into_iter().peekable();
        // A second bare word is a subcommand, not a value: `symbols bootstrap`.
        // Treating it as a flag-less token further down would report it as
        // "not a --flag", which hides the real usage.
        let subcommand = match pending.peek() {
            Some(next) if !next.starts_with("--") => pending.next(),
            _ => None,
        };
        while let Some(token) = pending.next() {
            let Some(name) = token.strip_prefix("--") else {
                return Err(MigrateError::invalid(
                    "argument",
                    format!("{token:?} is not a --flag"),
                ));
            };
            let value = match pending.peek() {
                Some(next) if !next.starts_with("--") => pending.next(),
                _ => None,
            };
            flags.push((name.to_string(), value));
        }
        Ok(Some(Args {
            command,
            subcommand,
            flags,
        }))
    }

    fn value(&self, name: &str) -> Result<Option<&str>, MigrateError> {
        let mut found = self.flags.iter().filter(|(flag, _)| flag == name);
        let Some((_, value)) = found.next() else {
            return Ok(None);
        };
        if found.next().is_some() {
            return Err(MigrateError::invalid(name, "given more than once"));
        }
        match value {
            Some(value) => Ok(Some(value.as_str())),
            None => Err(MigrateError::invalid(name, "needs a value")),
        }
    }

    fn required(&self, name: &str) -> Result<&str, MigrateError> {
        self.value(name)?
            .ok_or_else(|| MigrateError::invalid(name, "is required"))
    }

    fn path(&self, name: &str) -> Result<PathBuf, MigrateError> {
        Ok(PathBuf::from(self.required(name)?))
    }

    fn switch(&self, name: &str) -> Result<bool, MigrateError> {
        let mut found = self.flags.iter().filter(|(flag, _)| flag == name);
        let Some((_, value)) = found.next() else {
            return Ok(false);
        };
        if value.is_some() {
            return Err(MigrateError::invalid(name, "takes no value"));
        }
        Ok(true)
    }

    /// Refuses a flag this command does not know, instead of ignoring it: a
    /// silently dropped `--limit` would make a partial run look complete.
    fn reject_unknown(&self, known: &[&str]) -> Result<(), MigrateError> {
        for (flag, _) in &self.flags {
            if !known.contains(&flag.as_str()) {
                return Err(MigrateError::invalid(
                    "argument",
                    format!("--{flag} is not a flag of `{}`", self.command),
                ));
            }
        }
        Ok(())
    }
}

fn run() -> Result<ExitCode, MigrateError> {
    let Some(args) = Args::parse(std::env::args().collect())? else {
        print!("{USAGE}");
        return Ok(ExitCode::SUCCESS);
    };
    match args.command.as_str() {
        "inventory" => run_inventory(&args),
        "bars" => run_bars(&args),
        "retention" => run_retention(&args),
        "symbols" => run_symbols(&args),
        other => Err(MigrateError::invalid(
            "command",
            format!("{other:?} is not one of inventory, bars, retention, symbols"),
        )),
    }
}

fn run_inventory(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&["observe-root", "out", "rules", "dry-run"])?;
    let observe_root = args.path("observe-root")?;
    let out = args.path("out")?;
    let rules = match args.value("rules")? {
        Some(path) => inventory::ClassRules::load(Path::new(path))?,
        None => inventory::ClassRules::embedded()?,
    };
    let report = inventory::build_report(&observe_root, &rules)?;
    let written = inventory::write_inventory(&report, &out)?;
    tracing::info!(
        files = report.total_files,
        bytes = report.total_bytes,
        report = %written.display(),
        "inventory complete"
    );
    Ok(ExitCode::SUCCESS)
}

fn run_bars(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "observe-root",
        "lake-root",
        "out",
        "market",
        "since",
        "limit",
        "apply",
        "dry-run",
        "symbol-master",
        "symbol-provider",
        "supersede",
    ])?;
    let observe_root = args.path("observe-root")?;
    let lake_root = args.path("lake-root")?;
    let out = args.path("out")?;
    let mut options = bars::BarsOptions::new(&observe_root, &lake_root);
    options.apply = apply_requested(args)?;
    options.supersede = args.switch("supersede")?;
    if let Some(code) = args.value("market")? {
        options.market = Some(MarketId::from_code(code)?);
    }
    if let Some(since) = args.value("since")? {
        options.since = Some(
            NaiveDate::parse_from_str(since, "%Y-%m-%d")
                .map_err(|err| MigrateError::invalid("since", err.to_string()))?,
        );
    }
    if let Some(limit) = args.value("limit")? {
        options.limit = Some(
            limit
                .parse()
                .map_err(|err| MigrateError::invalid("limit", format!("{limit:?}: {err}")))?,
        );
    }
    if let Some(root) = args.value("symbol-master")? {
        options.symbol_master = Some(PathBuf::from(root));
    }
    if let Some(provider) = args.value("symbol-provider")? {
        if options.symbol_master.is_none() {
            return Err(MigrateError::invalid(
                "symbol-provider",
                "names the provider of --symbol-master, which was not given",
            ));
        }
        options.symbol_provider = provider.to_string();
    }
    let report = bars::run(&options)?;
    let written = bars::write_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        id_scheme = %report.id_scheme,
        files_ok = report.files_ok,
        files_skipped = report.files_skipped,
        unresolved_files = report.unresolved_files,
        partitions = report.partitions.len(),
        rows = report.rows_total,
        mismatches = report.mismatches,
        incomplete_sessions = report.incomplete_sessions,
        superseded = report
            .partitions
            .iter()
            .filter(|partition| partition.superseded_generation.is_some())
            .count(),
        report = %written.display(),
        "bars migration complete"
    );
    if report.is_clean() {
        Ok(ExitCode::SUCCESS)
    } else {
        tracing::error!(
            mismatches = report.mismatches,
            "committed rows do not match the source; see the report"
        );
        Ok(ExitCode::from(1))
    }
}

fn run_retention(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "observe-root",
        "out",
        "archive-root",
        "dart-ttl-days",
        "tmp-age-days",
        "keep-generations",
        "as-of",
        "apply",
        "approval-file",
        "resume",
        "dry-run",
    ])?;
    if let Some(journal) = args.value("resume")? {
        return resume_retention(args, Path::new(journal));
    }
    let observe_root = args.path("observe-root")?;
    let out = args.path("out")?;
    let archive_root = match args.value("archive-root")? {
        Some(path) => PathBuf::from(path),
        None => retention::default_archive_root(&observe_root)?,
    };
    let as_of_ns = match args.value("as-of")? {
        Some(raw) => DateTime::parse_from_rfc3339(raw)
            .map_err(|err| MigrateError::invalid("as-of", format!("{raw:?}: {err}")))?
            .timestamp_nanos_opt()
            .ok_or_else(|| MigrateError::invalid("as-of", "leaves the nanosecond range"))?,
        None => stock_migrate::system_time_to_ns(&observe_root, std::time::SystemTime::now())?,
    };
    let mut params = retention::RetentionParams::new(as_of_ns);
    if let Some(days) = args.value("dart-ttl-days")? {
        params.dart_ttl_days = days
            .parse()
            .map_err(|err| MigrateError::invalid("dart-ttl-days", format!("{days:?}: {err}")))?;
    }
    if let Some(days) = args.value("tmp-age-days")? {
        params.tmp_age_days = days
            .parse()
            .map_err(|err| MigrateError::invalid("tmp-age-days", format!("{days:?}: {err}")))?;
    }
    if let Some(keep) = args.value("keep-generations")? {
        params.keep_generations = keep
            .parse()
            .map_err(|err| MigrateError::invalid("keep-generations", format!("{keep:?}: {err}")))?;
    }

    let plan = retention::build_plan(&observe_root, &archive_root, params)?;
    let written = retention::write_plan(&plan, &out)?;
    tracing::info!(
        candidates = plan.total_candidates,
        bytes = plan.total_bytes,
        plan = %written.display(),
        "retention plan written"
    );

    if !apply_requested(args)? {
        return Ok(ExitCode::SUCCESS);
    }
    let approval = read_approval_arg(args)?;
    let applied = retention::apply_plan(&retention::ApplyRequest {
        plan: &plan,
        plan_path: &written,
        observe_root: &observe_root,
        archive_root: &archive_root,
        approval: &approval,
        out_dir: &out,
    })?;
    report_applied(&applied);
    Ok(ExitCode::SUCCESS)
}

/// `symbols bootstrap` — today's universe file becomes the first `LISTED`
/// events of the ledger.
///
/// Dry run by default. `--apply` mints permanently, so it needs `--lake-root`
/// **and** the same owner approval token retention uses: an id written into a
/// bar partition cannot be taken back.
fn run_symbols(args: &Args) -> Result<ExitCode, MigrateError> {
    match args.subcommand.as_deref() {
        Some("bootstrap") => {}
        Some("listing-dates") => return run_listing_dates(args),
        Some("history") => return run_history(args),
        Some("us-history") => return run_us_history(args),
        Some("us-daily") => return run_us_daily(args),
        Some("us-link") => return run_us_link(args),
        Some(other) => {
            return Err(MigrateError::invalid(
                "subcommand",
                format!(
                    "{other:?} is not a `symbols` subcommand (bootstrap, listing-dates, history, us-history, us-daily, us-link)"
                ),
            ));
        }
        None => {
            return Err(MigrateError::invalid(
                "subcommand",
                "`symbols` needs a subcommand: bootstrap, listing-dates, history",
            ));
        }
    }
    args.reject_unknown(&[
        "from",
        "market",
        "out",
        "provider",
        "lake-root",
        "apply",
        "dry-run",
        "approval-file",
    ])?;
    let from = args.path("from")?;
    let out = args.path("out")?;
    let market = MarketId::from_code(args.required("market")?)?;
    let mut options = symbols::BootstrapOptions::new(&from, market);
    options.apply = apply_requested(args)?;
    if let Some(provider) = args.value("provider")? {
        options.provider_id = provider.to_string();
    }
    if let Some(root) = args.value("lake-root")? {
        options.lake_root = Some(PathBuf::from(root));
    }
    let approval = if options.apply {
        Some(read_approval_arg(args)?)
    } else {
        None
    };
    let (report, _master) = symbols::run(&options, approval.as_ref())?;
    let written = symbols::write_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        market = %report.market,
        provider = %report.provider_id,
        period = %report.period,
        minted = report.minted,
        classified = report.classified.len(),
        already_classified = report.already_classified,
        skipped = report.skipped_count,
        generation = report.generation,
        report = %written.display(),
        "symbol master bootstrap complete"
    );
    if report.is_clean() {
        Ok(ExitCode::SUCCESS)
    } else {
        // Skipped rows are a finding, not a crash: the report names every one
        // of them and the operator decides whether the universe file or the
        // rule is wrong.
        tracing::warn!(
            skipped = report.skipped_count,
            "some universe rows got no canonical id; see the report"
        );
        Ok(ExitCode::from(1))
    }
}

/// `symbols us-link` — fold history-minted US ids into the id that continued them
/// under the same ticker and issuer (`stock_migrate::us_link`, DAT-30 ⓓ). Dry run
/// by default; `--apply` needs the owner approval file.
fn run_us_link(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "links",
        "lane-cuts",
        "lake-root",
        "out",
        "apply",
        "dry-run",
        "approval-file",
    ])?;
    let options = stock_migrate::us_link::Options {
        links: args.path("links")?,
        lane_cuts: args.value("lane-cuts")?.map(PathBuf::from),
        lake_root: args.path("lake-root")?,
        apply: apply_requested(args)?,
    };
    let out = args.path("out")?;
    let approval = if options.apply {
        Some(read_approval_arg(args)?)
    } else {
        None
    };
    let report = stock_migrate::us_link::run(&options, approval.as_ref())?;
    let written = stock_migrate::us_link::write_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        links = report.counts.get("links").copied().unwrap_or(0),
        events = report.counts.get("events").copied().unwrap_or(0),
        check_failures = report.check_failures.len(),
        sha = %report.events_sha256,
        generation = report.generation,
        report = %written.display(),
        "symbols us-link complete"
    );
    Ok(ExitCode::SUCCESS)
}

/// `symbols us-daily` — one archived US/Eastern day against the ledger's open
/// US windows (`stock_migrate::us_daily`, DAT-30 P4). Dry run by default;
/// `--apply` needs the owner approval file.
fn run_us_daily(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "archive",
        "day",
        "inactive",
        "evidence",
        "lake-root",
        "out",
        "apply",
        "dry-run",
        "approval-file",
        "daily-dir",
        "standing",
        "standing-approval",
        "lists-dir",
        "universe-dir",
        "max-events",
        "max-closes",
        "analysis-lake",
        "kis-dictionary",
    ])?;
    if args.switch("standing")? {
        return run_us_daily_standing(args);
    }
    let day = match args.value("day")? {
        Some(d) => Some(
            chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .map_err(|e| MigrateError::invalid("day", e.to_string()))?,
        ),
        None => None,
    };
    let options = stock_migrate::us_daily::Options {
        archive: args.path("archive")?,
        day,
        inactive: args.value("inactive")?.map(PathBuf::from),
        evidence: args.value("evidence")?.map(PathBuf::from),
        analysis_lake: args.value("analysis-lake")?.map(PathBuf::from),
        kis_dictionary: args.value("kis-dictionary")?.map(PathBuf::from),
        lake_root: args.path("lake-root")?,
        apply: apply_requested(args)?,
        daily_dir: args.value("daily-dir")?.map(PathBuf::from),
    };
    let out = args.path("out")?;
    let approval = if options.apply {
        Some(read_approval_arg(args)?)
    } else {
        None
    };
    let report = stock_migrate::us_daily::run(&options, approval.as_ref())?;
    let written = stock_migrate::us_daily::write_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        day = %report.date,
        events = report.counts.get("events").copied().unwrap_or(0),
        sha = %report.events_sha256,
        generation = report.generation,
        report = %written.display(),
        "symbols us-daily complete"
    );
    Ok(ExitCode::SUCCESS)
}

/// `symbols us-daily --standing` — every archived day after the last one taken in, under the
/// owner's standing approval (or a dry run under explicit caps). Exit 6 = a day held at a gate; a
/// skipped day (`SKIPPED_UNJUDGEABLE`) is warned and passed over; a hold followed by the skipped
/// days behind it is still exit 6.
fn run_us_daily_standing(args: &Args) -> Result<ExitCode, MigrateError> {
    for refused in [
        "day",
        "inactive",
        "evidence",
        "approval-file",
        "apply",
        "out",
    ] {
        if args.flags.iter().any(|(flag, _)| flag == refused) {
            return Err(MigrateError::invalid(
                "argument",
                format!("--{refused} does not go with --standing"),
            ));
        }
    }
    let options = stock_migrate::us_daily::StandingOptions {
        archive: args.path("archive")?,
        lists_dir: args.value("lists-dir")?.map(PathBuf::from),
        analysis_lake: args.value("analysis-lake")?.map(PathBuf::from),
        kis_dictionary: args.value("kis-dictionary")?.map(PathBuf::from),
        lake_root: args.path("lake-root")?,
        daily_dir: args.path("daily-dir")?,
        universe_dir: args.path("universe-dir")?,
    };
    let approval = match args.value("standing-approval")? {
        Some(path) => Some(retention::read_standing_approval(
            Path::new(path),
            stock_migrate::us_daily::STANDING_SCOPE,
            today_kst()?,
        )?),
        None => None,
    };
    let cap = |name: &str| -> Result<u64, MigrateError> {
        args.required(name)?
            .parse::<u64>()
            .map_err(|e| MigrateError::invalid(name, e.to_string()))
    };
    let caps = match &approval {
        Some(a) => stock_migrate::us_daily::Caps {
            max_events: a.max_events,
            max_closes: a.max_closes,
        },
        None => stock_migrate::us_daily::Caps {
            max_events: cap("max-events")?,
            max_closes: cap("max-closes")?,
        },
    };
    let reports = stock_migrate::us_daily::run_standing(&options, approval.as_ref(), caps)?;
    for report in &reports {
        if report.result == stock_migrate::us_daily::SKIPPED_UNJUDGEABLE {
            tracing::warn!(
                day = %report.date,
                cause = report.cause.unwrap_or("?"),
                detail = report.cause_detail.as_deref().unwrap_or(""),
                "symbols us-daily --standing: day skipped, it can no longer be judged"
            );
            continue;
        }
        let failed: Vec<String> = report
            .gates
            .iter()
            .filter(|g| !g.ok)
            .map(|g| format!("{} {}: {}", g.id, g.name, g.detail))
            .collect();
        tracing::info!(
            day = %report.date,
            result = report.result,
            events = report.counts.get("events").copied().unwrap_or(0),
            sha = %report.events_sha256,
            generation = report.generation,
            failed = %failed.join(" | "),
            "symbols us-daily --standing day"
        );
    }
    if reports.is_empty() {
        tracing::info!("symbols us-daily --standing: no archived day after the last one taken in");
    }
    if reports.iter().any(|r| r.result == "GATE_HOLD") {
        return Ok(ExitCode::from(6));
    }
    Ok(ExitCode::SUCCESS)
}

/// `symbols us-history` — the US ledger's past from stored Massive reference files
/// (`stock_migrate::us_history`, DAT-30 P3). Dry run by default; `--apply`
/// mints and commits, so it needs the owner approval file.
fn run_us_history(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "source",
        "lake-root",
        "lane",
        "lane-cuts",
        "out",
        "apply",
        "dry-run",
        "approval-file",
    ])?;
    let options = stock_migrate::us_history::Options {
        source: args.path("source")?,
        lake_root: args.path("lake-root")?,
        lane: args.value("lane")?.map(PathBuf::from),
        lane_cuts: args.value("lane-cuts")?.map(PathBuf::from),
        apply: apply_requested(args)?,
    };
    let out = args.path("out")?;
    let approval = if options.apply {
        Some(read_approval_arg(args)?)
    } else {
        None
    };
    let report = stock_migrate::us_history::run(&options, approval.as_ref())?;
    let written = stock_migrate::us_history::write_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        events = report.counts.get("events").copied().unwrap_or(0),
        minted = report.counts.get("minted").copied().unwrap_or(0),
        sha = %report.events_sha256,
        generation = report.generation,
        report = %written.display(),
        "symbols us-history complete"
    );
    Ok(ExitCode::SUCCESS)
}

/// `symbols listing-dates` — a `symbol_listing_dates.v1` document reopens each
/// bootstrapped KR window at the security's listing date (`MAPPING_CORRECTED`).
///
/// Dry run by default (report only). `--apply` writes the corrections into the
/// ledger and needs the owner approval file, like `bootstrap --apply`.
fn run_listing_dates(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "from",
        "market",
        "out",
        "provider",
        "lake-root",
        "apply",
        "dry-run",
        "approval-file",
    ])?;
    let options = symbols::ListingDatesOptions {
        from: args.path("from")?,
        market: MarketId::from_code(args.required("market")?)?,
        provider_id: args
            .value("provider")?
            .unwrap_or(symbols::DEFAULT_PROVIDER_ID)
            .to_string(),
        lake_root: args.path("lake-root")?,
        apply: apply_requested(args)?,
    };
    let out = args.path("out")?;
    let approval = if options.apply {
        Some(read_approval_arg(args)?)
    } else {
        None
    };
    let report = symbols::revise_listing_dates(&options, approval.as_ref())?;
    let written = symbols::write_listing_dates_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        market = %report.market,
        corrections = report.corrections.len(),
        already_open = report.already_open,
        skipped = report.skipped.len(),
        generation = report.generation,
        report = %written.display(),
        "symbol master listing dates"
    );
    if report.skipped.is_empty() {
        Ok(ExitCode::SUCCESS)
    } else {
        tracing::warn!(
            skipped = report.skipped.len(),
            "some listing dates were not applied; see the report"
        );
        Ok(ExitCode::from(1))
    }
}

/// `symbols history` — every security the KR daily board printed gets an id and
/// its listed windows (`stock_migrate::history`). Dry run by default.
fn run_history(args: &Args) -> Result<ExitCode, MigrateError> {
    args.reject_unknown(&[
        "market",
        "out",
        "provider",
        "lake-root",
        "listing-history",
        "observed-at",
        "apply",
        "dry-run",
        "approval-file",
    ])?;
    let observed_at_ns = match args.value("observed-at")? {
        Some(raw) => Some(
            DateTime::parse_from_rfc3339(raw)
                .map_err(|err| MigrateError::invalid("observed-at", format!("{raw:?}: {err}")))?
                .timestamp_nanos_opt()
                .ok_or_else(|| {
                    MigrateError::invalid("observed-at", "leaves the nanosecond range")
                })?,
        ),
        None => None,
    };
    let options = history::HistoryOptions {
        market: MarketId::from_code(args.required("market")?)?,
        provider_id: args
            .value("provider")?
            .unwrap_or(symbols::DEFAULT_PROVIDER_ID)
            .to_string(),
        lake_root: args.path("lake-root")?,
        listing_history: args.value("listing-history")?.map(PathBuf::from),
        observed_at_ns,
        apply: apply_requested(args)?,
    };
    let out = args.path("out")?;
    let approval = if options.apply {
        Some(read_approval_arg(args)?)
    } else {
        None
    };
    let report = history::run(&options, approval.as_ref())?;
    let written = history::write_report(&report, &out)?;
    tracing::info!(
        dry_run = report.dry_run,
        codes = report.codes,
        runs = report.runs,
        delisted_runs = report.delisted_runs,
        minted = report.minted,
        minted_delisted = report.minted_delisted,
        extensions = report.extensions.len(),
        code_reuse = report.code_reuse.len(),
        skipped = report.skipped.len(),
        events = report.events,
        generation = report.generation,
        report = %written.display(),
        "symbol master board history"
    );
    if report.skipped.is_empty() {
        Ok(ExitCode::SUCCESS)
    } else {
        tracing::warn!(
            skipped = report.skipped.len(),
            "some board runs were not written; see the report"
        );
        Ok(ExitCode::from(1))
    }
}

/// Finishes an interrupted apply. The roots, the plan and its digest come from
/// the journal, so a resume cannot be aimed at a different tree by accident.
fn resume_retention(args: &Args, journal: &Path) -> Result<ExitCode, MigrateError> {
    if args.switch("dry-run")? {
        return Err(MigrateError::invalid(
            "argument",
            "--resume finishes an apply that already started; --dry-run contradicts it",
        ));
    }
    let approval = read_approval_arg(args)?;
    let applied = retention::resume_apply(journal, &approval)?;
    report_applied(&applied);
    Ok(ExitCode::SUCCESS)
}

fn read_approval_arg(args: &Args) -> Result<retention::ApprovalToken, MigrateError> {
    let path = args
        .value("approval-file")?
        .ok_or_else(|| MigrateError::ApprovalRefused {
            reason: "applying needs --approval-file <path>".to_string(),
        })?;
    let token = retention::read_approval(Path::new(path))?;
    retention::check_fresh(&token, today_kst()?)?;
    Ok(token)
}

/// Today in Korea — the date an owner writes on an approval. Read here, at the binary's edge;
/// the library takes it as an argument.
fn today_kst() -> Result<NaiveDate, MigrateError> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| MigrateError::invalid("clock", e.to_string()))?
        .as_secs();
    let kst = chrono::FixedOffset::east_opt(9 * 3600)
        .ok_or_else(|| MigrateError::invalid("clock", "no +09:00 offset"))?;
    let at = DateTime::from_timestamp(i64::try_from(secs).unwrap_or(i64::MAX), 0)
        .ok_or_else(|| MigrateError::invalid("clock", "out of range"))?;
    Ok(at.with_timezone(&kst).date_naive())
}

fn report_applied(applied: &retention::ApplyReport) {
    tracing::warn!(
        approval = %applied.approval,
        entries = applied.applied.len(),
        resumed = applied.resumed,
        bytes = applied.bytes,
        journal = %applied.journal,
        "retention plan applied"
    );
}

/// `--apply` turns the dry run off; `--dry-run` is accepted so a script can say
/// the default out loud, and the two together are a contradiction rather than a
/// precedence puzzle.
fn apply_requested(args: &Args) -> Result<bool, MigrateError> {
    let apply = args.switch("apply")?;
    let dry_run = args.switch("dry-run")?;
    if apply && dry_run {
        return Err(MigrateError::invalid(
            "argument",
            "--apply and --dry-run contradict each other",
        ));
    }
    Ok(apply)
}
