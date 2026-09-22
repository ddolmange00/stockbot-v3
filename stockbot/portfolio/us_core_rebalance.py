"""W7 — 미장 CORE 슬리브 **월 1회 리밸런스 레인**(반사실 체결 · 실주문 0).

## 무엇을 하나

미 정규장 거래일마다 **하루 1회**:

    ① 보유 종목의 마크를 관측해 영수증(``us_core_status.json``)에 각인한다.
    ② 그 달 첫 실행이면 리밸런스한다 —
       ``us_core_screen`` 최신 스냅샷(등재일 < 체결일)의 상위 N 을 **등가중**으로 담고,
       목표에서 빠진 보유는 전량 청산한다. 체결은 그 틱의 정규장 관측가에 슬리피지를 얹은
       값이고(``us_core_book.apply_us_slippage``) 비용은 ``us_cost_model`` 편측 산식이다.

체결은 전부 ``us_core_fills.jsonl`` → ``us_core_book.json``
(:mod:`trade.shared.contracts.us_core_book` — 계약 SSOT).

## 왜 stop 이 없나 · 왜 월 1회인가 (UNMEASURED_PRIOR)

CORE 는 종목별 하드 스탑을 두지 않는 자본 버킷이다(국장 설계 §KP ⑦ · Kaminski-Lo 명제 1). 그래서
"손절" 대신 **스크린 탈락 = 청산**이 유일한 이탈 경로이고, 그 판정 주기가 리밸런스 주기다. 월 1회
= 국장 core 루프의 월 회전율 캡과 같은 시간 축이며, 스크린 입력(SEC 분기 재무)이 분기마다 갱신되는
데이터라 그보다 잦은 회전은 **비용만 늘고 정보가 없다**. 전부 측정 전 출발점이다(env 조정 가능).

## 이 레인이 하지 **않는** 것 (불가침)

  · 실주문을 만들지 않는다 — ``us_trade.execute``·KIS order client 를 import 하지 않는다.
  · ``us_shadow_book``(단타/스윙 장부)을 읽지도 쓰지도 않는다. 두 장부는 자본도 회계도 분리다
    (§자본 경계).
  · **가격을 지어내지 않는다** — 정규장 관측 마크가 없는 종목은 그 행동을 skip 하고 사유를 남긴다.
    어제 종가나 스크린 종가로 오늘 체결을 만들지 않는다.
  · 미래 스크린으로 담지 않는다 — 등재일 ≥ 체결일이면 리밸런스를 통째로 보류한다
    (계약 강제는 ``UsCoreFill.screen_asof`` 가 한 번 더 건다).

## 자본 경계 (owner 판정 대기 · ADVISORY_ONLY)

CORE 예산(``US_CORE_EQUITY_USD``)은 스윙 장부의 **분할이 아니라 별도 반사실 자본**이다. 스윙
레인은 STR-2 이후 단일 장부 NAV 의 US 배분(``capital_accounting.us_sizing_equity_usd`` = nav x 30%
/ FX)을 사이징 분모로 쓰고, 이 CORE 레인은 그 NAV 축에 **아직 배선되지 않았다**(고정 env 자본).
두 장부의 성과는 각자의 자본 기준으로 읽고 **합산하지 않는다**(성과 리더도 같은 규약 —
dashboard/us_shadow_perf_reader.py). CORE 를 단일 장부 NAV 에 합치는 것은 STR-2 잔여다.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.markets.us.us_cost_model import DEFAULT_US_COST, UsCostModel
from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_PRESENT,
    MARKET_US,
    CoreScreenSnapshot,
    load_latest_core_screen,
)
from stockbot.shared.contracts.us_core_book import (
    SIDE_BUY,
    SIDE_SELL,
    US_CORE_BOOK_MISSING,
    US_CORE_BOOK_UNREADABLE,
    US_CORE_STATUS_SCHEMA,
    UsCoreBook,
    UsCoreBookError,
    UsCoreBookRead,
    UsCoreFill,
    UsCoreFillLog,
    UsCoreStatus,
    append_us_core_fill,
    apply_us_slippage,
    load_us_core_book,
    load_us_core_fills,
    load_us_core_status,
    next_us_fill_id,
    rebuild_us_core_book_from_fills,
    save_us_core_book,
    us_core_holdings_value_usd,
    us_leg_cost_usd,
)
from stockbot.shared.paths import us_core_fills_path, us_core_status_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.us_core_screen import UsCoreScreenParams

log = get_logger(__name__)

# ── prior (전부 UNMEASURED_PRIOR · env 조정 대상 — 최적값 주장 아님) ────────────────────
# US_CORE_TOP_N = 등가중으로 담을 종목 수. 10 근거: ①한 종목 목표 비중 10% 로 개별 종목 사고의
#   타격이 버킷의 1/10 로 묶인다 ②아래 섹터 캡 2 와 맞물려 최소 5 섹터가 강제된다 ③스크린
#   스냅샷의 표시 상위(top_n=50) 안쪽이라 순위 잡음이 가장 작은 구간만 쓴다. **측정 후 조정**:
#   us_core_screen_forward 의 +21d rank-IC 가 상위 몇 분위까지 유효한지 나온 뒤 재설정한다.
DEFAULT_US_CORE_TOP_N = 10
# US_CORE_EQUITY_USD = CORE 버킷의 반사실 자본(고정). 스윙 레인의 분모(단일 장부 NAV x 30%)와
#   달리 아직 NAV 축에 배선되지 않았다 — 그 자본의 분할도 아니다(모듈 docstring §자본 경계).
DEFAULT_US_CORE_EQUITY_USD = 100_000.0
# US_CORE_MAX_PER_SECTOR = 한 섹터 최대 편입 수(0 = 해제). 2 = 시나리오 레인의 섹터 캡
#   (us_scenario.DEFAULT_US_MAX_PER_SECTOR)과 **같은 값**을 쓴다 — 같은 위험(섹터 상관으로 N
#   종목이 사실상 한 베팅)이라 두 레인이 다른 값을 쓸 근거가 아직 없다. 2/10 = 섹터당 20%.
DEFAULT_US_CORE_MAX_PER_SECTOR = 2
# US_CORE_MIN_DOLLAR_VOLUME_USD = 편입 하한(60일 일 거래대금 중앙값). 값은 스크린의 표시 태그
#   기준(UsCoreScreenParams.thin_liquidity_usd = $10M)을 **그대로 재사용**한다(새 상수 발명 0).
#   스크린에서는 표시 태그지만 여기서는 하드컷인 이유 = 스크린은 순위표이고 이 레인은 실제로
#   담기 때문이다. ⚠️ 값이 **미상**(None)인 종목도 제외한다 — 결측을 통과로 강등하지 않는다.
DEFAULT_US_CORE_MIN_DOLLAR_VOLUME_USD = UsCoreScreenParams().thin_liquidity_usd

# 결과 status (국장 core_rebalance 동형 어휘)
STATUS_EXECUTED = "EXECUTED"      # 체결 1건 이상 기록
STATUS_NO_ACTION = "NO_ACTION"    # 정상 평가했으나 오늘 집행할 것이 없다
STATUS_SKIPPED = "SKIPPED"        # 게이트·소스 결손으로 평가 자체를 안 했다(사유 동반)
STATUS_FAILED = "FAILED"          # 평가 중 예상 못 한 실패(사유 동반)

# skip 사유
SKIP_OFF_SESSION = "off_session"                    # 정규장이 아니다(체결시킬 프린트가 없다)
SKIP_ALREADY_RAN_TODAY = "already_ran_today"        # 오늘 이미 평가했다(하루 1회)
SKIP_NO_LIVE_MARK = "no_live_mark"                  # 그 종목의 정규장 관측가가 없다
SKIP_SCREEN_MISSING = "screen_missing"              # 스크린 스냅샷 부재(레인 미가동 정상)
SKIP_SCREEN_UNREADABLE = "screen_unreadable"        # 스냅샷 손상
SKIP_SCREEN_NOT_BEFORE_FILL = "screen_not_before_fill"  # 등재일 >= 체결일(look-ahead)
SKIP_LEDGER_UNTRUSTWORTHY = "ledger_untrustworthy"  # 저널 손상/타 파티션 혼입 → 집행 금지
SKIP_BOOK_UNREADABLE = "book_unreadable"            # 보유 스냅샷 손상
SKIP_BELOW_ONE_SHARE = "below_one_share"            # 목표 금액이 1주 값에 못 미친다
SKIP_BUDGET_EXHAUSTED = "core_budget_exhausted"     # 취득원가 합이 CORE 자본을 넘는다
SKIP_ENTRY_HOLD = "entry_hold"                      # 진입 게이트(kill 등) — 매수만 보류
SKIP_RETRY_BACKOFF = "retry_backoff"                # 결손 재시도 간격 미도달(폴 예산 보호)
SKIP_APPEND_FAILED = "append_failed"                # 저널 append 실패(행동이 일어나지 않았다)
SKIP_PARAMS_ENV_INVALID = "core_params_env_invalid"  # env 오설정 — 호출자(러너)가 붙이는 사유

# ── U4: 운영자 주의(alert) 축 ─────────────────────────────────────────────────────────────
# 저널 손상(``UsCoreFillLog.trustworthy`` False)은 fail-closed 로 옳지만, 그 정지가 **영구**라는 것이
# 문제였다: 레인이 매 틱 SKIPPED 로 돌아 나오고 사유는 tick 요약 dict 안에만 있어 아무 표면에도
# 뜨지 않았다(러너 stdout 조각은 체결/심볼 skip/FAILED 만 각인). 사람이 알아채기 전까지 CORE 는
# 조용히 죽어 있다. 자가 복구는 하지 않는다(잘린 저널을 봇이 고치면 그게 곧 원장 날조다) —
# **사람이 고치도록 크게 알린다**가 이 축의 계약이다.
CORE_ALERT_LEDGER_UNTRUSTWORTHY = "CORE_LEDGER_UNTRUSTWORTHY"
CORE_ALERT_RECOVERY = (
    "CORE 레인이 정지했다(자가 복구 없음). ①저널 마지막 줄이 절단됐는지 확인: "
    "`tail -c 400 <journal>` ②마지막 신뢰 fill_id 이후의 손상 줄만 사람이 판단해 제거하거나 "
    "완결된 JSON 으로 복원 ③보유 스냅샷(us_core_book)은 손대지 않는다(저널에서 재생된다) "
    "④다음 틱에 레인이 자동 재개된다(최소 재시도 간격 15분)."
)

# 결손(retryable) 재시도 최소 간격(초). 러너 틱은 10초 주기라 이 하한이 없으면 스크린이 없는 날
# 보유 N 종목을 하루 종일 매 틱 폴한다(레인 1회의 시세 예산이 세션 전체로 번진다). 리밸런스는 월 1회
# 사건이라 15분 지연에 잃는 것이 없고, 결손이 풀리면 그 다음 시도가 같은 달 안에서 집행한다.
US_CORE_RETRY_MIN_INTERVAL_SEC = 900.0

# 선별 제외 사유(스크린 → 목표)
EXCLUDE_THIN_LIQUIDITY = "thin_liquidity_below_floor"
EXCLUDE_LIQUIDITY_UNKNOWN = "liquidity_unknown"
EXCLUDE_SECTOR_CAP = "sector_cap"
EXCLUDE_NON_COMMON_EQUITY = "non_common_equity"
EXCLUDE_SCREEN_CLOSE_UNKNOWN = "screen_close_unknown"

# 보통주 아닌 상장물 배제 토큰(상장명 소문자 부분일치). **스크린을 고치지 않고 레인에서** 거르는
# 이유: 스크린 랭킹은 forward 판정 계약이 2026-08-23 에 동결돼 있어(stockbot/learning/
# us_core_screen_forward.py) 순위를 바꾸면 과거 등재분과의 비교가 깨진다. 스크린은 순위표이고
# **실제로 담는 것은 이 레인**이므로, 편입 자격은 여기서 판정한다.
#
# 실측 근거(read-only probe · data/us/observe/core_screen/US_2026-09-04.json 상위 20행):
#   'GOOGN' = "Alphabet Inc. - Depositary Shares representing a 1/20th Interest in a Share of
#             Series B Mandatory Convertible **Preferred** Stock"  (rank 10)
#   'GOOGM' = 같은 구조의 Series A                                   (rank 11)
# 둘이 상위 10 슬롯 중 2개(= 버킷의 20%)를 차지했다. 이것들은 보통주가 아니라 **의무전환 우선주에
# 대한 예탁증서**이고, E/P·B/P·GP/A 같은 보통주 지분 팩터가 그 청구권 구조에 그대로 적용되지
# 않는다(같은 발행사의 펀더멘털을 다른 증권에 붙여 사는 셈). 토큰을 'preferred' 하나로 좁힌 이유 =
# 오탐 비용이 크기 때문이다: 'trust'는 정상 보통주인 REIT 이름에 흔하고('... Real Estate Investment
# Trust'), 'depositary'는 보통주 ADR('VALE ... American Depositary Shares Each Representing one
# common share')을 함께 죽인다. 보통주 상장명에 'preferred' 가 들어가는 사례는 관측되지 않았다.
NON_COMMON_EQUITY_NAME_TOKENS: tuple[str, ...] = ("preferred",)

# 체결 사유(원장 ``reason`` 에 그대로 들어간다 — 사후 "왜 샀나"의 1차 근거)
REASON_SCREEN_ENTRY = "core_screen_entry"
REASON_SCREEN_DROPOUT = "core_screen_dropout"

# 다음 실행에서 **다시 시도해야** 하는 skip(데이터·게이트 결손). 이 사유로 멈춘 달은 리밸런스를
# 완료한 것으로 각인하지 않는다 — 그러지 않으면 마크 하나 없는 날 한 번으로 그 달이 통째로 넘어간다.
RETRYABLE_SKIP_REASONS = frozenset({
    SKIP_NO_LIVE_MARK,
    SKIP_SCREEN_MISSING,
    SKIP_SCREEN_UNREADABLE,
    SKIP_SCREEN_NOT_BEFORE_FILL,
    SKIP_LEDGER_UNTRUSTWORTHY,
    SKIP_BOOK_UNREADABLE,
    SKIP_ENTRY_HOLD,
    SKIP_BUDGET_EXHAUSTED,
    SKIP_APPEND_FAILED,
})


def _is_retryable(reason: str) -> bool:
    """skip 사유가 재시도 대상인가. 사유는 ``<코드>[:상세]`` 형태라 **코드부만** 대조한다.

    (구 버그) 전체 문자열로 대조하면 상세가 붙는 사유(``entry_hold:kill_switch_active`` ·
    ``append_failed:OSError``)가 재시도 집합에서 빠져, kill 로 매수가 보류된 달이 **완료로 각인**
    된다 — 그 달의 편입이 영구 유실된다.
    """
    return reason.split(":", 1)[0] in RETRYABLE_SKIP_REASONS


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 파라미터
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreParams:
    """CORE 레인 운용 파라미터 — 전부 이름 있는 값(매직넘버 금지). 근거 = 위 prior 주석."""

    top_n: int = DEFAULT_US_CORE_TOP_N
    equity_usd: float = DEFAULT_US_CORE_EQUITY_USD
    max_per_sector: int = DEFAULT_US_CORE_MAX_PER_SECTOR
    min_dollar_volume_usd: float = DEFAULT_US_CORE_MIN_DOLLAR_VOLUME_USD
    cost_model: UsCostModel = DEFAULT_US_COST

    def __post_init__(self) -> None:
        if self.top_n < 1:
            raise ValueError(f"US_CORE_TOP_N must be >= 1, got {self.top_n}")
        if not math.isfinite(self.equity_usd) or self.equity_usd <= 0.0:
            raise ValueError(f"US_CORE_EQUITY_USD must be > 0, got {self.equity_usd}")
        if self.max_per_sector < 0:
            raise ValueError(f"US_CORE_MAX_PER_SECTOR must be >= 0, got {self.max_per_sector}")
        if not math.isfinite(self.min_dollar_volume_usd) or self.min_dollar_volume_usd < 0.0:
            raise ValueError(
                f"US_CORE_MIN_DOLLAR_VOLUME_USD must be >= 0, got {self.min_dollar_volume_usd}"
            )

    @property
    def target_frac(self) -> float:
        """한 종목 목표 비중(등가중) = 1/N."""
        return 1.0 / float(self.top_n)

    @property
    def target_notional_usd(self) -> float:
        """한 종목 목표 명목(USD) = 자본 × 목표 비중."""
        return self.equity_usd * self.target_frac

    @classmethod
    def from_settings(cls, settings: Any) -> UsCoreParams:
        """``Settings``(또는 ``get(key)`` 를 갖는 매핑)에서 env 오버라이드를 읽는다.

        규약은 형제 게이트(``us_trade/entry/us_scenario.py::UsPlanGates.from_settings``)와 **동일**:
        빈 문자열 = 미설정(prior 유지) · 비수치 = fail-loud. 조용한 prior 폴백을 하지 않는 이유는
        오타 하나가 "설정한 줄 알았는데 기본값으로 돌던" 레인을 만들기 때문이다 — 호출자(러너)가
        이 예외를 잡아 **CORE 레인만** 보류하고 그 사유를 영수증에 남긴다.

        env 키: ``US_CORE_TOP_N`` · ``US_CORE_EQUITY_USD`` · ``US_CORE_MAX_PER_SECTOR`` ·
        ``US_CORE_MIN_DOLLAR_VOLUME_USD``. 비용 모델은 env 축이 아니다(요율 SSOT = us_cost_model).
        """
        def _f(key: str, default: float) -> float:
            raw = settings.get(key)
            if raw is None or str(raw).strip() == "":
                return default
            try:
                return float(str(raw).strip())
            except ValueError as exc:
                raise ValueError(f"{key} must be numeric") from exc

        def _i(key: str, default: int) -> int:
            raw = settings.get(key)
            if raw is None or str(raw).strip() == "":
                return default
            try:
                return int(str(raw).strip())
            except ValueError as exc:
                raise ValueError(f"{key} must be an integer") from exc

        return cls(
            top_n=_i("US_CORE_TOP_N", DEFAULT_US_CORE_TOP_N),
            equity_usd=_f("US_CORE_EQUITY_USD", DEFAULT_US_CORE_EQUITY_USD),
            max_per_sector=_i("US_CORE_MAX_PER_SECTOR", DEFAULT_US_CORE_MAX_PER_SECTOR),
            min_dollar_volume_usd=_f(
                "US_CORE_MIN_DOLLAR_VOLUME_USD", DEFAULT_US_CORE_MIN_DOLLAR_VOLUME_USD,
            ),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 선별 (순수)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreTarget:
    """편입 목표 1건 — 스크린 순위·섹터·등가중 목표 비중."""

    symbol: str
    rank: int                    # 스크린 등재 순위(1부터) — 제외분을 건너뛰기 **전**의 원 순위
    sector: str
    composite_score: float
    target_frac: float


@dataclass(frozen=True)
class UsCoreSelection:
    """선별 결과 — 목표 + 왜 빠졌는지. 제외는 사라지지 않고 사유와 함께 남는다."""

    screen_trading_date: str
    targets: tuple[UsCoreTarget, ...] = ()
    excluded: tuple[tuple[str, str], ...] = ()      # (symbol, reason)
    ranked_count: int = 0

    def symbols(self) -> tuple[str, ...]:
        return tuple(t.symbol for t in self.targets)


def select_us_core_targets(
    snapshot: CoreScreenSnapshot, params: UsCoreParams
) -> UsCoreSelection:
    """스크린 스냅샷 → 등가중 편입 목표 N 건(순수 · I/O 0).

    사다리: 복합점수 순 → **편입 자격**(보통주 여부·가격 관측 유무) → 유동성 하한(결측도 제외) →
    섹터 캡 → 상위 N. 제외분은 사유와 함께 :attr:`UsCoreSelection.excluded` 에 남는다(조용한 탈락
    금지). 자격 검사가 유동성보다 **앞**인 이유 = "살 수 있나"보다 "살 것인가"가 먼저다.
    """
    if snapshot.market != MARKET_US:
        raise ValueError(
            f"select_us_core_targets requires a US snapshot, got market={snapshot.market!r}"
        )
    targets: list[UsCoreTarget] = []
    excluded: list[tuple[str, str]] = []
    per_sector: dict[str, int] = {}
    for rank, row in enumerate(snapshot.rows, start=1):
        if len(targets) >= params.top_n:
            break
        name = (row.name or "").lower()
        if any(token in name for token in NON_COMMON_EQUITY_NAME_TOKENS):
            excluded.append((row.symbol, EXCLUDE_NON_COMMON_EQUITY))
            continue
        # 스크린이 그 행의 종가를 모른다 = 그 순위를 만든 가격 축(E/P·B/P·모멘텀)이 비었거나
        # 원장에 그 세션 봉이 없다는 뜻이다. 체결가는 라이브 마크로 만들지만, **어떤 가격도 모르는
        # 행을 순위만 보고 담지 않는다**(실측: PBI·UAN·CQP 가 close=None 인 채 상위에 있었다).
        close = row.close
        if close is None or not (isinstance(close, (int, float)) and close > 0.0):
            excluded.append((row.symbol, EXCLUDE_SCREEN_CLOSE_UNKNOWN))
            continue
        mdv = row.median_dollar_volume_usd
        if mdv is None:
            excluded.append((row.symbol, EXCLUDE_LIQUIDITY_UNKNOWN))
            continue
        if mdv < params.min_dollar_volume_usd:
            excluded.append((row.symbol, EXCLUDE_THIN_LIQUIDITY))
            continue
        sector = row.sector or ""
        if params.max_per_sector > 0 and per_sector.get(sector, 0) >= params.max_per_sector:
            excluded.append((row.symbol, EXCLUDE_SECTOR_CAP))
            continue
        per_sector[sector] = per_sector.get(sector, 0) + 1
        targets.append(
            UsCoreTarget(
                symbol=row.symbol,
                rank=rank,
                sector=sector,
                composite_score=row.composite_score,
                target_frac=params.target_frac,
            )
        )
    return UsCoreSelection(
        screen_trading_date=snapshot.trading_date,
        targets=tuple(targets),
        excluded=tuple(excluded),
        ranked_count=snapshot.ranked_count,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 행동 결정 (순수)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreAction:
    """리밸런스 행동 1건. 수량은 여기서 정하지 않는다 — 체결가(마크)가 있어야 나온다."""

    symbol: str
    side: str
    reason: str
    target_frac: float | None = None
    current_frac: float | None = None
    rank: int | None = None
    qty: int | None = None          # SELL 만 사전 확정(보유 전량). BUY 는 체결가에서 파생.


def decide_us_core_actions(
    book: UsCoreBook | None,
    selection: UsCoreSelection,
    params: UsCoreParams,
) -> tuple[UsCoreAction, ...]:
    """(보유, 목표) → 행동. **청산 먼저·매수 나중**(같은 실행 안에서 예산이 풀린다).

    v1 규약(의도적 단순화 · 근거를 남긴다):
      · 목표에 있고 이미 보유 → **아무것도 하지 않는다**. 비중 드리프트만으로 추가매수·트림을
        하지 않는 이유 = ①CORE 는 스탑이 없는 대신 회전이 유일한 비용축이라 드리프트 리밸런싱은
        비용만 늘린다 ②등가중은 **편입 시점의 규칙**이고 그 뒤 드리프트를 허용하는 것이 "승자를
        놔둔다"는 CORE 의 성격과 정합이다. 밴드 리밸런싱은 표본이 쌓인 뒤 판정할 별건이다.
      · 목표에서 빠진 보유 → 전량 청산(``core_screen_dropout``). CORE 의 유일한 이탈 경로다.
      · 목표에 있고 미보유 → 신규 매수(``core_screen_entry``), 목표 명목 = 자본/N.
    """
    holdings = book.by_symbol() if book is not None else {}
    target_symbols = set(selection.symbols())
    actions: list[UsCoreAction] = []
    for symbol in sorted(holdings):
        if symbol in target_symbols:
            continue
        actions.append(
            UsCoreAction(
                symbol=symbol,
                side=SIDE_SELL,
                reason=REASON_SCREEN_DROPOUT,
                target_frac=0.0,
                qty=holdings[symbol].qty,
            )
        )
    for target in selection.targets:
        if target.symbol in holdings:
            continue
        actions.append(
            UsCoreAction(
                symbol=target.symbol,
                side=SIDE_BUY,
                reason=REASON_SCREEN_ENTRY,
                target_frac=target.target_frac,
                current_frac=0.0,
                rank=target.rank,
            )
        )
    return tuple(actions)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 레인 실행 (I/O)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class UsCoreLaneResult:
    """레인 1회 실행 결과 — 러너 tick 요약과 영수증이 같은 객체에서 나온다(사실 이원화 금지)."""

    status: str
    trading_date: str
    reason: str | None = None
    rebalance_due: bool = False
    rebalance_completed: bool = False
    screen_trading_date: str | None = None
    fills: tuple[str, ...] = ()
    skipped: tuple[tuple[str, str], ...] = ()      # (symbol, reason)
    excluded: tuple[tuple[str, str], ...] = ()
    targets: tuple[str, ...] = ()
    holdings: int = 0
    marked: int = 0
    unmarked: int = 0
    holdings_value_usd: float | None = None
    cost_basis_usd: float | None = None
    realized_net_usd: float | None = None
    error: str | None = None
    # U4: 운영자 주의 블록(정상 실행에서는 None). 영수증·tick 요약·러너 stdout 이 **같은 객체**에서
    # 나오므로 세 표면의 사실이 갈라지지 않는다.
    alert: dict[str, Any] | None = None

    def to_summary(self) -> dict[str, Any]:
        """러너 tick 요약용 압축 dict(빈 값도 키를 유지 — 소비자가 부재/0 을 구분하려고 방어하지 않게)."""
        return {
            "status": self.status,
            "reason": self.reason,
            "rebalance_due": self.rebalance_due,
            "rebalance_completed": self.rebalance_completed,
            "screen_trading_date": self.screen_trading_date,
            "fills": list(self.fills),
            "skipped": [{"symbol": s, "reason": r} for s, r in self.skipped],
            "targets": list(self.targets),
            "holdings": self.holdings,
            "marked": self.marked,
            "unmarked": self.unmarked,
            "holdings_value_usd": self.holdings_value_usd,
            "realized_net_usd": self.realized_net_usd,
            "error": self.error,
            "alert": dict(self.alert) if self.alert else None,
        }


QuoteFn = Callable[[str], float | None]


def run_us_core_lane(
    *,
    ledger_dir: str | Path,
    observe_dir: str | Path,
    mode: str,
    trading_date: str,
    now_iso: str,
    quote_fn: QuoteFn,
    params: UsCoreParams,
    session_open: bool,
    entry_holds: Sequence[str] = (),
    force: bool = False,
) -> UsCoreLaneResult:
    """CORE 레인 1회 — 하루 1회 마크 관측 + 그 달 첫 실행이면 리밸런스. **never raises**.

    러너 스레드가 이 함수를 부르므로 어떤 예외도 그 스레드로 나가지 않는다(``run_tick`` 의 다른
    보호 경로와 같은 계약) — 실패는 :attr:`UsCoreLaneResult.status` ``FAILED`` 와 사유로 나온다.

    ``quote_fn`` = 심볼 → 정규장 관측가(없으면 None). 시세 클라이언트를 여기서 만들지 않는다 —
    러너가 이미 쥔 클라이언트·rate limiter 를 재사용해야 폴 예산이 한 곳에서 관리된다.
    ``entry_holds`` = 러너의 신규 진입 보류 사유(kill 등). **매수만** 막고 청산은 계속한다
    (EXIT-always 와 같은 방향 — 진입 게이트가 보유 정리를 막지 않는다).
    """
    try:
        # ⚠️ 권위 게이트도 try 안이다: try 밖이면 컷오버 뒤 ``LegacyAuthorityRetired`` 가 러너
        # 스레드로 전파해 never-raises 계약이 깨진다. 안에서는 FAILED + 사유로만 나온다.
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return _run_once(
            ledger_dir=ledger_dir, observe_dir=observe_dir, mode=mode,
            trading_date=trading_date, now_iso=now_iso, quote_fn=quote_fn,
            params=params, session_open=session_open, entry_holds=tuple(entry_holds),
            force=force,
        )
    except Exception as exc:      # 러너 스레드 보호(어떤 예외도 결과에 싣고 스레드로 내보내지 않는다)
        log.warning("us_core_lane failed date=%s: %s", trading_date, exc)
        return UsCoreLaneResult(
            status=STATUS_FAILED, trading_date=trading_date,
            reason="unexpected_error", error=f"{type(exc).__name__}: {exc}"[:300],
        )


def _run_once(
    *,
    ledger_dir: str | Path,
    observe_dir: str | Path,
    mode: str,
    trading_date: str,
    now_iso: str,
    quote_fn: QuoteFn,
    params: UsCoreParams,
    session_open: bool,
    entry_holds: tuple[str, ...],
    force: bool,
) -> UsCoreLaneResult:
    if not session_open:
        # 정규장이 아니면 체결시킬 프린트가 없다. 영수증도 쓰지 않는다(관측 없는 실행 = 잡음).
        return UsCoreLaneResult(
            status=STATUS_SKIPPED, trading_date=trading_date, reason=SKIP_OFF_SESSION,
        )

    status_read = load_us_core_status(mode=mode, ledger_dir=ledger_dir)
    # 하루 1회 — 단, **미완의 리밸런스**(due 였는데 데이터·게이트 결손으로 못 끝냄)는 예외다.
    # 그러지 않으면 개장 직후 마크 하나 없던 첫 틱 한 번이 그날 전체를 잠그고, 그 달의 리밸런스가
    # 다음 달로 밀린다(월 1회 축에서는 하루 유실이 곧 한 달 유실이다). 재시도 폭주는 아래 backoff
    # 가 막는다 — "잠그지 않되 매 틱 폴하지도 않는다".
    unfinished = status_read.last_rebalance_due and not status_read.last_rebalance_completed
    if (
        not force
        and status_read.last_run_date == trading_date
        and status_read.last_status in (STATUS_EXECUTED, STATUS_NO_ACTION)
        and not unfinished
    ):
        return UsCoreLaneResult(
            status=STATUS_SKIPPED, trading_date=trading_date, reason=SKIP_ALREADY_RAN_TODAY,
        )
    # 결손으로 멈춘 실행의 재시도 간격(폴 예산 보호 — US_CORE_RETRY_MIN_INTERVAL_SEC 주석).
    # 영수증을 못 읽었거나(마크 없음) 스탬프가 깨졌으면 **막지 않는다**: 판독 실패로 레인을 잠그면
    # 그 달 리밸런스가 조용히 사라진다(관측 파일의 결손이 원장 사건을 죽이면 안 된다).
    if not force and status_read.last_run_date == trading_date:
        elapsed = _elapsed_seconds(status_read.last_run_at_utc, now_iso)
        if elapsed is not None and elapsed < US_CORE_RETRY_MIN_INTERVAL_SEC:
            return UsCoreLaneResult(
                status=STATUS_SKIPPED, trading_date=trading_date, reason=SKIP_RETRY_BACKOFF,
                error=(
                    f"직전 시도({status_read.last_status})로부터 {elapsed:.0f}s < "
                    f"{US_CORE_RETRY_MIN_INTERVAL_SEC:.0f}s"
                ),
            )

    # ── 원장 판독(fail-closed) ────────────────────────────────────────────────────────
    fill_log = load_us_core_fills(mode=mode, ledger_dir=ledger_dir)
    if not fill_log.trustworthy:
        detail = fill_log.error or (
            f"malformed={fill_log.malformed} mode_mismatch={fill_log.mode_mismatch}"
        )
        # U4: 이 정지는 영구다(자가 복구 없음) — 그래서 사유를 tick 요약 안에 묻어두지 않고
        # ①영수증의 alert 블록 ②CRITICAL 로그 ③러너 stdout 조각 세 곳에 올린다. 마지막 신뢰
        # fill_id 를 함께 실어야 사람이 "어디까지가 온전한가"를 파일을 뒤지지 않고 판단한다.
        last_trusted = fill_log.fills[-1].fill_id if fill_log.fills else None
        alert = {
            "kind": CORE_ALERT_LEDGER_UNTRUSTWORTHY,
            "reason": SKIP_LEDGER_UNTRUSTWORTHY,
            "detail": detail[:300],
            "journal_path": str(us_core_fills_path(ledger_dir, mode=mode)),
            "last_trusted_fill_id": last_trusted,
            "trusted_fill_count": len(fill_log.fills),
            "malformed": fill_log.malformed,
            "mode_mismatch": fill_log.mode_mismatch,
            "self_healing": False,
            "recovery": CORE_ALERT_RECOVERY,
        }
        log.critical(
            "us_core_lane_halted_ledger_untrustworthy date=%s detail=%s "
            "last_trusted_fill_id=%s trusted_fills=%d — %s",
            trading_date, alert["detail"], last_trusted, len(fill_log.fills),
            CORE_ALERT_RECOVERY,
        )
        result = UsCoreLaneResult(
            status=STATUS_SKIPPED, trading_date=trading_date,
            reason=SKIP_LEDGER_UNTRUSTWORTHY, error=detail[:300], alert=alert,
        )
        _write_status(ledger_dir=ledger_dir, mode=mode, now_iso=now_iso,
                      result=result, status_read=status_read, marks={}, params=params)
        return result

    book_read = load_us_core_book(mode=mode, ledger_dir=ledger_dir)
    if book_read.status == US_CORE_BOOK_UNREADABLE:
        result = UsCoreLaneResult(
            status=STATUS_SKIPPED, trading_date=trading_date,
            reason=SKIP_BOOK_UNREADABLE, error=(book_read.error or "")[:300],
        )
        _write_status(ledger_dir=ledger_dir, mode=mode, now_iso=now_iso,
                      result=result, status_read=status_read, marks={}, params=params)
        return result
    book = book_read.book
    if book_read.status == US_CORE_BOOK_MISSING or book is None:
        book = rebuild_us_core_book_from_fills(fill_log.fills, mode=mode, asof_utc=now_iso)
    elif book.fill_count != len(fill_log.fills):
        # 스냅샷이 저널보다 뒤처졌다(append 직후 크래시) 또는 앞섰다(있을 수 없음 = 손상).
        if book.fill_count > len(fill_log.fills):
            result = UsCoreLaneResult(
                status=STATUS_SKIPPED, trading_date=trading_date, reason=SKIP_BOOK_UNREADABLE,
                error=(
                    f"스냅샷 fill_count({book.fill_count}) > 저널 줄 수({len(fill_log.fills)}) — "
                    "저널이 잘렸거나 스냅샷이 다른 원장의 것이다. 자동 재생하지 않는다."
                ),
            )
            _write_status(ledger_dir=ledger_dir, mode=mode, now_iso=now_iso,
                          result=result, status_read=status_read, marks={}, params=params)
            return result
        book = rebuild_us_core_book_from_fills(fill_log.fills, mode=mode, asof_utc=now_iso)
        save_us_core_book(book, ledger_dir=ledger_dir)

    # ── 리밸런스 due 판정 ─────────────────────────────────────────────────────────────
    # "그 달의 리밸런스를 **끝냈나**"의 권위는 영수증이다(``last_rebalance_month`` = 결손 없이 끝난
    # 달만 전진한다). 저널의 마지막 체결월은 그 답이 될 수 없다 — 마크 하나가 없어 3건 중 2건만
    # 담은 달도 그 달의 체결이 있으므로, 저널을 권위로 쓰면 **부분 편입으로 그 달이 닫힌다**
    # (남은 종목은 다음 달까지 유실). 저널은 영수증이 아예 없을 때(파일 유실)만 폴백으로 쓴다:
    # 그때는 체결이 있는 달을 "이미 돈 달"로 보는 것이 두 번 담는 것보다 안전하다.
    journal_month = max((f.trade_date[:7] for f in fill_log.fills), default=None)
    last_month = (
        status_read.last_rebalance_month if status_read.last_run_date is not None
        else journal_month
    )
    current_month = trading_date[:7]
    rebalance_due = force or last_month is None or last_month < current_month

    selection: UsCoreSelection | None = None
    screen_skip: str | None = None
    if rebalance_due:
        selection, screen_skip = _load_selection(
            observe_dir=observe_dir, trading_date=trading_date, params=params,
        )

    # ── 마크 관측(보유 + 목표 합집합) ────────────────────────────────────────────────────────
    watch = sorted(
        {h.symbol for h in book.holdings}
        | (set(selection.symbols()) if selection is not None else set())
    )
    marks: dict[str, float] = {}
    for symbol in watch:
        price = quote_fn(symbol)
        if price is None or isinstance(price, bool) or not isinstance(price, (int, float)):
            continue
        value = float(price)
        if math.isfinite(value) and value > 0.0:
            marks[symbol] = value

    skipped: list[tuple[str, str]] = []
    new_fills: list[UsCoreFill] = []

    if rebalance_due and selection is None:
        if screen_skip == SKIP_SCREEN_MISSING and not _ledger_in_service(
            fill_log, book_read, status_read
        ):
            # 아직 아무것도 없는 레인(스크린 스냅샷 0 · 체결 0 · 보유 0 · 영수증 0)이다. 여기서
            # 영수증을 쓰면 **가동한 적 없는 레인이 원장 디렉토리를 만든다** — 상태 없음과 "돌았는데
            # 소스가 없다"가 파일 존재로 구분되지 않고, 스크린 생산자가 켜지기 전 세션마다 빈 관측이
            # 쌓인다. 사실은 사라지지 않는다: 이 결과(SKIPPED/screen_missing)가 러너 tick 요약과
            # 로그에 그대로 실린다. 폴도 0 이다(보유·목표가 없어 관측 대상 자체가 없다).
            return UsCoreLaneResult(
                status=STATUS_SKIPPED, trading_date=trading_date,
                reason=SKIP_SCREEN_MISSING, rebalance_due=True,
            )
        skipped.append(("*", screen_skip or SKIP_SCREEN_MISSING))
    elif rebalance_due and selection is not None:
        new_fills, skipped_actions = _execute_actions(
            book=book, selection=selection, params=params, marks=marks,
            fills=fill_log.fills, mode=mode, trading_date=trading_date, now_iso=now_iso,
            entry_holds=entry_holds, ledger_dir=ledger_dir,
        )
        skipped.extend(skipped_actions)

    if new_fills:
        book = rebuild_us_core_book_from_fills(
            [*fill_log.fills, *new_fills], mode=mode, asof_utc=now_iso,
        )
        save_us_core_book(book, ledger_dir=ledger_dir)

    values, cost_basis, unmarked = us_core_holdings_value_usd(book, marks)
    retryable = any(_is_retryable(reason) for _sym, reason in skipped)
    result = UsCoreLaneResult(
        status=STATUS_EXECUTED if new_fills else STATUS_NO_ACTION,
        trading_date=trading_date,
        reason=None if not skipped else "partial_skip",
        rebalance_due=rebalance_due,
        # 데이터·게이트 결손으로 한 건이라도 못 한 리밸런스는 **완료로 각인하지 않는다** —
        # 다음 정규장 실행이 같은 달에 다시 시도한다.
        rebalance_completed=bool(rebalance_due and selection is not None and not retryable),
        screen_trading_date=selection.screen_trading_date if selection is not None else None,
        fills=tuple(
            f"{f.symbol} {f.side.lower()}{f.qty}@{f.price_usd:.4f}" for f in new_fills
        ),
        skipped=tuple(skipped),
        excluded=selection.excluded if selection is not None else (),
        targets=selection.symbols() if selection is not None else (),
        holdings=len(book.holdings),
        marked=len(marks),
        unmarked=unmarked,
        holdings_value_usd=round(math.fsum(values.values()), 4),
        cost_basis_usd=round(cost_basis, 4),
        realized_net_usd=book.realized_net_usd,
    )
    _write_status(ledger_dir=ledger_dir, mode=mode, now_iso=now_iso,
                  result=result, status_read=status_read, marks=marks, params=params)
    return result


def _ledger_in_service(
    fill_log: UsCoreFillLog, book_read: UsCoreBookRead, status_read: UsCoreStatus,
) -> bool:
    """이 레인이 **한 번이라도 가동했나** — 체결·보유 스냅샷·영수증 중 하나라도 있으면 True.

    셋 다 없으면 원장 자체가 존재하지 않는 상태이고, 그때 관측 파일을 만드는 것은 "상태 없음"을
    "상태 있음"으로 바꾸는 쓰기다(crash-only 규율: 사건 없이 파일을 만들지 않는다).
    """
    return (
        bool(fill_log.fills)
        or book_read.status != US_CORE_BOOK_MISSING
        or status_read.last_run_date is not None
    )


def _load_selection(
    *, observe_dir: str | Path, trading_date: str, params: UsCoreParams,
) -> tuple[UsCoreSelection | None, str | None]:
    """최신 US 스크린 → 선별. 부재·손상·look-ahead 는 (None, 사유)."""
    read = load_latest_core_screen(observe_dir, market=MARKET_US)
    if read.status != CORE_SCREEN_PRESENT or read.snapshot is None:
        return None, (
            SKIP_SCREEN_UNREADABLE if read.error else SKIP_SCREEN_MISSING
        )
    snapshot = read.snapshot
    if snapshot.trading_date >= trading_date:
        # 등재 세션의 종가로 만든 순위를 그 세션(또는 그 이전 미래분)에 담을 수 없다.
        return None, SKIP_SCREEN_NOT_BEFORE_FILL
    return select_us_core_targets(snapshot, params), None


def _execute_actions(
    *,
    book: UsCoreBook,
    selection: UsCoreSelection,
    params: UsCoreParams,
    marks: Mapping[str, float],
    fills: Sequence[UsCoreFill],
    mode: str,
    trading_date: str,
    now_iso: str,
    entry_holds: tuple[str, ...],
    ledger_dir: str | Path,
) -> tuple[list[UsCoreFill], list[tuple[str, str]]]:
    """행동 → 반사실 체결(저널 append). 체결가는 마크 + 슬리피지, 비용은 편측 산식.

    예산 가드: 취득원가 합이 CORE 자본을 넘는 매수는 집행하지 않는다(``core_budget_exhausted``).
    드리프트로 시가평가가 자본을 넘는 것은 정상이지만(승자를 놔둔다), **새로 투입하는 원가**가
    자본을 넘으면 그것은 없는 돈을 쓴 것이다.
    """
    actions = decide_us_core_actions(book, selection, params)
    written: list[UsCoreFill] = []
    skipped: list[tuple[str, str]] = []
    known = list(fills)
    holdings = book.by_symbol()
    cost_basis = book.cost_basis_usd
    holdings_value = math.fsum(
        marks.get(h.symbol, h.avg_cost_usd) * h.qty for h in book.holdings
    )
    for action in actions:
        mark = marks.get(action.symbol)
        if mark is None:
            skipped.append((action.symbol, SKIP_NO_LIVE_MARK))
            continue
        if action.side == SIDE_BUY and entry_holds:
            skipped.append((action.symbol, f"{SKIP_ENTRY_HOLD}:{','.join(entry_holds)}"))
            continue
        price = apply_us_slippage(mark, action.side, params.cost_model)
        if action.side == SIDE_BUY:
            qty = int(params.target_notional_usd // price)
            if qty < 1:
                skipped.append((action.symbol, SKIP_BELOW_ONE_SHARE))
                continue
        else:
            qty = int(action.qty or holdings[action.symbol].qty)
            if qty < 1:
                skipped.append((action.symbol, SKIP_BELOW_ONE_SHARE))
                continue
        cost = us_leg_cost_usd(action.side, price, qty, params.cost_model)
        if action.side == SIDE_BUY and (cost_basis + price * qty + cost) > params.equity_usd:
            skipped.append((action.symbol, SKIP_BUDGET_EXHAUSTED))
            continue
        current_frac = None
        if action.side == SIDE_SELL and holdings_value > 0.0:
            held = holdings[action.symbol]
            current_frac = (marks.get(action.symbol, held.avg_cost_usd) * held.qty) / holdings_value
        fill = UsCoreFill(
            symbol=action.symbol,
            side=action.side,
            qty=qty,
            price_usd=price,
            cost_usd=cost,
            asof_utc=now_iso,
            trade_date=trading_date,
            reason=action.reason,
            mode=mode,
            target_frac=action.target_frac,
            current_frac=action.current_frac if action.side == SIDE_BUY else current_frac,
            screen_asof=selection.screen_trading_date,
            screen_rank=action.rank,
            fill_id=next_us_fill_id(known, trade_date=trading_date, symbol=action.symbol),
        )
        try:
            append_us_core_fill(fill, ledger_dir=ledger_dir)
        except (UsCoreBookError, OSError) as exc:
            # 한 종목의 append 실패가 나머지 행동을 죽이지 않는다(사유는 남긴다).
            log.warning("us_core_fill_append_failed symbol=%s: %s", action.symbol, exc)
            skipped.append((action.symbol, f"{SKIP_APPEND_FAILED}:{type(exc).__name__}"))
            continue
        known.append(fill)
        written.append(fill)
        if action.side == SIDE_BUY:
            cost_basis += price * qty + cost
        else:
            cost_basis -= holdings[action.symbol].cost_basis_usd
    return written, skipped


def _write_status(
    *,
    ledger_dir: str | Path,
    mode: str,
    now_iso: str,
    result: UsCoreLaneResult,
    status_read: UsCoreStatus,
    marks: Mapping[str, float],
    params: UsCoreParams,
) -> None:
    """영수증 저장(atomic·덮어쓰기). 실패해도 예외를 올리지 않는다 — 관측이 원장을 막지 않는다.

    마크가 **여기** 사는 이유 = 보유 스냅샷은 저널의 순수 재생이라 관측값을 담으면 멱등 계약이
    깨지기 때문이다(us_core_book 모듈 docstring). 소비자(성과 리더)는 마크의 나이를 스스로 판정해야
    하므로 ``at_utc`` 를 값과 함께 싣는다.
    """
    # 그 달을 완료한 실행만 월 마커를 전진시킨다(데이터 결손으로 멈춘 달은 다음 실행이 재시도).
    last_month = (
        result.trading_date[:7] if result.rebalance_completed
        else status_read.last_rebalance_month
    )
    payload: dict[str, Any] = {
        "schema": US_CORE_STATUS_SCHEMA,
        "mode": mode,
        "asof_utc": now_iso,
        "trading_date": result.trading_date,
        "status": result.status,
        "reason": result.reason,
        "error": result.error,
        "rebalance_due": result.rebalance_due,
        "rebalance_completed": result.rebalance_completed,
        "last_rebalance_month": last_month,
        "screen_trading_date": result.screen_trading_date,
        "targets": list(result.targets),
        "excluded": [{"symbol": s, "reason": r} for s, r in result.excluded],
        "fills": list(result.fills),
        "skipped": [{"symbol": s, "reason": r} for s, r in result.skipped],
        "holdings": result.holdings,
        "holdings_value_usd": result.holdings_value_usd,
        "cost_basis_usd": result.cost_basis_usd,
        "realized_net_usd": result.realized_net_usd,
        "unmarked": result.unmarked,
        # U4: 운영자 주의 블록(정상 = None). 레인이 사람 개입 전까지 재개될 수 없는 상태일 때만
        # 채워지며, 사유·마지막 신뢰 체결·복구 절차를 한 자리에 담는다(자가 복구는 하지 않는다).
        "alert": dict(result.alert) if result.alert else None,
        "marks": {
            symbol: {"price_usd": price, "at_utc": now_iso}
            for symbol, price in sorted(marks.items())
        },
        "params": {
            "top_n": params.top_n,
            "equity_usd": params.equity_usd,
            "max_per_sector": params.max_per_sector,
            "min_dollar_volume_usd": params.min_dollar_volume_usd,
            "target_frac": params.target_frac,
            "prior_basis": "UNMEASURED_PRIOR",
        },
        "authority": "SHADOW_COUNTERFACTUAL",
        "notes": [
            "실주문 0 — 이 레인은 주문 경로를 import 하지 않는다(파티션 counterfactual 이 그 표시).",
            "CORE 자본은 단타/스윙 장부의 분할이 아니라 별도 반사실 자본이다(자본 분할 = owner 판정 대기).",
            "체결가 = 그날 첫 정규장 관측 마크 + 슬리피지(실제 시가가 아니다 — NEXT_OPEN 근사).",
        ],
    }
    try:
        write_json(us_core_status_path(ledger_dir, mode=mode), payload)
    except OSError as exc:
        log.warning("us_core_status_write_failed: %s", exc)


def _elapsed_seconds(earlier_iso: str | None, later_iso: str) -> float | None:
    """두 ISO-8601 스탬프의 경과 초. 판독 불가·역행은 ``None``(막지 않는다 = 재시도 허용).

    역행(음수)을 None 으로 접는 이유 = 시계 되돌림·다른 프로세스의 스탬프 같은 사고에서 backoff 가
    **영구 잠금**이 되는 것이 재시도 몇 번보다 나쁘기 때문이다(원장 사건 유실 > 폴 예산).
    """
    if not earlier_iso:
        return None
    try:
        earlier = datetime.fromisoformat(earlier_iso)
        later = datetime.fromisoformat(later_iso)
    except (TypeError, ValueError):
        return None
    if earlier.tzinfo is None or later.tzinfo is None:
        return None
    delta = (later - earlier).total_seconds()
    return delta if delta >= 0.0 else None


__all__ = [
    "CORE_ALERT_LEDGER_UNTRUSTWORTHY",
    "CORE_ALERT_RECOVERY",
    "DEFAULT_US_CORE_EQUITY_USD",
    "DEFAULT_US_CORE_MAX_PER_SECTOR",
    "DEFAULT_US_CORE_MIN_DOLLAR_VOLUME_USD",
    "DEFAULT_US_CORE_TOP_N",
    "EXCLUDE_LIQUIDITY_UNKNOWN",
    "EXCLUDE_NON_COMMON_EQUITY",
    "EXCLUDE_SCREEN_CLOSE_UNKNOWN",
    "EXCLUDE_SECTOR_CAP",
    "EXCLUDE_THIN_LIQUIDITY",
    "NON_COMMON_EQUITY_NAME_TOKENS",
    "REASON_SCREEN_DROPOUT",
    "REASON_SCREEN_ENTRY",
    "RETRYABLE_SKIP_REASONS",
    "SKIP_APPEND_FAILED",
    "SKIP_PARAMS_ENV_INVALID",
    "SKIP_RETRY_BACKOFF",
    "STATUS_EXECUTED",
    "STATUS_FAILED",
    "STATUS_NO_ACTION",
    "STATUS_SKIPPED",
    "US_CORE_RETRY_MIN_INTERVAL_SEC",
    "US_CORE_STATUS_SCHEMA",
    "UsCoreAction",
    "UsCoreLaneResult",
    "UsCoreParams",
    "UsCoreSelection",
    "UsCoreTarget",
    "decide_us_core_actions",
    "run_us_core_lane",
    "select_us_core_targets",
]
