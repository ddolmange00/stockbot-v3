//! `STRATEGY.md` §5-1 X-1 — the cumulative turnover a trigger's session must
//! have reached (`session_turnover >= turnover_floor`) — on the basis of the
//! accumulation it is compared with: the same source, the regular session.
//! Pure, no clock and no I/O.
//!
//! # Why a floor of its own
//!
//! The legacy X-1 reused each market's universe floor as the intraday floor
//! (`stockbot/entry/watch/entry_confirm.py:112-120`): KR the §2 recalibrated
//! floor of the official full-day traded value (KRX `ACC_TRDVAL` — the closing
//! auction and, since 2026-09-14, the after-market included), US the $10M cut
//! of the 20-day consolidated dollar volume (off-exchange prints included). The
//! accumulation it is compared with sums the regular session's prints of one
//! source — KR the KRX continuous session, US the exchange prints only, about
//! half of the consolidated day (`docs/research/2026-10-05-volume-basis.md`).
//! The 2026-10-05 basis decision (lead 73, `docs/research/2026-10-05-volume-
//! basis-consumers.md` items 2 and 4): X-1's numerator and floor share the
//! basis; the legacy thresholds stay, only the basis is aligned. The §2
//! universe floor (`universe.rs`, the discovery gate) stays on the full day.
//!
//! * **KR** ([`kr_x1_floor`]): the §2 recalibration (`universe.rs` — the
//!   cap-eligible cohort's quantile 0.6513, the median over the newest 20
//!   usable sessions, clamp [10억, 50억]) over each instrument's same-source
//!   regular-session turnover (the Σ of its minutes) instead of its official
//!   day. Fewer than [`MIN_SAMPLE_SESSIONS`] usable sessions is
//!   [`X1Floor::NotReady`] — never the fixed 50억, a full-day number.
//! * **US** ([`us_x1_floor`]): per symbol, [`US_X1_THRESHOLD_USD`] × the
//!   median over its newest 20 usable sessions of the regular share — its
//!   exchange-only regular-session **volume** (Σ of the minutes the session's
//!   accumulation admits: the 16:00:00 closing cross excluded, as the live
//!   accumulation excludes it) ÷ its consolidated daily volume (lead decision
//!   2026-10-05: the KIS US minute history's turnover is unknown on most days —
//!   one untrusted minute makes a day's unknown — while both volumes always
//!   are; within a day the price moves the share little). A session missing
//!   either, or whose share is not in (0, 1], is skipped and counted; fewer
//!   than [`MIN_SAMPLE_SESSIONS`] usable is [`X1Floor::NotReady`].
//!
//! Both read the sessions completed before the session the floor is for —
//! newest first, at most `3 × LOOKBACK_SESSIONS` of them — and say what they
//! read ([`X1FloorReading`]). Which sessions, and when the floor is computed
//! (the KR month anchor of `universe::anchor_session`), is the caller's.
//!
//! Not wired yet: the runner reads the regular-session totals through the
//! data worker's regular / extended / full-day reader, which this module does
//! not name; until then `SESSION.ACTIVITY` publishes the legacy floors
//! (`stock-host` `composition/derive.rs`, "Session activity").

use chrono::NaiveDate;
use serde::Serialize;

use crate::universe::{
    CrossRow, FloorBasis, LOOKBACK_SESSIONS, MIN_SAMPLE_SESSIONS, collect_samples,
    legacy_liquidity_floor, median,
};

/// Rule id of an X-1 floor reading (stamped beside the value it gives).
pub const X1_FLOOR_RULE: &str = "x1_floor.regular_session.2026-10-05";

/// The US X-1 threshold on the consolidated day, USD: the legacy US scanner's
/// liquidity cut (`US_SCAN_MIN_ADV_USD`, `stockbot/strategies/us_scan.py:152`,
/// `STRATEGY.md` §2 US 유동성 하한), which the legacy applied to the session's
/// cumulative turnover as it was.
pub const US_X1_THRESHOLD_USD: f64 = 10_000_000.0;

/// The basis code of an X-1 floor no reading could give
/// (`turnover_floor_basis`).
pub const X1_NOT_READY: &str = "regular_basis_not_ready";

/// Where a ready X-1 floor comes from (`turnover_floor_basis`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum X1Basis {
    /// KR: the regular-session cohort quantile, inside the clamp.
    RegularQuantileRecalibrated,
    /// KR: the regular-session cohort quantile under 10억: raised to it.
    RegularQuantileClampedLow,
    /// KR: the regular-session cohort quantile over 50억: lowered to it.
    RegularQuantileClampedHigh,
    /// US: the threshold times the symbol's regular volume share.
    RegularVolumeShareOfThreshold,
}

impl X1Basis {
    /// The code `SESSION.ACTIVITY` publishes as `turnover_floor_basis`.
    pub const fn code(self) -> &'static str {
        match self {
            X1Basis::RegularQuantileRecalibrated => "regular_quantile_recalibrated",
            X1Basis::RegularQuantileClampedLow => "regular_quantile_clamped_low",
            X1Basis::RegularQuantileClampedHigh => "regular_quantile_clamped_high",
            X1Basis::RegularVolumeShareOfThreshold => "regular_volume_share_of_threshold",
        }
    }
}

/// A ready X-1 floor and what it read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct X1FloorReading {
    /// The floor, in the market's money units (KRW, USD).
    pub value: f64,
    pub basis: X1Basis,
    /// KR: the cohort quantile before the clamp.
    pub raw_quantile: Option<f64>,
    /// US: the median regular share.
    pub regular_share: Option<f64>,
    /// Usable sessions read.
    pub sample_sessions: usize,
    pub sample_first: Option<NaiveDate>,
    pub sample_last: Option<NaiveDate>,
    /// Sessions read and skipped.
    pub skipped_sessions: usize,
}

/// An X-1 floor no reading could give, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct X1NotReady {
    pub reason: String,
    /// Usable sessions read.
    pub sample_sessions: usize,
    /// Sessions read and skipped.
    pub skipped_sessions: usize,
}

/// One market's — KR — or one symbol's — US — X-1 floor for a session.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum X1Floor {
    Ready(X1FloorReading),
    NotReady(X1NotReady),
}

impl X1Floor {
    /// The code `SESSION.ACTIVITY` publishes as `turnover_floor_basis`.
    pub fn basis_code(&self) -> &'static str {
        match self {
            X1Floor::Ready(reading) => reading.basis.code(),
            X1Floor::NotReady(_) => X1_NOT_READY,
        }
    }
}

/// The KR X-1 floor (module doc) over `newest_first` sessions, each the
/// cross-section of its instruments' same-source regular-session turnover
/// (`CrossRow::turnover`, KRW) and market cap.
pub fn kr_x1_floor<I>(newest_first: I) -> X1Floor
where
    I: IntoIterator<Item = (NaiveDate, Vec<CrossRow>)>,
{
    let (samples, skipped) = collect_samples(newest_first);
    // The regular-session basis keeps the legacy recalibration: the owner's 10억 (universe.rs,
    // 2026-10-12) is the §2 universe gate's full-day floor, not this intraday one.
    let floor = legacy_liquidity_floor(&samples, skipped);
    let basis = match floor.basis {
        FloorBasis::QuantileRecalibrated => X1Basis::RegularQuantileRecalibrated,
        FloorBasis::QuantileClampedLow => X1Basis::RegularQuantileClampedLow,
        FloorBasis::QuantileClampedHigh => X1Basis::RegularQuantileClampedHigh,
        FloorBasis::FixedFallback | FloorBasis::OwnerFixed => {
            let reason = if floor.sample_sessions < MIN_SAMPLE_SESSIONS {
                format!(
                    "{} usable regular-session cross-sections, fewer than {MIN_SAMPLE_SESSIONS} ({} skipped)",
                    floor.sample_sessions, floor.skipped_sessions
                )
            } else {
                "the regular-session cohort quantile is not finite".to_owned()
            };
            return X1Floor::NotReady(X1NotReady {
                reason,
                sample_sessions: floor.sample_sessions,
                skipped_sessions: floor.skipped_sessions,
            });
        }
    };
    X1Floor::Ready(X1FloorReading {
        value: floor.value_krw,
        basis,
        raw_quantile: floor.raw_quantile_krw,
        regular_share: None,
        sample_sessions: floor.sample_sessions,
        sample_first: floor.sample_first,
        sample_last: floor.sample_last,
        skipped_sessions: floor.skipped_sessions,
    })
}

/// One US session of one symbol (module doc), in shares; `None` = not known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShareRow {
    /// Exchange-only regular-session volume: the Σ of the session's minutes
    /// the accumulation admits (the closing cross excluded).
    pub regular: Option<f64>,
    /// The consolidated daily volume (off-exchange prints included).
    pub consolidated: Option<f64>,
}

impl ShareRow {
    /// The session's regular share, when the session is usable.
    fn share(self) -> Option<f64> {
        let (Some(regular), Some(consolidated)) = (self.regular, self.consolidated) else {
            return None;
        };
        let share = regular / consolidated;
        (regular.is_finite()
            && consolidated.is_finite()
            && regular > 0.0
            && consolidated > 0.0
            && share <= 1.0)
            .then_some(share)
    }
}

/// The US X-1 floor of one symbol (module doc) over its `newest_first`
/// sessions.
pub fn us_x1_floor<I>(newest_first: I) -> X1Floor
where
    I: IntoIterator<Item = (NaiveDate, ShareRow)>,
{
    let mut shares: Vec<(NaiveDate, f64)> = Vec::new();
    let mut skipped = 0;
    for (date, row) in newest_first.into_iter().take(3 * LOOKBACK_SESSIONS) {
        match row.share() {
            Some(share) => shares.push((date, share)),
            None => skipped += 1,
        }
        if shares.len() >= LOOKBACK_SESSIONS {
            break;
        }
    }
    if shares.len() < MIN_SAMPLE_SESSIONS {
        return X1Floor::NotReady(X1NotReady {
            reason: format!(
                "{} usable sessions of the regular share, fewer than {MIN_SAMPLE_SESSIONS} ({skipped} skipped)",
                shares.len()
            ),
            sample_sessions: shares.len(),
            skipped_sessions: skipped,
        });
    }
    let Some(share) = median(shares.iter().map(|(_, share)| *share).collect()) else {
        return X1Floor::NotReady(X1NotReady {
            reason: "the regular share has no median".to_owned(),
            sample_sessions: shares.len(),
            skipped_sessions: skipped,
        });
    };
    X1Floor::Ready(X1FloorReading {
        value: US_X1_THRESHOLD_USD * share,
        basis: X1Basis::RegularVolumeShareOfThreshold,
        raw_quantile: None,
        regular_share: Some(share),
        sample_sessions: shares.len(),
        sample_first: shares.last().map(|(date, _)| *date),
        sample_last: shares.first().map(|(date, _)| *date),
        skipped_sessions: skipped,
    })
}
