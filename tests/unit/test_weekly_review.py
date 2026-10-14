"""STR-8 주간 회고 producer — 손실 4분류 · 준수율 · 스코어보드 · 강제 의제 · 판정 창.

네트워크·LLM 0(보유 이벤트 표면은 주입 fetch · 루프백 테스트 서버). ClosedTrade 계약 객체를 직접 조립해 분류 규칙만 검증한다.
"""
from __future__ import annotations

from datetime import date, datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.learning.measurement import weekly_review as wr
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    ClosedTrade,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    PnlAttribution,
    TradeFill,
    TradeSide,
    TradeStatus,
)

_KST = ZoneInfo("Asia/Seoul")


def _surface_body(market: str, *, serving: bool = True, symbols=("005930",), accumulate_rows=None) -> dict:
    """stock-surface ``ui.runtime_holding_events.v1`` 봉투(Rust 생산자 모양 — holdings.rs ``project``)."""
    accumulate = (
        {"status": "ABSENT", "rows": [], "blank_reason": "§7-2 재평가 기한 생산자 없음"}
        if accumulate_rows is None else {"status": "LIVE", "rows": accumulate_rows, "blank_reason": None}
    )
    if serving:
        data = {
            "market": market, "trading_date": "2026-09-18",
            "holdings_source": {"kind": "RUST_RUNTIME", "status": "SERVING", "blank_reason": None},
            "holdings": [{"instrument_id": f"{market}:{s}", "symbol": s} for s in symbols],
            "holdings_status": "SERVING", "holdings_blank_reason": None,
            "symbols": list(symbols), "unattributed": [], "earnings_today": [],
            "axes": {
                "earnings": {"status": "LIVE", "rows": [], "blank_reason": None},
                "accumulate_review": accumulate,
            },
        }
    else:
        reason = "러너 heartbeat 가 멈춤 — 러너 미가동, 마지막 장부를 오늘의 보유로 쓰지 않음"
        data = {
            "market": market, "trading_date": "2026-09-18",
            "holdings_source": {
                "kind": "RUST_RUNTIME", "status": "RUNTIME_NOT_SERVING", "blank_reason": reason,
            },
            "holdings": None, "holdings_status": "RUNTIME_NOT_SERVING", "holdings_blank_reason": reason,
            "symbols": None, "unattributed": None, "earnings_today": None,
            "axes": {
                "earnings": {"status": "NOT_READY", "rows": None, "blank_reason": reason},
                "accumulate_review": accumulate,
            },
        }
    return {
        "schema": wr.RUNTIME_HOLDING_EVENTS_SCHEMA, "snapshot_id": "0123456789abcdef",
        "generated_at": "2026-09-18T01:00:00Z", "source": {"kind": "RUNTIME", "files": []},
        "data": data,
    }


def _events(**bodies) -> dict:
    """시장별 응답으로 ``read_runtime_holding_events`` 를 돌린 결과(네트워크 없음)."""
    def fetch(url: str, timeout: float):
        market = url.rsplit("market=", 1)[1]
        body = bodies.get(market)
        if body is None:
            raise ConnectionRefusedError("표면 꺼짐")
        return body
    return wr.read_runtime_holding_events("http://127.0.0.1:9120", fetch=fetch)


def _trade(
    trade_id: str,
    *,
    setup: str = "SWING_BREAKOUT",
    net_r: float = -0.5,
    net_krw: float = -50_000.0,
    exit_reason: ExitReason = ExitReason.PROTECTIVE_STOP_HIT,
    exit_day: str = "2026-09-09",
    final_stop: float = 95_000.0,
) -> ClosedTrade:
    entry = EntrySnapshot(
        trade_id=trade_id,
        symbol="005930",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts="2026-09-08T00:30:00+00:00",
        target_qty=10,
        entry_avg_fill_price_krw=100_000.0,
        initial_stop_price_krw=95_000.0,
        initial_risk_per_share_krw=5_000.0,
        setup_archetype=setup,
        strategy_id="S04_swing_breakout",
    )
    return ClosedTrade(
        entry=entry,
        status=TradeStatus.CLOSED,
        outcome=ClosedOutcome(
            exit_reason=exit_reason,
            exit_tier=ExitTier.FINAL,
            closed_qty=10,
            exit_decision_ts=f"{exit_day}T05:00:00+00:00",
            exit_avg_fill_price_krw=95_000.0,
            final_stop_price_krw=final_stop,
            risk_per_share=5_000.0,
            planned_risk_per_share=5_000.0,
            pnl=PnlAttribution(
                realized_gross_pnl_krw=net_krw,
                realized_net_pnl_krw=net_krw,
                realized_r_multiple=net_r,
            ),
        ),
        fills=(
            TradeFill(side=TradeSide.LONG, qty=10, price_krw=100_000.0,
                      ts="2026-09-08T00:30:00+00:00"),
            TradeFill(side=TradeSide.LONG, qty=10, price_krw=95_000.0,
                      ts=f"{exit_day}T05:00:00+00:00"),
        ),
    )


def test_review_period_is_the_iso_week_that_just_closed() -> None:
    # 2026-09-20 = 일요일. 회고 구간은 그 주 월~일이다(다음 주로 넘기지 않는다).
    assert wr.review_period(date(2026, 9, 20)) == (date(2026, 9, 14), date(2026, 9, 20))
    assert wr.iso_week_key(date(2026, 9, 20)) == "2026-W38"


def test_monthly_decision_window_is_the_first_sunday() -> None:
    assert wr.monthly_decision_window(date(2026, 9, 6))["is_window"] is True
    assert wr.monthly_decision_window(date(2026, 9, 13))["is_window"] is False
    assert wr.monthly_decision_window(date(2026, 9, 13))["first_sunday"] == "2026-09-06"


def test_excluded_exit_reasons_go_to_the_data_defect_bucket() -> None:
    """측정 제외 사유(§11)는 규칙 판정 3통에 섞이지 않는다."""
    losses = wr.classify_losses([
        _trade("t1", exit_reason=ExitReason.DATA_STALE_FORCED_EXIT),
    ])
    assert losses["counts"][wr.BUCKET_DATA_DEFECT] == 1
    assert losses["counts"][wr.BUCKET_RULE_VIOLATION] == 0
    assert losses["eligible_total"] == 0
    assert losses["compliance_rate"] is None       # 표본 0 = 준수율 없음(100% 아님)


def test_a_loss_beyond_the_risk_budget_is_a_rule_violation() -> None:
    losses = wr.classify_losses([_trade("t1", net_r=-1.8)])
    row = losses["buckets"][wr.BUCKET_RULE_VIOLATION][0]
    assert row["reasons"] == [wr.VIOLATION_RISK_BUDGET]
    assert losses["compliance_rate"] == 0.0


def test_a_lowered_stop_is_a_rule_violation() -> None:
    """§7 불변식: 롱 스탑은 올릴 수만 있다. 최종 스탑 < 진입 스탑 = 집행이 명세를 어긴 것."""
    losses = wr.classify_losses([_trade("t1", final_stop=90_000.0)])
    assert losses["buckets"][wr.BUCKET_RULE_VIOLATION][0]["reasons"] == [wr.VIOLATION_STOP_LOWERED]


def test_a_raised_stop_and_a_normal_loss_are_variance_not_violation() -> None:
    losses = wr.classify_losses([_trade("t1", final_stop=97_000.0, net_r=-0.6)])
    assert losses["counts"][wr.BUCKET_RULE_VIOLATION] == 0
    assert losses["counts"][wr.BUCKET_NORMAL_VARIANCE] == 1
    assert losses["compliance_rate"] == 1.0


def test_a_repeating_negative_setup_becomes_rule_wrong_only_with_enough_sample() -> None:
    two = [_trade("t1", net_r=-0.5), _trade("t2", net_r=-0.5)]
    assert wr.classify_losses(two)["counts"][wr.BUCKET_RULE_WRONG] == 0   # n<3 = 분산

    three = [*two, _trade("t3", net_r=-0.5)]
    losses = wr.classify_losses(three)
    assert losses["counts"][wr.BUCKET_RULE_WRONG] == 3
    assert losses["negative_setups"] == ["SWING_BREAKOUT"]


def test_scoreboard_stays_silent_without_a_sample() -> None:
    board = wr.hypothesis_scoreboard([])
    assert board["sample"] == 0
    assert "표본 부족" in board["blank_reason"]
    assert board["by_setup"] == []


def test_scoreboard_groups_by_setup_and_strategy() -> None:
    board = wr.hypothesis_scoreboard([_trade("t1", net_r=-0.5), _trade("t2", net_r=1.5)])
    assert board["by_setup"] == [
        {"key": "SWING_BREAKOUT", "n": 2, "net_r_sum": 1.0, "net_r_avg": 0.5, "wins": 1}
    ]
    assert board["by_strategy"][0]["key"] == "S04_swing_breakout"


def test_build_weekly_review_lifts_expired_accumulate_reviews_into_forced_agenda(tmp_path) -> None:
    events = _events(
        KR=_surface_body("KR", accumulate_rows=[
            {"symbol": "005930", "next_review_at": "2026-08-01", "due": True, "hard_due": False},
            {"symbol": "000660", "next_review_at": "2026-12-01", "due": False, "hard_due": False},
        ]),
        US=_surface_body("US", symbols=()),
    )
    review = wr.build_weekly_review(
        trades=[_trade("t1", net_r=-1.8, exit_day="2026-09-16")],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        holding_events=events,
        nominal_equity_krw=20_000_000.0,
        today=date(2026, 9, 20),
    )
    assert review["schema_version"] == "weekly_review.v1"
    assert review["period"] == {"start": "2026-09-14", "end": "2026-09-20"}
    assert review["loss_classification"]["counts"][wr.BUCKET_RULE_VIOLATION] == 1
    kinds = [row["kind"] for row in review["forced_agenda"]]
    assert kinds == ["accumulate_review_due"]
    assert "005930" in review["forced_agenda"][0]["detail"]
    # 규칙 변경은 제안까지만 — 이 산출은 어떤 파라미터도 바꾸지 않는다.
    assert all(row["status"] == "PROPOSED_ONLY" for row in review["rule_change_proposals"])
    assert review["portfolio"]["status"] == "OFFLINE"        # 토스 스냅샷 없음 = 정직


def test_trades_outside_the_week_are_not_counted(tmp_path) -> None:
    review = wr.build_weekly_review(
        trades=[_trade("t1", exit_day="2026-09-01")],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        holding_events=None,
        nominal_equity_krw=None,
        today=date(2026, 9, 20),
    )
    assert review["loss_classification"]["closed_total"] == 0


def test_refresh_writes_one_file_per_week(tmp_path) -> None:
    review = wr.refresh_weekly_review(
        learning_dir=tmp_path / "learning",
        ledger_partition_dir=tmp_path / "ledger" / "counterfactual",
        surface_url=None,
        nominal_equity_krw=None,
        now=datetime(2026, 9, 20, 10, 0, tzinfo=_KST),
    )
    dest = tmp_path / "learning" / "weekly_review" / "2026-09-20.json"
    assert dest.is_file()
    assert review["week"] == "2026-W38"


def test_telegram_summary_quotes_the_artifact(tmp_path) -> None:
    review = wr.build_weekly_review(
        trades=[_trade("t1", net_r=-1.8, exit_day="2026-09-02")],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        holding_events=None,
        nominal_equity_krw=20_000_000.0,
        today=date(2026, 9, 6),
    )
    message = wr.format_weekly_review_message(review)
    assert "주간 회고" in message
    assert "월간 판정 창" in message       # 2026-09-06 = 9월 첫 일요일
    assert "규칙 준수율 0.0%" in message


@pytest.mark.parametrize("day", [date(2026, 9, 14), date(2026, 9, 20)])
def test_period_boundaries_are_inclusive(day) -> None:
    start, end = wr.review_period(date(2026, 9, 20))
    assert start <= day <= end


def test_a_profitable_trade_that_lowered_its_stop_still_counts_as_a_violation() -> None:
    """준수율은 **결과가 아니라 집행**을 센다 — 운 좋게 이긴 위반을 빼면 점검 장치가 눈을 감는다."""
    losses = wr.classify_losses([
        _trade("t1", net_r=2.0, net_krw=100_000.0, final_stop=90_000.0,
               exit_reason=ExitReason.TAKE_PROFIT),
    ])
    assert losses["loss_total"] == 0                      # 손실 통은 비어 있다
    assert losses["counts"][wr.BUCKET_RULE_VIOLATION] == 0
    assert losses["violation_total"] == 1                 # 위반은 전수 판정에서 잡힌다
    assert losses["violations"][0]["reasons"] == [wr.VIOLATION_STOP_LOWERED]
    assert losses["compliance_rate"] == 0.0
    assert losses["action_items"][0]["trade_id"] == "t1"


def test_compliance_rate_mixes_winning_and_losing_violations() -> None:
    losses = wr.classify_losses([
        _trade("t1", net_r=2.0, net_krw=100_000.0, final_stop=90_000.0,
               exit_reason=ExitReason.TAKE_PROFIT),      # 수익 + 위반
        _trade("t2", net_r=-0.4, final_stop=97_000.0),   # 손실 + 준수
    ])
    assert losses["eligible_total"] == 2
    assert losses["violation_total"] == 1
    assert losses["compliance_rate"] == 0.5


def test_forced_agenda_says_the_tranche_halt_is_not_enforced(tmp_path) -> None:
    """§7-2 '신규 트랜치 매수 정지'는 미배선이다 — 집행되는 것처럼 적지 않는다."""
    events = _events(
        KR=_surface_body("KR", accumulate_rows=[
            {"symbol": "005930", "next_review_at": "2026-08-01", "due": True, "hard_due": False},
        ]),
        US=_surface_body("US", symbols=()),
    )
    review = wr.build_weekly_review(
        trades=[],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        holding_events=events,
        nominal_equity_krw=None,
        today=date(2026, 9, 20),
    )
    row = review["forced_agenda"][0]
    assert row["enforced"] is False
    assert "미배선" in row["detail"] and "수동 판단" in row["detail"]
    assert all(item["enforced"] is False for item in review["forced_agenda"])


def test_refresh_without_now_uses_the_kst_clock(monkeypatch, tmp_path) -> None:
    """tz 없는 로컬 시계를 쓰면 다른 tz 호스트에서 전 주 파일을 덮어쓴다."""
    seen = {}

    class _Clock(datetime):
        @classmethod
        def now(cls, tz=None):
            seen["tz"] = tz
            return datetime(2026, 9, 20, 10, 0, tzinfo=_KST)

    monkeypatch.setattr(wr, "datetime", _Clock)
    wr.refresh_weekly_review(
        learning_dir=tmp_path / "learning",
        ledger_partition_dir=tmp_path / "ledger" / "counterfactual",
        surface_url=None,
        nominal_equity_krw=None,
    )
    assert seen["tz"] is not None and str(seen["tz"]) == "Asia/Seoul"


def _refused(url: str, timeout: float):
    raise ConnectionRefusedError("표면 꺼짐")


def test_the_legacy_holding_events_file_is_not_read(tmp_path) -> None:
    """2026-10-03 부터 생산자가 없는 holding_events.v1.json 은 이번 주 보유가 아니다."""
    from stockbot.shared.paths import holding_events_path
    from stockbot.shared.utils.atomic_json import write_json

    write_json(holding_events_path(tmp_path / "state"), {
        "schema_version": "holding_events.v1", "trading_date": "2026-09-01", "symbols": ["005930"],
        "axes": {"accumulate_review": {"status": "LIVE", "rows": [
            {"symbol": "005930", "next_review_at": "2026-08-01", "due": True, "hard_due": False},
        ]}},
    })
    review = wr.refresh_weekly_review(
        learning_dir=tmp_path / "learning",
        ledger_partition_dir=tmp_path / "ledger" / "counterfactual",
        surface_url="http://127.0.0.1:9120",
        nominal_equity_krw=None,
        now=datetime(2026, 9, 20, 10, 0, tzinfo=_KST),
        holding_events_fetch=_refused,
    )
    kr = review["position_review"]["markets"]["KR"]
    assert kr["status"] == "ABSENT"
    assert "조회 실패" in kr["blank_reason"]
    assert kr["symbols"] is None and kr["holdings"] is None      # 모름 — "보유 없음"이 아니다
    assert review["position_review"]["accumulate_reviews"] == []
    kinds = [row["kind"] for row in review["forced_agenda"]]
    assert kinds == ["holding_events_unread", "holding_events_unread"]
    assert "읽지 않음" in review["position_review"]["source"]["legacy_file"]
    assert "보유 이벤트 원천 KR ABSENT · US ABSENT" in wr.format_weekly_review_message(review)


def test_a_runner_that_is_not_serving_is_not_ready_and_unknown_rows_stay_null(tmp_path) -> None:
    events = _events(KR=_surface_body("KR", serving=False), US=_surface_body("US", symbols=()))
    review = wr.build_weekly_review(
        trades=[],
        ledger_partition_dir=tmp_path / "ledger",
        learning_dir=tmp_path / "learning",
        holding_events=events,
        nominal_equity_krw=None,
        today=date(2026, 9, 20),
    )
    kr = review["position_review"]["markets"]["KR"]
    assert kr["status"] == "NOT_READY"
    assert "러너 미가동" in kr["blank_reason"]
    assert kr["symbols"] is None
    calendar = review["next_week"]["event_calendar"]
    assert calendar["KR"]["axes"]["earnings"]["rows"] is None       # 모름은 null 그대로
    assert calendar["US"]["status"] == "OK"
    assert calendar["US"]["axes"]["earnings"]["rows"] == []
    assert [row["detail"][:2] for row in review["forced_agenda"]] == ["KR"]
    audit = review["daily_review_rollup"]["self_audit"]["holding_events"]
    assert audit["KR"]["source_status"] == "NOT_READY"


def test_a_response_outside_the_contract_is_unreadable() -> None:
    out = wr.read_runtime_holding_events(
        "http://127.0.0.1:9120",
        fetch=lambda url, timeout: {"schema": "holding_events.v1", "data": {}},
    )
    assert {m["status"] for m in out["markets"].values()} == {"UNREADABLE"}
    assert all(m["holdings"] is None for m in out["markets"].values())


# ------------------------------------------------------------------ 다음 주 관심종목 = 러너 진술


def test_next_weeks_watchlist_is_the_runners_open_candidates_not_held_with_the_as_of(tmp_path) -> None:
    """리드 6e 2026-10-14: 관심종목은 러너 자신의 진술(holding_events.read_runner_interest)만 — 구 스캔 후보
    파일(등급 A)은 읽지 않는다. 미보유 판정은 같은 진술의 보유로."""
    from stockbot.analysis.holding_events import RunnerInterest

    interest = RunnerInterest(
        "KR", "OK", held=("005930",), candidates=("000660", "005930", "035720"),
        as_of_ns=1_791_898_266_394_814_000, sources=("rt/runtime.sqlite",),
    )
    review = wr.build_weekly_review(
        trades=[], ledger_partition_dir=tmp_path / "ledger", learning_dir=tmp_path / "learning",
        holding_events=None, nominal_equity_krw=None, today=date(2026, 9, 20), runner_interest=interest,
    )
    watch = review["next_week"]["watchlist"]
    assert watch["source"] == "runner" and watch["status"] == "OK"
    assert watch["rows"] == [{"symbol": "000660", "rank": 1}, {"symbol": "035720", "rank": 2}]
    assert watch["held"] == ["005930"]
    assert watch["as_of_utc"] == "2026-10-13T13:31:06.394814+00:00"
    assert watch["blank_reason"] is None


def test_refresh_reads_the_runner_and_says_why_when_it_cannot(tmp_path) -> None:
    from tests.unit._runner_store import runner_store, shadow_config

    runner = tmp_path / "rt"
    runner_store(
        runner,
        lots=[("p-1", "KR", "KR:005930", 3, 1), ("p-2", "KR", "KR:000270", 0, 2)],
        candidates=[("KR:000660", "OBSERVING", 10), ("KR:035720", "SCENARIO_READY", 5)],
    )
    config = shadow_config(tmp_path / "shadow_config.json", [
        ("KR:005930", "KR", "005930"), ("KR:000270", "KR", "000270"),
        ("KR:000660", "KR", "000660"), ("KR:035720", "KR", "035720"),
    ])
    common = {
        "learning_dir": tmp_path / "learning",
        "ledger_partition_dir": tmp_path / "ledger" / "counterfactual",
        "surface_url": None,
        "nominal_equity_krw": None,
        "now": datetime(2026, 9, 20, 10, 0, tzinfo=_KST),
    }
    review = wr.refresh_weekly_review(**common, runtime_deployments=((runner, (config,)),))
    watch = review["next_week"]["watchlist"]
    assert [row["symbol"] for row in watch["rows"]] == ["035720", "000660"]   # ready first
    assert watch["held"] == ["005930"]
    # A stopped runner without a heartbeat: its last statement, the as-of unknown and said.
    assert watch["as_of_utc"] is None and any("heartbeat" in note for note in watch["notes"])
    unset = wr.refresh_weekly_review(**common)["next_week"]["watchlist"]
    assert (unset["status"], unset["rows"], unset["held"]) == ("NOT_CONFIGURED", [], None)
    assert "러너 배포 미지정" in unset["blank_reason"]


def test_the_surface_is_read_over_loopback_http() -> None:
    """실제 HTTP 경로(루프백 · 프록시 무시) — KR 은 200 본문, US 는 422 = ABSENT + 사유."""
    import json
    import threading
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    seen: list[str] = []

    class _Surface(BaseHTTPRequestHandler):
        def do_GET(self):
            seen.append(self.path)
            if self.path.endswith("market=KR"):
                body = json.dumps(_surface_body("KR")).encode("utf-8")
                self.send_response(200)
            else:
                body = b'{"error": "refused"}'
                self.send_response(422)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            return

    server = ThreadingHTTPServer(("127.0.0.1", 0), _Surface)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        out = wr.read_runtime_holding_events(f"http://127.0.0.1:{server.server_port}/")
    finally:
        server.shutdown()
        server.server_close()
    assert seen == [
        "/api/v1/runtime/holding-events?market=KR", "/api/v1/runtime/holding-events?market=US",
    ]
    assert out["markets"]["KR"]["status"] == "OK"
    assert out["markets"]["KR"]["symbols"] == ["005930"]
    assert out["markets"]["US"]["status"] == "ABSENT"
    assert "422" in out["markets"]["US"]["blank_reason"]
