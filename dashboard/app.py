"""Phase 4 read-only dashboard -- a FastAPI app that RENDERS loop state, never commands it.

There are NO mutating endpoints. Every route is GET; there is no buy/sell/cancel path,
no form, no POST handler -- a POST to any path returns 405 by construction (read-only is
enforced by the absence of write routes, verified in tests).

Data flow: DashboardReader reads shared/state/dashboard.json (loop snapshot) + shared/logs/
*.jsonl (event streams). When the loop is not running the snapshot is absent and the API
serves an honest offline state rather than fabricated numbers.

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

from dashboard.crypto_reader import CryptoReader
from dashboard.improvement_reader import ImprovementReader
from dashboard.observation_reader import ObservationReader
from dashboard.scan_reader import ScanReader
from dashboard.shadow_perf_reader import ShadowPerfReader
from dashboard.shadow_reader import ShadowReader
from dashboard.state_reader import DEFAULT_EVENT_LIMIT, DashboardReader
from dashboard.stock_chart_reader import StockChartReader
from dashboard.ticker_names import TickerNameResolver

DEFAULT_PORT = 9101  # env DASHBOARD_PORT overrides (V2 used 9000; avoid that clash)
# Crypto bot (separate repo) exports its snapshot here by default; env CRYPTO_DASHBOARD_STATE overrides.
DEFAULT_CRYPTO_STATE = "/Users/ljm/CRYPTO_PROJECT/data/crypto_dashboard.json"
# reject_tracker verdict runner writes forward-measurement reports here (gitignored); env overrides.
DEFAULT_VERDICT_DIR = "shared/verdict_reports"
# v3_discord scanner writes candidate files here (the live "주식봇" output); env overrides.
DEFAULT_CANDIDATES_DIR = "shared/candidates"
# improvement_loop writes promotion records here (measure-then-weight evidence); env overrides.
DEFAULT_IMPROVEMENT_DIR = "shared/improvement"
_TEMPLATE = Path(__file__).parent / "templates" / "index.html"


def derive_alerts(system) -> list[dict[str, str]]:
    """Risk alerts derivable from the current SystemStatus alone.

    KILL_SWITCH_ON / DATA_STALE / BROKER_DISCONNECTED come straight from system fields.
    DAILY_LOSS_LIMIT_NEAR is intentionally NOT derived here: 'near' needs the risk budget
    threshold, which lives in the loop's RiskParams, not in display state. The loop must
    surface that as its own flag (Phase 5) -- inventing a threshold in the dashboard would
    be a fabricated signal.
    """
    alerts: list[dict[str, str]] = []
    if system.kill_switch_active:
        alerts.append({
            "code": "KILL_SWITCH_ON",
            "severity": "critical",
            "detail": system.kill_switch_reason or "",
        })
    if system.data_quality in ("stale", "corrupt"):
        alerts.append({"code": "DATA_STALE", "severity": "warning", "detail": system.data_quality})
    if system.broker_connection == "disconnected":
        alerts.append({"code": "BROKER_DISCONNECTED", "severity": "critical", "detail": ""})
    return alerts


def create_app(
    state_dir: str | Path,
    log_dir: str | Path,
    crypto_state_path: str | Path = DEFAULT_CRYPTO_STATE,
    verdict_dir: str | Path = DEFAULT_VERDICT_DIR,
    candidates_dir: str | Path = DEFAULT_CANDIDATES_DIR,
    improvement_dir: str | Path = DEFAULT_IMPROVEMENT_DIR,
) -> FastAPI:
    reader = DashboardReader(state_dir, log_dir)
    crypto = CryptoReader(crypto_state_path)
    # Shadow reader shares the SAME log_dir as DashboardReader (one source of truth for paper
    # fills) and reads verdict-runner reports for the over-filter / tag-lift measurement.
    shadow = ShadowReader(log_dir, verdict_dir)
    # S1 (dashboard_redesign): Gen2 실매매(반사실) 성과 — shadow가 counterfactual 파티션에 쓴 trade_events
    # → ClosedTrade 집계(P&L 시계열·KPI·오픈/청산·archetype). 옛 Gen1 paper_order_log(死) 대체. gross 전용(net=D2).
    shadow_perf = ShadowPerfReader(log_dir, mode="counterfactual")
    # S6b (dashboard_redesign): 진입 위치 차트용 일봉 OHLCV — pykrx(무인증 공개 소스·시크릿 0·ticker_names 동형).
    # 대시보드는 비밀값을 읽지 않으므로 KIS 앱키 대신 pykrx 일봉을 캔들 소스로 쓴다. 백그라운드 캐시·offline-honest.
    stock_chart = StockChartReader()
    # Scan reader surfaces the LIVE scanner output (candidate files) — the actual "주식봇" state,
    # distinct from the (dormant) Phase-5 trading loop that DashboardReader reads. The name resolver
    # turns 6-digit codes into Korean names (pykrx, background-cached) for display.
    name_cache = Path(candidates_dir).parent / "dashboard_cache" / "ticker_names.json"
    scan = ScanReader(candidates_dir, name_resolver=TickerNameResolver(name_cache))
    # DASH-4b: the accumulated daily observation history (왜 그날 못 샀나) under the same state_dir.
    observation = ObservationReader(state_dir)
    # P1-4: improvement_loop promotion records (measure-then-weight evidence — what cleared DSR/PBO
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

    @app.get("/api/status")
    def status() -> JSONResponse:
        st = reader.state()
        out = st.system.to_dict()
        out["watchlist_note"] = st.watchlist_note  # 빈 watchlist 사유(장중 아님/장중 0건 등)
        return JSONResponse(out)

    @app.get("/api/watchlist")
    def watchlist() -> JSONResponse:
        return JSONResponse([w.to_dict() for w in reader.state().watchlist])

    @app.get("/api/positions")
    def positions() -> JSONResponse:
        return JSONResponse([p.to_dict() for p in reader.state().positions])

    @app.get("/api/orders")
    def orders(limit: int = DEFAULT_EVENT_LIMIT) -> JSONResponse:
        return JSONResponse(reader.orders(limit))

    @app.get("/api/alerts")
    def alerts() -> JSONResponse:
        return JSONResponse(derive_alerts(reader.state().system))

    @app.get("/api/events")
    def events(limit: int = DEFAULT_EVENT_LIMIT) -> JSONResponse:
        return JSONResponse(reader.events(limit))

    @app.get("/api/scan")
    def scan_state() -> JSONResponse:
        """주식봇(스캐너) 라이브 상태 + 오늘의 랭킹 후보(read-only candidate 파일 집계)."""
        return JSONResponse(scan.state())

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

    @app.get("/api/crypto")
    def crypto_state() -> JSONResponse:
        """Crypto bot's exported snapshot (system/pnl/engines/diagnostics/alerts)."""
        return JSONResponse(crypto.state())

    @app.get("/api/crypto/alerts")
    def crypto_alerts() -> JSONResponse:
        """Crypto system-health alerts (what needs fixing)."""
        return JSONResponse(crypto.alerts())

    @app.get("/api/crypto/analysis")
    def crypto_analysis() -> JSONResponse:
        """Crypto detailed analysis sub-object (gates/ai/queue/shadow/policy_lab/reviews)."""
        return JSONResponse(crypto.analysis())

    @app.get("/api/crypto/chart")
    def crypto_chart(symbol: str = "BTCUSDT", interval: str = "4h", limit: int = 300) -> JSONResponse:
        """Per-symbol candlestick (live testnet klines) + entry/exit markers."""
        return JSONResponse(crypto.chart(symbol, interval, limit))

    return app


def main() -> None:  # pragma: no cover -- thin uvicorn launcher
    import uvicorn

    from engine.shared.utils.env_loader import Settings, load_env

    # The dashboard reads NO secrets (it only reads shared/state + shared/logs files), so it
    # must boot with defaults even when .env is absent. load_env raises if the file is missing,
    # so only call it when .env actually exists; otherwise run on built-in defaults.
    env_path = Path(".env")
    settings = load_env(env_path) if env_path.exists() else Settings({}, source="<defaults>")
    state_dir = settings.get("DASHBOARD_STATE_DIR", "shared/state")
    log_dir = settings.get("DASHBOARD_LOG_DIR", "shared/logs")
    crypto_state = settings.get("CRYPTO_DASHBOARD_STATE", DEFAULT_CRYPTO_STATE) or DEFAULT_CRYPTO_STATE
    verdict_dir = settings.get("DASHBOARD_VERDICT_DIR", DEFAULT_VERDICT_DIR) or DEFAULT_VERDICT_DIR
    candidates_dir = settings.get("DASHBOARD_CANDIDATES_DIR", DEFAULT_CANDIDATES_DIR) or DEFAULT_CANDIDATES_DIR
    improvement_dir = settings.get("DASHBOARD_IMPROVEMENT_DIR", DEFAULT_IMPROVEMENT_DIR) or DEFAULT_IMPROVEMENT_DIR
    port = settings.get_int("DASHBOARD_PORT", DEFAULT_PORT)
    app = create_app(state_dir, log_dir, crypto_state, verdict_dir, candidates_dir, improvement_dir)
    uvicorn.run(app, host="127.0.0.1", port=port)


if __name__ == "__main__":  # pragma: no cover
    main()
