//! The US company news the company analysis reads (`company_news.v1`, company_analysis US port —
//! 8f handover 2026-10-15): the Finnhub `/company-news` reads of the US coverage that
//! `stock-filings finnhub-pass` makes daily, so the analysis reads the lake instead of calling
//! Finnhub live.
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
//! * `instrument_id` = the US symbol master's permanent id at the read instant (provider `kis`),
//!   `ticker` the symbol asked; `instrument_id` is null on a `FAILED:UNRESOLVED` read. The lake key
//!   is (`ticker`, `item_key`): a null cannot key the lake, and the item key already names the
//!   ticker.
//! * Partition `market=US/month=<YYYY-MM>` — an item's UTC month of publication, a read's UTC
//!   month of its receipt; rows ordered by instrument so a one-stock read skips the others' row
//!   groups. A commit merges the fresh rows into the partition and writes it whole (an item seen
//!   again moves its `last_seen_ns`, so the read months are rewritten each pass).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray};
use chrono::NaiveDate;
use serde_json::Value;
use stock_lake::analysis_schema::{COMPANY_NEWS_DATASET, COMPANY_NEWS_V1, company_news_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::docstore::sha256_hex;
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_date, opt_i64, opt_str};

/// The rows' source id.
pub const SOURCE_ID: &str = "finnhub_company_news";
/// The endpoint the rows came from.
pub const SOURCE_REVISION: &str = "finnhub:/company-news";
/// The market.
pub const MARKET: &str = "US";
/// An item row.
pub const ITEM: &str = "ITEM";
/// A read row.
pub const READ: &str = "READ";
/// A read that listed items.
pub const OK: &str = "OK";
/// A read that listed none.
pub const EMPTY: &str = "EMPTY";
/// The status of a ticker the symbol master did not resolve (Finnhub not asked).
pub const UNRESOLVED: &str = "FAILED:UNRESOLVED";
/// The lake key.
pub const KEY_COLUMNS: [&str; 2] = ["ticker", "item_key"];

/// One `company_news.v1` row (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct NewsRow {
    /// `US`.
    pub market: String,
    /// [`ITEM`] · [`READ`].
    pub row_kind: String,
    /// The permanent id at the read instant (`None` on a [`UNRESOLVED`] read).
    pub instrument_id: Option<String>,
    /// The symbol asked.
    pub ticker: String,
    /// `finnhub_news_<24 hex>` · `read|<YYYY-MM-DD>`.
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

    fn order(&self) -> (&str, &str, &str) {
        (
            self.instrument_id.as_deref().unwrap_or_default(),
            &self.ticker,
            &self.item_key,
        )
    }
}

/// `market=US/month=<YYYY-MM>`.
pub fn partition(month: &str) -> String {
    format!("market={MARKET}/month={month}")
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
        market: MARKET.to_owned(),
        row_kind: ITEM.to_owned(),
        instrument_id: Some(instrument.to_owned()),
        ticker: ticker.to_owned(),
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
        market: MARKET.to_owned(),
        row_kind: READ.to_owned(),
        instrument_id: instrument.map(str::to_owned),
        ticker: ticker.to_owned(),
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
    let (market, kind, instrument, ticker, key) = (
        s("market")?,
        s("row_kind")?,
        s("instrument_id")?,
        s("ticker")?,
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

/// Every row of one month's partition (empty when nothing is committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_month(lake: &Path, month: &str) -> Result<Vec<NewsRow>> {
    let Some((_, batches)) = read_committed(lake, COMPANY_NEWS_DATASET, &partition(month))? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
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

/// Merges `fresh` into each month partition it touches ([`merge`]) and commits them (a partition
/// whose content did not change writes nothing).
///
/// # Errors
///
/// An item without a publication instant; a partition that cannot be read; a row the contract
/// refuses; the lake refused a commit (the months before it stay committed).
pub fn commit(lake: &Path, fresh: Vec<NewsRow>) -> Result<Vec<CommitReport>> {
    let mut by_month: BTreeMap<String, Vec<NewsRow>> = BTreeMap::new();
    for row in fresh {
        by_month.entry(row.month()?).or_default().push(row);
    }
    let mut out = Vec::new();
    for (month, rows) in by_month {
        let merged = merge(read_month(lake, &month)?, rows);
        out.push(commit_one(
            lake,
            COMPANY_NEWS_DATASET,
            COMPANY_NEWS_V1,
            &partition(&month),
            batch(&merged)?,
            &KEY_COLUMNS,
            &[format!("source:{SOURCE_ID}:{SOURCE_REVISION}")],
        )?);
    }
    Ok(out)
}

/// Each ticker's last read day among `months`' partitions (its read rows).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn read_days(lake: &Path, months: &[String]) -> Result<HashMap<String, NaiveDate>> {
    let mut out: HashMap<String, NaiveDate> = HashMap::new();
    for month in months {
        for row in read_month(lake, month)? {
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
        ];
        assert_eq!(rows_of(&batch(&rows).unwrap()).unwrap(), rows);
        assert_eq!(rows[1].month().unwrap(), "1970-01");
    }
}
