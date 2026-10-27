//! `stockctl` — the one-command operator entry point (`plan/impl/IMP-95-100-RELEASE.md`
//! §12, `plan/OPS.md` OPS-17 "hidden manual step 0 runbook").
//!
//! ```text
//! stockctl start <state-dir> [--config stockctl.toml]   foreground supervisor: cold boot in dependency order
//! stockctl health <state-dir> [--json] [--config ...]   read published health of every supervised child; anything not serving = exit 1
//! stockctl legacy-attest <state-dir> [--config ...]     administrator, once: seal the scheduled-task store
//! stockctl drain <state-dir> --namespace N --runtime-sid S --account KR-SHADOW-1
//! stockctl stop <state-dir> --namespace N --runtime-sid S --account KR-SHADOW-1
//! stockctl reconcile <state-dir> --namespace N --runtime-sid S --account US-SHADOW-1
//! stockctl kill <state-dir> --namespace N --runtime-sid S --account KR-PAPER-1
//! stockctl pause <state-dir> --namespace N --runtime-sid S --account KR-PAPER-1
//! stockctl release <state-dir> --namespace N --runtime-sid S --account KR-PAPER-1 --expected-revision R --confirm
//! stockctl resume <state-dir> --namespace N --runtime-sid S --account KR-PAPER-1 --expected-revision R --confirm
//! stockctl verify-platform-100 -- <verify_platform_100 arguments>
//! stockctl packages register <state-dir> <strategy.toml>...
//! stockctl packages activate <state-dir> <strategy_id@version[=ACTIVE|NO_NEW|RETIRED]>... --expected-revision N
//! stockctl packages list <state-dir>
//! stockctl packages handover <state-dir> <strategy_id@version>
//! stockctl packages supersede <state-dir> <strategy_id@version> --by <version>
//! stockctl packages rollback <state-dir> --to-revision N --expected-revision M
//! stockctl deploy init <operator.toml> [--at <RFC 3339>]  write + verify the Shadow deployment's files
//! stockctl deploy init <operator.toml> --stage   the same, into <output_dir>/staged (promoted by the restart)
//! stockctl deploy promote <output_dir> --run-id <id>   swap the staged set in (between the stop and the boot)
//! stockctl lots migrate-memory --runtime <runtime.sqlite> [--check] [--at-ns <ns>]
//! stockctl lots rollback-memory --runtime <runtime.sqlite> [--check] [--at-ns <ns>]
//! stockctl paper adopt <state-dir> --execd <execd-state-dir> --shadow-config <file> --file <adopt.json> [--check]
//! stockctl paper restate-fill <state-dir> --file <restate.json> [--check]
//! stockctl paper restate-day <state-dir> --file <restate.json> [--check]
//! ```
//!
//! `deploy init` (`stock_host::deploy`) takes no state directory: it renders the
//! Shadow deployment's files from one operator file into that file's output
//! directory, loads each back through its own loader, rehearses the runner's
//! boot in a scratch directory and prints the digests and the ordered cutover
//! commands. It starts nothing and reads no env file.
//!
//! `start` is the only long-running verb. `health` is a reader. `drain`, `stop`,
//! `reconcile`, `kill`, `pause`, `release` and `resume` are the same audited
//! operator path and nothing else: a `HumanCommand` signed by the Windows
//! principal running `stockctl`, made durable by `stock-human`, dispatched over
//! the authenticated human pipe and ended by an APPLIED/REJECTED receipt
//! (IN-0019, IN-0037, IN-0093). There is no request file, and no verb here
//! speaks IPC itself.
//!
//! `--account` is always stated, never defaulted, and must be one of the
//! accounts the runtime's human pipe serves (its `--human-account` values —
//! every market's account and every `[[paper]]` account in a generated
//! deployment); anything else is refused by the runtime before a command is
//! taken in. `reconcile`, `kill`, `pause`, `release` and `resume` act on the
//! account they name (`plan/LIVE.md` LIVE-13: the desk addresses one account
//! per market, so a paper account's brakes are these verbs). `drain` and `stop`
//! act on the whole platform: the account is only the address the ledger
//! records them under, so any served account stops it.
//!
//! `kill` engages the account's kill switch (new risk refused, resting buys
//! cancelled, protective exits keep going — `STRATEGY.md` §8) and `pause` holds
//! its new risk. `release` (the kill off) and `resume` (new risk back on) raise
//! risk: they carry the `IMP-60` §4 release evidence of the revision the
//! operator read (`--expected-revision`, refused by the ledger when it moved)
//! and need `--confirm`. **Running either is 정민님's call** (`AGENTS.md` §2:
//! 킬 해제는 명시 승인) — the verb exists so an approved release needs no
//! hand-built command, and it says so on stderr before anything is sent.
//!
//! `packages` is the strategy registry in `runtime.sqlite`
//! (`stock_host::packages`): `register` compiles and records packages,
//! `activate` swaps in the full desired set of registered packages — each token
//! with its own state, `ACTIVE` when omitted — if `--expected-revision` is still
//! active (`0` = nothing activated yet), `rollback` re-activates an earlier
//! revision's membership, `supersede` closes the open candidates of a
//! strategy's deployed version `SUPERSEDED` by a registered new version
//! (refused while the strategy owns a lot or anything works toward an order),
//! `list` reads the active revision and `handover` what stands between it and
//! a new version. The four writers run only while the platform is stopped:
//! they claim the runtime's released writer lease, never take one over, and
//! record the operator's principal as their actor. Each prints exactly one JSON
//! line — `{"verb":"packages.<verb>","ok":true,…}` or
//! `{"verb":…,"ok":false,"reason":<code>,"detail":…}` — and exits 1 unless `ok`,
//! including when the clock (`CLOCK`) or, on Windows, the operator's principal
//! (`IDENTITY`) cannot be read.
//!
//! `lots migrate-memory` (`stock_host::lots`) is the install's one conversion of
//! every lot's management sidecar into the judgment layer's shape (judgment-layer
//! design §12-1 C), the old document kept as `legacy`: `--check` converts in memory
//! and reports, writing nothing; without it every row is written in one transaction
//! under the runtime's released writer lease, or none when any row does not convert.
//! It refuses a `runtime.sqlite` not at this build's generation, leaves a row already
//! converted as it is, and `--at-ns` pins the conversion instant. It prints one JSON
//! line (`{"verb":"lots.migrate-memory","ok":…}`) and exits 1 unless `ok`.
//!
//! `paper adopt` (`stock_host::paper_adopt`) enters a paper account's broker trades the platform
//! never sent — the ledger opened on the file's opening cash when a fresh state left it shut,
//! each order handed off with the broker's record and recorded by execd without a send, an open
//! lot committed as the runner's managed lot — while the platform is stopped; `--check` runs it
//! over a copy and writes nothing. One JSON line (`{"verb":"paper.adopt","ok":…}`), exit 1
//! unless `ok`.
//!
//! `paper restate-fill` (`stock_host::paper_restate`, 정민님 2026-10-27) sets a fill the ledger
//! took at a wrong price to the price and fee the file states — `FILL_PRICE` and `LOT_FEE`
//! restatements, the account replayed, its later closes corrected — while the platform is
//! stopped; `--check` rolls the transaction back. One JSON line
//! (`{"verb":"paper.restate-fill","ok":…}`), exit 1 unless `ok`.
//!
//! `paper restate-day` (`stock_host::paper_restate_day`, 정민님 2026-10-28) appends a correction
//! to a recorded session close (`account_day_restatement`, runtime generation 31) — the recorded
//! row must still say what the file's `original` says, scale included; the row itself is kept —
//! while the platform is stopped; a close already corrected so is `UNCHANGED`; `--check` rolls the
//! transaction back. One JSON line (`{"verb":"paper.restate-day","ok":…}`), exit 1 unless `ok`.
//!
//! `lots rollback-memory` takes the profile unit's state back out of every sidecar
//! (`composition::manage::rollback_sidecar`) before a binary-only rollback to the build before
//! it — the same arguments, rules and line (`"verb":"lots.rollback-memory"`, each row's
//! `changes`).

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};
use stock_domain::sqlite::SystemClock;
use stock_host::packages::{
    self, ActivateReport, HandoverReport, ListReport, Member, PackageRef, PackagesError,
    RegisterReport, RollbackReport, SupersedeReport,
};
use stock_host::supervisor::{
    self, SupervisorError,
    config::Config,
    health,
    lock::{self, LockRecord},
    stack,
};

type Result<T> = std::result::Result<T, SupervisorError>;

const USAGE: &str = "usage:
  stockctl start <state-dir> [--config <stockctl.toml>]
  stockctl health <state-dir> [--json] [--config <stockctl.toml>]
  stockctl legacy-attest <state-dir> [--config <stockctl.toml>]
  stockctl drain <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> [--config <f>] [--timeout-ms <n>]
  stockctl stop <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> [--config <f>] [--timeout-ms <n>]
  stockctl reconcile <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> [--config <f>]
  stockctl kill <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> [--strategy <id> | --instrument <id>] [--config <f>]
      with --strategy or --instrument: a scoped kill of that strategy or instrument only
  stockctl pause <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> [--config <f>]
  stockctl release <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> [--strategy <id> | --instrument <id>] --expected-revision <n> --confirm [--config <f>]
      kill release: running it is 정민님's call (AGENTS.md §2, 킬 해제 = 명시 승인)
  stockctl resume <state-dir> --namespace <n> --runtime-sid <sid> --account <served account> --expected-revision <n> --confirm [--config <f>]
      new risk back on: raises risk - run it only with 정민님's approval
  stockctl verify-platform-100 -- <verify_platform_100 arguments>
  stockctl packages register <state-dir> <strategy.toml>...
  stockctl packages activate <state-dir> <strategy_id@version[=ACTIVE|NO_NEW|RETIRED]>... --expected-revision <n>
  stockctl packages list <state-dir>
  stockctl packages handover <state-dir> <strategy_id@version>
  stockctl packages supersede <state-dir> <strategy_id@version> --by <version>
  stockctl packages rollback <state-dir> --to-revision <n> --expected-revision <n>
  stockctl deploy init <operator.toml> [--at <RFC 3339>] [--stage]
  stockctl deploy promote <output_dir> --run-id <id>
  stockctl lots migrate-memory --runtime <runtime.sqlite> [--check] [--at-ns <ns>]
  stockctl lots rollback-memory --runtime <runtime.sqlite> [--check] [--at-ns <ns>]
  stockctl paper adopt <state-dir> --execd <execd-state-dir> --shadow-config <file> --file <adopt.json> [--check]
  stockctl paper restate-fill <state-dir> --file <restate.json> [--check]
  stockctl paper restate-day <state-dir> --file <restate.json> [--check]";

/// The operator verbs that carry a `HumanCommand`. Each one names the command
/// the ledger will record and what `stockctl` must observe before it can say
/// the platform did it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Audited {
    /// Drain: the runtime leaves service through its shutdown plan.
    Drain,
    /// Stop: drain, then release the state directory.
    Stop,
    /// Reconcile against broker truth; the platform keeps serving.
    Reconcile,
    /// Engage the account's kill switch: new risk refused, resting buys
    /// cancelled, protective exits continue.
    Kill,
    /// Hold the account's new risk.
    Pause,
    /// The kill switch off — a risk increase, 정민님's call (`AGENTS.md` §2).
    Release,
    /// New risk back on — a risk increase, run only with 정민님's approval.
    Resume,
}

impl Audited {
    /// Verb as typed, which is also the prefix of the command id.
    const fn verb(self) -> &'static str {
        match self {
            Audited::Drain => "drain",
            Audited::Stop => "stop",
            Audited::Reconcile => "reconcile",
            Audited::Kill => "kill",
            Audited::Pause => "pause",
            Audited::Release => "release",
            Audited::Resume => "resume",
        }
    }

    /// The verb as typed, when it is one of these.
    fn from_verb(verb: &str) -> Option<Audited> {
        [
            Audited::Drain,
            Audited::Stop,
            Audited::Reconcile,
            Audited::Kill,
            Audited::Pause,
            Audited::Release,
            Audited::Resume,
        ]
        .into_iter()
        .find(|audited| audited.verb() == verb)
    }

    /// Whether the platform leaves service by this command (a live supervisor
    /// is required and its published phase is waited on).
    const fn lifecycle(self) -> bool {
        matches!(self, Audited::Drain | Audited::Stop)
    }

    /// Whether this is one of the two manual releases (`KILL_RELEASE`,
    /// `RESUME_NEW_RISK`): risk-increasing, sent only with the `IMP-60` §4
    /// evidence of the revision the operator read.
    const fn releases(self) -> bool {
        matches!(self, Audited::Release | Audited::Resume)
    }

    /// The options the verb understands.
    fn known_options(self) -> Vec<&'static str> {
        let mut known = vec!["--namespace", "--runtime-sid", "--account", "--config"];
        if self.lifecycle() {
            known.push("--timeout-ms");
        }
        if self.releases() {
            known.extend(["--expected-revision", "--confirm"]);
        }
        if matches!(self, Audited::Kill | Audited::Release) {
            known.extend(["--strategy", "--instrument"]);
        }
        known
    }

    /// The scope a `kill`/`release` names (lead 46 2026-10-13):
    /// `--strategy <id>` or `--instrument <id>`, never both; none = the
    /// account's own kill switch.
    fn scope(self, args: &Args) -> Result<Option<(&'static str, String)>> {
        if !matches!(self, Audited::Kill | Audited::Release) {
            return Ok(None);
        }
        match (args.value("--strategy")?, args.value("--instrument")?) {
            (Some(_), Some(_)) => Err(refused(
                "a scoped kill names --strategy or --instrument, not both",
            )),
            (Some(id), None) => Ok(Some(("STRATEGY", id.to_owned()))),
            (None, Some(id)) => Ok(Some(("INSTRUMENT", id.to_owned()))),
            (None, None) => Ok(None),
        }
    }
}

/// Said on stderr before a release is sent (`AGENTS.md` §2): the verb is the
/// tool, not the approval.
const RELEASE_NOTICE: &str = "stockctl: a kill release / new-risk resume raises risk — running it is \
     정민님's call (AGENTS.md §2: 킬 해제는 명시 승인). Sent only because --confirm was given.";

fn refused(message: impl Into<String>) -> SupervisorError {
    SupervisorError::Refused(message.into())
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Positional state directory plus `--flag value` options, with no defaults
/// invented for a missing value. Further positional operands are accepted only
/// by the verbs that take them ([`Args::with_operands`]).
struct Args {
    state_dir: PathBuf,
    operands: Vec<String>,
    options: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(input: impl Iterator<Item = String>, flags: &[&str]) -> Result<Args> {
        Self::parse_with(input, flags, false)
    }

    /// [`Args::parse`] for a verb that also takes positional operands after the
    /// state directory.
    fn with_operands(input: impl Iterator<Item = String>, flags: &[&str]) -> Result<Args> {
        Self::parse_with(input, flags, true)
    }

    fn parse_with(
        mut input: impl Iterator<Item = String>,
        flags: &[&str],
        operands_allowed: bool,
    ) -> Result<Args> {
        let state_dir = input.next().ok_or_else(|| refused(USAGE))?;
        if state_dir.starts_with("--") {
            return Err(refused(format!(
                "the state directory must come first\n{USAGE}"
            )));
        }
        let mut operands = Vec::new();
        let mut options = Vec::new();
        while let Some(flag) = input.next() {
            if !flag.starts_with("--") {
                if operands_allowed {
                    operands.push(flag);
                    continue;
                }
                return Err(refused(format!("unexpected argument `{flag}`\n{USAGE}")));
            }
            if flags.contains(&flag.as_str()) {
                options.push((flag, None));
                continue;
            }
            let value = input
                .next()
                .ok_or_else(|| refused(format!("`{flag}` requires a value")))?;
            options.push((flag, Some(value)));
        }
        Ok(Args {
            state_dir: PathBuf::from(state_dir),
            operands,
            options,
        })
    }

    fn flag(&self, name: &str) -> bool {
        self.options.iter().any(|(flag, _)| flag == name)
    }

    fn value(&self, name: &str) -> Result<Option<&str>> {
        let mut found = None;
        for (flag, value) in &self.options {
            if flag != name {
                continue;
            }
            if found.is_some() {
                return Err(refused(format!("`{name}` was given twice")));
            }
            found = Some(
                value
                    .as_deref()
                    .ok_or_else(|| refused(format!("`{name}` requires a value")))?,
            );
        }
        Ok(found)
    }

    fn required(&self, name: &str) -> Result<&str> {
        self.value(name)?
            .ok_or_else(|| refused(format!("`{name}` is required\n{USAGE}")))
    }

    /// Refuses an option this verb does not understand, rather than ignoring it.
    fn reject_unknown(&self, known: &[&str]) -> Result<()> {
        for (flag, _) in &self.options {
            if !known.contains(&flag.as_str()) {
                return Err(refused(format!("unknown option `{flag}`\n{USAGE}")));
            }
        }
        Ok(())
    }
}

fn load_config(path: Option<&str>) -> Result<Config> {
    let Some(path) = path else {
        return Ok(Config::default());
    };
    let text =
        std::fs::read_to_string(path).map_err(|error| refused(format!("read {path}: {error}")))?;
    Config::parse(&text).map_err(|error| refused(format!("{path}: {error}")))
}

fn run() -> Result<ExitCode> {
    let mut input = std::env::args().skip(1);
    let verb = input.next().ok_or_else(|| refused(USAGE))?;
    match verb.as_str() {
        "start" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--config"])?;
            let config = load_config(args.value("--config")?)?;
            // `[log]`: the stack's stderr into the rotated log before any child
            // starts; dropped (original stderr back) when `run` returns, so the
            // launcher's file still gets the final error from `main`.
            let capture =
                match &config.log {
                    Some(log) => Some(supervisor::log_capture::install(log).map_err(|error| {
                        refused(format!("[log] {}: {error}", log.dir.display()))
                    })?),
                    None => None,
                };
            let result = supervisor::run(&args.state_dir, config);
            if let (Some(_), Err(error)) = (&capture, &result) {
                eprintln!("{error}");
            }
            drop(capture);
            result?;
            Ok(ExitCode::SUCCESS)
        }
        "health" => {
            let args = Args::parse(input, &["--json"])?;
            args.reject_unknown(&["--json", "--config"])?;
            let config = load_config(args.value("--config")?)?;
            report_health(&args.state_dir, args.flag("--json"), &config)
        }
        "legacy-attest" => {
            let args = Args::parse(input, &[])?;
            args.reject_unknown(&["--config"])?;
            let config = load_config(args.value("--config")?)?;
            legacy_attest(&args.state_dir, &config)
        }
        verb if Audited::from_verb(verb).is_some() => {
            let audited = Audited::from_verb(verb).ok_or_else(|| refused(USAGE))?;
            let flags: &[&str] = if audited.releases() {
                &["--confirm"]
            } else {
                &[]
            };
            let args = Args::parse(input, flags)?;
            args.reject_unknown(&audited.known_options())?;
            let config = load_config(args.value("--config")?)?;
            command(audited, &args, &config)
        }
        "verify-platform-100" => verify_platform_100(input),
        "packages" => packages_command(input),
        "deploy" => deploy_command(input),
        "lots" => lots_command(input),
        "paper" => paper_command(input),
        other => Err(refused(format!("unknown command `{other}`\n{USAGE}"))),
    }
}

/// Seals the scheduled-task store, or refuses and writes nothing.
///
/// Task Scheduler puts a per-task DACL on every definition it registers, so on
/// a default installation an ordinary account can enumerate the store and still
/// be refused some definitions — and no grant on the folder changes that,
/// because the scheduler re-applies the DACL. The alternative this project does
/// NOT take is an allow list that stops asking about those definitions. Instead
/// an administrator runs this verb once: it reads **every** definition or fails,
/// and seals what it read. An ordinary scan may then treat a refused definition
/// as observed only while the seal still accounts for exactly it — same path,
/// same size, same last-write time — so a Windows Update that services one of
/// those tasks puts the platform back to `legacy_scan_incomplete` and the
/// answer is to seal again, never to skip more.
fn legacy_attest(state_dir: &Path, config: &Config) -> Result<ExitCode> {
    let store = supervisor::legacy::task_store_path(config).ok_or_else(|| {
        refused("SystemRoot is not set, so the scheduled-task store was not located")
    })?;
    let now = supervisor::now_ns()?;
    let document = supervisor::legacy::seal_task_store(&store, &config.legacy_markers, now)
        .map_err(refused)?;
    let path = supervisor::attestation::write(state_dir, &document)?;
    let carried: Vec<&str> = document
        .files
        .iter()
        .filter_map(|file| file.marker.as_deref())
        .collect();
    println!(
        "sealed {} definition(s) under {} into {}",
        document.files.len(),
        store.display(),
        path.display()
    );
    if carried.is_empty() {
        println!("no definition carries a retired-daemon marker");
        return Ok(ExitCode::SUCCESS);
    }
    // Sealed, because the seal must state what was read; reported as the
    // refusal it is, because these entries would bring a retired daemon back.
    for file in &document.files {
        if let Some(marker) = &file.marker {
            eprintln!("{} matches {marker}", file.path.display());
        }
    }
    eprintln!(
        "{} definition(s) carry a retired-daemon marker; remove the registrations and seal \
         again before starting the platform",
        carried.len()
    );
    Ok(ExitCode::FAILURE)
}

/// `stockctl health`: the rows and verdict of [`stack::stack_report`] — the
/// same rule `stock-surface serve` answers on `GET /api/v1/stack/health`.
fn report_health(state_dir: &Path, as_json: bool, config: &Config) -> Result<ExitCode> {
    let now = supervisor::now_ns()?;
    // The collector is judged when either side says it is supervised: the
    // configuration this reader was given, or the supervisor's own list of
    // what it manages (`stack_report`).
    let report = stack::stack_report(
        state_dir,
        now,
        config.health_stale_after_ms,
        config.collector.is_some(),
    );
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.to_json(state_dir))?
        );
    } else {
        let rows = &report.rows;
        let width = rows.iter().map(|r| r.document.len()).max().unwrap_or(0);
        println!("{:<width$}  {:<14}  DETAIL", "DOCUMENT", "STATUS");
        for row in rows {
            println!(
                "{:<width$}  {:<14}  {}",
                row.document, row.status, row.detail
            );
        }
        println!("ok = {}", report.ok);
    }
    Ok(if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Requires a live supervisor before asking it to do anything.
fn live_supervisor(state_dir: &Path) -> Result<LockRecord> {
    let record = lock::read_record(state_dir).map_err(|error| {
        refused(format!(
            "no supervisor owns {}: {error}",
            state_dir.display()
        ))
    })?;
    if !record.is_live()? {
        return Err(refused(format!(
            "the supervisor recorded in {} (pid {}) is not running",
            lock::record_path(state_dir).display(),
            record.pid
        )));
    }
    Ok(record)
}

/// Runs one audited operator command and, for a lifecycle verb, waits until the
/// platform's own published health shows what the command did.
///
/// There is no raw console path for any of these: the runtime refuses a console
/// `RECONCILE` (`local.rs`: "use stock-human HumanCommand for audited
/// reconciliation") and takes `DRAIN`/`STOP` only as applied `HumanCommand`s, so
/// these verbs exist to spare an operator hand-assembling one.
fn command(audited: Audited, args: &Args, config: &Config) -> Result<ExitCode> {
    let state_dir = args.state_dir.as_path();
    // The whole invocation is judged before anything is touched: a missing
    // namespace, identity or account is a usage error, not a half-issued
    // command.
    let namespace = args.required("--namespace")?;
    let runtime_sid = args.required("--runtime-sid")?;
    let account = args.required("--account")?;
    let timeout_ms = match args.value("--timeout-ms")? {
        Some(value) => value
            .parse::<u64>()
            .map_err(|error| refused(format!("--timeout-ms `{value}`: {error}")))?,
        None => config.stop_timeout_ms,
    };
    // A release is sent against the control revision the operator read, and
    // only when they confirmed it; a brake passes a moved revision (IN-0037)
    // and states none.
    let expected_revision = if audited.releases() {
        let value = args.required("--expected-revision")?;
        let revision = value
            .parse::<u64>()
            .map_err(|error| refused(format!("--expected-revision `{value}`: {error}")))?;
        if !args.flag("--confirm") {
            return Err(refused(format!(
                "`{}` raises risk: it needs --confirm (and 정민님's approval, AGENTS.md §2)\n{USAGE}",
                audited.verb()
            )));
        }
        eprintln!("{RELEASE_NOTICE}");
        // The release's state refresh is a read made here: the revision the
        // runtime's rows state now, which must be the one the operator stated —
        // else nothing is sent (safety-auditor 2026-10-11).
        let runtime_db = state_dir.join(stock_host::packages::RUNTIME_DATABASE);
        let current =
            stock_host::human::read_control_revision(&runtime_db, account).map_err(|error| {
                refused(format!(
                    "`{}` not sent: the control revision of {account} does not read ({error})",
                    audited.verb()
                ))
            })?;
        if current != revision {
            return Err(refused(format!(
                "`{}` not sent: {account}'s control revision is {current}, not the stated \
                 --expected-revision {revision} — read it again",
                audited.verb()
            )));
        }
        revision
    } else {
        0
    };
    // A lifecycle verb names a live supervisor, so "nothing owns this
    // directory" is answered here rather than as a pipe failure further in.
    let owner = if audited.lifecycle() {
        Some(live_supervisor(state_dir)?)
    } else {
        None
    };
    let scope = audited.scope(args)?;
    let output = dispatch_human(
        audited,
        scope,
        state_dir,
        namespace,
        runtime_sid,
        account,
        expected_revision,
        config,
    )?;
    // The record is stock-human's, printed unchanged: reinterpreting an audit
    // record in a CLI would make two disagreeing accounts of the same command.
    print!("{}", String::from_utf8_lossy(&output.stdout));
    let state = record_state(&output.stdout);
    let Some(owner) = owner else {
        // An account verb is done only when its record says APPLIED: stock-human
        // completes a command the ledger REJECTED (a moved revision, a refused
        // brake) as a finished exchange, and a script that took that exit for
        // an applied kill would be worse off than with a failure.
        if output.status.success() && state.as_deref() != Some("APPLIED") {
            eprintln!(
                "the {} command ended {}, not APPLIED",
                audited.verb(),
                state.as_deref().unwrap_or("without a record")
            );
        }
        return Ok(
            if output.status.success() && state.as_deref() == Some("APPLIED") {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            },
        );
    };
    if !output.status.success() {
        return Err(refused(format!(
            "stock-human did not complete the {} command; it stays recoverable in human.sqlite",
            audited.verb()
        )));
    }
    // Only an APPLIED command may be waited on. A REJECTED or missing record is
    // a command the platform refused, and a CLI that then waited for a shutdown
    // would be waiting for something nobody authorised.
    let state = state.ok_or_else(|| refused("stock-human printed no command record"))?;
    if state != "APPLIED" {
        return Err(refused(format!(
            "the {} command ended {state}, not APPLIED",
            audited.verb()
        )));
    }
    await_effect(audited, state_dir, &owner, timeout_ms)
}

/// The `state` of the command record stock-human printed (its first line),
/// when there is one.
fn record_state(stdout: &[u8]) -> Option<String> {
    let line = stdout.split(|byte| *byte == b'\n').next()?;
    serde_json::from_slice::<Value>(line.trim_ascii())
        .ok()?
        .get("state")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Where each execution service stands in its §10 shutdown, from its
/// published health document: `; STOCK_EXECD next STEP held: why` for each
/// that owes a step. Empty when none does or none can be read.
fn shutdown_holds(state_dir: &Path) -> String {
    let mut said = String::new();
    for (code, file) in [
        ("STOCK_RUNTIME", "stock-runtime.json"),
        ("STOCK_EXECD", "stock-execd.json"),
    ] {
        let Ok(document) = health::read(state_dir, file) else {
            continue;
        };
        let snapshot = &document["snapshot"];
        let Some(step) = snapshot["next_shutdown_step"].as_str() else {
            continue;
        };
        said.push_str("; ");
        said.push_str(code);
        said.push_str(" next ");
        said.push_str(step);
        if let Some(hold) = snapshot["shutdown_hold"].as_str() {
            said.push_str(" held: ");
            said.push_str(hold);
        }
    }
    said
}

/// Waits for the supervisor's published document to reflect an APPLIED
/// lifecycle command.
fn await_effect(
    audited: Audited,
    state_dir: &Path,
    owner: &LockRecord,
    timeout_ms: u64,
) -> Result<ExitCode> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let gone = !owner.is_live()?;
        let document = health::read(state_dir, "stockctl.json").ok();
        let phase = document
            .as_ref()
            .and_then(|d| d.get("phase"))
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_string();
        let fault = document
            .as_ref()
            .and_then(|d| d.get("fault"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // STOP is only complete when the supervisor has released the directory;
        // DRAIN is complete as soon as the services have left SERVING. The
        // account verbs never arrive here: they leave the platform serving, so
        // `command` returns as soon as their record is printed.
        let reached = if audited == Audited::Stop {
            gone
        } else {
            gone || matches!(
                phase.as_str(),
                "DRAINING" | "STOPPING" | "STOPPED" | "FAILED"
            )
        };
        if reached {
            println!("phase = {phase}");
            if let Some(fault) = &fault {
                eprintln!("supervisor fault: {fault}");
            }
            return Ok(if phase == "FAILED" || fault.is_some() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            });
        }
        if Instant::now() >= deadline {
            return Err(refused(format!(
                "the applied {} command was not reflected in stockctl.json within {timeout_ms}ms \
                 (phase = {phase}){}",
                audited.verb(),
                shutdown_holds(state_dir)
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Builds the `HumanCommand`, hands it to `stock-human` and returns what that
/// console said. Nothing about authority is decided here: a release carries
/// the evidence of the revision the operator stated (`expected_revision`,
/// `stock_host::human::release_evidence`) and the ledger judges it.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn dispatch_human(
    audited: Audited,
    scope: Option<(&'static str, String)>,
    state_dir: &Path,
    namespace: &str,
    runtime_sid: &str,
    account: &str,
    expected_revision: u64,
    config: &Config,
) -> Result<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
    use stock_surface::{
        ActorId, CommandId, EntityId, EntityKind, EntityRef, HumanCommand, HumanCommandKind,
        HumanPayload, PayloadValue, RiskApproval, RiskIncreasing, RiskReducing,
    };
    let now = supervisor::now_ns()?;
    // The actor is the Windows principal running stockctl, read from the OS.
    // `issued_by` text from a file would not be authorisation (IN-0019).
    let actor = stock_ipc::windows::process_user_sid(None)
        .map_err(|error| refused(format!("actor SID: {error}")))?;
    let field = |error: stock_surface::SurfaceError| refused(error.to_string());
    let kind = match audited {
        Audited::Kill if scope.is_some() => {
            HumanCommandKind::RiskReducing(RiskReducing::KillScopeActivate)
        }
        Audited::Release if scope.is_some() => {
            HumanCommandKind::RiskIncreasing(RiskIncreasing::KillScopeRelease)
        }
        Audited::Drain => HumanCommandKind::RiskReducing(RiskReducing::Drain),
        Audited::Stop => HumanCommandKind::RiskReducing(RiskReducing::Stop),
        Audited::Reconcile => HumanCommandKind::RiskReducing(RiskReducing::RequestReconcile),
        Audited::Kill => HumanCommandKind::RiskReducing(RiskReducing::KillActivate),
        Audited::Pause => HumanCommandKind::RiskReducing(RiskReducing::PauseNewRisk),
        Audited::Release => HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease),
        Audited::Resume => HumanCommandKind::RiskIncreasing(RiskIncreasing::ResumeNewRisk),
    };
    let id = CommandId::new(format!("stockctl-{}-{now}", audited.verb())).map_err(field)?;
    let actor = ActorId::new(actor.as_str()).map_err(field)?;
    let approval = if audited.releases() {
        stock_host::human::release_evidence(&id, &actor, expected_revision, now).map_err(field)?
    } else {
        RiskApproval::none()
    };
    let command = HumanCommand::new(
        id,
        actor,
        kind,
        EntityRef::new(EntityKind::System, EntityId::new(account).map_err(field)?)
            .map_err(field)?,
        expected_revision,
        now,
        // One minute of authority. A command that outlived its window is
        // refused by the runtime's own TTL check, so a console left open, or a
        // dispatch recovered after a later boot, cannot stop that boot.
        now + 60_000_000_000,
        match &scope {
            None => HumanPayload::empty(),
            Some((kind, id)) => HumanPayload::new(std::collections::BTreeMap::from([
                ("scope_id".to_owned(), PayloadValue::Text(id.clone())),
                (
                    "scope_kind".to_owned(),
                    PayloadValue::Text((*kind).to_owned()),
                ),
            ]))
            .map_err(field)?,
        },
    )
    .map_err(field)?;
    let submission = json!({
        "account": account,
        "command": command,
        "approval": approval,
    });
    let human = match &config.human_exe {
        Some(path) => path.clone(),
        None => supervisor::sibling_exe("stock-human.exe")?,
    };
    let mut child = Command::new(&human)
        .arg(state_dir)
        .arg(namespace)
        .arg(runtime_sid)
        .current_dir(state_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| refused(format!("start {}: {error}", human.display())))?;
    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| refused("stock-human stdin was not piped"))?;
        writeln!(stdin, "{submission}")?;
    }
    Ok(child.wait_with_output()?)
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn dispatch_human(
    _audited: Audited,
    _scope: Option<(&'static str, String)>,
    _state_dir: &Path,
    _namespace: &str,
    _runtime_sid: &str,
    _account: &str,
    _expected_revision: u64,
    _config: &Config,
) -> Result<std::process::Output> {
    Err(refused(
        "operator commands go through the authenticated Windows human pipe",
    ))
}

/// `stockctl deploy init <operator.toml>` (`stock_host::deploy`): the summary
/// on stdout and exit 0, or the refusal on stderr and exit 1.
fn deploy_command(input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let words: Vec<String> = input.collect();
    let usage = || {
        refused(format!(
            "usage: stockctl deploy init <operator.toml> [--at <RFC 3339>] [--stage]\n       \
             stockctl deploy promote <output_dir> --run-id <id>\n{USAGE}"
        ))
    };
    // `deploy promote`: the restart script's step between the stop and the boot (the stage
    // slot `deploy init --stage` left, `stock_host::deploy::promote`).
    if let [verb, output_dir, flag, run_id] = words.as_slice()
        && verb == "promote"
        && flag == "--run-id"
    {
        let promoted = stock_host::deploy::promote(Path::new(output_dir), run_id)
            .map_err(|error| refused(format!("deploy promote refused: {error}")))?;
        println!(
            "deploy promote: {} file(s) into {} (removed {:?}); backup {}; stage now {}",
            promoted.files.len(),
            promoted.output_dir.display(),
            promoted.removed,
            promoted.backup.display(),
            promoted.promoted_stage.display()
        );
        for (name, sha256) in &promoted.files {
            println!("  {name}  sha256={sha256}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let staged = words.last().is_some_and(|word| word == "--stage");
    let words: &[String] = if staged {
        &words[..words.len() - 1]
    } else {
        &words
    };
    let (verb, operator, at) = match words {
        [verb, operator] => (verb, operator, None),
        [verb, operator, flag, at] if flag == "--at" => (verb, operator, Some(at)),
        _ => return Err(usage()),
    };
    if verb != "init" {
        return Err(refused(format!("unknown deploy verb `{verb}`\n{USAGE}")));
    }
    // `--at`: rehearse as of another instant (the cutover's), which also
    // moves the backfill's last day; the files are the same either way but
    // for what the lake held by then.
    let now = match at {
        None => supervisor::now_ns()?,
        Some(at) => chrono::DateTime::parse_from_rfc3339(at)
            .ok()
            .and_then(|at| at.timestamp_nanos_opt())
            .ok_or_else(|| refused(format!("--at `{at}` is not an RFC 3339 instant")))?,
    };
    let generated = stock_host::deploy::init_staged(Path::new(&operator), now, staged)
        .map_err(|error| refused(format!("deploy init refused: {error}")))?;
    print!("{}", generated.render());
    Ok(ExitCode::SUCCESS)
}

/// `stockctl lots migrate-memory | rollback-memory --runtime <runtime.sqlite> [--check]
/// [--at-ns <ns>]` (`stock_host::lots`): exactly one JSON line per outcome, a refused command
/// line included, and exit 1 unless `ok`.
fn lots_command(mut input: impl Iterator<Item = String>) -> Result<ExitCode> {
    use stock_host::lots::Conversion;
    let verb = input.next().unwrap_or_default();
    let (kind, outcome) = match verb.as_str() {
        "migrate-memory" => (
            Conversion::Migrate,
            lots_convert(Conversion::Migrate, input),
        ),
        "rollback-memory" => (
            Conversion::Rollback,
            lots_convert(Conversion::Rollback, input),
        ),
        _ => (
            Conversion::Migrate,
            Err(stock_host::lots::LotsError::Usage(format!(
                "unknown lots verb `{verb}`\n{USAGE}"
            ))),
        ),
    };
    println!("{}", stock_host::lots::render_as(kind, &outcome)?);
    Ok(if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// The arguments of `lots migrate-memory` / `rollback-memory`, each at most once, then `kind`'s
/// conversion.
fn lots_convert(
    kind: stock_host::lots::Conversion,
    mut words: impl Iterator<Item = String>,
) -> std::result::Result<stock_host::lots::MigrateMemoryReport, stock_host::lots::LotsError> {
    use stock_host::lots::LotsError;
    let mut runtime = None;
    let mut check = false;
    let mut at_ns = None;
    while let Some(word) = words.next() {
        match word.as_str() {
            "--check" if !check => check = true,
            "--runtime" if runtime.is_none() => {
                let value = words
                    .next()
                    .ok_or_else(|| LotsError::Usage("`--runtime` requires a value".to_owned()))?;
                runtime = Some(PathBuf::from(value));
            }
            "--at-ns" if at_ns.is_none() => {
                let value = words
                    .next()
                    .ok_or_else(|| LotsError::Usage("`--at-ns` requires a value".to_owned()))?;
                at_ns =
                    Some(value.parse::<i64>().map_err(|error| {
                        LotsError::Usage(format!("--at-ns `{value}`: {error}"))
                    })?);
            }
            other => {
                return Err(LotsError::Usage(format!(
                    "unexpected or repeated argument `{other}`\n{USAGE}"
                )));
            }
        }
    }
    let runtime =
        runtime.ok_or_else(|| LotsError::Usage(format!("`--runtime` is required\n{USAGE}")))?;
    match kind {
        stock_host::lots::Conversion::Migrate => {
            stock_host::lots::migrate_memory(&runtime, check, at_ns, &SystemClock)
        }
        stock_host::lots::Conversion::Rollback => {
            stock_host::lots::rollback_memory(&runtime, check, at_ns, &SystemClock)
        }
    }
}

/// `stockctl paper adopt` (`stock_host::paper_adopt`): one JSON line, exit 1 unless `ok`.
fn paper_command(mut input: impl Iterator<Item = String>) -> Result<ExitCode> {
    use stock_host::paper_adopt::{self, AdoptError, AdoptRequest};
    let verb = input.next().unwrap_or_default();
    if verb == "restate-fill" {
        return paper_restate_fill(input);
    }
    if verb == "restate-day" {
        return paper_restate_day(input);
    }
    let outcome = if verb == "adopt" {
        Args::parse(input, &["--check"])
            .map_err(|error| AdoptError::Usage(error.to_string()))
            .and_then(|args| {
                args.reject_unknown(&["--check", "--execd", "--shadow-config", "--file"])
                    .and_then(|()| {
                        Ok(AdoptRequest {
                            state_dir: args.state_dir.clone(),
                            execd_dir: PathBuf::from(args.required("--execd")?),
                            shadow_config: PathBuf::from(args.required("--shadow-config")?),
                            file: PathBuf::from(args.required("--file")?),
                            check: args.flag("--check"),
                        })
                    })
                    .map_err(|error| AdoptError::Usage(error.to_string()))
            })
            .and_then(|request| {
                let at_ns = stock_domain::sqlite::LeaseClock::now_ns(&SystemClock)
                    .map_err(|error| AdoptError::Usage(format!("clock: {error}")))?;
                paper_adopt::adopt(&request, at_ns)
            })
    } else {
        Err(AdoptError::Usage(format!(
            "unknown paper verb `{verb}`\n{USAGE}"
        )))
    };
    println!(
        "{}",
        paper_adopt::render(&outcome).map_err(|error| refused(error.to_string()))?
    );
    Ok(if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `stockctl paper restate-fill <state-dir> --file <restate.json> [--check]`
/// (`stock_host::paper_restate`).
fn paper_restate_fill(input: impl Iterator<Item = String>) -> Result<ExitCode> {
    use stock_host::paper_restate::{self, RestateError};
    let outcome = Args::parse(input, &["--check"])
        .and_then(|args| {
            args.reject_unknown(&["--check", "--file"])?;
            Ok((
                args.state_dir.clone(),
                PathBuf::from(args.required("--file")?),
                args.flag("--check"),
            ))
        })
        .map_err(|error| RestateError::Usage(error.to_string()))
        .and_then(|(state_dir, file, check)| {
            paper_restate::restate_fill(&state_dir, &file, check, &SystemClock)
        });
    println!(
        "{}",
        paper_restate::render(&outcome).map_err(|error| refused(error.to_string()))?
    );
    Ok(if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `stockctl paper restate-day <state-dir> --file <restate.json> [--check]`
/// (`stock_host::paper_restate_day`).
fn paper_restate_day(input: impl Iterator<Item = String>) -> Result<ExitCode> {
    use stock_host::paper_restate_day::{self, RestateDayError};
    let outcome = Args::parse(input, &["--check"])
        .and_then(|args| {
            args.reject_unknown(&["--check", "--file"])?;
            Ok((
                args.state_dir.clone(),
                PathBuf::from(args.required("--file")?),
                args.flag("--check"),
            ))
        })
        .map_err(|error| RestateDayError::Usage(error.to_string()))
        .and_then(|(state_dir, file, check)| {
            paper_restate_day::restate_day(&state_dir, &file, check, &SystemClock)
        });
    println!(
        "{}",
        paper_restate_day::render(&outcome).map_err(|error| refused(error.to_string()))?
    );
    Ok(if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Hands every argument through to `verify_platform_100` and returns its code.
fn verify_platform_100(input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let arguments: Vec<String> = input.skip_while(|a| a == "--").collect();
    let binary = supervisor::sibling_exe("verify_platform_100.exe")?;
    let status = Command::new(&binary)
        .args(&arguments)
        .status()
        .map_err(|error| refused(format!("start {}: {error}", binary.display())))?;
    let code = status
        .code()
        .ok_or_else(|| refused("verify_platform_100 did not return an exit code"))?;
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
}

/// `stockctl packages <verb>`: exactly one JSON line per outcome — a refused
/// command line, an unreadable clock and an unreadable principal included
/// (`stock_host::packages::render`) — and exit 1 unless `ok`.
fn packages_command(mut input: impl Iterator<Item = String>) -> Result<ExitCode> {
    let verb = input.next().unwrap_or_default();
    match verb.as_str() {
        "register" => emit(
            "packages.register",
            operator().and_then(|actor| packages_register(input, &actor)),
        ),
        "activate" => emit(
            "packages.activate",
            operator().and_then(|actor| packages_activate(input, &actor)),
        ),
        "list" => emit("packages.list", packages_list(input)),
        "handover" => emit("packages.handover", packages_handover(input)),
        "supersede" => emit(
            "packages.supersede",
            operator().and_then(|actor| packages_supersede(input, &actor)),
        ),
        "rollback" => emit(
            "packages.rollback",
            operator().and_then(|actor| packages_rollback(input, &actor)),
        ),
        other => {
            let error = PackagesError::Usage(format!("unknown packages verb `{other}`\n{USAGE}"));
            println!("{}", packages::render_failure("packages", &error)?);
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Prints the outcome's line and turns it into the exit code.
fn emit<T: Serialize>(
    verb: &str,
    outcome: std::result::Result<T, PackagesError>,
) -> Result<ExitCode> {
    println!("{}", packages::render(verb, &outcome)?);
    Ok(if outcome.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// A command-line refusal as a packages outcome.
fn usage(error: SupervisorError) -> PackagesError {
    PackagesError::Usage(error.to_string())
}

/// `--expected-revision`: a revision number, `0` for "nothing activated yet".
fn expected_revision(args: &Args) -> std::result::Result<u64, PackagesError> {
    let value = args.required("--expected-revision").map_err(usage)?;
    value
        .parse::<u64>()
        .map_err(|error| PackagesError::Usage(format!("--expected-revision `{value}`: {error}")))
}

/// `--to-revision`: a number too large to be any revision names none, which is
/// `UNKNOWN_REVISION` rather than a malformed argument.
fn target_revision(args: &Args) -> std::result::Result<u64, PackagesError> {
    let value = args.required("--to-revision").map_err(usage)?;
    value.parse::<u64>().map_err(|error| match error.kind() {
        std::num::IntErrorKind::PosOverflow => PackagesError::UnknownRevision {
            revision: value.to_owned(),
        },
        _ => PackagesError::Usage(format!("--to-revision `{value}`: {error}")),
    })
}

fn packages_register(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<RegisterReport, PackagesError> {
    let args = Args::with_operands(input, &[]).map_err(usage)?;
    args.reject_unknown(&[]).map_err(usage)?;
    let sources: Vec<PathBuf> = args.operands.iter().map(PathBuf::from).collect();
    packages::register(&args.state_dir, &sources, &SystemClock, actor)
}

fn packages_activate(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<ActivateReport, PackagesError> {
    let args = Args::with_operands(input, &[]).map_err(usage)?;
    args.reject_unknown(&["--expected-revision"])
        .map_err(usage)?;
    let members = args
        .operands
        .iter()
        .map(|token| Member::parse(token))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let expected = expected_revision(&args)?;
    packages::activate(&args.state_dir, &members, expected, &SystemClock, actor)
}

fn packages_list(
    input: impl Iterator<Item = String>,
) -> std::result::Result<ListReport, PackagesError> {
    let args = Args::parse(input, &[]).map_err(usage)?;
    args.reject_unknown(&[]).map_err(usage)?;
    packages::list(&args.state_dir)
}

fn packages_handover(
    input: impl Iterator<Item = String>,
) -> std::result::Result<HandoverReport, PackagesError> {
    let args = Args::with_operands(input, &[]).map_err(usage)?;
    args.reject_unknown(&[]).map_err(usage)?;
    let [token] = args.operands.as_slice() else {
        return Err(PackagesError::Usage(
            "handover needs exactly one <strategy_id>@<version>".to_owned(),
        ));
    };
    packages::handover(&args.state_dir, &PackageRef::parse(token)?)
}

fn packages_supersede(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<SupersedeReport, PackagesError> {
    let args = Args::with_operands(input, &[]).map_err(usage)?;
    args.reject_unknown(&["--by"]).map_err(usage)?;
    let [token] = args.operands.as_slice() else {
        return Err(PackagesError::Usage(
            "supersede needs exactly one <strategy_id>@<version>".to_owned(),
        ));
    };
    let by = args.required("--by").map_err(usage)?;
    packages::supersede(
        &args.state_dir,
        &PackageRef::parse(token)?,
        by,
        &SystemClock,
        actor,
    )
}

fn packages_rollback(
    input: impl Iterator<Item = String>,
    actor: &str,
) -> std::result::Result<RollbackReport, PackagesError> {
    let args = Args::parse(input, &[]).map_err(usage)?;
    args.reject_unknown(&["--to-revision", "--expected-revision"])
        .map_err(usage)?;
    let target = target_revision(&args)?;
    let expected = expected_revision(&args)?;
    packages::rollback(&args.state_dir, target, expected, &SystemClock, actor)
}

/// Who a registry decision is recorded as made by: the Windows principal
/// running `stockctl`, read from the OS as the audited verbs read it (IN-0019).
#[cfg(windows)]
fn operator() -> std::result::Result<String, PackagesError> {
    stock_ipc::windows::process_user_sid(None)
        .map(|sid| format!("stockctl:{sid}"))
        .map_err(|error| {
            PackagesError::Identity(format!(
                "the principal running stockctl could not be read: {error}"
            ))
        })
}

/// Off Windows no OS principal is read, so the record names the tool alone
/// rather than an unverified user name.
#[cfg(not(windows))]
fn operator() -> std::result::Result<String, PackagesError> {
    Ok("stockctl".to_owned())
}
