//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): sector relative-strength parity
//! with `stockbot/market_data/sector_rs.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — every cap-weighted return below is worked out in a
//!    comment from the weights and returns, not copied from an implementation;
//! 2. **Python parity** — the same cross-sections were run through the Python
//!    original (`.venv/Scripts/python.exe`, 2026-09-20) and produced these exact
//!    rows, flags and float reprs;
//! 3. **adversarial** — non-finite and non-positive caps, an empty
//!    cross-section, a sector below `min_members`, a tie in RS, an unrankable
//!    cross-section and the banker's-rounding quantile cut.
//!
//! The arithmetic is `+ - * /` only, so every expectation is an exact
//! `assert_eq!`.

use stock_data::error::KernelError;
use stock_data::sector_rs::{
    SectorMemberReturn, SectorRsLookup, SectorRsParams, SectorRsSignal, cap_weighted_return,
    compute_sector_rs_map, normalize_sector_strength,
};

fn m(symbol: &str, sector: &str, cap: f64, ret: f64) -> SectorMemberReturn {
    SectorMemberReturn::new(symbol, sector, cap, ret)
}

/// The reference cross-section.
///
/// | sector | members (cap x return) | cap-weighted return |
/// |---|---|---|
/// | S1 | 100x10, 300x2, 100x6 | `(1000+600+600)/500` = **4.4** |
/// | S2 | 200x-1, 200x-3, 100x0 | `(-200-600+0)/500` = **-1.6** |
/// | S3 | 50x1, 50x1, 50x4 | `(50+50+200)/150` = **2.0** |
/// | S4 | 900x99 | 1 member — dropped from the output |
///
/// Market benchmark over **all** usable members (S4 included):
/// `90800 / 2050` = **44.292682926829265**.
fn reference_members() -> Vec<SectorMemberReturn> {
    vec![
        m("A1", "S1", 100.0, 10.0),
        m("A2", "S1", 300.0, 2.0),
        m("A3", "S1", 100.0, 6.0),
        m("B1", "S2", 200.0, -1.0),
        m("B2", "S2", 200.0, -3.0),
        m("B3", "S2", 100.0, 0.0),
        m("C1", "S3", 50.0, 1.0),
        m("C2", "S3", 50.0, 1.0),
        m("C3", "S3", 50.0, 4.0),
        m("D1", "S4", 900.0, 99.0),
    ]
}

/// `n_sectors` sectors of 3 equal-cap members each, sector `i` returning `i`%.
fn ladder(n_sectors: usize, prefix: &str) -> Vec<SectorMemberReturn> {
    let mut out = Vec::new();
    for s in 0..n_sectors {
        for k in 0..3 {
            out.push(m(
                &format!("{prefix}{s}_{k}"),
                &format!("{prefix}{s}"),
                100.0,
                s as f64,
            ));
        }
    }
    out
}

// ─────────────────────────── cap-weighted return ─────────────────────────────

/// Hand calculation: `(100·10 + 300·2)/400 = 1600/400 = 4.0`, total weight 400.
#[test]
fn cap_weighted_return_is_the_weighted_mean_and_the_total_weight() {
    let members = vec![m("A", "S", 100.0, 10.0), m("B", "S", 300.0, 2.0)];
    assert_eq!(cap_weighted_return(&members), Some((4.0, 400.0)));
}

/// A non-finite cap, a non-positive cap and a non-finite return are **skipped**,
/// never coerced to zero — so the remaining weights carry the whole average.
///
/// Hand calculation over the survivors `100x4, 100x8, 200x1`:
/// `(400 + 800 + 200)/400 = 1400/400 = 3.5`. Python printed `3.5`.
#[test]
fn cap_weighted_return_skips_unusable_members_rather_than_zeroing_them() {
    let members = vec![
        m("X1", "S1", f64::NAN, 5.0),
        m("X2", "S1", 100.0, f64::INFINITY),
        m("X3", "S1", -5.0, 5.0),
        m("X4", "S1", 100.0, 4.0),
        m("X5", "S1", 100.0, 8.0),
        m("X6", "S1", 200.0, 1.0),
    ];
    assert_eq!(cap_weighted_return(&members), Some((3.5, 400.0)));

    // Nothing usable at all: no weight, so no average exists.
    assert_eq!(cap_weighted_return(&[]), None);
    assert_eq!(cap_weighted_return(&[m("Z", "S", 0.0, 1.0)]), None);
    assert_eq!(cap_weighted_return(&[m("Z", "S", f64::NAN, 1.0)]), None);
}

// ─────────────────────────── compute_sector_rs_map ───────────────────────────

/// Python parity on [`reference_members`]: three ranked sectors, the one-member
/// sector dropped from the output while still counted in the benchmark, and the
/// leading/lagging flags at the default 0.33 quantiles.
///
/// `lead_cut = lag_cut = max(1, round(3·0.33)) = max(1, round(0.99)) = 1`, so
/// rank 1 leads, rank 3 (`3 > 3-1`) lags, and rank 2 is neither.
#[test]
fn sector_rs_map_matches_python_rows_ranks_and_flags() {
    let map = compute_sector_rs_map(&reference_members(), SectorRsParams::default());
    assert_eq!(map.len(), 3, "the 1-member sector S4 gets no output row");
    assert_eq!(
        map.signals()
            .iter()
            .map(|s| s.sector.as_str())
            .collect::<Vec<_>>(),
        ["S1", "S3", "S2"]
    );

    let market = 44.292682926829265;
    let expected: [(&str, f64, f64, usize, bool, bool); 3] = [
        ("S1", 4.4, -39.892682926829266, 1, true, false),
        ("S3", 2.0, -42.292682926829265, 2, false, false),
        ("S2", -1.6, -45.892682926829266, 3, false, true),
    ];
    for (row, (sector, sret, rs, rank, lead, lag)) in map.signals().iter().zip(expected) {
        assert_eq!(row.sector, sector);
        assert_eq!(row.cap_weighted_return_pct, sret);
        assert_eq!(row.market_return_pct, market);
        assert_eq!(row.rs_pct, rs);
        assert_eq!(row.rank, rank);
        assert_eq!(row.n_sectors, 3);
        assert_eq!(row.member_count, 3);
        assert_eq!(row.is_leading, lead);
        assert_eq!(row.is_lagging, lag);
    }

    // The benchmark includes S4, so every output RS is negative here — that
    // asymmetry is intentional (RS is versus the whole market, not the ranked
    // subset) and cannot change the ranking.
    assert!(map.signals().iter().all(|s| s.rs_pct < 0.0));
    assert_eq!(map.get("S4"), None);
    assert_eq!(map.get("nope"), None);
}

/// An empty or wholly unusable cross-section produces an empty table, not a
/// table of zeros.
#[test]
fn sector_rs_map_is_empty_on_degenerate_input() {
    let empty = compute_sector_rs_map(&[], SectorRsParams::default());
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert!(empty.signals().is_empty());

    let zero_caps = compute_sector_rs_map(&[m("Z", "S", 0.0, 1.0)], SectorRsParams::default());
    assert!(zero_caps.is_empty());

    // Every sector below `min_members` → nothing to rank, even though the
    // benchmark itself was computable.
    let one_each = vec![m("A", "S1", 100.0, 1.0), m("B", "S2", 100.0, 2.0)];
    assert!(compute_sector_rs_map(&one_each, SectorRsParams::default()).is_empty());
}

/// Below `min_sectors_for_rank` nothing is flagged, but RS is still reported —
/// the measurement survives even when the leadership call cannot be made.
///
/// Hand calculation with only S1 and S2 in the cross-section: the benchmark is
/// `(2200 - 800)/1000 = 1.4`, so `RS(S1) = 4.4 - 1.4 = 3.0` and
/// `RS(S2) = -1.6 - 1.4 = -3.0`.
#[test]
fn sector_rs_reports_strength_but_flags_nothing_when_unrankable() {
    let members = reference_members()[..6].to_vec();
    let map = compute_sector_rs_map(&members, SectorRsParams::default());
    assert_eq!(map.len(), 2);
    let s1 = map.get("S1").expect("row");
    let s2 = map.get("S2").expect("row");
    assert_eq!(s1.market_return_pct, 1.4);
    assert_eq!(s1.cap_weighted_return_pct, 4.4);
    assert_eq!(s1.rs_pct, 3.0000000000000004, "4.4 - 1.4 in binary f64");
    assert_eq!(s1.rank, 1);
    assert_eq!(s2.rs_pct, -3.0);
    assert_eq!(s2.rank, 2);
    for row in map.signals() {
        assert!(!row.is_leading);
        assert!(!row.is_lagging);
        assert_eq!(row.n_sectors, 2);
    }
    // And the strength normalisation refuses the same cross-section.
    assert_eq!(normalize_sector_strength(Some(s1)), None);
}

/// **Banker's rounding.** With 10 sectors and a 0.25 quantile the cut is
/// `round(2.5)`, which Python resolves to the *even* neighbour — 2, not 3.
/// `f64::round` would return 3 and silently widen the LEADING band by one
/// sector; Python flagged exactly `SEC9, SEC8` leading and `SEC1, SEC0` lagging.
#[test]
fn quantile_cut_uses_pythons_banker_rounding() {
    let params = SectorRsParams::new(3, 3, 0.25, 0.25).expect("valid params");
    let map = compute_sector_rs_map(&ladder(10, "SEC"), params);
    assert_eq!(map.len(), 10);

    let leading: Vec<&str> = map
        .signals()
        .iter()
        .filter(|s| s.is_leading)
        .map(|s| s.sector.as_str())
        .collect();
    let lagging: Vec<&str> = map
        .signals()
        .iter()
        .filter(|s| s.is_lagging)
        .map(|s| s.sector.as_str())
        .collect();
    assert_eq!(leading, ["SEC9", "SEC8"], "round(10·0.25) = round(2.5) = 2");
    assert_eq!(lagging, ["SEC1", "SEC0"]);
    assert_eq!(
        map.signals()
            .iter()
            .map(|s| s.sector.as_str())
            .collect::<Vec<_>>(),
        [
            "SEC9", "SEC8", "SEC7", "SEC6", "SEC5", "SEC4", "SEC3", "SEC2", "SEC1", "SEC0"
        ]
    );
}

/// LEADING and LAGGING stay mutually exclusive even when the two bands overlap.
///
/// Three sectors at 0.5/0.5: `lead_cut = lag_cut = round(1.5) = 2`, so ranks 1-2
/// lead and ranks `> 3-2 = 1` would lag — rank 2 is in both windows and must
/// come out leading only.
#[test]
fn leading_and_lagging_never_overlap() {
    let params = SectorRsParams::new(3, 3, 0.5, 0.5).expect("valid params");
    let map = compute_sector_rs_map(&ladder(3, "T"), params);
    let flags: Vec<(&str, usize, bool, bool)> = map
        .signals()
        .iter()
        .map(|s| (s.sector.as_str(), s.rank, s.is_leading, s.is_lagging))
        .collect();
    assert_eq!(
        flags,
        [
            ("T2", 1, true, false),
            ("T1", 2, true, false),
            ("T0", 3, false, true),
        ]
    );
    assert!(
        map.signals()
            .iter()
            .all(|s| !(s.is_leading && s.is_lagging))
    );
}

/// Equal RS keeps first-appearance order: Python's `sorted(reverse=True)` is
/// stable and does *not* reverse ties, so `Zed` (seen first) outranks `Alpha`.
/// A `HashMap` grouping would have made this ordering arbitrary.
#[test]
fn ties_preserve_first_appearance_order() {
    let mut members = Vec::new();
    for sector in ["Zed", "Alpha", "Mid"] {
        for k in 0..3 {
            members.push(m(&format!("{sector}{k}"), sector, 100.0, 5.0));
        }
    }
    let map = compute_sector_rs_map(&members, SectorRsParams::default());
    assert_eq!(
        map.signals()
            .iter()
            .map(|s| (s.sector.as_str(), s.rank))
            .collect::<Vec<_>>(),
        [("Zed", 1), ("Alpha", 2), ("Mid", 3)]
    );
    assert!(map.signals().iter().all(|s| s.rs_pct == 0.0));
}

/// A sector whose members are mostly unusable still ranks on what survives, and
/// its `member_count` reports the survivors, not the raw membership.
#[test]
fn unusable_members_do_not_inflate_the_member_count() {
    let members = vec![
        m("X1", "S1", f64::NAN, 5.0),
        m("X2", "S1", 100.0, f64::INFINITY),
        m("X3", "S1", -5.0, 5.0),
        m("X4", "S1", 100.0, 4.0),
        m("X5", "S1", 100.0, 8.0),
        m("X6", "S1", 200.0, 1.0),
    ];
    let map = compute_sector_rs_map(&members, SectorRsParams::default());
    let row = map.get("S1").expect("row");
    assert_eq!(row.member_count, 3, "6 listed, 3 usable");
    assert_eq!(row.cap_weighted_return_pct, 3.5);
    assert_eq!(row.market_return_pct, 3.5);
    assert_eq!(row.rs_pct, 0.0);
    assert_eq!(row.n_sectors, 1);
    assert!(!row.is_leading && !row.is_lagging, "1 sector is unrankable");
}

// ───────────────────────────── SectorRsParams ────────────────────────────────

/// The Python `__post_init__` refusals, at and outside the open interval.
#[test]
fn params_refuse_the_python_value_errors() {
    for (lead, lag) in [
        (0.0, 0.33),
        (1.0, 0.33),
        (-0.1, 0.3),
        (f64::NAN, 0.3),
        (f64::INFINITY, 0.3),
    ] {
        assert!(matches!(
            SectorRsParams::new(3, 3, lead, lag),
            Err(KernelError::InvalidParameter {
                name: "leading_quantile",
                ..
            })
        ));
    }
    assert!(matches!(
        SectorRsParams::new(3, 3, 0.33, 0.0),
        Err(KernelError::InvalidParameter {
            name: "lagging_quantile",
            ..
        })
    ));
    // Configs that would routinely overlap are rejected at the boundary too.
    assert!(SectorRsParams::new(3, 3, 0.6, 0.6).is_err());
    assert!(SectorRsParams::new(3, 3, 0.5, 0.5).is_ok());

    let d = SectorRsParams::default();
    assert_eq!(d.min_members(), 3);
    assert_eq!(d.min_sectors_for_rank(), 3);
    assert_eq!(d.leading_quantile(), 0.33);
    assert_eq!(d.lagging_quantile(), 0.33);
}

// ───────────────────────────── SectorRsLookup ────────────────────────────────

/// Symbol → its sector's row; an unknown symbol and a symbol whose sector was
/// dropped both answer `None` rather than a neutral row.
#[test]
fn lookup_resolves_symbols_and_is_honest_about_misses() {
    let members = reference_members();
    let lookup = SectorRsLookup::new(&members, SectorRsParams::default());
    assert_eq!(
        lookup.get_sector_rs("A1").map(|s| s.sector.as_str()),
        Some("S1")
    );
    assert_eq!(lookup.get_sector_rs("C3").map(|s| s.rank), Some(2));
    assert_eq!(
        lookup.get_sector_rs("D1"),
        None,
        "S4 was dropped for having one member"
    );
    assert_eq!(lookup.get_sector_rs("ZZ"), None);
    assert_eq!(
        lookup
            .sector_signals()
            .iter()
            .map(|s| s.sector.as_str())
            .collect::<Vec<_>>(),
        ["S1", "S3", "S2"]
    );
    assert_eq!(lookup.map().len(), 3);
}

/// A repeated symbol keeps its **last** sector, matching the Python dict
/// comprehension that built `_by_symbol`.
#[test]
fn lookup_lets_a_repeated_symbol_take_its_last_sector() {
    let mut members = reference_members();
    members.push(m("A1", "S2", 100.0, 1.0));
    let lookup = SectorRsLookup::new(&members, SectorRsParams::default());
    assert_eq!(
        lookup.get_sector_rs("A1").map(|s| s.sector.as_str()),
        Some("S2")
    );
}

// ────────────────────── normalize_sector_strength ────────────────────────────

/// `strength = 1 - 2·(rank-1)/(n-1)`: rank 1 → `+1`, the middle → `0`, rank n →
/// `-1`. Python printed `[1.0, 0.0, -1.0]` for the reference cross-section and
/// `-0.5` for rank 4 of 5.
#[test]
fn strength_maps_rank_linearly_onto_plus_minus_one() {
    let map = compute_sector_rs_map(&reference_members(), SectorRsParams::default());
    let got: Vec<Option<f64>> = map
        .signals()
        .iter()
        .map(|s| normalize_sector_strength(Some(s)))
        .collect();
    assert_eq!(got, [Some(1.0), Some(0.0), Some(-1.0)]);

    assert_eq!(normalize_sector_strength(Some(&row(5, 4))), Some(-0.5));
    assert_eq!(normalize_sector_strength(Some(&row(5, 1))), Some(1.0));
    assert_eq!(normalize_sector_strength(Some(&row(5, 5))), Some(-1.0));
}

/// Below the **default** `min_sectors_for_rank`, and outside `1..=n`, the
/// strength is `None` — the same floor that gates `is_leading`/`is_lagging`, so
/// a sector cannot collect full ±1 strength in a cross-section too small to flag
/// it.
#[test]
fn strength_is_none_below_the_rank_floor_and_outside_the_rank_range() {
    assert_eq!(normalize_sector_strength(None), None);
    assert_eq!(normalize_sector_strength(Some(&row(2, 1))), None);
    assert_eq!(normalize_sector_strength(Some(&row(1, 1))), None);
    assert_eq!(normalize_sector_strength(Some(&row(3, 0))), None);
    assert_eq!(normalize_sector_strength(Some(&row(3, 4))), None);
    assert_eq!(normalize_sector_strength(Some(&row(3, 3))), Some(-1.0));
}

/// A hand-built row, for the boundaries `compute_sector_rs_map` cannot produce.
fn row(n_sectors: usize, rank: usize) -> SectorRsSignal {
    SectorRsSignal {
        sector: "S".to_string(),
        cap_weighted_return_pct: 1.0,
        market_return_pct: 0.0,
        rs_pct: 1.0,
        rank,
        n_sectors,
        member_count: 3,
        is_leading: false,
        is_lagging: false,
    }
}
