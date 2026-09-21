//! Projection-only trade review read models.
//!
//! The surface accepts canonical facts and advisory codes from upstream. It
//! validates representation constraints, renders fixed Korean templates, and
//! compares independent lane summaries. It does not derive trade quality,
//! entry/exit decisions, management advice, or execution intent.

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

/// Invalid projection input.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TradeReviewError {
    /// Required text was blank.
    #[error("{0} must not be blank")]
    Blank(&'static str),
    /// A bounded numeric fact was invalid.
    #[error("{0} out of range")]
    OutOfRange(&'static str),
    /// A signed fact violated its schema contract.
    #[error("{0} violates sign contract")]
    InvalidSign(&'static str),
    /// Integer arithmetic overflowed.
    #[error("trade review arithmetic overflow")]
    Overflow,
    /// A book was compared with itself.
    #[error("comparison lanes must be distinct")]
    SameLane,
    /// The lanes do not form one of the supported same-phase pairs.
    #[error("comparison lane pairing is unsupported")]
    UnsupportedLanePair,
    /// A supported pair was supplied in non-canonical order.
    #[error("comparison lanes must use canonical order")]
    ReversedLanePair,
}

/// Marker carried by every trade-review read model.
pub const OBSERVATION_ONLY: &str = "OBSERVATION_ONLY";

/// Canonical facts needed to render one observed trade.
///
/// Every quality score, reason, and advisory code is supplied by upstream and
/// is preserved verbatim. The surface does not infer any of them from returns,
/// excursions, prices, or lane identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeReviewInput {
    /// Stable trade id.
    pub trade_id: String,
    /// Instrument symbol.
    pub symbol: String,
    /// Independent book.
    pub lane: TradeLane,
    /// Canonical current/final return in basis points.
    pub return_bps: i64,
    /// Canonical maximum favourable excursion, non-negative basis points.
    pub mfe_bps: i64,
    /// Canonical maximum adverse excursion, non-positive basis points.
    pub mae_bps: i64,
    /// Canonical give-back from MFE, non-negative basis points.
    pub giveback_bps: i64,
    /// Optional upstream MFE capture, 0..=10000.
    pub mfe_capture_bps: Option<u16>,
    /// Optional upstream entry score, 0..=100.
    pub entry_score: Option<u8>,
    /// Optional upstream exit score, 0..=100.
    pub exit_score: Option<u8>,
    /// Upstream canonical reason codes, in upstream order.
    pub reason_codes: Vec<String>,
    /// Optional upstream canonical advisory code.
    pub advisory_code: Option<String>,
}

/// Projection of one canonical trade review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TradeReview {
    /// Stable trade id.
    pub trade_id: String,
    /// Instrument symbol.
    pub symbol: String,
    /// Independent book.
    pub lane: TradeLane,
    /// Upstream current/final return in basis points.
    pub return_bps: i64,
    /// Upstream maximum favourable excursion in basis points.
    pub mfe_bps: i64,
    /// Upstream maximum adverse excursion in basis points.
    pub mae_bps: i64,
    /// Upstream give-back from MFE in basis points.
    pub giveback_bps: i64,
    /// Optional upstream MFE capture, 0..=10000.
    pub mfe_capture_bps: Option<u16>,
    /// Optional upstream entry score.
    pub entry_score: Option<u8>,
    /// Optional upstream exit score.
    pub exit_score: Option<u8>,
    /// Optional upstream advisory code.
    pub advisory_code: Option<String>,
    /// Upstream canonical reason codes, unchanged and in upstream order.
    pub reason_codes: Vec<String>,
    /// Fixed Korean sentence templates populated from canonical facts.
    pub narrative: Vec<String>,
    /// Always [`OBSERVATION_ONLY`].
    pub execution_authority: String,
}

impl TradeReviewInput {
    /// Validate canonical facts and render them without deriving semantics.
    pub fn evaluate(&self) -> Result<TradeReview, TradeReviewError> {
        if self.trade_id.trim().is_empty() {
            return Err(TradeReviewError::Blank("trade_id"));
        }
        if self.symbol.trim().is_empty() {
            return Err(TradeReviewError::Blank("symbol"));
        }
        if self.mfe_bps < 0 {
            return Err(TradeReviewError::InvalidSign("mfe_bps"));
        }
        if self.mae_bps > 0 {
            return Err(TradeReviewError::InvalidSign("mae_bps"));
        }
        if self.giveback_bps < 0 {
            return Err(TradeReviewError::InvalidSign("giveback_bps"));
        }
        if self.mfe_capture_bps.is_some_and(|value| value > 10_000) {
            return Err(TradeReviewError::OutOfRange("mfe_capture_bps"));
        }
        if self.entry_score.is_some_and(|score| score > 100) {
            return Err(TradeReviewError::OutOfRange("entry_score"));
        }
        if self.exit_score.is_some_and(|score| score > 100) {
            return Err(TradeReviewError::OutOfRange("exit_score"));
        }
        if self.reason_codes.iter().any(|code| code.trim().is_empty()) {
            return Err(TradeReviewError::Blank("reason_codes"));
        }
        if self
            .advisory_code
            .as_ref()
            .is_some_and(|code| code.trim().is_empty())
        {
            return Err(TradeReviewError::Blank("advisory_code"));
        }

        let mut narrative = vec![
            format!(
                "거래 {}({})의 {} 관찰 결과입니다.",
                self.trade_id,
                self.symbol,
                self.lane.code()
            ),
            format!(
                "현재/최종 수익률 {}bp, MFE {}bp, MAE {}bp, 되돌림 {}bp입니다.",
                self.return_bps, self.mfe_bps, self.mae_bps, self.giveback_bps
            ),
        ];
        if let Some(capture) = self.mfe_capture_bps {
            narrative.push(format!("상류 정규 MFE 포착률은 {capture}bp입니다."));
        }
        match (self.entry_score, self.exit_score) {
            (Some(entry), Some(exit)) => narrative.push(format!(
                "상류 정규 점수는 진입 {entry}/100, 청산 {exit}/100입니다."
            )),
            (Some(entry), None) => {
                narrative.push(format!("상류 정규 진입 점수는 {entry}/100입니다."));
            }
            (None, Some(exit)) => {
                narrative.push(format!("상류 정규 청산 점수는 {exit}/100입니다."));
            }
            (None, None) => {}
        }
        if !self.reason_codes.is_empty() {
            narrative.push(format!(
                "상류 정규 사유 코드는 {}입니다.",
                self.reason_codes.join(", ")
            ));
        }
        if let Some(code) = &self.advisory_code {
            narrative.push(format!("상류 정규 자문 코드는 {code}입니다."));
        }
        narrative.push(format!(
            "이 화면은 정규 사실만 투영하며 실행 권한은 {OBSERVATION_ONLY}입니다."
        ));

        Ok(TradeReview {
            trade_id: self.trade_id.clone(),
            symbol: self.symbol.clone(),
            lane: self.lane,
            return_bps: self.return_bps,
            mfe_bps: self.mfe_bps,
            mae_bps: self.mae_bps,
            giveback_bps: self.giveback_bps,
            mfe_capture_bps: self.mfe_capture_bps,
            entry_score: self.entry_score,
            exit_score: self.exit_score,
            advisory_code: self.advisory_code.clone(),
            reason_codes: self.reason_codes.clone(),
            narrative,
            execution_authority: OBSERVATION_ONLY.to_string(),
        })
    }
}

/// Aggregate canonical metrics for one independent performance book.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneSummary {
    /// Book.
    pub lane: TradeLane,
    /// Number of closed trades.
    pub closed_trades: u32,
    /// Caller-defined net return in basis points.
    pub net_return_bps: i64,
    /// Upstream win rate, 0..=10000.
    pub win_rate_bps: u16,
    /// Upstream average entry score, 0..=100.
    pub avg_entry_score: u8,
    /// Upstream average exit score, 0..=100.
    pub avg_exit_score: u8,
    /// Upstream average MFE capture, 0..=10000.
    pub avg_mfe_capture_bps: u16,
}

/// Display deltas for two books without merging their positions or PnL.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneComparison {
    /// Left book.
    pub left: TradeLane,
    /// Right book.
    pub right: TradeLane,
    /// Closed-trade count display delta.
    pub closed_trades_delta: i64,
    /// Net-return display delta.
    pub net_return_bps_delta: i64,
    /// Win-rate display delta.
    pub win_rate_bps_delta: i32,
    /// Entry-score display delta.
    pub entry_score_delta: i16,
    /// Exit-score display delta.
    pub exit_score_delta: i16,
    /// MFE-capture display delta.
    pub mfe_capture_bps_delta: i32,
}

/// Supported lifecycle phase for a lane comparison.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LaneComparisonPhase {
    /// Current observation: simulated engine trades against manual Toss trades.
    CurrentShadowVsManual,
    /// Live observation: automated live trades against manual live trades.
    LiveAutoVsManual,
}

impl LaneComparisonPhase {
    /// Stable display code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::CurrentShadowVsManual => "CURRENT_SHADOW_VS_MANUAL",
            Self::LiveAutoVsManual => "LIVE_AUTO_VS_MANUAL",
        }
    }
}

/// Human-facing comparison that preserves both independent lane summaries.
///
/// `deltas` are always `left - right`. Neither PnL nor positions are combined;
/// the original numeric summaries remain available as `left` and `right`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaneComparisonReadModel {
    /// Same-phase comparison kind.
    pub phase: LaneComparisonPhase,
    /// Stable label for the left lane.
    pub left_lane_label: String,
    /// Stable label for the right lane.
    pub right_lane_label: String,
    /// Original left-lane metrics.
    pub left: LaneSummary,
    /// Original right-lane metrics.
    pub right: LaneSummary,
    /// Numeric `left - right` display deltas.
    pub deltas: LaneComparison,
    /// Fixed projection reason codes.
    pub reason_codes: Vec<String>,
    /// Fixed Korean sentence templates populated only from the summaries.
    pub narrative: Vec<String>,
    /// Always [`OBSERVATION_ONLY`].
    pub execution_authority: String,
}

fn comparison_phase(
    left: TradeLane,
    right: TradeLane,
) -> Result<LaneComparisonPhase, TradeReviewError> {
    if left == right {
        return Err(TradeReviewError::SameLane);
    }

    match (left, right) {
        (TradeLane::Shadow, TradeLane::ManualToss) => {
            Ok(LaneComparisonPhase::CurrentShadowVsManual)
        }
        (TradeLane::AutoLive, TradeLane::ManualLive) => Ok(LaneComparisonPhase::LiveAutoVsManual),
        (TradeLane::ManualToss, TradeLane::Shadow)
        | (TradeLane::ManualLive, TradeLane::AutoLive) => Err(TradeReviewError::ReversedLanePair),
        _ => Err(TradeReviewError::UnsupportedLanePair),
    }
}

fn validate_lane_summary(summary: LaneSummary) -> Result<(), TradeReviewError> {
    if summary.win_rate_bps > 10_000 {
        return Err(TradeReviewError::OutOfRange("win_rate_bps"));
    }
    if summary.avg_entry_score > 100 {
        return Err(TradeReviewError::OutOfRange("avg_entry_score"));
    }
    if summary.avg_exit_score > 100 {
        return Err(TradeReviewError::OutOfRange("avg_exit_score"));
    }
    if summary.avg_mfe_capture_bps > 10_000 {
        return Err(TradeReviewError::OutOfRange("avg_mfe_capture_bps"));
    }
    Ok(())
}

impl LaneComparisonReadModel {
    /// Build the fixed human-facing projection for a supported lane pair.
    pub fn new(left: LaneSummary, right: LaneSummary) -> Result<Self, TradeReviewError> {
        let phase = comparison_phase(left.lane, right.lane)?;
        let deltas = left.compare(right)?;
        let left_label = left.lane.code();
        let right_label = right.lane.code();

        Ok(Self {
            phase,
            left_lane_label: left_label.to_string(),
            right_lane_label: right_label.to_string(),
            left,
            right,
            deltas,
            reason_codes: vec![
                phase.code().to_string(),
                "LANE_SUMMARIES_RETAINED".to_string(),
                "POSITIONS_PNL_NOT_MERGED".to_string(),
                OBSERVATION_ONLY.to_string(),
            ],
            narrative: vec![
                format!(
                    "{left_label} 요약: 청산 {}건, 순수익 {}bp, 승률 {}bp, 진입 점수 {}/100, 청산 점수 {}/100, MFE 회수율 {}bp.",
                    left.closed_trades,
                    left.net_return_bps,
                    left.win_rate_bps,
                    left.avg_entry_score,
                    left.avg_exit_score,
                    left.avg_mfe_capture_bps
                ),
                format!(
                    "{right_label} 요약: 청산 {}건, 순수익 {}bp, 승률 {}bp, 진입 점수 {}/100, 청산 점수 {}/100, MFE 회수율 {}bp.",
                    right.closed_trades,
                    right.net_return_bps,
                    right.win_rate_bps,
                    right.avg_entry_score,
                    right.avg_exit_score,
                    right.avg_mfe_capture_bps
                ),
                format!(
                    "{left_label} - {right_label} 표시 차이: 청산 건수 {:+}, 순수익 {:+}bp, 승률 {:+}bp, 진입 점수 {:+}, 청산 점수 {:+}, MFE 회수율 {:+}bp.",
                    deltas.closed_trades_delta,
                    deltas.net_return_bps_delta,
                    deltas.win_rate_bps_delta,
                    deltas.entry_score_delta,
                    deltas.exit_score_delta,
                    deltas.mfe_capture_bps_delta
                ),
                format!(
                    "두 lane의 요약과 손익은 합산하지 않으며 실행 권한은 {OBSERVATION_ONLY}입니다."
                ),
            ],
            execution_authority: OBSERVATION_ONLY.to_string(),
        })
    }
}

impl LaneSummary {
    /// Compute display-only deltas for one supported lifecycle phase.
    pub fn compare(self, other: Self) -> Result<LaneComparison, TradeReviewError> {
        comparison_phase(self.lane, other.lane)?;
        validate_lane_summary(self)?;
        validate_lane_summary(other)?;
        Ok(LaneComparison {
            left: self.lane,
            right: other.lane,
            closed_trades_delta: i64::from(self.closed_trades) - i64::from(other.closed_trades),
            net_return_bps_delta: self
                .net_return_bps
                .checked_sub(other.net_return_bps)
                .ok_or(TradeReviewError::Overflow)?,
            win_rate_bps_delta: i32::from(self.win_rate_bps) - i32::from(other.win_rate_bps),
            entry_score_delta: i16::from(self.avg_entry_score) - i16::from(other.avg_entry_score),
            exit_score_delta: i16::from(self.avg_exit_score) - i16::from(other.avg_exit_score),
            mfe_capture_bps_delta: i32::from(self.avg_mfe_capture_bps)
                - i32::from(other.avg_mfe_capture_bps),
        })
    }

    /// Render both original summaries and their display deltas.
    pub fn compare_for_human(
        self,
        other: Self,
    ) -> Result<LaneComparisonReadModel, TradeReviewError> {
        LaneComparisonReadModel::new(self, other)
    }
}
