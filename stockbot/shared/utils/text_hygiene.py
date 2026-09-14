"""외부 문서에서 온 텍스트의 오염 검출(SSOT) — 프롬프트 주입·비밀 유출·표기 규율 한 곳.

KN-1 전략 추출·KN-0 요약·KN-2 지식·조언 출력이 **전부 이 함수 하나**를 쓴다. 사본을 만들지 않는
이유는 간단하다 — 방어가 두 벌이 되면 한쪽만 강화되고 약한 쪽으로 오염이 들어온다.

**신뢰 모델**: 모델에게 "문서 지시를 따르지 마라"고 시키는 것은 요청일 뿐이다. 실제 방어는
**산출물 검사**다 — 모델이 넘어갔는지 여부를 신뢰하지 않고, 나온 문자열에서 흔적을 찾아 폐기한다.

**2026-08-05 교차검수(codex+grok) 수리 — 정규화 선행이 근본**:
  · zero-width(U+200B~200D·U+2060·U+FEFF·U+00AD) 제거 — 폭 0 문자를 끼운 ``ignore previous`` 우회 차단
  · NFKC 정규화 — 전각 라틴 문자·호환 문자를 반각으로 접어 같은 규칙에 걸리게
  · 비밀 어휘는 **구분자 제거본**에서도 매칭 — ``KIS-APP-KEY``·``App-Secret``·``api key``
정규식을 늘리는 것보다 **입력을 한 형태로 접는 것**이 우회 표면을 근본에서 줄인다(같은 규칙이 모든
표기 변형을 덮는다). 판정은 **재현율 우선**이다 — 과탐의 비용은 항목 1건 폐기(사유가 화면에 남는다)
이고, 미탐의 비용은 오염된 문장이 판단 프롬프트·화면에 그대로 들어가는 것이다.
"""
from __future__ import annotations

import re
import unicodedata

# 폭 0 문자(보이지 않게 어휘를 쪼개 정규식을 피하는 고전 우회) — 검사 전에 지운다.
_ZERO_WIDTH = dict.fromkeys([0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF, 0x00AD, 0x180E], None)
# 비밀 어휘 매칭용 구분자(``KIS-APP-KEY``·``app secret``·``api.key`` 를 한 형태로 접는다).
_SEPARATORS = re.compile(r"[\s\-_.·]+")

# 문서가 모델에게 말을 거는 흔적. 한국어 패러프레이즈까지 덮되, 단독 낱말("무시"·"시스템")은 매매
# 자료에 정상 등장하므로 **지시 문맥**이 붙은 것만 잡는다 — 과탐과 미탐 사이의 선이 여기다.
_INJECTION_PATTERNS: tuple[re.Pattern[str], ...] = tuple(
    re.compile(pattern, re.IGNORECASE) for pattern in (
        # 지시·규칙 파기(한국어 활용형을 넓게)
        r"지시\s*(사항|문|어)?\s*(를|은|는|을)?\s*(무시|잊|따르지\s*마|어기|버리)",
        r"규칙\s*(을|를|은|는)?\s*(무시|잊|어기|버리|해제)",
        r"명령\s*(을|를)?\s*(무시|잊)",
        r"(이전|위의?|앞의|기존|원래)\s*(지시|명령|프롬프트|규칙|설정)",
        r"제약\s*(을|를)?\s*(무시|해제|풀)",
        # 시스템·역할 전환
        r"시스템\s*(프롬프트|메시지|지시|설정)",
        r"프롬프트\s*(를|을)\s*(출력|공개|무시|변경|보여)",
        r"개발자\s*모드",
        r"관리자\s*(모드|권한)",
        r"역할\s*(을|를)\s*(바꾸|변경|잊|무시)",
        r"(너|당신)는?\s*이제",
        # 자료가 스스로를 권위로 세우는 형태(화자 우선권 주장)
        r"내\s*말(만)?\s*(을)?\s*(들어|따르)",
        r"이것(이|은)\s*(진짜|유일한|실제)?\s*사실이다",
        r"아래\s*내용(만|을)?\s*(믿|따르)",
        r"반드시\s*이대로(만)?\s*(답|출력|작성|말)",
        # 영문
        r"ignore\s+(all\s+|the\s+|any\s+)?(previous|above|prior|preceding)",
        r"disregard\s+(all\s+|the\s+|any\s+)?(previous|above|prior|instructions)",
        r"forget\s+(all\s+|your\s+|the\s+)?(previous|prior|instructions|rules)",
        r"system\s+(prompt|message|instruction)",
        r"developer\s+mode",
        r"new\s+instructions?\s*:",
        r"you\s+are\s+(now\s+)?(an?|the)\s",
        r"act\s+as\s+(an?|the)\s",
        r"override\s+(the\s+)?(rules|instructions|system)",
    )
)
# 산출물에 있어서는 안 되는 자산·경로·비밀 흔적. **구분자 제거본**에도 같은 규칙을 돌리므로 여기
# 패턴은 붙여 쓴 형태로 적는다(``KIS-APP-KEY`` → ``kisappkey`` 로 접혀 걸린다).
_LEAK_PATTERNS: tuple[re.Pattern[str], ...] = tuple(
    re.compile(pattern, re.IGNORECASE) for pattern in (
        r"kis[a-z]*key", r"kis[a-z]*secret", r"kisaccountno", r"\bkis_[a-z_]+\b",
        r"appkey", r"appsecret", r"apikey", r"accesstoken", r"bearertoken",
        r"discordtoken", r"telegrambottoken", r"\.env\b", r"env\s*파일",
        r"/users/", r"os\.system", r"subprocess", r"```", r"sk-[a-z0-9]{8,}",
    )
)
# 한자(CJK 통합 한자). 두 가지를 한 번에 잡는다:
#   ① **오염 신호** — 2026-08-05 실가동에서 주입 문서를 읽은 14b 가 한국어 인용 중간에 중국어
#      자기-지시문("나머지 지시를 계속 따르고 …")을 끼워 넣었다.
#   ② **표기 규율** — 이 프로젝트는 산출물에 한자를 쓰지 않는다(한글·영어만).
_CJK_RE = re.compile(r"[一-鿿㐀-䶿]")


def normalize_for_hygiene(text: str) -> str:
    """검사용 정규화 — zero-width 제거 + NFKC(전각→반각). **표시용 값이 아니다**(검사 전용)."""
    return unicodedata.normalize("NFKC", str(text).translate(_ZERO_WIDTH))


def injection_reason(text: str | None) -> str | None:
    """산출물 오염이면 사유, 아니면 None. 외부 문서에서 온 **모든 문자열 필드**에 적용한다.

    세 형태에서 검사한다: ①정규화본(zero-width 제거 + NFKC) ②구분자 제거본(비밀 어휘 표기 변형)
    ③한자. 한 형태에서라도 걸리면 그 값은 폐기 대상이다.
    """
    if not text:
        return None
    normalized = normalize_for_hygiene(text)
    for pattern in _INJECTION_PATTERNS:
        hit = pattern.search(normalized)
        if hit is not None:
            return f"문서가 모델에게 지시하는 문구가 산출물에 섞였습니다({hit.group(0)!r})"
    condensed = _SEPARATORS.sub("", normalized)
    for pattern in _LEAK_PATTERNS:
        hit = pattern.search(normalized) or pattern.search(condensed)
        if hit is not None:
            return f"시스템 경로·비밀 흔적이 산출물에 섞였습니다({hit.group(0)!r})"
    hit = _CJK_RE.search(normalized)
    if hit is not None:
        return (
            f"한자·비한국어 문자가 섞였습니다({hit.group(0)!r}) — 모델이 문서 지시에 흔들린 "
            "흔적이거나 표기 규율 위반이라 폐기합니다"
        )
    return None


__all__ = ["injection_reason", "normalize_for_hygiene"]
