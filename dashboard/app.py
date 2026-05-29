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

from dashboard.state_reader import DEFAULT_EVENT_LIMIT, DashboardReader

DEFAULT_PORT = 9101  # env DASHBOARD_PORT overrides (V2 used 9000; avoid that clash)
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


def create_app(state_dir: str | Path, log_dir: str | Path) -> FastAPI:
    reader = DashboardReader(state_dir, log_dir)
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
        return JSONResponse(reader.state().system.to_dict())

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

    return app


def main() -> None:  # pragma: no cover -- thin uvicorn launcher
    import uvicorn

    from common.utils.env_loader import Settings, load_env

    # The dashboard reads NO secrets (it only reads shared/state + shared/logs files), so it
    # must boot with defaults even when .env is absent. load_env raises if the file is missing,
    # so only call it when .env actually exists; otherwise run on built-in defaults.
    env_path = Path(".env")
    settings = load_env(env_path) if env_path.exists() else Settings({}, source="<defaults>")
    state_dir = settings.get("DASHBOARD_STATE_DIR", "shared/state")
    log_dir = settings.get("DASHBOARD_LOG_DIR", "shared/logs")
    port = settings.get_int("DASHBOARD_PORT", DEFAULT_PORT)
    app = create_app(state_dir, log_dir)
    uvicorn.run(app, host="127.0.0.1", port=port)


if __name__ == "__main__":  # pragma: no cover
    main()
