"""Canonical current Form 8-K Item registry and deterministic risk policy.

The registry is intentionally complete: an SEC item that is absent from this table is
surfaced as unknown rather than silently downgraded to INFO.  Only three item codes are
hard blocks; every other severity remains evidence for the desk, not an execution veto.
"""
from __future__ import annotations

import re
from dataclasses import dataclass


@dataclass(frozen=True)
class Sec8KItemSpec:
    code: str
    section: int
    label: str
    risk_level: str
    deterministic_block: bool = False
    lenses: tuple[str, ...] = ()


def _spec(
    code: str,
    section: int,
    label: str,
    risk: str = "INFO",
    *,
    block: bool = False,
    lenses: tuple[str, ...] = (),
) -> Sec8KItemSpec:
    return Sec8KItemSpec(code, section, label, risk, block, lenses)


SEC_8K_ITEMS: dict[str, Sec8KItemSpec] = {
    "1.01": _spec("1.01", 1, "중요계약 체결", "CAUTION", lenses=("계약 금액·현금방향·해지권·IP",)),
    "1.02": _spec("1.02", 1, "중요계약 종료", "CAUTION", lenses=("종료 사유·위약금·매출 영향",)),
    "1.03": _spec("1.03", 1, "파산·법정관리", "CRITICAL", block=True, lenses=("절차·채권자·유동성",)),
    "1.04": _spec("1.04", 1, "광산안전 보고", "CAUTION", lenses=("위반·중단·벌금",)),
    "1.05": _spec("1.05", 1, "중대한 사이버보안 사고", "RISK", lenses=("중대성·운영/재무 영향·복구",)),
    "2.01": _spec("2.01", 2, "자산 취득·처분 완료", "CAUTION", lenses=("대가·자금조달·재무제표 영향",)),
    "2.02": _spec("2.02", 2, "영업실적 및 재무상태", lenses=("실적·가이던스·비GAAP 조정",)),
    "2.03": _spec("2.03", 2, "직접금융 의무·부외약정", "CAUTION", lenses=("원금·금리·만기·담보·covenant",)),
    "2.04": _spec("2.04", 2, "채무불이행·의무 촉발", "RISK", lenses=("default 규모·유예·가속상환",)),
    "2.05": _spec("2.05", 2, "구조조정 비용", "CAUTION", lenses=("현금비용·인원·완료시점·절감액",)),
    "2.06": _spec("2.06", 2, "중요 자산 손상", "CAUTION", lenses=("손상액·현금성 여부·원인",)),
    "3.01": _spec("3.01", 3, "상장기준 미충족·상장폐지 통지", "CRITICAL", block=True, lenses=("유예기간·개선계획·거래시장",)),
    "3.02": _spec("3.02", 3, "미등록 주식 매각", "CAUTION", lenses=("발행수·가격·희석·투자자",)),
    "3.03": _spec("3.03", 3, "증권보유자 권리의 중요 변경", "CAUTION", lenses=("의결권·배당·전환조건",)),
    "4.01": _spec("4.01", 4, "회계감사인 변경", "RISK", lenses=("사임/해임 사유·의견불일치·보고대상 사건",)),
    "4.02": _spec("4.02", 4, "기존 재무제표 신뢰 철회", "CRITICAL", block=True, lenses=("오류 기간·규모·재작성·내부통제",)),
    "5.01": _spec("5.01", 5, "지배권 변경", "RISK", lenses=("취득자·대가·자금원·이사회 변경",)),
    "5.02": _spec("5.02", 5, "이사·임원 퇴임/선임·보상", "CAUTION", lenses=("퇴임 사유·후임·보상·관련자",)),
    "5.03": _spec("5.03", 5, "정관 변경·회계연도 변경", "CAUTION", lenses=("변경 조항·주주권·효력일",)),
    "5.04": _spec("5.04", 5, "직원복지계획 거래 일시중단", "RISK", lenses=("blackout 기간·대상·내부자 제한",)),
    "5.05": _spec("5.05", 5, "윤리강령 변경·면제", "CAUTION", lenses=("변경/면제 대상·사유",)),
    "5.06": _spec("5.06", 5, "shell company 지위 변경", "CAUTION", lenses=("거래 구조·실질 사업·희석",)),
    "5.07": _spec("5.07", 5, "주주총회 표결", lenses=("안건별 찬반·브로커 non-vote",)),
    "5.08": _spec("5.08", 5, "주주 이사후보 추천 기한", lenses=("추천 기한·총회 일정",)),
    "6.01": _spec("6.01", 6, "ABS 정보·계산자료", lenses=("pool 성과·가정",)),
    "6.02": _spec("6.02", 6, "ABS servicer·trustee 변경", "CAUTION", lenses=("변경 사유·업무 연속성",)),
    "6.03": _spec("6.03", 6, "ABS 신용보강·유동성 변경", "CAUTION", lenses=("보강 수준·유동성",)),
    "6.04": _spec("6.04", 6, "ABS 배분 실패", "RISK", lenses=("미지급 규모·원인·회수",)),
    "6.05": _spec("6.05", 6, "ABS 증권법 정보 갱신", lenses=("갱신 내용·pool",)),
    "7.01": _spec("7.01", 7, "Regulation FD 공시", lenses=("공개된 핵심 사실·가이던스",)),
    "8.01": _spec("8.01", 8, "기타 중요사건", lenses=("사건 성격·금액·시점",)),
    "9.01": _spec("9.01", 9, "재무제표·첨부자료", lenses=("첨부 exhibit 원문·재무표",)),
}

_EXPECTED_CODES = frozenset({
    "1.01", "1.02", "1.03", "1.04", "1.05",
    "2.01", "2.02", "2.03", "2.04", "2.05", "2.06",
    "3.01", "3.02", "3.03", "4.01", "4.02",
    "5.01", "5.02", "5.03", "5.04", "5.05", "5.06", "5.07", "5.08",
    "6.01", "6.02", "6.03", "6.04", "6.05", "7.01", "8.01", "9.01",
})
if len(SEC_8K_ITEMS) != 32 or frozenset(SEC_8K_ITEMS) != _EXPECTED_CODES:
    raise RuntimeError("SEC 8-K registry must contain the canonical 32 Item codes")

_ITEM_RE = re.compile(r"(?i)(?:item\s*)?(\d+\.\d{1,2})")


def normalize_8k_item(value: object) -> str | None:
    match = _ITEM_RE.fullmatch(str(value or "").strip().rstrip("."))
    if match is None:
        return None
    major, minor = match.group(1).split(".", 1)
    return f"{int(major)}.{int(minor):02d}"


def normalize_8k_items(value: object) -> tuple[str, ...]:
    parts = re.split(r"[,;]", str(value or ""))
    normalized: list[str] = []
    for part in parts:
        raw = part.strip()
        item = normalize_8k_item(raw)
        preserved = item or raw
        if preserved and preserved not in normalized:
            normalized.append(preserved)
    return tuple(normalized)


def item_spec(code: str) -> Sec8KItemSpec | None:
    return SEC_8K_ITEMS.get(code)


__all__ = [
    "SEC_8K_ITEMS", "Sec8KItemSpec", "item_spec", "normalize_8k_item",
    "normalize_8k_items",
]
