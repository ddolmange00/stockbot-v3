"""SC-4 — 동종업계(중분류) 시총 순위와 동료 비교표. 순수 함수 · 조회 0콜.

## 이 모듈이 답하는 질문

"이 종목은 **같은 산업 안에서** 몇 번째로 큰가, 그리고 위에 있는 회사들과 밸류가 어떻게 다른가".

## 왜 지금 가능한가 (구 사유의 폐기)

구 :class:`~trade.shared.contracts.company_analysis.MarketCapStanding` 은 "유니버스 마스터에
시가총액 금액이 없다(규모 구분 코드만)"는 사유로 순위를 비워 뒀다. SC-1② 이후 그 사유는
사실이 아니다 — 같은 마스터 zip 꼬리에서 전 유니버스 시총·손익을 파싱해
``data/state/kis_value_master.json`` 으로 영속하고 있다(2,716행 실측). 그래서 순위는 **추가
조회 없이** 이미 디스크에 있는 두 파일(밸류 마스터 + 업종 마스터)만으로 계산된다.

## 그룹 키를 스크린과 같게 두는 이유

업종 그룹 키 = :class:`~trade.observe.providers.kis_sector_master.KisSectorRow.sector_code`
(중분류 우선·대분류 폴백)로, 1층 스크린의 산업내 percentile 이 쓰는 것과 **같은 축**이다.
두 화면이 다른 그룹으로 "산업 내 위치"를 말하면 같은 종목의 순위가 두 개가 된다.

## 정직 규약

- 모집단은 **밸류 마스터에 시총이 있는 종목**뿐이다. 그 수를 :attr:`SectorPeerStanding.peer_count`
  로 그대로 밝히고 "전체 상장사"라고 말하지 않는다.
- 업종 미부여(``0000``·빈값)·밸류 마스터 부재·시총 결측은 각각 다른 사유 문자열을 남긴다 —
  순위를 근사하거나 전시장 순위로 몰래 갈아타지 않는다.
- 동료 행의 밸류 지표는 밸류 마스터의 **연환산 근사**다(2층 TTM 정본이 아니다). 그 사실은
  행의 ``metric_basis`` 로 실려 나가고, 소비자가 2층 정본을 갖고 있으면 그쪽으로 덮어쓴다.
"""
from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass, field

from stockbot.markets.kr.sources.kis_sector_master import KisSectorRow, KisValueRow

# 동료 행 밸류 지표의 출처 라벨. 값이 같아 보여도 산출 기준이 다르면 다른 숫자다.
PEER_METRIC_VALUE_MASTER = "VALUE_MASTER_ANNUALIZED"  # 밸류 마스터 = 누적 손익 ×(12/누적개월)
PEER_METRIC_DEEP_TTM = "DEEP_TTM"                     # SC-3 2층 = DART 정본 TTM

# 업종 미부여 코드(마스터 관례 — core_screen 과 같은 값).
UNCLASSIFIED_SECTOR_CODE = "0000"

DEFAULT_PEER_LIMIT = 5


@dataclass(frozen=True)
class SectorPeerRow:
    """동종 비교표 한 줄. ``is_self`` 인 행은 표 안에서 자기 자신을 가리킨다."""

    symbol: str
    name: str
    market: str
    rank: int
    market_cap_100m: int
    earnings_yield: float | None = None
    sales_yield: float | None = None
    operating_yield: float | None = None
    book_to_price: float | None = None
    roe_pct: float | None = None
    metric_basis: str = PEER_METRIC_VALUE_MASTER
    is_self: bool = False

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "name": self.name,
            "market": self.market,
            "rank": self.rank,
            "market_cap_100m": self.market_cap_100m,
            "earnings_yield": self.earnings_yield,
            "sales_yield": self.sales_yield,
            "operating_yield": self.operating_yield,
            "book_to_price": self.book_to_price,
            "roe_pct": self.roe_pct,
            "metric_basis": self.metric_basis,
            "is_self": self.is_self,
        }


@dataclass(frozen=True)
class SectorPeerStanding:
    """한 종목의 산업내 시총 위치 + 상위 동료 비교표.

    ``rank``/``peer_count`` 가 None 이면 :attr:`blank_reason` 이 반드시 그 이유를 말한다.
    ``percentile`` 은 "위에서 몇 %" 가 아니라 **아래쪽 비율**(0=최하위, 100=1위)이라 스크린의
    percentile 관례와 방향이 같다.
    """

    symbol: str
    sector: str
    sector_code: str
    asof: str
    rank: int | None = None
    peer_count: int | None = None
    percentile: float | None = None
    market_cap_100m: int | None = None
    rows: tuple[SectorPeerRow, ...] = field(default_factory=tuple)
    blank_reason: str = ""

    @property
    def available(self) -> bool:
        return self.rank is not None and self.peer_count is not None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "available": self.available,
            "sector": self.sector,
            "sector_code": self.sector_code,
            "asof": self.asof,
            "rank": self.rank,
            "peer_count": self.peer_count,
            "percentile": self.percentile,
            "market_cap_100m": self.market_cap_100m,
            "rows": [row.to_dict() for row in self.rows],
            "blank_reason": self.blank_reason,
        }


def _peer_row(
    code: str,
    value_row: KisValueRow,
    sector_row: KisSectorRow | None,
    rank: int,
    *,
    is_self: bool,
) -> SectorPeerRow:
    metrics = value_row.metrics
    return SectorPeerRow(
        symbol=code,
        # 이름은 두 마스터가 같은 zip 에서 나오지만 밸류 행이 우선(같은 파일의 같은 레코드).
        name=value_row.name or (sector_row.name if sector_row is not None else ""),
        market=value_row.market,
        rank=rank,
        market_cap_100m=int(value_row.market_cap_100m or 0),
        earnings_yield=metrics.earnings_yield,
        sales_yield=metrics.sales_yield,
        operating_yield=metrics.operating_yield,
        book_to_price=metrics.book_to_price,
        roe_pct=metrics.roe_pct,
        is_self=is_self,
    )


def build_sector_peer_standing(
    symbol: str,
    *,
    value_rows: Mapping[str, KisValueRow],
    sector_rows: Mapping[str, KisSectorRow],
    asof: str,
    peer_limit: int = DEFAULT_PEER_LIMIT,
) -> SectorPeerStanding:
    """밸류 마스터 + 업종 마스터 → 이 종목의 산업내 시총 순위와 상위 동료 표(순수).

    ``peer_limit`` 는 표에 올릴 **상위** 동료 수다. 자기 자신이 그 안에 없으면 표 끝에 자기 행을
    덧붙인다(자기 위치가 표에서 사라지면 비교의 기준점이 없어진다).
    """
    if peer_limit < 1:
        raise ValueError("peer_limit must be >= 1")
    sector_row = sector_rows.get(symbol)
    sector = (sector_row.sector if sector_row is not None else "") or ""
    sector_code = (sector_row.sector_code if sector_row is not None else "") or ""
    if sector_row is None:
        return SectorPeerStanding(
            symbol=symbol, sector="", sector_code="", asof=asof,
            blank_reason="업종 마스터에 이 종목이 없어 동종 그룹을 만들 수 없습니다.",
        )
    if not sector_code or sector_code == UNCLASSIFIED_SECTOR_CODE:
        return SectorPeerStanding(
            symbol=symbol, sector=sector, sector_code=sector_code, asof=asof,
            blank_reason=(
                "업종 미부여 종목(마스터 업종코드 없음) — 산업내 순위를 만들지 않습니다."
            ),
        )
    self_value = value_rows.get(symbol)
    members = [
        (code, row)
        for code, row in value_rows.items()
        if row.market_cap_100m is not None
        and (sector_rows.get(code).sector_code if sector_rows.get(code) else "") == sector_code
    ]
    if self_value is None or self_value.market_cap_100m is None:
        return SectorPeerStanding(
            symbol=symbol, sector=sector, sector_code=sector_code, asof=asof,
            peer_count=None, rank=None,
            blank_reason=(
                f"밸류 마스터에 이 종목의 시가총액이 없습니다(동종 {len(members)}종목은 있음) — "
                "순위를 근사하지 않습니다."
            ),
        )
    # 시총 내림차순, 동률은 코드 오름차순(결정적 순서 — 같은 입력이면 항상 같은 순위).
    members.sort(key=lambda item: (-int(item[1].market_cap_100m or 0), item[0]))
    order = [code for code, _row in members]
    rank = order.index(symbol) + 1
    peer_count = len(order)
    rows = [
        _peer_row(code, row, sector_rows.get(code), index + 1, is_self=code == symbol)
        for index, (code, row) in enumerate(members[:peer_limit])
    ]
    if all(not row.is_self for row in rows):
        rows.append(
            _peer_row(symbol, self_value, sector_row, rank, is_self=True)
        )
    percentile = (
        100.0 * (peer_count - rank) / (peer_count - 1) if peer_count > 1 else 100.0
    )
    return SectorPeerStanding(
        symbol=symbol,
        sector=sector,
        sector_code=sector_code,
        asof=asof,
        rank=rank,
        peer_count=peer_count,
        percentile=round(percentile, 1),
        market_cap_100m=int(self_value.market_cap_100m),
        rows=tuple(rows),
        blank_reason="",
    )


__all__ = [
    "DEFAULT_PEER_LIMIT",
    "PEER_METRIC_DEEP_TTM",
    "PEER_METRIC_VALUE_MASTER",
    "UNCLASSIFIED_SECTOR_CODE",
    "SectorPeerRow",
    "SectorPeerStanding",
    "build_sector_peer_standing",
]
