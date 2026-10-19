//! Golden: exchange tick grids (S8 B, `plan/impl/IMP-20-KERNEL.md`).
//!
//! Every expectation below was produced by running the Python original
//! (`stockbot/markets/kr/kr_tick.py`, `stockbot/markets/us/us_tick.py`) on the
//! same input, so this file is the parity pin, not a restatement of the code.
//!
//! One expectation in the work order was corrected against that run: `$0.9999`
//! rounded **up** at scale 4 stays `$0.9999`, because it is already on the
//! sub-penny grid (`round_to_us_tick(0.9999, "up") -> 0.9999`). The crossing case
//! is `$0.99995`, which needs scale 5 to exist at all and rounds up to `$1.00000`.

use stock_data::error::KernelError;
use stock_data::tick::{is_tick_aligned, round_to_market_tick, tick_bands, tick_size};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, RoundMode};

fn price(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("scale is in contract")
}

fn kr_tick(raw: i64, scale: u8) -> i64 {
    tick_size(MarketId::Kr, price(raw, scale))
        .expect("positive price")
        .raw()
}

fn us_tick(raw: i64, scale: u8) -> i64 {
    tick_size(MarketId::Us, price(raw, scale))
        .expect("positive price")
        .raw()
}

fn kr_round(raw: i64, scale: u8, mode: RoundMode) -> i64 {
    round_to_market_tick(MarketId::Kr, price(raw, scale), mode)
        .expect("positive price")
        .raw()
}

fn us_round(raw: i64, scale: u8, mode: RoundMode) -> i64 {
    round_to_market_tick(MarketId::Us, price(raw, scale), mode)
        .expect("positive price")
        .raw()
}

// --- KR: bands -------------------------------------------------------------

/// Boundary: every band edge, on both sides. Bands are lower-inclusive, so
/// 2,000 KRW already pays the 5 KRW tick.
#[test]
fn kr_band_edges_are_lower_inclusive() {
    let expected = [
        (1_999, 1),
        (2_000, 5),
        (4_999, 5),
        (5_000, 10),
        (19_999, 10),
        (20_000, 50),
        (49_999, 50),
        (50_000, 100),
        (199_999, 100),
        (200_000, 500),
        (499_999, 500),
        (500_000, 1_000),
    ];
    for (won, tick) in expected {
        assert_eq!(kr_tick(won, 0), tick, "KR tick at {won} KRW");
    }
}

/// Happy path: the tick comes back at the scale of the price it was asked about,
/// so it can go straight into `Fixed::round_to_tick`.
#[test]
fn kr_tick_is_expressed_at_the_price_scale() {
    assert_eq!(kr_tick(71_500, 0), 100);
    assert_eq!(kr_tick(7_150_000, 2), 10_000);
    assert_eq!(
        tick_size(MarketId::Kr, price(7_150_000, 2))
            .expect("positive")
            .scale(),
        2
    );
}

// --- KR: rounding ----------------------------------------------------------

/// Boundary: rounding up out of the 10 KRW band lands on 20,000, which is a
/// valid quote on the 50 KRW band above it (every edge is a common multiple).
#[test]
fn kr_rounding_crosses_a_band_edge_onto_a_valid_quote() {
    assert_eq!(kr_round(19_998, 0, RoundMode::Up), 20_000);
    assert_eq!(kr_round(19_998, 0, RoundMode::Down), 19_990);
    assert_eq!(kr_round(19_998, 0, RoundMode::Nearest), 20_000);
    assert!(is_tick_aligned(MarketId::Kr, price(20_000, 0)).expect("positive"));
}

/// Boundary: an exact half goes up, matching Python's `floor(q + 0.5)` — the
/// deliberate escape from banker's rounding.
#[test]
fn kr_nearest_breaks_an_exact_half_upward() {
    assert_eq!(kr_round(12_345, 0, RoundMode::Nearest), 12_350);
    assert_eq!(kr_round(12_344, 0, RoundMode::Nearest), 12_340);
    assert_eq!(kr_round(12_345, 0, RoundMode::Down), 12_340);
    assert_eq!(kr_round(12_345, 0, RoundMode::Up), 12_350);
    // Same price at scale 2: the half is 50/10_000 of a tick away, same verdict.
    assert_eq!(kr_round(1_234_500, 2, RoundMode::Nearest), 1_235_000);
}

/// Happy path: an already-aligned price is returned untouched by every mode.
#[test]
fn kr_aligned_price_is_a_no_op() {
    for mode in [RoundMode::Down, RoundMode::Up, RoundMode::Nearest] {
        assert_eq!(kr_round(71_500, 0, mode), 71_500);
        assert_eq!(kr_round(7_150_000, 2, mode), 7_150_000);
    }
}

// --- KR: alignment ---------------------------------------------------------

#[test]
fn kr_alignment_rejects_sub_won_digits() {
    assert!(is_tick_aligned(MarketId::Kr, price(2_000, 0)).expect("positive"));
    assert!(!is_tick_aligned(MarketId::Kr, price(4_999, 0)).expect("positive"));
    assert!(is_tick_aligned(MarketId::Kr, price(7_150_000, 2)).expect("positive"));
    // 71,500.50 KRW: the smallest KR tick is 1 KRW, so the half-won loses.
    assert!(!is_tick_aligned(MarketId::Kr, price(7_150_050, 2)).expect("positive"));
}

// --- KR: malformed ---------------------------------------------------------

/// Malformed: a non-positive price has no band. Python's `is_kr_tick_aligned`
/// answers `False` here; on the order path that reads as "round it", so this port
/// refuses instead (module docs).
#[test]
fn kr_refuses_a_non_positive_price() {
    for raw in [0, -1, -71_500] {
        assert!(matches!(
            tick_size(MarketId::Kr, price(raw, 0)),
            Err(KernelError::InvalidParameter { name: "price", .. })
        ));
        assert!(matches!(
            round_to_market_tick(MarketId::Kr, price(raw, 0), RoundMode::Nearest),
            Err(KernelError::InvalidParameter { name: "price", .. })
        ));
        assert!(matches!(
            is_tick_aligned(MarketId::Kr, price(raw, 0)),
            Err(KernelError::InvalidParameter { name: "price", .. })
        ));
    }
}

// --- US: bands -------------------------------------------------------------

/// Boundary: Rule 612's single edge at `$1.00`, lower-inclusive, selected by the
/// **input** price.
#[test]
fn us_band_edge_is_lower_inclusive_at_one_dollar() {
    assert_eq!(us_tick(9_999, 4), 1); // $0.9999 -> $0.0001 grid
    assert_eq!(us_tick(10_000, 4), 100); // $1.0000 -> $0.01 grid
    assert_eq!(us_tick(1_500_300, 4), 100); // $150.03 -> $0.01 grid
    assert_eq!(us_tick(5_000, 4), 1); // $0.5000 -> $0.0001 grid
}

/// Happy path: `$150.03` is already on the penny grid, so no mode moves it.
#[test]
fn us_penny_aligned_price_is_a_no_op() {
    for mode in [RoundMode::Down, RoundMode::Up, RoundMode::Nearest] {
        assert_eq!(us_round(1_500_300, 4, mode), 1_500_300);
    }
    assert!(is_tick_aligned(MarketId::Us, price(1_500_300, 4)).expect("positive"));
}

/// Boundary: rounding up from the sub-penny grid stops at `$1.00000`, a valid
/// point on **both** grids, and never jumps onto the penny grid above it.
#[test]
fn us_sub_penny_rounds_up_to_the_shared_boundary() {
    assert_eq!(us_round(9_999, 4, RoundMode::Up), 9_999); // already aligned
    assert_eq!(us_round(99_995, 5, RoundMode::Up), 100_000); // $0.99995 -> $1.00000
    assert_eq!(us_round(99_995, 5, RoundMode::Nearest), 100_000); // half-up
    assert_eq!(us_round(99_995, 5, RoundMode::Down), 99_990); // $0.99990
    assert_eq!(us_round(50_005, 5, RoundMode::Nearest), 50_010); // $0.50005 -> $0.5001
}

/// Boundary: half-up on the penny grid, verified against Python's ROUND_HALF_UP.
#[test]
fn us_nearest_breaks_an_exact_half_upward() {
    assert_eq!(us_round(150_035, 3, RoundMode::Nearest), 150_040);
    assert_eq!(us_round(150_034, 3, RoundMode::Nearest), 150_030);
    assert_eq!(us_round(150_034, 3, RoundMode::Down), 150_030);
    assert_eq!(us_round(150_034, 3, RoundMode::Up), 150_040);
}

// --- US: malformed ---------------------------------------------------------

/// Malformed: a scale that cannot express the band's tick. Python hides this
/// because it computes in `Decimal(str(price))` and returns a float; here the
/// price carries its own scale, and inventing a digit is refused.
#[test]
fn us_refuses_a_scale_that_cannot_hold_the_tick() {
    // $150 at scale 0 sits on the $0.01 grid it cannot represent.
    assert!(matches!(
        tick_size(MarketId::Us, price(150, 0)),
        Err(KernelError::InvalidParameter { name: "price", .. })
    ));
    assert!(matches!(
        tick_size(MarketId::Us, price(1_503, 1)),
        Err(KernelError::InvalidParameter { name: "price", .. })
    ));
    // $0.50 at scale 2 sits on the $0.0001 grid it cannot represent.
    assert!(matches!(
        tick_size(MarketId::Us, price(50, 2)),
        Err(KernelError::InvalidParameter { name: "price", .. })
    ));
    // Scale 2 is enough at and above $1.00.
    assert_eq!(us_tick(15_003, 2), 1);
}

#[test]
fn us_refuses_a_non_positive_price() {
    for raw in [0, -1, -1_500_300] {
        assert!(matches!(
            tick_size(MarketId::Us, price(raw, 4)),
            Err(KernelError::InvalidParameter { name: "price", .. })
        ));
        assert!(matches!(
            is_tick_aligned(MarketId::Us, price(raw, 4)),
            Err(KernelError::InvalidParameter { name: "price", .. })
        ));
    }
}

/// The table the desk's price steppers read (owner ticket design 2026-10-19): the same bands
/// `tick_size` reads, lowest first at the market's price scale, each band's step what
/// `tick_size` gives at its lower bound.
#[test]
fn the_tick_table_is_the_grid_tick_size_reads() {
    let kr: Vec<(i64, i64)> = tick_bands(MarketId::Kr)
        .expect("KR table")
        .iter()
        .map(|band| (band.from.raw(), band.step.raw()))
        .collect();
    assert_eq!(
        kr,
        vec![
            (0, 1),
            (2_000, 5),
            (5_000, 10),
            (20_000, 50),
            (50_000, 100),
            (200_000, 500),
            (500_000, 1_000),
        ]
    );
    let us: Vec<(i64, u8, i64)> = tick_bands(MarketId::Us)
        .expect("US table")
        .iter()
        .map(|band| (band.from.raw(), band.from.scale(), band.step.raw()))
        .collect();
    assert_eq!(us, vec![(0, 4, 1), (10_000, 4, 100)]);
    for (market, scale) in [(MarketId::Kr, 0), (MarketId::Us, 4)] {
        for band in tick_bands(market).expect("table") {
            if band.from.raw() > 0 {
                assert_eq!(
                    tick_size(market, price(band.from.raw(), scale))
                        .expect("positive")
                        .raw(),
                    band.step.raw(),
                    "{market:?} from {}",
                    band.from.raw()
                );
            }
        }
    }
}
