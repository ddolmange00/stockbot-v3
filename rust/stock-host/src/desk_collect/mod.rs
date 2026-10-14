//! `stock-surface desk-collect`: the desk's network market axes collected in Rust (lead 46
//! 2026-10-13 #5, 정민님 22:5x "파이썬 섞여서 메모리 잡아먹는 거 안 나오게 러스트로"). It takes over
//! step 2 of the Python desk job (`scripts/ops/data_jobs/desk_sections.py`,
//! `stockbot/surface/desk_sections/build.py` `collect_desk_observations`), which imported the
//! whole Python stack (103–361 MB a run, measured) every two minutes, 442 runs on 10-13.
//!
//! # What one run does
//!
//! Every network axis of [`NETWORK_AXES`] whose TTL is due ([`clock::axis_due`], across one-shot
//! runs through the stored `observation.fetched_at_utc`) is fetched, in the Python job's order,
//! and published as its `observation` row of `desk_sections.sqlite` ([`store`]). A row whose
//! content did not change only moves its TTL clock. The payload is the axis' own collected
//! value, the same JSON value the Python axis (`stockbot/surface/desk_sections/live_axes.py`)
//! produced — the Rust desk projects it as before (`legacy_import::desk_projection`). An axis
//! that fails is fail-soft as in Python: its payload says why (`blank_reason`), the run goes on.
//!
//! # Status (2026-10-14, unbuilt)
//!
//! Ported — all seven network axes: `us_futures`, `fx_live` ([`yahoo`]), `us_realtime`
//! ([`us_realtime`]), `kr_index_live` ([`kr_index`]), `kr_night_live` ([`night`]),
//! `tokenized_markets` ([`tokenized`]), `external_position_consensus` ([`whale`]); and the store
//! writer ([`store`]), the TTL gate ([`clock`]) and the CLI ([`cli`]). Until every axis is green
//! against the Python output on Windows, the Python job keeps fetching them and **must not** be
//! switched to `--no-network`; this command is not scheduled. Handoff:
//! `docs/research/handoff-20261014/02.md`.
//!
//! Deliberate differences from the Python job (each an honest blank where Python hid or lost a
//! cause): a value that overflows to a non-finite number is named (`NON_FINITE` status or
//! `errors` entry) — Python's store refused the whole publish; the whale axis' registration error
//! (a damaged US watchlist) is in its `errors` — build.py dropped it; a KR daily index cache the
//! off-session repair cannot read is named in the repaired block (`daily_block_error`) — Python's
//! exception escaped `collect_desk_observations` and the whole run published nothing.
//!
//! # The split with the Python job
//!
//! The Python job keeps step 1 (the market-data axes) and the two observation rows only a Python
//! process can produce (`job_facts`, `kr_calendar`), run with `--no-network` so it never fetches
//! these axes. The two writers own disjoint rows of one store; each publish is one
//! `BEGIN IMMEDIATE` transaction. The stored `kr_calendar` row is also the holiday table of the
//! KR index axis' off-session repair (as the Python axis asked the XKRX calendar).
//!
//! # Sources
//!
//! Keyless public JSON ([`PublicJson`]: Yahoo chart, Binance, Bybit, Hyperliquid) and the KIS
//! quotation TRs through the account-less quote client ([`stock_stream::rest::KisRest`], the app
//! key's one shared token). Without quote credentials the KIS axes say so, as the Python ones
//! did when `build_quote_client` refused.

pub mod cli;
pub mod clock;
pub mod health;
pub mod kr_earnings;
pub mod kr_index;
pub mod kr_market_news;
pub mod market_data;
pub mod night;
pub mod producer;
pub mod public_figures;
pub mod pytext;
pub mod store;
#[cfg(test)]
pub(crate) mod testing;
pub mod tokenized;
pub mod us_market_brief;
pub mod us_realtime;
pub mod whale;
pub mod xmltree;
pub mod yahoo;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use stock_data::calendar::{TradingDayVerdict, UsRuleCalendar};
use stock_stream::public_http::{PublicHttp, PublicHttpError};
use stock_stream::tape::QuoteApi;

use self::clock::{AxisRule, Gate};
use self::store::{DeskStore, Observation, PublishReceipt};

/// Why a desk collection could not run or publish.
#[derive(Debug, thiserror::Error)]
pub enum DeskError {
    /// The desk section store refused or failed.
    #[error("desk store: {0}")]
    Store(String),
    /// The run was asked something it cannot do.
    #[error("desk collect: {0}")]
    Config(String),
}

/// Keyless public JSON (module doc, "Sources"); [`PublicHttp`] in production, recorded answers
/// in tests.
pub trait PublicJson {
    /// `GET url?params` within `timeout`: a 2xx answer's JSON body.
    fn get_json(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send;
    /// `POST url` with the JSON `body` within `timeout`: a 2xx answer's JSON body.
    fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send;
    /// `GET url?params` within `timeout`: a 2xx answer's text body (an RSS or Atom feed).
    fn get_text(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<String, PublicHttpError>> + Send;
    /// `GET url?params` with `headers` within `timeout`: a 2xx answer's JSON body — the one call
    /// that carries a producer key ([`PublicHttp::get_json_keyed`]).
    fn get_json_keyed(
        &self,
        url: &str,
        params: &[(&str, &str)],
        headers: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send;
    /// `GET url?params` within `timeout` with a producer key in the query: a 2xx answer's bytes
    /// (the DART `corpCode.xml` ZIP of `kr_earnings`).
    fn get_bytes_keyed(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, PublicHttpError>> + Send;
}

impl PublicJson for PublicHttp {
    fn get_json(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
        PublicHttp::get_json(self, url, params, timeout)
    }

    fn post_json(
        &self,
        url: &str,
        body: &Value,
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
        PublicHttp::post_json(self, url, body, timeout)
    }

    fn get_text(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<String, PublicHttpError>> + Send {
        PublicHttp::get_text(self, url, params, timeout)
    }

    fn get_json_keyed(
        &self,
        url: &str,
        params: &[(&str, &str)],
        headers: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
        PublicHttp::get_json_keyed(self, url, params, headers, timeout)
    }

    fn get_bytes_keyed(
        &self,
        url: &str,
        params: &[(&str, &str)],
        timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, PublicHttpError>> + Send {
        PublicHttp::get_bytes_keyed(self, url, params, timeout)
    }
}

/// The clock the axes stamp their values with (`utc_now()` in Python): the wall clock in
/// production, a fixed one in tests.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// What every axis reads (module doc).
pub struct DeskContext<H, A> {
    /// Keyless public JSON.
    pub http: H,
    /// The KIS quotation client; `None` without quote credentials ([`DeskContext::kis_missing`]).
    pub kis: Option<A>,
    /// Why there is no KIS client, when there is none.
    pub kis_missing: Option<String>,
    /// The Python job's state directory (`data/state`): the files some axes read beside the
    /// network (the KR index history cache, the ownership registry).
    pub state_dir: PathBuf,
    /// The observe directory (`data/observe`): the stored chart and analysis documents the night
    /// axis reads a GDR's regular-session close from (`night_market.resolve_regular_close`).
    pub observe_dir: PathBuf,
    /// The NYSE rule calendar the US gate reads; `None` = the weekday rule.
    pub us_calendar: Option<UsRuleCalendar>,
    /// The repository's `config` directory: the registries the market-data axes read
    /// (`linked_asset_registry.json`, `public_figure_sources.json`); empty = not given.
    pub config_dir: PathBuf,
    /// The producer API keys of the market-data axes ([`producer::PRODUCER_KEYS`] only).
    pub producer: producer::ProducerKeys,
    /// The Rust Shadow runner's deployments (`--runtime-state` + `--shadow-config` pairs): the
    /// state directory whose `runtime.sqlite` is read (read-only) for the held KR symbols, and
    /// that deployment's `shadow_config.v1` files; empty = not given.
    pub runtime_deployments: Vec<(PathBuf, Vec<PathBuf>)>,
    clock: Clock,
}

impl<H, A> DeskContext<H, A> {
    /// A context over `http` and `kis` (module doc).
    pub fn new(
        http: H,
        kis: Result<A, String>,
        (state_dir, observe_dir): (PathBuf, PathBuf),
        us_calendar: Option<UsRuleCalendar>,
        clock: Clock,
    ) -> DeskContext<H, A> {
        let (kis, kis_missing) = match kis {
            Ok(client) => (Some(client), None),
            Err(why) => (None, Some(why)),
        };
        DeskContext {
            http,
            kis,
            kis_missing,
            state_dir,
            observe_dir,
            us_calendar,
            config_dir: PathBuf::new(),
            producer: producer::ProducerKeys::absent("--producer-env-file not given"),
            runtime_deployments: Vec::new(),
            clock,
        }
    }

    /// Now, by the context's clock.
    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Now as the Python axes stamp it (`utc_now_iso()`).
    pub fn now_iso(&self) -> String {
        clock::iso_utc(self.now())
    }
}

/// The network axes, in the Python job's order (`build.py` `NETWORK_AXES`): name, base TTL and
/// the session that shortens it.
pub const NETWORK_AXES: [(&str, AxisRule); 7] = [
    (
        "us_futures",
        AxisRule {
            base_ttl_secs: yahoo::US_FUTURES_TTL_SECS,
            gate: Gate::KrOrUs,
        },
    ),
    (
        "us_realtime",
        AxisRule {
            base_ttl_secs: 60.0,
            gate: Gate::Us,
        },
    ),
    (
        "kr_index_live",
        AxisRule {
            base_ttl_secs: 60.0,
            gate: Gate::Kr,
        },
    ),
    (
        "kr_night_live",
        AxisRule {
            base_ttl_secs: 90.0,
            gate: Gate::KrClosed,
        },
    ),
    (
        "fx_live",
        AxisRule {
            base_ttl_secs: yahoo::FX_TTL_SECS,
            gate: Gate::UtcWeekday,
        },
    ),
    (
        "tokenized_markets",
        AxisRule {
            base_ttl_secs: 300.0,
            gate: Gate::Always,
        },
    ),
    (
        "external_position_consensus",
        AxisRule {
            base_ttl_secs: 900.0,
            gate: Gate::Always,
        },
    ),
];

/// What one run collected (`build.py` `DeskCollect`).
#[derive(Clone, Debug, PartialEq)]
pub struct DeskCollect {
    /// The observations fetched this run, in the job's order.
    pub observations: Vec<(String, Observation)>,
    /// The run's cutoff (ISO-8601 UTC): every observation's `fetched_at_utc` and the heartbeat.
    pub generated_at_utc: String,
}

/// Fetches the due axes and assembles this run's observations (no file is written here;
/// `build.py` `collect_desk_observations` without the two rows the Python job keeps).
///
/// # Errors
///
/// The store cannot be read.
pub async fn collect_observations<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    store: &DeskStore,
) -> Result<DeskCollect, DeskError> {
    let now = ctx.now();
    let cutoff = clock::iso_utc(now);
    let prior = store.read_observations()?;
    // Which axes are due, judged once at the run's instant.
    let due: BTreeSet<&str> = NETWORK_AXES
        .iter()
        .filter(|(name, rule)| {
            clock::axis_due(
                *rule,
                prior.get(*name).map(|(_, at)| at.as_str()),
                now,
                ctx.us_calendar.as_ref(),
            )
        })
        .map(|(name, _)| *name)
        .collect();
    let mut observed: Vec<(String, Observation)> = Vec::new();
    let mut push = |name: &str, payload: Value| {
        observed.push((
            name.to_owned(),
            Observation {
                payload,
                fetched_at_utc: cutoff.clone(),
            },
        ));
    };
    // build.py's order: us_futures, us_realtime, kr_index_live, kr_night_live, fx_live,
    // tokenized_markets, external_position_consensus. The night axis reads the US futures' change
    // marks: this run's value when it was fetched, else the stored one.
    let futures = if due.contains("us_futures") {
        let futures = yahoo::us_futures_live(ctx).await;
        push("us_futures", futures.clone());
        Some(futures)
    } else {
        prior.get("us_futures").map(|(payload, _)| payload.clone())
    };
    if due.contains("us_realtime") {
        push("us_realtime", us_realtime::us_realtime_live(ctx).await);
    }
    if due.contains("kr_index_live") {
        // The off-session repair's holiday table: the Python job's stored `kr_calendar` row (the
        // XKRX table its own window test reads); without one, the weekday rule.
        let holidays = prior
            .get("kr_calendar")
            .and_then(|(row, _)| kr_index::KrHolidayTable::from_observation(row));
        let calendar = holidays
            .as_ref()
            .map(|table| table as &(dyn TradingDayVerdict + Sync));
        push(
            "kr_index_live",
            kr_index::kr_index_live_with_calendar(
                ctx,
                prior.get("kr_index_live").map(|(payload, _)| payload),
                calendar,
            )
            .await,
        );
    }
    if due.contains("kr_night_live") {
        let (pcts, observed_at) = night::us_futures_change_marks(futures.as_ref());
        push(
            "kr_night_live",
            night::kr_night_live(ctx, &pcts, observed_at.as_deref()).await,
        );
    }
    if due.contains("fx_live") {
        push("fx_live", yahoo::fx_live(ctx).await);
    }
    if due.contains("tokenized_markets") {
        push(
            "tokenized_markets",
            tokenized::tokenized_markets_live(ctx).await,
        );
    }
    if due.contains("external_position_consensus") {
        // The registered stocks: the frozen `watchlist` section's KR rows + the US watchlist.
        let watch = store
            .read_section("watchlist")?
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let kr_rows: Vec<Value> = watch
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (registration, registration_error) =
            whale::ownership_registration_rows(&kr_rows, &ctx.state_dir, watch.get("error"));
        let mut payload = whale::stock_whale_live(ctx, &registration).await;
        // build.py dropped the registration error; a damaged US watchlist would shrink the
        // registered set silently. Here the axis names it in its own errors (an OBSERVED value
        // becomes PARTIAL, the axis' rule for an error).
        if let Some(error) = registration_error
            && let Some(errors) = payload.get_mut("errors").and_then(Value::as_array_mut)
        {
            errors.push(json!(format!("registration:{error}")));
            if payload.get("status").and_then(Value::as_str) == Some("OBSERVED") {
                payload["status"] = json!("PARTIAL");
            }
        }
        push("external_position_consensus", payload);
    }
    Ok(DeskCollect {
        observations: observed,
        generated_at_utc: cutoff,
    })
}

/// Collects and publishes one run (`build.py` `run_desk_collect`): the publish receipt and the
/// axes fetched.
///
/// # Errors
///
/// The store cannot be read or written.
pub async fn run_desk_collect<H: PublicJson, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    store: &DeskStore,
) -> Result<(PublishReceipt, Vec<String>), DeskError> {
    let run = collect_observations(ctx, store).await?;
    let fetched = run
        .observations
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let receipt = store.publish(&run.generated_at_utc, &run.observations)?;
    Ok((receipt, fetched))
}

#[cfg(test)]
mod tests {
    use super::testing::{FakeHttp, ScriptedKis, context_in};
    use super::*;

    /// Friday 2026-10-09 10:00:07 KST: a weekday KRX holiday (한글날) inside 09:00–15:40.
    const HOLIDAY: &str = "2026-10-09T01:00:07.250000+00:00";

    /// One collection at [`HOLIDAY`] whose KIS client answers the KOSPI composite's pre-open
    /// reset (the KOSDAQ and sector calls fail: blanks, no reset): the axes fetched and the
    /// `kr_index_live` value's `index` block.
    async fn collect_index(
        dirs: (PathBuf, PathBuf),
        store: &DeskStore,
        reset: &Value,
    ) -> (Vec<String>, Value) {
        let kis = ScriptedKis {
            answers: [("FHMIF10000000|F|101W09".to_owned(), reset.clone())]
                .into_iter()
                .collect(),
            ..ScriptedKis::default()
        };
        let mut ctx = context_in(FakeHttp::default(), Ok(kis), dirs, HOLIDAY);
        let run = collect_observations(&mut ctx, store)
            .await
            .expect("collected");
        let fetched = run
            .observations
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        let index = run
            .observations
            .iter()
            .find(|(name, _)| name == "kr_index_live")
            .map_or(Value::Null, |(_, observation)| {
                observation.payload["index"].clone()
            });
        (fetched, index)
    }

    /// The KR index axis is collected in build.py's place and its off-session repair reads the
    /// stored `kr_calendar` row (module doc, "The split with the Python job"): on a weekday KRX
    /// holiday the pre-open reset is kept without the row (the weekday rule: inside the window)
    /// and repaired with it (outside: the reset blank, no daily cache here). Every other axis is
    /// held by a stored row fetched at this instant.
    #[tokio::test]
    async fn the_kr_index_axis_reads_the_stored_kr_calendar_row() {
        let root = std::env::temp_dir().join(format!(
            "stock-host-desk-collect-krcal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let dirs = (root.join("state"), root.join("observe"));
        let store = DeskStore::in_observe_dir(&dirs.1);
        let observation = |payload: Value| Observation {
            payload,
            fetched_at_utc: HOLIDAY.to_owned(),
        };
        let held: Vec<(String, Observation)> = NETWORK_AXES
            .iter()
            .filter(|(name, _)| *name != "kr_index_live")
            .map(|(name, _)| ((*name).to_owned(), observation(json!({}))))
            .collect();
        store.publish(HOLIDAY, &held).expect("the other axes held");
        let reset = json!({"rt_cd": "0", "output1": {}, "output2": {
            "bstp_cls_code": "0001", "hts_kor_isnm": "종합", "bstp_nmix_prpr": "6747.95",
            "prdy_vrss_sign": "3", "bstp_nmix_prdy_vrss": "0.00", "bstp_nmix_prdy_ctrt": "0.00"}});

        let (fetched, index) = collect_index(dirs.clone(), &store, &reset).await;
        assert_eq!(fetched, ["kr_index_live"]);
        assert_eq!(index["source"], "kis");
        assert_eq!(index["rows"][0]["change"], json!(0.0));

        let row = json!({"schema": "xkrx_holidays.v1", "status": "OBSERVED",
            "first_session": "2026-01-02", "last_session": "2026-12-30",
            "closed_weekdays": ["2026-10-09"], "open_weekend_days": [], "ad_hoc_closures": [],
            "blank_reason": null});
        store
            .publish(HOLIDAY, &[("kr_calendar".to_owned(), observation(row))])
            .expect("the Python job's row");
        let (_, index) = collect_index(dirs, &store, &reset).await;
        assert_eq!(index["source"], "kis_daily_close");
        assert_eq!(
            index["blank_reason"],
            "장마감 후 0 초기화 감지 · 동일 완료 일봉 미확보"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
