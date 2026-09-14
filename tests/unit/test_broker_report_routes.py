"""증권사 리포트 데스크 표면 테스트 — 판독 라우트 + 업로드 라우트(2026-08-05).

경계 확인: 대시보드는 리포트를 **파싱하지 않는다**. 업로드는 인박스에 파일만 떨어뜨리고
(``parse: PENDING_WORKER``), 화면에 뜨는 값은 워커가 만든 기록을 직독한 것뿐이다. 그래서 이
파일은 ①워커 산출 기록의 투영 ②업로드 검증·저장 위치 ③"왜 비었나"의 정직성 셋을 잠근다.
"""
from __future__ import annotations

from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.shared.contracts.broker_report import (
    SYMBOL_CONFIDENCE_HIGH,
    SYMBOL_CONFIDENCE_UNMATCHED,
    BrokerReport,
)
from stockbot.shared.paths import broker_report_path, inbox_reports_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app

_PDF = b"%PDF-1.4\n% minimal\n"


@pytest.fixture
def env(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    observe_dir = tmp_path / "observe"
    inbox_dir = tmp_path / "inbox"
    for path in (state_dir, log_dir, observe_dir):
        path.mkdir()
    client = TestClient(create_app(
        state_dir, log_dir,
        surface_snapshot_path=observe_dir / "surface_snapshot.json",
        observe_dir=observe_dir, inbox_dir=inbox_dir,
    ))
    return client, observe_dir, inbox_dir


def _write_report(observe_dir: Path, **over) -> BrokerReport:
    base = {
        "source_file": "KB_삼성전자.pdf", "file_sha256": "b" * 64,
        "registered_at": "2026-08-05T01:00:00+00:00", "symbol": "005930",
        "symbol_confidence": SYMBOL_CONFIDENCE_HIGH, "broker": "KB증권",
        "published_date": "2026-08-05", "target_price_krw": 92000, "opinion": "매수",
        "title": "삼성전자 기업분석", "text_excerpt": "본문 발췌", "full_text_chars": 4200,
    }
    base.update(over)
    report = BrokerReport(**base)
    write_json(
        broker_report_path(observe_dir, report.storage_symbol, report.file_sha256),
        report.to_dict(),
    )
    return report


def test_empty_reports_say_where_to_put_the_pdf(env):
    client, _observe, _inbox = env
    body = client.get("/api/reports?symbol=005930").json()
    assert body["symbol_reports"]["status"] == "EMPTY"
    assert "data/inbox/reports/" in body["symbol_reports"]["blank_reason"]
    assert body["inbox_pending"] == 0
    assert body["unmatched"]["count"] == 0


def test_symbol_reports_are_projected_newest_first(env):
    client, observe, _inbox = env
    _write_report(observe, file_sha256="c" * 64, published_date="2026-07-01")
    _write_report(observe, file_sha256="d" * 64, published_date="2026-08-05")
    body = client.get("/api/reports?symbol=005930").json()["symbol_reports"]
    assert body["status"] == "OK"
    assert [item["published_date"] for item in body["items"]] == ["2026-08-05", "2026-07-01"]
    assert body["items"][0]["target_price_krw"] == 92000
    assert body["items"][0]["broker"] == "KB증권"


def test_unmatched_reports_are_listed_with_their_reason(env):
    client, observe, _inbox = env
    _write_report(
        observe, file_sha256="e" * 64, symbol=None,
        symbol_confidence=SYMBOL_CONFIDENCE_UNMATCHED,
        symbol_blank_reason="파일명·본문 머리에서 종목코드도 종목명도 찾지 못했습니다.",
        symbol_candidates=(),
    )
    body = client.get("/api/reports").json()
    assert body["symbol_reports"] is None       # symbol 없이 물으면 종목 섹션은 없다
    assert body["unmatched"]["count"] == 1
    assert "찾지 못했" in body["unmatched"]["items"][0]["symbol_blank_reason"]


def test_broken_record_is_reported_as_broken_not_empty(env):
    """손상 기록을 '리포트 없음'으로 보여주면 사용자는 등록한 리포트가 사라진 줄 안다."""
    client, observe, _inbox = env
    path = broker_report_path(observe, "005930", "f" * 64)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    section = client.get("/api/reports?symbol=005930").json()["symbol_reports"]
    assert section["status"] == "BROKEN"
    assert section["broken"]


def test_invalid_symbol_is_rejected_with_a_reason(env):
    client, _observe, _inbox = env
    section = client.get("/api/reports?symbol=../../etc").json()["symbol_reports"]
    assert section["status"] == "INVALID"
    assert section["items"] == []


def test_upload_writes_only_into_the_inbox_and_defers_parsing(env):
    client, observe, inbox = env
    response = client.post("/api/reports/upload?filename=KB 리포트.pdf", content=_PDF)
    body = response.json()
    assert (response.status_code, body["ok"], body["parse"]) == (200, True, "PENDING_WORKER")
    saved = inbox_reports_dir(inbox) / body["saved_as"]
    assert saved.read_bytes() == _PDF
    # 대시보드는 파싱하지 않는다 — 기록은 아직 0이고 '처리 대기'가 정직하게 1이다.
    reports = client.get("/api/reports?symbol=005930").json()
    assert reports["inbox_pending"] == 1
    assert reports["symbol_reports"]["count"] == 0
    assert not (Path(observe) / "broker_reports").exists()


def test_upload_rejects_a_non_pdf_body(env):
    client, _observe, inbox = env
    response = client.post("/api/reports/upload?filename=x.pdf", content=b"<html>nope")
    assert response.status_code == 400
    assert "PDF" in response.json()["error"]
    assert not inbox_reports_dir(inbox).exists() or not list(inbox_reports_dir(inbox).iterdir())


def test_upload_rejects_oversize_by_declared_length(env):
    client, _observe, _inbox = env
    response = client.post(
        "/api/reports/upload?filename=x.pdf",
        content=b"%PDF-" + b"0" * (21 * 1024 * 1024),
    )
    assert response.status_code == 413


def test_report_routes_never_expose_a_write_path_to_records(env):
    """기록 자체를 표면이 쓰는 라우트는 없다(생산자는 워커 하나)."""
    client, _observe, _inbox = env
    assert client.post("/api/reports", json={}).status_code == 405
