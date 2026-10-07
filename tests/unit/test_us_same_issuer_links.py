"""DAT-30 ⓓ evidence verdicts (scripts/research/us_same_issuer_links.py) on hand-made lanes."""

from datetime import date, timedelta

from scripts.research.us_same_issuer_links import apply_decisions, judge, merged_cuts


def lane(start: date, closes: list[float]) -> list[tuple[date, float]]:
    out, day = [], start
    for c in closes:
        while day.weekday() >= 5:
            day += timedelta(days=1)
        out.append((day, c))
        day += timedelta(days=1)
    return out


def hand_over(
    old_ciks=("0001039684",), new_ciks=("0001039684",), after=(), start=date(2026, 10, 1)
) -> dict:
    return {
        "ticker": "OKE",
        "old_id": "US-000012077",
        "new_id": "US-000004088",
        "old_end": date(2026, 9, 2),
        "new_start": start,
        "old_ciks": list(old_ciks),
        "new_ciks": list(new_ciks),
        "old_after": list(after),
    }


SERIES = lane(date(2026, 8, 20), [100.0] * 40)


def test_same_issuer_and_a_continuous_lane_links():
    r = judge(hand_over(), SERIES, {}, 1)
    assert r["verdict"] == "LINK" and r["shared_cik"] == "0001039684"


def test_an_earnings_move_inside_the_unknown_month_is_not_a_hand_over():
    closes = [100.0] * 15 + [70.0] * 25  # -30 % in the middle of September (switch day unknown)
    assert judge(hand_over(), lane(date(2026, 8, 20), closes), {}, 1)["verdict"] == "LINK"


def test_a_halving_inside_the_month_cuts_the_lane_at_its_bar():
    closes = [100.0] * 15 + [40.0] * 25
    series = lane(date(2026, 8, 20), closes)
    r = judge(hand_over(), series, {}, 1)
    assert r["verdict"] == "CUT" and r["cut_date"] == series[15][0].isoformat()


def test_a_split_explains_the_jump():
    closes = [100.0] * 15 + [40.0] * 25
    series = lane(date(2026, 8, 20), closes)
    assert judge(hand_over(), series, {"US-000004088": [series[15][0]]}, 1)["verdict"] == "LINK"


def test_at_an_exact_switch_day_the_ordinary_band_holds():
    series = lane(date(2026, 8, 20), [100.0] * 40)
    start = series[20][0]
    series[20] = (start, 70.0)
    series[21:] = [(d, 70.0) for d, _ in series[21:]]
    r = judge(hand_over(start=start), series, {}, 1)
    assert r["verdict"] == "CUT" and r["cut_date"] == start.isoformat()


def test_a_new_id_that_traded_beside_the_old_one_is_a_merger_not_a_link():
    t = {**hand_over(), "new_before": ["CVCY@2016-01-01"]}
    assert judge(t, SERIES, {}, 1)["verdict"] == "NEW_LIVED"
    closes = [100.0] * 15 + [40.0] * 25
    assert judge(t, lane(date(2026, 8, 20), closes), {}, 1)["verdict"] == "CUT", (
        "a jump still cuts the lane"
    )


def test_another_issuer_is_only_a_candidate_and_a_live_old_id_never_links():
    assert judge(hand_over(new_ciks=("0002115436",)), SERIES, {}, 1)["verdict"] == "CANDIDATE_LINK"
    assert judge(hand_over(after=("OKEW@2026-09-02",)), SERIES, {}, 1)["verdict"] == "OLD_LIVES"
    assert judge(hand_over(), [], {}, 1)["verdict"] == "NO_BARS"


def test_lead_decisions_relabel_rows_and_a_decided_cut_reaches_the_cuts(tmp_path):
    closes = [100.0] * 15 + [40.0] * 25
    cand = {**hand_over(new_ciks=("0002115436",))}
    rows = [
        judge(cand, SERIES, {}, 1),
        judge({**cand, "ticker": "BNTC"}, lane(date(2026, 8, 20), closes), {}, 1),
    ]
    assert [r["verdict"] for r in rows] == ["CANDIDATE_LINK", "CANDIDATE_CUT"]
    dec = tmp_path / "d.csv"
    dec.write_text(
        "ticker,old_id,new_id,verdict,note\n"
        "OKE,US-000012077,US-000004088,LINK_DECIDED,8-K12B a1\n"
        "BNTC,US-000012077,US-000004088,CUT,filing but x0.4\n",
        encoding="utf-8",
    )
    rows = apply_decisions(rows, dec)
    assert rows[0]["verdict"] == "LINK_DECIDED" and "8-K12B a1" in rows[0]["reason"]
    assert rows[1]["verdict"] == "CUT" and rows[1]["cut_date"] == rows[1]["worst_date"]
    assert merged_cuts(None, rows)["BNTC"][0] == rows[1]["worst_date"]
    dec.write_text(
        "ticker,old_id,new_id,verdict,note\nXYZ,US-1,US-2,LINK_DECIDED,x\n", encoding="utf-8"
    )
    try:
        apply_decisions(rows, dec)
        raise AssertionError("a decision naming no row must fail")
    except SystemExit:
        pass
