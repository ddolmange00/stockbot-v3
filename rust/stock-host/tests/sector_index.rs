//! SB-64: the KR industry indexes at a decision instant (`composition/sector_index.rs`) — the
//! collector's poll list, the deployment's table and the repository's index list are one list; a
//! committed `sector_index_snap` partition read as of an instant (a row not yet knowable is not
//! read); and the weight-0 record rows with every cause a reading carries instead of a value.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_host::composition::regime_basis::RegimeBasisTable;
use stock_host::composition::score_inputs::Reading;
use stock_host::composition::sector_index::{
    LakeSectorIndexes, SECTOR_INDEX_INTRADAY_ADVANCE_PCT, SECTOR_INDEX_INTRADAY_AGE_S,
    SECTOR_INDEX_INTRADAY_LIMIT_UP, SECTOR_INDEX_INTRADAY_PCT, SECTOR_INDEX_INTRADAY_VS_MARKET_PP,
    SECTOR_INDEX_RECORD_ROWS, SectorIndexBook, SectorIndexState, intraday_readings,
};
use stock_stream::config::SessionSpec;
use stock_stream::sector_index::{
    KR_SECTOR_INDEX_CODES, SectorIndexRow, SectorIndexWriter, index_id, parse_index_answer,
    sector_index_commit_units,
};

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;
const TABLE: &[u8] = include_bytes!("../../../python/stockbot_io/universe/regime_basis.v1.json");
const LIST: &str = include_str!("../../../python/stockbot_io/universe/kr_sector_indexes.v1.json");

#[test]
fn the_poll_the_table_and_the_list_name_the_same_46_indexes() {
    let polled: BTreeSet<String> = KR_SECTOR_INDEX_CODES.iter().map(|c| index_id(c)).collect();
    let table = RegimeBasisTable::parse(TABLE).expect("the repository's table");
    let tabled: BTreeSet<String> = table
        .sector_indexes(MarketId::Kr)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let list: Value = serde_json::from_str(LIST).expect("json");
    let listed: BTreeSet<String> = list["indexes"]
        .as_array()
        .expect("indexes")
        .iter()
        .map(|item| item["instrument_id"].as_str().expect("id").to_owned())
        .collect();
    assert_eq!(polled.len(), 46);
    assert_eq!(polled, tabled);
    assert_eq!(polled, listed);
}

fn row(code: &str, change: &str, up: &str, at: i64) -> SectorIndexRow {
    let body = json!({"output": {
        "bstp_nmix_prpr": "1000.00", "bstp_nmix_prdy_ctrt": change,
        "ascn_issu_cnt": up, "down_issu_cnt": "30", "stnr_issu_cnt": "4",
        "uplm_issu_cnt": "2", "lslm_issu_cnt": "0"
    }});
    parse_index_answer(&body, code, at)
        .expect("parsed")
        .expect("a row")
}

fn value(readings: &[(&'static str, Reading)], id: &str) -> Result<f64, (&'static str, i64)> {
    readings
        .iter()
        .find(|(reading, _)| *reading == id)
        .expect("stated")
        .1
        .clone()
        .map_err(|missing| (missing.code, missing.value))
}

/// KOSDAQ 전기·전자 (1028) −1.25 % against KOSDAQ (1001) −0.50 %: −0.75 %p; 16 of 50 members up.
#[test]
fn the_record_rows_read_the_sector_index_against_its_board() {
    let book = SectorIndexBook::at(
        &[
            row("1028", "-1.25", "16", T0),
            row("1001", "-0.50", "400", T0),
            row("0001", "0.30", "500", T0),
        ],
        T0 + 30 * SECOND,
    );
    let now = T0 + 30 * SECOND;
    let readings = intraday_readings(MarketId::Kr, Some("1028"), &book, now);
    assert_eq!(
        readings.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        SECTOR_INDEX_RECORD_ROWS
    );
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_PCT), Ok(-1.25));
    let vs = value(&readings, SECTOR_INDEX_INTRADAY_VS_MARKET_PP).expect("vs");
    assert!((vs + 0.75).abs() < 1e-12, "{vs}");
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_AGE_S), Ok(30.0));
    assert_eq!(
        value(&readings, SECTOR_INDEX_INTRADAY_ADVANCE_PCT),
        Ok(32.0)
    );
    assert_eq!(value(&readings, SECTOR_INDEX_INTRADAY_LIMIT_UP), Ok(2.0));
}

#[test]
fn every_gap_is_its_cause() {
    let fresh = SectorIndexBook::at(&[row("0013", "1.0", "10", T0)], T0);
    let cause = |readings: &[(&'static str, Reading)]| value(readings, SECTOR_INDEX_INTRADAY_PCT);
    assert_eq!(
        cause(&intraday_readings(MarketId::Us, Some("0013"), &fresh, T0)),
        Err(("SECTOR_INDEX_INTRADAY_NOT_POLLED", 1))
    );
    assert_eq!(
        cause(&intraday_readings(MarketId::Kr, None, &fresh, T0)),
        Err(("SECTOR_UNMAPPED", 1))
    );
    assert_eq!(
        cause(&intraday_readings(
            MarketId::Kr,
            Some("0013"),
            &SectorIndexBook::no_source(),
            T0
        )),
        Err(("SECTOR_INDEX_NO_SOURCE", 1))
    );
    assert_eq!(
        cause(&intraday_readings(MarketId::Kr, Some("0014"), &fresh, T0)),
        Err(("SECTOR_INDEX_MISSING", 1))
    );
    // Three minutes on, no newer row: stale, its age still stated.
    let later = T0 + 180 * SECOND;
    let stale = intraday_readings(MarketId::Kr, Some("0013"), &fresh, later);
    assert_eq!(cause(&stale), Err(("SECTOR_INDEX_STALE", 180)));
    assert_eq!(value(&stale, SECTOR_INDEX_INTRADAY_AGE_S), Ok(180.0));
    // The board composite is not there: the sector reads, the comparison says why not.
    let alone = intraday_readings(MarketId::Kr, Some("0013"), &fresh, T0);
    assert_eq!(value(&alone, SECTOR_INDEX_INTRADAY_PCT), Ok(1.0));
    assert_eq!(
        value(&alone, SECTOR_INDEX_INTRADAY_VS_MARKET_PP),
        Err(("MARKET_INDEX_MISSING", 1))
    );
    // An answer without the change.
    let mut blank = row("0013", "1.0", "10", T0);
    blank.day_change_pct = None;
    let valueless = SectorIndexBook::at(&[blank], T0);
    assert_eq!(
        cause(&intraday_readings(
            MarketId::Kr,
            Some("0013"),
            &valueless,
            T0
        )),
        Err(("SECTOR_INDEX_VALUELESS", 1))
    );
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-sector-index-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("temp dir");
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A committed day read as of an instant: the 10:00 row from 10:00, the 10:01 row only from
/// 10:01; another day's instant reads its own (empty) partition.
#[test]
fn the_lake_book_reads_what_is_knowable_at_the_instant() {
    let root = Temp::new();
    let session = SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session");
    let mut writer = SectorIndexWriter::new(&root.0, "sector-index-host-test");
    for (change, at) in [("1.0", T0), ("1.5", T0 + 60 * SECOND)] {
        for unit in
            sector_index_commit_units(vec![row("0013", change, "10", at)], &session).expect("units")
        {
            writer.commit(&unit).expect("commit");
        }
    }
    let mut lake = LakeSectorIndexes::new(&root.0);
    let early = lake.book(T0 + 30 * SECOND);
    assert_eq!(early.state, SectorIndexState::Read);
    assert_eq!(
        early.rows["KRIDX0013"].day_change_pct.as_deref(),
        Some("1.0")
    );
    let later = lake.book(T0 + 61 * SECOND);
    assert_eq!(
        later.rows["KRIDX0013"].day_change_pct.as_deref(),
        Some("1.5")
    );
    let next_day = lake.book(T0 + 86_400 * SECOND);
    assert_eq!(next_day.state, SectorIndexState::Read);
    assert!(next_day.rows.is_empty());
}
