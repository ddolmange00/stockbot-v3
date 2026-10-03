"""Provider adapter 계약 (`plan/impl/IMP-50-DATA.md` §2).

provider 는 두 가지만 한다: 원문을 가져오고(`fetch`), 그 원문을 canonical 행으로 옮긴다
(`normalize`). 판단·필터링·보정은 provider 의 일이 아니다.

`RawBatch` 가 `fetched_at_ns` 와 `sha256` 을 응답 **하나마다** 들고 다니는 이유:

* `pit_available_at_ns` 는 "이 값이 우리 시스템에 알려진 순간"이고, 일봉은 장 마감 후에
  발행되므로 거래일 00:00 로 찍으면 lookahead 다(IMP-50 §13 "날짜만 아는 값을 midnight 로
  위장 금지"). 그래서 응답 수신 완료 시각을 행마다 보존한다.
* `sha256` 은 계보(`source_revisions`)의 재료다. 같은 바이트·다른 계보는 lake 가 거부하므로
  (`RetryProvenanceMismatch`), 계보는 응답에서 기계적으로 유도되어야 재실행이 멱등해진다.
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any, Protocol, runtime_checkable


class ProviderError(RuntimeError):
    """provider 쪽 실패(HTTP·인증·응답 형식·빈 응답). job 종료코드 2."""


@dataclass(frozen=True)
class RawRequest:
    """한 번의 수집 요청.

    `symbols` 가 None 이면 전체 universe 다. 빈 tuple 은 "종목 0개 요청"이라는 다른 뜻이므로
    None 으로 강등하지 않는다.
    """

    market: str
    date_iso: str
    symbols: tuple[str, ...] | None = None


@dataclass(frozen=True)
class RawPayload:
    """응답 하나. 본문은 파싱된 그대로이고 여기서 값을 고치지 않는다."""

    endpoint: str
    params: Mapping[str, str]
    body: Mapping[str, Any]
    #: 본문의 정규 JSON 직렬화 sha256 — 계보 문자열의 재료.
    sha256: str
    #: 응답 수신이 끝난 시각(UTC ns). `pit_available_at_ns` 의 근거.
    fetched_at_ns: int


@dataclass(frozen=True)
class RawBatch:
    """한 요청이 만든 응답들."""

    provider_id: str
    version: str
    request: RawRequest
    payloads: tuple[RawPayload, ...]


@runtime_checkable
class ProviderAdapter(Protocol):
    """provider 가 만족해야 하는 최소 계약.

    `fetch` 는 동기다 — one-shot 프로세스는 provider 하나만 싣고 끝나므로 event loop 를
    둘 이유가 없다(`plan/impl/IMP-50-DATA.md` §17 lifecycle).
    """

    provider_id: str
    version: str

    def fetch(self, request: RawRequest) -> RawBatch:
        """원문을 가져온다. 실패는 :class:`ProviderError`."""
        ...

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        """원문 → canonical 행 dict 목록. 계약 위반은 `ValueError`(위치 포함)."""
        ...

    def normalize_report(self, raw: RawBatch) -> Any:
        """`normalize` + 버려진 행 집계(`normalize.bars.NormalizedBars`).

        `normalize` 만 있으면 "행이 적게 왔다"가 아무 데도 남지 않는다. job manifest 가 그
        사실을 기록해야 부분 수집이 완전 수집처럼 보이지 않는다.
        """
        ...


class CallBudget:
    """한 실행의 호출 상한(관측 수집기 공통). 다 쓰면 :meth:`take` 가 False — 부르지 않는다."""

    def __init__(self, limit: int) -> None:
        if limit < 1:
            raise ProviderError(f"호출 상한은 1 이상이어야 한다: {limit}")
        self.limit = limit
        self.used = 0

    def take(self) -> bool:
        if self.used >= self.limit:
            return False
        self.used += 1
        return True


def payload_sha256(body: Mapping[str, Any]) -> str:
    """응답 본문의 정규 JSON sha256.

    키를 정렬하고 공백을 없앤 UTF-8 직렬화를 해시한다 — 같은 내용이 dict 순서 때문에 다른
    계보 문자열을 만들면 재실행이 멱등하지 않다.
    """
    canonical = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def source_revision(provider_id: str, date_iso: str, payload: RawPayload) -> str:
    """`<provider>:<date>:<endpoint>:<sha256>` — manifest 에 기록되는 계보 한 줄."""
    return f"{provider_id}:{date_iso}:{payload.endpoint}:{payload.sha256}"


def source_revisions(raw: RawBatch) -> list[str]:
    """배치 전체의 계보. 정렬 = 응답 순서와 무관하게 재실행이 같은 시퀀스를 만든다."""
    return sorted(
        source_revision(raw.provider_id, raw.request.date_iso, payload)
        for payload in raw.payloads
    )


def as_text(value: Any) -> str:
    """응답 값 → 공백 제거 문자열. 값을 만들지 않는다(None → 빈 문자열은 '부재'의 표기다)."""
    if value is None:
        return ""
    return str(value).strip()


def require_rows(block: Any, endpoint: str) -> Sequence[Mapping[str, Any]]:
    """`OutBlock_1` 류의 행 목록을 확인한다. 형식 위반은 :class:`ProviderError`."""
    if not isinstance(block, list):
        raise ProviderError(f"{endpoint}: 행 목록이 list 가 아니다 ({type(block).__name__})")
    for index, row in enumerate(block):
        if not isinstance(row, dict):
            raise ProviderError(f"{endpoint}: rows[{index}] 가 dict 가 아니다")
    return block


__all__ = [
    "CallBudget",
    "ProviderAdapter",
    "ProviderError",
    "RawBatch",
    "RawPayload",
    "RawRequest",
    "as_text",
    "payload_sha256",
    "require_rows",
    "source_revision",
    "source_revisions",
]
