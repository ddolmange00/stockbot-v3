"""desk_collectors — 종목명 해소 소스 (RD-8.9: KRX MDC → KIS 종목 마스터 캐시).

``build_kis_master_name_fn`` 은 2026-10-03(STR-25 S2) ``app.scan.live_providers`` 에서 옮겨 왔고,
그 스캔 조립 모듈은 삭제됐다(STR-25 1-D2). 이 회귀는 옮겨 온 함수를 그대로 잠근다 — 전 케이스
network 0, state 루트는 tmp 로 격리한다(실 ``data/state`` 판독 금지).
"""
from __future__ import annotations

import stockbot.markets.kr.sources.desk_collectors as dc
from stockbot.shared.paths import kis_value_master_cache_path
from stockbot.shared.utils.env_loader import Settings


def _write_master(state_dir, markets):
    import json

    from stockbot.shared.paths import kis_sector_master_cache_path

    path = kis_sector_master_cache_path(state_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps({
            "version": 1, "fetched_at_utc": "2026-08-02T00:00:00+00:00",
            "asof": "20260802", "markets": markets,
        }, ensure_ascii=False),
        encoding="utf-8",
    )


def test_kis_master_name_fn_resolves_from_local_cache(tmp_path):
    """네트워크 0 — 무인증 마스터 캐시 직독으로 티커→한글명."""
    _write_master(tmp_path, {
        "KOSPI": {"005930": ["삼성전자", "ST", "0027", "0009", "0000"]},
        "KOSDAQ": {"000250": ["삼천당제약", "ST", "1009", "1024", "0000"]},
    })
    lookup = dc.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == "삼성전자"
    assert lookup("000250") == "삼천당제약"
    assert lookup("999999") == ""  # 미등재 = 빈 문자열(날조 0 · 뉴스 조회 omit)


def test_kis_master_name_fn_builds_cache_once_when_missing(monkeypatch, tmp_path):
    """캐시가 없으면(첫 기동 순서) 같은 SSOT 빌더로 1회 생성 — 뉴스 축이 조용히 죽지 않는다."""
    calls = []

    def fake_build(*, master_cache_path, names_cache_path, client=None, value_cache_path=None):
        calls.append((client, value_cache_path))
        _write_master(tmp_path, {"KOSPI": {"005930": ["삼성전자", "ST", "0027", "0009", "0000"]}})

    import stockbot.markets.kr.sources.kis_sector_master as ksm

    monkeypatch.setattr(ksm, "load_or_build_taxonomy", fake_build)
    lookup = dc.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == "삼성전자"
    # KIS 콜 0(무인증 정적 마스터만) + 이 1회 다운로드가 밸류 스냅샷도 채운다(SC-1② 2회 다운로드 금지).
    assert calls == [(None, kis_value_master_cache_path(tmp_path))]


def test_kis_master_name_fn_is_fail_soft_when_master_unavailable(monkeypatch, tmp_path):
    """마스터를 만들지도 읽지도 못하면 예외 없이 빈 이름 — 호출부는 계속된다(날조 0)."""
    import stockbot.markets.kr.sources.kis_sector_master as ksm

    def boom(**_kwargs):
        raise OSError("no network")

    monkeypatch.setattr(ksm, "load_or_build_taxonomy", boom)
    lookup = dc.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == ""
