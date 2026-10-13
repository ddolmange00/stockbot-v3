//! The KR flows of an instrument as of a decision (SB-64, lead 46 2026-10-13; c2's record-row
//! schema `stock_strategy::playbook::score::RECORD_ROWS`): weight-0 record rows the runner's
//! `score_readings` states on the decision row — what the foreign, institution and individual
//! investors, the program trading and the short sellers did in the instrument's newest
//! published session. Nothing here scores, gates or sizes; every value it cannot state says why.
//!
//! # The rows
//!
//! | id | value | source |
//! |---|---|---|
//! | `foreign_net_value` · `institution_net_value` · `retail_net_value` | the group's net KRW of the session (the source's own net, `investor_flows.v1` `foreign` · `institution` · `individual`) | lake `investor_flows` (KIS `FHPTJ04160001`, the 18:40 daily job) |
//! | `foreign_net_ratio` · `institution_net_ratio` | that net over the session's official traded value (the session's `D1` bar's own `turnover`) | the same, beside the `D1` lane |
//! | `program_net_value` | the program trading's net KRW of the session, the source's own (`whol_smtn_ntby_tr_pbmn`; KRW — its buy value over its buy shares is the price, measured 2026-10-13 on the lake's rows) | features `kr_pgm_stk` (KIS `FHPPG04650201`) |
//! | `program_net_ratio` | that net over the same row's session traded value (`acml_tr_pbmn`) | the same row |
//! | `short_volume_ratio` | the session's short-sale shares over its volume, both from the one row | features `kr_ssts` (`ssts_cntg_qty`, `acml_vol`, KIS `FHPST04830000`) |
//! | `margin_balance_change_pct` | not stated: `MARGIN_SOURCE_NOT_COLLECTED` — no per-stock margin balance is collected (`FHPST04760000` is a report call only, DAT-3) | — |
//!
//! # Point in time
//!
//! The flows are read as a live host reads them (`stock_lake::investor_flows`, `FlowReadMode::Live`:
//! a row from its ingestion plus the admission grace, of a session's revisions the highest so
//! knowable — the next day's restatement is a new revision); the session read is the newest one
//! of the last [`FLOW_SESSIONS`] completed sessions the lake **covers** at the instant (≥ 100
//! tickers), so an instrument without a row there did not trade (`FLOW_NO_TRADE`) or was not
//! ingested (`FLOW_NOT_INGESTED`) — never 0. The features are `runner_inputs.rs`'s rows
//! (`LakeInputs::kr_feature`, its admission rule), the newest knowable.
//!
//! # Reading
//!
//! [`KrFlowBook::refresh`] (the runner's daily probe) reads the window again only when a month
//! partition it spans moved, and once more an admission grace after a move (rows committed then
//! become knowable then); a decision reads the window held, read at or before it.

use std::path::PathBuf;

use chrono::NaiveDate;
use stock_data::bar::{Bar, scale_factor};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::canonical::INVESTOR_FLOWS_DATASET;
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;
use stock_lake::investor_flows::{
    FlowCell, FlowReadMode, FlowSession, FlowWindow, INVESTOR_FLOW_ADMISSION_DELAY_NS, read_window,
};
use stock_lake::layout;

use super::runner_inputs::LakeInputs;
use super::score_inputs::{Missing, Reading};

/// Record row: the foreign investors' net KRW.
pub const FOREIGN_NET_VALUE: &str = "foreign_net_value";
/// Record row: the institutions' net KRW.
pub const INSTITUTION_NET_VALUE: &str = "institution_net_value";
/// Record row: the individuals' net KRW.
pub const RETAIL_NET_VALUE: &str = "retail_net_value";
/// Record row: the foreign net over the session's traded value.
pub const FOREIGN_NET_RATIO: &str = "foreign_net_ratio";
/// Record row: the institution net over the session's traded value.
pub const INSTITUTION_NET_RATIO: &str = "institution_net_ratio";
/// Record row: the program trading's net KRW (not collected).
pub const PROGRAM_NET_VALUE: &str = "program_net_value";
/// Record row: the program's net shares over the session's volume.
pub const PROGRAM_NET_RATIO: &str = "program_net_ratio";
/// Record row: the session's short-sale shares over its volume.
pub const SHORT_VOLUME_RATIO: &str = "short_volume_ratio";
/// Record row: the margin balance's change (not collected).
pub const MARGIN_BALANCE_CHANGE_PCT: &str = "margin_balance_change_pct";

/// Every row this module states, in `RECORD_ROWS` order.
pub const FLOW_RECORD_ROWS: [&str; 9] = [
    FOREIGN_NET_VALUE,
    INSTITUTION_NET_VALUE,
    RETAIL_NET_VALUE,
    FOREIGN_NET_RATIO,
    INSTITUTION_NET_RATIO,
    PROGRAM_NET_VALUE,
    PROGRAM_NET_RATIO,
    SHORT_VOLUME_RATIO,
    MARGIN_BALANCE_CHANGE_PCT,
];

/// Completed sessions the flows window reads back (module doc, "Point in time").
pub const FLOW_SESSIONS: usize = 3;
/// `kr_pgm_stk`'s net traded value feature (KRW).
pub const PROGRAM_NET_VALUE_FEATURE: &str = "kr_pgm_stk__whol_smtn_ntby_tr_pbmn";
/// `kr_pgm_stk`'s session traded value feature (KRW, the same row's).
pub const PROGRAM_TRADED_VALUE_FEATURE: &str = "kr_pgm_stk__acml_tr_pbmn";
/// `kr_ssts`'s short-sale shares feature.
pub const SHORT_QTY_FEATURE: &str = "kr_ssts__ssts_cntg_qty";
/// `kr_ssts`'s session volume feature (the same row's).
pub const SHORT_VOLUME_FEATURE: &str = "kr_ssts__acml_vol";

/// The window held (module doc, "Reading").
struct Held {
    sessions: Vec<NaiveDate>,
    generations: Vec<(String, Option<u64>)>,
    /// Read once more at this instant (an admission grace after a move).
    again_at_ns: Option<i64>,
    window: FlowWindow,
}

/// The KR flows window (module doc).
#[derive(Default)]
pub struct KrFlowBook {
    /// The canonical lake; `None` reads nothing.
    root: Option<PathBuf>,
    held: Option<Held>,
    /// Why the last refresh could not read; `None` once one did.
    error: Option<String>,
}

impl core::fmt::Debug for KrFlowBook {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KrFlowBook")
            .field("root", &self.root)
            .field(
                "sessions",
                &self.held.as_ref().map(|held| held.sessions.clone()),
            )
            .field("error", &self.error)
            .finish()
    }
}

/// `market=KR/period=<YYYY-MM>` of `session`.
fn partition_of(session: NaiveDate) -> String {
    canonical_partition_segment("KR", &session.format("%Y-%m").to_string())
}

impl KrFlowBook {
    /// A book holding `window` as read (tests: a window without a lake).
    #[doc(hidden)]
    pub fn holding(window: FlowWindow) -> KrFlowBook {
        KrFlowBook {
            root: None,
            held: Some(Held {
                sessions: window.sessions.clone(),
                generations: Vec::new(),
                again_at_ns: None,
                window,
            }),
            error: None,
        }
    }

    /// The flows of the canonical lake `root` (`None` = none), nothing read yet.
    pub fn from_lake(root: Option<PathBuf>) -> KrFlowBook {
        KrFlowBook {
            root,
            held: None,
            error: None,
        }
    }

    /// Reads the window of `sessions` (ascending, the last [`FLOW_SESSIONS`] completed KR
    /// sessions) at `now_ns` when it is due (module doc, "Reading"): `Ok(true)` when read.
    /// `Err` names what could not be read; the window held before stays.
    pub fn refresh(&mut self, sessions: &[NaiveDate], now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.clone() else {
            return Ok(false);
        };
        let mut partitions: Vec<String> = sessions.iter().map(|s| partition_of(*s)).collect();
        partitions.dedup();
        let mut generations = Vec::with_capacity(partitions.len());
        for partition in partitions {
            let dir = layout::partition_dir(&root, INVESTOR_FLOWS_DATASET, &partition)
                .map_err(|error| format!("{INVESTOR_FLOWS_DATASET}/{partition}: {error}"))?;
            let current = layout::read_current(&dir)
                .map_err(|error| format!("{INVESTOR_FLOWS_DATASET}/{partition}: {error}"))?;
            generations.push((partition, current));
        }
        let moved = self.held.as_ref().is_none_or(|held| {
            held.sessions.as_slice() != sessions || held.generations != generations
        });
        let again = self
            .held
            .as_ref()
            .and_then(|held| held.again_at_ns)
            .is_some_and(|at| now_ns >= at);
        if !(moved || again) {
            return Ok(false);
        }
        match read_window(&root, None, sessions, now_ns, FlowReadMode::Live) {
            Ok(window) => {
                self.held = Some(Held {
                    sessions: sessions.to_vec(),
                    generations,
                    again_at_ns: moved
                        .then_some(now_ns + INVESTOR_FLOW_ADMISSION_DELAY_NS + 1_000_000_000),
                    window,
                });
                self.error = None;
                Ok(true)
            }
            Err(error) => {
                let why = format!("{INVESTOR_FLOWS_DATASET}: {error}");
                self.error = Some(why.clone());
                Err(why)
            }
        }
    }
}

fn missing(code: &'static str, value: i64, detail: impl Into<String>) -> Missing {
    Missing {
        code,
        value,
        detail: detail.into(),
    }
}

/// `YYYYMMDD` of `day`, a cause's number.
fn yyyymmdd(day: NaiveDate) -> i64 {
    day.format("%Y%m%d").to_string().parse().unwrap_or_default()
}

/// The `D1` bar of `session` among `d1` (KR local dates).
fn bar_of(d1: &[Bar], session: NaiveDate) -> Option<&Bar> {
    d1.iter()
        .rev()
        .find(|bar| local_datetime(bar.ts_ns(), market_tz(MarketId::Kr)).date_naive() == session)
}

/// The rows of `ticker` in `market` at `at_ns` (module doc): the flows of `book`, the features
/// of `inputs`, the session's `D1` bar among `d1` (the instrument's completed daily bars).
pub fn readings(
    market: MarketId,
    ticker: &str,
    book: &KrFlowBook,
    inputs: &LakeInputs,
    d1: &[Bar],
    at_ns: i64,
) -> Vec<(&'static str, Reading)> {
    if market != MarketId::Kr {
        let why = missing(
            "FLOW_KR_ONLY",
            1,
            "investor-type, program and short flows are published for KR only",
        );
        return FLOW_RECORD_ROWS
            .iter()
            .map(|id| (*id, Err(why.clone())))
            .collect();
    }
    let mut out = Vec::with_capacity(FLOW_RECORD_ROWS.len());
    out.extend(investor_rows(ticker, book, d1));
    let (value, ratio) = program_rows(ticker, inputs, at_ns);
    out.push((PROGRAM_NET_VALUE, value));
    out.push((PROGRAM_NET_RATIO, ratio));
    out.push((SHORT_VOLUME_RATIO, short_ratio(ticker, inputs, at_ns)));
    out.push((
        MARGIN_BALANCE_CHANGE_PCT,
        Err(missing(
            "MARGIN_SOURCE_NOT_COLLECTED",
            1,
            "no per-stock margin balance is collected (FHPST04760000 is a report call only, DAT-3)",
        )),
    ));
    out
}

/// The five investor rows (module doc, "The rows").
#[allow(clippy::cast_precision_loss)]
fn investor_rows(ticker: &str, book: &KrFlowBook, d1: &[Bar]) -> Vec<(&'static str, Reading)> {
    let ids = [
        FOREIGN_NET_VALUE,
        INSTITUTION_NET_VALUE,
        RETAIL_NET_VALUE,
        FOREIGN_NET_RATIO,
        INSTITUTION_NET_RATIO,
    ];
    let all = |why: Missing| ids.iter().map(|id| (*id, Err(why.clone()))).collect();
    let Some(held) = &book.held else {
        return all(match (&book.root, &book.error) {
            (None, _) => missing("FLOW_NO_LAKE", 1, "no canonical lake named"),
            (_, Some(why)) => missing("FLOW_LAKE_UNREADABLE", 1, why.clone()),
            _ => missing("FLOW_NOT_READ", 1, "the flows window was not read yet"),
        });
    };
    let window = &held.window;
    let Some(session) = window.complete_through() else {
        return all(missing(
            "FLOW_NOT_PUBLISHED",
            i64::try_from(window.sessions.len()).unwrap_or(i64::MAX),
            format!(
                "none of the sessions {:?} is covered by a knowable acquisition",
                window.sessions
            ),
        ));
    };
    let index = window
        .sessions
        .iter()
        .position(|s| *s == session)
        .expect("a covered session is one of the window's");
    let cell = window
        .cells
        .get(ticker)
        .and_then(|cells| cells.get(index))
        .unwrap_or(&FlowCell::Unknown);
    let flow: &FlowSession = match cell {
        FlowCell::Flow(flow) => flow,
        FlowCell::NoTrade => {
            return all(missing(
                "FLOW_NO_TRADE",
                yyyymmdd(session),
                format!("{ticker} did not trade on {session}"),
            ));
        }
        FlowCell::Unknown => {
            return all(missing(
                "FLOW_NOT_INGESTED",
                yyyymmdd(session),
                format!("no row of {ticker} on {session} knowable (not asked, or not yet)"),
            ));
        }
    };
    let net = |group: &str| -> Reading {
        flow.group(group)
            .and_then(|g| g.net_value)
            .map(|value| value as f64)
            .ok_or_else(|| {
                missing(
                    "FLOW_GROUP_BLANK",
                    yyyymmdd(session),
                    format!("{ticker} {session}: {group} states no net value"),
                )
            })
    };
    let traded: Result<f64, Missing> = match bar_of(d1, session) {
        None => Err(missing(
            "D1_BAR_MISSING",
            yyyymmdd(session),
            format!("{ticker}: no D1 bar of {session} held"),
        )),
        Some(bar) => bar
            .turnover()
            .map(|t| t as f64 / scale_factor(bar.price_scale()))
            .filter(|t| *t > 0.0)
            .ok_or_else(|| {
                missing(
                    "TRADED_VALUE_UNKNOWN",
                    yyyymmdd(session),
                    format!("{ticker} {session}: the D1 bar states no positive traded value"),
                )
            }),
    };
    let ratio = |group: &str| -> Reading { Ok(net(group)? / traded.clone()?) };
    vec![
        (FOREIGN_NET_VALUE, net("foreign")),
        (INSTITUTION_NET_VALUE, net("institution")),
        (RETAIL_NET_VALUE, net("individual")),
        (FOREIGN_NET_RATIO, ratio("foreign")),
        (INSTITUTION_NET_RATIO, ratio("institution")),
    ]
}

/// `program_net_value` and `program_net_ratio` (module doc, "The rows"): the newest knowable
/// `kr_pgm_stk` row's net value, and it over the same row's traded value.
fn program_rows(ticker: &str, inputs: &LakeInputs, at_ns: i64) -> (Reading, Reading) {
    let net = inputs
        .kr_feature(ticker, PROGRAM_NET_VALUE_FEATURE, at_ns)
        .map_err(|(code, why)| missing(code, 1, format!("{PROGRAM_NET_VALUE_FEATURE}: {why}")));
    let ratio = match &net {
        Err(why) => Err(why.clone()),
        Ok((net, net_ts)) => match inputs.kr_feature(ticker, PROGRAM_TRADED_VALUE_FEATURE, at_ns) {
            Err((code, why)) => Err(missing(
                code,
                1,
                format!("{PROGRAM_TRADED_VALUE_FEATURE}: {why}"),
            )),
            Ok((_, traded_ts)) if traded_ts != *net_ts => Err(missing(
                "PROGRAM_ROWS_APART",
                1,
                format!("{ticker}: the net value at {net_ts} and the traded value at {traded_ts}"),
            )),
            Ok((traded, _)) if traded <= 0.0 => Err(missing(
                "PROGRAM_TRADED_VALUE_ZERO",
                1,
                format!("{ticker}: the session traded value is {traded}"),
            )),
            Ok((traded, _)) => Ok(net / traded),
        },
    };
    (net.map(|(net, _)| net), ratio)
}

/// `short_volume_ratio` (module doc, "The rows").
fn short_ratio(ticker: &str, inputs: &LakeInputs, at_ns: i64) -> Reading {
    let (short, short_ts) = inputs
        .kr_feature(ticker, SHORT_QTY_FEATURE, at_ns)
        .map_err(|(code, why)| missing(code, 1, format!("{SHORT_QTY_FEATURE}: {why}")))?;
    let (volume, volume_ts) = inputs
        .kr_feature(ticker, SHORT_VOLUME_FEATURE, at_ns)
        .map_err(|(code, why)| missing(code, 1, format!("{SHORT_VOLUME_FEATURE}: {why}")))?;
    if short_ts != volume_ts {
        return Err(missing(
            "SHORT_ROWS_APART",
            1,
            format!("{ticker}: the short shares at {short_ts} and the volume at {volume_ts}"),
        ));
    }
    if volume <= 0.0 {
        return Err(missing(
            "SHORT_VOLUME_ZERO",
            1,
            format!("{ticker}: the session volume is {volume}"),
        ));
    }
    Ok(short / volume)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::canonical::FlowGroup;
    use stock_domain::numeric::Price;

    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("a date")
    }

    /// The flows of 005930 on 2026-10-12 (a covered session): foreign +3e9, institution −1e9,
    /// individual −2e9 KRW, over a session of 6e10 KRW traded.
    fn book() -> KrFlowBook {
        let mut groups = [FlowGroup::default(); 15];
        let net = |value: i64| FlowGroup {
            net_value: Some(value),
            ..FlowGroup::default()
        };
        groups[0] = net(3_000_000_000);
        groups[3] = net(-2_000_000_000);
        groups[4] = net(-1_000_000_000);
        let flow = FlowSession {
            groups,
            revision: 0,
            acquisition: "DAILY".to_owned(),
            flow_id: "kis:KR:005930:2026-10-12:0".to_owned(),
            knowable_ns: 1,
            backfill_placed: false,
            generation: 1,
        };
        KrFlowBook::holding(FlowWindow {
            sessions: vec![day("2026-10-12")],
            covered: vec![true],
            cells: BTreeMap::from([
                ("005930".to_owned(), vec![FlowCell::Flow(Box::new(flow))]),
                ("000660".to_owned(), vec![FlowCell::NoTrade]),
            ]),
            partitions: Vec::new(),
            backfill_placed: false,
        })
    }

    /// The session's D1 bar: 09:00 KST label, 6e10 KRW traded, 1e6 shares.
    fn d1() -> Vec<Bar> {
        let price = Price::new(60_000, 0).expect("a price");
        let label = day("2026-10-12")
            .and_hms_opt(0, 0, 0)
            .expect("midnight UTC is 09:00 KST")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns");
        vec![
            Bar::with_turnover(
                label,
                price,
                price,
                price,
                price,
                1_000_000,
                Some(60_000_000_000),
            )
            .expect("a bar"),
        ]
    }

    fn of<'r>(rows: &'r [(&'static str, Reading)], id: &str) -> &'r Reading {
        &rows.iter().find(|(row, _)| *row == id).expect("a row").1
    }

    /// Module doc, "The rows": the investor values and ratios of the newest covered session,
    /// the uncollected rows with their causes, the features' without a features lake; a name
    /// that did not trade says so; the rows are c2's record rows, in their order.
    #[test]
    fn the_flows_of_the_newest_covered_session_and_why_not() {
        let rows = readings(
            MarketId::Kr,
            "005930",
            &book(),
            &LakeInputs::default(),
            &d1(),
            i64::MAX,
        );
        assert_eq!(
            rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            FLOW_RECORD_ROWS
        );
        assert_eq!(of(&rows, FOREIGN_NET_VALUE).clone().ok(), Some(3e9));
        assert_eq!(of(&rows, RETAIL_NET_VALUE).clone().ok(), Some(-2e9));
        assert_eq!(of(&rows, INSTITUTION_NET_VALUE).clone().ok(), Some(-1e9));
        assert_eq!(of(&rows, FOREIGN_NET_RATIO).clone().ok(), Some(0.05));
        let code = |id: &str| of(&rows, id).clone().err().map(|why| why.code);
        assert_eq!(code(PROGRAM_NET_VALUE), Some("FEATURES_NO_LAKE"));
        assert_eq!(
            code(MARGIN_BALANCE_CHANGE_PCT),
            Some("MARGIN_SOURCE_NOT_COLLECTED")
        );
        assert_eq!(code(SHORT_VOLUME_RATIO), Some("FEATURES_NO_LAKE"));
        assert_eq!(code(PROGRAM_NET_RATIO), Some("FEATURES_NO_LAKE"));
        // A covered session without the name's row: it did not trade, never 0.
        let quiet = readings(
            MarketId::Kr,
            "000660",
            &book(),
            &LakeInputs::default(),
            &d1(),
            i64::MAX,
        );
        let why = of(&quiet, FOREIGN_NET_VALUE).clone().expect_err("no trade");
        assert_eq!((why.code, why.value), ("FLOW_NO_TRADE", 20_261_012));
        // A US name: KR only.
        let us = readings(
            MarketId::Us,
            "AAPL",
            &book(),
            &LakeInputs::default(),
            &[],
            i64::MAX,
        );
        assert!(us.iter().all(|(_, reading)| {
            reading
                .as_ref()
                .err()
                .is_some_and(|why| why.code == "FLOW_KR_ONLY")
        }));
    }
}
