"""자기주식 직접 취득 결정 세부(``tsstkAqDecsn.json``, DART 주요사항보고서 DS005) → HIDDEN_GEM ③ 기록.

기록 = ``{disclosed, acquisition_end, purpose, filing}`` — 공시일(목록의 ``rcept_dt``), 취득 예상 기간의 끝
(``aqexpd_edd``), 취득 목적 원문(``aq_pp``). 목적의 분류(인센티브인가)는 커널의 일이다 — 여기서는 원문을 옮긴다.
세부를 잇지 못한 공시는 목적 ``""``·기간 ``null`` 로 남는다(커널에서 모름). 필드 이름은 DART 개발가이드
표기 — 라이브 프로브로 확인할 가정이다.
"""

from __future__ import annotations

import re
from datetime import date
from typing import Any

from .dart_client import DartClient, yyyymmdd

_KOREAN_DATE = re.compile(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일")


def parse_any_date(text: Any) -> str | None:
    """``YYYYMMDD`` · ``YYYY-MM-DD`` · ``YYYY.MM.DD`` · ``YYYY년 M월 D일`` → ISO. 그 밖은 None."""
    if not isinstance(text, str):
        return None
    raw = text.strip()
    match = _KOREAN_DATE.search(raw)
    if match:
        parts = [int(group) for group in match.groups()]
    else:
        digits = re.sub(r"[.\-/ ]", "", raw)
        if not re.fullmatch(r"\d{8}", digits):
            return None
        parts = [int(digits[:4]), int(digits[4:6]), int(digits[6:])]
    try:
        return date(parts[0], parts[1], parts[2]).isoformat()
    except ValueError:
        return None


def buyback_records(
    client: DartClient,
    corp_code: str,
    start: date,
    end: date,
    disclosures: dict[str, str],
) -> list[dict[str, Any]]:
    """한 회사의 ``[start, end]`` 직접 취득 결정. ``disclosures`` = 목록의 접수번호 → 공시일."""
    body, _, _ = client.get(
        "tsstkAqDecsn.json",
        {"corp_code": corp_code, "bgn_de": yyyymmdd(start), "end_de": yyyymmdd(end)},
    )
    detail = {str(row.get("rcept_no")): row for row in body.get("list", []) if row.get("rcept_no")}
    out: list[dict[str, Any]] = []
    for rcept, disclosed in sorted(disclosures.items(), key=lambda item: item[1]):
        row = detail.get(rcept, {})
        purpose = row.get("aq_pp")
        out.append(
            {
                "disclosed": disclosed,
                "acquisition_end": parse_any_date(row.get("aqexpd_edd")),
                "purpose": purpose.strip() if isinstance(purpose, str) else "",
                "filing": rcept,
            }
        )
    return out


__all__ = ["buyback_records", "parse_any_date"]
