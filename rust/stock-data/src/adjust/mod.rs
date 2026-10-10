//! Corporate-action price adjustment (DAT-13, IN-0027, `IMP-50-DATA.md` §14).
//!
//! The four layers of a corporate action stay four things:
//!
//! | layer | what | where |
//! |---|---|---|
//! | 1 raw event | the source's own terms, per source | `corporate_actions.v1` `RAW_EVENT` rows → [`action::RawAction`] |
//! | 2 adjustment factor | one price factor per action, as of one instant | [`resolve::resolve_actions`] → [`resolve::ResolvedAction`] |
//! | 3 strategy price policy | which basis a consumer reads (and, for a US break no factor explains, the fact-checked [`verdict`]) | [`view::PricePolicy`] → [`view::adjust_series`] |
//! | 4 account mutation | a holder's quantity, cost and cash | **not here** — the execution/accounting owner |
//!
//! Layer 2 is computed at read time from the layer-1 rows the view may read
//! (PIT), not stored: a factor stored once would carry one instant's knowledge
//! into every later and earlier view. Its lineage is the view's
//! [`view::AdjustedSeries::factor_revision`].
//!
//! The boundary with layer 4 is a type boundary: a [`resolve::ResolvedAction`]
//! carries a **price** factor and no holder quantity. A split's price factor
//! must never reach a position, an open order or a stop through this module —
//! those move by the account layer's own entitlement (which can differ from
//! the issuer ratio, e.g. a reduction that cancels one holder's shares), so a
//! price adjustment and a lot adjustment can never both be applied to one
//! number.
//!
//! Pure kernel: no lake, no clock. The lake reader of layer 1 and of the
//! migrated-history lineage lives in `stock-lake`.

pub mod action;
pub mod dividends;
pub mod ratio;
pub mod resolve;
pub mod verdict;
pub mod view;

pub use action::{AsOf, Cash, Knowable, RawAction, ReplayMode};
pub use dividends::{
    Agreement, DIVIDEND_RULE, DividendEvent, DividendRead, ExDateBasis, dividend_events, kr_ex_date,
};
pub use ratio::Ratio;
pub use resolve::{
    CumClose, FACT_CHECK_SOURCE, FactorStatus, RESOLVE_RULE, ResolveConfig, ResolvedAction,
    previous_session, resolve_actions,
};
pub use verdict::{BreakVerdict, BreakVerdictKind, verdicts_as_of};
pub use view::{
    AdjustedBar, AdjustedSeries, AppliedVerdict, BarBasis, BreakReport, CutReason,
    DEFAULT_EXTRA_SCALE, FlagReason, PRICE_POLICY_RULE, PriceBasis, PricePolicy, SeriesBar,
    SeriesCut, SeriesFlag, adjust_series, assign_basis, assign_basis_received, explain_breaks,
};
