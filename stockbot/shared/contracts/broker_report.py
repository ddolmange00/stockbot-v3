"""증권사 리포트 인박스 계약(``broker_report.v1``) — owner 가 직접 받은 PDF 1건의 사실 기록.

대표님 2026-08-05 지시: 증권사 리포트(KB·DB 등)를 **owner 가 개인 자격으로 다운로드**해 앱에 넣으면
봇이 읽어 매매 참고로 쓴다. 그래서 이 계약은 두 가지를 구조로 못박는다.

* **intake 네트워크 0** — 이 계약을 만드는 producer(:mod:`stockbot.analysis.broker_report_intake`)
  는 로컬 파일만 읽는다. 원문은 수동 업로드이거나 Naver Search 발견기가 공식 발행처에서 검증해
  내려받은 PDF이며, 검색 결과 페이지를 크롤링하거나 원문을 재배포하지 않는다. PDF는 삭제하지 않고
  ``processed/`` 로 옮긴다.
* **추출 실패는 실패로 남는다** — 종목·증권사·발행일·목표주가·투자의견은 전부 Optional 이고, 값이
  없으면 짝이 되는 ``*_blank_reason`` 에 사유가 남는다. PDF 레이아웃은 증권사마다 달라 확신이 없는
  값을 지어내는 순간 그 숫자가 매매 참고로 쓰인다(§3-A·§3-D 데이터 정직성).

권한 경계: 이 기록은 **advisory** 다. 주문 경로가 읽지 않으며 어떤 필드도 주문 수량·집행 지시를
담지 않는다(``target_price_krw`` 는 리포트가 그렇게 적었다는 사실이지 우리 목표가가 아니다).
"""
from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Any
from urllib.parse import urlsplit

BROKER_REPORT_SCHEMA_VERSION = "broker_report.v1"

# 종목 매칭 신뢰도. 저장 디렉토리(종목코드 또는 :data:`UNMATCHED_DIRNAME`)와 짝을 이룬다.
#   HIGH      = 본문/파일명에서 **KRX 단축코드**(6자리 숫자·대문자, 숫자 1개 이상 — ``0009K0`` 같은
#               영숫자 코드 포함, SB-60)를 찾았고 그 코드가 종목 마스터에 실존
#   MEDIUM    = 코드는 없고 **종목명 문자열**만 유일하게 일치
#   UNMATCHED = 못 찾았거나 후보가 여럿(사람이 확인 — 지어내지 않는다)
SYMBOL_CONFIDENCE_HIGH = "HIGH"
SYMBOL_CONFIDENCE_MEDIUM = "MEDIUM"
SYMBOL_CONFIDENCE_UNMATCHED = "UNMATCHED"
SYMBOL_CONFIDENCES = frozenset({
    SYMBOL_CONFIDENCE_HIGH, SYMBOL_CONFIDENCE_MEDIUM, SYMBOL_CONFIDENCE_UNMATCHED,
})

# 종목을 특정하지 못한 리포트의 저장 디렉토리 이름. 종목코드와 절대 충돌하지 않는 어휘여야 한다
# (9자 대문자 라틴, 숫자 없음 — 코드 규칙 :data:`KRX_CODE_PATTERN` 은 6자에 숫자 1개 이상이라 교집합 0).
UNMATCHED_DIRNAME = "UNMATCHED"

# KN-1 문서 종류. 인박스에는 두 종류가 섞여 들어온다 — 종목 리포트(목표가·투자의견)와 매매 기법·
# 전략 자료(특정 종목이 아니라 "어떻게 사고 파는가"). 후자는 전략 후보 추출 경로로 갈린다.
# ``UNKNOWN`` 은 실패가 아니라 **정직한 미판정**이다: 휴리스틱과 LLM 이 엇갈리면 하나를 고르지 않고
# 사람에게 보여준다(잘못 갈라 놓으면 종목 리포트에서 헛 전략이 나오거나 전략 자료가 묻힌다).
DOC_KIND_COMPANY_REPORT = "COMPANY_REPORT"
DOC_KIND_STRATEGY_MATERIAL = "STRATEGY_MATERIAL"
DOC_KIND_UNKNOWN = "UNKNOWN"
DOC_KINDS = frozenset({
    DOC_KIND_COMPANY_REPORT, DOC_KIND_STRATEGY_MATERIAL, DOC_KIND_UNKNOWN,
})

# 본문 발췌 상한(계약 고정 — producer 와 화면이 같은 상한을 본다).
TEXT_EXCERPT_MAX_CHARS = 2000


class BrokerReportContractError(ValueError):
    """계약 위반(필수 필드 부재·어휘 위반·형식 오류)."""


_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
# KRX 단축코드: 6자리 숫자·대문자, 숫자 1개 이상(SB-60 — 영숫자 코드 ``0009K0`` 를 받는다. 숫자를
# 요구하므로 ``UNMATCHED``·``NASDAQ`` 같은 대문자 낱말은 코드가 아니다). 소문자는 코드가 아니다.
KRX_CODE_PATTERN = r"(?=[A-Z]*\d)[0-9A-Z]{6}"
_SYMBOL_RE = re.compile(rf"^{KRX_CODE_PATTERN}$")
_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


def _opt_str(raw: Any, name: str, *, limit: int = 500) -> str | None:
    if raw is None:
        return None
    if not isinstance(raw, str):
        raise BrokerReportContractError(f"{name} must be a string or null")
    text = raw.strip()
    return text[:limit] if text else None


def _req_str(raw: Any, name: str) -> str:
    if not isinstance(raw, str) or not raw.strip():
        raise BrokerReportContractError(f"{name} must be a non-empty string")
    return raw.strip()


@dataclass(frozen=True)
class BrokerReportSummary:
    """로컬 LLM 요약(핵심 논지·목표가 근거·리스크). 스키마 검증을 통과한 것만 존재한다."""

    thesis: str
    target_basis: str | None
    risks: tuple[str, ...]
    model: str
    generated_at: str
    key_points: tuple[str, ...] = ()
    keywords: tuple[str, ...] = ()
    key_metrics: tuple[str, ...] = ()

    def to_dict(self) -> dict[str, Any]:
        return {
            "thesis": self.thesis,
            "target_basis": self.target_basis,
            "risks": list(self.risks),
            "model": self.model,
            "generated_at": self.generated_at,
            "key_points": list(self.key_points),
            "keywords": list(self.keywords),
            "key_metrics": list(self.key_metrics),
        }

    @classmethod
    def from_dict(cls, raw: Any) -> BrokerReportSummary:
        if not isinstance(raw, dict):
            raise BrokerReportContractError("summary must be an object")
        risks_raw = raw.get("risks") or []
        if not isinstance(risks_raw, (list, tuple)):
            raise BrokerReportContractError("summary.risks must be an array")
        risks = tuple(
            item.strip() for item in risks_raw if isinstance(item, str) and item.strip()
        )
        def text_tuple(key: str, limit: int) -> tuple[str, ...]:
            values = raw.get(key) or []
            if not isinstance(values, (list, tuple)):
                raise BrokerReportContractError(f"summary.{key} must be an array")
            return tuple(
                item.strip() for item in values
                if isinstance(item, str) and item.strip()
            )[:limit]
        return cls(
            thesis=_req_str(raw.get("thesis"), "summary.thesis"),
            target_basis=_opt_str(raw.get("target_basis"), "summary.target_basis"),
            risks=risks,
            model=_req_str(raw.get("model"), "summary.model"),
            generated_at=_req_str(raw.get("generated_at"), "summary.generated_at"),
            key_points=text_tuple("key_points", 5),
            keywords=text_tuple("keywords", 8),
            key_metrics=text_tuple("key_metrics", 5),
        )


@dataclass(frozen=True)
class BrokerReport:
    """리포트 PDF 1건의 처리 결과. 저장 = ``broker_reports/<symbol|UNMATCHED>/<sha256>.json``."""

    source_file: str          # owner 가 드롭한 원 파일명(그대로 보존 — 사람이 원문을 찾는 열쇠)
    file_sha256: str          # 내용 해시 = 디듀프 키이자 저장 파일명
    registered_at: str        # 처리 시각(UTC ISO-8601)
    symbol_confidence: str
    symbol: str | None = None
    symbol_candidates: tuple[str, ...] = ()   # UNMATCHED 일 때 후보 열거(사람이 고를 근거)
    symbol_blank_reason: str | None = None
    broker: str | None = None
    broker_blank_reason: str | None = None
    published_date: str | None = None         # YYYY-MM-DD(리포트 발행일 — 추출 성공 시)
    published_date_blank_reason: str | None = None
    target_price_krw: int | None = None
    target_price_blank_reason: str | None = None
    opinion: str | None = None
    opinion_blank_reason: str | None = None
    title: str | None = None
    title_blank_reason: str | None = None
    text_excerpt: str | None = None
    full_text_chars: int | None = None
    text_blank_reason: str | None = None
    extractor: str | None = None              # 텍스트 추출기 신원(예: "pdftotext")
    summary: BrokerReportSummary | None = None
    summary_blank_reason: str | None = None
    processed_relpath: str | None = None      # 원 PDF 를 옮긴 위치(인박스 루트 상대)
    source_url: str | None = None             # 자동 발견 원문 URL(수동 업로드는 None)
    discovery_source: str | None = None       # 예: NAVER_SEARCH_WEBKR
    # KN-1 문서 종류 분류. 기본이 ``UNKNOWN`` 인 이유: 분류 이전(KN-0) revision 을 종목 리포트라고
    # 단정하지 않기 위해서다 — 그 기록들은 "분류하지 않았다"가 사실이다.
    doc_kind: str = DOC_KIND_UNKNOWN
    doc_kind_reason: str | None = None        # 판정 근거(휴리스틱 신호 + LLM 의견·불일치 표기)
    strategy_proposal_ids: tuple[str, ...] = ()   # 이 문서에서 뽑은 전략 제안 id
    strategy_blank_reason: str | None = None      # 전략 추출을 못 했거나 안 한 사유
    schema_version: str = BROKER_REPORT_SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.symbol_confidence not in SYMBOL_CONFIDENCES:
            raise BrokerReportContractError(
                f"symbol_confidence must be one of {sorted(SYMBOL_CONFIDENCES)}"
            )
        if not _SHA256_RE.match(self.file_sha256):
            raise BrokerReportContractError("file_sha256 must be a lowercase hex sha256")
        if not self.source_file.strip():
            raise BrokerReportContractError("source_file must be a non-empty string")
        if self.symbol is not None and not _SYMBOL_RE.match(self.symbol):
            raise BrokerReportContractError(f"symbol must be a 6-digit KR code: {self.symbol!r}")
        # 매칭 상태와 값이 어긋나면 소비자가 UNMATCHED 를 종목 리포트로 렌더한다(라벨-값 정합).
        if (self.symbol is None) is (self.symbol_confidence != SYMBOL_CONFIDENCE_UNMATCHED):
            raise BrokerReportContractError(
                "symbol must be set exactly when symbol_confidence is not UNMATCHED"
            )
        if self.published_date is not None and not _DATE_RE.match(self.published_date):
            raise BrokerReportContractError("published_date must be YYYY-MM-DD")
        if self.target_price_krw is not None and self.target_price_krw <= 0:
            raise BrokerReportContractError("target_price_krw must be a positive integer")
        if self.doc_kind not in DOC_KINDS:
            raise BrokerReportContractError(
                f"doc_kind must be one of {sorted(DOC_KINDS)}: {self.doc_kind!r}"
            )
        if self.source_url is not None:
            parsed = urlsplit(self.source_url)
            if parsed.scheme != "https" or not parsed.hostname:
                raise BrokerReportContractError("source_url must be an absolute HTTPS URL")

    @property
    def storage_symbol(self) -> str:
        """저장 디렉토리 이름 — 종목코드 또는 ``UNMATCHED``."""
        return self.symbol or UNMATCHED_DIRNAME

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "source_file": self.source_file,
            "file_sha256": self.file_sha256,
            "registered_at": self.registered_at,
            "symbol": self.symbol,
            "symbol_confidence": self.symbol_confidence,
            "symbol_candidates": list(self.symbol_candidates),
            "symbol_blank_reason": self.symbol_blank_reason,
            "broker": self.broker,
            "broker_blank_reason": self.broker_blank_reason,
            "published_date": self.published_date,
            "published_date_blank_reason": self.published_date_blank_reason,
            "target_price_krw": self.target_price_krw,
            "target_price_blank_reason": self.target_price_blank_reason,
            "opinion": self.opinion,
            "opinion_blank_reason": self.opinion_blank_reason,
            "title": self.title,
            "title_blank_reason": self.title_blank_reason,
            "text_excerpt": self.text_excerpt,
            "full_text_chars": self.full_text_chars,
            "text_blank_reason": self.text_blank_reason,
            "extractor": self.extractor,
            "summary": None if self.summary is None else self.summary.to_dict(),
            "summary_blank_reason": self.summary_blank_reason,
            "processed_relpath": self.processed_relpath,
            "source_url": self.source_url,
            "discovery_source": self.discovery_source,
            "doc_kind": self.doc_kind,
            "doc_kind_reason": self.doc_kind_reason,
            "strategy_proposal_ids": list(self.strategy_proposal_ids),
            "strategy_blank_reason": self.strategy_blank_reason,
        }


def parse_broker_report(raw: Any) -> BrokerReport:
    """저장 문서 → :class:`BrokerReport`. 스키마 위반은 :class:`BrokerReportContractError`."""
    if not isinstance(raw, dict):
        raise BrokerReportContractError("broker report document must be an object")
    version = raw.get("schema_version")
    if version != BROKER_REPORT_SCHEMA_VERSION:
        raise BrokerReportContractError(f"unsupported broker report schema: {version!r}")
    candidates_raw = raw.get("symbol_candidates") or []
    if not isinstance(candidates_raw, (list, tuple)):
        raise BrokerReportContractError("symbol_candidates must be an array")
    proposal_ids_raw = raw.get("strategy_proposal_ids") or []
    if not isinstance(proposal_ids_raw, (list, tuple)):
        raise BrokerReportContractError("strategy_proposal_ids must be an array")
    target = raw.get("target_price_krw")
    if isinstance(target, bool) or not isinstance(target, (int, float, type(None))):
        raise BrokerReportContractError("target_price_krw must be a number or null")
    chars = raw.get("full_text_chars")
    if isinstance(chars, bool) or not isinstance(chars, (int, type(None))):
        raise BrokerReportContractError("full_text_chars must be an integer or null")
    summary_raw = raw.get("summary")
    return BrokerReport(
        source_file=_req_str(raw.get("source_file"), "source_file"),
        file_sha256=_req_str(raw.get("file_sha256"), "file_sha256"),
        registered_at=_req_str(raw.get("registered_at"), "registered_at"),
        symbol_confidence=_req_str(raw.get("symbol_confidence"), "symbol_confidence"),
        # symbol·published_date 는 **자르지 않는다**(넉넉한 상한) — 잘라 넣으면 "0059301" 이
        # "005930" 으로, "2026-08-055" 가 "2026-08-05" 로 조용히 통과한다. 형식 검증은 계약이 한다.
        symbol=_opt_str(raw.get("symbol"), "symbol", limit=32),
        symbol_candidates=tuple(
            str(item).strip() for item in candidates_raw if str(item).strip()
        ),
        symbol_blank_reason=_opt_str(raw.get("symbol_blank_reason"), "symbol_blank_reason"),
        broker=_opt_str(raw.get("broker"), "broker", limit=64),
        broker_blank_reason=_opt_str(raw.get("broker_blank_reason"), "broker_blank_reason"),
        published_date=_opt_str(raw.get("published_date"), "published_date", limit=32),
        published_date_blank_reason=_opt_str(
            raw.get("published_date_blank_reason"), "published_date_blank_reason",
        ),
        target_price_krw=None if target is None else int(target),
        target_price_blank_reason=_opt_str(
            raw.get("target_price_blank_reason"), "target_price_blank_reason",
        ),
        opinion=_opt_str(raw.get("opinion"), "opinion", limit=64),
        opinion_blank_reason=_opt_str(raw.get("opinion_blank_reason"), "opinion_blank_reason"),
        title=_opt_str(raw.get("title"), "title", limit=300),
        title_blank_reason=_opt_str(raw.get("title_blank_reason"), "title_blank_reason"),
        text_excerpt=_opt_str(
            raw.get("text_excerpt"), "text_excerpt", limit=TEXT_EXCERPT_MAX_CHARS,
        ),
        full_text_chars=chars,
        text_blank_reason=_opt_str(raw.get("text_blank_reason"), "text_blank_reason"),
        extractor=_opt_str(raw.get("extractor"), "extractor", limit=64),
        summary=None if summary_raw is None else BrokerReportSummary.from_dict(summary_raw),
        summary_blank_reason=_opt_str(raw.get("summary_blank_reason"), "summary_blank_reason"),
        processed_relpath=_opt_str(raw.get("processed_relpath"), "processed_relpath"),
        source_url=_opt_str(raw.get("source_url"), "source_url", limit=2000),
        discovery_source=_opt_str(raw.get("discovery_source"), "discovery_source", limit=64),
        # 구 revision(분류 이전)은 doc_kind 가 없다 → UNKNOWN("분류하지 않았다"는 사실).
        doc_kind=_opt_str(raw.get("doc_kind"), "doc_kind", limit=32) or DOC_KIND_UNKNOWN,
        doc_kind_reason=_opt_str(raw.get("doc_kind_reason"), "doc_kind_reason"),
        strategy_proposal_ids=tuple(
            str(item).strip() for item in proposal_ids_raw if str(item).strip()
        ),
        strategy_blank_reason=_opt_str(
            raw.get("strategy_blank_reason"), "strategy_blank_reason",
        ),
    )


__all__ = [
    "BROKER_REPORT_SCHEMA_VERSION",
    "DOC_KINDS",
    "DOC_KIND_COMPANY_REPORT",
    "DOC_KIND_STRATEGY_MATERIAL",
    "DOC_KIND_UNKNOWN",
    "SYMBOL_CONFIDENCES",
    "SYMBOL_CONFIDENCE_HIGH",
    "SYMBOL_CONFIDENCE_MEDIUM",
    "SYMBOL_CONFIDENCE_UNMATCHED",
    "TEXT_EXCERPT_MAX_CHARS",
    "UNMATCHED_DIRNAME",
    "BrokerReport",
    "BrokerReportContractError",
    "BrokerReportSummary",
    "parse_broker_report",
]
