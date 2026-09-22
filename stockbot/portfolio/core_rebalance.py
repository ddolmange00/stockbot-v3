"""KP-3d/5b — core(장기 적립) 리밸런스 + **계획 익절** 집행(러너 전용 · 반사실 체결 · 실주문 0).

## 무엇을 하나

거래일마다 1회, KR 정규장 안에서:

    ① **계획 익절**(KP-5b · 아래 §계획 익절) — 편입 때 서명한 ``ExitThesis`` 의 목표가에 신선 마크가
       도달했으면 절반 트림(+ 목표비중 절반 ``TARGET_RETARGET``) 또는 전량 청산(+ ``TARGET_REMOVE``).
       **한 계획은 한 번만 집행한다**(도달이 며칠 이어져도 재발화 없음 — 남은 몫은 계획 갱신 소관)
    ② 목표(KP-2b 원장) + 보유(shadow book + core book) + 자본(KP-2a 자본곡선 산식)
      → 드리프트(``portfolio_ledger.compute_drift``)
      → 제안(``portfolio_rebalance.build_rebalance_plan``)
      → 노출 거버너(``portfolio_rebalance.exposure_governor``)로 BUY 금액 조절
      → 시간축 트랜치로 당일 몫만 절단
      → **actionable 제안만** core 체결 원장에 반사실 체결로 기록 + ``REBALANCE_RECORD`` 저널 append

①이 ②보다 **먼저**인 것은 계약이다: 익절은 그날의 보유·현금·목표를 바꾸므로, 그 뒤에 드리프트를
재판독하지 않으면 방금 판 종목을 같은 틱에 되사는 제안이 나온다(:func:`_run_once` 의 재판독).

## 계획 익절 (KP-5b — owner 운용 철학 재정의 2항 · 2026-08-04)

owner 요구는 *"수익 좋으면 익절하거나 비중 줄이고 … 익절을 하면 그돈으로 또 다른종목 매수"* 인데
매도 입력 하드 차단(``portfolio_ledger.FORBIDDEN_REMOVE_INPUTS``)은 그대로 유지된다. 둘을 동시에
만족시키는 길은 하나뿐이다 — **익절 조건을 살 때 정해 원장에 박고**(KP-5a ``ExitThesis``) 팔 때는 그
계획의 도달 여부만 본다. 그래서 이 판정에 들어가는 입력은 **계획 목표가 + 현재 마크** 둘뿐이고
평단·미실현손익·수익률 순위는 어디에도 쓰지 않는다(``_execute_exit_theses`` 시그니처가 그 lock).

익절 대금은 **별도 계좌로 가지 않는다**: 현금 = 자본 - 보유가치 라는 기존 산식이 매도 즉시 반영해
(core 매도 = 보유가치 감소 + 실현손익 가산) 그대로 다음 매수 제안의 예산이 된다 — 재투입을 위한 별도
배선이 없는 것이 정상이며, 그 사실은 :func:`_collect_inputs` 의 ``cash`` 한 줄이 소유한다.

## 이 모듈이 하지 **않는** 것 (불가침)

  · 실주문을 만들지 않는다 — ``trade.execute``·KIS order client 를 import 하지 않는다. 남는 것은
    ``data/ledger/counterfactual/`` 파티션의 기록뿐이고, 파티션 이름이 그 사실의 기계적 표시다.
  · kill_switch·risk·entry 경로를 건드리지 않는다(읽지도 쓰지도 않는다).
  · **가격을 지어내지 않는다** — 라이브 마크가 없거나 stale 한 종목은 그 제안을 skip 하고 사유를
    남긴다. 어제 종가로 오늘 체결을 만들면 shadow 가 실계좌 운용이 하지 않을 거래를 날조한다
    (SH-10 자정 오청산 실사고와 같은 계열).
  · **보유 축소(sell-down)를 거버너로 집행하지 않는다 — owner 판정으로 기각·종결(2026-08-04)**.
    거버너는 신규 매수 스로틀 전용이 확정 설계다(:data:`GOVERNOR_SELL_DOWN_PENDING` 참조). 매도는
    §KP ③ 승자 트림(15% 초과 → 10%)과 **계획 익절**(§계획 익절 — KP-5b) 둘뿐이다.
  · **평단·미실현손익을 매도 판정 입력으로 쓰지 않는다** — 트림은 비중 축, 익절은 계획 목표가 축이다.

## 왜 core 체결이 shadow book 이 아닌가

``Position`` 계약은 stop 을 필수로 요구하고 수량이 1R 예산에서 파생되는데, 설계 §KP ⑦ 은 core
종목별 스탑을 **금지**한다(Kaminski-Lo 명제 1). 두 계약이 양립하지 않아 core 는 전용 원장을 갖는다
(``trade/shared/contracts/core_book.py`` 모듈 docstring 이 SSOT).

## fail-closed 지점 (판정 못 하면 집행하지 않는다)

목표 원장 손상 · core 체결 저널의 판독 불가 줄/타 파티션 혼입 · core 스냅샷 손상 · shadow book
판독 불가 · 명목자본 미확보. 전부 "모르면 사지 않는다"로 처리하고 사유를 결과에 싣는다 — 부분
정보로 체결을 만들면 원장이 조용히 틀린다.

## never raises

러너의 표면-export 데몬이 이 함수를 부르므로 어떤 예외도 그 스레드로 나가지 않는다
(``_record_equity_once`` 와 같은 계약). 실패는 :class:`CoreRebalanceResult` 의 status·reason 으로 나온다.
"""
from __future__ import annotations

import contextlib
import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, replace
from datetime import UTC, date, datetime
from datetime import time as dtime
from pathlib import Path
from typing import Any

from stockbot.app.runtime.run_mode import RunMode
from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN, KST, TradingDayCalendar
from stockbot.portfolio.equity_curve import (
    build_equity_point,
    load_equity_curve,
    read_shadow_book_equity,
)
from stockbot.portfolio.portfolio_rebalance import (
    ACTION_BUY,
    GOVERNOR_SELL_DOWN_PENDING,
    GOVERNOR_TREND_SMA_TRADING_DAYS,
    MIN_PROPOSAL_NOTIONAL_KRW,
    WINNER_TRIM_TARGET_FRAC,
    WINNER_TRIM_TRIGGER_FRAC,
    ExposureGovernor,
    RebalanceError,
    RebalancePlan,
    RebalanceProposal,
    build_rebalance_plan,
    exposure_governor,
    trailing_average,
)
from stockbot.shared.contracts.core_book import (
    CORE_BOOK_MISSING,
    CORE_BOOK_UNREADABLE,
    SIDE_BUY,
    SIDE_SELL,
    CoreBook,
    CoreBookError,
    CoreFill,
    append_core_fill,
    apply_slippage,
    core_holdings_value_by_symbol,
    leg_cost_krw,
    load_core_book,
    load_core_fills,
    monthly_traded_notional_krw,
    next_fill_id,
    read_live_marks,
    rebuild_core_book_from_fills,
    save_core_book,
)
from stockbot.shared.contracts.portfolio_ledger import (
    EVENT_REBALANCE_RECORD,
    EVENT_TARGET_REMOVE,
    EVENT_TARGET_RETARGET,
    EXIT_ACTION_FULL_EXIT,
    EXIT_ACTION_TRIM_TO_HALF,
    LEDGER_MISSING,
    LEDGER_UNREADABLE,
    REASON_THESIS_TARGET_REACHED,
    TARGETS_RECONCILE_GAP,
    TARGETS_RECONCILE_UNKNOWN,
    PortfolioLedgerError,
    PortfolioLedgerEvent,
    PortfolioTarget,
    PortfolioTargetSet,
    append_ledger_event,
    compute_drift,
    journal_write_lock,
    load_ledger_events,
    load_target_set,
    rebuild_target_set_from_journal,
    reconcile_targets_with_journal,
    save_target_set,
)
from stockbot.shared.paths import (
    core_fills_path,
    core_rebalance_status_path,
    equity_curve_path,
    index_history_cache_path,
    shadow_book_path,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import is_kr_continuous_session, market_trading_date

log = get_logger(__name__)

CORE_REBALANCE_STATUS_SCHEMA = "core_rebalance_status.v1"

# ── 시간축 트랜치 (§KP ⑤ "12분할 트랜치") ────────────────────────────────────────────────
# 근거: 리밸런스 **타이밍 운**이 연 100bp+ 의 분산을 만들고, 같은 리밸런스를 N 회로 쪼개면 그 분산이
# 1/N 로 줄어든다([C] — 설계 §KP ⑤). 12 는 "월 1회씩 1년"에서 온 수이고, 우리는 매 거래일 평가하므로
# **하루 한도 = 남은 제안 / 12**로 해석한다(잔여는 다음 거래일에 드리프트가 다시 계산해 이월된다).
# ⚠️ 12 자체는 측정 후 조정 대상이라 caller-override 로 둔다(§KP 하드코딩 금지 목록의 정신).
TRANCHE_DAYS = 12

# 트랜치가 문턱 아래로 잘라내면 영원히 못 사는 종목이 생긴다(제안 40만원 / 12 = 3.3만원 < 10만원
# 문턱 → 매일 억제). 그래서 하루 한도는 ``max(제안/12, 최소 제안 금액)`` 이다 — 12분할의 목적은
# 타이밍 분산 축소이지 매수 봉쇄가 아니다.
MIN_TRANCHE_NOTIONAL_KRW = MIN_PROPOSAL_NOTIONAL_KRW

# ── 집행 창 (개장 직후 갭·마감 직전 회피) ────────────────────────────────────────────────
# ⚠️ 09:30~14:30 은 **관행값**이다(caller-override) — §KP 어디에도 이 폭의 1차 근거는 없다. 방향만
# 근거가 있다: 개장 직후 30분은 갭 소화 구간이라 변동이 가장 크고(``market_session.
# KR_MORNING_PRIME_*`` 가 같은 창을 다른 목적으로 이미 정의한다), 마감 직전은 종가 매매 수급이 섞인다.
# core 적립은 하루 한 번 사는 **급하지 않은** 주문이라 그 두 구간을 피하는 편이 낫다.
EXECUTION_WINDOW_START = dtime(9, 30)
EXECUTION_WINDOW_END = dtime(14, 30)

# ── 마크 타당성 밴드 ─────────────────────────────────────────────────────────────────────
# 관측가가 대조축 대비 이 폭을 넘게 벗어나면 **체결하지 않는다**. 계보 = 2026-07-22 KIS 응답 진위
# 실사고([[feedback-kis-response-truth-20260722]]): ``rt_cd=0`` 은 진위 증거가 아니고 값 자체로
# 판정해야 한다(코스닥을 요청했는데 코스피 지수가 돌아온 실측). marks.json 은 그 KIS 응답의 파생물이라
# 같은 위험을 물려받는다 — 잘못된 가격 하나가 수량 산출을 통째로 왜곡한다(10배 가격 = 1/10 수량).
# ⚠️ 0.30 은 **관행값**이다: KR 일일 가격제한이 ±30% 라 "하루 안에 물리적으로 가능한 최대"를 상한으로
# 쓴다(그보다 좁히면 상·하한가 종목의 정당한 체결이 막힌다). caller-override.
MARK_PLAUSIBILITY_BAND_FRAC = 0.30

# 실행 결과 코드(equity_curve.STATUS_* 관례 동형 — 조용한 no-op 금지).
STATUS_EXECUTED = "EXECUTED"      # 체결 1건 이상 기록
STATUS_NO_ACTION = "NO_ACTION"    # 정상 통과했지만 오늘 집행할 제안이 없다
STATUS_SKIPPED = "SKIPPED"        # 게이트·소스 결손으로 평가 자체를 안 했다(사유 동반)
STATUS_FAILED = "FAILED"          # 평가 중 예상 못 한 실패(사유 동반)

# 제안을 집행하지 못한 사유(기계 코드 — 화면·로그가 같은 말을 쓰게).
SKIP_NO_MARK = "no_live_mark"                  # 라이브 마크 없음
SKIP_STALE_MARK = "stale_mark"                 # 마크가 있으나 나이 초과
SKIP_PREOPEN_MARK = "pre_session_mark"         # 마크 관측 시각이 당일 개장(09:00) 이전
SKIP_IMPLAUSIBLE_MARK = "implausible_mark"     # 대조축 대비 타당성 밴드 이탈
SKIP_GOVERNOR = "exposure_governor_zero"       # 거버너 배수 0 → 신규 매수 억제
SKIP_ZERO_QTY = "below_one_share"              # 제안·현금이 1주 값에 못 미침
SKIP_NO_HOLDING = "no_core_holding_to_trim"    # 감축 제안인데 core 보유가 없다
SKIP_CASH_EXHAUSTED = "cash_exhausted"         # 같은 틱의 앞 제안이 현금을 다 썼다
SKIP_NOT_CORE_OVERWEIGHT = "core_below_trim_trigger"   # 합산은 넘었지만 core 몫은 트림 상한 미만
SKIP_ALREADY_FILLED_TODAY = "already_filled_today"     # 그 종목은 오늘 이미 체결했다(심볼 단위 가드)
SKIP_INDIVISIBLE_TRIM = "indivisible_trim_overshoot"   # 1주 매도가 목적지를 과도 하회(구조적 불가분)
# ── 계획 익절(KP-5b) 전용 사유 ───────────────────────────────────────────────────────────
SKIP_THESIS_SINGLE_SHARE = "thesis_trim_single_share"  # 1주 보유 → 절반 트림이 0주(전량은 계획 밖)
SKIP_THESIS_LEDGER_BLOCKED = "thesis_ledger_blocked"   # 목표 원장을 믿을 수 없어 익절을 집행 못 한다
SKIP_THESIS_LEDGER_REJECTED = "thesis_ledger_rejected"  # 도달 후 목표 변경이 계약 불변식에 걸렸다
SKIP_THESIS_ALREADY_EXECUTED = "thesis_already_executed"  # 그 계획은 이미 집행됐고 갱신되지 않았다
SKIP_REASON_TEXT: dict[str, str] = {
    SKIP_NO_MARK: "라이브 관측가가 없어 체결가를 만들 수 없다(가격 날조 금지)",
    SKIP_STALE_MARK: "관측가가 오래돼(신선도 임계 초과) 그 가격으로 체결을 만들지 않는다",
    SKIP_PREOPEN_MARK: "관측가가 당일 개장(09:00 KST) 이전 것이다 — 전일 종가로 체결을 만들지 않는다",
    SKIP_IMPLAUSIBLE_MARK: "관측가가 대조축 대비 타당성 밴드를 벗어났다(응답 진위 의심 — 체결 보류)",
    SKIP_GOVERNOR: "노출 거버너 배수 0 — 오늘은 신규 매수를 하지 않는다",
    SKIP_ZERO_QTY: "제안 금액·남은 현금이 1주 가격에 못 미쳐 정수 주 수량이 0이다",
    SKIP_NO_HOLDING: "core 원장에 그 종목 보유가 없어 감축할 수량이 없다",
    SKIP_CASH_EXHAUSTED: "같은 틱의 앞 제안이 현금을 다 써 이 제안에 남은 예산이 없다",
    SKIP_NOT_CORE_OVERWEIGHT: (
        "합산 비중은 트림 트리거를 넘겼지만 그 초과가 단타 몫이라 core 를 팔지 않는다"
        "(§KP ③ 승자 보호 — 단타 몫의 처분은 단타 관리 루프 소유)"
    ),
    SKIP_ALREADY_FILLED_TODAY: "이 종목은 오늘 이미 체결했다 — 같은 거래일에 다시 사지 않는다",
    SKIP_INDIVISIBLE_TRIM: (
        "1주 매도가 트림 목적지를 과도하게 하회한다(구조적 불가분) — 승자를 필요 이상으로 줄이느니 "
        "보류하고 owner 판단을 기다린다(§KP ③ 승자 강제매도 금지)"
    ),
    SKIP_THESIS_SINGLE_SHARE: (
        "계획이 '절반 트림'인데 보유가 1주라 절반이 0주다 — 남은 1주를 파는 것은 절반 트림이 아니라 "
        "전량 청산(계획에 없는 행동)이므로 보류하고 계획 갱신을 기다린다"
    ),
    SKIP_THESIS_LEDGER_BLOCKED: (
        "목표 원장(저널·스냅샷)을 신뢰할 수 없어 계획 익절의 목표 변경을 기록할 수 없다 — 매도만 "
        "하고 목표를 못 고치면 다음 날 드리프트가 방금 판 종목을 되사므로 수리 전에는 팔지 않는다"
    ),
    SKIP_THESIS_LEDGER_REJECTED: (
        "도달 후 목표 변경이 원장 계약에 걸렸다(비중 불변식) — 근거 없는 사건을 남기지 않으려고 "
        "매도 전에 멈춘다"
    ),
    SKIP_THESIS_ALREADY_EXECUTED: (
        "이 계획은 이미 집행됐고 그 뒤 갱신되지 않았다 — 같은 계획으로 매일 절반씩 팔면 승자가 "
        "며칠 만에 사라진다(계획은 1회 실행). 남은 몫의 처분은 데스크에서 계획을 갱신해 정한다"
    ),
}

# 마크가 **데이터 계열**로 막힌 사유들. 이 계열의 미처리 심볼이 남으면 done 마커를 쓰지 않는다 —
# 데이터가 나중에 도착하면 같은 거래일에 다시 시도해야 하기 때문이다(아래 마커 계약 참조).
DATA_SKIP_REASONS = frozenset({
    SKIP_NO_MARK, SKIP_STALE_MARK, SKIP_PREOPEN_MARK, SKIP_IMPLAUSIBLE_MARK,
})

# 같은 거래일 안에 **다시 시도할 값어치가 있는** 사유 전부(= done 마커를 쓰지 않는 조건).
# 데이터 계열(마크가 몇 분 뒤 도착) + 목표 원장 수리 계열(owner 가 고치면 그날 안에 집행 가능).
RETRYABLE_SKIP_REASONS = DATA_SKIP_REASONS | frozenset({SKIP_THESIS_LEDGER_BLOCKED})

# 계획 익절 skip 의 ``action`` 라벨(리밸런스 제안의 BUY/TRIM 과 한 칸에서 구분되게).
THESIS_ACTION_LABEL: dict[str, str] = {
    EXIT_ACTION_TRIM_TO_HALF: "THESIS_TRIM_TO_HALF",
    EXIT_ACTION_FULL_EXIT: "THESIS_FULL_EXIT",
}

# 1주 매도가 트림 목적지를 이 비율 아래로 떨어뜨리면 집행하지 않는다.
# ⚠️ 0.5 는 **관행값**(caller-override): 근거는 방향뿐이다 — §KP ③ 은 "승자를 강제로 팔지 말라"이고,
# 1주가 너무 커서 목적지 10% 를 3% 로 만들어 버리는 매도는 "밴드 복귀"가 아니라 승자 절단이다.
# 못 파는 것(비중이 상한 위에 남음)보다 과도하게 파는 것(승자를 잘라냄)이 설계상 더 큰 위반이라
# 이 경우는 보류하고 사유를 남긴다.
INDIVISIBLE_TRIM_UNDERSHOOT_FRAC = 0.5


@dataclass(frozen=True)
class SkippedProposal:
    """집행하지 않은 actionable 제안 1건 + 사유. **숨기지 않는다**(왜 안 샀나가 화면에 보여야 한다)."""

    symbol: str
    action: str
    reason: str
    notional_krw: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "action": self.action,
            "reason": self.reason,
            "reason_text": SKIP_REASON_TEXT.get(self.reason, self.reason),
            "notional_krw": self.notional_krw,
        }


@dataclass(frozen=True)
class CoreRebalanceResult:
    """1회 실행 결과. 어떤 예외도 밖으로 내보내지 않으므로 실패도 여기 담겨 나온다.

    ``fills`` = 이 실행이 원장에 남긴 core 체결 **전량**(계획 익절 + 리밸런스). 소비자(러너 로그·
    데스크 영수증 ``fill_count``)가 "오늘 몇 건 체결했나"를 하나의 축으로 읽게 하려는 것이고,
    ``thesis_fills`` 는 그중 **계획 익절분만** 다시 열거한 부분집합이다(KP-5b — 성격이 다른 매도라
    화면·검증이 구분할 수 있어야 한다. 두 필드가 같은 체결 객체를 가리키므로 합산하면 이중 계상).
    """

    status: str
    trade_date: str
    reason: str | None = None
    fills: tuple[CoreFill, ...] = ()
    skipped: tuple[SkippedProposal, ...] = ()
    governor: ExposureGovernor | None = None
    plan: RebalancePlan | None = None
    journal_errors: tuple[str, ...] = ()
    marker_written: bool = False
    notes: tuple[str, ...] = ()
    thesis_fills: tuple[CoreFill, ...] = ()

    @property
    def executed(self) -> bool:
        return self.status == STATUS_EXECUTED

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": CORE_REBALANCE_STATUS_SCHEMA,
            "status": self.status,
            "trade_date": self.trade_date,
            "reason": self.reason,
            "fills": [f.to_dict() for f in self.fills],
            "fill_count": len(self.fills),
            # 계획 익절은 별도 열거다(``fills`` 에 이미 포함 — 합산 금지, 위 docstring).
            "thesis_fills": [f.to_dict() for f in self.thesis_fills],
            "thesis_fill_count": len(self.thesis_fills),
            "skipped": [s.to_dict() for s in self.skipped],
            "governor": self.governor.to_dict() if self.governor is not None else None,
            "governor_sell_down_pending": GOVERNOR_SELL_DOWN_PENDING,
            "plan": self.plan.to_dict() if self.plan is not None else None,
            "journal_errors": list(self.journal_errors),
            "marker_written": self.marker_written,
            "tranche_days": TRANCHE_DAYS,
            "notes": list(self.notes),
        }


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 게이트 (세션 · 거래일 1회)
# ══════════════════════════════════════════════════════════════════════════════════════

def _run_lock_path(ledger_dir: str | Path, mode: str) -> Path:
    """거래일 집행 임계구역 전용 락 파일(``<파티션>/core_rebalance.lock``).

    체결 저널과 **다른 파일**이어야 한다 — 같은 파일에 중첩 ``flock`` 을 걸면 자기 데드락이다
    (:func:`run_core_rebalance_once` 주석).
    """
    return core_fills_path(ledger_dir, mode=mode).with_name("core_rebalance.lock")


def done_marker_path(marker_dir: str | Path, trade_date: str) -> Path:
    """거래일 done 마커(``core_rebalance.<YYYYMMDD>.done``).

    ``_ScanScheduler`` 의 슬롯 마커와 **같은 디렉토리·같은 형태**다(``scan.<key>.<YYYYMMDD>.done``) —
    재기동해도 그날 이미 끝난 일을 다시 하지 않는다는 규약이 한 자리에 모여 있어야 한다.
    """
    return Path(marker_dir) / f"core_rebalance.{trade_date.replace('-', '')}.done"


def _session_open(now: datetime, calendar: TradingDayCalendar | None) -> bool:
    """KR 정규장(09:00-15:20 KST · 평일) ∧ 거래일 캘린더 비휴장.

    ``observe_loop._shadow_session_open`` 과 **같은 술어**(``is_kr_continuous_session``)를 쓴다 —
    shadow 진입이 열려 있는 창에서만 core 도 체결한다. 캘린더 조회 실패는 요일-only 폴백
    (모름을 휴장으로 날조하지 않는다, 원칙 A).
    """
    try:
        return is_kr_continuous_session(now, calendar=calendar)
    except Exception as exc:      # 캘린더 어댑터 예외가 집행 게이트를 죽이지 않는다(사유는 남긴다)
        log.warning("core_rebalance_session_check_failed", extra={"error": repr(exc)[:160]})
        return is_kr_continuous_session(now)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 입력 조립
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class _Inputs:
    """평가에 필요한 것을 한 번에 읽어 담은 묶음(부분 실패는 여기서 이미 걸러졌다).

    ``holdings_value`` = **합산** 보유(드리프트·현금 분모) · ``core_values`` = core 몫만
    (승자 트림 판정 축 — :class:`~trade.shared.contracts.core_book.MergedHoldings` docstring 의 비대칭).
    """

    target_set: PortfolioTargetSet
    core_book: CoreBook
    core_fill_count: int
    equity_krw: float
    cash_krw: float
    holdings_value: dict[str, float]
    core_values: dict[str, float]
    marks: dict[str, float]
    rejected_marks: dict[str, str]      # symbol -> SKIP_* (왜 그 마크를 못 쓰는지)
    reference_prices: dict[str, float]  # 타당성 밴드 대조축 ①(satellite last_seen)
    last_fill_price: dict[str, float]   # 타당성 밴드 대조축 ②(직전 core 체결가)
    mark_asof: str | None
    unmarked_count: int
    peak_equity_krw: float | None
    month_sold_frac: float | None
    last_fill_trade_date: str | None
    journal_fills: tuple[CoreFill, ...]   # 심볼 단위 재집행 가드 + 결정적 fill_id 산출


JOURNAL_LOSS_REASON = (
    "core 보유 스냅샷의 fill_count 가 체결 저널 줄 수보다 크다 — **저널 유실 의심**(append-only 원장이 "
    "줄어들 수는 없다). 수리 전 집행 금지: 이 상태로 계속하면 사라진 체결만큼 보유·회전율을 과소계상해 "
    "하루 상한과 회전율 캡이 함께 뚫린다."
)


@dataclass(frozen=True)
class _CoreLedgerRead:
    """core 저널+스냅샷 해소 결과. ``blocked`` 면 book 을 믿을 수 없다(집행·회계 양쪽 fail-closed)."""

    book: CoreBook | None = None
    fills: tuple[CoreFill, ...] = ()
    reason: str | None = None
    blocked: bool = False


def _resolve_core_ledger(
    *, mode: str, ledger_dir: str | Path | None, persist: bool
) -> _CoreLedgerRead:
    """core 저널 → 스냅샷 해소. ``persist=True`` 면 뒤처진 스냅샷을 재생·저장(집행기 = 단일 writer).

    KP-3b 목표 원장의 ``_resolve_current_targets`` 와 같은 자가 치유 관례다: 저널이 SSOT 이므로
    스냅샷이 없거나 뒤처졌으면(= 저널 append 와 save 사이의 크래시) 저널을 재생해 다시 만든다.

    **fail-closed 3종**(전부 ``blocked=True``):
      ① 저널 판독 불가(error·crash-tail·타 파티션 혼입) — 절단된 꼬리에 append 하면 그 줄까지 깨진다.
      ② 스냅샷 손상 — 손상 위에 체결을 쓰지 않는다.
      ③ **역방향 불일치**(스냅샷 fill_count > 저널 줄 수) — append-only 원장은 줄어들 수 없으므로
        저널이 유실됐다는 뜻이다(:data:`JOURNAL_LOSS_REASON`). 이때 재생하면 스냅샷이 아는 보유까지
        같이 잃는다.
    """
    log_read = load_core_fills(mode=mode, ledger_dir=ledger_dir)
    if log_read.error is not None:
        return _CoreLedgerRead(
            reason=f"{log_read.error} core 저널을 신뢰할 수 없어 집행하지 않는다.", blocked=True
        )
    if not log_read.trustworthy:
        return _CoreLedgerRead(
            reason=(
                f"core 체결 저널에 판독 불가 줄 {log_read.malformed}건·다른 파티션 체결 "
                f"{log_read.mode_mismatch}건이 있다 — 절단된 꼬리에 append 하면 그 줄까지 깨지므로 "
                "수리 전에는 집행하지 않는다."
            ),
            blocked=True,
        )
    snapshot = load_core_book(mode=mode, ledger_dir=ledger_dir)
    if snapshot.status == CORE_BOOK_UNREADABLE:
        return _CoreLedgerRead(
            reason=f"{snapshot.error} 손상 스냅샷 위에 체결을 쓰지 않는다.", blocked=True
        )
    fills = log_read.fills
    book = snapshot.book
    if book is not None and book.fill_count > len(fills):
        return _CoreLedgerRead(
            book=book, fills=fills,
            reason=f"{JOURNAL_LOSS_REASON}(스냅샷 {book.fill_count} > 저널 {len(fills)})",
            blocked=True,
        )
    if book is not None and book.fill_count == len(fills):
        return _CoreLedgerRead(book=book, fills=fills)
    if not fills:
        # 저널도 스냅샷도 없다 = 첫 체결 전(정상). 빈 book 을 만들어 진행한다(파일은 아직 안 쓴다).
        return _CoreLedgerRead(
            book=CoreBook(mode=mode, asof_utc=datetime.now(UTC).isoformat(), fill_count=0),
            fills=(),
        )
    try:
        rebuilt = rebuild_core_book_from_fills(fills, mode=mode)
        if persist:
            save_core_book(rebuilt, ledger_dir=ledger_dir)
    except CoreBookError as exc:
        return _CoreLedgerRead(
            fills=fills,
            reason=f"core 보유 스냅샷 재구성 실패({exc}) — 저널이 자기모순이라 집행하지 않는다.",
            blocked=True,
        )
    note = (
        "core 보유 스냅샷이 체결 저널보다 뒤처져 저널 재생값을 썼다"
        + ("(재저장 완료)." if persist else "(저장은 집행기 소관).")
    )
    if persist:
        log.info(
            "core_book_rebuilt",
            extra={
                "mode": mode, "fill_count": len(fills),
                "snapshot_was": None if snapshot.status == CORE_BOOK_MISSING else (
                    book.fill_count if book is not None else None
                ),
            },
        )
    return _CoreLedgerRead(book=rebuilt, fills=fills, reason=note)


def _month_start_equity(curve_path: str | Path, year_month: str) -> float | None:
    """그 달 **첫 자본곡선 행**의 자본(회전율 분모 규약 — ``monthly_turnover_*`` docstring).

    None = 회전율 판정 불가 → ``build_rebalance_plan`` 이 감축을 fail-closed 로 보류한다.
    (분모를 오늘 자본으로 대체하면 달 안의 자본 변동이 캡 판정을 조용히 흔든다.)

    **malformed 행이 하나라도 있으면 None**이다: 못 읽은 행이 그 달의 첫 행일 수 있고, 그러면 더
    나중 행을 "월초"로 착각해 분모가 달라진다 — 분모가 크면 회전율이 작게 나와 **캡이 뚫리는 방향**
    으로 틀린다(과소 보고 = 위험한 방향, ``monthly_turnover_from_closed_trades`` 와 같은 규율).
    """
    ledger = load_equity_curve(curve_path)
    if ledger.error is not None or ledger.malformed:
        return None
    for row in ledger.rows:            # load_equity_curve 는 날짜 오름차순을 보장한다
        if row.date[:7] == year_month and row.equity_krw > 0.0:
            return row.equity_krw
    return None


def _curve_peak_equity(curve_path: str | Path) -> float | None:
    """자본곡선 원장의 **합산 자본 고점**(HWM). 거버너 낙폭 축의 분모다.

    🔴 shadow_book 의 ``equity.peak_equity_krw`` 를 쓰지 않는 이유(적대검수 지적): 그 값은
    **satellite 전용 회계**의 고점이다(``shadow_lifecycle`` 이 단타 자본만으로 갱신한다). core 가
    편입된 뒤 거버너가 그것을 분모로 쓰면 **분자(합산 자본)와 분모(단타 자본)의 자가 달라져** 배수가
    무의미해진다 — core 를 사서 합산 자본이 오르면 "신고점"이 되고, core 가 빠지면 단타 고점 대비
    낙폭으로 잘못 계산된다.

    원장 부재·행 0·손상이면 None = 그 축 **UNKNOWN**(1.0 조용한 폴백 금지 — 판정을 못 했는데 정상
    노출로 두면 거버너가 있으나 마나다). 관측 해상도가 하루라 관리 틱보다 성기지만, **같은 자를 쓰는
    것**이 해상도보다 우선한다.
    """
    ledger = load_equity_curve(curve_path)
    if ledger.error is not None or not ledger.rows:
        return None
    peak = max((row.equity_krw for row in ledger.rows), default=None)
    return peak if peak is not None and math.isfinite(peak) and peak > 0.0 else None


def _index_trend(
    state_dir: str | Path, *, now: datetime, market: str = "KOSPI"
) -> tuple[float | None, float | None, str | None]:
    """(Faber 판정 종가, N거래일 이동평균, 사유 | None). 캐시만 읽는다 — 네트워크 0.

    소스 = ``index_history_cache_path(market, state_dir)`` — ``kis_index_realtime._daily_close_ref``·
    ``krx_board_context``·``benchmark_race`` 가 쓰는 **같은 해석**이다(경로 이원화 0. 실제 producer 는
    regime feed warmup 과 ``scripts/warmup_regime_index.py`` 둘뿐이고 코스피·코스닥 종합만 채운다).

    **판정 종가 = 전월 말 완료봉의 종가**(§KP ⑦ Faber 원문 = **월말 판정**). 매일 재계산해도 기준값은
    전월 말이라 한 달 안에서 신호가 깜빡이지 않는다 — 오늘 종가로 판정하면 이동평균 근처에서 매일
    배수가 뒤집혀 적립이 들쭉날쭉해진다(그건 Faber 가 아니라 다른 규칙이다).

    **신선도 게이트**: 캐시 최신 봉이 :data:`DAILY_CACHE_MAX_AGE_DAYS` 보다 오래됐으면 두 값 모두
    None(축 UNKNOWN) — 낡은 지수로 "추세 정상" 판정을 내면 그건 판정이 아니라 추측이다. 임계는
    ``kis_index_realtime`` 의 같은 상수를 import 해 쓴다(같은 캐시를 두 소비자가 다른 잣대로 보지 않게).
    """
    try:
        from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache
        from stockbot.markets.kr.sources.kis_index_realtime import DAILY_CACHE_MAX_AGE_DAYS

        bars = cache_to_bars(load_cache(index_history_cache_path(market, state_dir)))
    except Exception as exc:     # 캐시 판독 실패 = 축 UNKNOWN(집행을 죽이지 않는다)
        log.warning("core_rebalance_index_cache_failed", extra={"error": repr(exc)[:160]})
        return None, None, f"{market} 일봉 캐시 판독 실패({type(exc).__name__})"
    if not bars:
        return None, None, f"{market} 일봉 캐시에 완료봉이 없다(warmup 미실행)"
    today = now.astimezone(KST).date()
    try:
        last_day = date.fromisoformat(bars[-1].date)
    except (TypeError, ValueError):
        return None, None, f"{market} 일봉 캐시의 마지막 봉 날짜를 읽을 수 없다"
    age_days = (today - last_day).days
    if age_days > DAILY_CACHE_MAX_AGE_DAYS:
        return None, None, (
            f"{market} 일봉 캐시 최신 봉이 {age_days}일 전({last_day})으로 "
            f"{DAILY_CACHE_MAX_AGE_DAYS}일 임계를 넘었다 — 낡은 지수로 추세를 판정하지 않는다"
        )
    closes = [b.close for b in bars]
    sma = trailing_average(closes, GOVERNOR_TREND_SMA_TRADING_DAYS)
    month_end_close = _previous_month_end_close(bars, today)
    if month_end_close is None:
        return None, sma, (
            f"{market} 캐시에 전월 말 완료봉이 없다 — Faber 는 월말 판정이라 오늘 종가로 대체하지 않는다"
        )
    return month_end_close, sma, None


def _previous_month_end_close(bars: Sequence[Any], today: date) -> float | None:
    """**전월 마지막 완료봉**의 종가(§KP ⑦ Faber = 월말 판정). 없으면 None(오늘 종가로 대체 금지)."""
    cutoff = date(today.year, today.month, 1)
    for bar in reversed(bars):
        try:
            day = date.fromisoformat(bar.date)
        except (TypeError, ValueError):
            continue
        if day < cutoff and math.isfinite(bar.close) and bar.close > 0.0:
            return float(bar.close)
    return None


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 집행 1회
# ══════════════════════════════════════════════════════════════════════════════════════

def run_core_rebalance_once(
    *,
    mode: str,
    ledger_dir: str | Path,
    book_path: str | Path,
    state_dir: str | Path,
    learning_dir: str | Path | None,
    marker_dir: str | Path,
    equity_base_krw: float | None,
    now: datetime,
    calendar: TradingDayCalendar | None = None,
    tranche_days: int = TRANCHE_DAYS,
    min_tranche_notional_krw: float = MIN_TRANCHE_NOTIONAL_KRW,
    write_status: bool = True,
) -> CoreRebalanceResult:
    """core 리밸런스 1회(세션 게이트 + 거래일 1회 마커 내장). **never raises.**

    호출자는 러너의 표면-export 데몬이고, 이 함수의 실패가 export·매매 틱을 막으면 안 된다 —
    그래서 모든 예외를 여기서 흡수해 :class:`CoreRebalanceResult` 로 돌려준다.

    좌표 인자(전부 호출자 주입 — 이 모듈이 env 를 다시 해석하지 않는다):
      · ``ledger_dir``   = ``data/ledger`` 계층 루트(파티션 **상위**). 목표·core 원장 경로 해석에 쓴다.
      · ``book_path``    = shadow_book.json 실경로(``<ledger_dir>/<mode>/shadow_book.json``). 러너가
        ``resolve_partition`` 으로 이미 푼 값을 그대로 넘긴다(경로 해석 이원화 0).
      · ``state_dir``    = 라이브 마크맵(marks.json)·지수 캐시가 사는 state 루트.
      · ``learning_dir`` = 자본곡선 원장 루트(회전율 분모인 월초 자본을 읽는다).
      · ``marker_dir``   = 거래일 done 마커 디렉토리(스캔 슬롯 마커와 같은 자리).

    ``equity_base_krw`` = shadow 사이징 SSOT 의 명목자본(없으면 SKIPPED — 자본을 지어내지 않는다).
    ``write_status`` = 실행 영수증 파일을 남길지(테스트가 파일 부작용을 끄는 스위치).
    """
    # ⚠️ ``trade_date`` 산출도 try 안이다: ``now`` 가 naive 면 ``market_trading_date`` 가 raise 하고,
    # 그것이 try 밖에 있으면 never-raises 계약이 그 한 줄에서 깨진다(러너 틱으로 전파).
    trade_date = "UNKNOWN"
    try:
        # ⚠️ 권위 게이트도 try 안이다: 컷오버 뒤 ``LegacyAuthorityRetired`` 가 try 밖에서 올라가면
        # never-raises 계약이 깨져 러너 틱 전체가 죽는다. 안에 두면 STATUS_FAILED + 영수증으로
        # 사유가 남고 집행은 하지 않는다(거부는 그대로).
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if mode != RunMode.COUNTERFACTUAL.value:
            # 🔴 이 집행기는 **반사실 파티션 전용**이다: 남기는 것이 shadow 체결이고, live 파티션의
            # 회계 소스(RuntimeStateStore)는 입력 계약 자체가 다르다. 다른 mode 로 부르는 것은
            # 호출부 버그이며, 조용히 돌면 live 파티션에 가짜 체결이 쌓인다.
            raise RebalanceError(
                f"core 리밸런스는 {RunMode.COUNTERFACTUAL.value!r} 파티션 전용이다(요청 {mode!r}) — "
                "이 원장에 남는 것은 반사실 체결이고 live 회계 소스는 계약이 다르다"
            )
        trade_date = market_trading_date("KR", now)
        # 🔴 **거래일 단위 임계구역**: 마커 확인 → 저널 재확인 → 집행 → 마커까지를 한 락으로 묶는다.
        # 그러지 않으면 두 프로세스(러너 재기동 겹침·수동 실행)가 같은 거래일을 동시에 통과해 마커·
        # 저널 가드를 **둘 다** 지나칠 수 있다(둘 다 "아직 없다"를 본다). 락 실패 = 경고 후 진행
        # (락은 확률 축소 장치이지 계약의 전제가 아니다 — 그 경우에도 저널 심볼 가드가 남는다).
        # ⚠️ 락 대상은 **전용 파일**이다(체결 저널 자체가 아님): 저널에는 ``append_core_fill`` 이
        # 자기 락을 걸고, 같은 프로세스가 같은 파일에 fd 두 개로 ``flock`` 을 걸면 **자기 자신과
        # 데드락**이 난다(POSIX flock 은 fd 단위다). 두 락은 보호 범위가 다르므로 파일도 다르다 —
        # 이 락 = "거래일 1회 집행", 저널 락 = "append 한 줄의 원자성".
        with journal_write_lock(_run_lock_path(ledger_dir, mode)):
            return _run_once(
                mode=mode,
                ledger_dir=ledger_dir,
                book_path=Path(book_path),
                state_dir=state_dir,
                learning_dir=learning_dir,
                marker_dir=marker_dir,
                equity_base_krw=equity_base_krw,
                now=now,
                trade_date=trade_date,
                calendar=calendar,
                tranche_days=tranche_days,
                min_tranche_notional_krw=min_tranche_notional_krw,
                write_status=write_status,
            )
    except Exception as exc:      # never-raises 계약(러너 틱 보호) — 사유는 결과·영수증·로그 3곳에
        log.warning("core_rebalance_failed", extra={"error": repr(exc)[:300]})
        failed = CoreRebalanceResult(
            status=STATUS_FAILED,
            trade_date=trade_date,
            reason=f"core 리밸런스 실행 실패({type(exc).__name__}): {exc}",
        )
        if write_status:
            # 실패가 화면에서 사라지면 "왜 안 샀나"를 로그 뒤짐으로만 알 수 있다(§3-O ⑤).
            _write_receipt(failed, ledger_dir=ledger_dir, mode=mode, now=now)
        return failed


def _run_once(
    *,
    mode: str,
    ledger_dir: str | Path,
    book_path: Path,
    state_dir: str | Path,
    learning_dir: str | Path | None,
    marker_dir: str | Path,
    equity_base_krw: float | None,
    now: datetime,
    trade_date: str,
    calendar: TradingDayCalendar | None,
    tranche_days: int,
    min_tranche_notional_krw: float,
    write_status: bool,
) -> CoreRebalanceResult:
    def skipped(reason: str, *, receipt: bool = False) -> CoreRebalanceResult:
        """게이트·입력 결손 skip. ``receipt=True`` 면 영수증도 남긴다(데스크가 사유를 본다).

        **무음**(receipt=False) = 정상 상태다: 세션 밖 · 오늘 이미 실행 · **목표 미설정**(편입 전
        초기 상태) · 목표 0종목. 이런 상태에서 영수증을 쓰면 데몬 주기(10초)마다 같은 파일이 다시
        쓰이고 ``recorded_at_utc`` 가 계속 갱신돼 "방금 판정했다"처럼 읽힌다 — 아무 일도 없는 날에
        원장 디렉토리가 매 틱 변하는 것도 문제다(실데이터 스모크에서 실측).

        **영수증**(receipt=True) = **사람이 고쳐야 하는 상태**: 원장 손상 · 저널 유실 의심 ·
        명목자본 미확보 · 자본 <= 0. 이건 화면에 떠야 하고, 그 상태는 고칠 때까지 바뀌지 않으므로
        같은 내용의 재기록이 반복되지 않는다.
        """
        outcome = CoreRebalanceResult(
            status=STATUS_SKIPPED, trade_date=trade_date, reason=reason
        )
        if receipt and write_status:
            _write_receipt(outcome, ledger_dir=ledger_dir, mode=mode, now=now)
        return outcome

    # ── 게이트 ①: 세션 + 집행 창 ────────────────────────────────────────────────────
    if not _session_open(now, calendar):
        return skipped(
            "KR 정규장(09:00-15:20 KST) 밖이라 집행하지 않는다 — 장외 print 위에 체결을 만들면 "
            "실계좌 운용이 하지 않을 거래를 날조한다."
        )
    local = now.astimezone(KST).time()
    if not (EXECUTION_WINDOW_START <= local < EXECUTION_WINDOW_END):
        return skipped(
            f"집행 창({EXECUTION_WINDOW_START:%H:%M}-{EXECUTION_WINDOW_END:%H:%M} KST) 밖이라 "
            "대기한다 — 개장 직후 갭 소화 구간과 마감 직전 종가 수급을 피한다(관행값·override 가능)."
        )
    # ── 게이트 ②: 거래일 1회(마커) ─────────────────────────────────────────────────
    marker = done_marker_path(marker_dir, trade_date)
    if marker.exists():
        return skipped(f"오늘({trade_date}) core 리밸런스는 이미 실행됐다(done 마커).")

    inputs, reason, needs_repair = _collect_inputs(
        mode=mode, ledger_dir=ledger_dir, book_path=book_path, state_dir=state_dir,
        learning_dir=learning_dir, equity_base_krw=equity_base_krw, now=now,
        trade_date=trade_date,
    )
    if inputs is None:
        return skipped(reason or "입력 조립 실패(사유 미상).", receipt=needs_repair)

    # ── ① 계획 익절(KP-5b) — **리밸런스 제안보다 먼저** ─────────────────────────────
    # 순서가 계약인 이유: 익절은 보유·현금·목표를 그날 안에서 바꾼다. 뒤에 두면 드리프트가 익절 전
    # 상태로 계산돼 (a) 방금 반쯤 판 종목의 언더웨이트를 같은 틱에 되사고 (b) 익절 대금이 그날 매수
    # 예산에서 빠진다. 그래서 익절이 체결되면 아래에서 입력을 **재판독**한다.
    thesis_fills, thesis_skips, thesis_errors, thesis_notes = _execute_exit_theses(
        inputs=inputs, mode=mode, ledger_dir=ledger_dir, now=now, trade_date=trade_date,
    )
    rebalance_blocked: str | None = None
    if thesis_fills:
        refreshed, refresh_reason, refresh_repair = _collect_inputs(
            mode=mode, ledger_dir=ledger_dir, book_path=book_path, state_dir=state_dir,
            learning_dir=learning_dir, equity_base_krw=equity_base_krw, now=now,
            trade_date=trade_date,
        )
        if refreshed is None:
            # 재판독 불가 = 익절 뒤 상태를 모른다. 그 위에서 제안을 만들지 않는다(정상 종료 형태도
            # 여기로 온다 — 전량 청산으로 목표가 0종목이 된 경우가 그것이고, 그때 ``refresh_repair``
            # 는 False 라 마커를 정상적으로 쓴다).
            rebalance_blocked = refresh_reason or "익절 뒤 입력 재판독 실패(사유 미상)."
            needs_repair = refresh_repair
        else:
            inputs = refreshed

    # ── ② 드리프트 → 제안 → 집행 ───────────────────────────────────────────────────
    fills: tuple[CoreFill, ...] = ()
    skips: tuple[SkippedProposal, ...] = ()
    journal_errors: tuple[str, ...] = ()
    plan: RebalancePlan | None = None
    governor: ExposureGovernor | None = None
    index_note: str | None = None
    if rebalance_blocked is None:
        drift_rows = compute_drift(inputs.target_set, inputs.holdings_value, inputs.equity_krw)
        plan = build_rebalance_plan(
            drift_rows,
            equity_krw=inputs.equity_krw,
            cash_krw=inputs.cash_krw,
            trade_date=trade_date,
            month_sold_frac=inputs.month_sold_frac,
            mark_asof=inputs.mark_asof,
            unmarked_position_count=inputs.unmarked_count,
            calendar=calendar,
        )
        index_close, index_sma, index_note = _index_trend(state_dir, now=now)
        governor = exposure_governor(
            equity_krw=inputs.equity_krw,
            peak_equity_krw=inputs.peak_equity_krw,
            index_close=index_close,
            index_sma=index_sma,
        )

        fills, skips, journal_errors = _execute(
            plan.actionable,
            inputs=inputs,
            governor=governor,
            mode=mode,
            ledger_dir=ledger_dir,
            now=now,
            trade_date=trade_date,
            revision=inputs.target_set.revision,
            tranche_days=tranche_days,
            min_tranche_notional_krw=min_tranche_notional_krw,
        )
    # 익절 체결·skip·오류를 리밸런스 것과 **한 축으로 합친다**(fills = 오늘의 core 체결 전량 —
    # ``CoreRebalanceResult`` docstring). 계획 익절분은 ``thesis_fills`` 로 다시 열거한다.
    fills = (*thesis_fills, *fills)
    skips = (*thesis_skips, *skips)
    journal_errors = (*thesis_errors, *journal_errors)

    # ── 마커 계약: "**미처리 심볼이 없을 때만**" 쓴다 ───────────────────────────────
    # 마커의 뜻은 "오늘 할 일을 판정했다"이지 "오늘 한 번 돌았다"가 아니다. 그래서 다음 셋 중
    # 하나라도 남으면 마커를 쓰지 않고 같은 거래일에 다시 시도한다:
    #   ① **데이터 계열 skip 이 남은 심볼**(마크 부재·stale·개장 전·타당성 이탈) — 마크가 몇 분 뒤
    #      도착하면 그 심볼은 오늘 판정할 수 있다. ⚠️ 구 로직은 "체결 0 ∧ 전원 데이터 skip"만 봤는데,
    #      그러면 **부분 체결**(1종 체결 + 1종 no_mark)이나 **혼합 skip** 에서 마커가 찍혀 그 심볼이
    #      당일 영구 보류됐다(양 모델 실측 재현).
    #   ② **저널 append 실패**(``journal_errors``) — 집행하려던 것이 원장에 안 남았다.
    #   ③ **목표 원장 수리 대기**(``SKIP_THESIS_LEDGER_BLOCKED``) — owner 가 원장을 고치면 그날 안에
    #      계획 익절을 집행할 수 있다(:data:`RETRYABLE_SKIP_REASONS`).
    # 반면 **결정 계열**(제안 0·거버너 억제·현금 소진·월말/주말·트림 축 미달·불가분 트림·오늘 이미
    # 체결·계획 미도달·1주 보유)은 판정이 끝난 것이라 마커를 쓴다.
    unresolved = tuple(s for s in skips if s.reason in RETRYABLE_SKIP_REASONS)
    pending = bool(unresolved) or bool(journal_errors) or needs_repair
    marker_written = False
    if not pending:
        with contextlib.suppress(OSError):
            marker.parent.mkdir(parents=True, exist_ok=True)
            marker.touch()
            marker_written = True

    notes = [GOVERNOR_SELL_DOWN_PENDING, *thesis_notes]
    if index_note is not None:
        notes.append(f"지수 추세 축: {index_note}")
    if unresolved:
        notes.append(
            f"데이터·원장 결손으로 미처리된 심볼 {sorted({s.symbol for s in unresolved})} — done "
            "마커를 쓰지 않고 같은 거래일에 다시 시도한다(마크가 도착하거나 원장을 고치면 판정한다)."
        )
    if journal_errors:
        notes.append(
            "원장 기록 실패가 있어 done 마커를 쓰지 않는다 — 같은 거래일에 재시도한다"
            "(이미 기록된 체결은 심볼 단위 가드가 중복을 막는다)."
        )
    if rebalance_blocked is not None:
        notes.append(
            f"계획 익절 뒤 리밸런스 제안은 평가하지 않았다: {rebalance_blocked}"
        )
    result = CoreRebalanceResult(
        status=STATUS_EXECUTED if fills else STATUS_NO_ACTION,
        trade_date=trade_date,
        reason=(
            None if fills
            else "오늘 집행할 actionable 제안이 없다(제안 0 또는 전부 억제·skip)."
        ),
        fills=fills,
        skipped=skips,
        governor=governor,
        plan=plan,
        journal_errors=journal_errors,
        marker_written=marker_written,
        notes=tuple(notes),
        thesis_fills=thesis_fills,
    )
    if write_status:
        _write_receipt(result, ledger_dir=ledger_dir, mode=mode, now=now)
    log.info(
        "core_rebalance_done",
        extra={
            "mode": mode, "trade_date": trade_date, "status": result.status,
            "fills": len(fills), "thesis_fills": len(thesis_fills), "skipped": len(skips),
            # 저널 누적 줄 수 — 스냅샷이 뒤처졌는지(자가 치유가 돌았는지)를 로그만으로 되짚는 축.
            "core_fill_count_before": inputs.core_fill_count,
            "governor_multiplier": None if governor is None else governor.multiplier,
            "governor_status": None if governor is None else governor.status,
        },
    )
    return result


def _write_receipt(
    result: CoreRebalanceResult, *, ledger_dir: str | Path, mode: str, now: datetime
) -> None:
    """실행 영수증 1회 atomic write. 실패해도 집행을 되돌리지 않는다(관측이지 원장이 아니다)."""
    with contextlib.suppress(OSError, ValueError, TypeError):
        write_json(core_rebalance_status_path(ledger_dir, mode=mode), {
            **result.to_dict(),
            "recorded_at_utc": now.astimezone(UTC).isoformat(),
            "mode": mode,
        })


def _session_open_utc(now: datetime) -> datetime:
    """오늘(KST) 정규장 개시(09:00) 시각 — 마크가 **당일 세션 것인가**의 경계."""
    kst = now.astimezone(KST)
    return kst.replace(
        hour=KR_CONTINUOUS_OPEN.hour, minute=KR_CONTINUOUS_OPEN.minute,
        second=0, microsecond=0,
    )


def _usable_marks(
    live: Mapping[str, Any], now: datetime
) -> tuple[dict[str, float], dict[str, str]]:
    """라이브 마크 → (쓸 수 있는 가격, 못 쓰는 사유). 마크를 **버리지 않고 사유를 남긴다**.

    두 관문: ①신선도(``LiveMark.stale`` — 판정 SSOT 는 계약 판독기) ②**당일 세션 관측 여부**.
    ②가 따로 필요한 이유 = 나이가 짧아도 그것이 **개장 전 값**일 수 있기 때문이다. 개장 전 관측가로
    오늘 체결을 만들면 갭을 통째로 무시한다.

    ⚠️ **현재 기본값에서는 ②가 ①에 포섭된다**: 집행 창이 09:30 부터라 개장(09:00) 전 마크는 항상
    30분 이상 늙어 있고 신선도 임계(300초)에 먼저 걸린다. 그래도 ②를 남기는 이유는 두 값이 **독립
    파라미터**이기 때문이다 — 집행 창을 앞당기거나(``EXECUTION_WINDOW_START``) 마크 임계를 늘리면
    (마크 producer 가 느려 "15분까지 허용" 같은 조정) 즉시 포섭이 풀리고, 그때 ②만이 전일 값 위의
    체결을 막는다. 겹치는 방어를 "지금 무해하니 제거"하지 않는다(§3-J).
    """
    session_open = _session_open_utc(now)
    usable: dict[str, float] = {}
    rejected: dict[str, str] = {}
    for symbol, mark in live.items():
        if mark.stale:
            rejected[symbol] = SKIP_STALE_MARK
            continue
        asof = mark.asof_utc
        if asof is not None:
            try:
                observed = datetime.fromisoformat(str(asof).replace("Z", "+00:00"))
            except ValueError:
                observed = None
            if observed is not None and observed.tzinfo is not None and (
                observed.astimezone(KST) < session_open
            ):
                rejected[symbol] = SKIP_PREOPEN_MARK
                continue
        usable[symbol] = mark.price_krw
    return usable, rejected


def _implausible(
    price: float, references: Sequence[float], *, band: float
) -> tuple[bool, str | None]:
    """관측가가 대조축들 대비 밴드를 벗어났나 → (판정, 사유 | None).

    대조축이 **하나도 없으면** 통과시키되(첫 체결에는 비교할 과거가 없다) 사유를 남긴다 — 없는 기준을
    지어내 막으면 정당한 첫 매수가 영원히 불가능해진다. 축이 하나라도 있으면 **가장 가까운 축**과
    비교한다(평단과 직전 체결가가 서로 멀 수 있고, 그중 하나에만 붙어도 응답 자체는 그럴듯하다).
    """
    valid = [r for r in references if math.isfinite(r) and r > 0.0]
    if not valid:
        return False, "대조축 없음(첫 체결) — 타당성 밴드 검증 생략"
    nearest = min(valid, key=lambda r: abs(price / r - 1.0))
    deviation = abs(price / nearest - 1.0)
    if deviation > band:
        return True, (
            f"관측가 {price:,.0f} 이 대조축 {nearest:,.0f} 대비 {deviation:+.1%} "
            f"(밴드 ±{band:.0%}) 벗어남"
        )
    return False, None


def _collect_inputs(
    *,
    mode: str,
    ledger_dir: str | Path,
    book_path: Path,
    state_dir: str | Path,
    learning_dir: str | Path | None,
    equity_base_krw: float | None,
    now: datetime,
    trade_date: str,
) -> tuple[_Inputs | None, str | None, bool]:
    """목표·보유·자본·마크를 한 번에 읽는다. 반환 = (inputs, 사유, **수리 필요 여부**).

    세 번째 값이 True 면 **사람이 고쳐야 하는 상태**(원장 손상·자본 미확보)라 호출자가 영수증을
    남긴다. False 면 정상 상태(목표 미설정 등)이므로 무음이다 — 그 구분이 없으면 편입 전 데스크가
    매 틱 영수증을 다시 써서 '아무 일도 없는데 원장이 계속 변하는' 상태가 된다.
    """
    if equity_base_krw is None or not math.isfinite(equity_base_krw) or equity_base_krw <= 0.0:
        return None, "명목자본(shadow 사이징 SSOT) 미확보 — 비중 분모를 지어내지 않는다.", True

    targets = load_target_set(mode=mode, ledger_dir=ledger_dir)
    if targets.status == LEDGER_UNREADABLE:
        return None, f"{targets.error} 손상 목표 원장 위에서 집행하지 않는다.", True
    if targets.status == LEDGER_MISSING or targets.target_set is None:
        # 정상 초기 상태(아직 아무것도 편입하지 않음) — 수리 대상이 아니므로 **무음**이다.
        return None, "포트폴리오 목표가 아직 없다 — 편입(KP-3b) 전에는 리밸런스가 정의되지 않는다.", False
    if not targets.target_set.targets:
        return None, (
            f"목표 집합(rev {targets.target_set.revision})에 종목이 없다 — 집행 대상이 없다."
        ), False

    ledger = _resolve_core_ledger(mode=mode, ledger_dir=ledger_dir, persist=True)
    if ledger.blocked or ledger.book is None:
        return None, ledger.reason or "core 원장 해소 실패(사유 미상).", True
    core_book = ledger.book

    book = read_shadow_book_equity(book_path)
    if book.error is not None:
        return None, f"{book.error} 보유·자본을 알 수 없어 집행하지 않는다.", True

    live = read_live_marks(state_dir, now=now)
    usable, rejected = _usable_marks(live, now)

    point = build_equity_point(
        book, equity_base_krw=float(equity_base_krw), mode=mode, now=now,
        core_book=core_book, core_marks=usable,
    )
    if point.equity_krw <= 0.0:
        return None, (
            f"현재 자본이 {point.equity_krw} 원이라 비중이 정의되지 않는다 — 집행하지 않는다."
        ), True
    holdings = {symbol: value for symbol, value, _frac in point.position_weights}
    core_values, _core_cost, _core_unmarked = core_holdings_value_by_symbol(core_book, usable)
    cash = max(0.0, point.equity_krw - point.open_positions_value_krw)

    curve = equity_curve_path(learning_dir, mode=mode)
    month_start_equity = _month_start_equity(curve, trade_date[:7])
    if month_start_equity is None:
        month_sold_frac = None
    else:
        _bought, sold = monthly_traded_notional_krw(ledger.fills, year_month=trade_date[:7])
        month_sold_frac = round(sold / month_start_equity, 8)

    return _Inputs(
        target_set=targets.target_set,
        core_book=core_book,
        core_fill_count=len(ledger.fills),
        equity_krw=point.equity_krw,
        cash_krw=cash,
        holdings_value=holdings,
        core_values=core_values,
        marks=usable,
        rejected_marks=rejected,
        # 타당성 밴드 대조축 = satellite ``last_seen``(같은 종목을 단타가 들고 있으면 그 가격이
        # 독립 관측이다). core 평단·직전 core 체결가는 집행 시점에 원장에서 직접 꺼낸다.
        reference_prices={
            symbol: mark for symbol, mark, _entry, _qty in book.positions if mark is not None
        },
        # 기록 순서대로 덮어써 **마지막 체결가**가 남는다(저널은 시간순 append-only).
        last_fill_price={fill.symbol: fill.price_krw for fill in ledger.fills},
        mark_asof=point.mark_asof,
        unmarked_count=point.unmarked_position_count,
        peak_equity_krw=_curve_peak_equity(curve),
        month_sold_frac=month_sold_frac,
        last_fill_trade_date=ledger.fills[-1].trade_date if ledger.fills else None,
        journal_fills=ledger.fills,
    ), None, False


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 제안 → 체결
# ══════════════════════════════════════════════════════════════════════════════════════

def _tranche_notional(
    proposal: RebalanceProposal, *, tranche_days: int, minimum: float
) -> float:
    """당일 집행 상한 = ``max(제안 금액 / tranche_days, minimum)``(제안 금액을 넘지 않는다).

    §KP ⑤ 12분할의 목적은 **타이밍 운의 분산 축소**이지 매수 봉쇄가 아니다 — 그래서 분할값이 최소
    문턱보다 작으면 문턱을 쓴다(그러지 않으면 소액 제안이 매일 억제돼 영원히 못 산다).
    """
    if tranche_days <= 0:
        raise RebalanceError(f"tranche_days must be > 0, got {tranche_days!r}")
    return min(proposal.notional_krw, max(proposal.notional_krw / tranche_days, minimum))


def _execute(
    proposals: Sequence[RebalanceProposal],
    *,
    inputs: _Inputs,
    governor: ExposureGovernor,
    mode: str,
    ledger_dir: str | Path | None,
    now: datetime,
    trade_date: str,
    revision: int,
    tranche_days: int,
    min_tranche_notional_krw: float,
    trim_trigger_frac: float = WINNER_TRIM_TRIGGER_FRAC,
    trim_target_frac: float = WINNER_TRIM_TARGET_FRAC,
    mark_plausibility_band_frac: float = MARK_PLAUSIBILITY_BAND_FRAC,
) -> tuple[tuple[CoreFill, ...], tuple[SkippedProposal, ...], tuple[str, ...]]:
    """actionable 제안 → 반사실 체결 기록. 실주문 0.

    순서(부분 실패 격리): ``core_fills.jsonl`` append → core_book 스냅샷 save →
    ``REBALANCE_RECORD`` 저널 append. 저널이 SSOT 이므로 크래시하면 남는 것은 "체결은 났는데 투영이
    아직"이고, 다음 실행의 :func:`_resolve_core_ledger` 가 그것을 재생해 닫는다.
    ``REBALANCE_RECORD`` 실패는 체결을 되돌리지 않고 ``journal_errors`` 로 낸다 — 체결은 이미 사실이고,
    관측 기록이 없다고 사실을 지우는 것이 더 나쁘다.

    ``trim_*`` 는 ``portfolio_rebalance`` 의 §KP ③ 상수를 그대로 받는다(값 이원화 0) — 여기서는 그
    임계를 **core-only 비중**에 다시 적용하는 것이 일이다(축 분리 근거 = 아래 SELL 분기 주석).
    """
    fills: list[CoreFill] = []
    skips: list[SkippedProposal] = []
    journal_errors: list[str] = []
    holdings = dict(inputs.core_book.by_symbol())
    cash_left = inputs.cash_krw
    last_fill_price = inputs.last_fill_price
    journal_fills = list(inputs.journal_fills)

    for proposal in proposals:
        # ── 저널 2차 가드(마커와 **독립** · **심볼 단위**) ─────────────────────────
        # 마커 write 가 실패하면(디스크 full·권한) 데몬이 10초마다 다시 집행해 하루 상한이 목표
        # 전액으로 붕괴한다 — 마커는 파일 하나이고 그 파일이 없다고 "오늘 안 샀다"가 되면 안 된다.
        # 그래서 **원장 자체**를 2차 가드로 둔다.
        # ⚠️ 전체 차단이 아니라 **심볼 단위**여야 한다: 어제 A 를 사고 오늘 A 만 체결한 뒤 B 가
        # 마크 결손으로 밀렸다면, 마크가 도착했을 때 B 는 집행돼야 한다(전체 차단이면 B 가 당일
        # 영구 보류된다 — grok 재현 A/B).
        if any(
            f.trade_date == trade_date and f.symbol == proposal.symbol for f in journal_fills
        ):
            skips.append(SkippedProposal(
                proposal.symbol, proposal.action, SKIP_ALREADY_FILLED_TODAY,
                proposal.notional_krw,
            ))
            continue
        side = SIDE_BUY if proposal.action == ACTION_BUY else SIDE_SELL
        budget = _tranche_notional(
            proposal, tranche_days=tranche_days, minimum=min_tranche_notional_krw
        )
        if side == SIDE_BUY:
            budget = governor.scale(budget)
            if budget <= 0.0:
                skips.append(SkippedProposal(
                    proposal.symbol, proposal.action, SKIP_GOVERNOR, proposal.notional_krw
                ))
                continue
            budget = min(budget, cash_left)
            if budget <= 0.0:
                # plan 은 전체 금액 기준으로 현금 walk 를 했지만, 같은 틱에서 앞 제안이 먼저 쓰고
                # 나면 뒤 제안에 남는 예산이 0 일 수 있다 — "1주 값 미달"과 원인이 다르므로 사유를
                # 나눈다(같은 코드로 묶으면 화면이 왜 안 샀는지를 잘못 말한다).
                skips.append(SkippedProposal(
                    proposal.symbol, proposal.action, SKIP_CASH_EXHAUSTED, proposal.notional_krw
                ))
                continue
        else:
            held = holdings.get(proposal.symbol)
            if held is None or held.qty <= 0:
                skips.append(SkippedProposal(
                    proposal.symbol, proposal.action, SKIP_NO_HOLDING, proposal.notional_krw
                ))
                continue
            # 🔴 **트림 축 = core-only**(설계 판정). ``build_rebalance_plan`` 은 합산 비중으로
            # 트리거를 봤지만, 그 초과가 **단타 몫**이면 core 를 팔 이유가 없다 — §KP ③ 승자 보호는
            # core 자산의 소유권 규칙이고 단타 몫의 처분은 단타 관리 루프가 소유한다. 반대로 **매수
            # 억제는 합산 유지**다(단타가 이미 크게 들고 있으면 core 적립을 미뤄 중복 노출을 막는다).
            # 비대칭 근거 = ``MergedHoldings`` docstring · portfolio_rebalance 규칙 7(목표 없는 보유는
            # 열거만)의 sleeve-축 확장.
            core_frac = inputs.core_values.get(proposal.symbol, 0.0) / inputs.equity_krw
            if core_frac <= trim_trigger_frac:
                skips.append(SkippedProposal(
                    proposal.symbol, proposal.action, SKIP_NOT_CORE_OVERWEIGHT,
                    proposal.notional_krw,
                ))
                continue
            # 감축 금액도 core 축으로 다시 잰다(합산 기준 금액이면 단타 몫까지 팔라고 지시하게 된다).
            budget = min(budget, (core_frac - trim_target_frac) * inputs.equity_krw)
            if budget <= 0.0:
                skips.append(SkippedProposal(
                    proposal.symbol, proposal.action, SKIP_NOT_CORE_OVERWEIGHT,
                    proposal.notional_krw,
                ))
                continue

        observed = inputs.marks.get(proposal.symbol)
        if observed is None:
            skips.append(SkippedProposal(
                proposal.symbol, proposal.action,
                inputs.rejected_marks.get(proposal.symbol, SKIP_NO_MARK),
                proposal.notional_krw,
            ))
            continue

        # 마크 타당성 밴드 — KIS 응답 진위 실사고 계보(모듈 상수 주석). 대조축 = core 평단 ·
        # 직전 core 체결가 · satellite last_seen(있는 것만).
        held_now = holdings.get(proposal.symbol)
        references = [
            value for value in (
                held_now.avg_cost_krw if held_now is not None else None,
                last_fill_price.get(proposal.symbol),
                inputs.reference_prices.get(proposal.symbol),
            )
            if isinstance(value, (int, float)) and not isinstance(value, bool)
        ]
        bad_mark, band_note = _implausible(
            observed, references, band=mark_plausibility_band_frac
        )
        if bad_mark:
            log.warning(
                "core_rebalance_implausible_mark",
                extra={"symbol": proposal.symbol, "detail": band_note},
            )
            skips.append(SkippedProposal(
                proposal.symbol, proposal.action, SKIP_IMPLAUSIBLE_MARK, proposal.notional_krw
            ))
            continue

        fill_price = apply_slippage(observed, side)
        qty = int(budget // fill_price)
        single_share_floor = False
        if qty <= 0 and side == SIDE_SELL:
            # **SELL 1주 바닥**: 매수와 같은 이유다 — 고가주는 트림 금액이 1주 값에 못 미쳐 영원히
            # 못 팔고, 그러면 §KP ③ 이 정한 15% 상한이 구조적으로 집행 불가가 된다. 보유 수량이
            # 상한이므로 아래 ``min(held)`` 가 과매도를 막는다.
            qty = 1
            single_share_floor = True
        if qty <= 0 and side == SIDE_BUY:
            # **1주 바닥**: 주식은 쪼갤 수 없다. 1주 값이 당일 트랜치 금액보다 비싼 고가주
            # (예: 20만원대 이상)는 이 바닥이 없으면 **영원히 못 산다** — 매일 같은 이유로 억제되고
            # 드리프트는 줄지 않는다(§3-O ⑤ "숨김은 해결이 아니다"의 집행 판). 그래서 제안 금액과
            # 남은 현금이 1주를 감당할 수 있으면 1주만 산다. 12분할의 목적은 타이밍 분산 축소이지
            # 매수 봉쇄가 아니므로 이 바닥이 그 정신을 깨지 않는다.
            # 거버너가 **완전 억제(m=0)** 인 경우는 위에서 이미 걸러졌으므로 여기 오지 않는다 —
            # 축소(0<m<1)일 때만 1주를 허용한다(축소는 "덜 사라"이지 "사지 마라"가 아니다).
            # ⚠️ **정직 한계**: 당일 트랜치가 1~2주 규모인 소액 국면에서는 이 바닥이 거버너의 축소를
            # 반올림으로 삼킨다(0.5배를 걸어도 결국 1주). 자본이 커져 트랜치가 여러 주가 되면 축소가
            # 실효를 갖는다 — 지금 자본에서 거버너의 실효는 **완전 억제(m=0)** 쪽이 주다.
            affordable = min(proposal.notional_krw, cash_left)
            if fill_price <= affordable:
                qty = 1
                single_share_floor = True
        if side == SIDE_SELL:
            held = holdings.get(proposal.symbol)
            qty = min(qty, held.qty if held is not None else 0)
            if qty > 0 and single_share_floor:
                # **불가분 overshoot 차단**: 1주가 너무 커서 결과 비중이 목적지를 크게 하회하면,
                # 그것은 "밴드 복귀"가 아니라 승자 절단이다(§KP ③ 위반). 못 파는 것보다 과도하게
                # 파는 것이 설계상 더 큰 위반이라 보류하고 사유를 남긴다(owner 판단 대상).
                core_after = (
                    inputs.core_values.get(proposal.symbol, 0.0) - observed * qty
                ) / inputs.equity_krw
                if core_after < trim_target_frac * INDIVISIBLE_TRIM_UNDERSHOOT_FRAC:
                    log.warning(
                        "core_rebalance_indivisible_trim",
                        extra={
                            "symbol": proposal.symbol, "qty": qty,
                            "core_after_frac": round(core_after, 6),
                            "trim_target_frac": trim_target_frac,
                        },
                    )
                    skips.append(SkippedProposal(
                        proposal.symbol, proposal.action, SKIP_INDIVISIBLE_TRIM,
                        proposal.notional_krw,
                    ))
                    continue
        if qty <= 0:
            skips.append(SkippedProposal(
                proposal.symbol, proposal.action, SKIP_ZERO_QTY, proposal.notional_krw
            ))
            continue

        notional = qty * fill_price
        cost = leg_cost_krw(side, notional)
        note = (
            f"tranche {tranche_days}분할 · 거버너 {governor.multiplier:.3f}"
            if side == SIDE_BUY else f"tranche {tranche_days}분할 · core 축 트림"
        )
        if single_share_floor:
            # 1주 바닥이 그날 트랜치 금액을 넘긴 사실을 각인한다(그 초과가 원장에서 보여야 한다).
            note += f" · 1주 바닥(트랜치 {budget:,.0f}원 < 1주 {fill_price:,.0f}원)"
        fill = CoreFill(
            symbol=proposal.symbol,
            side=side,
            qty=qty,
            price_krw=round(fill_price, 4),
            cost_krw=round(cost, 4),
            asof_utc=now.astimezone(UTC).isoformat(),
            trade_date=trade_date,
            reason=proposal.reason,
            mode=mode,
            target_frac=proposal.target_frac,
            proposed_frac=proposal.proposed_frac,
            current_frac=proposal.current_frac,
            note=note,
            # 결정적 id — 마커가 유실돼 같은 거래일이 다시 돌아도 이 id 로 중복을 판정할 수 있다.
            fill_id=next_fill_id(
                journal_fills, trade_date=trade_date, symbol=proposal.symbol
            ),
        )
        try:
            append_core_fill(fill, ledger_dir=ledger_dir)
        except (CoreBookError, OSError) as exc:
            journal_errors.append(
                f"{proposal.symbol}: core 체결 저널 append 실패({type(exc).__name__}: {exc}) — "
                "이 제안은 집행되지 않았다."
            )
            continue
        fills.append(fill)
        journal_fills.append(fill)      # 같은 틱의 뒤 제안이 같은 심볼을 다시 사지 않게
        if side == SIDE_BUY:
            cash_left = max(0.0, cash_left - notional - cost)
        else:
            cash_left += notional - cost

        # 스냅샷은 **저널 전량 재생**으로 만든다(증분 갱신 금지 — KP-2a 증분 누적기 실사고의 교훈:
        # 증분은 도입 이전을 잃고 그 손실이 아무 신호를 내지 않는다).
        try:
            rebuilt = rebuild_core_book_from_fills(
                load_core_fills(mode=mode, ledger_dir=ledger_dir).fills, mode=mode
            )
            save_core_book(rebuilt, ledger_dir=ledger_dir)
            holdings = dict(rebuilt.by_symbol())
        except (CoreBookError, OSError) as exc:
            journal_errors.append(
                f"{proposal.symbol}: core 보유 스냅샷 갱신 실패({type(exc).__name__}: {exc}) — "
                "체결 저널에는 기록됐다(다음 실행이 재생해 복원한다)."
            )

        # 🔴 before/after 는 **같은 축·같은 평가기준**이어야 한다. before = 드리프트가 쓴 종목
        # 비중(satellite + core 합산 · 관측가 평가)이므로 after 도 거기서 **이번 체결분만** 움직인
        # 값이다. core 보유만으로 after 를 다시 계산하면(같은 종목의 satellite 보유가 있을 때)
        # 매수 기록이 비중 **감소**로 남는다 — 원장이 정반대 사실을 말하게 된다(§3-J).
        # 체결가가 아니라 **관측가**로 델타를 내는 이유도 같다: before 가 관측가 기준이라 체결가를
        # 쓰면 슬리피지만큼 비중이 부풀려 기록된다.
        delta_frac = (observed * qty) / inputs.equity_krw if inputs.equity_krw > 0.0 else 0.0
        after_frac = (
            proposal.current_frac + delta_frac if side == SIDE_BUY
            else proposal.current_frac - delta_frac
        )
        error = _record_rebalance_event(
            proposal=proposal,
            after_frac=after_frac,
            mode=mode,
            revision=revision,
            ledger_dir=ledger_dir,
            now=now,
            qty=qty,
            side=side,
        )
        if error is not None:
            journal_errors.append(error)
    return tuple(fills), tuple(skips), tuple(journal_errors)


def _record_rebalance_event(
    *,
    proposal: RebalanceProposal,
    after_frac: float,
    mode: str,
    revision: int,
    ledger_dir: str | Path | None,
    now: datetime,
    qty: int,
    side: str,
) -> str | None:
    """``REBALANCE_RECORD`` 1건 append. 실패 사유를 문자열로 돌려준다(예외를 밖으로 내지 않는다).

    before/after 는 **보유 비중**이다(목표 비중이 아니다 — 계약 docstring 의 cap 분기 참조).
    ``weight_after_frac`` 이 0 이면 계약이 거부한다(0 으로 만드는 것은 정의상 제거이고 그 kind 는
    TARGET_REMOVE 다) — core 전량 매도가 그 경우이고, 그때는 체결만 남고 이 관측 기록은 사유와 함께
    빠진다(사실을 지어내 채우지 않는다).
    """
    try:
        append_ledger_event(
            PortfolioLedgerEvent(
                kind=EVENT_REBALANCE_RECORD,
                symbol=proposal.symbol,
                mode=mode,
                revision=revision,
                asof_utc=now.astimezone(UTC).isoformat(),
                weight_before_frac=round(max(0.0, proposal.current_frac), 8),
                weight_after_frac=round(max(0.0, after_frac), 8),
                note=(
                    f"KP-3d core {side} {qty}주 · 사유 {proposal.reason} · "
                    f"제안 목적지 {proposal.proposed_frac:.4f}"
                ),
                sleeve=proposal.sleeve,
            ),
            ledger_dir=ledger_dir,
        )
    except (PortfolioLedgerError, OSError) as exc:
        return (
            f"{proposal.symbol}: REBALANCE_RECORD 기록 실패({type(exc).__name__}: {exc}) — "
            "체결 자체는 core 저널에 남아 있다."
        )
    return None


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 계획 익절 (KP-5b — 편입 때 서명한 계획의 기계 실행)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class _TargetLedgerRead:
    """목표 원장(저널 = SSOT · 스냅샷 = 파생 투영) 해소 결과.

    ``blocked`` 면 그 위에 목표 변경을 쓰지 않는다 — 그리고 **팔지도 않는다**: 매도만 하고 목표를 못
    고치면 다음 거래일 드리프트가 방금 판 종목을 언더웨이트로 보고 되산다(계획 익절이 되사기 루프로
    둔갑). 그래서 이 판독은 익절의 **선행 게이트**다.
    """

    target_set: PortfolioTargetSet | None = None
    reason: str | None = None
    blocked: bool = False
    # 계획이 **이미 집행됐고 그 뒤 갱신되지 않은** 종목들(:func:`_executed_thesis_symbols`).
    executed_thesis: frozenset[str] = frozenset()


def _executed_thesis_symbols(events: Sequence[PortfolioLedgerEvent]) -> frozenset[str]:
    """계획이 **이미 집행된** 종목 = 마지막 도달 사건 이후 계획 갱신이 없는 종목.

    왜 필요한가(설계 판정 · KP-5b): ``TRIM_TO_HALF`` 는 계획을 **보존**한 채 목표비중만 절반으로
    줄인다(KP-5a replay 규칙). 그런데 도달 판정은 매 거래일 돌아가므로, 가격이 목표가 위에 머무는
    동안 같은 계획이 매일 다시 발화하면 보유가 5→2→1→… 로 며칠 만에 녹는다 — 그건 계획의 실행이
    아니라 §KP ③ 이 금지한 승자 강제매도다. 계획은 "도달하면 절반"이라는 **1회 지시**이고, 남은
    몫을 어떻게 할지는 사람이 계획을 갱신해 다시 정한다(KP-5a RETARGET 이 계획 갱신을 지원한다).

    판정은 저널(SSOT)만으로 한다 — 새 계약 필드 없이:
      · ``exit_thesis`` 를 실은 사건(TARGET_ADD·TARGET_RETARGET) = **새 계획** → 미집행으로 리셋
      · 사유가 ``thesis_target_reached`` 인 사건 = 그 계획의 **집행** → 집행됨
      · TARGET_REMOVE = 목표 자체가 사라짐 → 상태도 지운다(재편입은 새 ADD 가 계획을 다시 싣는다)
    """
    executed: set[str] = set()
    for event in events:
        if event.exit_thesis is not None:
            executed.discard(event.symbol)          # 새 계획 = 미집행으로 리셋
        if REASON_THESIS_TARGET_REACHED in event.reason_codes:
            executed.add(event.symbol)              # 그 계획이 집행됐다
        elif event.kind == EVENT_TARGET_REMOVE:
            executed.discard(event.symbol)          # 목표 소멸(재편입은 새 ADD 가 계획을 다시 싣는다)
    return frozenset(executed)


def _resolve_targets_for_write(*, mode: str, ledger_dir: str | Path) -> _TargetLedgerRead:
    """목표 스냅샷을 **저널과 대조해** 해소한다(뒤처졌으면 저널 재생값을 쓴다). **never raises.**

    데스크 워커(``portfolio_admission_jobs._resolve_current_targets``)와 **같은 규율**이다: 저널이
    SSOT 이므로 스냅샷이 없거나 뒤처졌으면(= 저널 append 와 스냅샷 save 사이의 크래시) 저널을 재생해
    그 위에서 이어 쓴다. 다른 점 두 가지는 이 프로세스가 러너이기 때문이다 — ①raise 하지 않는다
    (러너 틱 보호) ②여기서 스냅샷을 **저장하지 않는다**(저장은 실제 목표 변경과 함께 한 번만 한다).

    fail-closed(``blocked``): 저널 판독 불가·crash-tail·타 파티션 혼입 · 스냅샷 손상 · 저널 replay 로
    복원할 수 없는 정합 GAP(스냅샷이 저널보다 앞섬 · 사건 이력 없는 목표 · 저널 자체 모순).

    ⚠️ **잔여 위험(2-writer)**: 목표 원장의 read-modify-write 는 데스크 워커도 한다. 워커가 읽은 뒤
    이 함수가 같은 revision 을 소비하면(또는 그 반대) 한쪽 저장이 ``save_target_set`` 의 revision 가드에
    걸려 거부된다 — 사건은 두 줄 다 저널에 남으므로 **사실은 유실되지 않지만** 스냅샷이 한쪽만 반영해
    KP-3a 센서가 GAP 을 띄우고 수리를 요구한다. 창이 좁고(익절은 거래일 1회·집행 창 안 1틱) 실패가
    조용하지 않아 감수하며, 구조적 해소는 두 writer 가 같은 자물쇠를 잡는 배선(워커 변경 필요)이다.
    """
    try:
        read = load_target_set(mode=mode, ledger_dir=ledger_dir)
        log_read = load_ledger_events(mode=mode, ledger_dir=ledger_dir)
        verdict = reconcile_targets_with_journal(read, log_read)
    except Exception as exc:      # never-raises 계약(러너 틱 보호)
        return _TargetLedgerRead(
            reason=f"목표 원장 판독 실패({type(exc).__name__}: {exc}).", blocked=True
        )
    if verdict.status == TARGETS_RECONCILE_UNKNOWN:
        return _TargetLedgerRead(
            reason=f"{verdict.note or '목표 원장 정합 판정 불가.'}", blocked=True
        )
    journal_max = verdict.journal_max_revision
    snapshot_revision = verdict.snapshot_revision
    if verdict.status == TARGETS_RECONCILE_GAP:
        recoverable = (
            journal_max is not None
            and (snapshot_revision is None or snapshot_revision < journal_max)
            and not verdict.unexpected_in_snapshot
            and not verdict.journal_anomalies
        )
        if not recoverable:
            return _TargetLedgerRead(
                reason=(
                    f"목표 원장 정합 GAP — {verdict.note or '사유 미상'} 저널 replay 로 복원할 수 "
                    "없는 어긋남이라 이 상태 위에 계획 익절을 쓰지 않는다(수리 후 재시도)."
                ),
                blocked=True,
            )
    executed = _executed_thesis_symbols(log_read.events)
    current = read.target_set
    if journal_max is None or (current is not None and current.revision >= journal_max):
        return _TargetLedgerRead(target_set=current, executed_thesis=executed)
    try:
        rebuilt = rebuild_target_set_from_journal(log_read.events, mode=mode)
    except PortfolioLedgerError as exc:
        return _TargetLedgerRead(
            reason=f"목표 집합 재구성 실패({exc}) — 저널이 자기모순이라 계획 익절을 쓰지 않는다.",
            blocked=True,
        )
    return _TargetLedgerRead(
        target_set=rebuilt,
        executed_thesis=executed,
        reason=(
            f"목표 스냅샷(rev {snapshot_revision})이 저널(rev {journal_max})보다 뒤처져 저널 "
            "재생값 위에서 계획 익절을 판정했다(스냅샷은 실제 변경과 함께 저장한다)."
        ),
    )


def _thesis_target_change(
    *,
    target: PortfolioTarget,
    working: PortfolioTargetSet,
    mode: str,
    now: datetime,
    qty: int,
    observed: float,
) -> tuple[PortfolioLedgerEvent, PortfolioTargetSet]:
    """도달한 계획 → (원장 사건, 갱신된 목표 집합). **순수 조립 — I/O 0 · 계약 위반이면 raise.**

    write **앞에서** 조립하는 이유 = 비중 캡·집합 합·무변화 거부 같은 불변식이 여기서 걸리게 하려는
    것이다(``portfolio_admission_jobs._apply_admit`` 과 같은 순서). 사건을 먼저 쓰고 집합이 거부되면
    근거 없는 사건만 원장에 남는다.

      · ``TRIM_TO_HALF`` → ``TARGET_RETARGET``(목표비중 절반). **``exit_thesis`` 를 사건에 싣지
        않는 것이 계획 보존이다**: replay 규칙이 ``event.exit_thesis or current.exit_thesis`` 라
        None 이면 편입 때 서명한 계획이 그대로 남는다(비중만 절반이 되고 계획은 살아 있어야 다음
        도달·리뷰의 근거가 유지된다).
      · ``FULL_EXIT``    → ``TARGET_REMOVE``(목표 제거 = 계획의 종료라 계획을 싣지 않는다 — 계약이
        REMOVE 에 ``exit_thesis`` 를 금지한다).

    감축이라 ``admission`` 은 필요 없다(계약: 증액에만 리서치 재평가 근거 요구).
    """
    thesis = target.exit_thesis
    if thesis is None:      # 호출부가 이미 거르지만 계약을 코드로 남긴다
        raise PortfolioLedgerError(f"{target.symbol}: 계획 없는 목표에 익절을 쓸 수 없다")
    now_iso = now.astimezone(UTC).isoformat()
    revision = working.revision + 1
    before = target.target_weight_frac
    if thesis.target_action == EXIT_ACTION_FULL_EXIT:
        event = PortfolioLedgerEvent(
            kind=EVENT_TARGET_REMOVE,
            symbol=target.symbol,
            mode=mode,
            revision=revision,
            asof_utc=now_iso,
            reason_codes=(REASON_THESIS_TARGET_REACHED,),
            weight_before_frac=before,
            weight_after_frac=0.0,
            sleeve=target.sleeve,
            note=(
                f"KP-5b 계획 익절 전량 청산 {qty}주 · 목표가 {thesis.target_price_krw:,.0f}원 · "
                f"마크 {observed:,.0f}원"
            ),
        )
        targets = tuple(t for t in working.targets if t.symbol != target.symbol)
    else:
        after = round(before / 2.0, 8)
        event = PortfolioLedgerEvent(
            kind=EVENT_TARGET_RETARGET,
            symbol=target.symbol,
            mode=mode,
            revision=revision,
            asof_utc=now_iso,
            reason_codes=(REASON_THESIS_TARGET_REACHED,),
            weight_before_frac=before,
            weight_after_frac=after,
            sleeve=target.sleeve,
            note=(
                f"KP-5b 계획 익절 절반 트림 {qty}주 · 목표가 {thesis.target_price_krw:,.0f}원 · "
                f"마크 {observed:,.0f}원 · 목표비중 {before:.4f}→{after:.4f}(계획 보존)"
            ),
            # ⚠️ ``exit_thesis`` 를 **싣지 않는 것**이 계획 보존이다(replay = event or current).
        )
        trimmed = replace(target, target_weight_frac=after)
        targets = tuple(
            trimmed if t.symbol == target.symbol else t for t in working.targets
        )
    updated = PortfolioTargetSet(
        revision=revision, asof_utc=now_iso, mode=mode, targets=targets
    )
    return event, updated


def _execute_exit_theses(
    *,
    inputs: _Inputs,
    mode: str,
    ledger_dir: str | Path,
    now: datetime,
    trade_date: str,
) -> tuple[
    tuple[CoreFill, ...], tuple[SkippedProposal, ...], tuple[str, ...], tuple[str, ...]
]:
    """계획(``ExitThesis``) 도달 → 익절 집행. 반환 = (체결, skip, 원장 오류, note).

    🔴 **판정 입력은 둘뿐이다 — 계획 목표가와 현재 마크.** 평단·미실현손익·수익률 순위는 이 함수의
    어디에도 들어오지 않는다(``_Inputs`` 에서 꺼내 쓰는 것은 목표·보유수량·마크·자본뿐). 그 규율이
    ``portfolio_ledger.FORBIDDEN_REMOVE_INPUTS`` 가 라벨 층에서 막는 현저성 매도의 **집행 층 잠금**이다.

    집행 규칙:
      · ``TRIM_TO_HALF`` → 보유의 절반(정수 절사) 매도 + 목표비중 절반(``TARGET_RETARGET``·계획 보존)
      · ``FULL_EXIT``    → 보유 전량 매도 + 목표 제거(``TARGET_REMOVE``)
      · **한 계획은 한 번만 집행한다**(:func:`_executed_thesis_symbols`) — 도달 상태가 며칠 이어져도
        같은 계획으로 다시 팔지 않는다. 남은 몫의 처분은 사람이 계획을 갱신해 다시 정한다.

    **마크 타당성 밴드(±30%)를 도달 판정에 적용하지 않는다**(설계 판정). 그 밴드는 대조축(평단·직전
    체결가·단타 last_seen) 대비 이탈을 보는데, 계획 익절이 노리는 상황이 바로 그 이탈이다 — 상한가로
    +29.9% 튄 날 밴드를 걸면 정확히 계획대로 도달한 순간에 집행이 막힌다. 그래서 여기서는 **절대
    목표가와의 대조**만 쓰고, 명백한 오데이터 방어는 마크 판독기가 이미 한 것(양수·유한·신선도·당일
    세션 관측)에 맡긴다. 잔여 위험 = 대응이 완전히 어긋난 응답(예: 다른 종목 가격)이 목표가를 넘으면
    거짓 도달이 날 수 있다 — 그 계열의 근본 방어는 마크 producer 쪽 신원 검증이다
    ([[feedback-kis-response-truth-20260722]]).

    **트랜치 분할도 적용하지 않는다**: 12분할은 리밸런스 **타이밍 운**의 분산을 줄이는 장치이고,
    계획 도달은 그 순간에 하기로 서명한 일회 실행이다(쪼개면 계획과 다른 것을 집행하게 된다).

    **회전율 캡(§KP ⑤ 월 3%)의 대상이 아니다** — 캡은 밴드 리밸런스 매도의 예산이고 계획 익절은
    §KP ⑥ 계획 매도라 다른 축이다(캡이 계획 실행을 막으면 편입 때 서명한 계약이 기계 한도에 깨진다).
    다만 **분자에는 계상된다**: 분자는 그 달 core 저널의 매도 금액 합(``monthly_traded_notional_krw``)
    이고 익절 체결도 같은 저널에 남으므로 같은 달의 밴드 트림 예산이 그만큼 줄어든다 — "캡 밖에서
    팔면서 캡 계산에서도 빠지는" 이중 기준을 만들지 않는다.

    원장 순서(부분 실패 격리) = core 저널 append → core 스냅샷 save → 목표 사건 append → 목표 스냅샷
    save. 중간에서 죽으면 남는 것은 "사실은 났는데 투영이 아직"이고, core 는 :func:`_resolve_core_ledger`
    가, 목표는 KP-3b 자가 치유(:func:`_resolve_targets_for_write`)가 다음 실행에서 닫는다. 닫히지 않는
    유일한 구간은 **매도는 났는데 목표 사건 append 가 실패한 경우**라 그것만 사유를 크게 남긴다.
    """
    holdings = dict(inputs.core_book.by_symbol())
    if not holdings:
        # core 보유 0 = 팔 것이 없다. 목표 원장을 읽지도 않는다(적립 전 상태에서 매 틱 저널 I/O 방지).
        return (), (), (), ()

    ledger = _resolve_targets_for_write(mode=mode, ledger_dir=ledger_dir)
    working = ledger.target_set
    planned: list[PortfolioTarget] = []
    if working is not None:
        for target in sorted(working.targets, key=lambda t: t.symbol):
            holding = holdings.get(target.symbol)
            # 계획이 있고 **실제 core 보유가 있는** 목표만 후보다. 목표만 있고 아직 한 주도 없는
            # 종목은 팔 것이 없다(그 상태는 적립 루프의 언더웨이트로 이미 보인다).
            if target.exit_thesis is not None and holding is not None and holding.qty > 0:
                planned.append(target)

    if ledger.blocked or working is None:
        # 해소 실패 = 후보 목록을 저널로 확정할 수 없다. **스냅샷 기준**으로 열거해 사유를 남긴다 —
        # 계획을 가진 보유가 하나도 없으면 보류할 것도 없으므로 조용히 지나간다(영수증 잡음 방지).
        stalled = [
            t for t in sorted(inputs.target_set.targets, key=lambda t: t.symbol)
            if t.exit_thesis is not None
            and (holding := holdings.get(t.symbol)) is not None and holding.qty > 0
        ]
        if not stalled:
            return (), (), (), ()
        reason_text = ledger.reason or "목표 원장 해소 실패(사유 미상)."
        log.warning("core_rebalance_thesis_ledger_blocked", extra={"reason": reason_text[:200]})
        return (
            (),
            tuple(
                SkippedProposal(
                    target.symbol,
                    THESIS_ACTION_LABEL.get(
                        target.exit_thesis.target_action, "THESIS"
                    ) if target.exit_thesis is not None else "THESIS",
                    SKIP_THESIS_LEDGER_BLOCKED,
                    None,
                )
                for target in stalled
            ),
            (),
            (f"계획 익절 보류 — {reason_text}",),
        )

    if not planned:
        return (), (), (), ()

    fills: list[CoreFill] = []
    skips_out: list[SkippedProposal] = []
    errors: list[str] = []
    notes: list[str] = []
    if ledger.reason is not None:
        notes.append(ledger.reason)
    journal_fills = list(inputs.journal_fills)

    for target in planned:
        thesis = target.exit_thesis
        if thesis is None:              # planned 구성 조건이 이미 걸렀다(타입 좁히기 · 방어)
            continue
        label = THESIS_ACTION_LABEL.get(thesis.target_action, thesis.target_action)
        held = holdings.get(target.symbol)
        if held is None or held.qty <= 0:
            continue                    # 앞선 전량 청산이 이미 비웠다(같은 틱 이중 매도 방지)
        # 거래일 1회 **심볼 단위** 가드 — 리밸런스 집행과 **같은 원장**을 본다. 그래서 같은 날
        # 재실행(마커 유실·데이터 skip 재시도)에서 도달이 다시 참이어도 두 번 팔지 않는다.
        if any(
            f.trade_date == trade_date and f.symbol == target.symbol for f in journal_fills
        ):
            skips_out.append(SkippedProposal(
                target.symbol, label, SKIP_ALREADY_FILLED_TODAY, None
            ))
            continue
        observed = inputs.marks.get(target.symbol)
        if observed is None:
            # 마크 결손은 **데이터 계열** skip 이라 done 마커를 막는다 — 가격이 없으면 도달을
            # 판정할 수 없고(가격 날조 금지), 마크가 몇 분 뒤 도착하면 같은 거래일에 판정한다.
            skips_out.append(SkippedProposal(
                target.symbol, label,
                inputs.rejected_marks.get(target.symbol, SKIP_NO_MARK), None,
            ))
            continue
        if observed < thesis.target_price_krw:
            # 미도달 = 정상 상태다. skip 레코드를 남기지 않는 이유: 계획을 가진 보유는 **매일** 여기를
            # 지나므로 영수증이 같은 줄로 채워진다. 목표가까지의 거리는 데스크 목표 카드가 이미
            # 종목마다 표시한다(KP-5a ``exit_thesis.distance_pct``) — 숨김이 아니라 소유자가 다르다.
            continue
        if target.symbol in ledger.executed_thesis:
            # **계획은 1회 실행**(:func:`_executed_thesis_symbols`). 도달 상태가 며칠 이어져도 같은
            # 계획으로 다시 팔지 않는다 — 여기서 막지 않으면 절반 트림이 매일 발화해 승자가 녹는다.
            # 이 skip 은 "가격은 계획 위인데 계획이 소진됐다 = 갱신하라"는 신호라 영수증에 남긴다.
            skips_out.append(SkippedProposal(
                target.symbol, label, SKIP_THESIS_ALREADY_EXECUTED, observed * held.qty
            ))
            continue

        if thesis.target_action == EXIT_ACTION_FULL_EXIT:
            qty = held.qty
        else:
            # 절반(정수 절사). 홀수면 남는 쪽이 1주 더 많다 — 승자를 필요 이상으로 줄이지 않는다.
            # 절사 결과는 언제나 ``held.qty - 1`` 이하라 전량 매도로 번지지 않는다(보유 ≥ 2 에서만
            # 여기 온다 · 1주는 아래 분기가 먼저 걸러낸다).
            qty = held.qty // 2
            if qty <= 0:
                # **1주 보유**: 절반이 0주다. 남은 1주를 파는 것은 '절반 트림'이 아니라 계획에 없는
                # 전량 청산이고(§KP ③ 승자 강제매도 금지 · 전량은 사람이 명시로 고르는 행동),
                # 반대로 목표만 절반으로 줄이면 보유는 그대로인 채 오버웨이트가 되어 다음 날 밴드
                # 트림이 그 1주를 팔아버린다 — 그래서 **아무것도 하지 않고** 사유를 남긴다.
                skips_out.append(SkippedProposal(
                    target.symbol, label, SKIP_THESIS_SINGLE_SHARE, observed * held.qty
                ))
                continue

        try:
            event, updated = _thesis_target_change(
                target=target, working=working, mode=mode, now=now, qty=qty, observed=observed,
            )
        except PortfolioLedgerError as exc:
            log.warning(
                "core_rebalance_thesis_ledger_rejected",
                extra={"symbol": target.symbol, "error": repr(exc)[:200]},
            )
            skips_out.append(SkippedProposal(
                target.symbol, label, SKIP_THESIS_LEDGER_REJECTED, observed * qty
            ))
            continue

        fill_price = apply_slippage(observed, SIDE_SELL)
        notional = qty * fill_price
        # 사건이 이미 계약 검증을 통과했으므로 값은 언제나 float 다(FULL_EXIT = 0.0).
        after_frac = float(event.weight_after_frac or 0.0)
        fill = CoreFill(
            symbol=target.symbol,
            side=SIDE_SELL,
            qty=qty,
            price_krw=round(fill_price, 4),
            cost_krw=round(leg_cost_krw(SIDE_SELL, notional), 4),
            asof_utc=now.astimezone(UTC).isoformat(),
            trade_date=trade_date,
            reason=REASON_THESIS_TARGET_REACHED,
            mode=mode,
            target_frac=target.target_weight_frac,
            proposed_frac=after_frac,
            # 합산(단타+core) 보유 비중 — 리밸런스 체결의 ``current_frac`` 과 **같은 축**이다.
            current_frac=(
                round(inputs.holdings_value.get(target.symbol, 0.0) / inputs.equity_krw, 8)
                if inputs.equity_krw > 0.0 else None
            ),
            note=(
                f"thesis 도달 익절({label}) · 목표가 {thesis.target_price_krw:,.0f}원 · "
                f"마크 {observed:,.0f}원 · 목표비중 {target.target_weight_frac:.4f}→"
                f"{after_frac:.4f}"
            ),
            fill_id=next_fill_id(
                journal_fills, trade_date=trade_date, symbol=target.symbol
            ),
        )
        try:
            append_core_fill(fill, ledger_dir=ledger_dir)
        except (CoreBookError, OSError) as exc:
            errors.append(
                f"{target.symbol}: 계획 익절 체결 저널 append 실패({type(exc).__name__}: {exc}) — "
                "매도도 목표 변경도 하지 않았다(원장은 익절 전 상태 그대로)."
            )
            continue
        fills.append(fill)
        journal_fills.append(fill)

        # core 스냅샷은 **저널 전량 재생**으로 만든다(증분 갱신 금지 — KP-2a 실사고 교훈).
        try:
            rebuilt = rebuild_core_book_from_fills(
                load_core_fills(mode=mode, ledger_dir=ledger_dir).fills, mode=mode
            )
            save_core_book(rebuilt, ledger_dir=ledger_dir)
            holdings = dict(rebuilt.by_symbol())
        except (CoreBookError, OSError) as exc:
            errors.append(
                f"{target.symbol}: 계획 익절 뒤 core 보유 스냅샷 갱신 실패"
                f"({type(exc).__name__}: {exc}) — 체결 저널에는 기록됐다(다음 실행이 재생해 복원)."
            )
            remaining = held.qty - qty
            if remaining > 0:       # 같은 틱의 뒤 판정이 옛 수량을 보지 않게 로컬만 차감
                holdings[target.symbol] = replace(held, qty=remaining)
            else:
                holdings.pop(target.symbol, None)

        try:
            append_ledger_event(event, ledger_dir=ledger_dir)
        except (PortfolioLedgerError, OSError) as exc:
            errors.append(
                f"{target.symbol}: 계획 익절 목표 변경({event.kind}) 기록 실패"
                f"({type(exc).__name__}: {exc}) — 매도는 core 저널에 남았는데 목표비중은 그대로다. "
                "다음 거래일 드리프트가 되사기 제안을 낼 수 있으니 데스크에서 목표를 고쳐야 한다."
            )
            continue
        # 사건이 저널(SSOT)에 남은 순간부터 뒤 종목은 이 상태 위에서 판정·기록한다.
        working = updated
        try:
            save_target_set(updated, ledger_dir=ledger_dir)
        except (PortfolioLedgerError, OSError) as exc:
            errors.append(
                f"{target.symbol}: 목표 스냅샷 저장 실패({type(exc).__name__}: {exc}) — 사건은 "
                "저널에 남았고 다음 실행·워커가 재생해 복원한다(KP-3b 부분 커밋 자가 치유). "
                "그 사이 KP-3a 정합 센서가 GAP 으로 띄운다."
            )

    if fills:
        notes.append(
            "계획 익절 대금은 별도 예약 없이 현금 산식(자본 - 보유가치)에 즉시 반영돼 그대로 다음 "
            "매수 제안의 예산이 된다 — 재투입 배선이 따로 없는 것이 정상이다(회전 루프)."
        )
        log.info(
            "core_rebalance_thesis_exit",
            extra={
                "mode": mode, "trade_date": trade_date,
                "symbols": [f.symbol for f in fills],
                "qty": [f.qty for f in fills],
            },
        )
    return tuple(fills), tuple(skips_out), tuple(errors), tuple(notes)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 보유·목표 심볼(§KP ④ 실적일 강제 재평가의 데이터 전제)
# ══════════════════════════════════════════════════════════════════════════════════════

def held_and_target_symbols(
    *, mode: str, ledger_dir: str | Path | None, limit: int | None = None
) -> tuple[str, ...]:
    """보유(satellite + core) + 목표 종목 코드(중복 제거·우선순위 순). **never raises.**

    쓰이는 곳 = 실적 캘린더 대상 집합(§KP ④ "보유 종목 실적발표일 강제 재평가"의 **데이터 전제**).
    후보 파일만 대상으로 삼으면 스캔에서 빠진 보유·목표 종목의 실적일을 영원히 모른다 — 정작 재평가가
    필요한 것은 그 종목들이다.

    순서 = 보유 → 목표(둘 다 심볼 오름차순). 상한이 있는 소비자가 앞에서 자르므로 우선순위가 곧 순서다.
    """
    symbols: list[str] = []
    seen: set[str] = set()

    def _add(symbol: object) -> None:
        if isinstance(symbol, str) and symbol and symbol not in seen:
            seen.add(symbol)
            symbols.append(symbol)

    try:
        if ledger_dir is not None:
            book = read_shadow_book_equity(shadow_book_path(Path(ledger_dir) / mode))
            for symbol in sorted({p[0] for p in book.positions}):
                _add(symbol)
    except Exception as exc:      # 보유 판독 실패가 캘린더 갱신을 죽이지 않는다
        log.debug("held_symbols_shadow_failed", extra={"error": repr(exc)[:160]})
    try:
        core = load_core_book(mode=mode, ledger_dir=ledger_dir)
        if core.book is not None:
            for holding in core.book.holdings:
                _add(holding.symbol)
    except Exception as exc:
        log.debug("held_symbols_core_failed", extra={"error": repr(exc)[:160]})
    try:
        targets = load_target_set(mode=mode, ledger_dir=ledger_dir)
        if targets.target_set is not None:
            for target in sorted(targets.target_set.targets, key=lambda t: t.symbol):
                _add(target.symbol)
    except Exception as exc:
        log.debug("held_symbols_targets_failed", extra={"error": repr(exc)[:160]})
    if limit is not None and limit >= 0:
        return tuple(symbols[:limit])
    return tuple(symbols)


@dataclass(frozen=True)
class CoreAccountingRead:
    """회계(자본곡선)용 core 판독 결과.

    ``blocked`` = core 상태를 **모른다**(손상·저널 판독 불가·역방향 불일치) → 자본곡선 행을 쓰면 안
    된다. satellite 손상과 대칭이다: ``read_shadow_book_equity`` 가 error 면 record 가 SKIPPED 이듯,
    core 를 못 읽으면 그 시점 자본을 모르는 것이다(0 으로 적으면 core 보유가치만큼 조용히 과소계상).
    ``book is None and not blocked`` = core 원장 **부재**(첫 체결 전 = 정상, core 축 0 이 사실).
    """

    book: CoreBook | None = None
    reason: str | None = None
    blocked: bool = False


def load_core_book_for_accounting(
    *, mode: str, ledger_dir: str | Path | None
) -> CoreAccountingRead:
    """회계(자본곡선)용 core 보유 판독. **never raises** · **파일을 쓰지 않는다**.

    집행기(:func:`_resolve_core_ledger` ``persist=True``)와 달리 스냅샷을 저장하지 않는다 — 저장은 단일
    writer(집행기)의 몫이고, 회계가 그 자리를 침범하면 두 writer 가 된다. 뒤처진 스냅샷은 저널 재생값을
    **표시만** 하고 사유를 함께 낸다.
    """
    try:
        ledger = _resolve_core_ledger(mode=mode, ledger_dir=ledger_dir, persist=False)
    except Exception as exc:      # never-raises 계약(회계 틱 보호)
        return CoreAccountingRead(
            reason=f"core 보유 판독 실패({type(exc).__name__}: {exc})", blocked=True
        )
    return CoreAccountingRead(
        book=ledger.book, reason=ledger.reason, blocked=ledger.blocked
    )


__all__ = [
    "CORE_REBALANCE_STATUS_SCHEMA",
    "DATA_SKIP_REASONS",
    "EXECUTION_WINDOW_END",
    "EXECUTION_WINDOW_START",
    "JOURNAL_LOSS_REASON",
    "MARK_PLAUSIBILITY_BAND_FRAC",
    "MIN_TRANCHE_NOTIONAL_KRW",
    "RETRYABLE_SKIP_REASONS",
    "SKIP_CASH_EXHAUSTED",
    "SKIP_GOVERNOR",
    "SKIP_IMPLAUSIBLE_MARK",
    "SKIP_NOT_CORE_OVERWEIGHT",
    "SKIP_NO_HOLDING",
    "SKIP_NO_MARK",
    "SKIP_PREOPEN_MARK",
    "SKIP_REASON_TEXT",
    "SKIP_STALE_MARK",
    "SKIP_THESIS_ALREADY_EXECUTED",
    "SKIP_THESIS_LEDGER_BLOCKED",
    "SKIP_THESIS_LEDGER_REJECTED",
    "SKIP_THESIS_SINGLE_SHARE",
    "SKIP_ZERO_QTY",
    "STATUS_EXECUTED",
    "STATUS_FAILED",
    "STATUS_NO_ACTION",
    "STATUS_SKIPPED",
    "THESIS_ACTION_LABEL",
    "TRANCHE_DAYS",
    "CoreAccountingRead",
    "CoreRebalanceResult",
    "SkippedProposal",
    "done_marker_path",
    "held_and_target_symbols",
    "load_core_book_for_accounting",
    "run_core_rebalance_once",
]
