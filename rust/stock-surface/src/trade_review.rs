//! Deterministic review of human and simulated trades.
//!
//! Advisory-only: no order intent, broker call, clock, filesystem, or LLM.
//! All scores use integer arithmetic and fixed sentence templates.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Independent performance books. They may be compared but never merged.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TradeLane {
    /// Engine simulated trade.
    Shadow,
    /// Human trade observed from the GET-only Toss feed.
    ManualToss,
    /// Future automated live trade.
    AutoLive,
    /// Future manual trade while live automation is enabled.
    ManualLive,
}

impl TradeLane {
    /// Stable wire/display code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Shadow => "SHADOW",
            Self::ManualToss => "MANUAL_TOSS",
            Self::AutoLive => "AUTO_LIVE",
            Self::ManualLive => "MANUAL_LIVE",
        }
    }
}

/// Numeric review grade.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TradeGrade {
    /// Score 90..=100.
    Excellent,
    /// Score 75..=89.
    Good,
    /// Score 55..=74.
    Neutral,
    /// Score 35..=54.
    Weak,
    /// Score 0..=34.
    Poor,
}

impl TradeGrade {
    fn from_score(score: u8) -> Self {
        match score {
            90..=100 => Self::Excellent,
            75..=89 => Self::Good,
            55..=74 => Self::Neutral,
            35..=54 => Self::Weak,
            _ => Self::Poor,
        }
    }
}

/// Advisory-only management hint for a human-owned position.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdvisoryBias {
    /// No deterministic review trigger.
    Hold,
    /// Large give-back from MFE: protect gains.
    Protect,
    /// Extension/relative-strength risk merits reduction review.
    ReduceReview,
    /// Mark is at or below the supplied stop.
    ExitReview,
}

impl AdvisoryBias {
    /// Stable code used by the UI.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Hold => "HOLD",
            Self::Protect => "PROTECT",
            Self::ReduceReview => "REDUCE_REVIEW",
            Self::ExitReview => "EXIT_REVIEW",
        }
    }
}

/// Invalid deterministic review input.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TradeReviewError {
    /// Required text was blank.
    #[error("{0} must not be blank")]
    Blank(&'static str),
    /// Price-like input was non-positive.
    #[error("{0} must be positive")]
    NonPositive(&'static str),
    /// A bounded score was invalid.
    #[error("{0} out of range")]
    OutOfRange(&'static str),
    /// Low/high inputs were reversed.
    #[error("{0} low must not exceed high")]
    ReversedRange(&'static str),
    /// Integer arithmetic overflowed.
    #[error("trade review arithmetic overflow")]
    Overflow,
    /// A book was compared with itself.
    #[error("comparison lanes must be distinct")]
    SameLane,
}

/// Facts needed to review one observed trade.
/// All prices use the same integer tick scale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeReviewInput {
    /// Stable trade id.
    pub trade_id: String,
    /// Instrument symbol.
    pub symbol: String,
    /// Independent book.
    pub lane: TradeLane,
    /// Average entry.
    pub entry_price_ticks: i64,
    /// Current/final mark.
    pub mark_price_ticks: i64,
    /// Final exit, or None while open.
    pub exit_price_ticks: Option<i64>,
    /// Highest observed mark since entry.
    pub high_after_entry_ticks: i64,
    /// Lowest observed mark since entry.
    pub low_after_entry_ticks: i64,
    /// Strategy/scenario quality, 0..=10000.
    pub scenario_score_bps: u16,
    /// Sector relative strength in basis points.
    pub sector_rs_bps: i32,
    /// Extension from the non-chasing reference in basis points.
    pub extension_bps: u32,
    /// Optional recommended entry band.
    pub entry_band_ticks: Option<(i64, i64)>,
    /// Optional stop used only for human review.
    pub stop_price_ticks: Option<i64>,
}

/// Deterministic review result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeReview {
    /// Stable trade id.
    pub trade_id: String,
    /// Instrument symbol.
    pub symbol: String,
    /// Independent book.
    pub lane: TradeLane,
    /// Current/final return in basis points.
    pub return_bps: i64,
    /// Maximum favourable excursion in basis points.
    pub mfe_bps: i64,
    /// Maximum adverse excursion, non-positive basis points.
    pub mae_bps: i64,
    /// Give-back from MFE to current/final return.
    pub giveback_bps: i64,
    /// Distance from entry band; zero means inside.
    pub entry_band_offset_bps: Option<i64>,
    /// Positive realized return divided by MFE, 0..=10000.
    pub mfe_capture_bps: Option<u16>,
    /// Entry quality, 0..=100.
    pub entry_score: u8,
    /// Exit quality, 0..=100, for closed trades.
    pub exit_score: Option<u8>,
    /// Human-review aggregate score.
    pub overall_score: u8,
    /// Grade derived from the aggregate score.
    pub grade: TradeGrade,
    /// Advisory-only management bias.
    pub advisory_bias: AdvisoryBias,
    /// Stable reason codes.
    pub reason_codes: Vec<String>,
    /// Prewritten sentences with numeric values inserted.
    pub narrative: Vec<String>,
    /// Always OBSERVATION_ONLY.
    pub execution_authority: String,
}

fn bps(delta: i64, base: i64) -> Result<i64, TradeReviewError> {
    let n = i128::from(delta)
        .checked_mul(10_000)
        .ok_or(TradeReviewError::Overflow)?;
    i64::try_from(n / i128::from(base)).map_err(|_| TradeReviewError::Overflow)
}

fn clamp_score(value: i32) -> u8 {
    value.clamp(0, 100) as u8
}

impl TradeReviewInput {
    /// Validate and deterministically evaluate one trade.
    pub fn evaluate(&self) -> Result<TradeReview, TradeReviewError> {
        if self.trade_id.trim().is_empty() {
            return Err(TradeReviewError::Blank("trade_id"));
        }
        if self.symbol.trim().is_empty() {
            return Err(TradeReviewError::Blank("symbol"));
        }
        for (name, value) in [
            ("entry_price_ticks", self.entry_price_ticks),
            ("mark_price_ticks", self.mark_price_ticks),
            ("high_after_entry_ticks", self.high_after_entry_ticks),
            ("low_after_entry_ticks", self.low_after_entry_ticks),
        ] {
            if value <= 0 {
                return Err(TradeReviewError::NonPositive(name));
            }
        }
        if self.exit_price_ticks.is_some_and(|v| v <= 0) {
            return Err(TradeReviewError::NonPositive("exit_price_ticks"));
        }
        if self.stop_price_ticks.is_some_and(|v| v <= 0) {
            return Err(TradeReviewError::NonPositive("stop_price_ticks"));
        }
        if self.scenario_score_bps > 10_000 {
            return Err(TradeReviewError::OutOfRange("scenario_score_bps"));
        }
        if self.low_after_entry_ticks > self.high_after_entry_ticks {
            return Err(TradeReviewError::ReversedRange("observed_path"));
        }
        if let Some((low, high)) = self.entry_band_ticks {
            if low <= 0 || high <= 0 {
                return Err(TradeReviewError::NonPositive("entry_band_ticks"));
            }
            if low > high {
                return Err(TradeReviewError::ReversedRange("entry_band_ticks"));
            }
        }

        let return_bps = bps(
            self.mark_price_ticks - self.entry_price_ticks,
            self.entry_price_ticks,
        )?;
        let mfe_bps = bps(
            self.high_after_entry_ticks
                .saturating_sub(self.entry_price_ticks)
                .max(0),
            self.entry_price_ticks,
        )?;
        let mae_bps = bps(
            self.low_after_entry_ticks
                .saturating_sub(self.entry_price_ticks)
                .min(0),
            self.entry_price_ticks,
        )?;
        let giveback_bps = (mfe_bps - return_bps).max(0);
        let entry_band_offset_bps = self
            .entry_band_ticks
            .map(|(low, high)| {
                if self.entry_price_ticks < low {
                    bps(self.entry_price_ticks - low, low)
                } else if self.entry_price_ticks > high {
                    bps(self.entry_price_ticks - high, high)
                } else {
                    Ok(0)
                }
            })
            .transpose()?;

        let mut reasons = Vec::new();
        let mut entry = 50_i32;
        if let Some(offset) = entry_band_offset_bps {
            if offset == 0 {
                entry += 20;
                reasons.push("ENTRY_IN_BAND".to_string());
            } else if offset > 150 {
                entry -= 20;
                reasons.push("CHASE_ABOVE_BAND".to_string());
            } else if offset > 50 {
                entry -= 10;
                reasons.push("ENTRY_ABOVE_BAND".to_string());
            } else if offset < 0 {
                entry += 10;
                reasons.push("ENTRY_BELOW_BAND".to_string());
            }
        }

        let scenario_pct = i32::from(self.scenario_score_bps) / 100;
        entry += (scenario_pct - 50) * 30 / 100;
        if self.scenario_score_bps >= 7_500 {
            reasons.push("SCENARIO_STRONG".to_string());
        } else if self.scenario_score_bps < 4_000 {
            reasons.push("SCENARIO_WEAK".to_string());
        }
        if self.sector_rs_bps >= 200 {
            entry += 10;
            reasons.push("SECTOR_RS_STRONG".to_string());
        } else if self.sector_rs_bps >= 0 {
            entry += 5;
        } else if self.sector_rs_bps <= -200 {
            entry -= 10;
            reasons.push("SECTOR_RS_WEAK".to_string());
        } else {
            entry -= 5;
        }
        match self.extension_bps {
            0..=100 => entry += 5,
            101..=250 => {}
            251..=400 => {
                entry -= 10;
                reasons.push("ENTRY_EXTENDED".to_string());
            }
            _ => {
                entry -= 20;
                reasons.push("ENTRY_OVEREXTENDED".to_string());
            }
        }
        let entry_score = clamp_score(entry);

        let mfe_capture_bps = if self.exit_price_ticks.is_some() {
            Some(if mfe_bps <= 0 {
                0
            } else {
                ((return_bps.max(0).saturating_mul(10_000) / mfe_bps).clamp(0, 10_000)) as u16
            })
        } else {
            None
        };
        let exit_score = mfe_capture_bps.map(|capture| match capture {
            8_000..=10_000 => 95,
            6_000..=7_999 => 85,
            4_000..=5_999 => 70,
            2_000..=3_999 => 55,
            1..=1_999 => 40,
            _ if mfe_bps > 0 => 20,
            _ if return_bps >= 0 => 50,
            _ => 30,
        });
        if let Some(capture) = mfe_capture_bps {
            if capture >= 6_000 {
                reasons.push("EXIT_CAPTURE_GOOD".to_string());
            } else if mfe_bps >= 100 && capture < 2_000 {
                reasons.push("EXIT_GAVE_BACK_MFE".to_string());
            }
        }

        let advisory_bias = if self
            .stop_price_ticks
            .is_some_and(|stop| self.mark_price_ticks <= stop)
        {
            reasons.push("AT_OR_BELOW_STOP".to_string());
            AdvisoryBias::ExitReview
        } else if mfe_bps >= 200 && giveback_bps.saturating_mul(2) >= mfe_bps {
            reasons.push("MFE_GIVEBACK_LARGE".to_string());
            AdvisoryBias::Protect
        } else if self.extension_bps > 400 || self.sector_rs_bps <= -200 {
            AdvisoryBias::ReduceReview
        } else {
            AdvisoryBias::Hold
        };

        let overall_score = match exit_score {
            Some(exit) => ((u16::from(entry_score) * 60 + u16::from(exit) * 40) / 100) as u8,
            None => entry_score,
        };
        let grade = TradeGrade::from_score(overall_score);
        let mut narrative = vec![
            format!(
                "진입 품질 {entry_score}/100, 시나리오 {}bp, 섹터 상대강도 {}bp, 과열거리 {}bp.",
                self.scenario_score_bps, self.sector_rs_bps, self.extension_bps
            ),
            format!(
                "현재/최종 수익률 {return_bps}bp, MFE {mfe_bps}bp, MAE {mae_bps}bp, MFE 되돌림 {giveback_bps}bp."
            ),
        ];
        if let Some(offset) = entry_band_offset_bps {
            narrative.push(format!("권장 진입밴드 대비 진입 위치 {offset}bp."));
        }
        if let Some(capture) = mfe_capture_bps {
            narrative.push(format!(
                "청산 시 MFE 포착률 {capture}bp, 청산 품질 {}/100.",
                exit_score.unwrap_or(0)
            ));
        }
        narrative.push(format!(
            "관리 판정 {}. 이 결과의 실행 권한은 OBSERVATION_ONLY.",
            advisory_bias.code()
        ));

        Ok(TradeReview {
            trade_id: self.trade_id.clone(),
            symbol: self.symbol.clone(),
            lane: self.lane,
            return_bps,
            mfe_bps,
            mae_bps,
            giveback_bps,
            entry_band_offset_bps,
            mfe_capture_bps,
            entry_score,
            exit_score,
            overall_score,
            grade,
            advisory_bias,
            reason_codes: reasons,
            narrative,
            execution_authority: "OBSERVATION_ONLY".to_string(),
        })
    }
}

/// Aggregate metrics for one independent performance book.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneSummary {
    /// Book.
    pub lane: TradeLane,
    /// Number of closed trades.
    pub closed_trades: u32,
    /// Caller-defined net return in basis points.
    pub net_return_bps: i64,
    /// Win rate, 0..=10000.
    pub win_rate_bps: u16,
    /// Average entry score.
    pub avg_entry_score: u8,
    /// Average exit score.
    pub avg_exit_score: u8,
    /// Average MFE capture, 0..=10000.
    pub avg_mfe_capture_bps: u16,
}

/// Numeric comparison of two books without merging their positions or PnL.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneComparison {
    /// Left book.
    pub left: TradeLane,
    /// Right book.
    pub right: TradeLane,
    /// Closed-trade count delta.
    pub closed_trades_delta: i64,
    /// Net-return delta.
    pub net_return_bps_delta: i64,
    /// Win-rate delta.
    pub win_rate_bps_delta: i32,
    /// Entry-score delta.
    pub entry_score_delta: i16,
    /// Exit-score delta.
    pub exit_score_delta: i16,
    /// MFE-capture delta.
    pub mfe_capture_bps_delta: i32,
}

impl LaneSummary {
    /// Compare two distinct books.
    pub fn compare(self, other: Self) -> Result<LaneComparison, TradeReviewError> {
        if self.lane == other.lane {
            return Err(TradeReviewError::SameLane);
        }
        if self.win_rate_bps > 10_000
            || self.avg_mfe_capture_bps > 10_000
            || self.avg_entry_score > 100
            || self.avg_exit_score > 100
            || other.win_rate_bps > 10_000
            || other.avg_mfe_capture_bps > 10_000
            || other.avg_entry_score > 100
            || other.avg_exit_score > 100
        {
            return Err(TradeReviewError::OutOfRange("lane_summary"));
        }
        Ok(LaneComparison {
            left: self.lane,
            right: other.lane,
            closed_trades_delta: i64::from(self.closed_trades) - i64::from(other.closed_trades),
            net_return_bps_delta: self.net_return_bps - other.net_return_bps,
            win_rate_bps_delta: i32::from(self.win_rate_bps) - i32::from(other.win_rate_bps),
            entry_score_delta: i16::from(self.avg_entry_score) - i16::from(other.avg_entry_score),
            exit_score_delta: i16::from(self.avg_exit_score) - i16::from(other.avg_exit_score),
            mfe_capture_bps_delta: i32::from(self.avg_mfe_capture_bps)
                - i32::from(other.avg_mfe_capture_bps),
        })
    }
}
