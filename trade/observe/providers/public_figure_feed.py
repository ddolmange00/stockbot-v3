"""Verified, read-only public source feeds for the desk people radar."""

from __future__ import annotations

import hashlib
import html
import re
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime
from email.utils import parsedate_to_datetime
from typing import Any
from urllib.parse import urlparse
from xml.etree import ElementTree

import httpx

FetchText = Callable[[str], str]
_VERIFICATIONS = frozenset({"DOMAIN_OWNED", "DOMAIN_LINKED", "ACCOUNT_DOMAIN_LINKED"})
_PLATFORMS = frozenset({"RSS", "BLUESKY_PUBLIC", "MASTODON_PUBLIC", "YOUTUBE_ATOM", "X_OFFICIAL"})
# ``xml.etree.ElementTree`` expands internally declared entities, so a 2MB body cap does not
# bound the expanded document.  Public feeds have no legitimate need for a DTD, so any
# declaration is refused before the parser ever sees the text.
_XML_DECLARATION_TOKENS = ("<!doctype", "<!entity")


class FeedContentRejected(ValueError):
    """Feed body refused before XML parsing (DTD/entity amplification guard)."""


def interpret_public_figure_post(source: Mapping[str, Any]) -> dict[str, Any]:
    """Explain why a verified official post belongs on the desk radar.

    이 함수는 제목 기반 **분류·확인조건 템플릿**만 소유한다(순수·네트워크 0).  실제 원문 실독
    AI 다이제스트와 확인 자산 실관측·판정은 ``trade.application.public_figure_digest`` 가
    생산하고 surface export 가 post 별로 attach 한다(owner 2026-08-26 — 템플릿만 내보내는
    화면 금지).  여기의 ``category`` 가 그 모듈의 반응 축 선택(``watch_axis_plan``)과 1:1 로
    묶이므로 카테고리를 추가·개명하면 axis plan 도 함께 갱신한다.
    """
    person_id = str(source.get("person_id") or "").upper()
    title = str(source.get("raw_title") or source.get("title") or "")
    text = title.lower()
    if person_id == "FEDERAL_RESERVE_BOARD":
        why_entity = (
            "미국 기준금리·달러 유동성의 공식 결정기관이라 한국 성장주와 외국인 수급의 할인율 "
            "배경을 바꿀 수 있습니다."
        )
        if any(token in text for token in (
            "federal open market committee", "fomc", "minutes", "monetary policy",
            "interest rate", "economic outlook",
        )):
            return {
                "category": "MONETARY_POLICY",
                "relevance": "HIGH",
                "why_entity": why_entity,
                "why_selected": "금리 경로와 위원들의 판단 근거를 확인할 수 있는 공식 통화정책 원문입니다.",
                "market_relevance": (
                    "미국 2년물·달러·나스닥의 확인 반응을 먼저 보고, 이후 원화와 국내 "
                    "반도체·성장주의 동행 여부를 확인합니다."
                ),
                "title_ko": "FOMC 의사록·통화정책 판단 근거 공개",
                "takeaway": (
                    "정책 결정문 자체가 아니라 당시 위원들이 물가·고용·금리 경로를 어떻게 "
                    "판단했는지 확인하는 문서입니다. 매파·비둘기파 문구보다 시장금리의 실제 "
                    "반응을 우선 확인합니다."
                ),
                "transmission_path": (
                    "위원 판단 변화 → 미국 2년물·달러 → 나스닥/반도체 → 원·달러와 외국인 수급"
                ),
                "positive_case": "2년물과 달러가 함께 하락하면 국내 성장주 할인율 부담 완화 가능성",
                "risk_case": "2년물·달러가 함께 상승하면 원화와 외국인 수급, 고밸류 성장주에 부담",
                "watch_next": ["미국 2년물", "달러지수", "나스닥", "원/달러", "KR 반도체"],
                "decision_use": "CONTEXT_ONLY",
            }
        if any(token in text for token in (
            "enforcement", "civil money penalty", "termination of enforcement action",
        )):
            return {
                "category": "SUPERVISION_ENFORCEMENT",
                "relevance": "LOW",
                "why_entity": why_entity,
                "why_selected": "개별 금융기관 감독·제재 공지로, 광범위한 시장 브리핑과 직접 관련이 낮습니다.",
                "market_relevance": "대상 금융기관이 등록 종목과 연결되지 않으면 데스크 본문에서 제외합니다.",
                "watch_next": [],
                "decision_use": "CONTEXT_ONLY",
            }
        if any(token in text for token in (
            "approval of application", "approves application", "application by",
            "bank holding company", "merger application",
        )):
            return {
                "category": "BANK_SUPERVISION_CASE",
                "relevance": "LOW",
                "why_entity": why_entity,
                "why_selected": "개별 금융기관의 인가·합병 심사 결과로 거시 통화정책 신호가 아닙니다.",
                "market_relevance": "대상 금융기관이 보유·관심종목과 직접 연결될 때만 개별 이벤트로 봅니다.",
                "title_ko": "개별 금융기관 인가·심사 공지",
                "takeaway": "시장 전체 방향보다 해당 금융기관의 개별 규제 이벤트에 가깝습니다.",
                "transmission_path": "해당 금융기관 승인·심사 → 당사자 자본·사업구조 영향",
                "positive_case": "관심종목과 직접 연결되고 승인 조건이 사업 확장에 유리할 때만 재평가",
                "risk_case": "거시 금리 신호로 확대해석하면 안 됨",
                "watch_next": [],
                "decision_use": "CONTEXT_ONLY",
            }
        return {
            "category": "OFFICIAL_FED_UPDATE",
            "relevance": "MEDIUM",
            "why_entity": why_entity,
            "why_selected": "연준 공식 원문이지만 통화정책 직접성은 제목만으로 확정되지 않습니다.",
            "market_relevance": "금리·달러의 실제 반응이 없으면 단독 매매 근거로 사용하지 않습니다.",
            "title_ko": "연준 공식 일반 공지",
            "takeaway": "제목만으로 통화정책 변화는 확인되지 않았습니다. 원문 범위와 가격 반응을 추가 확인합니다.",
            "transmission_path": "공식 공지 → 정책 직접성 확인 → 금리·달러의 동행 반응 확인",
            "positive_case": "금리·달러 하락이 함께 확인될 때 성장주 부담 완화의 보조 근거",
            "risk_case": "가격 반응이 없거나 개별 감독 사안이면 시장 방향 판단에서 제외",
            "watch_next": ["미국 2년물", "달러지수"],
            "decision_use": "CONTEXT_ONLY",
        }
    return {
        "category": "VERIFIED_OFFICIAL_UPDATE",
        "relevance": "MEDIUM",
        "why_entity": "도메인 소유 또는 상호링크로 검증된 공식 발신자입니다.",
        "why_selected": "시장 관련성은 원문과 연결 자산을 추가 확인해야 합니다.",
        "market_relevance": "가격·수급 확인 전에는 단독 매매 근거로 사용하지 않습니다.",
        "title_ko": "검증된 공식 발신자의 새 공지",
        "takeaway": "원문과 연결 자산을 확인하기 전에는 시장 방향을 확정할 수 없습니다.",
        "transmission_path": "공식 발언·문서 → 연결 산업·자산 확인 → 가격·수급 반응 확인",
        "positive_case": "연결 자산의 가격과 수급이 같은 방향으로 확인될 때 보조 근거",
        "risk_case": "연결 자산이 없거나 가격 반응이 없으면 브리핑 우선순위에서 제외",
        "watch_next": [],
        "decision_use": "CONTEXT_ONLY",
    }


@dataclass(frozen=True)
class FeedError:
    person_id: str
    code: str
    detail: str | None = None


@dataclass(frozen=True)
class FeedReceipt:
    posts: tuple[dict[str, Any], ...]
    errors: tuple[FeedError, ...]


def _utc(value: object) -> str | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        try:
            parsed = parsedate_to_datetime(text)
        except (TypeError, ValueError):
            return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _plain_excerpt(value: object) -> str:
    text = re.sub(r"<[^>]+>", " ", html.unescape(str(value or "")))
    words = re.sub(r"\s+", " ", text).strip().split(" ")
    return " ".join(words[:25])


def _safe_https(url: object, *, host: str | None = None) -> str | None:
    text = str(url or "").strip()
    parsed = urlparse(text)
    if parsed.scheme != "https" or not parsed.hostname:
        return None
    if host is not None and parsed.hostname != host:
        return None
    return text


def _fetch_rss(
    source: Mapping[str, Any], fetch: FetchText, collected_at: str
) -> tuple[list[dict[str, Any]], list[FeedError]]:
    """Parse one verified RSS/Atom feed into posts plus a receipt for every dropped item."""
    feed_url = str(source["url"])
    feed_host = urlparse(feed_url).hostname
    person_id = str(source.get("person_id") or "UNKNOWN")
    body = fetch(feed_url)
    lowered = body.lower()
    for token in _XML_DECLARATION_TOKENS:
        if token in lowered:
            raise FeedContentRejected(f"xml declaration rejected: {token}")
    root = ElementTree.fromstring(body)
    posts: list[dict[str, Any]] = []
    drops: dict[str, int] = {}
    mismatched_hosts: set[str] = set()
    items = root.findall(".//item")
    if not items:
        items = root.findall(".//{http://www.w3.org/2005/Atom}entry")
    for item in items:
        def field(*names: str, _item: ElementTree.Element = item) -> str:
            for name in names:
                node = _item.find(name)
                if node is not None:
                    return str(node.get("href") or node.text or "").strip()
            return ""

        published = _utc(field("pubDate", "{http://purl.org/dc/elements/1.1/}date", "{http://www.w3.org/2005/Atom}updated"))
        link = field("link", "{http://www.w3.org/2005/Atom}link")
        source_url = _safe_https(link, host=feed_host)
        title = _plain_excerpt(field("title", "{http://www.w3.org/2005/Atom}title"))
        # A silent ``continue`` here produced an empty, error-free receipt: an item feed
        # pointing off-host looked identical to a feed with no news.  Every drop now carries
        # its reason and count so the desk sees "rejected", not "nothing happened".
        if source_url is None:
            link_host = urlparse(link).hostname or ""
            if link_host and link_host != feed_host:
                mismatched_hosts.add(link_host)
                drops["ITEM_HOST_MISMATCH"] = drops.get("ITEM_HOST_MISMATCH", 0) + 1
            else:
                drops["ITEM_LINK_NOT_HTTPS"] = drops.get("ITEM_LINK_NOT_HTTPS", 0) + 1
            continue
        if not published:
            drops["ITEM_MISSING_TIMESTAMP"] = drops.get("ITEM_MISSING_TIMESTAMP", 0) + 1
            continue
        if not title:
            drops["ITEM_MISSING_TITLE"] = drops.get("ITEM_MISSING_TITLE", 0) + 1
            continue
        raw_excerpt = _plain_excerpt(field("description", "{http://www.w3.org/2005/Atom}summary"))
        identity = field("guid", "id") or source_url
        raw_sha256 = hashlib.sha256(
            f"{title}\n{raw_excerpt}\n{source_url}".encode()
        ).hexdigest()
        posts.append({
            "schema": "public_figure_post.v1",
            "post_id": hashlib.sha256(
                f"{source['person_id']}\n{identity}".encode()
            ).hexdigest(),
            "person_id": str(source["person_id"]),
            "display_name": str(source.get("display_name") or source["person_id"]),
            "platform": str(source["platform"]),
            "verification": str(source["verification"]),
            "published_at_utc": published,
            "collected_at_utc": collected_at,
            "source_url": source_url,
            "raw_title": title,
            "raw_excerpt": raw_excerpt,
            "raw_sha256": raw_sha256,
            "mapped_symbols": [],
            # Raw posts are immutable evidence.  Relevance policy is projected at read time so a
            # rule update never mutates an already captured post with the same content identity.
            "interpretation": None,
        })
    dropped: list[FeedError] = []
    for code, count in sorted(drops.items()):
        detail = f"dropped={count}"
        if code == "ITEM_HOST_MISMATCH" and mismatched_hosts:
            detail = f"{detail} feed_host={feed_host} item_hosts={','.join(sorted(mismatched_hosts)[:3])}"
        dropped.append(FeedError(person_id, code, detail))
    return posts, dropped


def fetch_public_figure_posts(
    registry: Iterable[Mapping[str, Any]],
    *,
    since: str,
    fetch_fn: FetchText | None = None,
    collected_at_utc: str | None = None,
) -> FeedReceipt:
    since_utc = _utc(since)
    collected = collected_at_utc or datetime.now(UTC).isoformat().replace("+00:00", "Z")
    fetch = fetch_fn or _default_fetch
    posts: dict[str, dict[str, Any]] = {}
    errors: list[FeedError] = []
    for source in registry:
        person_id = str(source.get("person_id") or "UNKNOWN")
        verification = str(source.get("verification") or "")
        platform = str(source.get("platform") or "").upper()
        if verification not in _VERIFICATIONS:
            errors.append(FeedError(person_id, "UNVERIFIED_IDENTITY"))
            continue
        if platform not in _PLATFORMS:
            errors.append(FeedError(person_id, "UNSUPPORTED_PLATFORM"))
            continue
        if _safe_https(source.get("url")) is None or _safe_https(source.get("evidence_url")) is None:
            errors.append(FeedError(person_id, "URL_NOT_ALLOWLISTED"))
            continue
        if platform == "X_OFFICIAL":
            errors.append(FeedError(person_id, "UNAVAILABLE_REQUIRES_X_API"))
            continue
        if platform != "RSS":
            errors.append(FeedError(person_id, "ADAPTER_NOT_WIRED"))
            continue
        try:
            fetched, dropped = _fetch_rss(source, fetch, collected)
        except FeedContentRejected as exc:
            errors.append(FeedError(person_id, "XML_DECLARATION_REJECTED", str(exc)))
            continue
        except Exception as exc:
            errors.append(FeedError(person_id, "FETCH_ERROR", type(exc).__name__))
            continue
        errors.extend(dropped)
        for post in fetched:
            if since_utc and post["published_at_utc"] < since_utc:
                continue
            posts.setdefault(post["post_id"], post)
    ordered = tuple(sorted(posts.values(), key=lambda row: row["published_at_utc"], reverse=True))
    return FeedReceipt(ordered, tuple(errors))


def _default_fetch(url: str) -> str:
    with httpx.Client(timeout=15.0, follow_redirects=False) as client:
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        response.raise_for_status()
        if len(response.content) > 2_000_000:
            raise ValueError("public feed response exceeds size cap")
        return response.content.decode("utf-8", errors="replace")


__all__ = [
    "FeedContentRejected", "FeedError", "FeedReceipt", "fetch_public_figure_posts",
    "interpret_public_figure_post",
]
