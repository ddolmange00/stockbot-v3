"""live_providers — 부분시장 결손 데이터무결성 가드 회귀 (보완 2026-06-22).

build_sector_rs_provider의 docstring 계약("KR=KOSPI+KOSDAQ, 전 market 성공 필수, partial이면 None →
sector 태그 전체 omit")을 집행 검증. 구버전은 fetch 예외 + all-empty(build_sector_members 후 `not members`)만
막아, 한 market이 빈 dict({})를 반환하면(예외 아님) KOSPI-only benchmark가 KR-wide로 둔갑해 SECTOR_LEADING/
LAGGING 태그·Track2 cohort를 오염시켰다. network 0(fetch_sector_classifications monkeypatch).
"""
from __future__ import annotations

import trade.observe.orchestration.live_providers as lp
from trade.observe.providers.krx_sector import SectorClassRow
from trade.shared.utils.env_loader import Settings


def test_sector_rs_partial_submarket_empty_is_none(monkeypatch):
    # KOSPI 유효 분류 존재 + KOSDAQ 빈 응답(no exception) → 부분시장 결손이므로 None(가드가
    # build_sector_members 전에 차단). ⚠️가드 없으면 구버전은 KOSPI-only SectorRsLookup을 반환했다
    # (KOSPI-only benchmark가 KR-wide로 둔갑). valid SectorClassRow로 실버그를 충실히 재현(Codex 지적 반영).
    def partial_fetch(ref_date: str, mkt: str):
        if mkt == "KOSPI":
            return {"005930": SectorClassRow(sector="반도체", return_pct=1.5, market_cap_krw=4e14)}
        return {}

    monkeypatch.setattr(lp, "fetch_sector_classifications", partial_fetch)
    assert lp.build_sector_rs_provider("20260605", "KR") is None


def test_sector_rs_both_submarkets_empty_is_none(monkeypatch):
    # 전 market 빈 응답도 None(기존 all-empty `not members` 경로 유지 — 계약 pin·회귀 가드).
    monkeypatch.setattr(lp, "fetch_sector_classifications", lambda ref_date, mkt: {})
    assert lp.build_sector_rs_provider("20260605", "KR") is None


def test_supply_short_builders_share_daily_cache_root(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    supply = lp.build_supply_flow_provider(settings)
    short = lp.build_short_interest_provider(settings)

    assert supply is not None
    assert short is not None
    assert supply.cache_dir.parent == short.cache_dir.parent
