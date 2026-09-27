//! Golden: `STRATEGY.md` §3-2 HIDDEN_GEM (`stock_strategy::accumulate`) —
//! each condition decided only where every open reading agrees, the grade
//! only where the unknowns cannot change it. Every expectation is worked out
//! here from the canonical sentence, never read back from the kernel.

use chrono::NaiveDate;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::{
    self, Buyback, Catalyst, Coverage, DecisionDay, Evaluation, Feed, Financials, FlowDay, Grade,
    HiddenGemInputs, Holdings, Input, Reading, Release, Verdict,
};

/// ④ as a caller with too few bars hands it in: unknown.
fn chart_unknown() -> Reading {
    Reading::new(Verdict::Unknown).note(Verdict::Unknown, "차트", "fixture: bars not read")
}

/// §3-2 ①–③ with ④ unknown (the chart has its own goldens,
/// `golden_accumulate_rulings.rs`).
fn evaluate(inputs: &HiddenGemInputs, day: DecisionDay) -> Evaluation {
    accumulate::evaluate(inputs, &chart_unknown(), day)
}

fn day(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

/// The decision date of every case (a Monday) and the trading day before it.
const D: &str = "2026-09-28";
const PREVIOUS: &str = "2026-09-25";

fn on_d() -> DecisionDay {
    DecisionDay {
        date: day(D),
        previous_session: day(PREVIOUS),
    }
}

fn eps(raw: i64) -> Option<Fixed> {
    Some(Fixed::new(raw, 0).expect("eps"))
}

/// A company that meets ① under every reading.
fn strong() -> Financials {
    Financials {
        operating_income_ttm: Some(50),
        operating_cash_flow_ttm: Some(40),
        net_income_ttm: Some(30),
        equity: Some(100),
        equity_year_ago: Some(90),
        total_liabilities: Some(60),
        cash: Some(20),
        short_term_investments: Some(5),
        interest_bearing_debt: Some(10),
        eps_quarter: eps(130),
        eps_quarter_year_ago: eps(100),
        quality: Quality::Healthy,
    }
}

fn feed<T>(from: &str, records: Vec<T>) -> Input<Feed<T>> {
    Input::Present(Feed {
        complete_from: day(from),
        complete_through: day(PREVIOUS),
        records,
        quality: Quality::Healthy,
    })
}

/// No catalyst of any kind, every feed complete for the windows.
fn quiet() -> Catalyst {
    Catalyst {
        buybacks: feed("2026-01-01", Vec::new()),
        insider: feed("2026-01-01", Vec::new()),
        flows: feed("2026-06-01", flows("2026-06-01", 85, |_| (-1, -1))),
        earnings: feed("2026-01-01", Vec::new()),
    }
}

/// `n` consecutive weekdays from `from`, each `(foreign, institution)`.
fn flows(from: &str, n: usize, net: impl Fn(usize) -> (i64, i64)) -> Vec<FlowDay> {
    let mut out = Vec::new();
    let mut date = day(from);
    while out.len() < n {
        if chrono::Datelike::weekday(&date).num_days_from_monday() < 5 {
            let (foreign, institution) = net(out.len());
            out.push(FlowDay {
                date,
                foreign,
                institution,
            });
        }
        date = date.succ_opt().expect("next");
    }
    out
}

fn inputs(financials: Financials, catalyst: Catalyst) -> HiddenGemInputs {
    HiddenGemInputs {
        financials: Input::Present(financials),
        coverage: Input::Present(Coverage {
            report_dates: vec![day("2026-08-01")],
            census: None,
            quality: Quality::Healthy,
        }),
        holdings: Input::Unsupported("no source".into()),
        catalyst,
        disclosures: Input::Missing("not produced".into()),
    }
}

// ── ① ───────────────────────────────────────────────────────────────────────

#[test]
fn quality_is_met_only_when_every_reading_agrees() {
    let d = on_d();
    assert_eq!(
        evaluate(&inputs(strong(), quiet()), d)
            .quality_condition
            .verdict,
        Verdict::Met
    );

    // A loss or a negative operating cash flow decides "not met" alone.
    for broken in [
        Financials {
            operating_income_ttm: Some(0),
            ..strong()
        },
        Financials {
            operating_cash_flow_ttm: Some(-1),
            ..strong()
        },
        // No positive equity: net debt / equity < 1 holds under no reading.
        Financials {
            equity: Some(0),
            ..strong()
        },
        // Net debt at the floor (100 - 20 - 5 = 75 ≥ 70) already reaches equity.
        Financials {
            equity: Some(70),
            interest_bearing_debt: Some(100),
            total_liabilities: Some(200),
            ..strong()
        },
    ] {
        assert_eq!(
            evaluate(&inputs(broken, quiet()), d)
                .quality_condition
                .verdict,
            Verdict::NotMet
        );
    }

    // Liabilities − cash (120 − 20 = 100) not below equity 100, while the
    // debt found (10 − 25 < 100) does not reach it: the net-debt readings
    // disagree.
    let open = Financials {
        total_liabilities: Some(120),
        ..strong()
    };
    let reading = evaluate(&inputs(open, quiet()), d).quality_condition;
    assert_eq!(reading.verdict, Verdict::Unknown);
    assert!(
        reading
            .notes
            .iter()
            .any(|n| n.starts_with("순차입금/자본 < 1"))
    );

    // An item the statements do not report is unknown, never zero.
    let unreported = Financials {
        operating_cash_flow_ttm: None,
        ..strong()
    };
    assert_eq!(
        evaluate(&inputs(unreported, quiet()), d)
            .quality_condition
            .verdict,
        Verdict::Unknown
    );
}

#[test]
fn growth_is_eps_yoy_over_a_positive_base_or_roe_on_both_denominators() {
    let d = on_d();
    let growth = |f: Financials| evaluate(&inputs(f, quiet()), d).quality_condition.verdict;
    // EPS +25 % exactly passes; ROE 30/100 = 30 %, 30/95 = 31.6 %: both hold anyway.
    assert_eq!(
        growth(Financials {
            eps_quarter: eps(125),
            ..strong()
        }),
        Verdict::Met
    );
    // EPS +24 % and ROE below 17 % on both denominators: not met.
    let weak = Financials {
        eps_quarter: eps(124),
        net_income_ttm: Some(10),
        ..strong()
    };
    assert_eq!(growth(weak.clone()), Verdict::NotMet);
    // A year-ago EPS of zero or a loss is no comparable base.
    assert_eq!(
        growth(Financials {
            eps_quarter_year_ago: eps(0),
            ..weak.clone()
        }),
        Verdict::NotMet
    );
    // ROE 17/100 = 17 % on ending equity, 17/80 = 21 % on the mean of 100 and 60:
    // both hold → met without the EPS.
    assert_eq!(
        growth(Financials {
            net_income_ttm: Some(17),
            equity_year_ago: Some(60),
            ..weak.clone()
        }),
        Verdict::Met
    );
    // ROE 17/100 on ending equity holds, 17/(100+110)/2 = 16.2 % does not:
    // the denominators disagree → unknown.
    assert_eq!(
        growth(Financials {
            net_income_ttm: Some(17),
            equity_year_ago: Some(110),
            ..weak
        }),
        Verdict::Unknown
    );
}

// ── ② ───────────────────────────────────────────────────────────────────────

#[test]
fn neglect_is_decided_not_met_by_a_report_and_never_met_without_a_census() {
    let d = on_d();
    let with = |coverage: Coverage, holdings: Input<Holdings>| {
        let mut i = inputs(strong(), quiet());
        i.coverage = Input::Present(coverage);
        i.holdings = holdings;
        evaluate(&i, d).neglect.verdict
    };
    let reports = |dates: &[&str], census: Option<&str>| Coverage {
        report_dates: dates.iter().map(|t| day(t)).collect(),
        census: census.map(|from| (day(from), day(PREVIOUS))),
        quality: Quality::Healthy,
    };
    let bottom = Input::Present(Holdings {
        bottom_half: true,
        quality: Quality::Healthy,
    });
    // A report inside the six months (2026-03-28 ..= 2026-09-27) → not met.
    assert_eq!(
        with(reports(&["2026-03-28"], None), bottom.clone()),
        Verdict::NotMet
    );
    // One before the window, or on the decision day itself, does not count.
    assert_eq!(
        with(reports(&["2026-03-27", "2026-09-28"], None), bottom.clone()),
        Verdict::Unknown
    );
    // Zero reports is "met" only from a census covering the window.
    assert_eq!(
        with(reports(&[], Some("2026-01-01")), bottom.clone()),
        Verdict::Met
    );
    assert_eq!(
        with(reports(&[], Some("2026-05-01")), bottom),
        Verdict::Unknown
    );
    // Holdings not produced: the conjunction stays unknown even with a census.
    assert_eq!(
        with(
            reports(&[], Some("2026-01-01")),
            Input::Unsupported("no institutional holdings source".into())
        ),
        Verdict::Unknown
    );
}

// ── ③ ───────────────────────────────────────────────────────────────────────

fn catalyst_with(change: impl FnOnce(&mut Catalyst)) -> Verdict {
    let mut c = quiet();
    change(&mut c);
    evaluate(&inputs(strong(), c), on_d()).catalyst.verdict
}

#[test]
fn a_quiet_complete_window_is_no_catalyst() {
    assert_eq!(catalyst_with(|_| {}), Verdict::NotMet);
    // The same window, one feed complete only from inside it: unknown.
    assert_eq!(
        catalyst_with(|c| c.insider = feed("2026-09-01", Vec::new())),
        Verdict::Unknown
    );
    // A feed the market has no source for: unknown, never "no catalyst".
    assert_eq!(
        catalyst_with(|c| c.buybacks = Input::Unsupported("no source".into())),
        Verdict::Unknown
    );
}

#[test]
fn a_buyback_counts_when_both_windows_agree_and_its_purpose_is_not_incentive() {
    let buyback = |disclosed: &str, end: Option<&str>, purpose: &str| Buyback {
        disclosed: day(disclosed),
        acquisition_end: end.map(day),
        purpose: purpose.into(),
    };
    let with = |b: Buyback| catalyst_with(|c| c.buybacks = feed("2026-01-01", vec![b]));
    // Inside 60 days (from 2026-07-30) and its acquisition period still runs.
    assert_eq!(
        with(buyback(
            "2026-08-10",
            Some("2026-11-09"),
            "주주가치 제고 및 주가안정"
        )),
        Verdict::Met
    );
    // Incentive purpose: no catalyst whatever the timing.
    assert_eq!(
        with(buyback("2026-08-10", Some("2026-11-09"), "임직원 성과보상")),
        Verdict::NotMet
    );
    // Both aims named: undecided.
    assert_eq!(
        with(buyback(
            "2026-08-10",
            Some("2026-11-09"),
            "주가안정 및 임직원 보상"
        )),
        Verdict::Unknown
    );
    // Inside 60 days, acquisition already over: the windows disagree.
    assert_eq!(
        with(buyback("2026-08-10", Some("2026-09-01"), "주가안정")),
        Verdict::Unknown
    );
    // Before 60 days, acquisition still running: they disagree again.
    assert_eq!(
        with(buyback("2026-07-01", Some("2026-09-30"), "주가안정")),
        Verdict::Unknown
    );
    // Before 60 days and over: no catalyst.
    assert_eq!(
        with(buyback("2026-07-01", Some("2026-09-20"), "주가안정")),
        Verdict::NotMet
    );
}

#[test]
fn a_flow_streak_is_met_together_not_met_below_five_on_every_side_else_unknown() {
    let with = |rows: Vec<FlowDay>| catalyst_with(|c| c.flows = feed("2026-06-01", rows));
    // Both sides buying the last five sessions before D.
    assert_eq!(
        with(flows("2026-06-01", 85, |i| if i >= 80 {
            (1, 1)
        } else {
            (-1, -1)
        })),
        Verdict::Met
    );
    // Four sessions together: every reading short of five.
    assert_eq!(
        with(flows("2026-06-01", 85, |i| if i >= 81 {
            (1, 1)
        } else {
            (-1, -1)
        })),
        Verdict::NotMet
    );
    // Foreign alone for six sessions: "either side" holds, "together" does not.
    assert_eq!(
        with(flows("2026-06-01", 85, |i| if i >= 79 {
            (1, -1)
        } else {
            (-1, -1)
        })),
        Verdict::Unknown
    );
    // Sum positive for six sessions with neither side alone: the sum reading only.
    assert_eq!(
        with(flows("2026-06-01", 85, |i| if i >= 79 {
            if i % 2 == 0 { (3, -1) } else { (-1, 3) }
        } else {
            (-1, -1)
        })),
        Verdict::Unknown
    );
    // A series that starts inside the window cannot show the absence of a streak.
    assert_eq!(
        catalyst_with(|c| c.flows = feed("2026-09-01", flows("2026-09-01", 19, |_| (-1, -1)))),
        Verdict::Unknown
    );
}

#[test]
fn insider_reports_and_earnings_releases_decide_only_their_absence() {
    assert_eq!(
        catalyst_with(|c| c.insider = feed("2026-01-01", vec![day("2026-09-01")])),
        Verdict::Unknown
    );
    // A report before the window is no insider catalyst.
    assert_eq!(
        catalyst_with(|c| c.insider = feed("2026-01-01", vec![day("2026-07-01")])),
        Verdict::NotMet
    );
    let release = |date: &str, versus: Option<core::cmp::Ordering>| Release {
        date: day(date),
        versus_estimate: versus,
    };
    // A release with no estimate stored before it, or a beat with no stated
    // threshold: unknown. A miss or an in-line print: no surprise.
    for (versus, verdict) in [
        (None, Verdict::Unknown),
        (Some(core::cmp::Ordering::Greater), Verdict::Unknown),
        (Some(core::cmp::Ordering::Less), Verdict::NotMet),
        (Some(core::cmp::Ordering::Equal), Verdict::NotMet),
    ] {
        assert_eq!(
            catalyst_with(|c| c.earnings = feed("2026-01-01", vec![release("2026-08-14", versus)])),
            verdict
        );
    }
}

// ── grade ───────────────────────────────────────────────────────────────────

#[test]
fn the_grade_is_published_only_where_the_unknowns_cannot_change_it() {
    let d = on_d();
    // ① met, ② not met (a report), ③ not met, ④ unknown: m=1, u=1 → C.
    let e = evaluate(&inputs(strong(), quiet()), d);
    assert_eq!((e.met, e.unknown), (1, 1));
    assert_eq!(e.grade, Some(Grade::C));
    assert_eq!(e.at_least_three, Some(false));
    assert_eq!(e.chart.verdict, Verdict::Unknown, "④ as handed in");

    // ③ unknown as well: m=1, u=2 → still C (at most three).
    let mut open = quiet();
    open.insider = feed("2026-01-01", vec![day("2026-09-01")]);
    let e = evaluate(&inputs(strong(), open.clone()), d);
    assert_eq!((e.met, e.unknown), (1, 2));
    assert_eq!(e.grade, None, "three could be met: C or B is not decided");
    assert_eq!(e.at_least_three, None);

    // Nothing produced at all: four unknowns, no grade.
    let nothing = HiddenGemInputs {
        financials: Input::Missing("not produced".into()),
        coverage: Input::Missing("not produced".into()),
        holdings: Input::Missing("not produced".into()),
        catalyst: Catalyst {
            buybacks: Input::Missing("not produced".into()),
            insider: Input::Missing("not produced".into()),
            flows: Input::Missing("not produced".into()),
            earnings: Input::Missing("not produced".into()),
        },
        disclosures: Input::Missing("not produced".into()),
    };
    let e = evaluate(&nothing, d);
    assert_eq!((e.met, e.unknown, e.grade), (0, 4, None));

    // ① ② ③ met (a census, bottom-half holdings, a joint streak): with ④
    // unknown the grade is A or B — none published — but "≥ 3" is decided.
    let mut met = inputs(
        strong(),
        Catalyst {
            flows: feed(
                "2026-06-01",
                flows(
                    "2026-06-01",
                    85,
                    |i| if i >= 80 { (1, 1) } else { (-1, -1) },
                ),
            ),
            ..quiet()
        },
    );
    met.coverage = Input::Present(Coverage {
        report_dates: Vec::new(),
        census: Some((day("2026-01-01"), day(PREVIOUS))),
        quality: Quality::Degraded,
    });
    met.holdings = Input::Present(Holdings {
        bottom_half: true,
        quality: Quality::Healthy,
    });
    let e = evaluate(&met, d);
    assert_eq!((e.met, e.unknown, e.grade), (3, 1, None));
    assert_eq!(e.at_least_three, Some(true));
    assert_eq!(
        e.input_quality,
        Quality::Degraded,
        "the worst input quality"
    );

    // The same three with ④ decided (대표님 확정 2026-09-27): met → A, not met → B.
    let chart = |verdict: Verdict| Reading::new(verdict).note(verdict, "차트", "fixture");
    let e = accumulate::evaluate(&met, &chart(Verdict::Met), d);
    assert_eq!((e.met, e.unknown, e.grade), (4, 0, Some(Grade::A)));
    let e = accumulate::evaluate(&met, &chart(Verdict::NotMet), d);
    assert_eq!((e.met, e.unknown, e.grade), (3, 0, Some(Grade::B)));
}
