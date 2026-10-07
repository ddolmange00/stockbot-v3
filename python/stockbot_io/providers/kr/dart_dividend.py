"""DART 거래소공시 ``현금ㆍ현물배당결정`` 원문(``document.xml``) → 배당 조건 칸 (`plan/DAT.md` DAT-13 · 관측 전용).

DS005 에 배당결정 세부 API 가 없다(36종 목록에 없음) — 그래서 거래소공시 목록(``pblntf_ty=I``)의 그 보고서 원문을 받아
표를 읽는다. 원문은 거래소 서식 한 가지(번호 붙은 항목 표)다:

| 항목(원문 표기) | 칸 |
|---|---|
| ``1. 배당구분`` | ``dividend_kind`` (결산배당·중간배당·분기배당 …) |
| ``2. 배당종류`` | ``dividend_type`` (현금배당·현물배당 …) |
| ``3. 1주당 배당금(원)`` 의 ``보통주식`` / ``종류주식`` | ``dps_common`` / ``dps_preferred`` (원, 정수 문자열) |
| ``4. 시가배당율(%)`` 의 ``보통주식`` / ``종류주식`` | ``yield_common`` / ``yield_preferred`` |
| ``6. 배당기준일`` | ``record_date`` |
| ``7. 배당금지급 예정일자`` | ``pay_date`` |
| ``10. 이사회결의일(결정일)`` | ``board_date`` |

읽는 법: 표의 행(``TR``)마다 칸(``TD``·``TH``·``TE``·``TU``) 글자를 태그를 지우고 모은 뒤, 공백·가운뎃점·구두점을 지운
열쇠로 항목 이름을 **포함** 비교한다(번호·괄호 표기가 판마다 달라도 같은 항목). ``1주당 배당금``·``시가배당율`` 은 같은 행이나
다음 행의 ``보통주식``·``종류주식`` 칸 바로 뒤 값을 읽는다. 값 ``-``·빈칸 = 없음(0 이 아니다).

**원문 서식은 실 응답으로 아직 대조 전이다**(키 필요 — 첫 실행의 ``parse_status`` 분포로 확인). 항목을 못 찾으면 사건은
남기고 ``parse_status`` 로 이유를 적는다 — 지어내지 않는다.

판단 권한 0.
"""

from __future__ import annotations

import html
import re
from collections.abc import Iterable, Mapping
from typing import Any

#: 파서 판 — 같은 원문을 다르게 읽게 되는 변경마다 올린다.
PARSER_VERSION = "dart-dividend.2026-10-07.1"
#: 거래소공시 보고서명(정규화 열쇠 전 원문) — 2012 서식 개편 뒤 이름과 그 전 이름.
DIVIDEND_FILING_TYPES: tuple[str, ...] = ("현금ㆍ현물배당결정", "현금배당결정")
#: 목록의 보고서명 뒤에 공백으로 띄워 붙는 배당구분(2026-10-07 실목록: ``현금ㆍ현물배당결정              (분기배당)``)
#: — 이름의 일부가 아니라 같은 공시다. ``(자회사의 주요경영사항)`` 같은 다른 꼬리는 다른 공시(자회사 결정)라 받지 않는다.
DIVIDEND_KIND_SUFFIXES: tuple[str, ...] = ("결산배당", "중간배당", "분기배당")
#: 원문 한 행의 칸 태그(DART XML ``TD``·``TH``·``TE``·``TU``, HTML 도 같은 이름).
_CELL = re.compile(r"<(TD|TH|TE|TU)\b[^>]*>(.*?)</\1\s*>", re.IGNORECASE | re.DOTALL)
_ROW = re.compile(r"<TR\b[^>]*>(.*?)</TR\s*>", re.IGNORECASE | re.DOTALL)
_TAG = re.compile(r"<[^>]+>")
_SPACE = re.compile(r"\s+")
_KEY = re.compile(r"[\s·ㆍ‧・∙•.,、()\[\]{}\uff08\uff09\-/:%]")
_DATE = re.compile(r"(\d{4})\s*[-./년]\s*(\d{1,2})\s*[-./월]\s*(\d{1,2})")

#: (열쇠 조각, 칸) — 행 안에서 이 조각을 **포함**하는 칸이 항목 이름. 순서 = 더 긴 이름 먼저(``배당기준일`` 안에 ``배당``).
_SIMPLE = (
    ("배당금지급예정일", "pay_date"),
    ("배당기준일", "record_date"),
    ("이사회결의일", "board_date"),
    ("배당구분", "dividend_kind"),
    ("배당종류", "dividend_type"),
)
_BY_CLASS = (("1주당배당금", "dps"), ("시가배당율", "yield"), ("시가배당률", "yield"))
_CLASSES = (("보통주식", "common"), ("종류주식", "preferred"))
_SECTION_START = re.compile(r"^\d+\.")


def _key(text: str) -> str:
    return _KEY.sub("", text)


def _text(cell: str) -> str:
    return _SPACE.sub(" ", html.unescape(_TAG.sub(" ", cell))).strip()


def table_rows(document: str) -> list[list[str]]:
    """원문의 표 행 → 칸 글자 목록(빈 칸 제외). 표 밖 글자는 버린다."""
    rows = []
    for match in _ROW.finditer(document):
        cells = [_text(cell.group(2)) for cell in _CELL.finditer(match.group(1))]
        cells = [cell for cell in cells if cell]
        if cells:
            rows.append(cells)
    return rows


def parse_amount(text: str | None) -> str | None:
    """``"1,100"`` → ``"1100"``; ``-``·빈칸·숫자 아님 = None. 소수(시가배당율)는 점을 남긴다."""
    if text is None:
        return None
    cleaned = text.replace(",", "").replace("원", "").replace("%", "").strip()
    return cleaned if re.fullmatch(r"\d+(\.\d+)?", cleaned) else None


def parse_date(text: str | None) -> str | None:
    """원문 날짜(``2024-12-31``·``2024.12.31``·``2024년 12월 31일``) → ISO, 없으면 None."""
    if not text:
        return None
    match = _DATE.search(text)
    if match is None:
        return None
    year, month, day = (int(part) for part in match.groups())
    if not (1 <= month <= 12 and 1 <= day <= 31):
        return None
    return f"{year:04d}-{month:02d}-{day:02d}"


def _after(cells: list[str], index: int) -> str | None:
    return cells[index + 1] if index + 1 < len(cells) else None


def parse_rows(rows: Iterable[list[str]]) -> dict[str, Any]:
    """표 행 → 칸 사전(못 찾은 칸은 없음). ``labels`` = 찾은 항목(진단)."""
    out: dict[str, Any] = {}
    labels: list[str] = []
    section: str | None = None  # 보통·종류 칸이 다음 행으로 이어지는 항목(dps · yield)
    for cells in rows:
        keys = [_key(cell) for cell in cells]
        start = None
        for index, key in enumerate(keys):
            simple = next((name for piece, name in _SIMPLE if piece in key), None)
            by_class = next((name for piece, name in _BY_CLASS if piece in key), None)
            if simple and simple not in out:
                value = _after(cells, index)
                out[simple] = value
                labels.append(simple)
                section = None
                start = None
                break
            if by_class:
                section, start = by_class, index + 1
                labels.append(by_class)
                break
        else:
            if any(_SECTION_START.match(cell) for cell in cells):
                section = None  # 번호 붙은 다른 항목 — 보통·종류 이어 읽기 끝
            start = 0
        if section is None or start is None:
            continue
        for index in range(start, len(cells)):
            for piece, suffix in _CLASSES:
                if keys[index] == piece:
                    name = f"{section}_{suffix}"
                    if name not in out:
                        out[name] = _after(cells, index)
    out["labels"] = sorted(set(labels))
    return out


def dividend_decision(files: Mapping[str, str]) -> dict[str, Any]:
    """원문 파일들 → 배당 조건. ``parse_status``:

    * ``PARSED`` — 배당기준일과 보통·종류 중 하나 이상의 1주당 배당금 칸(값 ``-`` 도 칸은 찾음)을 찾았다.
    * ``NO_RECORD_DATE`` — 배당기준일 칸 없음/날짜 아님(지어내지 않는다).
    * ``NO_DPS`` — 1주당 배당금 칸을 못 찾았다.
    * ``NO_TABLE`` — 표 행이 없다.
    """
    rows: list[list[str]] = []
    for name in sorted(files):
        rows.extend(table_rows(files[name]))
    if not rows:
        return {"parse_status": "NO_TABLE", "parser": PARSER_VERSION}
    raw = parse_rows(rows)
    fields: dict[str, Any] = {
        "dividend_kind": raw.get("dividend_kind"),
        "dividend_type": raw.get("dividend_type"),
        "dps_common": parse_amount(raw.get("dps_common")),
        "dps_preferred": parse_amount(raw.get("dps_preferred")),
        "yield_common": parse_amount(raw.get("yield_common")),
        "yield_preferred": parse_amount(raw.get("yield_preferred")),
        "record_date": parse_date(raw.get("record_date")),
        "pay_date": parse_date(raw.get("pay_date")),
        "board_date": parse_date(raw.get("board_date")),
        "labels": raw["labels"],
        "parser": PARSER_VERSION,
    }
    if fields["record_date"] is None:
        fields["parse_status"] = "NO_RECORD_DATE"
    elif "dps_common" not in raw and "dps_preferred" not in raw:
        fields["parse_status"] = "NO_DPS"
    else:
        fields["parse_status"] = "PARSED"
    return fields


__all__ = [
    "DIVIDEND_FILING_TYPES",
    "DIVIDEND_KIND_SUFFIXES",
    "PARSER_VERSION",
    "dividend_decision",
    "parse_amount",
    "parse_date",
    "parse_rows",
    "table_rows",
]
