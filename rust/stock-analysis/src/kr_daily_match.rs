//! The KR daily-bar match check (`plan/impl/DESK-1101-RUN.md` P1-6(a), `plan/DESK-1101.md` §3-2):
//! whether KIS's KRX-only daily bar read the evening of a session (`FHKST03010100`,
//! `FID_COND_MRKT_DIV_CODE=J`, 원주가) is the KRX official daily bar the lake commits the next
//! morning (`bars` `market=KR/tf=D1`, `source_id = krx_openapi`). Five sessions in a row that match
//! let the KR main selection move to the evening before (19:30 target); until then the 08:15 chain
//! stays. A check only: nothing here selects, sizes or trades, and no schedule moves on it by
//! itself.
//!
//! Inputs (read only):
//!
//! * the snapshots `<state>/kr_daily_match/KIS-<YYYY-MM-DD>.parquet` the evening job writes
//!   (`scripts/ops/data_jobs/kr_daily_match.py`, [`SNAPSHOT_COLUMNS`]): one row per symbol and
//!   session KIS answered for — the run's session and the sessions before it in the same answer —
//!   with the instant it was read (`fetched_at_ns`) and its state (`OK`, `NO_ROW`, `FAILED: …`);
//! * the lake's `krx_openapi` D1 rows, the highest revision knowable at the as-of.
//!
//! A row read on its own session's KST date is an **evening** read — the one the move rests on
//! (KIS's value before KRX publishes the official bar); one read later is a **basis** read (the
//! KRX-only basis against the official, not the timing). Per session and kind: symbols compared,
//! matched, mismatched by field, on one side only, and up to [`EXAMPLES`] mismatches.
//!
//! The session's verdict is the evening read's: `MATCH` (every compared symbol equal on open ·
//! high · low · close · volume, and turnover where both state one, and the compared cover at least
//! [`MIN_COVER_PPM`] of the official symbols), `MISMATCH` (a field differs), `SHORT` (cover below),
//! `PENDING` (no official bar of the session knowable yet), `NO_EVENING` (no evening read of it).
//! `PASS` = the newest [`PASS_SESSIONS`] sessions with an official bar are all `MATCH` (a newest
//! `PENDING` is skipped; anything else ends the run of matches).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};

use arrow::array::{Array, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::NaiveDate;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde::Serialize;
use serde_json::{Value, json};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_partition};

use crate::bars::BARS_DATASET;
use crate::error::{Result, invalid};
use crate::table::column;
use crate::time::{market_tz, session_date};

/// The rule (bump on a change of meaning).
pub const RULE: &str = "kr-daily-match.2026-11-03.1";
/// The report's schema.
pub const REPORT_SCHEMA: &str = "kr_daily_match.v1";
/// The directory below `<state>` (snapshots and the report).
pub const DIR: &str = "kr_daily_match";
/// The report's file name in [`DIR`].
pub const REPORT_FILE: &str = "report.json";
/// Sessions in a row that must match.
pub const PASS_SESSIONS: usize = 5;
/// The compared share of the official symbols a `MATCH` needs, ppm.
pub const MIN_COVER_PPM: u64 = 950_000;
/// Mismatches kept as examples per session and kind.
pub const EXAMPLES: usize = 20;
/// The official daily bar's source.
pub const OFFICIAL_SOURCE: &str = "krx_openapi";
/// The snapshot's columns (`symbol`, `session` `YYYY-MM-DD`, `fetched_at_ns`, `state` Utf8/Int64;
/// prices and volume KRW and shares, Int64, null unless `OK`).
pub const SNAPSHOT_COLUMNS: [&str; 10] = [
    "symbol",
    "session",
    "fetched_at_ns",
    "state",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "turnover",
];

/// One daily bar in whole KRW and shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    /// Open.
    pub open: i64,
    /// High.
    pub high: i64,
    /// Low.
    pub low: i64,
    /// Close.
    pub close: i64,
    /// Volume.
    pub volume: i64,
    /// Traded value, when stated.
    pub turnover: Option<i64>,
}

/// One snapshot row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KisRead {
    /// The 6-digit code.
    pub symbol: String,
    /// The session the row is of.
    pub session: NaiveDate,
    /// When KIS was asked (UTC ns).
    pub fetched_at_ns: i64,
    /// `OK`, `NO_ROW` or `FAILED: …`.
    pub state: String,
    /// The bar, when `OK`.
    pub bar: Option<Bar>,
}

/// One session and kind's comparison.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    /// Symbols with an official bar and a KIS bar.
    pub compared: usize,
    /// Of those, equal on every field.
    pub matched: usize,
    /// Of those, a field differs.
    pub mismatched: usize,
    /// Mismatches per field.
    pub by_field: BTreeMap<String, usize>,
    /// Official symbols KIS gave no bar for (absent, `NO_ROW` or `FAILED`).
    pub official_only: usize,
    /// KIS bars of symbols without an official bar.
    pub kis_only: usize,
    /// `compared ÷ official symbols`, ppm (`None` = no official symbol).
    pub cover_ppm: Option<u64>,
    /// Up to [`EXAMPLES`] mismatches: symbol, the fields, both bars.
    pub examples: Vec<Value>,
}

/// One session of the report.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionRow {
    /// `YYYY-MM-DD`.
    pub session: String,
    /// Official symbols of the session knowable at the as-of.
    pub official: usize,
    /// The evening read's comparison.
    pub evening: Option<Tally>,
    /// The later read's comparison.
    pub basis: Option<Tally>,
    /// `MATCH` · `MISMATCH` · `SHORT` · `PENDING` · `NO_EVENING`.
    pub verdict: &'static str,
}

/// The report (`<state>/kr_daily_match/report.json`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// [`REPORT_SCHEMA`].
    pub schema: &'static str,
    /// [`RULE`].
    pub rule: &'static str,
    /// The as-of (UTC ns).
    pub as_of_ns: i64,
    /// Newest first.
    pub sessions: Vec<SessionRow>,
    /// The newest sessions with an official bar that are `MATCH` in a row.
    pub consecutive_match: usize,
    /// `consecutive_match ≥ PASS_SESSIONS`.
    pub pass: bool,
    /// [`PASS_SESSIONS`].
    pub pass_sessions: usize,
    /// Snapshot files read.
    pub snapshots: Vec<String>,
    /// Snapshot files that did not read (`name: why`).
    pub snapshots_unreadable: Vec<String>,
    /// Official months that did not read (`YYYY-MM: why`) — their sessions are `PENDING`.
    pub official_unreadable: Vec<String>,
}

fn fields_differ(kis: &Bar, official: &Bar) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (name, a, b) in [
        ("open", kis.open, official.open),
        ("high", kis.high, official.high),
        ("low", kis.low, official.low),
        ("close", kis.close, official.close),
        ("volume", kis.volume, official.volume),
    ] {
        if a != b {
            out.push(name);
        }
    }
    if let (Some(a), Some(b)) = (kis.turnover, official.turnover)
        && a != b
    {
        out.push("turnover");
    }
    out
}

fn bar_json(bar: &Bar) -> Value {
    json!({"open": bar.open, "high": bar.high, "low": bar.low, "close": bar.close,
           "volume": bar.volume, "turnover": bar.turnover})
}

/// The comparison of one session's KIS reads (one per symbol) with its official bars.
#[must_use]
pub fn compare(official: &BTreeMap<String, Bar>, reads: &BTreeMap<String, &KisRead>) -> Tally {
    let mut tally = Tally::default();
    for (symbol, want) in official {
        let Some(got) = reads.get(symbol).and_then(|r| r.bar.as_ref()) else {
            tally.official_only += 1;
            continue;
        };
        tally.compared += 1;
        let differ = fields_differ(got, want);
        if differ.is_empty() {
            tally.matched += 1;
            continue;
        }
        tally.mismatched += 1;
        for field in &differ {
            *tally.by_field.entry((*field).to_owned()).or_default() += 1;
        }
        if tally.examples.len() < EXAMPLES {
            tally
                .examples
                .push(json!({"symbol": symbol, "fields": differ,
                                       "kis": bar_json(got), "official": bar_json(want)}));
        }
    }
    tally.kis_only = reads
        .iter()
        .filter(|(symbol, read)| read.bar.is_some() && !official.contains_key(*symbol))
        .count();
    tally.cover_ppm = u64::try_from(official.len())
        .ok()
        .filter(|n| *n > 0)
        .map(|n| u64::try_from(tally.compared).unwrap_or(0) * 1_000_000 / n);
    tally
}

/// The evening verdict of a session ([module doc](self)).
#[must_use]
pub fn verdict(official: usize, evening: Option<&Tally>) -> &'static str {
    match evening {
        _ if official == 0 => "PENDING",
        None => "NO_EVENING",
        Some(t) if t.mismatched > 0 => "MISMATCH",
        Some(t) if t.cover_ppm.unwrap_or(0) < MIN_COVER_PPM => "SHORT",
        Some(_) => "MATCH",
    }
}

/// The KST date of a UTC ns instant.
fn kst_date(ns: i64) -> Option<NaiveDate> {
    session_date(chrono_tz::Asia::Seoul, ns)
}

/// The report over `reads` and `official` (session → symbol → bar), newest session first.
#[must_use]
pub fn report(reads: &[KisRead], official: &OfficialBars, as_of_ns: i64) -> Report {
    // Per session: the earliest evening read and the latest later read of each symbol.
    let mut evening: BTreeMap<NaiveDate, BTreeMap<String, &KisRead>> = BTreeMap::new();
    let mut basis: BTreeMap<NaiveDate, BTreeMap<String, &KisRead>> = BTreeMap::new();
    // Only bars count: a symbol KIS gave none for is `official_only` in the comparison, and a day
    // no symbol has a bar on (the job drops a closed day) is no session of the report.
    for read in reads.iter().filter(|r| r.bar.is_some()) {
        let Some(read_on) = kst_date(read.fetched_at_ns) else {
            continue;
        };
        if read_on == read.session {
            let slot = evening.entry(read.session).or_default();
            if slot
                .get(&read.symbol)
                .is_none_or(|held| held.fetched_at_ns > read.fetched_at_ns)
            {
                slot.insert(read.symbol.clone(), read);
            }
        } else if read_on > read.session {
            let slot = basis.entry(read.session).or_default();
            if slot
                .get(&read.symbol)
                .is_none_or(|held| held.fetched_at_ns < read.fetched_at_ns)
            {
                slot.insert(read.symbol.clone(), read);
            }
        }
    }
    let empty = BTreeMap::new();
    let sessions: BTreeSet<NaiveDate> = evening.keys().chain(basis.keys()).copied().collect();
    let rows: Vec<SessionRow> = sessions
        .iter()
        .rev()
        .map(|session| {
            let official = official.get(session).unwrap_or(&empty);
            let known = !official.is_empty();
            let evening = evening
                .get(session)
                .filter(|_| known)
                .map(|r| compare(official, r));
            let basis = basis
                .get(session)
                .filter(|_| known)
                .map(|r| compare(official, r));
            SessionRow {
                session: session.to_string(),
                official: official.len(),
                verdict: verdict(official.len(), evening.as_ref()),
                evening,
                basis,
            }
        })
        .collect();
    let consecutive_match = rows
        .iter()
        .skip_while(|r| r.verdict == "PENDING")
        .take_while(|r| r.verdict == "MATCH")
        .count();
    Report {
        schema: REPORT_SCHEMA,
        rule: RULE,
        as_of_ns,
        sessions: rows,
        consecutive_match,
        pass: consecutive_match >= PASS_SESSIONS,
        pass_sessions: PASS_SESSIONS,
        snapshots: Vec::new(),
        snapshots_unreadable: Vec::new(),
        official_unreadable: Vec::new(),
    }
}

fn utf8<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a StringArray> {
    column::<StringArray>(batch, name)
}

/// One snapshot file's rows.
///
/// # Errors
///
/// The file does not open or read, or a column is missing or of another type.
pub fn read_snapshot(path: &Path) -> Result<Vec<KisRead>> {
    let file = File::open(path)?;
    let unreadable = |what: String| invalid(format!("{}: {what}", path.display()));
    let reader = ParquetRecordBatchReaderBuilder::try_new(file)
        .map_err(|e| unreadable(format!("parquet: {e}")))?
        .build()
        .map_err(|e| unreadable(format!("parquet: {e}")))?;
    let mut out = Vec::new();
    for batch in reader {
        let batch = batch?;
        let (symbol, session, state) = (
            utf8(&batch, "symbol")?,
            utf8(&batch, "session")?,
            utf8(&batch, "state")?,
        );
        let fetched = column::<Int64Array>(&batch, "fetched_at_ns")?;
        let ints: Vec<&Int64Array> = ["open", "high", "low", "close", "volume", "turnover"]
            .iter()
            .map(|name| column::<Int64Array>(&batch, name))
            .collect::<Result<_>>()?;
        let at = |a: &Int64Array, i: usize| (!a.is_null(i)).then(|| a.value(i));
        for i in 0..batch.num_rows() {
            let day = NaiveDate::parse_from_str(session.value(i), "%Y-%m-%d").map_err(|e| {
                invalid(format!(
                    "{}: session {:?} — {e}",
                    path.display(),
                    session.value(i)
                ))
            })?;
            let state = state.value(i).to_owned();
            let bar = if state == "OK" {
                match (
                    at(ints[0], i),
                    at(ints[1], i),
                    at(ints[2], i),
                    at(ints[3], i),
                    at(ints[4], i),
                ) {
                    (Some(open), Some(high), Some(low), Some(close), Some(volume)) => Some(Bar {
                        open,
                        high,
                        low,
                        close,
                        volume,
                        turnover: at(ints[5], i),
                    }),
                    _ => {
                        return Err(invalid(format!(
                            "{}: {} {day} is OK without its bar",
                            path.display(),
                            symbol.value(i)
                        )));
                    }
                }
            } else {
                None
            };
            out.push(KisRead {
                symbol: symbol.value(i).to_owned(),
                session: day,
                fetched_at_ns: fetched.value(i),
                state,
                bar,
            });
        }
    }
    Ok(out)
}

/// `raw` at `scale` decimals in whole units, when exact.
fn whole(raw: i64, scale: u8) -> Option<i64> {
    let d = 10i64.checked_pow(u32::from(scale))?;
    (raw % d == 0).then(|| raw / d)
}

/// Per session, symbol → official bar.
pub type OfficialBars = BTreeMap<NaiveDate, BTreeMap<String, Bar>>;

/// The official bars of `sessions` knowable at `as_of_ns`: per session, symbol → bar (the highest
/// revision of [`OFFICIAL_SOURCE`]), and the months that did not read (`YYYY-MM: why`).
///
/// # Errors
///
/// The month directory does not list.
pub fn read_official(
    canonical: &Path,
    sessions: &BTreeSet<NaiveDate>,
    as_of_ns: i64,
) -> Result<(OfficialBars, Vec<String>)> {
    let tz = market_tz("KR")?;
    let months: BTreeSet<String> = sessions
        .iter()
        .map(|d| d.format("%Y-%m").to_string())
        .collect();
    let mut out: BTreeMap<NaiveDate, BTreeMap<String, (u32, Bar)>> = BTreeMap::new();
    let mut unread = Vec::new();
    for month in months {
        let partition = format!("market=KR/tf=D1/period={month}");
        let dir = layout::partition_dir(canonical, BARS_DATASET, &partition)?;
        if !dir.is_dir() {
            continue;
        }
        let outcome = match read_partition(canonical, BARS_DATASET, &partition, Verify::Sha256) {
            Ok(outcome) => outcome,
            Err(e) => {
                unread.push(format!("{month}: {e}"));
                continue;
            }
        };
        if let Some(q) = outcome.quarantined.first() {
            unread.push(format!(
                "{month}: generation {} — {} files do not verify ({}: {})",
                outcome.generation,
                outcome.quarantined.len(),
                q.path,
                q.reason
            ));
            continue;
        }
        for batch in &outcome.batches {
            let ids = utf8(batch, "instrument_id")?;
            let source = utf8(batch, "source_id")?;
            let ts = column::<Int64Array>(batch, "ts_ns")?;
            let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
            let revision = column::<UInt32Array>(batch, "revision")?;
            let scale = column::<UInt8Array>(batch, "price_scale")?;
            let ints: Vec<&Int64Array> = ["open", "high", "low", "close", "volume", "turnover"]
                .iter()
                .map(|name| column::<Int64Array>(batch, name))
                .collect::<Result<_>>()?;
            for i in 0..batch.num_rows() {
                if source.value(i) != OFFICIAL_SOURCE || available.value(i) > as_of_ns {
                    continue;
                }
                let Some(day) = session_date(tz, ts.value(i)).filter(|d| sessions.contains(d))
                else {
                    continue;
                };
                let s = scale.value(i);
                let price = |a: &Int64Array| whole(a.value(i), s);
                // A price not in whole won cannot equal KIS's integer: kept at its raw value so the
                // comparison names it (never rounded into a match).
                let bar = Bar {
                    open: price(ints[0]).unwrap_or(ints[0].value(i)),
                    high: price(ints[1]).unwrap_or(ints[1].value(i)),
                    low: price(ints[2]).unwrap_or(ints[2].value(i)),
                    close: price(ints[3]).unwrap_or(ints[3].value(i)),
                    volume: ints[4].value(i),
                    turnover: (!ints[5].is_null(i))
                        .then(|| whole(ints[5].value(i), s).unwrap_or(ints[5].value(i))),
                };
                let book = out.entry(day).or_default();
                match book.get(ids.value(i)) {
                    Some((held, _)) if *held > revision.value(i) => {}
                    _ => {
                        book.insert(ids.value(i).to_owned(), (revision.value(i), bar));
                    }
                }
            }
        }
    }
    let bars = out
        .into_iter()
        .map(|(day, book)| (day, book.into_iter().map(|(s, (_, b))| (s, b)).collect()))
        .collect();
    Ok((bars, unread))
}

/// The snapshot files of `<state>/kr_daily_match`, oldest first.
fn snapshot_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("KIS-") && name.ends_with(".parquet") {
                    files.push(entry.path());
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    files.sort();
    Ok(files)
}

/// The check over `<state>/kr_daily_match` and the lake `canonical`, at `as_of_ns`.
///
/// # Errors
///
/// The snapshot directory or a month directory does not list.
pub fn run(state: &Path, canonical: &Path, as_of_ns: i64) -> Result<Report> {
    let mut reads = Vec::new();
    let (mut names, mut unreadable) = (Vec::new(), Vec::new());
    for path in snapshot_files(&state.join(DIR))? {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match read_snapshot(&path) {
            Ok(rows) => {
                reads.extend(rows);
                names.push(name);
            }
            Err(e) => unreadable.push(format!("{name}: {e}")),
        }
    }
    let sessions: BTreeSet<NaiveDate> = reads.iter().map(|r| r.session).collect();
    let (official, official_unreadable) = read_official(canonical, &sessions, as_of_ns)?;
    let mut out = report(&reads, &official, as_of_ns);
    out.snapshots = names;
    out.snapshots_unreadable = unreadable;
    out.official_unreadable = official_unreadable;
    Ok(out)
}

/// Writes the report whole (a temporary file beside it, then a rename).
///
/// # Errors
///
/// The directory or the file cannot be written.
pub fn write_report(state: &Path, report: &Report) -> Result<PathBuf> {
    let dir = state.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(REPORT_FILE);
    let tmp = dir.join(format!("{REPORT_FILE}.tmp"));
    let bytes = serde_json::to_vec_pretty(report).map_err(|e| invalid(e.to_string()))?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(close: i64, volume: i64) -> Bar {
        Bar {
            open: close - 10,
            high: close + 20,
            low: close - 30,
            close,
            volume,
            turnover: Some(close * volume),
        }
    }

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, d).expect("day")
    }

    /// `h:00` KST of `d` November as UTC ns.
    fn kst(d: u32, h: u32) -> i64 {
        use chrono::TimeZone;
        chrono_tz::Asia::Seoul
            .from_local_datetime(&day(d).and_hms_opt(h, 0, 0).expect("t"))
            .single()
            .expect("kst")
            .timestamp_nanos_opt()
            .expect("ns")
    }

    fn read(symbol: &str, session: u32, at: i64, bar: Option<Bar>) -> KisRead {
        KisRead {
            symbol: symbol.into(),
            session: day(session),
            fetched_at_ns: at,
            state: if bar.is_some() { "OK" } else { "NO_ROW" }.into(),
            bar,
        }
    }

    /// The table of five sessions: an evening read equal on every field is `MATCH`, a volume off
    /// by one is `MISMATCH` with the field and both bars, a session without an official bar yet
    /// is `PENDING` (skipped at the head of the run), cover under 95 % is `SHORT`, and the later
    /// read is the basis column, never the verdict.
    #[test]
    fn the_sessions_are_judged_on_the_evening_read() {
        let mut official: BTreeMap<NaiveDate, BTreeMap<String, Bar>> = BTreeMap::new();
        let symbols: Vec<String> = (0..20).map(|i| format!("{:06}", 5930 + i)).collect();
        for d in [3, 4, 5, 6] {
            official.insert(
                day(d),
                symbols
                    .iter()
                    .map(|s| (s.clone(), bar(70_000, 1_000)))
                    .collect(),
            );
        }
        let mut reads = Vec::new();
        for d in [3, 4, 5, 6, 9] {
            for (i, s) in symbols.iter().enumerate() {
                let mut b = bar(70_000, 1_000);
                // 4 Nov: one volume off (the 통합 basis counted NXT); 5 Nov: one symbol unread
                // (19 of 20 = 95 %, the cover a MATCH needs).
                if d == 4 && i == 0 {
                    b.volume += 1;
                }
                let got = if d == 5 && i == 0 { None } else { Some(b) };
                reads.push(read(s, d, kst(d, 18) + 1_800_000_000_000, got));
            }
        }
        // A basis read of 4 Nov the next evening, equal: the basis column, not the verdict.
        reads.push(read(&symbols[0], 4, kst(5, 18), Some(bar(70_000, 1_000))));
        let r = report(&reads, &official, kst(9, 20));
        let verdicts: Vec<(&str, &str)> = r
            .sessions
            .iter()
            .map(|s| (s.session.as_str(), s.verdict))
            .collect();
        assert_eq!(
            verdicts,
            [
                ("2026-11-09", "PENDING"),
                ("2026-11-06", "MATCH"),
                ("2026-11-05", "MATCH"),
                ("2026-11-04", "MISMATCH"),
                ("2026-11-03", "MATCH"),
            ]
        );
        assert_eq!(r.consecutive_match, 2, "the 4 Nov mismatch ends the run");
        assert!(!r.pass);
        let nov4 = &r.sessions[3];
        let evening = nov4.evening.as_ref().expect("evening");
        assert_eq!((evening.compared, evening.mismatched), (20, 1));
        assert_eq!(evening.by_field.get("volume"), Some(&1));
        assert_eq!(evening.examples[0]["symbol"], "005930");
        assert_eq!(evening.examples[0]["fields"], json!(["volume"]));
        let basis = nov4.basis.as_ref().expect("basis");
        assert_eq!((basis.compared, basis.matched), (1, 1));
        let nov5 = r.sessions[2].evening.as_ref().expect("evening");
        assert_eq!((nov5.compared, nov5.official_only), (19, 1));
        assert_eq!(nov5.cover_ppm, Some(950_000));
        // The 9 Nov reads have no official bar yet: no comparison, PENDING.
        assert!(r.sessions[0].evening.is_none() && r.sessions[0].official == 0);
    }

    #[test]
    fn cover_and_the_pass_run() {
        let official: BTreeMap<String, Bar> = (0..20)
            .map(|i| (format!("{i:06}"), bar(1_000, 5)))
            .collect();
        let reads: Vec<KisRead> = (0..18)
            .map(|i| read(&format!("{i:06}"), 3, kst(3, 19), Some(bar(1_000, 5))))
            .collect();
        let by: BTreeMap<String, &KisRead> = reads.iter().map(|r| (r.symbol.clone(), r)).collect();
        let t = compare(&official, &by);
        assert_eq!(t.cover_ppm, Some(900_000));
        assert_eq!(verdict(20, Some(&t)), "SHORT");
        assert_eq!(verdict(0, Some(&t)), "PENDING");
        assert_eq!(verdict(20, None), "NO_EVENING");
        // Five matching sessions in a row: PASS.
        let mut book = BTreeMap::new();
        let mut all = Vec::new();
        for d in [2, 3, 4, 5, 6] {
            book.insert(day(d), official.clone());
            for i in 0..20 {
                all.push(read(&format!("{i:06}"), d, kst(d, 19), Some(bar(1_000, 5))));
            }
        }
        let r = report(&all, &book, kst(9, 9));
        assert_eq!(r.consecutive_match, 5);
        assert!(r.pass);
        // A turnover only one side states is not compared; a price off is.
        let mut other = bar(1_000, 5);
        other.turnover = None;
        assert!(fields_differ(&other, &bar(1_000, 5)).is_empty());
        other.close += 1;
        assert_eq!(fields_differ(&other, &bar(1_000, 5)), ["close"]);
        assert_eq!(whole(1_234_000, 3), Some(1_234));
        assert_eq!(whole(1_234_500, 3), None);
    }
}
