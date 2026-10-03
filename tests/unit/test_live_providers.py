"""live_providers — 섹터 RS 조립·수급 provider·종목명 해소·KIS 일봉 조립 회귀.

DK-18 S8 최종 purge(2026-09-03)로 섹터 RS **수치축**(등락률·시총) 소스였던 KRX MDC 분류 프레임이
사라졌고, S9-a(2026-09-05)가 그 수치축을 **per-date 전시장 OHLCV 캐시**로 복원했다(추가 API 콜 0).
그래서 이 절이 잠그는 사실은 둘이다: ①캐시가 warm 이면 **실제 RS 가 산출돼 후보 enrich 까지
흐른다**(뮤테이션 = 캐시 없으면 태그 0) ②만들 수 없거나 강등된 조건(콜드 캐시·짧은 창·anchor
지연·v1 계보 미상·시총 폴백)은 **날조·숨김 없이 사유로 각인**된다. 전 케이스 network 0 이고
state 루트는 tmp 로 격리한다(실 ``data/state`` 판독 금지).
"""
from __future__ import annotations

import pytest

import stockbot.app.scan.live_providers as lp
from stockbot.shared.paths import kis_value_master_cache_path
from stockbot.shared.utils.env_loader import Settings


def _offline_taxonomy(monkeypatch):
    """KIS 마스터 조립을 차단한다(반환 None = 마스터 확보 실패 경로).

    ⚠️ 없으면 ``build_sector_rs_provider(settings=None)`` 가 **기본 data/state 경로로** 마스터 zip
    을 실제로 받아 캐시를 쓴다(테스트가 네트워크·실 상태 디렉토리를 건드린다).
    """
    calls: list[object] = []
    monkeypatch.setattr(
        lp, "build_kis_sector_taxonomy", lambda settings, **_kw: calls.append(settings)
    )
    return calls


class _TaxonomyRow:
    def __init__(self, name: str, sector: str, blank_reason: str = "") -> None:
        self.name = name
        self.sector = sector
        self.blank_reason = blank_reason


class _Taxonomy:
    asof = "20260903"
    fetched_at_utc = "2026-09-03T00:00:00+00:00"

    def __init__(self, rows) -> None:
        self.rows = rows


def test_sector_rs_is_omitted_with_an_explicit_numeric_source_reason(
    monkeypatch, tmp_path, caplog
):
    """분류(KIS 마스터)는 있어도 **수치축 창을 못 만들면 RS 를 만들지 않는다** — 사유 필수.

    구 구현은 KRX 분류 프레임 fetch 실패를 "classification fetch failed" 로만 흘려 일시 장애처럼
    보였다. S9-a 에서 수치축은 per-date OHLCV 캐시로 복원됐지만 **캐시가 콜드하면**(완료 거래일
    2개 미만) 여전히 만들 수 없고, 그 사유가 로그에 남지 않으면 sector 태그 전멸이 관측되지 않는다.
    """
    import logging

    monkeypatch.setattr(
        lp, "build_kis_sector_taxonomy",
        lambda settings, **_kw: _Taxonomy({"005930": _TaxonomyRow("삼성전자", "전기전자")}),
    )
    with caplog.at_level(logging.WARNING):
        assert lp.build_sector_rs_provider(
            "20260605", "KR", settings=_isolated(tmp_path)
        ) is None

    assert any(
        getattr(rec, "reason", None)
        == "SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE"
        for rec in caplog.records
    )


def test_sector_rs_still_feeds_the_listed_name_dictionary_from_the_kis_master(
    monkeypatch, tmp_path
):
    """RS 가 omit 돼도 **상장사명 사전 소비자(뉴스 관련성 필터)는 계속 채워진다**.

    구 구현은 이 사전을 KRX 분류 프레임의 ``종목명`` 에서 뽑았다. 프레임을 지우면서 여기를 안
    옮기면 뉴스 관련성 필터가 조용히 빈 사전으로 돈다(소비자 유실 = O-① 배선 미완결).
    """
    monkeypatch.setattr(
        lp, "build_kis_sector_taxonomy",
        lambda settings, **_kw: _Taxonomy({
            "005930": _TaxonomyRow("삼성전자", "전기전자"),
            "000660": _TaxonomyRow("SK하이닉스", "0013", blank_reason="sector_name_unresolved"),
            "900000": _TaxonomyRow("스팩1호", ""),
        }),
    )
    names: set[str] = set()

    assert lp.build_sector_rs_provider(
        "20260605", "KR", listed_names_out=names, settings=_isolated(tmp_path)
    ) is None
    assert names == {"삼성전자", "SK하이닉스", "스팩1호"}


def test_sector_rs_without_a_master_reports_zero_classification(
    monkeypatch, tmp_path, caplog
):
    """마스터 확보 실패 = 분류 0 + 같은 omit 사유(구 KRX 폴백 없음 — 없으면 없다고 말한다)."""
    import logging

    _offline_taxonomy(monkeypatch)  # build_kis_sector_taxonomy → None
    names: set[str] = set()
    with caplog.at_level(logging.WARNING):
        assert lp.build_sector_rs_provider(
            "20260605", "KR", listed_names_out=names, settings=_isolated(tmp_path)
        ) is None

    assert names == set()
    assert any(
        getattr(rec, "classified_symbols", None) == 0
        and getattr(rec, "reason", None) == "SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE"
        for rec in caplog.records
    )


def _isolated(tmp_path):
    """state 루트를 tmp 로 격리 — 캐시·밸류 마스터 판독이 실 ``data/state`` 를 건드리지 않는다."""
    return Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")


def _write_ohlcv_cache_date(
    tmp_path,
    date: str,
    closes: dict,
    *,
    caps: dict | None = None,
    version: int = 2,
) -> None:
    """per-date 전시장 OHLCV 캐시 파일 1건(envelope v2 기본·``version=1`` 로 구 파일 재현).

    ``closes`` = {ticker: close}, ``caps`` = {ticker: 시총 KRW}(미지정 = 공식 시총 없음).
    """
    import json

    from stockbot.shared.paths import market_ohlcv_cache_dir

    cache_dir = market_ohlcv_cache_dir(tmp_path)
    cache_dir.mkdir(parents=True, exist_ok=True)
    bars = {t: [c, c, c, c, 1000.0] for t, c in closes.items()}
    if version < 2:
        payload = {"version": 1, "bars": bars}
    else:
        payload = {
            "version": 2,
            "source": "KRX_OPENAPI",
            "price_basis": "raw",
            "symbol_count": len(bars),
            "bars": bars,
            "official": {t: [None, cap] for t, cap in (caps or {}).items()},
        }
    (cache_dir / f"KR_{date}.json").write_text(json.dumps(payload), encoding="utf-8")


_RS_DATES = ("20260901", "20260902", "20260903")
# 3섹터 x 3종목(SectorRsParams.min_members=3 · min_sectors_for_rank=3 = 랭크 자격 하한).
_RS_SYMBOLS = {
    "A1": "전기전자", "A2": "전기전자", "A3": "전기전자",
    "B1": "화학", "B2": "화학", "B3": "화학",
    "C1": "은행", "C2": "은행", "C3": "은행",
}
# 창 수익률: A = +10%(최강) · B = 0% · C = -10%(최약).
_RS_MOVE = {"A": 1.10, "B": 1.00, "C": 0.90}


def _seed_sector_rs_cache(tmp_path, *, dates=_RS_DATES, version: int = 2, caps=None) -> None:
    caps = caps if caps is not None else dict.fromkeys(_RS_SYMBOLS, 1e11)
    for i, date in enumerate(dates):
        last = i == len(dates) - 1
        closes = {
            t: (100.0 * _RS_MOVE[t[0]] if last else 100.0) for t in _RS_SYMBOLS
        }
        _write_ohlcv_cache_date(tmp_path, date, closes, caps=caps, version=version)


def _seed_value_master(tmp_path, caps_100m: dict) -> None:
    """KIS 밸류 마스터 스냅샷(시총 폴백 소스)을 tmp state 루트에 심는다(억원 단위)."""
    from stockbot.markets.kr.sources.kis_sector_master import (
        KisValueRow,
        KisValueSnapshot,
        ValueMetrics,
        save_value_master_cache,
    )
    from stockbot.shared.paths import kis_value_master_cache_path

    save_value_master_cache(
        kis_value_master_cache_path(tmp_path),
        KisValueSnapshot(
            rows={
                code: KisValueRow(
                    code=code, name=f"종목{code}", market="KOSPI",
                    market_cap_100m=cap, fiscal_period_end="20260630",
                    metrics=ValueMetrics(),
                )
                for code, cap in caps_100m.items()
            },
            fetched_at_utc="2026-09-03T00:00:00+00:00",
            asof="20260903",
        ),
    )


def _seed_taxonomy(monkeypatch, symbols=None):
    rows = {
        t: _TaxonomyRow(f"종목{t}", sector)
        for t, sector in (symbols or _RS_SYMBOLS).items()
    }
    monkeypatch.setattr(lp, "build_kis_sector_taxonomy", lambda settings, **_kw: _Taxonomy(rows))


def test_sector_rs_numeric_axis_is_restored_from_the_per_date_ohlcv_cache(
    monkeypatch, tmp_path
):
    """S9-a: 분류(KIS 마스터) + 수치축(per-date OHLCV 캐시) → **실제 RS 가 산출된다**(콜 0).

    같은 분류로도 캐시가 비면 provider 자체가 없다(아래 뮤테이션) — 즉 이 테스트가 잠그는 것은
    "수치축 소스가 살아나면 섹터 태그가 붙는다"는 배선 사실이다.
    """
    _seed_taxonomy(monkeypatch)
    _seed_sector_rs_cache(tmp_path)

    lookup = lp.build_sector_rs_provider("20260903", "KR", settings=_isolated(tmp_path))

    assert lookup is not None
    signals = lookup.sector_signals()
    assert [s.sector for s in signals] == ["전기전자", "화학", "은행"]  # RS 내림차순
    assert signals[0].is_leading is True and signals[-1].is_lagging is True
    assert lookup.get_sector_rs("A1").is_leading is True
    assert lookup.get_sector_rs("C3").is_lagging is True
    # 21세션 창을 요청했지만 캐시가 3일치뿐 → 값은 내되 사실을 각인(숨김 금지).
    evidence = lookup.source_evidence()
    assert evidence.source == "sector_rs"
    assert evidence.coverage == 1.0
    assert evidence.error_code == "SECTOR_RS_HORIZON_SHORT"


def test_sector_rs_tags_reach_the_candidate_enricher_only_when_the_cache_is_warm(
    monkeypatch, tmp_path
):
    """소비자 뮤테이션: 같은 종목이 **캐시 있음 → SECTOR_LEADING 태그**, 없음 → 무태그.

    후보 파일의 sector 태그는 ``enrich_sector`` 가 이 provider 로부터 만든다. 소스만 살리고
    소비자까지 흐르는지 확인하지 않으면 "생산자만 만들고 끝"이 된다(§3-O).
    """
    from stockbot.strategies.signals.enrich.momentum import TAG_SECTOR_LEADING, enrich_sector

    _seed_taxonomy(monkeypatch)
    cold = lp.build_sector_rs_provider("20260903", "KR", settings=_isolated(tmp_path))
    assert cold is None
    assert enrich_sector("A1", sector_rs_provider=cold) == []

    _seed_sector_rs_cache(tmp_path)
    warm = lp.build_sector_rs_provider("20260903", "KR", settings=_isolated(tmp_path))
    votes = enrich_sector("A1", sector_rs_provider=warm)

    assert [v.engine_name for v in votes] == ["sector_rs"]
    assert TAG_SECTOR_LEADING in votes[0].votes
    assert votes[0].raw_factors["sector_rs_pctile"] == 100.0
    assert votes[0].family_scores == {}  # soft 태그 — 랭킹 가중 0(측정 전 규율)


def test_sector_rs_computes_on_v1_cache_dates_but_stamps_unknown_price_basis(
    monkeypatch, tmp_path
):
    """구 v1 파일(계보 미상)만 있는 창은 **계산하되** ``price_basis=unknown`` 을 각인한다.

    omit 하면 이관 기간에 섹터 축이 통째로 죽고(숨김), 조용히 계산하면 기준 혼합 위험이 안 보인다.
    v1 파일에는 ``official`` 블록 자체가 없으므로 시총은 밸류 마스터 폴백이 유일 경로다(그래서
    폴백이 없으면 v1-only 창은 cross-section 이 통째로 빈다 — 아래 no-usable-member 테스트).
    """
    _seed_taxonomy(monkeypatch)
    _seed_sector_rs_cache(tmp_path, version=1)
    _seed_value_master(tmp_path, dict.fromkeys(_RS_SYMBOLS, 1000))

    lookup = lp.build_sector_rs_provider("20260903", "KR", settings=_isolated(tmp_path))

    assert lookup is not None
    assert lookup.get_sector_rs("A1").is_leading is True  # 값은 나온다
    evidence = lookup.source_evidence()
    assert evidence.health.value == "STALE"
    assert "price_basis=unknown on 3/3" in evidence.blank_reason
    assert "KIS value master for 9/9" in evidence.blank_reason


def test_sector_rs_uses_the_value_master_cap_when_the_official_cap_is_missing(
    monkeypatch, tmp_path
):
    """시총 폴백: 공식 MKTCAP 결손 종목은 밸류 마스터 시총으로 가중하고 **그 사실을 센다**.

    어디서도 시총을 못 얻은 종목은 cross-section 에서 빠진다(0 으로 채우면 '시총 0원' 거짓).
    """
    _seed_taxonomy(monkeypatch)
    _seed_sector_rs_cache(
        tmp_path, caps={t: 1e11 for t in _RS_SYMBOLS if t not in ("A3", "C3")}
    )
    _seed_value_master(tmp_path, {"A3": 1000})  # 1000억원 = 1e11 KRW(다른 종목과 동일 가중)

    lookup = lp.build_sector_rs_provider("20260903", "KR", settings=_isolated(tmp_path))

    assert lookup is not None
    # A3 는 폴백 시총으로 살아남고, C3(둘 다 없음)는 빠져 은행 섹터가 min_members 미달 → 무신호.
    assert lookup.get_sector_rs("A3") is not None
    assert lookup.get_sector_rs("C3") is None
    evidence = lookup.source_evidence()
    assert "KIS value master for 1/8" in evidence.blank_reason


def test_sector_rs_stamps_a_stale_anchor_when_the_cache_lags_the_requested_session(
    monkeypatch, tmp_path
):
    """캐시 최신 날짜 < 요청 세션 = 값은 내되 anchor 지연을 각인(조용한 대체 금지)."""
    _seed_taxonomy(monkeypatch)
    _seed_sector_rs_cache(tmp_path)

    lookup = lp.build_sector_rs_provider("20260907", "KR", settings=_isolated(tmp_path))

    assert lookup is not None
    evidence = lookup.source_evidence()
    assert evidence.error_code == "SECTOR_RS_ANCHOR_STALE"
    assert "anchor 20260903 older than requested 20260907" in evidence.blank_reason
    assert evidence.as_of == "2026-09-03T00:00:00+09:00"  # 실제 계산 anchor


def test_sector_rs_omits_symbols_missing_a_window_endpoint(monkeypatch, tmp_path):
    """창 양 끝 완료봉이 다 있는 종목만 채택 — 종목마다 다른 지평이 섞이면 RS 가 오염된다."""
    _seed_taxonomy(monkeypatch)
    _seed_sector_rs_cache(tmp_path)
    # A3 를 base 날짜에서만 제거(anchor 에는 존재) → 창이 짧아진 종목은 채택하지 않는다.
    closes = {t: 100.0 for t in _RS_SYMBOLS if t != "A3"}
    _write_ohlcv_cache_date(
        tmp_path, _RS_DATES[0], closes, caps=dict.fromkeys(closes, 1e11)
    )

    lookup = lp.build_sector_rs_provider("20260903", "KR", settings=_isolated(tmp_path))

    assert lookup is not None
    assert lookup.get_sector_rs("A3") is None       # 자기 창이 없으면 무신호
    assert lookup.get_sector_rs("A1") is None       # 전기전자가 min_members 미달로 통째 탈락
    assert lookup.source_evidence().coverage == 8 / 9


def test_sector_rs_returns_none_when_the_cross_section_has_no_usable_member(
    monkeypatch, tmp_path, caplog
):
    """창은 있으나 쓸 수 있는 종목이 0 = 날조 대신 omit + **다른 사유 토큰**(콜드 캐시와 구분)."""
    import logging

    _seed_taxonomy(monkeypatch)
    _seed_sector_rs_cache(tmp_path, caps={})  # 공식 시총 0건 + 밸류 마스터 없음

    with caplog.at_level(logging.WARNING):
        assert lp.build_sector_rs_provider(
            "20260903", "KR", settings=_isolated(tmp_path)
        ) is None

    assert any(
        getattr(rec, "reason", None) == "SECTOR_RS_CROSS_SECTION_EMPTY"
        and getattr(rec, "cap_missing", None) == 9
        for rec in caplog.records
    )


def test_supply_builder_uses_the_shared_daily_cache_root_and_short_builder_is_gone(tmp_path):
    """수급은 공용 일 캐시 루트를 쓰고, 공매도 **잔고 빌더는 존재하지 않는다**(DK-18 S8).

    잔고는 소스가 사라졌고 KIS 공매도 *거래량*은 등가가 아니다. 빌더 seam 을 남겨 두면 다음
    배선이 거기에 거래량을 끼워 넣어 "급감=커버=스퀴즈" 해석이 조용히 거짓이 된다.
    """
    from stockbot.shared.paths import krx_supply_short_cache_dir

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    class _StubClient:
        def query(self, *, tr_id, path, params):
            del tr_id, path, params
            return {"output": []}

    supply = lp.build_supply_flow_provider(settings, client=_StubClient())

    assert supply is not None
    assert supply.cache_dir.parent == krx_supply_short_cache_dir(tmp_path)
    assert not hasattr(lp, "build_short_interest_provider")


def test_supply_builder_without_kis_client_returns_none(tmp_path):
    """RD-8.9: KIS 없으면 수급 provider 자체가 없다(KRX MDC 폴백 삭제 — 정직 실패)."""
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    assert lp.build_supply_flow_provider(settings, client=None) is None


# ── 종목명 해소 소스 (RD-8.9: KRX MDC → KIS 종목 마스터 캐시) ──────────────────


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

    import stockbot.markets.kr.sources.kis_sector_master as ksm

    monkeypatch.setattr(ksm, "load_or_build_taxonomy", fake_build)
    lookup = lp.build_kis_master_name_fn(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))

    assert lookup("005930") == "삼성전자"
    # KIS 콜 0(무인증 정적 마스터만) + 이 1회 다운로드가 밸류 스냅샷도 채운다(SC-1② 2회 다운로드 금지).
    assert calls == [(None, kis_value_master_cache_path(tmp_path))]


def test_kis_master_name_fn_is_fail_soft_when_master_unavailable(monkeypatch, tmp_path):
    """마스터를 만들지도 읽지도 못하면 예외 없이 빈 이름 — 스캔은 계속된다(날조 0)."""
    import stockbot.markets.kr.sources.kis_sector_master as ksm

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
    """KRX 계정이 잠긴 상태에서도 조립이 완결된다 — 로그인 모듈은 삭제됐다(S8 최종 purge)."""
    import importlib

    with pytest.raises(ModuleNotFoundError):
        importlib.import_module("stockbot.markets.kr.sources.krx_session")
    # 마스터 재다운로드는 이 테스트 범위 밖(네트워크 0) — 이미 놓아둔 캐시를 쓰게 한다.
    monkeypatch.setattr(lp, "build_kis_sector_taxonomy", lambda *_a, **_kw: None)

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    _write_value_master(tmp_path, "20260903")
    client = _MasterStubClient()

    provider = lp.build_live_provider(
        settings, "KR", client=client, today_yyyymmdd="20260903"
    )

    assert provider.name == "kis_daily@membership=20260903"     # as-of 가 provider 이름에 각인
    assert client.calls == []                                   # 조립만으로 스윕을 유발하지 않는다

    evidence = provider.source_evidence()
    assert evidence.source == "kis_value_master_membership"
    assert evidence.revision == "membership:20260903:2"
    assert evidence.as_of == "2026-09-03T00:00:00+09:00"


def test_live_assembly_installs_the_kr_daily_source_config_in_this_process(tmp_path, monkeypatch):
    """**라이브 프로세스가 KRX Open API 키를 설치한다**(quant-reviewer S2-1 회귀 락).

    ``krx_ohlcv`` 의 소스 구성은 프로세스 전역이고, 구 배선은 warmup CLI 만 그것을 설치했다.
    그래서 러너/스캔 프로세스에서는 1차(Open API)가 통째로 빠져 항상 ``openapi_key_absent`` →
    아카이브(야간 배치라 최신 완료세션 없음) → ``SOURCE_STALE`` → breadth omit → 후보 파일
    ``market_context`` 결손이었는데, 화면은 지수 캐시 폴백으로 정상처럼 보였다(조용한 결손).
    breadth 는 캐시를 안 거치고 ``fetch_ohlcv_by_ticker_with_source`` 를 직접 부르므로 설치 지점은
    일봉 provider 조립이어야 한다.
    """
    from stockbot.markets.kr.sources import krx_ohlcv

    monkeypatch.setattr(lp, "build_kis_sector_taxonomy", lambda *_a, **_kw: None)
    krx_ohlcv.configure_daily_source(krx_ohlcv.DailySourceConfig())
    assert krx_ohlcv.daily_source_config().openapi_key is None   # 설치 전 = 키 없음

    _write_value_master(tmp_path, "20260903")
    lp.build_live_provider(
        Settings({"DATA_STATE_DIR": str(tmp_path), "KRX_OPENAPI_KEY": "SECRET"}, "test"),
        "KR", client=_MasterStubClient(), today_yyyymmdd="20260903",
    )

    installed = krx_ohlcv.daily_source_config()
    assert installed.openapi_key == "SECRET"                     # 1차 = Open API 키
    assert callable(installed.kis_history_fetch)                 # 2차 seam = KIS 일봉 history


def test_live_assembly_warns_when_the_openapi_key_is_absent(tmp_path, monkeypatch, caplog):
    """키 부재는 조용히 넘기지 않는다 — 1차가 통째로 빠지는 사실이 사유로 남아야 한다."""
    import logging

    from stockbot.markets.kr.sources import krx_ohlcv

    monkeypatch.setattr(lp, "build_kis_sector_taxonomy", lambda *_a, **_kw: None)
    _write_value_master(tmp_path, "20260903")
    with caplog.at_level(logging.WARNING):
        lp.build_live_provider(
            Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"),
            "KR", client=_MasterStubClient(), today_yyyymmdd="20260903",
        )

    assert krx_ohlcv.daily_source_config().openapi_key is None
    assert any("KRX_OPENAPI_KEY" in r.getMessage() for r in caplog.records)


def test_live_provider_marks_stale_membership_instead_of_pretending_fresh(tmp_path, monkeypatch):
    """멤버십이 오늘자가 아니면 STALE + 사유 — 신규상장 누락이 OK 로 위장되던 사고의 회귀 락."""
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth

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
    from stockbot.shared.kis.config import KisConfigError

    monkeypatch.setattr(lp, "_shared_quote_client_or_none", lambda _s: None)
    with pytest.raises(KisConfigError):
        lp.build_live_provider(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"), "KR")


# ---------------------------------------------------------------------------
# S12-e 거버넌스 스캔 태그 레인 — disclosure provider 와 **한 벌**을 쓴다는 배선 락
# ---------------------------------------------------------------------------

_GOV_SCAN_DATE = "20260904"
_GOV_CORP = "00126380"
_INSIDER_FILING = "임원\u318d주요주주특정증권등소유상황보고서"


def _corp_code_zip() -> bytes:
    import io
    import zipfile

    xml = (
        "<result>"
        f"<list><corp_code>{_GOV_CORP}</corp_code>"
        "<corp_name>삼성전자</corp_name><stock_code>005930</stock_code></list>"
        "</result>"
    ).encode()
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("CORPCODE.xml", xml)
    return buf.getvalue()


class _FakeResponse:
    def __init__(self, content: bytes = b"", payload: dict | None = None) -> None:
        self.content = content
        self._payload = payload if payload is not None else {}

    def json(self) -> dict:
        return self._payload


class _FakeHttpx:
    """DART 전송을 대신한다 — 이 테스트가 세는 것은 **엔드포인트별 실호출 수**다."""

    def __init__(self) -> None:
        self.calls: list[str] = []

    def get(self, url: str, params=None, timeout=None) -> _FakeResponse:
        name = url.rsplit("/", 1)[-1]
        self.calls.append(name)
        if name == "corpCode.xml":
            return _FakeResponse(content=_corp_code_zip())
        if name == "list.json":
            return _FakeResponse(payload={"status": "000", "list": [{
                "report_nm": _INSIDER_FILING,
                "rcept_dt": _GOV_SCAN_DATE,
                "rcept_no": f"{_GOV_SCAN_DATE}000101",
            }]})
        if name == "elestock.json":
            return _FakeResponse(payload={"status": "000", "list": [{
                "rcept_no": f"{_GOV_SCAN_DATE}000101",
                "rcept_dt": "2026-09-04", "repror": "노태문",
                "isu_exctv_rgist_at": "등기임원", "isu_exctv_ofcps": "대표사장",
                "isu_main_shrholdr": "-", "sp_stock_lmp_cnt": "124,280",
                "sp_stock_lmp_irds_cnt": "3,045", "sp_stock_lmp_rate": "0.00",
                "sp_stock_lmp_irds_rate": "0.00",
            }]})
        return _FakeResponse(payload={"status": "013", "message": "조회된 데이타가 없습니다."})


def _gov_settings(tmp_path, **extra):
    return Settings(
        {"DATA_OBSERVE_DIR": str(tmp_path), "DART_API_KEY": "K", **extra}, "test"
    )


def _gov_provider(monkeypatch, tmp_path, **extra):
    http = _FakeHttpx()
    monkeypatch.setattr(lp, "httpx", http)
    provider = lp.build_disclosure_provider(
        _gov_settings(tmp_path, **extra),
        as_of_yyyymmdd=_GOV_SCAN_DATE,
        scan_yyyymmdd=_GOV_SCAN_DATE,
    )
    return provider, http


def test_governance_lane_shares_one_list_json_fetch_with_the_disclosure_lane(
    monkeypatch, tmp_path
):
    """두 축이 같은 캐시 파일을 봐야 한다 — 조회창 산식이 어긋나면 list.json 이 두 번 불린다."""
    provider, http = _gov_provider(monkeypatch, tmp_path)

    assert provider.get_disclosure_risk("005930") is not None
    kinds = provider.get_governance_tags("005930")

    assert kinds == ("INSIDER_TRADE",)
    assert http.calls.count("list.json") == 1        # 재조회 0(캐시 공유)
    assert http.calls.count("corpCode.xml") == 1     # corp 맵도 한 벌
    assert http.calls.count("elestock.json") == 1
    # 표제가 가리키지 않은 6개 endpoint 는 아예 부르지 않는다(콜 예산의 근거).
    assert not {"majorstock.json", "tsstkDpDecsn.json", "piicDecsn.json"} & set(http.calls)
    # 구조화 캐시는 분석 producer 와 같은 요청키로 분석 lake provider_cache 에 남는다.
    assert list((tmp_path / "lake/analysis/provider_cache/source=dart/kind=governance").glob("bucket=*/CURRENT"))


def test_governance_lane_reuses_the_disclosure_corp_map(monkeypatch, tmp_path):
    """corp_code 를 별도로 받지 않는다 — 맵이 두 벌이면 캐시가 통째로 빗나간다."""
    provider, http = _gov_provider(monkeypatch, tmp_path)

    assert provider.get_governance_tags("005930") == ("INSIDER_TRADE",)
    assert http.calls.count("corpCode.xml") == 1
    assert provider.get_governance_tags("000660") is None   # 맵에 없음 -> 미평가
    assert http.calls.count("corpCode.xml") == 1


def test_governance_lane_can_be_switched_off_without_touching_the_disclosure_axis(
    monkeypatch, tmp_path
):
    provider, http = _gov_provider(
        monkeypatch, tmp_path, DART_GOVERNANCE_SCAN_TAGS="false"
    )

    assert provider.governance is None
    assert provider.get_governance_tags("005930") is None
    assert provider.get_disclosure_risk("005930") is not None   # 공시 축은 그대로
    assert "elestock.json" not in http.calls


def test_governance_event_window_is_env_tunable_and_fails_closed_on_nonsense(
    monkeypatch, tmp_path
):
    provider, _http = _gov_provider(
        monkeypatch, tmp_path, DART_GOVERNANCE_EVENT_WINDOW_TRADING_DAYS="5"
    )
    begin, end = provider.governance.query_window
    assert end == _GOV_SCAN_DATE and begin < end

    broken, _http2 = _gov_provider(
        monkeypatch, tmp_path, DART_GOVERNANCE_EVENT_WINDOW_TRADING_DAYS="0"
    )
    assert broken.governance is None      # 창 0 = 태그 상시 부재 -> 축을 끄고 사유를 남긴다


def test_governance_lane_is_absent_without_a_dart_key(monkeypatch, tmp_path):
    monkeypatch.setattr(lp, "httpx", _FakeHttpx())
    assert lp.build_disclosure_provider(
        Settings({"DATA_OBSERVE_DIR": str(tmp_path)}, "test"),
        as_of_yyyymmdd=_GOV_SCAN_DATE, scan_yyyymmdd=_GOV_SCAN_DATE,
    ) is None


# ── 프로덕션 조립이 KIS TR 을 실제로 호출하는가(구 scan_runner 테스트에서 이관) ──


class _StubQuoteClient:
    """KisReadOnlyClient.query 만 흉내내는 stub(네트워크 0). tr_id 별 payload 를 돌려준다."""

    def __init__(self, payloads: dict[str, object] | None = None) -> None:
        self._payloads = payloads or {}
        self.calls: list[tuple[str, dict]] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> object:
        del path
        self.calls.append((tr_id, dict(params)))
        return self._payloads.get(tr_id, {})


def test_build_supply_flow_provider_is_kis_only(tmp_path):
    """프로덕션 빌더가 KIS 단일 provider 를 조립하고, 그 provider 가 KIS TR 을 실제로 호출한다.

    RD-8.9: KRX MDC 폴백을 제거했으므로 조립 결과에 KRX 경로가 남아 있으면 안 된다.
    """
    from stockbot.markets.kr.sources.kis_supply_short_providers import (
        INVESTOR_TR_ID,
        KisSupplyFlowProvider,
    )

    client = _StubQuoteClient({
        INVESTOR_TR_ID: {"output": [
            {"stck_bsop_date": "20260601", "frgn_ntby_tr_pbmn": "1000",
             "orgn_ntby_tr_pbmn": "-500"},
        ]},
    })
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    provider = lp.build_supply_flow_provider(settings, client=client)

    assert isinstance(provider, KisSupplyFlowProvider)
    rows = provider.get_investor_flows("005930", "2026-06-01")
    assert [tr for tr, _ in client.calls] == [INVESTOR_TR_ID]   # 유일 소스 = KIS
    assert [r.foreign_net for r in rows] == [1000.0]
    peeked = provider.peek_investor_flows("005930", "2026-06-01")
    assert peeked is not None and peeked[1] == "kis"            # 계보가 KIS 로 남는다
