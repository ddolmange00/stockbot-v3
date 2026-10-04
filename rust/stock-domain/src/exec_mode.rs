//! Execution authority mode (`STRATEGY.md` §14).
//!
//! The mode is a runtime-profile property, not something a strategy may pick.
//!
//! The variants carry no order. "At least `LIMITED_LIVE`" is not a question
//! this type answers, because `PAPER` — which sends real orders to a broker's
//! simulated venue with no real money — is neither more nor less than a live
//! mode: it is beside them. Ask [`ExecutionMode::is_real_money`] or
//! [`ExecutionMode::submits_to_broker`] instead.

code_enum! {
    /// How far an execution path is allowed to go.
    pub enum ExecutionMode {
        /// Historical replay; no broker at all.
        Replay => "REPLAY",
        /// Live data, zero orders, counterfactual fills.
        Shadow => "SHADOW",
        /// Live data, real order path exercised but not submitted.
        LiveDryRun => "LIVE_DRY_RUN",
        /// Real orders under a restricted budget.
        LimitedLive => "LIMITED_LIVE",
        /// Full live trading.
        ProductionLive => "PRODUCTION_LIVE",
        /// Orders really sent to a broker's simulated (모의투자) venue; zero real
        /// money (owner approval 2026-10-04, KIS paper account).
        ///
        /// Gated by its own paper-venue authority (`KIS_PAPER_SUBMIT` and an
        /// approver, bound to one paper account), **not** by the live lock
        /// `ENABLE_TRADING` ∧ `CONFIRM_LIVE_TRADING` ∧ approver. Neither unlocks
        /// the other: live approval does not authorize a paper submit and a
        /// paper authority does not authorize a live one.
        Paper => "PAPER",
    }
}

impl ExecutionMode {
    /// Whether an order in this mode moves real money at a real account — the
    /// modes the live lock (`ENABLE_TRADING` ∧ `CONFIRM_LIVE_TRADING` ∧
    /// approver) governs. [`ExecutionMode::Paper`] is not one of them.
    pub const fn is_real_money(self) -> bool {
        matches!(
            self,
            ExecutionMode::LimitedLive | ExecutionMode::ProductionLive
        )
    }

    /// Whether an order in this mode leaves the process for a broker at all —
    /// the paper venue or a live one. Everything else is a counterfactual.
    pub const fn submits_to_broker(self) -> bool {
        matches!(
            self,
            ExecutionMode::Paper | ExecutionMode::LimitedLive | ExecutionMode::ProductionLive
        )
    }
}

#[cfg(test)]
mod tests {
    use super::ExecutionMode;

    #[test]
    fn paper_submits_but_is_not_real_money() {
        assert!(ExecutionMode::Paper.submits_to_broker());
        assert!(!ExecutionMode::Paper.is_real_money());
        let real: Vec<_> = ExecutionMode::ALL
            .into_iter()
            .filter(|mode| mode.is_real_money())
            .collect();
        assert_eq!(
            real,
            [ExecutionMode::LimitedLive, ExecutionMode::ProductionLive]
        );
        for mode in [
            ExecutionMode::Replay,
            ExecutionMode::Shadow,
            ExecutionMode::LiveDryRun,
        ] {
            assert!(!mode.submits_to_broker(), "{mode}");
            assert!(!mode.is_real_money(), "{mode}");
        }
        // Every real-money mode submits; the converse is exactly Paper.
        for mode in ExecutionMode::ALL {
            assert_eq!(
                mode.submits_to_broker(),
                mode.is_real_money() || mode == ExecutionMode::Paper,
                "{mode}"
            );
        }
    }
}
