//! The KR designation the runner reads (`composition/runner_inputs.rs`,
//! `plan/DAT.md` DAT-24) as a fixture: a symbol master listing each ticker
//! under provider `kis` in a canonical lake — the producers' resolution — and
//! `kr_status` observations of the five fields in a features lake.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;

use stock_analysis::feature_commit::{OwnedFeature, commit_features, month_of};
use stock_data::kr_status::REQUIRED_FIELDS;
use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

/// The five fields of a clear answer, in `REQUIRED_FIELDS` order: the codes
/// `00`/`00` as numbers, the flags `N` as 0.
pub const CLEAR: [i64; 5] = [0, 0, 0, 0, 0];
/// 투자경고 (`mrkt_warn_cls_code` 02).
pub const INVEST_WARNING: [i64; 5] = [0, 2, 0, 0, 0];
/// The symbol-master period the fixture lists under.
const PERIOD: &str = "2026";

/// Lists `tickers` (Venue `KRX`, provider `kis`) from `listed_ns` in the
/// canonical lake `canonical` and returns ticker → master id. A ticker the
/// committed master already lists keeps its id; the others are minted after
/// the master's last id, so a second call — or a master another fixture
/// committed — names the same ones and writes nothing new.
pub fn list_tickers(
    canonical: &Path,
    tickers: &[&str],
    listed_ns: i64,
) -> BTreeMap<String, String> {
    use stock_symbol::{ResolveQuery, Resolver};
    let mut master =
        arrow_io::load_committed(canonical, MarketId::Kr).unwrap_or_else(|_| SymbolMaster::new());
    // Far after every listing: what the master lists for good.
    let probe = listed_ns + 86_400_000_000_000 * 3_000;
    let mut ids = BTreeMap::new();
    let mut fresh = Vec::new();
    for ticker in tickers {
        if let Some(id) = master
            .resolve(&ResolveQuery::any_venue("kis", ticker, probe))
            .instrument()
        {
            ids.insert((*ticker).to_string(), id.as_str().to_string());
            continue;
        }
        let id = master
            .mint(MarketId::Kr, "kr-status-fixture", "kr-status-fixture-rev")
            .expect("mint");
        let event = ListingEvent::new(NewListingEvent {
            event_id: format!("kr-status-fixture-{}", id.as_str()),
            revision: 0,
            kind: EventKind::Listed,
            instrument: id.clone(),
            provider_id: "kis".into(),
            alias: Alias::Venue {
                venue: Venue::Krx,
                provider_symbol: (*ticker).to_string(),
            },
            valid_from_ns: listed_ns,
            valid_to_ns: None,
            source_id: "symbol-master-fixture".into(),
            source_revision: "kr-status-1".into(),
            occurred_at_ns: listed_ns,
            available_at_ns: listed_ns,
            ingested_at_ns: listed_ns,
            supersedes: None,
        })
        .expect("listing");
        master.append(event.clone()).expect("appended");
        fresh.push(event);
        ids.insert((*ticker).to_string(), id.as_str().to_string());
    }
    if !fresh.is_empty() {
        let held = arrow_io::current_generation(canonical, MarketId::Kr, PERIOD).expect("read");
        let mut events = match held {
            Some(_) => {
                arrow_io::read(canonical, MarketId::Kr, PERIOD)
                    .expect("the period")
                    .events
            }
            None => Vec::new(),
        };
        events.extend(fresh);
        arrow_io::commit(&CommitLedger {
            root: canonical,
            market: MarketId::Kr,
            period: PERIOD,
            events: &events,
            writer_id: "kr-status-fixture",
            source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
            expected_prev: held.unwrap_or(0),
        })
        .expect("the symbol master");
    }
    ids
}

/// Commits one `kr_status` observation of each `(master id, values)` at
/// `observed_ns` (also its availability) into the features lake `features`;
/// a field whose value is `None` is a `MISSING` row.
pub fn observe(features: &Path, rows: &[(&str, [Option<i64>; 5])], observed_ns: i64) {
    let mut owned = Vec::new();
    for (id, values) in rows {
        for (field, value) in REQUIRED_FIELDS.iter().zip(values) {
            let feature = format!("kr_status__{field}");
            owned.push(match value {
                Some(value) => {
                    OwnedFeature::qty(id, observed_ns, feature, *value, observed_ns, "HEALTHY")
                }
                None => OwnedFeature::missing(id, observed_ns, feature, "QTY", observed_ns),
            });
        }
    }
    commit_features(
        features,
        owned,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "kr_status",
                &month_of(row.ts_ns)?,
            ))
        },
        "kr-status-fixture",
        &["fixture:kr_status".to_string()],
        false,
    )
    .expect("kr_status rows");
}

/// Every ticker listed and observed clear at `observed_ns`: the features lake
/// `features` an A16 gate reads clear.
pub fn all_clear(canonical: &Path, features: &Path, tickers: &[&str], observed_ns: i64) {
    let ids = list_tickers(canonical, tickers, observed_ns - 86_400_000_000_000 * 400);
    let rows: Vec<(&str, [Option<i64>; 5])> = ids
        .values()
        .map(|id| (id.as_str(), CLEAR.map(Some)))
        .collect();
    observe(features, &rows, observed_ns);
}

/// The KRX daily board's cap of each ticker as of `as_of` — a
/// `krx_openapi_daily` row staged at `staged_ns` — in the analysis lake
/// `analysis`: the cap the §2 universe gate reads
/// (`liquidity_floor::cap_as_of`). Rows already committed stay as they are.
pub fn board_caps(
    analysis: &Path,
    tickers: &[&str],
    as_of: chrono::NaiveDate,
    cap: f64,
    staged_ns: i64,
) {
    use stock_analysis::staging::ReferenceRow;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};
    let days = i32::try_from(
        (as_of - chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch")).num_days(),
    )
    .expect("days");
    let rows: Vec<ReferenceRow> = tickers
        .iter()
        .map(|ticker| {
            let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
            let at = REFERENCE_NUMBER_COLUMNS
                .iter()
                .position(|column| *column == "market_cap")
                .expect("market_cap column");
            numbers[at] = Some(cap);
            ReferenceRow {
                instrument_id: (*ticker).to_string(),
                market: "KR".to_owned(),
                as_of_date: days,
                source_id: "krx_openapi_daily".to_owned(),
                source_revision: format!("krx_openapi_daily:{as_of}:fixture"),
                texts: vec![None; REFERENCE_TEXT_COLUMNS.len()],
                numbers,
                shares_basis: None,
                shares_as_of: None,
                equity_as_of: None,
                fiscal_month: None,
                available_at_ns: Some(staged_ns),
                ingested_at_ns: staged_ns,
                quality: "HEALTHY".to_owned(),
                revision: 0,
            }
        })
        .collect();
    stock_analysis::ingest::ingest_reference(analysis, "KR", &rows).expect("the board caps");
}

/// What the §2 KR universe gate and the A16 gate read for `tickers`, written
/// below the canonical lake `canonical`: the symbol master in it, the board
/// caps (2,000억, as of `caps_as_of`, staged that evening) in `analysis/`,
/// and a clear `kr_status` observation at 07:40 KST of each of `days` in
/// `features/`. Returns `(analysis, features)`; calling it again writes
/// nothing new.
pub fn kr_universe(
    canonical: &Path,
    tickers: &[&str],
    caps_as_of: chrono::NaiveDate,
    days: &[chrono::NaiveDate],
) -> (std::path::PathBuf, std::path::PathBuf) {
    use chrono::TimeZone;
    let kst = |day: chrono::NaiveDate, hour: u32, minute: u32| {
        chrono::FixedOffset::east_opt(9 * 3600)
            .expect("KST")
            .from_local_datetime(&day.and_hms_opt(hour, minute, 0).expect("time"))
            .single()
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("range")
    };
    let analysis = canonical.join("analysis");
    let features = canonical.join("features");
    std::fs::create_dir_all(&analysis).expect("analysis lake");
    std::fs::create_dir_all(&features).expect("features lake");
    let ids = list_tickers(
        canonical,
        tickers,
        kst(caps_as_of, 0, 0) - 86_400_000_000_000 * 400,
    );
    board_caps(&analysis, tickers, caps_as_of, 2e11, kst(caps_as_of, 18, 0));
    for day in days {
        let rows: Vec<(&str, [Option<i64>; 5])> = ids
            .values()
            .map(|id| (id.as_str(), CLEAR.map(Some)))
            .collect();
        observe(&features, &rows, kst(*day, 7, 40));
    }
    (analysis, features)
}
