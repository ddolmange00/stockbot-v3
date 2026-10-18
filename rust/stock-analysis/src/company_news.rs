//! The company news the company analysis reads (`company_news.v1`): the US Finnhub
//! `/company-news` reads of the US coverage that `stock-filings finnhub-pass` makes daily
//! (company_analysis US port, 8f handover 2026-10-15) and the KR Naver news searches of the KR
//! coverage that `stock-surface kr-company-news` makes daily (company_analysis KR port, lead 6e
//! 2026-10-15), so the analysis reads the lake instead of calling either live.
//!
//! # US (Finnhub)
//!
//! * `ITEM` rows: one per news item a read listed — headline, source, URL, summary, category,
//!   related tickers and the publication instant as Finnhub states them. The `item_key` is the
//!   retired Python's evidence revision (`finnhub_news_` + the first 24 hex of
//!   sha256(`symbol ␟ published ISO ␟ headline ␟ url`), `␟` = U+001F), so the analysis' evidence
//!   revisions stay continuous; an edited headline or URL is another item, both kept. An entry
//!   without a headline or a publication instant is no item (the Python's parse rule).
//! * `READ` rows: one per ticker and New York read day — `OK` (items listed) · `EMPTY` (none) ·
//!   `FAILED:<code>` (the read failed; `FAILED:UNRESOLVED` = the symbol master did not resolve the
//!   ticker and Finnhub was not asked) — with the window asked and the number of items listed: a
//!   reader tells "no news" from "not read". A second read of the day replaces the first.
//! * PIT: an item's `available_at_ns` = the first receipt that listed it (kept when merged: a
//!   back-dated cutoff never sees an item Finnhub served later), `last_seen_ns` the latest. A reader
//!   keeps items whose `available_at_ns` and `published_at_ns` are both at or before its cutoff.
//!
//! # KR (Naver)
//!
//! * `ITEM` rows are the search's raw items — no relevance filter here: every reader applies the
//!   retired Python's relevance rule over them when it reads ([`crate::news_relevance`] through
//!   [`crate::screen_sources::news_entry`] — the screen, the company analysis, the desk's alert
//!   feed), so the rule stays in one place and is reproducible at any cutoff. Kept as Naver sent
//!   them: `headline` =
//!   the title with its `<b>` highlights and entities, `summary` = the description, `url` =
//!   `originallink`, else `link` (the Python's rule), `published_at_ns` = the `pubDate` (an item
//!   without a parseable dated `pubDate` is no item, as the Python skipped it). `name_queried` =
//!   the company name the search asked (the relevance rule reads it). The `item_key` is a
//!   collection identity (`naver_` + the first 24 hex of sha256(`ticker ␟ pubDate as sent ␟ title
//!   as sent ␟ url`)), not the Python's evidence revision — the builder computes that from the
//!   cleaned title.
//! * `READ` rows: one per ticker and Seoul read day — `OK` · `EMPTY` · `FAILED:<code>`
//!   (`FAILED:UNRESOLVED` = the KR symbol master did not resolve the ticker, `FAILED:NO_NAME` = no
//!   company name to search; Naver not asked) — with `name_queried` and the items listed.
//! * **21 days** (Naver Search API terms K1 — no lasting storage; lead 2026-10-18): a KR item is
//!   judged a job interval ahead ([`kr_due`], [`KR_PRUNE_INTERVAL_NS`] — the daily job's one prune
//!   a day), so none is held past [`KR_KEEP_DAYS`] days from its publication before the next
//!   prune: one already due at its pass is never stored ([`commit`] drops it), and [`prune`]
//!   rewrites the KR partitions without the items due at its clock, retires a partition left with
//!   no row under the terms
//!   ([`stock_lake::retire::RetireCause::TermsExpiry`] — read as holding none, [`read_partition`])
//!   and, the lake's reader grace after its last write, collects in the same run every older
//!   generation that still held them (module doc of [`prune`]). An item published within the
//!   window cannot have been stored longer than it.
//!   No document holds an item's text, and no count or tone of it outlives it (K1 2.3, G2-T4
//!   2026-10-19): the screen and the company analysis count the held items each run, the desk reads
//!   the titles from here at view time.
//!
//! # Both
//!
//! * `instrument_id` = the symbol master's permanent id at the read instant, `ticker` the symbol
//!   asked; `instrument_id` is null on a `FAILED:UNRESOLVED` read. The lake key is (`ticker`,
//!   `item_key`): a null cannot key the lake, and the item key already names the ticker.
//! * Partition `market=<M>/month=<YYYY-MM>/bucket=<NN>` — an item's UTC month of publication, a
//!   read's UTC month of its receipt, the ticker's [`crate::statements::bucket_of`] bucket, so a
//!   commit rewrites bounded partitions and a one-stock reader ([`read_instrument`]) reads one
//!   bucket a month; rows ordered by instrument. An item whose publication month's partition was
//!   retired under the terms (KR, [`prune`]) is kept in the first later month, up to its receipt
//!   month, whose partition was not ([`commit`]): the lake takes no commit to a retired
//!   partition, and an item still inside the window can reach one — a ticker of the bucket first
//!   read after it (a read's partition, its receipt month, is never retired: read rows do not
//!   expire). Which month that is never changes for an item: a partition holding an item inside
//!   the window is not retired, and a retirement is permanent. Every reader reads the months from
//!   its window's start to its cutoff, so it reads that month too. A commit merges the fresh rows
//!   into each partition it touches and writes it whole (an item seen again moves its
//!   `last_seen_ns`, so the read months are rewritten each pass).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray};
use chrono::NaiveDate;
use serde_json::Value;
use stock_lake::analysis_schema::{COMPANY_NEWS_DATASET, COMPANY_NEWS_V1, company_news_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::docstore::sha256_hex;
use crate::error::{AnalysisError, Result, invalid};
use crate::ingest::read_committed;
use crate::statements::{BUCKETS, bucket_of};
use crate::table::{Cell, Table, column, opt_date, opt_i64, opt_str};

/// The US rows' source id.
pub const SOURCE_ID: &str = "finnhub_company_news";
/// The endpoint the US rows came from.
pub const SOURCE_REVISION: &str = "finnhub:/company-news";
/// The KR rows' source id.
pub const NAVER_SOURCE_ID: &str = "naver_news_search";
/// The endpoint the KR rows came from.
pub const NAVER_SOURCE_REVISION: &str = "naver:/v1/search/news.json";
/// The US market.
pub const US: &str = "US";
/// The KR market.
pub const KR: &str = "KR";
/// An item row.
pub const ITEM: &str = "ITEM";
/// A read row.
pub const READ: &str = "READ";
/// A read that listed items.
pub const OK: &str = "OK";
/// A read that listed none.
pub const EMPTY: &str = "EMPTY";
/// The status of a ticker the symbol master did not resolve (the source not asked).
pub const UNRESOLVED: &str = "FAILED:UNRESOLVED";
/// The status of a KR ticker without a company name to search (Naver not asked).
pub const NO_NAME: &str = "FAILED:NO_NAME";
/// The lake key.
pub const KEY_COLUMNS: [&str; 2] = ["ticker", "item_key"];
/// Days a KR (Naver) item is kept after its publication (module doc).
pub const KR_KEEP_DAYS: i64 = 21;
/// The KR news job's interval: `scripts/ops/data_jobs/kr_company_news.py` runs one Naver pass and
/// one [`prune`] a Seoul day (its scheduled task, daily 16:10 KST). A KR item is judged this far
/// ahead ([`kr_due`]), so none is held past [`KR_KEEP_DAYS`] before the next prune (lead
/// 2026-10-18; the readers' window stays [`kr_expired`] at their cutoff, so a screen may show an
/// item a day less). The job's schedule and this value change together.
pub const KR_PRUNE_INTERVAL_NS: i64 = DAY_NS;
/// The writer of [`prune`]'s retirements.
pub const PRUNE_WRITER: &str = "prune-news";
const DAY_NS: i64 = 86_400_000_000_000;

/// Whether `row` is a KR item that may not be held at `at_ns`: one that would be past
/// [`KR_KEEP_DAYS`] before the next prune ([`kr_expired`] [`KR_PRUNE_INTERVAL_NS`] ahead) — what
/// [`commit`] never stores and [`prune`] deletes.
pub fn kr_due(row: &NewsRow, at_ns: i64) -> bool {
    kr_expired(row, at_ns.saturating_add(KR_PRUNE_INTERVAL_NS))
}

/// Whether `row` is a KR read whose derived cells may not be held at `at_ns`: received more than
/// [`KR_KEEP_DAYS`] before the next prune ([`kr_due`]'s clock) and still stating `items` (the number
/// of Naver items it listed) or `window_from` (the day after its oldest listed item) — K1 2.3,
/// derived works too (lead 2026-10-19). The row itself stays: its day, status and the name asked
/// are the collector's own record.
pub fn kr_read_due(row: &NewsRow, at_ns: i64) -> bool {
    row.market == KR
        && row.is_read()
        && (row.items.is_some() || row.window_from.is_some())
        && row.available_at_ns
            < at_ns
                .saturating_add(KR_PRUNE_INTERVAL_NS)
                .saturating_sub(KR_KEEP_DAYS * DAY_NS)
}

/// Whether `row` is a KR item published more than [`KR_KEEP_DAYS`] days before `at_ns` (a reader's
/// window at its cutoff; the storage rule is [`kr_due`]).
pub fn kr_expired(row: &NewsRow, at_ns: i64) -> bool {
    row.market == KR
        && !row.is_read()
        && row
            .published_at_ns
            .is_none_or(|p| p < at_ns - KR_KEEP_DAYS * DAY_NS)
}

/// One `company_news.v1` row (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct NewsRow {
    /// `US` · `KR`.
    pub market: String,
    /// [`ITEM`] · [`READ`].
    pub row_kind: String,
    /// The permanent id at the read instant (`None` on a [`UNRESOLVED`] read).
    pub instrument_id: Option<String>,
    /// The symbol asked.
    pub ticker: String,
    /// The company name a KR search asked (`None` for US rows).
    pub name_queried: Option<String>,
    /// `finnhub_news_<24 hex>` · `naver_<24 hex>` · `read|<YYYY-MM-DD>`.
    pub item_key: String,
    /// Finnhub's `id`.
    pub provider_id: Option<i64>,
    /// Finnhub's `datetime`, UTC ns.
    pub published_at_ns: Option<i64>,
    /// The headline.
    pub headline: Option<String>,
    /// The publisher Finnhub names.
    pub source: Option<String>,
    /// The article's URL.
    pub url: Option<String>,
    /// Finnhub's summary.
    pub summary: Option<String>,
    /// Finnhub's category.
    pub category: Option<String>,
    /// Finnhub's related tickers.
    pub related: Option<String>,
    /// A read's window start (Date32).
    pub window_from: Option<i32>,
    /// A read's window end (Date32).
    pub window_to: Option<i32>,
    /// A read's number of items listed.
    pub items: Option<i64>,
    /// A read's status.
    pub status: Option<String>,
    /// The first receipt that listed it, UTC ns.
    pub available_at_ns: i64,
    /// The latest receipt that listed it, UTC ns.
    pub last_seen_ns: i64,
    /// [`SOURCE_ID`].
    pub source_id: String,
    /// [`SOURCE_REVISION`].
    pub source_revision: String,
    /// The pass that collected it, UTC ns.
    pub collected_at_ns: i64,
}

impl NewsRow {
    /// A read row.
    pub fn is_read(&self) -> bool {
        self.row_kind == READ
    }

    /// The row's partition month (`YYYY-MM`, module doc).
    ///
    /// # Errors
    ///
    /// An item without a publication instant.
    pub fn month(&self) -> Result<String> {
        let at = if self.is_read() {
            self.available_at_ns
        } else {
            self.published_at_ns.ok_or_else(|| {
                invalid(format!(
                    "company_news: {} has no publication",
                    self.item_key
                ))
            })?
        };
        Ok(chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(at)
            .format("%Y-%m")
            .to_string())
    }

    /// The row's instrument bucket (module doc).
    pub fn bucket(&self) -> u32 {
        bucket_of(&self.ticker)
    }

    fn order(&self) -> (&str, &str, &str) {
        (
            self.instrument_id.as_deref().unwrap_or_default(),
            &self.ticker,
            &self.item_key,
        )
    }
}

/// `market=<M>/month=<YYYY-MM>/bucket=<NN>`.
pub fn partition(market: &str, month: &str, bucket: u32) -> String {
    format!("market={market}/month={month}/bucket={bucket:02}")
}

/// The retired Python's evidence revision of an item (module doc): `published_at_s` = Finnhub's
/// `datetime`, seconds.
pub fn item_key(symbol: &str, published_at_s: i64, headline: &str, url: &str) -> Option<String> {
    let published = chrono::DateTime::<chrono::Utc>::from_timestamp(published_at_s, 0)?
        .format("%Y-%m-%dT%H:%M:%S+00:00")
        .to_string();
    let digest =
        sha256_hex(format!("{symbol}\u{1f}{published}\u{1f}{headline}\u{1f}{url}").as_bytes());
    Some(format!("finnhub_news_{}", &digest[..24]))
}

/// A read row's key.
pub fn read_key(day: NaiveDate) -> String {
    format!("read|{}", day.format("%Y-%m-%d"))
}

fn text(entry: &Value, name: &str) -> Option<String> {
    let value = entry[name].as_str()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// The item row of one entry of a read of `ticker` (`instrument` at the read), received at
/// `received_ns` by the pass of `collected_ns`; `None` without a headline or a positive
/// `datetime`.
pub fn item(
    entry: &Value,
    ticker: &str,
    instrument: &str,
    received_ns: i64,
    collected_ns: i64,
) -> Option<NewsRow> {
    let headline = text(entry, "headline")?;
    let seconds = match &entry["datetime"] {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|v| v.trunc() as i64))?,
        _ => return None,
    };
    if seconds <= 0 {
        return None;
    }
    let url = entry["url"].as_str().map(str::trim).unwrap_or_default();
    Some(NewsRow {
        market: US.to_owned(),
        row_kind: ITEM.to_owned(),
        instrument_id: Some(instrument.to_owned()),
        ticker: ticker.to_owned(),
        name_queried: None,
        item_key: item_key(ticker, seconds, &headline, url)?,
        provider_id: entry["id"].as_i64(),
        published_at_ns: seconds.checked_mul(1_000_000_000),
        headline: Some(headline),
        source: text(entry, "source"),
        url: (!url.is_empty()).then(|| url.to_owned()),
        summary: text(entry, "summary"),
        category: text(entry, "category"),
        related: text(entry, "related"),
        window_from: None,
        window_to: None,
        items: None,
        status: None,
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_id: SOURCE_ID.to_owned(),
        source_revision: SOURCE_REVISION.to_owned(),
        collected_at_ns: collected_ns,
    })
}

/// The read row of `ticker` on New York `day` (module doc).
#[allow(clippy::too_many_arguments)]
pub fn read_row(
    ticker: &str,
    instrument: Option<&str>,
    day: NaiveDate,
    window: Option<(NaiveDate, NaiveDate)>,
    items: Option<i64>,
    status: &str,
    received_ns: i64,
    collected_ns: i64,
) -> NewsRow {
    NewsRow {
        market: US.to_owned(),
        row_kind: READ.to_owned(),
        instrument_id: instrument.map(str::to_owned),
        ticker: ticker.to_owned(),
        name_queried: None,
        item_key: read_key(day),
        provider_id: None,
        published_at_ns: None,
        headline: None,
        source: None,
        url: None,
        summary: None,
        category: None,
        related: None,
        window_from: window.map(|(from, _)| crate::time::date32(from)),
        window_to: window.map(|(_, to)| crate::time::date32(to)),
        items,
        status: Some(status.to_owned()),
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_id: SOURCE_ID.to_owned(),
        source_revision: SOURCE_REVISION.to_owned(),
        collected_at_ns: collected_ns,
    }
}

/// The KR item key (module doc): `naver_` + sha256(`ticker ␟ pubDate as sent ␟ title as sent ␟
/// url`)[..24].
pub fn naver_key(ticker: &str, pub_date: &str, title: &str, url: &str) -> String {
    let digest = sha256_hex(format!("{ticker}\u{1f}{pub_date}\u{1f}{title}\u{1f}{url}").as_bytes());
    format!("naver_{}", &digest[..24])
}

/// One raw item of a KR search (module doc): the search of `name` for `ticker` (`instrument` at
/// the read), the item's `pubDate` as sent and its instant, the title and description as sent and
/// the URL by the Python's rule, received at `received_ns` by the run of `collected_ns`.
#[allow(clippy::too_many_arguments)]
pub fn naver_item(
    ticker: &str,
    instrument: &str,
    name: &str,
    pub_date: &str,
    published_at_ns: i64,
    title: &str,
    description: &str,
    url: &str,
    received_ns: i64,
    collected_ns: i64,
) -> NewsRow {
    let stated = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    NewsRow {
        market: KR.to_owned(),
        row_kind: ITEM.to_owned(),
        instrument_id: Some(instrument.to_owned()),
        ticker: ticker.to_owned(),
        name_queried: Some(name.to_owned()),
        item_key: naver_key(ticker, pub_date, title, url),
        provider_id: None,
        published_at_ns: Some(published_at_ns),
        headline: stated(title),
        source: None,
        url: stated(url),
        summary: stated(description),
        category: None,
        related: None,
        window_from: None,
        window_to: None,
        items: None,
        status: None,
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_id: NAVER_SOURCE_ID.to_owned(),
        source_revision: NAVER_SOURCE_REVISION.to_owned(),
        collected_at_ns: collected_ns,
    }
}

/// The read row of a KR search of `ticker` on Seoul `day` (module doc): `name` the name asked
/// (`None` on [`NO_NAME`]).
#[allow(clippy::too_many_arguments)]
pub fn naver_read_row(
    ticker: &str,
    instrument: Option<&str>,
    name: Option<&str>,
    day: NaiveDate,
    items: Option<i64>,
    status: &str,
    received_ns: i64,
    collected_ns: i64,
) -> NewsRow {
    NewsRow {
        market: KR.to_owned(),
        row_kind: READ.to_owned(),
        instrument_id: instrument.map(str::to_owned),
        ticker: ticker.to_owned(),
        name_queried: name.map(str::to_owned),
        item_key: read_key(day),
        provider_id: None,
        published_at_ns: None,
        headline: None,
        source: None,
        url: None,
        summary: None,
        category: None,
        related: None,
        window_from: None,
        window_to: None,
        items,
        status: Some(status.to_owned()),
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_id: NAVER_SOURCE_ID.to_owned(),
        source_revision: NAVER_SOURCE_REVISION.to_owned(),
        collected_at_ns: collected_ns,
    }
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[NewsRow]) -> Result<RecordBatch> {
    let table = Table::new(company_news_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "row_kind", s(&r.row_kind))?;
        table.set(
            &mut c,
            "instrument_id",
            Cell::opt_str(r.instrument_id.clone()),
        )?;
        table.set(&mut c, "ticker", s(&r.ticker))?;
        table.set(
            &mut c,
            "name_queried",
            Cell::opt_str(r.name_queried.clone()),
        )?;
        table.set(&mut c, "item_key", s(&r.item_key))?;
        table.set(&mut c, "provider_id", Cell::opt_i64(r.provider_id))?;
        table.set(&mut c, "published_at_ns", Cell::opt_i64(r.published_at_ns))?;
        table.set(&mut c, "headline", Cell::opt_str(r.headline.clone()))?;
        table.set(&mut c, "source", Cell::opt_str(r.source.clone()))?;
        table.set(&mut c, "url", Cell::opt_str(r.url.clone()))?;
        table.set(&mut c, "summary", Cell::opt_str(r.summary.clone()))?;
        table.set(&mut c, "category", Cell::opt_str(r.category.clone()))?;
        table.set(&mut c, "related", Cell::opt_str(r.related.clone()))?;
        table.set(&mut c, "window_from", Cell::opt_date(r.window_from))?;
        table.set(&mut c, "window_to", Cell::opt_date(r.window_to))?;
        table.set(&mut c, "items", Cell::opt_i64(r.items))?;
        table.set(&mut c, "status", Cell::opt_str(r.status.clone()))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "last_seen_ns", Cell::I64(r.last_seen_ns))?;
        table.set(&mut c, "source_id", s(&r.source_id))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(r.collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<NewsRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let i = |name: &str| column::<Int64Array>(batch, name);
    let d = |name: &str| column::<Date32Array>(batch, name);
    let (market, kind, instrument, ticker, name, key) = (
        s("market")?,
        s("row_kind")?,
        s("instrument_id")?,
        s("ticker")?,
        s("name_queried")?,
        s("item_key")?,
    );
    let (headline, source, url, summary, category, related, status) = (
        s("headline")?,
        s("source")?,
        s("url")?,
        s("summary")?,
        s("category")?,
        s("related")?,
        s("status")?,
    );
    let (source_id, revision) = (s("source_id")?, s("source_revision")?);
    let (provider_id, published, items) = (i("provider_id")?, i("published_at_ns")?, i("items")?);
    let (available, last_seen, collected) = (
        i("available_at_ns")?,
        i("last_seen_ns")?,
        i("collected_at_ns")?,
    );
    let (from, to) = (d("window_from")?, d("window_to")?);
    let owned = |array: &StringArray, k: usize| opt_str(array, k).map(str::to_owned);
    Ok((0..batch.num_rows())
        .map(|k| NewsRow {
            market: market.value(k).to_owned(),
            row_kind: kind.value(k).to_owned(),
            instrument_id: owned(instrument, k),
            ticker: ticker.value(k).to_owned(),
            name_queried: owned(name, k),
            item_key: key.value(k).to_owned(),
            provider_id: opt_i64(provider_id, k),
            published_at_ns: opt_i64(published, k),
            headline: owned(headline, k),
            source: owned(source, k),
            url: owned(url, k),
            summary: owned(summary, k),
            category: owned(category, k),
            related: owned(related, k),
            window_from: opt_date(from, k),
            window_to: opt_date(to, k),
            items: opt_i64(items, k),
            status: owned(status, k),
            available_at_ns: available.value(k),
            last_seen_ns: last_seen.value(k),
            source_id: source_id.value(k).to_owned(),
            source_revision: revision.value(k).to_owned(),
            collected_at_ns: collected.value(k),
        })
        .collect())
}

/// Every row of one partition (empty when nothing is committed, or when the partition was
/// retired under the terms — its rows were deleted, module doc).
///
/// # Errors
///
/// The partition cannot be read or did not verify; it was retired for another cause.
pub fn read_partition(lake: &Path, market: &str, month: &str, bucket: u32) -> Result<Vec<NewsRow>> {
    Ok(read_held(lake, &partition(market, month, bucket))?
        .map(|(_, rows)| rows)
        .unwrap_or_default())
}

/// The rows of partition `name` and the generation they were read at; `None` when nothing is
/// committed or the partition was retired under the terms — before the lake's gc collected it
/// (the named read refuses, the marker says why) and after (no `CURRENT`).
fn read_held(lake: &Path, name: &str) -> Result<Option<(u64, Vec<NewsRow>)>> {
    let committed = match read_committed(lake, COMPANY_NEWS_DATASET, name) {
        Ok(committed) => committed,
        Err(AnalysisError::Lake(stock_lake::error::LakeError::Retired { .. }))
            if terms_retired(lake, name)? =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let Some((generation, batches)) = committed else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok(Some((generation, out)))
}

/// Whether partition `name` was retired under the terms
/// ([`stock_lake::retire::RetireCause::TermsExpiry`]).
///
/// # Errors
///
/// A marker that cannot be read (never read as "not retired").
pub fn terms_retired(lake: &Path, name: &str) -> Result<bool> {
    let dir = stock_lake::layout::partition_dir(lake, COMPANY_NEWS_DATASET, name)?;
    Ok(stock_lake::retire::read_marker(&dir)?
        .is_some_and(|m| m.cause == stock_lake::retire::RetireCause::TermsExpiry))
}

/// The `YYYY-MM` after `month`.
fn next_month(month: &str) -> Result<String> {
    NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")
        .ok()
        .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
        .map(|d| d.format("%Y-%m").to_string())
        .ok_or_else(|| invalid(format!("company_news: no month after {month:?}")))
}

/// The month `row` is kept in (module doc): a read's receipt month; an item's publication month,
/// or the first later one up to its receipt month whose partition was not retired under the
/// terms. `retired` caches the markers read.
fn home_month(lake: &Path, row: &NewsRow, retired: &mut HashMap<String, bool>) -> Result<String> {
    let mut month = row.month()?;
    if row.is_read() {
        return Ok(month);
    }
    let receipt = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(row.available_at_ns)
        .format("%Y-%m")
        .to_string();
    loop {
        let name = partition(&row.market, &month, row.bucket());
        let gone = match retired.get(&name) {
            Some(gone) => *gone,
            None => {
                let gone = terms_retired(lake, &name)?;
                retired.insert(name, gone);
                gone
            }
        };
        if !gone {
            return Ok(month);
        }
        if month >= receipt {
            return Err(invalid(format!(
                "company_news: {} {} — every month from its publication to its receipt \
                 ({receipt}) was retired under the terms",
                row.ticker, row.item_key
            )));
        }
        month = next_month(&month)?;
    }
}

/// Every row of `market`'s month (every bucket).
///
/// # Errors
///
/// A partition cannot be read or did not verify.
pub fn read_market_month(lake: &Path, market: &str, month: &str) -> Result<Vec<NewsRow>> {
    let mut out = Vec::new();
    for bucket in 0..BUCKETS {
        out.extend(read_partition(lake, market, month, bucket)?);
    }
    Ok(out)
}

/// Every row of one US month (every bucket) — the US readers' month.
///
/// # Errors
///
/// A partition cannot be read or did not verify.
pub fn read_month(lake: &Path, month: &str) -> Result<Vec<NewsRow>> {
    read_market_month(lake, US, month)
}

/// The rows of `market` ticker `ticker` in `months` — its bucket alone each month.
///
/// # Errors
///
/// A partition cannot be read or did not verify.
pub fn read_instrument(
    lake: &Path,
    market: &str,
    ticker: &str,
    months: &[String],
) -> Result<Vec<NewsRow>> {
    let bucket = bucket_of(ticker);
    let mut out = Vec::new();
    for month in months {
        out.extend(
            read_partition(lake, market, month, bucket)?
                .into_iter()
                .filter(|row| row.ticker == ticker),
        );
    }
    Ok(out)
}

/// `held` with `fresh` merged in (module doc): an item already held keeps its first receipt and
/// takes the later `last_seen_ns`; a read of a day already held is replaced by the later one; the
/// rest is added. Ordered by instrument, ticker, key.
pub fn merge(held: Vec<NewsRow>, fresh: Vec<NewsRow>) -> Vec<NewsRow> {
    let mut rows: BTreeMap<(String, String), NewsRow> = BTreeMap::new();
    for row in held.into_iter().chain(fresh) {
        match rows.entry((row.ticker.clone(), row.item_key.clone())) {
            Entry::Vacant(slot) => {
                slot.insert(row);
            }
            Entry::Occupied(mut slot) => {
                let kept = slot.get_mut();
                if kept.is_read() {
                    if row.available_at_ns >= kept.available_at_ns {
                        *kept = row;
                    }
                } else {
                    kept.last_seen_ns = kept.last_seen_ns.max(row.last_seen_ns);
                }
            }
        }
    }
    let mut out: Vec<NewsRow> = rows.into_values().collect();
    out.sort_by(|a, b| a.order().cmp(&b.order()));
    out
}

/// Merges `fresh` into each partition it touches ([`merge`]) and commits them (a partition whose
/// content did not change writes nothing); an item goes to its month by the module doc's rule
/// (its publication month, unless that partition was retired under the terms).
///
/// # Errors
///
/// An item without a publication instant; a partition that cannot be read; an item whose every
/// month up to its receipt was retired; a row the contract refuses; the lake refused a commit
/// (the partitions before it stay committed).
pub fn commit(lake: &Path, fresh: Vec<NewsRow>) -> Result<Vec<CommitReport>> {
    let mut by_partition: BTreeMap<(String, String, u32), Vec<NewsRow>> = BTreeMap::new();
    let mut retired: HashMap<String, bool> = HashMap::new();
    // A KR item due at its pass (past the 21 days before the next prune) is never stored (module
    // doc).
    for row in fresh.into_iter().filter(|r| !kr_due(r, r.collected_at_ns)) {
        let key = (
            row.market.clone(),
            home_month(lake, &row, &mut retired)?,
            row.bucket(),
        );
        by_partition.entry(key).or_default().push(row);
    }
    let mut out = Vec::new();
    for ((market, month, bucket), rows) in by_partition {
        let (source_id, revision) = if market == KR {
            (NAVER_SOURCE_ID, NAVER_SOURCE_REVISION)
        } else {
            (SOURCE_ID, SOURCE_REVISION)
        };
        let merged = merge(read_partition(lake, &market, &month, bucket)?, rows);
        out.push(commit_one(
            lake,
            COMPANY_NEWS_DATASET,
            COMPANY_NEWS_V1,
            &partition(&market, &month, bucket),
            batch(&merged)?,
            &KEY_COLUMNS,
            &[format!("source:{source_id}:{revision}")],
        )?);
    }
    Ok(out)
}

/// What [`prune`] found or did.
#[derive(Clone, Debug, Default)]
pub struct PruneReport {
    /// KR partitions read.
    pub partitions: usize,
    /// Items past the window found.
    pub expired: usize,
    /// Reads past the window whose `items` and `window_from` were (`write`) or are to be blanked
    /// ([`kr_read_due`]).
    pub reads_blanked: usize,
    /// Partitions rewritten without them (`write`) or to rewrite (dry run).
    pub rewritten: Vec<String>,
    /// Partitions whose every row was past the window, retired under the terms (`write`) or to
    /// retire (dry run).
    pub retired: Vec<String>,
    /// The commits made.
    pub commits: Vec<CommitReport>,
    /// The clock of the collection — the lake's reader grace after the last write (`write`).
    pub collected_at_ns: Option<i64>,
    /// Generations collected (partition, generations): every one behind `CURRENT` — the older
    /// ones that held the expired items, the one this run superseded — and a retired
    /// partition's, `CURRENT` included.
    pub collected: Vec<(String, Vec<u64>)>,
    /// Generations left in the reader grace at the collection (partition, generations): only one
    /// superseded by a commit made meanwhile (a collector pass during the wait) — it holds no item
    /// past the window that `CURRENT` does not, and the next run collects it.
    pub kept_for_readers: Vec<(String, Vec<u64>)>,
    /// Partitions whose collection failed (files left, never rows: the next run collects them).
    pub gc_errors: Vec<(String, String)>,
}

/// The KR months the lake holds (`market=KR/month=<YYYY-MM>` directories).
fn kr_months(lake: &Path) -> Result<Vec<String>> {
    let dir =
        stock_lake::layout::partition_dir(lake, COMPANY_NEWS_DATASET, &format!("market={KR}"))?;
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out: Vec<String> = stock_lake::layout::list_dir(&dir)?
        .into_iter()
        .filter(|(_, is_dir)| *is_dir)
        .filter_map(|(name, _)| name.strip_prefix("month=").map(str::to_string))
        .collect();
    out.sort();
    Ok(out)
}

/// Rewrites every KR partition without its items due at `now_ns` ([`kr_due`]: past
/// [`KR_KEEP_DAYS`] days from their publication at `now_ns` + [`KR_PRUNE_INTERVAL_NS`], the next
/// run's clock — module doc) when `write`, else only counts them; every item stored, whenever it
/// was (정민님 approved deleting the earlier store, 2026-10-18). Read rows stay, their derived cells
/// (`items`, `window_from`) blanked once due ([`kr_read_due`], lead 2026-10-19) — the day, the
/// status and the name asked remain, no article text.
///
/// A partition every row of which is past the window — a bucket's items of a month the next
/// month's reads listed, no read of that bucket falling in the month itself (the collector's
/// first month, a gap in its runs, a ticker first read then) — cannot be rewritten (the lake
/// refuses an empty commit): it is retired under the terms
/// ([`stock_lake::retire::RetireCause::TermsExpiry`], no successor, the reason stated in the
/// marker; lead 2026-10-18), read from then on as holding none ([`read_partition`]), and a later
/// item of its month goes to the next month ([`commit`]).
///
/// Then, in the same run, every KR partition is collected ([`stock_lake::compaction`]), so no
/// generation keeps an expired item past the run: `settle` is given the instant the lake's
/// reader grace ([`stock_lake::compaction::DEFAULT_MIN_GRACE_NS`], the window a read that resolved
/// `CURRENT` has to open its files in) has passed since the last write, waits for it and returns
/// the clock; every generation behind `CURRENT` superseded longer than that grace ago goes
/// (`gc_plan` with the grace measured from the supersession — the one this run superseded
/// included), and a retired partition's every generation, `CURRENT` included (`gc_retired`, its
/// grace from the marker). `settle(i64::MIN)` = the clock now (the retirements are stamped with
/// it). A dry run writes, waits for and collects nothing.
///
/// # Errors
///
/// A partition or marker that cannot be read; a row the contract refuses; the lake refused a
/// commit or a retirement (the partitions before it stay written; nothing is collected).
pub fn prune(
    lake: &Path,
    now_ns: i64,
    write: bool,
    settle: &mut dyn FnMut(i64) -> i64,
) -> Result<PruneReport> {
    use stock_lake::compaction::DEFAULT_MIN_GRACE_NS;
    use stock_lake::retire::{RetireCause, RetireRequest, retire_partition};
    let prunable = |r: &NewsRow| kr_due(r, now_ns);
    let reason = format!(
        "Naver Search API terms K1: every row an item past {KR_KEEP_DAYS} days from its \
         publication before the next prune (stock-analysis prune-news)"
    );
    let mut report = PruneReport::default();
    // (partition, retired) — what the collection visits.
    let mut held: Vec<(String, bool)> = Vec::new();
    let mut last_write: Option<i64> = None;
    for month in kr_months(lake)? {
        for bucket in 0..BUCKETS {
            let name = partition(KR, &month, bucket);
            let Some((generation, rows)) = read_held(lake, &name)? else {
                // Retired under the terms by an earlier run whose collection did not finish.
                if terms_retired(lake, &name)? && current_held(lake, &name)? {
                    held.push((name, true));
                }
                continue;
            };
            report.partitions += 1;
            let before = rows.len();
            let mut blanked = 0;
            let kept: Vec<NewsRow> = rows
                .into_iter()
                .filter(|r| !prunable(r))
                .map(|mut r| {
                    if kr_read_due(&r, now_ns) {
                        r.items = None;
                        r.window_from = None;
                        blanked += 1;
                    }
                    r
                })
                .collect();
            let expired = before - kept.len();
            report.expired += expired;
            report.reads_blanked += blanked;
            if expired > 0 && kept.is_empty() {
                report.retired.push(name.clone());
                if write {
                    let at = settle(i64::MIN);
                    retire_partition(&RetireRequest {
                        root: lake,
                        dataset: COMPANY_NEWS_DATASET,
                        partition: &name,
                        generation,
                        successors: &[],
                        cause: RetireCause::TermsExpiry,
                        writer_id: PRUNE_WRITER,
                        reason: &reason,
                        now_ns: at,
                    })?;
                    last_write = Some(settle(i64::MIN));
                }
                held.push((name, true));
                continue;
            }
            if expired > 0 || blanked > 0 {
                report.rewritten.push(name.clone());
                if write {
                    let commit = commit_one(
                        lake,
                        COMPANY_NEWS_DATASET,
                        COMPANY_NEWS_V1,
                        &name,
                        batch(&kept)?,
                        &KEY_COLUMNS,
                        &[
                            format!("source:{NAVER_SOURCE_ID}:{NAVER_SOURCE_REVISION}"),
                            format!("prune:kr_keep_days={KR_KEEP_DAYS}"),
                        ],
                    )?;
                    if commit.written {
                        last_write = Some(settle(i64::MIN));
                    }
                    report.commits.push(commit);
                }
            }
            held.push((name, false));
        }
    }
    if !write {
        return Ok(report);
    }
    let clock = settle(last_write.map_or(i64::MIN, |at| {
        at.saturating_add(DEFAULT_MIN_GRACE_NS).saturating_add(1)
    }));
    report.collected_at_ns = Some(clock);
    for (name, retired) in held {
        collect(lake, &name, retired, clock, &mut report);
    }
    Ok(report)
}

/// Whether partition `name` still has a `CURRENT` (a retired one keeps it until its collection).
fn current_held(lake: &Path, name: &str) -> Result<bool> {
    let dir = stock_lake::layout::partition_dir(lake, COMPANY_NEWS_DATASET, name)?;
    Ok(stock_lake::layout::current_path(&dir).is_file())
}

/// The lake's gc of `name` at `clock` (module doc of [`prune`]): a live partition's every
/// generation behind `CURRENT` superseded longer than the reader grace ago, a retired one's every
/// generation.
fn collect(lake: &Path, name: &str, retired: bool, clock: i64, report: &mut PruneReport) {
    use stock_lake::compaction::{
        DEFAULT_MIN_GRACE_NS, GcLimits, GcRequest, gc_plan, gc_retired, tombstone_planned,
    };
    let request = GcRequest {
        root: lake,
        dataset: COMPANY_NEWS_DATASET,
        partition: name,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: crate::docstore::QUARANTINE_GRACE_NS,
        now_ns: clock,
        pinned: &[],
    };
    let done = if retired {
        gc_retired(&request).map(|done| (done.collected, done.retained_in_grace))
    } else {
        let limits = GcLimits {
            superseded_grace_ns: DEFAULT_MIN_GRACE_NS,
        };
        gc_plan(&request, limits).and_then(|plan| {
            let kept = plan.retained_in_grace;
            tombstone_planned(&request, &plan.collected)?
                .finish()
                .map(|done| (done.collected, kept))
        })
    };
    match done {
        Ok((collected, kept)) => {
            if !collected.is_empty() {
                report.collected.push((name.to_string(), collected));
            }
            if !kept.is_empty() {
                report.kept_for_readers.push((name.to_string(), kept));
            }
        }
        Err(e) => report.gc_errors.push((name.to_string(), e.to_string())),
    }
}

/// Each `market` ticker's last read day among `months`' partitions (its read rows).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn read_days(
    lake: &Path,
    market: &str,
    months: &[String],
) -> Result<HashMap<String, NaiveDate>> {
    let mut out: HashMap<String, NaiveDate> = HashMap::new();
    for month in months {
        for row in read_market_month(lake, market, month)? {
            let Some(day) = row
                .item_key
                .strip_prefix("read|")
                .and_then(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
            else {
                continue;
            };
            let last = out.entry(row.ticker).or_insert(day);
            *last = (*last).max(day);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The item key is the Python's `finnhub_news_<_digest(symbol, published, title, url)>`:
    /// `hashlib.sha256("\x1f".join(...).encode()).hexdigest()[:24]` over the ISO publication with
    /// `+00:00`.
    #[test]
    fn the_item_key_is_the_pythons_evidence_revision() {
        let key = item_key(
            "AAPL",
            1_791_990_000,
            "Apple ships",
            "https://example.com/a",
        )
        .unwrap();
        let expected = sha256_hex(
            "AAPL\u{1f}2026-10-14T15:00:00+00:00\u{1f}Apple ships\u{1f}https://example.com/a"
                .as_bytes(),
        );
        assert_eq!(key, format!("finnhub_news_{}", &expected[..24]));
    }

    /// An entry becomes an item with its fields trimmed; no headline or no instant = no item.
    #[test]
    fn an_entry_becomes_an_item() {
        let entry = json!({"category": "company", "datetime": 1_791_990_000, "headline": " Apple ships ",
            "id": 7, "related": "AAPL", "source": "Yahoo", "summary": "", "url": " https://example.com/a "});
        let row = item(&entry, "AAPL", "US-000000015", 10, 9).unwrap();
        assert_eq!(row.headline.as_deref(), Some("Apple ships"));
        assert_eq!(row.url.as_deref(), Some("https://example.com/a"));
        assert_eq!(row.summary, None);
        assert_eq!(row.published_at_ns, Some(1_791_990_000_000_000_000));
        assert_eq!(row.month().unwrap(), "2026-10");
        assert_eq!(
            row.item_key,
            item_key(
                "AAPL",
                1_791_990_000,
                "Apple ships",
                "https://example.com/a"
            )
            .unwrap()
        );
        assert!(
            item(
                &json!({"datetime": 1, "headline": " "}),
                "AAPL",
                "US-1",
                1,
                1
            )
            .is_none()
        );
        assert!(
            item(
                &json!({"datetime": 0, "headline": "x"}),
                "AAPL",
                "US-1",
                1,
                1
            )
            .is_none()
        );
    }

    /// An item seen again keeps its first receipt and moves its last sighting; a read of the same
    /// day is replaced by the later one; the order is by instrument.
    #[test]
    fn a_merge_keeps_the_first_receipt() {
        let entry = json!({"datetime": 1_791_990_000, "headline": "Apple ships", "url": "u"});
        let first = item(&entry, "AAPL", "US-000000015", 100, 1).unwrap();
        let again = item(&entry, "AAPL", "US-000000015", 200, 2).unwrap();
        let read_a = read_row(
            "AAPL",
            Some("US-000000015"),
            day("2026-10-14"),
            None,
            Some(1),
            OK,
            100,
            1,
        );
        let read_b = read_row(
            "AAPL",
            Some("US-000000015"),
            day("2026-10-14"),
            None,
            Some(0),
            EMPTY,
            200,
            2,
        );
        let other = read_row(
            "MSFT",
            None,
            day("2026-10-14"),
            None,
            None,
            UNRESOLVED,
            150,
            2,
        );
        let merged = merge(vec![first, read_a], vec![again, read_b, other]);
        assert_eq!(merged.len(), 3);
        let kept = merged.iter().find(|r| !r.is_read()).unwrap();
        assert_eq!(
            (
                kept.available_at_ns,
                kept.last_seen_ns,
                kept.collected_at_ns
            ),
            (100, 200, 1)
        );
        let read = merged
            .iter()
            .find(|r| r.is_read() && r.ticker == "AAPL")
            .unwrap();
        assert_eq!(read.status.as_deref(), Some(EMPTY));
        assert_eq!(
            merged[0].ticker, "MSFT",
            "the unresolved read (no instrument) sorts first"
        );
    }

    /// A KR raw item keeps the title and description as sent, its key a collection identity over
    /// the ticker, the `pubDate` as sent, the title and the URL; the read names the query.
    #[test]
    fn a_naver_item_is_kept_raw() {
        let row = naver_item(
            "005930",
            "KR-000000335",
            "삼성전자",
            "Thu, 15 Oct 2026 09:10:00 +0900",
            1_792_023_000_000_000_000,
            "<b>삼성전자</b> 실적 &quot;호조&quot;",
            "",
            "https://news.example.com/a",
            10,
            9,
        );
        assert_eq!(row.market, KR);
        assert_eq!(
            row.headline.as_deref(),
            Some("<b>삼성전자</b> 실적 &quot;호조&quot;")
        );
        assert_eq!(row.summary, None);
        assert_eq!(row.name_queried.as_deref(), Some("삼성전자"));
        let expected = sha256_hex(
            "005930\u{1f}Thu, 15 Oct 2026 09:10:00 +0900\u{1f}<b>삼성전자</b> 실적 &quot;호조&quot;\u{1f}https://news.example.com/a"
                .as_bytes(),
        );
        assert_eq!(row.item_key, format!("naver_{}", &expected[..24]));
        assert_eq!(row.month().unwrap(), "2026-10");
        assert_eq!(row.bucket(), bucket_of("005930"));
        let read = naver_read_row(
            "005930",
            None,
            None,
            day("2026-10-15"),
            None,
            NO_NAME,
            10,
            9,
        );
        assert_eq!(
            (read.market.as_str(), read.item_key.as_str()),
            (KR, "read|2026-10-15")
        );
        assert_eq!(
            partition(KR, "2026-10", read.bucket()),
            format!("market=KR/month=2026-10/bucket={:02}", bucket_of("005930"))
        );
    }

    /// A KR item past the 21-day window is expired at a clock, due a job interval before (the next
    /// prune's clock); a read row and a US item never are.
    #[test]
    fn a_kr_item_expires_21_days_after_its_publication() {
        let row = naver_item(
            "005930",
            "KR-000000335",
            "삼성전자",
            "Thu, 15 Oct 2026 09:10:00 +0900",
            1_792_023_000_000_000_000,
            "t",
            "d",
            "u",
            10,
            9,
        );
        let day_ns = 86_400_000_000_000;
        let published = row.published_at_ns.expect("published");
        assert!(!kr_expired(&row, published + 21 * day_ns));
        assert!(kr_expired(&row, published + 21 * day_ns + 1));
        assert!(!kr_due(&row, published + 20 * day_ns));
        assert!(kr_due(&row, published + 20 * day_ns + 1));
        assert_eq!(KR_PRUNE_INTERVAL_NS, day_ns, "the daily job");
        let read = naver_read_row(
            "005930",
            None,
            None,
            day("2026-10-15"),
            None,
            NO_NAME,
            10,
            9,
        );
        assert!(!kr_expired(&read, published + 400 * day_ns));
        let entry = json!({"category": "company", "datetime": 1_791_990_000, "headline": "h",
            "id": 7, "related": "AAPL", "source": "Yahoo", "summary": "s", "url": "u"});
        let us = item(&entry, "AAPL", "US-000000015", 10, 9).unwrap();
        assert!(!kr_expired(&us, published + 400 * day_ns));
    }

    /// A batch round-trips every column.
    #[test]
    fn a_batch_round_trips() {
        let entry = json!({"category": "company", "datetime": 1_791_990_000, "headline": "h",
            "id": 7, "related": "AAPL", "source": "Yahoo", "summary": "s", "url": "u"});
        let rows = vec![
            item(&entry, "AAPL", "US-000000015", 10, 9).unwrap(),
            read_row(
                "AAPL",
                Some("US-000000015"),
                day("2026-10-14"),
                Some((day("2026-09-14"), day("2026-10-14"))),
                Some(1),
                OK,
                10,
                9,
            ),
            naver_item(
                "005930",
                "KR-000000335",
                "삼성전자",
                "Thu, 15 Oct 2026 09:10:00 +0900",
                1_792_023_000_000_000_000,
                "t",
                "d",
                "u",
                10,
                9,
            ),
            naver_read_row(
                "005930",
                Some("KR-000000335"),
                Some("삼성전자"),
                day("2026-10-15"),
                Some(1),
                OK,
                10,
                9,
            ),
        ];
        assert_eq!(rows_of(&batch(&rows).unwrap()).unwrap(), rows);
        assert_eq!(rows[1].month().unwrap(), "1970-01");
    }
}
