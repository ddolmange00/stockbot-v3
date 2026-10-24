//! The KRX ranking lists, polled over REST every minute of the regular session — the `rank_snap`
//! dataset (`rank_snap.v1`), what the runner's intraday momentum discovery reads
//! (`plan/impl/STR-32-playbooks.md` §3 PB-MOM, WP5).
//!
//! ```text
//!  ranks::run ── every RANK_POLL_PERIOD ── FHPST01710000 volume-rank   ─┐
//!     │  (the tape's KisRest, shared:       FHPST01700000 fluctuation  ─┼─▶ RankRow ── TapeEvent::Ranks
//!     │   one pacer for every poll)          FHPST01680000 volume-power ─┘   (each board asked: 0001, 1001)
//!     ▼
//!  lake/canonical/rank_snap/market=KR/tf=S1/date=…/bucket=00 ◀── RankWriter (collector)
//!                                                                   │
//!  runner: stock_host composition `ranks.rs` LakeRanks ── INTRADAY_MOMENTUM_V1 discovery
//! ```
//!
//! # Why a poll of the lists
//!
//! The whole-universe minute bars are not streamed (STRATEGY §9, the REST pacer's 8 calls a second
//! are the HOT set's); the KIS ranking answers name the movers of the moment. A board per call
//! (`FID_INPUT_ISCD` `0001` KOSPI, `1001` KOSDAQ — the 2026-10-13 probe's first lines are KOSPI
//! names on `0001` and KOSDAQ names on `1001`) gives each market its own list. The
//! execution-strength list answers (`rt_cd=0`, 30 lines a board, 2026-10-13) but leads with thin
//! names at the strength cap — every first line `999.99` on 2 to 8,467 shares — so
//! [`RankList::Power`] is asked only when the configuration names it (the deploy's collector lists
//! do not).
//!
//! # How deep a list is read (lead 46 2026-10-13, C1-4)
//!
//! One answer is one page and there is no next page to ask for:
//!
//! * **KR**: 30 lines ([`KR_PAGE_LINES`]) — all 27 answers of the 2026-10-13 probe
//!   (`data/state/logs/probe_kr_rank/20261013T003007Z.jsonl`: 3 rounds × 3 lists × `0000` /
//!   `0001` / `1001`) held exactly 30, the legacy client saw 30 and never paged, and nothing here
//!   cuts an answer. The continuation header (`tr_cont`) is not observable through
//!   [`QuoteApi`] (a body only) and no raw answer with it was ever kept, so no paging is tried.
//! * **US**: 100 lines ([`US_PAGE_LINES`]) — the features lake's `us_rank_updown` / `us_rank_amount`
//!   positions (every 2026-10 snapshot, NAS/NYS/AMS) reach 100 and never more. `KEYB` paging of
//!   these TRs was never measured; it is not tried.
//!
//! So depth past a page comes from **price bands**: a parameter every successful call already
//! sends blank (`FID_INPUT_PRICE_1/2`, `fid_input_price_1/2`, `PRC1/2`) splits a board into
//! [`KR_PRICE_BANDS`] / [`US_PRICE_BANDS`], each its own page of the list's top names in that band.
//! A board's sweep is its **base** ask (the unbanded call, as before) and, only when the base
//! filled its page, one ask per band. Ranks `1..=n` stay the base's own lines in KIS's order (so a
//! rank read today means the same); the bands' names not already listed follow from `n + 1`,
//! ordered by the list's sort key ([`RankList::sort_key`] — the key every probe answer and lake
//! snapshot is ordered by: KR volume `acml_vol`, KR change rate **`prdy_ctrt`** (against the
//! previous close, `fid_prc_cls_code 1` — `0` ordered by the rise from the day's low until
//! 2026-10-20), US `rate` / `tamt`). `US_UP` has no price parameter:
//! it stays one page an exchange, its truncation stated.
//!
//! The depth that is exact ([`RankDepth::exact_depth`]): every band whose page did not fill was
//! read whole; a band whose page filled hides names at or below its last line's key; a band not
//! asked (budget) or failed hides names at or below the base's last key. Lines above the highest
//! such key are every name there is, in order. Disjoint bands with shared boundaries: whether KIS
//! counts a boundary price in both bands is unmeasured — a name is listed once (by its code). The
//! bands are asked after the base, so a value that moved in between can sort an extra line above
//! the base's last one; the rank is the composite of those instants.
//!
//! The calls: at most [`RANK_CALLS_PER_SWEEP`] a sweep, bases first, no band asked past
//! [`RANK_BAND_DEADLINE`] into the sweep (a band KIS refuses is one call — `rest.rs` retries
//! only rate, 5xx and transport failures). With the deploy's lists a
//! sweep is at most ([`max_calls_per_sweep`]) KR `VOLUME,FLUCT` 2 × 2 × (1 + 6) = **28 calls a
//! minute** (was 4) and US `US_UP,US_AMOUNT` 3 + 3 × (1 + 4) = **18** (was 6), at
//! [`RANK_POLL_PERIOD`] — of the shared pacer's 480 a minute (8/s). Every live KR base filled its
//! page in the probe, so the KR figure is what a session costs.
//!
//! # What a row says
//!
//! One row per line of an answer (a band's line already listed by its code is dropped), `rank` = its
//! position in the board's list as above (1 = the first line of the base; the lists are
//! rank-ordered by definition — each line's own `data_rank` equalled its position on every line
//! the 2026-10-13 probe kept, and is not read). The instrument code is the list's own key
//! ([`RankList::ticker_key`] — `mksc_shrn_iscd` for the volume rank, `stck_shrn_iscd` for the
//! change-rate and execution-strength ranks); a line without it is still a row, `UNREADABLE`, so
//! a reader sees the answer was there. Every other value is kept **verbatim** (trimmed, `None`
//! when absent or blank) under the field names of [`LIST_FIELDS`], the names the KR answers carry
//! as the 2026-10-13 probe measured them (`scripts/ops/data_jobs/probe_kr_rank.py`, 09:30–09:32
//! KST: three rounds a minute apart, each list on `0000` / `0001` / `1001`, every answer `rt_cd=0`
//! with 30 lines and one field set per list, no blank value): only the volume rank carries the
//! traded value, only the execution-strength rank a strength. A name an answer lacks is a `None`,
//! never a `0`. A failed call writes no row: the reader judges the lists by the age of the newest
//! snapshot.
//!
//! # Layout
//!
//! One partition per KR session, `market=KR/tf=S1/date=<D>/bucket=00` (the quotes' segment shape, so
//! the collector's lake GC keeps its generations bounded — `lake_gc::STREAM_DATASETS`), each commit
//! the whole day so far (the `ViWriter` rules: a snapshot generation, a published row never
//! overwritten).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::rank_snap_schema_v1;
pub use stock_lake::schema::{RANK_SNAP_DATASET, RANK_SNAP_V1};
use tokio::sync::{mpsc, watch};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::quotes::quotes_partition;
use crate::tape::{QuoteApi, TAPE_SOURCE_ID, TapeEvent, regular_hours};

/// The commit key of `rank_snap.v1`.
pub const RANK_COMMIT_KEY: [&str; 5] = ["list", "board", "ts_ns", "rank", "revision"];
/// Source of every row: the collector's REST.
pub const RANK_SOURCE_ID: &str = TAPE_SOURCE_ID;
/// The interval between sweep starts (a snapshot a minute — STR-32 §5 "스냅샷 주기 1분").
pub const RANK_POLL_PERIOD: Duration = Duration::from_secs(60);
/// The KR boards asked, each a call: KOSPI and KOSDAQ (`FID_INPUT_ISCD`).
pub const BOARDS: [&str; 2] = ["0001", "1001"];
/// The US exchanges asked, each a call (`EXCD`, the legacy `kis_symbol_observe` ones).
pub const US_BOARDS: [&str; 3] = ["NAS", "NYS", "AMS"];
/// Lines one KR ranking answer holds, with no next page (module doc, "How deep": 27 of 27 probe
/// answers held exactly 30).
pub const KR_PAGE_LINES: usize = 30;
/// Lines one US ranking answer holds (module doc: the features lake's positions reach 100, never
/// more).
pub const US_PAGE_LINES: usize = 100;
/// The KR price bands a full board is split by, won, `(from, to)` with blank = open `[U]` (the
/// KIS parameters' own "blank = all"): a page of the list's top names in each.
pub const KR_PRICE_BANDS: [(&str, &str); 6] = [
    ("", "2000"),
    ("2000", "5000"),
    ("5000", "10000"),
    ("10000", "20000"),
    ("20000", "50000"),
    ("50000", ""),
];
/// The US price bands a full exchange is split by, dollars `[U]` (as [`KR_PRICE_BANDS`]).
pub const US_PRICE_BANDS: [(&str, &str); 4] = [("", "5"), ("5", "20"), ("20", "50"), ("50", "")];
/// The calls one sweep may make, bases first `[U]`: above the deploy lists' 28 (KR) and 18 (US),
/// below the 42 of all three KR lists — 36 a minute is 7.5 % of the shared pacer's 480.
pub const RANK_CALLS_PER_SWEEP: usize = 36;
/// How long into a sweep a band is still asked `[U]`: half of [`RANK_POLL_PERIOD`]. The sweep's
/// rows go out when it ends, so slow or failing band calls (a timeout is 10 s, three attempts)
/// must not hold the bases past the reader's freshness; the rest wait for the next sweep
/// (`DEADLINE:n`).
pub const RANK_BAND_DEADLINE: Duration = Duration::from_secs(30);
/// The single bucket of the day's partition.
const BUCKETS: u16 = 1;
/// The key the day's partition is placed by (one partition a day).
const PARTITION_KEY: &str = "RANKS";

/// One ranking list: the KRX's, and the US exchanges' (KIS overseas ranking, the TRs the legacy
/// `stockbot_io` `kis_symbol_observe` `us_rank_*` sets call — 2026-10 answers in the features lake:
/// lines in `output2`, `symb`, `last`, `rate`, `tvol`, `tamt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RankList {
    /// `FHPST01710000` volume-rank.
    Volume,
    /// `FHPST01700000` change-rate rank (`fluctuation`).
    Fluct,
    /// `FHPST01680000` execution-strength rank (`volume-power`): the KIS sample's parameters,
    /// answered `rt_cd=0` by the 2026-10-13 probe (thin names first — module doc).
    Power,
    /// US `HHDFS76290000` up-rate rank (`updown-rate`, `GUBN 1`, `NDAY 0`).
    UsUp,
    /// US `HHDFS76320010` traded-amount rank (`trade-pbmn`, `NDAY 0`).
    UsAmount,
}

/// The value names of a list's answer lines: `(ticker, name, price, change_rate, cum_volume,
/// cum_turnover, strength)`. KR: measured by the 2026-10-13 probe (module doc) — every name here
/// is in every line of its list's answers, and an empty slot is a value that list does not carry
/// (`tests/fixtures/probe_kr_rank_20261013.json` keeps the answers' first lines). US: the 2026-10
/// answers in the features lake. A name an answer lacks reads `None`.
pub const LIST_FIELDS: [(RankList, [&str; 7]); 5] = [
    (
        RankList::Volume,
        [
            "mksc_shrn_iscd",
            "hts_kor_isnm",
            "stck_prpr",
            "prdy_ctrt",
            "acml_vol",
            "acml_tr_pbmn",
            "",
        ],
    ),
    (
        RankList::Fluct,
        [
            "stck_shrn_iscd",
            "hts_kor_isnm",
            "stck_prpr",
            "prdy_ctrt",
            "acml_vol",
            "",
            "",
        ],
    ),
    (
        RankList::Power,
        [
            "stck_shrn_iscd",
            "hts_kor_isnm",
            "stck_prpr",
            "prdy_ctrt",
            "acml_vol",
            "",
            "tday_rltv",
        ],
    ),
    (
        RankList::UsUp,
        ["symb", "name", "last", "rate", "tvol", "", ""],
    ),
    (
        RankList::UsAmount,
        ["symb", "name", "last", "rate", "tvol", "tamt", ""],
    ),
];

impl RankList {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            RankList::Volume => "VOLUME",
            RankList::Fluct => "FLUCT",
            RankList::Power => "POWER",
            RankList::UsUp => "US_UP",
            RankList::UsAmount => "US_AMOUNT",
        }
    }

    /// The market whose lists it is.
    pub const fn market(self) -> MarketId {
        match self {
            RankList::Volume | RankList::Fluct | RankList::Power => MarketId::Kr,
            RankList::UsUp | RankList::UsAmount => MarketId::Us,
        }
    }

    /// The boards (KR) or exchanges (US) it is asked on, a call each.
    pub const fn boards(self) -> &'static [&'static str] {
        match self.market() {
            MarketId::Kr => &BOARDS,
            MarketId::Us => &US_BOARDS,
        }
    }

    /// Where an answer holds its lines.
    pub const fn output_key(self) -> &'static str {
        match self.market() {
            MarketId::Kr => "output",
            MarketId::Us => "output2",
        }
    }

    /// From its wire code.
    ///
    /// # Errors
    ///
    /// An unknown code.
    pub fn from_code(code: &str) -> Result<RankList, StreamError> {
        match code {
            "VOLUME" => Ok(RankList::Volume),
            "FLUCT" => Ok(RankList::Fluct),
            "POWER" => Ok(RankList::Power),
            "US_UP" => Ok(RankList::UsUp),
            "US_AMOUNT" => Ok(RankList::UsAmount),
            other => Err(StreamError::RankRow {
                reason: format!("unknown list {other:?}"),
            }),
        }
    }

    /// The answer's path and TR.
    pub const fn endpoint(self) -> (&'static str, &'static str) {
        match self {
            RankList::Volume => (
                "/uapi/domestic-stock/v1/quotations/volume-rank",
                "FHPST01710000",
            ),
            RankList::Fluct => (
                "/uapi/domestic-stock/v1/ranking/fluctuation",
                "FHPST01700000",
            ),
            RankList::Power => (
                "/uapi/domestic-stock/v1/ranking/volume-power",
                "FHPST01680000",
            ),
            RankList::UsUp => (
                "/uapi/overseas-stock/v1/ranking/updown-rate",
                "HHDFS76290000",
            ),
            RankList::UsAmount => (
                "/uapi/overseas-stock/v1/ranking/trade-pbmn",
                "HHDFS76320010",
            ),
        }
    }

    /// The parameters of one board's call. Volume and change-rate: the sets the legacy client
    /// received `rt_cd=0` for (case kept — KIS reads them per TR); Power: the KIS sample's. All
    /// three answered `rt_cd=0` again with these exact sets in the 2026-10-13 probe.
    pub fn params(self, board: &str) -> Vec<(&'static str, String)> {
        let fixed: &[(&'static str, &'static str)] = match self {
            RankList::Volume => &[
                ("FID_COND_MRKT_DIV_CODE", "J"),
                ("FID_COND_SCR_DIV_CODE", "20171"),
                ("FID_DIV_CLS_CODE", "0"),
                ("FID_BLNG_CLS_CODE", "0"),
                ("FID_TRGT_CLS_CODE", "111111111"),
                ("FID_TRGT_EXLS_CLS_CODE", "000000"),
                ("FID_INPUT_PRICE_1", ""),
                ("FID_INPUT_PRICE_2", ""),
                ("FID_VOL_CNT", ""),
                ("FID_INPUT_DATE_1", ""),
            ],
            RankList::Fluct => &[
                ("fid_cond_mrkt_div_code", "J"),
                ("fid_cond_scr_div_code", "20170"),
                ("fid_rank_sort_cls_code", "0"),
                ("fid_input_cnt_1", "0"),
                // 1 = against the previous close (`prdy_ctrt`); 0 ordered by the rise from the
                // day's low — a name down 15 % on the day sat among the top risers (probe
                // 2026-10-20 after the close, RUNNER-LOOP-1020 D5).
                ("fid_prc_cls_code", "1"),
                ("fid_input_price_1", ""),
                ("fid_input_price_2", ""),
                ("fid_vol_cnt", ""),
                ("fid_trgt_cls_code", "0"),
                ("fid_trgt_exls_cls_code", "0"),
                ("fid_div_cls_code", "0"),
                ("fid_rsfl_rate1", ""),
                ("fid_rsfl_rate2", ""),
            ],
            // US: the legacy client's sets (`kis_symbol_observe` RANKINGS), the exchange added below.
            RankList::UsUp => &[
                ("VOL_RANG", "0"),
                ("AUTH", ""),
                ("KEYB", ""),
                ("NDAY", "0"),
                ("GUBN", "1"),
            ],
            RankList::UsAmount => &[
                ("VOL_RANG", "0"),
                ("AUTH", ""),
                ("KEYB", ""),
                ("NDAY", "0"),
                ("PRC1", ""),
                ("PRC2", ""),
            ],
            RankList::Power => &[
                ("fid_trgt_exls_cls_code", "0"),
                ("fid_cond_mrkt_div_code", "J"),
                ("fid_cond_scr_div_code", "20168"),
                ("fid_div_cls_code", "0"),
                ("fid_input_price_1", ""),
                ("fid_input_price_2", ""),
                ("fid_vol_cnt", ""),
                ("fid_trgt_cls_code", "0"),
            ],
        };
        let board_key = match self {
            RankList::Volume => "FID_INPUT_ISCD",
            RankList::Fluct | RankList::Power => "fid_input_iscd",
            RankList::UsUp | RankList::UsAmount => "EXCD",
        };
        let mut out: Vec<(&'static str, String)> =
            fixed.iter().map(|(k, v)| (*k, (*v).to_string())).collect();
        out.push((board_key, board.to_string()));
        out
    }

    /// The answer's field names ([`LIST_FIELDS`]).
    pub fn fields(self) -> [&'static str; 7] {
        LIST_FIELDS
            .iter()
            .find(|(list, _)| *list == self)
            .map(|(_, fields)| *fields)
            .unwrap_or([""; 7])
    }

    /// The instrument code's field name.
    pub fn ticker_key(self) -> &'static str {
        self.fields()[0]
    }

    /// Lines one answer holds, with no next page ([`KR_PAGE_LINES`], [`US_PAGE_LINES`]).
    pub const fn page_lines(self) -> usize {
        match self.market() {
            MarketId::Kr => KR_PAGE_LINES,
            MarketId::Us => US_PAGE_LINES,
        }
    }

    /// The value an answer's lines are ordered by, descending — measured on the 2026-10-13 probe's
    /// first lines (KR) and the features lake's 2026-10 snapshots (US). The change-rate list is
    /// asked `fid_prc_cls_code 1`: ordered by `prdy_ctrt`, the change against the previous close
    /// (2026-10-20 probe; `0` ordered by the rise from the day's low).
    pub const fn sort_key(self) -> &'static str {
        match self {
            RankList::Volume => "acml_vol",
            RankList::Fluct => "prdy_ctrt",
            RankList::Power => "tday_rltv",
            RankList::UsUp => "rate",
            RankList::UsAmount => "tamt",
        }
    }

    /// The `(from, to)` price parameters of its call, when it has them (`US_UP` does not).
    pub const fn price_keys(self) -> Option<(&'static str, &'static str)> {
        match self {
            RankList::Volume => Some(("FID_INPUT_PRICE_1", "FID_INPUT_PRICE_2")),
            RankList::Fluct | RankList::Power => Some(("fid_input_price_1", "fid_input_price_2")),
            RankList::UsAmount => Some(("PRC1", "PRC2")),
            RankList::UsUp => None,
        }
    }

    /// The price bands a full board is split by (module doc, "How deep"); none without price
    /// parameters.
    pub fn bands(self) -> &'static [(&'static str, &'static str)] {
        match (self.price_keys(), self.market()) {
            (None, _) => &[],
            (Some(_), MarketId::Kr) => &KR_PRICE_BANDS,
            (Some(_), MarketId::Us) => &US_PRICE_BANDS,
        }
    }

    /// The parameters of one board's call: [`RankList::params`], with band `band`'s prices when
    /// one is named (`None` = the base ask).
    pub fn band_params(self, board: &str, band: Option<usize>) -> Vec<(&'static str, String)> {
        let mut out = self.params(board);
        let chosen = band.and_then(|index| self.bands().get(index));
        if let (Some((from, to)), Some((from_key, to_key))) = (chosen, self.price_keys()) {
            for (key, value) in &mut out {
                if *key == from_key {
                    *value = (*from).to_string();
                } else if *key == to_key {
                    *value = (*to).to_string();
                }
            }
        }
        out
    }
}

/// The most calls a sweep of `lists` asks: each board's base and, when it fills its page, each
/// band (module doc, "How deep") — before [`RANK_CALLS_PER_SWEEP`] cuts.
pub fn max_calls_per_sweep(lists: &[RankList]) -> usize {
    lists
        .iter()
        .map(|list| list.boards().len() * (1 + list.bands().len()))
        .sum()
}

/// A band's name in errors and raw file names: `P<from>-<to>` (blank = open).
fn band_label(band: (&str, &str)) -> String {
    format!("P{}-{}", band.0, band.1)
}

/// What a line says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RankState {
    /// The line names an instrument.
    Ok,
    /// The line has no instrument code.
    Unreadable,
}

impl RankState {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            RankState::Ok => "OK",
            RankState::Unreadable => "UNREADABLE",
        }
    }

    fn from_code(code: &str) -> Result<RankState, StreamError> {
        match code {
            "OK" => Ok(RankState::Ok),
            "UNREADABLE" => Ok(RankState::Unreadable),
            other => Err(StreamError::RankRow {
                reason: format!("unknown state {other:?}"),
            }),
        }
    }
}

/// One committed ranking line, in the exact column order of `rank_snap.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankRow {
    /// Market code (`KR`).
    pub market: String,
    /// The answer's receipt; for a band's line, the board's base answer's (one snapshot per
    /// board and sweep — module doc, "How deep").
    pub ts_ns: i64,
    /// The list.
    pub list: RankList,
    /// The board asked (`0001`, `1001`).
    pub board: String,
    /// The line's position in the board's list, 1 = first (the base's lines, then the bands').
    pub rank: u32,
    /// The KRX short code; `None` when the line has none (`UNREADABLE`).
    pub instrument_id: Option<String>,
    /// The instrument's name, verbatim (module doc); `None` when absent or blank — as every value.
    pub name: Option<String>,
    /// The current price.
    pub price: Option<String>,
    /// The change from the previous close, percent.
    pub change_rate: Option<String>,
    /// The session's cumulative volume.
    pub cum_volume: Option<String>,
    /// The session's cumulative turnover, won.
    pub cum_turnover: Option<String>,
    /// The execution strength (the `POWER` list's).
    pub strength: Option<String>,
    /// `OK` with an instrument, `UNREADABLE` without one.
    pub state: RankState,
    /// For an `UNREADABLE` line, where the whole answer was kept
    /// ([`RankPoll::with_raw_dir`]: `<date>/<HHMMSS>-<board>-<list>[-P<from>-<to>].json` below
    /// it); `None` otherwise or when nothing was kept.
    pub raw_ref: Option<String>,
    /// When the line became knowable: the receipt; for a band's line, the board's last band
    /// answer's (its rank needs every band).
    pub pit_available_at_ns: i64,
    /// When this process received the answer (a band's line: as `pit_available_at_ns`).
    pub ingested_at_ns: i64,
    /// Always [`RANK_SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first commit, `+1` per correction appended over a published row.
    pub revision: u32,
}

impl RankRow {
    /// The commit key: `(list, board, ts_ns, rank, revision)`.
    pub fn key(&self) -> (RankList, String, i64, u32, u32) {
        (
            self.list,
            self.board.clone(),
            self.ts_ns,
            self.rank,
            self.revision,
        )
    }

    /// The `rank_snap.v1` row contract: KR, a named board and source, a rank from 1, the PIT order
    /// `ts <= available <= ingested`, every value absent or a non-blank trimmed string, and the
    /// state the instrument says.
    ///
    /// # Errors
    ///
    /// [`StreamError::RankRow`] naming the broken rule.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::RankRow {
                reason: format!(
                    "{} {} at {} rank {} revision {}: {reason}",
                    self.list.code(),
                    self.board,
                    self.ts_ns,
                    self.rank,
                    self.revision
                ),
            })
        };
        if MarketId::from_code(&self.market).ok() != Some(self.list.market()) {
            return refuse(format!(
                "{:?}: {} is a {} list",
                self.market,
                self.list.code(),
                self.list.market().code()
            ));
        }
        if self.board.trim().is_empty() || self.source_id.trim().is_empty() {
            return refuse("board and source must be named".to_string());
        }
        if self.rank == 0 {
            return refuse("ranks start at 1".to_string());
        }
        if self.ts_ns > self.pit_available_at_ns || self.pit_available_at_ns > self.ingested_at_ns {
            return refuse(format!(
                "clocks {} / {} / {} break ts <= available <= ingested",
                self.ts_ns, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        for value in [
            &self.raw_ref,
            &self.instrument_id,
            &self.name,
            &self.price,
            &self.change_rate,
            &self.cum_volume,
            &self.cum_turnover,
            &self.strength,
        ]
        .into_iter()
        .flatten()
        {
            if value.trim() != value || value.is_empty() {
                return refuse(format!("value {value:?} is not trimmed and non-blank"));
            }
        }
        let said = if self.instrument_id.is_some() {
            RankState::Ok
        } else {
            RankState::Unreadable
        };
        if said != self.state {
            return refuse(format!(
                "the instrument says {} and the row says {}",
                said.code(),
                self.state.code()
            ));
        }
        Ok(())
    }

    /// Whether two rows state the same line: everything but the delivery clocks. Destructured so a
    /// column added later fails to compile here.
    pub fn same_observation(&self, other: &RankRow) -> bool {
        let Self {
            market,
            ts_ns,
            list,
            board,
            rank,
            instrument_id,
            name,
            price,
            change_rate,
            cum_volume,
            cum_turnover,
            strength,
            state,
            raw_ref: _,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision,
        } = self;
        market == &other.market
            && ts_ns == &other.ts_ns
            && list == &other.list
            && board == &other.board
            && rank == &other.rank
            && instrument_id == &other.instrument_id
            && name == &other.name
            && price == &other.price
            && change_rate == &other.change_rate
            && cum_volume == &other.cum_volume
            && cum_turnover == &other.cum_turnover
            && strength == &other.strength
            && state == &other.state
            && source_id == &other.source_id
            && revision == &other.revision
    }
}

/// The trimmed non-blank text of `key` in `line` (a string or a number answered as one); `None`
/// for an empty key, an absent or blank value.
fn text_of(line: &Value, key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let text = match line.get(key)? {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The finite number `text` states (thousands commas dropped); `None` otherwise.
fn number_of(text: &str) -> Option<f64> {
    text.replace(',', "")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// Each line's sort key ([`RankList::sort_key`]), in line order — one per line, as
/// [`parse_rank_answer`] makes one row per line.
fn sort_keys(body: &Value, list: RankList) -> Vec<Option<f64>> {
    body.get(list.output_key())
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .map(|line| {
                    text_of(line, list.sort_key())
                        .as_deref()
                        .and_then(number_of)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a line's price lies outside `band` (inclusive ends, blank = open); an unreadable price
/// cannot be judged and is not counted.
fn outside_band(price: Option<&str>, band: (&str, &str)) -> bool {
    let Some(price) = price.and_then(number_of) else {
        return false;
    };
    let below = number_of(band.0).is_some_and(|from| price < from);
    let above = number_of(band.1).is_some_and(|to| price > to);
    below || above
}

/// The rows of one answer (module doc, "What a row says"): every line of `output`, in order. An
/// answer without an `output` list is no rows (the call's health counts it).
///
/// # Errors
///
/// A row that breaks the contract.
pub fn parse_rank_answer(
    body: &Value,
    list: RankList,
    board: &str,
    received_ns: i64,
) -> Result<Vec<RankRow>, StreamError> {
    let Some(lines) = body.get(list.output_key()).and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let [
        ticker,
        name,
        price,
        change_rate,
        cum_volume,
        cum_turnover,
        strength,
    ] = list.fields();
    let mut rows = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        // A US class share is `BRK/B` at KIS, `BRK.B` in the symbol master the runner reads.
        let instrument_id = text_of(line, ticker).map(|code| match list.market() {
            MarketId::Us => stock_provider::kis::symbols::from_kis_us(&code).into_owned(),
            MarketId::Kr => code,
        });
        let row = RankRow {
            market: list.market().code().to_string(),
            ts_ns: received_ns,
            list,
            board: board.to_string(),
            rank: u32::try_from(index + 1).map_err(|_| StreamError::RankRow {
                reason: format!("answer of {} lines", lines.len()),
            })?,
            state: if instrument_id.is_some() {
                RankState::Ok
            } else {
                RankState::Unreadable
            },
            instrument_id,
            name: text_of(line, name),
            price: text_of(line, price),
            change_rate: text_of(line, change_rate),
            cum_volume: text_of(line, cum_volume),
            cum_turnover: text_of(line, cum_turnover),
            strength: text_of(line, strength),
            raw_ref: None,
            pit_available_at_ns: received_ns,
            ingested_at_ns: received_ns,
            source_id: RANK_SOURCE_ID.to_string(),
            revision: 0,
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// The day's partition below the `rank_snap` dataset (module doc, "Layout").
///
/// # Errors
///
/// As [`quotes_partition`].
pub fn rank_partition(market: MarketId, date_iso: &str) -> Result<String, StreamError> {
    quotes_partition(market, date_iso, PARTITION_KEY, BUCKETS)
}

/// One partition's worth of rows, ready for [`RankWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankCommitUnit {
    /// Partition relative to the dataset ([`rank_partition`]).
    pub partition: String,
    /// New rows, sorted by the commit key.
    pub rows: Vec<RankRow>,
    /// Upstream provenance: the TRs and the session date.
    pub source_revisions: Vec<String>,
}

/// The sweep's rows as the day's unit (one partition a day).
///
/// # Errors
///
/// A partition that cannot be placed.
pub fn rank_commit_units(
    mut rows: Vec<RankRow>,
    session: &SessionSpec,
) -> Result<Vec<RankCommitUnit>, StreamError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let date = session.date_iso();
    let lists: BTreeSet<RankList> = rows.iter().map(|row| row.list).collect();
    let mut source_revisions: Vec<String> = lists
        .iter()
        .map(|list| format!("{RANK_SOURCE_ID}:{}:{date}", list.endpoint().1))
        .collect();
    source_revisions.push(stock_symbol::id_scheme_marker(
        stock_feed::IdScheme::Raw.code(),
    ));
    source_revisions.sort();
    rows.sort_by_key(RankRow::key);
    Ok(vec![RankCommitUnit {
        partition: rank_partition(session.market(), date)?,
        rows,
        source_revisions,
    }])
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a RankRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut list = Vec::with_capacity(count);
    let mut board = Vec::with_capacity(count);
    let mut rank = Vec::with_capacity(count);
    let mut instrument = Vec::with_capacity(count);
    let mut name = Vec::with_capacity(count);
    let mut price = Vec::with_capacity(count);
    let mut change = Vec::with_capacity(count);
    let mut volume = Vec::with_capacity(count);
    let mut turnover = Vec::with_capacity(count);
    let mut strength = Vec::with_capacity(count);
    let mut state = Vec::with_capacity(count);
    let mut raw_ref = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        list.push(row.list.code());
        board.push(row.board.clone());
        rank.push(row.rank);
        instrument.push(row.instrument_id.clone());
        name.push(row.name.clone());
        price.push(row.price.clone());
        change.push(row.change_rate.clone());
        volume.push(row.cum_volume.clone());
        turnover.push(row.cum_turnover.clone());
        strength.push(row.strength.clone());
        state.push(row.state.code());
        raw_ref.push(row.raw_ref.clone());
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(StringArray::from(list)),
        Arc::new(StringArray::from(board)),
        Arc::new(UInt32Array::from(rank)),
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(name)),
        Arc::new(StringArray::from(price)),
        Arc::new(StringArray::from(change)),
        Arc::new(StringArray::from(volume)),
        Arc::new(StringArray::from(turnover)),
        Arc::new(StringArray::from(strength)),
        Arc::new(StringArray::from(state)),
        Arc::new(StringArray::from(raw_ref)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(rank_snap_schema_v1()),
        columns,
    )?)
}

/// The rows of a committed batch, each checked against the row contract.
///
/// # Errors
///
/// A missing column, an unknown code, a row that breaks the contract.
pub fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<RankRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::RankRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let text = |array: &StringArray, index: usize| {
        (!array.is_null(index)).then(|| array.value(index).to_string())
    };
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let list = column::<StringArray>(batch, "list", "Utf8")?;
    let board = column::<StringArray>(batch, "board", "Utf8")?;
    let rank = column::<UInt32Array>(batch, "rank", "UInt32")?;
    let instrument = column::<StringArray>(batch, "instrument_id", "Utf8")?;
    let name = column::<StringArray>(batch, "name", "Utf8")?;
    let price = column::<StringArray>(batch, "price", "Utf8")?;
    let change = column::<StringArray>(batch, "change_rate", "Utf8")?;
    let volume = column::<StringArray>(batch, "cum_volume", "Utf8")?;
    let turnover = column::<StringArray>(batch, "cum_turnover", "Utf8")?;
    let strength = column::<StringArray>(batch, "strength", "Utf8")?;
    let state = column::<StringArray>(batch, "state", "Utf8")?;
    let raw_ref = column::<StringArray>(batch, "raw_ref", "Utf8")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = RankRow {
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            list: RankList::from_code(list.value(index))?,
            board: board.value(index).to_string(),
            rank: rank.value(index),
            instrument_id: text(instrument, index),
            name: text(name, index),
            price: text(price, index),
            change_rate: text(change, index),
            cum_volume: text(volume, index),
            cum_turnover: text(turnover, index),
            strength: text(strength, index),
            state: RankState::from_code(state.value(index))?,
            raw_ref: text(raw_ref, index),
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of a `rank_snap` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedRanks {
    /// Generation that was read.
    pub generation: u64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<RankRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a `rank_snap` partition. `Ok(None)` = nothing committed.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_ranks(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedRanks>, StreamError> {
    let partition_dir = layout::partition_dir(root, RANK_SNAP_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, RANK_SNAP_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(root, RANK_SNAP_DATASET, partition, outcome.generation)?;
    if manifest.schema_version() != RANK_SNAP_V1 {
        return Err(StreamError::RankRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {RANK_SNAP_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedRanks {
        generation: outcome.generation,
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

type RankKey = (RankList, String, i64, u32, u32);

#[derive(Debug, Default)]
struct RankPartition {
    generation: u64,
    rows: BTreeMap<RankKey, RankRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`RankCommitUnit`]s, holding the day's partition (the `ViWriter` rules: a snapshot
/// generation seeded from the committed one; a published row never overwritten — the same row
/// again is a no-op, a different one under its key is appended as the next revision).
#[derive(Debug)]
pub struct RankWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, RankPartition>,
    promotions: u64,
}

impl RankWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> RankWriter {
        RankWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
            promotions: 0,
        }
    }

    /// Rows appended as a new revision instead of overwriting a published one.
    pub const fn promotions(&self) -> u64 {
        self.promotions
    }

    /// Merges a unit into its partition and commits the whole partition.
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a partially readable committed generation, a lake failure.
    pub fn commit(&mut self, unit: &RankCommitUnit) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::RankRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        for row in &unit.rows {
            row.check()?;
            match state.rows.get(&row.key()) {
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                Some(existing) if existing.same_observation(row) => {}
                Some(_) => {
                    let next = state
                        .rows
                        .range(
                            (row.list, row.board.clone(), row.ts_ns, row.rank, 0)
                                ..=(row.list, row.board.clone(), row.ts_ns, row.rank, u32::MAX),
                        )
                        .map(|((_, _, _, _, revision), _)| *revision)
                        .next_back()
                        .map_or(row.revision, |top| top.saturating_add(1));
                    let promoted = RankRow {
                        revision: next,
                        ..row.clone()
                    };
                    self.promotions = self.promotions.saturating_add(1);
                    state.rows.insert(promoted.key(), promoted);
                }
            }
        }
        for revision in &unit.source_revisions {
            state.source_revisions.insert(revision.clone());
        }
        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: RANK_SNAP_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: RANK_SNAP_V1,
            key_columns: &RANK_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(manifest)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = RankPartition::default();
        if let Some(committed) = read_committed_ranks(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::RankRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); recover \
                         it before polling into it",
                        committed.generation,
                        committed.quarantined.len()
                    ),
                });
            }
            state.generation = committed.generation;
            state
                .source_revisions
                .extend(committed.source_revisions.iter().cloned());
            for row in committed.rows {
                state.rows.insert(row.key(), row);
            }
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}

// ── the poll ─────────────────────────────────────────────────────────────────

/// How deep one `(list, board)` was read in the last sweep (module doc, "How deep").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RankDepth {
    /// The list.
    pub list: RankList,
    /// The board asked (`0001`, `NAS`, …).
    pub board: String,
    /// Calls asked for it, base and bands, answered or failed.
    pub calls: u64,
    /// Lines written: the base's, then the bands' not already listed.
    pub lines: u64,
    /// Ranks `1..=exact_depth` are every name there is down to that line, in order.
    pub exact_depth: u64,
    /// Lines one answer holds ([`RankList::page_lines`]).
    pub page_lines: u64,
    /// Whether names past what was read may exist: a page that filled, a band not asked or failed,
    /// a base not answered — `causes` says which.
    pub truncated: bool,
    /// Why, each a code with its count where one applies: `COMPLETE` (the base did not fill its
    /// page — the whole board read), `SLICES_COMPLETE` (it did, and no band filled its own),
    /// `PAGE_CAP_NO_SLICE` (it did, and the list has no price parameter to split by),
    /// `BAND_AT_CAP:n` (bands whose page filled), `BUDGET:n` (bands [`RANK_CALLS_PER_SWEEP`] left
    /// unasked), `DEADLINE:n` (bands not asked past [`RANK_BAND_DEADLINE`]), `BAND_FAILED:n`,
    /// `OUTSIDE_BAND:n` (band lines priced outside the band asked — the
    /// filter not applied as read; the depth bound still holds), `KEY_UNORDERED` (the base is not
    /// ordered by a readable [`RankList::sort_key`] — nothing past it is called exact),
    /// `BASE_BUDGET` (the base not asked: no row), `BASE_DEADLINE` (as much, past the deadline —
    /// bases are asked first, so not expected), `BASE_FAILED` (no row), `NO_OUTPUT` (the base
    /// answer has no line list: no row).
    pub causes: Vec<String>,
}

/// The ranking poll's health, as the collector publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RankView {
    /// Sweeps run.
    pub sweeps: u64,
    /// Calls answered, this session.
    pub calls: u64,
    /// Calls that failed (no row written), this session.
    pub failed: u64,
    /// Answers without an `output` list, this session.
    pub empty: u64,
    /// Lines without an instrument code, this session.
    pub unreadable: u64,
    /// Lines the last sweep wrote.
    pub last_lines: u64,
    /// Calls the last sweep asked, answered or failed.
    pub last_calls: u64,
    /// The calls a sweep may make ([`RANK_CALLS_PER_SWEEP`] unless set).
    pub call_budget: u64,
    /// Duration of the last sweep, ms.
    pub last_sweep_ms: u64,
    /// Per `(list, board)`, how deep the last sweep read it.
    pub depth: Vec<RankDepth>,
    /// Up to five calls whose last attempt failed, with the error.
    pub errors: Vec<String>,
}

/// One call of a sweep.
enum Asked {
    /// Not asked: the sweep's budget was spent.
    Unasked,
    /// Not asked: the sweep ran past [`RANK_BAND_DEADLINE`].
    Late,
    /// Asked and failed (counted in the view).
    Failed,
    /// Answered at `received`.
    Answered { body: Value, received: i64 },
}

/// One `(list, board)`'s calls in a sweep: the base ask, then a band each when the base filled.
struct BoardAsks {
    list: RankList,
    board: &'static str,
    base: Asked,
    bands: Vec<Asked>,
}

impl BoardAsks {
    /// Whether the base answer filled its page.
    fn base_filled(&self) -> bool {
        match &self.base {
            Asked::Answered { body, .. } => body
                .get(self.list.output_key())
                .and_then(Value::as_array)
                .is_some_and(|lines| lines.len() >= self.list.page_lines()),
            Asked::Unasked | Asked::Late | Asked::Failed => false,
        }
    }

    /// Calls asked, answered or failed.
    fn calls(&self) -> u64 {
        std::iter::once(&self.base)
            .chain(&self.bands)
            .filter(|asked| !matches!(asked, Asked::Unasked | Asked::Late))
            .count() as u64
    }
}

/// One session's ranking poll (module doc).
#[derive(Debug)]
pub struct RankPoll {
    session: SessionSpec,
    lists: Vec<RankList>,
    /// Where an answer with an `UNREADABLE` line is kept whole ([`RankPoll::with_raw_dir`]).
    raw_dir: Option<PathBuf>,
    /// The calls one sweep may make.
    budget: usize,
    view: RankView,
    /// Per `(list, board, band)` (`None` = the base ask), the last call's error.
    last: BTreeMap<(RankList, String, Option<usize>), Option<String>>,
}

impl RankPoll {
    /// A poll of `session` asking `lists` (each on every board of [`RankList::boards`]), at most
    /// [`RANK_CALLS_PER_SWEEP`] calls a sweep.
    pub fn new(session: SessionSpec, lists: Vec<RankList>) -> RankPoll {
        RankPoll {
            session,
            lists,
            raw_dir: None,
            budget: RANK_CALLS_PER_SWEEP,
            view: RankView {
                call_budget: RANK_CALLS_PER_SWEEP as u64,
                ..RankView::default()
            },
            last: BTreeMap::new(),
        }
    }

    /// Keeps the whole answer of every call that had an `UNREADABLE` line under `dir`
    /// (`<date>/<HHMMSS>-<board>-<list>[-P<from>-<to>].json`, the receipt's KST time, the band's
    /// prices for a band's answer), and names it on those rows (`raw_ref`, relative to `dir`) —
    /// the collector's `logs/rank_raw` (lead 46 2026-10-13: the cause of an unreadable line must
    /// be findable; not in the lake).
    #[must_use]
    pub fn with_raw_dir(mut self, dir: PathBuf) -> RankPoll {
        self.raw_dir = Some(dir);
        self
    }

    /// Caps the calls one sweep makes, bases first (default [`RANK_CALLS_PER_SWEEP`]).
    #[must_use]
    pub fn with_call_budget(mut self, calls: usize) -> RankPoll {
        self.budget = calls;
        self.view.call_budget = calls as u64;
        self
    }

    /// The session.
    pub const fn session(&self) -> &SessionSpec {
        &self.session
    }

    /// Health so far.
    pub fn view(&self) -> &RankView {
        &self.view
    }

    /// One sweep (module doc, "How deep"): every list's base ask on every board, then a call per
    /// price band of each board whose base filled its page, within the call budget. A failed call
    /// is counted, no row, and the sweep goes on; a board whose base failed writes no row.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that breaks the contract.
    pub async fn sweep<A: QuoteApi>(
        &mut self,
        api: &mut A,
    ) -> Result<Vec<RankCommitUnit>, StreamError> {
        let started = api.now_ns()?;
        // A band's error is this sweep's: a band not asked again leaves none behind.
        self.last.retain(|(_, _, band), _| band.is_none());
        let mut left = self.budget;
        let mut boards: Vec<BoardAsks> = Vec::new();
        for list in self.lists.clone() {
            for &board in list.boards() {
                let base = if left == 0 {
                    Asked::Unasked
                } else {
                    left -= 1;
                    self.ask(api, list, board, None).await?
                };
                boards.push(BoardAsks {
                    list,
                    board,
                    base,
                    bands: Vec::new(),
                });
            }
        }
        let deadline_ns = i64::try_from(RANK_BAND_DEADLINE.as_nanos()).unwrap_or(i64::MAX);
        for held in &mut boards {
            if !held.base_filled() {
                continue;
            }
            for index in 0..held.list.bands().len() {
                let asked = if left == 0 {
                    Asked::Unasked
                } else if api.now_ns()?.saturating_sub(started) > deadline_ns {
                    Asked::Late
                } else {
                    left -= 1;
                    self.ask(api, held.list, held.board, Some(index)).await?
                };
                held.bands.push(asked);
            }
        }
        let mut rows = Vec::new();
        let mut depth = Vec::with_capacity(boards.len());
        for held in boards {
            let (mut lines, read) = self.assemble(held)?;
            rows.append(&mut lines);
            depth.push(read);
        }
        let ended = api.now_ns()?;
        self.view.sweeps += 1;
        self.view.last_lines = rows.len() as u64;
        self.view.last_calls = depth.iter().map(|read| read.calls).sum();
        self.view.depth = depth;
        self.view.last_sweep_ms =
            u64::try_from(ended.saturating_sub(started) / 1_000_000).unwrap_or(u64::MAX);
        self.view.errors = self
            .last
            .iter()
            .filter_map(|((list, board, band), last)| {
                let error = last.as_ref()?;
                Some(match (*band).and_then(|index| list.bands().get(index)) {
                    Some(&prices) => {
                        format!("{} {board} {}: {error}", list.code(), band_label(prices))
                    }
                    None => format!("{} {board}: {error}", list.code()),
                })
            })
            .take(5)
            .collect();
        rank_commit_units(rows, &self.session)
    }
}

impl RankPoll {
    /// One call: the base ask (`band` `None`) or a band's, counted in the view.
    async fn ask<A: QuoteApi>(
        &mut self,
        api: &mut A,
        list: RankList,
        board: &str,
        band: Option<usize>,
    ) -> Result<Asked, StreamError> {
        let (path, tr) = list.endpoint();
        let params = list.band_params(board, band);
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let key = (list, board.to_string(), band);
        match api.get(path, tr, &pairs).await {
            Ok(body) => {
                let received = api.now_ns()?;
                self.view.calls += 1;
                self.last.insert(key, None);
                Ok(Asked::Answered { body, received })
            }
            Err(error) => {
                self.view.failed += 1;
                self.last.insert(key, Some(error.to_string()));
                Ok(Asked::Failed)
            }
        }
    }

    /// One answer's rows at its receipt, an unreadable line's answer kept whole.
    fn read_answer(
        &mut self,
        body: &Value,
        list: RankList,
        board: &str,
        band: Option<usize>,
        received: i64,
    ) -> Result<Vec<RankRow>, StreamError> {
        let mut answer = parse_rank_answer(body, list, board, received)?;
        let unreadable = answer
            .iter()
            .filter(|row| row.state == RankState::Unreadable)
            .count();
        if unreadable > 0
            && let Some(error) = self.keep_raw(body, list, board, band, received, &mut answer)
        {
            self.last
                .insert((list, board.to_string(), band), Some(error));
        }
        if answer.is_empty() {
            self.view.empty += 1;
        }
        self.view.unreadable += unreadable as u64;
        Ok(answer)
    }

    /// One board's rows and depth (module doc, "How deep"): the base's lines as answered, then
    /// the bands' lines not already listed by their code, by the list's sort key, at the base's
    /// receipt and knowable once the last band answered.
    fn assemble(&mut self, held: BoardAsks) -> Result<(Vec<RankRow>, RankDepth), StreamError> {
        let calls = held.calls();
        let BoardAsks {
            list,
            board,
            base,
            bands,
        } = held;
        let page = list.page_lines();
        let mut depth = RankDepth {
            list,
            board: board.to_string(),
            calls,
            lines: 0,
            exact_depth: 0,
            page_lines: page as u64,
            truncated: true,
            causes: Vec::new(),
        };
        let (body, base_at) = match base {
            Asked::Unasked => {
                depth.causes.push("BASE_BUDGET".to_string());
                return Ok((Vec::new(), depth));
            }
            // Bases are asked before any deadline is read; named all the same.
            Asked::Late => {
                depth.causes.push("BASE_DEADLINE".to_string());
                return Ok((Vec::new(), depth));
            }
            Asked::Failed => {
                depth.causes.push("BASE_FAILED".to_string());
                return Ok((Vec::new(), depth));
            }
            Asked::Answered { body, received } => (body, received),
        };
        let mut rows = self.read_answer(&body, list, board, None, base_at)?;
        let base_lines = rows.len();
        depth.lines = base_lines as u64;
        depth.exact_depth = base_lines as u64;
        if body
            .get(list.output_key())
            .and_then(Value::as_array)
            .is_none()
        {
            depth.causes.push("NO_OUTPUT".to_string());
            return Ok((rows, depth));
        }
        if base_lines < page {
            depth.truncated = false;
            depth.causes.push("COMPLETE".to_string());
            return Ok((rows, depth));
        }
        let base_keys = sort_keys(&body, list);
        let ordered = base_keys.iter().all(Option::is_some)
            && base_keys.windows(2).all(|pair| pair[0] >= pair[1]);
        // Names a band did not show are at or below its floor; a band not read whole is covered
        // by the base's page, so its floor is the base's last key.
        let base_floor = base_keys.last().copied().flatten().unwrap_or(f64::INFINITY);
        let mut listed: BTreeSet<String> = rows
            .iter()
            .filter_map(|row| row.instrument_id.clone())
            .collect();
        let mut extras: Vec<(Option<f64>, RankRow)> = Vec::new();
        let mut floors: Vec<f64> = Vec::new();
        let (mut at_cap, mut unasked, mut late, mut failed, mut outside) =
            (0_usize, 0_usize, 0_usize, 0_usize, 0);
        let mut last_at = base_at;
        for (index, asked) in bands.into_iter().enumerate() {
            match asked {
                Asked::Unasked => {
                    unasked += 1;
                    floors.push(base_floor);
                }
                Asked::Late => {
                    late += 1;
                    floors.push(base_floor);
                }
                Asked::Failed => {
                    failed += 1;
                    floors.push(base_floor);
                }
                Asked::Answered { body, received } => {
                    last_at = last_at.max(received);
                    let lines = self.read_answer(&body, list, board, Some(index), received)?;
                    let keys = sort_keys(&body, list);
                    if let Some(&prices) = list.bands().get(index) {
                        outside += lines
                            .iter()
                            .filter(|row| outside_band(row.price.as_deref(), prices))
                            .count();
                    }
                    if lines.len() >= page {
                        at_cap += 1;
                        floors.push(keys.last().copied().flatten().unwrap_or(f64::INFINITY));
                    } else {
                        floors.push(f64::NEG_INFINITY);
                    }
                    for (row, key) in lines.into_iter().zip(keys) {
                        let again = row
                            .instrument_id
                            .as_ref()
                            .is_some_and(|code| !listed.insert(code.clone()));
                        if !again {
                            extras.push((key, row));
                        }
                    }
                }
            }
        }
        // Highest key first; a line without a readable key last, in answer order.
        extras.sort_by(|a, b| match (a.0, b.0) {
            (Some(x), Some(y)) => y.total_cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        let floor = if list.bands().is_empty() {
            base_floor
        } else {
            floors.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        };
        let exact_extras = if ordered {
            extras
                .iter()
                .take_while(|(key, _)| key.is_some_and(|key| key > floor))
                .count()
        } else {
            0
        };
        for (offset, (_, mut row)) in extras.into_iter().enumerate() {
            let rank = base_lines + offset + 1;
            row.rank = u32::try_from(rank).map_err(|_| StreamError::RankRow {
                reason: format!("a list of {rank} lines"),
            })?;
            row.ts_ns = base_at;
            row.pit_available_at_ns = last_at;
            row.ingested_at_ns = last_at;
            row.check()?;
            rows.push(row);
        }
        depth.lines = rows.len() as u64;
        depth.exact_depth = (base_lines + exact_extras) as u64;
        depth.truncated = !ordered || floor > f64::NEG_INFINITY;
        if !ordered {
            depth.causes.push("KEY_UNORDERED".to_string());
        }
        if list.bands().is_empty() {
            depth.causes.push("PAGE_CAP_NO_SLICE".to_string());
        }
        for (code, count) in [
            ("BAND_AT_CAP", at_cap),
            ("BUDGET", unasked),
            ("DEADLINE", late),
            ("BAND_FAILED", failed),
            ("OUTSIDE_BAND", outside),
        ] {
            if count > 0 {
                depth.causes.push(format!("{code}:{count}"));
            }
        }
        if !depth.truncated {
            depth.causes.push("SLICES_COMPLETE".to_string());
        }
        Ok((rows, depth))
    }

    /// Writes `body` below the raw directory and names it on `rows`' unreadable lines; a write
    /// that fails is the call's error in the view (returned), never fatal.
    fn keep_raw(
        &self,
        body: &Value,
        list: RankList,
        board: &str,
        band: Option<usize>,
        received_ns: i64,
        rows: &mut [RankRow],
    ) -> Option<String> {
        let dir = self.raw_dir.as_ref()?;
        let local = stock_data::calendar::local_datetime(
            received_ns,
            stock_data::calendar::market_tz(list.market()),
        );
        let suffix = band
            .and_then(|index| list.bands().get(index))
            .map(|&prices| format!("-{}", band_label(prices)))
            .unwrap_or_default();
        let relative = format!(
            "{}/{}-{board}-{}{suffix}.json",
            local.format("%Y-%m-%d"),
            local.format("%H%M%S"),
            list.code()
        );
        let path = dir.join(&relative);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, body.to_string()));
        match written {
            Ok(()) => {
                for row in rows
                    .iter_mut()
                    .filter(|row| row.state == RankState::Unreadable)
                {
                    row.raw_ref = Some(relative.clone());
                }
                None
            }
            Err(error) => Some(format!(
                "raw answer not kept at {}: {error}",
                path.display()
            )),
        }
    }
}

/// Runs the ranking poll of `poll`'s session until `shutdown` turns true or the regular session is
/// over: a sweep every [`RANK_POLL_PERIOD`] from the open, its rows and its health sent on `events`.
///
/// # Errors
///
/// A clock that cannot be read, a row that breaks the contract, or the collector gone; a failed
/// call is never fatal.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    mut poll: RankPoll,
    events: mpsc::Sender<TapeEvent>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let (open_ns, close_ns) = regular_hours(poll.session());
    loop {
        let now = api.now_ns()?;
        if now >= close_ns {
            return Ok(());
        }
        let started = tokio::time::Instant::now();
        if now >= open_ns {
            let units = {
                let sweep = poll.sweep(&mut api);
                tokio::pin!(sweep);
                tokio::select! {
                    units = &mut sweep => units?,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return Ok(());
                        }
                        sweep.await?
                    }
                }
            };
            if !units.is_empty() {
                events
                    .send(TapeEvent::Ranks(units))
                    .await
                    .map_err(|_| StreamError::EventChannelClosed)?;
            }
            events
                .send(TapeEvent::RanksView(poll.view().clone()))
                .await
                .map_err(|_| StreamError::EventChannelClosed)?;
        }
        let wait = if now < open_ns {
            Duration::from_nanos(u64::try_from(open_ns - now).unwrap_or(0))
        } else {
            RANK_POLL_PERIOD.saturating_sub(started.elapsed())
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer() -> Value {
        json!({
            "rt_cd": "0",
            "output": [
                {"mksc_shrn_iscd": "252670", "hts_kor_isnm": "KODEX 200선물인버스2X", "stck_prpr": "2190",
                 "prdy_ctrt": "-1.35", "acml_vol": "98765432", "acml_tr_pbmn": " 21630000000 "},
                {"mksc_shrn_iscd": " ", "hts_kor_isnm": "?"},
                {"mksc_shrn_iscd": "005930", "stck_prpr": 61200, "prdy_ctrt": ""},
            ]
        })
    }

    #[test]
    fn every_line_is_a_row_in_order_with_its_values_verbatim() {
        let rows = parse_rank_answer(&answer(), RankList::Volume, "0001", 1_000).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows.iter().map(|r| r.rank).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        let first = &rows[0];
        assert_eq!(first.instrument_id.as_deref(), Some("252670"));
        assert_eq!(first.state, RankState::Ok);
        assert_eq!(
            first.cum_turnover.as_deref(),
            Some("21630000000"),
            "trimmed"
        );
        assert_eq!(first.change_rate.as_deref(), Some("-1.35"));
        assert_eq!(first.strength, None, "the volume list states no strength");
        // A line without a code is still a row, unreadable — never dropped, never a 0.
        assert_eq!(rows[1].instrument_id, None);
        assert_eq!(rows[1].state, RankState::Unreadable);
        assert_eq!(rows[1].price, None);
        // A number answered as a number is its text; a blank value is absent.
        assert_eq!(rows[2].price.as_deref(), Some("61200"));
        assert_eq!(rows[2].change_rate, None);
        assert!(
            rows.iter()
                .all(|r| r.board == "0001" && r.list == RankList::Volume)
        );
    }

    #[test]
    fn an_answer_without_lines_is_no_rows() {
        assert!(
            parse_rank_answer(&json!({"rt_cd": "1"}), RankList::Fluct, "1001", 5)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn the_row_contract_refuses_what_a_reader_would_misread() {
        let mut row =
            parse_rank_answer(&answer(), RankList::Volume, "0001", 1_000).unwrap()[0].clone();
        assert!(row.check().is_ok());
        row.state = RankState::Unreadable;
        assert!(row.check().is_err(), "a named instrument is OK");
        row.state = RankState::Ok;
        row.rank = 0;
        assert!(row.check().is_err());
        row.rank = 1;
        row.price = Some(" 1".into());
        assert!(row.check().is_err());
        row.price = None;
        row.pit_available_at_ns = 999;
        assert!(row.check().is_err());
    }

    #[test]
    fn the_lists_ask_each_board_with_their_own_parameter_case() {
        let volume = RankList::Volume.params("1001");
        assert!(volume.contains(&("FID_INPUT_ISCD", "1001".to_string())));
        let fluct = RankList::Fluct.params("0001");
        assert!(fluct.contains(&("fid_input_iscd", "0001".to_string())));
        assert_eq!(RankList::Volume.ticker_key(), "mksc_shrn_iscd");
        assert_eq!(RankList::Fluct.ticker_key(), "stck_shrn_iscd");
        for list in [RankList::Volume, RankList::Fluct, RankList::Power] {
            assert_eq!(RankList::from_code(list.code()).unwrap(), list);
        }
    }

    #[test]
    fn a_band_sets_the_lists_own_price_parameters_and_the_calls_are_counted() {
        let base = RankList::Volume.band_params("0001", None);
        assert!(base.contains(&("FID_INPUT_PRICE_1", String::new())));
        assert!(base.contains(&("FID_INPUT_PRICE_2", String::new())));
        let second = RankList::Volume.band_params("0001", Some(1));
        assert!(second.contains(&("FID_INPUT_PRICE_1", "2000".to_string())));
        assert!(second.contains(&("FID_INPUT_PRICE_2", "5000".to_string())));
        assert_eq!(second.len(), base.len(), "set in place, never added");
        let fluct = RankList::Fluct.band_params("1001", Some(5));
        assert!(fluct.contains(&("fid_input_price_1", "50000".to_string())));
        assert!(fluct.contains(&("fid_input_price_2", String::new())));
        let us = RankList::UsAmount.band_params("NAS", Some(0));
        assert!(us.contains(&("PRC2", "5".to_string())));
        assert!(RankList::UsUp.bands().is_empty(), "no price parameter");
        assert_eq!(
            RankList::UsUp.band_params("NAS", Some(0)),
            RankList::UsUp.params("NAS")
        );
        // Before: a call per list and board (KR 4, US 6 a minute); now at most with every band.
        assert_eq!(
            max_calls_per_sweep(&[RankList::Volume, RankList::Fluct]),
            28
        );
        assert_eq!(
            max_calls_per_sweep(&[RankList::UsUp, RankList::UsAmount]),
            18
        );
        assert_eq!(
            max_calls_per_sweep(&[RankList::Volume, RankList::Fluct, RankList::Power]),
            42
        );
        assert!(max_calls_per_sweep(&[RankList::Volume, RankList::Fluct]) <= RANK_CALLS_PER_SWEEP);
        assert_eq!(band_label(KR_PRICE_BANDS[0]), "P-2000");
        assert!(outside_band(Some("1999"), ("2000", "5000")));
        assert!(!outside_band(Some("5000"), ("2000", "5000")), "inclusive");
        assert!(!outside_band(Some("70000"), ("50000", "")), "open above");
        assert!(!outside_band(None, ("2000", "5000")), "not judged");
    }
}
