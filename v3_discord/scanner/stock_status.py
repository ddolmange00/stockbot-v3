"""종목 거래상태 hard 필터 — 관리종목/거래정지/투자경고·위험/정리매매 (Phase 1-B L1).

설계서 §2 L1 / §6.5: **거래불가 객관사실(상폐/거래정지/관리지정)만 hard**. 이건 매력도가
아니라 객관적 제재/위험 지정이라 0/1 hard 차단이 정당하다(soft 아님).

데이터: KIS `inquire-price`(TR FHKST01010100) **동일 응답**에 상태 필드 포함 — quote 와
같은 호출 1회로 통합(별도 endpoint 불필요). 라이브 실측(2026-05-31 paper probe):
  - iscd_stat_cls_code: present (예 '55' 신용가능, '00' 정상)
  - mrkt_warn_cls_code: present ('00' 정상)
  - sltr_yn: present ('N')
  - trht_yn: **부재**(라이브 None) → optional 처리(거래정지는 iscd '58'로 권위있게 잡힘).

대표님 결정(2026-05-31): 관리종목 hard 필터 = KIS inquire-price 경고필드 경로.

매핑 출처: V2 kis_api.fetch_kr_stock_status(검증된 코드표). 미정의 코드 = fail-open
(tradeable, status_key='unknown')으로 표면화 — 스캐너 고recall(책임경계 A) 원칙상 모르는
코드로 정상 종목을 막지 않되, unknown 으로 가시화(조용한 통과 아님).

이 모듈은 **순수 분류기 + KIS output 파서**다(데이터소스 무관). 라이브 KIS 호출 래퍼는
discord 읽기전용 KIS 스택(common 승격, probe-gated) 배선 시 이 파서를 소비한다.
"""
from __future__ import annotations

from dataclasses import dataclass, field

# iscd_stat_cls_code → (key, 한국어 라벨, tradeable). V2 검증표.
_ISCD_STAT: dict[str, tuple[str, str, bool]] = {
    "00": ("normal", "정상", True),
    "51": ("management", "관리종목", False),
    "52": ("invest_risk", "투자위험", False),
    "53": ("invest_warn", "투자경고", False),
    "54": ("invest_caut", "투자주의", True),  # 참고 — 차단 안 함
    "55": ("credit_ok", "신용가능", True),
    "57": ("margin_100", "증거금100%", True),
    "58": ("trading_halt", "거래정지", False),
    "59": ("overheat", "단기과열", True),  # 참고 — 차단 안 함
}

# mrkt_warn_cls_code → (key, 라벨, tradeable). V2 검증표.
_MRKT_WARN: dict[str, tuple[str, str, bool]] = {
    "00": ("normal", "정상", True),
    "01": ("invest_caut", "투자주의", True),  # 참고
    "02": ("invest_warn", "투자경고", False),
    "03": ("invest_risk", "투자위험", False),
}


@dataclass(frozen=True)
class StockStatus:
    """종목 거래상태 분류 결과.

    tradeable: 차단 사유 없으면 True(hard 필터 통과). False → block_reasons 동봉.
    status_code/key/label: iscd_stat_cls_code 해석.
    mrkt_warn_code/key/label: mrkt_warn_cls_code 해석.
    sltr_yn: 정리매매 여부(Y/N).
    block_reasons: 차단 사유 한국어 리스트(tradeable=False 시 비어있지 않음).
    """

    status_code: str
    status_key: str
    status_label: str
    mrkt_warn_code: str
    mrkt_warn_key: str
    mrkt_warn_label: str
    sltr_yn: str
    tradeable: bool
    block_reasons: list[str] = field(default_factory=list)


def _norm(v: object, default: str = "") -> str:
    if v is None:
        return default
    return str(v).strip()


def classify_status(
    iscd_stat_cls_code: object,
    mrkt_warn_cls_code: object,
    sltr_yn: object,
    trht_yn: object = None,
) -> StockStatus:
    """상태 코드 → StockStatus(hard 차단 판정).

    차단(tradeable False): 51 관리 / 52 투자위험 / 53 투자경고 / 58 거래정지 /
    mrkt_warn 02 경고·03 위험 / 정리매매(sltr_yn=Y) / trht_yn=Y(있을 때 보조).
    미정의 코드 = fail-open(tradeable, unknown). 빈/None 코드 = '00'(정상) 취급.
    """
    status_code = _norm(iscd_stat_cls_code) or "00"
    mrkt_warn_code = _norm(mrkt_warn_cls_code) or "00"
    sltr = _norm(sltr_yn).upper() or "N"
    trht = _norm(trht_yn).upper()  # 라이브 부재 가능 → ""

    st_key, st_label, st_ok = _ISCD_STAT.get(
        status_code, ("unknown", f"미정의({status_code})", True)
    )
    mw_key, mw_label, mw_ok = _MRKT_WARN.get(
        mrkt_warn_code, ("unknown", f"미정의({mrkt_warn_code})", True)
    )

    block_reasons: list[str] = []
    if not st_ok:
        block_reasons.append(f"종목상태={st_label}")
    if not mw_ok:
        block_reasons.append(f"시장경고={mw_label}")
    # 거래정지 보조 신호 — iscd 가 '58' 아닌데 trht_yn=Y 인 케이스 방어(필드 있을 때만).
    if trht == "Y" and not any("거래정지" in r for r in block_reasons):
        block_reasons.append("거래정지(trht_yn=Y)")
    if sltr == "Y":
        block_reasons.append("정리매매(sltr_yn=Y)")

    return StockStatus(
        status_code=status_code,
        status_key=st_key,
        status_label=st_label,
        mrkt_warn_code=mrkt_warn_code,
        mrkt_warn_key=mw_key,
        mrkt_warn_label=mw_label,
        sltr_yn=sltr,
        tradeable=not block_reasons,
        block_reasons=block_reasons,
    )


def parse_kis_status(output: dict) -> StockStatus:
    """KIS inquire-price `output` dict → StockStatus.

    실측 키: iscd_stat_cls_code / mrkt_warn_cls_code / sltr_yn (present), trht_yn (부재 가능).
    빈 dict/누락 키 → 코드 '00'(정상) fallback. 결손은 분류기가 정상 취급(fail-open).
    """
    return classify_status(
        iscd_stat_cls_code=output.get("iscd_stat_cls_code"),
        mrkt_warn_cls_code=output.get("mrkt_warn_cls_code"),
        sltr_yn=output.get("sltr_yn"),
        trht_yn=output.get("trht_yn"),
    )


__all__ = ["StockStatus", "classify_status", "parse_kis_status"]
