//! Golden: the runner's `STRUCTURE.SETUPS` (`composition::derive`, STR-31 WP-C)
//! is the lake's setups scan of the same bars (`stock_analysis::scan_setups`,
//! contract §1 "Parity with the lake", v1.3.1 continuity gate; lead 46 C1-1
//! 2026-10-13: a lane is judged on the bars after its last cut from the
//! judge's 60, one function `scan_setups::judge_window`).
//!
//! One fixture per market — KR (price scale 0) and US (scale 4): a hundred
//! seeded random walks of 300 sessions (regimes of trend and volatility)
//! beside seven crafted lanes:
//!
//! | lane | bars | lake | runner |
//! |---|---|---|---|
//! | `MOM` the 52-week fixture (`gen_breakout_parity.py`) | 260 | judged, names a pair | judged, the same pairs |
//! | `LONG` a walk halted 17 sessions after its 10th bar | 330 | judged on its last 310 | judged on its last 310 (store keeps 400) |
//! | `HALT` a walk halted 17 sessions after its 150th bar | 300 | judged on the 150 bars after the halt | the same |
//! | `CLIFF` a walk whose last five sessions double | 300 | KR: a cut (outside the price limit) five bars back, `price_break_unadjusted` · US: a flag, judged | KR: `PRICE_BREAK_UNADJUSTED:5/60` · US: judged |
//! | `SHORT` a walk | 259 | judged (over the judge's 60) | judged |
//! | `CUT_IN` a walk doubling 285 sessions before its end, a ledger 3:1 split that day | 330 | judged on the 285 bars after the view cut | the same |
//! | `CUT_OUT` the same 325 sessions before its end | 340 | judged on its last 310 | judged on its last 310 |
//!
//! One ledger reaches `CUT_IN` and `CUT_OUT` on both sides — the lake's
//! `MarketBasis` and the runner's `PriceBasisBook` built from the same rows,
//! every bar a raw print — and its 3:1 factor leaves the 2:1 move standing at
//! the action: a cut of the view in either market. Every other lane is read
//! as stored, no row reaching it. For every lane the lake
//! judges at its latest session, the runner's fact is judged and names exactly
//! the scan rows' candidate-shaped pairs (`SetupFired::candidate_shaped`) with
//! `fixed_from_stat` of the row's lines — the same `f64`, the same transform —
//! `fired` as the row's and the session's completion as `detected_at_ns`; the
//! lake's published `scan_setup__<id>__entry` / `__invalidation`
//! (`setup_facts::facts_rows`, 4 decimals) are those lines within 0.505 of
//! their last digit (the publisher's half plus the runner's 6-decimal
//! rounding).
//!
//! The kernels' daily volume (owner decision 2026-10-12): a KR fixture whose
//! last session is [`REGULAR_LAST`], its lanes under plain tickers, beside
//! `regular_session_values` rows committed to a canonical lake for every
//! session from 2026-09-14 — the lake's scan reads them
//! (`stock_analysis::bars::apply_regular_volume`), the runner's derivation
//! reads them (`Derivation::with_regular_session_values`), and the two judge
//! alike: `RND007` one day short of a row is held unjudged on both sides, a
//! lane no row can name (`CUT_OUT`, not a ticker) too, and `SPLIT-LATE` — a
//! 3:1 ledger split five sessions before its end — divides the regular
//! volume of the sessions before its ex-date on both sides.

#[path = "support/kr_regular.rs"]
mod kr_regular;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::json;
use stock_analysis::bars::{BarsLoad, RawBar};
use stock_analysis::edge::MarketBasis;
use stock_analysis::price_basis::{self, BasisLineage, Ledger};
use stock_analysis::scan_setups::{self, ScanParams, ScanRun};
use stock_analysis::setup_facts::{self, PRICE_SCALE};
use stock_data::adjust::{Knowable, Ratio, RawAction};
use stock_data::bar::to_f64;
use stock_data::calendar::MarketCalendar;
use stock_data::resample::session_interval;
use stock_data::screen::setups::{Bucket, fact_id};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::canonical::CorporateActionKind;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::derive::{self as derived, Derivation, fixed_from_stat, setup_key};
use stock_host::composition::derive_basis::PriceBasisBook;
use stock_host::composition::{
    Admitted, BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput,
    RuntimeComposition, TruthView, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::candidate_tags::SetupFired;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
const HOUR: i64 = 3_600 * NS;
const DAY: i64 = 24 * HOUR;
const KRX: &str = "KRX_DAILY";
const NYSE: &str = "US_DAILY";
/// The latest session of both fixtures (a Tuesday, open in KR and US).
const LAST: &str = "2025-10-14";
/// The KR fixture calendar: every weekday of this range.
const KR_FIRST: &str = "2024-01-02";
const KR_LAST: &str = "2026-12-31";
/// The latest session of the regular-volume fixture (a Friday), four weeks
/// after the KRX after-market's first session.
const REGULAR_LAST: &str = "2026-10-09";
/// Sessions a halt leaves out: over 20 calendar days.
const HALT: usize = 17;

/// `[open, high, low, close, volume]`, prices in raw ticks of the lane's scale.
type Row = [i64; 5];

fn date(text: &str) -> NaiveDate {
    text.parse().expect("a date")
}

// ── the bars ────────────────────────────────────────────────────────────────

/// A 64-bit LCG (Knuth's MMIX constants): the same lanes on every run.
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[((self.unit() * from.len() as f64) as usize).min(from.len() - 1)]
    }
}

/// A random walk of `n` sessions from `start` (currency units) on `scale`
/// decimals: a regime of drift and volatility every 40 sessions, moves under
/// 4 % a day (inside every KR limit, every US break band).
fn walk(seed: u64, n: usize, start: f64, scale: u8) -> Vec<Row> {
    let mut rng = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03);
    let unit = 10f64.powi(i32::from(scale));
    let ticks = |price: f64| ((price * unit).round() as i64).max(1);
    let (mut close, mut drift, mut vol) = (start, 0.0, 0.015);
    let mut rows = Vec::with_capacity(n);
    for i in 0..n {
        if i % 40 == 0 {
            drift = rng.pick(&[-0.004, -0.001, 0.0, 0.002, 0.004, 0.006]);
            vol = rng.pick(&[0.006, 0.012, 0.02, 0.03]);
        }
        let open = close * (1.0 + (rng.unit() - 0.5) * vol * 0.5);
        let next = (close * (1.0 + drift + (rng.unit() - 0.5) * 2.0 * vol)).max(start * 0.2);
        let (open, next) = (ticks(open), ticks(next));
        let high = ticks(open.max(next) as f64 / unit * (1.0 + rng.unit() * vol * 0.6));
        let low = ticks(open.min(next) as f64 / unit * (1.0 - rng.unit() * vol * 0.6));
        let volume = 50_000 + (rng.unit() * 450_000.0) as i64;
        rows.push([
            open,
            high.max(open).max(next),
            low.min(open).min(next),
            next,
            volume,
        ]);
        close = next as f64 / unit;
    }
    rows
}

/// `gen_breakout_parity.py` `bar_row`.
fn bar_row(open: i64, close: i64, wick: i64, volume: i64) -> Row {
    [
        open,
        open.max(close) + wick,
        open.min(close) - wick,
        close,
        volume,
    ]
}

/// `gen_breakout_parity.py` `momentum_base` (as `tests/derive.rs`): a rise
/// with one 10,000 spike, a tight 30-bar base and a bullish three-times-volume
/// close of 9,950 above its 20- and 55-session channels (260 bars).
fn momentum_base() -> Vec<Row> {
    let mut rows = Vec::new();
    let mut prev = 7_000_i64;
    for i in 0..229_i64 {
        let mut close = 7_000 + (i * 2_300) / 228;
        close -= close % 10;
        rows.push(bar_row(prev, close, 30, 100_000 + (i % 5) * 2_000));
        prev = close;
    }
    rows[150][1] = 10_000;
    let base = [9_760, 9_800, 9_840, 9_820, 9_780, 9_800];
    for k in 0..30_i64 {
        let close = base[(k % 6) as usize];
        rows.push(bar_row(prev, close, 20, 100_000 + ((229 + k) % 5) * 2_000));
        prev = close;
    }
    rows.push([9_800, 9_960, 9_790, 9_950, 300_000]);
    assert_eq!(rows.len(), 260);
    rows
}

/// `rows` with every price of the last five sessions doubled.
fn cliff(mut rows: Vec<Row>) -> Vec<Row> {
    let n = rows.len();
    for row in &mut rows[n - 5..] {
        for price in &mut row[..4] {
            *price *= 2;
        }
    }
    rows
}

// ── the calendars ───────────────────────────────────────────────────────────

fn kr_open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut day = date(KR_FIRST);
    while day <= date(KR_LAST) {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    open
}

/// The `n` sessions of `calendar` up to `last`, oldest first, each as
/// `(start_ns, end_ns)`.
fn sessions(calendar: &dyn MarketCalendar, n: usize, last: NaiveDate) -> Vec<(i64, i64)> {
    let mut out = Vec::with_capacity(n);
    let mut day = last;
    while out.len() < n {
        if let Ok(Some(session)) = session_interval(Timeframe::D1, calendar, day) {
            out.push((session.start_ns, session.end_ns));
        }
        day = day.pred_opt().expect("previous day");
    }
    out.reverse();
    out
}

/// The last `n` of `sessions` with `HALT` sessions left out after the
/// lane's `at`-th bar.
fn halted(sessions: &[(i64, i64)], n: usize, at: usize) -> Vec<(i64, i64)> {
    let mut days = sessions[sessions.len() - (n + HALT)..].to_vec();
    days.drain(at..at + HALT);
    assert!(
        days[at].0 - days[at - 1].0 > 20 * DAY,
        "a halt over 20 calendar days, not a holiday"
    );
    days
}

// ── boot ────────────────────────────────────────────────────────────────────

const ROUTES: [(&str, &str, &str); 4] = [
    ("kr-d1", "OHLCV.D1", KRX),
    ("kr-setups", "STRUCTURE.SETUPS", KRX),
    ("us-d1", "OHLCV.D1", NYSE),
    ("us-setups", "STRUCTURE.SETUPS", NYSE),
];

fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The boot of `tests/derive.rs` on [`ROUTES`]: the KR fixture calendar, the
/// NYSE rules.
fn document() -> BootDocument {
    let registry_routes: Vec<serde_json::Value> = ROUTES
        .iter()
        .map(|(id, _, provider)| {
            let unit = match market_of(id) {
                MarketId::Kr => "KRW",
                MarketId::Us => "USD",
            };
            json!({
                "capability": id, "primary": provider, "fallback": [],
                "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
                "revision_policy": "append_revision", "unit": unit,
                "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
            })
        })
        .collect();
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    for (_, _, provider) in ROUTES {
        budgets.insert(provider.to_string(), budget.clone());
        rows.insert(provider.to_string(), row.clone());
    }
    let registry = json!({"route": registry_routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-setup-parity-fixture-v1".into(),
            start: date(KR_FIRST),
            end: date(KR_LAST),
            open_days: kr_open_days(),
        },
        us_revision: "nyse-setup-parity-fixture-v1".into(),
        us: None,
    };
    let bindings = ROUTES
        .iter()
        .map(|(route, capability, _)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: market_of(route),
            freshness_ns: 30 * DAY,
            freshness_clock: Clock::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("scale 0"),
        })
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Replay,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .expect("registry")
                .config_hash()
                .expect("hash"),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).expect("profile")),
            calendar_hash: digest(&serde_json::to_vec(&calendar).expect("calendar")),
            session_revision: session_revision(),
            bindings,
            common_required: Vec::new(),
            queue_capacity: 64,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}

/// Common truth deriving the setups only, on both markets.
fn truth() -> RuntimeComposition {
    let doc = document();
    let bytes = serde_json::to_vec(&doc).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
    let first = date(KR_FIRST)
        .and_hms_opt(0, 0, 0)
        .expect("midnight")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range");
    RuntimeComposition::new(
        boot,
        Time {
            unix_ns: first,
            monotonic_ns: 0,
        },
    )
    .and_then(|truth| truth.with_derived_facts(&[derived::SETUPS]))
    .expect("declared")
}

// ── one market ──────────────────────────────────────────────────────────────

/// One lane: its sessions as `(start_ns, end_ns)`, oldest first, and their rows.
type Lane = (Vec<(i64, i64)>, Vec<Row>);

/// One market's lanes: id → lane.
struct Fixture {
    market: MarketId,
    scale: u8,
    /// What every lane id begins with (`KRX:` / `US:`; none for plain tickers).
    prefix: &'static str,
    lanes: BTreeMap<String, Lane>,
    /// The ledger: each reached lane's id and its one row.
    actions: Vec<(String, RawAction)>,
    /// The market's sessions (`Date32`) from the fixture's first through 40
    /// days past [`LAST`] — the runner book's reach (`sessions_of`).
    sessions: Vec<i32>,
}

/// `rows` with every price from bar `at` on a third — what a 3:1 split
/// explains.
fn divided_from(mut rows: Vec<Row>, at: usize) -> Vec<Row> {
    for row in &mut rows[at..] {
        for price in &mut row[..4] {
            *price = (*price / 3).max(1);
        }
    }
    rows
}

/// `rows` with every price from bar `at` on doubled.
fn doubled_from(mut rows: Vec<Row>, at: usize) -> Vec<Row> {
    for row in &mut rows[at..] {
        for price in &mut row[..4] {
            *price *= 2;
        }
    }
    rows
}

/// A 3:1 split of the instrument `id` ex on the session starting
/// `ex_start_ns`, knowable from `known_ns`: on a lane whose prices double
/// that day the factor leaves the move standing — a cut of the view at the
/// action in either market (`adjust::view`, "Remaining breaks").
fn split_row(market: MarketId, id: &str, ex_start_ns: i64, known_ns: i64) -> RawAction {
    RawAction {
        action_row_id: format!("fixture:{id}:r0"),
        action_id: format!("fixture:{id}"),
        instrument_id: id.to_string(),
        kind: CorporateActionKind::Split,
        ex_date: Some(price_basis::bar_date(market, ex_start_ns)),
        record_date: None,
        ratio: Some(Ratio::new(3, 1).expect("ratio")),
        cash: None,
        knowable: Knowable::At(known_ns),
        ingested_at_ns: known_ns,
        source_id: "kis_ksd".into(),
        source_revision: "kis_ksd:fixture".into(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    }
}

impl Fixture {
    fn new(market: MarketId, calendar: &dyn MarketCalendar) -> Fixture {
        let prefix = match market {
            MarketId::Kr => "KRX:",
            MarketId::Us => "US:",
        };
        Fixture::on(market, calendar, date(LAST), prefix, false)
    }

    /// The lanes ending at `last_day`, each id `prefix` + its name; `late_split`
    /// adds `SPLIT-LATE`, a walk a ledger 3:1 split divides five sessions
    /// before its end (its prices a third from that day: a continuous view).
    fn on(
        market: MarketId,
        calendar: &dyn MarketCalendar,
        last_day: NaiveDate,
        prefix: &'static str,
        late_split: bool,
    ) -> Fixture {
        // Each market's one price scale (`MarketId::price_scale`): KR 0, US 4.
        let (scale, start) = match market {
            MarketId::Kr => (market.price_scale(), 12_000.0),
            MarketId::Us => (market.price_scale(), 85.0),
        };
        // The 52-week fixture in won, or in dollars at US scale (×100: $70–$100).
        let unit = match market {
            MarketId::Kr => 1,
            MarketId::Us => 100,
        };
        let mom: Vec<Row> = momentum_base()
            .into_iter()
            .map(|[open, high, low, close, volume]| {
                [open * unit, high * unit, low * unit, close * unit, volume]
            })
            .collect();
        let all = sessions(calendar, 330 + HALT, last_day);
        let last = |n: usize| all[all.len() - n..].to_vec();
        let seed = match market {
            MarketId::Kr => 1_000,
            MarketId::Us => 2_000,
        };
        let mut lanes = BTreeMap::new();
        for k in 0..100_u64 {
            let price = start * (0.5 + (k % 7) as f64 * 0.3);
            lanes.insert(
                format!("{prefix}RND{k:03}"),
                (last(300), walk(seed + k, 300, price, scale)),
            );
        }
        let crafted = [
            ("MOM", last(260), mom),
            (
                "LONG",
                halted(&all, 330, 10),
                walk(seed + 101, 330, start, scale),
            ),
            (
                "HALT",
                halted(&all, 300, 150),
                walk(seed + 102, 300, start, scale),
            ),
            (
                "CLIFF",
                last(300),
                cliff(walk(seed + 103, 300, start, scale)),
            ),
            ("SHORT", last(259), walk(seed + 104, 259, start, scale)),
        ];
        for (name, days, rows) in crafted {
            lanes.insert(format!("{prefix}{name}"), (days, rows));
        }
        // The ledger's two lanes: the view cut 285 and 325 bars before the end.
        let known = all[all.len() - 1].1 - 100 * DAY;
        let mut actions = Vec::new();
        for (name, n, after, k) in [("CUT_IN", 330, 285, 105), ("CUT_OUT", 340, 325, 106)] {
            let days = last(n);
            let at = n - after;
            let id = format!("{prefix}{name}");
            let row_id = format!("{}-000000{k:03}", market.code());
            actions.push((id.clone(), split_row(market, &row_id, days[at].0, known)));
            let rows = doubled_from(walk(seed + k, n, start, scale), at);
            lanes.insert(id, (days, rows));
        }
        if late_split {
            let (n, k) = (300, 107);
            let days = last(n);
            let at = n - 5;
            let id = format!("{prefix}SPLIT-LATE");
            let row_id = format!("{}-000000{k:03}", market.code());
            actions.push((id.clone(), split_row(market, &row_id, days[at].0, known)));
            let rows = divided_from(walk(seed + k, n, start, scale), at);
            lanes.insert(id, (days, rows));
        }
        let mut sessions = Vec::new();
        let mut day = price_basis::bar_date(market, all[0].0);
        let through = stock_analysis::time::date32(last_day + chrono::Duration::days(40));
        while day <= through {
            let open = stock_analysis::time::date_of(day)
                .is_some_and(|date| calendar.is_open_day(date) == Some(true));
            if open {
                sessions.push(day);
            }
            day += 1;
        }
        Fixture {
            market,
            scale,
            prefix,
            lanes,
            actions,
            sessions,
        }
    }

    /// An hour after the fixture's latest session: the runner's decision
    /// instant and the lake run's as-of.
    fn evening(&self) -> i64 {
        self.lanes
            .values()
            .filter_map(|(days, _)| days.last().map(|(_, end)| end + HOUR))
            .max()
            .expect("a lane")
    }

    /// The ledger of the reached lanes, each ticker mapped to its row's id.
    fn ledger(&self) -> Ledger {
        Ledger::from_parts(
            self.actions.iter().map(|(_, row)| row.clone()).collect(),
            self.actions
                .iter()
                .map(|(ticker, row)| (ticker.clone(), row.instrument_id.clone(), 0, None))
                .collect(),
        )
    }

    fn id(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    /// The lake's run of these lanes at their latest session, read as stored —
    /// with `regular` (a canonical lake of `regular_session_values`), on the
    /// kernels' daily volume (`apply_regular_volume`).
    fn lake(&self, regular: Option<&Path>) -> ScanRun {
        let series: HashMap<String, Vec<RawBar>> = self
            .lanes
            .iter()
            .map(|(id, (days, rows))| {
                let bars = days
                    .iter()
                    .zip(rows)
                    .map(|((start, end), [open, high, low, close, volume])| RawBar {
                        ts_ns: *start,
                        open: *open,
                        high: *high,
                        low: *low,
                        close: *close,
                        volume: *volume,
                        // The fixture's official traded value: close × volume, stated on the
                        // bar (the floor reads the official mean, SB-70).
                        official_value: Some(
                            *close as f64 / 10f64.powi(i32::from(self.scale)) * *volume as f64,
                        ),
                        available_ns: *end,
                        revision: 0,
                        scale: self.scale,
                        source: 0,
                    })
                    .collect();
                (id.clone(), bars)
            })
            .collect();
        let mut load = BarsLoad {
            series,
            sources: vec!["setup-parity-fixture".to_string()],
            ..BarsLoad::default()
        };
        if let Some(root) = regular {
            stock_analysis::bars::apply_regular_volume(&mut load, root, self.market.code())
                .expect("the regular-session days");
        }
        let params = ScanParams {
            offsets: vec![0],
            horizon: 1,
            floors: vec![0.0],
            primary_floor: 0.0,
            min_price: 0.0,
            allow: None,
            exclude: HashSet::new(),
            // The published facts' basis (`setup_facts::facts_rows` refuses a proxy run); no
            // values beside the bars — every fixture bar states its own.
            floor_basis: scan_setups::FloorBasis::Official {
                values: std::sync::Arc::new(stock_lake::daily_values::DailyValueBook::from_lake(
                    None,
                )),
                cutoff_ns: i64::MAX,
            },
            feeds: None,
        };
        // The run's basis as of the runner's decision instant: the same rows,
        // every bar a raw print.
        let basis = MarketBasis {
            market: self.market,
            ledger: self.ledger(),
            lineage: BasisLineage::of([]),
            sessions: self.sessions.clone(),
            as_of: price_basis::as_of(self.market, self.evening()),
        };
        // The ledger lanes' views build: an error would leave a lane out of
        // the run (`view_error`), judged neither way.
        for id in self.actions.iter().map(|(id, _)| id) {
            let tz = stock_analysis::time::market_tz(self.market.code()).expect("a market");
            if let Err(why) = stock_analysis::edge::instrument_view(
                id,
                tz,
                &load.series[id],
                &load.sources,
                &basis,
            ) {
                panic!("{id}: the lake's view of a ledger lane: {why}");
            }
        }
        scan_setups::run(self.market.code(), &load, &basis, &params, 2).expect("the lake's run")
    }

    /// The runner's setups facts of these lanes, an hour after their latest
    /// session, from a store keeping 400 daily bars — with `regular`, reading
    /// its `regular_session_values`.
    fn runner(
        &self,
        truth: &RuntimeComposition,
        regular: Option<&Path>,
    ) -> BTreeMap<String, NormalizedFact> {
        let mut bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
            .and_then(|store| store.with_capacity(Timeframe::D1, 400))
            .expect("the store");
        let (route, provider) = match self.market {
            MarketId::Kr => ("kr-d1", KRX),
            MarketId::Us => ("us-d1", NYSE),
        };
        let evening = self.evening();
        for (id, (days, rows)) in &self.lanes {
            for ((_, end), [open, high, low, close, volume]) in days.iter().zip(rows) {
                let price = |raw: i64| Fixed::new(raw, self.scale).expect("a price");
                let fact = NormalizedFact {
                    provider: ProviderId::new(provider).expect("provider"),
                    route: route.to_string(),
                    instrument: id.clone(),
                    market: self.market,
                    occurred_at_ns: *end,
                    available_at_ns: *end,
                    ingested_at_ns: *end,
                    revision: 0,
                    quality: Quality::Healthy,
                    values: BTreeMap::from([
                        ("open".to_string(), price(*open)),
                        ("high".to_string(), price(*high)),
                        ("low".to_string(), price(*low)),
                        ("close".to_string(), price(*close)),
                        (
                            "volume".to_string(),
                            Fixed::new(*volume, 0).expect("volume"),
                        ),
                    ]),
                    codes: BTreeMap::new(),
                    flags: BTreeMap::new(),
                };
                assert_eq!(
                    bars.admit(&CapabilityId("OHLCV.D1".into()), &fact, *end),
                    Ok(Admitted::Appended),
                    "{id} {end}"
                );
            }
        }
        // The same ledger rows on the runner's side, every bar of a reached
        // lane a raw print.
        let sources: HashMap<String, BTreeMap<i32, String>> = self
            .actions
            .iter()
            .map(|(id, _)| {
                let (days, _) = &self.lanes[id];
                let by_date = days
                    .iter()
                    .map(|(start, _)| {
                        (
                            price_basis::bar_date(self.market, *start),
                            "setup-parity-fixture".to_string(),
                        )
                    })
                    .collect();
                (id.clone(), by_date)
            })
            .collect();
        let book =
            PriceBasisBook::from_parts(self.market, self.ledger(), BasisLineage::of([]), sources);
        let mut derivation = Derivation::new(truth, &bars, 0)
            .expect("a derivation")
            .with_regular_session_values(regular.map(Path::to_path_buf));
        derivation
            .refresh_regular_session_values()
            .expect("the regular-session days");
        let mut out = BTreeMap::new();
        for id in self.lanes.keys() {
            let view = TruthView {
                market: self.market,
                instrument: id.clone(),
                delivery_seq: 0,
                decision_at_ns: evening,
                session: None,
                calendar_revision: String::new(),
                session_revision: String::new(),
                semantic_config_hash: String::new(),
                clock_healthy: true,
                tape: None,
                capabilities: BTreeMap::new(),
                facts: BTreeMap::new(),
            };
            let facts = derivation.on_view_on(&view, &bars, &book).expect("derived");
            assert!(facts.len() <= 1, "{id}: {facts:?}");
            if let Some(fact) = facts.into_iter().next() {
                out.insert(id.clone(), fact);
            }
        }
        out
    }
}

/// What the lake states for one lane at its latest session.
#[derive(Debug, PartialEq)]
enum Lake {
    /// Judged: the values and flags the runner's fact must carry.
    Judged(BTreeMap<String, Fixed>, BTreeMap<String, bool>),
    /// Not judged: under the judge's minimum after the last cut — the kind
    /// (`scan_setups::SetupsUnjudged::kind`: `BARS_SHORT_FOR_SETUP`,
    /// `PRICE_BREAK_UNADJUSTED`, `SESSION_GAP_OVER_20D`).
    Unjudged(&'static str),
    /// Not judged: the window reads a KR session whose regular-session volume
    /// is unknown.
    VolumeUnknown,
    /// No setups fact (the runner publishes one for every lane: never right).
    Missing,
}

/// The lake's verdict of every lane, in the runner fact's terms: the
/// candidate-shaped pairs of the scan rows, `fixed_from_stat` of their lines,
/// detected at `detected_at_ns`.
fn verdicts(run: &ScanRun, detected_at_ns: i64) -> BTreeMap<String, Lake> {
    let [(_, as_of)] = run.sessions[..] else {
        panic!("one judged session: {:?}", run.sessions);
    };
    let judged_on = stock_analysis::time::date_of(as_of).expect("a date");
    let as_of_value: i64 = judged_on
        .format("%Y%m%d")
        .to_string()
        .parse()
        .expect("a date");
    let mut out = BTreeMap::new();
    for member in run.members.iter().filter(|member| member.as_of == as_of) {
        let mut values = BTreeMap::from([(
            derived::SETUPS_AS_OF.to_string(),
            Fixed::new(as_of_value, 0).expect("a date"),
        )]);
        let mut flags = BTreeMap::from([(derived::SETUPS_JUDGED.to_string(), true)]);
        for row in run
            .rows
            .iter()
            .filter(|row| row.as_of == as_of && row.instrument == member.instrument)
        {
            let hit = &row.hit;
            let shaped = SetupFired {
                setup: hit.setup,
                timing: hit.timing,
                ready: hit.bucket == Bucket::Ready,
                proximity_ok: hit.proximity_ok(),
                observe_only: hit.observe_only(),
            };
            if !shaped.candidate_shaped() {
                continue;
            }
            let id = fact_id(hit.setup, hit.timing);
            let key = |field: &str| setup_key(&id, field);
            values.insert(
                key(derived::SETUP_ENTRY),
                fixed_from_stat(hit.entry).expect("a line"),
            );
            values.insert(
                key(derived::SETUP_INVALIDATION),
                fixed_from_stat(hit.invalidation).expect("a line"),
            );
            values.insert(
                key(derived::SETUP_DETECTED_AT_NS),
                Fixed::new(detected_at_ns, 0).expect("an instant"),
            );
            flags.insert(key(derived::SETUP_FIRED), hit.fired);
            flags.insert(key(derived::SETUP_BUCKET_READY), true);
            flags.insert(key(derived::SETUP_PROXIMITY_OK), true);
        }
        out.insert(member.instrument.clone(), Lake::Judged(values, flags));
    }
    for unjudged in run.unjudged.iter().filter(|u| u.as_of == as_of) {
        let verdict = match unjudged.reason {
            "short_history" => Lake::Unjudged(scan_setups::BARS_SHORT_FOR_SETUP),
            "price_break_unadjusted" => Lake::Unjudged(scan_setups::PRICE_BREAK_UNADJUSTED),
            "session_gap_over_20d" => Lake::Unjudged(scan_setups::SESSION_GAP_OVER_20D),
            "regular_volume_unknown" => Lake::VolumeUnknown,
            other => panic!("{}: an unjudged reason {other}", unjudged.instrument),
        };
        assert!(
            out.insert(unjudged.instrument.clone(), verdict).is_none(),
            "{} judged and unjudged",
            unjudged.instrument
        );
    }
    out
}

/// The runner's fact in the lake's terms.
fn runner_verdict(fact: Option<&NormalizedFact>) -> Lake {
    let Some(fact) = fact else {
        return Lake::Missing;
    };
    match fact.flags.get(derived::SETUPS_JUDGED) {
        // The WATCH list is the runner's own (no lake row states it).
        Some(true) => Lake::Judged(
            fact.values
                .iter()
                .filter(|(key, _)| !key.starts_with(derived::SETUP_WATCH_PREFIX))
                .map(|(key, value)| (key.clone(), *value))
                .collect(),
            fact.flags.clone(),
        ),
        Some(false) => match fact.codes[derived::SETUPS_UNJUDGED].as_str() {
            derived::REGULAR_VOLUME_UNKNOWN => Lake::VolumeUnknown,
            code => match code.split_once(':').map(|(kind, _)| kind) {
                Some(scan_setups::BARS_SHORT_FOR_SETUP) => {
                    Lake::Unjudged(scan_setups::BARS_SHORT_FOR_SETUP)
                }
                Some(scan_setups::PRICE_BREAK_UNADJUSTED) => {
                    Lake::Unjudged(scan_setups::PRICE_BREAK_UNADJUSTED)
                }
                Some(scan_setups::SESSION_GAP_OVER_20D) => {
                    Lake::Unjudged(scan_setups::SESSION_GAP_OVER_20D)
                }
                _ => panic!("{}: setups_unjudged {code}", fact.instrument),
            },
        },
        None => panic!("{}: a setups fact without setups_judged", fact.instrument),
    }
}

/// The lake's published lines (`setup_facts::facts_rows`, 4 decimals) are the
/// runner's within 0.505 of their last digit: the publisher rounds the scan's
/// `f64` (`(x × 10⁴).round()`, off by at most 0.5 of a 10⁻⁴), the runner
/// states the same `f64` at up to 6 decimals (off by at most 0.5 × 10⁻⁶ =
/// 0.005 of a 10⁻⁴) — so the two differ by at most 0.505 of a 10⁻⁴, never by
/// more.
fn assert_published(run: &ScanRun, runner: &BTreeMap<String, NormalizedFact>) {
    let (rows, _) =
        setup_facts::facts_rows(run, 0.0, &|code: &str, _: i64| Some(code.to_string()), 0, 0)
            .expect("the published rows");
    let mut compared = 0;
    for row in rows.iter().filter(|row| row.value_kind == "PRICE") {
        let Some(rest) = row.feature_id.strip_prefix("scan_setup__") else {
            continue;
        };
        let Some((id, field)) = rest.rsplit_once("__") else {
            continue;
        };
        if field != "entry" && field != "invalidation" {
            continue;
        }
        // Only the candidate-shaped pairs reach the runner's fact.
        let Some(value) = runner
            .get(&row.instrument_id)
            .and_then(|fact| fact.values.get(&setup_key(id, field)))
        else {
            continue;
        };
        assert_eq!(row.value_scale, Some(PRICE_SCALE));
        let published = row.value_raw.expect("a price") as f64;
        let stated = to_f64(*value) * 10f64.powi(i32::from(PRICE_SCALE));
        assert!(
            (stated - published).abs() <= 0.5 + 5e-3,
            "{} {id} {field}: runner {value:?}, lake {published}",
            row.instrument_id
        );
        compared += 1;
    }
    assert!(compared > 0, "the published lines were compared");
}

/// One market: the judgement of every lane, the pairs and lines of every
/// judged one, and the crafted lanes' verdicts.
fn parity(market: MarketId) {
    let truth = truth();
    let calendar = truth.calendar_handle(market);
    let fixture = Fixture::new(market, calendar.as_ref());
    let run = fixture.lake(None);
    let last_end = sessions(calendar.as_ref(), 1, date(LAST))[0].1;
    let lake = verdicts(&run, last_end);
    let runner = fixture.runner(&truth, None);
    assert_eq!(
        lake.keys().collect::<BTreeSet<_>>(),
        fixture.lanes.keys().collect::<BTreeSet<_>>(),
        "the lake states every lane"
    );
    for (id, verdict) in &lake {
        assert_eq!(&runner_verdict(runner.get(id)), verdict, "{id}");
    }

    let judged = |name: &str| matches!(lake[&fixture.id(name)], Lake::Judged(..));
    let pairs = |name: &str| match &lake[&fixture.id(name)] {
        Lake::Judged(_, flags) => flags.keys().filter(|key| key.ends_with("__fired")).count(),
        _ => 0,
    };
    assert!(pairs("MOM") > 0, "the 52-week fixture names a pair");
    assert!(
        judged("LONG"),
        "the halt before the last 310 bars is not read"
    );
    // Lead 46 C1-1: a lane is judged on the bars after its last cut from the
    // judge's 60 — the 150 after a halt, a 259-bar history, the 285 after a
    // view cut — never across the cut.
    assert!(judged("HALT"), "the bars after the halt are read");
    assert!(judged("SHORT"), "a 259-bar history is judged");
    assert!(judged("CUT_IN"), "the 285 bars after the view cut are read");
    assert!(
        judged("CUT_OUT"),
        "a view cut before the window is not read"
    );
    match market {
        // Outside the KR price limit: a cut, as the lake's view of a lane no
        // ledger row reaches makes it — five bars after it.
        MarketId::Kr => assert_eq!(
            lake[&fixture.id("CLIFF")],
            Lake::Unjudged(scan_setups::PRICE_BREAK_UNADJUSTED)
        ),
        // A US ratio the ledger names nothing for is a flag, never a cut.
        MarketId::Us => assert!(judged("CLIFF"), "a US flag does not cut"),
    }
    let with_pairs = lake
        .values()
        .filter(|verdict| {
            matches!(verdict, Lake::Judged(_, flags) if flags.keys().any(|key| key.ends_with("__fired")))
        })
        .count();
    eprintln!(
        "{market}: {} lanes, {with_pairs} judged with a candidate-shaped pair",
        lake.len()
    );
    assert_published(&run, &runner);
}

#[test]
fn kr_setups_are_the_lakes_scan() {
    parity(MarketId::Kr);
}

#[test]
fn us_setups_are_the_lakes_scan() {
    parity(MarketId::Us);
}

/// A scratch canonical lake, removed with the guard.
struct ScratchLake(PathBuf);

impl ScratchLake {
    fn new() -> ScratchLake {
        let path = std::env::temp_dir().join(format!(
            "stock-host-setup-parity-regular-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a scratch lake");
        ScratchLake(path)
    }
}

impl Drop for ScratchLake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The lane that misses one regular-session day, and how far before its end.
const SHORT_OF_A_DAY: (&str, usize) = ("RND007", 5);

/// Every regular-session day of the fixture's KR lanes from the KRX
/// after-market's first session on: a deterministic share of the daily
/// volume (55–99 %), staged five minutes after the session completed — but
/// none for a lane id that is not a ticker, and none for
/// [`SHORT_OF_A_DAY`]'s day.
fn regular_days(fixture: &Fixture) -> Vec<(String, NaiveDate, i64, i64, i64)> {
    let first: NaiveDate = "2026-09-14".parse().expect("a date");
    let mut out = Vec::new();
    for (k, (id, (days, rows))) in fixture.lanes.iter().enumerate() {
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        {
            continue;
        }
        let mut rng = Lcg(9_000 + k as u64);
        for (i, ((start, end), row)) in days.iter().zip(rows).enumerate() {
            let session =
                stock_analysis::time::date_of(price_basis::bar_date(MarketId::Kr, *start))
                    .expect("a date");
            let share = 55 + (rng.unit() * 45.0) as i64;
            if session < first || (id == SHORT_OF_A_DAY.0 && i == days.len() - SHORT_OF_A_DAY.1) {
                continue;
            }
            out.push((
                id.clone(),
                session,
                *end,
                row[4] * share / 100,
                end + 5 * 60 * NS,
            ));
        }
    }
    out
}

/// From the KRX after-market on the KR setups read each session's
/// regular-session volume, and the lake's scan and the runner's fact judge
/// alike over the same rows (module doc, "The kernels' daily volume").
#[test]
fn kr_setups_read_the_regular_session_volume_as_the_lakes_scan() {
    let truth = truth();
    let calendar = truth.calendar_handle(MarketId::Kr);
    let last = date(REGULAR_LAST);
    let fixture = Fixture::on(MarketId::Kr, calendar.as_ref(), last, "", true);
    let lake = ScratchLake::new();
    let days = regular_days(&fixture);
    let rows: Vec<kr_regular::Day<'_>> = days
        .iter()
        .map(|(id, session, end, volume, staged)| (id.as_str(), *session, *end, *volume, *staged))
        .collect();
    assert_eq!(
        kr_regular::commit(&lake.0, &rows),
        vec![("market=KR/period=2026".to_string(), 1)]
    );
    let last_end = sessions(calendar.as_ref(), 1, last)[0].1;
    let run = fixture.lake(Some(&lake.0));
    let on_regular = verdicts(&run, last_end);
    let runner = fixture.runner(&truth, Some(&lake.0));
    assert_eq!(
        on_regular.keys().collect::<BTreeSet<_>>(),
        fixture.lanes.keys().collect::<BTreeSet<_>>(),
        "the lake states every lane"
    );
    for (id, verdict) in &on_regular {
        assert_eq!(&runner_verdict(runner.get(id)), verdict, "{id}");
    }
    assert_eq!(on_regular[SHORT_OF_A_DAY.0], Lake::VolumeUnknown);
    // No row names a lane that is not a ticker: every day of it is unknown.
    assert_eq!(on_regular["CUT_OUT"], Lake::VolumeUnknown);
    // The bars after the view cut are read (C1-1), and its days are unknown.
    assert_eq!(on_regular["CUT_IN"], Lake::VolumeUnknown);
    // A cut leaving too few bars is named before any volume, as the lake
    // orders them.
    assert_eq!(
        on_regular["CLIFF"],
        Lake::Unjudged(scan_setups::PRICE_BREAK_UNADJUSTED)
    );
    assert!(
        matches!(on_regular["SPLIT-LATE"], Lake::Judged(..)),
        "a split after the change is a continuous view: {:?}",
        on_regular["SPLIT-LATE"]
    );
    // The rows are read: on the daily volume the same lanes judge otherwise.
    let on_daily = verdicts(&fixture.lake(None), last_end);
    let moved = on_regular
        .iter()
        .filter(|(id, verdict)| {
            matches!(verdict, Lake::Judged(..)) && on_daily.get(*id) != Some(*verdict)
        })
        .count();
    eprintln!(
        "KR regular volume: {} lanes, {moved} judged otherwise than on the daily volume",
        on_regular.len()
    );
    assert!(
        moved > 0,
        "a lane whose setups read the regular-session volume"
    );
    assert_published(&run, &runner);
}
