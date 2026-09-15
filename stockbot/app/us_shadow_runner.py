"""US shadow 매매 러너 v1 (U4) — 후보 로드 → 시나리오 등록 → tick 폴링 (실주문 0).

Usage:
    .venv/bin/python -m us_trade.infra.us_shadow_runner --once          # tick 1회
    .venv/bin/python -m us_trade.infra.us_shadow_runner --loop         # 정규장 폴링 루프

env(us_scan_runner 동형 해석·전부 운용 파라미터·shadow 조정 대상):
  US_SHADOW_EQUITY_USD        default 100000  (US 섀도우 명목 자본 — 사이징·합산 NAV 의 US 항)
  US_SHADOW_RISK_PCT          default 0.5     (1R 예산 % — shared SizingParams 문헌 prior 동일)
  US_SHADOW_MAX_POSITION_PCT  default 20.0
  US_SHADOW_MAX_SCENARIOS     default 10      (동시 계획 상한 — 후보 랭킹 순)
  US_SHADOW_POLL_SEC          default 10.0    (--loop 폴링 주기)
  US_SHADOW_MAX_COST_R        default 0.35    (계획 왕복비용/총리스크 상한 · inf = 해제)
  US_SHADOW_MIN_STOP_ATR      default 0.5     (계획 스톱거리 하한의 ATR 배수 · 0 = 해제)
  US_SHADOW_MAX_PER_SECTOR    default 2       (섹터당 동시 계획 상한 · 0 = 해제)
  US_SHADOW_BAND_WAIT_MAX_TICKS default 6     (밴드 안 "더 좋은 자리" 대기 상한 틱 · 0 = 대기 끔)
  US_SHADOW_BAND_WAIT_GAP_ATR   default 0.3   (대기 임계 — 남은 개선 여지의 ATR 배수)
계획 게이트 3종은 ``UsPlanGates.from_settings`` 로 **한 번** 읽어 권위 book 과 비교 arm 이 같은
객체를 쓴다(us_trade.entry.us_scenario — 산식·prior 근거는 그 모듈 상수 주석).

거동: 최신 US 후보 파일(candidate.v1)을 파싱해 시드 매칭 시나리오를 등록(심볼당 1계획·D-day 유효)
→ tick 마다 활성 심볼(현재가 필요한 pending+open)만 KIS 현재가 폴링(rate 페이싱 = client limiter)
→ fill/manage 평가 → book atomic 영속 + TradeEvent 원장. **진입 fill 도 관리·청산 평가도 REGULAR
세션에서만** 한다(관측가가 정규장 가격일 때만 limit touch·스톱 체결의 의미가 있다 — 시간외 =
관측만·전역 research §12 v1 권고). 후자는 DK-18 S1(2026-09-02 PBA 실사고 — 19:17 ET 시간외 프린트
45.0 이 205주를 STOP_MARKET_EXIT · 그날 정규장 저가 48.44 · net -$788.75)로 KR SH-10
(``is_kr_manage_session``) 파리티가 됐다: 시간외 폴은 mark 만 갱신하고 관리 격자는 다음 REGULAR
첫 틱으로 유예하며, 유예 사실을 ``summary["manage_deferred"]`` + ``us_shadow_manage_deferred_
off_session`` 로그로 각인한다(조용한 무평가 금지). **장외 폴은 판정을 하나도 하지 않는다** —
관리 격자뿐 아니라 계획 무효화 reap 과 ``seen_above`` 각인까지 정규장 전용이다(safety-auditor F1:
시간외 프린트가 그날 계획을 죽이거나 체결 자격을 확정하던 비대칭을 제거). 무시세 강제청산도
**정규장 관측 mark** 로만 체결가를 만들고, 그 틱의 quote 시도 **뒤에** 평가한다(codex 교차검수 S1 —
살아난 시세가 있으면 지난 mark 로 자르지 않는다). 체결가로 쓸 수 없는 mark 는
``summary["stale_close_deferred"]`` 로 각인한다.

관리는 전량청산 하나가 아니라 KR 파리티 사다리다(G8 — 규칙·우선순위 SSOT =
``us_trade.manage.us_shadow_book.UsShadowBook._manage_open_position``): TP1/TP2 부분익절 · 본전
래칫 · RUNNER 트레일 · 계획 target/스톱/time-stop 전량청산. 따라서 ``summary["exits"]`` 에는
전량 청산뿐 아니라 ``SYM tp1_partial<qty>@price`` 같은 **부분** 청산 leg 도 실린다(같은 심볼이 여러
tick 에 걸쳐 여러 번 등장할 수 있고, 그 심볼은 잔량 관리를 위해 계속 폴링 대상이다). 비교 arm 3종은
같은 book 클래스를 쓰므로 관리 규칙이 자동으로 동일하다(arm 별 분기 없음 = 대칭 유지).

신규 진입 보류 게이트 2종(보수화 전용 — 등록·사다리 체결만 멈추고 정규장 관리·청산은 계속):
  * kill switch(G9) — US state root ``kill_switch.json`` **과 KR state root 의 같은 이름 파일**을
    매 틱 재읽기(어느 쪽이든 ACTIVE/판독불가면 보류 — 자본이 하나인데 스위치가 시장마다 따로 놀면
    안 된다). 주문 러너와 같은 파일·손상 = fail-safe ACTIVE.
  * 단일 장부 리스크(S2-B ②) — KR+US 합산 NAV(KRW·FX 환산) 분모로 일손실·누적 DD·gross·총-R heat
    를 KR 진입 게이트와 **같은 판정식·같은 env 임계**로 판정한다. 환율 미확보/낡음은 분모를 만들 수
    없다는 뜻이라 등록 자체를 보류한다(``fx_stale``).
  * 이벤트 임박(G10) — 오늘/내일(KST) 주요 미 경제지표 발표(us_market_brief 캐시 3상 판독:
    부재 = inert · 판독 실패 = ``EVENT_GATE_UNREADABLE`` 보류, safety-auditor S3-8).
사유는 tick 요약 ``entry_gate`` 와 경고 로그에 각인한다(조용한 0 금지). 정규장에서 pending limit이
실제로 touch됐지만 이 게이트 때문에 체결되지 않은 armed 기회는 ``entry_deny.v1``에 영속한다.
심볼 단위 실패는 ``summary["failed"]``·``failed_symbols``(권위 book)와 arm 별 ``failed``(비교 arm)로
분리 계상한다.
"""
from __future__ import annotations

import logging
import math
import sys
import threading
import time
from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, replace
from datetime import UTC, date, datetime
from pathlib import Path

from stockbot.analysis.us_market_brief import (
    EVENT_GATE_UNREADABLE,
    read_us_event_soon,
    us_event_window_stamp,
)
from stockbot.app.runtime.run_mode import RunMode, resolve_partition
from stockbot.app.runtime.shadow_lifecycle import load_shadow_sizing_context
from stockbot.app.us_scan_runner import env_float, resolve_env_file
from stockbot.app.us_shadow_approval import (
    UsAnalysisIdentity,
    UsShadowApprovalError,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
    UsShadowComparisonGate,
    load_us_analysis_identity,
)
from stockbot.entry.us_entry_band import (
    DEFAULT_US_BAND_WAIT_GAP_ATR,
    DEFAULT_US_BAND_WAIT_MAX_TICKS,
    US_BAND_TRANSITION_STEM,
    UsBandTransitionRecord,
)
from stockbot.execution.us_shadow_book import (
    ExternalContextStampFn,
    UsEntryRiskGate,
    UsFillGateReject,
    UsPendingLeg,
    UsShadowBook,
    us_manage_params,
)
from stockbot.learning.us_entry_deny import (
    DENY_STAGE_FILL_GATE,
    UsEntryDenyLedger,
    UsEntryDenyRecord,
)
from stockbot.learning.us_trade_journal import UsTradeJournalWriter, us_counterfactual_dir
from stockbot.markets.kr.sources.night_market import (
    USDKRW_YAHOO_SYMBOL,
    fetch_yahoo_quotes,
)
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import UsSessionPhase
from stockbot.markets.us.sources.kis_us_quote_feed import build_us_quote_client, fetch_us_quote
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.us_market_clock import us_phase
from stockbot.portfolio.capital_accounting import (
    KrSideUntrusted,
    ShadowSideTotals,
    compose_shadow_nav_krw,
    read_kr_core_committed_krw,
    read_kr_shadow_side,
)
from stockbot.portfolio.us_core_rebalance import (
    SKIP_OFF_SESSION as CORE_SKIP_OFF_SESSION,
)
from stockbot.portfolio.us_core_rebalance import (
    SKIP_PARAMS_ENV_INVALID as CORE_SKIP_PARAMS_ENV_INVALID,
)
from stockbot.portfolio.us_core_rebalance import (
    STATUS_SKIPPED as CORE_STATUS_SKIPPED,
)
from stockbot.portfolio.us_core_rebalance import UsCoreParams, run_us_core_lane
from stockbot.position.models import load_manage_params
from stockbot.risk.kill_switch import KILL_SWITCH_FILE, resolve_kill_switch_path
from stockbot.risk.kill_switch import read_active as kill_switch_active
from stockbot.risk.portfolio_gates import (
    cumulative_drawdown_breached,
    daily_loss_breached,
    unrealized_mark_krw,
)
from stockbot.risk.risk_engine import load_portfolio_risk_limits
from stockbot.scenario.us_scenario import UsPlanGates, UsShadowSizing, build_us_scenarios
from stockbot.shared.contracts.candidate_schema import parse_candidate_file
from stockbot.shared.contracts.shadow_comparison import (
    SELECTION_SOURCE_LLM,
    ShadowComparisonArm,
)
from stockbot.shared.contracts.watchlist import (
    WATCHLIST_ACTION_MONITOR,
    WATCHLIST_ACTION_SETUP_WAIT,
)
from stockbot.shared.paths import (
    DATA_LEDGER_DIR,
    DATA_OBSERVE_DIR,
    resolve_state_dir,
    shadow_book_path,
    shadow_comparison_book_dir,
    us_market_ohlcv_cache_dir,
    watchlist_path,
)
from stockbot.shared.us_paths import US_DATA_LEDGER_DIR, US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from stockbot.shared.utils.log_partition import append_dated_jsonl
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.shared.watchlist import (
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    add_registration,
    is_persistent_watchlist_record,
    prune,
    remove_registration,
    set_action_state,
)
from stockbot.strategies.us_catalog import match_seed
from stockbot.structure.swings import nearest_swing_levels

logger = logging.getLogger(__name__)

US_SHADOW_BOOK_FILENAME = "us_shadow_book.json"
# CORE 레인 원장 파티션. ``us_counterfactual_dir`` 이 만드는 디렉토리 이름과 **같은 값**이어야
# 단타/스윙 원장과 CORE 원장이 같은 파티션 아래 나란히 놓인다(백업·격리 경계 일치).
US_CORE_LEDGER_MODE = "counterfactual"
US_WATCHLIST_STALE_DAYS = 5
US_WATCHLIST_RETENTION_DAYS = 30
# G9: US kill 상태 파일명 — us_order_runner.US_KILL_SWITCH_FILENAME 과 **같은 파일**(같은 US state
# root). 이름 자체는 KR 과 공유하는 상수(``risk.kill_switch.KILL_SWITCH_FILE``)에서 가져온다 —
# 두 시장이 같은 파일명 규약을 쓰고, S2-B ② 부터 **판독도 교차**한다(어느 쪽이든 ACTIVE 면 US
# 신규 진입 보류). 파일이 둘인 이유는 각 시장 러너가 자기 루트에서 auto-trip 해야 하기 때문이다.
# 드리프트 잠금 = tests/unit/test_us_shadow_book.py::TestEntryHoldGates::
# test_kill_filename_matches_the_order_runner_file.
US_KILL_SWITCH_FILENAME = KILL_SWITCH_FILE
# 계획 게이트 env 오설정 시의 진입 보류 사유(typed — entry_deny 원장·요약 공통 어휘).
US_PLAN_GATE_ENV_INVALID = "plan_gate_env_invalid"
# 틱 경로 수치 env(사이징·명목자본·대기 knob) 오설정 — 같은 어휘 계열의 진입 보류 사유.
US_SIZING_ENV_INVALID = "sizing_env_invalid"
# ── S2-B ② 단일 장부 진입 보류 사유(같은 typed 어휘 계열 — entry_deny 원장·요약 공통) ────────
# 환율 미확보/낡음 = **분모를 만들 수 없다**. 1.0 이나 마지막 값으로 밀고 나가면 US 노출이 KR 장부
# 옆에 잘못된 크기로 얹혀 합산 캡이 의미를 잃는다 → 신규 진입만 보류(관리·청산은 계속).
US_NAV_FX_STALE = "fx_stale"
# NAV 조립 자체가 불가(명목자본 비유한/<=0 등) — 0 강등 금지·fail-safe 보류.
US_NAV_UNAVAILABLE = "nav_unavailable"
# KR+US 합산 일손실/누적 DD 한도 위반(KR 진입 게이트와 **같은 판정식·같은 env 임계**).
US_PORTFOLIO_DAILY_LOSS = "portfolio_daily_loss_breached"
US_PORTFOLIO_DRAWDOWN = "portfolio_drawdown_breached"

# USD/KRW 판독 TTL(초) — 야간 축(NightMarketProvider)과 같은 90s 예의. 이 캐시는 프로세스 전역이고
# 마지막 성공값·그 값의 거래소 시각(``as_of``)을 보존한다(조회 1회 실패로 게이트가 꺼지지 않게).
_USDKRW_TTL_SEC = 90.0
# ``as_of`` 나이 상한. 금요일 종가가 월요일 장중까지 살아 있으면 그건 "현재 환율"이 아니다 —
# 6시간을 넘으면 stale 로 보고 **등록 자체를 보류**한다(옛 값을 방금 값으로 위장하지 않는다).
_USDKRW_MAX_AGE_SEC = 6 * 3600.0
_usdkrw_cache: dict[str, object] = {"at_mono": None, "rate": None, "as_of": None}
# 운영(권위) book 의 **내부 라우팅 키**. 코호트 라벨이 아니다 — 운영 선택의 출처는 날마다
# LLM_SELECTED / DETERMINISTIC_FALLBACK 로 갈리므로(shadow_comparison.SELECTION_SOURCES) 그 값은
# 계획별 승인 계보에서 읽어 원장에 각인한다(:func:`_leg_selection_source`). 여기에 "LLM_SELECTED"
# 를 박아 두면 fallback 날의 기록이 전부 LLM 코호트로 귀속된다(safety-auditor S5-③ #4).
OPERATIONAL_BOOK_KEY = "OPERATIONAL"
# 사유별로 요약에 싣는 대표 detail 건수. 계획 계층은 사유마다 수치(cost_r=1.017 cap=0.350 …)를
# 이미 계산해 두는데 러너가 카운트만 집계하면 그 수치가 사라져 "왜 오늘 계획이 0인가"를 사람이
# 재현할 수 없다. 전건을 싣지 않는 이유 = 요약이 로그 한 줄과 tick 반환값이라 무제한 성장이
# 곤란해서이며, 후보가 랭킹 순이므로 상위 N 이 대표성이 가장 높다(전체 건수는 카운트가 보존).
US_GAP_DETAIL_TOP_N = 3

ManagementSwingLookup = Callable[[Sequence[str]], Mapping[str, float]]
# 환율 판독 seam: ``() -> (rate, as_of_iso)``. 미주입 = 아래 Yahoo 캐시 판독기.
FxQuoteFn = Callable[[datetime], tuple[float | None, str | None]]


def _usdkrw_from_rows(rows: object) -> tuple[float | None, str | None]:
    """``fetch_yahoo_quotes`` 출력에서 ``KRW=X`` 행 추출 → ``(환율, 거래소 최종 체결시각)``.

    유한 > 0 이 아니면 ``(None, None)`` — 0/음수/NaN 을 환율로 쓰면 NAV 가 통째로 날조된다.
    """
    for row in rows if isinstance(rows, list) else []:
        if not isinstance(row, Mapping) or row.get("symbol") != USDKRW_YAHOO_SYMBOL:
            continue
        rate = row.get("current")
        if isinstance(rate, (int, float)) and not isinstance(rate, bool):
            value = float(rate)
            if math.isfinite(value) and value > 0.0:
                as_of = row.get("market_time_utc")
                return value, (as_of if isinstance(as_of, str) and as_of else None)
    return None, None


def _fx_age_sec(as_of: str | None, now: datetime) -> float | None:
    """``as_of``(ISO UTC) 기준 나이(초). 파싱 불가/부재 = ``None``(= 나이 미확인 → stale 취급)."""
    if not as_of:
        return None
    try:
        moment = datetime.fromisoformat(as_of)
    except ValueError:
        return None
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    return (now - moment).total_seconds()


def _usdkrw_quote(now: datetime) -> tuple[float | None, str | None]:
    """USD/KRW 현재 환율 + ``as_of``. TTL 90s 캐시 · 조회 실패 시 마지막 성공값 유지.

    반환 ``(None, as_of)`` = 이 틱에 쓸 수 있는 환율이 없다(부재 또는 ``as_of`` 6시간 초과).
    ``as_of`` 는 사유 표기용으로 그대로 돌려준다(무엇이 낡았는지 요약에 남는다).
    """
    at_mono = _usdkrw_cache.get("at_mono")
    if not isinstance(at_mono, float) or (time.monotonic() - at_mono) >= _USDKRW_TTL_SEC:
        try:
            rows = fetch_yahoo_quotes(((USDKRW_YAHOO_SYMBOL, "USD/KRW"),))
        except Exception as exc:   # 조회 실패는 마지막 성공값을 남긴다(다음 틱 재시도)
            logger.warning("us_shadow: USD/KRW 조회 실패 — 마지막 값 유지: %s", repr(exc)[:200])
            rows = []
        rate, as_of = _usdkrw_from_rows(rows)
        if rate is not None:
            _usdkrw_cache.update({"at_mono": time.monotonic(), "rate": rate, "as_of": as_of})
    rate = _usdkrw_cache.get("rate")
    as_of = _usdkrw_cache.get("as_of")
    as_of = as_of if isinstance(as_of, str) else None
    if not isinstance(rate, float):
        return None, as_of
    age = _fx_age_sec(as_of, now)
    if age is None or age > _USDKRW_MAX_AGE_SEC:
        return None, as_of
    return rate, as_of


def _us_side_totals(book: UsShadowBook, *, equity_usd: float) -> ShadowSideTotals:
    """US 섀도우 장부 → 통화 중립 합계(USD). 미실현은 관측 mark 가 있는 포지션만(날조 금지)."""
    return ShadowSideTotals(
        nominal_equity=equity_usd,
        realized_net_total=book.realized_net_usd_total,
        realized_net_today=book.realized_net_usd_today,
        unrealized=unrealized_mark_krw(
            # 장외 프린트로 NAV 를 마크하지 않는다(``force_close_stale`` 과 같은 규율): 정규장
            # 관측이 아닌 mark 는 mark 없음(honest-absent)으로 제외한다 — 얇은 시간외 호가가
            # 분모·일손익을 흔들면 그 틱의 한도 판정이 존재한 적 없는 가격 위에 선다.
            (
                pos.last_price
                if pos.last_price > 0.0
                and pos.last_price_phase == UsSessionPhase.REGULAR.value
                else None,
                pos.avg_price,
                pos.qty,
            )
            for pos in book.positions.values()
        ),
        gross=book.gross_notional_usd(),
        open_risk=book.aggregate_open_risk_usd(),
    )


# 프로세스당 1회만 kill 경로를 각인하기 위한 최소 상태(같은 쌍은 다시 찍지 않는다).
_kill_paths_logged: set[tuple[str, str]] = set()
# 오설정 env 키의 **상태 변화**만 로그로 남기기 위한 최소 상태(매 틱 같은 줄 반복 금지).
_env_invalid_logged: set[str] = set()


def _tick_env_float(
    settings: Settings, key: str, default: float, *, invalid: list[str],
) -> float:
    """틱 경로 수치 env 판독 — 오설정이 **틱을 죽이지 못하게** 사유로 강등한다.

    ``us_scan_runner.env_float`` 은 비수치에 ``SystemExit``(BaseException)을 던진다. 부팅 검증
    에서는 옳지만 이 함수는 매 틱 경로에 있고, 러너 감시 스레드의 ``except Exception`` 은
    BaseException 을 잡지 못한다 — threading 이 스레드 안의 ``SystemExit`` 을 조용히 삼키므로
    경고 0·재시작 0 으로 US shadow 루프가 사라지고 **보유 포지션의 스톱·time-stop·stale
    강제청산이 영구 미평가**가 된다(env 파일의 ``100,000`` 쉼표 하나면 충분하다).

    그래서 여기서는 문서화된 기본값으로 관리·청산 틱을 계속 돌리되 그 키를 ``invalid`` 에 적어
    호출자가 :data:`US_SIZING_ENV_INVALID` 로 **신규 진입만** 보류하게 한다(``plan_gates is None``
    → ``US_PLAN_GATE_ENV_INVALID`` 와 같은 패턴). 로그는 키의 상태가 바뀔 때만 1회 남긴다.
    """
    try:
        value = env_float(settings, key, default)
    except SystemExit as exc:   # env_float 의 비수치 계약(BaseException)
        _note_env_invalid(key, exc, invalid)
        return default
    _env_invalid_logged.discard(key)   # 정상 복구 → 다음 오설정은 다시 1회 로그
    return value


def _tick_env_int(settings: Settings, key: str, default: int, *, invalid: list[str]) -> int:
    """정수 knob — 판독 계약은 :func:`_tick_env_float` 와 같고 nan/inf 도 같은 강등 경로를 탄다."""
    value = _tick_env_float(settings, key, float(default), invalid=invalid)
    try:
        return int(value)
    except (ValueError, OverflowError):   # nan/inf 는 정수 knob 이 될 수 없다
        _note_env_invalid(key, f"{key} must be a finite integer, got {value!r}", invalid)
        return default


def _note_env_invalid(key: str, detail: object, invalid: list[str]) -> None:
    """오설정 키 적재 + **상태가 바뀔 때만** 1회 로그(매 틱 같은 줄 반복 금지)."""
    if key not in invalid:
        invalid.append(key)
    if key in _env_invalid_logged:
        return
    _env_invalid_logged.add(key)
    logger.error(
        "us_shadow: %s env 오설정 — 신규 진입 보류, 관리·청산은 계속(%s)", key, detail,
    )


def _kr_session_settled(now: datetime) -> bool:
    """KR 정규장이 진행 중이 아닌가(09:00~15:40 KST 밖) — KR 당일 실현을 동결해도 되는 시각.

    US 거래일은 ET 자정(13:00~14:00 KST)에 롤하므로 첫 판독 틱이 KR 장중일 수 있다. 장중 미확정
    실현을 굳히면 그날 US 세션 내내 낡은 값으로 일손실을 판정한다. 15:40 = 세션 감사·저널 확정
    시각(`STRATEGY.md` §12).
    """
    from stockbot.markets.kr.calendar.market_session import KST

    kst = now.astimezone(KST)
    minute_of_day = kst.hour * 60 + kst.minute
    return not (9 * 60 <= minute_of_day < 15 * 60 + 40)


def _log_kill_paths_once(us_kill_path: Path, kr_kill_path: Path) -> None:
    """US/KR kill 스위치 **실경로**를 프로세스당 1회 로그에 각인한다(관측 전용)."""
    key = (str(us_kill_path), str(kr_kill_path))
    if key in _kill_paths_logged:
        return
    _kill_paths_logged.add(key)
    logger.info("us_shadow: kill 경로 us=%s kr=%s", key[0], key[1])


def _kr_shadow_book_path(settings: Settings) -> Path:
    """KR 섀도우 장부 경로 — KR 러너와 **같은 규칙**(counterfactual 파티션의 log_dir)."""
    partition = resolve_partition(
        RunMode.COUNTERFACTUAL,
        state_root=resolve_state_dir(settings),
        log_root=settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR,
    )
    return shadow_book_path(partition.log_dir)


def _cached_management_swing_lookup(
    store: UsMarketOhlcvStore,
) -> ManagementSwingLookup:
    """완료 일봉 원장의 최신 확정 swing-low를 세션별·심볼별 한 번만 계산한다."""
    cache_asof = ""
    cache: dict[str, float | None] = {}

    def lookup(symbols: Sequence[str]) -> Mapping[str, float]:
        nonlocal cache_asof, cache
        dates = store.load_cached_trading_days(limit=300)
        if not dates:
            return {}
        if dates[-1] != cache_asof:
            cache_asof = dates[-1]
            cache = {}
        missing = [symbol for symbol in dict.fromkeys(symbols) if symbol not in cache]
        if missing:
            series = store.bar_series(missing, start=dates[0], end=dates[-1])
            for symbol in missing:
                bars = series.get(symbol, ())
                support, _resistance = (
                    nearest_swing_levels(bars, bars[-1].close) if bars else (None, None)
                )
                cache[symbol] = support
        return {
            symbol: value
            for symbol in dict.fromkeys(symbols)
            if (value := cache.get(symbol)) is not None
        }

    return lookup


@dataclass(frozen=True)
class UsShadowComparisonRuntime:
    arm: ShadowComparisonArm
    book: UsShadowBook
    approval_gate: UsShadowComparisonGate
    deny_ledger: UsEntryDenyLedger | None = None


def _gap_detail_index(gaps: Sequence[object]) -> dict[str, list[str]]:
    """``UsScenarioGap`` 목록 → {사유: ["SYM detail", …] 상위 N}.

    detail 이 없는 사유(no_seed_match 등)도 심볼만으로 한 줄 남긴다 — "몇 건"만 남기고 어느
    종목인지 버리면 조사할 좌표가 사라진다.
    """
    out: dict[str, list[str]] = {}
    for gap in gaps:
        rows = out.setdefault(gap.reason, [])
        if len(rows) < US_GAP_DETAIL_TOP_N:
            rows.append(f"{gap.symbol} {gap.detail}" if gap.detail else gap.symbol)
    return out


def _gap_headline(counts: Mapping[str, int], details: Mapping[str, list[str]]) -> str:
    """{사유: 건수} + detail → stdout 한 줄용 ``총건수(최다사유:건수 · 대표 1건)``.

    빈 집계는 빈 문자열(있을 때만 각인 — 러너 stdout 의 기존 관례).
    """
    total = sum(counts.values())
    if total <= 0:
        return ""
    top = max(sorted(counts), key=lambda reason: counts[reason])  # 동률은 사전순(결정론)
    sample = next(iter(details.get(top, ())), "")
    return f"{total}({top}:{counts[top]}{' · ' + sample if sample else ''})"


def _latest_candidate_file(candidates_dir: Path) -> Path | None:
    try:
        files = sorted(
            (p for p in candidates_dir.glob("US_*.json") if p.is_file()),
            key=lambda p: p.stat().st_mtime,
            reverse=True,
        )
    except OSError:
        return None
    return files[0] if files else None


def _sessions_held_factory(calendar: UsTradingCalendar):
    from datetime import date as _date

    def _held(entry_yyyy_mm_dd: str, today_yyyy_mm_dd: str) -> int:
        try:
            d0 = _date.fromisoformat(entry_yyyy_mm_dd)
            d1 = _date.fromisoformat(today_yyyy_mm_dd)
        except ValueError:
            return 0
        if d1 <= d0:
            return 0
        return max(0, len(calendar.trading_days_between(d0, d1)) - 1)  # 진입일 제외 완료 세션 수

    return _held


def _sleeve_reason(candidate_types: Sequence[str]) -> str:
    """후보의 sleeve 를 관심종목 등록 사유로 옮긴다(스캔이 이미 매긴 지평을 그대로 쓴다).

    ``us_scan._select_strategy_top_k`` 가 swing/event/intraday 세 코호트를 **독립 점수**로 뽑아
    ``candidate_types`` 에 스탬프해 둔다. 여기서 지평을 새로 판정하지 않고 그 스탬프를 읽기만 한다.
    """
    types = set(candidate_types or ())
    sleeves = [
        name
        for name, tags in (
            ("swing", {"SWING_TREND", "SWING_BREAKOUT"}),
            ("event", {"EVENT_DRIVEN"}),
            ("intraday", {"GAP_FOLLOW"}),  # STR-3: INTRADAY_MOMENTUM 유형 폐기
        )
        if tags & types
    ]
    return "us_scan:" + (",".join(sleeves) if sleeves else "ranked")


def _curate_scenario_watchlist(
    book: UsShadowBook,
    *,
    expired_unfilled: list[UsPendingLeg],
    invalidated_symbols: set[str],
    trading_date: str,
    scan_candidates: Sequence[object] = (),
) -> dict[str, int]:
    """스캔 후보와 시나리오 결과를 US 관심종목 수명주기에 반영한다(주문 경로 영향 0).

    * **오늘 스캔 후보 전건을 등록한다**(owner 2026-09-04: "후보는 스캔 결과로 나온 전부").
      사유에는 스캔이 매긴 sleeve(swing/event/intraday)를 실어 지평을 구분한다.
      이 경로는 한때 전량 편입이었다가 빠졌는데, 그 결과 미장 관심종목이 26건에 머물러(국장 472건)
      "지켜보다 좋은 자리에서 진입"할 후보 자체가 없었다. owner 지시로 되돌린다.
    * 시나리오가 등록됐지만 한 leg도 체결되지 않은 채 D-day가 끝난 종목은 좋은 자리 대기로 승격한다.
    * 다음 시나리오가 살아 있으면 자격 확인일을 갱신하고, 구조 손절 관통으로 무효화되면 자동
      전술 감시만 제거한다. 수동/코어 분류는 보존한다.
    """
    store = WatchlistCurationStore(watchlist_path(book.path.parent))
    base_date = date.fromisoformat(trading_date)
    promoted = removed = 0
    try:
        with CURATION_WRITE_LOCK:
            records = store.load()
            initial_records = records

            # 1) 스캔 후보 전건 등록. 이미 active 면 add_registration 이 last_seen 을 갱신해
            #    자격 재확인 touch 가 된다(국장 scan_orchestrator 와 같은 규율).
            for candidate in scan_candidates:
                symbol = getattr(candidate, "symbol", None)
                if not symbol:
                    continue
                before = records.get(symbol)
                records = add_registration(
                    records,
                    symbol,
                    "auto",
                    _sleeve_reason(getattr(candidate, "candidate_types", ())),
                    on_date=trading_date,
                    capture_price=getattr(candidate, "capture_price", None),
                    scan_strategy=getattr(candidate, "scan_strategy", None),
                    action_state=WATCHLIST_ACTION_SETUP_WAIT,
                )
                if before is None or not before.active:
                    promoted += 1

            first_leg_by_symbol: dict[str, UsPendingLeg] = {}
            for leg in expired_unfilled:
                current = first_leg_by_symbol.get(leg.symbol)
                if current is None or leg.leg_index < current.leg_index:
                    first_leg_by_symbol[leg.symbol] = leg

            for symbol, leg in first_leg_by_symbol.items():
                before = records.get(symbol)
                reason = f"scenario_unfilled:{leg.strategy_id}"
                records = add_registration(
                    records,
                    symbol,
                    "auto",
                    reason,
                    on_date=trading_date,
                    capture_price=leg.price,
                    scan_strategy=leg.strategy_id,
                    action_state=WATCHLIST_ACTION_SETUP_WAIT,
                )
                if before is None or not before.active:
                    promoted += 1

            # 이미 선별된 전술 감시만 새 유효 시나리오로 touch한다(records 에 없는 심볼은 건너뛴다).
            # 스캔 후보 편입은 위 1)이 담당하므로 이 경로는 touch 전용으로 남는다.
            active_scenario_symbols = {
                leg.symbol for leg in book.pending if leg.symbol not in book.positions
            }
            for symbol in active_scenario_symbols:
                record = records.get(symbol)
                if (
                    record is None
                    or not record.active
                    or record.registration_source != "auto"
                    or record.action_state != WATCHLIST_ACTION_SETUP_WAIT
                ):
                    continue
                records = add_registration(
                    records,
                    symbol,
                    "auto",
                    record.registration_reason,
                    on_date=trading_date,
                )

            for symbol in invalidated_symbols:
                record = records.get(symbol)
                if (
                    record is None
                    or not record.active
                    or record.action_state != WATCHLIST_ACTION_SETUP_WAIT
                ):
                    continue
                if (
                    record.registration_source != "auto"
                    or is_persistent_watchlist_record(record)
                ):
                    records = set_action_state(
                        records, symbol, WATCHLIST_ACTION_MONITOR
                    )
                    continue
                records = remove_registration(
                    records,
                    symbol,
                    "scenario_invalidated:plan_stop",
                    on_date=trading_date,
                )
                removed += 1

            for symbol, record in list(records.items()):
                if (
                    not record.active
                    or record.registration_source != "auto"
                    or record.action_state != WATCHLIST_ACTION_SETUP_WAIT
                    or is_persistent_watchlist_record(record)
                ):
                    continue
                stale_days = (base_date - date.fromisoformat(record.last_seen)).days
                if stale_days >= US_WATCHLIST_STALE_DAYS:
                    records = remove_registration(
                        records,
                        symbol,
                        f"stale:{stale_days}d",
                        on_date=trading_date,
                    )
                    removed += 1

            records = prune(
                records, US_WATCHLIST_RETENTION_DAYS, on_date=trading_date,
            )
            if records != initial_records:
                store.save(records)
    except Exception as exc:
        logger.warning("us_shadow: 관심종목 큐레이션 실패 — 매매 tick은 유지: %s", exc)
        return {"promoted": 0, "removed": 0, "failed": 1}
    return {"promoted": promoted, "removed": removed, "failed": 0}


def _approved_candidates(
    eligible: list[tuple[object, UsShadowApprovalIdentity]],
    *,
    gate: object,
    now: datetime,
) -> tuple[list[object], dict[str, dict[str, object]], Counter[str], dict[str, list[str]]]:
    """승인 게이트 통과분 + 사유별 건수 + **사유별 대표 심볼**(상위 N).

    건수만으로는 "왜 오늘 계획이 0인가"를 사람이 재현할 수 없다(어느 종목이 어느 사유로 빠졌는지
    가 사라진다) — 사유 카운트는 집계 키로 두고 심볼 표본을 별 축으로 함께 돌려준다.
    """
    approved: list[object] = []
    lineage: dict[str, dict[str, object]] = {}
    reasons: Counter[str] = Counter()
    samples: dict[str, list[str]] = {}

    def _sample(reason: str, symbol: str) -> None:
        rows = samples.setdefault(reason, [])
        if len(rows) < US_GAP_DETAIL_TOP_N:
            rows.append(symbol)

    for candidate, identity in eligible:
        reason = gate.authorize(identity, now=now)
        if reason is not None:
            reasons[reason] += 1
            _sample(reason, identity.symbol)
            continue
        selection = gate.selection_lineage(identity, now=now)
        if selection is None:
            reasons["us_approval_lineage_missing"] += 1
            _sample("us_approval_lineage_missing", identity.symbol)
            continue
        approved.append(candidate)
        lineage[identity.symbol] = selection
    return approved, lineage, reasons, samples


def _leg_selection_source(leg: UsPendingLeg) -> str:
    """이 계획을 만든 **운영 선택의 출처**(승인 매니페스트 계보에 동결된 값).

    ``selection_source`` 부재 = S5-③ 이전에 등록된 계획이며 그때는 운영 선택이 LLM 하나였다 —
    그래서 폴백이 LLM 이고, 이것은 추측이 아니라 그 시기의 사실이다.
    """
    lineage = leg.approval_lineage or {}
    source = lineage.get("selection_source") or lineage.get("cohort")
    return str(source) if source else SELECTION_SOURCE_LLM


def _record_held_entries(
    held_entries: list[UsPendingLeg],
    *,
    ledger: UsEntryDenyLedger | None,
    holds: list[str],
    observed_price: float,
    now_iso: str,
    trading_date: str,
    comparison_arm: str | None,
) -> list[dict[str, object]]:
    """Persist actual pending-limit touches blocked by kill/event holds.

    One deterministic record is emitted per leg × root reason. Repeated polls and process restarts
    therefore remain idempotent while simultaneous holds stay separately measurable.

    ``comparison_arm=None`` = 운영 book — 코호트를 **계획별 승인 계보**에서 읽는다(같은 book 안에
    LLM 선택일과 결정론 fallback 일의 계획이 함께 있을 수 있어 tick 단위 라벨로는 못 가른다).
    """
    rows: list[dict[str, object]] = []
    for leg in held_entries:
        cohort = comparison_arm if comparison_arm is not None else _leg_selection_source(leg)
        for reason in holds:
            record = UsEntryDenyRecord(
                at_utc=now_iso,
                trading_date=trading_date,
                symbol=leg.symbol,
                reason=reason,
                playbook=leg.playbook,
                plan_id=leg.plan_id,
                strategy_id=leg.strategy_id,
                leg_index=leg.leg_index,
                limit_price=leg.price,
                observed_price=observed_price,
                gate_holds=tuple(holds),
                comparison_arm=cohort,
            )
            outcome = ledger.record(record) if ledger is not None else None
            rows.append({
                "symbol": leg.symbol,
                "plan_id": leg.plan_id,
                "leg_index": leg.leg_index,
                "reason": reason,
                "ledger_status": (
                    "RECORDED" if outcome is True
                    else "DUPLICATE" if outcome is False
                    else "FAILED" if ledger is not None
                    else "NOT_CONFIGURED"
                ),
            })
    return rows


def _record_fill_gate_rejects(
    rejects: list[UsFillGateReject],
    *,
    ledger: UsEntryDenyLedger | None,
    now_iso: str,
    trading_date: str,
    comparison_arm: str | None,
) -> list[dict[str, object]]:
    """체결 게이트가 거절한 실제 limit touch 를 durable 원장(stage=``FILL_GATE``)으로 옮긴다.

    구 코드는 이 사실이 ``UsTickReport.rejects`` 문자열 + 러너 stdout 에만 있었다 — 로그가 회전
    하면 "그 세션에 ATR 하한이 몇 번 막았나"의 증거가 사라지고, 세션 감사가 로그 줄을 세야 했다.
    ``_record_held_entries`` 와 **같은 원장·같은 스키마**를 쓰고 갈래만 stage 로 가른다(새 원장을
    만들면 "막힌 진입"이 두 파일로 갈라진다). 식별자는 (거래일·arm·plan·leg·사유·stage) 라
    폴 반복·재기동에 idempotent 하다.
    """
    rows: list[dict[str, object]] = []
    for item in rejects:
        leg = item.leg
        cohort = comparison_arm if comparison_arm is not None else _leg_selection_source(leg)
        record = UsEntryDenyRecord(
            at_utc=now_iso,
            trading_date=trading_date,
            symbol=leg.symbol,
            reason=item.reason,
            playbook=leg.playbook,
            plan_id=leg.plan_id,
            strategy_id=leg.strategy_id,
            leg_index=leg.leg_index,
            limit_price=leg.price,
            observed_price=item.observed_price,
            gate_holds=(),          # 게이트 보류가 아니라 체결 판정이다(빈 tuple = 사실).
            comparison_arm=cohort,
            stage=DENY_STAGE_FILL_GATE,
            metric=item.metric,
            cap=item.cap,
        )
        outcome = ledger.record(record) if ledger is not None else None
        rows.append({
            "symbol": leg.symbol,
            "plan_id": leg.plan_id,
            "leg_index": leg.leg_index,
            "reason": item.reason,
            "stage": DENY_STAGE_FILL_GATE,
            "ledger_status": (
                "RECORDED" if outcome is True
                else "DUPLICATE" if outcome is False
                else "FAILED" if ledger is not None
                else "NOT_CONFIGURED"
            ),
        })
    return rows


class UsBandTransitionLedger:
    """DK-18 S6-① 밴드 전이 관측 원장 writer — ``us_band_transitions-<date>.jsonl`` append.

    KR 자매 = ``trade.infra.runtime.observe_loop._record_band_transitions`` + mode 파티션
    ``band_transitions.jsonl``. 위치 규약도 동일하다(shadow = counterfactual 파티션 —
    ``entry_deny-*.jsonl``·``trade_events-*.jsonl`` 형제).

    **trade-inert · fail-soft**: 기록 실패가 체결·관리·청산을 바꾸지 않는다. 다만 조용히 삼키지
    않고 경고 카운터를 남긴다(관측 공백을 관측 성공으로 위장하지 않는다). ``entry_deny`` 의 health
    sidecar 는 두지 않는다 — 그쪽은 "진입 기회를 놓친 사실"의 원장이라 유실이 곧 성과 왜곡이고,
    이쪽은 사후 진단용 관측물이다(같은 무게로 다루면 정직성 등급이 흐려진다).
    """

    def __init__(self, base_dir: str | Path, *, comparison_arm: str | None = None) -> None:
        self._base_log = Path(base_dir) / f"{US_BAND_TRANSITION_STEM}.jsonl"
        self._arm = comparison_arm
        self.write_failures = 0

    def __call__(self, rows: Sequence[UsBandTransitionRecord]) -> None:
        if not rows:
            return
        logger.info(
            "us_shadow_band_transition n=%d arm=%s head=%s",
            len(rows), self._arm or "operational",
            [(r.symbol, r.from_state, r.to_state, r.intent, r.reason) for r in rows[:8]],
        )
        for row in rows:
            try:
                self._base_log.parent.mkdir(parents=True, exist_ok=True)
                append_dated_jsonl(
                    self._base_log,
                    replace(row, comparison_arm=self._arm).to_dict(),
                )
            except Exception as exc:
                self.write_failures += 1
                logger.warning(
                    "us_band_transition_write_failed symbol=%s error_type=%s",
                    row.symbol, type(exc).__name__,
                )
                del exc


def run_tick(
    client,
    calendar: UsTradingCalendar,
    book: UsShadowBook,
    settings: Settings,
    *,
    now: datetime,
    approval_gate: UsShadowApprovalGate | None = None,
    deny_ledger: UsEntryDenyLedger | None = None,
    analysis_identity_loader: Callable[
        [str | Path, str], UsAnalysisIdentity | None
    ] = load_us_analysis_identity,
    comparison_runtimes: tuple[UsShadowComparisonRuntime, ...] = (),
    management_swing_lookup: ManagementSwingLookup | None = None,
    fx_quote: FxQuoteFn | None = None,
) -> dict:
    """1 tick: 진입 보류 판정 → (허용 시) 시나리오 등록 → 만료 reap → 활성 심볼 폴링 →
    fill/manage → persist. 보류 사유는 ``summary["entry_gate"]`` 로 돌려준다.

    ``fx_quote`` = USD/KRW 판독 seam(미주입 = :func:`_usdkrw_quote` · TTL 캐시 Yahoo 판독).
    테스트는 이 seam 으로 네트워크 없이 환율 3상(정상·부재·낡음)을 태운다."""
    trading_date = market_trading_date("US", now)
    phase = us_phase(now, calendar)
    # 세션 판정 SSOT 는 이 한 줄이다(phase 산출 = us_market_clock.us_phase 1지점). 진입 체결
    # (fills_enabled)·관리/청산(manage_enabled)·stale 강제청산이 전부 여기서 파생돼 이원화가 없다.
    # DK-18 S1: PRE/AFTER/CLOSED = 관리 창 닫힘(실 브로커 STOP 은 정규장에서만 활성).
    session_open = phase is UsSessionPhase.REGULAR
    now_iso = now.astimezone(UTC).isoformat()
    # 계획·체결 게이트(DK-18 S4 + quant 감사 U-1)는 틱당 **한 번** 읽어 한 객체로 쓴다: 등록
    # (build_us_scenarios)·체결(on_quote 실현 cost/R)·비교 arm 이 전부 이 하나를 공유해야 env
    # 해석이 이원화되지 않는다. env 미설정이면 모듈 prior 그대로(구 거동 불변).
    # 오설정(비수치 등)은 **진입만** 멈춘다: 여기서 예외를 올리면 같은 틱의 스톱·target·time-stop
    # 평가까지 죽어 env 오타 하나가 보호 청산을 끄는 경로가 된다(EXIT-always 불변식). kill 손상과
    # 같은 fail-safe 방향으로 전면 보류 사유를 붙이고 관리는 계속한다.
    try:
        plan_gates: UsPlanGates | None = UsPlanGates.from_settings(settings)
        plan_gate_error: str | None = None
    except ValueError as exc:
        plan_gates, plan_gate_error = None, str(exc)
        logger.error("us_shadow: 계획 게이트 env 오설정 — 신규 진입 보류: %s", exc)
    # 진입 밴드 대기 knob(DK-18 S6-①) — 계획 게이트와 같은 규율로 틱당 한 번 읽어 권위 book 과
    # 비교 arm 이 같은 값을 쓴다. 0 = 대기 비활성(밴드 판정·전이 원장은 그대로 돌고 체결만 즉시).
    # 수치 env 는 전부 틱 판독기로 읽는다(오설정 = 틱 사망이 아니라 진입 보류 — _tick_env_float).
    invalid_env: list[str] = []
    band_wait_max_ticks = _tick_env_int(
        settings, "US_SHADOW_BAND_WAIT_MAX_TICKS", DEFAULT_US_BAND_WAIT_MAX_TICKS,
        invalid=invalid_env,
    )
    band_wait_gap_atr = _tick_env_float(
        settings, "US_SHADOW_BAND_WAIT_GAP_ATR", DEFAULT_US_BAND_WAIT_GAP_ATR,
        invalid=invalid_env,
    )
    if band_wait_gap_atr <= 0.0:
        # 0 이하는 ε 산출이 성립하지 않는다(level_gap_eps_frac fail-loud). 대기를 끄고 싶으면
        # MAX_TICKS=0 이 그 축이므로, 여기서는 조용히 prior 로 되돌리지 말고 대기를 끈다.
        logger.warning(
            "us_shadow: US_SHADOW_BAND_WAIT_GAP_ATR=%r 는 > 0 이어야 한다 — 밴드 대기 비활성",
            band_wait_gap_atr,
        )
        band_wait_max_ticks, band_wait_gap_atr = 0, DEFAULT_US_BAND_WAIT_GAP_ATR
    summary: dict = {"trading_date": trading_date, "phase": str(phase),
                     "registered": 0, "fills": [], "exits": [], "reaped": [],
                     # rejects = 발화하지 않은 관리 단의 사유 영수증(UsTickReport.rejects·S3-10)
                     # failed/failed_symbols = 권위 book 의 심볼 단위 실패(S2-2 — 비교 arm 과 대칭)
                     "rejects": [], "failed": 0, "failed_symbols": [],
                     # manage_deferred = 정규장 밖 관측이라 관리 격자를 평가하지 않고 mark 만
                     # 갱신한 보유 심볼(DK-18 S1 — 조용한 무평가 금지·다음 REGULAR 틱이 판정)
                     "manage_deferred": [], "entry_denies": [],
                     # DK-18 S6-①: 밴드가 "더 좋은 자리"를 기다린 계획(waits)과 그 틱에 난 상태
                     # 전이 수(band_transitions). 조용한 무체결은 "기회가 없었다"와 구분되지 않는다.
                     "waits": [], "band_transitions": 0,
                     # 마지막 mark 가 장외/미확인이라 강제청산을 미룬 보유 심볼(codex S1) —
                     # "stale 이 없었다"와 "쓸 수 있는 정규장 mark 가 없었다"를 구분한다.
                     "stale_close_deferred": [],
                     # gaps 4종은 항상 존재하는 키다(등록 분기를 타지 않은 틱도 빈 dict) —
                     # 소비자가 키 부재와 "0건"을 구분하려고 방어 코드를 쓰지 않게 한다.
                     # *_detail = 사유별 대표 수치(계산해놓고 버리는 경로 0 · _gap_detail_index).
                     "approval_gaps": {}, "approval_gaps_detail": {},
                     "scenario_gaps": {}, "scenario_gaps_detail": {},
                     "comparison": {},
                     "watchlist": {"promoted": 0, "removed": 0, "failed": 0},
                     # W7 CORE 슬리브 레인 1회 결과(항상 존재하는 키 — 부재와 "돌았는데 할 일 0"을
                     # 소비자가 구분하려고 방어하지 않게 한다). 실주문 0·별도 원장.
                     "core": {}}

    # ── 신규 진입 게이트(G9 kill = 보류 · G10 이벤트 임박 = 사이징 다이얼) ─────────────
    # 모든 채널은 **보수화 방향 전용**이다: 보유 관리·청산(stop/target/time-stop/stale 강제청산)과
    # 계획 무효화 reap 은 이 **진입** 게이트들로는 멈추지 않는다(EXIT-always 불변식 — 진입 보류가
    # 보호를 끄지 않는다). 관리·청산을 유일하게 유예하는 축은 진입 게이트가 아니라 세션 창
    # (session_open — DK-18 S1)이고, 그것은 "닫힌 창에는 체결시킬 프린트가 없다"는 사실이다.
    #   * kill = US state root 의 kill_switch.json 매 틱 재읽기(외부 flip 관측·손상/판독불가 =
    #     fail-safe ACTIVE). 안전 불변식 — 전면 보류 유지, 다이얼 대상 아님.
    #   * event_soon = 오늘/내일(KST) 주요 미 경제지표 발표(us_market_brief 캐시 직독·3상 판독).
    #     owner 정정(2026-09-03): 발표 임박은 위험 *크기* 문제이지 기회 소멸이 아니다 — 전면 보류가
    #     아니라 **리스크 예산 축소 진입**(US_EVENT_SOON_SIZE_MULT, 기본 0.5 = 문헌 관례 절반
    #     사이징 prior·shadow 실측 조정 대상). 0 으로 내리면 구 전면 보류와 동치(운용 다이얼).
    #     문서가 KR state root 에 있으므로 그쪽 루트로 판독한다: 캐시 **부재** = inert(생산자
    #     미가동은 정상) · **판독 실패**(손상/스키마 결손) = 전면 보류(EVENT_GATE_UNREADABLE —
    #     kill 손상과 같은 fail-safe 방향. 깨진 캐시는 "일정 없음"으로도 "축소 진입"으로도 위장
    #     하지 않는다). 셋을 한 불리언으로 접으면 깨진 캐시가 "일정 없음"으로 위장한다.
    # kill 은 **단일 장부의 빨간 버튼**이다(S2-B ②): KR state root 의 스위치와 US state root 의
    # 스위치 중 **어느 하나라도** ACTIVE 면 US 신규 진입을 막는다. 자본이 하나인데 스위치가 시장마다
    # 따로 놀면, 운영자가 KR 을 멈춘 밤에 US 가 같은 자본으로 계속 진입한다. 두 파일을 유지하는 이유
    # = 각 시장 러너가 자기 루트에서 auto-trip 할 수 있어야 해서이고, 판독만 교차한다(손상=ACTIVE).
    us_kill_path = book.path.parent / US_KILL_SWITCH_FILENAME
    kr_kill_path = resolve_kill_switch_path(settings)
    # 교차 kill 은 **경로가 맞아야만** 작동한다 — 오배선(다른 state root 를 가리킴)은 "아무도 안
    # 누른 스위치"와 구분되지 않아 조용히 열린다. 실경로를 프로세스당 1회 각인해 운영자가 대조할
    # 수 있게 한다(매 틱 각인은 로그를 덮으므로 부팅/첫 틱 1회만).
    _log_kill_paths_once(us_kill_path, kr_kill_path)
    us_kill_active = kill_switch_active(us_kill_path)
    kr_kill_active = kill_switch_active(kr_kill_path)
    kill_active = us_kill_active or kr_kill_active
    event_verdict = read_us_event_soon(resolve_state_dir(settings), now=now)
    event_soon = event_verdict is True
    event_gate_readable = event_verdict is not None
    # 다이얼 판독은 [0,1] 클램프(음수/1 초과 env 오설정이 증폭·역방향이 되지 않게 보수 방향으로만).
    event_size_mult = min(1.0, max(0.0, _tick_env_float(
        settings, "US_EVENT_SOON_SIZE_MULT", 0.5, invalid=invalid_env,
    )))
    event_dial_active = event_soon and event_size_mult > 0.0
    # D-day 만료 pending 정리(전 세션 계획은 재무장하지 않음 — 후보 파일 expiry 계약 동형)
    expired_unfilled = [
        leg for leg in book.pending
        if leg.trading_date != trading_date and leg.symbol not in book.positions
    ]
    summary["reaped"].extend(book.reap_expired_pending(trading_date))
    for runtime in comparison_runtimes:
        summary["comparison"][runtime.arm.value] = {
            "registered": 0, "fills": [], "exits": [], "reaped": [],
            "approval_gaps": {}, "approval_gaps_detail": {},
            "scenario_gaps": {}, "scenario_gaps_detail": {},
            "entry_denies": [], "stale_close_deferred": [], "failed": 0,
        }
        try:
            summary["comparison"][runtime.arm.value]["reaped"].extend(
                runtime.book.reap_expired_pending(trading_date)
            )
        except Exception as exc:
            summary["comparison"][runtime.arm.value]["failed"] += 1
            logger.warning("us_shadow comparison reap failed arm=%s: %s", runtime.arm, exc)

    # ── 단일 장부(KR+US) 자본·리스크 분모 조립 (S2-B ②) ─────────────────────────────────
    # 여기가 reap **뒤**인 이유: ``reap_expired_pending`` 이 D-day 경계에서 만료 pending 을 걷고
    # 당일 실현손익·일손실 앵커를 롤한다(``UsShadowBook._roll_equity_day``). 그 전 상태로 NAV 를
    # 재면 어제 계획의 약정과 어제 손익이 오늘 분모에 섞인다.
    #
    # 조립 = 러너 소관(app 층), 판정 = 순수 함수 소관:
    #   FX      : Yahoo ``KRW=X``(판독 SSOT = night_market.fetch_yahoo_quotes · TTL 90s · as_of 6h)
    #   KR 측   : counterfactual 파티션의 shadow_book.json 직독(읽기 전용 — 미확인이면 US_ONLY)
    #   US 측   : 이 책의 equity 블록 + 약정 집계
    #   합산    : capital_accounting.compose_shadow_nav_krw → portfolio_gates 술어로 판정
    us_equity_usd = _tick_env_float(settings, "US_SHADOW_EQUITY_USD", 100_000.0,
                                    invalid=invalid_env)
    # 등록 블록이 쓰는 사이징 knob 도 **여기서** 읽는다: 등록 블록 안에서 읽으면 오설정이 이 틱의
    # hold 판정에 못 들어가 기본값 사이징으로 조용히 집행된다(등록은 hold 뒤에 온다).
    risk_per_trade_pct = _tick_env_float(settings, "US_SHADOW_RISK_PCT", 0.5, invalid=invalid_env)
    max_position_pct = _tick_env_float(settings, "US_SHADOW_MAX_POSITION_PCT", 20.0,
                                       invalid=invalid_env)
    max_scenarios = _tick_env_int(settings, "US_SHADOW_MAX_SCENARIOS", 10, invalid=invalid_env)
    max_stale_sessions = _tick_env_int(settings, "US_SHADOW_STALE_SESSIONS", 3,
                                       invalid=invalid_env)
    portfolio_limits = load_portfolio_risk_limits(settings)
    fx_rate, fx_as_of = (fx_quote or _usdkrw_quote)(now)
    nav_view = None
    entry_gate_obj: UsEntryRiskGate | None = None
    nav_holds: list[str] = []
    daily_pnl_pct: float | None = None
    drawdown_pct: float | None = None
    if fx_rate is None:
        # 0/1.0/마지막 낡은 값으로 밀지 않는다 — 분모를 못 만들면 등록 자체를 보류한다.
        nav_holds.append(US_NAV_FX_STALE)
    elif "US_SHADOW_EQUITY_USD" in invalid_env:
        # 명목자본이 비수치 = 분모의 근거가 없다. 기본값으로 조립하면 그 날조된 NAV 가 앵커·HWM
        # 으로 **영속**돼 측정까지 오염된다 — fx_stale 과 같은 규율로 조립 자체를 건너뛴다
        # (진입 보류는 아래 US_SIZING_ENV_INVALID 가 이미 건다).
        pass
    else:
        kr_book_path = _kr_shadow_book_path(settings)
        kr_side: ShadowSideTotals | None = None
        kr_untrusted: str | None = None
        try:
            # 당일 실현손익은 KR 장부의 ``realized_today_date`` 에 종속이라 **오늘의 KR 거래일**을
            # 같이 넘긴다(어제 실현이 오늘 분자로 들어오지 않게 — KR 게이트와 같은 날짜 SSOT).
            kr_side = read_kr_shadow_side(
                kr_book_path,
                nominal_equity_krw=load_shadow_sizing_context(settings).account_equity,
                today_kr=market_trading_date("KR", now),
            )
        except KrSideUntrusted as exc:
            # KR 장부가 존재하되 신뢰 불가 = US_ONLY 로 분모를 줄이면 **모르는 KR 노출 위에** 신규
            # 등록이 얹힌다. 미확인(None)과 달리 보수 방향이 아니므로 그 틱 신규 진입을 보류한다.
            kr_untrusted = str(exc)
        # KR core(장기 적립) 보유는 shadow book 밖 원장에 살지만 같은 자본을 점유한다 — KR 게이트
        # (``_core_committed_krw``)와 같은 규약으로 gross 에 가산하고, 판독 불가면 그 틱 보류.
        core_reason: str | None = None
        if kr_side is not None:
            core_committed_krw, core_reason = read_kr_core_committed_krw(kr_book_path)
            if core_reason is None:
                kr_side = replace(kr_side, gross=kr_side.gross + core_committed_krw)
        try:
            if kr_untrusted is not None:
                raise ValueError(kr_untrusted)
            if core_reason is not None:
                raise ValueError(f"KR core 원장 판독 불가: {core_reason}")
            nav_view = compose_shadow_nav_krw(
                kr=kr_side,
                us=_us_side_totals(book, equity_usd=us_equity_usd),
                fx_rate=fx_rate,
                fx_as_of=fx_as_of,
                # KR 당일 실현은 **이 US 거래일 첫 판독값으로 동결**한다: KR 항은 00:00 KST
                # (= 미 정규장 한가운데)에 0 으로 롤하므로 라이브 판독을 쓰면 포지션·손익 변화
                # 없이 같은 세션 안에서 일손실 hold 가 스스로 풀린다. KR 체결은 미 세션 전에
                # 확정되므로 첫 판독값이 그 세션이 마주하는 확정 손익이다(미실현은 라이브 유지).
                # 단, US 거래일은 13:00~14:00 KST(ET 자정)에 롤하므로 KR 정규장(09:00~15:40 KST)
                # 이 아직 진행 중이면 동결하지 않는다 — 장중 미확정 실현을 하루 종일 굳히지 않는다.
                kr_realized_today_override=book.freeze_kr_realized_today(
                    kr_side.realized_net_today
                    if kr_side is not None and _kr_session_settled(now) else None
                ),
            )
        except ValueError as exc:   # 환율/분모 계약 위반 = 판정 불가(조용한 폴백 금지)
            logger.error("us_shadow: NAV 조립 실패 — 신규 진입 보류: %s", exc)
            nav_holds.append(US_NAV_UNAVAILABLE)
        else:
            # peak 은 구성분 쌍으로 저장하고 **이 틱의 환율로 재평가**해서 돌려받는다(환율 변동
            # 단독으로 누적 DD 가 발화하지 않게 — observe_nav docstring).
            anchor_nav, peak_nav = book.observe_nav(
                nav_view.nav_krw,
                trading_date=trading_date,
                kr_equity_krw=nav_view.kr_equity_krw,
                us_equity_usd=nav_view.us_equity_usd,
                fx_rate=fx_rate,
            )
            daily_pnl_pct = nav_view.daily_pnl_pct(anchor_nav)
            drawdown_pct = nav_view.drawdown_pct(peak_nav)
            if daily_pnl_pct is not None and daily_loss_breached(
                daily_pnl_pct, portfolio_limits.daily_loss_limit_pct
            ):
                nav_holds.append(US_PORTFOLIO_DAILY_LOSS)
            if drawdown_pct is not None and cumulative_drawdown_breached(
                drawdown_pct, portfolio_limits.cumulative_drawdown_limit_pct
            ):
                nav_holds.append(US_PORTFOLIO_DRAWDOWN)
            try:
                entry_gate_obj = UsEntryRiskGate(
                    nav_krw=nav_view.nav_krw,
                    committed_gross_krw=nav_view.gross_krw,
                    committed_open_risk_krw=nav_view.open_risk_krw,
                    fx_rate=fx_rate,
                    max_gross_exposure_pct=portfolio_limits.max_gross_exposure_pct,
                    portfolio_heat_limit_pct=portfolio_limits.portfolio_heat_limit_pct,
                )
            except ValueError as exc:   # NAV <= 0 등 — 캡을 침묵 무력화하느니 등록을 멈춘다
                logger.error("us_shadow: 등록 게이트 조립 실패 — 신규 진입 보류: %s", exc)
                nav_holds.append(US_NAV_UNAVAILABLE)

    entry_holds = [
        *(["kill_switch_active"] if kill_active else []),
        # 다이얼 0 = owner 가 명시로 전면 보류를 선택한 상태 — 구 동작 보존(사유 문자열 동일).
        *(["us_macro_event_soon"] if event_soon and event_size_mult == 0.0 else []),
        # 판독 실패 = "발표 없음"이 아니다. kill 손상과 같은 fail-safe 방향으로 신규 진입만 멈춘다
        # (safety-auditor S3-8 — 구 코드는 except → False 라 캐시가 깨진 날 게이트가 조용히 꺼졌다).
        *([EVENT_GATE_UNREADABLE] if not event_gate_readable else []),
        # 계획 게이트 env 오설정 = 어떤 계획을 만들어도 근거가 불명 — 진입만 fail-safe 보류.
        *([US_PLAN_GATE_ENV_INVALID] if plan_gates is None else []),
        # 수치 env 오설정(사이징·명목자본·대기 knob) — 같은 규율. 기본값으로 계획을 만들어
        # 집행하면 owner 가 지정한 예산이 조용히 바뀐다.
        *([US_SIZING_ENV_INVALID] if invalid_env else []),
        # 단일 장부 축(fx_stale · nav_unavailable · daily/DD 한도) — KR 진입 게이트와 같은 임계.
        *nav_holds,
    ]
    new_entries_allowed = not entry_holds
    entry_size_mult = event_size_mult if (event_dial_active and new_entries_allowed) else 1.0
    summary["entry_gate"] = {
        "kill_active": kill_active,
        # 어느 쪽 스위치가 눌렸는지 구분해 각인한다(합쳐진 불리언만 남기면 운영자가 어느 파일을
        # 풀어야 하는지 모른다).
        "kill_us_active": us_kill_active,
        "kill_kr_active": kr_kill_active,
        "event_soon": event_soon,
        "event_gate_readable": event_gate_readable,
        "plan_gate_error": plan_gate_error,
        "holds": entry_holds,
        "new_entries_allowed": new_entries_allowed,
        # 사이징 다이얼 각인(측정·표시 소비): 이 틱에 등록되는 시나리오의 리스크 예산 배수.
        "entry_size_mult": entry_size_mult,
        "size_dials": (
            {"us_macro_event_soon": event_size_mult} if event_dial_active else {}
        ),
        # 단일 장부 분모 각인 — "왜 막혔나"를 사후에 재현할 수 있어야 한다(조용한 0 금지).
        # 값이 없으면 None(= 판정 불가)이고 0 으로 강등하지 않는다.
        "nav_basis": nav_view.nav_basis if nav_view is not None else None,
        "nav_krw": nav_view.nav_krw if nav_view is not None else None,
        "gross_krw": nav_view.gross_krw if nav_view is not None else None,
        "open_risk_krw": nav_view.open_risk_krw if nav_view is not None else None,
        "daily_pnl_pct": daily_pnl_pct,
        "drawdown_pct": drawdown_pct,
        "fx_rate": fx_rate,
        "fx_as_of": fx_as_of,
    }
    if entry_holds:
        # 정직 각인 = 경고 로그 + tick 요약 + 러너 stdout 한 줄. 체결 TradeEvent에는 싣지 않는다 —
        # 대신 아래 quote 평가에서 실제 limit touch가 확인된 armed 기회만 별도 entry_deny 원장에
        # 남긴다. 이렇게 해야 전역 hold 자체와 실제 막힌 기회를 구분하면서 체결 계약도 오염하지 않는다.
        logger.warning(
            "us_shadow: 신규 진입 보류 (%s) — 정규장 관리·청산은 계속", ",".join(entry_holds),
        )
    elif event_dial_active:
        logger.info(
            "us_shadow: 지표 발표 임박 — 신규 진입 리스크 예산 %.0f%% 축소 진입 "
            "(US_EVENT_SOON_SIZE_MULT=%.2f · 전면 보류 아님)",
            (1.0 - entry_size_mult) * 100.0, event_size_mult,
        )

    # 시나리오 등록 — 오늘 거래일 후보 파일이 있을 때만(과거 파일로 오늘 계획 금지·look-ahead 아님:
    # 후보는 완료봉 기반 사전 계획이라 당일 장중 등록이 정당)
    observe_root = Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
    analysis_root = Path(
        settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR) or DATA_OBSERVE_DIR
    )
    latest = _latest_candidate_file(observe_root / "candidates")
    # 후보 파싱을 진입 게이트 **밖으로** 뺀다. 관심종목 등록은 진입이 막힌 날에도 이뤄져야
    # "지켜보다 나중에 좋은 자리에서 진입"이 가능하다(등록 자체는 주문 경로 영향 0). 진입 게이트는
    # 아래 시나리오 등록 블록에만 건다.
    cf = None
    if latest is not None:
        try:
            doc = read_json_or_none(latest)
            cf = parse_candidate_file(doc) if isinstance(doc, dict) else None
        except (OSError, ValueError) as exc:
            logger.warning("us_shadow: 후보 파일 파싱 실패 — 등록 skip: %s", exc)
            cf = None
    # plan_gates None(env 오설정)은 위 hold 로 이미 new_entries_allowed=False 지만, 등록 블록이
    # 게이트를 직접 쓰므로 조건에 명시해 둔다(암묵 의존 금지).
    if cf is not None and new_entries_allowed and plan_gates is not None:  # noqa: SIM102
        # W1-fix(0d23d1ce): 후보 파일의 ``trading_date`` 는 **대상 세션**이다 — CLOSE 스캔(관측일 D)은
        # 다음 NYSE 거래일을 적고(``observed_trading_date`` 가 관측일), PRE 스캔은 당일. 그래서 이
        # 등식 하나로 "오늘 세션용 계획만 등록" 이 되고 CLOSE 파일이 익일 정규장에 정상 등록된다.
        if cf.trading_date == trading_date:
            equity = us_equity_usd
            # 승인 identity 는 **계약 원본 sizing** 으로 대조한다 — scenario_revision 이 sizing 을
            # 지문에 포함하므로(from_facts), 다이얼을 여기 섞으면 이벤트일마다 전 승인 매니페스트가
            # identity mismatch 로 무효화된다(G10 다이얼 도입 시 실측 재현).
            sizing = UsShadowSizing(
                equity_usd=equity,
                risk_per_trade_pct=risk_per_trade_pct,
                max_position_pct=max_position_pct,
            )
            # G10 사이징 다이얼: 이벤트 임박이면 **계획 빌드의 리스크 예산만** 축소(보수 방향
            # 전용 — 승인 계약의 축소 집행이지 계약 이탈이 아니다). 거버너 합산 상한(gross/
            # aggregate-risk)은 그대로 둔다. 다이얼은 이 틱 등록분에만 적용되고 기존 pending 불변.
            entry_sizing = (
                UsShadowSizing(
                    equity_usd=equity,
                    risk_per_trade_pct=sizing.risk_per_trade_pct * entry_size_mult,
                    max_position_pct=sizing.max_position_pct,
                )
                if entry_size_mult != 1.0
                else sizing
            )
            gate = approval_gate or UsShadowApprovalGate(book.path.parent)
            eligible: list[tuple[object, UsShadowApprovalIdentity]] = []
            identity_reasons: Counter[str] = Counter()
            identity_samples: dict[str, list[str]] = {}

            def _identity_sample(reason: str, symbol: str) -> None:
                rows = identity_samples.setdefault(reason, [])
                if len(rows) < US_GAP_DETAIL_TOP_N:
                    rows.append(symbol)

            for candidate in cf.candidates:
                seed = match_seed(candidate.candidate_types)
                if seed is None:
                    identity_reasons["observation_only_or_no_shadow_seed"] += 1
                    _identity_sample("observation_only_or_no_shadow_seed", candidate.symbol)
                    continue
                analysis = analysis_identity_loader(analysis_root, candidate.symbol)
                if analysis is None:
                    identity_reasons["exact_us_analysis_missing"] += 1
                    _identity_sample("exact_us_analysis_missing", candidate.symbol)
                    continue
                try:
                    identity = UsShadowApprovalIdentity.from_facts(
                        candidate,
                        seed,
                        analysis,
                        sizing,
                        trading_date=trading_date,
                        valid_until=cf.expires_at,
                    )
                except UsShadowApprovalError:
                    identity_reasons["us_approval_identity_invalid"] += 1
                    _identity_sample("us_approval_identity_invalid", candidate.symbol)
                    continue
                eligible.append((candidate, identity))
            (
                approved_candidates,
                approval_lineage_by_symbol,
                approval_reasons,
                approval_samples,
            ) = _approved_candidates(eligible, gate=gate, now=now)
            approval_reasons.update(identity_reasons)
            for reason, symbols in identity_samples.items():
                approval_samples.setdefault(reason, symbols)
            summary["approval_gaps"] = dict(sorted(approval_reasons.items()))
            summary["approval_gaps_detail"] = dict(sorted(approval_samples.items()))
            scenarios, gaps = build_us_scenarios(
                approved_candidates,
                sizing=entry_sizing,  # G10 다이얼 적용점(승인 identity 는 위 원본 sizing)
                trading_date=trading_date,
                now_iso=now_iso,
                max_scenarios=max_scenarios,
                gates=plan_gates,
            )
            # 단일 장부 거버너(S2-B ②): plan 간 합산 노출/총-R 상한을 **KR+US 합산 NAV(KRW)**
            # 분모로 판정한다. 임계는 KR 진입 게이트와 같은 env SSOT(load_portfolio_risk_limits).
            # gate 가 None 인 틱은 위에서 이미 new_entries_allowed=False 라 여기 도달하지 않는다.
            summary["registered"] = book.register_scenarios(
                scenarios,
                gate=entry_gate_obj,
                approval_lineage_by_symbol=approval_lineage_by_symbol,
            )
            summary["scenario_gaps"] = {g.reason: sum(1 for x in gaps if x.reason == g.reason)
                                        for g in gaps}
            # 사유별 수치(cost_r=… cap=… · sector=… planned=…)를 여기서 살린다 — 계획 계층이
            # 이미 계산한 값이라 재산출이 아니고, 버리면 "왜 0인가"가 카운트로만 남는다.
            summary["scenario_gaps_detail"] = _gap_detail_index(gaps)

            for runtime in comparison_runtimes:
                arm_summary = summary["comparison"][runtime.arm.value]
                try:
                    arm_candidates, arm_lineage, arm_reasons, arm_samples = (
                        _approved_candidates(
                            eligible, gate=runtime.approval_gate, now=now,
                        )
                    )
                    arm_reasons.update(identity_reasons)
                    for reason, symbols in identity_samples.items():
                        arm_samples.setdefault(reason, symbols)
                    arm_summary["approval_gaps"] = dict(sorted(arm_reasons.items()))
                    arm_summary["approval_gaps_detail"] = dict(sorted(arm_samples.items()))
                    arm_scenarios, arm_gaps = build_us_scenarios(
                        arm_candidates,
                        sizing=entry_sizing,  # 비교 arm 도 같은 다이얼(조건 동일성 유지)
                        trading_date=trading_date,
                        now_iso=now_iso,
                        max_scenarios=max_scenarios,
                        gates=plan_gates,  # 권위 book 과 **같은 객체**(게이트 이원화 금지)
                    )
                    arm_summary["registered"] = runtime.book.register_scenarios(
                        arm_scenarios,
                        # 비교 arm 도 권위 book 과 **같은 게이트 객체**(거버너 이원화 금지 — arm 간
                        # 성과 차이가 선택 규칙 차이여야지 리스크 한도 차이면 안 된다).
                        gate=entry_gate_obj,
                        approval_lineage_by_symbol=arm_lineage,
                    )
                    arm_summary["scenario_gaps"] = {
                        gap.reason: sum(1 for item in arm_gaps if item.reason == gap.reason)
                        for gap in arm_gaps
                    }
                    arm_summary["scenario_gaps_detail"] = _gap_detail_index(arm_gaps)
                except Exception as exc:
                    arm_summary["failed"] += 1
                    logger.warning(
                        "us_shadow comparison registration failed arm=%s: %s",
                        runtime.arm, exc,
                    )

    held_fn = _sessions_held_factory(calendar)

    # 활성 심볼 폴링 — 진입 fill 도 관리·청산 평가도 REGULAR 세션만(DK-18 S1·검수 S2).
    # 세션 게이트(session_open)와 진입 보류 게이트(G9/G10)는 분리한다: 보류 중에도 정규장이면
    # pending 심볼을 계속 폴링해야 **계획 무효화 reap**(stop 관통 = 취소·보수)이 살아 있다.
    # 시간외에는 기존대로 보유 포지션 있는 심볼만 폴링(쿼트 예산) — 그 폴은 mark 갱신 전용이다.
    fills_enabled = session_open and new_entries_allowed
    active_by_book: dict[str, set[str]] = {
        OPERATIONAL_BOOK_KEY: {p.symbol for p in book.pending} | set(book.positions),
        **{
            runtime.arm.value: {p.symbol for p in runtime.book.pending}
            | set(runtime.book.positions)
            for runtime in comparison_runtimes
        },
    }
    active = sorted(set().union(*active_by_book.values())) if active_by_book else []
    management_swings: Mapping[str, float] = {}
    if management_swing_lookup is not None and active:
        try:
            management_swings = management_swing_lookup(active)
            summary["management_inputs"] = {
                "swing_low_count": len(management_swings), "status": "PRESENT"
            }
        except Exception as exc:
            # 구조 트레일 입력은 보호 청산보다 낮은 우선순위다. 판독 실패가 기존 스톱/target 평가를
            # 중단하면 EXIT-always를 깨므로 fixed-R+Chandelier로 강등하고 실패를 보인다.
            summary["management_inputs"] = {
                "swing_low_count": 0, "status": "UNREADABLE", "error": repr(exc)[:200]
            }
            logger.warning("us_shadow management swing lookup failed: %s", exc)
    invalidated_symbols: set[str] = set()
    for symbol in active:
        if not session_open and not any(
            symbol in owned_book.positions
            for owned_book in (book, *(runtime.book for runtime in comparison_runtimes))
        ):
            continue
        quote = fetch_us_quote(client, symbol)
        if quote is None:
            continue
        manage_deferred = False   # 이 심볼의 어느 book 이든 관리 격자를 유예했는가(DK-18 S1)
        if symbol in active_by_book[OPERATIONAL_BOOK_KEY]:
            # 심볼 단위 격리(safety-auditor S2-2): 비교 arm 은 이미 try/except 였는데 **권위 book 만**
            # 무방비라, 한 심볼의 예외가 같은 tick 의 남은 심볼 청산 평가와 tick 말 persist 를 통째로
            # 건너뛰었다(EXIT-always 훼손). 실패는 삼키지 않고 카운터·경고로 각인한다.
            try:
                report = book.on_quote(
                    symbol, quote.last,
                    now_iso=now_iso, trading_date=trading_date,
                    sessions_held_fn=held_fn, excd=quote.excd,
                    fills_enabled=fills_enabled,
                    manage_enabled=session_open,
                    entry_hold_active=session_open and bool(entry_holds),
                    live_swing_low=management_swings.get(symbol),
                    quote_phase=phase.value,
                    max_fill_cost_r=plan_gates.max_cost_r if plan_gates else None,
                    band_wait_max_ticks=band_wait_max_ticks,
                    band_wait_gap_atr=band_wait_gap_atr,
                )
            except Exception as exc:
                summary["failed"] += 1
                summary["failed_symbols"].append(symbol)
                logger.warning("us_shadow quote failed symbol=%s: %s", symbol, exc)
            else:
                summary["fills"].extend(report.fills)
                summary["exits"].extend(report.exits)
                summary["reaped"].extend(report.reaped)
                summary["rejects"].extend(report.rejects)
                summary["waits"].extend(report.waits)
                summary["band_transitions"] += len(report.band_transitions)
                summary["entry_denies"].extend(_record_held_entries(
                    report.held_entries,
                    ledger=deny_ledger,
                    holds=entry_holds,
                    observed_price=quote.last,
                    now_iso=now_iso,
                    trading_date=trading_date,
                    comparison_arm=None,   # 운영 book = 계획별 계보에서 코호트 파생
                ))
                summary["entry_denies"].extend(_record_fill_gate_rejects(
                    report.fill_gate_rejects,
                    ledger=deny_ledger,
                    now_iso=now_iso,
                    trading_date=trading_date,
                    comparison_arm=None,
                ))
                invalidated_symbols.update(report.invalidated_symbols)
                manage_deferred = manage_deferred or bool(report.manage_deferred)
        for runtime in comparison_runtimes:
            if symbol not in active_by_book[runtime.arm.value]:
                continue
            arm_summary = summary["comparison"][runtime.arm.value]
            try:
                report = runtime.book.on_quote(
                    symbol, quote.last,
                    now_iso=now_iso, trading_date=trading_date,
                    sessions_held_fn=held_fn, excd=quote.excd,
                    fills_enabled=fills_enabled,
                    manage_enabled=session_open,
                    entry_hold_active=session_open and bool(entry_holds),
                    live_swing_low=management_swings.get(symbol),
                    quote_phase=phase.value,
                    max_fill_cost_r=plan_gates.max_cost_r if plan_gates else None,
                    band_wait_max_ticks=band_wait_max_ticks,
                    band_wait_gap_atr=band_wait_gap_atr,
                )
                manage_deferred = manage_deferred or bool(report.manage_deferred)
                arm_summary["fills"].extend(report.fills)
                arm_summary["exits"].extend(report.exits)
                arm_summary["reaped"].extend(report.reaped)
                arm_summary["entry_denies"].extend(_record_held_entries(
                    report.held_entries,
                    ledger=runtime.deny_ledger,
                    holds=entry_holds,
                    observed_price=quote.last,
                    now_iso=now_iso,
                    trading_date=trading_date,
                    comparison_arm=runtime.arm.value,
                ))
                arm_summary["entry_denies"].extend(_record_fill_gate_rejects(
                    report.fill_gate_rejects,
                    ledger=runtime.deny_ledger,
                    now_iso=now_iso,
                    trading_date=trading_date,
                    comparison_arm=runtime.arm.value,
                ))
            except Exception as exc:
                arm_summary["failed"] += 1
                logger.warning("us_shadow comparison quote failed arm=%s: %s", runtime.arm, exc)
        if manage_deferred:
            # 조용한 무평가 금지: 무엇을·어느 phase 에서·어떤 mark 로 유예했는지 각인한다.
            summary["manage_deferred"].append(symbol)
            logger.info(
                "us_shadow_manage_deferred_off_session symbol=%s phase=%s mark=%.4f",
                symbol, phase, quote.last,
            )
    # stale 포지션 강제청산(검수 F4): N 세션 무시세(거래정지/상폐) = 마지막 실측가 청산·태깅 —
    # 패자가 장부에서 조용히 증발하는 생존편향 sink 차단.
    # DK-18 S1: 이것도 합성 청산이므로 **정규장에서만** 평가한다(KR SH-10 이 stale-reap 을 관리
    # 창 안에 두는 것과 동형). 시간외에 돌면 정규장에 없던 시각·가격의 청산이 원장에 들어간다 —
    # 유예된 stale 은 사라지지 않고 다음 REGULAR 틱이 같은 기준으로 판정한다.
    # 순서(codex 교차검수 S1): **이 틱의 quote 시도 이후**에 돌린다. 앞에 두면 살아난 시세를
    # 조회하기도 전에 지난 mark 로 청산해, 오늘 다시 거래되는 종목이 며칠 전 값에 잘린다.
    # 권위 book 과 비교 arm 이 같은 지점에서 같은 순서로 평가된다(순서 이원화 금지).
    if session_open:
        stale_report = book.force_close_stale(
            current_trading_date=trading_date,
            sessions_since_fn=held_fn,
            max_stale_sessions=max_stale_sessions,
            now_iso=now_iso,
        )
        summary["exits"].extend(f"{s} stale_forced" for s in stale_report.closed)
        # 유예는 청산이 아니므로 exits 에 섞지 않고 별 축으로 각인한다(조용한 무처리 금지).
        summary["stale_close_deferred"].extend(stale_report.deferred)
        for runtime in comparison_runtimes:
            arm_summary = summary["comparison"][runtime.arm.value]
            try:
                arm_stale = runtime.book.force_close_stale(
                    current_trading_date=trading_date,
                    sessions_since_fn=held_fn,
                    max_stale_sessions=max_stale_sessions,
                    now_iso=now_iso,
                )
                arm_summary["exits"].extend(
                    f"{symbol} stale_forced" for symbol in arm_stale.closed
                )
                arm_summary["stale_close_deferred"].extend(arm_stale.deferred)
            except Exception as exc:
                arm_summary["failed"] += 1
                logger.warning(
                    "us_shadow comparison stale-close failed arm=%s: %s", runtime.arm, exc,
                )

    summary["watchlist"] = _curate_scenario_watchlist(
        book,
        expired_unfilled=expired_unfilled,
        invalidated_symbols=invalidated_symbols,
        trading_date=trading_date,
        # 오늘자 후보 파일 전건. 시나리오까지 못 간 후보도 관심종목에는 남아야
        # "지켜보다 좋은 자리에서 진입"이 가능하다. 날짜가 어긋난 파일은 오늘 후보가 아니다.
        scan_candidates=(
            cf.candidates
            if cf is not None and cf.trading_date == trading_date
            else ()
        ),
    )
    book.persist()
    for runtime in comparison_runtimes:
        try:
            runtime.book.persist()
        except Exception as exc:
            summary["comparison"][runtime.arm.value]["failed"] += 1
            logger.warning("us_shadow comparison persist failed arm=%s: %s", runtime.arm, exc)

    # ── W7: CORE 슬리브 레인(장기 모아가기 · 월 1회 리밸런스 · 반사실 체결 · 실주문 0) ────────
    # 단타/스윙 book 과 **완전히 분리된 원장**이라 위 블록의 어떤 상태도 공유하지 않는다. 여기 붙는
    # 이유는 이 틱이 이미 (세션 판정 · 진입 게이트 · 시세 클라이언트)를 쥐고 있어서다 — 그 셋을
    # 레인이 다시 만들면 세션·게이트·폴 예산이 이원화된다.
    #   · ``entry_holds`` 는 **매수만** 막는다(청산은 계속 — EXIT-always 와 같은 방향).
    #   · 레인은 never-raise 계약이라 어떤 실패도 이 틱의 나머지를 죽이지 않는다.
    #   · quote_fn 은 이 틱의 클라이언트를 그대로 쓴다(레인 자체가 하루 1회 + 결손 재시도 backoff
    #     로 제한되므로 폴 예산은 한 세션에 (보유+목표) 1회 수준이다).
    summary["core"] = _run_core_lane(
        settings,
        client=client,
        observe_root=observe_root,
        trading_date=trading_date,
        now_iso=now_iso,
        session_open=session_open,
        entry_holds=entry_holds,
    )
    return summary


def _run_core_lane(
    settings: Settings,
    *,
    client,
    observe_root: Path,
    trading_date: str,
    now_iso: str,
    session_open: bool,
    entry_holds: Sequence[str],
) -> dict:
    """CORE 레인 1회 → tick 요약 dict. **never raises**(레인 실패가 shadow 틱을 죽이지 않는다).

    env 오설정(``US_CORE_*`` 비수치)은 계획 게이트와 **같은 fail-safe 방향**이다: 예외를 올려 틱을
    죽이지 않고 CORE 레인만 보류하며 사유를 요약에 남긴다(조용한 prior 폴백 금지 — 오타가 "설정한
    줄 알았는데 기본값" 레인을 만든다).
    """
    try:
        params = UsCoreParams.from_settings(settings)
    except ValueError as exc:
        logger.error("us_core: env 오설정 — CORE 레인 보류: %s", exc)
        return {
            "status": CORE_STATUS_SKIPPED,
            "reason": CORE_SKIP_PARAMS_ENV_INVALID,
            "error": str(exc)[:300],
        }
    ledger_root = Path(
        settings.get("US_DATA_LEDGER_DIR", US_DATA_LEDGER_DIR) or US_DATA_LEDGER_DIR
    )
    result = run_us_core_lane(
        ledger_dir=ledger_root,
        observe_dir=observe_root,
        mode=US_CORE_LEDGER_MODE,
        trading_date=trading_date,
        now_iso=now_iso,
        quote_fn=lambda symbol: _core_quote(client, symbol),
        params=params,
        session_open=session_open,
        entry_holds=tuple(entry_holds),
    )
    if result.fills:
        logger.info(
            "us_core_rebalance date=%s screen=%s fills=%s targets=%s",
            trading_date, result.screen_trading_date, list(result.fills), list(result.targets),
        )
    elif result.reason not in (None, CORE_SKIP_OFF_SESSION):
        logger.info("us_core_lane date=%s status=%s reason=%s",
                    trading_date, result.status, result.reason)
    return result.to_summary()


def _core_quote(client, symbol: str) -> float | None:
    """CORE 레인용 심볼 → 정규장 관측가. 시세 실패는 None(가격을 지어내지 않는다)."""
    try:
        quote = fetch_us_quote(client, symbol)
    except Exception as exc:      # 시세 실패가 레인 전체를 죽이지 않는다(그 종목만 skip)
        logger.warning("us_core quote failed symbol=%s: %s", symbol, exc)
        return None
    return None if quote is None else quote.last


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    loop = "--loop" in args
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    settings = load_env(resolve_env_file())
    TraderEnvGuard.check(settings)
    return run_loop(settings, stop=threading.Event(), once=not loop)


def run_loop(
    settings: Settings,
    *,
    stop: threading.Event,
    once: bool = False,
    external_context_stamp: ExternalContextStampFn | None = None,
) -> int:
    """Stop-aware US Shadow runtime used by the unified trade runner and standalone CLI.

    ``external_context_stamp`` (G7) = 심볼별 외부 컨텍스트 counterfactual 스탬프 생산자. 여기서
    만들지 않고 **받는다**: 스탬프 SSOT 는 ``trade.infra.runtime.external_context_stamp.
    external_context_entry_stamp`` 인데 그 모듈(과 그것이 쓰는 ``trade.entry.entry_decider``)은
    us_trade 가 import 할 수 없는 KR 코어다(tests/unit/test_us_layer_boundary.py:24-39). 두 계층을
    모두 import 할 수 있는 합성 루트 = ``trade/infra/runner.py`` 의 US shadow 스케줄러이며, 거기서

        run_loop(settings, stop=stop, external_context_stamp=lambda symbol:
                 external_context_entry_stamp(resolve_state_dir(settings),
                                              mode="counterfactual", symbol=symbol))

    로 주입하면 KR/US 스탬프가 같은 SSOT·같은 mode 축(파티션 = counterfactual)을 공유한다. 번들
    문서는 KR state root(``data/state/external_context_bundles.json``)에 있고 그 루트는
    ``resolve_state_dir(settings)`` 로 얻는다(US 러너도 같은 settings 를 받는다). 미주입 = inert.
    """
    client = build_us_quote_client(settings)
    calendar = UsTradingCalendar()

    state_root = Path(settings.get("US_DATA_STATE_DIR", US_DATA_STATE_DIR) or US_DATA_STATE_DIR)
    state_root.mkdir(parents=True, exist_ok=True)
    management_swing_lookup = _cached_management_swing_lookup(
        UsMarketOhlcvStore(us_market_ohlcv_cache_dir(state_root), calendar=calendar)
    )
    now = datetime.now(tz=UTC)
    journal = UsTradeJournalWriter(
        us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")),
        session_date=market_trading_date("US", now),
    )
    # SH-9.2⑥ US 대칭: 이벤트 창 would-block 스탬프(관측 전용·가중 0). 외부 컨텍스트와 달리
    # **주입을 기다리지 않는다** — 출처가 us_trade 안(``us_market_brief`` 의 econ_calendar)이라
    # 합성 루트를 거칠 이유가 없다. 창은 시각 함수라 심볼 인자가 없다.
    brief_state_root = resolve_state_dir(settings)
    def _event_window_stamp() -> dict[str, object] | None:
        return us_event_window_stamp(brief_state_root)

    # 관리 파라미터 주입(S2-B ①): 판정은 KR ``PositionManager`` 가 하고 US 는 **시장 파라미터만**
    # 준다. env 키는 KR 과 같은 SAME-env 계약(TP1_R·TRAIL_R·ARM_R …)이라 KR/US 가 같은 prior 를
    # 공유하고, US 가 집행할 수 없는 제안 4종은 ``us_manage_params`` 가 끈다(그 함수 docstring).
    manage_params = us_manage_params(load_manage_params(settings))
    book = UsShadowBook(
        state_root / US_SHADOW_BOOK_FILENAME,
        manage_params=manage_params,
        emit=journal.emit,
        external_context_stamp=external_context_stamp,
        band_transition_sink=UsBandTransitionLedger(
            us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR"))
        ),
        event_window_stamp=_event_window_stamp,
    )
    deny_ledger = UsEntryDenyLedger(us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")))
    comparison_runtimes = tuple(
        UsShadowComparisonRuntime(
            arm=arm,
            book=UsShadowBook(
                shadow_comparison_book_dir(state_root, arm.value)
                / US_SHADOW_BOOK_FILENAME,
                # 비교 arm 은 **선택 규칙만** 다르다 — 관리 프로파일이 갈리면 arm 간 성과 차이가
                # 선택 차이인지 관리 차이인지 사후에 가를 수 없다(같은 객체 재사용).
                manage_params=manage_params,
                external_context_stamp=external_context_stamp,
                event_window_stamp=_event_window_stamp,
                band_transition_sink=UsBandTransitionLedger(
                    shadow_comparison_book_dir(
                        us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")),
                        arm.value,
                    ),
                    comparison_arm=arm.value,
                ),
                emit=UsTradeJournalWriter(
                    shadow_comparison_book_dir(
                        us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")),
                        arm.value,
                    ),
                    session_date=market_trading_date("US", now),
                ).emit,
            ),
            approval_gate=UsShadowComparisonGate(state_root, arm),
            deny_ledger=UsEntryDenyLedger(
                shadow_comparison_book_dir(
                    us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")),
                    arm.value,
                )
            ),
        )
        for arm in ShadowComparisonArm
    )

    poll_sec = env_float(settings, "US_SHADOW_POLL_SEC", 10.0)
    while not stop.is_set():
        summary = run_tick(
            client,
            calendar,
            book,
            settings,
            now=datetime.now(tz=UTC),
            deny_ledger=deny_ledger,
            comparison_runtimes=comparison_runtimes,
            management_swing_lookup=management_swing_lookup,
        )
        holds = summary["entry_gate"]["holds"]
        _mult = summary["entry_gate"].get("entry_size_mult", 1.0)
        _deferred = summary["manage_deferred"]
        # 계획이 0인 날의 사유를 stdout 에서 바로 읽게 한다(요약 dict 를 열어봐야 알던 값 —
        # 건수 + 최다 사유의 대표 1건 수치). 0건이면 빈 문자열이라 기존 줄과 동일하다.
        _scenario_gaps = _gap_headline(
            summary["scenario_gaps"], summary["scenario_gaps_detail"],
        )
        _approval_gaps = _gap_headline(
            summary["approval_gaps"], summary["approval_gaps_detail"],
        )
        # CORE 레인은 정규장 밖·이미 돈 날에는 아무것도 하지 않으므로(잡음) **사건이 있을 때만**
        # 한 조각 붙인다: 체결이 났거나, 결손으로 못 한 것이 있거나, 예상 못 한 실패일 때.
        _core = summary.get("core") or {}
        _core_note = ""
        _core_alert = _core.get("alert") or {}
        if _core_alert:
            # U4: 사람 개입 전까지 재개되지 않는 정지(저널 손상 등)는 **가장 먼저·가장 크게** 뜬다.
            # 이전에는 status=SKIPPED·skipped=[] 라 아래 어느 갈래에도 안 걸려, CORE 레인이 영구
            # 정지한 채 요약 줄에 흔적이 0 이었다(사람이 알아챌 표면 부재).
            _core_note = (
                f"core={_core_alert.get('kind')}:{_core_alert.get('reason')} "
                f"last_trusted_fill={_core_alert.get('last_trusted_fill_id')} "
            )
        elif _core.get("fills"):
            _core_note = f"core={_core['fills']} "
        elif _core.get("skipped") or _core.get("status") == "FAILED":
            _core_note = f"core={_core.get('status')}:{_core.get('reason')} "
        print(
            f"[us-shadow] {summary['trading_date']} phase={summary['phase']} "
            f"{'entry_hold=' + ','.join(holds) + ' ' if holds else ''}"
            f"{f'entry_size_mult={_mult:.2f} ' if _mult != 1.0 else ''}"
            f"registered={summary['registered']} pending={len(book.pending)} "
            f"open={len(book.positions)} fills={summary['fills']} exits={summary['exits']} "
            f"reaped={summary['reaped']} "
            # 조용한 0 금지: 무발화 사유(rejects)·정규장 밖 관리 유예(manage_deferred)·심볼 단위
            # 실패(failed)를 있을 때만 각인한다.
            f"{'rejects=' + str(summary['rejects']) + ' ' if summary['rejects'] else ''}"
            f"{'manage_deferred=' + str(_deferred) + ' ' if _deferred else ''}"
            f"{'stale_close_deferred=' + str(summary['stale_close_deferred']) + ' ' if summary['stale_close_deferred'] else ''}"
            f"{'entry_denies=' + str(summary['entry_denies']) + ' ' if summary['entry_denies'] else ''}"
            f"{'failed=' + str(summary['failed_symbols']) + ' ' if summary['failed'] else ''}"
            f"{'scenario_gaps=' + _scenario_gaps + ' ' if _scenario_gaps else ''}"
            f"{'approval_gaps=' + _approval_gaps + ' ' if _approval_gaps else ''}"
            f"{_core_note}"
            f"net_total=${book.realized_net_usd_total:,.2f}"
        )
        if once:
            return 0
        if stop.wait(poll_sec):
            break
    return 0


if __name__ == "__main__":
    sys.exit(main())
