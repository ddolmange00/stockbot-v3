"""종목 거래상태 hard 필터 — 관리종목/거래정지/투자경고·위험/정리매매 (Phase 1-B L1).

설계서 §2 L1 / §6.5: **거래불가 객관사실(상폐/거래정지/관리지정)만 hard**. 이건 매력도가
아니라 객관적 제재/위험 지정이라 0/1 hard 차단이 정당하다(soft 아님).

데이터: KIS `inquire-price`(TR FHKST01010100) **동일 응답**에 상태 필드 포함 — quote 와
같은 호출 1회로 통합(별도 endpoint 불필요). 라이브 실측(2026-06-01 paper probe, 정상 4종
005930/005180/000660/035720):
  - iscd_stat_cls_code: present (005930='55' 신용가능, 005180='57' 증거금100%) — **단일값
    이라 신용/증거금 상태를 보이면 관리·정지를 가린다**(정상종목도 51/58 아닌 신용코드 반환).
    iscd 단독으로 관리·정지를 보면 마스킹된 케이스를 놓친다.
  - mrkt_warn_cls_code: present ('00' 정상)
  - sltr_yn: present ('N')
  - **temp_stop_yn: present ('N')** — 거래정지 Y/N 전용 플래그. 부재한 trht_yn 의 라이브
    대체. iscd 가 신용코드를 보일 때도 정지를 권위있게 잡는다.
  - **mang_issu_cls_code: present ('N')** — 관리종목 Y/N 전용 플래그(이름과 달리 코드 아닌
    Y/N). iscd 가 신용코드로 가린 관리종목을 포착.
  - trht_yn: **부재**(라이브 None) → optional 보조 신호로만 유지.
  - ⚠️ ssts_yn 은 정상종목도 'Y'(공매도가능여부) → **차단신호 아님**. vi_cls_code(VI=일시적
    변동성완화)·invt_caful_yn(투자주의) 등도 hard 차단 금지(고recall).

원칙 A 정직: 정상=N baseline 은 실측 확정했으나 양성('Y'=실제 관리·정지) 케이스는 미관측.
'Y'=차단은 (1)정상 전수 'N' 패턴 (2)공식 플래그 명명 (3)KIS 표준 Y/N 규약으로 추론.

대표님 결정: 관리·정지 hard 필터 = iscd 코드표 OR 전용 Y/N 플래그(union=고recall).

매핑 출처: iscd/mrkt_warn 코드표 = V2 kis_api.fetch_kr_stock_status(검증표). 전용 플래그
(temp_stop_yn/mang_issu_cls_code)는 V2 미사용 → V3 신규(2026-06-01 probe 근거). 미정의
코드 = fail-open(tradeable, status_key='unknown')으로 표면화 — 스캐너 고recall(책임경계 A)
원칙상 모르는 코드로 정상 종목을 막지 않되, unknown 으로 가시화(조용한 통과 아님).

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
    temp_stop_yn: 거래정지 전용 플래그(Y/N, 정상=N). 부재한 trht_yn 의 라이브 대체.
    mang_issu_yn: 관리종목 전용 플래그(Y/N, 정상=N). iscd 신용코드에 가린 관리종목 포착.
    block_reasons: 차단 사유 한국어 리스트(tradeable=False 시 비어있지 않음).
    """

    status_code: str
    status_key: str
    status_label: str
    mrkt_warn_code: str
    mrkt_warn_key: str
    mrkt_warn_label: str
    sltr_yn: str
    temp_stop_yn: str
    mang_issu_yn: str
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
    temp_stop_yn: object = None,
    mang_issu_cls_code: object = None,
) -> StockStatus:
    """상태 코드 → StockStatus(hard 차단 판정).

    차단(tradeable False): 51 관리 / 52 투자위험 / 53 투자경고 / 58 거래정지 /
    mrkt_warn 02 경고·03 위험 / 정리매매(sltr_yn=Y) / **temp_stop_yn=Y 거래정지(전용)** /
    **mang_issu_cls_code=Y 관리종목(전용)** / trht_yn=Y(있을 때 보조).
    전용 플래그는 iscd 가 신용코드(55/57)로 정지·관리를 가린 케이스를 잡는다(union=고recall).
    거래정지·관리종목 사유는 출처(iscd vs 전용플래그)가 겹쳐도 카테고리별 1회만 표기(중복 방지).
    미정의 코드 = fail-open(tradeable, unknown). 빈/None 코드/플래그 = '00'/'N'(정상) 취급.
    """
    status_code = _norm(iscd_stat_cls_code) or "00"
    mrkt_warn_code = _norm(mrkt_warn_cls_code) or "00"
    sltr = _norm(sltr_yn).upper() or "N"
    trht = _norm(trht_yn).upper()  # 라이브 부재 가능 → ""
    temp_stop = _norm(temp_stop_yn).upper() or "N"   # 거래정지 전용 (라이브 present)
    mang = _norm(mang_issu_cls_code).upper() or "N"  # 관리종목 전용 (라이브 present)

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
    # 관리종목 전용 플래그 — iscd 가 '51' 아닌 신용코드로 가린 케이스 포착(카테고리 1회).
    if mang == "Y" and not any("관리종목" in r for r in block_reasons):
        block_reasons.append("관리종목(mang_issu_cls_code=Y)")
    # 거래정지 — 전용 temp_stop_yn(주) + trht_yn(보조). iscd '58' 와 카테고리 1회만 표기.
    if (temp_stop == "Y" or trht == "Y") and not any(
        "거래정지" in r for r in block_reasons
    ):
        src = "temp_stop_yn=Y" if temp_stop == "Y" else "trht_yn=Y"
        block_reasons.append(f"거래정지({src})")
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
        temp_stop_yn=temp_stop,
        mang_issu_yn=mang,
        tradeable=not block_reasons,
        block_reasons=block_reasons,
    )


def parse_kis_status(output: dict) -> StockStatus:
    """KIS inquire-price `output` dict → StockStatus.

    실측 키(2026-06-01): iscd_stat_cls_code / mrkt_warn_cls_code / sltr_yn / temp_stop_yn /
    mang_issu_cls_code (present), trht_yn (부재 가능).
    빈 dict/누락 키 → 코드 '00'·플래그 'N'(정상) fallback. 결손은 분류기가 정상 취급(fail-open).
    """
    return classify_status(
        iscd_stat_cls_code=output.get("iscd_stat_cls_code"),
        mrkt_warn_cls_code=output.get("mrkt_warn_cls_code"),
        sltr_yn=output.get("sltr_yn"),
        trht_yn=output.get("trht_yn"),
        temp_stop_yn=output.get("temp_stop_yn"),
        mang_issu_cls_code=output.get("mang_issu_cls_code"),
    )


__all__ = ["StockStatus", "classify_status", "parse_kis_status"]
