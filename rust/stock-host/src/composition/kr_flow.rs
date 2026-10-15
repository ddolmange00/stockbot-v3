//! The KR flows of an instrument as of a decision (SB-64, lead 46 2026-10-13; c2's record-row
//! schema `stock_strategy::playbook::score::RECORD_ROWS`): weight-0 record rows the feature layer
//! states on the decision row from this book's answers ([`KrFlowBook::flows`];
//! `stock_features::kr_flow`, FEAT-SCORE-READINGS) — what the foreign, institution and individual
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
//! | `margin_balance_change_pct` | the margin loan's outstanding shares on the newest knowable trade date over the trade date before it, −1, in percent (shares, so no amount unit is assumed) | lake `credit_balance` (KIS `FHPST04760000`, `stock-stream --credit-daily`; settlement basis: the newest trade date two sessions back, `SETTLEMENT_T2`) |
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
//! The margin balances are read by their own receipt: of a trade date's revisions the highest
//! received by the decision, of the trade dates the newest two so knowable. With the source's
//! two-session lag the newest trade date is the third-newest completed session once the day's
//! collection ran, the fourth-newest between the close and that run; older still is
//! `MARGIN_STALE` (how many completed sessions the newest is behind), never a change read off
//! old rows. The runner passes [`FLOW_READ_SESSIONS`] sessions for it: the flows window reads
//! the last [`FLOW_SESSIONS`] of them.
//!
//! # Reading
//!
//! [`KrFlowBook::refresh`] (the runner's daily probe) reads the window again only when a month
//! partition it spans moved, and once more an admission grace after a move (rows committed then
//! become knowable then); a decision reads the window held, read at or before it. The margin
//! balances' two months (the newest session's and the one before) are read again when either
//! moved; what cannot be read is said on the row.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::INVESTOR_FLOWS_DATASET;
use stock_domain::lake::canonical_partition_segment;
use stock_lake::investor_flows::{
    FlowCell, FlowReadMode, FlowSession, FlowWindow, INVESTOR_FLOW_ADMISSION_DELAY_NS, read_window,
};
use stock_lake::layout;
use stock_lake::schema::CREDIT_BALANCE_DATASET;
use stock_stream::credit_balance::{credit_balance_partition, read_committed_credit_balances};

use super::runner_inputs::LakeInputs;

/// Completed sessions the flows window reads back (module doc, "Point in time").
pub const FLOW_SESSIONS: usize = 3;
/// Completed sessions [`KrFlowBook::refresh`] is given: the flows window's and the one before,
/// the oldest trade date the margin balances may be of (module doc, "Point in time").
pub const FLOW_READ_SESSIONS: usize = FLOW_SESSIONS + 1;
/// `kr_pgm_stk`'s net traded value feature (KRW).
pub const PROGRAM_NET_VALUE_FEATURE: &str = "kr_pgm_stk__whol_smtn_ntby_tr_pbmn";
/// `kr_pgm_stk`'s session traded value feature (KRW, the same row's).
pub const PROGRAM_TRADED_VALUE_FEATURE: &str = "kr_pgm_stk__acml_tr_pbmn";
/// `kr_ssts`'s short-sale shares feature.
pub const SHORT_QTY_FEATURE: &str = "kr_ssts__ssts_cntg_qty";
/// `kr_ssts`'s session volume feature (the same row's).
pub const SHORT_VOLUME_FEATURE: &str = "kr_ssts__acml_vol";

/// One trade date's margin loan balance of one revision (module doc, "Point in time").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MarginPoint {
    deal_date: NaiveDate,
    revision: u32,
    available_ns: i64,
    /// Outstanding shares; `None` = the source left it blank.
    balance_qty: Option<i64>,
}

/// The margin balances held (module doc, "Reading").
#[derive(Debug, Default)]
struct MarginHeld {
    /// The sessions they were read for ([`FLOW_READ_SESSIONS`]).
    sessions: Vec<NaiveDate>,
    generations: Vec<(String, Option<u64>)>,
    /// Per ticker, every revision read, by (trade date, revision).
    points: BTreeMap<String, Vec<MarginPoint>>,
}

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
    /// The margin balances (module doc, "Point in time").
    margin: Option<MarginHeld>,
    /// Why the last margin read failed; `None` once one did.
    margin_error: Option<String>,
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
            .field(
                "margin_tickers",
                &self.margin.as_ref().map(|margin| margin.points.len()),
            )
            .field("margin_error", &self.margin_error)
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
            margin: None,
            margin_error: None,
        }
    }

    /// The flows of the canonical lake `root` (`None` = none), nothing read yet.
    pub fn from_lake(root: Option<PathBuf>) -> KrFlowBook {
        KrFlowBook {
            root,
            held: None,
            error: None,
            margin: None,
            margin_error: None,
        }
    }

    /// Reads the window of `sessions` (ascending, the last [`FLOW_READ_SESSIONS`] completed KR
    /// sessions; the flows read the last [`FLOW_SESSIONS`]) at `now_ns` when it is due (module
    /// doc, "Reading"): `Ok(true)` when read. `Err` names what could not be read; the window held
    /// before stays.
    pub fn refresh(&mut self, sessions: &[NaiveDate], now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.clone() else {
            return Ok(false);
        };
        // The margin balances first: their failure is said on their row, not the window's.
        match self.refresh_margin(&root, sessions) {
            Ok(_) => self.margin_error = None,
            Err(why) => self.margin_error = Some(why),
        }
        let sessions = &sessions[sessions.len().saturating_sub(FLOW_SESSIONS)..];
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

impl KrFlowBook {
    /// Reads the margin balances of the newest session's month and the one before when either
    /// moved (module doc, "Reading"): `Ok(true)` when read.
    fn refresh_margin(
        &mut self,
        root: &std::path::Path,
        sessions: &[NaiveDate],
    ) -> Result<bool, String> {
        let Some(newest) = sessions.last().copied() else {
            return Ok(false);
        };
        let before = newest
            .with_day(1)
            .and_then(|first| first.pred_opt())
            .unwrap_or(newest);
        let mut partitions = vec![
            credit_balance_partition(before),
            credit_balance_partition(newest),
        ];
        partitions.dedup();
        let mut generations = Vec::with_capacity(partitions.len());
        for partition in &partitions {
            let dir = layout::partition_dir(root, CREDIT_BALANCE_DATASET, partition)
                .map_err(|error| format!("{CREDIT_BALANCE_DATASET}/{partition}: {error}"))?;
            let current = layout::read_current(&dir)
                .map_err(|error| format!("{CREDIT_BALANCE_DATASET}/{partition}: {error}"))?;
            generations.push((partition.clone(), current));
        }
        if self.margin.as_ref().is_some_and(|held| {
            held.sessions.as_slice() == sessions && held.generations == generations
        }) {
            return Ok(false);
        }
        let mut points: BTreeMap<String, Vec<MarginPoint>> = BTreeMap::new();
        for (partition, current) in &generations {
            if current.is_none() {
                continue;
            }
            let Some(committed) = read_committed_credit_balances(root, partition)
                .map_err(|error| format!("{CREDIT_BALANCE_DATASET}/{partition}: {error}"))?
            else {
                continue;
            };
            if !committed.quarantined.is_empty() {
                return Err(format!(
                    "{CREDIT_BALANCE_DATASET}/{partition} generation {}: {} unreadable file(s)",
                    committed.generation,
                    committed.quarantined.len()
                ));
            }
            for row in committed.rows {
                points
                    .entry(row.instrument_id)
                    .or_default()
                    .push(MarginPoint {
                        deal_date: row.deal_date,
                        revision: row.revision,
                        available_ns: row.pit_available_at_ns,
                        balance_qty: row.loan_balance_qty,
                    });
            }
        }
        for held in points.values_mut() {
            held.sort_by_key(|point| (point.deal_date, point.revision));
        }
        self.margin = Some(MarginHeld {
            sessions: sessions.to_vec(),
            generations,
            points,
        });
        Ok(true)
    }
}

impl KrFlowBook {
    /// What the book answers of `ticker` at `at_ns` in the feature layer's shape
    /// ([`stock_features::KrFlows`], FEAT-SCORE-READINGS design §11 ①): the investor window's
    /// newest covered session and the ticker's cell of it, the four feature rows as `inputs`
    /// answers them (each with its row's `ts`), and every margin point read of it (each with its
    /// receipt) — or the state that holds none. What the rows make of them is the layer's
    /// (`stock_features::kr_flow`).
    pub fn flows(&self, ticker: &str, inputs: &LakeInputs, at_ns: i64) -> stock_features::KrFlows {
        use stock_features::{InvestorCell, InvestorFlow, MarginBalances};
        let investor = match &self.held {
            None => match (&self.root, &self.error) {
                (None, _) => InvestorFlow::NoLake,
                (_, Some(why)) => InvestorFlow::Unreadable(why.clone()),
                _ => InvestorFlow::NotRead,
            },
            Some(held) => match held.window.complete_through() {
                None => InvestorFlow::NotPublished {
                    sessions: held.window.sessions.clone(),
                },
                Some(session) => {
                    let cell = held
                        .window
                        .sessions
                        .iter()
                        .position(|s| *s == session)
                        .and_then(|index| {
                            held.window
                                .cells
                                .get(ticker)
                                .and_then(|cells| cells.get(index))
                        })
                        .unwrap_or(&FlowCell::Unknown);
                    let net = |flow: &FlowSession, group: &str| {
                        flow.group(group).and_then(|group| group.net_value)
                    };
                    InvestorFlow::Session {
                        session,
                        cell: match cell {
                            FlowCell::NoTrade => InvestorCell::NoTrade,
                            FlowCell::Unknown => InvestorCell::Unknown,
                            FlowCell::Flow(flow) => InvestorCell::Flow {
                                foreign: net(flow, "foreign"),
                                institution: net(flow, "institution"),
                                individual: net(flow, "individual"),
                            },
                        },
                    }
                }
            },
        };
        let margin = match &self.margin {
            None => match (&self.root, &self.margin_error) {
                (None, _) => MarginBalances::NoLake,
                (_, Some(why)) => MarginBalances::Unreadable(why.clone()),
                _ => MarginBalances::NotRead,
            },
            Some(held) => MarginBalances::Read {
                sessions: held.sessions.clone(),
                points: held
                    .points
                    .get(ticker)
                    .into_iter()
                    .flatten()
                    .map(|point| stock_features::MarginPoint {
                        deal_date: point.deal_date,
                        revision: point.revision,
                        available_ns: point.available_ns,
                        balance_qty: point.balance_qty,
                    })
                    .collect(),
            },
        };
        stock_features::KrFlows {
            investor,
            program_net: inputs.kr_feature(ticker, PROGRAM_NET_VALUE_FEATURE, at_ns),
            program_traded: inputs.kr_feature(ticker, PROGRAM_TRADED_VALUE_FEATURE, at_ns),
            short_qty: inputs.kr_feature(ticker, SHORT_QTY_FEATURE, at_ns),
            short_volume: inputs.kr_feature(ticker, SHORT_VOLUME_FEATURE, at_ns),
            margin,
        }
    }
}
