//! Golden: replaying a committed lake generation into common truth (S8 E).
//!
//! The fixture is a real lake partition, written by the same writer the
//! streaming process uses (`stock_stream::pipeline::LakeWriter`), so what these
//! tests read is the committed bytes and not a hand-built struct that merely
//! resembles them.
//!
//! One wall-clock read lives in [`anchor`], and only there:
//! `stock_lake::commit_partition` stamps the generation manifest from the OS
//! clock, and the rows of a fixture have to have become knowable *before* the
//! instant they were committed. Nothing downstream of the commit reads a clock
//! — that is the property the replay tests below assert.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::time::Clock;
use stock_host::composition::{
    BootDocument, BootInputs, CalendarInput, IngestClock, KrCalendarInput, LakeReplaySource,
    MarketSource, RuntimeComposition, RuntimeInput, SourceError, drain_source, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_stream::error::StreamError;
use stock_stream::pipeline::{
    BarRow, CommitUnit, LakeWriter, SOURCE_ID, read_committed_bars_within,
};

const NS: i64 = 1_000_000_000;
const ROUTE: &str = "kr-bars";
const PROVIDER: &str = "KIS_WS";
const FIRST: &str = "KRX:000660";
const SECOND: &str = "KRX:005930";
/// Wide enough that a fixture bar committed seconds ago is still fresh, so the
/// replayed facts actually reach the views these tests compare.
const FRESHNESS_NS: i64 = 60 * NS;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-market-source-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A whole second a few seconds in the past. See the module note: the manifest
/// instant comes from the OS clock, so the fixture has to be anchored to it.
fn anchor() -> i64 {
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("in range");
    (now / NS) * NS - 5 * NS
}

fn provider() -> ProviderId {
    ProviderId::new(PROVIDER).expect("registered provider id")
}

fn partition(anchor_ns: i64) -> String {
    let date = local_datetime(anchor_ns, market_tz(MarketId::Kr))
        .date_naive()
        .to_string();
    format!("market=KR/tf=S1/date={date}/bucket=00")
}

/// One second of one instrument, knowable `available_after_ns` after the anchor
/// and received at the same instant — what the pipeline records for a bar it
/// aggregated itself.
fn row(
    instrument: &str,
    anchor_ns: i64,
    second: i64,
    available_after_ns: i64,
    close: i64,
) -> BarRow {
    received(instrument, anchor_ns, second, available_after_ns, close, 0)
}

/// The same row, received `late_ns` after it became knowable — a bar that
/// reached us later than it was published, which is the case `bars.v2` exists
/// to keep replayable.
fn received(
    instrument: &str,
    anchor_ns: i64,
    second: i64,
    available_after_ns: i64,
    close: i64,
    late_ns: i64,
) -> BarRow {
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: anchor_ns + second * NS,
        open: 100,
        high: close.max(100),
        low: close.min(100),
        close,
        price_scale: 0,
        volume: 10,
        turnover: None,
        pit_available_at_ns: anchor_ns + available_after_ns,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(anchor_ns + available_after_ns + late_ns),
    }
}

/// Commits `rows` and returns the generation that became `CURRENT`.
fn commit(writer: &mut LakeWriter, partition: &str, rows: Vec<BarRow>) -> u64 {
    let manifest = writer
        .commit(&CommitUnit {
            partition: partition.to_string(),
            rows,
            source_revisions: Vec::new(),
        })
        .expect("committed generation");
    manifest.generation()
}

/// The four interleaved rows every test starts from.
///
/// Manifest order is `(instrument_id, ts_ns, revision)` — both `KRX:000660`
/// rows, then both `KRX:005930` rows. Availability order is the opposite
/// interleaving, which is the whole point of the ordering test.
fn interleaved(anchor_ns: i64) -> Vec<BarRow> {
    vec![
        row(SECOND, anchor_ns, 0, 3 * NS, 101),
        row(SECOND, anchor_ns, 1, 4 * NS, 102),
        row(FIRST, anchor_ns, 0, NS, 103),
        row(FIRST, anchor_ns, 1, 2 * NS, 104),
    ]
}

fn boot_document(anchor_ns: i64) -> BootDocument {
    let registry = json!({
        "route": [{
            "capability": ROUTE, "primary": PROVIDER, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": "KRW",
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        }],
        "budget": {PROVIDER: {
            "req_per_sec": 100, "concurrent": 10, "daily_quota": 100000, "monthly_quota": 1000000,
            "monthly_cost_cap": {"raw": 0, "scale": 0}, "cost_per_request": {"raw": 0, "scale": 0}
        }}
    });
    let profile = json!({
        "provider": {PROVIDER: {"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true}}
    });
    let day = local_datetime(anchor_ns, market_tz(MarketId::Kr)).date_naive();
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-replay-fixture-v1".into(),
            start: day - chrono::Duration::days(1),
            end: day + chrono::Duration::days(1),
            open_days: BTreeSet::from([day, day + chrono::Duration::days(1)]),
        },
        us_revision: "nyse-replay-fixture-v1".into(),
        us: None,
    };
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Replay,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .expect("registry fixture")
                .config_hash()
                .expect("registry hash"),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).expect("profile bytes")),
            calendar_hash: digest(&serde_json::to_vec(&calendar).expect("calendar bytes")),
            session_revision: session_revision(),
            bindings: vec![CapabilityBinding {
                route: ROUTE.into(),
                capability: "OHLCV.S1".into(),
                market: MarketId::Kr,
                freshness_ns: FRESHNESS_NS,
                freshness_clock: Clock::Event,
                conflict_tolerance: Fixed::new(0, 0).expect("scale 0"),
            }],
            common_required: Vec::new(),
            queue_capacity: 64,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}

fn composition(doc: &BootDocument, start_ns: i64) -> RuntimeComposition {
    let bytes = serde_json::to_vec(doc).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
    RuntimeComposition::new(
        boot,
        Time {
            unix_ns: start_ns,
            monotonic_ns: 0,
        },
    )
    .expect("composition")
}

fn open(
    root: &Path,
    partition: &str,
    ingest: IngestClock,
) -> Result<LakeReplaySource, SourceError> {
    LakeReplaySource::open(root, partition, ROUTE, provider(), ingest)
}

/// Replays the whole source through a fresh composition and returns the
/// semantic fingerprint of every view it produced.
fn replay(doc: &BootDocument, root: &Path, partition: &str) -> Vec<String> {
    let mut source = open(root, partition, IngestClock::GenerationCommit).expect("committed");
    let committed_at = source.provenance().committed_at_ns;
    let mut rt = composition(doc, committed_at);
    let upto = Time {
        unix_ns: committed_at + NS,
        monotonic_ns: NS,
    };
    let drain = drain_source(&mut source, &mut rt, upto).expect("replay");
    assert!(drain.backpressured.is_empty(), "fixture fits the queue");
    assert_eq!(source.remaining(), 0, "the whole generation was replayed");
    drain
        .views
        .iter()
        .map(|view| view.semantic_fingerprint().expect("fingerprint"))
        .collect()
}

fn facts(source: &mut LakeReplaySource, upto_ns: i64) -> Vec<(String, i64, i64, i64)> {
    let upto = Time {
        unix_ns: upto_ns,
        monotonic_ns: 0,
    };
    let mut out = Vec::new();
    while let Some(input) = source.next(upto).expect("emitted") {
        match input {
            RuntimeInput::Fact { fact } => out.push((
                fact.instrument.clone(),
                fact.occurred_at_ns,
                fact.available_at_ns,
                fact.ingested_at_ns,
            )),
            other => panic!("a bar partition emitted {other:?}"),
        }
    }
    out
}

/// Two replays of one committed generation are the same run.
#[test]
fn same_partition_replays_identical_truth_view_sequence() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    assert_eq!(commit(&mut writer, &partition, interleaved(anchor_ns)), 1);
    let doc = boot_document(anchor_ns);

    let first = replay(&doc, &temp.0, &partition);
    assert_eq!(first.len(), 4, "one view per replayed bar");
    assert_eq!(replay(&doc, &temp.0, &partition), first);

    // The hash is not vacuous: one more committed bar is a different run.
    assert_eq!(
        commit(
            &mut writer,
            &partition,
            vec![row(FIRST, anchor_ns, 2, 5 * NS, 105)]
        ),
        2
    );
    let extended = replay(&doc, &temp.0, &partition);
    assert_eq!(extended.len(), 5);
    assert_ne!(extended, first);
}

/// The engine clock of a replayed row is read from the lake, never re-stamped.
#[test]
fn ingested_at_is_taken_from_the_journal_never_regenerated() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    commit(&mut writer, &partition, interleaved(anchor_ns));

    let mut source = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    let provenance = source.provenance();
    assert_eq!(provenance.ingest_clock, IngestClock::GenerationCommit);
    let emitted = facts(&mut source, provenance.committed_at_ns + NS);
    assert_eq!(emitted.len(), 4);
    for (instrument, occurred, available, ingested) in &emitted {
        assert_eq!(
            *ingested, provenance.committed_at_ns,
            "{instrument} took its engine clock from somewhere else"
        );
        // The two source clocks are the row's own and keep their order.
        assert!(
            occurred <= available,
            "{instrument} occurred after publication"
        );
        assert!(
            available <= ingested,
            "{instrument} arrived before publication"
        );
    }

    // A second open, much later on the caller's clock, produces the same
    // instants: they are a property of the bytes, not of when they were read.
    let mut again = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    assert_eq!(
        facts(&mut again, provenance.committed_at_ns + 86_400 * NS),
        emitted
    );

    // A row whose recorded admission instant is still ahead of the caller is
    // withheld, not re-dated to now.
    let mut early = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    assert!(
        early
            .next(Time {
                unix_ns: provenance.committed_at_ns - 1,
                monotonic_ns: 0,
            })
            .expect("no error")
            .is_none()
    );
    assert_eq!(early.remaining(), 4, "withheld, not consumed");
}

/// Without a recorded provenance the source refuses; it does not invent one.
#[test]
fn missing_provenance_refuses_replay() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    commit(&mut writer, &partition, interleaved(anchor_ns));

    // A partition nothing was ever committed to has neither rows nor an
    // admission instant.
    let empty = partition.replace("bucket=00", "bucket=01");
    match open(&temp.0, &empty, IngestClock::GenerationCommit) {
        Err(SourceError::ProvenanceMissing(reason)) => {
            assert!(reason.contains("no committed generation"), "{reason}");
        }
        other => panic!("an uncommitted partition must be refused, got {other:?}"),
    }

    // A timeframe whose bar is not one second would be mislabelled by the bar
    // fact constructor, so it is refused rather than approximated.
    match open(
        &temp.0,
        &partition.replace("tf=S1", "tf=M1"),
        IngestClock::GenerationCommit,
    ) {
        Err(SourceError::Contract(reason)) => assert!(reason.contains("tf=S1"), "{reason}"),
        other => panic!("a non-S1 partition must be refused, got {other:?}"),
    }
}

/// Emission order is availability order, and equal availability is broken by
/// the lake's own stable row order — never by whichever file was read first.
#[test]
fn out_of_order_rows_are_ordered_by_availability_with_deterministic_ties() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    let mut rows = interleaved(anchor_ns);
    // Two rows that became knowable at the same instant.
    rows.push(row(SECOND, anchor_ns, 2, 5 * NS, 106));
    rows.push(row(FIRST, anchor_ns, 2, 5 * NS, 107));
    commit(&mut writer, &partition, rows);

    let mut source = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    let committed_at = source.provenance().committed_at_ns;
    let emitted = facts(&mut source, committed_at + NS);

    let order: Vec<(&str, i64)> = emitted
        .iter()
        .map(|(instrument, _, available, _)| (instrument.as_str(), (available - anchor_ns) / NS))
        .collect();
    assert_eq!(
        order,
        vec![
            (FIRST, 1),
            (FIRST, 2),
            (SECOND, 3),
            (SECOND, 4),
            // Tie at +5s: manifest order is `(instrument_id, ts_ns, revision)`,
            // and `KRX:000660` sorts before `KRX:005930`.
            (FIRST, 5),
            (SECOND, 5),
        ],
        "availability decides, the lake's stable order breaks ties"
    );

    // The same generation read again gives the same order.
    let mut again = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    assert_eq!(facts(&mut again, committed_at + NS), emitted);
}

/// A `bars.v2` row is replayed from the instant it was received, not from the
/// generation's commit instant, and in the order it was received.
///
/// The rows below became knowable in one order and reached us in another: the
/// first second of each instrument was received late, at +4 s, together with
/// two bars that became knowable at +4 s. So the row clock is neither the
/// availability clock nor one number shared by the generation, and the order
/// is receipt first — a late bar never holds back the ones received before it
/// (`DELIVERY_REPLAY`: ingest delay *and* order). Within the one receipt
/// instant the declared tie-break holds: availability, then the lake's row
/// order `(instrument_id, ts_ns, revision)`.
/// `GenerationCommit` is the same generation read the other way: one instant,
/// later than every recorded receipt, because the rows were durable only after
/// they had all arrived — and not a replay of delivery.
#[test]
fn bars_v2_rows_are_replayed_in_receipt_order_at_their_own_ingest_instant() {
    const MS: i64 = 1_000_000;
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    let rows = vec![
        received(FIRST, anchor_ns, 0, 1_500 * MS, 101, 2_500 * MS),
        received(FIRST, anchor_ns, 1, 2 * NS, 102, 0),
        received(FIRST, anchor_ns, 2, 3 * NS, 103, 0),
        received(FIRST, anchor_ns, 3, 4 * NS, 104, 0),
        received(SECOND, anchor_ns, 0, NS, 105, 3 * NS),
        received(SECOND, anchor_ns, 1, 4 * NS, 106, 0),
    ];
    commit(&mut writer, &partition, rows);

    let mut source = open(&temp.0, &partition, IngestClock::Row).expect("bars.v2 has the column");
    let provenance = source.provenance();
    assert_eq!(provenance.schema_version, "bars.v2");
    assert_eq!(provenance.ingest_clock, IngestClock::Row);
    assert!(provenance.reproduces_delivery());
    let emitted = facts(&mut source, provenance.committed_at_ns + NS);
    let by_row: Vec<(&str, i64, i64)> = emitted
        .iter()
        .map(|(instrument, _, available, ingested)| {
            (
                instrument.as_str(),
                (available - anchor_ns) / MS,
                (ingested - anchor_ns) / MS,
            )
        })
        .collect();
    assert_eq!(
        by_row,
        vec![
            (FIRST, 2_000, 2_000),
            (FIRST, 3_000, 3_000),
            // One receipt instant: availability first — SECOND's late bar was
            // knowable before FIRST's — then the lake's row order.
            (SECOND, 1_000, 4_000),
            (FIRST, 1_500, 4_000),
            (FIRST, 4_000, 4_000),
            (SECOND, 4_000, 4_000),
        ],
        "receipt order, each row with the delay it was received with"
    );
    // Not the manifest instant: that would be one value for all of them, and
    // a later one than any.
    for (instrument, _, _, ingested) in &emitted {
        assert!(
            *ingested < provenance.committed_at_ns,
            "{instrument} took the commit instant instead of its own"
        );
    }

    // The same generation under the generation clock: one instant for every
    // row, and a provenance that says it is no replay of delivery.
    let mut coarse =
        open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed generation");
    assert!(!coarse.provenance().reproduces_delivery());
    let committed_at = coarse.provenance().committed_at_ns;
    for (instrument, _, _, ingested) in facts(&mut coarse, committed_at + NS) {
        assert_eq!(
            ingested, committed_at,
            "{instrument} must fall back to the generation instant"
        );
    }

    // A row is withheld until its own recorded receipt instant, and does not
    // hold back the rows received before it.
    let mut early = open(&temp.0, &partition, IngestClock::Row).expect("bars.v2");
    let before = facts(&mut early, anchor_ns + 4 * NS - 1);
    assert_eq!(
        before
            .iter()
            .map(|(instrument, occurred, _, _)| (instrument.as_str(), (occurred - anchor_ns) / NS))
            .collect::<Vec<_>>(),
        vec![(FIRST, 2), (FIRST, 3)],
        "the bars received at +2 s and +3 s, not held behind the one knowable at +1.5 s"
    );
    assert_eq!(early.remaining(), 4, "withheld, not consumed");
}

/// A drive of a source applies every fact at its own receipt instant and
/// drains there, so the views — the engine's decision points — fall where the
/// deliveries did, one drain per receipt instant, instead of all at the
/// caller's `upto`.
#[test]
fn a_drive_decides_at_each_receipt_instant() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    let mut rows = interleaved(anchor_ns);
    // Two rows received at the same instant: one delivery, one drain.
    rows.push(row(SECOND, anchor_ns, 2, 5 * NS, 106));
    rows.push(row(FIRST, anchor_ns, 2, 5 * NS, 107));
    commit(&mut writer, &partition, rows);
    let doc = boot_document(anchor_ns);

    let mut source = open(&temp.0, &partition, IngestClock::Row).expect("bars.v2");
    let mut rt = composition(&doc, anchor_ns);
    let upto = Time {
        unix_ns: anchor_ns + 10 * NS,
        monotonic_ns: 10 * NS,
    };
    let drain = drain_source(&mut source, &mut rt, upto).expect("replay");
    assert!(drain.backpressured.is_empty());
    assert_eq!(drain.applied, 6);
    let decisions: Vec<(&str, i64)> = drain
        .views
        .iter()
        .map(|view| {
            (
                view.instrument.as_str(),
                (view.decision_at_ns - anchor_ns) / NS,
            )
        })
        .collect();
    assert_eq!(
        decisions,
        vec![
            (FIRST, 1),
            (FIRST, 2),
            (SECOND, 3),
            (SECOND, 4),
            (FIRST, 5),
            (SECOND, 5),
        ],
        "a view at each delivery, not six at +10 s"
    );
    assert!(
        drain
            .views
            .windows(2)
            .all(|pair| pair[0].delivery_seq < pair[1].delivery_seq),
        "engine delivery order is receipt order"
    );
    assert_eq!(rt.clock().unix_ns, upto.unix_ns, "the drive ends at upto");
}

/// A generation with a file that did not verify is refused whole: its rows
/// are not all there, and a replay of the rest would hand common truth
/// `HEALTHY` bars of a partition that is not whole.
#[test]
fn a_generation_with_a_file_that_did_not_verify_is_refused() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    commit(&mut writer, &partition, interleaved(anchor_ns));
    let data = files(&temp.0.join("bars").join(&partition))
        .into_iter()
        .find(|path| path.extension().is_some_and(|ext| ext == "parquet"))
        .expect("a data file");
    let mut bytes = fs::read(&data).expect("data bytes");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    fs::write(&data, bytes).expect("damaged");

    for ingest in [IngestClock::Row, IngestClock::GenerationCommit] {
        match open(&temp.0, &partition, ingest) {
            Err(SourceError::ProvenanceMissing(reason)) => {
                assert!(reason.contains("did not verify"), "{reason}");
            }
            other => panic!("a partial generation must be refused, got {other:?}"),
        }
    }
}

/// A reader that holds a generation states its bound, and a generation over
/// it is refused before any of its files is decoded — never truncated.
#[test]
fn a_generation_over_the_reader_bound_is_refused_before_decoding() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    commit(&mut writer, &partition, interleaved(anchor_ns));

    match read_committed_bars_within(&temp.0, &partition, 3) {
        Err(StreamError::BarRow { reason }) => {
            assert!(reason.contains("records 4 rows"), "{reason}");
        }
        other => panic!("four rows over a bound of three must be refused, got {other:?}"),
    }
    let read = read_committed_bars_within(&temp.0, &partition, 4)
        .expect("at the bound")
        .expect("committed");
    assert_eq!(read.rows.len(), 4);
}

/// Every file below `dir`, recursively.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("readable") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

/// A `bars.v1` partition has no row clock, and a replay says so instead of
/// inventing one.
///
/// The fixture is written by the same writer, pinned to the older version: an
/// existing v1 partition keeps its version, so this is the shape a lake written
/// before the ingest column still has.
#[test]
fn bars_v1_partitions_still_refuse_row_ingest_clock() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::without_row_ingest_clock(temp.0.clone(), "market-source-golden");
    commit(&mut writer, &partition, interleaved(anchor_ns));

    match open(&temp.0, &partition, IngestClock::Row) {
        Err(SourceError::ProvenanceMissing(reason)) => {
            assert!(reason.contains("per-row ingest clock"), "{reason}");
            assert!(reason.contains("bars.v1"), "{reason}");
        }
        other => panic!("row ingest clock must be refused, got {other:?}"),
    }

    // The generation clock is still available, and the provenance names the
    // version it was read under so the coarser clock is not mistaken for a
    // per-row one.
    let source =
        open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed generation");
    assert_eq!(source.provenance().schema_version, "bars.v1");
    assert_eq!(
        source.provenance().ingest_clock,
        IngestClock::GenerationCommit
    );

    // A writer that reaches an existing v1 partition keeps writing v1 — the rows
    // already there have no receipt instant to fill in.
    let mut upgrader = LakeWriter::new(temp.0.clone(), "market-source-golden");
    commit(
        &mut upgrader,
        &partition,
        vec![row(FIRST, anchor_ns, 3, 4 * NS, 109)],
    );
    let after =
        open(&temp.0, &partition, IngestClock::GenerationCommit).expect("second generation");
    assert_eq!(after.provenance().schema_version, "bars.v1");
    assert_eq!(after.provenance().generation, 2);
    match open(&temp.0, &partition, IngestClock::Row) {
        Err(SourceError::ProvenanceMissing(_)) => {}
        other => panic!("a v1 partition must stay v1, got {other:?}"),
    }
}

/// A source is pinned to the generation it opened, and says which one it is.
#[test]
fn generation_is_pinned_in_provenance() {
    let temp = Temp::new();
    let anchor_ns = anchor();
    let partition = partition(anchor_ns);
    let mut writer = LakeWriter::new(temp.0.clone(), "market-source-golden");
    assert_eq!(commit(&mut writer, &partition, interleaved(anchor_ns)), 1);

    let mut pinned = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    let first = pinned.provenance();
    assert_eq!(first.kind, "LAKE_REPLAY");
    assert_eq!(first.generation, 1);
    assert_eq!(first.dataset, "bars");
    assert_eq!(first.partition, partition);
    // What the streaming writer creates now: the row clock is in the bytes.
    assert_eq!(first.schema_version, "bars.v2");
    assert_eq!(first.route, ROUTE);
    assert_eq!(first.provider, provider());
    assert_eq!(first.rows, 4);
    assert!(first.quarantined.is_empty());

    // A writer publishes a newer generation underneath the open source.
    assert_eq!(
        commit(
            &mut writer,
            &partition,
            vec![row(SECOND, anchor_ns, 2, 5 * NS, 108)]
        ),
        2
    );
    assert_eq!(pinned.provenance(), first, "an open replay is not moved");
    assert_eq!(
        facts(&mut pinned, first.committed_at_ns + 86_400 * NS).len(),
        4,
        "the pinned generation still holds four rows"
    );

    let reopened = open(&temp.0, &partition, IngestClock::GenerationCommit).expect("committed");
    let second = reopened.provenance();
    assert_eq!(second.generation, 2);
    assert_eq!(second.rows, 5);
    assert_ne!(
        second.digest().expect("digest"),
        first.digest().expect("digest"),
        "two generations cannot pin the same replay hash"
    );
}
