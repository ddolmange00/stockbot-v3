//! The holding a broker shows across capital actions (`plan/LIVE.md` LIVE-12) — the one
//! rule both books apply, so they agree by construction.
//!
//! A split, reverse split or bonus issue changes the shares an account holds at the
//! first session on the new basis: the broker's holding becomes `floor(held × q)`, the
//! fraction paid as cash in lieu, and every later trade is in the new shares. The
//! runtime's lot book re-bases its lots by the same factor
//! ([`crate::LotLedger::apply_corporate_action`], refusing a split the lots cannot
//! attribute); execd, which keeps no lot book, recomputes the holding a broker must
//! show from its orders' fills with [`expected_holding`]. Both read the action from the
//! same committed ledger row.
//!
//! A fill belongs to the side of an action its order traded on: before the ex-date's
//! market-local midnight, in the old shares; from it on, in the new. The runner's orders
//! are DAY orders (one session each), so an order's submission instant decides it.
//!
//! When an account's holding takes the action is its venue's: [`CaSettlementProfile`]
//! (readiness follow-up ⑥). The Shadow book takes every action at the ex-date; the 2026
//! KIS paper contest takes a split, reverse split or capital reduction the session
//! before, and execd places the action's boundary there for a paper account.

use stock_domain::canonical::CorporateActionKind;
use stock_position::QtyFactor;

/// One capital action as [`expected_holding`] applies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareAction {
    /// When the account's holding takes the action, ns — the ex-date's market-local
    /// midnight, or the one its venue's [`CaSettlementProfile`] names: fills of orders
    /// submitted before it are in the old shares.
    pub boundary_ns: i64,
    /// New shares per old share.
    pub factor: QtyFactor,
}

/// When an account's holding takes a share-moving capital action — its venue's
/// settlement profile (readiness follow-up ⑥,
/// `docs/research/2026-10-11-readiness-followups-design.md`): a named profile in code,
/// pinned by test, never a free configuration table. Execd places each action's
/// [`ShareAction::boundary_ns`] by it; the runtime's lot book re-bases at the ex-date
/// whatever the profile, as the market's prices move there on every venue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaSettlementProfile {
    /// The Shadow ledger: the holding takes every share action at the first session on
    /// the new basis (the ex-date).
    ShadowBook,
    /// 한투모투배틀 AI리그 2026 (KIS 모의투자, 2a runbook §9 ③): a split, reverse split or
    /// capital reduction moves the holding on the business day before trading opens on
    /// the new basis (매매개시일 전영업일). Bonus and rights issues and dividends are
    /// settled in cash — the bonus shares never arrive. That half needs the lot ledger's
    /// generation 22 (6a-2) and is not applied yet: a bonus issue still counts at its
    /// ex-date here, and a paper account diverges on it as `CA_NOT_YET_REBASED`.
    KisPaperContest2026,
}

/// When a holding takes an action ([`CaSettlementProfile::quantity_settles`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuantitySettlement {
    /// At the ex-date's market-local midnight.
    ExDate,
    /// At the market-local midnight of the last open day before the ex-date, on the
    /// venue's calendar.
    PriorSession,
}

impl CaSettlementProfile {
    /// The stable code a finding names the profile by.
    pub const fn code(self) -> &'static str {
        match self {
            CaSettlementProfile::ShadowBook => "SHADOW_BOOK",
            CaSettlementProfile::KisPaperContest2026 => "KIS_PAPER_CONTEST_2026",
        }
    }

    /// When the holding takes an action of `kind` (a kind that moves no shares answers
    /// [`QuantitySettlement::ExDate`]; nothing applies it).
    pub fn quantity_settles(self, kind: CorporateActionKind) -> QuantitySettlement {
        match (self, kind) {
            (
                CaSettlementProfile::KisPaperContest2026,
                CorporateActionKind::Split
                | CorporateActionKind::ReverseSplit
                | CorporateActionKind::CapitalReduction,
            ) => QuantitySettlement::PriorSession,
            _ => QuantitySettlement::ExDate,
        }
    }
}

/// Why [`expected_holding`] cannot answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HoldingError {
    /// The arithmetic left `i64`.
    #[error("the expected holding overflows")]
    Overflow,
}

/// The holding a broker shows after `fills` (`(order instant ns, signed shares)`: buys
/// positive, sells negative, each in the shares of its order's day) and the capital
/// `actions` among them: walking the actions by boundary, the fills before each are
/// summed, the running holding becomes `floor(holding × q)`, and the fills after the last
/// are added. With no action it is the plain signed sum.
pub fn expected_holding(
    fills: &[(i64, i64)],
    actions: &[ShareAction],
) -> Result<i64, HoldingError> {
    let mut actions = actions.to_vec();
    actions.sort_by_key(|action| action.boundary_ns);
    let mut fills = fills.to_vec();
    fills.sort_by_key(|(at, _)| *at);
    let mut held: i64 = 0;
    let mut next = 0;
    for action in &actions {
        while let Some((at, qty)) = fills.get(next) {
            if *at >= action.boundary_ns {
                break;
            }
            held = held.checked_add(*qty).ok_or(HoldingError::Overflow)?;
            next += 1;
        }
        let (kept, _) = action
            .factor
            .shares(held)
            .map_err(|_| HoldingError::Overflow)?;
        held = kept;
    }
    for (_, qty) in &fills[next..] {
        held = held.checked_add(*qty).ok_or(HoldingError::Overflow)?;
    }
    Ok(held)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(boundary_ns: i64, num: i64, den: i64) -> ShareAction {
        ShareAction {
            boundary_ns,
            factor: QtyFactor::new(num, den).unwrap(),
        }
    }

    #[test]
    fn no_action_is_the_signed_sum() {
        assert_eq!(expected_holding(&[(1, 10), (2, -4)], &[]), Ok(6));
    }

    /// 10 bought, a 2:1 split, 5 more bought in the new shares: 25.
    #[test]
    fn fills_before_the_boundary_are_rebased_and_later_ones_added() {
        assert_eq!(
            expected_holding(&[(1, 10), (20, 5)], &[action(10, 2, 1)]),
            Ok(25)
        );
    }

    /// Two 3-share buys at 1:2: the account keeps floor(6 / 2) = 3 (the lots' per-lot
    /// floors would keep 2 — the case the lot book refuses).
    #[test]
    fn the_account_floors_once() {
        assert_eq!(
            expected_holding(&[(1, 3), (2, 3)], &[action(10, 1, 2)]),
            Ok(3)
        );
    }

    /// Two actions chain in boundary order, whatever order they are given in: 7 bought,
    /// 1:2 (3), 2 bought (5), 3:1 (15), 1 sold (14).
    #[test]
    fn actions_chain_by_boundary() {
        assert_eq!(
            expected_holding(
                &[(1, 7), (15, 2), (25, -1)],
                &[action(20, 3, 1), action(10, 1, 2)]
            ),
            Ok(14)
        );
    }

    /// The profile table (design ⑥), every kind stated: the Shadow book takes each at its
    /// ex-date; the 2026 paper contest takes a split, reverse split or capital reduction
    /// the session before. Its bonus issue stays at the ex-date until the lot ledger's
    /// generation 22 (6a-2) settles it in cash — the residual this pins.
    #[test]
    fn the_settlement_profile_table() {
        use CorporateActionKind as K;
        use QuantitySettlement::{ExDate, PriorSession};
        let paper = [
            (K::Split, PriorSession),
            (K::ReverseSplit, PriorSession),
            (K::CapitalReduction, PriorSession),
            (K::BonusIssue, ExDate),
            (K::Dividend, ExDate),
            (K::Rights, ExDate),
            (K::Merger, ExDate),
            (K::Rename, ExDate),
            (K::Delist, ExDate),
            (K::Spinoff, ExDate),
        ];
        assert_eq!(paper.len(), K::ALL.len(), "every kind is stated");
        for kind in K::ALL {
            let (_, settles) = paper
                .iter()
                .find(|(stated, _)| *stated == kind)
                .unwrap_or_else(|| panic!("{kind:?} is not in the table"));
            assert_eq!(
                CaSettlementProfile::KisPaperContest2026.quantity_settles(kind),
                *settles,
                "{kind:?}"
            );
            assert_eq!(
                CaSettlementProfile::ShadowBook.quantity_settles(kind),
                ExDate,
                "{kind:?}"
            );
        }
        assert_eq!(CaSettlementProfile::ShadowBook.code(), "SHADOW_BOOK");
        assert_eq!(
            CaSettlementProfile::KisPaperContest2026.code(),
            "KIS_PAPER_CONTEST_2026"
        );
    }
}
