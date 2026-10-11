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

use stock_position::QtyFactor;

/// One capital action as [`expected_holding`] applies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareAction {
    /// The ex-date's market-local midnight, ns: fills of orders submitted before it are
    /// in the old shares.
    pub boundary_ns: i64,
    /// New shares per old share.
    pub factor: QtyFactor,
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
}
