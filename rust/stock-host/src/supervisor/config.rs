//! `stockctl.toml`: everything the supervisor needs that is not a fact about
//! the machine it is running on.
//!
//! Service arguments are a pass-through list, never a vocabulary this module
//! understands. `--session`, `--pipe`, `--runtime-sid`, `--execd-sid`,
//! `--human-pipe`, `--boot`, and the `--release-bundle`/`--authority-root`
//! flags that are still to come belong to `local.rs`; a supervisor that parsed
//! them would have to be edited every time a service grows an option.
//!
//! Unknown keys are refused (`IN-0044`): a typo in an operating configuration
//! must fail the boot, not be silently ignored.

use std::path::PathBuf;

use serde::Deserialize;

/// Image-name prefixes scanned for a retired Python daemon.
fn default_process_images() -> Vec<String> {
    vec!["python".to_string(), "py.exe".to_string()]
}

/// Command-line fragments that name a retired Python trading daemon.
///
/// `PLAN.md` OPS-17 and `ARCHITECTURE.md` §9-1 condition 4: a reboot that brings
/// one of these back is a FAIL, not a warning. `stock_desk.py` is deliberately
/// absent — the desk boot shortcut is not a trading daemon.
pub fn default_markers() -> Vec<String> {
    vec![
        "stockbot.app.runner".to_string(),
        "stock_analysis_worker".to_string(),
        "us_shadow_runner".to_string(),
        "us_order_runner".to_string(),
    ]
}

const fn default_tick_ms() -> u64 {
    100
}
const fn default_health_interval_ms() -> u64 {
    500
}
const fn default_health_stale_after_ms() -> u64 {
    5_000
}
const fn default_start_timeout_ms() -> u64 {
    30_000
}
const fn default_stop_timeout_ms() -> u64 {
    30_000
}
const fn default_restart_limit() -> u32 {
    1
}
/// `0`: a child's restart budget is never given back (the budget counts a lifetime).
const fn default_restart_reset_after_ms() -> u64 {
    0
}
/// Longer than `stock_domain::sqlite::LEASE_TTL_NS` (30.000s) on purpose.
///
/// A child that crashed did not release its SQLite writer lease, and
/// `claim_locked` refuses a live lease held by another pid. Restarting before
/// the TTL expires is therefore guaranteed to fail with `LeaseHeld`, so the
/// backoff waits the lease out instead of burning the restart budget.
const fn default_restart_backoff_ms() -> u64 {
    31_000
}
const fn default_legacy_scan_interval_ms() -> u64 {
    5_000
}

/// Parsed `stockctl.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// `stock-runtime.exe`. Defaults to the sibling of the running `stockctl`.
    #[serde(default)]
    pub runtime_exe: Option<PathBuf>,
    /// `stock-execd.exe`. Defaults to the sibling of the running `stockctl`.
    #[serde(default)]
    pub execd_exe: Option<PathBuf>,
    /// `stock-surface.exe`. Defaults to the sibling of the running `stockctl`.
    #[serde(default)]
    pub surface_exe: Option<PathBuf>,
    /// `stock-human.exe`, used by `stockctl reconcile`. Defaults to the sibling.
    #[serde(default)]
    pub human_exe: Option<PathBuf>,
    /// Arguments appended after the state directory when starting the runtime.
    #[serde(default)]
    pub runtime_args: Vec<String>,
    /// Arguments appended after the state directory when starting execd.
    #[serde(default)]
    pub execd_args: Vec<String>,
    /// Arguments appended after the state directory when starting the read
    /// model. Same pass-through rule as the other two.
    #[serde(default)]
    pub surface_args: Vec<String>,
    /// Execd's own state directory (absolute; `deploy::PAPER_EXECD_STATE_DIR`
    /// under the supervisor's): execd is started with it as its state directory
    /// and working directory, never the supervisor's (item A). Absent = the
    /// supervisor's, as before.
    #[serde(default)]
    pub execd_state_dir: Option<PathBuf>,
    /// Supervisor loop period.
    #[serde(default = "default_tick_ms")]
    pub tick_ms: u64,
    /// How often a `HEALTH` request is issued to each child.
    #[serde(default = "default_health_interval_ms")]
    pub health_interval_ms: u64,
    /// A child with no snapshot for this long is reported `health_stale`.
    #[serde(default = "default_health_stale_after_ms")]
    pub health_stale_after_ms: u64,
    /// Upper bound on the whole boot dependency order.
    #[serde(default = "default_start_timeout_ms")]
    pub start_timeout_ms: u64,
    /// Upper bound on drain + stop.
    #[serde(default = "default_stop_timeout_ms")]
    pub stop_timeout_ms: u64,
    /// Restarts allowed per child before the supervisor fails.
    #[serde(default = "default_restart_limit")]
    pub restart_limit: u32,
    /// A restarted child that has then run this long without exiting has its restart budget
    /// given back (`0` = never). `restart_limit` then bounds restarts that come in a burst, not
    /// a lifetime: the 2026-09-28 platform spent ten execd restarts over one night and stayed
    /// `FAILED` until someone restarted it (owner decision 2026-09-29, Shadow: ten minutes).
    #[serde(default = "default_restart_reset_after_ms")]
    pub restart_reset_after_ms: u64,
    /// Delay between observing a child exit and restarting it. Must outlast the
    /// writer lease TTL, or a crashed child cannot reclaim its own database.
    #[serde(default = "default_restart_backoff_ms")]
    pub restart_backoff_ms: u64,
    /// How often the legacy-daemon scan repeats while serving.
    #[serde(default = "default_legacy_scan_interval_ms")]
    pub legacy_scan_interval_ms: u64,
    /// Image-name prefixes (case-insensitive) whose command line is inspected.
    #[serde(default = "default_process_images")]
    pub legacy_process_images: Vec<String>,
    /// Command-line fragments that identify a retired daemon.
    #[serde(default = "default_markers")]
    pub legacy_markers: Vec<String>,
    /// Autostart directories to scan. Empty means the per-user Startup folder.
    #[serde(default)]
    pub legacy_autostart_dirs: Vec<PathBuf>,
    /// Task Scheduler's definition store. Absent means this machine's own
    /// `%SystemRoot%\System32\Tasks`. Declaring it is for a test platform or an
    /// installation that keeps the store elsewhere; it does not narrow what is
    /// looked for, only where.
    #[serde(default)]
    pub legacy_task_store: Option<PathBuf>,
    /// The market-data collector, when this deployment supervises one. Absent
    /// = no collector is started, and `stockctl health` has no row for it.
    #[serde(default)]
    pub collector: Option<CollectorConfig>,
    /// The Toss account reader (`[broker_view]`), when this deployment
    /// supervises one. Absent = not started, no health row.
    #[serde(default)]
    pub broker_view: Option<BrokerViewConfig>,
    /// The live accounts' execd (`[live_execd]`, `crate::live_config`), when
    /// the deployment declares `[[live]]`. Absent = not started, no health row
    /// — every deployment without a live account.
    #[serde(default)]
    pub live_execd: Option<LiveExecdConfig>,
    /// `[log]`: the supervisor's and its children's stderr into rotated files
    /// (`supervisor::log_capture`). Absent = stderr stays whatever the
    /// launcher gave `stockctl` (the 2026-09-27..10-01 `stack.err.log` grew to
    /// 67 MB that way, unrotated).
    #[serde(default)]
    pub log: Option<LogConfig>,
}

const fn default_log_max_bytes() -> u64 {
    64 * 1024 * 1024
}
const fn default_log_keep() -> usize {
    14
}
fn default_log_stem() -> String {
    "stack".to_string()
}

/// `[log]`: where `stockctl start` writes the stack's stderr, and how it rotates.
///
/// One live file `<dir>/<stem>.log`; it is renamed to
/// `<stem>.<YYYYMMDD-HHMMSS>.log` (local time of the rotation) once it reaches
/// `max_bytes` or the local day changes, and the newest `keep` rotated files
/// are kept. A line is never split across files and the live file is never
/// truncated.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogConfig {
    /// Directory of the live and the rotated files (created when missing).
    pub dir: PathBuf,
    /// File stem (`stack` = `stack.log`). Not `stack.err` — that file stays the
    /// launcher's own redirect.
    #[serde(default = "default_log_stem")]
    pub stem: String,
    /// Rotate once the live file reaches this size.
    #[serde(default = "default_log_max_bytes")]
    pub max_bytes: u64,
    /// Rotated files kept (oldest removed first; only this stem's rotated names).
    #[serde(default = "default_log_keep")]
    pub keep: usize,
}

/// `[broker_view]`: the `stock-broker-view.exe` child — the real Toss
/// account, GET-only, into its own store (`data/state/toss_account.sqlite`).
///
/// Parented like the collector: started after it, stopped before it, restarted
/// under the same budget, and — owning no execution state and no order
/// capability — never the reason the core goes down. Its arguments pass
/// through unparsed (its `--env-file` and `--salt-file` are paths the
/// supervisor never opens).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrokerViewConfig {
    /// `stock-broker-view.exe`. Defaults to the sibling of the running `stockctl`.
    #[serde(default)]
    pub exe: Option<PathBuf>,
    /// Arguments appended after the state directory.
    #[serde(default)]
    pub args: Vec<String>,
}

/// `[live_execd]`: the live accounts' execd (`stock-execd-live.exe`, the
/// execd image under its own name, run with `--execd-role live`).
///
/// It runs as its own Windows principal (`sid`, safety audit HIGH-1), which
/// `stockctl` — running as the runtime's — cannot start a process as. So it
/// is **adopted**, not spawned: its scheduled task (`task`, registered at
/// install with that account's credentials, typed by the owner) starts it as
/// `stock-execd-live.exe --stockctl-config <this file>`, and it reads its
/// state directory and arguments from this table. `stockctl` runs and ends the
/// task through Task Scheduler, speaks to the process over the control pipe of
/// `pipe_namespace` (requests in, health out — its stdin/stdout protocol, one
/// line per frame), never opens or terminates the process, and never lets it
/// block or fail the platform: not up, it is a red health row with its reason
/// and the live accounts stay unavailable (`crate::supervisor`, "The live
/// execd"). `exe` and `args` are what the task's process reads; the
/// supervisor passes neither.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveExecdConfig {
    /// `stock-execd-live.exe`. Defaults to the sibling of the running `stockctl`.
    #[serde(default)]
    pub exe: Option<PathBuf>,
    /// Its own state directory (absolute) — never the supervisor's: two
    /// execds never share an execution file or a process lock.
    pub state_dir: PathBuf,
    /// Arguments after its state directory, as the task's process reads them.
    #[serde(default)]
    pub args: Vec<String>,
    /// Its scheduled task's full path (`\STOCK\STOCK Live execd`).
    pub task: String,
    /// Its pipe namespace (`<identities.pipe_namespace>-live`): the control
    /// channel is that namespace's telemetry endpoint.
    pub pipe_namespace: String,
    /// Its own principal (`identities.live_execd_sid`): the control pipe is
    /// served only by a process running as it (the pipe object's owner).
    pub sid: String,
}

/// `[collector]`: the `stock-stream.exe` child.
///
/// Started last and stopped first, like the read model: it owns no execution
/// state, and a collector that will not stay up is a failed child in health —
/// the core keeps running and reads the intraday facts it lacks as missing.
/// Its arguments follow the same pass-through rule as every other child's:
/// the supervisor puts the state directory first and never parses the rest.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectorConfig {
    /// `stock-stream.exe`. Defaults to the sibling of the running `stockctl`.
    #[serde(default)]
    pub exe: Option<PathBuf>,
    /// Arguments appended after the state directory.
    #[serde(default)]
    pub args: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            runtime_exe: None,
            execd_exe: None,
            surface_exe: None,
            human_exe: None,
            runtime_args: Vec::new(),
            execd_args: Vec::new(),
            surface_args: Vec::new(),
            execd_state_dir: None,
            tick_ms: default_tick_ms(),
            health_interval_ms: default_health_interval_ms(),
            health_stale_after_ms: default_health_stale_after_ms(),
            start_timeout_ms: default_start_timeout_ms(),
            stop_timeout_ms: default_stop_timeout_ms(),
            restart_limit: default_restart_limit(),
            restart_reset_after_ms: default_restart_reset_after_ms(),
            restart_backoff_ms: default_restart_backoff_ms(),
            legacy_scan_interval_ms: default_legacy_scan_interval_ms(),
            legacy_process_images: default_process_images(),
            legacy_markers: default_markers(),
            legacy_autostart_dirs: Vec::new(),
            legacy_task_store: None,
            collector: None,
            broker_view: None,
            live_execd: None,
            log: None,
        }
    }
}

impl Config {
    /// Parses `stockctl.toml`.
    ///
    /// # Errors
    ///
    /// The parse error, naming the offending key. Unknown keys are refused.
    pub fn parse(text: &str) -> Result<Config, String> {
        let config: Config = toml::from_str(text).map_err(|error| error.to_string())?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("tick_ms", self.tick_ms),
            ("health_interval_ms", self.health_interval_ms),
            ("health_stale_after_ms", self.health_stale_after_ms),
            ("start_timeout_ms", self.start_timeout_ms),
            ("stop_timeout_ms", self.stop_timeout_ms),
            ("legacy_scan_interval_ms", self.legacy_scan_interval_ms),
        ] {
            if value == 0 {
                return Err(format!("{name} must be greater than zero"));
            }
        }
        if self.health_stale_after_ms <= self.health_interval_ms {
            return Err(
                "health_stale_after_ms must exceed health_interval_ms; a child would be \
                 reported stale between two healthy answers"
                    .to_string(),
            );
        }
        if let Some(log) = &self.log {
            if log.dir.as_os_str().is_empty() {
                return Err("[log] dir must not be blank".to_string());
            }
            if log.stem.is_empty()
                || !log
                    .stem
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Err("[log] stem must be letters, digits, `_` or `-`".to_string());
            }
            if log.max_bytes < 1024 * 1024 {
                return Err("[log] max_bytes must be at least 1 MiB".to_string());
            }
            if log.keep == 0 {
                return Err("[log] keep must be at least 1".to_string());
            }
        }
        if let Some(dir) = &self.execd_state_dir {
            if !dir.is_absolute() {
                return Err("execd_state_dir must be an absolute path".to_string());
            }
            if self
                .live_execd
                .as_ref()
                .is_some_and(|live| live.state_dir == *dir)
            {
                return Err(
                    "execd_state_dir is [live_execd]'s state_dir: two execds never share one \
                     directory"
                        .to_string(),
                );
            }
        }
        if let Some(live) = &self.live_execd {
            if !live.state_dir.is_absolute() {
                return Err("[live_execd] state_dir must be an absolute path".to_string());
            }
            if !live.task.starts_with('\\') || live.task.trim() != live.task {
                return Err(
                    "[live_execd] task must be the scheduled task's full path (`\\Folder\\Name`)"
                        .to_string(),
                );
            }
            if live.pipe_namespace.trim().is_empty() {
                return Err("[live_execd] pipe_namespace must not be blank".to_string());
            }
            if !live.sid.starts_with("S-1-") {
                return Err("[live_execd] sid must be a numeric Windows SID".to_string());
            }
        }
        if self.legacy_markers.iter().any(|m| m.trim().is_empty()) {
            return Err("legacy_markers must not contain a blank fragment".to_string());
        }
        if self
            .legacy_process_images
            .iter()
            .any(|m| m.trim().is_empty())
        {
            return Err("legacy_process_images must not contain a blank prefix".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Item A: execd's own state directory is read as written, must be
    /// absolute, and is never the live execd's.
    #[test]
    fn execd_state_dir_is_absolute_and_never_the_live_execds() {
        let dir = std::env::temp_dir()
            .join("stock")
            .join("state")
            .join("paper-execd");
        let parsed = Config::parse(&format!("execd_state_dir = '{}'\n", dir.display()))
            .expect("an absolute directory");
        assert_eq!(parsed.execd_state_dir.as_deref(), Some(dir.as_path()));
        assert!(Config::parse("").expect("absent").execd_state_dir.is_none());
        let error = Config::parse("execd_state_dir = 'state/paper-execd'\n")
            .expect_err("a relative directory");
        assert!(error.contains("absolute"), "{error}");
        let error = Config::parse(&format!(
            "execd_state_dir = '{dir}'\n\n[live_execd]\nstate_dir = '{dir}'\ntask = '\\STOCK\\STOCK Live execd'\n\
             pipe_namespace = 'ns-live'\nsid = 'S-1-5-21-1-2-3-4444'\n",
            dir = dir.display()
        ))
        .expect_err("the live execd's directory");
        assert!(error.contains("never share"), "{error}");
    }
}
