"""People/institution posts producer — the standalone job behind the desk's 인물 section (KR + US).

Why the section was empty (2026-09-27 measurement): the posts, their original-document digests and
their reaction readings were produced only inside the legacy runner/analysis-worker slots
(``refresh_desk_market_data.refresh_public_figures`` · ``stock_analysis_worker`` digest slot), and
the surface read them only through the legacy export — the store's last collection was
2026-09-25T20:17Z; the registry declares one source (Federal Reserve Board, whose recent posts are
mostly supervision/enforcement notices the relevance rule keeps off the desk); and a post carried
no market field, so the 국장/미장 tabs dropped every post ("시장 미상").

This job runs the same producers outside the legacy slots and writes one file the surface reads
directly:

1. **collect** — the verified registry (``config/public_figure_sources.json``) through
   ``public_figure_feed.fetch_public_figure_posts`` (RSS only, https, verified identity, item links on
   the feed host), captured into the immutable store ``<state>/public_figure_posts.sqlite3``;
2. **read the original** — ``public_figure_digest.fetch_post_document`` (feed hosts only) and the
   schema-forced local-LLM digest ``produce_public_figure_digest`` (summary, key points, stance +
   evidence); LLM unavailable → the post says so, never a template;
3. **observe reactions** — ``collect_post_reactions`` (KR semiconductors on the first completed KRX
   session from the lake's KR daily bars; the four intraday axes were Yahoo bars and close with their
   cause since Yahoo's terms forbid automated collection, 2026-10-18) and the deterministic reading
   ``interpret_post_reactions``;
4. **market attribution** — the registry's own ``markets`` field per source (``US_STOCK``→US,
   ``KR_STOCK``→KR); a source without it has no market, stated.

Output: ``<observe>/semantic/figure_semantic.json`` (``figure_semantic.v1``) — items keyed by
``post_id`` in the export's ``public_figure_posts`` row shape plus ``markets``. Rule sentences of the
title template (``why_entity`` · ``takeaway`` …) are not written — only ``category``/``relevance``.
"""
from __future__ import annotations

import json
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

from stockbot.analysis.public_figure_digest import (
    DOC_SCHEMA_VERSION,
    PUBLIC_FIGURE_DIGEST_PROMPT_REVISION,
    PUBLIC_FIGURE_DIGEST_SCHEMA_VERSION,
    REACTION_ELIGIBLE_DAYS,
    REACTION_SCHEMA_VERSION,
    KrDailyCloses,
    PostReactionConfig,
    collect_post_reactions,
    digest_cache_dir,
    doc_cache_path,
    document_fingerprint,
    fetch_post_document,
    interpret_post_reactions,
    llm_digest_path,
    produce_public_figure_digest,
    public_figure_digest_status,
    reaction_cache_path,
    watch_axis_plan,
)
from stockbot.analysis.public_figure_feed import (
    fetch_public_figure_posts,
    interpret_public_figure_post,
)
from stockbot.analysis.public_figure_store import PUBLIC_FIGURE_STORE_FILENAME, PublicFigureStore
from stockbot.analysis.semantic.digest import ClassifyFn, classification_input, classify_direction
from stockbot.analysis.semantic.llm import ChatFn, LlmAvailability, ollama_chat
from stockbot.shared.paths import lake_canonical_dir
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

SCHEMA = "figure_semantic.v1"
OUTPUT_FILENAME = "figure_semantic.json"
REGISTRY_SCHEMA = "public_figure_sources.v1"
REGISTRY_MARKETS = {"US_STOCK": "US", "KR_STOCK": "KR"}
FEED_SINCE_DAYS = 7
DIGEST_MAX_AGE_DAYS = 14
STORE_LIMIT = 100

FetchText = Callable[[str], str]


def load_registry(path: Path) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict) or raw.get("schema") != REGISTRY_SCHEMA:
        raise ValueError(f"{path.name}: schema must be {REGISTRY_SCHEMA}")
    sources = [dict(s) for s in raw.get("sources") or [] if isinstance(s, Mapping)]
    persons: dict[str, Any] = {}
    for source in sources:
        person_id = str(source.get("person_id") or "")
        if not person_id:
            continue
        declared = [str(m) for m in source.get("markets") or []]
        markets = list(dict.fromkeys(REGISTRY_MARKETS[m] for m in declared if m in REGISTRY_MARKETS))
        markets.sort(key=["US", "KR"].index)
        persons[person_id] = {
            "markets": markets,
            "declared": declared,
            "display_name": source.get("display_name"),
            "platform": source.get("platform"),
            "feed_host": urlparse(str(source.get("url") or "")).hostname,
        }
    return sources, persons


def _instant(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    return (parsed if parsed.tzinfo else parsed.replace(tzinfo=UTC)).astimezone(UTC)


def digest_projection(cache_dir: Path, post_id: str, *, llm: LlmAvailability) -> dict[str, Any]:
    """The post's original-document digest as the desk reads it (the export's projection rules:
    a deterministic fetch refusal is not "pending", an identity mismatch is not current)."""
    try:
        doc = read_json_or_none(doc_cache_path(cache_dir, post_id))
        raw = read_json_or_none(llm_digest_path(cache_dir, post_id))
    except ValueError:
        doc = raw = None
    doc_record = doc if (isinstance(doc, dict) and doc.get("schema_version") == DOC_SCHEMA_VERSION
                         and doc.get("post_id") == post_id) else None
    if doc_record is not None and doc_record.get("status") == "REJECTED":
        return {"status": "DOC_REJECTED",
                "reason": f"원문 수집 불가 — {doc_record.get('reject_reason') or '사유 미기록'}"}
    if not (isinstance(raw, dict) and raw.get("schema_version") == PUBLIC_FIGURE_DIGEST_SCHEMA_VERSION
            and raw.get("post_id") == post_id):
        if not llm.available:
            return {"status": "UNAVAILABLE", "reason": f"원문 AI 해석 없음 — {llm.reason}"}
        return {"status": "PENDING", "reason": "원문 AI 해석 대기 — 인물 원문 작업이 아직 생산하지 않음"}
    if raw.get("prompt_revision") != PUBLIC_FIGURE_DIGEST_PROMPT_REVISION:
        return {"status": "STALE_IDENTITY", "reason": "해석 계약(프롬프트)이 갱신돼 재생산 대기 중",
                "model": raw.get("model"), "created_at_utc": raw.get("created_at_utc")}
    if doc_record is not None and doc_record.get("status") == "FETCHED":
        expected = str(doc_record.get("text_sha256") or "")[:16]
        if expected and raw.get("source_doc_fingerprint") != expected:
            return {"status": "STALE_IDENTITY", "reason": "원문이 갱신돼 재생산 대기 중",
                    "model": raw.get("model"), "created_at_utc": raw.get("created_at_utc")}
    if raw.get("status") != "PRODUCED" or not isinstance(raw.get("digest"), dict):
        return {"status": "REJECTED", "reason": str(raw.get("reject_reason") or "다이제스트 폐기(사유 미기록)"),
                "model": raw.get("model"), "created_at_utc": raw.get("created_at_utc")}
    digest = raw["digest"]
    return {
        "status": "PRODUCED",
        "summary": digest.get("summary"),
        "key_points": digest.get("key_points") or [],
        "stance": digest.get("stance"),
        "stance_evidence": digest.get("stance_evidence"),
        "model": raw.get("model"),
        "prompt_revision": raw.get("prompt_revision"),
        "created_at_utc": raw.get("created_at_utc"),
        "source_truncated": bool(doc_record.get("text_truncated")) if doc_record is not None else None,
        "source_read_url": (doc_record.get("followed_url") or doc_record.get("source_url"))
        if doc_record is not None else None,
        "authority": "CONTEXT_ONLY",
    }


def reaction_projection(cache_dir: Path, post_id: str, category: object, published: object,
                        now: datetime) -> dict[str, Any] | None:
    axes, _want_kr = watch_axis_plan(category)
    if not axes:
        return None
    try:
        raw = read_json_or_none(reaction_cache_path(cache_dir, post_id))
    except ValueError:
        raw = None
    record = raw if isinstance(raw, dict) and raw.get("schema_version") == REACTION_SCHEMA_VERSION else None
    if record is None:
        instant = _instant(published)
        if instant is not None and now - instant > timedelta(days=REACTION_ELIGIBLE_DAYS):
            return {"confirmation": "NOT_COLLECTED", "axis_rows": [],
                    "kr_next_session": {"status": "NOT_APPLICABLE", "rows": []},
                    "blank_reason": f"관측 창({REACTION_ELIGIBLE_DAYS}일) 밖 발표라 반응을 수집하지 않음"}
    return interpret_post_reactions(category, record)


def _tone(post: dict[str, Any], post_id: str, digest: dict[str, Any] | None, cache_dir: Path,
          classify_fn: ClassifyFn | None, now_iso: str) -> dict[str, Any] | None:
    """The post's tone label over its fetched original (none without one)."""
    try:
        doc = read_json_or_none(doc_cache_path(cache_dir, post_id))
    except ValueError:
        return None
    text = doc.get("text") if isinstance(doc, dict) and doc.get("status") == "FETCHED" else None
    if not isinstance(text, str) or not text.strip():
        return None
    summary = digest.get("summary") if isinstance(digest, dict) and digest.get("status") == "PRODUCED" else None
    state, basis = classification_input(str(post.get("raw_title") or ""), summary, text)
    return classify_direction(kind="FIGURE", key=post_id, text=state, input_basis=basis,
                              cache_dir=cache_dir, classify_fn=classify_fn, now=now_iso)


@dataclass
class RunResult:
    record: dict[str, Any]
    partial: bool
    no_input: bool


def run(
    *,
    state_dir: Path,
    observe_dir: Path,
    registry_path: Path,
    now: datetime,
    llm: LlmAvailability,
    chat_fn: ChatFn | None = None,
    classify_fn: ClassifyFn | None = None,
    feed_fetch: FetchText | None = None,
    doc_fetch: FetchText | None = None,
    kr_daily_closes: KrDailyCloses | None = None,
    collect: bool = True,
    max_llm: int = 2,
    max_reactions: int = 2,
    log: Callable[[str], None] = print,
) -> RunResult:
    now_utc = now.astimezone(UTC)
    now_iso = now_utc.isoformat()
    sources, persons = load_registry(registry_path)
    store = PublicFigureStore(state_dir / PUBLIC_FIGURE_STORE_FILENAME)
    cache_dir = digest_cache_dir(state_dir)
    feed: dict[str, Any] = {"status": "NOT_RUN", "posts": 0, "errors": [], "revised": 0}
    if collect:
        receipt = fetch_public_figure_posts(
            sources, since=(now_utc - timedelta(days=FEED_SINCE_DAYS)).isoformat(),
            fetch_fn=feed_fetch, collected_at_utc=now_iso,
        )
        revisions = store.capture(receipt.posts)
        feed = {
            "status": "PARTIAL" if receipt.errors else "OK",
            "posts": len(receipt.posts),
            "errors": [{"person_id": e.person_id, "code": e.code, "detail": e.detail}
                       for e in receipt.errors][:40],
            "revised": len(revisions),
        }
    posts = store.latest(limit=STORE_LIMIT)
    allowed_hosts = frozenset(p["feed_host"] for p in persons.values() if p.get("feed_host"))
    digest_horizon = now_utc - timedelta(days=DIGEST_MAX_AGE_DAYS)
    reaction_horizon = now_utc - timedelta(days=REACTION_ELIGIBLE_DAYS)
    llm_left = max(0, max_llm)
    counts = {"posts": len(posts), "shown": 0, "tone_decided": 0, "tone_undecided": 0,
              "tone_unavailable": 0, "documents": 0, "digests_produced": 0,
              "digests_unavailable": 0, "digests_rejected": 0, "doc_transient": 0}
    eligible: list[tuple[dict[str, Any], str]] = []
    for post in posts:
        interpretation = interpret_public_figure_post(post)
        relevance = str(interpretation.get("relevance") or "").upper()
        category = str(interpretation.get("category") or "")
        published = _instant(post.get("published_at_utc"))
        if relevance == "LOW" or published is None:
            continue
        counts["shown"] += 1
        if watch_axis_plan(category)[0] and published >= reaction_horizon:
            eligible.append((post, category))
        if published < digest_horizon or not allowed_hosts:
            continue
        try:
            doc = fetch_post_document(post, cache_dir=cache_dir, allowed_hosts=allowed_hosts,
                                      fetch_text=doc_fetch, now=now_iso)
        except ValueError:
            continue
        if doc is None:
            counts["doc_transient"] += 1
            continue
        text = doc.get("text")
        if doc.get("status") != "FETCHED" or not isinstance(text, str) or not text.strip():
            continue
        counts["documents"] += 1
        post_id = str(post.get("post_id") or "")
        if public_figure_digest_status(cache_dir, post_id, model=llm.model,
                                       source_doc_fingerprint=document_fingerprint(text)) is not None:
            continue
        if not llm.available:
            counts["digests_unavailable"] += 1
            continue
        if llm_left <= 0:
            continue
        llm_left -= 1
        record = produce_public_figure_digest(
            post_id=post_id, title=str(post.get("raw_title") or "공식 원문"), document_text=text,
            cache_dir=cache_dir, model=llm.model, chat_fn=chat_fn or ollama_chat, now=now_iso,
        )
        if record.get("status") == "PRODUCED":
            counts["digests_produced"] += 1
        elif str(record.get("reject_reason") or "").startswith("llm_call_failed:"):
            counts["digests_unavailable"] += 1
        else:
            counts["digests_rejected"] += 1
    reactions: dict[str, Any] = {"processed": 0}
    if eligible and max_reactions > 0:
        eligible.sort(key=lambda item: str(item[0].get("published_at_utc") or ""), reverse=True)
        reactions = collect_post_reactions(
            eligible, now_utc, cache_dir,
            PostReactionConfig(
                kr_daily_closes=kr_daily_closes, lake_root=lake_canonical_dir(state_dir),
                max_posts_per_cycle=max_reactions,
            ),
        )
    items: dict[str, Any] = {}
    for post in posts:
        post_id = str(post.get("post_id") or "")
        interpretation = interpret_public_figure_post(post)
        relevance = str(interpretation.get("relevance") or "").upper()
        category = interpretation.get("category")
        person = persons.get(str(post.get("person_id") or ""))
        url = str(post.get("source_url") or "")
        low = relevance == "LOW"
        digest = None if low else digest_projection(cache_dir, post_id, llm=llm)
        tone = None if low else _tone(post, post_id, digest, cache_dir, classify_fn, now_iso)
        if tone is not None:
            counts[f"tone_{str(tone.get('status')).lower()}"] += 1
        items[post_id] = {
            "post_id": post_id,
            "person_id": str(post.get("person_id") or ""),
            "display_name": str(post.get("display_name") or ""),
            "platform": str(post.get("platform") or ""),
            "verification": str(post.get("verification") or ""),
            "published_at_utc": post.get("published_at_utc"),
            "collected_at_utc": post.get("collected_at_utc"),
            "source_url": url if url.startswith("https://") else None,
            "title": str(post.get("raw_title") or ""),
            "excerpt": str(post.get("raw_excerpt") or ""),
            "mapped_symbols": [s for s in post.get("mapped_symbols") or [] if isinstance(s, str)],
            # Only the codes — the title template's sentences are not carried.
            "interpretation": {"category": category, "relevance": relevance or None,
                               "decision_use": interpretation.get("decision_use")},
            "original_digest": digest,
            # The tone label is the calibrated classifier's (owner 2026-09-27), not the generated
            # digest's stance: "AI 분류 — 매매 판단 아님" with its confidence, "판단 보류" below the bar.
            "tone": tone,
            "reaction_reading": None if low else reaction_projection(
                cache_dir, post_id, category, post.get("published_at_utc"), now_utc),
            "markets": person["markets"] if person else [],
            "market_basis": "SOURCE_REGISTRY" if person else None,
        }
    partial = (feed["status"] == "PARTIAL" or counts["digests_unavailable"] > 0
               or counts["doc_transient"] > 0 or bool(reactions.get("transient_errors"))
               or counts["tone_unavailable"] > 0)
    record = {
        "schema": SCHEMA,
        "generated_at_utc": now_iso,
        "producer": "stockbot.analysis.semantic.figures",
        "authority": "CONTEXT_ONLY",
        "llm": llm.to_dict(),
        "registry": {"source": registry_path.name, "persons": persons,
                     "kr_sources": sum(1 for p in persons.values() if "KR" in p["markets"]),
                     "us_sources": sum(1 for p in persons.values() if "US" in p["markets"])},
        "feed": feed,
        "reactions": {k: reactions.get(k) for k in ("processed", "observed_sections",
                                                    "pending_sections", "transient_errors")},
        "counts": counts,
        "status": "OBSERVED" if counts["shown"] else "EMPTY",
        "blank_reason": None if counts["shown"] else "최근 검증 원문 중 데스크에 올릴 항목 없음(행정 공지는 제외)",
        "items": dict(sorted(items.items())),
    }
    write_json(observe_dir / "semantic" / OUTPUT_FILENAME, record)
    log(
        f"[semantic_figures] feed={feed['status']} new={feed['posts']} store={counts['posts']} "
        f"shown={counts['shown']} docs={counts['documents']} digests produced={counts['digests_produced']} "
        f"unavailable={counts['digests_unavailable']} rejected={counts['digests_rejected']} "
        f"reactions={reactions.get('processed')} llm={llm.status}"
    )
    return RunResult(record=record, partial=partial, no_input=not posts and feed["status"] != "OK")


__all__ = ["OUTPUT_FILENAME", "SCHEMA", "digest_projection", "load_registry", "run"]
