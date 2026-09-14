"""레벨 이탈 종가확정 판정 — 구조(지지) 이탈을 세션 마감 확정가로 최종 판정 (flow/13 S0D M-8).

**근거 (research/03 [E4] §3-④·§6 매트릭스 "레벨 이탈 종가 확정")**: "종가 확인 > 장중 터치"
(consensus 강함). 장중 순간 이탈(VI·스탑헌팅)은 무효화 오판을 유발하므로, 구조(지지) 레벨의
**최종** 이탈 판정은 세션 마감 확정가(종가)로 한다.

**anticipatory_exit(D1)와의 관계 = 병행(replacement 아님)**: 장중 지속이탈(``anticipatory_exit``:
연속 K 폴 관측 < 구조 레벨 ∧ rvol)은 세션 중에 먼저 발화할 수 있다 — 그러면 이 종가확정은
무대상(포지션 이미 flat). 이 M-8 은 장중 지속이탈을 **못 잡은** 케이스(마감 부근 서서히 종가만
구조 아래로 마감·장중엔 회복 등)의 **최종 구조 판정**이다. research 우선순위 = 종가 확정이 상위.

**데이터 정직성 (조사 A 결정)**: 봇은 스윙 보유(eod_flatten 없는 전략)의 "일봉 종가"를 다음
거래일 첫 틱의 KIS 일봉 prior-close 로 얻는 소비자가 (아직) 없다 — prior-close producer/cross-day
state 부재 = dangling(원칙 D). observe 루프는 15:20~15:30(마감 동시호가 구간)에도 도는데(plist
09:00·max-runtime 23400s ≈ 15:30), 그 시점의 **마지막 연속세션 관측가가 종가의 최선 근사**다.
그래서 ①마감 직전 윈도우(env ``CLOSE_CONFIRM_WINDOW`` prior 15:20)를 시각 게이트로 열고 ②그 이후
마지막 관측가를 "종가 근사"로 써 판정한다 — ``eod_flatten_due`` 와 동일한 book-level 시각 sweep
패턴. 관측가 기반이라 완전한 종가 확정은 아니나(웹소켓/일봉 소급 트랙 후 정밀화), 마감 윈도우로
장중 순간 이탈(VI·스탑헌팅)은 이미 배제된다(이탈 규율의 핵심). 발화 로그는 종가확정판임을 명시.

**이탈 판정 = decide_support_lost 재사용(단일소스·이원화 0)**: 이탈식 ``close < structure_lo *
(1 - break_buffer_pct/100)`` 은 ``trade.shared.quant.limit_reaper.decide_support_lost`` 와 동일 —
그 순수 함수를 그대로 소비한다(pending 대기주문 reap 도 같은 판정 = X-4 에서 defer 됐던 그
소비처. **종가확정이라 "장중-터치 편향(fill-before-stop)" 논거가 해소**됨을 여기서 명시).

순수 판정 — 시각·가격만 본다. 날짜/휴장/세션 게이트·어느 포지션이 대상인지(스윙만)는 호출부
(shadow book)가 담당. structure_lo/price None 이면 판정기가 no-break(fail-open).
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import datetime, time

from stockbot.markets.kr.calendar.market_session import (
    KR_CONTINUOUS_CLOSE,
    KR_SESSION_COMPLETE,
    KST,
)

_KST = KST  # canonical tz SSOT(market_session.py) — 리터럴 재선언 금지

# 종가확정 윈도우 시작 = 15:20(market_session.KR_CONTINUOUS_CLOSE = 접속매매 종료). 이 이후 마지막
# 관측가를 종가 근사로 쓴다(마감 동시호가 15:20~15:30 구간·당일 일봉은 15:30 확정). 정책값이라
# 리터럴이 아닌 SSOT 세션 시각에 앵커.
_DEFAULT_WINDOW = KR_CONTINUOUS_CLOSE
# 윈도우 상한(15:30 = KR_SESSION_COMPLETE = 마감 동시호가 완료) — 윈도우 시작이 그 이후면 종가확정
# 자체가 도달 불가라 오설정.
_WINDOW_UPPER = KR_SESSION_COMPLETE


@dataclass(frozen=True)
class CloseConfirmParams:
    """레벨 이탈 종가확정 게이트(prior-first — env 노출·shadow forward 조정).

    ``window``: 종가확정 판정을 여는 KST 시각(prior 15:20 = 접속매매 종료). 이 decider 자체는 상한을
    두지 않으며(15:30 이후 관측가 = 확정 종가라 더 정확한 판정 입력), 노출 상한은 호출자 관리 창이
    강제한다 — SH-10(2026-08-03)부터 shadow 관리 step 전체가 [09:00, 15:40) 세션 게이트 뒤라 이
    판정도 15:40 에 닫힌다(구 서술 "상한 미강제·observe max-runtime 담당"은 그 게이트 도입으로 폐기).
    익일 아침 폴은 <15:20이라 자연 차단. env
    ``CLOSE_CONFIRM_WINDOW``("1520")로 조정 — [15:20, 15:30) 범위(마감 동시호가 구간).
    ``break_buffer_pct``: 구조 레벨 아래로 얼마나 마감해야 이탈로 볼지(prior 0.5% =
    invalidation.py support_break_buffer_pct·decide_support_lost 버퍼와 동일 축·이원화 회피).
    범위 검증(윈도우 [15:20, 15:30)·버퍼 [0, 100))으로 오설정을 boot fail-loud.
    """

    window: time = _DEFAULT_WINDOW
    break_buffer_pct: float = 0.5

    def __post_init__(self) -> None:
        if not (_DEFAULT_WINDOW <= self.window < _WINDOW_UPPER):
            raise ValueError(
                f"CloseConfirmParams.window must be in [{_DEFAULT_WINDOW}, {_WINDOW_UPPER}), "
                f"got {self.window}"
            )
        # break_buffer_pct 는 decide_support_lost 의 buffer_pct 계약([0, 100))과 동일 — 그 순수 함수가
        # 재검증하지만, 여기서도 boot fail-loud 로 조기 표면화(>=100 => 임계<=0 => 영구 무발화).
        if not (math.isfinite(self.break_buffer_pct) and 0.0 <= self.break_buffer_pct < 100.0):
            raise ValueError(
                f"CloseConfirmParams.break_buffer_pct must be in [0, 100), "
                f"got {self.break_buffer_pct!r}"
            )


def close_confirm_window_due(now: datetime, params: CloseConfirmParams) -> bool:
    """now(any tz·KST 변환) 시각이 종가확정 윈도우(params.window) 이상이면 True. 날짜/휴장/세션
    게이트는 호출부(``eod_flatten_due`` 선례 동형·book-level 시각 sweep)."""
    return now.astimezone(_KST).time() >= params.window


def parse_close_confirm_params(
    raw_window: str | None, buffer_pct: float | None = None
) -> CloseConfirmParams:
    """env ``CLOSE_CONFIRM_WINDOW``("1520") + ``CLOSE_BREAK_BUF_PCT`` → CloseConfirmParams.
    빈 window=기본(15:20). 형식 오류=boot fail-loud. buffer None=기본(0.5). 범위검증은 __post_init__."""
    window = _DEFAULT_WINDOW
    if raw_window and raw_window.strip():
        s = raw_window.strip()
        if len(s) != 4 or not s.isdigit():
            raise ValueError(f"CLOSE_CONFIRM_WINDOW must be HHMM (4 digits), got {raw_window!r}")
        hh, mm = int(s[:2]), int(s[2:])
        if not (0 <= hh <= 23 and 0 <= mm <= 59):
            raise ValueError(f"CLOSE_CONFIRM_WINDOW invalid time, got {raw_window!r}")
        window = time(hh, mm)
    if buffer_pct is None:
        return CloseConfirmParams(window=window)
    return CloseConfirmParams(window=window, break_buffer_pct=buffer_pct)  # 범위검증은 __post_init__
