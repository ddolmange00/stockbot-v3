"""대시보드 — 관측(read) + 운영자 조작(control) 표면. 주문 능력은 구조적으로 0.

조작 레이어 B(owner 승인 2026-07-19)로 "표시 전용" 정책이 "표시 + 운영자 컨트롤"로 확장됐다.
단, **주문 경계는 불변**: buy/sell/cancel 경로·KIS 키·order-path import 는 여전히 없다
(tests/unit/test_process_boundary.py 가 기계 강제). 조작은 전부 파일 경계로만 나간다:
  - kill / entry-pause = 운영자 상태 파일 직접 write(kill_switch.json·entry_pause.json —
    러너가 매 틱 fail-safe 재읽기·order_loop 도크스트링의 "dashboard 가 flip" 설계 그대로).
  - manual_exit = control_requests/ 요청 마커(write_request) — 집행 권위·검증은 러너 소관.
kill OFF(위험 증가 방향)는 서버가 reason 을 요구하고 UI 는 2단 확인을 강제한다. 매매 GET
라우트에는 여전히 POST 405(쓰기 라우트 부재로 강제·테스트 확인).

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

import hmac
import secrets
from datetime import UTC, datetime
from pathlib import Path

from fastapi import FastAPI, Header
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import HTMLResponse, JSONResponse
from trade.infra.surface_requests import (
    write_request,  # 파일 경계 프리미티브(경계 허용 — discord 동형)
)
from trade.shared.paths import (
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    control_requests_dir,
    entry_pause_path,
    improvement_dir,
    verdict_reports_dir,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json

from dashboard.cohort_reader import CohortReader
from dashboard.improvement_reader import ImprovementReader
from dashboard.observation_reader import ObservationReader
from dashboard.ops_reader import OpsReader
from dashboard.progress_reader import ProgressReader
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
_DEV_TEMPLATE = Path(__file__).parent / "templates" / "dev.html"
_PROGRESS_TEMPLATE = Path(__file__).parent / "templates" / "progress.html"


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
    ops_root: str | Path | None = None,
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
    improvement_decision_token = secrets.token_urlsafe(32)
    # 운영/개발 페이지(owner 2026-07-19): PID 생사 + 로그 테일(read-only·제어 0). root = 프로젝트 루트
    # (dashboard/ 상위 — restart_bot.sh 의 .run/·logs/ 실물과 동일 기준).
    from dashboard.dev_reader import DevStatusReader
    dev = DevStatusReader(Path(__file__).parent.parent)
    ops = OpsReader(ops_root or Path(__file__).parent.parent, state_dir=state_dir)
    # SH-8.2(2026-07-21): 계층별 실증 진행 페이지 — 코드/git/실제 산출 파일에서만 도출(read-only·
    # plan.md/PHASES.md 손기록 비참조). ops_root 와 동일 프로젝트 루트 기준(dev/ops 동형).
    progress = ProgressReader(ops_root or Path(__file__).parent.parent)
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

    @app.get("/dev", response_class=HTMLResponse)
    def dev_page() -> HTMLResponse:
        """운영/개발 페이지 — 데몬 PID 생사 + 실시간 로그 테일(표시 전용·프로세스 제어 없음)."""
        return HTMLResponse(_DEV_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/api/dev/status")
    def dev_status() -> JSONResponse:
        return JSONResponse(dev.status())

    @app.get("/api/dev/logs")
    def dev_logs(name: str = "trade_runner", lines: int = 200) -> JSONResponse:
        return JSONResponse(dev.log_tail(name, lines))

    @app.get("/api/ops")
    def ops_status() -> JSONResponse:
        """OS 프로세스·pidfile·heartbeat 교차검증 운영 진실(read-only·구획별 fail-soft)."""
        return JSONResponse(ops.snapshot())

    @app.get("/progress", response_class=HTMLResponse)
    def progress_page() -> HTMLResponse:
        """계층별 실증 진행 페이지(SH-8.2) — 코드·git·산출파일 직독(plan.md 등 손기록 비참조)."""
        return HTMLResponse(_PROGRESS_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/api/progress")
    def progress_status() -> JSONResponse:
        """계층별 실증 + 결함 후보 + 계측 완결성(read-only·60s TTL 캐시)."""
        return JSONResponse(progress.report())

    @app.get("/api/surface")
    def surface_state() -> JSONResponse:
        """운영표면 단일 스냅샷 전체(시스템/성과/포지션/시나리오/워치리스트/후보). 봇 off=마지막 스냅샷."""
        return JSONResponse(surface.state())

    # W0(2026-07-18): 구 섹션별 라우트 6종(/api/status·watchlist·positions·scenarios·scan·sector_rs)
    # 제거 — 프론트 호출 전무(감사 실측: index.html API 맵에 부재·grep 0건)였고, 전부 /api/surface
    # 한 방의 부분집합이라 죽은 표면이었다(원칙 D dead 금지·표면적 축소).

    @app.get("/api/alerts")
    def alerts() -> JSONResponse:
        return JSONResponse(derive_alerts(surface.state().get("system", {})))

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
        return JSONResponse({**improvement.state(), "decision_token": improvement_decision_token})

    @app.post("/api/improvement/decision")
    def improvement_decision(
        body: dict,
        x_stockbot_decision_token: str | None = Header(default=None),
    ) -> JSONResponse:
        """승인/수정/반려 감사 마커. 승인도 Shadow trial 동결일 뿐 전략을 자동 변경하지 않는다."""
        if not isinstance(x_stockbot_decision_token, str) or not hmac.compare_digest(
            x_stockbot_decision_token, improvement_decision_token
        ):
            return JSONResponse({"ok": False, "error": "invalid decision token"}, status_code=403)
        try:
            decision = improvement.decide(
                source_file=str(body.get("source_file") or ""),
                expected_source_sha256=str(body.get("source_sha256") or ""),
                config_name=str(body.get("config_name") or ""),
                action=str(body.get("action") or ""),
                reason=str(body.get("reason") or ""),
                edits=body.get("edits") if isinstance(body.get("edits"), dict) else {},
                decided_at=datetime.now(UTC).isoformat(),
            )
        except (OSError, ValueError) as exc:
            return JSONResponse({"ok": False, "error": str(exc)}, status_code=400)
        return JSONResponse({"ok": True, "decision": decision})

    @app.get("/api/cohort")
    def cohort_state() -> JSONResponse:
        """측정 탭(W6-S5): EOD cohort 리포트 — 축별(setup·grade·situation·regimexside) net-R·승률·표본.
        run_eod_cohort.py 최신 리포트 직독(재계산 0). 미실행=offline·구버전 스키마=broken(정직)."""
        return JSONResponse(cohort.state())

    # ── 조작 레이어 B(owner 2026-07-19) — 파일 경계 컨트롤(주문 능력 0·모듈 도크스트링 참조) ──
    _kill_file = (Path(state_dir) / "kill_switch.json").resolve()
    _pause_file = entry_pause_path(state_dir).resolve()
    _control_dir = control_requests_dir(state_dir)

    def _active_state(path: Path, raw: object) -> bool:
        """러너 fail-safe 리더(read_active/read_pause_active)와 **같은 보수 방향**의 표시 판정.

        정상(dict + bool active) = 그 값. 그 외(손상·비정형·non-bool active) = 파일이 존재하면
        True(활성 표시) — 러너는 손상을 '동결'로 읽으므로 화면도 같은 방향이어야 거울 정직
        (safety-audit C-2: 화면 '정지 아님' vs 코어 '동결 중' 모순 차단). 부재 = False.
        경계상 trade.risk 리더를 직접 import 못 해 방향 복제 — 패리티는 라우트 테스트로 고정."""
        if isinstance(raw, dict) and isinstance(raw.get("active"), bool):
            return raw["active"]
        return path.exists()

    def _read_control_file(path: Path) -> object:
        """컨트롤 파일 fail-soft 읽기 — read_json_or_none 은 부재만 None(깨진 JSON 은 raise)이라
        손상까지 흡수(None). 손상 여부 판정은 _active_state(존재+비정형 = 보수 True)가 담당."""
        try:
            return read_json_or_none(path)
        except (OSError, ValueError):
            return None

    def _control_state() -> dict:
        """현재 컨트롤 상태(파일 직독·read-only). 손상 파일 = 러너 fail-safe 와 동방향 보수 표시."""
        kill_raw = _read_control_file(_kill_file)
        pause_raw = _read_control_file(_pause_file)
        try:
            pending = sorted(p.name for p in _control_dir.glob("*.json"))
        except OSError:
            pending = []
        return {
            "kill": kill_raw if isinstance(kill_raw, dict) else None,
            "kill_active": _active_state(_kill_file, kill_raw),
            "entry_pause": pause_raw if isinstance(pause_raw, dict) else None,
            "entry_paused": _active_state(_pause_file, pause_raw),
            "pending_control_requests": pending,
        }

    @app.get("/api/control")
    def control_state() -> JSONResponse:
        return JSONResponse(_control_state())

    @app.post("/api/control/kill")
    def control_kill(body: dict) -> JSONResponse:
        """kill switch 직접 flip — 형식 = trade/risk/kill_switch.py activate/deactivate 와 패리티
        (test_dashboard_kill_payload_parity 기계 고정). ON = 즉시(위험 감소·사유 선택). OFF = 위험
        증가 방향이라 서버도 reason 필수(UI 2단 확인과 이중)."""
        active = body.get("active")
        reason = str(body.get("reason") or "").strip()
        if not isinstance(active, bool):
            return JSONResponse({"ok": False, "error": "active must be bool"}, status_code=400)
        if active:
            write_json(_kill_file, {
                "active": True,
                "reason": f"operator:dashboard{(' — ' + reason) if reason else ''}",
                "activated_at": datetime.now(UTC).isoformat(),
            })
        else:
            if not reason:
                return JSONResponse(
                    {"ok": False, "error": "kill 해제(위험 증가)는 reason 필수"}, status_code=400)
            # deactivate 형식 패리티({"active": false}) + 해제 감사 필드(리더는 active 만 읽음 — 무해).
            write_json(_kill_file, {
                "active": False,
                "deactivated_by": "operator:dashboard",
                "deactivate_reason": reason,
                "deactivated_at": datetime.now(UTC).isoformat(),
            })
        return JSONResponse({"ok": True, **_control_state()})

    @app.post("/api/control/pause")
    def control_pause(body: dict) -> JSONResponse:
        """운영자 진입 일시정지 — entry_pause.json 직접 write(계약 = read_pause_active). 신규 진입만
        동결(EXIT/관리 무접촉 — evaluate_gate 불변식). resume = active false."""
        active = body.get("active")
        reason = str(body.get("reason") or "").strip()
        if not isinstance(active, bool):
            return JSONResponse({"ok": False, "error": "active must be bool"}, status_code=400)
        write_json(_pause_file, {
            "active": active,
            "reason": f"operator:dashboard{(' — ' + reason) if reason else ''}",
            "at": datetime.now(UTC).isoformat(),
        })
        return JSONResponse({"ok": True, **_control_state()})

    @app.post("/api/control/exit")
    def control_exit(body: dict) -> JSONResponse:
        """수동 청산 **요청** — control_requests/ 마커만 write(집행·검증 = 러너 소관·발주 경로 무접촉).
        러너 드레인 배선(B-4) 전에는 pending 으로만 쌓인다(응답 note 로 정직 고지)."""
        symbol = str(body.get("symbol") or "").strip()
        reason = str(body.get("reason") or "").strip()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if not reason:
            return JSONResponse(
                {"ok": False, "error": "수동 청산은 reason 필수(감사 원장)"}, status_code=400)
        marker = write_request(_control_dir, {
            "schema_version": "control_request.v1",
            "action": "manual_exit",
            "symbol": symbol,
            "reason": f"operator:dashboard — {reason}",
            "requested_at_utc": datetime.now(UTC).isoformat(),
            "source": "dashboard",
        })
        return JSONResponse({"ok": True, "marker": marker.name, **_control_state()})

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
