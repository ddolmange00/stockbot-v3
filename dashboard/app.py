"""Phase 4 read-only dashboard -- a FastAPI app that RENDERS loop state, never commands it.

There are NO mutating endpoints. Every route is GET; there is no buy/sell/cancel path,
no form, no POST handler -- a POST to any path returns 405 by construction (read-only is
enforced by the absence of write routes, verified in tests).

Data flow (S6-B1): SurfaceReader reads ONE surface snapshot (surface_snapshot.v1, produced by
trade.infra.surface_export) directly — the loop dashboard.json dependency and the candidate glob
were retired. When the bot is OFF the last exported snapshot still renders (통점 e); when nothing
has been exported the API serves an honest offline state (blank_reason), and a corrupt/wrong-schema
snapshot is surfaced as broken (error) rather than fabricated numbers. Measurement panels keep their
own sources (ShadowReader / ShadowPerfReader / ImprovementReader / ObservationReader).

Design note (deviation from the PHASES.md sketch, justified): the sketch lists six route
modules under dashboard/routes/. Because this is a pure consumer each handler is a single
reader call + JSONResponse, so splitting into six files would be over-abstraction (principle
D). All GET routes live here. CSS is inlined in the template, so there is no dashboard/static/
and no StaticFiles/aiofiles dependency.
"""
from __future__ import annotations

from pathlib import Path

from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import HTMLResponse, JSONResponse
from trade.shared.paths import (
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    improvement_dir,
    verdict_reports_dir,
)

from dashboard.cohort_reader import CohortReader
from dashboard.improvement_reader import ImprovementReader
from dashboard.observation_reader import ObservationReader
from dashboard.shadow_perf_reader import ShadowPerfReader
from dashboard.shadow_reader import ShadowReader
from dashboard.stock_chart_reader import StockChartReader
from dashboard.surface_reader import SurfaceReader
from dashboard.ticker_names import TickerNameResolver
from dashboard.us_observe_reader import DEFAULT_US_CANDIDATES_DIR, UsObserveReader
from dashboard.us_shadow_perf_reader import (
    DEFAULT_US_LEDGER_DIR,
    DEFAULT_US_STATE_DIR,
    UsShadowPerfReader,
)

DEFAULT_PORT = 9101  # env DASHBOARD_PORT overrides (V2 used 9000; avoid that clash)
# All persisted dirs resolve via trade.shared.paths (D5 SSOT — data/ 4계층); env overrides below.
# reject_tracker verdict runner writes forward-measurement reports here (gitignored).
DEFAULT_VERDICT_DIR = str(verdict_reports_dir())
# candidate files — kept ONLY as the ticker-name cache anchor now (the scan candidate glob was
# retired: candidates come from the surface snapshot's candidates section).
DEFAULT_CANDIDATES_DIR = str(candidates_dir())
# improvement_loop writes promotion records here (calibration evidence).
DEFAULT_IMPROVEMENT_DIR = str(improvement_dir())
# S6-B1: the trade runner's ONE surface export (surface_snapshot.v1). The dashboard reads THIS file
# directly (no loop dashboard.json, no candidate glob) so panels render even when the bot is OFF.
DEFAULT_SURFACE_SNAPSHOT = "data/observe/surface_snapshot.json"
_TEMPLATE = Path(__file__).parent / "templates" / "index.html"


def derive_alerts(system: dict) -> list[dict[str, str]]:
    """Risk alerts derivable from the surface snapshot's ``system`` section alone.

    Only KILL_SWITCH_ON is derivable here — the surface snapshot carries kill-switch + heartbeat
    liveness (not the loop's data_quality/broker fields), so we do NOT fabricate DATA_STALE /
    BROKER_DISCONNECTED that the surface has no source for (원칙 A). A dead loop is surfaced by the
    system panel's heartbeat, not as a fabricated alert.
    """
    alerts: list[dict[str, str]] = []
    if isinstance(system, dict) and system.get("kill_switch_active"):
        alerts.append({
            "code": "KILL_SWITCH_ON",
            "severity": "critical",
            "detail": str(system.get("kill_switch_reason") or ""),
        })
    return alerts


def create_app(
    state_dir: str | Path,
    log_dir: str | Path,
    verdict_dir: str | Path = DEFAULT_VERDICT_DIR,
    candidates_dir: str | Path = DEFAULT_CANDIDATES_DIR,
    improvement_dir: str | Path = DEFAULT_IMPROVEMENT_DIR,
    surface_snapshot_path: str | Path = DEFAULT_SURFACE_SNAPSHOT,
    us_candidates_dir: str | Path = DEFAULT_US_CANDIDATES_DIR,
    us_ledger_dir: str | Path = DEFAULT_US_LEDGER_DIR,
    us_state_dir: str | Path = DEFAULT_US_STATE_DIR,
) -> FastAPI:
    # Shadow reader reads verdict-runner reports for the over-filter / tag-lift measurement.
    shadow = ShadowReader(log_dir, verdict_dir)
    # 코드→한글명 resolver(pykrx 무인증·백그라운드 캐시·시크릿 0). surface/shadow_perf 가 공유(단일 캐시·
    # 단일 백그라운드 fetcher) — 오픈 포지션·후보·시나리오·청산 피드가 6자리 코드 대신 한글명으로 표시된다.
    name_cache = Path(candidates_dir).parent / "dashboard_cache" / "ticker_names.json"
    name_resolver = TickerNameResolver(name_cache)
    # S1 (dashboard_redesign): Gen2 실매매(반사실) 성과 — shadow가 counterfactual 파티션에 쓴 trade_events
    # → ClosedTrade 집계(P&L 시계열·KPI·오픈/청산·archetype). 옛 Gen1 paper_order_log(死) 대체. gross 전용(net=D2).
    shadow_perf = ShadowPerfReader(log_dir, mode="counterfactual", name_resolver=name_resolver)
    # W6-S5(측정 탭): EOD situation/regimexside/setup/grade cohort 리포트 직독 — run_eod_cohort.py 가
    # counterfactual 파티션에 쓴 cohort_report_<date>.json 최신본을 축별 net-R 표로 투영(재계산 0·offline-honest).
    cohort = CohortReader(log_dir, mode="counterfactual")
    # S6b (dashboard_redesign): 진입 위치 차트용 일봉 OHLCV — pykrx(무인증 공개 소스·시크릿 0·ticker_names 동형).
    # 대시보드는 비밀값을 읽지 않으므로 KIS 앱키 대신 pykrx 일봉을 캔들 소스로 쓴다. 백그라운드 캐시·offline-honest.
    stock_chart = StockChartReader()
    # S6-B1(통점 e): 운영표면 단일 스냅샷 직독 — 시스템/포지션/성과/워치리스트/시나리오/후보를 트레이드 러너의
    # surface_snapshot.json 에서 읽는다(구 loop dashboard.json·candidate glob 대체). 봇 off 에도 마지막 스냅샷 렌더.
    surface = SurfaceReader(surface_snapshot_path, name_resolver=name_resolver)
    # DASH-4b: the accumulated daily observation history (왜 그날 못 샀나) under the same state_dir.
    observation = ObservationReader(state_dir, name_resolver=name_resolver)
    # 미장(US) 후보 직독(U3 수동 스캔 산출 — US 표면 export 는 U4+): read-only·offline-honest.
    us_observe = UsObserveReader(us_candidates_dir)
    # 미장(US) shadow 실매매 성과 — US counterfactual trade_events(net_usd) + us_shadow_book(오픈·running
    # realized). 국장 ShadowPerfReader 미러(통화=USD·net 반영). read-only·us_trade 미import·offline-honest.
    us_shadow_perf = UsShadowPerfReader(us_ledger_dir, us_state_dir, mode="counterfactual")
    # P1-4: improvement_loop promotion records (calibration evidence — what cleared DSR/PBO
    # probation), read-only. Empty until the loop runs (data accrues first) -> honest offline.
    improvement = ImprovementReader(improvement_dir)
    app = FastAPI(title="STOCKBOT V3 Dashboard", docs_url=None, redoc_url=None)

    # localhost only -- the dashboard is an operator-local view, never exposed.
    app.add_middleware(
        CORSMiddleware,
        allow_origins=["http://localhost", "http://127.0.0.1"],
        allow_origin_regex=r"http://(localhost|127\.0\.0\.1)(:\d+)?",
        allow_methods=["GET"],
        allow_headers=["*"],
    )

    @app.get("/", response_class=HTMLResponse)
    def index() -> HTMLResponse:
        return HTMLResponse(_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/api/surface")
    def surface_state() -> JSONResponse:
        """운영표면 단일 스냅샷 전체(시스템/성과/포지션/시나리오/워치리스트/후보). 봇 off=마지막 스냅샷."""
        return JSONResponse(surface.state())

    @app.get("/api/status")
    def status() -> JSONResponse:
        """시스템 패널 — surface 스냅샷 system 섹션(heartbeat·kill·mode). data_status 로 offline/broken 구분."""
        snap = surface.state()
        out = dict(snap.get("system", {}))
        out["data_status"] = snap.get("data_status")
        return JSONResponse(out)

    @app.get("/api/watchlist")
    def watchlist() -> JSONResponse:
        """워치리스트 패널 — surface 스냅샷 watchlist 섹션(등록 큐레이션 SSOT)."""
        return JSONResponse(surface.section("watchlist"))

    @app.get("/api/positions")
    def positions() -> JSONResponse:
        """관리 중 포지션 패널 — surface 스냅샷 positions 섹션(shadow=shadow_book·live=runtime_state)."""
        return JSONResponse(surface.section("positions"))

    @app.get("/api/scenarios")
    def scenarios() -> JSONResponse:
        """진입 前/後 시나리오 패널 — 2단 라벨(scan_strategy·entry_strategy)·좌표·gap_reason(owner 표시 계약)."""
        return JSONResponse(surface.section("scenarios"))

    @app.get("/api/alerts")
    def alerts() -> JSONResponse:
        return JSONResponse(derive_alerts(surface.state().get("system", {})))

    @app.get("/api/scan")
    def scan_state() -> JSONResponse:
        """후보 패널 — surface 스냅샷 candidates 섹션(status/provenance + top 요약 + 전략 카드용 items)."""
        return JSONResponse(surface.section("candidates"))

    @app.get("/api/sector_rs")
    def sector_rs_state() -> JSONResponse:
        """섹터 우세 보드 — 스캐너가 영속한 sector_rs.v1 스냅샷의 표면 투영(재계산 0)."""
        return JSONResponse(surface.section("sector_rs"))

    @app.get("/api/us/scan")
    def us_scan_state() -> JSONResponse:
        """미장 후보 패널 — 최신 US candidate.v1 직독(U3 수동 스캔·offline-honest)."""
        return JSONResponse(us_observe.state())

    @app.get("/api/us/shadow_perf")
    def us_shadow_perf_state() -> JSONResponse:
        """미장 shadow 실매매 성과 — US counterfactual trade_events(net_usd) + us_shadow_book 집계:
        오픈 포지션·청산 피드·KPI(net USD 합·승률·청산수). 통화=USD·net 반영. 러너 미가동 시
        available=False(offline-honest)."""
        return JSONResponse(us_shadow_perf.state())

    @app.get("/api/shadow")
    def shadow_state() -> JSONResponse:
        """주식봇 섀도우/성과: 페이퍼 원장 집계 + reject_tracker forward 측정(read-only)."""
        return JSONResponse(shadow.state())

    @app.get("/api/shadow_perf")
    def shadow_perf_state() -> JSONResponse:
        """주식봇 실매매(반사실) 성과 — Gen2 trade_events(counterfactual) 집계: P&L 시계열·KPI·오픈/청산·
        archetype별. gross 전용(비용 D2 미배선·net=None 정직). 봇 미가동 시 available=False(offline-honest)."""
        return JSONResponse(shadow_perf.state())

    @app.get("/api/stock/chart")
    def stock_chart_data(symbol: str) -> JSONResponse:
        """진입 위치 차트(S6b): 종목 일봉 OHLCV(pykrx·무인증·백그라운드 캐시). 진입/청산 마커는 프론트가
        /api/shadow_perf(open_positions·closed_feed)에서 해당 심볼만 골라 오버레이. 미적재=pending(빈 candles)."""
        return JSONResponse(stock_chart.candles(symbol))

    @app.get("/api/observation_history")
    def observation_history(date: str | None = None) -> JSONResponse:
        """관찰 이력(DASH-4): 후보별 일별 미진입 사유 누적(read-only). date 미지정=오늘 KR 거래일."""
        return JSONResponse(observation.state(date))

    @app.get("/api/improvement")
    def improvement_state() -> JSONResponse:
        """봇 발전(P1-4): improvement_loop promotion 기록 — 측정 통과한 가중 후보 증거(read-only)."""
        return JSONResponse(improvement.state())

    @app.get("/api/cohort")
    def cohort_state() -> JSONResponse:
        """측정 탭(W6-S5): EOD cohort 리포트 — 축별(setup·grade·situation·regimexside) net-R·승률·표본.
        run_eod_cohort.py 최신 리포트 직독(재계산 0). 미실행=offline·구버전 스키마=broken(정직)."""
        return JSONResponse(cohort.state())

    return app


def main() -> None:  # pragma: no cover -- thin uvicorn launcher
    import uvicorn
    from trade.shared.utils.env_loader import Settings, load_env

    # The dashboard reads NO secrets (it only reads data/state + data/ledger files), so it
    # must boot with defaults even when .env is absent. load_env raises if the file is missing,
    # so only call it when .env actually exists; otherwise run on built-in defaults.
    env_path = Path(".env")
    settings = load_env(env_path) if env_path.exists() else Settings({}, source="<defaults>")
    state_dir = settings.get("DASHBOARD_STATE_DIR", DATA_STATE_DIR)
    log_dir = settings.get("DASHBOARD_LOG_DIR", DATA_LEDGER_DIR)
    verdict_dir = settings.get("DASHBOARD_VERDICT_DIR", DEFAULT_VERDICT_DIR) or DEFAULT_VERDICT_DIR
    candidates_dir = settings.get("DASHBOARD_CANDIDATES_DIR", DEFAULT_CANDIDATES_DIR) or DEFAULT_CANDIDATES_DIR
    improvement_dir = settings.get("DASHBOARD_IMPROVEMENT_DIR", DEFAULT_IMPROVEMENT_DIR) or DEFAULT_IMPROVEMENT_DIR
    surface_snapshot = (
        settings.get("DASHBOARD_SURFACE_SNAPSHOT", DEFAULT_SURFACE_SNAPSHOT) or DEFAULT_SURFACE_SNAPSHOT
    )
    us_candidates = (
        settings.get("US_DASHBOARD_CANDIDATES_DIR", DEFAULT_US_CANDIDATES_DIR)
        or DEFAULT_US_CANDIDATES_DIR
    )
    us_ledger = settings.get("US_DASHBOARD_LEDGER_DIR", DEFAULT_US_LEDGER_DIR) or DEFAULT_US_LEDGER_DIR
    us_state = settings.get("US_DASHBOARD_STATE_DIR", DEFAULT_US_STATE_DIR) or DEFAULT_US_STATE_DIR
    port = settings.get_int("DASHBOARD_PORT", DEFAULT_PORT)
    app = create_app(
        state_dir, log_dir, verdict_dir, candidates_dir, improvement_dir,
        surface_snapshot, us_candidates, us_ledger, us_state,
    )
    uvicorn.run(app, host="127.0.0.1", port=port)


if __name__ == "__main__":  # pragma: no cover
    main()
