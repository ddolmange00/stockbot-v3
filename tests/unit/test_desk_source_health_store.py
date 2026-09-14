from __future__ import annotations

import sqlite3
from datetime import UTC, datetime, timedelta

from stockbot.analysis.desk_source_health_store import (
    LEASE_EXPIRED_ERROR_CODE,
    DeskSourceHealthStore,
    is_data_bearing_status,
)


def test_claim_serializes_workers_and_preserves_last_success_on_failure(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    token = store.claim("BLS", now=now)
    assert token is not None
    assert store.claim("BLS", now=now) is None
    assert store.succeed("BLS", now=now, cadence_seconds=300, token=token, row_count=12) is True
    assert store.claim("BLS", now=now + timedelta(seconds=299)) is None
    retry_token = store.claim("BLS", now=now + timedelta(seconds=300))
    assert retry_token is not None
    assert store.fail(
        "BLS", now=now + timedelta(seconds=300), error="HTTPError: 503", token=retry_token,
    ) is True

    row = store.snapshot(now=now + timedelta(seconds=301))["sources"]["BLS"]
    assert row["status"] == "ERROR"
    assert row["last_success_at"] == now.isoformat()
    assert row["row_count"] == 12
    assert row["age_s"] == 301.0
    assert row["error"] == "HTTPError: 503"
    assert row["stalled"] is False


def test_expired_lease_can_be_reclaimed_after_process_loss(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    assert store.claim("SEC", now=now, lease_seconds=10) is not None
    assert store.claim("SEC", now=now + timedelta(seconds=9)) is None
    assert store.claim("SEC", now=now + timedelta(seconds=10)) is not None


def test_force_due_bypasses_cadence_but_never_an_active_lease(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)
    token = store.claim("BLS", now=now)
    assert token is not None
    assert store.succeed(
        "BLS", now=now, cadence_seconds=86400, token=token, row_count=4
    ) is True

    forced = store.claim("BLS", now=now + timedelta(seconds=1), force_due=True)
    assert forced is not None
    assert store.claim(
        "BLS", now=now + timedelta(seconds=2), force_due=True
    ) is None


def test_blank_status_does_not_stamp_a_new_last_success(tmp_path) -> None:
    """설계된 정직 blank 는 "방금 실데이터 갱신"이 아니다 — age_s 가 0 으로 리셋되면 안 된다."""
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    first = datetime(2026, 8, 21, tzinfo=UTC)
    later = first + timedelta(hours=3)

    token = store.claim("open_gap_forecast", now=first)
    assert token is not None
    assert store.succeed(
        "open_gap_forecast", now=first, cadence_seconds=300, token=token, row_count=1,
    ) is True

    blank_token = store.claim("open_gap_forecast", now=later)
    assert blank_token is not None
    assert store.succeed(
        "open_gap_forecast",
        now=later,
        cadence_seconds=300,
        token=blank_token,
        row_count=0,
        status="UNAVAILABLE_NO_APPROVED_MODEL",
    ) is True

    row = store.snapshot(now=later)["sources"]["open_gap_forecast"]
    assert row["status"] == "UNAVAILABLE_NO_APPROVED_MODEL"
    assert row["last_success_at"] == first.isoformat()
    assert row["age_s"] == 10800.0  # 마지막 실데이터 이후 3시간
    assert row["attempt_age_s"] == 0.0  # 시도는 방금
    # 정직 blank 는 실패가 아니다 — cadence 를 유지해 재시도 폭주로 바꾸지 않는다.
    assert store.claim("open_gap_forecast", now=later + timedelta(seconds=299)) is None
    assert store.claim("open_gap_forecast", now=later + timedelta(seconds=300)) is not None


def test_partial_status_still_counts_as_real_data(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    token = store.claim("public_figures", now=now)
    assert token is not None
    assert store.succeed(
        "public_figures", now=now, cadence_seconds=600, token=token, row_count=4, status="PARTIAL",
    ) is True
    row = store.snapshot(now=now)["sources"]["public_figures"]
    assert row["status"] == "PARTIAL"
    assert row["last_success_at"] == now.isoformat()
    assert row["age_s"] == 0.0


def test_is_data_bearing_status_vocabulary() -> None:
    assert is_data_bearing_status("OK") is True
    assert is_data_bearing_status("PARTIAL") is True
    assert is_data_bearing_status("OBSERVED") is True
    assert is_data_bearing_status("UNAVAILABLE_NO_CREDENTIALS") is False
    assert is_data_bearing_status("UNAVAILABLE") is False
    assert is_data_bearing_status("NOT_CONFIGURED") is False
    assert is_data_bearing_status("DISABLED_LICENSE_NOT_ACKNOWLEDGED") is False
    assert is_data_bearing_status("EMPTY") is False
    assert is_data_bearing_status("") is False
    assert is_data_bearing_status(None) is False


def test_write_without_claim_is_rejected_instead_of_silently_succeeding(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    assert store.succeed("ghost", now=now, cadence_seconds=300, token=1) is False
    assert store.fail("ghost", now=now, error="boom", token=1) is False
    assert store.snapshot(now=now)["sources"] == {}


def test_zombie_cannot_clobber_the_lease_a_second_process_reclaimed(tmp_path) -> None:
    """만료된 lease 를 들고 있던 좀비의 쓰기가 새 소유자의 RUNNING 상태를 지우면 안 된다."""
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    zombie_token = store.claim("kr_market_context", now=now, lease_seconds=10)
    owner_token = store.claim("kr_market_context", now=now + timedelta(seconds=10), lease_seconds=300)
    assert zombie_token is not None and owner_token is not None and owner_token != zombie_token

    assert store.succeed(
        "kr_market_context",
        now=now + timedelta(seconds=11),
        cadence_seconds=60,
        token=zombie_token,
        row_count=99,
    ) is False
    assert store.fail(
        "kr_market_context",
        now=now + timedelta(seconds=11),
        error="zombie",
        token=zombie_token,
    ) is False

    row = store.snapshot(now=now + timedelta(seconds=11))["sources"]["kr_market_context"]
    assert row["status"] == "RUNNING"  # 새 소유자의 lease 가 살아 있다
    assert row["row_count"] is None
    assert row["error"] is None
    assert row["stalled"] is False
    # 새 소유자는 정상적으로 기록할 수 있다.
    assert store.succeed(
        "kr_market_context",
        now=now + timedelta(seconds=12),
        cadence_seconds=60,
        token=owner_token,
        row_count=7,
    ) is True


def test_snapshot_exposes_running_rows_whose_lease_expired(tmp_path) -> None:
    store = DeskSourceHealthStore(tmp_path / "health.sqlite3")
    now = datetime(2026, 8, 21, tzinfo=UTC)

    assert store.claim("us_market_brief", now=now, lease_seconds=10) is not None

    live = store.snapshot(now=now + timedelta(seconds=5))["sources"]["us_market_brief"]
    assert live["status"] == "RUNNING"
    assert live["stalled"] is False
    assert live["error_code"] is None

    dead = store.snapshot(now=now + timedelta(seconds=30))["sources"]["us_market_brief"]
    assert dead["status"] == "RUNNING"
    assert dead["stalled"] is True
    assert dead["error_code"] == LEASE_EXPIRED_ERROR_CODE
    assert dead["error"]


def test_existing_database_without_lease_token_is_migrated(tmp_path) -> None:
    """구 스키마 DB(lease_token 없음)를 열어도 승계되고 fencing 이 그때부터 동작한다."""
    path = tmp_path / "legacy.sqlite3"
    with sqlite3.connect(path) as connection:
        connection.executescript(
            """
            CREATE TABLE desk_source_health (
              source TEXT PRIMARY KEY,
              status TEXT NOT NULL,
              last_attempt_at TEXT,
              last_success_at TEXT,
              row_count INTEGER,
              error_code TEXT,
              error TEXT,
              next_retry_at TEXT,
              lease_until TEXT,
              updated_at_utc TEXT NOT NULL
            );
            INSERT INTO desk_source_health (source, status, last_success_at, updated_at_utc)
            VALUES ('linked_ideas', 'OK', '2026-08-20T00:00:00+00:00', '2026-08-20T00:00:00+00:00');
            """
        )

    store = DeskSourceHealthStore(path)
    now = datetime(2026, 8, 21, tzinfo=UTC)
    token = store.claim("linked_ideas", now=now)
    assert token == 1
    assert store.succeed("linked_ideas", now=now, cadence_seconds=300, token=token, row_count=3) is True
    assert store.succeed("linked_ideas", now=now, cadence_seconds=300, token=0, row_count=999) is False
    assert store.snapshot(now=now)["sources"]["linked_ideas"]["row_count"] == 3
