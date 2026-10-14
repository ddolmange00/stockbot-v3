//! `ui.account.v1` — the real broker account (Toss), read only (`plan/UI.md`
//! §5.5 · §20): "브로커에 실제로 무엇이 있나".
//!
//! Source: the Toss account store `data/state/toss_account.sqlite`
//! (`stock_broker_view::store`, schema `toss_account.v1`), written by the one
//! Rust service that reads the account (`stock-broker-view`, supervised by
//! `stockctl`) — never an env file, never a broker call, never a write. The
//! store is opened read-only and re-read only when `PRAGMA data_version` moves
//! (another connection committed):
//!
//! | table | producer step | read for |
//! |---|---|---|
//! | `snapshot_latest` | the sync (`external_broker_snapshot.v1`) | holdings · cash · Toss's KRW overview |
//! | `orders` | the order-history read (`toss_order.v1`) | fills · realized P&L (FIFO) |
//! | `entry_reviews` | the follow-up (`toss_entry_review.v1`) | the frozen entry review of each holding |
//! | `capital_samples` | the follow-up (`capital_snapshot.v2`; days before 2026-09-28 stay `capital_snapshot.v1`) | the KRW-converted NAV curve (display only), each point with its sample's schema |
//! | `pnl_samples` | the follow-up (`toss_pnl_sample.v1`) | each market's own NAV curve (its currency) |
//! | `capital_flows` | the follow-up (`capital_flow.v1`) | deposit / withdrawal events |
//!
//! Each row carries the document the retired Python poller/consumer pair wrote
//! as one JSON file (`stock-broker-view migrate` moved their history in,
//! counted and hashed), so every rule below reads exactly what it read before.
//!
//! # Rules
//!
//! * **Markets are separate accounts** (STRATEGY §1): a market block carries
//!   that market's holdings, that currency's cash and sums in that currency
//!   only — KR = `KRW` cash + KR holdings, US = `USD` cash + US holdings. The
//!   one KRW figure across both (`combined`) is Toss's own overview and the
//!   consumer's capital snapshot, each labelled display-only, with the rate
//!   the producer recorded; this module converts nothing.
//! * **A capital sample states its own schema**: `capital_snapshot.v1` (the
//!   days before 2026-09-28) valued the holdings from Toss's KRW overview,
//!   which holds the KR holdings alone; `capital_snapshot.v2` adds the US
//!   holdings at the recorded rate (`stock-broker-view`, 2a 2026-10-11). Each
//!   curve point and the latest sample carry the sample's `schema_version`,
//!   and `restated_from` when `recompute-capital` restated a v1 day, so the
//!   desk marks the v1 days (lead 97 2026-10-11) — nothing here re-values one.
//! * **Freshness is the producer's rule**: the snapshot is `STALE` past 300 s
//!   (`surface_export.EXTERNAL_BROKER_STALE_AFTER_SECONDS`); its rows stay
//!   visible for diagnosis, as the legacy lane keeps them.
//! * **Realized P&L is the legacy FIFO rule** (`toss_account_ledger
//!   .annotate_realized_order_pnl`), per `(symbol, currency)`, in the order's
//!   own currency, bucketed by the market-local date of the fill
//!   (`filled_at`, else `ordered_at`; a time without an offset is KST, as
//!   `order_stamp` reads it).
//! * **Money is exact decimal**: amounts the broker states are passed as the
//!   broker's strings; sums and the FIFO result are computed in a fixed-point
//!   decimal (at most 12 fractional digits, half-even) — never through a float.
//! * The pseudonymous account id is shown masked (`toss_acct_…` + last 4);
//!   the raw account number never reaches these files.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value, json};
use stock_broker_view::store::{AccountRead, Reader, StoreError, Table};

use crate::legacy_import::py::{fromisoformat_utc, rfc3339_micros};
use crate::legacy_import::{Outcome, SourceStatus};

use super::blank;
use super::briefing::NameIndex;
use super::envelope::SourceFile;
use super::models::ModelOutput;
use super::runtime::local_date;

/// `ui.account.v1`.
pub const ACCOUNT: &str = "ui.account.v1";
/// The Toss account store (below the repository root).
pub const STORE_REL: &str = stock_broker_view::store::DB_REL;
/// The producer's freshness SLA (`EXTERNAL_BROKER_STALE_AFTER_SECONDS`).
pub const STALE_AFTER_SEC: i64 = 300;
/// Fill rows published (latest first).
pub const FILLS_CAP: usize = 100;
/// Schema the snapshot must carry (`ExternalBrokerSnapshot`).
const SNAPSHOT_SCHEMA: &str = "external_broker_snapshot.v1";
/// Fractional digits the fixed-point decimal keeps.
const MAX_SCALE: u32 = 12;
/// Fractional digits of a published ratio (`weight`, `pnl_rate`).
const RATIO_SCALE: u32 = 6;
/// KST offset of a time written without one (`order_stamp`).
const KST_OFFSET_US: i64 = 9 * 3600 * 1_000_000;

// ── exact decimal ───────────────────────────────────────────────────────────

/// A fixed-point decimal: `m / 10^s`, `s <= MAX_SCALE`. Every operation is
/// checked; an overflow is `None` (the caller publishes `null` + a reason).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dec {
    m: i128,
    s: u32,
}

fn pow10(exp: u32) -> Option<i128> {
    10i128.checked_pow(exp)
}

/// Divides `m` by `10^k`, half-even.
fn round_down_scale(m: i128, k: u32) -> Option<i128> {
    if k == 0 {
        return Some(m);
    }
    let div = pow10(k)?;
    let q = m / div;
    let r = (m % div).abs();
    let sign = if m < 0 { -1 } else { 1 };
    let twice = r.checked_mul(2)?;
    Some(if twice > div || (twice == div && q % 2 != 0) {
        q + sign
    } else {
        q
    })
}

impl Dec {
    /// Zero.
    pub const ZERO: Dec = Dec { m: 0, s: 0 };

    /// Parses `[+-]digits[.digits][(e|E)[+-]digits]` (Python `str(Decimal)`
    /// included), rounding half-even to [`MAX_SCALE`] fractional digits.
    /// `NaN`, `Infinity` and anything else is `None`.
    pub fn parse(text: &str) -> Option<Dec> {
        let text = text.trim();
        let (negative, body) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (number, exponent) = match body.find(['e', 'E']) {
            Some(at) => (&body[..at], body[at + 1..].parse::<i32>().ok()?),
            None => (body, 0),
        };
        let (int_part, frac_part) = match number.split_once('.') {
            Some((int_part, frac_part)) => (int_part, frac_part),
            None => (number, ""),
        };
        if (int_part.is_empty() && frac_part.is_empty())
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let mut digits: String = format!("{int_part}{frac_part}");
        let mut point = i64::try_from(int_part.len()).ok()? + i64::from(exponent);
        if point < 0 {
            let pad = usize::try_from(-point).ok()?;
            if pad > 64 {
                return Some(Dec::ZERO);
            }
            digits = format!("{}{digits}", "0".repeat(pad));
            point = 0;
        }
        let point = usize::try_from(point).ok()?;
        if point > digits.len() {
            if point - digits.len() > 30 {
                return None;
            }
            digits.push_str(&"0".repeat(point - digits.len()));
        }
        let (whole, fraction) = digits.split_at(point);
        let keep = fraction.len().min(MAX_SCALE as usize);
        let (kept, dropped) = fraction.split_at(keep);
        let whole = whole.trim_start_matches('0');
        if whole.len() + kept.len() > 36 {
            return None;
        }
        let mantissa_text = format!("{whole}{kept}");
        let mut m: i128 = if mantissa_text.is_empty() {
            0
        } else {
            mantissa_text.parse().ok()?
        };
        if let Some(first) = dropped.bytes().next() {
            let rest_nonzero = dropped.bytes().skip(1).any(|b| b != b'0');
            let up = first > b'5' || (first == b'5' && (rest_nonzero || m % 2 != 0));
            if up {
                m = m.checked_add(1)?;
            }
        }
        let s = u32::try_from(keep).ok()?;
        Some(
            Dec {
                m: if negative { -m } else { m },
                s,
            }
            .normalized(),
        )
    }

    /// A JSON value as `toss_account_ledger.parse_decimal` reads it: a string
    /// or a number (not a boolean), finite.
    pub fn of(value: Option<&Value>) -> Option<Dec> {
        match value? {
            Value::String(text) => Dec::parse(text),
            Value::Number(number) => Dec::parse(&number.to_string()),
            _ => None,
        }
    }

    fn normalized(self) -> Dec {
        let (mut m, mut s) = (self.m, self.s);
        while s > 0 && m % 10 == 0 {
            m /= 10;
            s -= 1;
        }
        Dec { m, s }
    }

    fn at_scale(self, s: u32) -> Option<i128> {
        self.m.checked_mul(pow10(s.checked_sub(self.s)?)?)
    }

    /// `self + other`.
    pub fn checked_add(self, other: Dec) -> Option<Dec> {
        let s = self.s.max(other.s);
        Some(
            Dec {
                m: self.at_scale(s)?.checked_add(other.at_scale(s)?)?,
                s,
            }
            .normalized(),
        )
    }

    /// `self - other`.
    pub fn checked_sub(self, other: Dec) -> Option<Dec> {
        self.checked_add(Dec {
            m: other.m.checked_neg()?,
            s: other.s,
        })
    }

    /// `self * other`, half-even to [`MAX_SCALE`].
    pub fn checked_mul(self, other: Dec) -> Option<Dec> {
        let m = self.m.checked_mul(other.m)?;
        let s = self.s + other.s;
        let (m, s) = if s > MAX_SCALE {
            (round_down_scale(m, s - MAX_SCALE)?, MAX_SCALE)
        } else {
            (m, s)
        };
        Some(Dec { m, s }.normalized())
    }

    /// `self / other`, half-even to `scale` fractional digits; `None` for a
    /// zero divisor.
    pub fn checked_div(self, other: Dec, scale: u32) -> Option<Dec> {
        if other.m == 0 {
            return None;
        }
        // (a/10^sa) / (b/10^sb) = a * 10^(sb - sa) / b; carry one guard digit.
        let exp = i64::from(scale) + 1 + i64::from(other.s) - i64::from(self.s);
        let (numerator, denominator) = if exp >= 0 {
            (
                self.m.checked_mul(pow10(u32::try_from(exp).ok()?)?)?,
                other.m,
            )
        } else {
            (
                self.m,
                other.m.checked_mul(pow10(u32::try_from(-exp).ok()?)?)?,
            )
        };
        let quotient = numerator / denominator;
        let exact = numerator % denominator == 0;
        // Half-even on the guard digit, with the remainder as the sticky bit.
        let sign = if (numerator < 0) != (denominator < 0) {
            -1
        } else {
            1
        };
        let q = quotient / 10;
        let guard = (quotient % 10).abs();
        let up = guard > 5 || (guard == 5 && (!exact || q % 2 != 0));
        let m = if up { q.checked_add(sign)? } else { q };
        Some(Dec { m, s: scale }.normalized())
    }

    /// Whether the value is zero.
    pub fn is_zero(self) -> bool {
        self.m == 0
    }

    /// Whether the value is above zero.
    pub fn is_positive(self) -> bool {
        self.m > 0
    }

    /// The smaller of two values.
    pub fn min(self, other: Dec) -> Option<Dec> {
        let s = self.s.max(other.s);
        Some(if self.at_scale(s)? <= other.at_scale(s)? {
            self
        } else {
            other
        })
    }

    /// The canonical text (`"-12.5"`, `"0"`) — no exponent, no trailing zeros.
    pub fn text(self) -> String {
        let Dec { m, s } = self.normalized();
        if m == 0 {
            return "0".to_string();
        }
        let negative = m < 0;
        let digits = m.unsigned_abs().to_string();
        let s = s as usize;
        let padded = if digits.len() <= s {
            format!("{}{digits}", "0".repeat(s + 1 - digits.len()))
        } else {
            digits
        };
        let (whole, fraction) = padded.split_at(padded.len() - s);
        let sign = if negative { "-" } else { "" };
        if fraction.is_empty() {
            format!("{sign}{whole}")
        } else {
            format!("{sign}{whole}.{fraction}")
        }
    }
}

fn dec_value(value: Option<Dec>) -> Value {
    value.map_or(Value::Null, |d| Value::String(d.text()))
}

// ── FIFO realized P&L (legacy rule) ─────────────────────────────────────────

/// One Toss order file as the FIFO reads it.
#[derive(Clone, Debug)]
pub struct Order {
    /// `order_id`.
    pub order_id: String,
    /// The stored row, verbatim.
    pub raw: Value,
    /// `order_stamp`: `filled_at`, else `ordered_at`, µs (a time without an
    /// offset is KST).
    pub stamp_us: Option<i64>,
}

/// `order_stamp(row)`: `filled_at` or `ordered_at`; no offset = KST.
pub fn order_stamp(row: &Value) -> Option<i64> {
    let text = [row.get("filled_at"), row.get("ordered_at")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|text| !text.is_empty())?;
    let (instant, had_offset) = fromisoformat_utc(text)?;
    Some(if had_offset {
        instant
    } else {
        instant - KST_OFFSET_US
    })
}

/// `_filled_qty(row)`: `filled_quantity > 0`, or `quantity` of a `FILLED`
/// order; otherwise `None`.
pub fn filled_qty(row: &Value) -> Option<Dec> {
    let mut qty = Dec::of(row.get("filled_quantity"));
    if qty.is_none_or(|q| !q.is_positive())
        && row.get("status").and_then(Value::as_str) == Some("FILLED")
    {
        qty = Dec::of(row.get("quantity"));
    }
    qty.filter(|q| q.is_positive())
}

fn text_of(row: &Value, key: &str) -> String {
    match row.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// The FIFO verdict of one order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Realized {
    /// `realized_pnl` (a SELL that matched at least one lot).
    pub pnl: Option<Dec>,
    /// `NOT_APPLICABLE` · `OPEN_LOT` · `REALIZED` · `PARTIAL_MATCH` · `UNMATCHED`
    /// — or `OUT_OF_RANGE` when the decimal overflowed (never a silent 0).
    pub status: &'static str,
}

struct Lot {
    qty: Dec,
    price: Dec,
    fee: Dec,
}

/// `annotate_realized_order_pnl`: FIFO per `(symbol, currency)`, in
/// chronological order (`(stamp or the minimum, order_id)`); a SELL's own fee
/// is charged pro rata to the matched quantity. Returns `order_id → verdict`.
pub fn annotate_fifo(orders: &[Order]) -> HashMap<String, Realized> {
    let mut chronological: Vec<&Order> = orders.iter().collect();
    chronological.sort_by(|a, b| {
        (a.stamp_us.unwrap_or(i64::MIN), &a.order_id)
            .cmp(&(b.stamp_us.unwrap_or(i64::MIN), &b.order_id))
    });
    let mut lots: HashMap<(String, String), Vec<Lot>> = HashMap::new();
    let mut out = HashMap::new();
    for order in chronological {
        let row = &order.raw;
        let qty = filled_qty(row);
        let price_text = row
            .get("average_filled_price")
            .filter(|value| match value {
                Value::String(text) => !text.is_empty(),
                Value::Null => false,
                _ => true,
            })
            .or_else(|| row.get("price"));
        let price = Dec::of(price_text);
        let side = text_of(row, "side").to_uppercase();
        let symbol = text_of(row, "symbol");
        let currency = text_of(row, "currency");
        let (Some(qty), Some(price)) = (qty, price) else {
            out.insert(
                order.order_id.clone(),
                Realized {
                    pnl: None,
                    status: "NOT_APPLICABLE",
                },
            );
            continue;
        };
        if symbol.is_empty() {
            out.insert(
                order.order_id.clone(),
                Realized {
                    pnl: None,
                    status: "NOT_APPLICABLE",
                },
            );
            continue;
        }
        let commission = Dec::of(row.get("commission")).unwrap_or(Dec::ZERO);
        let tax = Dec::of(row.get("tax")).unwrap_or(Dec::ZERO);
        let verdict = match side.as_str() {
            "BUY" => match commission.checked_add(tax) {
                Some(fee) => {
                    lots.entry((symbol, currency))
                        .or_default()
                        .push(Lot { qty, price, fee });
                    Realized {
                        pnl: None,
                        status: "OPEN_LOT",
                    }
                }
                None => Realized {
                    pnl: None,
                    status: "OUT_OF_RANGE",
                },
            },
            "SELL" => sell(
                lots.entry((symbol, currency)).or_default(),
                qty,
                price,
                commission,
                tax,
            )
            .unwrap_or(Realized {
                pnl: None,
                status: "OUT_OF_RANGE",
            }),
            _ => Realized {
                pnl: None,
                status: "NOT_APPLICABLE",
            },
        };
        out.insert(order.order_id.clone(), verdict);
    }
    out
}

fn sell(lots: &mut Vec<Lot>, qty: Dec, price: Dec, commission: Dec, tax: Dec) -> Option<Realized> {
    let mut remaining = qty;
    let mut realized = Dec::ZERO;
    let mut matched = Dec::ZERO;
    while remaining.is_positive() && !lots.is_empty() {
        let lot = &mut lots[0];
        let take = remaining.min(lot.qty)?;
        let fee_share = if lot.qty.is_zero() {
            Dec::ZERO
        } else {
            lot.fee.checked_mul(take)?.checked_div(lot.qty, MAX_SCALE)?
        };
        realized = realized
            .checked_add(price.checked_sub(lot.price)?.checked_mul(take)?)?
            .checked_sub(fee_share)?;
        lot.qty = lot.qty.checked_sub(take)?;
        lot.fee = lot.fee.checked_sub(fee_share)?;
        remaining = remaining.checked_sub(take)?;
        matched = matched.checked_add(take)?;
        if !lot.qty.is_positive() {
            lots.remove(0);
        }
    }
    let sell_fee = commission.checked_add(tax)?;
    let mut pnl = None;
    if matched.is_positive() {
        realized =
            realized.checked_sub(sell_fee.checked_mul(matched)?.checked_div(qty, MAX_SCALE)?)?;
        pnl = Some(realized);
    }
    let status = if remaining.is_positive() && !matched.is_positive() {
        "UNMATCHED"
    } else if remaining.is_positive() {
        "PARTIAL_MATCH"
    } else {
        "REALIZED"
    };
    Some(Realized { pnl, status })
}

// ── the reader ──────────────────────────────────────────────────────────────

/// The Toss account store, re-read only when another connection committed.
#[derive(Debug)]
pub struct TossReader {
    path: PathBuf,
    reader: Option<Reader>,
    version: Option<i64>,
    /// The last read: `Missing` (no store yet), `Unreadable` (with the
    /// reason) or everything the page reads.
    pub state: Outcome<AccountRead>,
}

/// One table of the store.
#[derive(Clone, Copy, Debug)]
enum Part {
    Snapshot,
    Orders,
    Reviews,
    Capital,
    Pnl,
    Flows,
}

impl Part {
    const fn table(self) -> &'static str {
        match self {
            Part::Snapshot => "snapshot_latest",
            Part::Orders => "orders",
            Part::Reviews => "entry_reviews",
            Part::Capital => "capital_samples",
            Part::Pnl => "pnl_samples",
            Part::Flows => "capital_flows",
        }
    }
}

const EMPTY: &[(String, Value)] = &[];

impl TossReader {
    /// A reader over the repository at `root`. Nothing is read until [`TossReader::poll`].
    pub fn new(root: &Path) -> TossReader {
        TossReader {
            path: root.join(STORE_REL),
            reader: None,
            version: None,
            state: Outcome::Missing,
        }
    }

    /// Re-reads the store when it changed (or appeared, or went away).
    pub fn poll(&mut self) {
        if !self.path.is_file() {
            self.reader = None;
            self.version = None;
            self.state = Outcome::Missing;
            return;
        }
        if self.reader.is_none() {
            match Reader::open(&self.path) {
                Ok(Some(reader)) => self.reader = Some(reader),
                Ok(None) => {
                    self.state = Outcome::Missing;
                    return;
                }
                Err(error) => {
                    self.state = Outcome::Unreadable(error.to_string());
                    return;
                }
            }
        }
        let Some(reader) = self.reader.as_mut() else {
            return;
        };
        let version = match reader.data_version() {
            Ok(version) => version,
            Err(error) => {
                self.reader = None;
                self.version = None;
                self.state = Outcome::Unreadable(error.to_string());
                return;
            }
        };
        if self.version == Some(version) && matches!(self.state, Outcome::Loaded(_)) {
            return;
        }
        match reader.read() {
            Ok(read) => {
                self.version = Some(version);
                self.state = Outcome::Loaded(read);
            }
            // A writer holding the lock past the busy timeout is contention:
            // the previous read stays and the next tick retries.
            Err(StoreError::Sql(error))
                if is_busy(&error) && matches!(self.state, Outcome::Loaded(_)) => {}
            Err(error) => {
                self.version = None;
                self.state = Outcome::Unreadable(error.to_string());
            }
        }
    }

    /// The latest snapshot: `Missing` also when the store has none yet.
    fn snapshot(&self) -> Outcome<&Value> {
        match &self.state {
            Outcome::Missing => Outcome::Missing,
            Outcome::Unreadable(reason) => Outcome::Unreadable(reason.clone()),
            Outcome::Loaded(read) => match &read.snapshot {
                Some((doc, _)) => Outcome::Loaded(doc),
                None => Outcome::Missing,
            },
        }
    }

    /// `(last whole order-history read, latest snapshot write)`, UTC µs.
    fn order_read_clock(&self) -> Option<(Option<i64>, Option<i64>)> {
        let read = self.state.loaded()?;
        Some((
            read.orders_pulled_us,
            read.snapshot.as_ref().map(|(_, at)| *at),
        ))
    }

    fn part(&self, part: Part) -> Option<&Table> {
        let read = self.state.loaded()?;
        match part {
            Part::Orders => Some(&read.orders),
            Part::Reviews => Some(&read.reviews),
            Part::Capital => Some(&read.capital),
            Part::Pnl => Some(&read.pnl),
            Part::Flows => Some(&read.flows),
            Part::Snapshot => None,
        }
    }

    fn rows(&self, part: Part) -> &[(String, Value)] {
        self.part(part).map_or(EMPTY, |table| table.rows.as_slice())
    }

    /// The `source.files[]` entry of one table; `missing` says what an absent
    /// store (or, for the snapshot, an absent row) means.
    fn source_file(&self, name: &'static str, part: Part, missing: &str) -> SourceFile {
        let path = format!("{STORE_REL}#{}", part.table());
        let (status, blank_reason, written) = match (&self.state, part) {
            (Outcome::Missing, _) => (SourceStatus::Missing, Some(missing.to_string()), None),
            (Outcome::Unreadable(reason), _) => {
                (SourceStatus::Unreadable, Some(reason.clone()), None)
            }
            (Outcome::Loaded(read), Part::Snapshot) => match &read.snapshot {
                Some((_, at)) => (SourceStatus::Ok, None, Some(*at)),
                None => (SourceStatus::Missing, Some(missing.to_string()), None),
            },
            (Outcome::Loaded(_), part) => (
                SourceStatus::Ok,
                None,
                self.part(part).and_then(|table| table.written_us),
            ),
        };
        SourceFile {
            name,
            path,
            mtime: written.and_then(rfc3339_micros),
            status,
            blank_reason,
        }
    }
}

fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

// ── the model ───────────────────────────────────────────────────────────────

/// The two markets, their currency and word.
const MARKETS: [(&str, &str); 2] = [("KR", "KRW"), ("US", "USD")];

fn market_word(market: &str) -> &'static str {
    match market {
        "KR" => "국장",
        "US" => "미장",
        _ => "기타 시장",
    }
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

/// The snapshot, checked against the producer's contract
/// (`ExternalBrokerSnapshot.from_dict`): a failure breaks the whole snapshot,
/// as the legacy lane does (`BROKEN`).
pub(crate) struct Snapshot<'a> {
    pub(crate) doc: &'a Value,
    pub(crate) observed_us: i64,
    pub(crate) positions: &'a [Value],
}

pub(crate) fn check_snapshot(doc: &Value) -> Result<Snapshot<'_>, String> {
    let text = |key: &str| -> Result<&str, String> {
        doc.get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| format!("{key} 가 빈 문자열이 아님을 기대"))
    };
    if !doc.is_object() {
        return Err("객체가 아님".to_string());
    }
    if text("schema_version")? != SNAPSHOT_SCHEMA {
        return Err(format!("schema_version ≠ {SNAPSHOT_SCHEMA}"));
    }
    text("snapshot_id")?;
    if text("broker")? != "TOSS" {
        return Err("broker ≠ TOSS".to_string());
    }
    text("account_id")?;
    if text("status")? != "LIVE" {
        return Err("status ≠ LIVE".to_string());
    }
    let (observed_us, had_offset) =
        fromisoformat_utc(text("observed_at")?).ok_or("observed_at 이 ISO-8601 이 아님")?;
    if !had_offset {
        return Err("observed_at 에 시간대가 없음".to_string());
    }
    let positions = doc
        .get("positions")
        .and_then(Value::as_array)
        .ok_or("positions 가 배열이 아님")?;
    for (index, row) in positions.iter().enumerate() {
        check_position(row).map_err(|why| format!("positions[{index}] {why}"))?;
    }
    for key in ["cash", "totals"] {
        if let Some(block) = doc.get(key).filter(|v| !v.is_null()) {
            check_decimals(block, key)?;
        }
    }
    Ok(Snapshot {
        doc,
        observed_us,
        positions,
    })
}

fn check_decimals(block: &Value, name: &str) -> Result<(), String> {
    let map = block.as_object().ok_or(format!("{name} 가 객체가 아님"))?;
    for (key, value) in map {
        let nullable = name == "cash" && key == "usd";
        match value {
            Value::Null if nullable => {}
            Value::String(text) if Dec::parse(text).is_some() => {}
            _ => return Err(format!("{name}.{key} 가 10진 문자열이 아님")),
        }
    }
    Ok(())
}

fn check_position(row: &Value) -> Result<(), String> {
    for key in ["position_id", "symbol", "name", "market", "currency"] {
        row.get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .ok_or(format!("{key} 가 빈 문자열이 아님을 기대"))?;
    }
    for key in ["quantity", "current_price", "actual_avg_entry"] {
        row.get(key)
            .and_then(Value::as_str)
            .and_then(Dec::parse)
            .ok_or(format!("{key} 가 10진 문자열이 아님"))?;
    }
    for (block, keys) in [
        (
            "market_value",
            &["purchase_amount", "amount", "amount_after_cost"][..],
        ),
        (
            "profit_loss",
            &["amount", "amount_after_cost", "rate", "rate_after_cost"][..],
        ),
        ("daily_profit_loss", &["amount", "rate"][..]),
        ("cost", &["commission"][..]),
    ] {
        let object = row
            .get(block)
            .and_then(Value::as_object)
            .ok_or(format!("{block} 가 객체가 아님"))?;
        for key in keys {
            object
                .get(*key)
                .and_then(Value::as_str)
                .and_then(Dec::parse)
                .ok_or(format!("{block}.{key} 가 10진 문자열이 아님"))?;
        }
    }
    if row.get("ownership").and_then(Value::as_str) != Some("MANUAL_EXTERNAL") {
        return Err("ownership ≠ MANUAL_EXTERNAL".to_string());
    }
    if row.get("execution_authority").and_then(Value::as_str) != Some("ADVISORY_ONLY") {
        return Err("execution_authority ≠ ADVISORY_ONLY".to_string());
    }
    Ok(())
}

pub(crate) fn at_us(us: i64) -> Value {
    rfc3339_micros(us).map_or(Value::Null, Value::String)
}

/// `toss_acct_…` + the last four characters of the pseudonymous id.
pub fn mask_account(id: &str) -> String {
    let tail: String = id
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let head = id.split_once('_').map_or("", |_| "toss_acct_");
    format!("{head}…{tail}")
}

fn pointer_dec(row: &Value, pointer: &str) -> Option<Dec> {
    Dec::of(row.pointer(pointer))
}

pub(crate) fn holding_row(row: &Value, observed_at: &Value) -> Value {
    let get = |pointer: &str| row.pointer(pointer).cloned().unwrap_or(Value::Null);
    let mut holding = json!({
        "position_id": get("/position_id"),
        "symbol": get("/symbol"),
        "name": get("/name"),
        "market": get("/market"),
        "currency": get("/currency"),
        "quantity": get("/quantity"),
        "avg_price": get("/actual_avg_entry"),
        "last_price": get("/current_price"),
        "price_as_of": observed_at,
        "purchase_amount": get("/market_value/purchase_amount"),
        "market_value": get("/market_value/amount"),
        "market_value_after_cost": get("/market_value/amount_after_cost"),
        "pnl": get("/profit_loss/amount"),
        "pnl_after_cost": get("/profit_loss/amount_after_cost"),
        "pnl_rate": get("/profit_loss/rate"),
        "pnl_rate_after_cost": get("/profit_loss/rate_after_cost"),
        "daily_pnl": get("/daily_profit_loss/amount"),
        "daily_rate": get("/daily_profit_loss/rate"),
        "commission": get("/cost/commission"),
        "tax": get("/cost/tax"),
        "ownership": get("/ownership"),
        "execution_authority": get("/execution_authority"),
    });
    // SB-52: a cell the Toss holdings answer (as the ledger stored it) does not carry.
    blank::reason_nulls(&mut holding, |key| match key {
        "commission" | "tax" => blank::unjudgeable(
            format!("토스 보유 응답의 비용(cost)에 {key} 칸이 없음"),
            "토스 보유 응답 cost",
            "칸 없음",
        ),
        "price_as_of" => blank::unjudgeable(
            "토스 보유 스냅샷에 관측 시각이 없음",
            "토스 보유 스냅샷 observed_at",
            "시각 없음",
        ),
        _ => blank::unjudgeable(
            format!("토스 보유 응답에 {key} 값이 없음"),
            "토스 보유 응답",
            "값 없음",
        ),
    });
    holding
}

/// Why a capital day's `restated_from` is blank: `recompute-capital` did not restate it (module
/// doc) — the day stands on the schema it was recorded under.
fn not_restated() -> Value {
    blank::not_applicable("재산정되지 않은 날 — 기록 당시 판형 그대로")
}

/// SB-52: the latest capital sample's blanks — not restated; a KRW conversion not made while
/// the USD/KRW rate is unusable (the sample's own sentence); a cell the sample did not write.
fn reason_capital(latest: &mut Value, sample: &Value) {
    let why = sample
        .get("blank_reason")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(components) = latest.get_mut("components").filter(|c| c.is_object()) {
        blank::reason_nulls(components, |key| match &why {
            Some(why) if key.ends_with("_krw") => {
                blank::unjudgeable(why.clone(), "USD/KRW 환율", "쓸 수 없음")
            }
            _ => blank::unjudgeable(
                format!("자본 스냅샷 구성(components)에 {key} 값이 없음"),
                "토스 자본 스냅샷",
                "값 없음",
            ),
        });
    }
    blank::reason_nulls(latest, |key| match key {
        "restated_from" => not_restated(),
        _ => blank::unjudgeable(
            format!("자본 스냅샷에 {key} 값이 없음"),
            "토스 자본 스냅샷",
            "값 없음",
        ),
    });
}

/// Why a fill's `realized_pnl` is blank, by the matcher's verdict ([`Realized::status`]).
fn realized_blank(status: &str) -> Value {
    match status {
        "OPEN_LOT" => blank::not_applicable("매수 체결 — 열린 로트에 쌓임(실현 손익 없음)"),
        "UNMATCHED" => blank::unjudgeable(
            "이 매도와 짝지을 앞선 매수 체결이 기록에 없음(UNMATCHED)",
            "토스 주문 기록(매수 체결)",
            "짝 없음",
        ),
        "OUT_OF_RANGE" => blank::unjudgeable(
            "실현 손익 계산이 소수 범위를 넘음(OUT_OF_RANGE)",
            "토스 주문 기록",
            "범위 밖",
        ),
        "NOT_APPLICABLE" => blank::not_applicable(
            "체결 수량·가격·종목·매수/매도 구분이 없는 행 — 실현 손익 대상 아님",
        ),
        other => blank::unjudgeable(
            format!("실현 손익 없음({other})"),
            "토스 주문 기록",
            "값 없음",
        ),
    }
}

/// Sums one column over `rows`; `None` when one row's value is not a decimal
/// or the sum overflows.
fn sum(rows: &[&Value], pointer: &str) -> Option<Dec> {
    rows.iter().try_fold(Dec::ZERO, |acc, row| {
        acc.checked_add(pointer_dec(row, pointer)?)
    })
}

/// The market block: holdings, that currency's cash, sums in that currency.
fn market_block(
    market: &str,
    currency: &str,
    snapshot: Result<&Snapshot<'_>, &str>,
    realized: Value,
) -> Value {
    let word = market_word(market);
    let snapshot = match snapshot {
        Ok(snapshot) => snapshot,
        Err(reason) => {
            return json!({
                "market": market, "currency": currency,
                "holdings": null, "holdings_blank_reason": reason,
                "cash": {"amount": null, "currency": currency, "blank_reason": reason},
                "totals": null, "totals_blank_reason": reason,
                "realized": realized,
            });
        }
    };
    let observed_at = at_us(snapshot.observed_us);
    let rows: Vec<&Value> = snapshot
        .positions
        .iter()
        .filter(|row| row.get("market").and_then(Value::as_str) == Some(market))
        .collect();
    let counted: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| row.get("currency").and_then(Value::as_str) == Some(currency))
        .collect();
    let excluded = rows.len() - counted.len();
    let cash_key = if currency == "KRW" { "krw" } else { "usd" };
    let (cash, cash_reason): (Option<Dec>, Option<String>) = match snapshot.doc.get("cash") {
        None | Some(Value::Null) => (None, Some("토스 스냅샷에 예수금이 없음".to_string())),
        Some(block) => match block.get(cash_key) {
            Some(Value::Null) | None => (
                None,
                Some(format!("{currency} 예수금 판독 실패 — 0 으로 바꾸지 않음")),
            ),
            value => (Dec::of(value), None),
        },
    };
    let holdings_value = sum(&counted, "/market_value/amount");
    let purchase = sum(&counted, "/market_value/purchase_amount");
    let pnl = sum(&counted, "/profit_loss/amount");
    let nav = match (cash, holdings_value) {
        (Some(cash), Some(value)) => cash.checked_add(value),
        _ => None,
    };
    let nav_reason = match (&cash_reason, holdings_value, nav) {
        (Some(reason), _, _) => Some(format!("{word} 계좌 NAV 를 만들지 않음 — {reason}")),
        (None, None, _) => Some("보유 평가 합계를 만들지 못함(값 형식 · 범위)".to_string()),
        (None, Some(_), None) => Some("계좌 NAV 합계가 범위를 넘음".to_string()),
        _ => None,
    };
    let pnl_rate = match (pnl, purchase) {
        (Some(pnl), Some(purchase)) if !purchase.is_zero() => {
            pnl.checked_div(purchase, RATIO_SCALE)
        }
        _ => None,
    };
    let holdings: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut out = holding_row(row, &observed_at);
            let counted_row = row.get("currency").and_then(Value::as_str) == Some(currency);
            let value = pointer_dec(row, "/market_value/amount");
            let (weight, reason) = match (counted_row, value, nav) {
                (false, _, _) => (
                    None,
                    Some(format!(
                        "통화가 {currency} 가 아니어서 {word} 계좌 비중에서 뺌"
                    )),
                ),
                (true, Some(value), Some(nav)) if nav.is_positive() => {
                    (value.checked_div(nav, RATIO_SCALE), None)
                }
                (true, _, Some(_)) => (None, Some("계좌 NAV 가 0 이하 — 비중 없음".to_string())),
                (true, _, None) => (None, nav_reason.clone()),
            };
            if let Value::Object(map) = &mut out {
                map.insert("weight".into(), dec_value(weight));
                map.insert("weight_basis".into(), json!("MARKET_NAV"));
                map.insert("weight_blank_reason".into(), json!(reason));
            }
            out
        })
        .collect();
    json!({
        "market": market,
        "currency": currency,
        "holdings": holdings,
        "holdings_blank_reason": if rows.is_empty() { Some(format!("{word} 보유 0건")) } else { None },
        "cash": {"amount": dec_value(cash), "currency": currency, "blank_reason": cash_reason},
        "totals": {
            "holding_count": counted.len(),
            "excluded_count": excluded,
            "excluded_reason": (excluded > 0).then(|| format!("통화가 {currency} 가 아닌 보유 {excluded}건은 합계에서 뺌")),
            "purchase": dec_value(purchase),
            "market_value": dec_value(holdings_value),
            "market_value_after_cost": dec_value(sum(&counted, "/market_value/amount_after_cost")),
            "pnl": dec_value(pnl),
            "pnl_after_cost": dec_value(sum(&counted, "/profit_loss/amount_after_cost")),
            "pnl_rate": dec_value(pnl_rate),
            "daily_pnl": dec_value(sum(&counted, "/daily_profit_loss/amount")),
            "commission": dec_value(sum(&counted, "/cost/commission")),
            "nav": dec_value(nav),
            "nav_basis": "CASH_PLUS_HOLDINGS",
            "nav_blank_reason": nav_reason,
        },
        "totals_blank_reason": null,
        "realized": realized,
    })
}

// ── curves ──────────────────────────────────────────────────────────────────

/// One point of a curve before its change is known: day, value (or `None` +
/// reason) and where the value came from.
struct CurveRow {
    date: String,
    value: Option<Dec>,
    basis: &'static str,
    blank_reason: Option<String>,
}

/// Whether `a < b`.
fn dec_lt(a: Dec, b: Dec) -> bool {
    b.checked_sub(a).is_some_and(Dec::is_positive)
}

/// The published points (oldest first): each valued point carries its change
/// from the previous valued point (`null` on the first), a point without a
/// value carries its reason and no change — a gap, never a zero.
fn curve_points(rows: &[CurveRow], value_key: &str) -> Vec<Value> {
    let mut previous: Option<Dec> = None;
    rows.iter()
        .map(|row| {
            let previous_before = previous;
            let change = match (row.value, previous) {
                (Some(value), Some(before)) => value.checked_sub(before),
                _ => None,
            };
            if row.value.is_some() {
                previous = row.value;
            }
            let mut point = Map::new();
            point.insert("date".into(), json!(row.date));
            point.insert(value_key.into(), dec_value(row.value));
            point.insert("basis".into(), json!(row.basis));
            point.insert("change".into(), dec_value(change));
            point.insert("blank_reason".into(), json!(row.blank_reason));
            // SB-52: a valued day without a change is the first valued day (or the
            // subtraction left the decimal range); a day without a value keeps its reason.
            if change.is_none() && row.value.is_some() {
                point.insert(
                    "change_blank_reason".into(),
                    if previous_before.is_none() {
                        blank::not_applicable("값이 있는 첫 날 — 앞 날과 비교할 값 없음")
                    } else {
                        blank::unjudgeable(
                            "앞 날과의 차이가 소수 범위를 넘음",
                            "계좌 곡선 값",
                            "범위 밖",
                        )
                    },
                );
            }
            Value::Object(point)
        })
        .collect()
}

/// The display statistics over the valued points of a curve: first, last,
/// highest and lowest (the earliest day on a tie), the change from the first
/// to the last and that change over the first (`RATIO_SCALE`). `null` without
/// a valued point.
fn curve_stats(rows: &[CurveRow]) -> Value {
    let valued: Vec<(&str, Dec)> = rows
        .iter()
        .filter_map(|row| row.value.map(|value| (row.date.as_str(), value)))
        .collect();
    let (Some(&first), Some(&last)) = (valued.first(), valued.last()) else {
        return Value::Null;
    };
    let (mut high, mut low) = (first, first);
    for &point in &valued {
        if dec_lt(high.1, point.1) {
            high = point;
        }
        if dec_lt(point.1, low.1) {
            low = point;
        }
    }
    let change = last.1.checked_sub(first.1);
    let change_pct = match change {
        Some(change) if first.1.is_positive() => change.checked_div(first.1, RATIO_SCALE),
        _ => None,
    };
    let at = |(date, value): (&str, Dec)| json!({"date": date, "value": value.text()});
    json!({
        "count": valued.len(),
        "start": at(first),
        "last": at(last),
        "high": at(high),
        "low": at(low),
        "change": dec_value(change),
        "change_pct": dec_value(change_pct),
        "change_pct_blank_reason": change_pct
            .is_none()
            .then_some("시작 값이 0 이하라 기간 수익률을 만들지 않음"),
    })
}

/// A curve block: points, statistics and, when no day has a value, why.
fn curve_block(rows: &[CurveRow], value_key: &str, empty: &str) -> Value {
    let blank_reason = if rows.iter().any(|row| row.value.is_some()) {
        None
    } else {
        Some(
            rows.iter()
                .rev()
                .find_map(|row| row.blank_reason.clone())
                .map_or_else(
                    || empty.to_string(),
                    |last| format!("값이 있는 날 없음 — {last}"),
                ),
        )
    };
    json!({
        "points": curve_points(rows, value_key),
        "stats": curve_stats(rows),
        "blank_reason": blank_reason,
    })
}

/// One market's own NAV per KST day, in its currency — nothing converted
/// (STRATEGY §1: the markets are separate accounts). A day's value is, in order:
///
/// * `market_values.<M>.nav` of that day's `toss_pnl_sample.v1` (the consumer's
///   cash + that market's holdings, `MARKET_SAMPLE`);
/// * an older sample without `market_values`: that currency's cash alone when the
///   sample's `markets` (the markets of its positions) does not name the market —
///   no holding there, so the NAV is the cash (`CASH_ONLY`); otherwise no value
///   (`NOT_RECORDED` — that day's holdings value was not written);
/// * the live snapshot's own KST day: the market block's NAV (`LIVE_SNAPSHOT`),
///   replacing that day's sample (the sample is the same poll, or an older one).
fn market_curve(
    market: &str,
    currency: &str,
    samples: &[&Value],
    live: Option<(String, Option<Dec>, Option<String>)>,
) -> Value {
    let word = market_word(market);
    let cash_key = if currency == "KRW" { "krw" } else { "usd" };
    let mut rows: Vec<CurveRow> = samples
        .iter()
        .filter_map(|sample| {
            let date = sample.get("kst_date")?.as_str()?.to_string();
            let recorded = sample
                .get("market_values")
                .and_then(|block| block.get(market))
                .filter(|block| block.is_object());
            let row = if let Some(block) = recorded {
                let value = Dec::of(block.get("nav"));
                let reason = value.is_none().then(|| {
                    block
                        .get("blank_reason")
                        .and_then(Value::as_str)
                        .map_or_else(
                            || {
                                format!(
                                    "{word} 평가액 없음 — REASON_NOT_RECORDED: 표본 {date} 의 market_values.{market} 에 nav·blank_reason 둘 다 없음"
                                )
                            },
                            str::to_string,
                        )
                });
                CurveRow {
                    date,
                    value,
                    basis: "MARKET_SAMPLE",
                    blank_reason: reason,
                }
            } else {
                match sample.get("markets").and_then(Value::as_array) {
                    Some(markets) if !markets.iter().any(|m| m.as_str() == Some(market)) => {
                        let value = Dec::of(sample.get("cash").and_then(|cash| cash.get(cash_key)));
                        let reason = value.is_none().then(|| {
                            format!("이 날 {currency} 예수금 기록 없음 — 0 으로 보지 않음")
                        });
                        CurveRow {
                            date,
                            value,
                            basis: "CASH_ONLY",
                            blank_reason: reason,
                        }
                    }
                    Some(_) => CurveRow {
                        date,
                        value: None,
                        basis: "NOT_RECORDED",
                        blank_reason: Some(format!(
                            "이 날 표본에 {word} 보유 평가액이 없음 — 시장별 평가액 기록 전 표본"
                        )),
                    },
                    None => CurveRow {
                        date,
                        value: None,
                        basis: "NOT_RECORDED",
                        blank_reason: Some(
                            "표본에 보유 시장 목록이 없어 시장별로 나누지 않음".to_string(),
                        ),
                    },
                }
            };
            Some(row)
        })
        .collect();
    if let Some((date, value, reason)) = live {
        let row = CurveRow {
            date: date.clone(),
            value,
            basis: "LIVE_SNAPSHOT",
            blank_reason: if value.is_none() { reason } else { None },
        };
        match rows.iter().position(|r| r.date == date) {
            Some(at) => rows[at] = row,
            None if rows.last().is_none_or(|last| last.date < date) => rows.push(row),
            None => {}
        }
    }
    let mut block = curve_block(
        &rows,
        "value",
        &format!("토스 일별 표본 0건 — {word} 곡선 없음"),
    );
    if let Value::Object(map) = &mut block {
        map.insert("market".into(), json!(market));
        map.insert("currency".into(), json!(currency));
    }
    block
}

/// A realized-P&L window: its name, its first day and whether a day is in it.
type Window = (&'static str, NaiveDate, Box<dyn Fn(NaiveDate) -> bool>);

/// One market's realized windows (market-local calendar: today, ISO week,
/// month, year — each window judged on its own).
fn realized_block(
    market: &str,
    currency: &str,
    orders: &[Order],
    verdicts: &HashMap<String, Realized>,
    now_us: i64,
    orders_reason: Option<&str>,
) -> Value {
    if let Some(reason) = orders_reason {
        return json!({"currency": currency, "tz_basis": "MARKET_LOCAL", "today": null, "periods": null, "unstamped": null, "blank_reason": reason});
    }
    let Some(today) = local_date(market, now_us.saturating_mul(1000))
        .and_then(|text| NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok())
    else {
        return json!({"currency": currency, "tz_basis": "MARKET_LOCAL", "today": null, "periods": null, "unstamped": null, "blank_reason": "시계가 시장 날짜를 주지 않음"});
    };
    let windows: [Window; 4] = [
        ("today", today, Box::new(move |day| day == today)),
        (
            "week",
            today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday())),
            Box::new(move |day: NaiveDate| day.iso_week() == today.iso_week()),
        ),
        (
            "month",
            today.with_day(1).unwrap_or(today),
            Box::new(move |day: NaiveDate| {
                (day.year(), day.month()) == (today.year(), today.month())
            }),
        ),
        (
            "year",
            NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today),
            Box::new(move |day: NaiveDate| day.year() == today.year()),
        ),
    ];
    let mut unstamped = 0usize;
    let mut dated: Vec<(NaiveDate, &Order)> = Vec::new();
    for order in orders {
        if text_of(&order.raw, "currency") != currency || filled_qty(&order.raw).is_none() {
            continue;
        }
        match order
            .stamp_us
            .and_then(|us| local_date(market, us.saturating_mul(1000)))
            .and_then(|text| NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok())
        {
            Some(day) => dated.push((day, order)),
            None => unstamped += 1,
        }
    }
    let mut periods = Map::new();
    for (name, start, inside) in &windows {
        let mut amount = Some(Dec::ZERO);
        let (mut realized_count, mut fill_count, mut unmatched, mut out_of_range) =
            (0usize, 0usize, 0usize, 0usize);
        for (day, order) in &dated {
            if !inside(*day) {
                continue;
            }
            fill_count += 1;
            let Some(verdict) = verdicts.get(&order.order_id) else {
                continue;
            };
            match verdict.status {
                "UNMATCHED" => unmatched += 1,
                "OUT_OF_RANGE" => out_of_range += 1,
                _ => {}
            }
            if let Some(pnl) = verdict.pnl {
                realized_count += 1;
                amount = amount.and_then(|acc| acc.checked_add(pnl));
            }
        }
        let reason = if amount.is_none() || out_of_range > 0 {
            Some("실현 손익 합계가 계산 범위를 넘음".to_string())
        } else {
            None
        };
        periods.insert(
            (*name).to_string(),
            json!({
                "amount": if out_of_range > 0 { Value::Null } else { dec_value(amount) },
                "start": start.format("%Y-%m-%d").to_string(),
                "through": today.format("%Y-%m-%d").to_string(),
                "fill_count": fill_count,
                "realized_count": realized_count,
                "unmatched_sells": unmatched,
                "blank_reason": reason,
            }),
        );
    }
    json!({
        "currency": currency,
        "tz_basis": "MARKET_LOCAL",
        "today": today.format("%Y-%m-%d").to_string(),
        "periods": periods,
        "unstamped": unstamped,
        "blank_reason": null,
    })
}

fn fill_row(
    order: &Order,
    verdict: Option<&Realized>,
    names: &HashMap<(String, String), String>,
    index: &NameIndex,
) -> Value {
    let row = &order.raw;
    let currency = text_of(row, "currency");
    let market = match currency.as_str() {
        "KRW" => Some("KR"),
        "USD" => Some("US"),
        _ => None,
    };
    let symbol = text_of(row, "symbol");
    let (name, name_reason) = match market {
        Some(market) => match names.get(&(market.to_string(), symbol.clone())) {
            Some(name) => (Some(name.clone()), None),
            None => match index.resolve(Some(market), &symbol) {
                Ok((name, _)) => (Some(name), None),
                Err(reason) => (None, Some(reason)),
            },
        },
        None => (None, Some(format!("통화 {currency} — 시장을 정하지 않음"))),
    };
    let local = market
        .zip(order.stamp_us)
        .and_then(|(market, us)| local_date(market, us.saturating_mul(1000)));
    let get = |key: &str| row.get(key).cloned().unwrap_or(Value::Null);
    let mut fill = json!({
        "order_id": order.order_id,
        "market": market,
        "symbol": symbol,
        "name": name,
        "name_blank_reason": name_reason,
        "side": get("side"),
        "order_type": get("order_type"),
        "status": get("status"),
        "quantity": dec_value(filled_qty(row)),
        "price": get("average_filled_price"),
        "amount": get("filled_amount"),
        "commission": get("commission"),
        "tax": get("tax"),
        "currency": if currency.is_empty() { Value::Null } else { Value::String(currency.clone()) },
        "filled_at": order.stamp_us.map_or(Value::Null, at_us),
        "local_date": local,
        "settlement_date": get("settlement_date"),
        "realized_pnl": dec_value(verdict.and_then(|v| v.pnl)),
        "realized_status": verdict.map_or("NOT_APPLICABLE", |v| v.status),
    });
    // SB-52: the Toss order record (`toss_order.v1`, its `execution` block) and the matcher.
    let status = verdict.map_or("NOT_APPLICABLE", |v| v.status);
    blank::reason_nulls(&mut fill, |key| match key {
        "market" | "local_date" if market.is_none() => blank::not_applicable(format!(
            "통화 {currency} — 국장·미장 계좌 밖(시장을 정하지 않음)"
        )),
        "local_date" | "filled_at" => blank::unjudgeable(
            "토스 주문 기록에 체결 시각이 없음",
            "토스 주문 기록 toss_order.v1",
            "시각 없음",
        ),
        "realized_pnl" => realized_blank(status),
        "amount" => toss_execution_blank("체결 금액(filledAmount)"),
        "settlement_date" => {
            toss_execution_blank("결제일(settlementDate) — 결제일을 추정하지 않음")
        }
        "commission" => toss_execution_blank("수수료(commission)"),
        "tax" => toss_execution_blank("세금(tax)"),
        "price" => toss_execution_blank("평균 체결가(averageFilledPrice)"),
        "quantity" => toss_execution_blank("체결 수량(filledQuantity)"),
        "currency" => blank::unjudgeable(
            "토스 주문 기록에 통화가 없음",
            "토스 주문 기록 toss_order.v1",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("토스 주문 기록에 {key} 값이 없음"),
            "토스 주문 기록 toss_order.v1",
            "값 없음",
        ),
    });
    fill
}

/// Why a fill cell from the Toss order answer's `execution` block is blank: the answer did not
/// carry `field` (`stockbot/portfolio/toss_account_ledger.py` `parse_toss_order` keeps what
/// Toss sent).
fn toss_execution_blank(field: &str) -> Value {
    blank::unjudgeable(
        format!("토스 주문 응답의 체결 정보(execution)에 {field} 값이 없음"),
        "토스 주문 기록 toss_order.v1 execution",
        "값 없음",
    )
}

const REVIEW_FIELDS: [&str; 16] = [
    "position_id",
    "symbol",
    "market",
    "first_seen_at",
    "entry_qty",
    "entry_avg",
    "scale_in_count",
    "entry_style",
    "buy_score",
    "buy_score_grade",
    "buy_score_status",
    "buy_score_horizon",
    "buy_score_frozen_at",
    "stock_score",
    "stock_score_grade",
    "stock_score_status",
];

fn iso_value(value: Option<&Value>) -> (Value, Option<String>) {
    match value.and_then(Value::as_str).filter(|t| !t.is_empty()) {
        None => (Value::Null, None),
        Some(text) => match fromisoformat_utc(text) {
            Some((us, true)) => (at_us(us), None),
            _ => (Value::Null, Some(format!("시각 {text} 에 시간대가 없음"))),
        },
    }
}

/// `ui.account.v1`.
pub fn account(reader: &TossReader, names: &NameIndex, now_us: i64) -> ModelOutput {
    let mut files = Vec::new();
    let mut defects: Vec<Value> = Vec::new();

    // Snapshot.
    let checked: Result<Snapshot<'_>, (&'static str, String)> = match reader.snapshot() {
        Outcome::Missing => Err((
            "NOT_WIRED",
            "토스 계좌 스냅샷이 아직 발행되지 않음 — 토스 계좌 서비스(stock-broker-view)가 돌지 않았음"
                .to_string(),
        )),
        Outcome::Unreadable(reason) => Err((
            "BROKEN",
            format!("토스 계좌 스냅샷을 읽지 못함 — {reason}"),
        )),
        Outcome::Loaded(doc) => check_snapshot(doc)
            .map_err(|why| ("BROKEN", format!("토스 계좌 스냅샷 계약 불일치 — {why}"))),
    };
    let broker_status = match &checked {
        Ok(snapshot) if now_us - snapshot.observed_us > STALE_AFTER_SEC * 1_000_000 => "STALE",
        Ok(_) => "LIVE",
        Err((status, _)) => status,
    };
    let mut snapshot_file = reader.source_file(
        "toss_snapshot",
        Part::Snapshot,
        "토스 계좌 서비스(stock-broker-view)가 아직 스냅샷을 쓰지 않음",
    );
    let broker = match &checked {
        Ok(snapshot) => {
            let observed = at_us(snapshot.observed_us);
            let stale_reason = (broker_status == "STALE").then(|| {
                format!(
                    "토스 관측 {} — {}초 기준을 넘김(보유는 진단용으로 보임)",
                    crate::legacy_import::py::kst_text(snapshot.observed_us).unwrap_or_default(),
                    STALE_AFTER_SEC
                )
            });
            if let Some(reason) = &stale_reason {
                snapshot_file.status = SourceStatus::Stale;
                snapshot_file.blank_reason = Some(reason.clone());
            }
            json!({
                "name": "TOSS",
                "authority": "READ_ONLY",
                "status": broker_status,
                "observed_at": observed,
                "snapshot_id": snapshot.doc.get("snapshot_id"),
                "account_ref": snapshot.doc.get("account_id").and_then(Value::as_str).map(mask_account),
                "stale_after_sec": STALE_AFTER_SEC,
                "position_count": snapshot.positions.len(),
                "blank_reason": stale_reason,
            })
        }
        Err((status, reason)) => {
            if *status == "BROKEN" {
                snapshot_file.status = SourceStatus::Unreadable;
                snapshot_file.blank_reason = Some(reason.clone());
            }
            json!({
                "name": "TOSS", "authority": "READ_ONLY", "status": status, "observed_at": null,
                "snapshot_id": null, "account_ref": null, "stale_after_sec": STALE_AFTER_SEC,
                "position_count": null, "blank_reason": reason,
            })
        }
    };
    files.push(snapshot_file);

    // Orders → FIFO.
    let mut orders_file = reader.source_file(
        "toss_orders",
        Part::Orders,
        "토스 계좌 저장소 없음 — 체결 0건으로 보지 않음",
    );
    let orders_reason: Option<String> = match orders_file.status {
        SourceStatus::Missing => {
            Some("토스 계좌 저장소가 없어 주문 원장을 읽지 못함 — 체결·실현 손익 없음".to_string())
        }
        SourceStatus::Unreadable => orders_file.blank_reason.clone(),
        _ => None,
    };
    // An unchanged order row keeps its old write time, so the table's own
    // clock cannot say the history is current: the service stamps every whole
    // read, and it reads the history right after it commits the snapshot. The
    // rows stay listed as fills; the realized sums need the history current.
    let mut realized_reason = orders_reason.clone();
    if realized_reason.is_none()
        && let Some((pulled, snapshot_written)) = reader.order_read_clock()
    {
        if let Some(at) = pulled {
            orders_file.mtime = rfc3339_micros(at);
        }
        let stale = match (pulled, snapshot_written) {
            (None, _) => Some(
                "주문 이력 조회 성공 시각이 기록되지 않음 — 실현 손익을 확정하지 않음".to_string(),
            ),
            _ if broker_status != "LIVE" => Some(format!(
                "토스 계좌 동기화가 {broker_status} — 그 뒤 체결을 몰라 실현 손익을 비움"
            )),
            (Some(at), Some(snapshot_at)) if at < snapshot_at => Some(format!(
                "최근 주기의 주문 이력 조회가 실패함(마지막 성공 {}) — 실현 손익을 비움",
                crate::legacy_import::py::kst_text(at).unwrap_or_default()
            )),
            _ => None,
        };
        if let Some(reason) = &stale {
            orders_file.status = SourceStatus::Stale;
            orders_file.blank_reason = Some(reason.clone());
        }
        realized_reason = stale;
    }
    files.push(orders_file);
    let mut orders: Vec<Order> = Vec::new();
    for (name, row) in reader.rows(Part::Orders) {
        match row.get("order_id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            Some(id) if row.is_object() => orders.push(Order {
                order_id: id.to_string(),
                stamp_us: order_stamp(row),
                raw: row.clone(),
            }),
            _ => defects.push(json!({"table": "toss_orders", "key": name, "reason": "order_id 없음 — 원장 행이 아님"})),
        }
    }
    let verdicts = annotate_fifo(&orders);

    // Markets.
    let holding_names: HashMap<(String, String), String> = match &checked {
        Ok(snapshot) => snapshot
            .positions
            .iter()
            .filter_map(|row| {
                Some((
                    (
                        row.get("market")?.as_str()?.to_string(),
                        row.get("symbol")?.as_str()?.to_string(),
                    ),
                    row.get("name")?.as_str()?.to_string(),
                ))
            })
            .collect(),
        Err(_) => HashMap::new(),
    };
    let mut markets = Map::new();
    for (market, currency) in MARKETS {
        let realized = realized_block(
            market,
            currency,
            &orders,
            &verdicts,
            now_us,
            realized_reason.as_deref(),
        );
        let snapshot = checked.as_ref().map_err(|(_, reason)| reason.as_str());
        markets.insert(
            market.to_string(),
            market_block(market, currency, snapshot, realized),
        );
    }
    let other_holdings: Vec<Value> = match &checked {
        Ok(snapshot) => {
            let observed = at_us(snapshot.observed_us);
            snapshot
                .positions
                .iter()
                .filter(|row| {
                    !matches!(row.get("market").and_then(Value::as_str), Some("KR" | "US"))
                })
                .map(|row| holding_row(row, &observed))
                .collect()
        }
        Err(_) => Vec::new(),
    };

    // Fills (latest first).
    let mut filled: Vec<&Order> = orders
        .iter()
        .filter(|o| filled_qty(&o.raw).is_some())
        .collect();
    filled.sort_by(|a, b| (b.stamp_us, &b.order_id).cmp(&(a.stamp_us, &a.order_id)));
    let fills_total = filled.len();
    let fills: Vec<Value> = filled
        .iter()
        .take(FILLS_CAP)
        .map(|order| fill_row(order, verdicts.get(&order.order_id), &holding_names, names))
        .collect();

    // Combined (display only).
    let capital_file = reader.source_file(
        "toss_capital_samples",
        Part::Capital,
        "토스 계좌 저장소 없음 — 자본 스냅샷을 아직 쓰지 않음",
    );
    let capital_reason = match capital_file.status {
        SourceStatus::Ok => None,
        _ => capital_file.blank_reason.clone(),
    };
    files.push(capital_file);
    let mut samples: Vec<&Value> = reader
        .rows(Part::Capital)
        .iter()
        .map(|(_, v)| v)
        .filter(|v| v.get("kst_date").and_then(Value::as_str).is_some())
        .collect();
    samples.sort_by(|a, b| a["kst_date"].as_str().cmp(&b["kst_date"].as_str()));
    let latest = samples.last().map(|sample| {
        let (observed, observed_reason) = iso_value(sample.get("observed_at"));
        let (fx_as_of, fx_reason) = iso_value(sample.pointer("/fx/as_of"));
        let mut latest = json!({
            "kst_date": sample.get("kst_date"),
            "observed_at": observed,
            "schema_version": sample.get("schema_version"),
            "restated_from": sample.pointer("/restated/from_schema"),
            "status": sample.get("status"),
            "nav_krw": sample.get("nav_krw"),
            "components": sample.get("components").cloned().unwrap_or(Value::Null),
            "fx": {
                "pair": sample.pointer("/fx/pair"),
                "rate": sample.pointer("/fx/rate"),
                "as_of": fx_as_of,
                "status": sample.pointer("/fx/status"),
            },
            "blank_reason": sample.get("blank_reason").and_then(Value::as_str).map(str::to_string)
                .or(observed_reason).or(fx_reason),
        });
        reason_capital(&mut latest, sample);
        latest
    });
    let broker_totals = match &checked {
        Ok(snapshot) => match snapshot.doc.get("totals").filter(|v| !v.is_null()) {
            Some(totals) => {
                let mut totals = totals.clone();
                if let Value::Object(map) = &mut totals {
                    map.insert("source".into(), json!("TOSS_OVERVIEW"));
                    map.insert("blank_reason".into(), Value::Null);
                }
                totals
            }
            None => {
                json!({"source": "TOSS_OVERVIEW", "blank_reason": "토스 스냅샷에 원화 개요가 없음"})
            }
        },
        Err((_, reason)) => json!({"source": "TOSS_OVERVIEW", "blank_reason": reason}),
    };
    let combined = json!({
        "basis": "DISPLAY_ONLY",
        "broker_totals": broker_totals,
        "capital": latest,
        "capital_blank_reason": if samples.is_empty() {
            Some(capital_reason.clone().unwrap_or_else(|| "자본 스냅샷 0건".to_string()))
        } else { None },
    });

    // Curve + flows.
    let flows_file = reader.source_file(
        "toss_capital_flows",
        Part::Flows,
        "토스 계좌 저장소 없음 — 입금·출금 원장 없음",
    );
    files.push(flows_file);
    let mut latest_flow: BTreeMap<String, &Value> = BTreeMap::new();
    for (_, row) in reader.rows(Part::Flows) {
        let key = row
            .get("flow_key")
            .and_then(Value::as_str)
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                format!("{}->{}", text_of(row, "from_date"), text_of(row, "to_date"))
            });
        let revision = row.get("revision").and_then(Value::as_i64).unwrap_or(1);
        let keep = latest_flow.get(&key).is_none_or(|kept| {
            revision >= kept.get("revision").and_then(Value::as_i64).unwrap_or(1)
        });
        if keep {
            latest_flow.insert(key, row);
        }
    }
    let mut flows: Vec<&Value> = latest_flow.into_values().collect();
    flows.sort_by(|a, b| {
        a.get("to_date")
            .and_then(Value::as_str)
            .cmp(&b.get("to_date").and_then(Value::as_str))
    });
    // Each market's own curve (its currency) from the daily Toss samples.
    let pnl_file = reader.source_file(
        "toss_pnl_samples",
        Part::Pnl,
        "토스 계좌 저장소 없음 — 시장별 곡선 없음",
    );
    files.push(pnl_file);
    let mut pnl_samples: Vec<&Value> = reader
        .rows(Part::Pnl)
        .iter()
        .map(|(_, v)| v)
        .filter(|v| v.get("kst_date").and_then(Value::as_str).is_some())
        .collect();
    pnl_samples.sort_by(|a, b| a["kst_date"].as_str().cmp(&b["kst_date"].as_str()));
    let live_day = checked
        .as_ref()
        .ok()
        .and_then(|snapshot| local_date("KR", snapshot.observed_us.saturating_mul(1000)));
    let mut market_curves = Map::new();
    for (market, currency) in MARKETS {
        let live = live_day.clone().map(|day| {
            let totals = &markets[market]["totals"];
            (
                day,
                Dec::of(totals.get("nav")),
                totals
                    .get("nav_blank_reason")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            )
        });
        market_curves.insert(
            market.to_string(),
            market_curve(market, currency, &pnl_samples, live),
        );
    }
    let per_market_empty = market_curves.values().all(|curve| curve["stats"].is_null());

    // The KRW-converted curve (display only): the capital samples as written.
    let converted: Vec<CurveRow> = samples
        .iter()
        .filter_map(|s| {
            let date = s.get("kst_date")?.as_str()?.to_string();
            let value = Dec::of(s.get("nav_krw"));
            let reason = value.is_none().then(|| {
                s.get("blank_reason").and_then(Value::as_str).map_or_else(
                    || {
                        format!(
                            "원화 환산 NAV 없음 — REASON_NOT_RECORDED: 표본 {date} 에 nav_krw·blank_reason 둘 다 없음"
                        )
                    },
                    str::to_string,
                )
            });
            Some(CurveRow {
                date,
                value,
                basis: "CAPITAL_SAMPLE",
                blank_reason: reason,
            })
        })
        .collect();
    let by_day: HashMap<&str, &Value> = samples
        .iter()
        .filter_map(|s| Some((s.get("kst_date")?.as_str()?, *s)))
        .collect();
    let converted_points: Vec<Value> = curve_points(&converted, "nav_krw")
        .into_iter()
        .map(|mut point| {
            let sample = point["date"]
                .as_str()
                .and_then(|day| by_day.get(day))
                .copied();
            if let (Value::Object(map), Some(sample)) = (&mut point, sample) {
                // The producer's own text (the change and statistics are computed in `Dec`).
                map.insert(
                    "nav_krw".into(),
                    sample.get("nav_krw").cloned().unwrap_or(Value::Null),
                );
                map.insert(
                    "status".into(),
                    sample.get("status").cloned().unwrap_or(Value::Null),
                );
                map.insert(
                    "fx_status".into(),
                    sample.pointer("/fx/status").cloned().unwrap_or(Value::Null),
                );
                // Which valuation the day used: v1 days leave the US holdings out.
                map.insert(
                    "schema_version".into(),
                    sample.get("schema_version").cloned().unwrap_or(Value::Null),
                );
                let restated = sample
                    .pointer("/restated/from_schema")
                    .cloned()
                    .unwrap_or(Value::Null);
                if restated.is_null() {
                    map.insert("restated_from_blank_reason".into(), not_restated());
                }
                map.insert("restated_from".into(), restated);
            }
            point
        })
        .collect();
    let curve = json!({
        "basis": "KRW_CONVERTED_DISPLAY",
        "points": converted_points,
        "stats": curve_stats(&converted),
        "markets": market_curves,
        "flows": flows.iter().map(|f| json!({
            "flow_id": f.get("flow_id"),
            "kind": f.get("kind"),
            "amount_krw": f.get("amount_krw"),
            "from_date": f.get("from_date"),
            "to_date": f.get("to_date"),
            "attribution_basis": f.get("attribution_basis"),
        })).collect::<Vec<_>>(),
        "flow_adjusted": null,
        "flow_adjusted_blank_reason": "입금·출금을 뺀 시간가중 자본곡선은 생산자가 아직 만들지 않음 — 곡선의 오르내림에 입금이 섞여 있음",
        "blank_reason": if samples.is_empty() { capital_reason.or(Some("자본 스냅샷 0건".to_string())) } else { None },
    });

    // Plan (frozen entry reviews).
    let reviews_file = reader.source_file(
        "toss_entry_reviews",
        Part::Reviews,
        "토스 계좌 저장소 없음 — 진입 검토 없음",
    );
    let reviews_reason = match reviews_file.status {
        SourceStatus::Missing => Some("진입 검토 기록이 없음".to_string()),
        SourceStatus::Unreadable => reviews_file.blank_reason.clone(),
        _ => None,
    };
    files.push(reviews_file);
    let reviews: Vec<Value> = reader
        .rows(Part::Reviews)
        .iter()
        .map(|(_, review)| {
            let mut row = Map::new();
            for key in REVIEW_FIELDS {
                row.insert(
                    key.to_string(),
                    review.get(key).cloned().unwrap_or(Value::Null),
                );
            }
            for key in ["first_seen_at", "buy_score_frozen_at"] {
                let (value, _) = iso_value(review.get(key));
                row.insert(key.to_string(), value);
            }
            let market = review
                .get("market")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let symbol = review
                .get("symbol")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            row.insert("name".into(), json!(holding_names.get(&(market, symbol))));
            Value::Object(row)
        })
        .collect();

    let gaps = vec![
        gap(
            "live_quote",
            "보유 종목 실시간 시세 구독 경로가 아직 없음 — 현재가·평가는 토스 관측 시각 값(장중 90초 · 장외 5분 주기)",
        ),
        gap(
            "plan_review",
            "체결의 계획 준수 복기는 아직 이 표면으로 옮기지 않음",
        ),
        gap(
            "advice",
            "보유 조언 생산자 없음 · 손절·목표 직접 지정은 §22 운영 명령 어휘(제동·해제만)에 없음",
        ),
        gap(
            "combined_realized",
            "국장·미장 실현 손익 합산 없음 — 환산 기준을 정한 생산자가 없음",
        ),
    ];

    let mut gaps = gaps;
    if per_market_empty {
        gaps.push(gap(
            "per_market_curve",
            "시장별 일별 NAV 표본 없음 — 토스 일별 표본에 값이 있는 날이 없음",
        ));
    }

    let data = json!({
        "broker": broker,
        "markets": markets,
        "other_holdings": other_holdings,
        "other_holdings_blank_reason": null,
        "fills": fills,
        "fills_total_count": fills_total,
        "fills_truncated": fills_total > FILLS_CAP,
        "fills_blank_reason": orders_reason,
        "combined": combined,
        "curve": curve,
        "plan": {"entry_reviews": reviews, "blank_reason": reviews_reason},
        "gaps": gaps,
        "row_defects": defects,
    });
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Dec {
        Dec::parse(text).unwrap()
    }

    #[test]
    fn decimals_parse_python_text_and_round_half_even() {
        assert_eq!(d("1E+2").text(), "100");
        assert_eq!(d("0E-8").text(), "0");
        assert_eq!(d("-0.0500").text(), "-0.05");
        assert_eq!(
            d("0.12345678901234567890123456789").text(),
            "0.123456789012"
        );
        assert_eq!(
            d("0.0000000000005").text(),
            "0",
            "half-even: 0.5e-12 rounds to even 0"
        );
        assert_eq!(d("0.0000000000015").text(), "0.000000000002");
        assert!(Dec::parse("NaN").is_none());
        assert!(Dec::parse("Infinity").is_none());
        assert!(Dec::parse("").is_none());
        assert!(Dec::parse("1.2.3").is_none());
        assert_eq!(d("10").checked_div(d("3"), 6).unwrap().text(), "3.333333");
        assert_eq!(d("2").checked_div(d("3"), 6).unwrap().text(), "0.666667");
        assert_eq!(d("-2").checked_div(d("3"), 6).unwrap().text(), "-0.666667");
        assert_eq!(
            d("1").checked_div(d("8"), 2).unwrap().text(),
            "0.12",
            "0.125 → even"
        );
        assert_eq!(
            d("3").checked_div(d("8"), 2).unwrap().text(),
            "0.38",
            "0.375 → even"
        );
        assert!(d("1").checked_div(Dec::ZERO, 2).is_none());
        assert_eq!(d("1.5").checked_mul(d("-2")).unwrap().text(), "-3");
    }

    #[test]
    fn the_account_id_is_masked() {
        assert_eq!(
            mask_account("toss_acct_0123456789abcdef01234567"),
            "toss_acct_…4567"
        );
    }
}
