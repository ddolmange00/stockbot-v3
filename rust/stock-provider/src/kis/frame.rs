//! KIS realtime frame parser — `H0STCNT0` (KRX trade) and `H0STASP0` (KRX book).
//!
//! # Wire shape
//!
//! One line is `encryption_flag|tr_id|data_count|payload`. `payload` is
//! `^`-separated and holds `data_count` consecutive records of exactly
//! [`TRADE_FIELD_COUNT`] / [`QUOTE_FIELD_COUNT`] columns each. Only
//! `encryption_flag == 0` is decoded; `1` is [`ProviderError::Unsupported`]
//! because this crate holds no key material (and must not).
//!
//! # Field indices
//!
//! No index is written down here. Every typed column is looked up **by name**
//! in the official column list ([`crate::kis::fields`]) with a `const fn`, so
//! a wrong or renamed column fails the build rather than reading its
//! neighbour. `golden_frame.rs` proves the list matches the wire using the
//! fixtures (the six ratio columns are the only decimals, `TRHT_YN` the only
//! alphabetic one, `BSOP_DATE` the only `YYYYMMDD` one, and a synthetic line
//! whose `STCK_PRPR` and `BIDP1` differ pins the price column itself).
//!
//! # Time
//!
//! A frame carries `HHMMSS` and nothing else, so `occurred_at_ns` is composed
//! from a [`SessionClock`] the caller supplies. The caller owns the calendar
//! (`stock-data::calendar`, S8 B); this module only does integer arithmetic.
//! `available_at_ns == ingested_at_ns` for a stream: a tick becomes knowable at
//! the instant it reaches us.

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::time::Pit4;

use crate::error::ProviderError;
use crate::kis::fields::{QUOTE_FIELDS, TRADE_FIELDS, index_of};

/// KRX trade (체결) TR id.
pub const TRADE_TR_ID: &str = "H0STCNT0";
/// KRX order book (호가) TR id.
pub const QUOTE_TR_ID: &str = "H0STASP0";
/// Columns in one `H0STCNT0` record.
pub const TRADE_FIELD_COUNT: usize = TRADE_FIELDS.len();
/// Columns in one `H0STASP0` record.
pub const QUOTE_FIELD_COUNT: usize = QUOTE_FIELDS.len();
/// Book depth published by `H0STASP0` on each side.
pub const DEPTH_LEVELS: usize = 10;

/// KRX quotes prices in whole won, so every price in these frames is
/// `Fixed` at scale 0. A fractional won does not exist on this venue.
pub const KRX_PRICE_SCALE: u8 = 0;

/// Whether a numeric column may carry a minus sign.
///
/// A price or a resting size never can: a negative one is corrupt wire, and
/// accepting it would put a negative level into the book or a negative volume
/// into a bar. Change-versus-previous-close columns genuinely can, which is
/// why the policy is an argument rather than a blanket rule.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SignPolicy {
    /// Refuse anything below zero.
    NonNegative,
    /// Accept the full `i64` range.
    Signed,
}

// --- H0STCNT0 column indices, derived by name at compile time --------------
const T_SYMBOL: usize = index_of(&TRADE_FIELDS, "MKSC_SHRN_ISCD");
const T_TIME: usize = index_of(&TRADE_FIELDS, "STCK_CNTG_HOUR");
const T_PRICE: usize = index_of(&TRADE_FIELDS, "STCK_PRPR");
const T_TRADE_VOLUME: usize = index_of(&TRADE_FIELDS, "CNTG_VOL");
const T_ACC_VOLUME: usize = index_of(&TRADE_FIELDS, "ACML_VOL");
const T_SIDE: usize = index_of(&TRADE_FIELDS, "CCLD_DVSN");

// --- H0STASP0 column indices, derived by name at compile time --------------
const Q_SYMBOL: usize = index_of(&QUOTE_FIELDS, "MKSC_SHRN_ISCD");
const Q_TIME: usize = index_of(&QUOTE_FIELDS, "BSOP_HOUR");
const Q_ASK_PRICE_BASE: usize = index_of(&QUOTE_FIELDS, "ASKP1");
const Q_BID_PRICE_BASE: usize = index_of(&QUOTE_FIELDS, "BIDP1");
const Q_ASK_SIZE_BASE: usize = index_of(&QUOTE_FIELDS, "ASKP_RSQN1");
const Q_BID_SIZE_BASE: usize = index_of(&QUOTE_FIELDS, "BIDP_RSQN1");
const Q_TOTAL_ASK_SIZE: usize = index_of(&QUOTE_FIELDS, "TOTAL_ASKP_RSQN");
const Q_TOTAL_BID_SIZE: usize = index_of(&QUOTE_FIELDS, "TOTAL_BIDP_RSQN");

const NS_PER_SEC: i64 = 1_000_000_000;

provider_enum! {
    /// `CCLD_DVSN` — which side initiated the trade.
    ///
    /// The three codes KIS documents for this column. An unknown code is
    /// [`ProviderError::Malformed`]: guessing the aggressor side would corrupt
    /// every buy/sell imbalance measure built on it.
    pub enum TradeSide {
        /// `1` — buy-initiated (체결가 상승 방향).
        Buy => "1",
        /// `3` — pre-open single-price auction.
        PreOpen => "3",
        /// `5` — sell-initiated.
        Sell => "5",
    }
}

/// Maps a session date to instants.
///
/// `session_midnight_ns` is the epoch-nanosecond instant of `00:00:00` local
/// exchange time on the session date. Producing it is a calendar job and
/// belongs to `stock-data::calendar` (S8 B) — this crate owns no timezone
/// database and reads no clock.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SessionClock {
    session_midnight_ns: i64,
    ingested_at_ns: i64,
}

impl SessionClock {
    /// Binds a session midnight to the instant the frame was received.
    ///
    /// `ingested_at_ns` must not precede `session_midnight_ns`: a frame that
    /// arrived before its own session started cannot be placed on the tape.
    pub fn new(session_midnight_ns: i64, ingested_at_ns: i64) -> Result<Self, ProviderError> {
        if ingested_at_ns < session_midnight_ns {
            return Err(ProviderError::ClockWentBackward {
                now_ns: ingested_at_ns,
                previous_ns: session_midnight_ns,
            });
        }
        Ok(SessionClock {
            session_midnight_ns,
            ingested_at_ns,
        })
    }

    /// Epoch-ns of `00:00:00` exchange-local on the session date.
    pub const fn session_midnight_ns(self) -> i64 {
        self.session_midnight_ns
    }

    /// Epoch-ns at which the frame reached us.
    pub const fn ingested_at_ns(self) -> i64 {
        self.ingested_at_ns
    }

    /// Composes `HHMMSS` with the session date.
    fn occurred_at_ns(self, tr: &str, hhmmss: TimeOfDay) -> Result<i64, ProviderError> {
        let secs = i64::from(hhmmss.seconds_since_midnight());
        let offset = secs
            .checked_mul(NS_PER_SEC)
            .ok_or(ProviderError::Overflow("SessionClock::occurred_at_ns"))?;
        let occurred = self
            .session_midnight_ns
            .checked_add(offset)
            .ok_or(ProviderError::Overflow("SessionClock::occurred_at_ns"))?;
        if occurred > self.ingested_at_ns {
            return Err(ProviderError::Malformed {
                tr: tr.to_string(),
                field: "occurred_at_ns".to_string(),
                reason: format!(
                    "event time {occurred} is after ingest {ingest}",
                    ingest = self.ingested_at_ns
                ),
            });
        }
        Ok(occurred)
    }
}

/// Exchange wall-clock `HHMMSS` as published in the frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeOfDay {
    hour: u8,
    minute: u8,
    second: u8,
}

impl TimeOfDay {
    /// Parses exactly six digits. Anything else — five digits, a sign, a
    /// 25th hour — is refused rather than clamped.
    pub fn parse(tr: &str, field: &'static str, raw: &str) -> Result<Self, ProviderError> {
        let malformed = |reason: String| ProviderError::Malformed {
            tr: tr.to_string(),
            field: field.to_string(),
            reason,
        };
        if raw.len() != 6 || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(malformed(format!("{raw:?} is not HHMMSS")));
        }
        let digits = |from: usize| -> u8 {
            // Six ASCII digits were just verified, so both bytes are 0..=9.
            (raw.as_bytes()[from] - b'0') * 10 + (raw.as_bytes()[from + 1] - b'0')
        };
        let (hour, minute, second) = (digits(0), digits(2), digits(4));
        if hour > 23 || minute > 59 || second > 59 {
            return Err(malformed(format!("{raw:?} is not a legal wall clock")));
        }
        Ok(TimeOfDay {
            hour,
            minute,
            second,
        })
    }

    /// Hour `0..=23`.
    pub const fn hour(self) -> u8 {
        self.hour
    }

    /// Minute `0..=59`.
    pub const fn minute(self) -> u8 {
        self.minute
    }

    /// Second `0..=59`.
    pub const fn second(self) -> u8 {
        self.second
    }

    /// Seconds elapsed since exchange-local midnight.
    pub const fn seconds_since_midnight(self) -> u32 {
        (self.hour as u32) * 3600 + (self.minute as u32) * 60 + (self.second as u32)
    }
}

/// The three clocks a stream record can honestly carry.
///
/// [`Pit4`] needs a fourth — `decision_at` — which has not happened when a
/// frame is parsed. Stamping it with the ingest instant would assert that a
/// decision was taken against this tick, so the frame carries three clocks and
/// mints the [`Pit4`] at decision time through [`StreamPit::at_decision`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct StreamPit {
    occurred_at_ns: i64,
    available_at_ns: i64,
    ingested_at_ns: i64,
}

impl StreamPit {
    /// A stream datum becomes knowable when it reaches us, so
    /// `available_at == ingested_at`.
    fn stream(occurred_at_ns: i64, ingested_at_ns: i64) -> StreamPit {
        StreamPit {
            occurred_at_ns,
            available_at_ns: ingested_at_ns,
            ingested_at_ns,
        }
    }

    /// Market event time.
    pub const fn occurred_at_ns(self) -> i64 {
        self.occurred_at_ns
    }

    /// Instant the datum became knowable to us.
    pub const fn available_at_ns(self) -> i64 {
        self.available_at_ns
    }

    /// Instant we received it.
    pub const fn ingested_at_ns(self) -> i64 {
        self.ingested_at_ns
    }

    /// Completes the PIT quartet with the instant a decision is taken.
    ///
    /// Fails with [`stock_domain::error::DomainError::PitOrderViolation`] when
    /// the decision precedes ingest — that is look-ahead, not a rounding issue.
    pub fn at_decision(self, decision_at_ns: i64) -> Result<Pit4, ProviderError> {
        Ok(Pit4::new(
            self.occurred_at_ns,
            self.available_at_ns,
            self.ingested_at_ns,
            decision_at_ns,
        )?)
    }
}

/// One decoded `H0STCNT0` record.
///
/// Typed fields are the ones the engine consumes; [`raw`](Self::raw) keeps all
/// [`TRADE_FIELD_COUNT`] columns verbatim, including the typed ones, so
/// provenance survives without a second parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KisTradeFrame {
    instrument_id: InstrumentId,
    market: MarketId,
    time_of_day: TimeOfDay,
    price: Fixed,
    trade_volume: Fixed,
    accumulated_volume: Fixed,
    side: TradeSide,
    pit: StreamPit,
    raw: Vec<String>,
}

impl KisTradeFrame {
    /// Permanent instrument identity (the KRX short code as published).
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Always [`MarketId::Kr`] for `H0STCNT0`.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// `STCK_CNTG_HOUR` as published.
    pub const fn time_of_day(&self) -> TimeOfDay {
        self.time_of_day
    }

    /// `STCK_PRPR` — trade price, scale [`KRX_PRICE_SCALE`].
    pub const fn price(&self) -> Fixed {
        self.price
    }

    /// `CNTG_VOL` — size of this trade.
    pub const fn trade_volume(&self) -> Fixed {
        self.trade_volume
    }

    /// `ACML_VOL` — session cumulative volume as of this trade.
    pub const fn accumulated_volume(&self) -> Fixed {
        self.accumulated_volume
    }

    /// `CCLD_DVSN` — aggressor side.
    pub const fn side(&self) -> TradeSide {
        self.side
    }

    /// The three stream clocks.
    pub const fn pit(&self) -> StreamPit {
        self.pit
    }

    /// All 46 columns verbatim.
    pub fn raw(&self) -> &[String] {
        &self.raw
    }
}

/// One price level of the published book.
///
/// Both members are as published: KIS pads unused depth with `0`. Deciding
/// that a `0` level means "no liquidity" is [`crate::quote`]'s job, not this
/// module's — the parser's contract is to lose nothing.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RawLevel {
    /// Level price, scale [`KRX_PRICE_SCALE`].
    pub price: Fixed,
    /// Resting size at that price.
    pub size: Fixed,
}

/// One decoded `H0STASP0` record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KisQuoteFrame {
    instrument_id: InstrumentId,
    market: MarketId,
    time_of_day: TimeOfDay,
    asks: [RawLevel; DEPTH_LEVELS],
    bids: [RawLevel; DEPTH_LEVELS],
    total_ask_size: Fixed,
    total_bid_size: Fixed,
    pit: StreamPit,
    raw: Vec<String>,
}

impl KisQuoteFrame {
    /// Permanent instrument identity.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Always [`MarketId::Kr`] for `H0STASP0`.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// `BSOP_HOUR` as published.
    pub const fn time_of_day(&self) -> TimeOfDay {
        self.time_of_day
    }

    /// `ASKP1..ASKP10` paired with `ASKP_RSQN1..10`, best first.
    pub const fn asks(&self) -> &[RawLevel; DEPTH_LEVELS] {
        &self.asks
    }

    /// `BIDP1..BIDP10` paired with `BIDP_RSQN1..10`, best first.
    pub const fn bids(&self) -> &[RawLevel; DEPTH_LEVELS] {
        &self.bids
    }

    /// `TOTAL_ASKP_RSQN`.
    pub const fn total_ask_size(&self) -> Fixed {
        self.total_ask_size
    }

    /// `TOTAL_BIDP_RSQN`.
    pub const fn total_bid_size(&self) -> Fixed {
        self.total_bid_size
    }

    /// The three stream clocks.
    pub const fn pit(&self) -> StreamPit {
        self.pit
    }

    /// All 59 columns verbatim.
    pub fn raw(&self) -> &[String] {
        &self.raw
    }
}

/// A decoded realtime record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KisRecord {
    /// `H0STCNT0` trade.
    Trade(Box<KisTradeFrame>),
    /// `H0STASP0` book snapshot.
    Quote(Box<KisQuoteFrame>),
}

/// Decodes one realtime line into its `data_count` records.
///
/// Returns every record or nothing: a payload whose column count does not
/// divide into whole records is refused outright, because the alternative is
/// decoding a shifted record as if it were valid.
pub fn parse_frame(line: &str, clock: SessionClock) -> Result<Vec<KisRecord>, ProviderError> {
    let mut parts = line.splitn(4, '|');
    let flag = parts
        .next()
        .ok_or_else(|| ProviderError::FrameShape("empty line".to_string()))?;
    let tr = parts.next().ok_or_else(|| {
        ProviderError::FrameShape(format!("{line:?} has no tr_id after the encryption flag"))
    })?;
    let count_raw = parts
        .next()
        .ok_or_else(|| ProviderError::FrameShape(format!("{line:?} has no data_count")))?;
    let payload = parts
        .next()
        .ok_or_else(|| ProviderError::FrameShape(format!("{line:?} has no payload")))?;

    match flag {
        "0" => {}
        "1" => {
            return Err(ProviderError::Unsupported {
                tr: tr.to_string(),
                reason: "encrypted payload (flag 1); this crate holds no key material".to_string(),
            });
        }
        other => {
            return Err(ProviderError::FrameShape(format!(
                "encryption flag must be 0 or 1, got {other:?}"
            )));
        }
    }

    let field_count = match tr {
        TRADE_TR_ID => TRADE_FIELD_COUNT,
        QUOTE_TR_ID => QUOTE_FIELD_COUNT,
        other => {
            return Err(ProviderError::Unsupported {
                tr: other.to_string(),
                reason: "no parser is registered for this TR id".to_string(),
            });
        }
    };

    let count: usize = count_raw.parse().map_err(|_| ProviderError::Malformed {
        tr: tr.to_string(),
        field: "data_count".to_string(),
        reason: format!("{count_raw:?} is not a record count"),
    })?;
    if count == 0 {
        return Err(ProviderError::Malformed {
            tr: tr.to_string(),
            field: "data_count".to_string(),
            reason: "a frame must carry at least one record".to_string(),
        });
    }

    let fields: Vec<&str> = payload.split('^').collect();
    let expected = count
        .checked_mul(field_count)
        .ok_or(ProviderError::Overflow("parse_frame::expected_fields"))?;
    if fields.len() != expected {
        return Err(ProviderError::Malformed {
            tr: tr.to_string(),
            field: "payload".to_string(),
            reason: format!(
                "expected {expected} fields ({count} x {field_count}), found {found}",
                found = fields.len()
            ),
        });
    }

    let mut records = Vec::with_capacity(count);
    for chunk in fields.chunks_exact(field_count) {
        records.push(match tr {
            TRADE_TR_ID => KisRecord::Trade(Box::new(parse_trade(chunk, clock)?)),
            QUOTE_TR_ID => KisRecord::Quote(Box::new(parse_quote(chunk, clock)?)),
            // `field_count` was resolved from the same match above.
            other => {
                return Err(ProviderError::Unsupported {
                    tr: other.to_string(),
                    reason: "no parser is registered for this TR id".to_string(),
                });
            }
        });
    }
    Ok(records)
}

fn parse_trade(fields: &[&str], clock: SessionClock) -> Result<KisTradeFrame, ProviderError> {
    let tr = TRADE_TR_ID;
    let instrument_id = instrument(tr, fields[T_SYMBOL])?;
    let time_of_day = TimeOfDay::parse(tr, "STCK_CNTG_HOUR", fields[T_TIME])?;
    let price = fixed(tr, "STCK_PRPR", fields[T_PRICE], SignPolicy::NonNegative)?;
    let trade_volume = fixed(
        tr,
        "CNTG_VOL",
        fields[T_TRADE_VOLUME],
        SignPolicy::NonNegative,
    )?;
    let accumulated_volume = fixed(
        tr,
        "ACML_VOL",
        fields[T_ACC_VOLUME],
        SignPolicy::NonNegative,
    )?;
    let side = TradeSide::from_code(fields[T_SIDE]).map_err(|_| ProviderError::Malformed {
        tr: tr.to_string(),
        field: "CCLD_DVSN".to_string(),
        reason: format!(
            "{code:?} is not a documented 체결구분",
            code = fields[T_SIDE]
        ),
    })?;
    let occurred_at_ns = clock.occurred_at_ns(tr, time_of_day)?;

    Ok(KisTradeFrame {
        instrument_id,
        market: MarketId::Kr,
        time_of_day,
        price,
        trade_volume,
        accumulated_volume,
        side,
        pit: StreamPit::stream(occurred_at_ns, clock.ingested_at_ns()),
        raw: fields.iter().map(|f| (*f).to_string()).collect(),
    })
}

fn parse_quote(fields: &[&str], clock: SessionClock) -> Result<KisQuoteFrame, ProviderError> {
    let tr = QUOTE_TR_ID;
    let instrument_id = instrument(tr, fields[Q_SYMBOL])?;
    let time_of_day = TimeOfDay::parse(tr, "BSOP_HOUR", fields[Q_TIME])?;

    let zero = krx_zero()?;
    let mut asks = [RawLevel {
        price: zero,
        size: zero,
    }; DEPTH_LEVELS];
    let mut bids = asks;
    for level in 0..DEPTH_LEVELS {
        let ordinal = level + 1;
        asks[level] = RawLevel {
            price: fixed_indexed(
                tr,
                "ASKP",
                ordinal,
                fields[Q_ASK_PRICE_BASE + level],
                SignPolicy::NonNegative,
            )?,
            size: fixed_indexed(
                tr,
                "ASKP_RSQN",
                ordinal,
                fields[Q_ASK_SIZE_BASE + level],
                SignPolicy::NonNegative,
            )?,
        };
        bids[level] = RawLevel {
            price: fixed_indexed(
                tr,
                "BIDP",
                ordinal,
                fields[Q_BID_PRICE_BASE + level],
                SignPolicy::NonNegative,
            )?,
            size: fixed_indexed(
                tr,
                "BIDP_RSQN",
                ordinal,
                fields[Q_BID_SIZE_BASE + level],
                SignPolicy::NonNegative,
            )?,
        };
    }

    let total_ask_size = fixed(
        tr,
        "TOTAL_ASKP_RSQN",
        fields[Q_TOTAL_ASK_SIZE],
        SignPolicy::NonNegative,
    )?;
    let total_bid_size = fixed(
        tr,
        "TOTAL_BIDP_RSQN",
        fields[Q_TOTAL_BID_SIZE],
        SignPolicy::NonNegative,
    )?;
    let occurred_at_ns = clock.occurred_at_ns(tr, time_of_day)?;

    Ok(KisQuoteFrame {
        instrument_id,
        market: MarketId::Kr,
        time_of_day,
        asks,
        bids,
        total_ask_size,
        total_bid_size,
        pit: StreamPit::stream(occurred_at_ns, clock.ingested_at_ns()),
        raw: fields.iter().map(|f| (*f).to_string()).collect(),
    })
}

fn instrument(tr: &str, raw: &str) -> Result<InstrumentId, ProviderError> {
    InstrumentId::new(raw).map_err(|_| ProviderError::Malformed {
        tr: tr.to_string(),
        field: "MKSC_SHRN_ISCD".to_string(),
        reason: "instrument code is blank".to_string(),
    })
}

/// Zero won at [`KRX_PRICE_SCALE`].
///
/// Returned as a `Result` rather than a `const`: `DomainError` owns a `String`,
/// so `Fixed::new` cannot be unwrapped in a constant, and `unwrap`/`expect` are
/// banned outside `tests/`. The error is simply propagated.
fn krx_zero() -> Result<Fixed, ProviderError> {
    Ok(Fixed::new(0, KRX_PRICE_SCALE)?)
}

fn fixed(tr: &str, field: &str, raw: &str, sign: SignPolicy) -> Result<Fixed, ProviderError> {
    let value: i64 = raw.parse().map_err(|_| ProviderError::Malformed {
        tr: tr.to_string(),
        field: field.to_string(),
        reason: format!("{raw:?} is not an integer"),
    })?;
    if sign == SignPolicy::NonNegative && value < 0 {
        return Err(ProviderError::Malformed {
            tr: tr.to_string(),
            field: field.to_string(),
            reason: format!("{value} is negative; a price or a resting size cannot be"),
        });
    }
    Ok(Fixed::new(value, KRX_PRICE_SCALE)?)
}

fn fixed_indexed(
    tr: &str,
    field: &str,
    ordinal: usize,
    raw: &str,
    sign: SignPolicy,
) -> Result<Fixed, ProviderError> {
    fixed(tr, &format!("{field}{ordinal}"), raw, sign)
}
