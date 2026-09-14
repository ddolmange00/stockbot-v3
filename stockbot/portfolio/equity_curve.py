"""KP-2 — 봇(KAIVROS) 일별 **시가평가(mark-to-market) 자본곡선** producer.

## 왜 있나 (KP-1 실측이 만든 구멍)

레이스 보드(``trade/observe/providers/benchmark_race.py``)의 봇 곡선은 지금까지 **청산 실현손익
누적**이었다 — 벤치마크(일별 종가)와 성격이 달라 보유 중 미실현이 곡선에 없다. 원인은 저장소에
**일별 equity 시계열이 존재하지 않았다**는 것이다: ``ShadowBook`` 이 영속하는 회계는
``realized_net_total_krw``/``peak_equity_krw`` 같은 **현재값 스칼라**뿐이라(``shadow_lifecycle._persist``
의 ``equity`` 블록) 과거 어느 날의 시가평가 자본을 되살릴 방법이 없다.

이 모듈은 그 시계열을 **오늘부터 쌓는다**. 과거는 백필하지 않는다 — 마크 이력이 없는 날의 시가평가를
역산하면 그건 관측이 아니라 창작이다(원칙 A). 곡선 시작일 = 첫 기록일.

## 값의 정체 (한 줄에 무엇이 들어가나)

하루 1행(러너가 살아 있는 날 — 주말·휴장일도 그날의 자본이 사실이므로 값 그대로 1행),
``basis = MARK_TO_MARKET_EQUITY``:

    equity_krw = 명목자본 + 실현 net 누적 + 미실현 mark(satellite + core)

  · ``equity_base_krw``          = 명목자본. shadow 사이징 SSOT(``shadow_lifecycle.
    load_shadow_sizing_context``)에서 **호출자가 주입**한다 — 여기서 상수로 지어내지 않는다.
  · ``realized_net_total_krw``   = ShadowBook 이 영속한 실현 net 누적 **그대로**(재계산 0). 비용
    (수수료·세금)은 청산 시점에 확정돼 그 값에 이미 들어 있다. 값은 절대 손대지 않되 청산 저널과
    **대조해 어긋남을 행에 실는다**(아래 정합 센서).
  · ``realized_reconcile_*``     = 그 대조 결과(진단 전용·optional). 값을 몰래 맞추지 않는다.
  · ``unrealized_pnl_krw``       = satellite 미실현(``portfolio_gates.unrealized_mark_krw`` — 진입
    게이트·live ``_compute_mtm`` 과 **같은 함수**) **+ core 미실현**. 마크가 없는 보유는 취득가로
    평가되어 미실현 기여가 0 이고(날조 마크 금지), 그 수를 ``unmarked_position_count`` 로 싣는다.
  · ``open_positions_value_krw`` = 취득가 합 + 미실현 = 보유의 시가평가 가치(**satellite + core**).
    마크 없는 보유는 취득가로 남는다(= gross 노출 게이트의 ``last_seen→entry`` 폴백과 **같은 값**).
  · ``position_weights``        = 그 보유가치의 **종목별 분해**(KP-2b): ``(symbol, value_krw,
    weight_frac)``, ``weight_frac = value_krw / equity_krw``. 같은 종목의 복수 sleeve 포지션은 하나로
    합산하고 **core 보유도 같은 종목 키로 합산**한다(포트폴리오 비중은 종목 단위) — 목표비중
    (``trade/shared/contracts/portfolio_ledger``)과 같은 키로 대조하기 위해서다. 자본이 0 이하면
    비중이 정의되지 않으므로 빈 tuple(날조 금지).

  · ``mark_asof``                = shadow_book.json 이 마지막으로 영속된 시각(UTC). ``last_seen_price``
    갱신 시각의 **상한**이지 각 마크의 정확한 나이가 아니다(book 에 per-mark 타임스탬프가 없다).
  · ``intraday``                 = 기록 시점이 KR 정규장 마감(15:30 KST) 전인가. 장중 기록은 그날의
    잠정값이고, 같은 날짜에 다시 기록되면 **갱신**된다(중복 행 없음).
  · ``core_*``                   = 위 집계에 **이미 포함된** core(장기 적립) 몫의 내역(아래 §core 편입).

## core(장기 적립) 편입 — KP-3d (2026-08-04)

core 체결은 shadow book 이 아니라 전용 원장(``trade/shared/contracts/core_book.py``)에 산다(설계
§KP ⑦ 이 core 종목별 스탑을 금지하는데 ``Position`` 계약은 stop 을 필수로 요구해 양립 불가).
그래도 **자본은 하나**이므로 이 곡선이 둘을 합산한다:

    equity = 명목자본 + 실현(satellite) + 실현(core) + 미실현(satellite) + 미실현(core)
    현금   = equity - 보유가치(satellite) - 보유가치(core)

즉 core 매수는 **현금을 자산으로 옮길 뿐 equity 를 바꾸지 않고**(취득 시점 미실현 0), 이후 마크가
움직이는 만큼만 equity 에 반영된다. 집계 필드(``unrealized_pnl_krw``·``open_positions_value_krw``·
``cost_basis_krw``·``position_count``·``unmarked_position_count``)는 **합계**이고, core 몫은
``core_*`` 필드로 따로 볼 수 있다. core 도입 전에 쓰인 구 행은 core 축이 0 이라 합계 = satellite
값이 그대로 성립한다(소급 왜곡 0).

두 실현 축을 **한 필드로 합치지 않는 이유**: ``realized_net_total_krw`` 는 ShadowBook 스칼라 그대로여야
정합 센서(아래)가 청산 저널과 같은 자를 비교한다. 거기에 다른 원장의 값을 더하면 센서가 영구 GAP 을
울린다. 그래서 core 실현은 ``core_realized_net_krw`` 로 따로 싣고 equity 합계에서만 만난다.

## 정직 규약 (모르면 쓰지 않는다)

  · book 부재/손상 · 명목자본 미확보 · 실현 누적 결손 · **파싱 불가 보유 1건이라도 존재** →
    그 시점 equity 를 알 수 없으므로 **행을 쓰지 않고** 사유를 반환한다(빈 값·0 강등 금지).
  · 원장 파일이 손상됐으면 덮어쓰지 않는다 — 잘못된 새 행을 얹느니 손상 사실을 남기고 멈춘다
    (덮어쓰면 그 순간 과거가 사라진다).
  · 같은 날짜 재기록은 **갱신**이고, 값이 그대로면 아무것도 쓰지 않는다(무의미한 write 0).

## 정합 센서 (KP-2a 2026-08-03 — 실현 누적 과소계상 실사고에서 나왔다)

``shadow_book.json`` 의 ``equity.realized_net_total_krw`` 는 러너 프로세스가 청산마다 더해 나가는
**증분 누적기**다(``shadow_lifecycle._accrue_realized``). 이 구조는 누적기가 도입/재시작된 시점보다
**앞선 청산을 영원히 잃는다** — 실제로 2026-07-02 누적기 도입 커밋 이전에 청산된 승리 2건
(+160,610.96원)이 통째로 빠져 곡선의 실현 축이 그만큼 아래로 눌려 있었다. 스칼라 하나만 보면
이 손실은 **아무 신호도 내지 않는다**(값 자체는 유한하고 그럴듯하다).

그래서 매 기록마다 같은 파티션의 **청산 저널**(``trade_events*.jsonl`` 의 TRADE_CLOSED — 정정
CORRECTION 은 builder 가 supersede)에서 net 합계를 내어 book 스칼라와 대조하고, 어긋나면 그 사실을
행에 실는다(:func:`reconcile_realized_totals`). **값은 고치지 않는다** — 조용히 맞추면 원장이
"언제부터 틀렸는지"를 잃는다. 수리는 러너를 세운 뒤 1회용 스크립트
(``scripts/ops/repair_shadow_book_realized.py``)가 저널에서 재계산해 적용한다.
"""
from __future__ import annotations

import contextlib
import math
import re
from collections.abc import Iterator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.learning.exit_attribution import TRADE_EVENTS_STEM, trade_event_partition_paths
from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades, net_pnl
from stockbot.markets.kr.calendar.market_session import KR_SESSION_COMPLETE, KST
from stockbot.risk.portfolio_gates import unrealized_mark_krw
from stockbot.shared.contracts.core_book import (
    CoreBook,
    core_holdings_value_by_symbol,
    merge_position_values,
)
from stockbot.shared.contracts.trade_journal import TradeStatus
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date

log = get_logger(__name__)

EQUITY_CURVE_SCHEMA = "equity_curve.v1"

# 값의 정체 라벨. 소비자(레이스 보드)가 "실현 누적 곡선"과 절대 섞지 않도록 이 한 곳에서만 정의한다.
BASIS_MARK_TO_MARKET_EQUITY = "MARK_TO_MARKET_EQUITY"

# 같은 날 재기록 최소 간격(초). 표면 export 데몬(10s~60s)이 이 producer 를 호출하므로, 값이 계속
# 움직이는 장중에도 원장 write 는 이 간격으로만 일어난다. 값이 안 바뀌면 간격과 무관하게 write 0.
DEFAULT_MIN_RECORD_INTERVAL_SEC = 300.0

# 기록 결과 코드 — 호출자가 로그/진단에 그대로 싣는다(조용한 no-op 금지).
STATUS_WRITTEN = "WRITTEN"        # 새 행 또는 같은 날짜 갱신
STATUS_UNCHANGED = "UNCHANGED"    # 값이 이전 기록과 동일 → write 0
STATUS_THROTTLED = "THROTTLED"    # 값은 바뀌었지만 최소 간격 미도달
STATUS_SKIPPED = "SKIPPED"        # 소스 결손/손상 → 행을 만들지 않는다(사유 동반)

# 정합 센서 판정(book 실현 누적 ↔ 청산 저널 net 합계). 값이 아니라 **진단**이다.
RECONCILE_MATCH = "MATCH"         # 두 합계가 허용오차 안에서 일치
RECONCILE_GAP = "GAP"             # 어긋남 — 곡선의 실현 축이 그만큼 틀어져 있다
RECONCILE_UNKNOWN = "UNKNOWN"     # 판정 불가(저널 부재·압축·net 결손 등) — 일치로 강등하지 않는다

# core 원장 판독 진단(``EquityPoint.core_read_status``). UNREADABLE 이 없는 이유 = 손상이면 행을
# 쓰지 않기 때문이다(모듈 docstring §core 편입 · satellite 손상 규약과 대칭).
CORE_READ_PRESENT = "PRESENT"     # core 원장을 읽고 반영했다
CORE_READ_ABSENT = "ABSENT"       # core 원장 파일 부재 = 첫 체결 전(정상) — core 축 0 이 사실이다

# 허용오차(원). book 스칼라와 저널 합계는 같은 값을 더하는 순서만 달라 부동소수 잡음이 1e-9 수준이고,
# 원장 행은 4자리로 반올림돼 최대 ~1e-4 가 더 붙는다. 0.01원 = 그 잡음보다 두 자리 위, 의미 있는
# 회계 오차(원 단위)보다는 두 자리 아래 — 잡음으로 GAP 을 울리지도, 진짜 누락을 삼키지도 않는다.
DEFAULT_RECONCILE_TOLERANCE_KRW = 0.01


@dataclass(frozen=True)
class EquityPoint:
    """자본곡선 원장의 한 거래일 행."""

    date: str                          # KR 거래일(KST, YYYY-MM-DD)
    mode: str                          # run 파티션 모드(counterfactual/live)
    basis: str
    equity_krw: float
    equity_base_krw: float
    realized_net_total_krw: float
    open_positions_value_krw: float
    unrealized_pnl_krw: float
    cost_basis_krw: float
    position_count: int
    unmarked_position_count: int       # 라이브 마크 부재로 취득가 평가된 보유 수(0 = 전량 시가평가)
    mark_asof: str | None
    intraday: bool
    recorded_at_utc: str
    # ── 진단(optional·하위호환) — 값이 아니라 "이 값을 믿어도 되나"의 관측. 구 행에는 없다(None).
    realized_reconcile_status: str | None = None    # MATCH / GAP / UNKNOWN / None(센서 미가동)
    realized_reconcile_gap_krw: float | None = None  # book - 청산 저널(음수 = book 과소계상)
    reconcile_note: str | None = None                # 사람이 읽는 사유(GAP·UNKNOWN 일 때만)
    # ── 구성(optional·하위호환) — 보유가치의 종목별 분해. 원소 = (symbol, value_krw, weight_frac).
    # 빈 tuple 의 뜻은 셋 중 하나이고 같은 행의 다른 필드로 정확히 구분된다: ①보유 0
    # (position_count == 0) ②자본 0 이하(equity_krw <= 0 — 비중 정의 불가) ③이 필드 도입 전에 쓰인
    # 구 행(= 미분해). 소비자는 ③을 이 술어로 판정한다(빈 구성으로 오독 금지):
    #     position_count > 0 and equity_krw > 0 and not position_weights   → 미분해(구 행)
    # 구 행이 나중에 통째 재기록될 때(write_equity_curve 는 전 행을 다시 쓴다) 이 필드는 빈 값으로
    # 붙는다 — 과거 마크가 없어 소급 분해가 불가능하기 때문이고, 위 술어는 그때도 그대로 성립한다.
    position_weights: tuple = ()
    # ── core 축(optional·하위호환 — KP-3d). 위 집계 필드에 **이미 포함된** 몫의 내역이다(중복 가산
    # 금지): open_positions_value_krw 안에 core_positions_value_krw 가, unrealized_pnl_krw 안에
    # core_unrealized_pnl_krw 가 들어 있다. core 도입 전 행은 전부 0 이라 합계 = satellite 다.
    # core_realized_net_krw 만 예외로 **집계 필드 밖**이다 — realized_net_total_krw 는 ShadowBook
    # 스칼라 그대로여야 정합 센서가 청산 저널과 같은 자를 비교한다(모듈 docstring §core 편입).
    core_positions_value_krw: float = 0.0
    core_cost_basis_krw: float = 0.0
    core_unrealized_pnl_krw: float = 0.0
    core_realized_net_krw: float = 0.0
    core_position_count: int = 0
    core_unmarked_position_count: int = 0
    # core 원장을 **읽었나**의 진단. ``PRESENT`` = 원장을 읽고 그 값을 반영했다 · ``ABSENT`` = core
    # 원장 파일 자체가 없다(도입 전·첫 체결 전 = 정상, core 축 0 이 사실이다). ``UNREADABLE`` 은
    # 여기 없다 — 손상이면 **행 자체를 쓰지 않기** 때문이다(satellite 손상 규약과 대칭:
    # ``read_shadow_book_equity`` 가 error 면 record 가 SKIPPED). 구 행은 None(진단 도입 전).
    core_read_status: str | None = None

    def __post_init__(self) -> None:
        """``position_weights`` 를 tuple-of-tuple 로 정규화한다.

        list 로 만들어진 인스턴스(호출자가 ``[["005930", 1.0, 0.1]]`` 을 넘김)는 파일에서 되읽은
        tuple 형과 **영원히 같지 않아** :meth:`same_values` 가 매번 False → 값이 안 변해도 최소
        간격마다 원장을 다시 쓰는 무의미 write 루프가 된다. 형만 맞춘다(값 검증은 파싱 경계인
        :func:`_parse_position_weights` 소관).
        """
        if not isinstance(self.position_weights, tuple) or any(
            not isinstance(row, tuple) for row in self.position_weights
        ):
            object.__setattr__(self, "position_weights", tuple(
                tuple(row) if isinstance(row, (list, tuple)) else row
                for row in self.position_weights
            ))

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "mode": self.mode,
            "basis": self.basis,
            "equity_krw": self.equity_krw,
            "equity_base_krw": self.equity_base_krw,
            "realized_net_total_krw": self.realized_net_total_krw,
            "open_positions_value_krw": self.open_positions_value_krw,
            "unrealized_pnl_krw": self.unrealized_pnl_krw,
            "cost_basis_krw": self.cost_basis_krw,
            "position_count": self.position_count,
            "unmarked_position_count": self.unmarked_position_count,
            "mark_asof": self.mark_asof,
            "intraday": self.intraday,
            "recorded_at_utc": self.recorded_at_utc,
            "realized_reconcile_status": self.realized_reconcile_status,
            "realized_reconcile_gap_krw": self.realized_reconcile_gap_krw,
            "reconcile_note": self.reconcile_note,
            "position_weights": [list(row) for row in self.position_weights],
            "core_positions_value_krw": self.core_positions_value_krw,
            "core_cost_basis_krw": self.core_cost_basis_krw,
            "core_unrealized_pnl_krw": self.core_unrealized_pnl_krw,
            "core_realized_net_krw": self.core_realized_net_krw,
            "core_position_count": self.core_position_count,
            "core_unmarked_position_count": self.core_unmarked_position_count,
            "core_read_status": self.core_read_status,
        }

    @classmethod
    def from_dict(cls, row: Any) -> EquityPoint | None:
        """원장 행 → EquityPoint. 필수 필드가 하나라도 없거나 비유한이면 None(honest-skip).

        진단 필드(``realized_reconcile_*``·``reconcile_note``)는 **필수가 아니다** — 센서 도입 전에
        쓰인 행에는 없고, 없으면 None(미판정)이다. 진단이 깨졌다고 자본 행을 버리지 않는다.

        ``position_weights`` 도 부재는 정상(구 행)이지만, **있는데 형상이 깨졌으면** 그 행은
        malformed 다(None) — 종목별 비중은 진단이 아니라 값이라, 조용히 빈 tuple 로 강등하면
        "보유 0"과 구분되지 않는다(원칙 D). ``load_equity_curve`` 가 그 수를 센다.

        ``core_*``(KP-3d) 도 부재는 정상(core 도입 전 행 = 0)이지만, **있는데 값이 깨졌으면** 그 행은
        malformed 다 — core 몫은 집계 필드에 이미 더해져 있어서 조용히 0 으로 강등하면 "core 없음"과
        "core 를 못 읽음"이 같은 행으로 보이고, 그 순간 보유 합계와 core 내역이 서로 모순된다.
        """
        if not isinstance(row, dict):
            return None
        date = row.get("date")
        if not isinstance(date, str) or len(date) != 10:
            return None
        numbers: dict[str, float] = {}
        for key in (
            "equity_krw", "equity_base_krw", "realized_net_total_krw",
            "open_positions_value_krw", "unrealized_pnl_krw", "cost_basis_krw",
        ):
            value = _finite(row.get(key))
            if value is None:
                return None
            numbers[key] = value
        counts: dict[str, int] = {}
        for key in ("position_count", "unmarked_position_count"):
            raw = row.get(key)
            if isinstance(raw, bool) or not isinstance(raw, int) or raw < 0:
                return None
            counts[key] = raw
        core_numbers: dict[str, float] = {}
        for key in (
            "core_positions_value_krw", "core_cost_basis_krw",
            "core_unrealized_pnl_krw", "core_realized_net_krw",
        ):
            raw_value = row.get(key)
            if raw_value is None:
                core_numbers[key] = 0.0
                continue
            value = _finite(raw_value)
            if value is None:
                return None
            core_numbers[key] = value
        for key in ("core_position_count", "core_unmarked_position_count"):
            raw_count = row.get(key)
            if raw_count is None:
                counts[key] = 0
                continue
            if isinstance(raw_count, bool) or not isinstance(raw_count, int) or raw_count < 0:
                return None
            counts[key] = raw_count
        core_status = row.get("core_read_status")
        if core_status is not None and (
            not isinstance(core_status, str) or core_status not in (
                CORE_READ_PRESENT, CORE_READ_ABSENT
            )
        ):
            return None
        recorded_at = row.get("recorded_at_utc")
        mark_asof = row.get("mark_asof")
        status = row.get("realized_reconcile_status")
        note = row.get("reconcile_note")
        weights = _parse_position_weights(row.get("position_weights"))
        if weights is None:
            return None
        return cls(
            date=date,
            mode=str(row.get("mode") or ""),
            basis=str(row.get("basis") or ""),
            mark_asof=mark_asof if isinstance(mark_asof, str) and mark_asof else None,
            intraday=bool(row.get("intraday")),
            recorded_at_utc=recorded_at if isinstance(recorded_at, str) else "",
            realized_reconcile_status=status if isinstance(status, str) and status else None,
            realized_reconcile_gap_krw=_finite(row.get("realized_reconcile_gap_krw")),
            reconcile_note=note if isinstance(note, str) and note else None,
            position_weights=weights,
            core_read_status=core_status,
            **numbers,
            **core_numbers,
            **counts,
        )

    def _values(self) -> tuple[Any, ...]:
        """비교 대상 = **값**만. ``recorded_at_utc``·``mark_asof`` 는 관측 스탬프이지 값이 아니다 —
        같은 값을 다시 본 것은 새 사실이 아니므로 원장을 다시 쓰지 않는다(book 은 매 관리 틱 재영속돼
        스탬프만으로는 항상 '변경'이 되어 무의미한 write 가 무한히 쌓인다).

        정합 판정(status·gap)은 **포함**한다: 자본값이 그대로여도 저널과의 어긋남이 새로 생기거나
        해소된 것은 새 사실이고, 빠지면 정확히 이번 사고 유형(저널만 늘고 book 스칼라는 안 늘어
        equity 가 안 움직이는 경우)이 원장에 한 줄도 남지 않는다. ``reconcile_note`` 는 status·건수에서
        파생된 설명문이라 비교에서 제외한다(문구 변화만으로 재기록하지 않는다).

        ``position_weights`` 도 **포함**한다: 총자본이 같아도 구성이 바뀌면(한 종목 상승 + 다른 종목
        하락) 그건 새 사실이다 — 빠지면 그날의 구성 변화가 원장에 남지 않는다.

        ``core_*`` 도 **포함**한다(KP-3d): core 매수는 현금을 자산으로 옮길 뿐이라 equity 를 바꾸지
        않는다 — 빠지면 **그날 산 core 가 원장에 한 줄도 남지 않는다**(정확히 이 필드가 막으려는 사고)."""
        return (
            self.date, self.mode, self.basis, self.equity_krw, self.equity_base_krw,
            self.realized_net_total_krw, self.open_positions_value_krw, self.unrealized_pnl_krw,
            self.cost_basis_krw, self.position_count, self.unmarked_position_count, self.intraday,
            self.realized_reconcile_status, self.realized_reconcile_gap_krw,
            self.position_weights,
            self.core_positions_value_krw, self.core_cost_basis_krw,
            self.core_unrealized_pnl_krw, self.core_realized_net_krw,
            self.core_position_count, self.core_unmarked_position_count,
            self.core_read_status,
        )

    def same_values(self, other: EquityPoint) -> bool:
        """값이 같은가(관측 스탬프 제외) — 무의미한 재기록을 막는 판정."""
        return self._values() == other._values()


@dataclass(frozen=True)
class EquityCurveLedger:
    """원장 1개 로드 결과. ``error`` 가 있으면 rows 는 신뢰 대상이 아니다(부분 파싱 금지)."""

    rows: tuple[EquityPoint, ...]
    malformed: int = 0
    error: str | None = None


@dataclass(frozen=True)
class RecordResult:
    """기록 1회 결과 — 무엇을 왜 했는지/안 했는지."""

    status: str
    reason: str | None = None
    point: EquityPoint | None = None
    path: Path | None = None
    # 이번 기록에서 돌린 정합 센서 결과(book 을 읽기 전에 끝난 SKIPPED 면 None). 호출자가 저널을
    # 다시 읽지 않고 그대로 로그·화면에 실을 수 있게 한다.
    reconcile: RealizedReconcile | None = None

    @property
    def written(self) -> bool:
        return self.status == STATUS_WRITTEN


def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(bool·비수치·NaN/inf 는 값이 아니다)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    out = float(value)
    return out if math.isfinite(out) else None


def _parse_position_weights(raw: Any) -> tuple[tuple[str, float, float], ...] | None:
    """원장 행의 ``position_weights`` → ``(symbol, value_krw, weight_frac)`` tuple.

    부재/None → ``()``(구 행 하위호환). 형상이 깨졌으면 ``None`` = **행 자체가 malformed** —
    호출자가 그 행을 세고 버린다(빈 구성으로 조용히 강등하지 않는다).

    값 검증은 **유한 + 음수 아님**까지다. ``weight_frac <= 1`` 은 **강제하지 않는다** — 실현 누적이
    음수면(누적 손실) equity 가 보유가치보다 작아져 비중이 1 을 넘는 것이 회계적으로 참이기 때문이다.
    """
    if raw is None:
        return ()
    if not isinstance(raw, (list, tuple)):
        return None
    out: list[tuple[str, float, float]] = []
    for item in raw:
        if not isinstance(item, (list, tuple)) or len(item) != 3:
            return None
        symbol, value, weight = item
        if not isinstance(symbol, str) or not symbol:
            return None
        value_f, weight_f = _finite(value), _finite(weight)
        if value_f is None or weight_f is None or value_f < 0.0 or weight_f < 0.0:
            return None
        out.append((symbol, value_f, weight_f))
    return tuple(out)


def _require_aware(now: object, label: str) -> datetime:
    """tz-aware ``datetime`` 강제(공개 진입점 계약).

    naive 시각을 받으면 ``astimezone`` 이 **로컬 타임존을 가정**해 조용히 다른 거래일을 만든다 —
    KST 개발 머신에서는 우연히 맞고 UTC 서버에서는 하루가 어긋나는, 환경 의존 사고다. 시각은
    지어내지 않는다(원칙 A).
    """
    if not isinstance(now, datetime):
        raise TypeError(f"{label} must be a datetime, got {type(now).__name__}")
    if now.tzinfo is None:
        raise ValueError(
            f"{label} must be timezone-aware — naive 시각은 로컬 타임존을 가정해 거래일을 조용히 "
            "바꾼다(환경 의존 사고)"
        )
    return now


def is_intraday_record(now: datetime) -> bool:
    """이 시점 기록이 **장중 잠정값**인가 — 평일 15:30 KST(마감 동시호가 완료) 전이면 True.

    ``KR_SESSION_COMPLETE`` = 당일 일봉 확정 시각(market_session SSOT). 주말은 세션 자체가 없으므로
    False. 공휴일은 여기서 판정하지 않는다(달력 주입 없음) — 그날은 마크가 움직이지 않아 값이 그대로다.
    """
    kst = now.astimezone(KST)
    if kst.weekday() >= 5:
        return False
    return kst.time() < KR_SESSION_COMPLETE


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. ShadowBook 판독 (영속 스칼라 + 현재 보유의 마크)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class ShadowBookEquityRead:
    """shadow_book.json 에서 자본곡선 산출에 필요한 것만 뽑은 결과. ``error`` 면 나머지는 무효."""

    realized_net_total_krw: float | None = None
    # 보유 1건 = (symbol, last_seen_price, entry_price, qty_open). 심볼은 종목별 비중 분해(KP-2b)에만
    # 쓰이고 미실현 산식에는 들어가지 않는다.
    positions: tuple[tuple[str, float | None, float, int], ...] = ()
    unmarked_position_count: int = 0
    mark_asof: str | None = None
    error: str | None = None

    @property
    def marks(self) -> tuple[tuple[float | None, float, int], ...]:
        """(last_seen_price, entry_price, qty_open) — ``portfolio_gates.unrealized_mark_krw`` 입력
        계약 그대로. :attr:`positions` 에서 파생하므로 두 목록이 어긋날 수 없다(병렬 배열 금지)."""
        return tuple((mark, entry, qty) for _symbol, mark, entry, qty in self.positions)


def read_shadow_book_equity(book_path: str | Path) -> ShadowBookEquityRead:
    """ShadowBook 영속 파일 → (실현 net 누적, 보유 마크 목록, book 영속 시각). never raises.

    파싱 불가 포지션이 **하나라도** 있으면 error 다: 그 보유의 가치를 모르는 채 합계를 내면 자본이
    조용히 과소계상된다(unknown → 0 강등 금지, 원칙 D). 마크(``last_seen_price``)만 없는 것은 다르다 —
    그건 "가격 미관측"이라는 알려진 상태이고 취득가 평가 + 카운트로 정직하게 표시된다.
    """
    path = Path(book_path)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return ShadowBookEquityRead(error=f"shadow_book 부재({path}) — 봇 미가동 또는 첫 진입 전.")
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return ShadowBookEquityRead(error=f"shadow_book 손상/판독 불가({path}).")

    equity = raw.get("equity")
    realized = _finite(equity.get("realized_net_total_krw")) if isinstance(equity, dict) else None
    if realized is None:
        return ShadowBookEquityRead(
            error="shadow_book equity.realized_net_total_krw 결손 — 실현 누적을 0 으로 가정하지 않는다."
        )

    positions = raw.get("positions")
    if positions is not None and not isinstance(positions, dict):
        return ShadowBookEquityRead(error="shadow_book positions 블록이 JSON object 가 아니다.")
    parsed_positions: list[tuple[str, float | None, float, int]] = []
    unmarked = 0
    for key, record in (positions or {}).items():
        parsed = _parse_position_mark(record)
        if parsed is None:
            return ShadowBookEquityRead(
                error=f"shadow_book 포지션 레코드 판독 불가(key={key!r}) — 자본 합계를 낼 수 없다."
            )
        parsed_positions.append(parsed)
        if parsed[1] is None:
            unmarked += 1
    return ShadowBookEquityRead(
        realized_net_total_krw=realized,
        positions=tuple(parsed_positions),
        unmarked_position_count=unmarked,
        mark_asof=_file_mtime_utc(path),
    )


def _parse_position_mark(record: Any) -> tuple[str, float | None, float, int] | None:
    """book 의 포지션 1건 → (심볼, 마크, 진입가, 잔량). 하나라도 유효하지 않으면 None(= 판독 불가).

    필드 이름은 ``shadow_lifecycle._serialize_position`` 산출 계약(``position.symbol``·
    ``position.entry_price``·``position.qty_open``) + 레코드 레벨 ``last_seen_price``(매 priced 틱
    갱신·D7 영속). 심볼이 없으면 그 보유가 무엇인지 모르는 것이므로 다른 결손과 같이 판독 불가다.
    """
    if not isinstance(record, dict):
        return None
    position = record.get("position")
    if not isinstance(position, dict):
        return None
    symbol = position.get("symbol")
    if not isinstance(symbol, str) or not symbol.strip():
        return None
    entry = _finite(position.get("entry_price"))
    qty = position.get("qty_open")
    if entry is None or entry <= 0.0:
        return None
    if isinstance(qty, bool) or not isinstance(qty, int) or qty < 0:
        return None
    last_seen = _finite(record.get("last_seen_price"))
    return (
        symbol,
        last_seen if last_seen is not None and last_seen > 0.0 else None,
        entry,
        qty,
    )


def _file_mtime_utc(path: Path) -> str | None:
    try:
        return datetime.fromtimestamp(path.stat().st_mtime, tz=UTC).isoformat()
    except OSError:
        return None


# ══════════════════════════════════════════════════════════════════════════════════════
# 1-b. 실현 누적 정합 센서 (book 증분 누적기 ↔ 청산 저널 = 진실)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class JournalRealizedTotal:
    """청산 저널에서 낸 실현 net 합계. ``error`` 가 있으면 합계는 없다(0 아님)."""

    total_net_krw: float | None
    closed_count: int = 0
    net_missing_count: int = 0     # net 결손 청산 수(book 은 그때 gross 를 누적 → 직접 비교 불가)
    error: str | None = None


@dataclass(frozen=True)
class RealizedReconcile:
    """book 스칼라 ↔ 저널 합계 대조 결과. **판정이지 수정이 아니다**(값은 손대지 않는다)."""

    status: str                                  # RECONCILE_MATCH / _GAP / _UNKNOWN
    book_realized_net_krw: float | None = None
    journal_realized_net_krw: float | None = None
    gap_krw: float | None = None                 # book - 저널(음수 = book 과소계상)
    closed_count: int = 0
    net_missing_count: int = 0
    note: str | None = None                      # MATCH 는 None(조용) · 나머지는 사유

    @property
    def diverged(self) -> bool:
        return self.status == RECONCILE_GAP


# 저널 합계 캐시 — 표면 export 데몬이 이 센서를 10~60초마다 부르는데 저널 전 파티션 파싱은
# 표본이 쌓일수록 무거워진다. 파티션 (경로·크기·mtime_ns) 지문이 그대로면 재파싱을 건너뛴다
# (지문 산출 = stat 몇 번 = 0.3ms 수준, 파싱 = 수십 ms). append 는 크기를 반드시 바꾸므로
# mtime 해상도와 무관하게 감지된다. 키는 파티션 디렉토리이고, 서로 다른 디렉토리가 몇 개
# 이상 쌓이면 통째로 비운다(테스트가 tmp 디렉토리를 계속 만들어도 무한 성장 없음).
_JOURNAL_TOTAL_CACHE_MAX = 4
_journal_total_cache: dict[str, tuple[tuple[tuple[str, int, int], ...], JournalRealizedTotal]] = {}


def clear_journal_total_cache() -> None:
    """저널 합계 캐시 비우기(테스트·1회용 수리 스크립트가 적용 전후를 강제로 재판독할 때)."""
    _journal_total_cache.clear()


def _partition_fingerprint(paths: list[Path]) -> tuple[tuple[str, int, int], ...] | None:
    """(경로, 크기, mtime_ns) 지문. 한 파일이라도 stat 실패면 None = 캐시 사용 금지(재파싱)."""
    out: list[tuple[str, int, int]] = []
    for path in paths:
        try:
            stat = path.stat()
        except OSError:
            return None
        out.append((str(path), stat.st_size, stat.st_mtime_ns))
    return tuple(out)


def journal_realized_net_total(ledger_dir: str | Path) -> JournalRealizedTotal:
    """청산 저널(``<파티션>/trade_events*.jsonl``) → 실현 net 합계. never raises.

    이것이 실현 누적의 **진실 기준**이다 — 청산마다 append 된 append-only 사실의 합이라
    프로세스 재시작·누적기 도입 시점과 무관하다(반면 book 스칼라는 증분이라 그 이전을 잃는다).

    로더·손익 접근자는 ``shadow_trade_summary`` SSOT 재사용(대시보드 성과 reader·레이스 보드 봇
    곡선과 **같은 파서·같은 net 규약**). CORRECTION 무효화는 그 아래 ``closed_trade_builder`` 의
    supersede 규칙이 처리한다(정정된 청산은 합계에 들어가지 않는다).

    판정 불가로 두는 경우(0·일치로 강등 금지):
      · 저널 파티션이 하나도 없다 = 아직 아무것도 기록 안 됐거나 다른 디렉토리를 보고 있다.
      · 압축(.gz) 파티션이 있다 — raw-only reader 는 그걸 못 읽어(retention 이 90일 뒤 압축)
        합계가 구조적으로 미달한다. 이 상태에서 대조하면 **없는 결손을 지어낸다**.
      · net 결손 청산이 섞여 있다 — book 누적기는 net 이 없으면 gross 를 더하므로(``_accrue_realized``)
        두 합계가 애초에 같은 자가 아니다.
    """
    ledger = Path(ledger_dir)
    archived = _compressed_partition_count(ledger)
    if archived:
        return JournalRealizedTotal(
            None,
            error=(
                f"압축된 청산 저널 파티션 {archived}개 — raw-only reader 범위 밖이라 저널 합계가 "
                "구조적으로 미달한다(정합 판정 보류)."
            ),
        )
    try:
        paths = trade_event_partition_paths(ledger)
    except OSError as exc:      # 디렉토리 조회 자체가 막혔다 = 판정 불가(기록 경로를 죽이지 않는다)
        return JournalRealizedTotal(
            None, error=f"청산 저널 디렉토리 조회 실패({type(exc).__name__}) — 정합 판정 불가."
        )
    if not paths:
        return JournalRealizedTotal(None, error=f"청산 저널 파티션 부재({ledger}) — 정합 판정 불가.")

    fingerprint = _partition_fingerprint(paths)
    key = str(ledger)
    cached = _journal_total_cache.get(key)
    if fingerprint is not None and cached is not None and cached[0] == fingerprint:
        return cached[1]

    try:
        trades = load_shadow_closed_trades(ledger)
    except (OSError, ValueError) as exc:
        return JournalRealizedTotal(
            None, error=f"청산 저널 읽기 실패({type(exc).__name__}) — 정합 판정 불가."
        )
    closed = [t for t in trades if t.status is TradeStatus.CLOSED and t.outcome is not None]
    nets = [net_pnl(t) for t in closed]
    total = JournalRealizedTotal(
        total_net_krw=math.fsum(v for v in nets if v is not None),
        closed_count=len(closed),
        net_missing_count=sum(1 for v in nets if v is None),
    )
    if fingerprint is not None:
        if len(_journal_total_cache) >= _JOURNAL_TOTAL_CACHE_MAX:
            _journal_total_cache.clear()
        _journal_total_cache[key] = (fingerprint, total)
    return total


def _compressed_partition_count(ledger: Path) -> int:
    """아카이브(.gz)된 청산 저널 파티션 수 — raw-only span 이 못 읽는 몫."""
    try:
        return sum(1 for _ in ledger.glob(f"{TRADE_EVENTS_STEM}*.jsonl.gz"))
    except OSError:
        return 0


def reconcile_realized_totals(
    book_path: str | Path,
    ledger_dir: str | Path | None = None,
    *,
    tolerance_krw: float = DEFAULT_RECONCILE_TOLERANCE_KRW,
) -> RealizedReconcile:
    """ShadowBook 실현 누적 ↔ 청산 저널 net 합계 대조. never raises.

    ``ledger_dir`` 미지정 = ``book_path`` 의 디렉토리. 둘은 같은 mode 파티션 산출물이다 —
    writer 가 book 을 ``<log_dir>/shadow_book.json``(``shadow_lifecycle.py:862``)에, 저널을
    ``<log_dir>/trade_events-*.jsonl``(같은 ``self._log_dir``, ``:3034``)에 쓴다.
    """
    book = read_shadow_book_equity(book_path)
    if book.error is not None:
        return RealizedReconcile(RECONCILE_UNKNOWN, note=book.error)
    return _reconcile_realized(
        book.realized_net_total_krw,
        ledger_dir if ledger_dir is not None else Path(book_path).parent,
        tolerance_krw=tolerance_krw,
    )


def _reconcile_realized(
    book_realized_net_krw: float | None,
    ledger_dir: str | Path,
    *,
    tolerance_krw: float,
) -> RealizedReconcile:
    """이미 판독한 book 스칼라를 저널과 대조(book 재판독 0 — 기록 경로가 쓰는 내부 진입점)."""
    if book_realized_net_krw is None:
        return RealizedReconcile(
            RECONCILE_UNKNOWN, note="ShadowBook 실현 누적 결손 — 정합 판정 불가."
        )
    journal = journal_realized_net_total(ledger_dir)
    common = {
        "book_realized_net_krw": round(book_realized_net_krw, 4),
        "closed_count": journal.closed_count,
        "net_missing_count": journal.net_missing_count,
    }
    if journal.error is not None or journal.total_net_krw is None:
        return RealizedReconcile(RECONCILE_UNKNOWN, note=journal.error, **common)
    if journal.net_missing_count:
        return RealizedReconcile(
            RECONCILE_UNKNOWN,
            journal_realized_net_krw=round(journal.total_net_krw, 4),
            note=(
                f"청산 {journal.closed_count}건 중 {journal.net_missing_count}건에 net 결손 — "
                "book 은 그 경우 gross 를 누적하므로 두 합계를 같은 자로 비교할 수 없다."
            ),
            **common,
        )
    gap = book_realized_net_krw - journal.total_net_krw
    if abs(gap) <= tolerance_krw:
        return RealizedReconcile(
            RECONCILE_MATCH,
            journal_realized_net_krw=round(journal.total_net_krw, 4),
            gap_krw=round(gap, 4),
            **common,
        )
    return RealizedReconcile(
        RECONCILE_GAP,
        journal_realized_net_krw=round(journal.total_net_krw, 4),
        gap_krw=round(gap, 4),
        note=(
            f"ShadowBook 실현 누적이 청산 저널 합계와 {gap:+,.4f}원 어긋난다"
            f"(저널 청산 {journal.closed_count}건 기준) — 자본곡선의 실현 축이 그만큼 틀어져 있다. "
            "수리 = 러너 정지 후 scripts/ops/repair_shadow_book_realized.py"
        ),
        **common,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 한 시점의 equity 조립
# ══════════════════════════════════════════════════════════════════════════════════════

def build_equity_point(
    book: ShadowBookEquityRead,
    *,
    equity_base_krw: float,
    mode: str,
    now: datetime,
    reconcile: RealizedReconcile | None = None,
    core_book: CoreBook | None = None,
    core_marks: Mapping[str, float] | None = None,
) -> EquityPoint:
    """판독된 book(+ core 원장) + 명목자본 → 한 시점의 시가평가 자본 행.

    satellite 미실현은 ``portfolio_gates.unrealized_mark_krw``(진입 게이트·live MTM 과 같은 함수)를
    그대로 쓰고, 보유 가치는 ``취득가 합 + 미실현`` 으로 낸다 — 이 항등식 덕에 마크 없는 보유는
    자동으로 취득가에 머문다(gross 노출 게이트의 ``last_seen→entry`` 폴백과 같은 값).

    ``core_book``(KP-3d)이 주어지면 core 보유를 **같은 규약으로** 평가해 합산한다(모듈 docstring
    §core 편입). core 마크 해소 사다리 = ``core_marks[symbol]`` → 같은 종목의 satellite
    ``last_seen_price`` → 취득원가. ``core_marks`` 는 호출자가 라이브 마크맵
    (``core_book.read_live_marks``)에서 신선한 것만 골라 넣는다 — 이 함수는 나이를 판정하지 않는다
    (판정 SSOT 를 두 곳에 두지 않는다).

    ``reconcile`` 은 진단으로만 실린다 — 어긋남이 있어도 equity 를 그 값으로 **보정하지 않는다**.
    조용히 맞추면 원장이 "언제부터 얼마나 틀렸는지"를 잃고, 화면은 아무 일도 없던 것처럼 보인다.
    """
    _require_aware(now, "build_equity_point(now=...)")
    if book.realized_net_total_krw is None:
        raise ValueError("build_equity_point requires a parsed shadow book (realized total missing)")
    marks = book.marks
    sat_unrealized = unrealized_mark_krw(marks)
    sat_cost_basis = math.fsum(entry * qty for _mark, entry, qty in marks)
    sat_values = _satellite_values(book.positions)

    core_values, core_cost_basis, core_unmarked = core_holdings_value_by_symbol(
        core_book, _core_mark_source(book, core_marks)
    )
    core_value_total = math.fsum(core_values.values())
    core_unrealized = core_value_total - core_cost_basis
    core_realized = core_book.realized_net_krw if core_book is not None else 0.0

    unrealized = sat_unrealized + core_unrealized
    cost_basis = sat_cost_basis + core_cost_basis
    open_value = cost_basis + unrealized
    equity = equity_base_krw + book.realized_net_total_krw + core_realized + unrealized
    return EquityPoint(
        date=market_trading_date("KR", now),
        mode=mode,
        basis=BASIS_MARK_TO_MARKET_EQUITY,
        equity_krw=round(equity, 4),
        equity_base_krw=round(equity_base_krw, 4),
        realized_net_total_krw=round(book.realized_net_total_krw, 4),
        open_positions_value_krw=round(open_value, 4),
        unrealized_pnl_krw=round(unrealized, 4),
        cost_basis_krw=round(cost_basis, 4),
        position_count=len(book.positions) + (
            len(core_book.holdings) if core_book is not None else 0
        ),
        unmarked_position_count=book.unmarked_position_count + core_unmarked,
        mark_asof=book.mark_asof,
        intraday=is_intraday_record(now),
        recorded_at_utc=now.astimezone(UTC).isoformat(),
        realized_reconcile_status=reconcile.status if reconcile is not None else None,
        realized_reconcile_gap_krw=reconcile.gap_krw if reconcile is not None else None,
        reconcile_note=reconcile.note if reconcile is not None else None,
        position_weights=_position_weights(
            merge_position_values(sat_values, core_values).total, equity
        ),
        core_positions_value_krw=round(core_value_total, 4),
        core_cost_basis_krw=round(core_cost_basis, 4),
        core_unrealized_pnl_krw=round(core_unrealized, 4),
        core_realized_net_krw=round(core_realized, 4),
        core_position_count=len(core_book.holdings) if core_book is not None else 0,
        core_unmarked_position_count=core_unmarked,
        core_read_status=CORE_READ_PRESENT if core_book is not None else CORE_READ_ABSENT,
    )


def _core_mark_source(
    book: ShadowBookEquityRead, core_marks: Mapping[str, float] | None
) -> dict[str, float]:
    """**core 몫** 평가에 쓸 마크맵 = 호출자 주입 마크 위에 satellite ``last_seen_price`` 폴백.

    주입 마크가 우선인 이유 = 그것이 라이브 마크맵의 신선도 판정을 통과한 값이기 때문이다
    (book 의 ``last_seen`` 은 나이 정보가 없다).

    ⚠️ **정직 한계(같은 종목의 이중 가격)**: 이 우선순위는 **core 몫에만** 적용된다. 같은 종목의
    satellite 몫은 여전히 ``portfolio_gates.unrealized_mark_krw``/``_satellite_values`` 가 book 의
    ``last_seen_price`` 로 평가하므로, 주입 마크가 book 보다 새로우면 한 종목의 두 몫이 서로 다른
    가격으로 평가된다(합계는 그만큼 혼합 기준). satellite 평가를 여기서 갈아끼우지 않는 이유는 그것이
    진입 게이트·live MTM 과 **같은 함수**여서(모듈 docstring) 이 producer 가 바꾸면 게이트와 회계가
    갈라지기 때문이다 — 마크 갱신 주기(관리 틱)가 이 기록 주기보다 촘촘해 실무상 차이는 작지만,
    "작다"와 "없다"는 다르므로 여기 적어 둔다.
    """
    source: dict[str, float] = {}
    for symbol, mark, _entry, _qty in book.positions:
        if mark is not None and math.isfinite(mark) and mark > 0.0:
            source[symbol] = mark
    for symbol, price in (core_marks or {}).items():
        value = _finite(price)
        if value is not None and value > 0.0:
            source[str(symbol)] = value
    return source


def _satellite_values(
    positions: tuple[tuple[str, float | None, float, int], ...],
) -> dict[str, float]:
    """satellite 보유 → ``{symbol: 평가액}``(같은 종목의 복수 sleeve 포지션은 합산).

    보유 1건의 가치 = ``(마크 있으면 마크, 없으면 취득가) × 잔량`` — :func:`build_equity_point` 의
    ``open_positions_value_krw`` 와 **같은 폴백**이라 Σ 가치 = 취득가 합 + 미실현 항등식이 성립한다
    (새 평가 규약을 만들지 않는다).
    """
    values: dict[str, list[float]] = {}
    for symbol, mark, entry, qty in positions:
        values.setdefault(symbol, []).append((mark if mark is not None else entry) * qty)
    return {symbol: math.fsum(amounts) for symbol, amounts in values.items()}


def _position_weights(
    values_by_symbol: Mapping[str, float], equity_krw: float
) -> tuple[tuple[str, float, float], ...]:
    """종목별 평가액 → ``(symbol, value_krw, weight_frac)`` (심볼 오름차순).

    입력은 satellite + core 를 :func:`~trade.shared.contracts.core_book.merge_position_values` 로 이미
    합친 보유맵이다(포트폴리오 비중은 종목 단위이고 목표비중 원장도 종목을 키로 쓴다 — 드리프트가
    같은 키로 대조된다). 값과 비중은 각자 반올림돼 저장되므로 합계가 마지막 자리에서 최대
    종목수 × 0.00005 원만큼 어긋날 수 있다(항등식은 반올림 전 값에서 정확).

    자본이 0 이하면 비중이 정의되지 않으므로 빈 tuple 을 돌려준다(0 으로 채우지 않는다).
    """
    if not math.isfinite(equity_krw) or equity_krw <= 0.0:
        return ()
    return tuple(
        (symbol, round(value, 4), round(value / equity_krw, 8))
        for symbol, value in sorted(values_by_symbol.items())
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 원장 read / write (일자 키 · 중복 행 구조적 불가)
# ══════════════════════════════════════════════════════════════════════════════════════

# 회계 항등식 허용오차(원). 행 값이 4자리로 반올림돼 저장되므로 그 잡음(항목 5개 × 5e-5)보다
# 두 자리 위, 의미 있는 회계 오차(원 단위)보다는 두 자리 아래.
_IDENTITY_TOLERANCE_KRW = 0.01

_CURVE_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


def _identity_holds(point: EquityPoint) -> bool:
    """``기초 + 실현(sat) + 실현(core) + 미실현 = 자본`` 인가.

    core 도입 전 행은 core 축이 0 이라 같은 식이 그대로 성립한다(하위호환).
    """
    expected = (
        point.equity_base_krw
        + point.realized_net_total_krw
        + point.core_realized_net_krw
        + point.unrealized_pnl_krw
    )
    return abs(expected - point.equity_krw) <= _IDENTITY_TOLERANCE_KRW


def load_equity_curve(curve_path: str | Path, *, mode: str | None = None) -> EquityCurveLedger:
    """원장 파일 → 날짜 오름차순 행. never raises.

    · 부재 → 빈 원장(정상 — 첫 기록 전).
    · 손상/스키마 불일치 → ``error``(rows 비움). 부분 파싱으로 반쪽 곡선을 만들지 않는다.
    · 행 하나가 깨졌으면 그 행만 skip 하고 ``malformed`` 로 센다(전체를 죽이지 않되 숨기지도 않는다).

    행 단위 **malformed 판정 3종 추가**(적대검수):
      ① 날짜 형식이 ``YYYY-MM-DD`` 가 아니다(키와 값이 같아도 형식이 깨지면 정렬·월 귀속이 무너진다).
      ② ``mode`` 인자를 주었는데 행의 mode 가 다르다 — 다른 파티션의 자본을 한 곡선에 섞으면 그
         곡선은 아무 계좌도 표현하지 않는다.
      ③ **회계 항등식 위반** — ``기초 + 실현 + core 실현 + 미실현 ≠ 자본``. 이 행은 자기모순이고,
         그 위에서 낸 수익률·낙폭·회전율 분모가 전부 틀린다. 조용히 수용하면 화면이 그 값을 사실로
         말한다(원칙 D).
    ``basis`` 는 파일 헤더에서 검증한다(행마다 다를 수 없는 값).
    """
    path = Path(curve_path)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return EquityCurveLedger(rows=())
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return EquityCurveLedger(rows=(), error=f"자본곡선 원장 손상/판독 불가({path}).")
    schema = raw.get("schema")
    if schema is not None and schema != EQUITY_CURVE_SCHEMA:
        return EquityCurveLedger(
            rows=(), error=f"자본곡선 원장 schema 불일치({path}): {schema!r}",
        )
    basis = raw.get("basis")
    if basis is not None and basis != BASIS_MARK_TO_MARKET_EQUITY:
        return EquityCurveLedger(
            rows=(), error=f"자본곡선 원장 basis 불일치({path}): {basis!r}",
        )
    if mode is not None and raw.get("mode") not in (None, mode):
        return EquityCurveLedger(
            rows=(),
            error=(
                f"자본곡선 원장의 mode 가 파티션과 다르다({path}): "
                f"파일={raw.get('mode')!r} 요청={mode!r}"
            ),
        )
    days = raw.get("days")
    if not isinstance(days, dict):
        return EquityCurveLedger(rows=(), error=f"자본곡선 원장에 days 블록이 없다({path}).")
    rows: list[EquityPoint] = []
    malformed = 0
    for key, row in days.items():
        point = EquityPoint.from_dict(row)
        if point is None or point.date != key:
            malformed += 1
            continue
        if _CURVE_DATE_RE.fullmatch(point.date) is None:
            malformed += 1
            continue
        if mode is not None and point.mode and point.mode != mode:
            malformed += 1
            continue
        if not _identity_holds(point):
            malformed += 1
            continue
        rows.append(point)
    rows.sort(key=lambda p: p.date)
    return EquityCurveLedger(rows=tuple(rows), malformed=malformed)


def write_equity_curve(curve_path: str | Path, rows: tuple[EquityPoint, ...], *, mode: str) -> None:
    """원장 전체를 atomic 저장(일자 키 → 행). 같은 날짜가 둘일 수 없는 구조.

    ⚠️ 이 함수는 **전 행을 다시 쓴다** — read→merge→write 사이에 다른 writer 가 끼면 그 쪽 행이
    사라진다. 러너와 1회용 수리 스크립트가 둘 다 이 경로를 쓰므로 :func:`equity_curve_write_lock`
    으로 그 구간을 감싼다(호출자가 read 부터 감싸야 실효가 있다 — :func:`record_equity_point` 참조).
    """
    write_json(Path(curve_path), {
        "schema": EQUITY_CURVE_SCHEMA,
        "mode": mode,
        "basis": BASIS_MARK_TO_MARKET_EQUITY,
        # 가장 마지막 **기록 시각**(날짜 순서가 아니라 기록 순서 — 과거 날짜 행을 나중에 갱신해도 정확).
        "updated_at_utc": max((p.recorded_at_utc for p in rows), default=None),
        "days": {p.date: p.to_dict() for p in sorted(rows, key=lambda r: r.date)},
    })


@contextmanager
def equity_curve_write_lock(curve_path: str | Path) -> Iterator[None]:
    """자본곡선 read→merge→write 임계구역(mode 별 파일 단위 advisory ``flock``).

    ``portfolio_ledger.journal_write_lock`` 과 같은 규약이다(락 실패 = 경고 후 진행 — 락은 손상 확률
    축소 장치이지 계약의 전제가 아니다). 저널과 달리 이 파일은 **전량 재작성**이라 겹치면 줄이
    깨지는 게 아니라 **하루치 행이 통째로 사라진다** — 그래서 append 보다 오히려 락이 더 필요하다.
    """
    path = Path(curve_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    lock_path = path.with_suffix(path.suffix + ".lock")
    handle = None
    try:
        handle = lock_path.open("a", encoding="utf-8")
        if not try_lock_exclusive(handle, nonblocking=False):
            raise OSError("equity curve lock not acquired")
    except OSError as exc:
        log.warning(
            "equity_curve_lock_unavailable",
            extra={"path": str(lock_path), "error": f"{type(exc).__name__}: {exc}"},
        )
        if handle is not None:
            with contextlib.suppress(OSError):
                handle.close()
            handle = None
    try:
        yield
    finally:
        if handle is not None:
            with contextlib.suppress(OSError):
                unlock(handle)
            with contextlib.suppress(OSError):
                handle.close()


def record_equity_point(
    *,
    book_path: str | Path,
    curve_path: str | Path,
    mode: str,
    equity_base_krw: float | None,
    now: datetime,
    ledger_dir: str | Path | None = None,
    min_interval_sec: float = DEFAULT_MIN_RECORD_INTERVAL_SEC,
    core_book: CoreBook | None = None,
    core_marks: Mapping[str, float] | None = None,
    core_blocked_reason: str | None = None,
) -> RecordResult:
    """현재 ShadowBook(+ core 원장) 상태로 오늘 행을 기록(있으면 갱신). 소스가 부족하면 쓰지 않고 사유를 낸다.

    호출 계약: ``equity_base_krw`` 는 shadow 사이징 SSOT 에서 온 명목자본(없으면 None → SKIPPED).
    ``now`` 는 tz-aware. 원장 손상 시에는 **덮어쓰지 않는다**(과거 유실 방지).

    ``ledger_dir`` = 청산 저널 파티션(정합 센서 입력). 미지정이면 ``book_path`` 의 디렉토리 —
    writer 가 book 과 저널을 같은 파티션 ``log_dir`` 에 쓰므로(``shadow_lifecycle.py:862``·``:3034``)
    호출부를 고치지 않아도 센서가 실제 원장을 본다. 센서는 **판정만** 하고 값은 손대지 않는다.

    ``core_book``/``core_marks``(KP-3d)는 호출자가 **판독해서 주입**한다 — 이 함수가 core 원장을
    직접 읽지 않는 이유는 ①경로 해석을 호출자가 이미 갖고 있고 ②같은 틱에서 집행기가 읽은 것을 두 번
    읽지 않기 위해서다. ``core_book=None`` = core 원장 **파일 부재**(첫 체결 전 = 정상, core 축 0 이
    사실이다 → ``core_read_status=ABSENT``).

    ``core_blocked_reason`` = core 상태를 **모르는** 경우(손상·저널 판독 불가·저널 역방향 불일치)의
    사유. 주어지면 행을 **쓰지 않고** SKIPPED 를 낸다 — satellite 손상(``read_shadow_book_equity``
    error)과 **대칭**이다. core 를 못 읽었는데 0 으로 기록하면 그 순간 자본이 core 보유가치만큼
    조용히 과소계상되고(원칙 D), 다음 세션은 그 행을 사실로 믿는다.
    """
    path = Path(curve_path)
    _require_aware(now, "record_equity_point(now=...)")
    base = _finite(equity_base_krw)
    if base is None or base <= 0.0:
        return RecordResult(
            status=STATUS_SKIPPED, path=path,
            reason="명목자본(shadow 사이징 SSOT) 미확보 — 자본곡선 행을 만들지 않는다.",
        )
    if core_blocked_reason is not None:
        # satellite 손상과 **대칭**: 보유 하나의 가치를 모르면 그 시점 자본을 모르는 것이다.
        return RecordResult(
            status=STATUS_SKIPPED, path=path,
            reason=(
                f"{core_blocked_reason} core 보유를 모르는 채 자본 행을 쓰면 그만큼 조용히 "
                "과소계상된다 — 행을 만들지 않는다."
            ),
        )
    book = read_shadow_book_equity(book_path)
    if book.error is not None:
        return RecordResult(status=STATUS_SKIPPED, reason=book.error, path=path)

    reconcile = _reconcile_realized(
        book.realized_net_total_krw,
        ledger_dir if ledger_dir is not None else Path(book_path).parent,
        tolerance_krw=DEFAULT_RECONCILE_TOLERANCE_KRW,
    )
    point = build_equity_point(
        book, equity_base_krw=base, mode=mode, now=now, reconcile=reconcile,
        core_book=core_book, core_marks=core_marks,
    )
    # 🔴 read→merge→write 를 **한 임계구역**으로 묶는다. 이 함수는 전 행을 다시 쓰므로, 다른
    # writer(1회용 수리 스크립트)가 그 사이에 끼면 한쪽의 하루치 행이 통째로 사라진다.
    with equity_curve_write_lock(path):
        return _record_locked(
            path=path, point=point, reconcile=reconcile, mode=mode, now=now,
            min_interval_sec=min_interval_sec,
        )


def _record_locked(
    *,
    path: Path,
    point: EquityPoint,
    reconcile: RealizedReconcile,
    mode: str,
    now: datetime,
    min_interval_sec: float,
) -> RecordResult:
    """임계구역 안의 read→merge→write(락은 호출자가 잡는다)."""
    ledger = load_equity_curve(path, mode=mode)
    if ledger.error is not None:
        return RecordResult(
            status=STATUS_SKIPPED, path=path, point=point, reconcile=reconcile,
            reason=f"{ledger.error} 새 행으로 덮어쓰지 않는다(과거 유실 방지) — 수리 후 재기록.",
        )
    if ledger.malformed:
        # write_equity_curve 는 **로드된 행만** 다시 쓴다 = 판독 불가로 skip 된 행은 그 순간
        # 파일에서 영구 삭제된다. 손상 원장을 덮지 않는 규율과 같은 이유로 여기서 멈춘다 —
        # 한 행이 안 읽힌다고 그 날의 자본 기록을 지워버릴 권한은 이 producer 에 없다.
        return RecordResult(
            status=STATUS_SKIPPED, path=path, point=point, reconcile=reconcile,
            reason=(
                f"자본곡선 원장에 판독 불가 행 {ledger.malformed}개({path}) — 재작성하면 그 행이 "
                "영구 삭제되므로 쓰지 않는다. 손상 행 수리 후 재기록."
            ),
        )

    existing = {p.date: p for p in ledger.rows}
    previous = existing.get(point.date)
    if previous is not None:
        if previous.same_values(point):
            return RecordResult(
                status=STATUS_UNCHANGED, point=previous, path=path, reconcile=reconcile,
                reason="같은 날짜 기록과 값이 동일 — 원장 write 생략.",
            )
        age = _seconds_since(previous.recorded_at_utc, now)
        if age is not None and age < min_interval_sec:
            return RecordResult(
                status=STATUS_THROTTLED, point=previous, path=path, reconcile=reconcile,
                reason=f"최소 기록 간격 {min_interval_sec:.0f}s 미도달({age:.0f}s 경과).",
            )
    existing[point.date] = point
    write_equity_curve(path, tuple(existing.values()), mode=mode)
    if reconcile.diverged:
        # 기록되는 행마다(=스로틀된 빈도로) 한 줄 — 원장에도 남지만 러너 로그에서도 보여야 한다.
        log.warning(
            "equity_curve_realized_gap",
            extra={
                "date": point.date, "mode": mode,
                "gap_krw": reconcile.gap_krw,
                "book_realized_krw": reconcile.book_realized_net_krw,
                "journal_realized_krw": reconcile.journal_realized_net_krw,
                "closed_count": reconcile.closed_count,
            },
        )
    log.info(
        "equity_curve_recorded",
        extra={
            "date": point.date, "mode": mode, "equity_krw": point.equity_krw,
            "position_count": point.position_count, "intraday": point.intraday,
            "core_position_count": point.core_position_count,
            "core_positions_value_krw": point.core_positions_value_krw,
            "updated": previous is not None,
        },
    )
    return RecordResult(status=STATUS_WRITTEN, point=point, path=path, reconcile=reconcile)


def _seconds_since(iso_ts: str, now: datetime) -> float | None:
    """``iso_ts`` 이후 경과 초. 파싱 불가/미래면 None(스로틀을 걸지 않는다 = 기록 우선)."""
    try:
        stamp = datetime.fromisoformat(iso_ts)
    except (TypeError, ValueError):
        return None
    if stamp.tzinfo is None:
        return None
    delta = (now - stamp).total_seconds()
    return delta if delta >= 0.0 else None


__all__ = [
    "BASIS_MARK_TO_MARKET_EQUITY",
    "CORE_READ_ABSENT",
    "CORE_READ_PRESENT",
    "DEFAULT_MIN_RECORD_INTERVAL_SEC",
    "DEFAULT_RECONCILE_TOLERANCE_KRW",
    "EQUITY_CURVE_SCHEMA",
    "RECONCILE_GAP",
    "RECONCILE_MATCH",
    "RECONCILE_UNKNOWN",
    "STATUS_SKIPPED",
    "STATUS_THROTTLED",
    "STATUS_UNCHANGED",
    "STATUS_WRITTEN",
    "EquityCurveLedger",
    "EquityPoint",
    "JournalRealizedTotal",
    "RealizedReconcile",
    "RecordResult",
    "ShadowBookEquityRead",
    "build_equity_point",
    "clear_journal_total_cache",
    "equity_curve_write_lock",
    "is_intraday_record",
    "journal_realized_net_total",
    "load_equity_curve",
    "read_shadow_book_equity",
    "reconcile_realized_totals",
    "record_equity_point",
    "write_equity_curve",
]
