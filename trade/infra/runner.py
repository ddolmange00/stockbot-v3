"""Single trade-process entry point (S4-6c2).

``python -m trade.infra.runner`` is the ONE daemon that runs the trading system.
The mode is env-driven (``TRADE_MODE`` in the trade env, default ``shadow``):

  - ``shadow`` (default) — the read-only observe loop (``observe_loop.main``): live
    KR quotes drive would_trigger/faithful-shadow records; NO order client is ever
    built (the E2 gate refuses env!="prod"), so the process holds nothing
    order-capable. ENABLE_TRADING is irrelevant here.
  - ``live`` — the order-capable loop (``order_loop.main``): the KisOrderClient gate
    (env=="prod" AND ENABLE_TRADING AND CONFIRM_LIVE_TRADING) governs submission,
    which stays JAMMED by default (ENABLE_TRADING=false) until an owner-gated ignition.

Both trade-tick paths run under ``supervise()`` (crash-restart + circuit breaker):
the order loop is already internally supervised (run_supervised_order_loop); the
observe loop was NOT, so the runner wraps it — closing the "observe unsupervised"
defect without touching either loop's boot.

The scanner runs IN-PROCESS as a daemon thread (``_ScanScheduler``) that absorbs the
former restart_bot.sh SCAN_SLOTS bash scheduler: per-slot KST windows, catch-up
(a missed-but-in-window slot fires on the next minute), no backlog burst, durable
per-day done markers (survive restart), and 3-fail give-up. A scan failure is
isolated (its own try/except in a daemon thread) and can NEVER stall a trade tick.
Because scan and trade share ONE process, they share ONE DATA_STATE_DIR — the
scenario-queue handoff needs no cross-process file coordination.

Boot guard (TraderEnvGuard) runs FIRST and fail-closes the process on a bad env.
"""
from __future__ import annotations

import argparse
import contextlib
import os
import sys
import threading
import time
import uuid
from collections.abc import Callable
from datetime import datetime
from pathlib import Path

from trade.infra.runtime.shadow_lifecycle import load_shadow_sizing_context
from trade.shared.market_session import KST as _KST  # O-6: 리터럴 재선언 금지(SSOT)
from trade.shared.utils.env_loader import (
    Settings,
    TraderEnvGuard,
    load_env,
    reject_legacy_shared_dirs,
)
from trade.shared.utils.logging import configure_logging, get_logger

log = get_logger(__name__)


# fail-soft 데몬 반복 실패 로깅: 최초 + 이후 N회마다 warning 재승격(무한 스팸도, 최초 1회 후 영영
# 침묵도 아닌 중간). 지속 실패가 첫 warning 뒤 debug 로만 강등돼 소실되던 결함을 닫는다(W7 item4).
_FAILURE_REWARN_EVERY = 5


def _log_failsoft_failure(
    fail_count: int, *, warn_key: str, debug_key: str, error: BaseException
) -> None:
    """연속 실패 ``fail_count`` 회차의 fail-soft 로깅. 1회차와 매 ``_FAILURE_REWARN_EVERY`` 배수는
    warning(연속 카운트 포함), 그 사이는 debug — 지속 실패가 관측에서 소실되지 않게(무한 스팸 아님)."""
    extra = {"error": repr(error), "consecutive_failures": fail_count}
    if fail_count == 1 or fail_count % _FAILURE_REWARN_EVERY == 0:
        log.warning(warn_key, extra=extra)
    else:
        log.debug(debug_key, extra=extra)

# KST auto-scan slots (byte-parity with restart_bot.sh SCAN_SLOTS): (key, mode, start_HHMM, expiry_HHMM).
# Window = [start, expiry]. premarket stays valid all session (catch-up); intraday windows are short
# (skip if late); measurement is EOD (trade-irrelevant). mode is the legacy scan-mode label consumed
# by resolve_runnable_scan_profile (PREMARKET->PREMARKET_DAILY, INTRADAY->INTRADAY_HOT); MEASUREMENT
# routes to execute_measurement_scan.
_SCAN_SLOTS: tuple[tuple[str, str, int, int], ...] = (
    # owner 2026-07-22: "스캔을 좀 더 일찍 시작해보자. 어차피 장전이니까 상관없잖아. 그래서 스캔을
    # 일찍하고 llm한테 분석시켜서 시나리오 구체화하고 장 들어가고".
    # **교체가 아니라 추가**다 — 06:30 이 실패해도 08:30 이 그대로 돌아 회귀 위험 0.
    # 06:30 근거: 미국 현물 마감 05:00 KST(EDT 기준)를 지나 전일 미장이 확정되고, 전일 국장 종가는
    # 이미 확정(15:30)이라 스캔 입력이 갖춰진다. 08:30 대비 잃는 것 = NXT 프리마켓 호가(08:00~)·
    # KRX 콜옥션 예상체결가(08:30~)·07시 이후 장전 공시 — 그래서 08:30 슬롯을 남긴다.
    # expiry=830: 06:30~08:30 안에 못 돌면 포기하고 정규 08:30 슬롯에 맡긴다(중복 스캔 방지).
    # ⚠️ 새벽 KRX/pykrx 응답 가용성은 **미검증**(오프라인 리플레이로 확인 불가한 계열) —
    # 첫 실행 결과를 보고 유지/조정한다.
    ("premarket_early", "PREMARKET", 630, 830),
    ("premarket", "PREMARKET", 830, 1520),
    ("orb0906", "INTRADAY", 906, 1000),
    ("intraday1", "INTRADAY", 1000, 1130),
    ("intraday2", "INTRADAY", 1130, 1520),
    ("measurement", "MEASUREMENT", 1610, 2359),
)
_MAX_SCAN_TRIES = 3
_MAX_SCANNER_THREAD_RESTARTS = 5
_SCANNER_THREAD_RESTART_WINDOW_SEC = 300.0

# S6-A(D4): 표면 export 데몬 주기 기본(초). env ``SURFACE_EXPORT_SEC`` 로 조정.
_DEFAULT_SURFACE_EXPORT_SEC = 10.0


def _prepare_scan_dependencies(settings: Settings) -> None:
    """Load/authenticate pykrx on the main thread before worker threads can import it."""
    from trade.observe.providers.krx_session import KrxAuthError, authenticate_krx

    try:
        authenticate_krx(settings)
    except KrxAuthError as exc:
        log.warning("runner_krx_mdc_login_failed", extra={"error": str(exc)})
    try:
        # Importing pykrx from the scan and observe threads concurrently can raise
        # importlib's _DeadlockError because its modules cross-import each other.
        # Complete that module graph while runner.main is still single-threaded.
        from pykrx import stock as _pykrx_stock

        _calendar_api = _pykrx_stock.get_index_ohlcv_by_date
    except Exception as exc:
        # KRX powers enrichment/scans; a dependency failure must stay loud but must
        # not prevent the read-only observe loop from protecting Shadow positions.
        log.warning(
            "runner_pykrx_prepare_failed",
            extra={"error": f"{type(exc).__name__}: {exc}"},
        )


class _SurfaceExportScheduler:
    """In-process surface-snapshot export daemon (S6-A / D4).

    durable 소스(워치리스트·시나리오 큐·포지션/성과·후보·heartbeat)에서 ``data/observe/
    surface_snapshot.json`` 을 주기적으로 export 한다 — 운영표면(대시보드/discord/telegram)이
    코어 미기동(봇 off)에도 직독. shadow/live 양 모드 공통.

    Fail-soft by construction: export 가 raise 해도 여기서 잡아(trade-tick 스레드로 절대 전파 안 함)
    로그만 남기고 다음 주기에 재시도한다 — export 실패가 tick/스캔을 절대 차단하지 않는다. 반복 실패는
    ``_log_failsoft_failure`` 로 최초 + 매 ``_FAILURE_REWARN_EVERY`` 회마다 warning(연속 카운트 포함), 그
    사이는 debug — 지속 실패가 최초 1회 후 관측에서 소실되지 않게(무한 스팸도 아님).
    """

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        self._settings = settings
        self._stop = stop
        self._period = max(1.0, settings.get_float("SURFACE_EXPORT_SEC", _DEFAULT_SURFACE_EXPORT_SEC))
        self._fail_count = 0

    def _export_once(self) -> None:
        from trade.infra.surface_export import export_surface_snapshot

        try:
            # 전일 미국장 브리핑(owner 2026-07-19): KST 일 캐시 갱신 — 같은 날 = 파일 읽기만(fetch 0),
            # 날짜 변경 시에만 Finnhub 4콜. refresh 는 절대 raise 하지 않으나(자체 fail-soft) export
            # 무중단 계약을 이중으로 지키기 위해 이 try 안에 둔다. 키 부재 = no-op(honest blank 유지).
            from trade.shared.paths import candidates_dir, resolve_state_dir
            from us_trade.observe.us_market_brief import refresh_us_market_brief

            refresh_us_market_brief(
                self._settings.get("FINNHUB_API_KEY", "") or None,
                resolve_state_dir(self._settings),
                fred_api_key=self._settings.get("FRED_API_KEY", "") or None,
            )
            # KR-EC(owner 스크래핑 채택 2026-07-19): 국장 실적 캘린더 일 캐시 — DART 패턴 역산(L3)
            # + 법정기한 폴백(L4). same-day = fetch 0·키/후보 부재 = 구 캐시 유지(fail-soft·무중단).
            from trade.observe.providers.kr_earnings_calendar import (
                refresh_kr_earnings_calendar,
                symbols_from_latest_candidates,
            )
            from trade.shared.paths import resolve_observe_dir

            refresh_kr_earnings_calendar(
                self._settings.get("DART_API_KEY", "") or None,
                symbols_from_latest_candidates(candidates_dir(resolve_observe_dir(self._settings))),
                resolve_state_dir(self._settings),
            )
            export_surface_snapshot(self._settings)
            self._fail_count = 0
        except Exception as exc:  # export must NEVER crash the trade tick (fail-soft)
            self._fail_count += 1
            _log_failsoft_failure(
                self._fail_count,
                warn_key="surface_export_failed",
                debug_key="surface_export_failed_again",
                error=exc,
            )

    def run(self) -> None:
        while not self._stop.is_set():
            self._export_once()
            self._stop.wait(self._period)


class _InterpretationScheduler:
    """해석 브리핑 데몬(owner 2026-07-19) — 스냅샷 fingerprint 가 바뀌면 로컬 LLM(Ollama) 해석 1회.

    Fail-soft by construction: refresh_interpretation_brief 는 절대 raise 하지 않는다(자체 방어) +
    daemon 스레드라 trade tick 무접촉. LLM = Advisor(표시 전용·매매 결정 무접촉). 주기 60s 폴이지만
    fingerprint 캐시라 실제 생성은 스캔/미장 데이터 갱신 시에만(로컬 LLM — API 비용 0).
    env: INTERPRETATION_BRIEF_ENABLED(기본 true)·INTERPRETATION_MODEL(기본 =
    interpretation_brief._DEFAULT_MODEL SSOT — owner 승격 2026-07-19 후 qwen2.5:14b).
    """

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        self._settings = settings
        self._stop = stop
        self._period = 60.0

    def _once(self) -> None:
        from trade.observe.market_context.interpretation_brief import (
            _DEFAULT_MODEL,
            refresh_interpretation_brief,
        )
        from trade.shared.paths import resolve_observe_dir, resolve_state_dir

        refresh_interpretation_brief(
            resolve_state_dir(self._settings),
            resolve_observe_dir(self._settings),  # O-1: env 해석 SSOT(리터럴 재해석 금지)
            # O-트랙: 모델 기본값 = interpretation_brief._DEFAULT_MODEL 단일 소스(리터럴 드리프트 방지).
            model=self._settings.get("INTERPRETATION_MODEL", _DEFAULT_MODEL) or _DEFAULT_MODEL,
        )

    def run(self) -> None:
        while not self._stop.is_set():
            self._once()
            self._stop.wait(self._period)


class _MarketContextFallbackScheduler:
    """SH-8.9 스캔-비의존 시장 레짐 폴백 데몬(owner 2026-07-22: "비어있으면 알아서 채워넣게 해야하는거
    아니야?"). market_context(코스피/코스닥 trend/vol/composite)의 유일 producer 는 여태 scan_orchestrator
    안에서만 호출돼, 스캔이 안 돈 동안(재기동 직후·야간) 계산할 데이터(index_history_cache_path 캐시에
    264봉 이상)가 이미 있어도 대시보드 "오늘의 판"이 구조적으로 빈칸이었다.

    이 데몬은 기동 즉시 1회 + 주기 재계산 — 저장된 지수 캐시만 읽는다(네트워크 fetch 0·스캔과 완전
    독립). ``refresh_market_context_cache_fallback`` 이 fingerprint 캐시로 무변경 재계산을 skip 하므로
    주기는 짧을 필요가 없다(지수는 일봉 — 하루 1회만 실제로 바뀜). 산출물은 surface_export 의 후보
    파일 market_context 가 비어 있을 때만 폴백으로 소비된다(후보 파일이 있으면 그쪽이 항상 우선).

    Fail-soft by construction: refresh_market_context_cache_fallback 은 절대 raise 하지 않는다(자체
    방어 — interpretation_brief 동형) + daemon 스레드라 trade tick 무접촉.
    env: ``MARKET_CONTEXT_FALLBACK_SEC``(기본 = market_context_builder.
    DEFAULT_MARKET_CONTEXT_FALLBACK_POLL_SEC — 캐시가 일봉이라 300s 로 충분, fingerprint 가 실질
    재계산을 걸러낸다).
    """

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        from trade.observe.market_context.market_context_builder import (
            DEFAULT_MARKET_CONTEXT_FALLBACK_POLL_SEC,
        )
        from trade.shared.paths import resolve_state_dir

        self._settings = settings
        self._stop = stop
        self._state_dir = resolve_state_dir(settings)
        self._period = max(
            1.0,
            settings.get_float(
                "MARKET_CONTEXT_FALLBACK_SEC", DEFAULT_MARKET_CONTEXT_FALLBACK_POLL_SEC
            ),
        )

    def _once(self) -> None:
        from trade.observe.market_context.market_context_builder import (
            refresh_market_context_cache_fallback,
        )

        refresh_market_context_cache_fallback(self._state_dir)

    def run(self) -> None:
        while not self._stop.is_set():
            self._once()
            self._stop.wait(self._period)


# S6-B2: 수동 워치리스트 요청 소비 주기 기본(초). env ``WATCHLIST_INTAKE_SEC`` 로 조정.
_DEFAULT_WATCHLIST_INTAKE_SEC = 15.0


class _WatchlistIntakeScheduler:
    """keyless discord 표면이 남긴 수동 워치 등록/제거 요청 마커를 주기 소비하는 데몬(S6-B2).

    Fail-soft by construction: :func:`consume_watchlist_requests` 는 절대 raise 하지 않으므로 여기서도
    trade-tick 스레드로 예외가 전파될 수 없다(daemon + never-raise 소비자). 매매 로직 무접촉(큐레이션만).
    """

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        from trade.shared.paths import resolve_state_dir

        self._stop = stop
        self._state_dir = resolve_state_dir(settings)
        self._period = max(1.0, settings.get_float("WATCHLIST_INTAKE_SEC", _DEFAULT_WATCHLIST_INTAKE_SEC))

    def run(self) -> None:
        from trade.infra.surface_intake import consume_watchlist_requests

        while not self._stop.is_set():
            consume_watchlist_requests(self._state_dir)  # never raises (best-effort side-channel)
            self._stop.wait(self._period)


# W7-1a: 시나리오 re-intake 패스 주기 기본(분). env ``REINTAKE_INTERVAL_MIN`` 로 조정.
_DEFAULT_REINTAKE_INTERVAL_MIN = 5.0


class _ReintakeThread:
    """당일 최신 후보 파일을 주기 재읽기해 큐 밖 후보를 멱등 재적재하는 데몬(W7-1a).

    시나리오 생성이 스캔 슬롯에만 묶여 ①재부팅 ②쿨다운 해제 ③큐 퇴출 후 재적재 기회가 다음 스캔까지
    0인 갭을 닫는다. 파일 좌표 재읽기만(네트워크 fetch 0·KIS/KRX 호출 0·주문 0·trade-inert). 큐 파일
    락(``scenario_queue.lock``) 기반이라 스캔 슬롯의 enqueue 와 동시성 안전.

    Fail-soft by construction: :func:`reintake_latest_candidate_file` 은 파일 부재/손상을 no-op 로 삼키고,
    그 밖의 어떤 예외도 여기서 잡아(trade-tick 스레드로 절대 전파 안 함) 로그만 남긴다. 기동 직후 1회 즉시
    실행(부팅 복구) 후 주기 반복 — 반복 실패는 최초 + 매 ``_FAILURE_REWARN_EVERY`` 회마다 warning(연속
    카운트 포함), 그 사이는 debug(지속 실패가 최초 1회 후 소실되지 않게).
    """

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        # ⚠️ 지연 import 금지(2026-07-21 부팅 데드락 실사고): 이 __init__ 은 부팅 시퀀스에서
        # 스캔 catch-up 스레드가 같은 모듈 트리(trade.entry.activation.*)를 import 하는 것과
        # 동시에 실행될 수 있다. 스레드 두 개가 겹치는 모듈 그래프를 교차 순서로 import 하면
        # _frozen_importlib 이 _DeadlockError 로 즉사한다(재시작 liveness 검사가 잡음).
        # 무거운 import 는 전부 모듈 상단(스레드 생성 전 = 단일 스레드 시점)에서 해소한다.
        from trade.shared.paths import DATA_OBSERVE_DIR, resolve_state_dir

        self._settings = settings
        self._stop = stop
        self._state_dir = resolve_state_dir(settings)
        self._observe_dir = settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR) or DATA_OBSERVE_DIR
        self._plan_sizing = load_shadow_sizing_context(settings)
        self._period = max(
            60.0,
            settings.get_float("REINTAKE_INTERVAL_MIN", _DEFAULT_REINTAKE_INTERVAL_MIN) * 60.0,
        )
        self._fail_count = 0

    def _run_once(self) -> None:
        from trade.entry.scenario_intake import reintake_latest_candidate_file
        from trade.entry.scenario_queue import ScenarioQueueStore
        from trade.shared.paths import scenario_queue_path

        try:
            now = datetime.now(_KST)
            store = ScenarioQueueStore(path=scenario_queue_path(self._state_dir))
            summary = reintake_latest_candidate_file(
                store,
                now=now,
                trading_date=now.strftime("%Y-%m-%d"),
                observe_dir=self._observe_dir,
                risk_budget_krw=self._plan_sizing.risk_budget_krw,
                account_equity=self._plan_sizing.account_equity,
            )
            log.info("reintake_pass", extra=summary)
            self._fail_count = 0
        except Exception as exc:  # re-intake must NEVER crash the trade tick (fail-soft)
            self._fail_count += 1
            _log_failsoft_failure(
                self._fail_count,
                warn_key="reintake_failed",
                debug_key="reintake_failed_again",
                error=exc,
            )

    def run(self) -> None:
        # 기동 직후 1회 즉시 실행(부팅 복구) → 이후 주기 반복(surface-export 스케줄러 동형).
        while not self._stop.is_set():
            self._run_once()
            self._stop.wait(self._period)


class _ScanScheduler:
    """In-process port of the restart_bot.sh scan scheduler (1-min tick, done markers).

    Fail-soft by construction: a scan raising is caught here (never propagates to the
    trade-tick thread), retried up to 3x/day then given up for the day. Durable done
    markers under ``<DATA_STATE_DIR>/scan_markers/`` make a restart never re-run a
    slot already completed today.
    """

    def __init__(
        self,
        settings: Settings,
        *,
        stop: threading.Event,
        alert: Callable[[str], object] | None = None,
    ) -> None:
        self._settings = settings
        self._stop = stop
        self._alert = alert
        from trade.shared.paths import resolve_state_dir, scan_markers_dir, scan_requests_dir

        state_root = resolve_state_dir(settings)
        self._state_root = state_root
        self._marker_dir = scan_markers_dir(state_root)
        self._marker_dir.mkdir(parents=True, exist_ok=True)
        self._tries: dict[str, int] = {}
        # S6-B2: keyless discord 표면이 남긴 on-demand 스캔 요청 마커(러너=키 보유 프로세스가 집행).
        self._scan_request_dir = scan_requests_dir(state_root)
        self._wait = self._stop.wait
        self._critical_failures: list[float] = []
        self._critical_halted = False
        self._last_cleanup_day = ""

    # -- marker helpers ---------------------------------------------------------
    def _done_marker(self, key: str, today: str) -> Path:
        return self._marker_dir / f"scan.{key}.{today}.done"

    def _cleanup_old_markers(self, today: str) -> None:
        for f in self._marker_dir.glob("scan.*.done"):
            parts = f.name.split(".")
            # scan.<key>.<YYYYMMDD>.done
            if len(parts) >= 4 and parts[-2] != today:
                with contextlib.suppress(OSError):
                    f.unlink()

    # -- one slot ---------------------------------------------------------------
    def _maybe_scan(self, key: str, mode: str, start: int, expiry: int, now: datetime) -> bool:
        """Return True iff a scan was TRIGGERED this call (so the caller stops for this minute)."""
        today = now.strftime("%Y%m%d")
        now_hm = now.hour * 100 + now.minute
        done = self._done_marker(key, today)
        if done.exists():
            return False
        # Gave up this run after _MAX_SCAN_TRIES transient failures: block re-triggering for THIS
        # process only (in-memory), but note NO done-marker was written — a restart re-tries once the
        # cause is fixed. A recoverable failure (missing KRX creds, KRX connection reset) must never
        # permanently lock the slot for the day.
        if self._tries.get(key, 0) >= _MAX_SCAN_TRIES:
            return False
        if now_hm < start:
            return False
        if now_hm > expiry:  # window elapsed -> mark done, never burst a backlog scan
            done.touch()
            log.info("scan_slot_window_elapsed", extra={"slot": key, "window": f"{start}-{expiry}"})
            return False
        log.info("scan_slot_trigger", extra={"slot": key, "mode": mode})
        try:
            self._run_scan(mode)
        except Exception as exc:  # a scan failure must NEVER crash the trade tick (fail-soft)
            n = self._tries.get(key, 0) + 1
            self._tries[key] = n
            log.error("scan_slot_failed", extra={"slot": key, "try": n, "error": repr(exc)})
            if n >= _MAX_SCAN_TRIES:
                # NO done-marker on give-up: it is in-memory only so a process restart re-tries.
                # A recoverable cause (missing KRX creds, KRX reset) must not skip the slot all day.
                log.critical(
                    "scan_slot_gave_up",
                    extra={"slot": key, "tries": n, "detail": "no done-marker; restart re-tries"},
                )
                if self._alert is not None:
                    try:
                        self._alert(
                            f"스캔 중단: {key} 슬롯이 {n}회 연속 실패해 "
                            "이 프로세스에서 포기했습니다. 완료 마커는 없으며 "
                            f"원인={type(exc).__name__}. 원인 수정 후 재시작하면 재시도합니다."
                        )
                    except Exception as alert_exc:
                        log.error(
                            "scan_slot_alert_failed",
                            extra={"slot": key, "error": type(alert_exc).__name__},
                        )
            return True
        done.touch()
        self._tries.pop(key, None)
        log.info("scan_slot_done", extra={"slot": key})
        return True

    def _run_scan(self, mode: str) -> None:
        # Lazy import: keep the heavy scanner graph out of the runner's default import path
        # (and out of the trade-tick thread). Same trade settings -> same DATA_STATE_DIR.
        from trade.infra.scan_runner import (
            _install_scan_net_timeout,
            execute_live_scan,
            execute_measurement_scan,
            resolve_runnable_scan_profile,
        )

        # The in-process scan path (single trade daemon) needs the same per-request net timeout the
        # standalone CLI main() installs — otherwise pykrx KRX calls (issued with timeout=None) can
        # hang the scan thread indefinitely (2026-06-08: 73-min RS provider hang). Idempotent; safe
        # in the headless runner (no requests-based long-poll in the trade core — only pykrx here).
        _install_scan_net_timeout()

        if mode == "MEASUREMENT":
            execute_measurement_scan(self._settings, market="KR", top_n=30)
            return
        profile = resolve_runnable_scan_profile(mode)
        execute_live_scan(
            self._settings,
            profile=profile,
            top_n=self._settings.get_int("SCAN_TOP_N", 60),
            capture_rejects=True,  # durable reject jsonl (Track2 forward-verdict data)
        )

    # -- on-demand scan requests (S6-B2 keyless-surface → runner) ----------------
    def _drain_scan_requests(self) -> None:
        """keyless 표면의 on-demand /scan 요청 마커를 fail-soft 로 소비해 라이브 스캔 집행."""
        from trade.infra.surface_requests import consume_requests

        consume_requests(self._scan_request_dir, self._handle_scan_request)

    def _handle_scan_request(self, payload: dict) -> None:
        from trade.infra.scan_runner import (
            _install_scan_net_timeout,
            execute_live_scan,
            resolve_runnable_scan_profile,
        )

        _install_scan_net_timeout()  # same net-timeout guard as the scheduled path (in-process)
        mode = (str(payload.get("mode") or "") or "PREMARKET").strip().upper()
        market = (str(payload.get("market") or "") or "KR").strip().upper()
        profile = resolve_runnable_scan_profile(mode)
        log.info("scan_request_trigger", extra={"market": market, "mode": mode})
        # capture_rejects=False: on-demand /scan 은 스케줄 스캔과 달리 Track2 reject cohort 를 오염시키지
        # 않는다(discord in-process 라이브 스캔과 동일 규율 — scan.py:_run_live_scan 승계).
        execute_live_scan(
            self._settings,
            market=market,
            profile=profile,
            top_n=self._settings.get_int("SCAN_TOP_N", 60),
            capture_rejects=False,
        )

    # -- daemon loop ------------------------------------------------------------
    def _component_status(self, status: str) -> None:
        try:
            from trade.infra.runtime.runtime_manifest import update_runtime_component

            update_runtime_component(
                self._state_root, pid=os.getpid(), component="scan", status=status
            )
        except Exception as exc:
            log.error("scanner_component_status_failed", extra={"error": repr(exc)})

    def _run_cycle(self) -> None:
        now = datetime.now(_KST)
        today = now.strftime("%Y%m%d")
        if today != self._last_cleanup_day:
            self._cleanup_old_markers(today)
            self._last_cleanup_day = today
        self._drain_scan_requests()
        if now.weekday() <= 4:
            for key, mode, start, expiry in _SCAN_SLOTS:
                if self._stop.is_set():
                    break
                if self._maybe_scan(key, mode, start, expiry, now):
                    break
        self._wait(60.0)

    def run(self) -> None:
        recovered = False
        while not self._stop.is_set():
            try:
                self._run_cycle()
                if recovered:
                    self._component_status("running")
                    recovered = False
                self._critical_failures.clear()
            except Exception as exc:
                now_mono = time.monotonic()
                cutoff = now_mono - _SCANNER_THREAD_RESTART_WINDOW_SEC
                self._critical_failures = [t for t in self._critical_failures if t >= cutoff]
                self._critical_failures.append(now_mono)
                count = len(self._critical_failures)
                if count >= _MAX_SCANNER_THREAD_RESTARTS:
                    self._critical_halted = True
                    self._component_status("halted")
                    log.critical(
                        "scanner_thread_halted",
                        extra={"failures": count, "error": repr(exc)},
                    )
                    return
                recovered = True
                self._component_status("recovering")
                delay = min(2.0 ** (count - 1), 60.0)
                log.error(
                    "scanner_thread_restarting",
                    extra={"failures": count, "backoff_sec": delay, "error": repr(exc)},
                )
                self._wait(delay)


def _run_shadow(env_file: str) -> None:
    """One supervised run of the read-only observe (shadow) loop. Re-boots on each restart."""
    from trade.infra.runtime import observe_loop
    observe_loop.main(["--env-file", env_file, "--log-json"])


def _run_live(env_file: str) -> None:
    """Run the order-capable loop (already internally supervised via run_supervised_order_loop)."""
    from trade.infra.runtime import order_loop
    order_loop.main(["--env-file", env_file, "--log-json"])


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="trade.infra.runner",
        description="Single trade-process daemon (shadow|live via TRADE_MODE) + in-process scan.",
    )
    parser.add_argument("--env-file", required=True, help="Path to the trade env file")
    parser.add_argument(
        "--no-scan", action="store_true",
        help="Do NOT start the in-process scan scheduler (trade tick only).",
    )
    parser.add_argument(
        "--dry-dispatch", action="store_true",
        help="Boot + resolve mode + start scan, then exit WITHOUT running the trade loop "
        "(boot smoke; no orders, no network loop).",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    args = _parse_args(argv)
    settings = load_env(args.env_file)
    try:
        TraderEnvGuard.check(settings)  # boot guard FIRST — fail-closed
        reject_legacy_shared_dirs(settings)  # D5: SHARED_* env 폐기 — fail-loud
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)
    configure_logging(
        level=settings.get("LOG_LEVEL", "INFO") or "INFO",
        json_output=settings.get_bool("LOG_JSON", True),
    )

    mode = (settings.get("TRADE_MODE", "shadow") or "shadow").strip().lower()
    if mode not in ("shadow", "live"):
        log.critical("TRADE_MODE must be 'shadow' or 'live'; got %r", mode)
        sys.exit(1)
    log.info("runner_boot", extra={"mode": mode, "scan": not args.no_scan})

    stop = threading.Event()
    scan_thread: threading.Thread | None = None
    if not args.no_scan:
        _prepare_scan_dependencies(settings)

    # S6-A(D4): surface export daemon (shadow/live 공통) — durable 소스에서 표면 스냅샷을 주기 export.
    # Fail-soft: export 스레드의 어떤 실패도 trade tick 을 차단하지 않는다(자체 try/except + daemon).
    surface_exporter = _SurfaceExportScheduler(settings, stop=stop)
    surface_thread = threading.Thread(
        target=surface_exporter.run, name="surface-export", daemon=True
    )
    surface_thread.start()

    # SH-8.9: 스캔-비의존 시장 레짐 폴백 데몬 — 저장된 지수 캐시만으로(네트워크 0) "오늘의 판"을
    # 채운다. 항상 켠다(로컬 파일 재계산뿐이라 비용 0 — 해석 브리핑처럼 opt-out env 불필요).
    market_context_fallback = _MarketContextFallbackScheduler(settings, stop=stop)
    threading.Thread(
        target=market_context_fallback.run, name="market-context-fallback", daemon=True
    ).start()

    # 해석 브리핑 데몬(owner 2026-07-19) — 로컬 LLM Advisor(표시 전용·fingerprint 캐시·fail-soft).
    if settings.get_bool("INTERPRETATION_BRIEF_ENABLED", True):
        interpreter = _InterpretationScheduler(settings, stop=stop)
        threading.Thread(target=interpreter.run, name="interpretation", daemon=True).start()

    # S6-B2: keyless 표면의 수동 워치리스트 등록/제거 요청 마커 소비 데몬(fail-soft·큐레이션만·매매 무접촉).
    watch_intake = _WatchlistIntakeScheduler(settings, stop=stop)
    watch_intake_thread = threading.Thread(
        target=watch_intake.run, name="watchlist-intake", daemon=True
    )
    watch_intake_thread.start()

    # W7-1a: 시나리오 re-intake 데몬(prior-first 기본 ON·opt-out only). 당일 최신 후보 파일을 주기 재읽기해
    # 큐 밖 후보를 멱등 재적재 — 재부팅/쿨다운해제/큐퇴출 후 재적재 기회 갭을 닫는다(네트워크 0·주문 0).
    if settings.get_bool("REINTAKE_ENABLED", True):
        reintake = _ReintakeThread(settings, stop=stop)
        reintake_thread = threading.Thread(target=reintake.run, name="reintake", daemon=True)
        reintake_thread.start()

    if args.dry_dispatch:
        log.info("runner_dry_dispatch", extra={"mode": mode})
        stop.set()
        return

    # supervise() re-raises KeyboardInterrupt/SystemExit (operator stop / boot guard) so a
    # Ctrl-C or a guard sys.exit propagates cleanly; only genuine crashes restart.
    from surface.telegram.notifier import BackgroundNotifier, TelegramNotifier

    from trade.infra.notify import make_alert_sink
    from trade.infra.runtime.observe_loop import _ALERT_LOG_NAME
    from trade.infra.runtime.run_mode import RunMode, resolve_partition
    from trade.infra.runtime.supervisor import supervise
    from trade.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR

    run_mode = RunMode.COUNTERFACTUAL if mode == "shadow" else RunMode.LIVE
    partition = resolve_partition(
        run_mode,
        state_root=settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR,
        log_root=settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR,
    )
    from trade.infra.delivery_receipt import make_delivery_receipt_sink

    notifier = BackgroundNotifier(
        TelegramNotifier.from_settings(settings, timeout=4.0),
        receipt=make_delivery_receipt_sink(
            partition.log_dir / "telegram_delivery_receipts.jsonl"
        ),
    )
    alert = make_alert_sink(
        durable_log=partition.log_dir / _ALERT_LOG_NAME,
        notify=notifier.send,
        logger=log,
    )

    # 스캔러는 3회 give-up을 운영자 알림으로 올려야 한다. 알림 sink 조립 전에
    # 스레드를 먼저 띄우면 부팅 직후 실패가 로그에만 남는 race가 생긴다.
    if not args.no_scan:
        scheduler = _ScanScheduler(settings, stop=stop, alert=alert)
        scan_thread = threading.Thread(target=scheduler.run, name="scan", daemon=True)
        scan_thread.start()

    from trade.infra.runtime.runtime_manifest import (
        mark_runtime_stopped,
        process_started_at_utc,
        write_runtime_running,
    )
    from trade.shared.paths import resolve_state_dir
    from trade.shared.utils.time_utils import utc_now_iso

    expected_threads = ["surface-export", "watchlist-intake"]
    if not args.no_scan:
        expected_threads.append("scan")
    if settings.get_bool("INTERPRETATION_BRIEF_ENABLED", True):
        expected_threads.append("interpretation")
    if settings.get_bool("REINTAKE_ENABLED", True):
        expected_threads.append("reintake")
    boot_id = uuid.uuid4().hex
    process_started_at = process_started_at_utc(os.getpid()) or utc_now_iso()
    manifest_started_at = utc_now_iso()
    state_root = resolve_state_dir(settings)
    write_runtime_running(
        state_root,
        mode=mode,
        boot_id=boot_id,
        pid=os.getpid(),
        process_started_at_utc=process_started_at,
        expected_loops=(("observe",) if mode == "shadow" else ("order",)),
        expected_threads=tuple(expected_threads),
        now_utc=manifest_started_at,
    )

    clean_exit = False
    try:
        if mode == "shadow":
            report = supervise(lambda: _run_shadow(args.env_file), alert=alert)
        else:
            # order_loop.main is already supervised internally; the outer supervise only adds a
            # top-level restart if main() itself (boot) crashes with a non-guard exception.
            report = supervise(lambda: _run_live(args.env_file), alert=alert)
        log.info(
            "runner_supervisor_exit",
            extra={
                "mode": mode,
                "runs": report.runs,
                "crashes": report.crashes,
                "halted": report.halted,
                "halt_reason": report.halt_reason,
            },
        )
        clean_exit = not report.halted
    except (KeyboardInterrupt, SystemExit):
        clean_exit = True
        raise
    finally:
        notifier.flush(10.0)
        stop.set()  # signal the scan thread to wind down (daemon; process exit also reaps it)
        if clean_exit:
            mark_runtime_stopped(state_root, boot_id=boot_id)


if __name__ == "__main__":
    main()
