//! `symbol_master.v1` — the ledger on disk.
//!
//! The ledger is a lake dataset like any other, so it inherits the whole of
//! `stock-lake`: one `CURRENT`, a manifest that names exactly the files of the
//! committed generation, sha256 verification on read, quarantine instead of
//! silently short reads, and a compare-and-swap on the generation number. The
//! Arrow contract itself lives in `stock_domain::arrow_schema::symbol_master_schema`
//! and is registered in `stock_lake::schema`, because a `schema_version` has to
//! resolve to a schema both the writer and the reader compare against.
//!
//! ```text
//! lake/canonical/symbol_master/market=KR/period=2026
//! ```
//!
//! The partition is `(market, year)`: the ledger is small and append-only, a
//! year bounds a correction's blast radius, and the market split matches every
//! other canonical dataset. The **row** keeps its exact instants; the period is
//! physical placement only, exactly as `stock_domain::lake::bars_period` states
//! for bars.
//!
//! The commit key is `event_id` alone — the ledger refuses a duplicate id
//! ([`SymbolMaster::append`](crate::master::SymbolMaster::append)), and a
//! correction is a *new* event that supersedes the old one rather than a second
//! row under the same id.
//!
//! # Append-only is checked, not assumed
//!
//! A generation is a snapshot, so every commit hands over the **whole** ledger
//! of the partition. That makes it trivially possible to publish a generation
//! in which a committed event has different bytes, or is gone. The lake cannot
//! catch it: the new generation is well formed, its key column is still unique
//! and the CAS still holds. So [`commit`] reads the committed generation back
//! first and refuses unless its events are a byte-identical **prefix** of the
//! batch being written ([`SymbolError::LedgerNotAppendOnly`]). A late-arriving
//! event has a later `ingested_at_ns` and therefore sorts after everything
//! committed; one that does not is a rewrite of history, which is exactly what
//! the check is for.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use arrow::array::{
    Array, ArrayRef, Int64Array, RecordBatch, StringArray, StringBuilder, UInt32Array,
};
use stock_domain::arrow_schema::symbol_master_schema;
use stock_domain::lake::LAKE_CANONICAL;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Quarantine, Verify, read_partition};
use stock_lake::{layout, schema};

use crate::error::SymbolError;
use crate::event::{ListingEvent, ListingEventWire};

/// Lake dataset the ledger is committed to.
pub const DATASET: &str = "symbol_master";

/// Commit key: the ledger-unique event id.
pub const KEY_COLUMNS: [&str; 1] = ["event_id"];

/// Column order of `symbol_master.v1`, as the schema declares it.
pub const COLUMNS: [&str; 16] = [
    "event_id",
    "revision",
    "kind",
    "record_kind",
    "instrument_id",
    "provider_id",
    "namespace",
    "alias",
    "valid_from_ns",
    "valid_to_ns",
    "source_id",
    "source_revision",
    "occurred_at_ns",
    "available_at_ns",
    "ingested_at_ns",
    "supersedes",
];

/// Partition below the dataset for one market and calendar year.
///
/// `period` is four digits. A two-digit or `YYYY-MM` spelling would put the same
/// ledger in two directories, so it is refused rather than normalised.
pub fn partition(market: MarketId, period: &str) -> Result<String, SymbolError> {
    if period.len() != 4 || !period.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(SymbolError::field(
            "period",
            format!("{period:?} is not a four-digit calendar year"),
        ));
    }
    let domain_path = format!(
        "{LAKE_CANONICAL}/{DATASET}/market={}/period={period}",
        market.code()
    );
    Ok(layout::from_domain_partition(DATASET, &domain_path)?)
}

/// Builds the `symbol_master.v1` batch for a set of events.
///
/// The rows keep the order they are given; callers that want a deterministic
/// generation sort by [`ListingEvent::ledger_key`] first.
pub fn to_batch(events: &[ListingEvent]) -> Result<RecordBatch, SymbolError> {
    let wires: Vec<ListingEventWire> = events.iter().map(ListingEvent::to_wire).collect();
    let optional = |values: &dyn Fn(&ListingEventWire) -> Option<String>| -> ArrayRef {
        let mut builder = StringBuilder::with_capacity(wires.len(), wires.len() * 8);
        for wire in &wires {
            match values(wire) {
                Some(value) => builder.append_value(value),
                None => builder.append_null(),
            }
        }
        Arc::new(builder.finish())
    };

    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.event_id.as_str()),
        )),
        Arc::new(
            wires
                .iter()
                .map(|wire| wire.revision)
                .collect::<UInt32Array>(),
        ),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.kind.code()),
        )),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.record_kind.code()),
        )),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.instrument_id.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.provider_id.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.namespace.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.alias.as_str()),
        )),
        Arc::new(
            wires
                .iter()
                .map(|wire| wire.valid_from_ns)
                .collect::<Int64Array>(),
        ),
        Arc::new(
            wires
                .iter()
                .map(|wire| wire.valid_to_ns)
                .collect::<Int64Array>(),
        ),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.source_id.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            wires.iter().map(|wire| wire.source_revision.as_str()),
        )),
        Arc::new(
            wires
                .iter()
                .map(|wire| wire.occurred_at_ns)
                .collect::<Int64Array>(),
        ),
        Arc::new(
            wires
                .iter()
                .map(|wire| wire.available_at_ns)
                .collect::<Int64Array>(),
        ),
        Arc::new(
            wires
                .iter()
                .map(|wire| wire.ingested_at_ns)
                .collect::<Int64Array>(),
        ),
        optional(&|wire: &ListingEventWire| wire.supersedes.clone()),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(symbol_master_schema()),
        columns,
    )?)
}

/// Decodes a `symbol_master.v1` batch back into validated events.
///
/// Every row goes through [`ListingEvent::new`] again: a generation written by
/// an older build still has to satisfy today's invariants, and a row that does
/// not is an error rather than a silently dropped mapping.
pub fn from_batch(batch: &RecordBatch) -> Result<Vec<ListingEvent>, SymbolError> {
    let text = |name: &str| -> Result<&StringArray, SymbolError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<StringArray>())
            .ok_or_else(|| SymbolError::Batch {
                reason: format!("column {name:?} is missing or not Utf8"),
            })
    };
    let ints = |name: &str| -> Result<&Int64Array, SymbolError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
            .ok_or_else(|| SymbolError::Batch {
                reason: format!("column {name:?} is missing or not Int64"),
            })
    };

    let event_id = text("event_id")?;
    let kind = text("kind")?;
    let record_kind = text("record_kind")?;
    let instrument_id = text("instrument_id")?;
    let provider_id = text("provider_id")?;
    let namespace = text("namespace")?;
    let alias = text("alias")?;
    let source_id = text("source_id")?;
    let source_revision = text("source_revision")?;
    let supersedes = text("supersedes")?;
    let valid_from = ints("valid_from_ns")?;
    let valid_to = ints("valid_to_ns")?;
    let occurred = ints("occurred_at_ns")?;
    let available = ints("available_at_ns")?;
    let ingested = ints("ingested_at_ns")?;
    let revision = batch
        .column_by_name("revision")
        .and_then(|column| column.as_any().downcast_ref::<UInt32Array>())
        .ok_or_else(|| SymbolError::Batch {
            reason: "column \"revision\" is missing or not UInt32".to_string(),
        })?;

    for name in COLUMNS
        .iter()
        .filter(|name| !["valid_to_ns", "supersedes"].contains(name))
    {
        let column = batch
            .column_by_name(name)
            .ok_or_else(|| SymbolError::Batch {
                reason: format!("column {name:?} is missing"),
            })?;
        if column.null_count() > 0 {
            return Err(SymbolError::Batch {
                reason: format!(
                    "column {name:?} holds {} null(s); it is non-nullable in symbol_master.v1",
                    column.null_count()
                ),
            });
        }
    }

    let mut events = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let wire = ListingEventWire {
            event_id: event_id.value(index).to_string(),
            revision: revision.value(index),
            kind: crate::event::EventKind::from_code(kind.value(index)).map_err(|err| {
                SymbolError::Batch {
                    reason: format!("row {index}: kind: {err}"),
                }
            })?,
            record_kind: crate::event::RecordKind::from_code(record_kind.value(index)).map_err(
                |err| SymbolError::Batch {
                    reason: format!("row {index}: record_kind: {err}"),
                },
            )?,
            instrument_id: instrument_id.value(index).to_string(),
            provider_id: provider_id.value(index).to_string(),
            namespace: namespace.value(index).to_string(),
            alias: alias.value(index).to_string(),
            valid_from_ns: valid_from.value(index),
            valid_to_ns: (!valid_to.is_null(index)).then(|| valid_to.value(index)),
            source_id: source_id.value(index).to_string(),
            source_revision: source_revision.value(index).to_string(),
            occurred_at_ns: occurred.value(index),
            available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            supersedes: (!supersedes.is_null(index)).then(|| supersedes.value(index).to_string()),
        };
        events.push(ListingEvent::try_from(wire)?);
    }
    Ok(events)
}

/// Commits a set of events as the next generation of one `(market, period)`
/// partition.
///
/// A lake generation is a **snapshot**, not a delta: the caller passes the whole
/// ledger of that partition, exactly as the bars writers do. The committed
/// generation is read back first and has to be a byte-identical prefix of it
/// (see the module docs).
pub fn commit(request: &CommitLedger<'_>) -> Result<GenerationManifest, SymbolError> {
    let partition = partition(request.market, request.period)?;
    let mut ordered: Vec<ListingEvent> = request.events.to_vec();
    ordered.sort_by(|left, right| left.ledger_key().cmp(&right.ledger_key()));
    check_append_only(request, &ordered)?;
    let batch = to_batch(&ordered)?;
    let batches = [batch];
    Ok(commit_partition(&CommitRequest {
        root: request.root,
        dataset: DATASET,
        partition: &partition,
        batches: &batches,
        schema_version: schema::SYMBOL_MASTER_V1,
        key_columns: &KEY_COLUMNS,
        expected_prev: request.expected_prev,
        writer_id: request.writer_id,
        source_revisions: request.source_revisions,
        heartbeat_rows: None,
    })?)
}

/// Refuses a commit that would change or drop a committed event.
///
/// Compares by the **wire row**, not by the in-memory struct: the wire row is
/// what the generation actually holds, so a difference here is a difference a
/// reader would see.
fn check_append_only(
    request: &CommitLedger<'_>,
    ordered: &[ListingEvent],
) -> Result<(), SymbolError> {
    let Some(generation) = current_generation(request.root, request.market, request.period)? else {
        return Ok(());
    };
    let committed = read(request.root, request.market, request.period)?;
    if !committed.quarantined.is_empty() {
        return Err(SymbolError::LedgerNotAppendOnly {
            reason: format!(
                "generation {generation} has {} unreadable file(s), so the committed events \
                 cannot be compared; recover the partition before writing over it",
                committed.quarantined.len()
            ),
        });
    }
    if committed.events.len() > ordered.len() {
        return Err(SymbolError::LedgerNotAppendOnly {
            reason: format!(
                "generation {generation} holds {} event(s) and the commit carries {}; a \
                 generation is the whole ledger, so events may not be dropped",
                committed.events.len(),
                ordered.len()
            ),
        });
    }
    for (index, committed_event) in committed.events.iter().enumerate() {
        let candidate = &ordered[index];
        if candidate == committed_event {
            continue;
        }
        let detail = if candidate.event_id() == committed_event.event_id() {
            format!("event {} was rewritten", committed_event.event_id())
        } else {
            format!(
                "event {} of generation {generation} is at position {index}, where the commit \
                 puts {} — a new event must sort after every committed one",
                committed_event.event_id(),
                candidate.event_id()
            )
        };
        return Err(SymbolError::LedgerNotAppendOnly { reason: detail });
    }
    Ok(())
}

/// Generation currently committed for one `(market, period)` partition, or
/// `None` when the partition holds nothing yet.
pub fn current_generation(
    root: &Path,
    market: MarketId,
    period: &str,
) -> Result<Option<u64>, SymbolError> {
    let partition = partition(market, period)?;
    let dir = layout::partition_dir(root, DATASET, &partition)?;
    Ok(layout::read_current(&dir)?)
}

/// Everything one ledger commit needs.
#[derive(Debug, Clone, Copy)]
pub struct CommitLedger<'a> {
    /// Lake root, e.g. `data/lake/canonical`.
    pub root: &'a Path,
    /// Market partition.
    pub market: MarketId,
    /// Four-digit calendar year.
    pub period: &'a str,
    /// The whole ledger of that partition.
    pub events: &'a [ListingEvent],
    /// Writer identity recorded in the manifest.
    pub writer_id: &'a str,
    /// Upstream provenance of this generation.
    pub source_revisions: &'a [String],
    /// Compare-and-swap guard; `0` means nothing is committed yet.
    pub expected_prev: u64,
}

/// What one partition read gave back.
#[derive(Debug, Clone)]
pub struct LedgerRead {
    /// Generation that was read.
    pub generation: u64,
    /// Events of that generation, ledger ordered.
    pub events: Vec<ListingEvent>,
    /// Files that did not verify. **Not empty means rows are missing.**
    pub quarantined: Vec<Quarantine>,
    /// Lineage the manifest recorded.
    pub source_revisions: Vec<String>,
}

/// Reads the committed ledger of one `(market, period)` partition.
pub fn read(root: &Path, market: MarketId, period: &str) -> Result<LedgerRead, SymbolError> {
    let partition = partition(market, period)?;
    let outcome = read_partition(root, DATASET, &partition, Verify::Sha256)?;
    let manifest =
        stock_lake::reader::read_manifest_at(root, DATASET, &partition, outcome.generation)?;
    let mut events = Vec::new();
    for batch in &outcome.batches {
        events.append(&mut from_batch(batch)?);
    }
    events.sort_by(|left, right| left.ledger_key().cmp(&right.ledger_key()));
    Ok(LedgerRead {
        generation: outcome.generation,
        events,
        quarantined: outcome.quarantined,
        source_revisions: manifest.source_revisions().to_vec(),
    })
}

/// Ledger periods already committed for `market`, sorted.
///
/// Discovered from the directory rather than configured, so a consumer cannot
/// silently resolve against one year of a multi-year ledger. A market that has
/// never been bootstrapped yields an empty list — that is a fact, not an error,
/// and the caller decides whether it can proceed without a ledger.
pub fn committed_periods(root: &Path, market: MarketId) -> Result<Vec<String>, SymbolError> {
    let dir = root.join(DATASET).join(format!("market={}", market.code()));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(SymbolError::Batch {
                reason: format!("{}: {err}", dir.display()),
            });
        }
    };
    let mut periods = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| SymbolError::Batch {
            reason: format!("{}: {err}", dir.display()),
        })?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(SymbolError::Batch {
                reason: format!("{}: a directory name is not valid UTF-8", dir.display()),
            });
        };
        if let Some(period) = name.strip_prefix("period=") {
            periods.push(period.to_string());
        }
    }
    periods.sort();
    Ok(periods)
}

/// Reads every `(market, period)` partition named and replays one master.
///
/// A quarantined file is an error here, not a short ledger: resolving against a
/// ledger that lost rows would report `UNKNOWN` for symbols that are mapped,
/// and a caller would write those away as missing data.
pub fn load_master(
    root: &Path,
    market: MarketId,
    periods: &[String],
) -> Result<crate::master::SymbolMaster, SymbolError> {
    let mut events = Vec::new();
    for period in periods {
        let read = read(root, market, period)?;
        if !read.quarantined.is_empty() {
            return Err(SymbolError::Batch {
                reason: format!(
                    "market={} period={period} generation {} has {} unreadable file(s); recover \
                     it before resolving against it",
                    market.code(),
                    read.generation,
                    read.quarantined.len()
                ),
            });
        }
        events.extend(read.events);
    }
    crate::master::SymbolMaster::replay(events)
}

/// What a held master was read at: each committed period and its current generation.
type MasterKey = Vec<(String, Option<u64>)>;

/// A master read by [`load_committed_cached`], the key it was read at and how
/// many times that slot has been read.
struct HeldMaster {
    key: MasterKey,
    master: Arc<crate::master::SymbolMaster>,
    loads: u64,
}

type HeldMasters = HashMap<(PathBuf, MarketId), HeldMaster>;

fn held_masters() -> MutexGuard<'static, HeldMasters> {
    static HELD: LazyLock<Mutex<HeldMasters>> = LazyLock::new(Mutex::default);
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// [`load_committed`], read once per set of committed generations and shared
/// by the process: a later call while every period's current generation is
/// the one read is the same master; a commit to any period (or a new one)
/// reads it again. A caller that resolves per row — one filer's thousand SEC
/// filings, each at its own acceptance instant — reads the ledger once, not
/// once a row (2026-10-11: a US read and replay is 1.3–1.7 s).
pub fn load_committed_cached(
    root: &Path,
    market: MarketId,
) -> Result<Arc<crate::master::SymbolMaster>, SymbolError> {
    let periods = committed_periods(root, market)?;
    let key: MasterKey = periods
        .iter()
        .map(|period| Ok((period.clone(), current_generation(root, market, period)?)))
        .collect::<Result<_, SymbolError>>()?;
    let slot = (root.to_path_buf(), market);
    if let Some(held) = held_masters().get(&slot)
        && held.key == key
    {
        return Ok(Arc::clone(&held.master));
    }
    // Read outside the lock; a commit landing meanwhile leaves the held key
    // older than what was read, so the next call reads again — never the reverse.
    let master = Arc::new(load_master(root, market, &periods)?);
    let mut held = held_masters();
    let loads = held.get(&slot).map_or(0, |h| h.loads) + 1;
    held.insert(
        slot,
        HeldMaster {
            key,
            master: Arc::clone(&master),
            loads,
        },
    );
    Ok(master)
}

/// How many times [`load_committed_cached`] has read the master of `market`
/// under `root` (diagnostics and tests).
pub fn cached_loads(root: &Path, market: MarketId) -> u64 {
    held_masters()
        .get(&(root.to_path_buf(), market))
        .map_or(0, |h| h.loads)
}

/// Loads every committed period of `market` into one master.
///
/// The convenience form of [`committed_periods`] + [`load_master`], so a
/// consumer does not have to know the partition grammar.
pub fn load_committed(
    root: &Path,
    market: MarketId,
) -> Result<crate::master::SymbolMaster, SymbolError> {
    let periods = committed_periods(root, market)?;
    load_master(root, market, &periods)
}
