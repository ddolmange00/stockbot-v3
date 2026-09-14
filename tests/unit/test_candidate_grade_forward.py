"""S9(d) 후보 등급/역행 태그 forward 정산 — 계약 이행·look-ahead 잠금(파일 접촉은 tmp_path).

잠그는 계약:
  · 진입 시가 = **결정 시각 이후에 처음 열리는 세션**의 시가. 결정 시각에 이미 열려 버린 세션의
    시가를 갈아치워도 결과가 **바뀌지 않는다**(뮤테이션 잠금 — 바뀌면 look-ahead 다).
  · 판정 지평·기준·지표는 **후보 파일에 동결된 계약**에서 읽는다(모듈이 정하지 않는다).
  · 지평이 캘린더에 미도래면 가격 소스에 그 미래 봉이 **있어도** 정산하지 않는다(``PENDING``).
  · 등급 행이 0 인 구파일과 계약이 갈린 파일은 **다른 사유**로 남는다(사유 날조 금지).
  · 표본이 계약 최소 관측에 못 미치면 ``INSUFFICIENT_SAMPLE`` — 방향을 말하지 않는다.
"""
from __future__ import annotations

import json

import pytest

from stockbot.learning.measurement import candidate_grade_forward as gf
from stockbot.learning.measurement.core_screen_forward import (
    BASIS_CLOSE_TO_CLOSE,
    BASIS_NEXT_OPEN_TO_CLOSE,
    STATUS_MEASURED,
    STATUS_PENDING,
)
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    GradeMeasurementContract,
    parse_candidate_file,
)
from stockbot.shared.paths import candidate_grade_forward_path

# 20260601 부터 30 거래일(주말·휴장 개념 없는 합성 캘린더 — "캐시에 있는 날짜의 순서"가 곧 거래일).
CALENDAR = [f"202606{day:02d}" for day in range(1, 31)]
FAMILY = {
    "liquidity": 50.0, "volume": 50.0, "trend": 50.0, "level": 50.0,
    "event": 50.0, "regime": 50.0, "risk": 50.0, "playbook": 50.0,
}


def _grade_block(grade: str, contract: GradeMeasurementContract) -> dict:
    return {
        "grade": grade,
        "axes_hit": [],
        "axes_missing": [],
        "basis": "UNMEASURED_PRIOR",
        "measurement_contract": contract.to_dict(),
    }


def _candidate(
    symbol: str,
    rank: int,
    *,
    grade: str | None = None,
    votes: tuple[str, ...] = (),
    contract: GradeMeasurementContract | None = None,
) -> dict:
    row: dict = {
        "symbol": symbol,
        "rank": rank,
        "context_score": 50.0,
        "intraday_potential_score": 50.0,
        "swing_context_score": 50.0,
        "candidate_types": ["SWING_BREAKOUT"],
        "engine_family_scores": dict(FAMILY),
        "allowed_playbooks": [],
        "key_levels": {},
        "activation_required": [],
        "risk_flags": [],
        "engine_votes": list(votes),
    }
    if grade is not None:
        row["candidate_grade"] = _grade_block(grade, contract or GradeMeasurementContract())
    return row


def _file(
    rows: list[dict],
    *,
    trading_date: str = "2026-06-02",
    created_at: str = "2026-06-02T07:00:00+00:00",
) -> dict:
    """후보 파일 원문(계약 파서를 그대로 통과해야 한다 — 테스트 전용 우회 없음)."""
    return {
        "schema_version": SCHEMA_VERSION,
        "trading_date": trading_date,
        "market": "KR",
        "scan_mode": "CLOSE",
        "created_at_utc": created_at,
        "expires_at": f"{trading_date}T23:00:00+00:00",
        "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
        "candidates": rows,
    }


class _Prices:
    """{symbol: {date: (open, close)}} + **조회 인자 감사**(look-ahead 잠금용)."""

    def __init__(self, table: dict[str, dict[str, tuple[float, float]]]):
        self._table = table
        self.calls: list[tuple[str, str, str]] = []

    def lookup(self, start: str, end: str, symbol: str):
        from stockbot.shared.contracts.daily_bar import DailyBar

        self.calls.append((symbol, start, end))
        rows = self._table.get(symbol)
        if rows is None:
            return ()
        return tuple(
            DailyBar(
                date=date,
                open=o,
                high=max(o, c),
                low=min(o, c),
                close=c,
                volume=1000.0,
            )
            for date, (o, c) in sorted(rows.items())
            if start <= date <= end
        )


def _flat_table(symbols: dict[str, float], dates: list[str]) -> dict:
    """종목별 일정 변화율 테이블 — 등급 순서와 수익 순서를 마음대로 붙이기 위한 합성 가격."""
    table: dict[str, dict[str, tuple[float, float]]] = {}
    for symbol, step in symbols.items():
        price = 10_000.0
        rows: dict[str, tuple[float, float]] = {}
        for date in dates:
            rows[date] = (price, price * (1.0 + step))
            price *= 1.0 + step
        table[symbol] = rows
    return table


# ══════════════════════════════════════════════════════════════════════════════════════
# look-ahead 잠금
# ══════════════════════════════════════════════════════════════════════════════════════


class TestLookAheadLock:
    def test_entry_open_is_first_session_after_decision(self):
        """09:13 KST 결정은 그날 시가를 이미 지나쳤다 → 다음 거래일 시가가 진입가."""
        after_open = gf.first_open_after("2026-06-02T00:13:00+00:00", CALENDAR[1:])
        before_open = gf.first_open_after("2026-06-01T23:50:00+00:00", CALENDAR[1:])
        assert after_open == "20260603"     # 09:13 KST 06-02 → 다음 세션
        assert before_open == "20260602"    # 08:50 KST 06-02 → 그날 시가 진입 가능

    def test_naive_decision_time_is_fail_loud(self):
        with pytest.raises(gf.CandidateGradeForwardError):
            gf.first_open_after("2026-06-02T00:13:00", CALENDAR)

    def test_open_before_decision_cannot_change_the_result(self):
        """결정 시각에 **이미 열린** 세션의 시가를 뒤흔들어도 정산 결과는 byte-동일해야 한다."""
        rows = [_candidate("000001", 1, grade="A"), _candidate("000002", 2, grade="C")]
        document = parse_candidate_file(
            _file(rows, trading_date="2026-06-02", created_at="2026-06-02T00:13:00+00:00")
        )
        table = _flat_table({"000001": 0.01, "000002": -0.01}, CALENDAR)
        clean = gf.evaluate_scan_file(
            document,
            source_file="clean.json",
            calendar=CALENDAR,
            price_lookup=_Prices(table).lookup,
            reference_horizons=(3,),
        )
        mutated = json.loads(json.dumps(table))
        # 06-02 세션은 결정(09:13 KST) 전에 이미 열렸다 → 그 시가는 진입가가 될 수 없다.
        for symbol in mutated:
            open_price, close = mutated[symbol]["20260602"]
            mutated[symbol]["20260602"] = (open_price * 5.0, close)
        after = gf.evaluate_scan_file(
            document,
            source_file="clean.json",
            calendar=CALENDAR,
            price_lookup=_Prices(mutated).lookup,
            reference_horizons=(3,),
        )
        assert clean.entry_open_date == "20260603"
        assert after.to_dict() == clean.to_dict()

    def test_entry_open_mutation_does_change_the_result(self):
        """대조 실험: **진입가로 쓰이는** 세션 시가를 흔들면 결과는 반드시 바뀐다(테스트가 문다)."""
        rows = [_candidate("000001", 1, grade="A"), _candidate("000002", 2, grade="C")]
        document = parse_candidate_file(
            _file(rows, trading_date="2026-06-02", created_at="2026-06-02T00:13:00+00:00")
        )
        table = _flat_table({"000001": 0.01, "000002": -0.01}, CALENDAR)
        clean = gf.evaluate_scan_file(
            document, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices(table).lookup, reference_horizons=(3,),
        )
        mutated = json.loads(json.dumps(table))
        for symbol in mutated:
            open_price, close = mutated[symbol]["20260603"]
            mutated[symbol]["20260603"] = (open_price * 5.0, close)
        after = gf.evaluate_scan_file(
            document, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices(mutated).lookup, reference_horizons=(3,),
        )
        assert after.to_dict() != clean.to_dict()

    def test_price_lookup_never_reaches_past_the_exit_date(self):
        """조회 인자 감사 — 시작은 스캔 거래일, 끝은 그 지평의 종료일뿐이다."""
        rows = [_candidate("000001", 1, grade="A")]
        document = parse_candidate_file(_file(rows))
        prices = _Prices(_flat_table({"000001": 0.01}, CALENDAR))
        gf.evaluate_scan_file(
            document, source_file="f.json", calendar=CALENDAR,
            price_lookup=prices.lookup, reference_horizons=(3, 5),
        )
        assert prices.calls, "가격 조회가 한 번도 없었다면 이 감사는 무의미하다"
        for _symbol, start, end in prices.calls:
            assert start == "20260602"
            # 계약 primary(+21) + 참고 +3/+5 의 종료일 셋뿐 — 그 너머는 조회하지 않는다.
            assert end in {"20260605", "20260607", "20260623"}

    def test_future_bars_do_not_settle_an_unarrived_horizon(self):
        """가격 소스에 미래 봉이 **있어도** 캘린더가 도달 안 했으면 정산하지 않는다."""
        rows = [_candidate("000001", 1, grade="A")]
        document = parse_candidate_file(_file(rows))
        prices = _Prices(_flat_table({"000001": 0.01}, CALENDAR))   # 30일치 전부 보유
        short_calendar = CALENDAR[:5]                                # 캐시는 5일까지만
        evaluation = gf.evaluate_scan_file(
            document, source_file="f.json", calendar=short_calendar,
            price_lookup=prices.lookup, reference_horizons=(),
        )
        primary = evaluation.horizons[0]
        assert primary.is_primary and primary.horizon_days == 21
        assert primary.status == STATUS_PENDING
        assert gf.PENDING_HORIZON_NOT_ARRIVED in primary.pending_reason
        assert prices.calls == []       # 미도래 지평은 가격을 조회조차 하지 않는다


# ══════════════════════════════════════════════════════════════════════════════════════
# 동결 계약 이행
# ══════════════════════════════════════════════════════════════════════════════════════


class TestFrozenContract:
    def test_primary_horizon_comes_from_the_file(self):
        contract = GradeMeasurementContract(horizon_days=3)
        rows = [_candidate("000001", 1, grade="A", contract=contract)]
        document = parse_candidate_file(_file(rows))
        evaluation = gf.evaluate_scan_file(
            document, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices(_flat_table({"000001": 0.01}, CALENDAR)).lookup,
            reference_horizons=(5,),
        )
        primary = [h for h in evaluation.horizons if h.is_primary]
        assert [h.horizon_days for h in primary] == [3]
        assert [h.horizon_days for h in evaluation.horizons if not h.is_primary] == [5]
        assert evaluation.contract.horizon_days == 3

    def test_no_graded_candidate_and_contract_conflict_are_different_reasons(self):
        plain = parse_candidate_file(_file([_candidate("000001", 1)]))
        blank = gf.evaluate_scan_file(
            plain, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices({}).lookup,
        )
        assert blank.blank_reason == gf.BLANK_NO_GRADED_CANDIDATE

        conflicted = parse_candidate_file(
            _file([
                _candidate("000001", 1, grade="A"),
                _candidate(
                    "000002", 2, grade="B", contract=GradeMeasurementContract(horizon_days=5)
                ),
            ])
        )
        clash = gf.evaluate_scan_file(
            conflicted, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices({}).lookup,
        )
        assert clash.blank_reason == gf.BLANK_CONTRACT_CONFLICT
        assert clash.graded_count == 2      # 구성 사실은 보존한다(숨기지 않는다)

    def test_scan_date_outside_cache_calendar_is_honest_blank(self):
        document = parse_candidate_file(
            _file([_candidate("000001", 1, grade="A")], trading_date="2026-07-01",
                  created_at="2026-07-01T07:00:00+00:00")
        )
        evaluation = gf.evaluate_scan_file(
            document, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices({}).lookup,
        )
        assert "일봉 캐시 거래일 목록에 없다" in evaluation.blank_reason
        assert evaluation.horizons == ()


# ══════════════════════════════════════════════════════════════════════════════════════
# 측정
# ══════════════════════════════════════════════════════════════════════════════════════


class TestMeasurement:
    def _evaluate(self, rows, table, *, horizon=3):
        document = parse_candidate_file(
            _file(rows, trading_date="2026-06-02", created_at="2026-06-02T07:00:00+00:00")
        )
        return gf.evaluate_scan_file(
            document, source_file="f.json", calendar=CALENDAR,
            price_lookup=_Prices(table).lookup, reference_horizons=(horizon,),
        )

    def test_rank_ic_is_positive_when_grade_orders_returns(self):
        contract = GradeMeasurementContract(horizon_days=3)
        rows = [
            _candidate("000001", 1, grade="A", contract=contract),
            _candidate("000002", 2, grade="B", contract=contract),
            _candidate("000003", 3, grade="C", contract=contract),
        ]
        table = _flat_table({"000001": 0.02, "000002": 0.01, "000003": -0.01}, CALENDAR)
        evaluation = self._evaluate(rows, table)
        primary = next(h for h in evaluation.horizons if h.is_primary)
        assert primary.status == STATUS_MEASURED
        assert primary.ic(BASIS_NEXT_OPEN_TO_CLOSE) == pytest.approx(1.0)
        assert primary.ic(BASIS_CLOSE_TO_CLOSE) == pytest.approx(1.0)
        cohorts = {
            c.grade: c for c in primary.cohorts if c.basis == BASIS_NEXT_OPEN_TO_CLOSE
        }
        assert cohorts["A"].mean_return > cohorts["B"].mean_return > cohorts["C"].mean_return
        assert cohorts["C"].hit_rate == 0.0
        assert all(c.n == c.listed == 1 for c in cohorts.values())

    def test_grade_axis_is_ordinal_not_rank_order(self):
        """등급이 뒤집힌 순위로 실려도 IC 는 **등급** 기준이다(순위 재사용 금지)."""
        contract = GradeMeasurementContract(horizon_days=3)
        rows = [
            _candidate("000001", 1, grade="C", contract=contract),   # 1위인데 C
            _candidate("000002", 2, grade="A", contract=contract),
        ]
        table = _flat_table({"000001": -0.01, "000002": 0.02}, CALENDAR)
        evaluation = self._evaluate(rows, table)
        primary = next(h for h in evaluation.horizons if h.is_primary)
        cohorts = {c.grade: c for c in primary.cohorts if c.basis == BASIS_NEXT_OPEN_TO_CLOSE}
        assert cohorts["A"].mean_return > 0 > cohorts["C"].mean_return

    def test_counter_trend_relative_is_against_same_scan_peers(self):
        contract = GradeMeasurementContract(horizon_days=3)
        rows = [
            _candidate(
                "000001", 1, grade="A", contract=contract,
                votes=(gf.COUNTER_TREND_TAGS[0],),
            ),
            _candidate("000002", 2, grade="B", contract=contract),
            _candidate("000003", 3, grade="C", contract=contract),
        ]
        table = _flat_table({"000001": 0.02, "000002": 0.0, "000003": 0.0}, CALENDAR)
        evaluation = self._evaluate(rows, table)
        primary = next(h for h in evaluation.horizons if h.is_primary)
        contrast = next(
            c for c in primary.tag_contrasts
            if c.basis == BASIS_NEXT_OPEN_TO_CLOSE and c.tag == gf.COUNTER_TREND_TAGS[0]
        )
        assert contrast.control == gf.CONTROL_SAME_SCAN_PEERS
        assert contrast.tagged_n == 1 and contrast.peer_n == 2
        assert contrast.relative_mean == pytest.approx(contrast.tagged_mean - contrast.peer_mean)
        assert contrast.relative_mean > 0
        # 태그가 하나도 없으면 대조 자체를 만들지 않는다(빈 행 위장 금지).
        assert all(c.tag != gf.COUNTER_TREND_TAGS[1] for c in primary.tag_contrasts)

    def test_missing_exit_bar_is_counted_not_silently_dropped(self):
        contract = GradeMeasurementContract(horizon_days=3)
        rows = [
            _candidate("000001", 1, grade="A", contract=contract),
            _candidate("000002", 2, grade="A", contract=contract),
        ]
        table = _flat_table({"000001": 0.01, "000002": 0.01}, CALENDAR)
        del table["000002"]["20260605"]     # +3 거래일 종료봉 소실(거래정지)
        evaluation = self._evaluate(rows, table)
        primary = next(h for h in evaluation.horizons if h.is_primary)
        cohort = next(
            c for c in primary.cohorts
            if c.grade == "A" and c.basis == BASIS_NEXT_OPEN_TO_CLOSE
        )
        assert cohort.listed == 2 and cohort.n == 1
        assert cohort.dropped.get("no_exit_bar") == 1

    def test_duplicate_symbol_is_deduped_and_counted(self):
        contract = GradeMeasurementContract(horizon_days=3)
        rows = [
            _candidate("000001", 1, grade="A", contract=contract),
            _candidate("000001", 2, grade="C", contract=contract),
        ]
        document = parse_candidate_file(_file(rows))
        graded, dropped = gf.graded_rows(document)
        assert [row.grade for row in graded] == ["A"]
        assert dropped[gf.DROP_DUPLICATE_SYMBOL] == 1


# ══════════════════════════════════════════════════════════════════════════════════════
# 축적 판정
# ══════════════════════════════════════════════════════════════════════════════════════


def _measured_evaluation(month: str, ic: float, *, contract: GradeMeasurementContract):
    return gf.ScanEvaluation(
        market="KR",
        scan_mode="CLOSE",
        trading_date=f"{month}-15",
        decision_at_utc=f"{month}-15T07:00:00+00:00",
        source_file=f"KR_CLOSE_{month}-15.json",
        contract=contract,
        graded_count=10,
        horizons=(
            gf.GradeHorizon(
                horizon_days=contract.horizon_days,
                is_primary=True,
                status=STATUS_MEASURED,
                exit_date="20260630",
                rank_ic={contract.basis: ic, BASIS_CLOSE_TO_CLOSE: ic},
            ),
        ),
    )


class TestVerdict:
    def test_insufficient_sample_until_the_contract_minimum(self):
        contract = GradeMeasurementContract()
        evaluations = [
            _measured_evaluation(f"2026-{month:02d}", 0.2, contract=contract)
            for month in range(1, 12)       # 11 개월 = 계약 최소(12) 미달
        ]
        verdict = gf.summarize_verdict(evaluations, contract=contract)
        assert verdict.status == gf.VERDICT_INSUFFICIENT_SAMPLE
        assert verdict.conclusion == gf.CONCLUSION_NONE
        assert len(verdict.observed_months) == 11
        assert "11/12" in verdict.reason

    def test_same_month_scans_count_as_one_observation(self):
        contract = GradeMeasurementContract()
        evaluations = [
            _measured_evaluation("2026-01", 0.1, contract=contract),
            _measured_evaluation("2026-01", 0.3, contract=contract),
        ]
        verdict = gf.summarize_verdict(evaluations, contract=contract)
        assert verdict.observed_months == ("2026-01",)
        assert verdict.monthly_rank_ic[0][1] == pytest.approx(0.2)

    def test_measured_verdict_reads_direction_only_after_the_minimum(self):
        contract = GradeMeasurementContract()
        ics = [0.20, 0.25, 0.18, 0.22, 0.19, 0.24, 0.21, 0.23, 0.20, 0.22, 0.19, 0.25]
        evaluations = [
            _measured_evaluation(f"2026-{month:02d}", ic, contract=contract)
            for month, ic in enumerate(ics, start=1)
        ]
        verdict = gf.summarize_verdict(evaluations, contract=contract)
        assert verdict.status == gf.VERDICT_MEASURED
        assert verdict.conclusion == gf.CONCLUSION_POSITIVE
        assert verdict.t_stat > contract.min_abs_t

    def test_pending_horizons_never_enter_the_sample(self):
        contract = GradeMeasurementContract()
        pending = gf.ScanEvaluation(
            market="KR", scan_mode="CLOSE", trading_date="2026-01-15",
            decision_at_utc="2026-01-15T07:00:00+00:00", source_file="f.json",
            contract=contract, graded_count=10,
            horizons=(
                gf.GradeHorizon(
                    horizon_days=21, is_primary=True, status=STATUS_PENDING,
                    pending_reason="horizon_not_arrived: 미도래",
                ),
            ),
        )
        verdict = gf.summarize_verdict([pending], contract=contract)
        assert verdict.observed_months == ()
        assert verdict.mean_rank_ic is None


# ══════════════════════════════════════════════════════════════════════════════════════
# 영속 · 전량 재생
# ══════════════════════════════════════════════════════════════════════════════════════


class _Cache:
    """``TradingCalendarSource`` 최소 구현(fixture) — 캘린더 판독 + per-symbol history."""

    def __init__(self, calendar: list[str], prices: _Prices):
        self._calendar = calendar
        self._prices = prices

    def load_cached_trading_days(self, *, limit=None, end_date=None, since=None):
        dates = list(self._calendar)
        if since is not None:
            dates = [d for d in dates if d >= since]
        return dates

    def history_fetch(self, start: str, end: str, ticker: str):
        return self._prices.lookup(start, end, ticker)

    def price_basis_counts(self, dates):
        return {"raw": len(dates)}


class TestPersistence:
    def _write_candidates(self, tmp_path, document: dict, name: str) -> None:
        root = tmp_path / "observe" / "candidates"
        root.mkdir(parents=True, exist_ok=True)
        (root / name).write_text(json.dumps(document, ensure_ascii=False), encoding="utf-8")

    def test_rebuild_writes_the_learning_ledger_and_reads_back(self, tmp_path):
        contract = GradeMeasurementContract(horizon_days=3)
        self._write_candidates(
            tmp_path,
            _file(
                [
                    _candidate("000001", 1, grade="A", contract=contract),
                    _candidate("000002", 2, grade="C", contract=contract),
                ]
            ),
            "KR_CLOSE_2026-06-02.json",
        )
        cache = _Cache(
            CALENDAR, _Prices(_flat_table({"000001": 0.02, "000002": -0.01}, CALENDAR))
        )
        rebuild = gf.rebuild_grade_forward_report(
            cache=cache,
            calendar=CALENDAR,
            generated_at_utc="2026-07-01T00:00:00+00:00",
            observe_dir=tmp_path / "observe",
            learning_dir=tmp_path / "learning",
            reference_horizons=(3,),
        )
        assert rebuild.path == candidate_grade_forward_path(tmp_path / "learning")
        # 파일이 동결한 계약이 +3 이라 primary 하나뿐이고(참고 지평도 같은 값이라 중복 제거),
        # 그 지평은 캘린더 안에 있으므로 전부 측정된다.
        assert rebuild.measured_horizons == 1
        assert rebuild.pending_horizons == 0
        raw = gf.read_grade_forward_report(rebuild.path)
        assert raw is not None
        assert raw["schema"] == gf.CANDIDATE_GRADE_FORWARD_SCHEMA
        assert raw["price_basis_counts"] == {"raw": len(CALENDAR)}
        assert raw["verdict"]["status"] == gf.VERDICT_INSUFFICIENT_SAMPLE
        assert raw["control"] == gf.CONTROL_SAME_SCAN_PEERS
        assert raw["grade_scores"] == {"A": 3.0, "B": 2.0, "C": 1.0}

    def test_rebuild_is_idempotent(self, tmp_path):
        contract = GradeMeasurementContract(horizon_days=3)
        self._write_candidates(
            tmp_path, _file([_candidate("000001", 1, grade="A", contract=contract)]),
            "KR_CLOSE_2026-06-02.json",
        )
        cache = _Cache(CALENDAR, _Prices(_flat_table({"000001": 0.02}, CALENDAR)))
        kwargs = {
            "cache": cache, "calendar": CALENDAR,
            "generated_at_utc": "2026-07-01T00:00:00+00:00",
            "observe_dir": tmp_path / "observe", "learning_dir": tmp_path / "learning",
            "reference_horizons": (3,),
        }
        first = gf.rebuild_grade_forward_report(**kwargs).path.read_text(encoding="utf-8")
        second = gf.rebuild_grade_forward_report(**kwargs).path.read_text(encoding="utf-8")
        assert first == second

    def test_unreadable_candidate_file_is_counted_not_swallowed(self, tmp_path):
        root = tmp_path / "observe" / "candidates"
        root.mkdir(parents=True)
        (root / "KR_CLOSE_2026-06-02.json").write_text("{not json", encoding="utf-8")
        documents, skipped = gf.load_candidate_documents(tmp_path / "observe")
        assert documents == []
        assert skipped and skipped[0][0] == "KR_CLOSE_2026-06-02.json"
        assert skipped[0][1].startswith(gf.SKIP_UNREADABLE)

    def test_foreign_schema_is_not_read_as_a_report(self, tmp_path):
        path = tmp_path / "other.json"
        path.write_text(json.dumps({"schema": "something_else.v1"}), encoding="utf-8")
        assert gf.read_grade_forward_report(path) is None
        assert gf.read_grade_forward_report(tmp_path / "missing.json") is None


# --------------------------------------------------------------------------- #
# S11-g: engine_votes 혼합 타입 · 시장 축(US)
# --------------------------------------------------------------------------- #
US_CALENDAR = [f"202606{day:02d}" for day in range(1, 31)]


def _us_file(
    rows: list[dict],
    *,
    trading_date: str = "2026-06-02",
    created_at: str = "2026-06-02T12:00:00+00:00",
) -> dict:
    """US 후보 파일 원문 — 계약 파서를 그대로 통과한다(테스트 전용 우회 없음)."""
    document = _file(rows, trading_date=trading_date, created_at=created_at)
    document["market"] = "US"
    return document


class TestMixedEngineVotes:
    """``engine_votes`` 에 provenance dict 가 섞여도 정산은 죽지 않고, dict 는 태그가 아니다."""

    def test_dict_votes_do_not_crash_and_are_not_counted_as_tags(self):
        row = _candidate(
            "AAPL", 1, grade="B",
            votes=(gf.TAG_COUNTER_TREND_LEADER,),
        )
        row["engine_votes"] = [
            {"engine": "US_RESIDUAL_MOMENTUM", "family": "residual_momentum", "pctile": 91.0},
            gf.TAG_COUNTER_TREND_LEADER,
        ]
        document = parse_candidate_file(_us_file([row]))
        rows, dropped = gf.graded_rows(document)     # 구 코드: TypeError(unhashable dict)
        assert dropped == {}
        assert rows[0].tags == frozenset({gf.TAG_COUNTER_TREND_LEADER})

    def test_tag_counts_see_the_string_tag_inside_a_mixed_vote_list(self):
        row = _candidate("AAPL", 1, grade="B")
        row["engine_votes"] = [
            {"engine": "US_SECTOR_RS", "pctile": 50.0},
            gf.TAG_COUNTER_TREND_LEADER,
        ]
        evaluation = gf.evaluate_scan_file(
            parse_candidate_file(_us_file([row])),
            source_file="US_CLOSE_2026-06-02.json",
            calendar=US_CALENDAR,
            price_lookup=_Prices({}).lookup,
        )
        assert evaluation.tag_counts[gf.TAG_COUNTER_TREND_LEADER] == 1


class TestMarketSessionOpen:
    """진입 시가일은 **그 시장의 개장시각**으로 고른다(KR 규약을 미장에 쓰지 않는다)."""

    def test_us_premarket_decision_enters_the_same_session_open(self):
        # 2026-06-02 12:00Z = 08:00 ET(개장 전) → 그날 09:30 ET 시가로 진입 가능.
        document = parse_candidate_file(_us_file([_candidate("AAPL", 1, grade="A")]))
        evaluation = gf.evaluate_scan_file(
            document,
            source_file="US_CLOSE_2026-06-02.json",
            calendar=US_CALENDAR,
            price_lookup=_Prices({}).lookup,
        )
        assert evaluation.entry_open_date == "20260602"
        # 같은 시각을 KR 규약(09:00 KST = 2026-06-02 00:00Z)으로 재면 그날 개장이 이미 지나
        # 다음 거래일이 된다 — 두 시장을 한 규약으로 재면 진입가가 통째로 바뀐다는 증명.
        kr_open, kr_tz = gf.MARKET_SESSION_OPEN["KR"]
        assert gf.first_open_after(
            document.created_at_utc, US_CALENDAR, session_open=kr_open, tz=kr_tz,
        ) == "20260603"

    def test_us_decision_after_the_open_rolls_to_the_next_session(self):
        # 2026-06-02 14:00Z = 10:00 ET(개장 후) → 그날 시가는 이미 지나갔다.
        document = parse_candidate_file(
            _us_file([_candidate("AAPL", 1, grade="A")], created_at="2026-06-02T14:00:00+00:00")
        )
        evaluation = gf.evaluate_scan_file(
            document,
            source_file="US_CLOSE_2026-06-02.json",
            calendar=US_CALENDAR,
            price_lookup=_Prices({}).lookup,
        )
        assert evaluation.entry_open_date == "20260603"

    def test_an_unknown_market_fails_loud_instead_of_borrowing_a_calendar(self):
        document = parse_candidate_file(_file([_candidate("000001", 1, grade="A")]))
        object.__setattr__(document, "market", "XX")
        with pytest.raises(gf.CandidateGradeForwardError):
            gf.evaluate_scan_file(
                document,
                source_file="XX.json",
                calendar=CALENDAR,
                price_lookup=_Prices({}).lookup,
            )


class TestMarketSweep:
    """운영 슬롯 1회가 KR 과 US 를 각자의 원장·캘린더로 정산한다(시장당 리포트 1개)."""

    def _write(self, root, document: dict, name: str) -> None:
        candidates = root / "candidates"
        candidates.mkdir(parents=True, exist_ok=True)
        (candidates / name).write_text(json.dumps(document, ensure_ascii=False), encoding="utf-8")

    def test_us_candidates_are_settled_into_the_us_learning_ledger(self, tmp_path, monkeypatch):
        contract = GradeMeasurementContract(horizon_days=3)
        kr_observe = tmp_path / "data" / "observe"
        us_observe = tmp_path / "data" / "us" / "observe"
        self._write(
            kr_observe, _file([_candidate("000001", 1, grade="A", contract=contract)]),
            "KR_CLOSE_2026-06-02.json",
        )
        self._write(
            us_observe, _us_file([_candidate("AAPL", 1, grade="B", contract=contract)]),
            "US_CLOSE_2026-06-02.json",
        )
        caches = {
            "KR": _Cache(CALENDAR, _Prices(_flat_table({"000001": 0.02}, CALENDAR))),
            "US": _Cache(US_CALENDAR, _Prices(_flat_table({"AAPL": 0.03}, US_CALENDAR))),
        }
        seen: list[tuple[str, object]] = []

        def fake_cache(market, state_dir):
            seen.append((market, state_dir))
            return caches[market]

        monkeypatch.setattr(gf, "_price_cache", fake_cache)
        rebuild = gf.settle_candidate_grade_forward(
            generated_at_utc="2026-07-01T00:00:00+00:00",
            state_dir=tmp_path / "data" / "state",
            observe_dir=kr_observe,
            learning_dir=tmp_path / "data" / "learning",
        )
        assert [market for market, _dir in seen] == ["KR", "US"]
        # US 루트는 KR 루트 **옆**에서 파생된다(워커 규약과 같은 파생).
        assert seen[1][1] == tmp_path / "data" / "us" / "state"
        assert rebuild.report.market == "KR"
        assert rebuild.other_markets and rebuild.other_markets[0].report.market == "US"
        us = rebuild.other_markets[0]
        assert us.path == candidate_grade_forward_path(tmp_path / "data" / "us" / "learning")
        assert us.report.price_source == gf.US_PRICE_SOURCE
        assert us.report.evaluations[0].graded_count == 1
        assert us.measured_horizons >= 1
        saved = gf.read_grade_forward_report(us.path)
        assert saved is not None and saved["market"] == "US"

    def test_missing_us_root_is_a_stated_skip_not_a_fake_empty_report(self, tmp_path, monkeypatch):
        kr_observe = tmp_path / "data" / "observe"
        self._write(kr_observe, _file([_candidate("000001", 1)]), "KR_CLOSE_2026-06-02.json")
        monkeypatch.setattr(
            gf, "_price_cache",
            lambda market, state_dir: _Cache(CALENDAR, _Prices({})),
        )
        rebuild = gf.settle_candidate_grade_forward(
            generated_at_utc="2026-07-01T00:00:00+00:00",
            state_dir=tmp_path / "data" / "state",
            observe_dir=kr_observe,
            learning_dir=tmp_path / "data" / "learning",
        )
        assert rebuild.other_markets == ()
        assert rebuild.skipped_markets and rebuild.skipped_markets[0][0] == "US"
        assert not candidate_grade_forward_path(
            tmp_path / "data" / "us" / "learning"
        ).exists()


# --------------------------------------------------------------------------- #
# W1-fix: 정산기의 시간축 = **관측일**(생산자가 대상 세션을 스탬프해도 동결 계약은 안 움직인다)
# --------------------------------------------------------------------------- #


def test_loader_anchors_the_scan_date_on_the_observation_not_the_target_session(tmp_path):
    """US CLOSE 파일의 ``trading_date`` 는 다음 세션이다(2026-09-05 생산자 수리).

    정산기의 ``trading_date`` 는 ①CLOSE_TO_CLOSE 기준봉 ②지평 기점 ③월 버킷 세 자리를 동시에
    쥐므로 대상 세션으로 따라가면 동결 판정 계약이 조용히 이동한다. 판독 시점에 관측일로 되돌린다.
    """
    root = tmp_path / "observe" / "candidates"
    root.mkdir(parents=True)
    document = _file([_candidate("AAPL", 1, grade="A")], trading_date="2026-06-02")
    document["market"] = "US"
    document["trading_date"] = "2026-06-03"           # 대상 세션(다음 개장일)
    document["observed_trading_date"] = "2026-06-02"  # 관측일
    (root / "US_CLOSE_2026-06-02.json").write_text(
        json.dumps(document, ensure_ascii=False), encoding="utf-8",
    )
    documents, skipped = gf.load_candidate_documents(tmp_path / "observe", market="US")
    assert skipped == []
    assert [d.trading_date for _n, d in documents] == ["2026-06-02"]


def test_loader_leaves_files_without_the_observed_key_untouched(tmp_path):
    """구 파일·KR 파일은 두 날짜가 같아 판독이 아무것도 바꾸지 않는다(회귀 0)."""
    root = tmp_path / "observe" / "candidates"
    root.mkdir(parents=True)
    (root / "KR_CLOSE_2026-06-02.json").write_text(
        json.dumps(_file([_candidate("005930", 1, grade="A")], trading_date="2026-06-02")),
        encoding="utf-8",
    )
    documents, _skipped = gf.load_candidate_documents(tmp_path / "observe")
    assert [d.trading_date for _n, d in documents] == ["2026-06-02"]
