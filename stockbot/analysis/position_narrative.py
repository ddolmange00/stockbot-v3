"""보유 포지션 서술 payload 순수 조립기 (DK-18 S7(d) 슬라이스 D1).

owner 목적(원문): *"보유중인 포지션은 왜 들어갔는지 어떤 시나리오인지 정교하게 풀어내는"*.

이 모듈은 **이미 표면에 있는 dict** 들만 받아 결정론 payload 하나를 만든다 — 새 원장 판독 0 ·
네트워크 0 · 쓰기 0 · LLM 무접촉. 입력이 없으면 문장을 만들지 않고 **왜 없는지**를 남긴다.

날조 금지 3중 구조
------------------
1. :class:`PositionFact` 는 **결손(None·빈 문자열·빈 배열·비유한 float)에서는 아예 생성되지 않는다**
   (:meth:`_FactBook.add` 가 ``None`` 을 돌려준다). 값이 없으면 fact 가 없고, fact 가 없으면 그 값을
   쓰는 문장도 없다.
2. 문장은 fact 의 :meth:`PositionFact.render` 결과를 그대로 끼워 넣는 방식으로만 만든다. 산문에는
   **숫자 리터럴을 쓰지 않는다**(``1차``·``2R`` 같은 표기 금지 — ``첫``·``리스크 단위``로 쓴다).
3. :class:`PositionNarrative` 가 조립 직후 **자기검증**한다: 각 섹션 문장의 모든 숫자 토큰이 그 섹션이
   인용한 fact 들의 렌더 문자열에서 나온 토큰인지 대조하고, 아니면 조립을 거부한다.

재구성 금지
-----------
원 시나리오는 **현재 포지션에서 되만들지 않는다**(``trade/application/build_trade_timeline.py`` 의
"never reconstructs a missing decision from the current position" 규약 승계). pin 이 없으면
``ORIGINAL_SCENARIO`` 는 ``EMPTY`` + 사유다. 진입 당시 후보도 마찬가지로 **identity 가 맞는 것만**
받는다 — 오늘 스캔 후보로 어제의 진입 논지를 채우지 않는다(:func:`_candidate_reject_reason`).

취득가 평가 금지
----------------
신선한 마크(KR ``last_seen_price`` / US ``last_price``)가 없으면 ``R_PROGRESS`` 는 값 대신 사유를
낸다 — 취득가로 평가하면 진행이 언제나 0 으로 나와 "손익 없음"과 "관측 못 함"이 구분되지 않는다.

집행 경계
---------
payload 는 ``authority="ADVISORY_ONLY"`` · ``display_only=True`` · :data:`DISPLAY_ONLY_NOTE` 를
**스스로 소유한다**(화면이 문구를 하드코딩하면 규약이 바뀔 때 화면만 옛말을 한다 —
``dashboard/portfolio_reader.py`` 의 ``display_only_note`` 선례와 동형). 기계 매도는 계획만 따른다.

입력 계약(전부 방어적으로 읽는다 — 손상 입력에 조립기가 먼저 죽지 표면이 거짓말하지 않는다)
--------------------------------------------------------------------------------------
``position_row``   KR = ``trade/infra/surface_export.py`` ``_shadow_position_view`` 행 ·
                   US = ``dashboard/us_shadow_perf_reader.py`` ``_open_rows`` 행.
``detail``         ``row["_position_detail"]``(``surface_export.attach_position_details`` 산출).
``candidate_item`` ``surface_export.build_candidates_section`` 의 ``items[]`` 한 건.
``core_review``    ``dashboard/portfolio_reader.py`` ``_review`` 의 ``rows[]`` 한 건.
"""

from __future__ import annotations

import json
import math
import re
from dataclasses import dataclass
from typing import Any

from stockbot.shared.contracts.market_brief import BriefSectionHealth

POSITION_NARRATIVE_SCHEMA = "position_narrative.v1"

#: 섹션은 항상 이 순서로 6개 전부 실린다(빈 섹션도 사유와 함께 실린다 — 접어서 숨기지 않는다).
SECTION_ORDER: tuple[str, ...] = (
    "ENTRY_RATIONALE",    # 왜 들어갔나
    "ORIGINAL_SCENARIO",  # 어떤 계획이었나(pin 된 것만)
    "CURRENT_STATE",      # 지금 어떤가
    "INVALIDATION",       # 무엇이면 논지가 깨지나
    "NEXT_ACTION",        # 계획상 다음 행동(표시 전용)
    "R_PROGRESS",         # 리스크 단위 진행
)

SUPPORTED_MARKETS: tuple[str, ...] = ("KR", "US")

#: 서술 커버리지(DK-18 S9-c) 분자의 정의 = **VALID 섹션 수**. 분모는 언제나 6(SECTION_ORDER).
#: 분자를 여기서 새로 판정하지 않는 이유 = ``NarrativeSection`` 계약상 VALID 는 "문장 1개 이상 +
#: 그 문장의 숫자가 전부 인용 fact 에서 나옴"(조립 시 자기검증)이라 **이미 '실데이터로 채워졌다'는
#: 뜻**이기 때문이다 — 별도 규칙을 만들면 날조 가드와 이원화된다. EMPTY/UNSUPPORTED/STALE 은
#: "못 채운 자리"라 분자에서 빠지고 사유(blank_reason)와 함께 분모에 남는다(숨김 금지).
NARRATIVE_COVERAGE_BASIS = "VALID_SECTIONS"

#: ``Position.style_at_entry`` 어휘(``stockbot/strategies/strategy_spec.py`` ``entry_style_label`` =
#: eod_flatten 참이면 ``DAY``, 아니면 ``SWING``) + CORE 장부(``candidate_schema.SLEEVES`` 와 동일 어휘).
#: 표면 행에는 A3(커밋 29f6fbe4)부터 ``style_at_entry``·``sleeve``·``sleeve_source`` 가 실린다 — 이 모듈은
#: 원본 ``style_at_entry`` 에서 자체 파생한다(표면 ``sleeve_source`` 어휘와는 독립). 부재는 ``UNKNOWN`` —
#: ``DAY`` 로 접지 않는다(모르는 것을 단타로 강등하면 관리 사다리 해석이 통째로 틀어진다).
SLEEVES: tuple[str, ...] = ("DAY", "SWING", "CORE", "UNKNOWN")
SLEEVE_SOURCES: tuple[str, ...] = ("POSITION_STYLE_AT_ENTRY", "MISSING", "UNRECOGNIZED")

BOOK_LANES: tuple[str, ...] = ("MAIN", "COMPARISON_ARM")

AUTHORITY = "ADVISORY_ONLY"
DISPLAY_ONLY_NOTE = (
    "표시용 — 기계 매도는 원장에 박힌 계획만 따르고, 이 서술의 수치·문장은 집행 입력이 아닙니다."
)

#: fact ``source`` 문자열의 **뿌리 이름 화이트리스트**. 원장 파일 뿌리와 표면/판독 파생 뿌리를 섞지
#: 않고 각각 실명으로 적는다(드리프트 가드 = 테스트의 문법·뿌리 검사).
SOURCE_ROOTS: frozenset[str] = frozenset({
    "shadow_book",           # <partition>/shadow_book.json (paths.SHADOW_BOOK_FILENAME)
    "us_shadow_book",        # us_shadow_book.json (stockbot/app/us_shadow_runner.py)
    "scenario_evaluations",  # data/state/scenario_evaluations/<request_id>.json (paths)
    "candidates",            # data/observe/candidates/*.json (paths.CANDIDATES_DIRNAME)
    "portfolio_targets",     # portfolio_targets.json (paths.PORTFOLIO_TARGETS_FILENAME)
    "shadow_positions",      # 표면 파생 행(surface_export._shadow_position_view 산출)
    "position_detail",       # 표면 파생 상세(surface_export.attach_position_details 산출)
    "portfolio_review",      # 판독 파생 행(stockbot/surface/dashboard/portfolio_reader._review)
    "us_shadow_perf",        # 판독 파생 행(stockbot/surface/dashboard/us_shadow_perf_reader._open_rows)
})

_SOURCE_RE = re.compile(r"^[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*|\[<[a-z_]+>\])+$")
_FACT_ID_RE = re.compile(r"^[a-z][a-z0-9_]*$")
_NUMBER_RE = re.compile(r"\d+(?:\.\d+)?")


class PositionNarrativeError(ValueError):
    """조립 계약 위반(날조 가드 포함). 표면이 아니라 조립기가 먼저 죽는다."""


def _number_tokens(text: str) -> set[str]:
    """문자열의 숫자 토큰 집합. 천단위 쉼표는 제거해 ``12,345`` 와 ``12345`` 를 같게 본다."""
    return set(_NUMBER_RE.findall(text.replace(",", "")))


def _check_source(source: object) -> str:
    if not isinstance(source, str) or _SOURCE_RE.fullmatch(source) is None:
        raise PositionNarrativeError(f"fact source must be a ledger path expression: {source!r}")
    root = source.split(".", 1)[0].split("[", 1)[0]
    if root not in SOURCE_ROOTS:
        raise PositionNarrativeError(f"unknown fact source root: {root!r}")
    return source


@dataclass(frozen=True)
class PositionFact:
    """한 개의 원장 사실. **결손에서는 만들어지지 않는다** — 없는 값은 fact 가 아니라 사유가 된다.

    ``value`` 는 :class:`~trade.shared.contracts.market_brief.BriefFact` 규약과 동형으로 유한 JSON
    만 허용한다(NaN/Inf 금지). ``source`` 는 그 값이 실제로 사는 자리의 경로 실명이다.
    """

    fact_id: str
    label: str
    value: Any
    unit: str | None
    source: str

    def __post_init__(self) -> None:
        if not isinstance(self.fact_id, str) or _FACT_ID_RE.fullmatch(self.fact_id) is None:
            raise PositionNarrativeError(f"fact_id must be a snake_case token: {self.fact_id!r}")
        if not isinstance(self.label, str) or not self.label.strip():
            raise PositionNarrativeError("fact label must be a non-empty string")
        if self.unit is not None and (not isinstance(self.unit, str) or not self.unit.strip()):
            raise PositionNarrativeError("fact unit must be None or a non-empty string")
        _check_source(self.source)
        if self.value is None:
            raise PositionNarrativeError(
                f"fact {self.fact_id!r} has no value — 결손은 fact 가 아니라 blank_reason 이다"
            )
        try:
            json.dumps(self.value, ensure_ascii=False, allow_nan=False)
        except (TypeError, ValueError) as exc:
            raise PositionNarrativeError(
                f"fact {self.fact_id!r} value must be finite JSON"
            ) from exc

    def _scalar(self, value: Any) -> str:
        if isinstance(value, bool):
            return "예" if value else "아니오"
        if isinstance(value, int):
            return f"{value:,}"
        if isinstance(value, float):
            if self.unit == "KRW":
                return f"{value:,.0f}"
            if self.unit in ("USD", "R", "%"):
                return f"{value:,.2f}"
            return f"{value:,.4f}".rstrip("0").rstrip(".")
        if isinstance(value, str):
            return value
        return json.dumps(value, ensure_ascii=False, allow_nan=False)

    def render(self) -> str:
        """문장에 끼워 넣는 **유일한** 표현. 문장의 숫자는 전부 여기서 나온다(자기검증의 기준)."""
        if isinstance(self.value, list) and self.value:
            return ", ".join(self._scalar(item) for item in self.value)
        return self._scalar(self.value)

    def to_dict(self) -> dict[str, Any]:
        return {
            "fact_id": self.fact_id,
            "label": self.label,
            "value": self.value,
            "unit": self.unit,
            "source": self.source,
            "text": self.render(),
        }


@dataclass(frozen=True)
class NarrativeSection:
    """한 섹션. ``health`` 어휘는 시장 브리핑 계약을 **재사용**한다(신조어 0).

    ``blank_reason`` 은 "왜 비었나 / 무엇이 빠졌나"다. ``VALID`` 가 아니면 **필수**이고, ``VALID``
    라도 일부 축이 결손이면 함께 싣는다(부분 결손을 조용히 넘기지 않는다).
    """

    name: str
    health: BriefSectionHealth
    sentences: tuple[str, ...] = ()
    cited_fact_ids: tuple[str, ...] = ()
    missing_capabilities: tuple[str, ...] = ()
    blank_reason: str | None = None

    def __post_init__(self) -> None:
        if self.name not in SECTION_ORDER:
            raise PositionNarrativeError(f"unknown narrative section: {self.name!r}")
        if not isinstance(self.health, BriefSectionHealth):
            raise PositionNarrativeError("section health must be BriefSectionHealth")
        if any(not isinstance(item, str) or not item.strip() for item in self.sentences):
            raise PositionNarrativeError("sentences must be non-empty strings")
        if any(_FACT_ID_RE.fullmatch(item) is None for item in self.cited_fact_ids):
            raise PositionNarrativeError("cited_fact_ids must be snake_case tokens")
        if len(set(self.cited_fact_ids)) != len(self.cited_fact_ids):
            raise PositionNarrativeError("cited_fact_ids must be unique")
        if self.sentences and not self.cited_fact_ids:
            raise PositionNarrativeError(
                f"section {self.name} has sentences with no cited fact — 근거 없는 문장 금지"
            )
        if self.health is BriefSectionHealth.UNSUPPORTED and not self.missing_capabilities:
            raise PositionNarrativeError("UNSUPPORTED section requires missing_capabilities")
        if self.health is BriefSectionHealth.VALID and not self.sentences:
            raise PositionNarrativeError("VALID section requires at least one sentence")
        if self.health is not BriefSectionHealth.VALID and not (self.blank_reason or "").strip():
            raise PositionNarrativeError(
                f"section {self.name} is {self.health.value} and must carry a blank_reason"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "name": self.name,
            "health": self.health.value,
            "sentences": list(self.sentences),
            "cited_fact_ids": list(self.cited_fact_ids),
            "missing_capabilities": list(self.missing_capabilities),
            "blank_reason": self.blank_reason,
        }


@dataclass(frozen=True)
class PositionNarrative:
    """한 포지션의 서술 payload. 조립 시점에 자기검증한다(문장 숫자 ⊂ 인용 fact 값)."""

    position_id: str
    symbol: str
    market: str
    sleeve: str
    sleeve_source: str
    facts: tuple[PositionFact, ...]
    sections: tuple[NarrativeSection, ...]
    book_lane: str = "MAIN"
    comparison_arm: str | None = None
    display_only: bool = True
    display_only_note: str = DISPLAY_ONLY_NOTE
    authority: str = AUTHORITY
    schema_version: str = POSITION_NARRATIVE_SCHEMA

    def __post_init__(self) -> None:
        for name in ("position_id", "symbol"):
            value = getattr(self, name)
            if not isinstance(value, str) or not value.strip():
                raise PositionNarrativeError(f"{name} must be a non-empty string")
        if self.market not in SUPPORTED_MARKETS:
            raise PositionNarrativeError(f"unsupported market: {self.market!r}")
        if self.sleeve not in SLEEVES:
            raise PositionNarrativeError(f"unsupported sleeve: {self.sleeve!r}")
        if self.sleeve_source not in SLEEVE_SOURCES:
            raise PositionNarrativeError(f"unsupported sleeve_source: {self.sleeve_source!r}")
        if self.book_lane not in BOOK_LANES:
            raise PositionNarrativeError(f"unsupported book_lane: {self.book_lane!r}")
        if (self.book_lane == "COMPARISON_ARM") != (self.comparison_arm is not None):
            raise PositionNarrativeError(
                "comparison_arm must be set exactly for the COMPARISON_ARM lane"
            )
        if self.authority != AUTHORITY:
            raise PositionNarrativeError("position narrative is ADVISORY_ONLY by contract")
        if self.display_only is not True:
            raise PositionNarrativeError("position narrative is display-only by contract")
        if self.schema_version != POSITION_NARRATIVE_SCHEMA:
            raise PositionNarrativeError("unsupported position narrative schema")
        if any(not isinstance(item, PositionFact) for item in self.facts):
            raise PositionNarrativeError("facts must be PositionFact records")
        if any(not isinstance(item, NarrativeSection) for item in self.sections):
            raise PositionNarrativeError("sections must be NarrativeSection records")
        by_id = {fact.fact_id: fact for fact in self.facts}
        if len(by_id) != len(self.facts):
            raise PositionNarrativeError("fact_id must be unique within a narrative")
        if tuple(section.name for section in self.sections) != SECTION_ORDER:
            raise PositionNarrativeError(
                "sections must contain every narrative section exactly once, in canonical order"
            )
        for section in self.sections:
            allowed: set[str] = set()
            for fact_id in section.cited_fact_ids:
                fact = by_id.get(fact_id)
                if fact is None:
                    raise PositionNarrativeError(
                        f"section {section.name} cites an undeclared fact: {fact_id!r}"
                    )
                allowed |= _number_tokens(fact.render())
            for sentence in section.sentences:
                unsourced = _number_tokens(sentence) - allowed
                if unsourced:
                    raise PositionNarrativeError(
                        f"section {section.name} sentence carries numbers that no cited fact "
                        f"produced: {sorted(unsourced)}"
                    )

    def coverage(self) -> dict[str, Any]:
        """서술 커버리지 ``n/6`` — 분자 = 실데이터로 채워진(VALID) 섹션 수. 파생값·부수효과 0.

        화면 헤더가 "6섹션 중 몇 개가 실제로 채워졌나"를 한 눈에 보게 하는 축이다. 채워지지 않은
        섹션 이름도 같이 낸다 — 숫자만 주면 "무엇이 비었나"를 다시 펼쳐야 알 수 있다.
        """
        filled = [
            section.name for section in self.sections
            if section.health is BriefSectionHealth.VALID
        ]
        unfilled = [
            section.name for section in self.sections
            if section.health is not BriefSectionHealth.VALID
        ]
        return {
            "filled": len(filled),
            "total": len(SECTION_ORDER),
            "basis": NARRATIVE_COVERAGE_BASIS,
            "filled_sections": filled,
            "unfilled_sections": unfilled,
        }

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "position_id": self.position_id,
            "symbol": self.symbol,
            "market": self.market,
            "sleeve": self.sleeve,
            "sleeve_source": self.sleeve_source,
            "book_lane": self.book_lane,
            "comparison_arm": self.comparison_arm,
            "authority": self.authority,
            "display_only": self.display_only,
            "display_only_note": self.display_only_note,
            "facts": [fact.to_dict() for fact in self.facts],
            "sections": [section.to_dict() for section in self.sections],
            # 파생 커버리지(저장값 아님 — round-trip 시 sections 에서 다시 계산된다).
            "coverage": self.coverage(),
        }


def parse_position_narrative(raw: object) -> PositionNarrative:
    """``to_dict`` 산출물 → 계약 객체(round-trip). 손상 입력을 조용히 통과시키지 않는다."""
    if not isinstance(raw, dict):
        raise PositionNarrativeError("position narrative must be an object")
    try:
        facts = tuple(
            PositionFact(
                fact_id=str(item["fact_id"]),
                label=str(item["label"]),
                value=item["value"],
                unit=None if item.get("unit") is None else str(item["unit"]),
                source=str(item["source"]),
            )
            for item in raw["facts"]
        )
        sections = tuple(
            NarrativeSection(
                name=str(item["name"]),
                health=BriefSectionHealth(str(item["health"])),
                sentences=tuple(str(value) for value in item.get("sentences", ())),
                cited_fact_ids=tuple(str(value) for value in item.get("cited_fact_ids", ())),
                missing_capabilities=tuple(
                    str(value) for value in item.get("missing_capabilities", ())
                ),
                blank_reason=(
                    None if item.get("blank_reason") is None else str(item["blank_reason"])
                ),
            )
            for item in raw["sections"]
        )
        return PositionNarrative(
            position_id=str(raw["position_id"]),
            symbol=str(raw["symbol"]),
            market=str(raw["market"]),
            sleeve=str(raw["sleeve"]),
            sleeve_source=str(raw["sleeve_source"]),
            facts=facts,
            sections=sections,
            book_lane=str(raw.get("book_lane", "MAIN")),
            comparison_arm=(
                None if raw.get("comparison_arm") is None else str(raw["comparison_arm"])
            ),
            display_only=bool(raw.get("display_only", True)),
            display_only_note=str(raw.get("display_only_note", DISPLAY_ONLY_NOTE)),
            authority=str(raw.get("authority", AUTHORITY)),
            schema_version=str(raw.get("schema_version", POSITION_NARRATIVE_SCHEMA)),
        )
    except PositionNarrativeError:
        raise
    except (KeyError, TypeError, ValueError) as exc:
        raise PositionNarrativeError(f"corrupt position narrative: {exc}") from exc


# ── 값 추출 도우미(손상 입력은 "정상 0" 으로 접지 않고 값 부재로 다룬다) ─────────────────────


def _finite(value: object) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    return number if math.isfinite(number) else None


def _int(value: object) -> int | None:
    if isinstance(value, bool) or not isinstance(value, int):
        return None
    return value


def _str(value: object) -> str | None:
    if not isinstance(value, str) or not value.strip():
        return None
    return value.strip()


def _str_list(value: object, *, limit: int = 12) -> list[str] | None:
    if not isinstance(value, (list, tuple)):
        return None
    items = [item.strip() for item in value if isinstance(item, str) and item.strip()]
    return items[:limit] if items else None


def _dict(value: object) -> dict[str, Any] | None:
    return value if isinstance(value, dict) else None


class _FactBook:
    """fact 수집기. **값이 없으면 fact 를 만들지 않고** ``None`` 을 돌려준다(날조 방지 1층)."""

    def __init__(self) -> None:
        self._facts: dict[str, PositionFact] = {}

    def add(
        self, fact_id: str, label: str, value: Any, source: str, *, unit: str | None = None
    ) -> str | None:
        if value is None:
            return None
        if isinstance(value, float) and not math.isfinite(value):
            return None
        if isinstance(value, str):
            value = value.strip()
            if not value:
                return None
        if isinstance(value, (list, tuple)):
            value = list(value)
            if not value:
                return None
        existing = self._facts.get(fact_id)
        if existing is not None:
            if existing.value != value or existing.source != source:
                raise PositionNarrativeError(f"conflicting fact for {fact_id!r}")
            return fact_id
        self._facts[fact_id] = PositionFact(
            fact_id=fact_id, label=label, value=value, unit=unit, source=source
        )
        return fact_id

    def text(self, fact_id: str) -> str:
        return self._facts[fact_id].render()

    def tuple(self) -> tuple[PositionFact, ...]:
        return tuple(self._facts.values())


class _Draft:
    """한 섹션의 문장·인용·결손 사유를 모으는 작업대. 인용 없는 문장은 계약이 거부한다."""

    def __init__(self, name: str) -> None:
        self.name = name
        self.sentences: list[str] = []
        self.cited: list[str] = []
        self.gaps: list[str] = []

    def cite(self, *fact_ids: str | None) -> None:
        for fact_id in fact_ids:
            if fact_id is not None and fact_id not in self.cited:
                self.cited.append(fact_id)

    def say(self, sentence: str, *fact_ids: str | None) -> None:
        self.cite(*fact_ids)
        self.sentences.append(sentence)

    def gap(self, reason: str) -> None:
        if reason not in self.gaps:
            self.gaps.append(reason)

    def build(
        self,
        *,
        empty_reason: str,
        missing_capabilities: tuple[str, ...] = (),
        health: BriefSectionHealth | None = None,
    ) -> NarrativeSection:
        if health is None:
            health = BriefSectionHealth.VALID if self.sentences else BriefSectionHealth.EMPTY
        elif health is BriefSectionHealth.VALID and not self.sentences:
            health = BriefSectionHealth.EMPTY
        if health is BriefSectionHealth.VALID:
            blank = " ".join(self.gaps) or None
        else:
            blank = " ".join([*self.gaps, empty_reason])
        return NarrativeSection(
            name=self.name,
            health=health,
            sentences=tuple(self.sentences),
            cited_fact_ids=tuple(self.cited),
            missing_capabilities=missing_capabilities,
            blank_reason=blank,
        )


# ── 경로 실명 도우미 ─────────────────────────────────────────────────────────────────────


def _pos_src(market: str, field: str) -> str:
    """포지션 **원장** 필드 경로(KR 은 레코드의 ``position`` 하위, US 는 flat 스키마)."""
    if market == "KR":
        return f"shadow_book.positions[<key>].position.{field}"
    return f"us_shadow_book.positions[<key>].{field}"


def _book_src(market: str, field: str) -> str:
    """포지션 레코드 상위(=``position`` 밖) 원장 필드 경로."""
    if market == "KR":
        return f"shadow_book.positions[<key>].{field}"
    return f"us_shadow_book.positions[<key>].{field}"


def _row_src(market: str, field: str) -> str:
    """표면/판독에서 **파생**된 행 필드 경로(원장 원본이 아님을 뿌리 이름으로 구분한다)."""
    if market == "KR":
        return f"shadow_positions.rows[<position_id>].{field}"
    return f"us_shadow_perf.open_positions[<trade_id>].{field}"


_SCENARIO_SRC = "scenario_evaluations[<request_id>].{}"
_CANDIDATE_SRC = "candidates[<symbol>].{}"
_THESIS_SRC = "portfolio_targets.targets[<symbol>].exit_thesis.{}"
_TARGET_SRC = "portfolio_targets.targets[<symbol>].{}"
_REVIEW_POS_SRC = "portfolio_review.rows[<symbol>].position.{}"


# ── identity 게이트 ──────────────────────────────────────────────────────────────────────


def _candidate_reject_reason(
    row: dict[str, Any], item: dict[str, Any] | None, *, market: str
) -> str | None:
    """진입 당시 후보인지 판정. ``None`` = 채택 · 문자열 = 기각 사유(그 사유가 화면에 남는다).

    대조 축 = 포지션의 ``originating_scenario_id``/``originating_scenario_revision`` ↔ 후보의
    ``scenario_match_set.outcomes[]`` + ``bar_revision`` + ``symbol``. 포지션의
    ``scenario_revision`` 은 :class:`ScenarioHypothesis` 의 ``revision`` 과 같은 값이다
    (``trade/entry/scenario_intake.py`` · ``trade/entry/scenario_queue.py`` ·
    ``trade/infra/runtime/shadow_approval.py`` 가 모두 ``revision`` 을 그대로 스탬프한다).
    """
    if item is None:
        return None
    if market != "KR":
        return "미장 행에는 후보 thesis 축이 배선돼 있지 않아 후보를 붙이지 않습니다."
    if _str(item.get("symbol")) != _str(row.get("symbol")):
        return "후보의 종목이 이 포지션과 달라 붙이지 않습니다."
    scenario_id = _str(row.get("originating_scenario_id"))
    if scenario_id is None:
        return (
            "포지션에 원 시나리오 식별자가 없어 진입 당시 후보와 대조할 수 없습니다 — "
            "오늘 후보 파일로 대체하지 않습니다."
        )
    revision = _str(row.get("originating_scenario_revision"))
    match_set = _dict(item.get("scenario_match_set"))
    outcomes = match_set.get("outcomes") if match_set else None
    matched = False
    if isinstance(outcomes, list):
        for outcome in outcomes:
            if not isinstance(outcome, dict):
                continue
            if _str(outcome.get("scenario_id")) != scenario_id:
                continue
            if revision is not None and _str(outcome.get("revision")) != revision:
                continue
            matched = True
            break
    if not matched:
        return (
            "후보의 시나리오 식별자가 이 포지션의 원 시나리오와 일치하지 않습니다 — "
            "오늘 후보 값으로 진입 당시 논지를 대체하지 않습니다."
        )
    row_bar = _str(row.get("bar_revision"))
    item_bar = _str(item.get("bar_revision"))
    if row_bar is not None and item_bar is not None and row_bar != item_bar:
        return (
            "후보의 봉 개정판이 진입 당시와 달라 같은 스캔 산출이 아닙니다 — "
            "오늘 후보 값으로 대체하지 않습니다."
        )
    return None


def _sleeve(row: dict[str, Any]) -> tuple[str, str]:
    """``style_at_entry`` → (sleeve, sleeve_source). 부재면 ``UNKNOWN``(``DAY`` 로 접지 않는다)."""
    raw = row.get("style_at_entry")
    if raw is None:
        return "UNKNOWN", "MISSING"
    text = _str(raw)
    if text is None:
        return "UNKNOWN", "UNRECOGNIZED"
    style = text.upper()
    if style in ("DAY", "SWING"):
        return style, "POSITION_STYLE_AT_ENTRY"
    return "UNKNOWN", "UNRECOGNIZED"


def _book_lane(row: dict[str, Any]) -> tuple[str, str | None]:
    """비교군(counterfactual arm) 행 각인. 값이 있으면 **본장부가 아니다**로 보수적으로 판정한다.

    어휘 = ``trade/shared/contracts/shadow_comparison.py`` ``ShadowComparisonArm``. 모르는
    문자열이라도 lane 은 ``COMPARISON_ARM`` 으로 유지한다 — 모르는 arm 을 본장부로 강등하는 것이
    반대 방향의 실수보다 훨씬 나쁘다.
    """
    arm = _str(row.get("comparison_arm"))
    if arm is None:
        return "MAIN", None
    return "COMPARISON_ARM", arm


# ── 섹션 조립 ────────────────────────────────────────────────────────────────────────────


def _entry_rationale(
    draft: _Draft,
    facts: _FactBook,
    row: dict[str, Any],
    scenario: dict[str, Any] | None,
    candidate: dict[str, Any] | None,
    core: dict[str, Any] | None,
    *,
    market: str,
    money: str,
    word: str,
    candidate_reject: str | None,
) -> NarrativeSection:
    entry_value = _finite(row.get("actual_avg_entry" if market == "KR" else "avg_price_usd"))
    if entry_value is None and market == "KR":
        entry_value = _finite(row.get("entry_price"))
    entry = facts.add(
        "entry_price",
        "실체결 평단",
        entry_value,
        _pos_src(market, "entry_price" if market == "KR" else "avg_price"),
        unit=money,
    )
    qty = facts.add(
        "qty_initial",
        "최초 수량",
        _int(row.get("qty_initial")) if market == "KR" else _int(row.get("qty")),
        _pos_src(market, "qty_initial" if market == "KR" else "qty"),
        unit="주",
    )
    strategy = facts.add(
        "strategy_id", "전략", _str(row.get("strategy_id")), _pos_src(market, "strategy_id")
    )
    playbook_value = _str(row.get("playbook"))
    playbook_source = _pos_src(market, "playbook")
    if playbook_value is None and scenario is not None:
        playbook_value = _str(scenario.get("playbook"))
        playbook_source = _SCENARIO_SRC.format("playbook")
    playbook = facts.add("playbook", "플레이북", playbook_value, playbook_source)
    situation = facts.add(
        "situation", "국면", _str(row.get("situation")), _row_src(market, "situation")
    )

    if playbook and situation:
        draft.say(
            f"{facts.text(playbook)} 플레이북의 {facts.text(situation)} 국면 셋업으로 진입했습니다.",
            playbook,
            situation,
        )
    elif playbook:
        draft.say(f"{facts.text(playbook)} 플레이북 셋업으로 진입했습니다.", playbook)
    elif strategy:
        draft.say(f"{facts.text(strategy)} 전략으로 진입했습니다.", strategy)
    else:
        draft.gap("전략·플레이북 라벨이 원장에 없어 셋업 성격을 말하지 않습니다.")

    if entry and qty:
        draft.say(
            f"실체결 평단은 {facts.text(entry)}{word}, 최초 수량은 {facts.text(qty)}주입니다.",
            entry,
            qty,
        )
    elif entry:
        draft.say(f"실체결 평단은 {facts.text(entry)}{word}입니다.", entry)
    else:
        draft.gap("실체결 평단이 원장에 없습니다.")

    if market == "US":
        entry_ts = facts.add(
            "entry_ts", "진입 시각", _str(row.get("entry_ts")), _pos_src(market, "entry_ts")
        )
        entry_date = facts.add(
            "entry_trading_date",
            "진입 거래일",
            _str(row.get("entry_trading_date")),
            _pos_src(market, "entry_trading_date"),
        )
        if entry_ts and entry_date:
            draft.say(
                f"진입 시각은 {facts.text(entry_ts)}이고 거래일은 {facts.text(entry_date)}입니다.",
                entry_ts,
                entry_date,
            )
        elif entry_ts:
            draft.say(f"진입 시각은 {facts.text(entry_ts)}입니다.", entry_ts)

    if candidate is not None:
        thesis = facts.add(
            "candidate_thesis_text",
            "진입 당시 감시 논지",
            _str(candidate.get("thesis_text")),
            _CANDIDATE_SRC.format("thesis_text"),
        )
        thesis_state = facts.add(
            "candidate_thesis_state",
            "논지 성숙도",
            _str(candidate.get("thesis_state")),
            _CANDIDATE_SRC.format("thesis_state"),
        )
        expected = facts.add(
            "candidate_expected_path",
            "기대 경로",
            _str(candidate.get("expected_path")),
            _CANDIDATE_SRC.format("expected_path"),
        )
        scan_label = facts.add(
            "candidate_scan_strategy",
            "스캔 전략",
            _str(candidate.get("scan_strategy")),
            _CANDIDATE_SRC.format("scan_strategy"),
        )
        entry_label = facts.add(
            "candidate_entry_strategy",
            "진입 전략 라벨",
            _str(candidate.get("entry_strategy")),
            _CANDIDATE_SRC.format("entry_strategy"),
        )
        if thesis and thesis_state:
            draft.say(
                f"진입 당시 감시 논지는 “{facts.text(thesis)}”이고 성숙도는 "
                f"{facts.text(thesis_state)} 입니다.",
                thesis,
                thesis_state,
            )
        elif thesis:
            draft.say(f"진입 당시 감시 논지는 “{facts.text(thesis)}” 입니다.", thesis)
        else:
            draft.gap("진입 당시 후보에 감시 논지 문장이 없습니다.")
        if scan_label and entry_label:
            draft.say(
                f"{facts.text(scan_label)} 검색식이 뽑았고 진입 대기 라벨은 "
                f"{facts.text(entry_label)} 입니다.",
                scan_label,
                entry_label,
            )
        if expected:
            draft.say(f"진입 당시 기대한 경로는 {facts.text(expected)} 입니다.", expected)
    elif candidate_reject is not None:
        draft.gap(candidate_reject)
    else:
        draft.gap("진입 당시 후보 행이 함께 전달되지 않아 감시 논지를 싣지 않습니다.")

    if core is not None:
        core_thesis = _dict(core.get("exit_thesis"))
        note = facts.add(
            "core_thesis_note",
            "편입 논지",
            _str(core_thesis.get("thesis_note")) if core_thesis else None,
            _THESIS_SRC.format("thesis_note"),
        )
        added = facts.add(
            "core_added_date",
            "편입일",
            _str(core.get("added_date")),
            _TARGET_SRC.format("added_date"),
        )
        reasons = facts.add(
            "core_reason_labels",
            "편입 사유",
            _str_list(core.get("reason_labels")),
            _TARGET_SRC.format("reason_codes"),
        )
        if note:
            draft.say(f"편입 논지는 “{facts.text(note)}”입니다.", note)
        elif _str(core.get("exit_thesis_blank_reason")):
            draft.gap(str(core["exit_thesis_blank_reason"]))
        if added and reasons:
            draft.say(
                f"편입일은 {facts.text(added)}이고 편입 사유는 {facts.text(reasons)}입니다.",
                added,
                reasons,
            )
        elif added:
            draft.say(f"편입일은 {facts.text(added)}입니다.", added)

    return draft.build(
        empty_reason=(
            "진입 근거를 말할 원장 사실이 하나도 없습니다 — 평단·전략·논지 중 어느 것도 전달된 "
            "행에 없습니다."
        )
    )


def _original_scenario(
    draft: _Draft,
    facts: _FactBook,
    row: dict[str, Any],
    detail: dict[str, Any] | None,
    scenario: dict[str, Any] | None,
    *,
    market: str,
    word: str,
) -> NarrativeSection:
    if market != "KR":
        stop = facts.add(
            "us_plan_stop",
            "계획 손절가",
            _finite(row.get("stop_usd")),
            _pos_src(market, "stop"),
            unit="USD",
        )
        if stop:
            draft.say(
                f"미장 원장에는 계획 손절가 {facts.text(stop)}{word}만 있고 진입 시나리오 pin 은 "
                f"없습니다.",
                stop,
            )
        return draft.build(
            health=BriefSectionHealth.UNSUPPORTED,
            missing_capabilities=("us_scenario_pin",),
            empty_reason=(
                "미장 섀도우 원장에는 진입 시나리오를 pin 하는 축이 아직 없습니다 — 현재 포지션·"
                "오늘 가격에서 계획을 되만들지 않습니다."
            ),
        )
    status = _str((detail or {}).get("originating_scenario_status")) or "MISSING"
    if scenario is None:
        return draft.build(
            empty_reason=(
                f"원 시나리오가 원장에 pin 돼 있지 않습니다(상태 {status}). 현재 포지션·오늘 "
                f"가격에서 계획을 되만들지 않습니다."
            )
        )
    scenario_id = facts.add(
        "scenario_id",
        "시나리오",
        _str(scenario.get("scenario_id")),
        _SCENARIO_SRC.format("scenario_id"),
    )
    revision = facts.add(
        "scenario_revision",
        "시나리오 개정판",
        _str(scenario.get("scenario_revision")),
        _SCENARIO_SRC.format("scenario_revision"),
    )
    band = scenario.get("entry_band")
    band_low = band_high = None
    if isinstance(band, (list, tuple)) and len(band) == 2:
        band_low = facts.add(
            "plan_entry_low",
            "계획 진입 하단",
            _finite(band[0]),
            _SCENARIO_SRC.format("entry_band"),
            unit="KRW",
        )
        band_high = facts.add(
            "plan_entry_high",
            "계획 진입 상단",
            _finite(band[1]),
            _SCENARIO_SRC.format("entry_band"),
            unit="KRW",
        )
    plan_stop = facts.add(
        "plan_stop",
        "계획 손절가",
        _finite(scenario.get("planned_stop")),
        _SCENARIO_SRC.format("stop"),
        unit="KRW",
    )
    plan_target = facts.add(
        "plan_target",
        "계획 목표가",
        _finite(scenario.get("planned_target")),
        _SCENARIO_SRC.format("target"),
        unit="KRW",
    )
    valid_until = facts.add(
        "plan_valid_until",
        "계획 유효기한",
        _str(scenario.get("valid_until")),
        _SCENARIO_SRC.format("valid_until"),
    )
    leg_prices = None
    legs = scenario.get("legs")
    if isinstance(legs, list):
        prices = [
            price
            for price in (
                _finite(leg.get("entry_price")) for leg in legs if isinstance(leg, dict)
            )
            if price is not None
        ]
        if prices:
            leg_prices = facts.add(
                "plan_ladder_prices",
                "계획 사다리 진입가",
                prices,
                _SCENARIO_SRC.format("legs"),
                unit="KRW",
            )
            facts.add(
                "plan_ladder_count",
                "계획 사다리 지점 수",
                len(prices),
                _SCENARIO_SRC.format("legs"),
            )

    if scenario_id and revision:
        draft.say(
            f"이 포지션에 pin 된 계획은 {facts.text(scenario_id)}(개정판 "
            f"{facts.text(revision)})입니다.",
            scenario_id,
            revision,
        )
    elif scenario_id:
        draft.say(f"이 포지션에 pin 된 계획은 {facts.text(scenario_id)}입니다.", scenario_id)

    if band_low and band_high:
        draft.say(
            f"계획 진입 구간은 {facts.text(band_low)}{word}~{facts.text(band_high)}{word} 이었습니다.",
            band_low,
            band_high,
        )
    if plan_stop and plan_target:
        draft.say(
            f"계획 손절은 {facts.text(plan_stop)}{word}, 계획 목표는 "
            f"{facts.text(plan_target)}{word} 이었습니다.",
            plan_stop,
            plan_target,
        )
    elif plan_stop:
        draft.say(f"계획 손절은 {facts.text(plan_stop)}{word} 이었습니다.", plan_stop)
        draft.gap("계획 목표가는 pin 된 시나리오에 없습니다(목표 없이 승인된 계획).")
    if leg_prices:
        draft.say(
            f"계획된 사다리 진입 지점({word})은 {facts.text(leg_prices)} 입니다.", leg_prices
        )
    if valid_until:
        draft.say(f"이 계획의 유효기한은 {facts.text(valid_until)} 입니다.", valid_until)

    return draft.build(empty_reason="pin 된 시나리오에서 읽을 수 있는 계획 좌표가 없습니다.")


def _current_state(
    draft: _Draft,
    facts: _FactBook,
    row: dict[str, Any],
    detail: dict[str, Any] | None,
    core: dict[str, Any] | None,
    *,
    market: str,
    money: str,
    word: str,
    lane: str,
    arm: str | None,
) -> NarrativeSection:
    ro = "으로" if word == "원" else "로"  # 조사 일치(자음 뒤 "으로" · 모음 뒤 "로")
    state = (
        facts.add(
            "position_state",
            "포지션 상태",
            _str(row.get("position_state")),
            _pos_src(market, "state"),
        )
        if market == "KR"
        else None
    )
    qty_open = facts.add(
        "qty_open",
        "현재 보유 수량",
        _int(row.get("qty_open")) if market == "KR" else _int(row.get("qty")),
        _pos_src(market, "qty_open" if market == "KR" else "qty"),
        unit="주",
    )
    mark_value = _finite(row.get("current_price" if market == "KR" else "last_price_usd"))
    mark = facts.add(
        "current_price",
        "최근 관측가",
        mark_value,
        _book_src(market, "last_seen_price" if market == "KR" else "last_price"),
        unit=money,
    )
    active_value = _finite(row.get("active_sl") if market == "KR" else row.get("stop_usd"))
    active_stop = facts.add(
        "active_stop",
        "현재 손절가",
        active_value,
        _pos_src(market, "current_stop" if market == "KR" else "stop"),
        unit=money,
    )
    initial_value = _finite(row.get("initial_stop"))
    initial_stop = facts.add(
        "initial_stop", "최초 손절가", initial_value, _pos_src(market, "initial_stop"), unit=money
    )

    if state and qty_open:
        draft.say(
            f"현재 상태는 {facts.text(state)}이고 보유 수량은 {facts.text(qty_open)}주입니다.",
            state,
            qty_open,
        )
    elif qty_open:
        draft.say(f"현재 보유 수량은 {facts.text(qty_open)}주입니다.", qty_open)
    elif state:
        draft.say(f"현재 상태는 {facts.text(state)}입니다.", state)

    if mark:
        draft.say(f"최근 관측가는 {facts.text(mark)}{word}입니다.", mark)
    else:
        draft.gap("최근 관측 마크가 없어 현재가를 표시하지 않습니다(가격을 지어내지 않습니다).")

    invariants = _dict((detail or {}).get("invariants"))
    stop_monotonic = invariants.get("stop_monotonic") if invariants else None
    if active_stop and initial_stop:
        if stop_monotonic is False or (
            active_value is not None and initial_value is not None and active_value < initial_value
        ):
            flag = facts.add(
                "stop_monotonic",
                "손절 단조 불변식",
                False,
                "position_detail.invariants.stop_monotonic",
            )
            draft.say(
                f"현재 손절가 {facts.text(active_stop)}{word}가 최초 {facts.text(initial_stop)}"
                f"{word}보다 낮습니다 — 손절 하향 금지 불변식과 어긋난 원장 사실입니다.",
                active_stop,
                initial_stop,
                flag,
            )
        elif (
            active_value is not None
            and initial_value is not None
            and active_value > initial_value
        ):
            draft.say(
                f"손절가는 최초 {facts.text(initial_stop)}{word}에서 현재 "
                f"{facts.text(active_stop)}{word}{ro} 올라왔습니다.",
                initial_stop,
                active_stop,
            )
        else:
            draft.say(
                f"손절가는 최초 {facts.text(initial_stop)}{word} 그대로입니다.", initial_stop
            )
    elif active_stop:
        draft.say(f"현재 손절가는 {facts.text(active_stop)}{word}입니다.", active_stop)
    else:
        draft.gap("손절가가 원장에 없습니다.")

    if market == "KR" and row.get("plan_stop_divergent") is True:
        executed_plan_stop = facts.add(
            "executed_vs_plan_stop",
            "계획 손절가(대조)",
            _finite(row.get("plan_stop")),
            _row_src(market, "plan_stop"),
            unit=money,
        )
        divergence = facts.add(
            "plan_stop_divergence_pct",
            "계획 대비 손절 괴리",
            _finite(row.get("plan_stop_divergence_pct")),
            _row_src(market, "plan_stop_divergence_pct"),
            unit="%",
        )
        if executed_plan_stop and divergence:
            draft.say(
                f"계획 손절 {facts.text(executed_plan_stop)}{word} 대비 집행 손절이 "
                f"{facts.text(divergence)}% 어긋나 있습니다.",
                executed_plan_stop,
                divergence,
            )

    if market == "US":
        upnl = facts.add(
            "unrealized_usd",
            "미실현 손익",
            _finite(row.get("unrealized_usd")),
            _row_src(market, "unrealized_usd"),
            unit="USD",
        )
        upct = facts.add(
            "unrealized_pct",
            "미실현 수익률",
            _finite(row.get("unrealized_pct")),
            _row_src(market, "unrealized_pct"),
            unit="%",
        )
        if upnl and upct:
            draft.say(
                f"미실현 손익은 {facts.text(upnl)}{word}({facts.text(upct)}%)입니다.", upnl, upct
            )
        elif upnl:
            draft.say(f"미실현 손익은 {facts.text(upnl)}{word}입니다.", upnl)

    pending = row.get("pending_effects")
    kinds = None
    if isinstance(pending, list):
        kinds = _str_list([item.get("kind") for item in pending if isinstance(item, dict)])
    pending_fact = facts.add(
        "pending_effects", "대기 중인 효과", kinds, _book_src(market, "pending_exit")
    )
    if pending_fact:
        draft.say(f"대기 중인 효과는 {facts.text(pending_fact)}입니다.", pending_fact)

    if lane == "COMPARISON_ARM" and arm is not None:
        arm_fact = facts.add("comparison_arm", "비교군", arm, _row_src(market, "comparison_arm"))
        draft.say(
            f"이 행은 비교군 장부({facts.text(arm_fact)})이며 본장부 보유가 아닙니다.", arm_fact
        )

    core_position = _dict(core.get("position")) if core is not None else None
    if core_position is not None:
        core_qty = facts.add(
            "core_quantity",
            "CORE 보유 수량",
            _int(core_position.get("quantity")),
            _REVIEW_POS_SRC.format("quantity"),
            unit="주",
        )
        core_value = facts.add(
            "core_market_value_krw",
            "CORE 평가금액",
            _finite(core_position.get("market_value_krw")),
            _REVIEW_POS_SRC.format("market_value_krw"),
            unit="KRW",
        )
        core_return = facts.add(
            "core_return_pct",
            "CORE 취득 대비 수익률",
            _finite(core_position.get("return_pct")),
            _REVIEW_POS_SRC.format("return_pct"),
            unit="%",
        )
        if core_qty and core_value:
            draft.say(
                f"CORE 장부 보유는 {facts.text(core_qty)}주, 평가금액 "
                f"{facts.text(core_value)}원입니다.",
                core_qty,
                core_value,
            )
        if core_return:
            draft.say(f"취득 대비 수익률은 {facts.text(core_return)}%입니다.", core_return)
        elif _str(core_position.get("return_blank_reason")):
            draft.gap(str(core_position["return_blank_reason"]))
        elif _str(core_position.get("blank_reason")):
            draft.gap(str(core_position["blank_reason"]))

    return draft.build(empty_reason="현재 상태를 말할 원장 사실이 전달된 행에 없습니다.")


def _invalidation(
    draft: _Draft,
    facts: _FactBook,
    row: dict[str, Any],
    scenario: dict[str, Any] | None,
    candidate: dict[str, Any] | None,
    core: dict[str, Any] | None,
    *,
    market: str,
    word: str,
    candidate_reject: str | None,
) -> NarrativeSection:
    ro = "으로" if word == "원" else "로"  # 조사 일치(자음 뒤 "으로" · 모음 뒤 "로")
    if market != "KR":
        stop = facts.add(
            "us_plan_stop",
            "계획 손절가",
            _finite(row.get("stop_usd")),
            _pos_src(market, "stop"),
            unit="USD",
        )
        if stop:
            draft.say(
                f"논지 무효화 축은 미장에 아직 배선돼 있지 않고, 원장에는 기계적 손절가 "
                f"{facts.text(stop)}{word}만 있습니다.",
                stop,
            )
        return draft.build(
            health=BriefSectionHealth.UNSUPPORTED,
            missing_capabilities=("us_candidate_thesis", "us_scenario_pin"),
            empty_reason=(
                "미장 행에는 후보 논지도 시나리오 pin 도 없어 무효화 조건을 낼 축이 없습니다."
            ),
        )

    if scenario is not None:
        predicates = _str_list(scenario.get("invalidation_predicates"))
        pred_fact = facts.add(
            "plan_invalidation_predicates",
            "계획 무효화 조건",
            predicates,
            _SCENARIO_SRC.format("invalidation_predicates"),
        )
        count_fact = facts.add(
            "plan_invalidation_count",
            "계획 무효화 조건 수",
            len(predicates) if predicates else None,
            _SCENARIO_SRC.format("invalidation_predicates"),
        )
        if pred_fact and count_fact:
            draft.say(
                f"계획에 박힌 무효화 조건은 {facts.text(count_fact)}건입니다: "
                f"{facts.text(pred_fact)}.",
                count_fact,
                pred_fact,
            )
        else:
            draft.gap("pin 된 시나리오에 무효화 조건 목록이 비어 있습니다.")
    else:
        draft.gap("원 시나리오 pin 이 없어 계획 무효화 조건을 읽을 수 없습니다.")

    if candidate is not None:
        conditions = facts.add(
            "candidate_invalidation",
            "진입 당시 무효화 조건",
            _str_list(candidate.get("invalidation")),
            _CANDIDATE_SRC.format("invalidation"),
        )
        chase_cap = facts.add(
            "do_not_chase_above",
            "추격 상한가",
            _finite(candidate.get("do_not_chase_above")),
            _CANDIDATE_SRC.format("do_not_chase_above"),
            unit="KRW",
        )
        if conditions:
            draft.say(
                f"진입 당시 후보가 든 무효화 조건은 {facts.text(conditions)}입니다.", conditions
            )
        if chase_cap:
            draft.say(
                f"추격 상한가는 {facts.text(chase_cap)}{word}{ro} 계획돼 있었습니다.", chase_cap
            )
    elif candidate_reject is not None:
        draft.gap(candidate_reject)

    if core is not None:
        core_thesis = _dict(core.get("exit_thesis"))
        note = facts.add(
            "core_invalidation_note",
            "편입 무효화 메모",
            _str(core_thesis.get("invalidation_note")) if core_thesis else None,
            _THESIS_SRC.format("invalidation_note"),
        )
        if note:
            draft.say(
                f"편입 시 적어둔 무효화 조건은 “{facts.text(note)}”입니다(사람이 읽고 판단하는 "
                f"자유문이며 기계 판정이 아닙니다).",
                note,
            )

    return draft.build(
        empty_reason=(
            "무효화 조건이 어느 원장에도 없습니다 — 계획 pin·진입 당시 후보·편입 메모 중 어느 "
            "것도 값을 주지 않았습니다."
        )
    )


def _next_action(
    draft: _Draft,
    facts: _FactBook,
    row: dict[str, Any],
    scenario: dict[str, Any] | None,
    core: dict[str, Any] | None,
    *,
    market: str,
    word: str,
) -> NarrativeSection:
    policy = facts.add(
        "target_policy",
        "목표 운용 정책",
        _str(row.get("target_policy")),
        _row_src(market, "target_policy"),
    )
    if policy:
        draft.say(f"목표 운용 정책은 {facts.text(policy)}입니다.", policy)

    if market == "KR" and scenario is not None:
        target = facts.add(
            "plan_target",
            "계획 목표가",
            _finite(scenario.get("planned_target")),
            _SCENARIO_SRC.format("target"),
            unit="KRW",
        )
        if target:
            draft.say(f"계획 목표가는 {facts.text(target)}{word}입니다.", target)
    elif market == "US":
        target = facts.add(
            "us_plan_target",
            "계획 목표가",
            _finite(row.get("target_usd")),
            _pos_src(market, "target"),
            unit="USD",
        )
        if target:
            draft.say(f"계획 목표가는 {facts.text(target)}{word}입니다.", target)

    core_thesis = _dict(core.get("exit_thesis")) if core is not None else None
    if core_thesis is not None:
        core_target = facts.add(
            "core_target_price_krw",
            "계획 익절 목표가",
            _finite(core_thesis.get("target_price_krw")),
            _THESIS_SRC.format("target_price_krw"),
            unit="KRW",
        )
        action = facts.add(
            "core_target_action",
            "도달 시 행동",
            _str(core_thesis.get("target_action_label")) or _str(core_thesis.get("target_action")),
            _THESIS_SRC.format("target_action"),
        )
        due = facts.add(
            "core_review_due_date",
            "재평가 기한",
            _str(core_thesis.get("review_due_date")),
            _THESIS_SRC.format("review_horizon_days"),
        )
        if core_target and action:
            draft.say(
                f"계획 익절 목표가는 {facts.text(core_target)}원이고 도달 시 계획된 행동은 "
                f"{facts.text(action)} 입니다.",
                core_target,
                action,
            )
        elif core_target:
            draft.say(f"계획 익절 목표가는 {facts.text(core_target)}원입니다.", core_target)
        if due:
            draft.say(f"재평가 기한은 {facts.text(due)}입니다.", due)

    if draft.sentences:
        draft.sentences.append(DISPLAY_ONLY_NOTE)
    return draft.build(
        empty_reason=(
            "다음 행동을 말할 계획이 원장에 없습니다 — 목표 정책·계획 목표가·편입 익절 계획 중 "
            "어느 것도 전달된 행에 없습니다. " + DISPLAY_ONLY_NOTE
        )
    )


def _r_progress(
    draft: _Draft,
    facts: _FactBook,
    row: dict[str, Any],
    *,
    market: str,
    money: str,
    word: str,
) -> NarrativeSection:
    if _finite(row.get("current_price" if market == "KR" else "last_price_usd")) is None:
        return draft.build(
            empty_reason=(
                "최근 관측 마크가 없어 리스크 단위 진행을 계산하지 않습니다 — 취득가로 평가하면 "
                "진행이 언제나 영으로 나와 '손익 없음'과 '관측 못 함'이 구분되지 않습니다."
            )
        )
    r_field = "r_now" if market == "KR" else "unrealized_r"
    r_now = facts.add(
        "r_now", "현재 진행", _finite(row.get(r_field)), _row_src(market, r_field), unit="R"
    )
    if r_now is None:
        return draft.build(
            empty_reason=(
                "주당 리스크(진입가 빼기 최초 손절가)를 읽을 수 없어 리스크 단위 진행이 정의되지 "
                "않습니다."
            )
        )
    draft.say(f"현재 진행은 {facts.text(r_now)}R 입니다.", r_now)

    mfe = facts.add(
        "mfe_r", "최대 유리 구간", _finite(row.get("mfe_r")), _row_src(market, "mfe_r"), unit="R"
    )
    mae = facts.add(
        "mae_r", "최대 불리 구간", _finite(row.get("mae_r")), _row_src(market, "mae_r"), unit="R"
    )
    if mfe and mae:
        draft.say(
            f"보유 중 최대 유리 구간은 {facts.text(mfe)}R, 최대 불리 구간은 "
            f"{facts.text(mae)}R 이었습니다.",
            mfe,
            mae,
        )
    elif mfe:
        draft.say(f"보유 중 최대 유리 구간은 {facts.text(mfe)}R 이었습니다.", mfe)
    else:
        draft.gap("최대 유리·불리 구간이 원장에 없습니다(구 레코드).")

    total_1r = facts.add(
        "total_1r_frozen",
        "동결 리스크 단위 금액",
        _finite(row.get("total_1r_frozen")),
        _pos_src(market, "total_1r_frozen"),
        unit=money,
    )
    if total_1r:
        draft.say(
            f"진입 시 동결한 리스크 단위 금액은 {facts.text(total_1r)}{word}입니다.", total_1r
        )

    return draft.build(empty_reason="리스크 단위 진행을 낼 값이 없습니다.")


def build_position_narrative(
    position_row: dict[str, Any],
    detail: dict[str, Any] | None = None,
    candidate_item: dict[str, Any] | None = None,
    core_review: dict[str, Any] | None = None,
    *,
    market: str,
) -> PositionNarrative:
    """보유 포지션 한 건 → 서술 payload. 순수 함수(원장 판독·네트워크·쓰기 0).

    Parameters
    ----------
    position_row
        KR = ``surface_export._shadow_position_view`` 행 · US = ``us_shadow_perf_reader._open_rows`` 행.
    detail
        ``row["_position_detail"]``. 없으면 원 시나리오 섹션은 ``EMPTY`` + 사유다.
    candidate_item
        **진입 당시** 후보 행. identity 가 안 맞으면 채택하지 않고 기각 사유만 남긴다.
    core_review
        ``portfolio_reader._review`` 의 ``rows[]`` 한 건(같은 종목의 CORE 계획·보유).
    market
        ``"KR"`` 또는 ``"US"``.
    """
    if not isinstance(position_row, dict):
        raise PositionNarrativeError("position_row must be an object")
    normalized_market = str(market or "").strip().upper()
    if normalized_market not in SUPPORTED_MARKETS:
        raise PositionNarrativeError(f"unsupported market: {market!r}")
    row = position_row
    detail_dict = _dict(detail)
    core = _dict(core_review)
    symbol = _str(row.get("symbol"))
    if symbol is None:
        raise PositionNarrativeError("position_row.symbol is required")
    position_id = _str(row.get("trade_id")) or f"MISSING_POSITION_ID:{symbol}"
    money = "KRW" if normalized_market == "KR" else "USD"
    word = "원" if normalized_market == "KR" else "달러"
    sleeve, sleeve_source = _sleeve(row)
    lane, arm = _book_lane(row)

    candidate_reject = _candidate_reject_reason(
        row, _dict(candidate_item), market=normalized_market
    )
    candidate = _dict(candidate_item) if candidate_reject is None else None
    scenario = _dict(detail_dict.get("originating_scenario")) if detail_dict else None

    facts = _FactBook()
    sections = (
        _entry_rationale(
            _Draft("ENTRY_RATIONALE"),
            facts,
            row,
            scenario,
            candidate,
            core,
            market=normalized_market,
            money=money,
            word=word,
            candidate_reject=candidate_reject,
        ),
        _original_scenario(
            _Draft("ORIGINAL_SCENARIO"),
            facts,
            row,
            detail_dict,
            scenario,
            market=normalized_market,
            word=word,
        ),
        _current_state(
            _Draft("CURRENT_STATE"),
            facts,
            row,
            detail_dict,
            core,
            market=normalized_market,
            money=money,
            word=word,
            lane=lane,
            arm=arm,
        ),
        _invalidation(
            _Draft("INVALIDATION"),
            facts,
            row,
            scenario,
            candidate,
            core,
            market=normalized_market,
            word=word,
            candidate_reject=candidate_reject,
        ),
        _next_action(
            _Draft("NEXT_ACTION"),
            facts,
            row,
            scenario,
            core,
            market=normalized_market,
            word=word,
        ),
        _r_progress(
            _Draft("R_PROGRESS"),
            facts,
            row,
            market=normalized_market,
            money=money,
            word=word,
        ),
    )
    return PositionNarrative(
        position_id=position_id,
        symbol=symbol,
        market=normalized_market,
        sleeve=sleeve,
        sleeve_source=sleeve_source,
        facts=facts.tuple(),
        sections=sections,
        book_lane=lane,
        comparison_arm=arm,
    )


__all__ = [
    "AUTHORITY",
    "BOOK_LANES",
    "DISPLAY_ONLY_NOTE",
    "NARRATIVE_COVERAGE_BASIS",
    "POSITION_NARRATIVE_SCHEMA",
    "SECTION_ORDER",
    "SLEEVES",
    "SLEEVE_SOURCES",
    "SOURCE_ROOTS",
    "SUPPORTED_MARKETS",
    "NarrativeSection",
    "PositionFact",
    "PositionNarrative",
    "PositionNarrativeError",
    "build_position_narrative",
    "parse_position_narrative",
]
