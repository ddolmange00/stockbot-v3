//! Golden: `STRATEGY.md` §3-2 HIDDEN_GEM (`stock_strategy::accumulate`) —
//! each condition under the definitions decided on 2026-10-21 (정민님 위임
//! 결정, the kernel's module doc), an input that is not there named per
//! instrument, and the grade only where the unknowns cannot change it. Every
//! expectation is worked out here from the definition, never read back from
//! the kernel.

use chrono::NaiveDate;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::{
    self, Buyback, Catalyst, Coverage, DecisionDay, Evaluation, Feed, Financials, FlowDay, Grade,
    HiddenGemInputs, Input, Reading, Release, Turnover, Verdict,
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

/// A company that meets ①: net debt 10 + 5 − 20 − 5 = −10 < equity 100, EPS
/// +30 %, ROE 30 / ((100 + 90) / 2) = 31.6 %.
fn strong() -> Financials {
    Financials {
        operating_income_ttm: Some(50),
        operating_cash_flow_ttm: Some(40),
        net_income_ttm: Some(30),
        net_income_owners_ttm: Some(30),
        equity: Some(100),
        equity_year_ago: Some(90),
        equity_owners: Some(100),
        equity_owners_year_ago: Some(90),
        total_liabilities: Some(60),
        cash: Some(20),
        short_term_investments: Some(5),
        interest_bearing_debt: Some(10),
        lease_liabilities: Some(5),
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
/// From 2026-06-01 the 85th is 2026-09-25 (`PREVIOUS`); the window's first
/// day 2026-07-30 is index 43.
fn flows(from: &str, n: usize, net: impl Fn(usize) -> (i64, i64)) -> Vec<FlowDay> {
    let mut out = Vec::new();
    let mut date = day(from);
    while out.len() < n {
        if chrono::Datelike::weekday(&date).num_days_from_monday() < 5 {
            let (foreign, institution) = net(out.len());
            // Price 1,000 and a 20-session average traded value of 100,000: one
            // share bought is exactly the 1 % amount floor (module doc).
            out.push(FlowDay {
                date,
                foreign,
                institution,
                foreign_value: Some(foreign * 1_000),
                institution_value: Some(institution * 1_000),
                avg_traded_value_20d: Some(100_000),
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
        turnover: Input::Unsupported("no source".into()),
        catalyst,
        disclosures: Input::Missing("not produced".into()),
    }
}

/// Whether a note of `part` names `needle`.
fn noted(reading: &Reading, part: &str, needle: &str) -> bool {
    reading
        .notes
        .iter()
        .any(|n| n.starts_with(part) && n.contains(needle))
}

// ── ① ───────────────────────────────────────────────────────────────────────

#[test]
fn net_debt_counts_lease_liabilities_and_nets_cash_and_short_term_instruments() {
    let d = on_d();
    let quality = |f: Financials| evaluate(&inputs(f, quiet()), d).quality_condition;
    assert_eq!(quality(strong()).verdict, Verdict::Met);

    for broken in [
        Financials {
            operating_income_ttm: Some(0),
            ..strong()
        },
        Financials {
            operating_cash_flow_ttm: Some(-1),
            ..strong()
        },
        // No positive equity: a ratio over it is not "< 1".
        Financials {
            equity: Some(0),
            ..strong()
        },
        // 80 + 20 − 20 − 5 = 75 ≥ 70: the lease decides it (75 − 20 = 55 would pass).
        Financials {
            equity: Some(70),
            interest_bearing_debt: Some(80),
            lease_liabilities: Some(20),
            total_liabilities: Some(200),
            ..strong()
        },
    ] {
        assert_eq!(quality(broken).verdict, Verdict::NotMet);
    }

    // An unreported short-term instrument is 0 (it can only raise the net
    // debt): 110 + 0 − 20 = 90 < 100 met, 125 + 0 − 20 = 105 not met.
    let unreported_sti = |debt: i64| Financials {
        interest_bearing_debt: Some(debt),
        lease_liabilities: Some(0),
        short_term_investments: None,
        total_liabilities: Some(300),
        ..strong()
    };
    assert_eq!(quality(unreported_sti(110)).verdict, Verdict::Met);
    let not_met = quality(unreported_sti(125));
    assert_eq!(not_met.verdict, Verdict::NotMet);
    assert!(
        noted(&not_met, "순차입금/자본 < 1", "순차입금 105"),
        "{not_met:?}"
    );

    // A snapshot that states no lease liabilities: decided where the lease
    // cannot change it, else the missing input is named.
    let no_lease = |debt: i64, liabilities: i64| Financials {
        interest_bearing_debt: Some(debt),
        lease_liabilities: None,
        total_liabilities: Some(liabilities),
        ..strong()
    };
    // Every liability less cash: 60 − 20 − 5 = 35 < 100.
    assert_eq!(quality(no_lease(10, 60)).verdict, Verdict::Met);
    // The debt alone: 130 − 25 = 105 ≥ 100.
    assert_eq!(quality(no_lease(130, 300)).verdict, Verdict::NotMet);
    let open = quality(no_lease(10, 200));
    assert_eq!(open.verdict, Verdict::Unknown);
    assert!(
        noted(&open, "순차입금/자본 < 1", "리스부채 입력 없음"),
        "{open:?}"
    );

    // An item the statements do not report is unknown, never zero.
    let unreported = quality(Financials {
        operating_cash_flow_ttm: None,
        ..strong()
    });
    assert_eq!(unreported.verdict, Verdict::Unknown);
    let no_cash = quality(Financials {
        cash: None,
        ..strong()
    });
    assert_eq!(no_cash.verdict, Verdict::Unknown);
    assert!(noted(
        &no_cash,
        "순차입금/자본 < 1",
        "현금및현금성자산 보고 없음"
    ));
}

#[test]
fn growth_is_eps_yoy_over_a_positive_base_or_owners_roe_on_average_equity() {
    let d = on_d();
    let growth = |f: Financials| evaluate(&inputs(f, quiet()), d).quality_condition;
    // EPS +25 % exactly passes.
    assert_eq!(
        growth(Financials {
            eps_quarter: eps(125),
            ..strong()
        })
        .verdict,
        Verdict::Met
    );
    // EPS +24 % and the owners' ROE 10 / 95 = 10.5 %: not met — the total net
    // income 30 (31.6 %) is not ROE's numerator.
    let weak = Financials {
        eps_quarter: eps(124),
        net_income_owners_ttm: Some(10),
        ..strong()
    };
    assert_eq!(growth(weak.clone()).verdict, Verdict::NotMet);
    // A year-ago EPS of zero or a loss is no comparable base.
    assert_eq!(
        growth(Financials {
            eps_quarter_year_ago: eps(0),
            ..weak.clone()
        })
        .verdict,
        Verdict::NotMet
    );
    // 17 / ((100 + 100) / 2) = 17 % exactly: met without the EPS.
    assert_eq!(
        growth(Financials {
            net_income_owners_ttm: Some(17),
            equity_owners_year_ago: Some(100),
            ..weak.clone()
        })
        .verdict,
        Verdict::Met
    );
    // 17 / ((100 + 110) / 2) = 16.19 %: the average denominator decides — not
    // met (17 / 100 on the ending equity alone would pass).
    let below = growth(Financials {
        net_income_owners_ttm: Some(17),
        equity_owners_year_ago: Some(110),
        ..weak.clone()
    });
    assert_eq!(below.verdict, Verdict::NotMet);
    assert!(noted(&below, "분기 EPS 전년비", "ROE 16.1%"), "{below:?}");
    // No year-ago owners' equity: ROE is open with the input named, and so is
    // the growth part (the EPS alone fails).
    let open = growth(Financials {
        equity_owners_year_ago: None,
        ..weak
    });
    assert_eq!(open.verdict, Verdict::Unknown);
    assert!(noted(
        &open,
        "분기 EPS 전년비",
        "1년 전 지배주주지분 입력 없음"
    ));
}

// ── ② ───────────────────────────────────────────────────────────────────────

/// A turnover of `value` against a sector median of 1,000.
fn turnover(value: i64) -> Input<Turnover> {
    Input::Present(Turnover {
        value,
        currency: "KRW".into(),
        sector: "전기·전자".into(),
        sector_median: 1_000,
        sector_size: 40,
        trading_date: day(PREVIOUS),
        source: "core_screen_rows.median_turnover_krw".into(),
        quality: Quality::Healthy,
    })
}

#[test]
fn neglect_reads_the_opinion_ledger_span_as_the_census() {
    let d = on_d();
    let with = |coverage: Coverage, traded: Input<Turnover>| {
        let mut i = inputs(strong(), quiet());
        i.coverage = Input::Present(coverage);
        i.turnover = traded;
        evaluate(&i, d).neglect
    };
    let reports = |dates: &[&str], census: Option<&str>| Coverage {
        report_dates: dates.iter().map(|t| day(t)).collect(),
        census: census.map(|from| (day(from), day(PREVIOUS))),
        quality: Quality::Healthy,
    };
    let bottom = turnover(999);
    // A report inside the six months (2026-03-28 ..= 2026-09-27) → not met.
    assert_eq!(
        with(reports(&["2026-03-28"], None), bottom.clone()).verdict,
        Verdict::NotMet
    );
    // One before the window, or on the decision day itself, does not count;
    // without the ledger's span the absence is not shown.
    let open = with(reports(&["2026-03-27", "2026-09-28"], None), bottom.clone());
    assert_eq!(open.verdict, Verdict::Unknown);
    assert!(noted(
        &open,
        "최근 6개월 리포트 0건",
        "조회 구간이 이 스냅샷에 없음"
    ));
    // Zero reports over a ledger span covering the window → met.
    let met = with(reports(&[], Some("2026-03-12")), bottom.clone());
    assert_eq!(met.verdict, Verdict::Met);
    // Every part carries its evidence, met parts included.
    let part = |r: &Reading, id: &str| r.parts.iter().find(|p| p.id == id).cloned().expect(id);
    let reports_part = part(&met, "neglect.reports");
    assert_eq!(reports_part.verdict, Verdict::Met);
    assert!(reports_part.value.contains("2026-03-12 ~ 2026-09-25"), "{reports_part:?}");
    assert_eq!(reports_part.as_of, Some(day(PREVIOUS)));
    let traded = part(&met, "neglect.turnover");
    assert_eq!(traded.verdict, Verdict::Met);
    assert!(traded.value.contains("999 KRW < 섹터 '전기·전자' 40종목 중앙값 1000 KRW"), "{traded:?}");
    assert_eq!(traded.source, "core_screen_rows.median_turnover_krw");
    assert_eq!(traded.as_of, Some(day(PREVIOUS)));
    assert!(met.notes.is_empty(), "a met reading has no note line");
    let short = with(reports(&[], Some("2026-05-01")), bottom);
    assert_eq!(short.verdict, Verdict::Unknown);
    assert!(noted(
        &short,
        "최근 6개월 리포트 0건",
        "2026-05-01 ~ 2026-09-25 만 조회"
    ));
    // [U] bottom half = strictly below the sector median: at the median it is not.
    let at_median = with(reports(&[], Some("2026-01-01")), turnover(1_000));
    assert_eq!(at_median.verdict, Verdict::NotMet);
    assert!(noted(&at_median, "같은 섹터 안 중앙 거래대금 하위 절반", "1000 KRW ≥"));
    // No turnover input: the conjunction stays unknown, the reason named.
    let no_turnover = with(
        reports(&[], Some("2026-01-01")),
        Input::Missing("core 스크린 순위 행에 없음".into()),
    );
    assert_eq!(no_turnover.verdict, Verdict::Unknown);
    assert!(noted(
        &no_turnover,
        "같은 섹터 안 중앙 거래대금 하위 절반",
        "core 스크린 순위 행에 없음"
    ));
}

// ── ③ ───────────────────────────────────────────────────────────────────────

fn catalyst_with(change: impl FnOnce(&mut Catalyst)) -> Reading {
    let mut c = quiet();
    change(&mut c);
    evaluate(&inputs(strong(), c), on_d()).catalyst
}

#[test]
fn a_quiet_complete_window_is_no_catalyst() {
    assert_eq!(catalyst_with(|_| {}).verdict, Verdict::NotMet);
    // The same window, one feed complete only from inside it: unknown.
    assert_eq!(
        catalyst_with(|c| c.insider = feed("2026-09-01", Vec::new())).verdict,
        Verdict::Unknown
    );
    // A feed the market has no source for: unknown, never "no catalyst".
    assert_eq!(
        catalyst_with(|c| c.buybacks = Input::Unsupported("no source".into())).verdict,
        Verdict::Unknown
    );
}

#[test]
fn a_buyback_counts_while_its_acquisition_runs_unless_its_purpose_is_incentive() {
    let buyback = |disclosed: &str, end: Option<&str>, purpose: &str| Buyback {
        disclosed: day(disclosed),
        acquisition_end: end.map(day),
        purpose: purpose.into(),
    };
    let with = |b: Buyback| catalyst_with(|c| c.buybacks = feed("2026-01-01", vec![b])).verdict;
    // The acquisition still runs on D.
    assert_eq!(
        with(buyback(
            "2026-08-10",
            Some("2026-11-09"),
            "주주가치 제고 및 주가안정"
        )),
        Verdict::Met
    );
    // Disclosed before the 60 days, still buying on D: the period is the window.
    assert_eq!(
        with(buyback("2026-07-01", Some("2026-09-30"), "주가안정")),
        Verdict::Met
    );
    // Any stated purpose other than incentives counts.
    assert_eq!(
        with(buyback("2026-08-10", Some("2026-11-09"), "재무구조 개선")),
        Verdict::Met
    );
    // An incentive purpose is no catalyst, also beside another aim.
    for purpose in ["임직원 성과보상", "주가안정 및 임직원 보상"] {
        assert_eq!(
            with(buyback("2026-08-10", Some("2026-11-09"), purpose)),
            Verdict::NotMet
        );
    }
    // The acquisition is over by D, however recent the disclosure.
    assert_eq!(
        with(buyback("2026-08-10", Some("2026-09-01"), "주가안정")),
        Verdict::NotMet
    );
    // No end stated: disclosure + 3 months — 2026-10-01 still runs, 2026-09-20 is over.
    assert_eq!(with(buyback("2026-07-01", None, "주가안정")), Verdict::Met);
    assert_eq!(
        with(buyback("2026-06-20", None, "주가안정")),
        Verdict::NotMet
    );
    // A purpose not collected leaves it open, with that named.
    let open = catalyst_with(|c| {
        c.buybacks = feed(
            "2026-01-01",
            vec![buyback("2026-08-10", Some("2026-11-09"), "")],
        )
    });
    assert_eq!(open.verdict, Verdict::Unknown);
    assert!(noted(&open, "자사주 직접취득", "미수집"));
}

#[test]
fn a_flow_streak_is_five_sessions_of_either_side_counted_whole() {
    let with = |rows: Vec<FlowDay>| catalyst_with(|c| c.flows = feed("2026-06-01", rows));
    let tail = |from: usize, side: (i64, i64)| {
        flows(
            "2026-06-01",
            85,
            move |i| if i >= from { side } else { (-1, -1) },
        )
    };
    // Both sides buying the last five sessions before D.
    assert_eq!(with(tail(80, (1, 1))).verdict, Verdict::Met);
    // One side alone for five sessions: met (the institution side as well).
    assert_eq!(with(tail(80, (1, -1))).verdict, Verdict::Met);
    assert_eq!(with(tail(80, (-1, 1))).verdict, Verdict::Met);
    // Four sessions: short of five on each side.
    let short = with(tail(81, (1, 1)));
    assert_eq!(short.verdict, Verdict::NotMet);
    assert!(noted(
        &short,
        "외국인/기관",
        "외국인 최장 4거래일 · 기관 최장 4거래일"
    ));
    // The two sides taking turns: a positive sum is no run of either side.
    assert_eq!(
        with(flows("2026-06-01", 85, |i| if i >= 79 {
            if i % 2 == 0 { (3, -1) } else { (-1, 3) }
        } else {
            (-1, -1)
        }))
        .verdict,
        Verdict::NotMet
    );
    // A run of 2026-07-27 ..= 2026-07-31 (indices 40..=44): two of its days
    // are in the window, all five count.
    let straddle = flows("2026-06-01", 85, |i| {
        if (40..=44).contains(&i) {
            (1, -1)
        } else {
            (-1, -1)
        }
    });
    assert_eq!(with(straddle).verdict, Verdict::Met);
    // A run ending before the window (indices 35..=39, to 2026-07-24): none.
    let before = flows("2026-06-01", 85, |i| {
        if (35..=39).contains(&i) {
            (1, -1)
        } else {
            (-1, -1)
        }
    });
    assert_eq!(with(before).verdict, Verdict::NotMet);
    // A series that starts inside the window cannot show the absence of a streak.
    assert_eq!(
        catalyst_with(|c| c.flows = feed("2026-09-01", flows("2026-09-01", 19, |_| (-1, -1))))
            .verdict,
        Verdict::Unknown
    );
    // A run open at the first session of a series that covers the window
    // (2026-07-28, three sessions): its start is not known.
    let cut = catalyst_with(|c| {
        c.flows = feed(
            "2026-07-28",
            flows("2026-07-28", 44, |i| if i < 3 { (1, -1) } else { (-1, -1) }),
        )
    });
    assert_eq!(cut.verdict, Verdict::Unknown);
    assert!(noted(&cut, "외국인/기관", "2026-07-28부터만"), "{cut:?}");
}

#[test]
fn a_streak_session_needs_one_percent_of_the_average_traded_value() {
    let with = |rows: Vec<FlowDay>| catalyst_with(|c| c.flows = feed("2026-06-01", rows));
    let last_five = |value: Option<i64>, average: Option<i64>| {
        let mut rows = flows("2026-06-01", 85, |i| if i >= 80 { (14, -1) } else { (-1, -1) });
        for row in rows.iter_mut().skip(80) {
            row.foreign_value = value;
            row.avg_traded_value_20d = average;
        }
        rows
    };
    // 14 shares worth 999 against an average of 100,000: under 1 % — noise, not a streak.
    let noise = with(last_five(Some(999), Some(100_000)));
    assert_eq!(noise.verdict, Verdict::NotMet);
    assert!(noted(&noise, "외국인/기관", "외국인 최장 0거래일"), "{noise:?}");
    // 1,000 = exactly 1 %: counts.
    assert_eq!(with(last_five(Some(1_000), Some(100_000))).verdict, Verdict::Met);
    // The amount not carried: read both ways, the answers differ → unknown, named.
    let open = with(last_five(None, Some(100_000)));
    assert_eq!(open.verdict, Verdict::Unknown);
    assert!(noted(&open, "외국인/기관", "금액·평균 미기재 순매수일 5일"), "{open:?}");
    // A met streak states its lengths (evidence of a met part).
    let met = with(last_five(Some(5_000), Some(100_000)));
    let part = met.parts.iter().find(|p| p.id == "catalyst.flow_streak").expect("part");
    assert_eq!(part.verdict, Verdict::Met);
    assert!(part.value.contains("외국인 최장 5거래일"), "{part:?}");
}

#[test]
fn every_catalyst_part_states_a_value() {
    let quiet = catalyst_with(|_| {});
    assert_eq!(quiet.parts.len(), 4);
    for part in &quiet.parts {
        assert!(!part.value.trim().is_empty(), "{part:?}");
        assert!(!part.source.is_empty() && !part.inputs.is_empty(), "{part:?}");
        assert_eq!(part.as_of, Some(day(PREVIOUS)), "{part:?}");
    }
    assert!(quiet.notes.iter().all(|n| !n.trim_end().ends_with(':')), "{:?}", quiet.notes);
}

#[test]
fn insider_reports_name_the_missing_trade_reason_and_a_surprise_is_ten_percent() {
    let open = catalyst_with(|c| c.insider = feed("2026-01-01", vec![day("2026-09-01")]));
    assert_eq!(open.verdict, Verdict::Unknown);
    assert!(noted(&open, "내부자 순매수", "장내매수·장내매도"));
    // A report before the window is no insider catalyst.
    assert_eq!(
        catalyst_with(|c| c.insider = feed("2026-01-01", vec![day("2026-07-01")])).verdict,
        Verdict::NotMet
    );
    let release = |date: &str, actual: Option<i64>, consensus: Option<i64>| Release {
        date: day(date),
        operating_income: actual,
        consensus_before: consensus,
    };
    for (actual, consensus, verdict) in [
        // No consensus stored before the release, or no released figure: open.
        (Some(110), None, Verdict::Unknown),
        (None, Some(100), Verdict::Unknown),
        // +10 % exactly is a surprise, +9 % is not, a miss is not.
        (Some(110), Some(100), Verdict::Met),
        (Some(109), Some(100), Verdict::NotMet),
        (Some(95), Some(100), Verdict::NotMet),
        // Over a loss consensus the size is the consensus' size: −90 vs −100 = +10 %.
        (Some(-90), Some(-100), Verdict::Met),
        (Some(-91), Some(-100), Verdict::NotMet),
        // Over a zero consensus any beat.
        (Some(1), Some(0), Verdict::Met),
        (Some(0), Some(0), Verdict::NotMet),
    ] {
        assert_eq!(
            catalyst_with(|c| {
                c.earnings = feed("2026-01-01", vec![release("2026-08-14", actual, consensus)])
            })
            .verdict,
            verdict,
            "{actual:?} vs {consensus:?}"
        );
    }
    let missing = catalyst_with(|c| {
        c.earnings = feed("2026-01-01", vec![release("2026-08-14", Some(110), None)])
    });
    assert!(noted(
        &missing,
        "실적 서프라이즈",
        "2026-08-14 발표 — 발표 전에 저장한 영업이익 컨센서스 없음"
    ));
    // A beat before the window is no catalyst.
    assert_eq!(
        catalyst_with(|c| {
            c.earnings = feed(
                "2026-01-01",
                vec![release("2026-07-01", Some(200), Some(100))],
            )
        })
        .verdict,
        Verdict::NotMet
    );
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
        turnover: Input::Missing("not produced".into()),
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

    // ① ② ③ met (a census, a bottom-half turnover, a joint streak): with ④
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
    met.turnover = turnover(400);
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
