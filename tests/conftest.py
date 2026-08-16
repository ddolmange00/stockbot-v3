"""Global pytest fixtures for STOCKBOT V3.

Isolation rules:
- All file I/O must use tmp_path — never touch shared/candidates/ or shared/state/
- No real env files are loaded; test env is built in-memory or written to tmp_path
- No real KIS API calls in any test
- No real Discord or Telegram connections
"""
from __future__ import annotations

import json
import os
import time
from pathlib import Path
from typing import Any

import pytest


@pytest.fixture(autouse=True)
def _guard_real_state_token_cache():
    """Fail loudly if a test writes the REAL on-disk KIS token cache (P2-3 isolation).

    The token cache (``data/state/kis_token.<env>.json``) defaults to the real
    data dir in production; a test that issues a token without pointing
    ``DATA_STATE_DIR`` at ``tmp_path`` would silently corrupt it AND mask
    auth-failure tests via a stale cache hit (the exact bug P2-3 wiring first hit).
    This converts that silent pollution into a loud failure naming the offending
    test. Only NEW files are removed/flagged, so a pre-existing real cache (from an
    actual run) is left untouched rather than clobbered by the test session.
    """
    state_dir = Path("data/state")
    pattern = "kis_token.*.json"
    before = set(state_dir.glob(pattern)) if state_dir.exists() else set()
    yield
    after = set(state_dir.glob(pattern)) if state_dir.exists() else set()
    new = sorted(str(p) for p in (after - before))
    for p in new:
        Path(p).unlink(missing_ok=True)
    assert not new, (
        f"test created the REAL KIS token cache {new} — point DATA_STATE_DIR at "
        "tmp_path so the on-disk token cache is isolated (P2-3)"
    )


@pytest.fixture(autouse=True)
def _guard_real_surface_snapshot():
    """Fail loudly if a test rewrites the REAL surface snapshot (SC-5 실사고 2026-08-04).

    ``test_runner._env_file`` 이 ``DATA_OBSERVE_DIR`` 를 tmp 로 빼지 않아, 전수 pytest 가
    ``runner.main(--dry-dispatch)`` 경유로 리포의 실제 ``data/observe/surface_snapshot.json``
    을 pytest-tmp state 루트 기준으로 덮어썼다(데스크 관심종목 19건이 0건으로 표시 —
    SC-0 producer_roots 각인이 범인을 특정). 이 tripwire 는 그 클래스 전체를 잠근다:
    어떤 테스트든 실 스냅샷의 바이트를 바꾸면 그 테스트 이름으로 즉시 실패한다.
    (mtime 이 아니라 내용 비교 — 동일 내용 재기록은 무해하므로 통과.)
    """
    snap = Path("data/observe/surface_snapshot.json")

    def _read_bytes() -> bytes | None:
        """Atomic-replace writers can briefly deny a Windows reader; never blame the test for it."""
        for attempt in range(10):
            try:
                return snap.read_bytes() if snap.exists() else None
            except PermissionError:
                if attempt == 9:
                    raise
                time.sleep(0.01)
        return None  # pragma: no cover - loop always returns or raises

    before = _read_bytes()
    yield
    after = _read_bytes()
    if before == after:
        return

    # A real Desk/analysis worker may legitimately replace the snapshot while a long pytest run is
    # in progress.  The snapshot self-identifies its writer.  Only this pytest process writing the
    # canonical destination is a test-isolation violation; an external producer update is not.
    try:
        after_doc = json.loads(after) if after is not None else None
        writer_pid = (
            after_doc.get("producer_roots", {}).get("pid")
            if isinstance(after_doc, dict)
            and isinstance(after_doc.get("producer_roots"), dict)
            else None
        )
    except (TypeError, ValueError):
        writer_pid = None
    assert isinstance(writer_pid, int) and writer_pid != os.getpid(), (
        "test rewrote the REAL data/observe/surface_snapshot.json — point "
        "DATA_OBSERVE_DIR (and DATA_STATE_DIR/DATA_LEARNING_DIR) at tmp_path; "
        "runner/surface-export 를 부르는 테스트는 4개 data 루트를 전부 격리해야 한다"
    )


# ---------------------------------------------------------------------------
# KR trading-day calendar isolation (hermetic order-loop integration tests)
# ---------------------------------------------------------------------------

# Modules that exercise KrTradingCalendar's OWN fetch/query path against a stub client
# (they assert ``client.calls`` and real open/closed verdicts), so they MUST keep the real
# ``_fetch_window``. Every other module gets the hermetic no-op below.
_CALENDAR_FETCH_TEST_MODULES = frozenset({"test_holiday_calendar"})


@pytest.fixture(autouse=True)
def _hermetic_kr_trading_calendar(request, monkeypatch):
    """Stop ``KrTradingCalendar`` from calling the KIS holiday endpoint in tests.

    ``build_order_runtime`` unconditionally wires a live ``KrTradingCalendar`` onto the order
    runtime, and the assess phase calls ``is_open_day`` every tick. The KIS holiday TR (CTCA0903R)
    is never mocked in the order-loop integration tests, so that call 404s through the httpx
    ``MockTransport`` and the calendar falls back to honest-``None`` — coupling every one of those
    tests to the real wall clock (the fail memo keys off ``utc_now``) and emitting a warning on each
    test. That made the entry path date/network-dependent and let environment failures mask real
    regressions.

    This neutralises the single network chokepoint (``_fetch_window``) so ``is_open_day`` /
    ``open_days_between`` return ``None`` deterministically — **byte-identical to the production
    honest-None fallback** (an empty ``_open_by_date`` is exactly what the 404 path already leaves)
    — with no network and no clock dependence. Production code is untouched; only the test-time
    fetch is stubbed. Modules that test the calendar's own fetch are excluded.
    """
    if request.module.__name__.rsplit(".", 1)[-1] in _CALENDAR_FETCH_TEST_MODULES:
        return
    from trade.shared.kis import holiday_calendar as _holiday_calendar

    monkeypatch.setattr(
        _holiday_calendar.KrTradingCalendar,
        "_fetch_window",
        lambda self, base_yyyymmdd: None,
    )


# ---------------------------------------------------------------------------
# Sample candidate fixture (matches data/observe/candidates/sample_US_PREMARKET_*.json)
# ---------------------------------------------------------------------------

VALID_CANDIDATE_DOC: dict[str, Any] = {
    "schema_version": "candidate.v1",
    "trading_date": "2026-01-15",
    "market": "US",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-01-15T12:00:00+00:00",
    "expires_at": "2026-01-15T22:00:00+00:00",
    "data_quality": {
        "status": "OK",
        "provider": "yfinance",
        "stale_symbols": [],
    },
    "candidates": [
        {
            "symbol": "TEST",
            "rank": 1,
            "context_score": 75.0,
            "intraday_potential_score": 70.0,
            "swing_context_score": 65.0,
            "candidate_types": ["INTRADAY_MOMENTUM"],
            "engine_family_scores": {
                "liquidity": 80.0,
                "volume": 75.0,
                "trend": 70.0,
                "level": 72.0,
                "event": 50.0,
                "regime": 60.0,
                "risk": 20.0,
                "playbook": 65.0,
            },
            "allowed_playbooks": ["INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM"],
            "key_levels": {
                "prior_high": 100.0,
                "prior_low": 95.0,
                "support": 96.0,
                "resistance": 105.0,
            },
            "activation_required": ["spread_ok", "rvol_confirm"],
            "risk_flags": [],
            "engine_votes": [],
        }
    ],
}


@pytest.fixture
def valid_candidate_doc() -> dict[str, Any]:
    """Return a deep copy of a valid candidate document."""
    import copy
    return copy.deepcopy(VALID_CANDIDATE_DOC)


@pytest.fixture
def candidate_json_file(tmp_path: Path, valid_candidate_doc: dict[str, Any]) -> Path:
    """Write a valid candidate JSON to a temp file and return the path."""
    p = tmp_path / "candidates" / "US_PREMARKET_2026-01-15.json"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(valid_candidate_doc, indent=2))
    return p


# ---------------------------------------------------------------------------
# Env fixtures
# ---------------------------------------------------------------------------

@pytest.fixture
def discord_env_file(tmp_path: Path) -> Path:
    """Write a minimal valid discord env file."""
    p = tmp_path / "discord.env"
    p.write_text(
        "DISCORD_TOKEN=test-token\n"
        "DISCORD_GUILD_ID=123456\n"
        "SCAN_INTERVAL_SEC=300\n"
        "LOG_LEVEL=DEBUG\n"
    )
    return p


@pytest.fixture
def trader_paper_env_file(tmp_path: Path) -> Path:
    """Write a minimal valid trader paper env file."""
    p = tmp_path / "trader.paper.env"
    p.write_text(
        "KIS_ENV=paper\n"
        "KIS_BASE_URL=https://openapivts.koreainvestment.com:29443\n"
        "KIS_APP_KEY=test-paper-key\n"
        "KIS_APP_SECRET=test-paper-secret\n"
        "KIS_ACCOUNT_NO=test-account\n"
        "ENABLE_TRADING=false\n"
        "TELEGRAM_BOT_TOKEN=test-tg-token\n"
        "TELEGRAM_CHAT_ID=12345\n"
        "LOG_LEVEL=DEBUG\n"
    )
    return p


# ---------------------------------------------------------------------------
# Shared directory isolation
# ---------------------------------------------------------------------------

@pytest.fixture
def isolated_shared_dir(tmp_path: Path) -> Path:
    """Create an isolated shared/ structure under tmp_path."""
    for subdir in ("candidates", "state", "logs", "events"):
        (tmp_path / subdir).mkdir(parents=True, exist_ok=True)
    return tmp_path


@pytest.fixture(autouse=True)
def _isolate_shared_kis_limiters():
    """F-8 테스트 격리: 앱키 단위 공유 limiter 레지스트리를 테스트마다 비운다.

    레지스트리는 프로세스 전역(module-level)이라, 고정 앱키 문자열("k"*36 등)을 쓰는 테스트들이
    limiter 를 **테스트 경계 너머로 공유**하게 된다 — 한 테스트가 밟은 rate-limit 쿨다운(2s 실
    sleep)이 무관한 다음 테스트의 acquire 를 지연시키는 누출. 프로덕션 의미론(프로세스 수명 공유)은
    테스트에선 "테스트 = 프로세스" 로 매핑하는 것이 격리 계약이다.
    """
    from trade.shared.kis import rate_limiter as _rl

    _rl._SHARED_LIMITERS.clear()
    yield
    _rl._SHARED_LIMITERS.clear()
