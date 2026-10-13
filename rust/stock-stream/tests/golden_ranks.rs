//! Golden: the KRX ranking poll (`stock_stream::ranks`) against a scripted quote API — no socket,
//! no credential, no KIS endpoint.
//!
//! What is pinned: a sweep asks every named list once per board with the list's own parameter set
//! (the legacy client's, `rt_cd=0` 2026-07-22) and a failed call writes no row; every answer line
//! is a row at its receipt, ranked by its position, its values verbatim and a line without a code
//! `UNREADABLE`; the day is one partition; and the rows commit as snapshots a restarted writer
//! continues (a published row is never overwritten).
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
    RankWriter, parse_rank_answer, rank_commit_units, rank_partition, read_committed_ranks,
};
use stock_stream::rest::RestStats;
use stock_stream::tape::QuoteApi;

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

type Call = (String, String, Vec<(String, String)>);

/// A row as the sweep test compares it: list, board, rank, code, state, receipt.
type Line<'a> = (RankList, &'a str, u32, Option<&'a str>, RankState, i64);

/// Answers in order (an `Err` is a failed call); the clock advances 100 ms a call.
struct Scripted {
    answers: VecDeque<Result<Value, StreamError>>,
    now: i64,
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
        self.now += SECOND / 10;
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
