//! A live account's declared order caps (`[[live]]` `order_notional_cap`, `daily_new_risk_cap`;
//! `plan/impl/STAGE-BOUNDARIES.md` §9-1, lead 6e 2026-10-14): the one measure of a new-risk
//! order's notional and of a KST trade date's new risk, read on both sides of the hand-off.
//!
//! - The Toss venue's admit is the authority: it refuses a new-risk order whose notional is over
//!   the per-order cap, or that would take the day's new risk over the daily cap
//!   (`VENUE_ORDER_NOTIONAL_CAP`, `VENUE_DAILY_NEW_RISK_CAP`, never retried).
//! - The planner clips a live request to the same caps before it is handed off
//!   (`composition::plan`, `LiveCaps`), so no intent is burned on a refusal the venue would
//!   give. Both sides date a `BUY` by one instant, its send (G3 8th A-2, carry-over 4): the
//!   execution journal's first `Submitted` / `Unknown` event (`execution::sent_at`) — the
//!   venue counts every send that left at that instant (and a restarted venue by the same
//!   event in execd's copy), the runtime every live `BUY` whose event says it left on that day,
//!   `UNKNOWN`, working, filled and cancelled-after-it-left alike, and today every one not ended
//!   that has not left yet (it can only leave today or later). A `BUY` that ended without
//!   leaving — refused, never sent, cancelled before its send — counts on neither side; a
//!   cancelled remainder is not subtracted.
//!
//! # The caps' two forms
//!
//! A cap is either an amount (`order_notional_cap = { raw, scale }`) or a share of the account's
//! broker evaluation (`order_notional_cap_ppm`, 정민님 2026-10-25 "입금액 비율로 자동": 30 % per
//! order, 100 % a day) — [`CapRule`]. A share is recomputed from the broker's fresh total at the
//! moment it is judged ([`cap_raw`]): the venue's admit from its own account answers, the planner
//! from the total the venue last sent (`BrokerBalanceFacts::total_eval`) — one function, one
//! number. No basis, or a basis out of its age, refuses with its own code
//! ([`LIVE_CAP_BASIS_ABSENT`], [`LIVE_CAP_BASIS_STALE`]) — never a cap read as 0 silently, never
//! no cap. A basis of 0 (an account with no deposit) is a cap of 0: every new-risk order is over
//! it, said with that figure. Toss's own per-order maximum (₩30억,
//! `toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW`) bounds a KR per-order share below it.
//!
//! # One Toss account, one base (M3, F25)
//!
//! `KR-LIVE-1` and `US-LIVE-1` trade one Toss account (one credential, one `accountSeq`), so a
//! share is taken of the whole of it ([`krw_base`]): KRW cash, USD cash at Toss's USD/KRW
//! (`midRate`, [`UsdKrw`]) and every holding's value, in won. The per-order share is stated in
//! the order's currency at the same rate ([`account_basis`]); the daily share is one tally the
//! accounts of the credential share ([`SharedNewRisk`], [`daily_room_krw`]), in won. The rate is
//! taken only where a USD figure needs it, and then only fresh ([`usable_fx`]): a missing or old
//! one refuses new risk by its own code ([`LIVE_CAP_FX_ABSENT`], [`LIVE_CAP_FX_STALE`]), never a
//! guess. A declared amount (`CapRule::Fixed`) stays the account's own, in its currency.
//!
//! A new-risk notional is the order's limit — for a `MARKET` order its plan's reservation price,
//! the bound its cash was reserved at — times its quantity, at the account's money scale (a
//! finer product rounded up: the conservative side for a cap). An order whose notional cannot be
//! stated closes the day's new risk (fail-closed for new entries only: a cap never holds a
//! protective exit, which is no `BUY`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_execution::OrderIntent;
use stock_position::Side;

/// The one hundred percent of a share cap, in ppm.
pub const PPM: u32 = 1_000_000;

/// A share cap has no broker evaluation to be taken of: the venue holds no buying-power or no
/// holdings answer yet, or the planner was sent no total.
pub const LIVE_CAP_BASIS_ABSENT: &str = "LIVE_CAP_BASIS_ABSENT";
/// A share cap's broker evaluation is older than the account's `cash_max_age_ms` (or dated
/// after now).
pub const LIVE_CAP_BASIS_STALE: &str = "LIVE_CAP_BASIS_STALE";
/// A cap cannot be stated at the account's money scale (a share's evaluation negative or
/// overflowing, an amount at a finer scale).
pub const LIVE_CAP_BASIS_UNPRICED: &str = "LIVE_CAP_BASIS_UNPRICED";
/// A share cap needs Toss's USD/KRW (a USD term in the evaluation, a cap stated in USD, a USD
/// send in the shared daily tally) and the venue holds no answer of it (M3).
pub const LIVE_CAP_FX_ABSENT: &str = "LIVE_CAP_FX_ABSENT";
/// Toss's USD/KRW the share cap needs is older than the account's `cash_max_age_ms` (or dated
/// after now), or not a positive rate (M3).
pub const LIVE_CAP_FX_STALE: &str = "LIVE_CAP_FX_STALE";

/// The scale the shared KRW evaluation and the shared daily tally are stated at: whole won.
pub const KRW_SCALE: u8 = 0;

/// One cap as `[[live]]` declares it (module doc, "The caps' two forms").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CapRule {
    /// The amount, at the account's money scale.
    Fixed(Money),
    /// A share of the account's broker evaluation, ppm in (0, [`PPM`]].
    Ratio(u32),
}

impl CapRule {
    /// Whether the rule can bound anything: an amount above 0, a share in (0, 100 %].
    pub fn valid(self) -> bool {
        match self {
            CapRule::Fixed(money) => money.raw() > 0,
            CapRule::Ratio(ppm) => ppm > 0 && ppm <= PPM,
        }
    }
}

/// The broker evaluation a share cap is taken of: the account's buying power plus its holdings'
/// market value in the account's currency, at the account's money scale (raw), and the older of
/// the two answers' instants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapBasis {
    /// The evaluation, raw at the money scale.
    pub total_raw: i128,
    /// When the older of its answers was received (wall ns).
    pub as_of_ns: i64,
}

/// Why a cap could not be stated: one of the `LIVE_CAP_BASIS_*` codes and what exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapRefused {
    /// The code.
    pub code: &'static str,
    /// What exactly (figures, never a secret).
    pub detail: String,
}

/// Where and when a cap is judged ([`cap_raw`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapAt {
    /// The account's money scale.
    pub money_scale: u8,
    /// The instant judged at (wall ns).
    pub now_ns: i64,
    /// How old a basis may be (the account's `cash_max_age_ms`, in ns).
    pub max_age_ns: i64,
    /// The account's market.
    pub market: MarketId,
}

/// The cap `rule` sets now, raw at `at.money_scale` (module doc): an amount as declared; a share
/// of `basis` (floored, so never above the share), refused without a basis or with one older than
/// `at.max_age_ns`. A KR per-order share (`per_order`) stays below Toss's per-order maximum
/// (`toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW`: Toss refuses an order of ₩30억 or more whatever its
/// `confirmHighValueOrder`).
///
/// # Errors
///
/// [`LIVE_CAP_BASIS_ABSENT`], [`LIVE_CAP_BASIS_STALE`] or [`LIVE_CAP_BASIS_UNPRICED`], with the
/// figures.
pub fn cap_raw(
    rule: CapRule,
    basis: Option<CapBasis>,
    at: CapAt,
    per_order: bool,
) -> Result<i128, CapRefused> {
    let ppm = match rule {
        CapRule::Fixed(money) => {
            return money_at(money, at.money_scale).ok_or_else(|| CapRefused {
                code: LIVE_CAP_BASIS_UNPRICED,
                detail: format!(
                    "the declared cap {} at scale {} is not at the account's money scale {}",
                    money.raw(),
                    money.scale(),
                    at.money_scale
                ),
            });
        }
        CapRule::Ratio(ppm) => ppm,
    };
    let Some(basis) = basis else {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_ABSENT,
            detail: format!(
                "a cap of {} % of the broker evaluation, and no broker evaluation is held",
                ppm_text(ppm)
            ),
        });
    };
    let age = at.now_ns.saturating_sub(basis.as_of_ns);
    if basis.as_of_ns > at.now_ns || age > at.max_age_ns {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_STALE,
            detail: format!(
                "the broker evaluation was read at {} ({} ms before {}), older than {} ms or \
                 after now",
                basis.as_of_ns,
                age / 1_000_000,
                at.now_ns,
                at.max_age_ns / 1_000_000
            ),
        });
    }
    if basis.total_raw < 0 {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_UNPRICED,
            detail: format!("the broker evaluation {} is negative", basis.total_raw),
        });
    }
    let share = basis
        .total_raw
        .checked_mul(i128::from(ppm))
        .map(|product| product / i128::from(PPM))
        .ok_or_else(|| CapRefused {
            code: LIVE_CAP_BASIS_UNPRICED,
            detail: format!("{} % of {} overflows", ppm_text(ppm), basis.total_raw),
        })?;
    if per_order && at.market == MarketId::Kr {
        let bound = 10_i128
            .checked_pow(u32::from(at.money_scale))
            .and_then(|factor| {
                factor.checked_mul(i128::from(super::toss_venue::TOSS_MAX_ORDER_AMOUNT_KRW))
            })
            .map(|limit| limit - 1);
        if let Some(bound) = bound {
            return Ok(share.min(bound));
        }
    }
    Ok(share)
}

/// `money` at `money_scale`, exactly; `None` when that would drop a digit.
fn money_at(money: Money, money_scale: u8) -> Option<i128> {
    let raw = i128::from(money.raw());
    if money_scale >= money.scale() {
        raw.checked_mul(10_i128.checked_pow(u32::from(money_scale - money.scale()))?)
    } else {
        let factor = 10_i128.checked_pow(u32::from(money.scale() - money_scale))?;
        (raw % factor == 0).then(|| raw / factor)
    }
}

/// `ppm` as a percent with up to four decimals (`300000` → `30`, `12345` → `1.2345`).
pub fn ppm_text(ppm: u32) -> String {
    let whole = ppm / 10_000;
    let rest = ppm % 10_000;
    if rest == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{}", format!("{rest:04}").trim_end_matches('0'))
    }
}

/// The KST trade date of `at_ns`, `YYYYMMDD` — the day both caps are counted on.
///
/// This is the KST calendar date for every account, a US one included (per
/// contract, lead 6e 2026-10-14; recorded by safety audit 3 LOW-5, not
/// changed): the daily new-risk cap resets at KST midnight, 15:00 UTC — in the
/// middle of a US regular session (KST 22:30/23:30 to 05:00/06:00). One US
/// session's new risk is therefore counted on two KST dates, and the cap can
/// admit up to twice its amount across that one session: what was sent before
/// KST midnight no longer counts after it.
pub fn trade_date(at_ns: i64) -> String {
    super::kis_venue::kst_date(at_ns)
}

/// `price × qty` at `money_scale`: exact, or rounded up when the product is finer; `None` when it
/// overflows.
pub fn notional(price: Price, qty: Qty, money_scale: u8) -> Option<i128> {
    let product = i128::from(price.raw()).checked_mul(i128::from(qty.raw()))?;
    let scale = price.scale().checked_add(qty.scale())?;
    if money_scale >= scale {
        product.checked_mul(10_i128.checked_pow(u32::from(money_scale - scale))?)
    } else {
        let factor = 10_i128.checked_pow(u32::from(scale - money_scale))?;
        Some(product.div_euclid(factor) + i128::from(product.rem_euclid(factor) != 0))
    }
}

/// The new-risk notional of `order` at `money_scale` (module doc): its limit, or for a `MARKET`
/// order `reservation_price`, times its quantity.
///
/// # Errors
///
/// A `MARKET` order with no reservation price stated, or a notional that overflows.
pub fn new_risk_notional(
    order: &OrderIntent,
    reservation_price: Option<Price>,
    money_scale: u8,
) -> Result<i128, String> {
    let price = order
        .limit_price()
        .or(reservation_price)
        .ok_or("a new-risk MARKET order without its reservation price has no notional")?;
    notional(price, order.qty(), money_scale)
        .ok_or_else(|| "the notional cannot be stated at the money scale".to_owned())
}

/// The new risk of KST trade date `day` at `money_scale`: the notional of every `BUY` of `orders`
/// — each `(order, its plan's reservation price, the instant it counts at)` — whose instant falls
/// on that day, each counted once by the caller. A `BUY` whose notional cannot be stated closes
/// the day (`i128::MAX`).
pub fn day_new_risk<'a>(
    orders: impl IntoIterator<Item = (&'a OrderIntent, Option<Price>, i64)>,
    day: &str,
    money_scale: u8,
) -> i128 {
    orders
        .into_iter()
        .filter(|(order, _, at_ns)| order.side() == Side::Buy && trade_date(*at_ns) == day)
        .map(|(order, reservation, _)| {
            new_risk_notional(order, reservation, money_scale).unwrap_or(i128::MAX)
        })
        .fold(0_i128, i128::saturating_add)
}

// ── M3: one Toss account, one base, one daily tally ──────────────────────────────────────────

/// One Toss account's evaluation as one refresh round of its answers stated it (M3, 정민님
/// 2026-10-25 "입금액 비율로 자동"): the KR and US live accounts of one credential are one Toss
/// account, so a share cap is taken of the whole of it — KRW cash, USD cash at Toss's USD/KRW,
/// and every holding's market value — in won ([`krw_base`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evaluation {
    /// KRW `cashBuyingPower` plus the KRW holdings' market value, each floored to whole won.
    pub krw_raw: i128,
    /// USD `cashBuyingPower` plus the USD holdings' market value, exact:
    /// `usd_units × 10^-usd_scale` dollars.
    pub usd_units: i128,
    /// The scale of `usd_units`.
    pub usd_scale: u8,
    /// When the round's answers were received (wall ns).
    pub as_of_ns: i64,
}

/// Toss's USD/KRW, won per dollar (`GET /api/v1/exchange-rate` `midRate`, 매매기준율 — the one
/// rate the system reads, the broker view's capital NAV since lead decision 1, 2026-10-18):
/// `units × 10^-scale`, and when the answer was received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsdKrw {
    /// The rate's digits.
    pub units: i128,
    /// Its scale.
    pub scale: u8,
    /// When the answer was received (wall ns).
    pub at_ns: i64,
}

fn pow10(exp: u32) -> Option<i128> {
    10_i128.checked_pow(exp)
}

/// `raw` at `from` scale restated at `to`, floored or rounded up; `None` when it overflows.
fn rescale(raw: i128, from: u8, to: u8, up: bool) -> Option<i128> {
    if to >= from {
        raw.checked_mul(pow10(u32::from(to - from))?)
    } else {
        let factor = pow10(u32::from(from - to))?;
        let floor = raw.div_euclid(factor);
        Some(floor + i128::from(up && raw.rem_euclid(factor) != 0))
    }
}

impl UsdKrw {
    /// `usd_units × 10^-usd_scale` dollars in whole won, floored or (`up`) rounded up.
    pub fn to_krw(self, usd_units: i128, usd_scale: u8, up: bool) -> Option<i128> {
        let product = usd_units.checked_mul(self.units)?;
        rescale(product, usd_scale.checked_add(self.scale)?, KRW_SCALE, up)
    }

    /// `krw` whole won in dollars at `money_scale`, floored.
    pub fn to_usd(self, krw: i128, money_scale: u8) -> Option<i128> {
        if self.units <= 0 {
            return None;
        }
        let scaled = krw.checked_mul(pow10(u32::from(money_scale) + u32::from(self.scale))?)?;
        Some(scaled.div_euclid(self.units))
    }

    /// The rate as text (`1385.2`).
    pub fn text(self) -> String {
        let factor = pow10(u32::from(self.scale)).unwrap_or(1);
        let whole = self.units.div_euclid(factor);
        let rest = self.units.rem_euclid(factor);
        if self.scale == 0 || rest == 0 {
            whole.to_string()
        } else {
            let digits = format!("{rest:0width$}", width = usize::from(self.scale));
            format!("{whole}.{}", digits.trim_end_matches('0'))
        }
    }
}

/// `fx` as the share cap may use it at `at` (M3): held, positive, received at or before
/// `at.now_ns` and no older than `at.max_age_ns` — never a guessed or kept rate. `why` names
/// what needs it.
///
/// # Errors
///
/// [`LIVE_CAP_FX_ABSENT`], [`LIVE_CAP_FX_STALE`], or [`LIVE_CAP_BASIS_UNPRICED`] for a rate that
/// is not positive.
pub fn usable_fx(fx: Option<UsdKrw>, at: CapAt, why: &str) -> Result<UsdKrw, CapRefused> {
    let Some(fx) = fx else {
        return Err(CapRefused {
            code: LIVE_CAP_FX_ABSENT,
            detail: format!("{why}, and no Toss USD/KRW answer is held"),
        });
    };
    if fx.units <= 0 {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_UNPRICED,
            detail: format!("Toss's USD/KRW {} is not a positive rate", fx.text()),
        });
    }
    let age = at.now_ns.saturating_sub(fx.at_ns);
    if fx.at_ns > at.now_ns || age > at.max_age_ns {
        return Err(CapRefused {
            code: LIVE_CAP_FX_STALE,
            detail: format!(
                "{why}, and Toss's USD/KRW {} was read at {} ({} ms before {}), older than {} ms \
                 or after now",
                fx.text(),
                fx.at_ns,
                age / 1_000_000,
                at.now_ns,
                at.max_age_ns / 1_000_000
            ),
        });
    }
    Ok(fx)
}

/// The whole Toss account's evaluation in whole won (M3) — its KRW terms plus its USD terms at
/// Toss's USD/KRW, floored — with the instant it stands at (the older of the round and the
/// rate, when a rate was taken) and the rate taken. A USD term of 0 takes no rate: a KRW-only
/// account's base needs none.
///
/// # Errors
///
/// [`LIVE_CAP_BASIS_ABSENT`] / [`LIVE_CAP_BASIS_STALE`] for the round, a rate refusal
/// ([`usable_fx`]), [`LIVE_CAP_BASIS_UNPRICED`] for an overflow.
pub fn krw_base(
    evaluation: Option<Evaluation>,
    fx: Option<UsdKrw>,
    at: CapAt,
) -> Result<(i128, i64, Option<UsdKrw>), CapRefused> {
    let Some(evaluation) = evaluation else {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_ABSENT,
            detail: "a share cap of the Toss account's evaluation, and no whole round of its \
                     KRW and USD buying power and holdings answered yet"
                .to_string(),
        });
    };
    let age = at.now_ns.saturating_sub(evaluation.as_of_ns);
    if evaluation.as_of_ns > at.now_ns || age > at.max_age_ns {
        return Err(CapRefused {
            code: LIVE_CAP_BASIS_STALE,
            detail: format!(
                "the Toss account's evaluation was read at {} ({} ms before {}), older than {} ms \
                 or after now",
                evaluation.as_of_ns,
                age / 1_000_000,
                at.now_ns,
                at.max_age_ns / 1_000_000
            ),
        });
    }
    let unpriced = || CapRefused {
        code: LIVE_CAP_BASIS_UNPRICED,
        detail: "the Toss account's evaluation overflows in won".to_string(),
    };
    if evaluation.usd_units == 0 {
        return Ok((evaluation.krw_raw, evaluation.as_of_ns, None));
    }
    let fx = usable_fx(fx, at, "the account holds USD cash or USD holdings")?;
    let usd = fx
        .to_krw(evaluation.usd_units, evaluation.usd_scale, false)
        .ok_or_else(unpriced)?;
    let total = evaluation.krw_raw.checked_add(usd).ok_or_else(unpriced)?;
    Ok((total, evaluation.as_of_ns.min(fx.at_ns), Some(fx)))
}

/// The base a share cap of an account of `at.market` is taken of, in its currency at
/// `at.money_scale` (M3): the whole Toss account's evaluation ([`krw_base`]); a US account's in
/// dollars at Toss's USD/KRW, floored. What [`cap_raw`] takes and the planner is sent
/// (`BrokerBalanceFacts::total_eval`).
///
/// # Errors
///
/// As [`krw_base`]; a US account's rate refusal ([`usable_fx`]).
pub fn account_basis(
    evaluation: Option<Evaluation>,
    fx: Option<UsdKrw>,
    at: CapAt,
) -> Result<CapBasis, CapRefused> {
    let (base, as_of_ns, _) = krw_base(evaluation, fx, at)?;
    let unpriced = || CapRefused {
        code: LIVE_CAP_BASIS_UNPRICED,
        detail: format!(
            "the evaluation {base} won is not expressible at money scale {}",
            at.money_scale
        ),
    };
    match at.market {
        MarketId::Kr => Ok(CapBasis {
            total_raw: rescale(base, KRW_SCALE, at.money_scale, false).ok_or_else(unpriced)?,
            as_of_ns,
        }),
        MarketId::Us => {
            let fx = usable_fx(fx, at, "a US account's cap is stated in dollars")?;
            Ok(CapBasis {
                total_raw: fx.to_usd(base, at.money_scale).ok_or_else(unpriced)?,
                as_of_ns: as_of_ns.min(fx.at_ns),
            })
        }
    }
}

/// One `BUY` counted in the shared daily tally: its market, its notional at its account's
/// money scale (`None`: it cannot be stated — the day is closed), and the instant it counts at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedSend {
    /// The account's market (its currency).
    pub market: MarketId,
    /// The account's money scale.
    pub money_scale: u8,
    /// [`new_risk_notional`] at that scale; `None` when it cannot be stated.
    pub notional_raw: Option<i128>,
    /// When it counts ([`trade_date`]).
    pub at_ns: i64,
}

/// The daily new-risk tally the live accounts of one Toss credential share (M3): every `BUY`
/// that left from any of them, once per `(account, intent)`. The live execd opens every live
/// venue in its one process (`live_config::open_live_venues`), so one tally in memory is the
/// whole account's — rebuilt from execd's book when the venues seat.
#[derive(Clone, Debug, Default)]
pub struct SharedNewRisk(Arc<Mutex<BTreeMap<(String, String), SharedSend>>>);

impl SharedNewRisk {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<(String, String), SharedSend>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Counts `send` of `account`'s `intent` (the first count stands).
    pub fn count(&self, account: &str, intent: &str, send: SharedSend) {
        self.lock()
            .entry((account.to_string(), intent.to_string()))
            .or_insert(send);
    }

    /// Copies every send counted here into `other`.
    pub fn merge_into(&self, other: &SharedNewRisk) {
        if Arc::ptr_eq(&self.0, &other.0) {
            return;
        }
        let held: Vec<_> = self.lock().iter().map(|(k, v)| (k.clone(), *v)).collect();
        let mut into = other.lock();
        for (key, send) in held {
            into.entry(key).or_insert(send);
        }
    }

    /// Whether `other` is this very tally.
    pub fn same_as(&self, other: &SharedNewRisk) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Every account a send was counted for, in order.
    pub fn accounts(&self) -> Vec<String> {
        let mut accounts: Vec<String> = self.lock().keys().map(|key| key.0.clone()).collect();
        accounts.dedup();
        accounts
    }

    /// The new risk of KST trade date `day` in whole won (M3): a KRW send rounded up to the won,
    /// a USD send at Toss's USD/KRW rounded up (the conservative side for a cap); a send that
    /// cannot be stated closes the day (`i128::MAX`). A rate is taken only when a USD send of
    /// the day is counted.
    ///
    /// # Errors
    ///
    /// A rate refusal ([`usable_fx`]).
    pub fn day_krw(&self, day: &str, fx: Option<UsdKrw>, at: CapAt) -> Result<i128, CapRefused> {
        let sends: Vec<SharedSend> = self
            .lock()
            .values()
            .filter(|send| trade_date(send.at_ns) == day)
            .copied()
            .collect();
        let mut total = 0_i128;
        for send in sends {
            let Some(raw) = send.notional_raw else {
                return Ok(i128::MAX);
            };
            let won = match send.market {
                MarketId::Kr => rescale(raw, send.money_scale, KRW_SCALE, true),
                MarketId::Us => usable_fx(fx, at, "a USD send counts in the shared daily tally")?
                    .to_krw(raw, send.money_scale, true),
            };
            total = total.saturating_add(won.unwrap_or(i128::MAX));
        }
        Ok(total)
    }
}

/// What the shared daily cap leaves an order of `notional_raw` at `at.money_scale` (M3):
/// `(cap, sent, order)`, all in whole won — the share `ppm` of the whole Toss account's
/// evaluation ([`krw_base`]), what its live accounts sent today ([`SharedNewRisk::day_krw`]) and
/// the order (a US one at Toss's USD/KRW, rounded up).
///
/// # Errors
///
/// A base or a rate refusal; [`LIVE_CAP_BASIS_UNPRICED`] for an overflow.
pub fn daily_room_krw(
    ppm: u32,
    evaluation: Option<Evaluation>,
    fx: Option<UsdKrw>,
    at: CapAt,
    shared: &SharedNewRisk,
    notional_raw: i128,
) -> Result<(i128, i128, i128), CapRefused> {
    let (base, _, _) = krw_base(evaluation, fx, at)?;
    let cap = cap_raw(
        CapRule::Ratio(ppm),
        Some(CapBasis {
            total_raw: base,
            as_of_ns: at.now_ns,
        }),
        CapAt {
            money_scale: KRW_SCALE,
            ..at
        },
        false,
    )?;
    let sent = shared.day_krw(&trade_date(at.now_ns), fx, at)?;
    let order = match at.market {
        MarketId::Kr => rescale(notional_raw, at.money_scale, KRW_SCALE, true),
        MarketId::Us => usable_fx(
            fx,
            at,
            "a US order counts in won against the shared daily cap",
        )?
        .to_krw(notional_raw, at.money_scale, true),
    }
    .ok_or_else(|| CapRefused {
        code: LIVE_CAP_BASIS_UNPRICED,
        detail: format!("the order's notional {notional_raw} overflows in won"),
    })?;
    Ok((cap, sent, order))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(raw: i64, scale: u8) -> Price {
        Price::new(raw, scale).unwrap()
    }

    fn qty(raw: i64, scale: u8) -> Qty {
        Qty::new(raw, scale).unwrap()
    }

    /// A product at the money scale is exact; a finer one is rounded up, never down.
    #[test]
    fn a_notional_is_exact_or_rounded_up() {
        assert_eq!(notional(price(10_010, 0), qty(54, 0), 0), Some(540_540));
        assert_eq!(notional(price(15_025, 2), qty(3, 0), 2), Some(45_075));
        assert_eq!(notional(price(15_025, 2), qty(3, 0), 4), Some(4_507_500));
        assert_eq!(notional(price(15_025, 2), qty(3_1, 1), 2), Some(46_578));
        assert_eq!(notional(price(10_000, 0), qty(5, 1), 0), Some(5_000));
    }

    const NOW: i64 = 1_760_367_540_000_000_000;
    const AGE: i64 = 30_000_000_000;

    fn basis(total_raw: i128, age_ns: i64) -> Option<CapBasis> {
        Some(CapBasis {
            total_raw,
            as_of_ns: NOW - age_ns,
        })
    }

    fn at(money_scale: u8, market: MarketId) -> CapAt {
        CapAt {
            money_scale,
            now_ns: NOW,
            max_age_ns: AGE,
            market,
        }
    }

    fn kr(rule: CapRule, basis: Option<CapBasis>, per_order: bool) -> Result<i128, CapRefused> {
        cap_raw(rule, basis, at(0, MarketId::Kr), per_order)
    }

    /// 정민님 2026-10-25: 30 % per order and 100 % a day of the broker evaluation, floored; an
    /// amount stays the amount; a basis of 0 is a cap of 0.
    #[test]
    fn a_share_cap_is_the_share_of_the_fresh_evaluation() {
        assert_eq!(
            kr(CapRule::Ratio(300_000), basis(10_000_001, 0), true),
            Ok(3_000_000)
        );
        assert_eq!(
            kr(CapRule::Ratio(PPM), basis(10_000_001, AGE), false),
            Ok(10_000_001)
        );
        assert_eq!(kr(CapRule::Ratio(300_000), basis(0, 0), true), Ok(0));
        // US at money scale 4: $2.30 + $21.00 of holdings, 30 % = $6.99.
        let us = cap_raw(
            CapRule::Ratio(300_000),
            basis(233_000, 0),
            at(4, MarketId::Us),
            true,
        );
        assert_eq!(us, Ok(69_900));
        let fixed = CapRule::Fixed(Money::new(2_000_000, 0).unwrap());
        assert_eq!(kr(fixed, None, true), Ok(2_000_000));
    }

    /// No basis, a stale one, one dated after now, or a negative one refuses with its own code —
    /// never 0, never unlimited; an amount at a finer scale does not silently round.
    #[test]
    fn a_share_cap_without_a_fresh_basis_is_refused_with_its_code() {
        let code = |result: Result<i128, CapRefused>| result.map_err(|why| why.code);
        let share = CapRule::Ratio(300_000);
        assert_eq!(code(kr(share, None, true)), Err(LIVE_CAP_BASIS_ABSENT));
        assert_eq!(
            code(kr(share, basis(1_000, AGE + 1), true)),
            Err(LIVE_CAP_BASIS_STALE)
        );
        assert_eq!(
            code(kr(share, basis(1_000, -1), true)),
            Err(LIVE_CAP_BASIS_STALE)
        );
        assert_eq!(
            code(kr(share, basis(-1, 0), true)),
            Err(LIVE_CAP_BASIS_UNPRICED)
        );
        let finer = CapRule::Fixed(Money::new(15, 1).unwrap());
        assert_eq!(code(kr(finer, None, true)), Err(LIVE_CAP_BASIS_UNPRICED));
    }

    /// A KR per-order share stays below Toss's ₩30억 per-order maximum; the daily share and a US
    /// account are not bound by it.
    #[test]
    fn a_kr_per_order_share_stays_below_the_toss_maximum() {
        let all = CapRule::Ratio(PPM);
        assert_eq!(kr(all, basis(20_000_000_000, 0), true), Ok(2_999_999_999));
        assert_eq!(kr(all, basis(20_000_000_000, 0), false), Ok(20_000_000_000));
        let us = cap_raw(all, basis(20_000_000_000, 0), at(0, MarketId::Us), true);
        assert_eq!(us, Ok(20_000_000_000));
        assert!(CapRule::Ratio(PPM).valid() && CapRule::Ratio(1).valid());
        assert!(!CapRule::Ratio(0).valid() && !CapRule::Ratio(PPM + 1).valid());
        assert!(!CapRule::Fixed(Money::new(0, 0).unwrap()).valid());
        assert_eq!(ppm_text(300_000), "30");
        assert_eq!(ppm_text(12_345), "1.2345");
        assert_eq!(ppm_text(PPM), "100");
    }

    /// The KST trade date turns at KST midnight, 15:00 UTC.
    #[test]
    fn the_trade_date_is_kst() {
        let utc_14_59 = 1_760_367_540_000_000_000; // 2025-10-13 14:59 UTC
        assert_eq!(trade_date(utc_14_59), "20251013");
        assert_eq!(trade_date(utc_14_59 + 60_000_000_000), "20251014");
    }

    fn evaluation(krw_raw: i128, usd_units: i128, age_ns: i64) -> Option<Evaluation> {
        Some(Evaluation {
            krw_raw,
            usd_units,
            usd_scale: 2,
            as_of_ns: NOW - age_ns,
        })
    }

    /// ₩1,400.00 per dollar.
    fn fx(age_ns: i64) -> Option<UsdKrw> {
        Some(UsdKrw {
            units: 140_000,
            scale: 2,
            at_ns: NOW - age_ns,
        })
    }

    /// M3: a KRW-only deposit is the whole base, no rate taken; the US account's per-order cap is
    /// 30 % of the same base in dollars at Toss's USD/KRW.
    #[test]
    fn one_toss_account_is_one_base_in_each_accounts_currency() {
        // ₩10,000,000 deposited, nothing in USD: the KR base needs no rate.
        let kr = account_basis(evaluation(10_000_000, 0, 0), None, at(0, MarketId::Kr)).unwrap();
        assert_eq!(kr.total_raw, 10_000_000);
        assert_eq!(
            cap_raw(CapRule::Ratio(300_000), Some(kr), at(0, MarketId::Kr), true),
            Ok(3_000_000)
        );
        // The US account, money scale 4: ₩10,000,000 / 1400 = $7,142.8571, 30 % = $2,142.8571.
        let us = account_basis(evaluation(10_000_000, 0, 0), fx(0), at(4, MarketId::Us)).unwrap();
        assert_eq!(us.total_raw, 71_428_571);
        assert_eq!(
            cap_raw(CapRule::Ratio(300_000), Some(us), at(4, MarketId::Us), true),
            Ok(21_428_571)
        );
        // $2.30 cash + ATOM held $21.00 beside ₩0: ₩32,620 of base, the KR cap counts it too.
        let kr = account_basis(evaluation(0, 2_330, 0), fx(0), at(0, MarketId::Kr)).unwrap();
        assert_eq!(kr.total_raw, 32_620);
        assert_eq!(
            UsdKrw {
                units: 138_520,
                scale: 2,
                at_ns: 0
            }
            .text(),
            "1385.2"
        );
    }

    /// M3: a rate the base or the cap needs, missing or old, refuses with its own code — never a
    /// guess, never a kept one.
    #[test]
    fn a_missing_or_stale_rate_refuses_with_its_code() {
        let code = |result: Result<CapBasis, CapRefused>| result.map_err(|why| why.code);
        assert_eq!(
            code(account_basis(
                evaluation(1_000, 0, 0),
                None,
                at(4, MarketId::Us)
            )),
            Err(LIVE_CAP_FX_ABSENT)
        );
        assert_eq!(
            code(account_basis(
                evaluation(1_000, 100, 0),
                None,
                at(0, MarketId::Kr)
            )),
            Err(LIVE_CAP_FX_ABSENT)
        );
        assert_eq!(
            code(account_basis(
                evaluation(1_000, 100, 0),
                fx(AGE + 1),
                at(0, MarketId::Kr)
            )),
            Err(LIVE_CAP_FX_STALE)
        );
        assert_eq!(
            code(account_basis(
                evaluation(1_000, 0, 0),
                fx(-1),
                at(4, MarketId::Us)
            )),
            Err(LIVE_CAP_FX_STALE)
        );
        assert_eq!(
            code(account_basis(None, fx(0), at(0, MarketId::Kr))),
            Err(LIVE_CAP_BASIS_ABSENT)
        );
        assert_eq!(
            code(account_basis(
                evaluation(1_000, 0, AGE + 1),
                fx(0),
                at(0, MarketId::Kr)
            )),
            Err(LIVE_CAP_BASIS_STALE)
        );
    }

    /// M3: the daily share is one tally across the credential's accounts, in won — what KR sent
    /// takes the US account's room, and a USD send counts at the rate, rounded up.
    #[test]
    fn the_shared_daily_tally_stops_the_second_market() {
        let shared = SharedNewRisk::default();
        let base = evaluation(10_000_000, 0, 0);
        // KR sends ₩9,000,000 today.
        shared.count(
            "KR-LIVE-1",
            "kr-1",
            SharedSend {
                market: MarketId::Kr,
                money_scale: 0,
                notional_raw: Some(9_000_000),
                at_ns: NOW,
            },
        );
        // A US order of $1,000.0000 (₩1,400,000) is over the ₩10,000,000 day.
        let room =
            daily_room_krw(PPM, base, fx(0), at(4, MarketId::Us), &shared, 10_000_000).unwrap();
        assert_eq!(room, (10_000_000, 9_000_000, 1_400_000));
        assert!(room.1 + room.2 > room.0);
        // $500.0000 fits (₩700,000).
        let room =
            daily_room_krw(PPM, base, fx(0), at(4, MarketId::Us), &shared, 5_000_000).unwrap();
        assert!(room.1 + room.2 <= room.0);
        shared.count(
            "US-LIVE-1",
            "us-1",
            SharedSend {
                market: MarketId::Us,
                money_scale: 4,
                notional_raw: Some(5_000_001),
                at_ns: NOW,
            },
        );
        // The USD send counts at the rate, rounded up: ₩700,000.14 → ₩700,001.
        assert_eq!(
            shared.day_krw(&trade_date(NOW), fx(0), at(0, MarketId::Kr)),
            Ok(9_700_001)
        );
        // Without a rate the USD send cannot be counted: refused, never left out.
        assert_eq!(
            shared
                .day_krw(&trade_date(NOW), None, at(0, MarketId::Kr))
                .map_err(|why| why.code),
            Err(LIVE_CAP_FX_ABSENT)
        );
        // A send that cannot be stated closes the day.
        shared.count(
            "KR-LIVE-1",
            "kr-2",
            SharedSend {
                market: MarketId::Kr,
                money_scale: 0,
                notional_raw: None,
                at_ns: NOW,
            },
        );
        assert_eq!(
            shared.day_krw(&trade_date(NOW), fx(0), at(0, MarketId::Kr)),
            Ok(i128::MAX)
        );
        // Merging a venue's own sends into the shared tally keeps each once.
        let own = SharedNewRisk::default();
        own.count(
            "KR-LIVE-1",
            "kr-1",
            SharedSend {
                market: MarketId::Kr,
                money_scale: 0,
                notional_raw: Some(1),
                at_ns: NOW,
            },
        );
        own.merge_into(&shared);
        assert_eq!(
            shared.day_krw(&trade_date(NOW), fx(0), at(0, MarketId::Kr)),
            Ok(i128::MAX)
        );
    }
}
