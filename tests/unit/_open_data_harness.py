"""Test helper — DAT-24 오픈 데이터 수집 job(`stockbot_io.jobs.ingest_open_data`)을 오프라인으로 돌린다.

* HTTP = `httpx.MockTransport` 라우터(호스트+경로 → 응답 함수), 호출 기록을 남긴다.
* symbol master = `stockcore.symbol_resolve` 바꿔 끼우기(표에 있는 (시장, 심볼)만 RESOLVED).
* lake = 테스트 임시 폴더의 ``lake/canonical``·``lake/features`` — 실 ``data/`` 에 쓰지 않는다.
"""

from __future__ import annotations

import io
import json
import zipfile
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

import httpx
import pytest
import stockcore
from stockbot_io.jobs import ingest_open_data as job

US_IDS = {
    "AAPL": "US-000000015",
    "NVDA": "US-000000016",
    "MSFT": "US-000000017",
    "SPY": "US-000000018",
    "IBM": "US-000000020",
}
KR_IDS = {"005930": "KR-000000335", "000660": "KR-000000044"}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


def require_relations_binding() -> None:
    if not hasattr(stockcore, "relations_partition"):
        pytest.skip("installed stockcore predates the relations.v1 binding (rebuild stock-py)")


@pytest.fixture
def resolver(monkeypatch):
    calls: list[tuple[str, tuple[str, ...], str | None, int]] = []

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        calls.append((market, tuple(symbols), venue, at_ns))
        table = US_IDS if market == "US" else KR_IDS
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": table[s]}
            if s in table
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return calls


Handler = Callable[[httpx.Request], httpx.Response]


class Router:
    """(호스트, 경로) → 응답. 경로 끝이 같으면 맞는 것으로(쿼리는 함수가 본다)."""

    def __init__(
        self, routes: dict[str, Handler | httpx.Response | bytes | str | dict | list]
    ) -> None:
        self.routes = routes
        self.calls: list[httpx.Request] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.calls.append(request)
        key = f"{request.url.host}{request.url.path}"
        for pattern, answer in self.routes.items():
            if key == pattern or key.endswith(pattern) or key.startswith(pattern + "/"):
                if callable(answer):
                    return answer(request)
                if isinstance(answer, httpx.Response):
                    return answer
                if isinstance(answer, (dict, list)):
                    return httpx.Response(200, json=answer)
                if isinstance(answer, str):
                    return httpx.Response(200, content=answer.encode("utf-8"))
                return httpx.Response(200, content=answer)
        return httpx.Response(404, content=b"not found")


def run(
    tmp_path: Path, router: Router, *argv: str, now: int, environ=None, ledger=None, commit=True
) -> int:
    lake = tmp_path / "lake"
    args = [
        "--canonical-root", str(lake / "canonical"),
        "--features-root", str(lake / "features"),
        "--symbol-master", "master",
        "--state-dir", str(tmp_path / "state"),
        "--no-gc",
        "--commit" if commit else "--dry-run",
        *argv,
    ]  # fmt: skip
    return job.main(
        args,
        client=httpx.Client(transport=httpx.MockTransport(router)),
        environ=environ or {},
        now_ns=lambda: now,
        sleep=lambda _s: None,
        ledger=ledger,
    )


def rows(tmp_path: Path, dataset: str, partition: str) -> list[dict[str, Any]]:
    root = tmp_path / "lake" / ("features" if dataset == "features" else "canonical")
    if dataset == "features":
        return stockcore.lake_read_features(str(root), partition)["rows"]
    return stockcore.lake_read_rows(str(root), dataset, partition)["rows"]


def events_of(tmp_path: Path, market: str | None = None) -> list[dict[str, Any]]:
    """커밋된 events 파티션 전부(원천 계열 배치 ``market/source/period``)의 행."""
    from stockbot_io import events_layout

    root = tmp_path / "lake" / "canonical"
    return [
        row
        for partition in events_layout.committed_partitions(root, market=market)
        for row in stockcore.lake_read_rows(str(root), "events", partition)["rows"]
    ]


def events_partitions(tmp_path: Path) -> list[str]:
    from stockbot_io import events_layout

    return events_layout.committed_partitions(tmp_path / "lake" / "canonical")


def generation(tmp_path: Path, dataset: str, partition: str) -> int | None:
    root = tmp_path / "lake" / ("features" if dataset == "features" else "canonical")
    return stockcore.lake_current_generation(str(root), dataset, partition)


def manifests(tmp_path: Path) -> list[dict[str, Any]]:
    return [
        json.loads(p.read_text(encoding="utf-8"))
        for p in sorted((tmp_path / "lake" / "jobs").glob("*.json"))
    ]


def zip_bytes(files: dict[str, str]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in files.items():
            # 고정 시각 — 같은 내용이면 같은 바이트(릴리스 sha = 계보)가 되게.
            info = zipfile.ZipInfo(name, date_time=(2026, 9, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, text)
    return buffer.getvalue()


def tsv(header: list[str], data: list[list[str]]) -> str:
    return "\n".join("\t".join(r) for r in [header, *data]) + "\n"
