//! SB-64: the KR industry indexes at a decision instant (`composition/sector_index.rs`) — the
//! collector's poll list, the deployment's table and the repository's index list are one list; a
//! committed `sector_index_snap` partition read as of an instant (a row not yet knowable is not
//! read). The weight-0 record rows read off the book are the feature layer's
//! (`stock-features/tests/sector_context.rs`).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_host::composition::regime_basis::RegimeBasisTable;
use stock_host::composition::sector_index::{LakeSectorIndexes, SectorIndexState};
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
    let early = lake.book(MarketId::Kr, T0 + 30 * SECOND);
    assert_eq!(early.state, SectorIndexState::Read);
    assert_eq!(
        early.rows["KRIDX0013"].day_change_pct.as_deref(),
        Some("1.0")
    );
    let later = lake.book(MarketId::Kr, T0 + 61 * SECOND);
    assert_eq!(
        later.rows["KRIDX0013"].day_change_pct.as_deref(),
        Some("1.5")
    );
    let next_day = lake.book(MarketId::Kr, T0 + 86_400 * SECOND);
    assert_eq!(next_day.state, SectorIndexState::Read);
    assert!(next_day.rows.is_empty());
}
