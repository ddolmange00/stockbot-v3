"""R7-D5 — 일일 반사실(shadow) 다이제스트 (scripts/run_daily_digest.py).

build_digest(순수) + main() E2E(실 로직·mock 0): ShadowBook 이 counterfactual 파티션에 청산 trade 기록 →
main 이 당일 진입분 집계 → stdout 다이제스트. env-file 미지정 → stdout only(텔레그램 무접촉).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from scripts.run_daily_digest import _deliver_digest, _split_telegram_text, build_digest, main

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.measurement.shadow_trade_summary import (
    load_shadow_closed_trades,
    summarize_shadow_trades,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.surface.delivery_receipt import read_delivery_receipts

_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)


def _cand() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=70000.0,
    )


def _snap(price: float) -> PriceSnapshot:
    return PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=price)


def _partition(tmp_path, *, entered_at: datetime = _NOW, exited_at: datetime = _NOW):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id="counterfactual-x")
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=entered_at)
    book.consider_manage("005930", _snap(69000.0), now=exited_at)  # stop-out 전량 청산
    return log_dir


def test_build_digest_empty_is_honest():
    text = build_digest(summarize_shadow_trades([]), "2026-06-26", "거버너: 상태 파일 없음")
    assert "청산 0" in text
    # 빈 집합 = net 미완전 → gross fallback 라벨(구 "비용 미배선" 거짓 라벨 제거). net 을 사칭 안 함.
    assert "gross fallback(net 불완전)" in text
    assert "누적 net" not in text
    assert "거버너:" in text


def test_build_digest_net_present_shows_net_primary(tmp_path):
    """청산 1건(net 보유) → digest 가 net 주 기준·gross 병기, 거짓 "비용 미배선" 라벨 없음(F1)."""
    log_dir = _partition(tmp_path)
    summary = summarize_shadow_trades(load_shadow_closed_trades(log_dir))
    text = build_digest(summary, "2026-06-26", "거버너: kill=off")
    assert "평균 net R" in text
    assert "누적 net" in text and "gross" in text  # net 주 기준 + gross 병기
    assert "비용 미배선" not in text and "gross fallback" not in text
    text = build_digest(
        summarize_shadow_trades([]), "2026-06-26", "거버너: kill=off · auto-kill —"
    )
    assert "일일 요약 2026-06-26" in text


def test_main_stdout_only_no_env_file(tmp_path, capsys):
    _partition(tmp_path)
    rc = main([
        "--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "2026-06-26",
    ])
    assert rc == 0
    out = capsys.readouterr().out
    assert "[SHADOW] 일일 요약 2026-06-26" in out
    assert "청산 1" in out
    assert "S04_swing_breakout" in out  # 전략별 라인(strategy_id)
    assert "종목별 복기(원장 측정값)" in out
    assert "005930 · S04_swing_breakout · PROTECTIVE_STOP_HIT" in out
    assert "거버너:" in out


def test_daily_digest_reports_current_open_positions_alongside_today_closes(tmp_path, capsys):
    log_dir = _partition(tmp_path)
    open_book = ShadowBook(log_dir, run_id="counterfactual-open")
    open_book.consider_entry(
        _cand(), _snap(72000.0), would_trigger=True,
        now=datetime(2026, 6, 26, 2, 0, tzinfo=UTC),
    )
    # 원장에만 ENTRY가 남고 shadow_book에는 없는 구 orphan은 현재 오픈으로
    # 세면 안 된다. 실운영 2026-07-22: 원장 OPEN 8 vs book 관리 3.
    event_path = next(log_dir.glob("trade_events-*.jsonl"))
    rows = [json.loads(line) for line in event_path.read_text(encoding="utf-8").splitlines()]
    source = next(row for row in reversed(rows) if row["event_type"] == "ENTRY_SNAPSHOT")
    orphan = json.loads(json.dumps(source))
    orphan["event_id"] = "orphan-entry-only"
    orphan["trade_id"] = "counterfactual-orphan:005930:99"
    orphan["payload"]["trade_id"] = orphan["trade_id"]
    with event_path.open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(orphan) + "\n")

    rc = main([
        "--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "2026-06-26",
    ])

    assert rc == 0
    out = capsys.readouterr().out
    assert "청산 1" in out
    assert "오픈 1" in out


def test_main_attributes_overnight_swing_to_exit_date(tmp_path, capsys):
    _partition(
        tmp_path,
        entered_at=datetime(2026, 6, 26, 6, 0, tzinfo=UTC),
        exited_at=datetime(2026, 6, 26, 1, 0, tzinfo=UTC),
    )

    rc = main([
        "--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "2026-06-26",
    ])

    assert rc == 0
    assert "청산 1" in capsys.readouterr().out


def test_main_empty_partition_exit_zero(tmp_path, capsys):
    # trade_events 부재(휴장/무체결) → 빈 요약·exit 0
    rc = main(["--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "2026-06-26"])
    assert rc == 0
    assert "청산 0" in capsys.readouterr().out


def test_main_invalid_date_returns_2(tmp_path, capsys):
    rc = main(["--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "nope"])
    assert rc == 2


def test_digest_delivery_records_terminal_success(tmp_path):
    class _Notifier:
        enabled = True

        def send(self, _text):
            return True

    ok = _deliver_digest(
        _Notifier(),
        "digest",
        receipt_path=tmp_path / "delivery_receipts.jsonl",
        message_id="daily-digest:counterfactual:2026-06-26",
        max_attempts=3,
        sleep_fn=lambda _s: None,
    )
    assert ok is True
    rows = read_delivery_receipts(tmp_path / "delivery_receipts.jsonl")
    assert [row["status"] for row in rows] == ["ENQUEUED", "SENT"]


def test_digest_delivery_does_not_resend_a_terminal_message_id(tmp_path):
    class _Notifier:
        enabled = True

        def __init__(self):
            self.calls = 0

        def send(self, _text):
            self.calls += 1
            return True

    notifier = _Notifier()
    receipt_path = tmp_path / "delivery_receipts.jsonl"
    message_id = "daily-digest:counterfactual:2026-06-26"
    assert _deliver_digest(notifier, "digest", receipt_path=receipt_path, message_id=message_id)
    assert _deliver_digest(notifier, "digest", receipt_path=receipt_path, message_id=message_id)

    assert notifier.calls == 1
    assert [row["status"] for row in read_delivery_receipts(receipt_path)] == [
        "ENQUEUED", "SENT"
    ]


def test_digest_delivery_retries_then_records_failure(tmp_path):
    class _Notifier:
        enabled = True

        def __init__(self):
            self.calls = 0

        def send(self, _text):
            self.calls += 1
            return False

    notifier = _Notifier()
    ok = _deliver_digest(
        notifier,
        "digest",
        receipt_path=tmp_path / "delivery_receipts.jsonl",
        message_id="daily-digest:counterfactual:2026-06-26",
        max_attempts=3,
        sleep_fn=lambda _s: None,
    )
    assert ok is False and notifier.calls == 3
    rows = read_delivery_receipts(tmp_path / "delivery_receipts.jsonl")
    assert rows[-1]["status"] == "FAILED"
    assert rows[-1]["attempt"] == 3
    assert [row["attempt"] for row in rows if row["status"] == "FAILED"] == [1, 2, 3]


def test_digest_delivery_retry_success_preserves_failed_attempt_evidence(tmp_path):
    class _Notifier:
        enabled = True

        def __init__(self):
            self.results = iter((False, True))

        def send(self, _text):
            return next(self.results)

    path = tmp_path / "delivery_receipts.jsonl"
    assert _deliver_digest(
        _Notifier(),
        "digest",
        receipt_path=path,
        message_id="daily-digest:counterfactual:2026-06-26",
        max_attempts=3,
        sleep_fn=lambda _s: None,
    )
    rows = read_delivery_receipts(path)
    assert [(row["status"], row["attempt"]) for row in rows] == [
        ("ENQUEUED", 0),
        ("FAILED", 1),
        ("SENT", 2),
    ]


def test_digest_delivery_records_exception_attempts_without_raising(tmp_path):
    class _Notifier:
        enabled = True

        def send(self, _text):
            raise TimeoutError("network timeout")

    receipt_path = tmp_path / "delivery_receipts.jsonl"
    ok = _deliver_digest(
        _Notifier(),
        "digest",
        receipt_path=receipt_path,
        message_id="daily-digest:counterfactual:2026-06-26",
        max_attempts=2,
        sleep_fn=lambda _s: None,
    )
    assert ok is False
    failures = [
        row for row in read_delivery_receipts(receipt_path) if row["status"] == "FAILED"
    ]
    assert [row["attempt"] for row in failures] == [1, 2]
    assert all(row["detail"] == "TimeoutError" for row in failures)


def test_telegram_digest_split_preserves_every_review_line_under_limit():
    lines = [f"종목-{i:03d} " + ("x" * 90) for i in range(80)]
    text = "헤더\n" + "\n".join(lines)

    chunks = _split_telegram_text(text, max_chars=500)

    assert len(chunks) > 1
    assert all(len(chunk) <= 500 for chunk in chunks)
    assert "\n".join(chunks) == text
