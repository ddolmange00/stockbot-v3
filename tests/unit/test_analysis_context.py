"""SC-4 종목분석 횡단면 맥락 — 세 축 조립·정직 규약·표면 배선 잠금(순수·무네트워크).

잠그는 계약:
  · 맥락은 **분석 revision 이 아니라 오늘의 파일들**에서 온다 — 구 durable 분석을 다시 만들지
    않아도 표면 항목에 ``context`` 가 붙는다(§3-O 소비자까지 배선).
  · 한 축의 소스가 없어도 **나머지 축은 살아남고** 그 축만 사유를 남긴다(카드 소멸 0).
  · 2층(SC-3)은 1층을 덮어쓰지 않고 병기하되, 동료 표 지표만 정본으로 바뀌고 basis 가 바뀐다.
  · 테마 동료는 **이 종목이 테마로 태깅됐을 때만** 나온다(없는 관계를 화면이 주장하지 않는다).
  · 2층 등재일이 1층과 다르면 병합하지 않는다(어제 재무로 오늘 순위를 바꾸지 않는다).
"""
from __future__ import annotations

from pathlib import Path

from stockbot.analysis.analysis_context import (
    ANALYSIS_CONTEXT_SCHEMA,
    AnalysisContextSources,
    build_analysis_context,
    build_us_peer_context,
    load_analysis_context_sources,
)
from stockbot.markets.kr.sources.dart_deep_financials import DeepFinancials
from stockbot.markets.kr.sources.kis_sector_master import (
    KisSectorRow,
    KisSectorTaxonomy,
    KisValueRow,
    KisValueSnapshot,
    ValueMetrics,
    save_master_cache,
    save_sector_names_cache,
    save_value_master_cache,
)
from stockbot.markets.kr.sources.kis_sector_master import MasterRow as _MasterRow
from stockbot.shared.contracts.core_screen import (
    CoreScreenSnapshot,
    save_core_screen_snapshot,
)
from stockbot.shared.contracts.core_screen_deep import save_core_screen_deep_snapshot
from stockbot.shared.paths import (
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
)
from stockbot.strategies.ranking.core_screen import (
    CoreScreenParams,
    ScreenInput,
    build_core_screen,
    build_deep_screen,
)

_SYMBOLS = [f"{i:06d}" for i in range(1, 41)]


def _taxonomy() -> KisSectorTaxonomy:
    return KisSectorTaxonomy(
        rows={
            code: KisSectorRow(
                code=code, name=f"종목{code}", sector="유통", sector_code="1011",
                market="KOSPI",
            )
            for code in _SYMBOLS
        },
        fetched_at_utc="2026-08-04T00:00:00+00:00",
        asof="20260804",
        sector_names_fetched_at_utc="2026-08-04T00:00:00+00:00",
    )


def _value_snapshot() -> KisValueSnapshot:
    return KisValueSnapshot(
        rows={
            code: KisValueRow(
                code=code, name=f"종목{code}", market="KOSPI",
                market_cap_100m=1_000 * (41 - index),
                fiscal_period_end="20260331",
                metrics=ValueMetrics(earnings_yield=0.05, roe_pct=10.0, sales_yield=0.5),
            )
            for index, code in enumerate(_SYMBOLS, start=1)
        },
        fetched_at_utc="2026-08-04T00:00:00+00:00",
        asof="20260804",
    )


def _layer1() -> CoreScreenSnapshot:
    inputs = [
        ScreenInput(
            symbol=code, name=f"종목{code}", board="KOSPI", sector="유통",
            sector_code="1011", market_cap_100m=1_000,
            earnings_yield=0.01 * (41 - index), sales_yield=0.10 * (41 - index),
            book_to_price=0.05 * (41 - index), roe_pct=1.0 * (41 - index),
            operating_yield=0.01 * (41 - index), momentum_12_7=0.01 * (41 - index),
            median_turnover_krw=5e8, close=10_000.0, close_date="20260803",
            fiscal_period_end="20260331", months_accumulated=3,
        )
        for index, code in enumerate(_SYMBOLS, start=1)
    ]
    return build_core_screen(
        inputs, market="KR", trading_date="2026-08-03",
        generated_at_utc="2026-08-04T05:00:00+00:00", price_asof="20260803",
        momentum_window=("20250721", "20251223"),
        value_asof="20260804", sector_asof="20260804",
        params=CoreScreenParams(top_n=10),
    )


def _deep_facts(symbol: str, index: int) -> DeepFinancials:
    return DeepFinancials(
        symbol=symbol, corp_code="00000001",
        ttm_revenue=5e11, ttm_gross_profit=1e11 * (1 + index / 10),
        ttm_net_income=2e10, ttm_net_income_controlling=2e10,
        ttm_operating_cash_flow=3e10 * (1 + index / 20),
        total_assets=4e11, annual_total_assets=4e11 * (1 + index / 50),
        prior_total_assets=3.8e11, controlling_equity=2e11, total_equity=2e11,
        statement_scope="CFS", currency="KRW",
        latest_receipt_no="20260515000001", latest_report_code="11013",
        latest_period_label="제 1 기 1분기말", latest_months_accumulated=3,
        annual_receipt_no="20260320000001", annual_fiscal_year=2025,
        ttm_method="YTD + FY - prior YTD",
        account_ids={"ttm_revenue": "ifrs-full_Revenue"},
    )


def _sources(tmp_path: Path, **overrides) -> AnalysisContextSources:
    layer1 = _layer1()
    top = [row.symbol for row in layer1.rows[:12]]
    deep = build_deep_screen(
        layer1,
        [_deep_facts(symbol, index) for index, symbol in enumerate(top)],
        trading_date=layer1.trading_date,
        generated_at_utc="2026-08-04T06:00:00+00:00",
        requested_symbols=top,
    )
    base = {
        "value_snapshot": _value_snapshot(),
        "taxonomy": _taxonomy(),
        "screen": layer1,
        "screen_status": "PRESENT",
        "deep": deep,
        "deep_status": "PRESENT",
        "sector_rs": {
            "sectors": [
                {"sector": "유통", "rank": 3, "rs_pct": 2.5, "member_count": 40,
                 "is_leading": True, "is_lagging": False,
                 "cap_weighted_return_pct": 12.0, "market_return_pct": 9.5},
            ],
            "ref_date": "20260731",
            "asof": "2026-08-02T21:30:00+00:00",
            "freshness": "recent",
        },
        "candidate_rows": (
            {"symbol": "000002", "scan_strategies": ["SCREENER_THEME_LEADER"],
             "scan_strategy": "SCREENER_THEME_LEADER", "context_score": 80.0},
            {"symbol": "000003", "scan_strategies": ["SWING_BREAKOUT"],
             "scan_strategy": "SWING_BREAKOUT", "context_score": 70.0},
        ),
        "news_digest": ({"symbol": "000003", "tags": ["THEME_CLUSTER_MEMBER"]},),
        "candidate_trading_date": "2026-08-03",
    }
    base.update(overrides)
    return AnalysisContextSources(**base)


# ══════════════════════════════════════════════════════════════════════════════════════
# 세 축 조립
# ══════════════════════════════════════════════════════════════════════════════════════


def test_context_carries_peer_rank_screen_position_and_sector_flow(tmp_path) -> None:
    context = build_analysis_context("000005", sources=_sources(tmp_path))

    assert context["schema_version"] == ANALYSIS_CONTEXT_SCHEMA
    peers = context["peers"]
    assert peers["available"] and (peers["rank"], peers["peer_count"]) == (5, 40)
    assert peers["asof"] == "20260804"
    screen = context["screen"]
    assert screen["available"] and screen["rank"] == 5
    assert screen["ranked_count"] == 40 and screen["trading_date"] == "2026-08-03"
    assert set(screen["family_scores"]) == {"value", "quality_proxy", "momentum"}
    flow = context["flow"]
    assert flow["rs"]["rank"] == 3 and flow["sector"] == "유통"
    assert flow["candidate_trading_date"] == "2026-08-03"


def test_deep_layer_is_shown_beside_layer_one_not_instead_of_it(tmp_path) -> None:
    context = build_analysis_context("000001", sources=_sources(tmp_path))
    screen = context["screen"]

    assert screen["composite_score"] is not None      # 1층 값이 남아 있다
    deep = screen["deep"]
    assert deep is not None
    assert deep["layer1_rank"] == 1 and deep["rank"] >= 1
    assert deep["ranked_count"] == 12                 # 2층 모집단은 상위 N 뿐
    # 동료 표는 2층이 다시 잰 행만 정본 basis 로 바뀌고, 안 잰 행은 마스터 연환산 그대로다.
    lower = build_analysis_context("000030", sources=_sources(tmp_path))
    rows = {row["symbol"]: row for row in lower["peers"]["rows"]}
    assert rows["000001"]["metric_basis"] == "DEEP_TTM"        # 2층 대상(상위 12)
    assert rows["000030"]["metric_basis"] == "VALUE_MASTER_ANNUALIZED"  # 비대상 = 자기 행
    assert lower["screen"]["deep"] is None


def test_symbol_outside_the_screen_says_so_without_killing_the_other_axes(tmp_path) -> None:
    context = build_analysis_context("999999", sources=_sources(tmp_path))

    assert context["screen"]["available"] is False
    assert "스크린 유니버스에 이 종목이 없습니다" in context["screen"]["blank_reason"]
    # 업종 마스터에도 없는 종목이므로 동료 축도 사유를 남긴다 — 하지만 축이 사라지지는 않는다.
    assert context["peers"]["available"] is False
    assert context["peers"]["blank_reason"]
    assert "flow" in context


def test_missing_value_master_blanks_only_the_peer_axis(tmp_path) -> None:
    context = build_analysis_context(
        "000005", sources=_sources(tmp_path, value_snapshot=None)
    )

    assert context["peers"]["available"] is False
    assert "밸류 마스터" in context["peers"]["blank_reason"]
    assert context["screen"]["available"] is True       # 다른 축은 살아 있다
    assert context["flow"]["rs"]["rank"] == 3


def test_missing_screen_blanks_only_the_screen_axis(tmp_path) -> None:
    context = build_analysis_context(
        "000005", sources=_sources(tmp_path, screen=None, deep=None, screen_status="MISSING")
    )

    assert context["screen"]["available"] is False
    assert "run_core_screen.py" in context["screen"]["blank_reason"]
    assert context["peers"]["available"] is True
    assert context["peers"]["rank"] == 5


# ══════════════════════════════════════════════════════════════════════════════════════
# 테마 — 없는 관계를 주장하지 않는다
# ══════════════════════════════════════════════════════════════════════════════════════


def test_theme_peers_appear_only_for_a_tagged_symbol(tmp_path) -> None:
    sources = _sources(tmp_path)

    tagged = build_analysis_context("000002", sources=sources)["flow"]
    untagged = build_analysis_context("000005", sources=sources)["flow"]

    assert tagged["theme_tagged"] is True
    assert [row["symbol"] for row in tagged["theme_peers"]] == ["000003"]
    assert untagged["theme_tagged"] is False
    assert untagged["theme_peers"] == []
    assert "테마" in untagged["blank_reason"]


def test_sector_candidates_exclude_the_symbol_itself(tmp_path) -> None:
    flow = build_analysis_context("000002", sources=_sources(tmp_path))["flow"]

    assert [row["symbol"] for row in flow["sector_candidates"]] == ["000003"]
    assert flow["sector_candidate_total"] == 1


def test_absent_candidate_file_is_a_reason_not_an_empty_theme(tmp_path) -> None:
    flow = build_analysis_context(
        "000005",
        sources=_sources(tmp_path, candidate_rows=(), news_digest=(), candidate_trading_date=""),
    )["flow"]

    assert "당일 후보 파일이 없어" in flow["blank_reason"]
    assert flow["theme_peers"] == [] and flow["sector_candidates"] == []


# ══════════════════════════════════════════════════════════════════════════════════════
# 디스크 판독 — 등재일 불일치는 병합하지 않는다
# ══════════════════════════════════════════════════════════════════════════════════════


def _write_masters(tmp_path: Path) -> None:
    state = tmp_path / "state"
    save_master_cache(
        kis_sector_master_cache_path(state),
        {"KOSPI": {
            code: _MasterRow(
                code=code, name=f"종목{code}", group_code="ST",
                sector_large="10", sector_mid="1011", sector_small="",
            )
            for code in _SYMBOLS
        }},
        fetched_at_utc="2026-08-04T00:00:00+00:00", asof="20260804",
    )
    save_sector_names_cache(
        kis_sector_names_cache_path(state), {"1011": "유통"},
        fetched_at_utc="2026-08-04T00:00:00+00:00", asof="20260804",
    )
    save_value_master_cache(kis_value_master_cache_path(state), _value_snapshot())


def test_loader_reads_masters_and_screens_from_disk_without_network(tmp_path) -> None:
    _write_masters(tmp_path)
    save_core_screen_snapshot(_layer1(), observe_dir=tmp_path / "observe")

    sources = load_analysis_context_sources(tmp_path / "observe", tmp_path / "state")

    assert sources.value_snapshot is not None and len(sources.value_snapshot.rows) == 40
    assert sources.taxonomy is not None
    assert sources.taxonomy.rows["000001"].sector == "유통"
    assert sources.screen is not None and sources.screen.trading_date == "2026-08-03"
    context = build_analysis_context("000005", sources=sources)
    assert context["peers"]["rank"] == 5 and context["screen"]["rank"] == 5


def test_disk_memo_reloads_when_the_snapshot_changes_and_never_crosses_roots(tmp_path) -> None:
    """mtime 메모가 낡은 파싱을 붙들지 않는다 — 파일이 바뀌면 다시 읽고, 루트가 다르면 안 섞인다."""
    _write_masters(tmp_path)
    save_core_screen_snapshot(_layer1(), observe_dir=tmp_path / "observe")
    first = load_analysis_context_sources(tmp_path / "observe", tmp_path / "state")
    assert first.screen.trading_date == "2026-08-03"

    # 같은 경로에 다른 등재일 스냅샷을 쓰면(=파일 지문 변경) 새로 읽어야 한다.
    changed = _layer1()
    save_core_screen_snapshot(
        CoreScreenSnapshot(
            market=changed.market, trading_date="2026-08-04",
            generated_at_utc="2026-08-05T05:00:00+00:00", price_asof="20260804",
            value_asof="20260804", sector_asof="20260804",
            momentum_window=changed.momentum_window, weights=changed.weights,
            missing_design_axes=changed.missing_design_axes,
            universe_count=changed.universe_count, top_n=changed.top_n,
            rows=changed.rows, exclusions=changed.exclusions, notes=changed.notes,
        ),
        observe_dir=tmp_path / "observe",
    )
    second = load_analysis_context_sources(tmp_path / "observe", tmp_path / "state")
    assert second.screen.trading_date == "2026-08-04"

    # 다른 루트는 그 루트의 사실만 본다(전역 메모가 남의 파싱을 넘겨주지 않는다).
    other = tmp_path / "other"
    (other / "observe").mkdir(parents=True)
    third = load_analysis_context_sources(other / "observe", other / "state")
    assert third.screen is None and third.value_snapshot is None


def test_deep_snapshot_of_another_trading_date_is_not_merged(tmp_path) -> None:
    _write_masters(tmp_path)
    layer1 = _layer1()
    save_core_screen_snapshot(layer1, observe_dir=tmp_path / "observe")
    top = [row.symbol for row in layer1.rows[:12]]
    stale_deep = build_deep_screen(
        layer1,
        [_deep_facts(symbol, index) for index, symbol in enumerate(top)],
        trading_date="2026-07-31",                     # 1층(08-03)과 다른 등재일
        generated_at_utc="2026-08-01T06:00:00+00:00",
        requested_symbols=top,
    )
    save_core_screen_deep_snapshot(stale_deep, observe_dir=tmp_path / "observe")

    sources = load_analysis_context_sources(tmp_path / "observe", tmp_path / "state")

    assert sources.deep is None
    assert "달라 병합하지 않았습니다" in sources.deep_error
    screen = build_analysis_context("000001", sources=sources)["screen"]
    assert screen["deep"] is None
    assert "달라 병합하지 않았습니다" in screen["deep_blank_reason"]


def test_us_peer_context_ranks_same_industry_by_usd_market_cap(tmp_path) -> None:
    cache = tmp_path / "nasdaq_screener.json"
    cache.write_text(
        '{"fetched_date":"20260805","rows":['
        '{"symbol":"AAPL","name":"Apple Inc.","sector":"Technology",'
        '"industry":"Computer Manufacturing","marketCap":"3400000000000"},'
        '{"symbol":"DELL","name":"Dell Technologies","sector":"Technology",'
        '"industry":"Computer Manufacturing","marketCap":"90000000000"},'
        '{"symbol":"MSFT","name":"Microsoft","sector":"Technology",'
        '"industry":"Computer Software","marketCap":"3500000000000"}]}'
    )

    context = build_us_peer_context("AAPL", cache)

    assert context["available"] is True
    assert context["rank"] == 1 and context["peer_count"] == 2
    assert context["currency"] == "USD" and context["asof"] == "20260805"
    assert context["rows"][0]["symbol"] == "AAPL"
    assert context["rows"][0]["market_cap_usd"] == 3.4e12


# ── DK-8: durable 외부 컨텍스트 번들 배선(죽은 키 소생) ────────────────────────────────
def test_external_context_is_filled_from_the_durable_bundle_document(tmp_path) -> None:
    """생산자 0 이던 ``external_context_by_symbol`` 이 durable 번들에서 채워진다."""
    from stockbot.shared.paths import external_context_bundles_path
    from stockbot.shared.utils.atomic_json import write_json

    state = tmp_path / "state"
    write_json(external_context_bundles_path(state), {
        "schema": "external_context_bundles.v1",
        "generated_at_utc": "2026-06-15T05:00:00+00:00",
        "policy_version": "external-context-policy.v1",
        "authority": "SHADOW_DECISION",
        "symbols": {
            "005930": {
                "market": "KR",
                "evidence_ids": ["flow:005930:2026-06-14:value"],
                "bundle": {
                    "bundle_id": "dfb_test",
                    "pit_cutoff_utc": "2026-06-15T05:00:00+00:00",
                    "aggregate_score": 62.5,
                    "coverage": 0.5,
                    "quality_status": "INSUFFICIENT_COVERAGE",
                    "features": {
                        "flow": {
                            "score": 0.6, "confidence": 0.6, "status": "OBSERVED",
                        },
                        "macro": {"score": None, "confidence": 0.0, "status": "UNAVAILABLE"},
                    },
                },
            },
        },
    })

    sources = load_analysis_context_sources(tmp_path / "observe", state)
    context = build_analysis_context("005930", sources=sources)

    external = context["external_context"]
    assert external["aggregate_score"] == 62.5
    assert external["authority"] == "SHADOW_DECISION"
    assert external["groups"]["macro"]["status"] == "UNAVAILABLE"
    assert external["evidence_count"] == 1
    # 다른 종목은 번들이 없으므로 그대로 None(없는 맥락을 만들지 않는다).
    assert build_analysis_context("000660", sources=sources)["external_context"] is None


def test_external_context_stays_none_without_the_bundle_document(tmp_path) -> None:
    sources = load_analysis_context_sources(tmp_path / "observe", tmp_path / "state")

    assert build_analysis_context("005930", sources=sources)["external_context"] is None
