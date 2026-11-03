//! `stock-surface serve` — the HTTP/WS read-model server (`plan/UI.md` §13
//! stages 0–1, §14 rules, §15 briefing read models).
//!
//! ```text
//! stock-surface serve --repo-root <path> [--bind 127.0.0.1:9120] [--assets <dir>] [--poll-ms 1000]
//! ```
//!
//! A standalone mode of the `stock-surface` executable. The supervised service
//! (`stock-surface <state-directory> --deployment …`, `local.rs::surface`) is
//! unchanged: this mode is selected only when the first argument is `serve`
//! **and** `--repo-root` is given ([`is_serve_invocation`]) — a state directory
//! that happens to be named `serve` still reaches the supervised path. It runs
//! no lifecycle FSM, opens no database and publishes no health document on
//! stdout beyond one ready line.
//!
//! * **Loopback only.** The bind address must be `127.0.0.1:<port>`; anything
//!   else refuses the start. Requests must also name a loopback `Host`.
//! * **Read only.** The data comes from [`crate::legacy_import`] (files the
//!   Python dashboard already reads, plus two read-only process queries for
//!   the runner PID); no route writes (see `server` for the 404/405 split)
//!   except `POST /api/v1/commands` (plan/UI.md §22, [`command`]): with
//!   `--stockctl-config`, an operator brake or one of the two manual releases
//!   (kill release, new-risk resume) handed to the audited `stock-human`
//!   path — no order, no mode change, same-origin + token + the operator's
//!   own process — and `POST /api/v1/analysis/request` (plan/UI.md §19.1,
//!   [`analysis_request`]): one request row in the analysis request queue
//!   (`data/state/analysis_requests.sqlite`), under the same browser and user
//!   checks; the data job answers it, nothing here analyses — and
//!   `POST /api/v1/instrument/outlook/summary` (plan/UI.md §19.2,
//!   [`outlook`]): one explanation request row in
//!   `data/state/outlook_summaries.sqlite`, the same checks.
//!   No provider, broker or network call exists here.
//! * **Materialised.** A dedicated thread polls the files (default 1 s; every
//!   5 s while no request and no WebSocket client came for 30 s — the first
//!   one wakes it), re-imports only changed ones, rebuilds the read models and
//!   publishes a new snapshot only when content changed; requests serve those
//!   bytes. A snapshot of a rarely changing model is compressed once (br and
//!   gzip) when published; one of a model republished every few seconds (the
//!   runner's live facts) is compressed on its first request only. The one exception is a session-report body
//!   (6–10 MB files): the importer builds the latest of each kind when the
//!   index changes, any other is read when requested, off the async threads,
//!   and the last eight bodies are kept.

pub mod account_toss;
pub mod alert_mute;
pub mod analysis;
pub mod analysis_request;
pub mod atlas;
pub mod blank;
pub mod blocking;
pub mod brief_filings;
pub mod briefing;
pub mod calendar_lists;
pub mod change_gate;
pub mod command;
pub mod command_handoff;
pub mod company_report;
pub mod desk_pattern;
pub mod discover;
pub mod envelope;
pub mod filecache;
pub mod honey;
pub mod hub;
pub mod interest;
pub mod interest_list;
pub mod live;
pub mod macro_panel;
pub mod market_context;
pub mod market_direction;
pub mod market_session;
pub mod materializer;
pub mod models;
pub mod options_chain;
pub mod outlook;
pub mod prepared;
pub mod read_cache;
pub mod refdata;
pub mod runtime;
pub mod safety;
pub mod scenario;
pub mod semantic;
pub mod server;
pub mod session_briefs;
pub mod setup_screen;
pub mod stack_health;
pub mod symbol_plan;
pub mod system_ext;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::oneshot;

use self::hub::Hub;
use self::materializer::{Materializer, ProcessFacts, now_us};
use self::runtime::RuntimeConfig;
use self::server::AppState;

/// Default bind address (§14).
pub const DEFAULT_BIND: &str = "127.0.0.1:9120";
/// Default importer poll interval.
pub const DEFAULT_POLL_MS: u64 = 1000;

const USAGE: &str = "usage: stock-surface serve --repo-root <path> [--bind 127.0.0.1:9120] [--assets <dir>] [--poll-ms 1000] [--runtime-state <dir>]... [--shadow-config <path>]... [--stockctl-config <stockctl.toml>] [--allow-host <dns-name>]... [--tailnet-operator <login> [--tailscaled-exe <path>]]";

/// Why `serve` refused to start or stopped.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// Bad arguments.
    #[error("{0}")]
    Usage(String),
    /// The bind address is not loopback, or the socket could not be bound.
    #[error("bind refused: {0}")]
    Bind(String),
    /// I/O while starting or stopping.
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

/// Validated `serve` options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServeConfig {
    /// `127.0.0.1:<port>` (port 0 = OS-assigned).
    pub bind: SocketAddr,
    /// Repository root whose `data/`, `.run/` the importer reads.
    pub repo_root: PathBuf,
    /// Static asset directory (default `<repo-root>/ui/desk/dist`).
    pub assets: PathBuf,
    /// Importer poll interval.
    pub poll: Duration,
    /// Rust deployments the runner adapter reads (`--runtime-state`,
    /// `--shadow-config`, each repeatable — plan/UI.md §16).
    pub runtime: RuntimeConfig,
}

/// `127.0.0.1:<port>` only — `0.0.0.0`, `::1`, other loopback addresses and
/// host names are refused (§14: "바인딩 127.0.0.1 만").
pub fn parse_bind(text: &str) -> Result<SocketAddr, ServeError> {
    let address: SocketAddr = text
        .parse()
        .map_err(|_| ServeError::Usage(format!("--bind {text}: expected 127.0.0.1:<port>")))?;
    match address {
        SocketAddr::V4(v4) if *v4.ip() == Ipv4Addr::LOCALHOST => Ok(address),
        _ => Err(ServeError::Bind(format!(
            "{text} is not 127.0.0.1 — the read model binds loopback only"
        ))),
    }
}

impl ServeConfig {
    /// Parses the arguments after `serve`.
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<ServeConfig, ServeError> {
        let mut args = args.into_iter();
        let (mut bind, mut repo_root, mut assets, mut poll) = (None, None, None, None);
        let mut runtime = RuntimeConfig::default();
        let mut allowed_hosts: Vec<String> = Vec::new();
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .ok_or_else(|| ServeError::Usage(format!("{flag} requires a value; {USAGE}")))?;
            if flag == "--allow-host" {
                allowed_hosts.push(value);
                continue;
            }
            let list = match flag.as_str() {
                "--runtime-state" => Some(&mut runtime.state_dirs),
                "--shadow-config" => Some(&mut runtime.shadow_configs),
                _ => None,
            };
            if let Some(list) = list {
                let path = PathBuf::from(&value);
                if list.contains(&path) {
                    return Err(ServeError::Usage(format!("duplicate {flag} {value}")));
                }
                list.push(path);
                continue;
            }
            let slot = match flag.as_str() {
                "--bind" => &mut bind,
                "--repo-root" => &mut repo_root,
                "--assets" => &mut assets,
                "--poll-ms" => &mut poll,
                _ => return Err(ServeError::Usage(format!("unknown option {flag}; {USAGE}"))),
            };
            if slot.replace(value).is_some() {
                return Err(ServeError::Usage(format!("duplicate option {flag}")));
            }
        }
        let repo_root = PathBuf::from(
            repo_root
                .ok_or_else(|| ServeError::Usage(format!("--repo-root is required; {USAGE}")))?,
        );
        if !repo_root.is_dir() {
            return Err(ServeError::Usage(format!(
                "--repo-root {} is not a directory",
                repo_root.display()
            )));
        }
        let poll_ms = match poll {
            None => DEFAULT_POLL_MS,
            Some(text) => text
                .parse::<u64>()
                .ok()
                .filter(|ms| (100..=60_000).contains(ms))
                .ok_or_else(|| ServeError::Usage(format!("--poll-ms {text}: 100..=60000")))?,
        };
        if !allowed_hosts.is_empty() {
            server::allow_hosts(allowed_hosts).map_err(ServeError::Usage)?;
        }
        Ok(ServeConfig {
            bind: parse_bind(bind.as_deref().unwrap_or(DEFAULT_BIND))?,
            assets: assets.map_or_else(
                || repo_root.join("ui").join("desk").join("dist"),
                PathBuf::from,
            ),
            repo_root,
            poll: Duration::from_millis(poll_ms),
            runtime,
        })
    }
}

/// The desk's `OPEN_CENSUS` `held` (DESK-1101-RUN P3-3): what its long-lived holders keep — the
/// D1 month indexes, the store (published models, kept answers and bodies, the instrument reads'
/// intraday / flow / CVD caches), the stage-1 snapshots (the cache's, and every one alive), the
/// deep-analysis buckets, the observed-tags block's copy of the runner's lake inputs, the alert
/// feed's kept reads and the F4 readers' decoded lists. Laid against `memory.heap` (the
/// live allocations): what the holders do not explain is listed by none of them.
fn desk_held() -> serde_json::Value {
    let (alive, alive_bytes) = stock_analysis::read::live_snapshots();
    let (deep_buckets, deep_docs, deep_bytes) = stock_analysis::deep::DeepCache::global().census();
    serde_json::json!({
        "d1_index": analysis::chart::held_census(),
        "store": materializer::census::held(),
        "stage1": {
            "cache": stock_analysis::read::UniverseCache::global().census(),
            "alive": alive,
            "alive_bytes": alive_bytes,
        },
        "deep": { "buckets": deep_buckets, "docs": deep_docs, "bytes": deep_bytes },
        "observed_tags": analysis::observed_tags::held_census(),
        "alert_feed": runtime::alert_feed::held_census(),
        "f4": stock_analysis::screen_sources::held_census(),
    })
}

/// Whether a command line (the arguments after the program name) selects
/// `stock-surface serve`: first argument `serve` and a `--repo-root` flag.
/// Anything else is the supervised service.
pub fn is_serve_invocation(args: &[String]) -> bool {
    args.first().is_some_and(|first| first == "serve")
        && args.iter().skip(1).any(|arg| arg == "--repo-root")
}

/// A running server.
pub struct Running {
    /// The bound address.
    pub addr: SocketAddr,
    hub: Arc<Hub>,
    shutdown: Option<oneshot::Sender<()>>,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
    stop: Arc<AtomicBool>,
    importer: Option<JoinHandle<()>>,
    /// Woken on stop, so the importer does not finish its wait first.
    store: Arc<materializer::Store>,
}

/// Binds, imports once, then serves. The first import finishes before the
/// first request is answered, so no request ever sees an unpublished model.
/// `/assets/*` compression starts in the background; a request that arrives
/// first compresses its file itself.
pub async fn start(config: ServeConfig) -> Result<Running, ServeError> {
    start_with_commands(config, command::Gate::disabled()).await
}

/// [`start`] with the operator-command gate of plan/UI.md §22 (`serve_main`
/// builds it from `--stockctl-config`; tests hand in a harnessed door).
pub async fn start_with_commands(
    config: ServeConfig,
    commands: command::Gate,
) -> Result<Running, ServeError> {
    start_with_logs(config, commands, system_ext::StackLogs::NotConfigured).await
}

/// [`start_with_commands`] with the stack's log locations the logs page tails
/// (`serve_main` reads them from `--stockctl-config`, [`system_ext::StackLogs`]).
pub async fn start_with_logs(
    config: ServeConfig,
    commands: command::Gate,
    logs: system_ext::StackLogs,
) -> Result<Running, ServeError> {
    let bind = parse_bind(&config.bind.to_string())?;
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|error| ServeError::Bind(format!("{bind}: {error}")))?;
    let addr = listener.local_addr()?;
    let hub = Arc::new(Hub::default());
    let facts = ProcessFacts {
        bind: addr.to_string(),
        started_at_us: now_us(),
        poll: config.poll,
        assets: config.assets.clone(),
        runtime: config.runtime.clone(),
    };
    let mut materializer = Materializer::new(&config.repo_root, Arc::clone(&hub), facts);
    materializer.set_stack_logs(logs);
    // What was last published of each model whose contract this executable has unchanged, served
    // (marked 저장본) until the first tick publishes each model again (`materializer::saved`) —
    // before the socket answers.
    let (restored, unread) = materializer.restore_saved();
    eprintln!("stock-surface: saved models restored {restored}");
    if let Some(why) = unread {
        eprintln!("stock-surface: saved models not restored — {why}");
    }
    // plan/UI.md §19: the daily-bar month index warms on its own threads —
    // the first import, the socket and every other route do not wait for it.
    materializer.store().instrument().spawn_warm();
    // The collector's copy of the interest list (`interest_list::publish_copy`), off the start path.
    if let Some(dir) = materializer
        .store()
        .instrument()
        .live_state()
        .map(std::path::Path::to_path_buf)
    {
        let root = config.repo_root.clone();
        std::thread::spawn(move || {
            if let Err(why) =
                interest_list::publish_copy(&root, &dir, now_us().saturating_mul(1_000))
            {
                eprintln!("interest list: collector copy not written at start — {why}");
            }
        });
    }
    let store = materializer.store();
    // What the store keeps, in the desk's once-a-minute `OPEN_CENSUS` (DESK-1101-RUN P3-3).
    materializer::census::share(&store);
    let stop = Arc::new(AtomicBool::new(false));
    let assets = Arc::new(server::Assets::new(config.assets));
    let warming = Arc::clone(&assets);
    std::thread::Builder::new()
        .name("surface-assets".to_string())
        .spawn(move || {
            warming.warm();
        })?;
    let analysis_requests = Arc::new(analysis_request::Requests::new(&config.repo_root));
    let company_reports = Arc::new(company_report::Reports::new(&config.repo_root));
    // The desk's live view (plan/UI.md §19): the collector's state directory
    // is the first `--runtime-state` — the one `stockctl` starts it in.
    let live = live::LiveHub::new(config.runtime.state_dirs.first().cloned(), Arc::clone(&hub));
    live.spawn(Arc::clone(&stop))?;
    let state = AppState {
        store: Arc::clone(&store),
        analysis_requests,
        company_reports,
        live,
        hub: Arc::clone(&hub),
        assets,
        commands: {
            // The server end every POST connection names (§22 peer check).
            commands.bind(addr);
            Arc::new(commands)
        },
    };
    // The 자동매매 page's runner reads, computed into the kept answers once the first tick has
    // stated the names (`server::spawn_runtime_warm`) — never blocking the start or a route.
    server::spawn_runtime_warm(state.clone());
    let app = server::router(state);
    let (shutdown, signal) = oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        // Peer addresses reach the handlers (`ConnectInfo`) so the command
        // route can ask the OS who owns the client end (plan/UI.md §22).
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(async move {
            let _ = signal.await;
        })
        .await
    });
    // The readers the instrument page's first overview, plan and report data share, and each
    // market's page books, warmed on their own thread — beside the first tick (2026-10-29: started
    // after it, the books were ready 517 s + 226 s after a restart), the socket and every route do
    // not wait for them.
    analysis::spawn_warm_shared(Arc::clone(&store));
    // The first tick, while the socket answers (2026-10-28: serving began only after it, so a
    // first tick that never landed left 9120 bound and silent): until it lands every `/api`
    // route but health answers 503 `IMPORTER_FIRST_TICK` at once (`server::first_tick_gate`) and
    // health says the first tick is running — but the instrument page's request-time reads, once
    // the tick has stated the names and the semantic overlay they join (`Store::pages_ready`), and
    // a route of published models once the tick has published them (it publishes each as built).
    let primed = tokio::task::spawn_blocking(move || {
        materializer.prime();
        materializer
    })
    .await;
    let materializer = match primed {
        Ok(materializer) => materializer,
        Err(error) => {
            server.abort();
            return Err(ServeError::Io(std::io::Error::other(error.to_string())));
        }
    };
    let importer = match materializer.spawn(Arc::clone(&stop)) {
        Ok(importer) => importer,
        Err(error) => {
            server.abort();
            return Err(error.into());
        }
    };
    Ok(Running {
        addr,
        hub,
        shutdown: Some(shutdown),
        server,
        stop,
        importer: Some(importer),
        store,
    })
}

impl Running {
    /// The WebSocket fan-out (diagnostics and tests).
    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    /// Closes every WebSocket, drains HTTP, stops the importer thread.
    pub async fn stop(mut self) -> Result<(), ServeError> {
        self.hub.close();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        let served = (&mut self.server)
            .await
            .map_err(|error| ServeError::Io(std::io::Error::other(error.to_string())))?;
        self.stop.store(true, Ordering::Relaxed);
        self.store.wake();
        if let Some(importer) = self.importer.take() {
            tokio::task::spawn_blocking(move || importer.join())
                .await
                .map_err(|error| ServeError::Io(std::io::Error::other(error.to_string())))?
                .map_err(|_| ServeError::Io(std::io::Error::other("importer thread panicked")))?;
        }
        served.map_err(ServeError::from)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.store.wake();
        self.hub.close();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

/// Entry point of `stock-surface serve <args…>` (the arguments after `serve`).
pub fn serve_main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let parsed = command::take_stockctl_flag(args)
        .and_then(|(stockctl, rest)| {
            command::take_tailnet_flags(rest).map(|(tailnet, rest)| (stockctl, tailnet, rest))
        })
        .map_err(|error| ServeError::Usage(format!("{error}; {USAGE}")))
        .and_then(|(stockctl, tailnet, rest)| {
            let config = ServeConfig::from_args(rest)?;
            // The stack's log locations for the logs page (read-only, stated when unread).
            let logs = stockctl.as_deref().map_or(
                system_ext::StackLogs::NotConfigured,
                system_ext::StackLogs::from_stockctl,
            );
            let commands = match stockctl {
                None if tailnet.is_some() => {
                    return Err(ServeError::Usage(format!(
                        "--tailnet-operator needs --stockctl-config (the command path it opens to the tailnet); {USAGE}"
                    )));
                }
                None => command::Gate::disabled(),
                Some(path) => {
                    // The command path names one state directory: the one whose
                    // runtime the stockctl.toml starts.
                    let [state_dir] = config.runtime.state_dirs.as_slice() else {
                        return Err(ServeError::Usage(format!(
                            "--stockctl-config needs exactly one --runtime-state; {USAGE}"
                        )));
                    };
                    let command_config = command::CommandConfig::from_stockctl(state_dir, &path)
                        .map_err(ServeError::Usage)?;
                    let door = Arc::new(command::StockHumanDoor::new(command_config.clone()));
                    command::Gate::new(command_config, door, Arc::new(command::OsPeer))
                        .with_tailnet(tailnet)
                }
            };
            Ok((config, commands, logs))
        });
    let result = parsed.and_then(|(config, commands, logs)| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        runtime.block_on(async move {
            let repo_root = config.repo_root.display().to_string();
            let runtime_state: Vec<String> = config
                .runtime
                .state_dirs
                .iter()
                .map(|dir| dir.display().to_string())
                .collect();
            let running = start_with_logs(config, commands, logs).await?;
            // The router set the log directory: the desk's lake / SQLite opens and the kernel
            // pool, once a minute, into the same serve log (DESK-1101-RUN P3-6).
            crate::open_census::start_with("stock-surface", blocking::write_log, desk_held);
            println!(
                "{}",
                serde_json::json!({
                    "service": "stock-surface",
                    "mode": "serve",
                    "endpoint": format!("http://{}", running.addr),
                    "pid": std::process::id(),
                    "repo_root": repo_root,
                    "source_kind": envelope::SOURCE_KIND,
                    "runtime_state": runtime_state,
                })
            );
            tokio::signal::ctrl_c().await?;
            running.stop().await
        })
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("stock-surface serve refused: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_is_loopback_v4_only() {
        assert!(parse_bind("127.0.0.1:9120").is_ok());
        assert!(parse_bind("127.0.0.1:0").is_ok());
        for refused in [
            "0.0.0.0:9120",
            "[::1]:9120",
            "127.0.0.2:9120",
            "192.168.0.2:9120",
        ] {
            assert!(
                matches!(parse_bind(refused), Err(ServeError::Bind(_))),
                "{refused}"
            );
        }
        assert!(matches!(
            parse_bind("localhost:9120"),
            Err(ServeError::Usage(_))
        ));
    }

    /// S3: `serve` alone is still the supervised service (a state directory
    /// may be named `serve`); `serve` + `--repo-root` is the HTTP mode.
    #[test]
    fn serve_mode_needs_the_repo_root_flag() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        assert!(is_serve_invocation(&args(&["serve", "--repo-root", "x"])));
        assert!(is_serve_invocation(&args(&[
            "serve",
            "--bind",
            "127.0.0.1:1",
            "--repo-root",
            "x"
        ])));
        assert!(!is_serve_invocation(&args(&["serve"])));
        assert!(!is_serve_invocation(&args(&[
            "serve",
            "--deployment",
            "m.json"
        ])));
        assert!(!is_serve_invocation(&args(&["state", "--repo-root", "x"])));
        assert!(!is_serve_invocation(&args(&[])));
    }
}
