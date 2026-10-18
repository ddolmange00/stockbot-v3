"""`stockbot_io.providers.kr.krx_call_ledger` — one KRX Open API key's day across every job (KRX terms Art. 8④, G2-T4 2):
reserved before each call, per KST day, refused at the limit without a call, never the key in the file."""

from __future__ import annotations

import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kr import krx_call_ledger as ledger  # noqa: E402
from stockbot_io.providers.kr.krx_daily import fetch_block  # noqa: E402

KST = timezone(timedelta(hours=9))
# 23:59:50 KST and ten seconds later = the next KST day.
LATE = int(datetime(2026, 10, 19, 23, 59, 50, tzinfo=KST).timestamp()) * 1_000_000_000
NEXT = LATE + 20 * 1_000_000_000
KEY = "test-key-not-a-secret"


def test_calls_are_counted_per_kst_day_and_the_limit_refuses_without_a_write(tmp_path):
    assert ledger.reserve(KEY, "a", now_ns=lambda: LATE, root=tmp_path, limit=2) == 1
    assert ledger.reserve(KEY, "b", now_ns=lambda: LATE, root=tmp_path, limit=2) == 2
    with pytest.raises(ledger.KrxDailyLimitReached):
        ledger.reserve(KEY, "c", now_ns=lambda: LATE, root=tmp_path, limit=2)
    assert ledger.used_today(KEY, now_ns=lambda: LATE, root=tmp_path) == 2
    # The next KST day starts at 0.
    assert ledger.reserve(KEY, "d", now_ns=lambda: NEXT, root=tmp_path, limit=2) == 1
    text = ledger.ledger_path(KEY, tmp_path).read_text(encoding="utf-8")
    assert KEY not in text
    assert ledger.key_fingerprint(KEY) in ledger.ledger_path(KEY, tmp_path).name
    # Another key has its own day.
    assert ledger.reserve("other-key", "e", now_ns=lambda: LATE, root=tmp_path, limit=2) == 1


def test_a_ledger_that_does_not_read_refuses_the_call(tmp_path):
    path = ledger.ledger_path(KEY, tmp_path)
    path.parent.mkdir(parents=True)
    path.write_text('{"schema": "something.else"}', encoding="utf-8")
    with pytest.raises(ProviderError):
        ledger.reserve(KEY, "a", now_ns=lambda: LATE, root=tmp_path)


def test_fetch_block_reserves_before_it_calls(tmp_path, monkeypatch):
    monkeypatch.setenv("DATA_STATE_DIR", str(tmp_path))
    calls: list[str] = []

    def answer(request: httpx.Request) -> httpx.Response:
        calls.append(str(request.url))
        return httpx.Response(200, json={"OutBlock_1": []})

    client = httpx.Client(transport=httpx.MockTransport(answer))
    fetch_block(client, KEY, "idx/kospi_dd_trd", {"basDd": "20261019"}, timeout_s=1.0, now_ns=lambda: LATE)
    assert len(calls) == 1
    assert ledger.used_today(KEY, now_ns=lambda: LATE) == 1
    # At the limit no call goes out.
    monkeypatch.setattr(ledger, "KRX_KEY_DAILY_LIMIT", 1)
    monkeypatch.setattr(ledger.reserve, "__kwdefaults__", {**ledger.reserve.__kwdefaults__, "limit": 1})
    with pytest.raises(ledger.KrxDailyLimitReached):
        fetch_block(client, KEY, "idx/kospi_dd_trd", {"basDd": "20261019"}, timeout_s=1.0, now_ns=lambda: LATE)
    assert len(calls) == 1
