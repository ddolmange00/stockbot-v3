"""토스 후속 소비자(scripts/ops/toss_snapshot_consumer.py) — 무키 경로.

폴러가 durable 하게 남긴 것(가명화 스냅샷 + 동기화 영수증 + 후속 마커)만 읽어, 분리 전 폴러
``run_cycle`` 이 하던 후속을 **같은 산출물**로 수행하는지 고정한다.

네트워크 0 · 자격증명 0: 표면 재생성(``refresh_once``)만 seam 으로 대체하고(그 자체 계약은
``tests/unit/test_refresh_stock_desk.py`` 소관) 원장·자본 쓰기는 실제로 돌린다. USD 예수금을 두지
않으므로 USD/KRW 조회 경로(유일한 네트워크 축)는 타지 않는다.
"""
from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from stockbot.shared.contracts.external_broker_snapshot import (
    ExternalBrokerCash,
    ExternalBrokerSnapshot,
    ExternalBrokerTotals,
)
from stockbot.shared.paths import (
    external_broker_snapshot_path,
    external_broker_sync_event_receipts_dir,
    toss_entry_reviews_dir,
    toss_followup_requests_dir,
    toss_pnl_samples_dir,
)
from stockbot.shared.utils.atomic_json import write_json

_REPO = Path(__file__).resolve().parents[2]
_OBSERVED_AT = "2026-08-14T01:00:00+00:00"
_SYNC_ID = "external_sync_abc"


@pytest.fixture()
def consumer():
    spec = importlib.util.spec_from_file_location(
        "toss_snapshot_consumer_under_test",
        (_REPO / "scripts" / "ops" / "toss_snapshot_consumer.py").as_posix(),
    )
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    try:
        yield module
    finally:
        sys.modules.pop(spec.name, None)


def _snapshot() -> ExternalBrokerSnapshot:
    from decimal import Decimal

    return ExternalBrokerSnapshot(
        schema_version="external_broker_snapshot.v1",
        snapshot_id="external_snapshot_abc",
        broker="TOSS",
        account_id="toss_acct_x",
        observed_at=_OBSERVED_AT,
        status="LIVE",
        positions=(),
        cash=ExternalBrokerCash(krw=Decimal("1000000"), usd=None),
        totals=ExternalBrokerTotals(
            purchase_krw=Decimal("500000"),
            market_krw=Decimal("550000"),
            pnl_krw=Decimal("50000"),
            pnl_rate=Decimal("0.1"),
            daily_pnl_krw=Decimal("1000"),
            daily_pnl_rate=Decimal("0.002"),
        ),
    )


def _dirs(tmp_path: Path) -> SimpleNamespace:
    return SimpleNamespace(
        state_dir=str(tmp_path / "state"),
        ledger_dir=str(tmp_path / "ledger"),
        learning_dir=str(tmp_path / "learning"),
        observe_dir=str(tmp_path / "observe"),
    )


def _seed(args: SimpleNamespace, *, with_snapshot: bool = True) -> None:
    if with_snapshot:
        write_json(external_broker_snapshot_path(args.state_dir), _snapshot().to_dict())
    write_json(
        external_broker_sync_event_receipts_dir(args.ledger_dir) / f"{_SYNC_ID}.json",
        {
            "schema_version": "external_broker_sync_receipt.v1",
            "sync_id": _SYNC_ID,
            "snapshot_id": "external_snapshot_abc",
            "events": [{
                "event_id": "e1",
                "event_type": "NEW",
                "position_id": "pos-a",
                "symbol": "005930",
                "before_quantity": None,
                "after_quantity": "10",
                "before_avg_entry": None,
                "after_avg_entry": "70000",
            }],
        },
    )
    write_json(
        toss_followup_requests_dir(args.state_dir) / "20260814T010000000000-aaaaaaaa.json",
        {
            "schema_version": "toss_followup_request.v1",
            "sync_id": _SYNC_ID,
            "snapshot_id": "external_snapshot_abc",
            "requested_at": _OBSERVED_AT,
        },
    )


def test_a_queued_marker_runs_the_whole_follow_up_and_is_consumed_once(
    consumer, monkeypatch, tmp_path,
):
    """마커 1건 → 진입 리뷰·일별 P&L·자본 스냅샷·표면 재생성이 모두 돌고, 마커는 사라진다."""
    args = _dirs(tmp_path)
    _seed(args)
    refreshes: list[dict] = []
    monkeypatch.setattr(
        consumer, "refresh_once", lambda **kwargs: refreshes.append(kwargs) or Path("surface.json"),
    )

    result = consumer.drain_once(args)

    assert result["status"] == "APPLIED"
    assert result["syncs"] == 1 and result["follow_up"] == 1
    assert result["surface_refresh"] == "REFRESHED"
    assert result["capital"]["status"] is not None and "failure_kind" not in result["capital"]
    review = json.loads(
        (toss_entry_reviews_dir(args.state_dir) / "pos-a.json").read_text(encoding="utf-8")
    )
    assert review["symbol"] == "005930" and review["execution_authority"] == "ADVISORY_ONLY"
    sample = json.loads(
        (toss_pnl_samples_dir(args.learning_dir) / "2026-08-14.json").read_text(encoding="utf-8")
    )
    assert sample["snapshot_id"] == "external_snapshot_abc"
    assert refreshes and refreshes[0]["trade_mode"] == "shadow"
    # best-effort-once: 소비한 마커는 남지 않는다 → 재기동이 같은 사건을 두 번 세지 않는다.
    assert not list(toss_followup_requests_dir(args.state_dir).glob("*.json"))
    assert consumer.drain_once(args) is None


def test_a_missing_snapshot_does_not_crash_the_follow_up(consumer, monkeypatch, tmp_path):
    """스냅샷이 없으면 자본 축은 돌지 않고 **사유만** 남는다(UnboundLocalError 로 죽지 않는다)."""
    args = _dirs(tmp_path)
    _seed(args, with_snapshot=False)
    monkeypatch.setattr(consumer, "refresh_once", lambda **kwargs: Path("unused.json"))

    result = consumer.drain_once(args)

    assert result["status"] == "NO_SNAPSHOT"
    assert result["surface_refresh"] == "NO_SNAPSHOT"
    assert result["capital"] == {"status": "NO_SNAPSHOT"}
    assert result["follow_up"] == 0


def test_an_active_surface_writer_defers_instead_of_failing(consumer, monkeypatch, tmp_path):
    """표면 writer 가 살아 있으면 재생성만 보류한다 — 원장·자본은 이미 커밋된 채로 남는다."""
    args = _dirs(tmp_path)
    _seed(args)

    def _busy(**_kwargs):
        raise consumer.SurfaceWriterActiveError("writer active")

    monkeypatch.setattr(consumer, "refresh_once", _busy)

    result = consumer.drain_once(args)

    assert result["surface_refresh"] == "DEFERRED_ACTIVE_WRITER"
    assert result["status"] == "APPLIED"
    assert (toss_pnl_samples_dir(args.learning_dir) / "2026-08-14.json").is_file()


def test_nothing_queued_is_idle_not_a_rebuild(consumer, monkeypatch, tmp_path):
    """마커가 없으면 아무것도 하지 않는다 — 90초마다 표면을 재생성하던 구 동작의 회귀 락."""
    args = _dirs(tmp_path)
    _seed(args)
    (toss_followup_requests_dir(args.state_dir) / "20260814T010000000000-aaaaaaaa.json").unlink()
    monkeypatch.setattr(
        consumer, "refresh_once", lambda **kwargs: pytest.fail("idle 경로가 표면을 재생성했다"),
    )

    assert consumer.drain_once(args) is None
