from __future__ import annotations

from datetime import UTC, datetime, timedelta

from trade.infra.desk_source_health_store import DeskSourceHealthStore


def test_claim_serializes_workers_and_preserves_last_success_on_failure(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    assert store.claim("BLS", now=now) is True
    assert store.claim("BLS", now=now) is False
    store.succeed("BLS", now=now, cadence_seconds=300, row_count=12)
    assert store.claim("BLS", now=now + timedelta(seconds=299)) is False
    assert store.claim("BLS", now=now + timedelta(seconds=300)) is True
    store.fail("BLS", now=now + timedelta(seconds=300), error="HTTPError: 503")

    row = store.snapshot(now=now + timedelta(seconds=301))["sources"]["BLS"]
    assert row["status"] == "ERROR"
    assert row["last_success_at"] == now.isoformat()
    assert row["row_count"] == 12
    assert row["age_s"] == 301.0
    assert row["error"] == "HTTPError: 503"


def test_expired_lease_can_be_reclaimed_after_process_loss(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    assert store.claim("SEC", now=now, lease_seconds=10) is True
    assert store.claim("SEC", now=now + timedelta(seconds=9)) is False
    assert store.claim("SEC", now=now + timedelta(seconds=10)) is True
