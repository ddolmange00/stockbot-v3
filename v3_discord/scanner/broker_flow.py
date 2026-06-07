"""거래원(회원사) 외국계 순매수 우위 시그널 — foreign accumulation (soft scout).

V2 포팅: `pipeline/scanners/kr_broker_foreign_top.py` (R39.7). V2 thesis =
종목의 거래원 top-5 매수측에 외국계 증권사 ≥2 개 + 외국계 매수 우위(buy > sell) =
외국계 창구 순매수 우위. 학술: Choi-Lee-Lee (2008) "Foreign Brokers and Stock
Returns in Korea" — 외국계 브로커 매수 우위 종목 향후 1~4주 alpha 양(+) 입증.

V2 게이트(원본): foreign broker count ≥ 2 · foreign buy > foreign sell · 당일 양봉 ·
regime BULL. 이 모듈은 **거래원 절반만** 측정한다 — 양봉(가격강세)은 상위 scout 가
OHLCV 와 합성하고 regime 은 별도 신호. 여기서는 회원사 스냅샷만 받아 외국계 우위를 측정.

V3 규율(설계서 §0):
- **soft 신호만**(hard gate 금지). 채택 판단은 L5 family score + trader activation.
- 임계값은 calibration 대상이라 config(`BrokerFlowParams`)로 분리 — 매직넘버를 코드에
  박지 않는다(V2 _MIN_FOREIGN_COUNT=2 는 출발점, reject_tracker 효용 측정으로 보정).
- honest-None: 데이터 부재(스냅샷 None/빈)·net/ratio 계산 불가 → None(날조 금지).

데이터소스 무관: BrokerMemberSnapshot 을 받는 순수 함수. 라이브 어댑터(KIS inquire-member,
TR FHKST01010600)는 kis_broker_provider.py. KIS 응답은 한 시점 스냅샷(분봉처럼 시계열 아님).
"""
from __future__ import annotations

import math
from dataclasses import dataclass


@dataclass(frozen=True)
class BrokerMember:
    """거래원(회원사) 한 곳의 매수/매도 수량 + 외국계 여부.

    is_foreign: KIS glob_yn 플래그(verified) 또는 회원사명 키워드 매칭으로 어댑터가 판정.
    buy_qty / sell_qty: 해당 회원사 매수/매도 수량(주). 부호 양수, 비유한 → 0 취급.
    """

    name: str
    buy_qty: float = 0.0
    sell_qty: float = 0.0
    is_foreign: bool = False


@dataclass(frozen=True)
class BrokerMemberSnapshot:
    """한 종목의 거래원 스냅샷 + 외국계 집계(verified glob_* 필드 기반, 있으면).

    members: 거래원 top-N 목록(매수·매도 합쳐서, 외국계 플래그 포함).
    foreign_net_qty / foreign_buy_qty / foreign_sell_qty: KIS verified glob_ntby_qty /
      glob_total_shnu_qty / glob_total_seln_qty (외국계 순매수/총매수/총매도 수량). 어댑터가
      verified 필드로 채우면 members 키워드 합산보다 우선(더 권위 있는 1차 집계). None=미제공.
    """

    members: tuple[BrokerMember, ...] = ()
    foreign_net_qty: float | None = None
    foreign_buy_qty: float | None = None
    foreign_sell_qty: float | None = None


@dataclass(frozen=True)
class BrokerFlowParams:
    """거래원 외국계 우위 임계값 — V2 출발점, calibration 대상(설계 §6.7).

    min_foreign_count: 외국계 매수 회원사 수가 이 값 이상이면 count 조건 충족.
                       V2 _MIN_FOREIGN_COUNT=2.
    """

    min_foreign_count: int = 2  # V2 _MIN_FOREIGN_COUNT

    def __post_init__(self) -> None:
        if self.min_foreign_count < 1:
            raise ValueError(
                f"min_foreign_count must be >= 1, got {self.min_foreign_count}"
            )


@dataclass(frozen=True)
class BrokerFlowSignal:
    """거래원 외국계 우위 측정 결과 — 순수 측정값(채택 판단·가격 결합 없음).

    foreign_broker_count: 매수측(buy_qty>0) 외국계 회원사 수.
    foreign_net_qty: 외국계 순매수 수량(verified glob_ntby_qty 우선, 없으면 members 합산).
                     None=둘 다 산출 불가.
    foreign_buy_qty / foreign_sell_qty: 외국계 총매수/총매도(verified glob 우선, 없으면 합산).
    buy_dominance_ratio: foreign_buy / max(foreign_sell, 1). 분모 0 가드. 산출불가 → None.
    net_buy_dominant: foreign_net_qty > 0 (순매수 우위, V2 'foreign buy > foreign sell').
    qualifies: count >= params.min_foreign_count AND net_buy_dominant (soft 태그용, **gate 아님**).
    """

    foreign_broker_count: int
    foreign_net_qty: float | None
    foreign_buy_qty: float | None
    foreign_sell_qty: float | None
    buy_dominance_ratio: float | None
    net_buy_dominant: bool
    qualifies: bool


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def _q(value: float) -> float:
    """비유한 → 0 (데이터 갭이 우위 판정을 조용히 왜곡하지 않게, 보수적)."""
    return float(value) if _finite(value) else 0.0


def compute_broker_flow_signal(
    snapshot: BrokerMemberSnapshot | None,
    params: BrokerFlowParams | None = None,
) -> BrokerFlowSignal:
    """거래원 스냅샷 → 외국계 순매수 우위 측정.

    snapshot None/빈(members 없음 & glob 미제공) → honest-None(count 0 / None / False).
    verified glob_* 필드가 있으면 net/buy/sell 에 우선 사용(더 권위 있는 1차 외국계 집계).
    없으면 members 의 is_foreign 회원사 buy/sell 을 합산(V2 방식).
    """
    p = params or BrokerFlowParams()

    none_result = BrokerFlowSignal(
        foreign_broker_count=0,
        foreign_net_qty=None,
        foreign_buy_qty=None,
        foreign_sell_qty=None,
        buy_dominance_ratio=None,
        net_buy_dominant=False,
        qualifies=False,
    )

    if snapshot is None:
        return none_result

    members = snapshot.members or ()
    # 매수측(buy_qty>0) 외국계 회원사 수 — V2 _count_foreign_brokers 동형.
    fcount = sum(
        1 for m in members if m.is_foreign and _q(m.buy_qty) > 0.0
    )

    # 외국계 buy/sell/net: verified glob_* 우선(있으면), 없으면 members 합산.
    g_buy = snapshot.foreign_buy_qty if _finite(snapshot.foreign_buy_qty) else None
    g_sell = snapshot.foreign_sell_qty if _finite(snapshot.foreign_sell_qty) else None
    g_net = snapshot.foreign_net_qty if _finite(snapshot.foreign_net_qty) else None

    if g_buy is not None or g_sell is not None or g_net is not None:
        foreign_buy = g_buy
        foreign_sell = g_sell
        # net 우선순위: glob_ntby_qty(직접) > (buy-sell) 파생.
        if g_net is not None:
            foreign_net: float | None = g_net
            # field-drift 가드(Codex MINOR): 세 glob 값이 모두 finite인데 glob_ntby_qty 가
            # (glob_total_shnu_qty - glob_total_seln_qty)와 크게 어긋나면 KIS 필드 rename/parse
            # drift 신호 → 자기모순 태그를 만들지 않게 net 을 None 으로(honest, 우위 미판정).
            # 정상 KIS 응답은 정확히 일치하므로 tolerance 는 1주(반올림 잔차)면 충분.
            if g_buy is not None and g_sell is not None and abs(g_net - (g_buy - g_sell)) > 1.0:
                foreign_net = None
        elif g_buy is not None and g_sell is not None:
            foreign_net = g_buy - g_sell
        else:
            foreign_net = None
    elif members:
        foreign_buy = sum(_q(m.buy_qty) for m in members if m.is_foreign)
        foreign_sell = sum(_q(m.sell_qty) for m in members if m.is_foreign)
        foreign_net = foreign_buy - foreign_sell
    else:
        return none_result  # 빈 스냅샷: members 없음 & glob 미제공 → honest-None

    ratio: float | None = None
    if foreign_buy is not None and foreign_sell is not None:
        ratio = foreign_buy / max(foreign_sell, 1.0)

    net_dominant = foreign_net is not None and foreign_net > 0.0
    qualifies = fcount >= p.min_foreign_count and net_dominant

    return BrokerFlowSignal(
        foreign_broker_count=fcount,
        foreign_net_qty=foreign_net,
        foreign_buy_qty=foreign_buy,
        foreign_sell_qty=foreign_sell,
        buy_dominance_ratio=ratio,
        net_buy_dominant=net_dominant,
        qualifies=qualifies,
    )


__all__ = [
    "BrokerFlowParams",
    "BrokerFlowSignal",
    "BrokerMember",
    "BrokerMemberSnapshot",
    "compute_broker_flow_signal",
]
