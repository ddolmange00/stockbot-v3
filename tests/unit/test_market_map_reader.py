"""데스크 v2 시장 맵(`market_map.v1`) — 판독기 + `/v2`·`/api/v2/map` 라우트.

검사 축: ① KR 분류·시총이 섹터→종목으로 투영된다 ② US 는 멤버십만, 섹터·시총 = MISSING(0·기타로
강등 금지) ③ 소스 부재는 그 축만 비우고 사유를 남긴다 ④ mtime 이 바뀌면 재조립 ⑤ 라우트는 GET 전용,
번들 부재는 503 + 빌드 명령(빈 화면 금지).
"""
from __future__ import annotations

import json
import os
from pathlib import Path

from fastapi.testclient import TestClient

from stockbot.markets.kr.sources.kis_sector_master import (
    MasterRow,
    build_value_snapshot,
    save_master_cache,
    save_sector_names_cache,
    save_value_master_cache,
)
from stockbot.shared.paths import (
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
    us_universe_master_cache_path,
)
from stockbot.surface.dashboard import app as dashboard_app
from stockbot.surface.dashboard.app import create_app
from stockbot.surface.dashboard.market_map_reader import SCHEMA_VERSION, MarketMapReader

_FETCHED = "2026-09-18T09:00:00+00:00"


def _write_kr(state: Path, *, with_value: bool = True) -> None:
    markets = {
        "KOSPI": {
            "000020": MasterRow(code="000020", name="동화약품", group_code="ST",
                                sector_large="10", sector_mid="0009", sector_small="",
                                market_cap_100m=1416),
            "005930": MasterRow(code="005930", name="삼성전자", group_code="ST",
                                sector_large="10", sector_mid="0013", sector_small="",
                                market_cap_100m=4_000_000),
        },
        "KOSDAQ": {
            # 코스닥 중분류는 1xxx 코드(별도 버킷). 시총 없음 + 업종명 캐시에 없는 코드 = 미해석.
            "900000": MasterRow(code="900000", name="시총없음", group_code="ST",
                                sector_large="10", sector_mid="1010", sector_small=""),
        },
    }
    save_master_cache(kis_sector_master_cache_path(state), markets,
                      fetched_at_utc=_FETCHED, asof="20260918")
    save_sector_names_cache(kis_sector_names_cache_path(state),
                            {"0009": "제약", "0013": "전기·전자"},
                            fetched_at_utc=_FETCHED, asof="20260918")
    if with_value:
        save_value_master_cache(
            kis_value_master_cache_path(state),
            build_value_snapshot(markets, fetched_at_utc=_FETCHED, asof="20260918"),
        )


def _write_us(state: Path) -> None:
    path = Path(us_universe_master_cache_path(state))
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({
        "schema_version": "us_universe_master.v1", "source_date": "20260919",
        "symbols": [
            {"symbol": "AAPL", "name": "Apple Inc.", "name_ko": "애플", "exchange": "NASDAQ"},
            {"symbol": "IBM", "name": "IBM", "name_ko": "", "exchange": "NYSE"},
        ],
    }), encoding="utf-8")


def test_kr_nodes_carry_sector_and_mcap_and_us_is_missing_not_zero(tmp_path) -> None:
    state = tmp_path / "state"
    _write_kr(state)
    _write_us(state)

    doc = MarketMapReader(state).report()

    assert doc["schema_version"] == SCHEMA_VERSION
    # 업종명 미해석(1010)은 사유로 드러난다 — 코드값 섹터를 정상으로 위장하지 않는다
    assert len(doc["blank_reasons"]) == 1 and "미해석" in doc["blank_reasons"][0]
    assert "1010" in doc["blank_reasons"][0]
    assert doc["counts"] == {"nodes": 5, "kr": 3, "us": 2, "sectors": 5, "mcap_known": 2}
    assert doc["asof"] == {"kr_sector": "20260918", "kr_value": "20260918", "us_universe": "20260919"}
    by_id = {n["id"]: n for n in doc["nodes"]}
    samsung = by_id["KR:005930"]
    assert samsung["sector_id"] == "KR:0013" and samsung["mcap_100m"] == 4_000_000
    assert samsung["sector_quality"] == "HEALTHY" and samsung["mcap_quality"] == "HEALTHY"
    # 시총이 없는 KR 종목은 0 이 아니라 null + MISSING · 업종명 미해석은 NAME_UNRESOLVED
    assert by_id["KR:900000"]["mcap_100m"] is None
    assert by_id["KR:900000"]["mcap_quality"] == "MISSING"
    assert by_id["KR:900000"]["sector_id"] == "KR:1010"
    assert by_id["KR:900000"]["sector_quality"] == "NAME_UNRESOLVED"
    # US = 거래소 묶음, 섹터·시총 미수집을 그대로 말한다
    apple = by_id["US:AAPL"]
    assert apple["sector_id"] == "US:NASDAQ" and apple["name"] == "애플"
    assert apple["sector_quality"] == "MISSING" and apple["mcap_100m"] is None
    assert by_id["US:IBM"]["name"] == "IBM"
    sectors = {s["id"]: s for s in doc["sectors"]}
    assert sectors["KR:0013"]["name"] == "전기·전자"
    assert sectors["KR:0013"]["count"] == 1 and sectors["KR:0013"]["mcap_known"] == 1
    assert sectors["KR:0013"]["mcap_100m"] == 4_000_000
    assert sectors["KR:1010"]["name"] == "1010 (업종명 미해석)" and sectors["KR:1010"]["mcap_100m"] is None
    assert sectors["US:NASDAQ"]["mcap_100m"] is None
    assert "섹터 미수집" in sectors["US:NASDAQ"]["name"]
    # 정렬: 시장 → 시총 내림차순 → 이름
    assert [s["id"] for s in doc["sectors"]][:2] == ["KR:0013", "KR:0009"]


def test_missing_sources_blank_only_their_axis_with_a_reason(tmp_path) -> None:
    state = tmp_path / "state"
    _write_kr(state, with_value=False)

    doc = MarketMapReader(state).report()

    assert doc["counts"]["kr"] == 3 and doc["counts"]["us"] == 0
    assert doc["counts"]["mcap_known"] == 0
    assert all(n["mcap_100m"] is None for n in doc["nodes"])
    assert doc["asof"]["kr_value"] is None and doc["asof"]["us_universe"] is None
    assert any("kis_value_master.json" in r for r in doc["blank_reasons"])
    assert any("us_universe_master.json" in r and "없음" in r for r in doc["blank_reasons"])


def test_corrupt_kr_master_is_reported_as_corrupt_not_as_not_yet_created(tmp_path) -> None:
    state = tmp_path / "state"
    path = Path(kis_sector_master_cache_path(state))
    path.parent.mkdir(parents=True)
    path.write_text('{"version": 0}', encoding="utf-8")

    doc = MarketMapReader(state).report()

    assert doc["counts"]["nodes"] == 0
    kr = [r for r in doc["blank_reasons"] if "kis_sector_master.json" in r]
    assert len(kr) == 1 and "손상" in kr[0] and "최초 기동" not in kr[0]


def test_malformed_us_master_leaves_a_reason_instead_of_silent_zero(tmp_path) -> None:
    state = tmp_path / "state"
    _write_kr(state)
    path = Path(us_universe_master_cache_path(state))
    path.write_text(json.dumps({"schema_version": "us_universe_master.v2", "symbols": {}}), encoding="utf-8")

    doc = MarketMapReader(state).report()

    assert doc["counts"]["us"] == 0 and doc["asof"]["us_universe"] is None
    assert any("schema_version 불일치" in r and "v2" in r for r in doc["blank_reasons"])

    path.write_text(json.dumps({"schema_version": "us_universe_master.v1", "symbols": {}}), encoding="utf-8")
    os.utime(path, (path.stat().st_mtime + 5, path.stat().st_mtime + 5))
    doc = MarketMapReader(state).report()
    assert any("symbols 가 배열이 아님" in r for r in doc["blank_reasons"])


def test_reader_rebuilds_when_a_master_file_changes(tmp_path) -> None:
    state = tmp_path / "state"
    _write_kr(state)
    reader = MarketMapReader(state)
    first = reader.report()
    assert first["counts"]["us"] == 0 and reader.report() is first  # 같은 mtime → 캐시 재사용

    _write_us(state)
    us_path = Path(us_universe_master_cache_path(state))
    os.utime(us_path, (us_path.stat().st_mtime + 5, us_path.stat().st_mtime + 5))

    second = reader.report()
    assert second is not first and second["counts"]["us"] == 2


def test_routes_are_get_only_and_bundle_absence_is_a_503_not_a_blank_page(tmp_path, monkeypatch) -> None:
    state = tmp_path / "state"
    log_dir = tmp_path / "logs"
    log_dir.mkdir()
    _write_kr(state)
    monkeypatch.setattr(dashboard_app, "_V2_TEMPLATE", tmp_path / "missing" / "v2_desk.html")
    client = TestClient(create_app(state, log_dir, surface_snapshot_path=tmp_path / "observe" / "s.json"))

    page = client.get("/v2")
    assert page.status_code == 503
    assert "pnpm build" in page.text and "/api/v2/map" in page.text

    api = client.get("/api/v2/map")
    assert api.status_code == 200
    assert api.headers["cache-control"] == "max-age=300"
    body = api.json()
    assert body["schema_version"] == SCHEMA_VERSION and body["counts"]["kr"] == 3

    assert client.post("/api/v2/map", json={}).status_code == 405
    assert client.post("/v2", json={}).status_code == 405


def test_v2_page_serves_the_built_bundle_uncached(tmp_path, monkeypatch) -> None:
    state = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state.mkdir()
    log_dir.mkdir()
    bundle = tmp_path / "v2_desk.html"
    bundle.write_text("<!doctype html><title>Desk v2</title>", encoding="utf-8")
    monkeypatch.setattr(dashboard_app, "_V2_TEMPLATE", bundle)
    client = TestClient(create_app(state, log_dir, surface_snapshot_path=tmp_path / "observe" / "s.json"))

    page = client.get("/v2")
    assert page.status_code == 200 and "Desk v2" in page.text
    assert page.headers["cache-control"] == "no-store, must-revalidate"
