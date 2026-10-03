from __future__ import annotations

import io
import json
import zipfile
from dataclasses import replace
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace

import pytest
import scripts.analyze_stock as analyze_stock
from scripts.analyze_stock import (
    _isolated_settings,
    analyze_once,
    analyze_us_once,
    main,
    run_job_once,
)

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    CandidateAnalysisPin,
    submit_analyze_symbol,
)
from stockbot.analysis.build_chart_series import build_chart_series
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.analysis.prepare_shadow_evaluations import SHADOW_PREMARKET_ACTOR
from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    SectionUnavailable,
    produce_company_analysis,
)
from stockbot.markets.kr.sources.kis_sector_master import (
    MasterRow,
    save_master_cache,
    save_sector_names_cache,
)
from stockbot.shared.contracts.company_analysis import SupplySnapshot, compute_technicals
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth
from stockbot.shared.paths import kis_sector_master_cache_path, kis_sector_names_cache_path
from stockbot.shared.utils.env_loader import Settings
from tests.unit.test_produce_company_analysis import _IdentityLoader
from tests.unit.test_produce_kr_company_analysis import (
    _business_document_zip,
    _dart_get_json,
    _FakeQuoteClient,
)


@pytest.fixture(autouse=True)
def _isolate_unconfigured_analysis_paths(tmp_path, monkeypatch):
    # Surface export owns additional learning/knowledge roots beyond each provider fixture.
    # Relative defaults belong to this test, never the shared repository's data tree.
    monkeypatch.chdir(tmp_path)
    yield
    from stockbot.markets.us.sources.sec_edgar_client import (
        configure_document_cache,
        document_cache,
    )
    cache = document_cache()
    if cache is not None and cache.path.resolve().is_relative_to(tmp_path.resolve()):
        configure_document_cache(None)  # release only this test's SQLite handle before temp cleanup


def _long_series(*, symbol: str = "005930", sessions: int = 40, as_of: str = "2026-07-29T06:30:00+00:00"):
    """Weekday daily bars ending 2026-07-29 — long enough for RSI14 and the 20-day Bollinger band."""
    days: list[date] = []
    day = date(2026, 7, 29)
    while len(days) < sessions:
        if day.weekday() < 5:
            days.append(day)
        day -= timedelta(days=1)
    bars = []
    for index, session in enumerate(reversed(days)):
        close = 70000 + (index % 7) * 300 - (index % 3) * 200 + index * 20
        bars.append(DailyBar(
            session.strftime("%Y%m%d"), close - 100, close + 400, close - 500, close,
            1_000_000 + index * 1000,
        ))
    return build_chart_series(
        symbol=symbol, market="KR", interval="1d", adjusted=False, timezone="Asia/Seoul",
        session="KRX_REGULAR", source="kis_daily_history", as_of=as_of, gap_count=0,
        bars=tuple(bars),
    )


def _corp_zip(*, stock_code: str = "005930", corp_code: str = "00126380") -> bytes:
    payload = (
        f"<result><list><corp_code>{corp_code}</corp_code><corp_name>삼성전자</corp_name>"
        f"<stock_code>{stock_code}</stock_code></list></result>"
    )
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr("CORPCODE.xml", payload)
    return buffer.getvalue()


def test_analyze_us_once_constructs_read_only_finra_and_form4_clients(
    tmp_path, monkeypatch
) -> None:
    from types import SimpleNamespace

    settings = Settings({
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "DATA_STATE_DIR": str(tmp_path / "state"),
    }, "test")
    captured: dict[str, object] = {}

    def fake_produce(_request, **kwargs):
        captured.update(kwargs)
        return SimpleNamespace(
            analysis_id="a", revision="r",
            evidence=SimpleNamespace(evidence_set_id="e", sections=()),
            pit_cutoff="2026-07-30T20:30:00+00:00", missing_capabilities=(),
        )

    monkeypatch.setattr("scripts.analyze_stock._us_profile", lambda *_a, **_k: {})
    monkeypatch.setattr("scripts.analyze_stock.produce_us_company_analysis", fake_produce)
    monkeypatch.setattr(
        "scripts.analyze_stock.export_surface_snapshot", lambda *_a, **_k: tmp_path / "surface.json"
    )

    analyze_us_once(
        settings, symbol="AAPL", fallback_name="Apple",
        quote_client=SimpleNamespace(config=SimpleNamespace()),
        now=datetime(2026, 7, 30, 20, 30, tzinfo=UTC),
    )

    assert type(captured["finra_client"]).__name__ == "FinraShortClient"
    assert type(captured["form4_client"]).__name__ == "SecForm4Client"
    assert type(captured["schedule13_client"]).__name__ == "SecSchedule13Client"
    assert type(captured["sec13f_client"]).__name__ == "Sec13FCacheClient"
    assert type(captured["sec_filing_client"]).__name__ == "SecCompanyFilingClient"
    assert captured["form4_client"]._submissions is captured["schedule13_client"]._submissions


def _capture_us_produce(monkeypatch, tmp_path, captured: dict[str, object]):
    """US producer/표면을 stub 으로 갈아끼우고 kwargs 만 포착한다(네트워크 0)."""
    def fake_produce(_request, **kwargs):
        captured.update(kwargs)
        return SimpleNamespace(
            analysis_id="a", revision="r",
            evidence=SimpleNamespace(evidence_set_id="e", sections=()),
            pit_cutoff="2026-07-30T20:30:00+00:00", missing_capabilities=(),
        )

    monkeypatch.setattr("scripts.analyze_stock._us_profile", lambda *_a, **_k: {})
    monkeypatch.setattr("scripts.analyze_stock.produce_us_company_analysis", fake_produce)
    monkeypatch.setattr(
        "scripts.analyze_stock.export_surface_snapshot", lambda *_a, **_k: tmp_path / "surface.json"
    )


def test_analyze_us_once_feeds_us_benchmark_history_into_producer(tmp_path, monkeypatch) -> None:
    """US 분석은 국장 지수가 아니라 **미장 벤치마크 캐시**를 베타 입력으로 넘긴다."""
    from stockbot.markets.kr.market_context.krx_index_history import save_cache
    from stockbot.markets.us.us_index_history import US_BENCHMARK_LABEL, US_BENCHMARK_SYMBOL
    from stockbot.shared.paths import us_index_history_cache_path

    state = tmp_path / "state"
    state.mkdir()
    save_cache(
        us_index_history_cache_path(US_BENCHMARK_SYMBOL, state),
        {"20260729": [598.0, 601.0, 597.0, 600.0], "20260730": [600.0, 604.0, 599.5, 603.0]},
        idx_name=US_BENCHMARK_SYMBOL,
    )
    settings = Settings({
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"), "DATA_STATE_DIR": str(state),
    }, "test")
    captured: dict[str, object] = {}
    _capture_us_produce(monkeypatch, tmp_path, captured)

    analyze_us_once(
        settings, symbol="AAPL", fallback_name="Apple",
        quote_client=SimpleNamespace(config=SimpleNamespace()),
        now=datetime(2026, 7, 30, 20, 30, tzinfo=UTC),
    )

    assert captured["benchmark_label"] == US_BENCHMARK_LABEL
    assert captured["benchmark_closes"]["20260730"] == 603.0


def test_analyze_us_once_keeps_benchmark_none_when_history_unavailable(
    tmp_path, monkeypatch
) -> None:
    """캐시가 없고 갱신도 실패하면 벤치마크는 정직한 None 이고 분석 자체는 계속된다."""
    settings = Settings({
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"), "DATA_STATE_DIR": str(tmp_path / "state"),
    }, "test")
    captured: dict[str, object] = {}
    _capture_us_produce(monkeypatch, tmp_path, captured)

    def _boom(*_a, **_k):
        raise RuntimeError("KIS overseas daily unavailable")

    monkeypatch.setattr("scripts.analyze_stock.refresh_us_index_history", _boom)

    receipt = analyze_us_once(
        settings, symbol="AAPL", fallback_name="Apple",
        quote_client=SimpleNamespace(config=SimpleNamespace()),
        now=datetime(2026, 7, 30, 20, 30, tzinfo=UTC),
    )

    assert receipt["status"] == "SUCCEEDED"
    assert captured["benchmark_label"] is None and captured["benchmark_closes"] is None


def test_analyze_once_persists_analysis_and_refreshes_surface_without_extra_network(tmp_path) -> None:
    observe = tmp_path / "observe"
    settings = Settings(
        {
            "DART_API_KEY": "secret",
            "DATA_OBSERVE_DIR": str(observe),
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
            "TRADE_MODE": "shadow",
            "KIS_ENV": "prod",
            "SCAN_MARKET": "KR",
        },
        "test",
    )
    get_bytes_calls: list[str] = []
    state_dir = tmp_path / "state"
    save_master_cache(
        kis_sector_master_cache_path(state_dir),
        {"KOSPI": {"005930": MasterRow(
            code="005930", name="삼성전자", group_code="ST",
            sector_large="0027", sector_mid="0013", sector_small="0013",
        )}},
        fetched_at_utc="2026-07-30T00:20:00+00:00",
        asof="20260730",
    )
    save_sector_names_cache(
        kis_sector_names_cache_path(state_dir),
        {"0013": "전기·전자"},
        fetched_at_utc="2026-07-30T00:25:00+00:00",
        asof="20260730",
    )

    def get_bytes(url: str, params: dict[str, str]) -> bytes:
        get_bytes_calls.append(url)
        if url.endswith("corpCode.xml"):
            return _corp_zip()
        if url.endswith("document.xml"):
            return _business_document_zip(params["rcept_no"])
        raise AssertionError(url)

    def get_json(url: str, params: dict[str, str]) -> dict:
        if url.endswith("list.json") and params.get("pblntf_detail_ty") == "A001":
            return {
                "status": "000",
                "list": [{
                    "report_nm": "사업보고서 (2025.12)",
                    "rcept_no": "20260331000123",
                    "rcept_dt": "20260331",
                    "pblntf_detail_ty": "A001",
                }],
            }
        return _dart_get_json(url, params)

    receipt = analyze_once(
        settings,
        symbol="005930",
        fallback_name="삼성전자",
        quote_client=_FakeQuoteClient(),
        dart_get_bytes=get_bytes,
        dart_get_json=get_json,
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
    )

    assert receipt["status"] == "SUCCEEDED"
    assert receipt["symbol"] == "005930"
    assert receipt["corp_code"] == "00126380"
    assert receipt["order_calls"] == 0
    # corp-code 1회 + 사업보고서 본문 1회 + 최근 일반공시 본문 1회. 일반공시를 표제만
    # 나열하지 않고 분석하는 현재 계약의 bounded 추가 호출이다.
    assert get_bytes_calls == [
        "https://opendart.fss.or.kr/api/corpCode.xml",
        "https://opendart.fss.or.kr/api/document.xml",
        "https://opendart.fss.or.kr/api/document.xml",
    ]
    surface = json.loads(Path(receipt["surface_snapshot"]).read_text(encoding="utf-8"))
    assert surface["company_analysis"]["items"][0]["symbol"] == "005930"
    assert surface["company_analysis"]["items"][0]["full"]["identity"]["sector"] == "전기·전자"
    # S13-3: 표면 스냅샷 항목은 요약행이고 본문(수급·사업·공시)은 정본 store 소유다
    # (``/api/stock/analysis`` 가 읽는 바로 그 파일). producer 가 실제로 무엇을 영속했는지는
    # 그 정본에서 확인한다 — 스냅샷은 여기서 "요약행이 신원을 맞게 실었나"만 증명한다.
    from stockbot.analysis.analyze_symbol import build_full_analysis_view

    durable = build_full_analysis_view(
        CompanyAnalysisStore(tmp_path / "observe").load("KR", "005930")
    ).to_dict()
    assert surface["company_analysis"]["body_delivery"] == "STOCK_ANALYSIS_API"
    supply = durable["supply_snapshot"]
    assert supply["source_unit"] == "KIS_TR_PBMN"
    assert supply["foreign_net_buy"] == 500751.0
    business_facts = durable["business_facts"]
    assert [item["receipt_no"] for item in business_facts] == [
        "20260331000123", "20260331000123",
    ]
    disclosures = durable["disclosures"]
    assert disclosures[0]["receipt_no"] == "20260729000123"
    assert disclosures[0]["document_status"] == "PARSED"
    (workspace,) = surface["instrument_workspaces"]["items"]
    assert workspace["analysis_ref"]["analysis_id"] == receipt["analysis_id"]
    assert workspace["analysis_ref"]["evidence_set_id"] == receipt["evidence_set_id"]
    assert workspace["chart_ref"]["bar_set_id"] == (
        surface["company_analysis"]["items"][0]["quick"]["market_snapshot"]["bar_revision"]
    )
    assert workspace["candidate_ref"] is None
    assert surface["kr_index_live"]["status"] == "NOT_REQUESTED"
    assert surface["us_market"]["index_live"]["status"] == "NOT_REQUESTED"
    assert "secret" not in json.dumps(receipt).lower()


def test_analyze_once_wires_kr_short_provider_into_company_producer(
    tmp_path, monkeypatch,
) -> None:
    settings = Settings({
        "DART_API_KEY": "secret", "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "DATA_STATE_DIR": str(tmp_path / "state"),
    }, "test")
    short_provider = object()
    captured: dict[str, object] = {}

    monkeypatch.setattr(
        "scripts.analyze_stock.load_dart_corp_code_map",
        lambda *_args, **_kwargs: {"005930": "00126380"},
    )
    monkeypatch.setattr("scripts.analyze_stock._load_cached_sector_taxonomy", lambda _s: None)
    monkeypatch.setattr("scripts.analyze_stock._load_cached_value_snapshot", lambda _s: None)
    monkeypatch.setattr("scripts.analyze_stock._benchmark_for_symbol", lambda *_a: (None, None))

    def _produce(_request, **kwargs):
        captured.update(kwargs)
        return SimpleNamespace(
            analysis_id="a", revision="r", pit_cutoff="2026-08-05T23:00:00+00:00",
            evidence=SimpleNamespace(evidence_set_id="e", sections=()),
            missing_capabilities=(),
        )

    monkeypatch.setattr("scripts.analyze_stock.produce_kr_company_analysis", _produce)
    monkeypatch.setattr(
        "scripts.analyze_stock.export_surface_snapshot", lambda *_a, **_k: tmp_path / "surface.json",
    )

    analyze_once(
        settings, symbol="005930", fallback_name="삼성전자",
        quote_client=_FakeQuoteClient(), dart_get_bytes=lambda *_a: b"",
        dart_get_json=lambda *_a: {}, short_provider=short_provider,
        now=datetime(2026, 8, 5, 23, 0, tzinfo=UTC),
    )

    assert captured["short_provider"] is short_provider


def test_kr_short_axis_defaults_to_unsupported_with_an_honest_reason(tmp_path, monkeypatch) -> None:
    """공매도 **잔고** 축은 수집 원장이 없으면 UNSUPPORTED + 사유로 영속된다.

    KRX 로그인을 시도하지 않고(자격증명 경로 자체가 없다 — MDC 세션 자동화 금지), 축을 조용히
    비우지도 않는다(§D: 결손을 정상으로 강등 금지). W11-C 이후 사유는 "소스가 없다"가 아니라
    "**수집된 원장이 없다**"이며, 인박스에 CSV 를 넣는 것이 해소 경로다.
    """
    settings = Settings({
        "DART_API_KEY": "secret", "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "DATA_STATE_DIR": str(tmp_path / "state"),
    }, "test")
    captured: dict[str, object] = {}

    monkeypatch.setattr(
        "scripts.analyze_stock.load_dart_corp_code_map",
        lambda *_args, **_kwargs: {"005930": "00126380"},
    )
    monkeypatch.setattr("scripts.analyze_stock._load_cached_sector_taxonomy", lambda _s: None)
    monkeypatch.setattr("scripts.analyze_stock._load_cached_value_snapshot", lambda _s: None)
    monkeypatch.setattr("scripts.analyze_stock._benchmark_for_symbol", lambda *_a: (None, None))

    def _produce(_request, **kwargs):
        captured.update(kwargs)
        return SimpleNamespace(
            analysis_id="a", revision="r", pit_cutoff="2026-09-03T23:00:00+00:00",
            evidence=SimpleNamespace(evidence_set_id="e", sections=()),
            missing_capabilities=(),
        )

    monkeypatch.setattr("scripts.analyze_stock.produce_kr_company_analysis", _produce)
    monkeypatch.setattr(
        "scripts.analyze_stock.export_surface_snapshot", lambda *_a, **_k: tmp_path / "surface.json",
    )

    analyze_once(
        settings, symbol="005930", fallback_name="삼성전자",
        quote_client=_FakeQuoteClient(), dart_get_bytes=lambda *_a: b"",
        dart_get_json=lambda *_a: {},
        now=datetime(2026, 9, 3, 23, 0, tzinfo=UTC),
    )

    provider = captured["short_provider"]
    assert provider is not None  # None 이면 계약이 "설정 누락"으로 기록돼 사실과 다르다
    with pytest.raises(SectionUnavailable) as exc:
        provider.get_short_balances("005930", "20260903")
    assert "원장 없음" in str(exc.value)
    assert "data/inbox/krx_mdc/short_balance/" in str(exc.value)  # 해소 경로를 사유가 직접 말한다

    # 계약 대조: 이 예외가 실제로 UNSUPPORTED + blank_reason 으로 영속되는가(생산자 경로 실행).
    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-09-03T23:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path / "contract"),
        identity_loader=_IdentityLoader(),
        short_loader=lambda req: provider.get_short_balances(req.symbol, "20260903"),
    )
    section = analysis.evidence.section("short")
    assert analysis.short_interest is None
    assert section.health is EvidenceHealth.UNSUPPORTED
    assert "원장 없음" in (section.blank_reason or "")
    assert "short" in analysis.missing_capabilities


def test_kr_short_axis_uses_the_inbox_ledger_when_it_exists(tmp_path) -> None:
    """원장이 있으면 sentinel 이 아니라 실 provider 가 나온다(수집 → 종목분석 폐회로).

    STALE 원장도 표시 경로에는 그대로 넘긴다 — 스캔은 판단 소비를 끊지만(신호 발화 금지) 사람이
    읽는 화면에서는 "마지막 공표일이 언제인 값"을 사유와 함께 보는 편이 비우는 것보다 정직하다.
    """
    from stockbot.markets.kr.sources.krx_short_balance_inbox import (
        KrxShortBalanceProvider,
        import_short_balance_file,
    )

    state = tmp_path / "state"
    settings = Settings({"DATA_STATE_DIR": str(state)}, "test")
    assert type(analyze_stock._kr_short_provider(settings, "20260904")).__name__ == (
        "_KrShortInterestUnavailable"
    )

    csv_path = tmp_path / "KOSPI_20260902.csv"
    csv_path.write_bytes(
        (
            "종목코드,종목명,수량_공매도순보유잔고수량,수량_상장주식수,"
            "금액_공매도순보유잔고금액,금액_시가총액,비중\n"
            '"005930","삼성전자","7521987","5846278608","0","0","0.13"\n'
        ).encode("cp949")
    )
    assert import_short_balance_file(
        csv_path, state_dir=state, inbox_dir=tmp_path / "inbox"
    ).status == "IMPORTED"

    provider = analyze_stock._kr_short_provider(settings, "20260904")
    assert isinstance(provider, KrxShortBalanceProvider)
    assert provider.get_short_balances("005930", "20260904")[0].short_ratio_pct == 0.13


def test_analyze_stock_never_attempts_a_krx_login() -> None:
    """MDC 로그인 호출이 스크립트에서 완전히 사라졌는지(되살아나지 않는지) 기계적으로 잠근다."""
    source = (Path(__file__).resolve().parents[2] / "scripts" / "analyze_stock.py").read_text(
        encoding="utf-8"
    )

    assert "authenticate_krx" not in source
    assert "krx_session" not in source


def test_analyze_once_refuses_account_bearing_client_before_any_network(tmp_path) -> None:
    settings = Settings(
        {"DART_API_KEY": "secret", "DATA_OBSERVE_DIR": str(tmp_path)}, "test"
    )
    quote = _FakeQuoteClient()
    quote.config.account_no = "12345678"
    dart_calls = 0

    def forbidden_dart(_url: str, _params: dict[str, str]) -> bytes:
        nonlocal dart_calls
        dart_calls += 1
        raise AssertionError("DART must not run for an account-bearing client")

    with pytest.raises(RuntimeError, match="account-less"):
        analyze_once(
            settings,
            symbol="005930",
            fallback_name="삼성전자",
            quote_client=quote,
            dart_get_bytes=forbidden_dart,
            dart_get_json=_dart_get_json,
            now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        )

    assert dart_calls == 0
    assert quote.calls == []


def test_analyze_once_missing_dart_mapping_stops_before_kis_query(tmp_path) -> None:
    settings = Settings(
        {"DART_API_KEY": "secret", "DATA_OBSERVE_DIR": str(tmp_path)}, "test"
    )
    quote = _FakeQuoteClient()

    with pytest.raises(LookupError, match="005930"):
        analyze_once(
            settings,
            symbol="005930",
            fallback_name="삼성전자",
            quote_client=quote,
            dart_get_bytes=lambda _url, _params: _corp_zip(
                stock_code="000660", corp_code="00164779"
            ),
            dart_get_json=_dart_get_json,
            now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        )

    assert quote.calls == []


def test_isolated_settings_moves_every_mutable_data_root(tmp_path) -> None:
    base = Settings(
        {
            "DART_API_KEY": "secret",
            "DATA_STATE_DIR": "/prod/state",
            "DATA_LEDGER_DIR": "/prod/ledger",
            "DATA_OBSERVE_DIR": "/prod/observe",
            "DATA_LEARNING_DIR": "/prod/learning",
            "TRADE_MODE": "shadow",
            "KIS_ENV": "prod",
            "SCAN_MARKET": "KR",
        },
        "test",
    )

    isolated = _isolated_settings(base, tmp_path)

    assert isolated.get("DATA_STATE_DIR") == str(tmp_path / "state")
    assert isolated.get("DATA_LEDGER_DIR") == str(tmp_path / "ledger")
    assert isolated.get("DATA_OBSERVE_DIR") == str(tmp_path / "observe")
    assert isolated.get("DATA_LEARNING_DIR") == str(tmp_path / "learning")
    assert isolated.get("DART_API_KEY") == "secret"
    assert isolated.get("KIS_ENV") == "prod"


def test_run_job_once_uses_same_producer_and_closes_receipt(tmp_path) -> None:
    settings = Settings(
        {
            "DART_API_KEY": "secret",
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
            "TRADE_MODE": "shadow",
            "KIS_ENV": "prod",
            "SCAN_MARKET": "KR",
        },
        "test",
    )
    job = submit_analyze_symbol(
        tmp_path / "state",
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-1",
        requested_at="2026-07-30T01:00:00+00:00",
    )

    result = run_job_once(
        settings,
        request_id=job.request_id,
        quote_client=_FakeQuoteClient(),
        dart_get_bytes=lambda _url, _params: _corp_zip(),
        dart_get_json=_dart_get_json,
        now=datetime(2026, 7, 30, 1, 1, tzinfo=UTC),
    )

    assert result.status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert result.analysis_id
    assert result.evidence_set_id
    assert AnalyzeSymbolJobStore(tmp_path / "state").load(job.request_id) == result
    surface = json.loads(Path(result.surface_snapshot or "").read_text(encoding="utf-8"))
    assert surface["analysis_jobs"]["items"][0]["status"] == "SUCCEEDED"


def test_run_job_once_persists_redacted_failure_before_reraising(tmp_path) -> None:
    settings = Settings(
        {
            "DART_API_KEY": "super-secret",
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_STATE_DIR": str(tmp_path / "state"),
        },
        "test",
    )
    job = submit_analyze_symbol(
        tmp_path / "state",
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-fail",
        requested_at="2026-07-30T01:00:00+00:00",
    )

    def broken_dart(_url: str, _params: dict[str, str]) -> bytes:
        raise RuntimeError("super-secret must never enter receipt")

    with pytest.raises(RuntimeError, match="super-secret"):
        run_job_once(
            settings,
            request_id=job.request_id,
            quote_client=_FakeQuoteClient(),
            dart_get_bytes=broken_dart,
            dart_get_json=_dart_get_json,
            now=datetime(2026, 7, 30, 1, 1, tzinfo=UTC),
        )

    failed = AnalyzeSymbolJobStore(tmp_path / "state").load(job.request_id)
    assert failed is not None
    assert failed.status is AnalyzeSymbolJobStatus.FAILED
    assert "super-secret" not in (failed.detail or "")
    assert "analysis provider failed" not in (failed.detail or "")
    assert (failed.detail or "").startswith("ANALYSIS_FAILED: RuntimeError")
    surface = json.loads((tmp_path / "observe" / "surface_snapshot.json").read_text(encoding="utf-8"))
    assert surface["analysis_jobs"]["items"][0]["status"] == "FAILED"


def test_run_job_once_closes_receipt_before_fail_soft_surface_projection(
    tmp_path, monkeypatch, capsys,
) -> None:
    settings = Settings(
        {
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_STATE_DIR": str(tmp_path / "state"),
        },
        "test",
    )
    job = submit_analyze_symbol(
        tmp_path / "state",
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-projection-fail",
        requested_at="2026-07-30T01:00:00+00:00",
    )
    observed: dict[str, object] = {}

    def fake_analyze(_settings, **kwargs):
        observed.update(kwargs)
        return {
            "analysis_id": "analysis-1",
            "analysis_revision": "revision-1",
            "evidence_set_id": "evidence-1",
            "surface_snapshot": str(tmp_path / "observe" / "surface_snapshot.json"),
        }

    monkeypatch.setattr("scripts.analyze_stock.analyze_once", fake_analyze)
    monkeypatch.setattr(
        "scripts.analyze_stock.export_surface_snapshot",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(OSError("projection busy")),
    )

    result = run_job_once(
        settings,
        request_id=job.request_id,
        quote_client=_FakeQuoteClient(),
        dart_get_bytes=lambda *_args: b"",
        dart_get_json=lambda *_args: {},
        now=datetime(2026, 7, 30, 1, 1, tzinfo=UTC),
    )

    assert observed["project_surface"] is False
    assert result.status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert AnalyzeSymbolJobStore(tmp_path / "state").load(job.request_id) == result
    assert "surface projection failed: OSError" in capsys.readouterr().err


def _projection_settings(tmp_path: Path) -> Settings:
    return Settings(
        {
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_STATE_DIR": str(tmp_path / "state"),
        },
        "test",
    )


def _record_projections(monkeypatch, tmp_path: Path) -> list[dict[str, object]]:
    calls: list[dict[str, object]] = []

    def fake_export(_settings, **kwargs):
        calls.append(kwargs)
        return tmp_path / "observe" / "surface_snapshot.json"

    monkeypatch.setattr("scripts.analyze_stock.export_surface_snapshot", fake_export)
    return calls


def _fake_analysis_receipt(tmp_path: Path):
    def fake_analyze(_settings, **_kwargs):
        return {
            "analysis_id": "analysis-1",
            "analysis_revision": "revision-1",
            "evidence_set_id": "evidence-1",
            "surface_snapshot": str(tmp_path / "observe" / "surface_snapshot.json"),
        }

    return fake_analyze


def _broken_analysis(_settings, **_kwargs):
    raise RuntimeError("provider down")


@pytest.mark.parametrize(
    ("actor", "expected_projections"),
    [(SHADOW_PREMARKET_ACTOR, 0), ("stock_desk", 1)],
)
def test_run_job_once_projects_surface_only_for_non_premarket_success(
    tmp_path, monkeypatch, actor, expected_projections,
) -> None:
    # 장전 자동 분석은 대기열이 수백 건이라 건마다 표면 전체를 재생성하면 쓰기 잠금 대기가 처리량을
    # 잡아먹는다. 표면 반영은 워커/러너 주기 export 가 맡고, 데스크 수동 요청만 즉시 투영한다.
    job = submit_analyze_symbol(
        tmp_path / "state",
        symbol="005930",
        fallback_name="삼성전자",
        actor=actor,
        request_id=f"analysis-job-success-{expected_projections}",
        requested_at="2026-07-30T01:00:00+00:00",
    )
    calls = _record_projections(monkeypatch, tmp_path)
    monkeypatch.setattr("scripts.analyze_stock.analyze_once", _fake_analysis_receipt(tmp_path))

    result = run_job_once(
        _projection_settings(tmp_path),
        request_id=job.request_id,
        quote_client=_FakeQuoteClient(),
        dart_get_bytes=lambda *_args: b"",
        dart_get_json=lambda *_args: {},
        now=datetime(2026, 7, 30, 1, 1, tzinfo=UTC),
    )

    assert result.status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert AnalyzeSymbolJobStore(tmp_path / "state").load(job.request_id) == result
    assert len(calls) == expected_projections


@pytest.mark.parametrize(
    ("actor", "expected_projections"),
    [(SHADOW_PREMARKET_ACTOR, 0), ("stock_desk", 1)],
)
def test_run_job_once_projects_surface_only_for_non_premarket_failure(
    tmp_path, monkeypatch, actor, expected_projections,
) -> None:
    job = submit_analyze_symbol(
        tmp_path / "state",
        symbol="005930",
        fallback_name="삼성전자",
        actor=actor,
        request_id=f"analysis-job-failure-{expected_projections}",
        requested_at="2026-07-30T01:00:00+00:00",
    )
    calls = _record_projections(monkeypatch, tmp_path)
    monkeypatch.setattr("scripts.analyze_stock.analyze_once", _broken_analysis)

    with pytest.raises(RuntimeError, match="provider down"):
        run_job_once(
            _projection_settings(tmp_path),
            request_id=job.request_id,
            quote_client=_FakeQuoteClient(),
            dart_get_bytes=lambda *_args: b"",
            dart_get_json=lambda *_args: {},
            now=datetime(2026, 7, 30, 1, 1, tzinfo=UTC),
        )

    failed = AnalyzeSymbolJobStore(tmp_path / "state").load(job.request_id)
    assert failed is not None
    assert failed.status is AnalyzeSymbolJobStatus.FAILED
    assert len(calls) == expected_projections


def test_candidate_pinned_job_reuses_archived_bar_without_kis_client(tmp_path) -> None:
    observe = tmp_path / "observe"
    state = tmp_path / "state"
    settings = Settings(
        {
            "DART_API_KEY": "secret",
            "DATA_OBSERVE_DIR": str(observe),
            "DATA_STATE_DIR": str(state),
            "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
            "TRADE_MODE": "shadow",
            "KIS_ENV": "prod",
            "SCAN_MARKET": "KR",
        },
        "test",
    )
    series = _long_series(as_of="2026-07-29T06:28:00+00:00")
    ChartSeriesStore(observe).save(series)
    pin = CandidateAnalysisPin(
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-29T06:29:00+00:00",
        bar_revision=series.bar_set_id,
        current_price=71800.0,
        current_price_asof="2026-07-29T06:30:00+00:00",
        market_cap_krw=400_000_000_000_000.0,
        supply_snapshot=SupplySnapshot(
            data_date="2026-07-29",
            observed_at="2026-07-29T06:30:00+00:00",
            source_unit="KIS_TR_PBMN",
            source_revision="candidate-supply:scan1",
            foreign_net_buy=500751.0,
            institution_net_buy=468826.0,
        ),
    )
    job = submit_analyze_symbol(
        state,
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-candidate-pin",
        requested_at="2026-07-29T06:31:00+00:00",
        candidate_pin=pin,
    )

    result = run_job_once(
        settings,
        request_id=job.request_id,
        quote_client=None,
        dart_get_bytes=lambda _url, _params: _corp_zip(),
        dart_get_json=_dart_get_json,
        now=datetime(2026, 7, 29, 6, 34, tzinfo=UTC),
    )

    analysis = CompanyAnalysisStore(observe).load("KR", "005930")
    assert result.status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert analysis is not None and analysis.market_snapshot is not None
    completed, basis = completed_daily_series(series)
    assert analysis.market_snapshot.bar_revision == completed.bar_set_id
    assert analysis.market_snapshot.daily_basis == basis
    assert analysis.market_snapshot.price == 71800.0
    assert analysis.identity.market_cap_krw == 400_000_000_000_000.0
    assert "market_cap_krw" not in analysis.missing_capabilities
    assert analysis.supply_snapshot == pin.supply_snapshot
    assert "ownership" not in analysis.missing_capabilities
    assert next(
        item.health.value for item in analysis.evidence.sections
        if item.section == "price_bars"
    ) == "LIVE"
    # The pinned series is the technicals' input — the same derivation as the KIS path.
    expected = compute_technicals(completed, analysis.market_snapshot)
    assert expected is not None and expected.rsi14 is not None and expected.bb_mid is not None
    assert analysis.technicals is not None
    assert analysis.technicals.bar_revision == completed.bar_set_id
    assert analysis.technicals.rsi14 == expected.rsi14
    assert analysis.technicals.bb_mid == expected.bb_mid
    assert analysis.technicals.bar_count == len(completed.bars)
    assert analysis.derived_metrics.drawdown.window_end_date == basis.completed_through
    assert analysis.derived_metrics.bar_revision == completed.bar_set_id
    assert ChartSeriesStore(observe).load("KR", "005930", "1d") == series
    assert ChartSeriesStore(observe).load_by_id(completed.bar_set_id) == completed
    assert AnalyzeSymbolJobStore(state).load(job.request_id).candidate_pin == pin
    source = analysis.market_snapshot.candidate_source
    from stockbot.analysis.analyze_symbol import build_quick_analysis_view
    from stockbot.analysis.company_research_advisor import build_company_research_facts
    facts = build_company_research_facts(analysis)
    assert facts["analysis_lineage"]["candidate_source"] == source.to_dict()
    assert build_quick_analysis_view(analysis).to_dict()["market_snapshot"]["candidate_source"] == source.to_dict()
    assert source.candidate_id == pin.candidate_id and source.scan_run_id == pin.scan_run_id
    assert source.candidate_pit_cutoff == pin.candidate_pit_cutoff
    assert source.interpretation == "LATER_RESEARCH_FROM_CANDIDATE_INPUTS"
    assert source.schema_version == "candidate_analysis_source.v2"
    assert json.loads(source.input_document) == pin.to_dict()
    from stockbot.analysis.build_instrument_workspace import build_instrument_workspace_section
    from stockbot.surface.surface_export import _workspace_candidate_input_charts
    item = {"symbol": analysis.identity.symbol, "market": analysis.identity.market,
            "analysis_id": analysis.analysis_id, "revision": analysis.revision,
            "evidence_set_id": analysis.evidence.evidence_set_id,
            "quick": build_quick_analysis_view(analysis).to_dict()}
    archived, archive_errors = _workspace_candidate_input_charts(observe, [item])
    assert archive_errors == [] and {bar.bar_set_id for bar in archived} == {series.bar_set_id, completed.bar_set_id}
    workspace = build_instrument_workspace_section(
        analysis_items=[item], chart_items=[{"symbol": bar.symbol, "market": bar.market, "bar_set_id": bar.bar_set_id} for bar in archived],
        chart_series=archived, candidate_rows=[{"symbol": analysis.identity.symbol, "candidate_id": pin.candidate_id,
            "scan_run_id": pin.scan_run_id, "bar_revision": pin.bar_revision, "scan_price_as_of": pin.candidate_pit_cutoff}],
        watchlist_rows=[], scenario_rows=[], position_rows=[],
    )["items"][0]
    assert workspace["candidate_ref"] is None  # original bar is not the completed research bar
    assert workspace["candidate_input_ref"]["archive_membership"] == "VERIFIED"
    assert workspace["candidate_input_ref"]["display_candidate_status"] == "MATCHED_ORIGIN_IDENTITY"
    assert workspace["candidate_input_ref"]["source_bar_revision"] == pin.bar_revision
    assert workspace["candidate_input_ref"]["analysis_bar_revision"] == completed.bar_set_id
    incomplete = analysis.market_snapshot.to_dict()
    incomplete["candidate_source"].pop("interpretation")
    with pytest.raises(ValueError, match="receipt is incomplete"):
        type(analysis.market_snapshot).from_dict(incomplete)
    with pytest.raises(ValueError, match="requires a completed daily basis"):
        replace(analysis.market_snapshot, daily_basis=None)
    receipt = next(item for item in analysis.evidence.sections if item.section == "price_bars")
    assert {source.input_revision, source.candidate_id, source.scan_run_id, basis.revision,
            series.bar_set_id, completed.bar_set_id} <= set(receipt.member_revisions)
    with pytest.raises(ValueError, match="candidate analysis source"):
        replace(analysis, evidence=replace(analysis.evidence, sections=tuple(
            replace(item, member_revisions=tuple(rev for rev in item.member_revisions if rev != source.input_revision))
            if item.section == "price_bars" else item for item in analysis.evidence.sections
        )))


def test_candidate_forming_bar_cannot_change_indicators_or_completed_drawdown(tmp_path):
    from stockbot.analysis.build_chart_series import _assemble
    from stockbot.analysis.build_company_analysis import (
        compute_drawdown_from_high,
        derive_technicals,
    )
    raw = _long_series(as_of="2026-07-29T01:00:00Z")
    poison = _assemble(
        symbol=raw.symbol, market=raw.market, interval=raw.interval, adjusted=raw.adjusted,
        timezone=raw.timezone, session=raw.session, source=raw.source, as_of=raw.as_of,
        gap_count=raw.gap_count, chart_bars=(*raw.bars[:-1], replace(raw.bars[-1], high=100_000_000, close=90_000_000)),
    )
    results = []
    for label, series in (("baseline", raw), ("poison", poison)):
        store = ChartSeriesStore(tmp_path / label)
        store.save(series)
        pin = CandidateAnalysisPin(candidate_id="scan-1:005930", scan_run_id="scan-1",
            candidate_pit_cutoff="2026-07-29T01:00:00Z", bar_revision=series.bar_set_id,
            current_price=71800, current_price_asof="2026-07-29T01:01:00Z")
        loader = analyze_stock._candidate_market_loader(
            pin, chart_store=store, symbol="005930", now=datetime(2026, 7, 29, 1, 5, tzinfo=UTC))
        section = loader(CompanyAnalysisRequest(symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-29T01:05:00Z", generator_revision="fixture"))
        basis = section.payload.daily_basis
        assert basis.completed_through == "2026-07-28" and ("2026-07-29", "FORMING") in basis.exclusions
        assert section.payload.price == 71800 and store.load("KR", "005930", "1d") == series
        tech = derive_technicals(section.chart_series, section.payload, benchmark_label=None, benchmark_closes=None)
        drawdown = compute_drawdown_from_high(section.chart_series, section.payload.price)
        results.append((section, tech, drawdown))
    a, b = results
    assert a[0].payload.candidate_source.input_revision != b[0].payload.candidate_source.input_revision
    assert a[0].chart_series == b[0].chart_series
    assert a[1].atr14 == b[1].atr14 and a[1].rsi14 == b[1].rsi14 and a[1].vp_poc == b[1].vp_poc
    assert a[2] == b[2]


def test_candidate_unknown_calendar_keeps_pin_price_and_cap_without_raw_drawdown_fallback(tmp_path, monkeypatch):
    import stockbot.analysis.daily_analysis_basis as daily
    def unavailable(*args):
        raise ValueError("unavailable calendar")
    monkeypatch.setattr(daily, "_session", unavailable)
    observe = tmp_path / "observe"
    raw = _long_series(as_of="2026-07-29T01:00:00Z")
    ChartSeriesStore(observe).save(raw)
    pin = CandidateAnalysisPin(candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff=raw.as_of, bar_revision=raw.bar_set_id, current_price=71800,
        current_price_asof="2026-07-29T01:01:00Z", market_cap_krw=400_000_000_000_000)
    settings = Settings({"DART_API_KEY":"test-only", "DATA_OBSERVE_DIR":str(observe),
        "DATA_STATE_DIR":str(tmp_path / "state")}, "fixture")
    analyze_once(settings, symbol="005930", fallback_name="삼성전자", quote_client=None,
        dart_get_bytes=lambda *args: _corp_zip(), dart_get_json=_dart_get_json,
        now=datetime(2026, 7, 29, 1, 5, tzinfo=UTC), candidate_pin=pin, project_surface=False)
    analysis = CompanyAnalysisStore(observe).load("KR", "005930")
    assert analysis.market_snapshot.price == 71800 and analysis.identity.market_cap_krw == pin.market_cap_krw
    assert analysis.market_snapshot.daily_basis.status == "NOT_READY" and analysis.technicals is None
    assert analysis.derived_metrics.drawdown is None
    assert "미확인" in dict(analysis.derived_metrics.blank_reasons)["drawdown"]
    assert ChartSeriesStore(observe).load("KR", "005930", "1d") == raw


@pytest.mark.parametrize("chart_at,price_at,now,reason", [
    ("2026-07-29T01:00:00Z", "2026-07-29T01:01:02Z", "2026-07-29T01:01:00Z", "price timestamp is in the future"),
    ("2026-07-29T01:02:00Z", "2026-07-29T01:01:00Z", "2026-07-29T01:03:00Z", "chart availability follows"),
])
def test_candidate_future_inputs_are_rejected_before_dart(tmp_path, chart_at, price_at, now, reason):
    raw = _long_series(as_of=chart_at)
    observe = tmp_path / "observe"
    ChartSeriesStore(observe).save(raw)
    pin = CandidateAnalysisPin(candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-29T01:00:00Z", bar_revision=raw.bar_set_id,
        current_price=71800, current_price_asof=price_at)
    settings = Settings({"DART_API_KEY":"test-only", "DATA_OBSERVE_DIR":str(observe),
        "DATA_STATE_DIR":str(tmp_path / "state")}, "fixture")
    def forbidden(*args):
        pytest.fail("future candidate input reached DART")
    with pytest.raises(RuntimeError, match=reason):
        analyze_once(settings, symbol="005930", fallback_name="삼성전자", quote_client=None,
            dart_get_bytes=forbidden, dart_get_json=forbidden,
            now=datetime.fromisoformat(now.replace("Z", "+00:00")), candidate_pin=pin)


def test_candidate_chart_after_original_scan_is_rejected_even_before_later_price(tmp_path):
    observe = tmp_path / "observe"
    raw = _long_series(as_of="2026-07-29T01:01:00Z")
    ChartSeriesStore(observe).save(raw)
    pin = CandidateAnalysisPin(candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-29T01:00:00Z", bar_revision=raw.bar_set_id,
        current_price=71800, current_price_asof="2026-07-29T01:02:00Z")
    def no_dart(*_args):
        pytest.fail("late original candidate input must be refused before DART")
    with pytest.raises(RuntimeError, match="original candidate cutoff"):
        analyze_once(Settings({"DART_API_KEY": "fixture", "DATA_OBSERVE_DIR": str(observe),
            "DATA_STATE_DIR": str(tmp_path / "state")}, "test"), symbol="005930",
            fallback_name="삼성전자", quote_client=None, dart_get_bytes=no_dart, dart_get_json=no_dart,
            now=datetime(2026, 7, 29, 1, 3, tzinfo=UTC), candidate_pin=pin, project_surface=False)


def test_candidate_pin_missing_chart_fails_before_dart_network(tmp_path) -> None:
    settings = Settings(
        {
            "DART_API_KEY": "secret",
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_STATE_DIR": str(tmp_path / "state"),
        },
        "test",
    )
    pin = CandidateAnalysisPin(
        candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-29T06:29:00+00:00",
        bar_revision="bars_000000000000000000000000", current_price=71800.0,
        current_price_asof="2026-07-29T06:30:00+00:00",
    )
    dart_calls = 0

    def forbidden_dart(_url, _params):
        nonlocal dart_calls
        dart_calls += 1
        raise AssertionError("DART must not run before pinned chart validation")

    with pytest.raises(LookupError, match="pinned chart revision missing"):
        analyze_once(
            settings,
            symbol="005930",
            fallback_name="삼성전자",
            quote_client=None,
            dart_get_bytes=forbidden_dart,
            dart_get_json=_dart_get_json,
            now=datetime(2026, 7, 29, 6, 32, tzinfo=UTC),
            candidate_pin=pin,
        )

    assert dart_calls == 0


def test_main_candidate_pinned_job_skips_kis_config_and_auth(tmp_path, monkeypatch) -> None:
    state = tmp_path / "state"
    settings = Settings(
        {
            "DART_API_KEY": "secret",
            "DATA_STATE_DIR": str(state),
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        },
        "test",
    )
    pin = CandidateAnalysisPin(
        candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff="2026-07-29T06:29:00+00:00",
        bar_revision="bars_000000000000000000000000", current_price=71800.0,
        current_price_asof="2026-07-29T06:30:00+00:00",
    )
    job = submit_analyze_symbol(
        state, symbol="005930", fallback_name="삼성전자", actor="stock_desk",
        request_id="candidate-main-no-kis", requested_at="2026-07-29T06:31:00+00:00",
        candidate_pin=pin,
    )
    observed: list[object] = []

    monkeypatch.setattr("scripts.analyze_stock.load_env", lambda _path: settings)
    monkeypatch.setattr("scripts.analyze_stock.TraderEnvGuard.check", lambda _settings: None)
    monkeypatch.setattr(
        "scripts.analyze_stock.from_trader_quote_settings",
        lambda _settings: pytest.fail("candidate-pinned job must not inspect KIS quote config"),
    )
    monkeypatch.setattr(
        "scripts.analyze_stock.build_quote_client",
        lambda *_args, **_kwargs: pytest.fail("candidate-pinned job must not authenticate KIS"),
    )

    def fake_run(_settings, *, quote_client, **_kwargs):
        observed.append(quote_client)
        return job

    monkeypatch.setattr("scripts.analyze_stock.run_job_once", fake_run)

    assert main(["--env-file", "ignored", "--request-id", job.request_id]) == 0
    assert observed == [None]
