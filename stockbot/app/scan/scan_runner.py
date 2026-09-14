"""장전/장중 스캔 진입점 (트레이드 코어 in-process 스케줄러 + 수동 one-shot CLI).

**스케줄 스캔의 유일 경로 = trade.infra.runner 의 in-process ``_SCAN_SLOTS`` 스케줄러**(premarket/
orb/intraday/measurement 슬롯, restart_bot.sh SCAN_SLOTS 와 byte-parity). 이 모듈은 그 스케줄러가
lazy import 로 구동하며, 수동 one-shot 실행은 CLI 로도 가능하다(구 launchd scan plist 3종은 S7-W3
에서 폐기 — 스케줄은 러너 스레드가 흡수). 성분은 100% trade/* — discord 라이브러리 의존 0(코어 귀속).

이 모듈은 **얇은 CLI/진입점**이다(W5-I2, 2026-07-17 역할 분리):
- 스캔 실행 오케스트레이션(라이브/측정 provider 조립·펀넬·영속) = ``trade.infra.scan_orchestration``
- profile 해석(시각/legacy 모드 → 실행 가능 ScanProfile) = ``trade.infra.scan_profile_resolver``
두 모듈의 공개 심볼은 이 모듈에서 re-export 되어 기존 ``from trade.infra.scan_runner import …`` 호출부
(runner·krx_ohlcv_cache·tests)가 그대로 동작한다(거동보존·byte-identical 추출).

Usage(수동 one-shot):
    python -m trade.infra.scan_runner --env-file env/trade.env

Boot(CLI):
    1. load_env(--env-file)  — 기본 env/trade.env(계좌 보유 trade 프로세스 env)
    2. TraderEnvGuard.check() — KIS_ENV·prod+ENABLE_TRADING 정합(D1: 스캐너-키 방화벽 폐지)
    3. 러너 heartbeat 신선 감지 시 CLI 거부 — 가동 중 러너와의 큐레이션 레이스 차단(--force 로 우회)
    4. build_live_provider() → run_scan_once() — 펀넬 1회 + candidate 파일 + reject jsonl 영속
"""
from __future__ import annotations

import argparse

from stockbot.app.runtime.heartbeat import (
    HEARTBEAT_LOOPS,
    RUNNING,
    heartbeat_age_seconds,
    read_heartbeat,
)
from stockbot.app.scan.scan_orchestration import (
    _SCAN_NET_TIMEOUT_S,
    WATCH_UNIVERSE,
    _export_sector_rs_snapshot,
    _install_scan_net_timeout,
    _load_universe_params,
    _shared_quote_client_or_none,
    build_board_context_provider,
    build_broker_provider,
    build_credit_provider,
    build_disclosure_provider,
    build_factor_momentum_provider,
    build_fundamentals_provider,
    build_live_intraday_provider,
    build_live_provider,
    build_market_breadth_provider,
    build_market_ohlcv_cache,
    build_news_provider,
    build_order_book_provider,
    build_rs_rating_provider,
    build_sector_rs_provider,
    build_status_provider,
    execute_live_scan,
    execute_measurement_scan,
    run_measurement_scan_once,
    run_scan_once,
)
from stockbot.app.scan.scan_profile_resolver import (
    _holiday_downgraded_profile,
    current_scan_mode,
    resolve_runnable_scan_profile,
)
from stockbot.markets.kr.calendar.market_session import ScanProfile
from stockbot.shared.paths import resolve_state_dir
from stockbot.shared.utils.env_loader import (
    Settings,
    TraderEnvGuard,
    load_env,
    reject_legacy_shared_dirs,
)
from stockbot.shared.utils.logging import configure_logging, get_logger

log = get_logger(__name__)

# 분리된 오케스트레이션/profile 심볼을 이 진입점에서 re-export(기존 import 경로 완전 호환·W5-I2).
__all__ = [
    "WATCH_UNIVERSE",
    "_SCAN_NET_TIMEOUT_S",
    "_export_sector_rs_snapshot",
    "_holiday_downgraded_profile",
    "_install_scan_net_timeout",
    "_load_universe_params",
    "_shared_quote_client_or_none",
    "build_board_context_provider",
    "build_broker_provider",
    "build_credit_provider",
    "build_disclosure_provider",
    "build_factor_momentum_provider",
    "build_fundamentals_provider",
    "build_live_intraday_provider",
    "build_live_provider",
    "build_market_breadth_provider",
    "build_market_ohlcv_cache",
    "build_news_provider",
    "build_order_book_provider",
    "build_rs_rating_provider",
    "build_sector_rs_provider",
    "build_status_provider",
    "current_scan_mode",
    "execute_live_scan",
    "execute_measurement_scan",
    "main",
    "resolve_runnable_scan_profile",
    "run_measurement_scan_once",
    "run_scan_once",
]


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="트레이드 코어 장전 스캔 1회 실행")
    parser.add_argument("--env-file", default="env/trade.env",
                        help="Path to the trade env (default: env/trade.env)")
    parser.add_argument(
        "--force", action="store_true",
        help="러너 가동 중(heartbeat 신선)에도 수동 스캔 강행 — 큐레이션 레이스 위험 감수(owner 수동 판단).",
    )
    parser.add_argument("--market", default="KR")
    parser.add_argument("--scan-mode", default="PREMARKET", help="(legacy) candidate.v1 scan_mode")
    parser.add_argument(
        "--profile",
        default="premarket_daily",
        choices=[str(p) for p in ScanProfile],
        help="ScanProfile (SCAN-2). 스케줄은 명시 profile 사용(시각 auto-resolve 금지). "
        "premarket_daily/close_review/intraday_hot 실행 가능; nxt_pre/nxt_after는 "
        "signal funnel 미배선(slice B) fail-loud, off는 비실행.",
    )
    parser.add_argument("--top-n", type=int, default=None,
                        help="기본: 거래 스캔 10 / --measurement 30")
    parser.add_argument(
        "--measurement", action="store_true",
        help="측정-전용 소형주 스캔(M-INTAKE, WATCH_UNIVERSE 낮은 하한·trade-inert). 출력은 "
        "측정 dir(data/learning/measurement_*)로만 — 거래 candidates와 구조적 분리(누수 fail-closed). "
        "--profile은 무시(EOD CLOSE 고정). 러너 measurement 슬롯 평일 16:10 KST 1회.",
    )
    parser.add_argument("--log-json", action="store_true")
    return parser.parse_args(argv)


# 러너 heartbeat 가 이보다 신선하면 트레이드 러너가 '가동 중'으로 판정(5분). 정상 루프는 2~5초마다
# 틱하므로 5분 무갱신이면 크래시/정지로 본다(heartbeat_check 의 180s stale 임계와 같은 계열).
_RUNNER_LIVE_THRESHOLD_SEC = 300.0


def _runner_is_live(settings: Settings) -> str | None:
    """가동 중인 트레이드 러너를 heartbeat 로 감지 — 신선한 running loop 가 있으면 판별 문자열, 없으면 None.

    러너(trade.infra.runner)의 트레이드 tick(shadow=observe / live=order)은 매틱마다 heartbeat 를 찍는다
    (HEARTBEAT_LOOPS). status=='running' 이고 나이 <= 임계면 프로세스가 살아 있다 — 이때 수동 CLI 스캔이
    같은 시나리오 큐/후보/reject 원장에 동시 기록하면 cross-process 큐레이션 레이스가 난다(S6 잔여 2).
    clean stop(status=='stopped') 이나 stale(크래시로 running 인 채 나이 초과) heartbeat 는 '가동 중' 이
    아니다(오탐 차단 — heartbeat 모듈의 실제 status·나이 판정을 그대로 재사용, mtime 추측 아님)."""
    state_root = resolve_state_dir(settings)
    for loop in HEARTBEAT_LOOPS:
        hb = read_heartbeat(state_root, loop)
        if hb is None or hb.get("status") != RUNNING:
            continue
        age = heartbeat_age_seconds(hb)
        # 손상 타임스탬프(status==running 인데 나이 파싱 불가) = MISSING 이 아니라 UNREADABLE —
        # 러너가 실제 가동 중일 수 있으므로 보수 방향(차단)으로 취급(kill_switch MISSING≠UNREADABLE
        # 교훈과 동형). 콜드 부재(hb None)·clean stop·stale 만이 정당한 not-live.
        if age is None:
            return f"{loop} loop, running but timestamp unreadable (conservative)"
        if age <= _RUNNER_LIVE_THRESHOLD_SEC:
            return f"{loop} loop, {age:.0f}s ago"
    return None


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    settings = load_env(args.env_file)

    try:
        TraderEnvGuard.check(settings)
        reject_legacy_shared_dirs(settings)  # D5: SHARED_* env 폐기 — fail-loud
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        return 1

    configure_logging(level="INFO", json_output=args.log_json)

    # cross-process 큐레이션 레이스 마감(S7-W3): 러너가 가동 중이면 수동 CLI 스캔을 거부한다 —
    # 스케줄 스캔은 러너 _SCAN_SLOTS 가, on-demand 는 /scan refresh 마커가 유일 경로. --force 로 우회.
    live = _runner_is_live(settings)
    if live is not None and not args.force:
        log.critical(
            "러너 가동 중 (%s) — 수동 스캔 대신 /scan refresh 마커를 사용하라. "
            "강행하려면 --force (큐레이션 레이스 위험 감수).", live,
        )
        return 2
    if live is not None:
        log.warning("러너 가동 중 (%s)이나 --force 로 강행 — 큐레이션 레이스 위험", live)
    # 외부 시세 응답 대기 hang 방지 — 이 독립 스캔 프로세스 전역에만(봇 프로세스와 분리).
    _install_scan_net_timeout()
    if args.measurement:
        # 측정-전용 분기: profile 무시(EOD CLOSE 고정), top_n 기본 30(thesis 채널 > 거래 10).
        top_n = args.top_n if args.top_n is not None else 30
        log.info(
            "scan_runner booting (measurement)",
            extra={"market": args.market, "top_n": top_n, "net_timeout_s": _SCAN_NET_TIMEOUT_S},
        )
        execute_measurement_scan(settings, market=args.market, top_n=top_n)
        return 0
    profile = ScanProfile(args.profile)
    log.info(
        "scan_runner booting",
        extra={"market": args.market, "profile": str(profile), "net_timeout_s": _SCAN_NET_TIMEOUT_S},
    )
    # 스케줄은 명시 profile 사용(시각 auto-resolve 금지). 구 08:30 launchd(현행 러너 슬롯 06:30/08:00)가 NXT_PRE(08:00-08:50)로
    # 잘못 떨어져 runnable=False fail-loud 되는 것을 방지(GPT structure 지적). premarket_daily는
    # daily_bars만 요구 → KRX provider로 통과.
    execute_live_scan(
        settings,
        market=args.market,
        profile=profile,
        # 관찰 후보군 = scout-gate 통과한 유력 후보 전부(임의 top-10 컷 폐기). env SCAN_TOP_N로 튜닝
        # (기본 60=오늘 scout 통과 ~44 + 여유, rate-limit 안전상한). CLI --top-n이 있으면 그게 우선.
        # candidate 파일=워치리스트 계약(매수신호 아님)이라 넓혀도 됨; 진입은 트레이더 게이트가 제한.
        top_n=args.top_n if args.top_n is not None else settings.get_int("SCAN_TOP_N", 60),
        capture_rejects=True,  # launchd 스케줄 = Track2 reject 데이터 영속
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
