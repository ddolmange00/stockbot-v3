//! `relative_strength` — window ends, window returns and cap-weighted group
//! returns, against hand-computed values (`plan/UI.md` §21.1).

use std::collections::BTreeMap;

use stock_data::relative_strength::{
    GroupReturn, WindowMiss, group_return, window_ends, window_return_pct,
};

fn closes(rows: &[(&'static str, f64)]) -> BTreeMap<&'static str, f64> {
    rows.iter().copied().collect()
}

#[test]
fn a_window_is_two_fixed_sessions_on_the_axis_and_is_never_shortened() {
    let axis = ["d1", "d2", "d3", "d4", "d5"];
    assert_eq!(window_ends(&axis, 2), Some(("d3", "d5")));
    assert_eq!(window_ends(&axis, 4), Some(("d1", "d5")));
    // Five sessions cannot hold a five-session window (it needs six closes).
    assert_eq!(window_ends(&axis, 5), None);
    assert_eq!(window_ends(&axis, 0), None);
    assert_eq!(window_ends::<&str>(&[], 1), None);
}

#[test]
fn an_instrument_needs_a_close_on_both_ends() {
    let series = closes(&[("d3", 100.0), ("d4", 104.0), ("d5", 110.0)]);
    // 110 / 100 − 1 = 10 %.
    let r = window_return_pct(&series, &"d3", &"d5").unwrap();
    assert!((r - 10.0).abs() < 1e-12, "{r}");
    // A later start does not stand in for the missing one.
    assert_eq!(
        window_return_pct(&series, &"d1", &"d5"),
        Err(WindowMiss::NoStartBar)
    );
    assert_eq!(
        window_return_pct(&series, &"d3", &"d6"),
        Err(WindowMiss::NoEndBar)
    );
    let bad = closes(&[("d1", 0.0), ("d2", 5.0), ("d3", f64::NAN)]);
    assert_eq!(
        window_return_pct(&bad, &"d1", &"d2"),
        Err(WindowMiss::NonPositiveClose)
    );
    assert_eq!(
        window_return_pct(&bad, &"d2", &"d3"),
        Err(WindowMiss::NonPositiveClose)
    );
    assert_eq!(WindowMiss::NoEndBar.code(), "NO_END_BAR");
}

#[test]
fn a_group_return_is_cap_weighted_and_needs_the_member_floor() {
    // (300·10 + 100·(−2) + 600·1) / 1000 = (3000 − 200 + 600) / 1000 = 3.4 %.
    let members = [(300.0, 10.0), (100.0, -2.0), (600.0, 1.0)];
    match group_return(&members, 3) {
        GroupReturn::Measured { return_pct, used } => {
            assert!((return_pct - 3.4).abs() < 1e-12, "{return_pct}");
            assert_eq!(used, 3);
        }
        other => panic!("{other:?}"),
    }
    // Unusable members are skipped, not zeroed: without them only two remain.
    let hostile = [
        (300.0, 10.0),
        (0.0, 50.0),
        (-5.0, 50.0),
        (f64::NAN, 1.0),
        (100.0, f64::INFINITY),
        (600.0, 1.0),
    ];
    assert_eq!(group_return(&hostile, 3), GroupReturn::TooFew { used: 2 });
    let two = group_return(&hostile, 2);
    // (300·10 + 600·1) / 900 = 4 %.
    assert!((two.value().unwrap() - 4.0).abs() < 1e-12);
    assert_eq!(two.used(), 2);
    assert_eq!(group_return(&[], 0), GroupReturn::TooFew { used: 0 });
}

#[test]
fn standing_ranks_descending_with_the_sector_kernels_cut() {
    use stock_data::relative_strength::standing;
    // Ten inputs, two unranked (absent, NaN): eight ranked, cut = max(1, round(0.8)) = 1.
    let values = [
        Some(5.0),
        Some(-1.0),
        None,
        Some(9.0),
        Some(5.0),
        Some(0.0),
        Some(f64::NAN),
        Some(3.0),
        Some(-4.0),
        Some(2.0),
    ];
    let keys = ["E", "B", "X", "A", "C", "F", "N", "G", "H", "D"];
    let out = standing(&values, &keys, 0.10, 5);
    let top = out[3].unwrap();
    assert_eq!((top.rank, top.of), (1, 8));
    assert_eq!(top.percentile, Some(100.0));
    assert!(top.leading && !top.lagging);
    // A tie is broken by key: C before E.
    assert_eq!(out[4].unwrap().rank, 2);
    assert_eq!(out[0].unwrap().rank, 3);
    let bottom = out[8].unwrap();
    assert_eq!((bottom.rank, bottom.percentile), (8, Some(0.0)));
    assert!(bottom.lagging && !bottom.leading);
    assert!(out[2].is_none() && out[6].is_none(), "no value, no rank");
    // Middle members carry no mark; the percentile is (of − rank)/(of − 1).
    let mid = out[9].unwrap();
    assert_eq!(mid.rank, 5);
    assert!(!mid.leading && !mid.lagging);
    assert!((mid.percentile.unwrap() - 3.0 / 7.0 * 100.0).abs() < 1e-9);
    // A thin group is ranked but not marked; one member has no percentile.
    let thin = standing(&[Some(1.0), Some(2.0)], &["a", "b"], 0.10, 5);
    assert!(thin.iter().flatten().all(|s| !s.leading && !s.lagging));
    let one = standing(&[Some(1.0)], &["a"], 0.10, 1);
    assert_eq!(one[0].unwrap().percentile, None);
}
