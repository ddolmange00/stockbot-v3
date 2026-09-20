//! Feature value semantics (IN-0012 P1-3).
//!
//! Storing every feature as one nullable `f64` puts moving averages, ATR and
//! price-distance values into binary floating point, where live and replay can
//! round differently and the drift reaches an order price. The kind therefore
//! travels with the row, and price-like kinds use the integer `value_raw` /
//! `value_scale` pair from [`crate::numeric::Fixed`] instead of `value`.
//!
//! The `feature_id -> kind` registry and its compile-time type check belong to
//! the strategy compiler (S8 C); this crate only fixes the vocabulary and the
//! column layout ([`crate::arrow_schema::features_schema`]).

code_enum! {
    /// What a feature value means, and therefore how it is stored.
    pub enum FeatureValueKind {
        /// Dimensionless ratio (RVOL, percent change). `value`.
        Ratio => "RATIO",
        /// Statistic (z-score, correlation, rank). `value`.
        Stat => "STAT",
        /// Probability in `[0, 1]`. `value`.
        Prob => "PROB",
        /// Price in integer ticks. `value_raw` + `value_scale`.
        Price => "PRICE",
        /// Money in integer minor units. `value_raw` + `value_scale`.
        Money => "MONEY",
        /// Quantity in integer units. `value_raw` + `value_scale`.
        Qty => "QTY",
    }
}

impl FeatureValueKind {
    /// Whether this kind is stored as `value_raw`/`value_scale` rather than `value`.
    ///
    /// The three integer kinds are exactly the ones that can reach an order
    /// price, a stop distance or a loss amount.
    pub const fn is_fixed_point(self) -> bool {
        matches!(
            self,
            FeatureValueKind::Price | FeatureValueKind::Money | FeatureValueKind::Qty
        )
    }
}
