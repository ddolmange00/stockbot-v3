//! The runner's display valuation and its No-Trade forward labeller
//! (`plan/UI.md` §16 · §18 · §19; `runtime.sqlite` generation 10,
//! `stock-domain/migrations/valuation.sql`).
//!
//! # What this is not
//!
//! Nothing here decides. The planner, management and preflight read the
//! collector's book and prints themselves, through the runner's own
//! [`super::runner::QuoteSource`] and truth views; this module restates what
//! the runner saw for a **reader** (the desk), after the tick, and its rows
//! are never read back by the decision side. A mark here is not a quote an
//! order is sized on; a NAV here is not capital a reservation may spend; the
//! USD/KRW rate is not in this module at all (markets are independent —
//! `STRATEGY.md` §1).
//!
//! # The mark ([`choose_mark`])
//!
//! Per tracked instrument (an open candidate's, a scenario's, an open lot's),
//! from three observations the runner already holds — never a new feed:
//!
//! | source | observation | as-of |
//! |---|---|---|
//! | `BOOK_MID` | the collector's committed `quotes.v1` top of book, `(bid + ask) / 2` floored to the price scale (the same mid `stock_execution::shadow` marks a Shadow result with) | the book's event time |
//! | `TRADE` | the close of the newest committed `OHLCV.S1` print the runner applied | the print's interval end |
//! | `D1_CLOSE` | the close of the newest completed daily bar in the bar store | the session close |
//!
//! An observation is **fresh** when its quality is `HEALTHY`, its as-of is
//! not in the future and its age is within the deployment's one quote
//! tolerance (`quote_max_age_ns`, the value preflight and the planner hold a
//! quote to). The mark is the first fresh observation in the order `BOOK_MID`,
//! `TRADE` (the book first, as the Shadow result's mark); with none fresh, it
//! is the newest observation of the three, marked `stale` — a weekend's mark
//! is Friday's close, said to be Friday's close. With no observation at all
//! there is no mark, and every figure that needs one says so.
//!
//! # The valuation
//!
//! * **Lot** — market value `qty × mark`; unrealized P&L before fees
//!   (`value − cost_basis`) and after the entry fee still attached to the lot
//!   and the fee the account's schedule charges a **hypothetical** full close
//!   at the mark (rounded up to the account's money scale, as the Shadow
//!   venue charges a real fill); the R multiple of that net figure against the
//!   lot's frozen 1R. The arithmetic is `LotLedger::reduce_lot`'s for a full
//!   exit, so the net figure is what the ledger would realize at the mark.
//! * **Scenario** — the mark's distance to the scenario's entry, stop and
//!   target, as a price difference and in basis points of the mark.
//! * **Instrument** — the 52-week range from **completed daily bars only**
//!   (the last [`WEEK52_SESSIONS`] sessions the bar store holds; an intraday
//!   high is never mixed in), and the mark's position in it. A mark above the
//!   range is a position above 10 000 bp, reported as it is.
//! * **Account** — the mark-to-market NAV `cash + reserved + Σ value`, and the
//!   same after the hypothetical close fees, only when every open lot has a
//!   mark; otherwise the figure is absent and the count of lots without one is
//!   given.
//!
//! Every ratio is basis points floored toward negative infinity; every amount
//! is exact at the widest scale its inputs carry, as a decimal string.
//!
//! # The No-Trade forward outcome ([`label_forward`])
//!
//! `STRATEGY.md` §11 wants the label of a refusal generated later and
//! separately, and `lifecycle.sql` gives it one row that is never rewritten.
//! Generator [`OUTCOME_GENERATOR_VERSION`] asks what the **refused plan**
//! would have done: the scenario the candidate carried at the decision
//! (revision 1, ready no later than the decision — a scenario attached after
//! the refusal was not the plan that was refused, so such a record is not
//! labelled), on the completed daily bars of the sessions **after** the
//! decision's own session and knowable strictly after the decision instant:
//!
//! 1. the entry fills on the first of those bars whose range holds the entry
//!    price, at the entry price; a stop touched on that same bar is a loss at
//!    the stop (the order inside the bar is unknowable, and the stop-first
//!    reading is the conservative one);
//! 2. after the fill, a bar touching only the stop is a loss at the stop (at
//!    the open when the bar opened below it), one touching only the target a
//!    win at the target, one touching both is `AMBIGUOUS` and read stop-first;
//! 3. with neither by the [`OUTCOME_HORIZON_SESSIONS`]th session, the outcome
//!    is the close of that session (`HORIZON_CLOSE`), and a plan whose entry
//!    was never reached is `NOT_FILLED` at 0 R.
//!
//! `r_multiple_bp` is `(exit − entry) / (entry − stop)` in basis points of R,
//! **gross of fees** (the `source_ref` says so), floored. A label is written
//! the moment the path decides it or the horizon completes, and not before;
//! its `observed_at_ns` is the availability of the bar that decided it, which
//! the filter keeps strictly after the decision.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use stock_data::bar::Bar;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price};
use stock_domain::quality::Quality;
use stock_domain::scenario::ScenarioEnvelope;
use stock_execution::{FeeSchedule, PreflightQuote};
use stock_position::Side;
use stock_runtime::no_trade::{ForwardOutcome, R_MULTIPLE_BP_PER_R};
use stock_strategy::registry::capability::CapabilityId;

use super::{BarProvenance, TruthView};
use crate::execution::{CapitalView, OpenLot, fee_at_scale};

/// Identity of the mark rule (module doc), carried by every mark row.
pub const MARK_RULE_ID: &str = "runner_mark.v1";
/// Identity of the valuation rules (module doc), carried by every valuation row.
pub const VALUATION_RULE_ID: &str = "runner_valuation.v1";
/// Completed daily sessions the 52-week range spans.
pub const WEEK52_SESSIONS: usize = 252;
/// How often the runtime restates its marks and valuation (engine ns).
pub const PUBLISH_INTERVAL_NS: i64 = 5_000_000_000;
/// How often the runtime restates its heartbeat row: once a second — the
/// runtime ticks every 50 ms and every commit is fsynced, so a row per tick
/// would be twenty synchronous writes a second for a liveness fact.
pub const HEARTBEAT_INTERVAL_NS: i64 = 1_000_000_000;
/// How often unlabelled No-Trade records are examined (engine ns).
pub const LABEL_INTERVAL_NS: i64 = 60_000_000_000;

/// A display pass at least this long is named in the log ([`DisplayPublisher::timed`]).
pub const SLOW_PASS_MS: u128 = 300;
/// The No-Trade forward outcome generator (module doc).
pub const OUTCOME_GENERATOR_VERSION: &str = "no_trade_forward_d1.v1";
/// Daily sessions after the decision's own session a refused plan is followed.
pub const OUTCOME_HORIZON_SESSIONS: usize = 10;
/// How far back an unlabelled record is still examined: the bar store keeps
/// [`WEEK52_SESSIONS`] daily bars, and a record older than this window has had
/// every session its horizon needs.
pub const OUTCOME_WINDOW_NS: i64 = 60 * 24 * 3_600 * 1_000_000_000;
/// Most unlabelled records one pass examines.
pub const OUTCOME_BATCH: usize = 500;

const BP: i128 = 10_000;
const PRINTS: &str = "OHLCV.S1";

// ── marks ────────────────────────────────────────────────────────────────────

/// Which observation a mark is.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum MarkSource {
    /// The top of book's mid.
    #[serde(rename = "BOOK_MID")]
    BookMid,
    /// The newest `OHLCV.S1` print's close.
    #[serde(rename = "TRADE")]
    Trade,
    /// The newest completed daily bar's close.
    #[serde(rename = "D1_CLOSE")]
    D1Close,
}

impl MarkSource {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            MarkSource::BookMid => "BOOK_MID",
            MarkSource::Trade => "TRADE",
            MarkSource::D1Close => "D1_CLOSE",
        }
    }
}

/// One observation a mark may be taken from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    /// Which one.
    pub source: MarkSource,
    /// Its price, positive.
    pub price: Price,
    /// Its own event time.
    pub as_of_ns: i64,
    /// Its quality as its producer stated it.
    pub quality: Quality,
}

impl Observation {
    /// The mid of a book, floored to the book's scale; `None` for a book whose
    /// sides do not add up (overflow) or a non-positive mid.
    pub fn book(quote: PreflightQuote) -> Option<Observation> {
        let (bid, ask) = (quote.bid(), quote.ask());
        if bid.scale() != ask.scale() {
            return None;
        }
        let sum = i128::from(bid.raw()).checked_add(i128::from(ask.raw()))?;
        let mid = i64::try_from(sum.div_euclid(2)).ok()?;
        let price = Price::new(mid, ask.scale()).ok()?;
        (mid > 0).then_some(Observation {
            source: MarkSource::BookMid,
            price,
            // A mark is dated at the book's own event time, never at a REST
            // snapshot's query (`PreflightQuote`, "Two clocks").
            as_of_ns: quote.event_at_ns(),
            quality: quote.quality(),
        })
    }

    /// The close of a completed daily bar.
    pub fn daily(bar: &Bar, provenance: &BarProvenance) -> Option<Observation> {
        (bar.close().raw() > 0).then_some(Observation {
            source: MarkSource::D1Close,
            price: bar.close(),
            as_of_ns: provenance.occurred_at_ns,
            quality: provenance.quality,
        })
    }

    /// Fresh at `now_ns` under the quote tolerance (module doc).
    pub fn fresh(&self, now_ns: i64, max_age_ns: i64) -> bool {
        self.quality == Quality::Healthy
            && self.as_of_ns <= now_ns
            && now_ns.saturating_sub(self.as_of_ns) <= max_age_ns
    }
}

/// One observation as a mark row records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationDoc {
    /// Which one.
    pub source: MarkSource,
    /// Its price, decimal.
    pub price: String,
    /// Its event time.
    pub as_of_ns: i64,
    /// Its producer's quality.
    pub quality: String,
    /// Fresh at the publication.
    pub fresh: bool,
}

/// One `runtime_mark.mark_json` document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkDoc {
    /// [`MARK_RULE_ID`].
    pub rule: String,
    /// The instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// The observation the mark is.
    pub source: MarkSource,
    /// The mark, decimal.
    pub price: String,
    /// The mark's integer value …
    pub price_raw: i64,
    /// … at this scale.
    pub price_scale: u8,
    /// The observation's event time.
    pub as_of_ns: i64,
    /// `published_at_ns − as_of_ns`.
    pub age_ns: i64,
    /// The observation's quality.
    pub quality: String,
    /// Not fresh under the tolerance.
    pub stale: bool,
    /// The tolerance it was judged under.
    pub max_age_ns: i64,
    /// When the runner published it.
    pub published_at_ns: i64,
    /// Every observation the runner held, the chosen one included.
    pub observations: Vec<ObservationDoc>,
}

impl MarkDoc {
    /// The mark as a price.
    ///
    /// # Errors
    ///
    /// A scale outside the numeric contract.
    pub fn price(&self) -> Result<Price, String> {
        Price::new(self.price_raw, self.price_scale).map_err(|e| e.to_string())
    }
}

/// The mark of one instrument from what the runner holds (module doc), or
/// `None` without any observation.
pub fn choose_mark(
    instrument: &str,
    market: MarketId,
    observations: &[Observation],
    now_ns: i64,
    max_age_ns: i64,
) -> Option<MarkDoc> {
    let fresh = |o: &&Observation| o.fresh(now_ns, max_age_ns);
    let preferred = [MarkSource::BookMid, MarkSource::Trade]
        .into_iter()
        .find_map(|source| {
            observations
                .iter()
                .filter(fresh)
                .find(|o| o.source == source)
        });
    let chosen = match preferred {
        Some(chosen) => chosen,
        // Newest first; on a tie the order of the table (book, print, daily).
        None => observations
            .iter()
            .max_by(|a, b| a.as_of_ns.cmp(&b.as_of_ns).then(b.source.cmp(&a.source)))?,
    };
    Some(MarkDoc {
        rule: MARK_RULE_ID.to_owned(),
        instrument_id: instrument.to_owned(),
        market: market.code().to_owned(),
        source: chosen.source,
        price: fixed_text(chosen.price),
        price_raw: chosen.price.raw(),
        price_scale: chosen.price.scale(),
        as_of_ns: chosen.as_of_ns,
        age_ns: now_ns.saturating_sub(chosen.as_of_ns),
        quality: chosen.quality.code().to_owned(),
        stale: !chosen.fresh(now_ns, max_age_ns),
        max_age_ns,
        published_at_ns: now_ns,
        observations: observations
            .iter()
            .map(|o| ObservationDoc {
                source: o.source,
                price: fixed_text(o.price),
                as_of_ns: o.as_of_ns,
                quality: o.quality.code().to_owned(),
                fresh: o.fresh(now_ns, max_age_ns),
            })
            .collect(),
    })
}

/// The newest `OHLCV.S1` print of every instrument the runner applied — live
/// ticks and the journal replay alike (`Runner::observe_view`).
#[derive(Debug, Default)]
pub struct MarkBook {
    prints: BTreeMap<String, (Observation, u32)>,
}

impl MarkBook {
    /// Takes the view's print, when it carries one newer than the held one.
    pub fn observe(&mut self, view: &TruthView) {
        let Some(fact) = view.facts.get(&CapabilityId(PRINTS.to_owned())) else {
            return;
        };
        let Some(close) = fact.values.get("close").copied() else {
            return;
        };
        if close.raw() <= 0 {
            return;
        }
        let key = (fact.occurred_at_ns, fact.revision);
        if let Some((held, revision)) = self.prints.get(view.instrument.as_str())
            && (held.as_of_ns, *revision) >= key
        {
            return;
        }
        self.prints.insert(
            view.instrument.clone(),
            (
                Observation {
                    source: MarkSource::Trade,
                    price: close,
                    as_of_ns: fact.occurred_at_ns,
                    quality: fact.quality,
                },
                fact.revision,
            ),
        );
    }

    /// The newest print of `instrument`.
    pub fn print(&self, instrument: &str) -> Option<Observation> {
        self.prints.get(instrument).map(|(o, _)| *o)
    }
}

// ── arithmetic ───────────────────────────────────────────────────────────────

fn widen(value: Fixed, scale: u8) -> Result<i128, String> {
    let factor = 10_i128
        .checked_pow(u32::from(scale.saturating_sub(value.scale())))
        .ok_or("scale overflow")?;
    i128::from(value.raw())
        .checked_mul(factor)
        .ok_or_else(|| "amount overflow".to_owned())
}

/// `raw` at `scale` as a decimal string, no rounding.
pub fn decimal(raw: i128, scale: u8) -> String {
    let digits = raw.unsigned_abs().to_string();
    let scale = usize::from(scale);
    let sign = if raw < 0 { "-" } else { "" };
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
    } else {
        digits
    };
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{sign}{whole}.{fraction}")
}

fn fixed_text(value: Fixed) -> String {
    decimal(i128::from(value.raw()), value.scale())
}

fn ratio_bp(numerator: i128, denominator: i128) -> Option<i64> {
    if denominator <= 0 {
        return None;
    }
    i64::try_from(numerator.checked_mul(BP)?.div_euclid(denominator)).ok()
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

fn mark_json(mark: Option<&MarkDoc>) -> Value {
    mark.map_or(Value::Null, |m| {
        json!({
            "price": m.price, "source": m.source, "as_of_ns": m.as_of_ns,
            "stale": m.stale, "quality": m.quality,
        })
    })
}

// ── the valuation rows ───────────────────────────────────────────────────────

/// One `runtime_valuation` row.
#[derive(Clone, Debug, PartialEq)]
pub struct ValuationRow {
    /// `LOT`, `SCENARIO`, `INSTRUMENT` or `ACCOUNT`.
    pub scope: &'static str,
    /// The position, candidate, instrument or account id.
    pub subject_id: String,
    /// The subject's market.
    pub market: MarketId,
    /// The document, its four key fields included.
    pub doc: Value,
}

impl ValuationRow {
    fn new(
        scope: &'static str,
        subject_id: &str,
        market: MarketId,
        published_at_ns: i64,
        mut body: Map<String, Value>,
    ) -> ValuationRow {
        body.insert("rule".into(), json!(VALUATION_RULE_ID));
        body.insert("scope".into(), json!(scope));
        body.insert("subject_id".into(), json!(subject_id));
        body.insert("market".into(), json!(market.code()));
        body.insert("published_at_ns".into(), json!(published_at_ns));
        ValuationRow {
            scope,
            subject_id: subject_id.to_owned(),
            market,
            doc: Value::Object(body),
        }
    }
}

/// One publication: every mark and every valuation row, at one instant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ValuationSnapshot {
    /// The instant.
    pub published_at_ns: i64,
    /// One per tracked instrument that has any observation.
    pub marks: Vec<MarkDoc>,
    /// The valuation rows.
    pub rows: Vec<ValuationRow>,
    /// Tracked instruments no market could be found for (not valued).
    pub unplaced: Vec<String>,
    /// Observations that could not be read (`instrument: why`); the rest of the
    /// snapshot stands.
    pub refusals: Vec<String>,
}

/// A lot's figures at one mark, at `scale`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LotFigures {
    /// Decimal places of every figure.
    pub scale: u8,
    /// `qty × mark`.
    pub market_value: i128,
    /// `market_value − cost_basis`.
    pub unrealized_gross: i128,
    /// The hypothetical close's fee, rounded up to the money scale.
    pub close_fee: i128,
    /// `unrealized_gross − entry_fee_basis − close_fee`.
    pub unrealized_net: i128,
}

/// A lot's figures (module doc), or why there are none.
///
/// # Errors
///
/// A code: `FEE_REFUSED` (the schedule refused the quantity or price),
/// `ARITHMETIC` (overflow or scale).
pub fn lot_figures(
    lot: &OpenLot,
    mark: Price,
    fees: &FeeSchedule,
    money_scale: u8,
) -> Result<LotFigures, &'static str> {
    let fee = fees
        .fill_fee(Side::Sell, mark, lot.qty)
        .map_err(|_| "FEE_REFUSED")?;
    let fee = fee_at_scale(fee, money_scale).map_err(|_| "ARITHMETIC")?;
    let scale = [
        money_scale,
        mark.scale(),
        lot.cost_basis.scale(),
        lot.entry_fee_basis.scale(),
        fee.scale(),
    ]
    .into_iter()
    .max()
    .unwrap_or(money_scale);
    let qty = i128::from(lot.qty.raw());
    if lot.qty.scale() != 0 {
        return Err("ARITHMETIC");
    }
    let value = widen(mark, scale)
        .ok()
        .and_then(|m| m.checked_mul(qty))
        .ok_or("ARITHMETIC")?;
    let cost = widen(lot.cost_basis, scale).map_err(|_| "ARITHMETIC")?;
    let entry_fee = widen(lot.entry_fee_basis, scale).map_err(|_| "ARITHMETIC")?;
    let close_fee = widen(fee, scale).map_err(|_| "ARITHMETIC")?;
    let gross = value.checked_sub(cost).ok_or("ARITHMETIC")?;
    let net = gross
        .checked_sub(entry_fee)
        .and_then(|n| n.checked_sub(close_fee))
        .ok_or("ARITHMETIC")?;
    Ok(LotFigures {
        scale,
        market_value: value,
        unrealized_gross: gross,
        close_fee,
        unrealized_net: net,
    })
}

/// The `LOT` row of one open lot.
#[allow(clippy::too_many_arguments)]
pub fn lot_row(
    lot: &OpenLot,
    account_id: &str,
    market: MarketId,
    money_scale: u8,
    fees: &FeeSchedule,
    initial_risk_1r: Option<Money>,
    mark: Option<&MarkDoc>,
    published_at_ns: i64,
) -> (ValuationRow, Option<LotFigures>) {
    let mut body = Map::new();
    body.insert("account_id".into(), json!(account_id));
    body.insert("lot_id".into(), json!(lot.lot_id.as_str()));
    body.insert("instrument_id".into(), json!(lot.instrument_id.as_str()));
    body.insert("qty".into(), json!(fixed_text(lot.qty)));
    body.insert("avg_cost".into(), json!(fixed_text(lot.avg_cost)));
    body.insert("cost_basis".into(), json!(fixed_text(lot.cost_basis)));
    body.insert(
        "entry_fee_basis".into(),
        json!(fixed_text(lot.entry_fee_basis)),
    );
    body.insert("mark".into(), mark_json(mark));
    body.insert(
        "initial_risk_1r".into(),
        initial_risk_1r.map_or(Value::Null, |r| json!(fixed_text(r))),
    );
    body.insert(
        "close_fee_basis".into(),
        json!("HYPOTHETICAL_FULL_CLOSE_AT_MARK"),
    );
    let figures = match mark.map(MarkDoc::price) {
        None => Err("NO_MARK"),
        Some(Err(_)) => Err("ARITHMETIC"),
        Some(Ok(price)) => lot_figures(lot, price, fees, money_scale),
    };
    match figures {
        Ok(f) => {
            body.insert(
                "market_value".into(),
                json!(decimal(f.market_value, f.scale)),
            );
            body.insert(
                "unrealized_gross".into(),
                json!(decimal(f.unrealized_gross, f.scale)),
            );
            body.insert("close_fee".into(), json!(decimal(f.close_fee, f.scale)));
            body.insert(
                "unrealized_net".into(),
                json!(decimal(f.unrealized_net, f.scale)),
            );
            let cost = widen(lot.cost_basis, f.scale).ok();
            body.insert(
                "unrealized_net_bp_of_cost".into(),
                json!(cost.and_then(|c| ratio_bp(f.unrealized_net, c))),
            );
            let r = initial_risk_1r
                .and_then(|r| widen(r, f.scale).ok())
                .and_then(|r| ratio_bp(f.unrealized_net, r));
            body.insert("r_multiple_bp".into(), json!(r));
            body.insert(
                "r_missing".into(),
                match (initial_risk_1r, r) {
                    (_, Some(_)) => Value::Null,
                    (None, None) => json!("NO_1R"),
                    (Some(_), None) => json!("NON_POSITIVE_1R"),
                },
            );
            body.insert("missing".into(), Value::Null);
        }
        Err(code) => {
            for key in [
                "market_value",
                "unrealized_gross",
                "close_fee",
                "unrealized_net",
                "unrealized_net_bp_of_cost",
                "r_multiple_bp",
                "r_missing",
            ] {
                body.insert(key.into(), Value::Null);
            }
            body.insert("missing".into(), json!(code));
        }
    }
    let figures = figures.ok();
    (
        ValuationRow::new("LOT", &lot.position_id, market, published_at_ns, body),
        figures,
    )
}

fn level(price: Price, mark: Option<Price>) -> Value {
    let distance = mark.and_then(|m| {
        let scale = price.scale().max(m.scale());
        let (level, mark) = (widen(price, scale).ok()?, widen(m, scale).ok()?);
        let diff = level.checked_sub(mark)?;
        Some((decimal(diff, scale), ratio_bp(diff, mark)))
    });
    json!({
        "price": fixed_text(price),
        "distance": distance.as_ref().map(|(d, _)| d.clone()),
        "distance_bp": distance.and_then(|(_, bp)| bp),
    })
}

/// The `SCENARIO` row of one open candidate's scenario.
pub fn scenario_row(
    candidate_id: &str,
    instrument_id: &str,
    market: MarketId,
    scenario: &ScenarioEnvelope,
    mark: Option<&MarkDoc>,
    published_at_ns: i64,
) -> ValuationRow {
    let c = scenario.coordinates();
    let price = mark.and_then(|m| m.price().ok());
    let mut body = Map::new();
    body.insert("instrument_id".into(), json!(instrument_id));
    body.insert("scenario_id".into(), json!(scenario.scenario_id()));
    body.insert("scenario_revision".into(), json!(scenario.revision()));
    body.insert("mark".into(), mark_json(mark));
    body.insert("entry".into(), level(c.entry(), price));
    body.insert(
        "stop".into(),
        c.stop().map_or(Value::Null, |s| level(s, price)),
    );
    body.insert(
        "target".into(),
        c.target().map_or(Value::Null, |t| level(t, price)),
    );
    body.insert(
        "distance_basis".into(),
        json!("LEVEL_MINUS_MARK_BP_OF_MARK"),
    );
    body.insert(
        "missing".into(),
        if price.is_some() {
            Value::Null
        } else {
            json!("NO_MARK")
        },
    );
    ValuationRow::new("SCENARIO", candidate_id, market, published_at_ns, body)
}

/// The `INSTRUMENT` row: the 52-week range of `daily` (completed daily bars,
/// oldest first; only the last [`WEEK52_SESSIONS`] are read) and the mark's
/// place in it.
pub fn instrument_row(
    instrument_id: &str,
    market: MarketId,
    daily: &[Bar],
    mark: Option<&MarkDoc>,
    published_at_ns: i64,
) -> ValuationRow {
    let window = &daily[daily.len().saturating_sub(WEEK52_SESSIONS)..];
    let mut body = Map::new();
    body.insert("instrument_id".into(), json!(instrument_id));
    body.insert("mark".into(), mark_json(mark));
    let high = window
        .iter()
        .enumerate()
        .max_by(|(ia, a), (ib, b)| {
            let scale = a.high().scale().max(b.high().scale());
            widen(a.high(), scale)
                .unwrap_or(i128::MIN)
                .cmp(&widen(b.high(), scale).unwrap_or(i128::MIN))
                .then(ia.cmp(ib))
        })
        .map(|(_, bar)| bar);
    let low = window
        .iter()
        .enumerate()
        .min_by(|(ia, a), (ib, b)| {
            let scale = a.low().scale().max(b.low().scale());
            widen(a.low(), scale)
                .unwrap_or(i128::MAX)
                .cmp(&widen(b.low(), scale).unwrap_or(i128::MAX))
                .then(ib.cmp(ia))
        })
        .map(|(_, bar)| bar);
    let week52 = match (high, low, window.first(), window.last()) {
        (Some(high), Some(low), Some(first), Some(last)) => {
            let price = mark.and_then(|m| m.price().ok());
            let position = price.and_then(|p| {
                let scale = p.scale().max(high.high().scale()).max(low.low().scale());
                let (p, h, l) = (
                    widen(p, scale).ok()?,
                    widen(high.high(), scale).ok()?,
                    widen(low.low(), scale).ok()?,
                );
                ratio_bp(p.checked_sub(l)?, h.checked_sub(l)?)
            });
            json!({
                "basis": "COMPLETED_D1",
                "sessions": window.len(),
                "complete": window.len() >= WEEK52_SESSIONS,
                "from_date": local_date(market, first.ts_ns()).to_string(),
                "to_date": local_date(market, last.ts_ns()).to_string(),
                "high": fixed_text(high.high()),
                "high_date": local_date(market, high.ts_ns()).to_string(),
                "low": fixed_text(low.low()),
                "low_date": local_date(market, low.ts_ns()).to_string(),
                "last_close": fixed_text(last.close()),
                "position_bp": position,
                "position_missing": if position.is_some() { Value::Null }
                    else if price.is_none() { json!("NO_MARK") } else { json!("FLAT_RANGE") },
            })
        }
        _ => Value::Null,
    };
    body.insert(
        "missing".into(),
        if week52.is_null() {
            json!("NO_COMPLETED_D1")
        } else {
            Value::Null
        },
    );
    body.insert("week52".into(), week52);
    ValuationRow::new("INSTRUMENT", instrument_id, market, published_at_ns, body)
}

/// The `ACCOUNT` row: the mark-to-market NAV over `lots` (each lot's figures
/// and whether its mark is stale).
pub fn account_row(
    view: &CapitalView,
    lots: &[(Option<LotFigures>, bool)],
    published_at_ns: i64,
) -> ValuationRow {
    let scale = lots
        .iter()
        .filter_map(|(f, _)| f.map(|f| f.scale))
        .chain([
            view.scale,
            view.cash_available.scale(),
            view.hard_reserved.scale(),
            view.deployed.scale(),
            view.open_fee_basis.scale(),
            view.realized_pnl.scale(),
        ])
        .max()
        .unwrap_or(view.scale);
    let amount = |m: Money| widen(m, scale).ok();
    let mut body = Map::new();
    let parts = (
        amount(view.cash_available),
        amount(view.hard_reserved),
        amount(view.deployed),
        amount(view.open_fee_basis),
        amount(view.realized_pnl),
    );
    let text = |v: Option<i128>| v.map_or(Value::Null, |v| json!(decimal(v, scale)));
    body.insert("cash".into(), text(parts.0));
    body.insert("reserved".into(), text(parts.1));
    body.insert("deployed".into(), text(parts.2));
    body.insert("open_fee_basis".into(), text(parts.3));
    body.insert("realized_pnl".into(), text(parts.4));
    let book = (|| {
        parts
            .0?
            .checked_add(parts.1?)?
            .checked_add(parts.2?)?
            .checked_add(parts.3?)
    })();
    body.insert("book_at_cost".into(), text(book));
    let marked: Vec<LotFigures> = lots.iter().filter_map(|(f, _)| *f).collect();
    let unmarked = lots.len() - marked.len();
    body.insert("lots".into(), json!(lots.len()));
    body.insert("lots_marked".into(), json!(marked.len()));
    body.insert(
        "lots_stale_mark".into(),
        json!(
            lots.iter()
                .filter(|(f, stale)| f.is_some() && *stale)
                .count()
        ),
    );
    let sum = |pick: fn(&LotFigures) -> i128| -> Option<i128> {
        marked.iter().try_fold(0_i128, |acc, f| {
            let v = if f.scale == scale {
                pick(f)
            } else {
                pick(f).checked_mul(10_i128.checked_pow(u32::from(scale - f.scale))?)?
            };
            acc.checked_add(v)
        })
    };
    let complete = unmarked == 0;
    let value = sum(|f| f.market_value).filter(|_| complete);
    let gross = sum(|f| f.unrealized_gross).filter(|_| complete);
    let net = sum(|f| f.unrealized_net).filter(|_| complete);
    let fees = sum(|f| f.close_fee).filter(|_| complete);
    body.insert("market_value".into(), text(value));
    body.insert("unrealized_gross".into(), text(gross));
    body.insert("unrealized_net".into(), text(net));
    body.insert("close_fees".into(), text(fees));
    let nav = (|| parts.0?.checked_add(parts.1?)?.checked_add(value?))();
    body.insert("nav_mark".into(), text(nav));
    body.insert(
        "nav_after_close_fees".into(),
        text(nav.and_then(|n| n.checked_sub(fees?))),
    );
    body.insert(
        "unrealized_net_bp_of_book".into(),
        json!(net.and_then(|n| ratio_bp(n, book?))),
    );
    body.insert("scale".into(), json!(scale));
    body.insert(
        "missing".into(),
        if complete {
            Value::Null
        } else {
            json!("LOT_WITHOUT_MARK")
        },
    );
    body.insert("lots_without_mark".into(), json!(unmarked));
    ValuationRow::new(
        "ACCOUNT",
        &view.account_id,
        view.market,
        published_at_ns,
        body,
    )
}

// ── No-Trade forward outcome ─────────────────────────────────────────────────

/// The plan a refusal refused: the scenario's entry, stop and target.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ForwardPlan {
    /// Entry price.
    pub entry: Price,
    /// Stop price, below the entry.
    pub stop: Price,
    /// Target price, above the entry, when the scenario has one.
    pub target: Option<Price>,
}

/// One completed daily bar with the instant it became knowable.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ForwardBar {
    /// The bar (`ts_ns` = the session's label).
    pub bar: Bar,
    /// When it became knowable.
    pub available_at_ns: i64,
}

/// What [`label_forward`] concluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardLabel {
    /// Not decided yet: the horizon has not completed.
    Pending {
        /// Sessions after the decision available so far.
        sessions: usize,
    },
    /// The plan cannot be followed (a code).
    Unlabelable(&'static str),
    /// Decided.
    Labeled(ForwardOutcome),
}

/// The forward outcome of one refusal (module doc).
///
/// `bars` are the instrument's completed daily bars, in any order; only those
/// of sessions after the decision's own session and knowable strictly after
/// `decided_at_ns` are read.
pub fn label_forward(
    market: MarketId,
    decided_at_ns: i64,
    plan: ForwardPlan,
    bars: &[ForwardBar],
) -> ForwardLabel {
    let decision_date = local_date(market, decided_at_ns);
    let mut path: Vec<&ForwardBar> = bars
        .iter()
        .filter(|b| {
            local_date(market, b.bar.ts_ns()) > decision_date && b.available_at_ns > decided_at_ns
        })
        .collect();
    path.sort_by_key(|b| b.bar.ts_ns());
    path.truncate(OUTCOME_HORIZON_SESSIONS);
    let scale = [plan.entry.scale(), plan.stop.scale()]
        .into_iter()
        .chain(plan.target.map(Fixed::scale))
        .chain(path.iter().map(|b| b.bar.close().scale()))
        .max()
        .unwrap_or(0);
    let px = |p: Price| widen(p, scale).ok();
    let (Some(entry), Some(stop)) = (px(plan.entry), px(plan.stop)) else {
        return ForwardLabel::Unlabelable("ARITHMETIC");
    };
    let target = match plan.target.map(px) {
        Some(None) => return ForwardLabel::Unlabelable("ARITHMETIC"),
        Some(Some(t)) => Some(t),
        None => None,
    };
    let risk = entry - stop;
    if risk <= 0 || target.is_some_and(|t| t <= entry) {
        return ForwardLabel::Unlabelable("DEGENERATE_GEOMETRY");
    }
    let date = |b: &ForwardBar| local_date(market, b.bar.ts_ns()).to_string();
    let decide =
        |outcome: &str, exit: i128, at: &ForwardBar, fill: Option<&ForwardBar>, n: usize| {
            let r = (exit - entry)
                .checked_mul(i128::from(R_MULTIPLE_BP_PER_R))
                .map(|v| v.div_euclid(risk))
                .and_then(|v| i64::try_from(v).ok());
            let Some(r) = r else {
                return ForwardLabel::Unlabelable("ARITHMETIC");
            };
            let source_ref = format!(
                "{OUTCOME_GENERATOR_VERSION} outcome={outcome} fill={} exit={}@{} sessions={n} \
             horizon={OUTCOME_HORIZON_SESSIONS} basis=GROSS_NO_FEES",
                fill.map_or_else(|| "NONE".to_owned(), &date),
                date(at),
                decimal(exit, scale),
            );
            match ForwardOutcome::new(at.available_at_ns, r, source_ref) {
                Ok(outcome) => ForwardLabel::Labeled(outcome),
                Err(_) => ForwardLabel::Unlabelable("OUTCOME_REFUSED"),
            }
        };
    let mut fill: Option<&ForwardBar> = None;
    for (index, bar) in path.iter().enumerate() {
        let Some((open, high, low)) =
            (|| Some((px(bar.bar.open())?, px(bar.bar.high())?, px(bar.bar.low())?)))()
        else {
            return ForwardLabel::Unlabelable("ARITHMETIC");
        };
        let n = index + 1;
        match fill {
            None => {
                if low <= entry && entry <= high {
                    fill = Some(bar);
                    if low <= stop {
                        return decide("LOSS_ON_FILL_SESSION", stop, bar, fill, n);
                    }
                }
            }
            Some(_) => {
                let stop_hit = low <= stop;
                let target_hit = target.is_some_and(|t| high >= t);
                let at_stop = stop.min(open);
                match (stop_hit, target_hit) {
                    (true, true) => return decide("AMBIGUOUS_STOP_FIRST", at_stop, bar, fill, n),
                    (true, false) => return decide("LOSS", at_stop, bar, fill, n),
                    (false, true) => {
                        return decide("WIN", target.unwrap_or(entry), bar, fill, n);
                    }
                    (false, false) => {}
                }
            }
        }
    }
    if path.len() < OUTCOME_HORIZON_SESSIONS {
        return ForwardLabel::Pending {
            sessions: path.len(),
        };
    }
    let Some(last) = path.last() else {
        return ForwardLabel::Pending { sessions: 0 };
    };
    match fill {
        None => decide("NOT_FILLED", entry, last, None, path.len()),
        Some(_) => match px(last.bar.close()) {
            Some(close) => decide("HORIZON_CLOSE", close, last, fill, path.len()),
            None => ForwardLabel::Unlabelable("ARITHMETIC"),
        },
    }
}

/// One forward outcome to attach (`no_trade_outcome`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoTradeLabel {
    /// The refused candidate.
    pub candidate_id: String,
    /// The refusal's decision instant.
    pub decided_at_ns: i64,
    /// [`OUTCOME_GENERATOR_VERSION`].
    pub generator_version: String,
    /// When the label was generated.
    pub labeled_at_ns: i64,
    /// The label.
    pub outcome: ForwardOutcome,
}

/// What one labelling pass found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabelPass {
    /// Labels decided in this pass.
    pub labels: Vec<NoTradeLabel>,
    /// Records whose horizon has not completed.
    pub pending: usize,
    /// Records the generator cannot follow, by code.
    pub unlabelable: BTreeMap<&'static str, usize>,
}

/// The plan a stored candidate carried at `decided_at_ns`, or why there is
/// none to follow: no scenario, a scenario attached after the decision or a
/// later revision (the refused plan is not the one on record), no stop (no 1R).
pub fn refused_plan(
    scenario: Option<&ScenarioEnvelope>,
    ready_at_ns: Option<i64>,
    decided_at_ns: i64,
) -> Result<ForwardPlan, &'static str> {
    let scenario = scenario.ok_or("NO_SCENARIO_AT_DECISION")?;
    if scenario.revision() != stock_strategy::lifecycle::FIRST_SCENARIO_REVISION {
        return Err("SCENARIO_REVISED");
    }
    match ready_at_ns {
        Some(ready) if ready <= decided_at_ns => {}
        _ => return Err("NO_SCENARIO_AT_DECISION"),
    }
    let c = scenario.coordinates();
    Ok(ForwardPlan {
        entry: c.entry(),
        stop: c.stop().ok_or("NO_STOP")?,
        target: c.target(),
    })
}

/// One pump between [`DisplayPublisher::step_with_pump`]'s passes: the instant the next pass
/// runs at moves to the pump's when it is later; a failed pump is a line, never the step's end.
fn pump_between(
    between: &mut Option<(&mut dyn crate::service::Clock, &mut super::runner::Pump<'_>)>,
    host: &mut crate::service::HostService,
    now: &mut crate::service::Time,
    log: &mut Vec<String>,
) {
    let Some((clock, pump)) = between.as_mut() else {
        return;
    };
    match pump(host, &mut **clock) {
        Ok(Some(at)) if at.monotonic_ns > now.monotonic_ns => *now = at,
        Ok(_) => {}
        Err(error) => log
            .push(json!({"event": "DISPLAY_PUMP_FAILED", "detail": error.to_string()}).to_string()),
    }
}

// ── the publisher ────────────────────────────────────────────────────────────

/// When the runtime restates its display facts — the heartbeat row, the
/// valuation snapshot, the forward outcomes — driven from the service loop
/// after the runner's tick, each only when due. A failed write is logged once
/// per episode and never stops the loop; a durable failure has already fenced
/// the writer through the host, and a fenced host is skipped.
#[derive(Debug)]
pub struct DisplayPublisher {
    pid: u32,
    sequence: u64,
    heartbeat_at: Option<i64>,
    phase: Option<stock_runtime::lifecycle::ServiceState>,
    valued_at: Option<i64>,
    labeled_at: Option<i64>,
    /// The counterfactual arms (`counterfactual.rs`) are written; off, the
    /// pass is never run.
    arms: bool,
    armed_at: Option<i64>,
    /// The candidate tags (`candidate_tags.rs`) are written; off, the pass is
    /// never run.
    tags: bool,
    tagged_at: Option<i64>,
    /// The runner's display facts (`runner_facts.rs`) are published; off, the
    /// pass is never run.
    facts: bool,
    facts_at: Option<i64>,
    /// Each market's section as last published (its session, computation
    /// instant and status): a section is written again only when it changes.
    sections_shown: BTreeMap<String, (i64, i64, stock_strategy::runner_facts::SectionStatus)>,
    /// The zone facts last published, by identity: the set is written again
    /// only when it changes.
    zones_shown: Option<Vec<(String, i64, u32, i64)>>,
    /// The confluence set last published (generation 23, SB-55), by each fact's identity.
    confluences_shown: Option<Vec<super::runner_facts::ConfluenceIdentity>>,
    /// The session floors last published, by identity
    /// ([`floor_identity`](super::runner_facts::floor_identity)): the set is
    /// written again only when it changes.
    floors_shown: Option<Vec<super::runner_facts::FloorIdentity>>,
    /// FLOW-1018 §1-3 (T1.3b): the lists as last published — what the moves and each row's
    /// `since_ns` are counted from; `None` until the first pass reads the published rows back.
    lists_shown: Option<BTreeMap<String, super::candidate_lists::Shown>>,
    /// The rows last published, their publication instant left out: the lists are written
    /// again only when a row or a move changes.
    lists_rows: Option<Vec<stock_strategy::runner_facts::RunnerCandidateListDoc>>,
    listed_at: Option<i64>,
    faults: BTreeMap<&'static str, String>,
    /// When the pass under way began ([`DisplayPublisher::timed`]).
    pass_started: Option<std::time::Instant>,
}

impl DisplayPublisher {
    /// A publisher for the process `pid`; its heartbeat sequence starts at 1.
    pub fn new(pid: u32) -> DisplayPublisher {
        DisplayPublisher {
            pid,
            sequence: 0,
            heartbeat_at: None,
            phase: None,
            valued_at: None,
            labeled_at: None,
            arms: true,
            armed_at: None,
            tags: true,
            tagged_at: None,
            facts: true,
            facts_at: None,
            sections_shown: BTreeMap::new(),
            zones_shown: None,
            confluences_shown: None,
            floors_shown: None,
            lists_shown: None,
            lists_rows: None,
            listed_at: None,
            faults: BTreeMap::new(),
            pass_started: None,
        }
    }

    /// The same publisher with the counterfactual arms on or off. They are on
    /// by default; off, nothing else the publisher writes changes, and no
    /// decision changes either way (`tests/runner.rs`
    /// `the_counterfactual_arms_change_no_decision`).
    #[must_use]
    pub fn with_counterfactual_arms(mut self, on: bool) -> DisplayPublisher {
        self.arms = on;
        self
    }

    /// The same publisher with the candidate tags on or off. They are on by
    /// default; off, nothing else the publisher writes changes, and no
    /// decision changes either way (`tests/runner.rs`
    /// `the_candidate_tags_change_no_decision`).
    #[must_use]
    pub fn with_candidate_tags(mut self, on: bool) -> DisplayPublisher {
        self.tags = on;
        self
    }

    /// The same publisher with the runner's display facts on or off. They are
    /// on by default; off, nothing else the publisher writes changes, and no
    /// decision changes either way (`tests/runner.rs`
    /// `the_runner_facts_change_no_decision`).
    #[must_use]
    pub fn with_runner_facts(mut self, on: bool) -> DisplayPublisher {
        self.facts = on;
        self
    }

    /// The heartbeat sequence last written (0 = none).
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// One step at `now`: the heartbeat once a second and on every phase
    /// change, the valuation every [`PUBLISH_INTERVAL_NS`], the labels every
    /// [`LABEL_INTERVAL_NS`], the counterfactual arms every
    /// [`ARMS_INTERVAL_NS`](super::counterfactual::ARMS_INTERVAL_NS), the
    /// candidate tags every
    /// [`TAGS_INTERVAL_NS`](super::candidate_tags::TAGS_INTERVAL_NS) and the
    /// runner's display facts every
    /// [`RUNNER_FACTS_INTERVAL_NS`](super::runner_facts::RUNNER_FACTS_INTERVAL_NS)
    /// — what changed of them — when on.
    /// Returns the log lines this step produced.
    pub fn step(
        &mut self,
        runner: &mut super::runner::Runner,
        host: &mut crate::service::HostService,
        now: crate::service::Time,
    ) -> Vec<String> {
        self.step_with_pump(runner, host, now, None)
    }

    /// [`DisplayPublisher::step`] with the execution transport pumped between its passes
    /// (RUNNER-LOOP-1020 A2): 2026-10-20 one step held the service loop 90 s right after a boot
    /// and execd timed the runtime out nine times. Each pass after a pump runs at the pump's
    /// instant (the host refuses a monotonic step back); a pass itself is not interrupted.
    pub fn step_with_pump(
        &mut self,
        runner: &mut super::runner::Runner,
        host: &mut crate::service::HostService,
        now: crate::service::Time,
        mut between: Option<(&mut dyn crate::service::Clock, &mut super::runner::Pump<'_>)>,
    ) -> Vec<String> {
        let mut now = now;
        let mut log = Vec::new();
        let snapshot = host.snapshot();
        if snapshot.fenced {
            return log;
        }
        let due = |now: crate::service::Time, at: Option<i64>, every: i64| {
            at.is_none_or(|at| now.monotonic_ns.saturating_sub(at) >= every)
        };
        if due(now, self.heartbeat_at, HEARTBEAT_INTERVAL_NS)
            || self.phase != Some(snapshot.lifecycle_state)
        {
            let next = self.sequence.saturating_add(1);
            let outcome = host.write_runtime_heartbeat(self.pid, next, runner.mode(), now);
            if self.settle("heartbeat", outcome.map(|()| None), &mut log) {
                self.sequence = next;
                self.heartbeat_at = Some(now.monotonic_ns);
                self.phase = Some(snapshot.lifecycle_state);
            }
        }
        if due(now, self.valued_at, PUBLISH_INTERVAL_NS) {
            self.valued_at = Some(now.monotonic_ns);
            self.pass_started = Some(std::time::Instant::now());
            let valued = runner.valuation(host, now);
            let outcome = valued.and_then(|valuation| {
                host.publish_valuation(&valuation)?;
                let mut lines: Vec<String> = valuation
                    .refusals
                    .first()
                    .map(|first| {
                        format!(
                            "runner display valuation: {} book(s) not read, first: {first}",
                            valuation.refusals.len()
                        )
                    })
                    .into_iter()
                    .collect();
                // The NAV history (`nav_history.rs`): a point per account at
                // each session close, valued by this pass.
                for point in runner.nav_points(host, now, &valuation)? {
                    if host.record_nav_point(&point)? {
                        lines.push(
                            json!({
                                "event": "NAV_POINT_RECORDED",
                                "rule": super::nav_history::NAV_POINT_RULE_ID,
                                "account": point.account_id,
                                "session": point.session_date.to_string(),
                                "book_at_cost_raw": point.book_at_cost_raw,
                                "scale": point.scale,
                                "valued": point.valuation_nav.is_some(),
                            })
                            .to_string(),
                        );
                    }
                }
                Ok((!lines.is_empty()).then(|| {
                    lines.join(
                        "
",
                    )
                }))
            });
            self.settle("valuation", outcome, &mut log);
            self.timed("valuation", &mut log);
            pump_between(&mut between, host, &mut now, &mut log);
        }
        if due(now, self.labeled_at, LABEL_INTERVAL_NS) {
            self.labeled_at = Some(now.monotonic_ns);
            self.pass_started = Some(std::time::Instant::now());
            let outcome = runner.forward_labels(host, now.unix_ns).and_then(|pass| {
                let written = host.record_no_trade_outcomes(&pass.labels)?;
                Ok((written > 0).then(|| {
                    json!({
                        "event": "NO_TRADE_OUTCOMES_LABELLED",
                        "generator": OUTCOME_GENERATOR_VERSION,
                        "written": written,
                        "pending": pass.pending,
                        "unlabelable": pass.unlabelable,
                    })
                    .to_string()
                }))
            });
            self.settle("labels", outcome, &mut log);
            self.timed("labels", &mut log);
            pump_between(&mut between, host, &mut now, &mut log);
        }
        if self.arms && due(now, self.armed_at, super::counterfactual::ARMS_INTERVAL_NS) {
            self.armed_at = Some(now.monotonic_ns);
            self.pass_started = Some(std::time::Instant::now());
            let outcome = runner
                .counterfactual_arms(host, now.unix_ns)
                .and_then(|pass| {
                    let written = host.record_counterfactual_arms(&pass.rows)?;
                    Ok((written > 0).then(|| {
                        json!({
                            "event": "COUNTERFACTUAL_ARMS_LABELLED",
                            "generator": super::counterfactual::ARMS_GENERATOR_VERSION,
                            "written": written,
                            "candidates": pass.candidates,
                            "pending": pass.pending,
                            "unlabelable": pass.unlabelable,
                        })
                        .to_string()
                    }))
                });
            self.settle("arms", outcome, &mut log);
            self.timed("arms", &mut log);
            pump_between(&mut between, host, &mut now, &mut log);
        }
        if self.tags && due(now, self.tagged_at, super::candidate_tags::TAGS_INTERVAL_NS) {
            self.tagged_at = Some(now.monotonic_ns);
            self.pass_started = Some(std::time::Instant::now());
            let outcome = runner
                .candidate_tags(host, now.unix_ns)
                .and_then(|pass| {
                    let written = host.record_candidate_tags(&pass.rows)?;
                    Ok((written > 0 || pass.unplaced > 0).then(|| {
                        json!({
                            "event": "CANDIDATE_TAGS_RECORDED",
                            "rule": stock_strategy::candidate_tags::CANDIDATE_TAGS_RULE,
                            "written": written,
                            "candidates": pass.candidates,
                            "tagged": pass.count(stock_strategy::candidate_tags::TagStatus::Tagged),
                            "session_passed": pass.count(stock_strategy::candidate_tags::TagStatus::SessionPassed),
                            "no_screen": pass.count(stock_strategy::candidate_tags::TagStatus::NoScreen),
                            "unplaced": pass.unplaced,
                        })
                        .to_string()
                    }))
                });
            self.settle("tags", outcome, &mut log);
            self.timed("tags", &mut log);
            pump_between(&mut between, host, &mut now, &mut log);
        }
        if self.facts
            && due(
                now,
                self.facts_at,
                super::runner_facts::RUNNER_FACTS_INTERVAL_NS,
            )
        {
            self.facts_at = Some(now.monotonic_ns);
            self.pass_started = Some(std::time::Instant::now());
            let pass = runner.runner_facts(now.unix_ns);
            let sections: Vec<&super::runner_facts::SectionPublication> = pass
                .sections
                .iter()
                .filter(|section| {
                    self.sections_shown.get(&section.doc.market) != Some(&section.identity())
                })
                .collect();
            let zone_ids: Vec<(String, i64, u32, i64)> = pass
                .zones
                .iter()
                .map(super::runner_facts::zone_identity)
                .collect();
            let zones_changed = self.zones_shown.as_ref() != Some(&zone_ids);
            let confluence_ids: Vec<(String, i64, u32, i64, String)> = pass
                .confluences
                .iter()
                .map(super::runner_facts::confluence_identity)
                .collect();
            let confluences_changed = self.confluences_shown.as_ref() != Some(&confluence_ids);
            let floor_ids: Vec<_> = pass
                .floors
                .iter()
                .map(super::runner_facts::floor_identity)
                .collect();
            let floors_changed = self.floors_shown.as_ref() != Some(&floor_ids);
            if !sections.is_empty() || zones_changed || floors_changed || confluences_changed {
                let outcome = host
                    .publish_runner_facts(
                        &sections,
                        zones_changed.then_some(pass.zones.as_slice()),
                        floors_changed.then_some(pass.floors.as_slice()),
                        confluences_changed.then_some(pass.confluences.as_slice()),
                    )
                    .map(|()| {
                        Some(
                            json!({
                                "event": "RUNNER_FACTS_PUBLISHED",
                                "sections": sections
                                    .iter()
                                    .map(|section| json!({
                                        "market": section.doc.market,
                                        "status": section.doc.status,
                                        "as_of_ns": section.doc.as_of_ns,
                                        "computed_at_ns": section.doc.computed_at_ns,
                                        "members": section.members.len(),
                                    }))
                                    .collect::<Vec<_>>(),
                                "zones": zones_changed.then_some(pass.zones.len()),
                                "floors": floors_changed.then_some(pass.floors.len()),
                                "confluences": confluences_changed
                                    .then_some(pass.confluences.len()),
                                "refusals": pass.refusals.len(),
                                "first_refusal": pass.refusals.first(),
                            })
                            .to_string(),
                        )
                    });
                if self.settle("facts", outcome, &mut log) {
                    for section in &sections {
                        self.sections_shown
                            .insert(section.doc.market.clone(), section.identity());
                    }
                    if zones_changed {
                        self.zones_shown = Some(zone_ids);
                    }
                    if floors_changed {
                        self.floors_shown = Some(floor_ids);
                    }
                    if confluences_changed {
                        self.confluences_shown = Some(confluence_ids);
                    }
                }
            }
            self.timed("facts", &mut log);
            pump_between(&mut between, host, &mut now, &mut log);
        }
        if self.facts
            && due(
                now,
                self.listed_at,
                super::candidate_lists::LISTS_INTERVAL_NS,
            )
        {
            self.listed_at = Some(now.monotonic_ns);
            self.pass_started = Some(std::time::Instant::now());
            self.publish_lists(runner, host, now.unix_ns, &mut log);
            self.timed("lists", &mut log);
            pump_between(&mut between, host, &mut now, &mut log);
        }
        log
    }

    /// A pass of this step that held the service loop at least [`SLOW_PASS_MS`]: one line naming
    /// it (2026-10-20 one step of these passes held the loop 285 s, and the step did not say which).
    fn timed(&mut self, pass: &'static str, log: &mut Vec<String>) {
        if let Some(started) = self.pass_started.take() {
            let ms = started.elapsed().as_millis();
            if ms >= SLOW_PASS_MS {
                log.push(json!({"event": "DISPLAY_PASS_SLOW", "pass": pass, "ms": ms}).to_string());
            }
        }
    }

    /// FLOW-1018 §1-3 (T1.3b): the runner's watch and candidate lists, published when a row or a
    /// move changed — the first pass starts from the rows last published (display continuity).
    fn publish_lists(
        &mut self,
        runner: &mut super::runner::Runner,
        host: &mut crate::service::HostService,
        now_ns: i64,
        log: &mut Vec<String>,
    ) {
        let shown = match &self.lists_shown {
            Some(shown) => shown.clone(),
            None => match host.published_candidate_lists() {
                Ok(docs) => super::candidate_lists::shown_of(&docs),
                Err(error) => {
                    self.settle("lists", Err(error), log);
                    return;
                }
            },
        };
        let pass = runner.candidate_lists(now_ns);
        let (docs, events, kept) = super::candidate_lists::publish_step(&shown, &pass, now_ns);
        let rows: Vec<_> = docs
            .iter()
            .cloned()
            .map(|mut doc| {
                doc.published_at_ns = 0;
                doc
            })
            .collect();
        if events.is_empty() && self.lists_rows.as_ref() == Some(&rows) {
            self.lists_shown = Some(kept);
            return;
        }
        let outcome = host.publish_candidate_lists(&docs, &events).map(|()| {
            Some(
                json!({
                    "event": "RUNNER_CANDIDATE_LISTS_PUBLISHED",
                    "watch": docs.iter().filter(|doc| doc.list == "WATCH").count(),
                    "candidate": docs.iter().filter(|doc| doc.list == "CANDIDATE").count(),
                    "moves": events.len(),
                })
                .to_string(),
            )
        });
        if self.settle("lists", outcome, log) {
            self.lists_shown = Some(kept);
            self.lists_rows = Some(rows);
        } else {
            self.lists_shown = Some(shown);
        }
    }

    /// Records one write's result: a failure is logged when it starts or
    /// changes, a recovery when it ends, and a note as it comes. Returns
    /// whether the write succeeded.
    fn settle(
        &mut self,
        stage: &'static str,
        outcome: crate::service::Result<Option<String>>,
        log: &mut Vec<String>,
    ) -> bool {
        match outcome {
            Ok(note) => {
                if self.faults.remove(stage).is_some() {
                    log.push(format!("runner display {stage}: recovered"));
                }
                log.extend(note);
                true
            }
            Err(error) => {
                let text = error.to_string();
                if self.faults.get(stage) != Some(&text) {
                    log.push(format!("runner display {stage} not written: {text}"));
                    self.faults.insert(stage, text);
                }
                false
            }
        }
    }
}
