//! KIS realtime frame parser — `H0STCNT0` (KRX trade), `H0NXCNT0` (NXT trade),
//! `H0STASP0` (KRX book), `HDFSCNT0` (overseas trade) and `HDFSASP0` (US
//! level-1 book).
//!
//! # Wire shape
//!
//! One line is `encryption_flag|tr_id|data_count|payload`. `payload` is
//! `^`-separated and holds `data_count` consecutive records of exactly the
//! column count that TR declares. Dispatch is by **TR id + observed column
//! count**, never by TR id alone: `H0NXCNT0` has the same 46-column shape as
//! `H0STCNT0` but a different meaning at index 21, and `HDFSCNT0` exists in a
//! current 25-column and a key-prefixed 26-column form (a leading 실시간종목코드,
//! then the 25 columns unshifted) — the form the live wire carries.
//!
//! # Encryption flag
//!
//! Only `encryption_flag == 0` is decoded. The official legacy dispatcher
//! shows flag `1` on the **account execution/notice** TRs (`H0STCNI0` and
//! friends), which are decrypted with the subscription-returned AES key — a
//! separate channel with a separate owner. A market-data frame arriving
//! encrypted is therefore [`ProviderError::Unsupported`]
//! (`UNSUPPORTED_ENCRYPTED_MARKET_DATA`): this crate holds no key material,
//! and parsing ciphertext as carets would invent data.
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
//! For `HDFSCNT0` the local time is `XHMS` and the [`SessionClock`] must carry
//! **that venue's** local midnight, not KST.
//! `available_at_ns == ingested_at_ns` for a stream: a tick becomes knowable at
//! the instant it reaches us.
//!
//! # Price scale
//!
//! KRX and NXT quote whole won ([`KRX_PRICE_SCALE`] = 0). The overseas feed
//! carries its own decimal-place count in `ZDIV`, so every price on an
//! [`OverseasTradeFrame`] is [`Fixed`] at that scale — reusing scale 0 there
//! would silently multiply every price by `10^ZDIV`.

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::time::Pit4;

use crate::error::ProviderError;
use crate::kis::fields::{
    NXT_TRADE_FIELDS, OVERSEAS_QUOTE_DEPTH_FIELD_COUNT, OVERSEAS_QUOTE_DEPTH_SCHEMA,
    OVERSEAS_QUOTE_FIELDS, OVERSEAS_QUOTE_LEGACY_FIELD_COUNT, OVERSEAS_QUOTE_LEGACY_SCHEMA,
    OVERSEAS_TRADE_FIELDS, OVERSEAS_TRADE_LEGACY_FIELD_COUNT, OVERSEAS_TRADE_LEGACY_SCHEMA,
    QUOTE_FIELDS, TRADE_FIELDS, index_of,
};
use crate::kis::symbols::from_kis_us;

/// KRX trade (체결) TR id.
pub const TRADE_TR_ID: &str = "H0STCNT0";
/// NXT trade (체결) TR id — same 46-column shape, different venue.
pub const NXT_TRADE_TR_ID: &str = "H0NXCNT0";
/// KRX order book (호가) TR id.
pub const QUOTE_TR_ID: &str = "H0STASP0";
/// Overseas trade (해외주식 체결) TR id.
pub const OVERSEAS_TRADE_TR_ID: &str = "HDFSCNT0";
/// Overseas book (해외주식 실시간호가, US level 1) TR id.
pub const OVERSEAS_QUOTE_TR_ID: &str = "HDFSASP0";
/// Columns in one current-schema `HDFSASP0` record.
pub const OVERSEAS_QUOTE_FIELD_COUNT: usize = OVERSEAS_QUOTE_FIELDS.len();
/// Columns in one `H0STCNT0` record.
pub const TRADE_FIELD_COUNT: usize = TRADE_FIELDS.len();
/// Columns in one `H0NXCNT0` record.
pub const NXT_TRADE_FIELD_COUNT: usize = NXT_TRADE_FIELDS.len();
/// Columns in one `H0STASP0` record.
pub const QUOTE_FIELD_COUNT: usize = QUOTE_FIELDS.len();
/// Columns in one current-schema `HDFSCNT0` record.
pub const OVERSEAS_TRADE_FIELD_COUNT: usize = OVERSEAS_TRADE_FIELDS.len();
/// Largest `ZDIV` (decimal places) this parser will honour on the overseas
/// feed. `Fixed` allows 18; anything beyond that is a corrupt header, not a
/// currency.
pub const MAX_OVERSEAS_SCALE: u8 = 8;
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
const T_ASK1: usize = index_of(&TRADE_FIELDS, "ASKP1");
const T_BID1: usize = index_of(&TRADE_FIELDS, "BIDP1");
const T_ASK1_SIZE: usize = index_of(&TRADE_FIELDS, "ASKP_RSQN1");
const T_BID1_SIZE: usize = index_of(&TRADE_FIELDS, "BIDP_RSQN1");

// --- H0NXCNT0 column indices, derived by name at compile time --------------
const N_SYMBOL: usize = index_of(&NXT_TRADE_FIELDS, "MKSC_SHRN_ISCD");
const N_TIME: usize = index_of(&NXT_TRADE_FIELDS, "STCK_CNTG_HOUR");
const N_PRICE: usize = index_of(&NXT_TRADE_FIELDS, "STCK_PRPR");
const N_TRADE_VOLUME: usize = index_of(&NXT_TRADE_FIELDS, "CNTG_VOL");
const N_ACC_VOLUME: usize = index_of(&NXT_TRADE_FIELDS, "ACML_VOL");
/// NXT's own name for the column KRX calls `CCLD_DVSN`. Kept as a raw string.
const N_TRADE_CLASS: usize = index_of(&NXT_TRADE_FIELDS, "CNTG_CLS_CODE");

// --- HDFSCNT0 column indices, derived by name at compile time --------------
const O_SYMBOL: usize = index_of(&OVERSEAS_TRADE_FIELDS, "SYMB");
const O_SCALE: usize = index_of(&OVERSEAS_TRADE_FIELDS, "ZDIV");
const O_BUSINESS_DATE: usize = index_of(&OVERSEAS_TRADE_FIELDS, "TYMD");
const O_LOCAL_DATE: usize = index_of(&OVERSEAS_TRADE_FIELDS, "XYMD");
const O_LOCAL_TIME: usize = index_of(&OVERSEAS_TRADE_FIELDS, "XHMS");
const O_LAST: usize = index_of(&OVERSEAS_TRADE_FIELDS, "LAST");
const O_TRADE_VOLUME: usize = index_of(&OVERSEAS_TRADE_FIELDS, "EVOL");
const O_ACC_VOLUME: usize = index_of(&OVERSEAS_TRADE_FIELDS, "TVOL");
const O_BID: usize = index_of(&OVERSEAS_TRADE_FIELDS, "PBID");
const O_ASK: usize = index_of(&OVERSEAS_TRADE_FIELDS, "PASK");
const O_BID_SIZE: usize = index_of(&OVERSEAS_TRADE_FIELDS, "VBID");
const O_ASK_SIZE: usize = index_of(&OVERSEAS_TRADE_FIELDS, "VASK");

// --- HDFSASP0 column indices, derived by name at compile time --------------
const OQ_SYMBOL: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "symb");
const OQ_SCALE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "zdiv");
const OQ_LOCAL_DATE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "xymd");
const OQ_LOCAL_TIME: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "xhms");
const OQ_TOTAL_BID_SIZE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "bvol");
const OQ_TOTAL_ASK_SIZE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "avol");
const OQ_BID_PRICE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "pbid1");
const OQ_ASK_PRICE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "pask1");
const OQ_BID_SIZE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "vbid1");
const OQ_ASK_SIZE: usize = index_of(&OVERSEAS_QUOTE_FIELDS, "vask1");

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
    /// `CCLD_DVSN` — which side initiated the KRX trade.
    ///
    /// The official legacy KIS sample documents exactly these three codes for
    /// `H0STCNT0`. **Exhaustiveness is unconfirmed**: that is a sample, not an
    /// API guarantee that no fourth code can ever appear
    /// (GPT-PROPOSAL-0002 §1·§9). An unknown code is therefore
    /// [`ProviderError::Malformed`] with the raw value in the message —
    /// fail-honest, widen only on an official update or a live capture.
    ///
    /// This enum is **KRX-only**. NXT's index 21 is `CNTG_CLS_CODE`, a
    /// different id with no published value table, and aliasing it here would
    /// assert a meaning nobody has published.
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
    /// Rebuilds saved stream clocks without manufacturing a decision clock.
    pub(crate) fn restore_saved(
        occurred_at_ns: i64,
        available_at_ns: i64,
        ingested_at_ns: i64,
        captured_at_ns: i64,
    ) -> Result<Self, ProviderError> {
        if occurred_at_ns < 0
            || occurred_at_ns > ingested_at_ns
            || available_at_ns != ingested_at_ns
            || ingested_at_ns > captured_at_ns
        {
            return Err(ProviderError::InvalidQuoteCheckpoint {
                reason: "stream clocks violate receipt or capture boundary".into(),
            });
        }
        Ok(Self {
            occurred_at_ns,
            available_at_ns,
            ingested_at_ns,
        })
    }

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

    /// Execution venue, preserved so an identical field shape does not erase it.
    pub const fn venue(&self) -> &'static str {
        VENUE_KRX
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

    /// The best bid and ask the print carries, `(bid, ask)`: `BIDP1`/`BIDP_RSQN1` and
    /// `ASKP1`/`ASKP_RSQN1`, as published (a `0` is padding — [`crate::quote`] decides).
    /// Read from [`raw`](Self::raw) when asked, so a malformed book column refuses this top of
    /// book and never the print.
    pub fn top_of_book(&self) -> Result<(RawLevel, RawLevel), ProviderError> {
        let column = |index: usize, name: &str| {
            let raw = self.raw.get(index).ok_or_else(|| ProviderError::Malformed {
                tr: TRADE_TR_ID.to_string(),
                field: name.to_string(),
                reason: "the column is absent".to_string(),
            })?;
            fixed(TRADE_TR_ID, name, raw.trim(), SignPolicy::NonNegative)
        };
        Ok((
            RawLevel {
                price: column(T_BID1, "BIDP1")?,
                size: column(T_BID1_SIZE, "BIDP_RSQN1")?,
            },
            RawLevel {
                price: column(T_ASK1, "ASKP1")?,
                size: column(T_ASK1_SIZE, "ASKP_RSQN1")?,
            },
        ))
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

/// One decoded `H0NXCNT0` record — an NXT trade.
///
/// The wire layout is positionally identical to [`KisTradeFrame`], but this is
/// a **separate type on purpose**: index 21 is `CNTG_CLS_CODE`, not
/// `CCLD_DVSN`, and the official repository publishes no value table for it.
/// Decoding it into [`TradeSide`] would assert a meaning nobody has published,
/// and folding NXT prints into a `KisTradeFrame` would erase the execution
/// venue (GPT-PROPOSAL-0002 §3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NxtTradeFrame {
    instrument_id: InstrumentId,
    market: MarketId,
    time_of_day: TimeOfDay,
    price: Fixed,
    trade_volume: Fixed,
    accumulated_volume: Fixed,
    trade_class_code: String,
    pit: StreamPit,
    raw: Vec<String>,
}

impl NxtTradeFrame {
    /// Permanent instrument identity.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Always [`MarketId::Kr`]; the venue is NXT, not KRX.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Execution venue, preserved so an identical field shape does not erase it.
    pub const fn venue(&self) -> &'static str {
        VENUE_NXT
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

    /// `CNTG_CLS_CODE` **verbatim**. Deliberately not parsed: no official
    /// value table exists, so any mapping would be invented.
    pub fn trade_class_code(&self) -> &str {
        &self.trade_class_code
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

/// One decoded current-schema `HDFSCNT0` record — an overseas trade.
///
/// Prices are quoted at the `ZDIV` decimal-place count the frame itself
/// carries, so every [`Fixed`] here is at [`OverseasTradeFrame::price_scale`],
/// not at the KRX whole-won scale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverseasTradeFrame {
    instrument_id: InstrumentId,
    market: MarketId,
    price_scale: u8,
    business_date: String,
    local_date: String,
    time_of_day: TimeOfDay,
    price: Fixed,
    trade_volume: Fixed,
    accumulated_volume: Fixed,
    pit: StreamPit,
    raw: Vec<String>,
}

impl OverseasTradeFrame {
    /// `SYMB` — the venue symbol as published.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Always [`MarketId::Us`] for this feed.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Execution venue tag.
    pub const fn venue(&self) -> &'static str {
        VENUE_OVERSEAS
    }

    /// `ZDIV` — decimal places every price on this frame is quoted with.
    pub const fn price_scale(&self) -> u8 {
        self.price_scale
    }

    /// `TYMD` — local business date, `YYYYMMDD`, verbatim.
    pub fn business_date(&self) -> &str {
        &self.business_date
    }

    /// `XYMD` — local date, `YYYYMMDD`, verbatim.
    pub fn local_date(&self) -> &str {
        &self.local_date
    }

    /// `XHMS` — local time of the print.
    pub const fn time_of_day(&self) -> TimeOfDay {
        self.time_of_day
    }

    /// `LAST` — trade price at [`OverseasTradeFrame::price_scale`].
    pub const fn price(&self) -> Fixed {
        self.price
    }

    /// `EVOL` — size of this trade.
    pub const fn trade_volume(&self) -> Fixed {
        self.trade_volume
    }

    /// `TVOL` — session cumulative volume.
    pub const fn accumulated_volume(&self) -> Fixed {
        self.accumulated_volume
    }

    /// The best bid and ask the print carries, `(bid, ask)`: `PBID`/`VBID` and `PASK`/`VASK`,
    /// prices at [`OverseasTradeFrame::price_scale`], sizes counts, as published (a `0` size is
    /// padding — [`crate::quote`] decides). Read from [`raw`](Self::raw) when asked, so a
    /// malformed book column refuses this top of book and never the print.
    pub fn top_of_book(&self) -> Result<(RawLevel, RawLevel), ProviderError> {
        let tr = OVERSEAS_TRADE_TR_ID;
        let column = |index: usize, name: &str, scale: u8| {
            let raw = self.raw.get(index).ok_or_else(|| ProviderError::Malformed {
                tr: tr.to_string(),
                field: name.to_string(),
                reason: "the column is absent".to_string(),
            })?;
            decimal(tr, name, raw, scale)
        };
        Ok((
            RawLevel {
                price: column(O_BID, "PBID", self.price_scale)?,
                size: column(O_BID_SIZE, "VBID", 0)?,
            },
            RawLevel {
                price: column(O_ASK, "PASK", self.price_scale)?,
                size: column(O_ASK_SIZE, "VASK", 0)?,
            },
        ))
    }

    /// The three stream clocks. `occurred_at_ns` is `XHMS` composed with the
    /// [`SessionClock`], which the caller must anchor to **this venue's** local
    /// midnight.
    pub const fn pit(&self) -> StreamPit {
        self.pit
    }

    /// All 25 columns verbatim.
    pub fn raw(&self) -> &[String] {
        &self.raw
    }
}

/// One decoded current-schema `HDFSASP0` record — an overseas level-1 book.
///
/// One level each side, as KIS publishes it for US listings. Prices are at
/// the frame's own `zdiv`, sizes are counts; a `0` size is a padded (absent)
/// side, which [`crate::quote`] decides, not this parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverseasQuoteFrame {
    instrument_id: InstrumentId,
    market: MarketId,
    price_scale: u8,
    local_date: String,
    time_of_day: TimeOfDay,
    bid: RawLevel,
    ask: RawLevel,
    total_bid_size: Fixed,
    total_ask_size: Fixed,
    pit: StreamPit,
    raw: Vec<String>,
}

impl OverseasQuoteFrame {
    /// `symb` — the venue symbol as published.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Always [`MarketId::Us`] for this feed.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Venue tag of the channel, as on [`OverseasTradeFrame::venue`].
    pub const fn venue(&self) -> &'static str {
        VENUE_OVERSEAS
    }

    /// `zdiv` — decimal places both prices are quoted with.
    pub const fn price_scale(&self) -> u8 {
        self.price_scale
    }

    /// `xymd` — local date, `YYYYMMDD`, verbatim.
    pub fn local_date(&self) -> &str {
        &self.local_date
    }

    /// `xhms` — local time of the book.
    pub const fn time_of_day(&self) -> TimeOfDay {
        self.time_of_day
    }

    /// `pbid1` / `vbid1`.
    pub const fn bid(&self) -> RawLevel {
        self.bid
    }

    /// `pask1` / `vask1`.
    pub const fn ask(&self) -> RawLevel {
        self.ask
    }

    /// `bvol` — total resting bid size.
    pub const fn total_bid_size(&self) -> Fixed {
        self.total_bid_size
    }

    /// `avol` — total resting ask size.
    pub const fn total_ask_size(&self) -> Fixed {
        self.total_ask_size
    }

    /// The three stream clocks; `occurred_at_ns` is `xhms` on the venue's
    /// [`SessionClock`].
    pub const fn pit(&self) -> StreamPit {
        self.pit
    }

    /// All 16 columns verbatim.
    pub fn raw(&self) -> &[String] {
        &self.raw
    }
}

/// Venue tag of a KRX frame.
pub const VENUE_KRX: &str = "KRX";
/// Venue tag of an NXT frame.
pub const VENUE_NXT: &str = "NXT";
/// Venue tag of the overseas feed.
pub const VENUE_OVERSEAS: &str = "OVERSEAS";

/// A decoded realtime record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KisRecord {
    /// `H0STCNT0` trade (KRX).
    Trade(Box<KisTradeFrame>),
    /// `H0NXCNT0` trade (NXT).
    NxtTrade(Box<NxtTradeFrame>),
    /// `H0STASP0` book snapshot (KRX).
    Quote(Box<KisQuoteFrame>),
    /// `HDFSCNT0` trade (overseas, current 25-column schema).
    OverseasTrade(Box<OverseasTradeFrame>),
    /// `HDFSASP0` level-1 book (overseas, current 16-column schema).
    OverseasQuote(Box<OverseasQuoteFrame>),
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
                reason: "UNSUPPORTED_ENCRYPTED_MARKET_DATA: flag 1 is the account \
                         execution/notice channel, which has its own key material and owner"
                    .to_string(),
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
        NXT_TRADE_TR_ID => NXT_TRADE_FIELD_COUNT,
        QUOTE_TR_ID => QUOTE_FIELD_COUNT,
        OVERSEAS_TRADE_TR_ID => OVERSEAS_TRADE_FIELD_COUNT,
        OVERSEAS_QUOTE_TR_ID => OVERSEAS_QUOTE_FIELD_COUNT,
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

    // The key-prefixed overseas form: every record opens with the realtime
    // key it was subscribed under (실시간종목코드, `DNASAAPL`) and is then the
    // current column list, unshifted. This is the form the live wire carries
    // for `HDFSCNT0` (the Python client's capture of 2026-08-06, which served
    // US 1-minute bars from it through 2026-09-22) and the official legacy
    // dispatcher's form for both overseas TRs. It is decoded by that one
    // named leading column, and only when the key names the record's own
    // symbol — anything else is still refused by schema id.
    if tr == OVERSEAS_TRADE_TR_ID
        && fields.len()
            == count
                .checked_mul(OVERSEAS_TRADE_LEGACY_FIELD_COUNT)
                .ok_or(ProviderError::Overflow("parse_frame::legacy_fields"))?
    {
        let mut records = Vec::with_capacity(count);
        for chunk in fields.chunks_exact(OVERSEAS_TRADE_LEGACY_FIELD_COUNT) {
            let record = split_realtime_key(
                tr,
                OVERSEAS_TRADE_LEGACY_SCHEMA,
                chunk,
                O_SYMBOL,
                &['D', 'R'],
            )?;
            records.push(KisRecord::OverseasTrade(Box::new(parse_overseas_trade(
                record, clock,
            )?)));
        }
        return Ok(records);
    }

    if tr == OVERSEAS_QUOTE_TR_ID
        && fields.len()
            == count
                .checked_mul(OVERSEAS_QUOTE_LEGACY_FIELD_COUNT)
                .ok_or(ProviderError::Overflow("parse_frame::legacy_fields"))?
    {
        let mut records = Vec::with_capacity(count);
        for chunk in fields.chunks_exact(OVERSEAS_QUOTE_LEGACY_FIELD_COUNT) {
            let record =
                split_realtime_key(tr, OVERSEAS_QUOTE_LEGACY_SCHEMA, chunk, OQ_SYMBOL, &['D'])?;
            records.push(KisRecord::OverseasQuote(Box::new(parse_overseas_quote(
                record, clock,
            )?)));
        }
        return Ok(records);
    }

    // The keyed form with appended columns the live wire carries (2026-09-28
    // US session, `OVERSEAS_QUOTE_DEPTH_FIELD_COUNT`): the documented keyed
    // 17, then 54 columns no official source names. Decoded from the leading
    // 17 only, and only when anchors prove those columns did not move: the key
    // names the record's own `symb` (key and symbol positions), each side's
    // total resting size is at least its level-1 size (`bvol`/`avol` against
    // `vbid1`/`vask1`), and level 1 is not crossed (a positive `pbid1` above a
    // positive `pask1`). Anything else is refused by schema id.
    if tr == OVERSEAS_QUOTE_TR_ID
        && fields.len()
            == count
                .checked_mul(OVERSEAS_QUOTE_DEPTH_FIELD_COUNT)
                .ok_or(ProviderError::Overflow("parse_frame::depth_fields"))?
    {
        let mut records = Vec::with_capacity(count);
        for chunk in fields.chunks_exact(OVERSEAS_QUOTE_DEPTH_FIELD_COUNT) {
            let record = split_realtime_key(
                tr,
                OVERSEAS_QUOTE_DEPTH_SCHEMA,
                &chunk[..OVERSEAS_QUOTE_LEGACY_FIELD_COUNT],
                OQ_SYMBOL,
                &['D'],
            )?;
            let quote = parse_overseas_quote(record, clock)?;
            let refuse = |reason: String| ProviderError::UnsupportedSchema {
                tr: tr.to_string(),
                schema: OVERSEAS_QUOTE_DEPTH_SCHEMA.to_string(),
                reason,
            };
            // Sizes are counts at scale 0, and both prices are at the
            // record's one `zdiv`, so their raws compare.
            for (side, total, level) in [
                ("bid", quote.total_bid_size(), quote.bid().size),
                ("ask", quote.total_ask_size(), quote.ask().size),
            ] {
                if total.raw() < level.raw() {
                    return Err(refuse(format!(
                        "{side} total size {} below its level-1 size {}: the leading columns \
                         moved",
                        total.raw(),
                        level.raw()
                    )));
                }
            }
            let (bid, ask) = (quote.bid().price, quote.ask().price);
            if bid.raw() > 0 && ask.raw() > 0 && bid.raw() > ask.raw() {
                return Err(refuse(format!(
                    "level 1 read as crossed (pbid1 {:?} > pask1 {:?}): the leading columns \
                     moved",
                    record[OQ_BID_PRICE], record[OQ_ASK_PRICE]
                )));
            }
            records.push(KisRecord::OverseasQuote(Box::new(quote)));
        }
        return Ok(records);
    }

    // Appended columns (live wire, 2026-09-28 KR session: H0STCNT0 carried 47
    // fields a record, H0STASP0 63, against the official samples' 46 and 59 —
    // the unified H0UNASP0 sample appends mid-price columns the same way).
    // A wider record is decoded by its documented leading columns only when
    // anchors prove those columns did not move: a trade's BSOP_DATE is still an
    // 8-digit 20xx date, and a quote's ten ask (bid) sizes still sum to its
    // TOTAL_ASKP_RSQN (TOTAL_BIDP_RSQN). Anything else is refused as before.
    if matches!(tr, TRADE_TR_ID | QUOTE_TR_ID)
        && fields.len() > expected
        && fields.len().is_multiple_of(count)
    {
        let width = fields.len() / count;
        let mut records = Vec::with_capacity(count);
        for chunk in fields.chunks_exact(width) {
            let head = &chunk[..field_count];
            appended_columns_anchor(tr, head, width)?;
            records.push(match tr {
                TRADE_TR_ID => KisRecord::Trade(Box::new(parse_trade(head, clock)?)),
                _ => KisRecord::Quote(Box::new(parse_quote(head, clock)?)),
            });
        }
        return Ok(records);
    }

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
            NXT_TRADE_TR_ID => KisRecord::NxtTrade(Box::new(parse_nxt_trade(chunk, clock)?)),
            QUOTE_TR_ID => KisRecord::Quote(Box::new(parse_quote(chunk, clock)?)),
            OVERSEAS_TRADE_TR_ID => {
                KisRecord::OverseasTrade(Box::new(parse_overseas_trade(chunk, clock)?))
            }
            OVERSEAS_QUOTE_TR_ID => {
                KisRecord::OverseasQuote(Box::new(parse_overseas_quote(chunk, clock)?))
            }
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

/// Splits a key-prefixed overseas record into its current-schema columns.
///
/// The leading column must be a realtime key: one of `prefixes`, three
/// upper-case venue letters, then exactly the record's own symbol column
/// (`symbol_index`, counted in the current schema). A key that names another
/// instrument, or no key at all, means the columns are not what this reading
/// assumes, and the record is refused by `schema` rather than decoded.
fn split_realtime_key<'a, 'b>(
    tr: &str,
    schema: &str,
    chunk: &'a [&'b str],
    symbol_index: usize,
    prefixes: &[char],
) -> Result<&'a [&'b str], ProviderError> {
    let refused = |reason: String| ProviderError::UnsupportedSchema {
        tr: tr.to_string(),
        schema: schema.to_string(),
        reason,
    };
    let Some((key, record)) = chunk.split_first() else {
        return Err(refused("empty record".to_string()));
    };
    let symbol = record.get(symbol_index).copied().unwrap_or_default().trim();
    let key = key.trim();
    let mut chars = key.chars();
    let prefix_ok = chars.next().is_some_and(|first| prefixes.contains(&first));
    let venue: String = chars.by_ref().take(3).collect();
    let rest: String = chars.collect();
    let venue_ok = venue.len() == 3 && venue.bytes().all(|byte| byte.is_ascii_uppercase());
    if !prefix_ok || !venue_ok || symbol.is_empty() || rest != symbol {
        return Err(refused(format!(
            "leading column {key:?} is not the realtime key of symbol {symbol:?}"
        )));
    }
    Ok(record)
}

/// Proves a wider record's documented leading columns are where the schema
/// says (see `parse_frame`, appended columns).
fn appended_columns_anchor(tr: &str, head: &[&str], width: usize) -> Result<(), ProviderError> {
    let refuse = |reason: String| ProviderError::Malformed {
        tr: tr.to_string(),
        field: "payload".to_string(),
        reason: format!("{width}-column record: {reason}"),
    };
    if tr == TRADE_TR_ID {
        let date = head[index_of(&TRADE_FIELDS, "BSOP_DATE")];
        if date.len() != 8 || !date.starts_with("20") || !date.bytes().all(|b| b.is_ascii_digit()) {
            return Err(refuse(format!(
                "BSOP_DATE anchor {date:?} is not a date — the leading columns moved"
            )));
        }
        return Ok(());
    }
    let size = |i: usize| -> Result<u64, ProviderError> {
        head[i]
            .trim()
            .parse::<u64>()
            .map_err(|_| refuse(format!("size column {i} {:?} is not a count", head[i])))
    };
    for (base, total, side) in [
        (Q_ASK_SIZE_BASE, Q_TOTAL_ASK_SIZE, "ask"),
        (Q_BID_SIZE_BASE, Q_TOTAL_BID_SIZE, "bid"),
    ] {
        let mut sum: u64 = 0;
        for level in 0..10 {
            sum = sum
                .checked_add(size(base + level)?)
                .ok_or(ProviderError::Overflow("appended_columns_anchor"))?;
        }
        let stated = size(total)?;
        if sum != stated {
            return Err(refuse(format!(
                "{side} sizes sum to {sum}, total column says {stated} — the leading columns moved"
            )));
        }
    }
    Ok(())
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

fn parse_nxt_trade(fields: &[&str], clock: SessionClock) -> Result<NxtTradeFrame, ProviderError> {
    let tr = NXT_TRADE_TR_ID;
    let instrument_id = instrument(tr, fields[N_SYMBOL])?;
    let time_of_day = TimeOfDay::parse(tr, "STCK_CNTG_HOUR", fields[N_TIME])?;
    let price = fixed(tr, "STCK_PRPR", fields[N_PRICE], SignPolicy::NonNegative)?;
    let trade_volume = fixed(
        tr,
        "CNTG_VOL",
        fields[N_TRADE_VOLUME],
        SignPolicy::NonNegative,
    )?;
    let accumulated_volume = fixed(
        tr,
        "ACML_VOL",
        fields[N_ACC_VOLUME],
        SignPolicy::NonNegative,
    )?;
    let trade_class_code = fields[N_TRADE_CLASS].to_string();
    if trade_class_code.trim().is_empty() {
        return Err(ProviderError::Malformed {
            tr: tr.to_string(),
            field: "CNTG_CLS_CODE".to_string(),
            reason: "trade class code is blank".to_string(),
        });
    }
    let occurred_at_ns = clock.occurred_at_ns(tr, time_of_day)?;

    Ok(NxtTradeFrame {
        instrument_id,
        market: MarketId::Kr,
        time_of_day,
        price,
        trade_volume,
        accumulated_volume,
        trade_class_code,
        pit: StreamPit::stream(occurred_at_ns, clock.ingested_at_ns()),
        raw: fields.iter().map(|f| (*f).to_string()).collect(),
    })
}

fn parse_overseas_trade(
    fields: &[&str],
    clock: SessionClock,
) -> Result<OverseasTradeFrame, ProviderError> {
    let tr = OVERSEAS_TRADE_TR_ID;
    // KIS's spelling back to the master's (`BRK/B` → `BRK.B`, `symbols.rs`);
    // `raw` keeps what was received.
    let instrument_id = instrument(tr, &from_kis_us(fields[O_SYMBOL]))?;
    let price_scale = overseas_scale(tr, fields[O_SCALE])?;
    let time_of_day = TimeOfDay::parse(tr, "XHMS", fields[O_LOCAL_TIME])?;
    let business_date = date_string(tr, "TYMD", fields[O_BUSINESS_DATE])?;
    let local_date = date_string(tr, "XYMD", fields[O_LOCAL_DATE])?;
    let price = decimal(tr, "LAST", fields[O_LAST], price_scale)?;
    // Quantities are counts, not money: they carry no ZDIV scaling.
    let trade_volume = decimal(tr, "EVOL", fields[O_TRADE_VOLUME], 0)?;
    let accumulated_volume = decimal(tr, "TVOL", fields[O_ACC_VOLUME], 0)?;
    let occurred_at_ns = clock.occurred_at_ns(tr, time_of_day)?;

    Ok(OverseasTradeFrame {
        instrument_id,
        market: MarketId::Us,
        price_scale,
        business_date,
        local_date,
        time_of_day,
        price,
        trade_volume,
        accumulated_volume,
        pit: StreamPit::stream(occurred_at_ns, clock.ingested_at_ns()),
        raw: fields.iter().map(|f| (*f).to_string()).collect(),
    })
}

fn parse_overseas_quote(
    fields: &[&str],
    clock: SessionClock,
) -> Result<OverseasQuoteFrame, ProviderError> {
    let tr = OVERSEAS_QUOTE_TR_ID;
    let instrument_id = instrument(tr, &from_kis_us(fields[OQ_SYMBOL]))?;
    let price_scale = overseas_scale(tr, fields[OQ_SCALE])?;
    let local_date = date_string(tr, "xymd", fields[OQ_LOCAL_DATE])?;
    let time_of_day = TimeOfDay::parse(tr, "xhms", fields[OQ_LOCAL_TIME])?;
    // Sizes are counts, not money: no zdiv scaling.
    let level = |price: usize, price_name: &str, size: usize, size_name: &str| {
        Ok::<RawLevel, ProviderError>(RawLevel {
            price: decimal(tr, price_name, fields[price], price_scale)?,
            size: decimal(tr, size_name, fields[size], 0)?,
        })
    };
    let bid = level(OQ_BID_PRICE, "pbid1", OQ_BID_SIZE, "vbid1")?;
    let ask = level(OQ_ASK_PRICE, "pask1", OQ_ASK_SIZE, "vask1")?;
    let total_bid_size = decimal(tr, "bvol", fields[OQ_TOTAL_BID_SIZE], 0)?;
    let total_ask_size = decimal(tr, "avol", fields[OQ_TOTAL_ASK_SIZE], 0)?;
    let occurred_at_ns = clock.occurred_at_ns(tr, time_of_day)?;

    Ok(OverseasQuoteFrame {
        instrument_id,
        market: MarketId::Us,
        price_scale,
        local_date,
        time_of_day,
        bid,
        ask,
        total_bid_size,
        total_ask_size,
        pit: StreamPit::stream(occurred_at_ns, clock.ingested_at_ns()),
        raw: fields.iter().map(|f| (*f).to_string()).collect(),
    })
}

/// `ZDIV` — decimal places, bounded so a corrupt header cannot ask for a scale
/// outside the `Fixed` contract.
fn overseas_scale(tr: &str, raw: &str) -> Result<u8, ProviderError> {
    let scale: u8 = raw.parse().map_err(|_| ProviderError::Malformed {
        tr: tr.to_string(),
        field: "ZDIV".to_string(),
        reason: format!("{raw:?} is not a decimal-place count"),
    })?;
    if scale > MAX_OVERSEAS_SCALE {
        return Err(ProviderError::Malformed {
            tr: tr.to_string(),
            field: "ZDIV".to_string(),
            reason: format!(
                "{scale} decimal places exceeds the {MAX_OVERSEAS_SCALE} this feed supports"
            ),
        });
    }
    Ok(scale)
}

/// A `YYYYMMDD` field, kept verbatim. Turning it into an instant needs the
/// venue calendar, which is `stock-data`'s, not this module's.
fn date_string(tr: &str, field: &str, raw: &str) -> Result<String, ProviderError> {
    if raw.len() != 8 || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ProviderError::Malformed {
            tr: tr.to_string(),
            field: field.to_string(),
            reason: format!("{raw:?} is not YYYYMMDD"),
        });
    }
    Ok(raw.to_string())
}

/// Parses a non-negative decimal string onto `scale`.
///
/// More fraction digits than `scale` is an error, not a rounding: the frame
/// declared its own precision in `ZDIV`, so a mismatch means the header and the
/// body disagree.
fn decimal(tr: &str, field: &str, raw: &str, scale: u8) -> Result<Fixed, ProviderError> {
    let malformed = |reason: String| ProviderError::Malformed {
        tr: tr.to_string(),
        field: field.to_string(),
        reason,
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(malformed("empty numeric field".to_string()));
    }
    if trimmed.starts_with('-') {
        return Err(malformed(format!(
            "{trimmed:?} is negative; a price or a traded size cannot be"
        )));
    }
    let (integer, fraction) = match trimmed.split_once('.') {
        Some((integer, fraction)) => (integer, fraction),
        None => (trimmed, ""),
    };
    if integer.is_empty() || !integer.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(malformed(format!("{trimmed:?} is not a decimal number")));
    }
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(malformed(format!("{trimmed:?} is not a decimal number")));
    }
    if fraction.len() > usize::from(scale) {
        return Err(malformed(format!(
            "{trimmed:?} carries {} fraction digits, but the frame declares {scale}",
            fraction.len()
        )));
    }
    let padded = format!("{integer}{fraction:0<width$}", width = usize::from(scale));
    let value: i64 = padded
        .parse()
        .map_err(|_| malformed(format!("{trimmed:?} does not fit an i64 at scale {scale}")))?;
    Ok(Fixed::new(value, scale)?)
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
