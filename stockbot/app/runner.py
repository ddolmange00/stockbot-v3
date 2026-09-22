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
scenario-queue handoff needs no cross-process file coordination. ONE exception: the US slot
(21:00 KST, ``US_PREMARKET``) executes ``stockbot.app.us_scan_runner`` as a CHILD PROCESS so the
full-universe yfinance bulk never lands in the trade process memory; the runner verifies the child
actually rewrote its candidate file before recording the slot done.

Boot guard (TraderEnvGuard) runs FIRST and fail-closes the process on a bad env.

세션 인지 절전(owner 2026-08-01): 이 프로세스의 데몬들은 ``trade.infra.runtime.idle_policy`` 의 국면
판정으로 **주기만** 조절한다 — 장이 닫혀 시세가 고정된 동안 같은 일을 초 단위로 반복하지 않게
(표면 export 10s→60s · 해석 브리핑은 KR·US 둘 다 닫힌 국면에서만 로컬 LLM 재생성 보류). 기능·산출물
제거는 0이고, 스캔 슬롯 스케줄러와 워치 요청 소비는 절전 대상이 아니다(각각 평일 게이트·조작 반응성).
"""
from __future__ import annotations

import argparse
import contextlib
import os
import re
import sys
import threading
import time
import uuid
from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta
from datetime import time as dt_time
from pathlib import Path

from stockbot.app.runtime.idle_policy import (
    IdleModeLogger,
    IdlePlan,
    load_idle_policy,
    xkrx_calendar_or_none,
)
from stockbot.app.runtime.shadow_lifecycle import load_shadow_sizing_context
from stockbot.markets.kr.calendar.market_session import (
    KR_CONTINUOUS_OPEN,  # 09:00 정규장 — 슬롯 계약의 SSOT
)
from stockbot.markets.kr.calendar.market_session import KST as _KST  # O-6: 리터럴 재선언 금지(SSOT)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import (
    Settings,
    TraderEnvGuard,
    load_env,
    reject_legacy_shared_dirs,
)
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.process_probe import repo_python, run_without_console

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

# KST auto-scan slots — 이 표가 스케줄 스캔의 유일 SSOT 다(구 restart_bot.sh 의 bash 스케줄러는
# in-process 로 흡수돼 슬롯 표를 더 이상 갖고 있지 않다 — restart_bot.sh 는 안내 문구만 출력한다).
# (key, mode, start_HHMM, expiry_HHMM).
# Window = [start, expiry]; expiry is the LATEST START (a scan triggered inside the window runs to
# completion). intraday windows are short (skip if late); measurement is EOD (trade-irrelevant). mode
# is the slot-mode label routed by _run_scan: PREMARKET/INTRADAY_UPDATE -> execute_live_scan
# (profile 은 _SCAN_PROFILE_MODE 로 legacy 라벨을 거쳐 해소), MEASUREMENT -> execute_measurement_scan,
# US_PREMARKET -> 자식 프로세스, PREMARKET_CATCHUP -> 공시·마스터 신선화, WEEKLY_REVIEW -> 주간 회고.
# 슬롯 모드 → resolve_runnable_scan_profile 이 아는 legacy 라벨. 표의 라벨은 **역할**을 말하고
# (INTRADAY_UPDATE = 감시 갱신), profile 은 데이터 능력을 말한다 — 둘을 한 문자열로 묶으면
# 역할을 바꿀 때마다 profile 매핑이 조용히 CLOSE_REVIEW 로 떨어진다(resolve 의 기본값).
_SCAN_PROFILE_MODE: dict[str, str] = {"INTRADAY_UPDATE": "INTRADAY"}
# STR-13: 시나리오 큐에 **신규 키를 적재하지 않는** 슬롯 모드(기존 시나리오 갱신·rescue 전용).
_UPDATE_ONLY_SCAN_MODES: frozenset[str] = frozenset({"INTRADAY_UPDATE"})
# 주말(일요일)에만 도는 슬롯 모드. 평일 게이트와 상호배타다(_run_cycle).
_WEEKEND_SCAN_MODES: frozenset[str] = frozenset({"WEEKLY_REVIEW"})
# 08:30 catch-up 이 강제 갱신하는 desk refresh 축(공시·뉴스·실적·보유 이벤트).
# 이름은 refresh_desk_market_data._SOURCE_CADENCE_SECONDS 키와 같아야 한다(미등록 = fail-loud).
_CATCHUP_REFRESH_SOURCES: tuple[str, ...] = (
    "kr_earnings", "kr_market_news", "watchlist_news", "holding_events",
)
# 스캔 뒤 Shadow 승인 매니페스트를 다시 발행해야 하는 모드(큐 레코드가 새 scenario_id 를 얻는 모드).
# INTRADAY_UPDATE 도 포함된다 — 신규 키는 막아도 **기존 키의 좌표·revision 은 갱신**되므로
# 그 시나리오를 승인하던 매니페스트가 낡는다.
_MANIFEST_REPUBLISH_SCAN_MODES: frozenset[str] = frozenset({"PREMARKET", "INTRADAY_UPDATE"})


def _hhmm(clock: dt_time) -> int:
    """KST ``time`` → 슬롯 표기 HHMM 정수(리터럴 시각 재선언 금지 — market_session SSOT 결합용)."""
    return clock.hour * 100 + clock.minute


def _hhmm_minus_minutes(hhmm: int, minutes: int) -> int:
    """HHMM 에서 ``minutes`` 를 뺀 HHMM. 자정을 넘기면 계약 위반이라 raise(조용한 wrap 금지)."""
    total = (hhmm // 100) * 60 + (hhmm % 100) - minutes
    if total < 0:
        raise ValueError(f"{hhmm} - {minutes}min underflows midnight")
    return (total // 60) * 100 + total % 60


# ── PREMARKET 슬롯의 "개장 전 완료" 계약 (S10-e, 2026-09-05) ────────────────────────────────
# 결함: PREMARKET 후보 파일의 ``created_at_utc`` 는 스캔이 **끝난** 시각이다. 늦게 시작한 슬롯이
# 개장(09:00)을 넘겨 끝나면 그 파일은 측정에서 정당하게 제외된다(tag_verdict.load_candidate_tags
# → verdict_runner._is_premarket_eod_eligible: created < 09:00 KST 인 파일만 same-day forward 가
# look-ahead-clean). 실측: 9/3 09:39 · 9/4 09:13 에 생성된 두 PREMARKET 파일(후보 193건 포함)이
# 그래서 통째로 표본 밖이었다 — 러너는 매일 돌았는데 장전 측정 표본만 축적되지 않았다(S10-e 근본).
# 게이트 완화·PIT 재각인(전일 종가로 소급)은 **기각**한다: 가격 축은 완료봉 계약이라 시각과 무관
# 하지만(kis_krx_fallback.py:269 — 오늘 봉 상시 제외), 선정 입력 중 스캔 **시계**로 도는 축이 있다
# — 뉴스 provider 는 전 라이브 profile 에서 ``news_now = now_iso`` 로 조회하고, 거래정지/관리종목
# status 는 scout 통과분에 KIS inquire-price 를 그 시각에 건다(둘 다 scan_orchestration.py).
# 스캔이 09:00 을 넘기면 09:00~09:14 의 뉴스·정지 사실이 후보 선정에 들어간다 → "개장 후 정보 0"을
# 증명할 수 없으므로 라벨·PIT 만 고치는 것은 날조다.
# 실측 소요(9/4 러너 로그 scan_slot_trigger→scan_slot_done, KST): 장전 32m23s·44m17s ·
# orb0906 41m57s · intraday1 43m11s · intraday2 50m51s.
# 수리: PREMARKET 라벨 산출은 **개장 전에 끝날 수 있을 때만 시작한다** — 장전 슬롯의 최종 시작
# 시각(=expiry)을 09:00 빼기 예산으로 묶는다. 늦은 부팅(08:11 이후)은 PREMARKET 을 만들지 않고
# 장중 감시 슬롯이 그날을 소유한다(사실과 어긋난 라벨 파일을 만드는 것보다 정직하다).
_KR_OPEN_HHMM = _hhmm(KR_CONTINUOUS_OPEN)          # 900 — market_session SSOT(리터럴 금지)
# 예산 = 9/4 장전 profile 최장 소요 44m17s + 약 13% 마진. 더 키우면(>60분) 07:00 주 스캔과 08:30
# catch-up 사이가 성립하지 않고, 줄이면 개장을 넘긴 파일이 다시 생긴다(양방향 실패 비대칭:
# 넘긴 파일 = 측정 표본 손실 + 개장 후 정보 혼입, 슬롯 스킵 = 그날 장전 라벨 1건 손실).
_PREMARKET_SCAN_BUDGET_MIN = 50
_PREMARKET_LATEST_START_HHMM = _hhmm_minus_minutes(_KR_OPEN_HHMM, _PREMARKET_SCAN_BUDGET_MIN)
# STR-13(`STRATEGY.md` §12): 장전 catch-up 은 개장 30분 전(08:30)에 시작한다. 후보를 만들지
# 않으므로(공시·마스터 신선화만) 장전 예산 계약의 적용을 받지 않는다.
# 만료를 시작 시각과 같게 두면 창이 1분이라 그 분에 tick 이 다른 슬롯을 물었거나 폴 간격이
# 어긋난 날은 catch-up 이 **영영 안 돈다**(하루치 lease 소비자라 그날 공시 신선화 0). 개장 10분
# 전까지 20분 창을 준다 — 이 슬롯은 후보 라벨을 만들지 않으므로 개장 근접이 측정을 오염시키지
# 않는다(PREMARKET 슬롯의 개장 전 완료 계약과 무간섭).
_KR_CATCHUP_LEAD_MIN = 30
_KR_CATCHUP_LATEST_LEAD_MIN = 10
_CATCHUP_START_HHMM = _hhmm_minus_minutes(_KR_OPEN_HHMM, _KR_CATCHUP_LEAD_MIN)
_CATCHUP_LATEST_START_HHMM = _hhmm_minus_minutes(_KR_OPEN_HHMM, _KR_CATCHUP_LATEST_LEAD_MIN)

_SCAN_SLOTS: tuple[tuple[str, str, int, int], ...] = (
    # KR 주 스캔 07:00(STRATEGY.md §12 일과표 · STR-13). 구 06:30 + 08:00 두 장전 슬롯을 **하나로**
    # 합친 자리다: 07:00 이면 미국 현물 마감(05:00 KST)과 전일 국장 종가가 모두 확정돼 스캔 입력이
    # 갖춰지고, 50분 예산(아래 _PREMARKET_LATEST_START_HHMM)을 써도 개장 전에 끝난다.
    # 늦은 부팅(08:11 이후)은 이 슬롯을 만들지 않는다 — 개장을 넘길 PREMARKET 라벨 파일은
    # 측정 표본에서 정당하게 제외되고 개장 후 정보가 후보 선정에 섞인다(S10-e 근본, 아래 절).
    ("premarket", "PREMARKET", 700, _PREMARKET_LATEST_START_HHMM),
    # 08:30 catch-up — **후보를 다시 만들지 않는다**(§12 "공시·마스터 신선화"). 07시 이후 장전
    # 공시·뉴스와 그날자 종목 마스터만 새로 받아 07:00 산출 위에 덮는다. 전체 스캔이 아닌 이유는
    # 시간이다: 장전 스캔 실측 소요가 32~44분이라 08:30 에 시작하면 개장을 넘긴다(위 S10-e).
    # 창은 [08:30, 08:50] — 08:30 정시가 §12 의 시작 규정이고 만료는 tick 어긋남을 흡수한다
    # (위 _KR_CATCHUP_LATEST_LEAD_MIN). 후보·큐는 07:00 산출이 이미 소유한다.
    ("premarket_catchup", "PREMARKET_CATCHUP", _CATCHUP_START_HHMM, _CATCHUP_LATEST_START_HHMM),
    # 장중 3슬롯 = **감시**다. §12: "신규 후보 추가가 아니라 기존 시나리오 갱신·rescue".
    # INTRADAY_UPDATE 모드는 후보 파일·거절 원장·표면 산출을 그대로 내되 시나리오 큐에는
    # 이미 활성인 키만 갱신한다(_UPDATE_ONLY_SCAN_MODES → execute_live_scan enqueue_update_only).
    ("orb0906", "INTRADAY_UPDATE", 906, 1000),
    ("intraday1", "INTRADAY_UPDATE", 1000, 1130),
    ("intraday2", "INTRADAY_UPDATE", 1130, 1520),
    # US 주 스캔(owner 2026-09-15 "스캔은 러너로 이관" · STRATEGY.md §12 "21:00 US 주 스캔").
    # 21:00 KST = 07:00(EST)/08:00(EDT) ET = 항상 PRE 국면이라 스캔의 KIS 분봉 호출이 0 이다
    # (stockbot/strategies/us_scan.py 의 load_intraday 는 REGULAR 에서만 불린다).
    # **measurement 앞에 둔다**: 표 순서 = 우선순위이고 measurement 창(1610-2359)이 그날 아직
    # 안 끝났으면 21:00 tick 을 먼저 가져가 US 슬롯의 정시성이 깨진다(_run_cycle 은 한 tick 에
    # 한 슬롯만 트리거하고 break 한다).
    # 만료 2145 = 워커의 러너-OFF 폴백 개시 시각(scripts/ops/stock_analysis_worker.py
    # _US_PREMARKET_FALLBACK_KST_HHMM)과 같은 값 — 창이 닫힌 뒤에만 폴백이 열려 이중 실행이 없다.
    ("us_premarket", "US_PREMARKET", 2100, 2145),
    ("measurement", "MEASUREMENT", 1610, 2359),
    # 일요일 10:00 주간 회고(STRATEGY.md §12·§13 · STR-8). **평일 슬롯이 아니다** —
    # _run_cycle 의 요일 게이트가 이 모드만 일요일에 열고 나머지를 닫는다. 창이 2시간인 것은
    # 주말 재기동(전원·업데이트)에 관대하기 위해서다: 회고는 장 시각 계약이 없고, 놓치면
    # 그 주 회고가 통째로 비므로 1분 창으로 조일 이유가 없다.
    ("weekly_review", "WEEKLY_REVIEW", 1000, 1200),
)
# 날짜 붙은 영수증/마커의 보존 일수(U-D). 마커의 유일한 역할은 "그 날짜에 이미 돌았다"는 멱등
# 판정이라 지난 날짜는 무용하지만, US 마커의 날짜는 **ET 거래일**이라 KST 오늘보다 뒤처진다
# (금요일 세션을 월요일 새벽 KST 에 참조 = 3일, 연휴면 5일) — 그 최대 skew 에 마진을 얹은 값.
_DATED_MARKER_RETENTION_DAYS = 14
# ``...<YYYY-MM-DD>...`` / ``...<YYYYMMDD>...`` 토큰(슬롯 라벨 ``.1000.`` 같은 4자리와 구분).
_DATED_MARKER_RE = re.compile(r"(?<!\d)(\d{4})-?(\d{2})-?(\d{2})(?!\d)")


def _prune_dated_files(
    directory: Path, patterns: tuple[str, ...], *, cutoff: date
) -> int:
    """``directory`` 의 ``patterns`` 중 파일명 날짜가 ``cutoff`` 보다 오래된 것을 지운다(삭제 수 반환).

    날짜를 못 읽는 파일은 **건드리지 않는다**(모르는 파일을 지우지 않는다). 디렉토리 부재·권한
    실패는 no-op — 청소는 관측 위생이지 매매 경로가 아니다.
    """
    removed = 0
    try:
        for pattern in patterns:
            for path in directory.glob(pattern):
                match = _DATED_MARKER_RE.search(path.name)
                if match is None:
                    continue
                try:
                    stamp = date(int(match[1]), int(match[2]), int(match[3]))
                except ValueError:
                    continue
                if stamp < cutoff:
                    with contextlib.suppress(OSError):
                        path.unlink()
                        removed += 1
    except OSError:
        return removed
    return removed


_MAX_SCAN_TRIES = 3
# ── US 주 스캔 슬롯의 실행 격리 상수 ────────────────────────────────────────────────────────
# 슬롯 표의 mode 라벨 중 **US one-shot 자식 프로세스**로 집행되는 것(KR 은 in-process).
_US_SCAN_MODES: frozenset[str] = frozenset({"US_PREMARKET"})
_REPO_ROOT = Path(__file__).resolve().parents[2]
# 자식 스캔 상한(초). 실측 11분31초(2026-09-14 INTRADAY 패스: pit_cutoff→us_scan done)에 여유를
# 얹은 값 — 초과하면 TimeoutExpired 가 슬롯의 기존 재시도(3회)·give-up 알림 경로로 흐른다.
_US_SCAN_SUBPROCESS_TIMEOUT_SEC = 2400.0
# 산출 mtime 대조의 파일시스템 시각 해상도 여유(초). 이 창 안에서 stale 파일이 통과하려면 슬롯
# 시작 2초 전에 쓰였어야 하는데, 그 시각엔 어떤 스캔도 돌고 있지 않다.
_US_SCAN_MTIME_TOLERANCE_SEC = 2.0
_MAX_SCANNER_THREAD_RESTARTS = 5
_SCANNER_THREAD_RESTART_WINDOW_SEC = 300.0

# S6-A(D4): 표면 export 데몬 주기 기본(초). env ``SURFACE_EXPORT_SEC`` 로 조정.
_DEFAULT_SURFACE_EXPORT_SEC = 10.0

# ── 세션 인지 절전(owner 2026-08-01, idle_policy) 데몬 주기 ──────────────────────────────────
# 장이 닫혀 있는 동안 **주기만** 늘린다(기능 제거 0 — 산출물은 계속 나가고 마지막 값이 유지된다).
# 표면 export 절전 주기: 표면 liveness 판정 임계(surface_export._HEARTBEAT_ALIVE_MAX_AGE_SEC = 90s)
# 보다 짧게 잡아, 절전 중에도 대시보드가 봇을 '죽음'으로 오판하지 않게 한다.
_IDLE_SURFACE_EXPORT_SEC = 60.0
# 해석 브리핑 절전 폴 주기. 이 국면(KR·US 모두 닫힘)에서는 재생성 자체를 건너뛰므로(마지막 브리핑
# 유지) 폴은 경계 감지용이며, 경계가 가까우면 idle_policy 가 이 값을 그때까지로 단축한다.
_IDLE_INTERPRETATION_SEC = 300.0


def _resolve_equity_curve_paths(settings: Settings) -> tuple[Path, Path, str] | None:
    """KP-2 자본곡선 기록 좌표 (shadow_book 경로, 원장 경로, 모드). shadow 모드가 아니면 None.

    이 producer 의 소스는 **ShadowBook**(counterfactual 파티션)이다. live 모드의 회계는
    RuntimeStateStore 소관이라 소스 자체가 달라 여기서 기록하지 않는다 — live 자본곡선은 별도
    producer 가 필요하며 아직 없다(KP-2 범위 밖·미구현). 파티션은 observe 루프가 boot 하는 것과
    같은 ``RunMode.COUNTERFACTUAL``(observe_loop.main) 이고, learning 루트는 표면·소비자와 같은
    env 해석 SSOT(``resolve_learning_dir``)를 쓴다.
    """
    from stockbot.app.runtime.run_mode import RunMode, resolve_partition
    from stockbot.shared.paths import (
        DATA_LEDGER_DIR,
        DATA_STATE_DIR,
        equity_curve_path,
        resolve_learning_dir,
        shadow_book_path,
    )

    if (settings.get("TRADE_MODE", "shadow") or "shadow").strip().lower() != "shadow":
        return None
    partition = resolve_partition(
        RunMode.COUNTERFACTUAL,
        state_root=settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR,
        log_root=settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR,
    )
    mode = RunMode.COUNTERFACTUAL.value
    return (
        shadow_book_path(partition.log_dir),
        equity_curve_path(resolve_learning_dir(settings), mode=mode),
        mode,
    )


def _resolve_core_rebalance_paths(settings: Settings) -> tuple[Path, Path, Path, Path, str] | None:
    """KP-3d core 리밸런스 좌표 (ledger 루트, shadow_book, state 루트, 마커 디렉토리, 모드).

    자본곡선과 **같은 파티션**(counterfactual)을 쓴다 — core 체결 원장·목표 원장·shadow book 이 전부
    ``<DATA_LEDGER_DIR>/<mode>/`` 에 있어야 대조가 성립하기 때문이다. shadow 모드가 아니면 None
    (live 파티션의 회계 소스는 RuntimeStateStore 라 이 집행기의 입력 계약과 다르다).

    마커 디렉토리는 스캔 슬롯과 같은 ``scan_markers_dir`` 다 — "그날 이미 끝난 일을 재기동해도 다시
    하지 않는다"는 규약이 두 곳으로 갈리지 않게(``_ScanScheduler._done_marker`` 형제).
    """
    from stockbot.app.runtime.run_mode import RunMode, resolve_partition
    from stockbot.shared.paths import (
        DATA_LEDGER_DIR,
        DATA_STATE_DIR,
        resolve_state_dir,
        scan_markers_dir,
        shadow_book_path,
    )

    if (settings.get("TRADE_MODE", "shadow") or "shadow").strip().lower() != "shadow":
        return None
    ledger_root = Path(settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR)
    partition = resolve_partition(
        RunMode.COUNTERFACTUAL,
        state_root=settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR,
        log_root=ledger_root,
    )
    state_root = resolve_state_dir(settings)
    return (
        ledger_root,
        shadow_book_path(partition.log_dir),
        state_root,
        scan_markers_dir(state_root),
        RunMode.COUNTERFACTUAL.value,
    )


def _shadow_nominal_equity_or_none(settings: Settings) -> float | None:
    """자본곡선의 명목자본(분모) — shadow 사이징 SSOT. 실패 = None(행을 만들지 않는다·날조 금지)."""
    try:
        equity = load_shadow_sizing_context(settings).account_equity
    except Exception as exc:
        log.warning("equity_curve_base_unavailable", extra={"error": repr(exc)[:200]})
        return None
    return equity if equity > 0.0 else None


def _prepare_scan_dependencies(settings: Settings) -> None:
    """스캔 스레드가 쓸 KR 거래일 캘린더를 main 스레드에서 1회 확인한다(네트워크 0).

    DK-18 S8-a(2026-09-03): 구 구현은 ⑴``authenticate_krx``(KRX MDC 로그인)와 ⑵pykrx 모듈
    그래프 선로드(스캔·관측 스레드가 동시에 import 하면 ``_DeadlockError``)를 했다. owner
    결정으로 라이브 스캔의 KRX 의존을 제거해 둘 다 무의미해졌다 — 로그인은 계정 잠금(CD007)으로
    영구 실패하고, 스캔 경로는 더 이상 pykrx 를 import 하지 않는다.

    남은 선행 준비 = **KR 휴장 캘린더**(XKRX 로컬 세션 테이블 · ``exchange_calendars``). 이것도
    여러 스레드가 처음 만들 때 무거운 테이블을 각자 만들므로 main 스레드에서 1회 워밍한다.
    실패는 fail-soft(요일 폴백) — 관측 루프가 Shadow 포지션을 보호하는 것을 막지 않는다.
    """
    del settings  # 캘린더 워밍은 설정을 읽지 않는다(로컬 패키지 데이터)
    calendar = xkrx_calendar_or_none()
    if calendar is None:
        log.warning(
            "runner_kr_calendar_unavailable",
            extra={"detail": "XKRX 캘린더 구성 실패 — 절전·세션 판정이 요일 폴백으로 강등된다"},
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

    세션 인지 절전(``idle_plan_fn``): 장이 닫힌 동안 주기를 ``_IDLE_SURFACE_EXPORT_SEC`` 로 늘린다.
    **export 를 멈추지 않는다** — 스냅샷은 계속 나가고(대시보드 liveness 유지) 실시간 지수·미장 축은
    각자의 TTL 캐시가 마지막 포착값과 그 관측시각을 그대로 싣는다(장마감 값 = 정직한 나이 노출).

    KP-2(2026-08-02): 같은 데몬이 **일별 시가평가 자본곡선 원장**도 남긴다(``_record_equity_once``).
    별도 스레드를 늘리지 않은 이유 = 이 데몬이 이미 "봇 상태를 주기적으로 읽어 파일로 떨어뜨리는"
    자리이고, 기록 자체는 shadow_book 1회 읽기 + 스로틀된 원장 write 라 비용이 export 보다 훨씬 작다.
    export 와 **try 를 분리**해 한쪽 실패가 다른 쪽을 막지 않는다. 주문·리스크·kill 경로 무접촉.

    KP-3d(2026-08-04): **core 리밸런스 집행**도 같은 데몬이 돌린다(``_core_rebalance_once``). 새 스레드를
    만들지 않은 이유 = ①거래일 1회 실행이라 전용 주기가 필요 없고(게이트 통과 실패는 마커 stat 1번),
    ②입력이 자본곡선 기록과 **같은 소스**(shadow book·명목자본)라 같은 자리에서 읽는 것이 자연스럽고,
    ③스레드를 늘리면 ``expected_threads`` 감시 계약까지 늘어난다. 실행 순서는 **집행 → 자본 기록**이라
    오늘 산 core 가 같은 틱의 자본 행에 반영된다. 세 블록 전부 try 가 분리돼 있고 core 집행기 자체가
    never-raises 계약이다. **실주문 0**(``trade.execute`` 무접촉 — core_rebalance 모듈 docstring).
    """

    def __init__(
        self,
        settings: Settings,
        *,
        stop: threading.Event,
        idle_plan_fn: Callable[[datetime], IdlePlan] | None = None,
    ) -> None:
        self._settings = settings
        self._stop = stop
        self._period = max(1.0, settings.get_float("SURFACE_EXPORT_SEC", _DEFAULT_SURFACE_EXPORT_SEC))
        self._idle_period = max(self._period, _IDLE_SURFACE_EXPORT_SEC)
        self._idle_plan_fn = idle_plan_fn
        self._idle_log = IdleModeLogger("surface-export", log)
        self._fail_count = 0
        self._equity_fail_count = 0
        self._equity_paths = _resolve_equity_curve_paths(settings)
        self._equity_base_krw = _shadow_nominal_equity_or_none(settings)
        # KP-3d: core 리밸런스 좌표(shadow 모드만). 자본곡선과 같은 파티션을 쓴다.
        self._core_paths = _resolve_core_rebalance_paths(settings)
        self._core_fail_count = 0
        # KR 휴장 캘린더(XKRX·런타임 KRX 호출 0). import/구성 실패 = None → 요일-only 폴백.
        self._kr_calendar = xkrx_calendar_or_none()

    def _next_wait(self) -> float:
        """다음 export 까지 대기(초). 절전 미배선(None) = 기존 주기 그대로."""
        if self._idle_plan_fn is None:
            return self._period
        try:
            plan = self._idle_plan_fn(datetime.now(UTC))
            wait = plan.wait_seconds(active=self._period, idle=self._idle_period)
        except Exception as exc:  # 절전 판정 실패가 export 데몬을 죽이면 안 된다(사유는 남긴다)
            log.warning("idle_plan_failed", extra={"component": "surface-export", "error": repr(exc)})
            return self._period
        self._idle_log.observe(plan, tick_seconds=wait)
        return wait

    def _export_once(self) -> None:
        from stockbot.surface.surface_export import export_surface_snapshot

        try:
            # Runner와 app-only worker가 같은 surface contract를 쓰므로 pre-refresh도 한 진입점만
            # 사용한다. US brief·KR earnings·완료 지수 캐시→market context 순서를 공통 서비스가 소유.
            from stockbot.analysis.refresh_desk_market_data import refresh_desk_market_data
            from stockbot.markets.kr.sources.kr_earnings_calendar import (
                symbols_from_latest_candidates,
            )
            from stockbot.shared.paths import candidates_dir, resolve_observe_dir, resolve_state_dir

            state_dir = resolve_state_dir(self._settings)
            refresh_desk_market_data(
                self._settings,
                state_dir=state_dir,
                earnings_symbols=self._earnings_symbols(
                    symbols_from_latest_candidates(
                        candidates_dir(resolve_observe_dir(self._settings))
                    )
                ),
                now=datetime.now(UTC),
                # STR-10: 실적 당일 보유 종목의 회고 의제(earnings_review)를 이 파티션 원장에
                # 각인한다. 모드 파티션을 아는 곳이 여기라 값을 내려준다(축 producer 는 경로를
                # 다시 풀지 않는다). core 경로 미해소(비-shadow)면 None = 의제 기록만 생략.
                ledger_partition_dir=self._agenda_log_dir(),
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

    def _agenda_log_dir(self) -> Path | None:
        """회고 의제 원장이 사는 모드 파티션(``data/ledger/<mode>``). 미해소면 None."""
        if self._core_paths is None:
            return None
        ledger_root, _book_path, _state_root, _marker_dir, mode = self._core_paths
        return Path(ledger_root) / mode

    def _earnings_symbols(self, candidate_symbols: list[str]) -> list[str]:
        """실적 캘린더 대상 = **보유(satellite+core)·목표 먼저**, 그 뒤 후보(§KP ④ 데이터 전제).

        후보 파일만 넣으면 스캔에서 빠진 보유·목표 종목의 실적일을 영원히 모른다 — 정작 실적일
        강제 재평가가 필요한 것은 그 종목들이다(§KP ④ "보유 종목 실적발표일 강제 재평가"). 소비자가
        상한(``kr_earnings_calendar._MAX_SYMBOLS``)에서 **앞부터** 자르므로 순서가 곧 우선순위다.

        shadow 모드가 아니거나 원장 판독이 실패하면 후보 목록 그대로(판독기 자체가 never-raises).
        """
        if self._core_paths is None:
            return candidate_symbols
        from stockbot.portfolio.core_rebalance import held_and_target_symbols

        ledger_root, _book_path, _state_root, _marker_dir, mode = self._core_paths
        priority = held_and_target_symbols(mode=mode, ledger_dir=ledger_root)
        if not priority:
            return candidate_symbols
        seen = set(priority)
        return [*priority, *(s for s in candidate_symbols if s not in seen)]

    def _core_rebalance_once(self) -> None:
        """KP-3d: 목표 대비 드리프트 → 제안 → **actionable 만** core 원장에 반사실 체결로 기록.

        집행기 자체가 never-raises 계약이라 정상 경로에서 예외가 나올 수 없지만, import 실패 같은
        경계 사고까지 흡수하려고 try 를 둔다(export/자본기록/매매 틱 무접촉 — fail-soft).
        게이트(세션·거래일 1회)와 fail-closed 판정은 전부 집행기 소관이라 여기서 판정하지 않는다.

        **실주문 0**: 이 경로는 ``trade.execute``·KIS order client 를 부르지 않는다.
        """
        if self._core_paths is None:
            return
        from stockbot.portfolio.core_rebalance import STATUS_EXECUTED, run_core_rebalance_once
        from stockbot.shared.paths import resolve_learning_dir

        ledger_root, book_path, state_root, marker_dir, mode = self._core_paths
        try:
            result = run_core_rebalance_once(
                mode=mode,
                ledger_dir=ledger_root,
                book_path=book_path,
                state_dir=state_root,
                learning_dir=resolve_learning_dir(self._settings),
                marker_dir=marker_dir,
                equity_base_krw=self._nominal_equity(),
                now=datetime.now(UTC),
                calendar=self._kr_calendar,
            )
            self._core_fail_count = 0
        except Exception as exc:      # never-raises 계약이 깨져도 데몬은 살아 있어야 한다
            self._core_fail_count += 1
            _log_failsoft_failure(
                self._core_fail_count,
                warn_key="core_rebalance_tick_failed",
                debug_key="core_rebalance_tick_failed_again",
                error=exc,
            )
            return
        if result.status == STATUS_EXECUTED:
            log.info(
                "core_rebalance_filled",
                extra={
                    "trade_date": result.trade_date,
                    "fills": len(result.fills),
                    "symbols": [f.symbol for f in result.fills],
                },
            )

    def _record_equity_once(self) -> None:
        """KP-2: 현재 ShadowBook(+ core 원장) 상태로 오늘의 시가평가 자본 1행을 남긴다(스로틀 내장).

        producer 가 소스 결손(book 부재/손상·명목자본 미확보)을 **행 미생성 + 사유**로 처리하므로
        여기서 판정하지 않는다. 어떤 예외도 export/트레이드 틱으로 전파되지 않는다(fail-soft).

        KP-3d: core 보유·라이브 마크는 **여기서 판독해 주입**한다(producer 는 원장을 직접 읽지 않는다 —
        경로 해석을 이 자리가 이미 갖고 있고, 같은 틱에서 집행기가 읽은 파일을 두 번 읽지 않기
        위해서다). core 를 **못 읽으면**(손상·저널 유실 의심) producer 가 행을 쓰지 않는다 —
        satellite 손상 규약과 대칭이며, 0 으로 적어 자본을 과소계상하지 않는다.
        """
        if self._equity_paths is None:
            return
        from stockbot.portfolio.equity_curve import record_equity_point

        book_path, curve_path, mode = self._equity_paths
        try:
            core_book, core_marks, core_blocked = self._core_accounting_inputs(mode)
            result = record_equity_point(
                book_path=book_path,
                curve_path=curve_path,
                mode=mode,
                equity_base_krw=self._nominal_equity(),
                now=datetime.now(UTC),
                core_book=core_book,
                core_marks=core_marks,
                core_blocked_reason=core_blocked,
            )
            self._equity_fail_count = 0
        except Exception as exc:      # 원장 기록 실패가 표면 export·매매를 절대 막지 않는다
            self._equity_fail_count += 1
            _log_failsoft_failure(
                self._equity_fail_count,
                warn_key="equity_curve_record_failed",
                debug_key="equity_curve_record_failed_again",
                error=exc,
            )
            return
        if result.status == "SKIPPED":
            # 소스가 없어 못 쓴 것은 조용한 no-op 이 아니라 관측 대상이다(왜 곡선이 안 자라는지).
            log.debug("equity_curve_skipped", extra={"reason": result.reason})

    def _nominal_equity(self) -> float | None:
        """명목자본(shadow 사이징 SSOT) — **lazy 재해소**.

        부팅 시 1회만 읽으면(구 거동) env·사이징 소스가 그때 잠깐 못 읽힌 경우 프로세스 수명 내내
        ``None`` 으로 굳어 자본곡선도 core 집행도 영영 안 돈다(재기동이 유일한 복구). 값이 잡히면
        캐시하고, 못 잡았으면 다음 틱에 다시 시도한다 — 성공 후에는 파일을 다시 읽지 않는다.
        """
        if self._equity_base_krw is None:
            self._equity_base_krw = _shadow_nominal_equity_or_none(self._settings)
        return self._equity_base_krw

    def _core_accounting_inputs(self, mode: str):
        """(core 보유, 신선한 라이브 마크, 차단 사유) — 자본곡선 회계 입력.

        차단 사유가 있으면 producer 가 **행을 쓰지 않는다**(core 를 모르는 채 0 으로 적지 않는다).
        뒤처진 스냅샷 같은 **비차단** 사유는 값과 함께 경고 로그로만 남긴다.
        """
        if self._core_paths is None:
            return None, {}, None
        from stockbot.portfolio.core_rebalance import load_core_book_for_accounting
        from stockbot.shared.contracts.core_book import read_live_marks

        ledger_root, _book_path, state_root, _marker_dir, _mode = self._core_paths
        read = load_core_book_for_accounting(mode=mode, ledger_dir=ledger_root)
        if read.reason is not None:
            log.warning(
                "core_book_accounting_degraded",
                extra={"reason": read.reason[:300], "blocked": read.blocked},
            )
        if read.blocked:
            return None, {}, read.reason
        marks = read_live_marks(state_root, now=datetime.now(UTC))
        return read.book, {s: m.price_krw for s, m in marks.items() if not m.stale}, None

    def run(self) -> None:
        # 기동 직후 1회 즉시 export(절전 국면이어도 현재 상태 스냅샷을 먼저 확보) → 이후 국면별 주기.
        while not self._stop.is_set():
            self._export_once()
            # 🔴 순서 고정: export → **자본 기록** → core 집행.
            # 자본 기록이 먼저인 이유 = 회전율 캡의 분모가 **그 달 첫 자본곡선 행**이라, 매달 첫
            # 거래일에 집행이 먼저 돌면 그 행이 아직 없어 캡 판정이 UNKNOWN(감축 전면 보류)이 된다.
            # 기록을 먼저 하면 같은 틱에서 분모가 확보된다. 반대 대가 = 오늘 체결이 자본 행에 반영되는
            # 시점이 **다음 기록 틱**(10~60초 뒤)으로 밀리는 것뿐이고, 그 사이 화면은 core 카드가
            # 원장 직독으로 이미 보여준다(자본 행의 지연은 관측 해상도 문제, 캡 오판은 규칙 붕괴).
            self._record_equity_once()
            self._core_rebalance_once()
            self._stop.wait(self._next_wait())


class _InterpretationScheduler:
    """해석 브리핑 데몬(owner 2026-07-19) — 스냅샷 fingerprint 가 바뀌면 로컬 LLM(Ollama) 해석 1회.

    Fail-soft by construction: refresh_interpretation_brief 는 절대 raise 하지 않는다(자체 방어) +
    daemon 스레드라 trade tick 무접촉. LLM = Advisor(표시 전용·매매 결정 무접촉). 세션 중 주기 60s 폴이고
    fingerprint 캐시라 실제 생성은 스캔/미장 데이터 갱신 시에만(로컬 LLM — API 비용 0).
    env: INTERPRETATION_BRIEF_ENABLED(기본 true)·INTERPRETATION_MODEL(기본 =
    interpretation_brief._DEFAULT_MODEL SSOT — owner 승격 2026-07-19 후 qwen2.5:14b).

    세션 인지 절전(``idle_plan_fn``, owner 2026-08-01): **KR·US 가 둘 다 닫힌 국면에서만** 재생성을
    건너뛴다(``IdlePlan.skip_interpretation``). 근거 = fingerprint 에 실시간 미장 축의 관측시각(분)이
    들어 있어, 장이 다 닫혀 값이 안 움직여도 TTL 재조회 스탬프만으로 지문이 바뀌어 14b 로컬 LLM 이
    5분마다 재생성됐다(2026-08-01 토요일 밤 실측). skip 은 **삭제가 아니라 보류**다 — 마지막 브리핑
    파일은 그대로 남아 표면이 계속 읽는다. 미장이 열려 있으면(us_only) 사실이 실제로 움직이므로
    재생성을 유지한다. 기동 직후 1회는 국면과 무관하게 수행(현재 상태 확보 후 절전 진입).
    """

    def __init__(
        self,
        settings: Settings,
        *,
        stop: threading.Event,
        idle_plan_fn: Callable[[datetime], IdlePlan] | None = None,
    ) -> None:
        self._settings = settings
        self._stop = stop
        self._period = 60.0
        self._idle_period = max(self._period, _IDLE_INTERPRETATION_SEC)
        self._idle_plan_fn = idle_plan_fn
        self._idle_log = IdleModeLogger("interpretation", log)
        self._ran_once = False

    def _once(self) -> None:
        from stockbot.analysis.interpretation_brief import (
            _DEFAULT_MODEL,
            refresh_interpretation_brief,
        )
        from stockbot.shared.paths import (
            resolve_knowledge_dir,
            resolve_observe_dir,
            resolve_state_dir,
        )

        refresh_interpretation_brief(
            resolve_state_dir(self._settings),
            resolve_observe_dir(self._settings),  # O-1: env 해석 SSOT(리터럴 재해석 금지)
            # O-트랙: 모델 기본값 = interpretation_brief._DEFAULT_MODEL 단일 소스(리터럴 드리프트 방지).
            model=self._settings.get("INTERPRETATION_MODEL", _DEFAULT_MODEL) or _DEFAULT_MODEL,
            # KN-2: 축적 지식을 해석 입력 자료로 넣는다(워커가 쓰는 것과 **같은 해석기** — 갈리면
            # 쌓아도 판단에 안 들어간다). 지식 0건이면 자료 블록 자체가 없다.
            knowledge_root=resolve_knowledge_dir(self._settings),
        )

    def run(self) -> None:
        while not self._stop.is_set():
            wait, skip = self._period, False
            if self._idle_plan_fn is not None:
                try:
                    plan = self._idle_plan_fn(datetime.now(UTC))
                    wait = plan.wait_seconds(active=self._period, idle=self._idle_period)
                    # 기동 직후 1회는 항상 수행 — 그 다음부터 '둘 다 닫힘'에서만 재생성 보류.
                    skip = plan.skip_interpretation and self._ran_once
                except Exception as exc:  # 절전 판정 실패 = 기존 주기로 폴백(데몬 유지·사유 기록)
                    wait, skip = self._period, False
                    log.warning(
                        "idle_plan_failed",
                        extra={"component": "interpretation", "error": repr(exc)},
                    )
                else:
                    self._idle_log.observe(plan, tick_seconds=wait)
            if not skip:
                self._once()
            self._ran_once = True
            self._stop.wait(wait)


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
        from stockbot.markets.kr.market_context.market_context_builder import (
            DEFAULT_MARKET_CONTEXT_FALLBACK_POLL_SEC,
        )
        from stockbot.shared.paths import resolve_state_dir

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
        from stockbot.markets.kr.market_context.market_context_builder import (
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
        from stockbot.shared.paths import resolve_state_dir

        self._stop = stop
        self._state_dir = resolve_state_dir(settings)
        self._period = max(1.0, settings.get_float("WATCHLIST_INTAKE_SEC", _DEFAULT_WATCHLIST_INTAKE_SEC))

    def run(self) -> None:
        from stockbot.surface.surface_intake import (
            consume_scenario_evaluation_requests,
            consume_watchlist_requests,
        )

        while not self._stop.is_set():
            consume_watchlist_requests(self._state_dir)  # never raises (best-effort side-channel)
            consume_scenario_evaluation_requests(
                self._state_dir, now=datetime.now().astimezone()
            )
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
        # 스캔 catch-up 스레드가 같은 모듈 트리(stockbot.entry.activation.*)를 import 하는 것과
        # 동시에 실행될 수 있다. 스레드 두 개가 겹치는 모듈 그래프를 교차 순서로 import 하면
        # _frozen_importlib 이 _DeadlockError 로 즉사한다(재시작 liveness 검사가 잡음).
        # 무거운 import 는 전부 모듈 상단(스레드 생성 전 = 단일 스레드 시점)에서 해소한다.
        from stockbot.shared.paths import DATA_OBSERVE_DIR, resolve_state_dir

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
        from stockbot.scenario.scenario_intake import reintake_latest_candidate_file
        from stockbot.scenario.scenario_queue import ScenarioQueueStore
        from stockbot.shared.paths import scenario_queue_path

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
        post_premarket: Callable[[], object] | None = None,
        env_file: str | None = None,
        notify: Callable[[str], object] | None = None,
    ) -> None:
        self._settings = settings
        self._stop = stop
        self._alert = alert
        # 주간 회고 요약(STR-8)처럼 **장애가 아닌** 정기 보고의 fan-out 채널. alert 와 나누는
        # 이유: alert 는 CRITICAL 로그 + 알림 원장이라 정기 요약을 그 축으로 보내면 "운영자
        # 호출" 신호가 주 1회 잡음으로 희석된다.
        self._notify = notify
        self._post_premarket = post_premarket
        # US 슬롯이 띄우는 자식 스캔에 넘길 env 파일(러너가 --env-file 로 받은 그 경로). None 이면
        # 자식이 ``us_scan_runner.resolve_env_file()`` 기본(cwd 상대)을 쓴다.
        self._env_file = env_file
        from stockbot.shared.paths import resolve_state_dir, scan_markers_dir, scan_requests_dir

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
        # US 휴장일 스킵 영수증을 (슬롯, 날짜)당 1회만 쓰기 위한 in-memory 기록(1분 tick 마다
        # 같은 파일을 다시 쓰지 않는다 — 마커가 아니라 로깅 억제용이라 재기동 생존 불필요).
        self._us_skip_recorded: set[tuple[str, str]] = set()

    # -- marker helpers ---------------------------------------------------------
    def _done_marker(self, key: str, today: str) -> Path:
        return self._marker_dir / f"scan.{key}.{today}.done"

    def _slot_status_path(self, key: str, today: str) -> Path:
        return self._marker_dir / f"scan.{key}.{today}.status.json"

    def _record_slot_status(
        self, key: str, today: str, *, status: str, now: datetime,
        marker_status: str, tries: int, error_type: str | None = None,
        alert_requested: bool = False,
    ) -> None:
        try:
            write_json(self._slot_status_path(key, today), {
                "schema": "scan_slot_status.v1",
                "slot": key,
                "trading_date": today,
                "status": status,
                "marker_status": marker_status,
                "tries": tries,
                "updated_at_utc": now.astimezone(UTC).isoformat(),
                "error_type": error_type,
                "alert_requested": alert_requested,
            })
        except Exception as exc:
            # 관측 영수증 실패가 스캔/매매 스레드를 죽이면 안 된다. 실패 자체는 로그로 loud하게 남긴다.
            log.error(
                "scan_slot_status_write_failed",
                extra={"slot": key, "error": type(exc).__name__},
            )

    def _us_marker_dir(self) -> Path:
        """분석 워커가 US 스캔 마커를 쓰는 디렉토리 — 워커와 **같은 해석**을 복제한다.

        우선순위·파생 규칙 = ``scripts/ops/stock_analysis_worker.py`` 의
        ``_refresh_us_scan_once``(marker_dir 조립부) 와 그것이 폴백으로 부르는 ``worker_us_dirs``
        (함수명 기준 — 그 파일은 다른 트랙이 자주 고쳐 줄번호가 흔들린다): env 오버라이드 2종 → 없으면 US 기본 루트,
        단 **KR state 루트가 오버라이드된 프로세스**에서는 그 형제(``<kr state>/../us/state``)로
        따라간다. 마지막 규칙을 빼먹으면 KR 루트만 임시 경로로 돌린 프로세스(테스트·리플레이)가
        기본 상대경로를 cwd 기준으로 풀어 **실 운영 마커를 지운다** — 청소기가 남의 원장을
        건드리는 사고라 여기서 구조적으로 막는다.
        """
        from stockbot.shared.paths import DATA_STATE_DIR
        from stockbot.shared.us_paths import US_DATA_STATE_DIR

        override = (
            self._settings.get("US_DASHBOARD_STATE_DIR")
            or self._settings.get("US_DATA_STATE_DIR")
        )
        if override:
            root = Path(override)
        elif self._state_root != Path(DATA_STATE_DIR):
            root = self._state_root.parent / "us" / "state"
        else:
            root = Path(US_DATA_STATE_DIR)
        return root / "scan_markers"

    def _cleanup_old_markers(self, today: str) -> None:
        # KP-3d: core 리밸런스 마커도 같은 디렉토리에 살고 같은 ``<...>.<YYYYMMDD>.done`` 형태다 —
        # 여기서 쓸지 않으면 그 파일만 무한히 쌓인다(마커 계약은 같은데 청소만 빠지는 비대칭).
        for pattern in ("scan.*.done", "core_rebalance.*.done"):
            for f in self._marker_dir.glob(pattern):
                parts = f.name.split(".")
                # scan.<key>.<YYYYMMDD>.done · core_rebalance.<YYYYMMDD>.done
                if len(parts) >= 3 and parts[-2] != today:
                    with contextlib.suppress(OSError):
                        f.unlink()
        try:
            cutoff = datetime.strptime(today, "%Y%m%d").date() - timedelta(
                days=_DATED_MARKER_RETENTION_DAYS
            )
        except ValueError:
            return  # 호출부가 항상 %Y%m%d 를 준다. 깨진 값으로는 아무것도 지우지 않는다.
        # U-D 잔여(2026-09-05): 날짜 붙은 영수증 중 청소기가 **없던** 계열 두 종.
        # ①KR 슬롯 status(``scan.<key>.<date>.status.json``) — surface_export:2544 가 전량을 읽어
        #   마지막 1건과 완료 시각 목록만 쓰므로 오래된 날짜는 읽히지 않는다(현재 3일치뿐인 이유는
        #   영수증 자체가 최근 도입이라서지 청소되고 있어서가 아니다 = 예방적 청소).
        # ②US 스캔/관심종목 마커(분석 워커 산출) — 청소기가 0건이라 2026-08-11 이후 74개가 그대로
        #   쌓여 있었다(2026-09-05 실측).
        # KR ``.done`` 과 달리 "오늘 아닌 것 전부"가 아니라 **일수 보존**인 이유: ⓐ표면이 부팅
        # 직후에도 마지막 관측 슬롯을 계속 보여야 하고 ⓑUS 마커의 날짜는 ET 거래일이라 KST 오늘보다
        # 며칠 뒤처진다(주말·연휴) — "오늘 아닌 것"으로 지우면 워커가 이미 끝낸 슬롯을 다시 돌린다
        # (중복 스캔). 남의 프로세스 산출을 지우는 유일한 자리라 경로 해석은 워커와 동일 규칙이다
        # (:meth:`_us_marker_dir`).
        removed = _prune_dated_files(
            self._marker_dir, ("scan.*.status.json",), cutoff=cutoff,
        ) + _prune_dated_files(
            self._us_marker_dir(),
            ("us_scan.*.done", "us_watchlist.*.done", "us_watchlist_policy.*.done"),
            cutoff=cutoff,
        )
        if removed:
            # 조용히 지우지 않는다 — 다른 프로세스 산출을 지운 사실은 영수증으로 남아야 한다.
            log.info(
                "dated_marker_pruned",
                extra={"removed": removed, "cutoff": cutoff.isoformat()},
            )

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
        if mode in _US_SCAN_MODES:
            # 요일 게이트(_run_cycle)는 KST 평일만 본다. US 슬롯은 그 위에 **NYSE 개장일**까지
            # 봐야 한다 — 휴장일에 돌리면 국면이 CLOSED 로 잡혀 ``US_CLOSE_<date>.json`` 이라는
            # 오라벨 산출이 만들어진다. 판정 불가(None)도 실행하지 않는다(모름을 개장으로
            # 날조하지 않는다). done 마커는 찍지 않는다: 사유가 남은 영수증이 있고, 창이 지나면
            # 그날은 어차피 다시 트리거되지 않는다.
            open_day = self._us_open_day(now)
            if open_day is not True:
                if (key, today) not in self._us_skip_recorded:
                    self._us_skip_recorded.add((key, today))
                    self._record_slot_status(
                        key, today, status="skipped", now=now,
                        marker_status=(
                            "us_market_closed" if open_day is False else "us_open_day_unknown"
                        ),
                        tries=self._tries.get(key, 0),
                    )
                    log.info(
                        "scan_slot_us_market_closed",
                        extra={"slot": key, "open_day": open_day},
                    )
                return False
        if now_hm > expiry:  # window elapsed -> mark done, never burst a backlog scan
            done.touch()
            self._record_slot_status(
                key, today, status="missing_marker", now=now,
                marker_status="window_elapsed_without_scan", tries=self._tries.get(key, 0),
            )
            log.info("scan_slot_window_elapsed", extra={"slot": key, "window": f"{start}-{expiry}"})
            return False
        log.info("scan_slot_trigger", extra={"slot": key, "mode": mode})
        try:
            self._run_scan(mode)
        except Exception as exc:  # a scan failure must NEVER crash the trade tick (fail-soft)
            n = self._tries.get(key, 0) + 1
            self._tries[key] = n
            log.error("scan_slot_failed", extra={"slot": key, "try": n, "error": repr(exc)})
            self._record_slot_status(
                key, today, status=("gave_up" if n >= _MAX_SCAN_TRIES else "retrying"),
                now=now, marker_status="missing_marker", tries=n,
                error_type=type(exc).__name__,
                alert_requested=(n >= _MAX_SCAN_TRIES and self._alert is not None),
            )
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
        self._record_slot_status(
            key, today, status="completed", now=now,
            marker_status="completed", tries=1,
        )
        log.info("scan_slot_done", extra={"slot": key})
        # DK-18 S5-⑤(E): 재적재는 매번 새 ``run_id`` 로 새 scenario_id 를 만든다. 그 이전에 발행된
        # 매니페스트는 새 시나리오를 절대 승인할 수 없고, 재시도 루프는 ``retryable_candidates == 0``
        # 에서 종료하므로 재발행 채널이 아니다 → 큐를 다시 채우는 모든 슬롯 뒤에 재발행을 요청한다.
        if mode in _MANIFEST_REPUBLISH_SCAN_MODES and self._post_premarket is not None:
            try:
                self._post_premarket()
            except Exception as exc:
                # The scan is already durably complete. A failure to request the Shadow manifest
                # republication must remain visible but may neither erase the scan receipt nor
                # propagate into the trade loop.
                log.error(
                    "premarket_shadow_manifest_request_failed",
                    extra={"slot": key, "error": f"{type(exc).__name__}: {exc}"[:400]},
                )
                if self._alert is not None:
                    with contextlib.suppress(Exception):
                        self._alert(
                            f"장전 Shadow 승인 재발행 요청 실패({key}): {type(exc).__name__}. "
                            "스캔은 완료됐고 이번 스캔의 시나리오 승인만 재발행되지 않았습니다."
                        )
        return True

    # -- US 주 스캔(자식 프로세스 격리) -------------------------------------------------
    def _us_open_day(self, now: datetime) -> bool | None:
        """``now`` 의 **US 거래일**이 NYSE 개장일인가(True/False/판정불가 None).

        대상 거래일 판정은 자식(``us_scan_runner`` 의 ``market_trading_date("US", now)``)·워커
        (``_us_auto_scan_slot``)와 **같은 함수**를 쓴다 — 셋이 다른 날을 가리키면 슬롯이 연 날과
        산출 파일명이 어긋난다. 캘린더는 규칙 계산이라 네트워크 0.
        """
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.shared.utils.time_utils import market_trading_date

        return UsTradingCalendar().is_open_day(
            market_trading_date("US", now).replace("-", "")
        )

    def _us_candidate_glob(self, observed_date: str) -> tuple[Path, str]:
        """이번 패스의 후보 산출 자리 — ``(candidates 디렉터리, 파일 glob)``.

        루트 해소 순서는 ``us_scan_runner.main`` 과 동일(env ``US_DATA_OBSERVE_DIR`` → us_paths
        기본), 파일명 규칙은 ``stockbot.strategies.us_candidate_writer.write_us_candidate_file``
        의 dest(``US_<scan_mode>_<관측일>.json``)와 동일하다.

        scan_mode 를 부모가 재조립하지 않는 이유: 자식은 mode 를 인자로 받지 않고 **실행 시점의
        US 국면**으로 scan_mode 를 정한다(``strategies.us_scan._PHASE_TO_SCAN_MODE`` —
        PRE→PREMARKET · REGULAR→INTRADAY · AFTER/CLOSED→CLOSE). 슬롯 라벨로 파일명을 고정하면
        국면이 갈린 패스(예: 개장 지연으로 REGULAR 에 도달)가 실제로 산출을 쓰고도 검증에서
        무산출로 읽힌다. 날짜만 고정하고 mode 자리는 glob 으로 둔다.
        """
        from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR

        observe_root = Path(
            self._settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR
        )
        return observe_root / "candidates", f"US_*_{observed_date}.json"

    def _run_us_scan(self, mode: str) -> None:
        """US 스캔을 **자식 프로세스**로 집행한다(분석 워커와 같은 명령행).

        in-process 로 돌리지 않는 이유: 6천 심볼 × 2년 yfinance 벌크를 매매 프로세스 메모리에
        올리지 않는다(스캔이 끝나면 자식과 함께 메모리가 통째로 반납된다). 자식은 같은 트레이드
        env 를 스스로 로드하되, 러너가 받은 ``--env-file`` 을 그대로 넘겨 cwd 의존을 끊는다.

        무산출 방어: ``.us_scan.lock`` 경합 시 자식은 아무것도 쓰지 않고 exit 0 을 낸다
        (``us_scan_runner.main``). returncode 만 보면 "성공처럼 보이는 무산출"로 슬롯이 조용히
        소진되므로, 이 패스가 실제로 오늘 자 후보 파일을 다시 썼는지(존재 + mtime ≥ 시작 시각)
        까지 확인하고 아니면 실패로 올린다(done 마커 없음 → 재시도 경로). 어느 scan_mode 로
        떨어졌는지는 자식의 국면이 정하므로 파일명은 glob 으로 찾고 **실제 이름**을 각인한다.
        """
        from stockbot.shared.utils.time_utils import market_trading_date

        started_at = time.time()
        candidates_dir, pattern = self._us_candidate_glob(
            market_trading_date("US", datetime.now(UTC))
        )
        command = [
            repo_python(_REPO_ROOT, fallback=sys.executable),
            "-m", "stockbot.app.us_scan_runner",
        ]
        if self._env_file:
            command += ["--env-file", str(self._env_file)]
        proc = run_without_console(
            command,
            cwd=str(_REPO_ROOT),
            capture_output=True,
            text=True,
            timeout=_US_SCAN_SUBPROCESS_TIMEOUT_SEC,
        )
        tail = (proc.stderr or proc.stdout or "").strip()[-400:]
        if proc.returncode != 0:
            raise RuntimeError(f"us_scan_exit_{proc.returncode}: {tail}")
        floor = started_at - _US_SCAN_MTIME_TOLERANCE_SEC
        written = sorted(
            (
                (path.stat().st_mtime, path)
                for path in candidates_dir.glob(pattern)
                if path.is_file()
            ),
            reverse=True,
        )
        fresh = [path for mtime, path in written if mtime >= floor]
        if not fresh:
            raise RuntimeError(
                f"us_scan_no_output {pattern}: "
                + ("no candidate file" if not written else "not rewritten by this pass")
                + f" (child exit 0, tail={tail})"
            )
        artifact = fresh[0]
        # 자식의 펀넬 요약(``[us-scan] <date> phase=... written=N``)은 자식과 함께 사라진다 —
        # 마지막 요약 줄을 러너 로그에 승계한다.
        summary = next(
            (line for line in reversed((proc.stdout or "").splitlines()) if line.strip()), "",
        )
        log.info(
            "us_scan_subprocess_done",
            extra={
                "mode": mode,
                "artifact": artifact.name,
                "elapsed_sec": round(time.time() - started_at, 1),
                "summary": summary[:300],
            },
        )

    def _run_scan(self, mode: str) -> None:
        if mode in _US_SCAN_MODES:
            self._run_us_scan(mode)
            return
        if mode == "PREMARKET_CATCHUP":
            self._run_premarket_catchup()
            return
        if mode == "WEEKLY_REVIEW":
            self._run_weekly_review()
            return
        # Lazy import: keep the heavy scanner graph out of the runner's default import path
        # (and out of the trade-tick thread). Same trade settings -> same DATA_STATE_DIR.
        from stockbot.app.scan.scan_runner import (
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
        profile = resolve_runnable_scan_profile(_SCAN_PROFILE_MODE.get(mode, mode))
        execute_live_scan(
            self._settings,
            profile=profile,
            top_n=self._settings.get_int("SCAN_TOP_N", 60),
            capture_rejects=True,  # durable reject jsonl (Track2 forward-verdict data)
            # STR-13: 장중 감시 슬롯은 큐에 신규 키를 넣지 않는다(§12 · 후보 파일은 그대로 산출).
            enqueue_update_only=(mode in _UPDATE_ONLY_SCAN_MODES),
        )

    # -- 08:30 장전 catch-up (공시·마스터 신선화 · STR-13) ------------------------------
    def _run_premarket_catchup(self) -> None:
        """07시 이후 장전 공시·뉴스 + 그날자 종목 마스터만 새로 받는다(후보 재생성 0).

        `STRATEGY.md` §12 의 "08:30 catch-up(공시·마스터 신선화)". 재사용하는 두 진입점:
          · ``refresh_desk_market_data`` 의 공시·뉴스·실적·보유이벤트 축 — 각 provider 가 이미
            일/분 단위 캐시를 갖고 있어 ``force_sources`` 로 이 슬롯에서만 cadence 를 넘긴다.
          · ``load_or_build_taxonomy`` — 종목 마스터(무인증 정적 zip). 오늘 자 캐시가 이미
            신선하면 네트워크 0콜이다.
        새 producer 를 만들지 않는다(같은 사실을 두 경로로 만들지 않기 위해).
        """
        from stockbot.analysis.refresh_desk_market_data import refresh_desk_market_data
        from stockbot.markets.kr.sources.kis_sector_master import load_or_build_taxonomy
        from stockbot.markets.kr.sources.kr_earnings_calendar import (
            symbols_from_latest_candidates,
        )
        from stockbot.shared.paths import (
            candidates_dir,
            kis_sector_master_cache_path,
            kis_sector_names_cache_path,
            kis_value_master_cache_path,
            resolve_observe_dir,
            resolve_state_dir,
        )

        state_dir = resolve_state_dir(self._settings)
        sources = frozenset(_CATCHUP_REFRESH_SOURCES)
        # ⚠️ 의제 원장 좌표를 반드시 같이 넘긴다: 이 슬롯이 ``force_sources`` 로 holding_events 의
        # **하루치 lease 를 먼저 소비**하므로(desk_source_health cadence 24h), 여기서 빼먹으면
        # 그날 실적 당일 재평가 의제(STR-10)가 영영 기록되지 않는다.
        core_paths = _resolve_core_rebalance_paths(self._settings)
        receipt = refresh_desk_market_data(
            self._settings,
            state_dir=state_dir,
            earnings_symbols=symbols_from_latest_candidates(
                candidates_dir(resolve_observe_dir(self._settings))
            ),
            now=datetime.now(UTC),
            only_sources=sources,
            force_sources=sources,
            ledger_partition_dir=(
                None if core_paths is None else Path(core_paths[0]) / core_paths[4]
            ),
        )
        # 마스터는 desk refresh 축이 아니라 별도 SSOT 빌더가 소유한다(같은 파일을 두 경로가
        # 쓰지 않도록). 실패는 fail-soft — 마지막 성공 캐시가 그대로 쓰인다.
        try:
            load_or_build_taxonomy(
                master_cache_path=kis_sector_master_cache_path(state_dir),
                names_cache_path=kis_sector_names_cache_path(state_dir),
                value_cache_path=kis_value_master_cache_path(state_dir),
                client=None,
            )
            master_status = "refreshed"
        except Exception as exc:
            master_status = f"failed:{type(exc).__name__}"
        log.info(
            "premarket_catchup_done",
            extra={
                "sources": sorted(sources),
                "failures": sorted(getattr(receipt, "failures", {}) or {}),
                "master": master_status,
            },
        )

    # -- 일요일 주간 회고 (STR-8) ------------------------------------------------------
    def _run_weekly_review(self) -> None:
        """주간 회고 1건 산출 + 텔레그램 요약(durable-before-notify).

        조립·영속은 ``learning.measurement.weekly_review`` 가 소유한다(이 자리는 경로 해소와
        fan-out 뿐). 알림 실패는 산출을 무효로 만들지 않는다 — 원장이 먼저다.
        """
        from stockbot.learning.measurement.weekly_review import (
            format_weekly_review_message,
            refresh_weekly_review,
        )
        from stockbot.shared.paths import (
            DATA_LEDGER_DIR,
            resolve_learning_dir,
            resolve_observe_dir,
            resolve_state_dir,
        )

        # 파티션은 자본곡선·core 원장과 같은 좌표로 푼다(_resolve_core_rebalance_paths). shadow 가
        # 아니면(live) 그 판독기가 None 을 주므로 ledger 루트 + counterfactual 로 떨어뜨린다 —
        # 회고 입력(trade_events·deny·의제)이 사는 파티션이 shadow 하나뿐이기 때문이다.
        core_paths = _resolve_core_rebalance_paths(self._settings)
        ledger_partition = (
            Path(core_paths[0]) / core_paths[4] if core_paths is not None
            else Path(
                self._settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
            ) / "counterfactual"
        )
        review = refresh_weekly_review(
            learning_dir=resolve_learning_dir(self._settings),
            ledger_partition_dir=ledger_partition,
            state_dir=resolve_state_dir(self._settings),
            # env 오버라이드된 관측 루트를 그대로 넘긴다 — 기본값(cwd 상대 data/observe)으로
            # 떨어지면 다른 루트로 돌린 프로세스가 남의 후보 파일을 다음 주 관심종목으로 읽는다.
            observe_dir=resolve_observe_dir(self._settings),
            now=datetime.now(_KST),
        )
        log.info(
            "weekly_review_done",
            extra={
                "week": review.get("week"),
                "closed": (review.get("loss_classification") or {}).get("closed_total"),
                "agenda": len(review.get("forced_agenda") or []),
            },
        )
        if self._notify is not None:
            try:
                self._notify(format_weekly_review_message(review))
            except Exception as exc:  # 알림 실패가 회고 산출을 되돌리지 않는다
                log.error(
                    "weekly_review_notify_failed", extra={"error": type(exc).__name__},
                )

    # -- on-demand scan requests (S6-B2 keyless-surface → runner) ----------------
    def _drain_scan_requests(self) -> None:
        """keyless 표면의 on-demand /scan 요청 마커를 fail-soft 로 소비해 라이브 스캔 집행."""
        from stockbot.surface.surface_requests import consume_requests

        consume_requests(self._scan_request_dir, self._handle_scan_request)

    def _handle_scan_request(self, payload: dict) -> None:
        from stockbot.app.scan.scan_runner import (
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
            from stockbot.app.runtime.runtime_manifest import update_runtime_component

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
        # 요일 게이트: 평일은 매매 슬롯만, 일요일은 주말 슬롯(주간 회고)만 연다. 토요일은 둘 다
        # 닫혀 있다 — 회고 입력(그 주 청산·의제)은 일요일에 확정되고, 매매 슬롯은 장이 없다.
        weekend_only = now.weekday() == 6
        weekday = now.weekday() <= 4
        if weekday or weekend_only:
            for key, mode, start, expiry in _SCAN_SLOTS:
                if self._stop.is_set():
                    break
                if (mode in _WEEKEND_SCAN_MODES) != weekend_only:
                    continue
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
    from stockbot.app.runtime import observe_loop
    observe_loop.main(["--env-file", env_file, "--log-json"])


def _run_live(env_file: str) -> None:
    """Run the order-capable loop (already internally supervised via run_supervised_order_loop)."""
    from stockbot.app.runtime import order_loop
    order_loop.main(["--env-file", env_file, "--log-json"])


def _publish_premarket_shadow_manifest(settings: Settings) -> object:
    """Prepare exact evaluation rows, then publish the deterministic Shadow-only allow-list.

    No LLM is involved (owner 2026-09-14: "장전에 llm이 종목 선정하는걸 없애고 스캔 후보 결과들을 자체
    로직으로 종목 점수화해서 후보로 올리게"): the selection is every eligible scenario in scanner
    candidate-rank order (:data:`trade.infra.runtime.shadow_approval.OPERATIONAL_SELECTION_RULE`).

    Any failure revokes the allow-list fail-closed and re-raises so the retry loop keeps trying: a
    pass that could not prove the universe must not leave a previous approval live.
    """
    from stockbot.analysis.prepare_shadow_evaluations import prepare_shadow_evaluations
    from stockbot.app.runtime.shadow_approval import (
        deactivate_shadow_manifest,
        publish_approved_shadow_manifest,
    )
    from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir

    state_dir = resolve_state_dir(settings)
    observe_dir = resolve_observe_dir(settings)
    try:
        preparation = prepare_shadow_evaluations(
            state_dir,
            observe_dir,
            completed_at=datetime.now(UTC).isoformat(),
        )
        # 발행 시각은 준비가 끝난 **뒤** 한 번 잰다. 준비 전에 잡은 시각을 쓰면 오래 걸린 준비가
        # 생성 스탬프와 적격 판정 시계를 어긋나게 한다(2026-09-14 10회 연속 "미래 생성" 거절 실사고).
        manifest = publish_approved_shadow_manifest(
            state_dir=state_dir,
            now=datetime.now(UTC),
        )
    except Exception as exc:
        deactivate_shadow_manifest(
            state_dir,
            now=datetime.now(UTC),
            reason=f"{type(exc).__name__}: {exc}",
        )
        raise
    comparison = manifest.get("comparison") or {}
    log.info(
        "premarket_shadow_manifest_published",
        extra={
            "shadow_manifest_id": manifest.get("manifest_id"),
            "selection_source": manifest.get("selection_source"),
            "selection_rule": manifest.get("selection_rule"),
            "active": manifest.get("active"),
            "shadow_approved": len(manifest.get("scenarios") or []),
            "eligible_count": comparison.get("eligible_count"),
            "excluded_reasons": comparison.get("excluded_reasons"),
            "deactivation_reason": manifest.get("deactivation_reason"),
            "preparation": preparation.to_dict(),
        },
    )
    return preparation


class _PremarketPlanPublisher:
    """Stop-aware retry loop for the async analysis -> deterministic Shadow manifest closure.

    The scan callback only sets an event.  Evaluation preparation runs on this daemon so a slow
    CompanyAnalysis worker can never hold the scan scheduler.  Analyses that arrive late turn into
    eligible scenarios on a later pass, so the loop republishes until the preparation report has no
    retryable candidate (or the max wait elapses).

    지속 실패는 **운영자 알림까지** 올라간다: ``SHADOW_LLM_PLAN_ALERT_AFTER_FAILURES`` 회 연속 실패면
    알림 1회, 성공하면 재무장한다(스팸 아님·영구 침묵 아님). 설정 키 이름은 LLM 시절 그대로 둔다 —
    운영 env 파일이 이미 그 이름으로 값을 줄 수 있어, 바꾸면 설정이 조용히 prior 로 돌아간다.
    """

    def __init__(
        self,
        settings: Settings,
        *,
        stop: threading.Event,
        publish: Callable[..., object] = _publish_premarket_shadow_manifest,
        retry_seconds: float | None = None,
        max_wait_seconds: float | None = None,
        alert: Callable[[str], object] | None = None,
        alert_after_failures: int | None = None,
    ) -> None:
        self._settings = settings
        self._stop = stop
        self._publish = publish
        self._alert = alert
        self._requested = threading.Event()
        self._alerted = False
        self._retry_seconds = (
            settings.get_float("SHADOW_LLM_PLAN_RETRY_SEC", 30.0)
            if retry_seconds is None else float(retry_seconds)
        )
        self._max_wait_seconds = (
            settings.get_float("SHADOW_LLM_PLAN_MAX_WAIT_SEC", 21_600.0)
            if max_wait_seconds is None else float(max_wait_seconds)
        )
        # prior 10 = 재시도 30s 기준 약 5분 연속 실패. 일시적 흔들림(1~2회)은 알리지 않고, "그 세션
        # 승인이 안 나온다"가 확정된 국면만 올린다.
        self._alert_after_failures = (
            settings.get_int("SHADOW_LLM_PLAN_ALERT_AFTER_FAILURES", 10)
            if alert_after_failures is None else int(alert_after_failures)
        )
        if self._retry_seconds <= 0 or self._max_wait_seconds <= 0:
            raise ValueError("Shadow manifest retry and max-wait seconds must be positive")
        if self._alert_after_failures < 1:
            raise ValueError("SHADOW_LLM_PLAN_ALERT_AFTER_FAILURES must be >= 1")

    def request(self) -> None:
        self._requested.set()

    def _notify_streak(self, failure_count: int, error: BaseException) -> None:
        """연속 실패가 임계에 닿으면 운영자 알림 1회. 알림 실패가 데몬을 죽이지 않는다.

        사유는 **타입만이 아니라 메시지까지** 싣는다 — 같은 ``ShadowLedgerError`` 라도 원장 판독 실패와
        손상 레코드는 조치가 다르다.
        """
        if self._alert is None or self._alerted or failure_count < self._alert_after_failures:
            return
        self._alerted = True
        try:
            self._alert(
                f"장전 Shadow 승인 발행이 {failure_count}회 연속 실패했습니다"
                f"(원인={type(error).__name__}: {str(error)[:200]}). "
                "승인 문서는 fail-closed 로 비활성화돼 이 세션의 섀도 신규 진입 승인은 0 입니다."
            )
        except Exception as alert_exc:
            log.error(
                "premarket_plan_alert_failed", extra={"error": type(alert_exc).__name__},
            )

    def _notify_recovered(self, previously_alerted: bool) -> None:
        """알림을 올린 뒤 성공하면 재무장 + 복구 사실을 남긴다(다음 실패 국면도 알린다)."""
        if not previously_alerted:
            return
        self._alerted = False
        log.warning("premarket_plan_recovered")
        if self._alert is not None:
            with contextlib.suppress(Exception):
                self._alert("장전 Shadow 승인 발행이 복구됐습니다.")

    def run(self) -> None:
        while not self._stop.is_set():
            if not self._requested.wait(timeout=1.0):
                continue
            self._requested.clear()
            deadline = time.monotonic() + self._max_wait_seconds
            failure_count = 0
            while not self._stop.is_set():
                report = None
                try:
                    report = self._publish(self._settings)
                    failure_count = 0
                    self._notify_recovered(self._alerted)
                except Exception as exc:
                    failure_count += 1
                    _log_failsoft_failure(
                        failure_count,
                        warn_key="premarket_plan_retry_failed",
                        debug_key="premarket_plan_retry_still_failed",
                        error=exc,
                    )
                    self._notify_streak(failure_count, exc)
                retryable = getattr(report, "retryable_candidates", None)
                if report is not None and retryable == 0:
                    break
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    log.warning(
                        "premarket_plan_retry_deadline",
                        extra={"retryable_candidates": retryable},
                    )
                    break
                if self._stop.wait(timeout=min(self._retry_seconds, remaining)):
                    return
                if self._requested.is_set():
                    self._requested.clear()
                    deadline = time.monotonic() + self._max_wait_seconds


class _UsShadowPlanScheduler:
    """US candidate/analysis closure; isolated from the quote-driven US books."""

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        self._settings = settings
        self._stop = stop
        self._interval = settings.get_float("US_SHADOW_PLAN_RETRY_SEC", 30.0)
        if self._interval <= 0:
            raise ValueError("US_SHADOW_PLAN_RETRY_SEC must be positive")

    def run(self) -> None:
        from stockbot.analysis.us_trader_advisor import produce_us_shadow_plan
        from stockbot.scenario.us_scenario import UsShadowSizing
        from stockbot.shared.paths import resolve_observe_dir, resolve_state_dir
        from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR

        failure_count = 0
        while not self._stop.is_set():
            try:
                report = produce_us_shadow_plan(
                    shared_state_dir=resolve_state_dir(self._settings),
                    shared_observe_dir=resolve_observe_dir(self._settings),
                    us_state_dir=Path(
                        self._settings.get("US_DATA_STATE_DIR", US_DATA_STATE_DIR)
                        or US_DATA_STATE_DIR
                    ),
                    us_observe_dir=Path(
                        self._settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR)
                        or US_DATA_OBSERVE_DIR
                    ),
                    now=datetime.now(UTC),
                    # STR-2: 승인 지문의 사이징 축은 **비율 2개**뿐이다(equity 는 합산 NAV
                    # 함수라 지문에서 제외 — UsShadowSizing.identity_fields). 여기서 분모를
                    # 읽지 않는 이유 = 이 생산자는 계획을 투영만 하고 사이징 분모는 등록 러너가
                    # 그 틱의 NAV 에서 만든다(구 env US_SHADOW_EQUITY_USD 는 삭제됨).
                    sizing=UsShadowSizing(
                        risk_per_trade_pct=self._settings.get_float(
                            "US_SHADOW_RISK_PCT", 0.5
                        ),
                        max_position_pct=self._settings.get_float(
                            "US_SHADOW_MAX_POSITION_PCT", 20.0
                        ),
                    ),
                )
                failure_count = 0
                log.info(
                    "us_shadow_plan_published",
                    extra={
                        "cached": report.cached,
                        "candidates": report.candidates_considered,
                        "eligible": report.eligible_candidates,
                        "analysis_pending": report.pending_analysis_candidates,
                        "selected": len(report.manifest.get("scenarios") or []),
                        # G1 사고(후보 0 이 조용히 8/10~8/23 미발견) 재발 방지 — 후보 파일
                        # 선택 근거·거부 사유를 로그 축에도 각인한다(JSON-safe dict 로 변환).
                        "candidate_source": report.candidate_source.to_dict(),
                        "candidate_reject_reasons": dict(report.candidate_reject_reasons),
                    },
                )
            except Exception as exc:
                failure_count += 1
                _log_failsoft_failure(
                    failure_count,
                    warn_key="us_shadow_plan_failed",
                    debug_key="us_shadow_plan_still_failed",
                    error=exc,
                )
            if self._stop.wait(self._interval):
                return


class _UsShadowRuntimeScheduler:
    """Crash-restarting owner for the US selected/comparison quote loop."""

    def __init__(self, settings: Settings, *, stop: threading.Event) -> None:
        self._settings = settings
        self._stop = stop

    def _external_context_stamp_fn(self):
        """G7 합성 루트: us_trade 는 계층 경계상 trade.infra/entry 를 import 못 하므로
        (test_us_layer_boundary AST 강제) 스탬프 생산자를 여기서 조립해 주입한다 — KR shadow 와
        같은 SSOT·같은 mode 실값("counterfactual")·시장 축은 US(S3-3).

        조립 실패(모듈 import·state root 해석) = ``None`` 반환 = **스탬프 없이 러너는 돈다**.
        스탬프는 관측물이고 US shadow 매매 루프의 생존이 우선이라, 관측 배선 하나가 러너를
        못 띄우는 경로를 만들지 않는다(safety-auditor S3-1). 생산자 자체의 런타임 예외는 스탬프
        모듈이 이미 fail-soft 로 삼킨다.
        """
        try:
            from stockbot.app.runtime.external_context_stamp import (
                MARKET_US,
                external_context_entry_stamp,
            )
            from stockbot.shared.paths import resolve_state_dir

            state_root = resolve_state_dir(self._settings)
        except Exception as exc:
            log.warning(
                "us_shadow_external_context_stamp_unavailable",
                extra={"error": repr(exc)[:200]},
            )
            return None

        def _stamp(symbol: str) -> dict | None:
            return external_context_entry_stamp(
                state_root, mode="counterfactual", symbol=symbol, market=MARKET_US,
            )

        return _stamp

    def run(self) -> None:
        failure_count = 0
        while not self._stop.is_set():
            try:
                # import 도 crash-restart 루프 **안**이다(S3-1): 여기서 터지면 스케줄러 스레드가
                # 조용히 죽고 US shadow 가 통째로 사라진다 — fail-soft 로그·백오프 경유로 잠근다.
                from stockbot.app.us_shadow_runner import run_loop

                run_loop(
                    self._settings,
                    stop=self._stop,
                    external_context_stamp=self._external_context_stamp_fn(),
                )
                return
            except Exception as exc:
                failure_count += 1
                _log_failsoft_failure(
                    failure_count,
                    warn_key="us_shadow_runtime_failed",
                    debug_key="us_shadow_runtime_still_failed",
                    error=exc,
                )
                if self._stop.wait(min(30.0, float(2 ** min(failure_count - 1, 5)))):
                    return


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="stockbot.app.runner",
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
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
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

    # 세션 인지 절전(owner 2026-08-01 "24시간 계속 뭔가를 시킬필요가 없을거같아"): 데몬 주기를
    # 국면(KR 세션/미장/전부 닫힘)에 맞춘다. KR 휴장 판정은 load_idle_policy 가 XKRX 캘린더
    # (exchange-calendars, 대표님 승인 2026-08-02 — 런타임 KRX 호출 0)로 자동 보강하고, import
    # 실패 시 요일+시각 폴백. 정본 세션 판정은 여전히 KIS trading_calendar(관측 루프 주입).
    # wake 시각 = 스캔 슬롯 시작(_SCAN_SLOTS 단일 소스) — 절전 대기가 슬롯 경계를 건너뛰지 않게.
    idle_plan_fn = load_idle_policy(
        settings, wake_hhmm_kst=tuple(start for _key, _mode, start, _expiry in _SCAN_SLOTS),
    )

    # S6-A(D4): surface export daemon (shadow/live 공통) — durable 소스에서 표면 스냅샷을 주기 export.
    # Fail-soft: export 스레드의 어떤 실패도 trade tick 을 차단하지 않는다(자체 try/except + daemon).
    surface_exporter = _SurfaceExportScheduler(settings, stop=stop, idle_plan_fn=idle_plan_fn)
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
        interpreter = _InterpretationScheduler(settings, stop=stop, idle_plan_fn=idle_plan_fn)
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
    from stockbot.app.runtime.observe_loop import _ALERT_LOG_NAME
    from stockbot.app.runtime.run_mode import RunMode, resolve_partition
    from stockbot.app.runtime.supervisor import supervise
    from stockbot.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR
    from stockbot.surface.notify import make_alert_sink
    from stockbot.surface.telegram.notifier import BackgroundNotifier, TelegramNotifier

    run_mode = RunMode.COUNTERFACTUAL if mode == "shadow" else RunMode.LIVE
    partition = resolve_partition(
        run_mode,
        state_root=settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR,
        log_root=settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR,
    )
    from stockbot.surface.delivery_receipt import make_delivery_receipt_sink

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

    # US Shadow is a separate capital track.  The LLM producer and quote books are isolated so a
    # slow local-model call cannot pause exits/marks in selected, baseline, or not-selected books.
    if mode == "shadow":
        us_plan_scheduler = _UsShadowPlanScheduler(settings, stop=stop)
        threading.Thread(
            target=us_plan_scheduler.run,
            name="us-shadow-plan",
            daemon=True,
        ).start()
        us_runtime_scheduler = _UsShadowRuntimeScheduler(settings, stop=stop)
        threading.Thread(
            target=us_runtime_scheduler.run,
            name="us-shadow",
            daemon=True,
        ).start()

    # 스캔러는 3회 give-up을, 장전 계획 데몬은 연속 실패 임계를 운영자 알림으로 올려야 한다.
    # 알림 sink 조립 전에 스레드를 먼저 띄우면 부팅 직후 실패가 로그에만 남는 race가 생긴다.
    if not args.no_scan:
        premarket_publisher = _PremarketPlanPublisher(settings, stop=stop, alert=alert)
        threading.Thread(
            target=premarket_publisher.run,
            name="premarket-plan",
            daemon=True,
        ).start()
        # env_file: US 슬롯이 띄우는 자식 스캔이 **러너와 같은 env 파일**을 로드하도록 그대로 전달
        # (자식의 cwd 상대 기본 해소에 의존하지 않는다).
        scheduler = _ScanScheduler(
            settings, stop=stop, alert=alert, env_file=args.env_file, notify=notifier.send,
        )
        # Assigned after construction so alternate scheduler implementations used by boot probes
        # keep the long-standing constructor contract.
        scheduler._post_premarket = premarket_publisher.request
        scan_thread = threading.Thread(target=scheduler.run, name="scan", daemon=True)
        scan_thread.start()

    from stockbot.app.runtime.runtime_manifest import (
        build_runtime_identity,
        mark_runtime_stopped,
        process_started_at_utc,
        write_runtime_running,
    )
    from stockbot.shared.paths import resolve_state_dir
    from stockbot.shared.utils.time_utils import utc_now_iso

    expected_threads = ["surface-export", "watchlist-intake"]
    if mode == "shadow":
        expected_threads.extend(("us-shadow-plan", "us-shadow"))
    if not args.no_scan:
        expected_threads.extend(("scan", "premarket-plan"))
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
        identity=build_runtime_identity(settings),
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
