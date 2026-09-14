from __future__ import annotations

import sqlite3
import threading
from itertools import pairwise

import pytest

from stockbot.learning.signal_scorecard_store import (
    BASELINE_MIN_INDEPENDENT_SESSIONS,
    BASELINE_UNIVERSE_LEDGER,
    SCHEMA_VERSION,
    SignalScorecardSchemaError,
    SignalScorecardStore,
    wilson95,
)

CALENDAR = ["20260821", "20260824", "20260825", "20260826", "20260827"]


def _signal(**overrides: object) -> dict[str, object]:
    base: dict[str, object] = {
        "signal_id": "s1",
        "symbol": "005930",
        "market": "KR",
        "issued_session": "20260821",
        "direction": "LONG",
        "reference_price": 100.0,
        "horizon_sessions": 1,
        "policy_version": "p1",
    }
    base.update(overrides)
    return base


def test_future_close_cannot_settle_before_target_session(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(horizon_sessions=3))

    report = store.settle_due_signals(
        {"005930": {"20260824": 110.0}}, expected_sessions=CALENDAR
    )

    assert store.get("s1")["outcome_status"] == "PENDING"
    assert report["settled"] == 0
    assert report["pending"] == 1
    assert report["unsettled"][0]["reason"] == "CLOSE_MISSING"
    assert report["unsettled"][0]["missing_sessions"] == ["20260825", "20260826"]


def test_summary_counts_one_signal_not_partial_fills(tmp_path) -> None:
    path = tmp_path / "scorecard.sqlite3"
    store = SignalScorecardStore(path)
    store.record_signal(**_signal())
    closes = {"005930": {"20260824": 101.0}}
    store.settle_due_signals(closes, expected_sessions=CALENDAR)
    store.settle_due_signals(closes, expected_sessions=CALENDAR)

    summary = SignalScorecardStore(path).summarize("p1", 1)
    assert summary["n"] == 1
    assert summary["pending_n"] == 0
    assert summary["decided_n"] == 1
    assert summary["hit_rate"] == 1.0
    assert summary["wilson95_low"] == wilson95(1, 1)[0]
    assert summary["mean_signed_return_gross"] == pytest.approx(0.01)


def test_signal_identity_is_immutable(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal())
    store.record_signal(**_signal())

    assert store.get("s1")["outcome_status"] == "PENDING"

    with pytest.raises(ValueError, match="immutable signal conflict"):
        store.record_signal(**_signal(reference_price=101.0))
    with pytest.raises(ValueError, match="immutable signal conflict"):
        store.record_signal(**_signal(symbol="000660"))

    assert store.get("s1")["reference_price"] == 100.0
    assert store.get("s1")["symbol"] == "005930"


def test_each_symbol_settles_on_its_own_closes(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(signal_id="a", symbol="005930", reference_price=100.0))
    store.record_signal(**_signal(signal_id="b", symbol="000660", reference_price=200.0))

    report = store.settle_due_signals(
        {"005930": {"20260824": 110.0}, "000660": {"20260824": 180.0}},
        expected_sessions=CALENDAR,
    )

    assert report["settled"] == 2
    first = store.get("a")
    second = store.get("b")
    assert (first["outcome_price"], first["outcome_status"]) == (110.0, "WIN")
    assert first["signed_return_gross"] == pytest.approx(0.10)
    assert (second["outcome_price"], second["outcome_status"]) == (180.0, "LOSS")
    assert second["signed_return_gross"] == pytest.approx(-0.10)


def test_symbol_without_closes_stays_pending(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(signal_id="a", symbol="005930"))
    store.record_signal(**_signal(signal_id="b", symbol="000660"))

    report = store.settle_due_signals(
        {"005930": {"20260824": 110.0}}, expected_sessions=CALENDAR
    )

    assert report["settled"] == 1
    assert report["pending"] == 1
    assert store.get("b")["outcome_status"] == "PENDING"
    assert report["unsettled"] == [
        {
            "signal_id": "b",
            "symbol": "000660",
            "issued_session": "20260821",
            "horizon_sessions": 1,
            "reason": "SYMBOL_NOT_PROVIDED",
            "missing_sessions": ["20260824"],
        }
    ]


def test_short_direction_inverts_sign(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(signal_id="down", direction="short"))
    store.record_signal(**_signal(signal_id="up", direction="SHORT", reference_price=100.0,
                                  symbol="000660"))

    store.settle_due_signals(
        {"005930": {"20260824": 90.0}, "000660": {"20260824": 110.0}},
        expected_sessions=CALENDAR,
    )

    down = store.get("down")
    up = store.get("up")
    assert down["direction"] == "SHORT"
    assert down["signed_return_gross"] == pytest.approx(0.10)
    assert down["outcome_status"] == "WIN"
    assert up["signed_return_gross"] == pytest.approx(-0.10)
    assert up["outcome_status"] == "LOSS"


def test_flat_outcome_is_counted_separately_from_hit_rate(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(signal_id="flat", symbol="005930", reference_price=100.0))
    store.record_signal(**_signal(signal_id="win", symbol="000660", reference_price=100.0))

    store.settle_due_signals(
        {"005930": {"20260824": 100.0}, "000660": {"20260824": 110.0}},
        expected_sessions=CALENDAR,
    )

    assert store.get("flat")["outcome_status"] == "FLAT"
    summary = store.summarize("p1", 1)
    assert summary["n"] == 2
    assert summary["flat_n"] == 1
    assert summary["wins"] == 1
    assert summary["losses"] == 0
    assert summary["decided_n"] == 1
    # FLAT carries no direction information: keeping it in the denominator alone would
    # report 0.5 for a policy that never lost.
    assert summary["hit_rate"] == 1.0
    assert summary["wilson95_low"] == wilson95(1, 1)[0]
    assert summary["mean_signed_return_gross"] == pytest.approx(0.05)


def test_summary_symbol_filter(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(signal_id="a", symbol="005930"))
    store.record_signal(**_signal(signal_id="b", symbol="000660"))
    store.settle_due_signals(
        {"005930": {"20260824": 110.0}, "000660": {"20260824": 90.0}},
        expected_sessions=CALENDAR,
    )

    everything = store.summarize("p1", 1)
    one = store.summarize("p1", 1, symbol="005930")
    assert everything["n"] == 2
    assert everything["hit_rate"] == 0.5
    assert one["symbol"] == "005930"
    assert one["n"] == 1
    assert one["hit_rate"] == 1.0
    assert one["mean_signed_return_gross"] == pytest.approx(0.10)


def test_missing_middle_session_keeps_pending_instead_of_slipping_horizon(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(horizon_sessions=2))

    gapped = store.settle_due_signals(
        {"005930": {"20260824": 105.0, "20260826": 130.0}}, expected_sessions=CALENDAR
    )

    # 20260826 is the third calendar session, not the second: settling there would have
    # silently changed the horizon.
    assert gapped["settled"] == 0
    assert gapped["unsettled"][0]["missing_sessions"] == ["20260825"]
    assert store.get("s1")["outcome_status"] == "PENDING"

    complete = store.settle_due_signals(
        {"005930": {"20260824": 105.0, "20260825": 110.0, "20260826": 130.0}},
        expected_sessions=CALENDAR,
    )
    assert complete["settled"] == 1
    assert store.get("s1")["outcome_session"] == "20260825"
    assert store.get("s1")["outcome_price"] == 110.0


def test_horizon_beyond_calendar_stays_pending(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(horizon_sessions=2))

    report = store.settle_due_signals(
        {"005930": {"20260824": 110.0}}, expected_sessions=["20260821", "20260824"]
    )

    assert report["unsettled"][0]["reason"] == "HORIZON_NOT_REACHED"
    assert store.get("s1")["outcome_status"] == "PENDING"


def test_issued_session_outside_calendar_stays_pending(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal())

    report = store.settle_due_signals(
        {"005930": {"20260825": 110.0}},
        expected_sessions=["20260824", "20260825", "20260826"],
    )

    assert report["settled"] == 0
    assert report["unsettled"][0]["reason"] == "ISSUED_SESSION_NOT_IN_CALENDAR"
    assert store.get("s1")["outcome_status"] == "PENDING"


def test_corrupt_close_is_isolated_and_counted(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(signal_id="none", symbol="005930"))
    store.record_signal(**_signal(signal_id="text", symbol="000660"))
    store.record_signal(**_signal(signal_id="zero", symbol="035720"))
    store.record_signal(**_signal(signal_id="ok", symbol="068270"))

    report = store.settle_due_signals(
        {
            "005930": {"20260824": None},
            "000660": {"20260824": "n/a"},
            "035720": {"20260824": 0.0},
            "068270": {"20260824": 110.0},
        },
        expected_sessions=CALENDAR,
    )

    assert report["settled"] == 1
    assert report["corrupt_closes"] == 3
    assert report["corrupt_close_refs"] == [
        "000660:20260824", "005930:20260824", "035720:20260824",
    ]
    assert store.get("ok")["outcome_status"] == "WIN"
    for signal_id in ("none", "text", "zero"):
        assert store.get(signal_id)["outcome_status"] == "PENDING"


def test_numeric_string_close_is_usable(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal())

    report = store.settle_due_signals(
        {"005930": {"20260824": "110.0"}}, expected_sessions=CALENDAR
    )

    assert (report["settled"], report["corrupt_closes"]) == (1, 0)
    assert store.get("s1")["outcome_price"] == 110.0


def test_session_key_format_is_rejected_explicitly(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")

    with pytest.raises(ValueError, match="issued_session"):
        store.record_signal(**_signal(issued_session="2026-08-21"))

    store.record_signal(**_signal())
    with pytest.raises(ValueError, match="closes_by_symbol"):
        store.settle_due_signals(
            {"005930": {"2026-08-24": 110.0}}, expected_sessions=CALENDAR
        )
    with pytest.raises(ValueError, match="expected_sessions"):
        store.settle_due_signals(
            {"005930": {"20260824": 110.0}}, expected_sessions=["2026-08-21", "2026-08-24"]
        )
    with pytest.raises(ValueError, match="not a real calendar date"):
        store.record_signal(**_signal(signal_id="s2", issued_session="20261345"))
    assert store.get("s1")["outcome_status"] == "PENDING"


def test_calendar_must_be_strictly_ascending(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal())

    with pytest.raises(ValueError, match="strictly ascending"):
        store.settle_due_signals(
            {"005930": {"20260824": 110.0}},
            expected_sessions=["20260824", "20260821"],
        )
    with pytest.raises(ValueError, match="trading-day calendar"):
        store.settle_due_signals({"005930": {"20260824": 110.0}}, expected_sessions=[])
    with pytest.raises(TypeError, match="not a string"):
        store.settle_due_signals({"005930": {"20260824": 110.0}}, expected_sessions="20260824")


def test_duplicate_symbol_key_is_rejected(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(**_signal(symbol="aapl", market="us"))
    assert store.get("s1")["symbol"] == "AAPL"
    assert store.get("s1")["market"] == "US"

    with pytest.raises(ValueError, match="duplicate symbol"):
        store.settle_due_signals(
            {"AAPL": {"20260824": 110.0}, "aapl": {"20260824": 111.0}},
            expected_sessions=CALENDAR,
        )


def test_legacy_schema_is_rejected_not_reinterpreted(tmp_path) -> None:
    path = tmp_path / "scorecard.sqlite3"
    with sqlite3.connect(path) as connection:
        connection.executescript(
            """
            CREATE TABLE signals (
              signal_id TEXT PRIMARY KEY,
              issued_session TEXT NOT NULL,
              direction TEXT NOT NULL,
              reference_price REAL NOT NULL,
              horizon_sessions INTEGER NOT NULL,
              policy_version TEXT NOT NULL,
              payload_json TEXT NOT NULL,
              outcome_session TEXT,
              outcome_price REAL,
              signed_return REAL,
              outcome_status TEXT NOT NULL DEFAULT 'PENDING'
            );
            INSERT INTO signals VALUES
              ('s1','20260821','LONG',100.0,1,'p1','{}',NULL,NULL,NULL,'PENDING');
            """
        )
    connection.close()

    with pytest.raises(SignalScorecardSchemaError, match="schema version 0"):
        SignalScorecardStore(path)


def test_current_schema_version_is_stamped(tmp_path) -> None:
    path = tmp_path / "scorecard.sqlite3"
    SignalScorecardStore(path)
    SignalScorecardStore(path)  # reopening a current-version file is fine

    connection = sqlite3.connect(path)
    try:
        assert connection.execute("PRAGMA user_version").fetchone()[0] == SCHEMA_VERSION
    finally:
        connection.close()


def test_connections_are_closed_after_every_call(tmp_path) -> None:
    path = tmp_path / "scorecard.sqlite3"
    store = SignalScorecardStore(path)
    store.record_signal(**_signal())
    store.settle_due_signals({"005930": {"20260824": 110.0}}, expected_sessions=CALENDAR)
    store.get("s1")
    store.summarize("p1", 1)

    # On Windows an unclosed sqlite handle makes this unlink raise PermissionError.
    path.unlink()
    assert not path.exists()


def test_concurrent_conflicting_writers_raise_valueerror_not_integrityerror(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    start = threading.Barrier(4)
    errors: list[Exception] = []
    accepted: list[float] = []
    lock = threading.Lock()

    def writer(reference_price: float) -> None:
        start.wait(timeout=10)
        try:
            store.record_signal(**_signal(reference_price=reference_price))
        except Exception as exc:
            with lock:
                errors.append(exc)
        else:
            with lock:
                accepted.append(reference_price)

    threads = [threading.Thread(target=writer, args=(price,))
               for price in (100.0, 100.0, 101.0, 101.0)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(timeout=30)

    assert all(isinstance(error, ValueError) for error in errors), errors
    assert not any(isinstance(error, sqlite3.IntegrityError) for error in errors)
    stored = store.get("s1")["reference_price"]
    assert accepted == [stored, stored]
    assert len(errors) == 2


# ── 기준선 팔(W6-a) ────────────────────────────────────────────────────────────────────
# 적중률 단독으로는 "그 날 시장이 올랐다"와 "신호가 맞았다"를 구분할 수 없다. 아래 테스트는 그
# 구분(기준선)과 독립 관측 단위(세션쌍)를 잠근다.
BASELINE_CALENDAR = ["20260821", "20260824"]


def _baseline(store: SignalScorecardStore, **overrides: object) -> str:
    base: dict[str, object] = {
        "market": "KR",
        "issued_session": "20260821",
        "outcome_session": "20260824",
        "up_count": 700,
        "down_count": 300,
        "flat_count": 10,
        "universe": BASELINE_UNIVERSE_LEDGER,
        "source": "market_ohlcv_history",
        "price_basis": "raw",
        "computed_at_utc": "2026-08-25T00:00:00+00:00",
    }
    base.update(overrides)
    return store.record_session_baseline(**base)  # type: ignore[arg-type]


def _settled_cohort(
    store: SignalScorecardStore,
    *,
    issued: str = "20260821",
    outcome: str = "20260824",
    wins: int = 0,
    losses: int = 0,
    direction: str = "LONG",
    calendar: list[str] | None = None,
    policy_version: str = "p1",
    prefix: str = "s",
    **extra: object,
) -> None:
    """한 세션쌍에 WIN/LOSS 를 정확히 그 수만큼 만든다(종가로 결과를 정한다)."""
    closes: dict[str, dict[str, float]] = {}
    for index in range(wins + losses):
        symbol = f"{prefix}{issued}{index:03d}"
        won = index < wins
        moved_up = won if direction == "LONG" else not won
        store.record_signal(
            signal_id=f"{policy_version}:{symbol}",
            symbol=symbol,
            market="KR",
            issued_session=issued,
            direction=direction,
            reference_price=100.0,
            horizon_sessions=1,
            policy_version=policy_version,
            **extra,
        )
        closes[symbol.upper()] = {outcome: 110.0 if moved_up else 90.0}
    store.settle_due_signals(closes, expected_sessions=calendar or BASELINE_CALENDAR)


def test_baseline_arm_scores_the_hit_rate_against_the_same_session_pair(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    _settled_cohort(store, wins=6, losses=4)
    assert _baseline(store) == "RECORDED"

    summary = store.summarize("p1", 1)
    baseline = summary["baseline"]
    cohort = baseline["cohorts"][0]

    assert summary["hit_rate"] == pytest.approx(0.6)
    # 기준선 = 그 세션쌍 원장 유니버스의 상승비율(분모는 적중률과 같은 '결정된 것'만).
    assert cohort["baseline_up_rate"] == pytest.approx(700 / 1000)
    assert cohort["expected_hit_rate"] == pytest.approx(0.7)
    assert cohort["skill_pp"] == pytest.approx(-10.0)
    assert baseline["skill_pp"] == pytest.approx(-10.0)
    assert cohort["baseline_universe_n"] == 1010


def test_short_signals_are_scored_against_the_down_rate_not_the_up_rate(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    _settled_cohort(store, wins=3, losses=7, direction="SHORT")
    _baseline(store)

    cohort = store.summarize("p1", 1)["baseline"]["cohorts"][0]

    # SHORT 의 무정보 기대치는 하락비율(0.3)이다 — 상승비율을 쓰면 스킬 부호가 통째로 뒤집힌다.
    assert cohort["short_decided"] == 10 and cohort["long_decided"] == 0
    assert cohort["expected_hit_rate"] == pytest.approx(0.3)
    assert cohort["skill_pp"] == pytest.approx(0.0)


def test_a_hit_rate_without_a_baseline_is_never_reported_as_skill(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    _settled_cohort(store, wins=9, losses=1)

    summary = store.summarize("p1", 1)
    baseline = summary["baseline"]

    assert summary["hit_rate"] == pytest.approx(0.9)  # 적중률 자체는 그대로 남는다
    assert baseline["status"] == "NOT_COMPUTED"
    assert baseline["skill_pp"] is None and baseline["skill_pp_mean_cohort"] is None
    assert baseline["independent_sessions"] == 0
    assert baseline["cohorts_missing_baseline"] == 1
    assert baseline["cohorts"][0]["baseline_status"] == "MISSING"


def test_the_independent_observation_is_the_session_pair_not_the_signal(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    calendar = [f"202609{day:02d}" for day in range(1, 27)]
    pairs = list(pairwise(calendar))[:12]
    for issued, outcome in pairs:
        _settled_cohort(
            store, issued=issued, outcome=outcome, wins=5, losses=5, calendar=calendar,
        )
        _baseline(store, issued_session=issued, outcome_session=outcome)

    summary = store.summarize("p1", 1)
    baseline = summary["baseline"]

    assert summary["decided_n"] == 120  # 신호 분모
    assert baseline["independent_sessions"] == 12  # 독립 관측 분모
    assert baseline["status"] == "OBSERVED"
    # 스킬 구간의 분모는 세션쌍 수이지 신호 수가 아니다(같은 하루의 신호는 독립이 아니다).
    assert (baseline["skill_wilson95_low"], baseline["skill_wilson95_high"]) == wilson95(
        baseline["cohorts_with_positive_skill"], 12
    )
    assert baseline["skill_wilson95_basis"] == "SESSION_PAIR_SIGN_TEST"
    assert summary["wilson95_basis"] == "PER_SIGNAL_CLUSTERED_BY_SESSION"


def test_too_few_session_pairs_stay_insufficient_and_show_mixed_signs(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    calendar = ["20260821", "20260824", "20260825"]
    _settled_cohort(store, wins=9, losses=1, calendar=calendar)
    _settled_cohort(
        store, issued="20260824", outcome="20260825", wins=1, losses=9, calendar=calendar,
        prefix="t",
    )
    _baseline(store)
    _baseline(store, issued_session="20260824", outcome_session="20260825")

    baseline = store.summarize("p1", 1)["baseline"]

    assert baseline["independent_sessions"] == 2
    assert baseline["status"] == "INSUFFICIENT_SAMPLE"
    assert baseline["min_independent_sessions"] == BASELINE_MIN_INDEPENDENT_SESSIONS
    assert baseline["skill_sign_mixed"] is True
    assert baseline["cohorts_with_positive_skill"] == 1


def test_recording_the_same_baseline_twice_is_a_no_op_and_a_different_one_conflicts(
    tmp_path,
) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")

    assert _baseline(store) == "RECORDED"
    assert _baseline(store) == "UNCHANGED"
    # 이미 확정된 스킬의 분모를 조용히 바꾸지 않는다 — 덮어쓰지 않고 사실만 알린다.
    assert _baseline(store, up_count=701) == "CONFLICT"
    stored = store.session_baselines()[("KR", "20260821", "20260824")]
    assert stored["up_count"] == 700


def test_a_baseline_without_a_denominator_or_with_a_backwards_pair_is_refused(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")

    with pytest.raises(ValueError):
        _baseline(store, up_count=0, down_count=0, flat_count=5)
    with pytest.raises(ValueError):
        _baseline(store, issued_session="20260824", outcome_session="20260821")
    with pytest.raises(ValueError):
        _baseline(store, up_count=-1)
    assert store.session_baselines() == {}


def test_brier_is_withheld_because_the_aggregate_score_is_not_a_probability(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    _settled_cohort(store, wins=6, losses=4, aggregate_score=72.0)
    _baseline(store)

    baseline = store.summarize("p1", 1)["baseline"]

    assert baseline["brier"] is None
    assert baseline["brier_status"] == "NOT_A_PROBABILITY"
    assert baseline["rows_with_calibrated_probability"] == 0
    assert "확률" in baseline["brier_reason"]


def test_a_calibrated_probability_without_a_declared_target_still_withholds_brier(
    tmp_path,
) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    _settled_cohort(store, wins=6, losses=4, calibrated_probability=0.62)
    _baseline(store)

    baseline = store.summarize("p1", 1)["baseline"]

    assert baseline["rows_with_calibrated_probability"] == 10
    assert baseline["brier_status"] == "CALIBRATION_TARGET_UNDECLARED"
    assert baseline["brier"] is None


def test_unbaselined_cohorts_lists_only_settled_pairs_that_still_need_one(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    _settled_cohort(store, wins=1, losses=1)
    store.record_signal(**_signal(signal_id="pending", symbol="000660"))

    pending = store.unbaselined_cohorts()
    assert [(row["market"], row["issued_session"], row["outcome_session"]) for row in pending] == [
        ("KR", "20260821", "20260824")
    ]
    assert pending[0]["decided_n"] == 2

    _baseline(store)
    assert store.unbaselined_cohorts() == []
    assert store.unbaselined_cohorts(market="US") == []


def test_a_v2_ledger_written_before_the_baseline_table_still_opens(tmp_path) -> None:
    """가동 중인 v2 원장은 보조 테이블이 없어도 열려야 한다(스키마 버전은 올리지 않는다)."""
    path = tmp_path / "scorecard.sqlite3"
    store = SignalScorecardStore(path)
    store.record_signal(**_signal())
    connection = sqlite3.connect(path)
    try:
        connection.execute("DROP TABLE session_baselines")
        connection.commit()
        assert int(connection.execute("PRAGMA user_version").fetchone()[0]) == SCHEMA_VERSION
    finally:
        connection.close()

    reopened = SignalScorecardStore(path)

    assert reopened.get("s1")["outcome_status"] == "PENDING"
    assert reopened.session_baselines() == {}
    assert reopened.summarize("p1", 1)["baseline"]["status"] == "NOT_COMPUTED"
