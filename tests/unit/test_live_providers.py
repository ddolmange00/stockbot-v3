"""live_providers — 부분시장 결손 데이터무결성 가드 회귀 (보완 2026-06-22).

build_sector_rs_provider의 docstring 계약("KR=KOSPI+KOSDAQ, 전 market 성공 필수, partial이면 None →
sector 태그 전체 omit")을 집행 검증. 구버전은 fetch 예외 + all-empty(build_sector_members 후 `not members`)만
막아, 한 market이 빈 dict({})를 반환하면(예외 아님) KOSPI-only benchmark가 KR-wide로 둔갑해 SECTOR_LEADING/
LAGGING 태그·Track2 cohort를 오염시켰다. network 0(fetch_sector_classifications monkeypatch).
"""
from __future__ import annotations

import trade.observe.orchestration.live_providers as lp
from trade.observe.providers.krx_sector import SectorClassRow
from trade.shared.paths import kis_value_master_cache_path
from trade.shared.utils.env_loader import Settings


def _offline_taxonomy(monkeypatch):
    """KIS 마스터 조립을 차단한다 — 이 절의 주제는 KRX 부분시장 결손이지 마스터가 아니다.

    ⚠️ 없으면 ``build_sector_rs_provider(settings=None)`` 가 **기본 data/state 경로로** 마스터 zip
    을 실제로 받아 캐시를 쓴다(테스트가 네트워크·실 상태 디렉토리를 건드린다).
    """
    calls: list[object] = []
    monkeypatch.setattr(
        lp, "build_kis_sector_taxonomy", lambda settings: calls.append(settings)
    )
    return calls


def test_sector_rs_partial_submarket_empty_is_none(monkeypatch):
    # KOSPI 유효 분류 존재 + KOSDAQ 빈 응답(no exception) → 부분시장 결손이므로 None(가드가
    # build_sector_members 전에 차단). ⚠️가드 없으면 구버전은 KOSPI-only SectorRsLookup을 반환했다
    # (KOSPI-only benchmark가 KR-wide로 둔갑). valid SectorClassRow로 실버그를 충실히 재현(Codex 지적 반영).
    def partial_fetch(ref_date: str, mkt: str):
        if mkt == "KOSPI":
            return {"005930": SectorClassRow(sector="반도체", return_pct=1.5, market_cap_krw=4e14)}
        return {}

    calls = _offline_taxonomy(monkeypatch)
    monkeypatch.setattr(lp, "fetch_sector_classifications", partial_fetch)
    assert lp.build_sector_rs_provider("20260605", "KR") is None
    assert calls == [None]


def test_sector_rs_both_submarkets_empty_is_none(monkeypatch):
    # 전 market 빈 응답도 None(기존 all-empty `not members` 경로 유지 — 계약 pin·회귀 가드).
    _offline_taxonomy(monkeypatch)
    monkeypatch.setattr(lp, "fetch_sector_classifications", lambda ref_date, mkt: {})
    assert lp.build_sector_rs_provider("20260605", "KR") is None


def test_supply_short_builders_share_daily_cache_root(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    class _StubClient:
        def query(self, *, tr_id, path, params):
            del tr_id, path, params
            return {"output": []}

    supply = lp.build_supply_flow_provider(settings, client=_StubClient())
    short = lp.build_short_interest_provider(settings)

    assert supply is not None
    assert short is not None
    assert supply.cache_dir.parent == short.cache_dir.parent


def test_supply_builder_without_kis_client_returns_none(tmp_path):
    """RD-8.9: KIS 없으면 수급 provider 자체가 없다(pykrx 폴백 삭제 — 정직 실패)."""
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    assert lp.build_supply_flow_provider(settings, client=None) is None


# ── 종목명 해소 소스 (RD-8.9: pykrx → KIS 종목 마스터 캐시) ──────────────────────


def _write_master(state_dir, markets):
    import json

    from trade.shared.paths import kis_sector_master_cache_path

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
    lookup = lp.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == "삼성전자"
    assert lookup("000250") == "삼천당제약"
    assert lookup("999999") == ""  # 미등재 = 빈 문자열(날조 0 · 뉴스 조회 omit)


def test_kis_master_name_fn_builds_cache_once_when_missing(monkeypatch, tmp_path):
    """캐시가 없으면(첫 기동 순서) 같은 SSOT 빌더로 1회 생성 — 뉴스 축이 조용히 죽지 않는다."""
    calls = []

    def fake_build(*, master_cache_path, names_cache_path, client=None, value_cache_path=None):
        calls.append((client, value_cache_path))
        _write_master(tmp_path, {"KOSPI": {"005930": ["삼성전자", "ST", "0027", "0009", "0000"]}})

    import trade.observe.providers.kis_sector_master as ksm

    monkeypatch.setattr(ksm, "load_or_build_taxonomy", fake_build)
    lookup = lp.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == "삼성전자"
    # KIS 콜 0(무인증 정적 마스터만) + 이 1회 다운로드가 밸류 스냅샷도 채운다(SC-1② 2회 다운로드 금지).
    assert calls == [(None, kis_value_master_cache_path(tmp_path))]


def test_kis_master_name_fn_is_fail_soft_when_master_unavailable(monkeypatch, tmp_path):
    """마스터를 만들지도 읽지도 못하면 예외 없이 빈 이름 — 스캔은 계속된다(날조 0)."""
    import trade.observe.providers.kis_sector_master as ksm

    def boom(**_kwargs):
        raise OSError("no network")

    monkeypatch.setattr(ksm, "load_or_build_taxonomy", boom)
    lookup = lp.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == ""


def test_news_provider_injects_master_name_fn(tmp_path):
    _write_master(tmp_path, {"KOSPI": {"005930": ["삼성전자", "ST", "0027", "0009", "0000"]}})
    settings = Settings(
        {"DATA_STATE_DIR": str(tmp_path), "NAVER_CLIENT_ID": "id",
         "NAVER_CLIENT_SECRET": "sec"},
        "test",
    )

    provider = lp.build_news_provider(settings)

    assert provider is not None
    assert provider._resolve_name("005930") == "삼성전자"


# --------------------------------------------------------------------------- #
# DK-18 S8-a: KRX MDC 이탈 — 일봉 provider 조립이 KIS 로 완결된다
#
# owner 결정(2026-09-03) "krx 완전히 빼고 … kis 로 대체" + KRX 계정 CD007 잠금.
# 여기서 잠그는 것: ①KRX 로그인이 불가능한 상태에서도 조립이 성공한다 ②로그인 호출이 0 이다
# ③멤버십 as-of 가 provider 이름과 evidence 에 실려 나간다(구 구현은 로그 1줄이 유일한 흔적).
# --------------------------------------------------------------------------- #

def _write_value_master(state_dir, asof: str, codes=("005930", "000660")):
    import json

    path = kis_value_master_cache_path(state_dir)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps({
            "version": 1,
            "fetched_at_utc": "2026-09-03T00:00:00+00:00",
            "asof": asof,
            "rows": {
                code: [f"종목{code}", "KOSPI", 2500, "20260630", 6,
                       None, None, None, None, None, None, []]
                for code in codes
            },
        }, ensure_ascii=False),
        encoding="utf-8",
    )
    return path


class _MasterStubClient:
    """KisReadOnlyClient.query 대역 — 조립만 검증하므로 스윕은 유발하지 않는다."""

    def __init__(self) -> None:
        import types

        self.config = types.SimpleNamespace(
            tr_ids=types.SimpleNamespace(
                daily_chart="FHKST03010100", index_chart="FHKUP03500100"
            )
        )
        self.calls: list[str] = []

    def query(self, *, tr_id, path, params):
        del path, params
        self.calls.append(tr_id)
        return {}


def test_live_provider_assembles_with_krx_locked_and_never_logs_in(tmp_path, monkeypatch):
    from trade.observe.providers import krx_session

    logins: list[object] = []
    monkeypatch.setattr(krx_session, "authenticate_krx", lambda *a, **k: logins.append(a))
    # 마스터 재다운로드는 이 테스트 범위 밖(네트워크 0) — 이미 놓아둔 캐시를 쓰게 한다.
    monkeypatch.setattr(lp, "build_kis_sector_taxonomy", lambda *_a, **_kw: None)

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    _write_value_master(tmp_path, "20260903")
    client = _MasterStubClient()

    provider = lp.build_live_provider(
        settings, "KR", client=client, today_yyyymmdd="20260903"
    )

    assert logins == []                                        # KRX 로그인 호출 0
    assert provider.name == "kis_daily@membership=20260903"     # as-of 가 provider 이름에 각인
    assert client.calls == []                                   # 조립만으로 스윕을 유발하지 않는다

    evidence = provider.source_evidence()
    assert evidence.source == "kis_value_master_membership"
    assert evidence.revision == "membership:20260903:2"
    assert evidence.as_of == "2026-09-03T00:00:00+09:00"


def test_live_provider_marks_stale_membership_instead_of_pretending_fresh(tmp_path, monkeypatch):
    """멤버십이 오늘자가 아니면 STALE + 사유 — 신규상장 누락이 OK 로 위장되던 사고의 회귀 락."""
    from trade.shared.contracts.instrument_evidence import EvidenceHealth

    monkeypatch.setattr(lp, "build_kis_sector_taxonomy", lambda *_a, **_kw: None)
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    _write_value_master(tmp_path, "20260828")

    provider = lp.build_live_provider(
        settings, "KR", client=_MasterStubClient(), today_yyyymmdd="20260903"
    )
    evidence = provider.source_evidence()

    assert provider.name == "kis_daily@membership=20260828"
    assert evidence.health is EvidenceHealth.STALE
    assert evidence.error_code == "MEMBERSHIP_STALE"
    assert "20260828" in (evidence.blank_reason or "")


def test_live_provider_without_kis_credentials_fails_loud(tmp_path, monkeypatch):
    """KIS 자격증명 부재 = 빈 스캔 날조가 아니라 KisConfigError(원칙 D)."""
    import pytest
    from trade.shared.kis.config import KisConfigError

    monkeypatch.setattr(lp, "_shared_quote_client_or_none", lambda _s: None)
    with pytest.raises(KisConfigError):
        lp.build_live_provider(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"), "KR")
