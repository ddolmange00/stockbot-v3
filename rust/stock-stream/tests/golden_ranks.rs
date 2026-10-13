//! Golden: the KRX ranking poll (`stock_stream::ranks`) against a scripted quote API — no socket,
//! no credential, no KIS endpoint.
//!
//! What is pinned: a sweep asks every named list once per board with the list's own parameter set
//! (the legacy client's, `rt_cd=0` 2026-07-22) and a failed call writes no row; every answer line
//! is a row at its receipt, ranked by its position, its values verbatim and a line without a code
//! `UNREADABLE`; the day is one partition; and the rows commit as snapshots a restarted writer
//! continues (a published row is never overwritten). Depth (lead 46 2026-10-13, C1-4): a base that
//! fills its page is read on through the list's price bands within the call budget, the bands'
//! new names ranked after the base by the list's sort key, and each board's exact depth,
//! truncation and causes stated in the view.
//!
//! The KR answer lines are of the shape the 2026-10-13 probe received
//! (`scripts/ops/data_jobs/probe_kr_rank.py`): the scripted lines carry each list's whole measured
//! field set, and `fixtures/probe_kr_rank_20261013.json` keeps the probe's first lines verbatim, of
//! which every name of [`LIST_FIELDS`] is read.

mod common;

use std::collections::VecDeque;

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::ranks::{
    BOARDS, LIST_FIELDS, RANK_SNAP_DATASET, RankCommitUnit, RankList, RankPoll, RankRow, RankState,
    RankView, RankWriter, parse_rank_answer, rank_commit_units, rank_partition,
    read_committed_ranks,
};
use stock_stream::rest::RestStats;
use stock_stream::tape::QuoteApi;

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

type Call = (String, String, Vec<(String, String)>);

/// A row as the sweep test compares it: list, board, rank, code, state, receipt.
type Line<'a> = (RankList, &'a str, u32, Option<&'a str>, RankState, i64);

/// Answers in order (an `Err` is a failed call); the clock advances `step` a call.
struct Scripted {
    answers: VecDeque<Result<Value, StreamError>>,
    now: i64,
    step: i64,
    calls: Vec<Call>,
}

impl QuoteApi for Scripted {
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        self.calls.push((
            path.to_string(),
            tr_id.to_string(),
            params
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ));
        self.now += self.step;
        let answer = self.answers.pop_front().unwrap_or_else(|| {
            Err(StreamError::Rest {
                reason: "nothing scripted".to_string(),
            })
        });
        std::future::ready(answer)
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        Ok(self.now)
    }

    fn stats(&self) -> RestStats {
        RestStats::default()
    }
}

fn kr_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session")
}

const PROBE: &str = include_str!("fixtures/probe_kr_rank_20261013.json");

/// A volume-rank answer of `codes` (an empty code = a line without one): the probe's first
/// KOSPI line's fields and values, under each code.
fn volume_answer(codes: &[&str]) -> Value {
    let lines: Vec<Value> = codes
        .iter()
        .enumerate()
        .map(|(i, code)| {
            json!({
                "hts_kor_isnm": "금호전기",
                "mksc_shrn_iscd": code,
                "data_rank": (i + 1).to_string(),
                "stck_prpr": "13770",
                "prdy_vrss_sign": "2",
                "prdy_vrss": "2700",
                "prdy_ctrt": "24.39",
                "acml_vol": "12090993",
                "prdy_vol": "12690836",
                "lstn_stcn": "12626599",
                "avrg_vol": "12090993",
                "n_befr_clpr_vrss_prpr_rate": "24.39",
                "vol_inrt": "95.27",
                "vol_tnrt": "95.76",
                "nday_vol_tnrt": "95.76",
                "avrg_tr_pbmn": "148853630265",
                "tr_pbmn_tnrt": "85.61",
                "nday_tr_pbmn_tnrt": "85.61",
                "acml_tr_pbmn": "148853630265",
            })
        })
        .collect();
    json!({"rt_cd": "0", "msg_cd": "MCA00000", "output": lines})
}

/// A change-rate answer of `codes`: the probe's first KOSPI line's fields and values.
fn fluct_answer(codes: &[&str]) -> Value {
    let lines: Vec<Value> = codes
        .iter()
        .enumerate()
        .map(|(i, code)| {
            json!({
                "stck_shrn_iscd": code,
                "data_rank": (i + 1).to_string(),
                "hts_kor_isnm": "에이엔피",
                "stck_prpr": "256",
                "prdy_vrss": "59",
                "prdy_vrss_sign": "1",
                "prdy_ctrt": "29.95",
                "acml_vol": "2540148",
                "stck_hgpr": "256",
                "hgpr_hour": "091430",
                "acml_hgpr_date": "20261013",
                "stck_lwpr": "197",
                "lwpr_hour": "090122",
                "acml_lwpr_date": "20261013",
                "lwpr_vrss_prpr_rate": "29.95",
                "dsgt_date_clpr_vrss_prpr_rate": "29.95",
                "cnnt_ascn_dynu": "1",
                "hgpr_vrss_prpr_rate": "0.00",
                "cnnt_down_dynu": "1",
                "oprc_vrss_prpr_sign": "2",
                "oprc_vrss_prpr": "0",
                "oprc_vrss_prpr_rate": "0.00",
                "prd_rsfl": "0",
                "prd_rsfl_rate": "0.00",
            })
        })
        .collect();
    json!({"rt_cd": "0", "msg_cd": "MCA00000", "output": lines})
}

/// Every KR answer the probe kept reads whole: each line a row of its code at its position, each
/// named field the line's text, each empty slot of [`LIST_FIELDS`] a value the list's answers do
/// not carry — and every name of [`LIST_FIELDS`] is in the probe's field set of that list.
#[test]
fn the_probes_answers_fill_every_named_field() {
    let probe: Value = serde_json::from_str(PROBE).expect("the fixture parses");
    let answers = probe["answers"].as_array().expect("answers");
    let mut lists = Vec::new();
    for kept in answers {
        let list = RankList::from_code(kept["list"].as_str().expect("list")).expect("a KR list");
        let board = kept["board"].as_str().expect("board");
        let carried: Vec<&str> = kept["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .map(|name| name.as_str().expect("a name"))
            .collect();
        let fields = list.fields();
        for name in fields.iter().filter(|name| !name.is_empty()) {
            assert!(
                carried.contains(name),
                "{list:?} {board}: {name} not answered"
            );
        }
        let rows = parse_rank_answer(&kept["answer"], list, board, T0).expect("rows");
        let lines = kept["answer"]["output"].as_array().expect("lines");
        assert_eq!(rows.len(), lines.len());
        for (row, line) in rows.iter().zip(lines) {
            let text = |slot: usize| -> Option<String> {
                (!fields[slot].is_empty())
                    .then(|| line[fields[slot]].as_str().expect("text").to_string())
            };
            assert_eq!(row.state, RankState::Ok, "{list:?} {board}");
            assert_eq!(
                row.rank.to_string(),
                line["data_rank"].as_str().expect("data_rank")
            );
            assert_eq!(
                (
                    row.instrument_id.clone(),
                    row.name.clone(),
                    row.price.clone(),
                    row.change_rate.clone(),
                    row.cum_volume.clone(),
                    row.cum_turnover.clone(),
                    row.strength.clone(),
                ),
                (
                    text(0),
                    text(1),
                    text(2),
                    text(3),
                    text(4),
                    text(5),
                    text(6)
                ),
                "{list:?} {board} rank {}",
                row.rank
            );
        }
        lists.push((list, board.to_string()));
    }
    let kr = LIST_FIELDS
        .iter()
        .filter(|(list, _)| list.market() == MarketId::Kr)
        .count();
    assert_eq!(
        lists.len(),
        kr * BOARDS.len(),
        "every KR list on both boards"
    );
}

/// One sweep asks each list once per board, in order, with the list's own parameter set; a
/// failed call is counted, writes no row, and the sweep goes on; the day is one unit.
#[tokio::test]
async fn a_sweep_asks_every_list_on_every_board_and_a_failed_call_writes_no_row() {
    let mut api = Scripted {
        answers: VecDeque::from([
            Ok(volume_answer(&["005930", "000660"])),
            Ok(volume_answer(&["247540", ""])),
            Err(StreamError::Rest {
                reason: "FHPST01700000: HTTP 500 rt_cd=- msg_cd=-".into(),
            }),
            Ok(fluct_answer(&["196170"])),
        ]),
        now: T0,
        step: SECOND / 10,
        calls: Vec::new(),
    };
    let mut poll = RankPoll::new(kr_session(), vec![RankList::Volume, RankList::Fluct]);
    let units = poll.sweep(&mut api).await.expect("sweep");

    let asked: Vec<(&str, &str, &str)> = api
        .calls
        .iter()
        .map(|(path, tr, params)| {
            let board = params
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("FID_INPUT_ISCD"))
                .map(|(_, value)| value.as_str())
                .expect("a board");
            (path.as_str(), tr.as_str(), board)
        })
        .collect();
    assert_eq!(
        asked,
        [
            (
                "/uapi/domestic-stock/v1/quotations/volume-rank",
                "FHPST01710000",
                "0001"
            ),
            (
                "/uapi/domestic-stock/v1/quotations/volume-rank",
                "FHPST01710000",
                "1001"
            ),
            (
                "/uapi/domestic-stock/v1/ranking/fluctuation",
                "FHPST01700000",
                "0001"
            ),
            (
                "/uapi/domestic-stock/v1/ranking/fluctuation",
                "FHPST01700000",
                "1001"
            ),
        ]
    );
    assert_eq!(BOARDS, ["0001", "1001"]);
    // The volume list's measured set (upper case), the change-rate list's (lower case).
    let volume = &api.calls[0].2;
    for pair in [
        ("FID_COND_MRKT_DIV_CODE", "J"),
        ("FID_COND_SCR_DIV_CODE", "20171"),
        ("FID_TRGT_CLS_CODE", "111111111"),
        ("FID_TRGT_EXLS_CLS_CODE", "000000"),
    ] {
        assert!(
            volume.contains(&(pair.0.to_string(), pair.1.to_string())),
            "{pair:?}"
        );
    }
    assert!(
        api.calls[2]
            .2
            .contains(&("fid_cond_scr_div_code".to_string(), "20170".to_string()))
    );

    assert_eq!(units.len(), 1, "the day is one partition");
    let unit = &units[0];
    assert_eq!(
        unit.partition,
        rank_partition(MarketId::Kr, "2026-09-28").expect("partition")
    );
    assert!(
        unit.partition
            .starts_with("market=KR/tf=S1/date=2026-09-28/bucket=")
    );
    let rows: Vec<Line<'_>> = unit
        .rows
        .iter()
        .map(|row| {
            (
                row.list,
                row.board.as_str(),
                row.rank,
                row.instrument_id.as_deref(),
                row.state,
                row.ts_ns,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                RankList::Volume,
                "0001",
                1,
                Some("005930"),
                RankState::Ok,
                T0 + SECOND / 10
            ),
            (
                RankList::Volume,
                "0001",
                2,
                Some("000660"),
                RankState::Ok,
                T0 + SECOND / 10
            ),
            (
                RankList::Volume,
                "1001",
                1,
                Some("247540"),
                RankState::Ok,
                T0 + 2 * SECOND / 10
            ),
            (
                RankList::Volume,
                "1001",
                2,
                None,
                RankState::Unreadable,
                T0 + 2 * SECOND / 10
            ),
            (
                RankList::Fluct,
                "1001",
                1,
                Some("196170"),
                RankState::Ok,
                T0 + 4 * SECOND / 10
            ),
        ],
        "the failed KOSPI change-rate call has no row; the line without a code is a row"
    );
    assert!(
        unit.source_revisions
            .iter()
            .any(|revision| revision.ends_with(":FHPST01700000:2026-09-28"))
    );
    let view = poll.view();
    assert_eq!(
        (
            view.sweeps,
            view.calls,
            view.failed,
            view.unreadable,
            view.last_lines
        ),
        (1, 3, 1, 1, 5)
    );
    assert_eq!(view.errors.len(), 1);
    assert!(view.errors[0].starts_with("FLUCT 0001: "));
}

/// The values are the answer's text: trimmed, a number answered as a number its text, a blank or
/// absent value `None` — never a `0`.
#[test]
fn the_values_are_the_answers_text_and_absent_is_none() {
    let answer = json!({"output": [
        {"mksc_shrn_iscd": " 005930 ", "stck_prpr": 61200, "prdy_ctrt": "", "acml_vol": " 77 "},
    ]});
    let rows = parse_rank_answer(&answer, RankList::Volume, "0001", T0).expect("rows");
    let row = &rows[0];
    assert_eq!(row.instrument_id.as_deref(), Some("005930"));
    assert_eq!(row.price.as_deref(), Some("61200"));
    assert_eq!(row.change_rate, None);
    assert_eq!(row.cum_volume.as_deref(), Some("77"));
    assert_eq!(row.cum_turnover, None);
    assert_eq!(row.name, None);
    assert_eq!((row.pit_available_at_ns, row.ingested_at_ns), (T0, T0));
    assert!(
        parse_rank_answer(&json!({"rt_cd": "0"}), RankList::Fluct, "1001", T0)
            .expect("no lines")
            .is_empty()
    );
}

fn units(rows: Vec<RankRow>) -> Vec<RankCommitUnit> {
    rank_commit_units(rows, &kr_session()).expect("units")
}

fn volume_rows(codes: &[&str], at: i64) -> Vec<RankRow> {
    parse_rank_answer(&volume_answer(codes), RankList::Volume, "0001", at).expect("rows")
}

/// A generation is the whole day: a second commit keeps the first's rows, a restarted writer
/// continues from the committed generation, the same rows again are a no-op, and a different line
/// under a published key is appended as the next revision.
#[test]
fn rows_commit_as_snapshots_and_a_restarted_writer_continues() {
    let root = common::TempRoot::new("ranks");
    let mut writer = RankWriter::new(root.path(), "ranks-test");
    for unit in units(volume_rows(&["005930", "000660"], T0)) {
        writer.commit(&unit).expect("commit");
    }
    for unit in units(volume_rows(&["000660", ""], T0 + 60 * SECOND)) {
        writer.commit(&unit).expect("commit");
    }
    let partition = rank_partition(MarketId::Kr, "2026-09-28").expect("partition");
    let read = |root: &std::path::Path| {
        read_committed_ranks(root, &partition)
            .expect("read")
            .expect("committed")
    };
    let first = read(root.path());
    assert_eq!(first.rows.len(), 4);
    assert!(first.quarantined.is_empty());

    let mut restarted = RankWriter::new(root.path(), "ranks-test-2");
    for unit in units(volume_rows(&["000660", ""], T0 + 60 * SECOND)) {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(
        restarted.promotions(),
        0,
        "the same rows again change nothing"
    );
    for unit in units(volume_rows(&["035720", ""], T0 + 60 * SECOND)) {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(
        restarted.promotions(),
        1,
        "rank 1 at T0+60 s said another code"
    );
    let last = read(root.path());
    assert_eq!(
        last.rows
            .iter()
            .map(|row| (
                row.ts_ns,
                row.rank,
                row.instrument_id.as_deref(),
                row.revision
            ))
            .collect::<Vec<_>>(),
        [
            (T0, 1, Some("005930"), 0),
            (T0, 2, Some("000660"), 0),
            (T0 + 60 * SECOND, 1, Some("000660"), 0),
            (T0 + 60 * SECOND, 1, Some("035720"), 1),
            (T0 + 60 * SECOND, 2, None, 0),
        ]
    );
    assert!(
        root.path()
            .join(RANK_SNAP_DATASET)
            .join(&partition)
            .is_dir()
    );
    for row in &last.rows {
        assert_eq!(
            row.cum_turnover.as_deref(),
            Some("148853630265"),
            "verbatim through the lake"
        );
    }
}

/// An answer with an unreadable line is kept whole below the raw directory, named on that line
/// only (lead 46 2026-10-13: the cause of an unreadable line is findable, not in the lake).
#[tokio::test]
async fn an_unreadable_answer_is_kept_whole_and_named_on_its_line() {
    let root = common::TempRoot::new("ranks-raw");
    let mut api = Scripted {
        answers: VecDeque::from([
            Ok(volume_answer(&["005930", ""])),
            Ok(volume_answer(&["000660"])),
        ]),
        now: T0,
        step: SECOND / 10,
        calls: Vec::new(),
    };
    let mut poll =
        RankPoll::new(kr_session(), vec![RankList::Volume]).with_raw_dir(root.path().to_path_buf());
    let units = poll.sweep(&mut api).await.expect("sweep");
    let rows = &units[0].rows;
    let kept: Vec<Option<&str>> = rows.iter().map(|row| row.raw_ref.as_deref()).collect();
    assert_eq!(
        kept,
        [None, Some("2026-09-28/100000-0001-VOLUME.json"), None],
        "the 0001 answer's unreadable line names the file; the readable lines and the 1001 answer none"
    );
    let raw = std::fs::read_to_string(root.path().join("2026-09-28/100000-0001-VOLUME.json"))
        .expect("kept");
    assert_eq!(
        serde_json::from_str::<Value>(&raw).expect("json"),
        volume_answer(&["005930", ""])
    );
}

/// The US lists (`US_UP` `HHDFS76290000`, `US_AMOUNT` `HHDFS76320010`): lines in `output2`, the
/// ticker `symb` in the symbol master's spelling (`BRK/B` → `BRK.B`), the row's market US, the
/// exchange asked as `EXCD` — the shape of the 2026-10 answers in the features lake.
#[test]
fn a_us_answer_reads_output2_and_the_masters_spelling() {
    let answer = json!({"rt_cd": "0", "output2": [
        {"symb": "NVDA", "name": "NVIDIA", "last": "181.2", "rate": "4.51", "tvol": "1234567", "tamt": "223700000"},
        {"symb": "BRK/B", "last": "470.1", "rate": "0.3"},
    ]});
    let rows = parse_rank_answer(&answer, RankList::UsAmount, "NYS", T0).expect("rows");
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|row| row.market == "US" && row.board == "NYS")
    );
    assert_eq!(rows[0].cum_turnover.as_deref(), Some("223700000"));
    assert_eq!(rows[1].instrument_id.as_deref(), Some("BRK.B"));
    assert!(
        RankList::UsUp
            .params("NAS")
            .contains(&("EXCD", "NAS".to_string()))
    );
    assert_eq!(RankList::UsUp.boards(), ["NAS", "NYS", "AMS"]);
    assert_eq!(
        RankList::from_code("US_AMOUNT").expect("code"),
        RankList::UsAmount
    );
}

// ── depth: the price bands past a full page (lead 46 2026-10-13, C1-4) ───────

/// A volume-rank line: code, cumulative volume (the list's sort key), price.
fn volume_line(code: &str, volume: u64, price: &str) -> Value {
    json!({
        "mksc_shrn_iscd": code,
        "hts_kor_isnm": "종목",
        "stck_prpr": price,
        "prdy_ctrt": "1.00",
        "acml_vol": volume.to_string(),
        "acml_tr_pbmn": "1000000",
    })
}

/// A KR answer of `lines`.
fn kr_page(lines: Vec<Value>) -> Result<Value, StreamError> {
    Ok(json!({"rt_cd": "0", "msg_cd": "MCA00000", "output": lines}))
}

/// `count` lines `<prefix>00…`, volumes falling by one from `top`, all at `price`.
fn volume_run(prefix: &str, count: u64, top: u64, price: &str) -> Vec<Value> {
    (0..count)
        .map(|i| volume_line(&format!("{prefix}{i:02}"), top - i, price))
        .collect()
}

/// The parameter `key` of call `index`.
fn param<'a>(api: &'a Scripted, index: usize, key: &str) -> &'a str {
    api.calls[index]
        .2
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
        .unwrap_or_else(|| panic!("call {index} has no {key}"))
}

/// A row as the depth tests compare it: rank, code, snapshot instant, knowable instant.
type Ranked<'a> = (u32, &'a str, i64, i64);

fn ranked<'a>(rows: &'a [RankRow], board: &str) -> Vec<Ranked<'a>> {
    rows.iter()
        .filter(|row| row.board == board)
        .map(|row| {
            (
                row.rank,
                row.instrument_id.as_deref().expect("a code"),
                row.ts_ns,
                row.pit_available_at_ns,
            )
        })
        .collect()
}

/// A board's depth as the tests compare it: board, calls, lines, exact depth, page, truncated,
/// causes.
type Depth<'a> = (&'a str, u64, u64, u64, u64, bool, Vec<&'a str>);

fn depth_of(view: &RankView) -> Vec<Depth<'_>> {
    view.depth
        .iter()
        .map(|read| {
            (
                read.board.as_str(),
                read.calls,
                read.lines,
                read.exact_depth,
                read.page_lines,
                read.truncated,
                read.causes.iter().map(String::as_str).collect(),
            )
        })
        .collect()
}

/// A base that fills its 30-line page is read on through every price band: ranks 1–30 stay the
/// base's own lines; the bands' names not already listed follow by volume, at the base's receipt,
/// knowable at the last band's. The depth is stated per board: a band whose page filled or whose
/// call failed bounds what is exact; a board whose bands all ended short is read whole.
#[tokio::test]
async fn a_full_page_is_read_on_by_price_band_and_its_depth_stated() {
    let mut band_1 = volume_run("K", 25, 1000, "3000");
    band_1.extend((0..5).map(|i| volume_line(&format!("B{i}"), 970 - i, "3000")));
    let mut api = Scripted {
        answers: VecDeque::from([
            // Bases: both boards fill the page.
            kr_page(volume_run("K", 30, 1000, "3000")),
            kr_page(volume_run("M", 30, 2000, "3000")),
            // 0001's bands, in KR_PRICE_BANDS order.
            kr_page(vec![
                volume_line("A0", 960, "1500"),
                volume_line("A1", 950, "1500"),
                volume_line("A2", 940, "1500"),
            ]),
            kr_page(band_1),
            Err(StreamError::Rest {
                reason: "FHPST01710000: HTTP 500 rt_cd=- msg_cd=-".into(),
            }),
            kr_page(vec![volume_line("C0", 500, "15000")]),
            kr_page(Vec::new()),
            kr_page(vec![volume_line("D0", 400, "1000")]),
            // 1001's bands: every one ends short of the page.
            kr_page(vec![
                volume_line("N0", 1500, "1000"),
                volume_line("M00", 2000, "1000"),
            ]),
            kr_page(volume_run("M", 29, 2000, "3000")),
            kr_page(Vec::new()),
            kr_page(Vec::new()),
            kr_page(Vec::new()),
            kr_page(Vec::new()),
        ]),
        now: T0,
        step: SECOND / 10,
        calls: Vec::new(),
    };
    let mut poll = RankPoll::new(kr_session(), vec![RankList::Volume]);
    let units = poll.sweep(&mut api).await.expect("sweep");

    // Bases first, then each full board's bands with the band's prices.
    assert_eq!(api.calls.len(), 14);
    let boards: Vec<&str> = (0..14)
        .map(|index| param(&api, index, "FID_INPUT_ISCD"))
        .collect();
    assert_eq!(
        boards,
        [
            "0001", "1001", "0001", "0001", "0001", "0001", "0001", "0001", "1001", "1001", "1001",
            "1001", "1001", "1001"
        ]
    );
    let prices: Vec<(&str, &str)> = (0..8)
        .map(|index| {
            (
                param(&api, index, "FID_INPUT_PRICE_1"),
                param(&api, index, "FID_INPUT_PRICE_2"),
            )
        })
        .collect();
    assert_eq!(
        prices,
        [
            ("", ""),
            ("", ""),
            ("", "2000"),
            ("2000", "5000"),
            ("5000", "10000"),
            ("10000", "20000"),
            ("20000", "50000"),
            ("50000", ""),
        ]
    );

    let rows = &units[0].rows;
    let kospi = ranked(rows, "0001");
    assert_eq!(kospi.len(), 40, "30 + the bands' 10 new names");
    let base: Vec<String> = (0..30).map(|i| format!("K{i:02}")).collect();
    for (index, (line, code)) in kospi.iter().zip(&base).enumerate() {
        assert_eq!(
            *line,
            (
                u32::try_from(index + 1).expect("rank"),
                code.as_str(),
                T0 + SECOND / 10,
                T0 + SECOND / 10
            ),
            "the base's lines as answered"
        );
    }
    let at = T0 + SECOND / 10;
    let known = T0 + 8 * SECOND / 10;
    assert_eq!(
        kospi[30..],
        [
            (31, "B0", at, known),
            (32, "B1", at, known),
            (33, "B2", at, known),
            (34, "B3", at, known),
            (35, "B4", at, known),
            (36, "A0", at, known),
            (37, "A1", at, known),
            (38, "A2", at, known),
            (39, "C0", at, known),
            (40, "D0", at, known),
        ],
        "by volume, one snapshot at the base's receipt, knowable at the last band's"
    );
    let kosdaq = ranked(rows, "1001");
    assert_eq!(kosdaq.len(), 31, "M00 and M00–M28 again are listed once");
    assert_eq!(
        kosdaq[30],
        (31, "N0", T0 + 2 * SECOND / 10, T0 + 14 * SECOND / 10)
    );

    let view = poll.view();
    assert_eq!(
        (
            view.calls,
            view.failed,
            view.empty,
            view.last_calls,
            view.last_lines,
            view.call_budget
        ),
        (13, 1, 5, 14, 71, 36)
    );
    let depth = depth_of(view);
    assert_eq!(
        depth,
        [
            (
                "0001",
                7,
                40,
                30,
                30,
                true,
                vec!["BAND_AT_CAP:1", "BAND_FAILED:1", "OUTSIDE_BAND:1"]
            ),
            ("1001", 7, 31, 31, 30, false, vec!["SLICES_COMPLETE"]),
        ],
        "0001: the 2000–5000 band filled at 966 and the failed band is bounded by the base's 971 \
         — nothing past the base is exact; 1001: every band ended short, the board read whole"
    );
    assert_eq!(view.errors.len(), 1);
    assert!(
        view.errors[0].starts_with("VOLUME 0001 P5000-10000: "),
        "{:?}",
        view.errors
    );
}

/// The call budget cuts bands from the end, bases first; a band not asked is bounded by the base's
/// page and stated as `BUDGET`.
#[tokio::test]
async fn the_call_budget_cuts_bands_and_says_so() {
    let mut api = Scripted {
        answers: VecDeque::from([
            kr_page(volume_run("K", 30, 1000, "3000")),
            kr_page(volume_run("M", 30, 2000, "3000")),
            kr_page(vec![volume_line("A0", 900, "1500")]),
            kr_page(vec![volume_line("B0", 990, "3000")]),
            kr_page(Vec::new()),
        ]),
        now: T0,
        step: SECOND / 10,
        calls: Vec::new(),
    };
    let mut poll = RankPoll::new(kr_session(), vec![RankList::Volume]).with_call_budget(5);
    let units = poll.sweep(&mut api).await.expect("sweep");
    assert_eq!(api.calls.len(), 5, "the budget");
    let view = poll.view();
    assert_eq!(
        (view.last_calls, view.call_budget, view.last_lines),
        (5, 5, 62)
    );
    let depth = depth_of(view);
    assert_eq!(
        depth,
        [
            ("0001", 4, 32, 31, 30, true, vec!["BUDGET:3"]),
            ("1001", 1, 30, 30, 30, true, vec!["BUDGET:6"]),
        ],
        "0001: B0 (990) is above the base's last 971, every unseen name is at or below it"
    );
    let deeper: Vec<(u32, &str)> = ranked(&units[0].rows, "0001")
        .into_iter()
        .filter(|line| line.0 > 30)
        .map(|line| (line.0, line.1))
        .collect();
    assert_eq!(deeper, [(31, "B0"), (32, "A0")]);
}

/// A US list without a price parameter (`US_UP`) is one page an exchange: a full page is stated
/// `PAGE_CAP_NO_SLICE`, a short one `COMPLETE`, a failed base `BASE_FAILED` with no row.
#[tokio::test]
async fn a_list_without_bands_states_its_page_cap() {
    let full: Vec<Value> = (0..100_u32)
        .map(|i| {
            json!({
                "symb": format!("S{i:03}"),
                "last": "10",
                "rate": (200 - i).to_string(),
                "tvol": "1",
            })
        })
        .collect();
    let mut api = Scripted {
        answers: VecDeque::from([
            Ok(json!({"rt_cd": "0", "output2": full})),
            Ok(json!({"rt_cd": "0", "output2": [{"symb": "NVDA", "rate": "4.5"}]})),
            Err(StreamError::Rest {
                reason: "HHDFS76290000: HTTP 500 rt_cd=- msg_cd=-".into(),
            }),
        ]),
        now: T0,
        step: SECOND / 10,
        calls: Vec::new(),
    };
    let session = SessionSpec::resolve(MarketId::Us, "2026-09-21", true, false).expect("session");
    let mut poll = RankPoll::new(session, vec![RankList::UsUp]);
    let units = poll.sweep(&mut api).await.expect("sweep");
    assert_eq!(api.calls.len(), 3, "no band is asked");
    assert_eq!(units[0].rows.len(), 101);
    let depth = depth_of(poll.view());
    assert_eq!(
        depth,
        [
            ("NAS", 1, 100, 100, 100, true, vec!["PAGE_CAP_NO_SLICE"]),
            ("NYS", 1, 1, 1, 100, false, vec!["COMPLETE"]),
            ("AMS", 1, 0, 0, 100, true, vec!["BASE_FAILED"]),
        ]
    );
}

/// Bands are not asked past `RANK_BAND_DEADLINE` into a sweep (slow calls must not hold the
/// bases' rows): the rest wait for the next sweep, stated `DEADLINE`.
#[tokio::test]
async fn bands_past_the_deadline_wait_for_the_next_sweep() {
    let mut api = Scripted {
        answers: VecDeque::from([
            kr_page(volume_run("K", 30, 1000, "3000")),
            kr_page(volume_run("M", 30, 2000, "3000")),
        ]),
        now: T0,
        step: 20 * SECOND,
        calls: Vec::new(),
    };
    let mut poll = RankPoll::new(kr_session(), vec![RankList::Volume]);
    let units = poll.sweep(&mut api).await.expect("sweep");
    assert_eq!(api.calls.len(), 2, "40 s in, no band is asked");
    assert_eq!(units[0].rows.len(), 60, "the bases' rows go out");
    assert_eq!(
        depth_of(poll.view()),
        [
            ("0001", 1, 30, 30, 30, true, vec!["DEADLINE:6"]),
            ("1001", 1, 30, 30, 30, true, vec!["DEADLINE:6"]),
        ]
    );
}
