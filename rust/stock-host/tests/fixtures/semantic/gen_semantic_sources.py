"""Regenerate the plan/UI.md §24 semantic overlay fixtures next to this script.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-host/tests/fixtures/semantic/gen_semantic_sources.py

The four files (``disclosure_semantic.json`` · ``news_semantic.json`` · ``calendar_semantic.json`` ·
``figure_semantic.json``) are written by the real Python producers
(``stockbot.analysis.semantic``) over inputs rebuilt from the stage-1 legacy fixture export
(``../legacy/sources/surface_snapshot.json`` — the same disclosure receipts, news URLs, calendar ids)
and the §19 analysis fixtures (``../analysis/sources/company_analysis``), with:

* original documents from ``tests/fixtures`` / ``tests/unit/fixtures/semantic`` behind injected
  transports (DART document cache files, a fake SEC Archives, a fake web with robots.txt rules);
* a schema-forced stub for the local LLM (it answers exactly the requested shape and cites the
  first ids the schema's ``enum`` offers);
* a fixed clock (2026-09-23T02:58:00Z, two minutes before the goldens' ``now_a``).

Deterministic; nothing is fetched and nothing outside a temporary directory and this folder is
written. The Rust goldens over these files are ``surface_semantic.rs``.

KR news items (K1, 2026-10-18): since the Naver exclusion the news producer reads neither the KR
market feed nor KR instrument news (NAVER API terms 2.3 — no AI input), so a run with today's
producer writes US items only. The committed ``news_semantic.json`` keeps KR items as a stored
pre-exclusion file holds them — the shape the Rust overlay reader still meets until the K1 purge —
written by the producer of the commit before the exclusion (``476960fb9^``) over the synthetic
inputs here (the legacy fixture's ``news.example.com`` feed rows and the analysis fixture's
synthetic news, no real article). Regenerating with today's producer drops them: the KR news cases
of ``surface_semantic.rs::the_join_carries_the_producers_facts_and_labelled_explanation_only``
(``a1``/``a2``) then move to US items.
"""
from __future__ import annotations

import hashlib
import json
import sqlite3
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[4]
sys.path.insert(0, str(REPO))

from stockbot.analysis.llm_runtime import classify_choice  # noqa: E402
from stockbot.analysis.semantic import calendar, disclosures, figures, news  # noqa: E402
from stockbot.analysis.semantic.llm import LlmAvailability  # noqa: E402
from stockbot.analysis.semantic.source_fetch import RawResponse  # noqa: E402
from stockbot.market_data.macro_release_store import MacroReleaseStore  # noqa: E402

NOW = datetime(2026, 9, 23, 2, 58, tzinfo=UTC)
LLM = LlmAvailability("AVAILABLE", "gemma4:12b", None)
LEGACY = HERE.parent / "legacy" / "sources"
ANALYSIS = HERE.parent / "analysis" / "sources" / "company_analysis"
DOCS = REPO / "tests" / "fixtures"
SEMANTIC_DOCS = REPO / "tests" / "unit" / "fixtures" / "semantic"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


# The classifier stand-in: one fixed calibrated answer per question kind — disclosures decided
# (0.92), news below the threshold (0.55 → "판단 보류"), releases decided, figure tone decided.
_ANSWERS = {"shareholders": ("positive", 0.92), "article": ("negative", 0.55),
            "economic release": ("positive", 0.88), "monetary-policy": ("neutral", 0.81)}


def classify(state, *, question_id, instructions, criteria, threshold):
    label, confidence = next(v for k, v in _ANSWERS.items() if k in instructions)
    answer = {"answers": {question_id: {"type": "choice", "choice": label, "confidence": confidence,
                                        "probabilities": {label: confidence}}}}
    return classify_choice(state, question_id=question_id, instructions=instructions, criteria=criteria,
                           threshold=threshold, post_fn=lambda _u, _b, _t: answer)


def chat(model, messages, schema):
    props = schema["properties"]
    if "stance" in props:
        body = {"summary": "위원회는 기준금리 목표 범위를 유지하고 추가 조정은 지표를 보고 판단하겠다고 밝혔다.",
                "key_points": [{"topic": "금리 경로", "point": "목표 범위 4.25~4.50% 유지"},
                               {"topic": "물가", "point": "물가는 다소 높은 수준"}],
                "stance": "중립", "stance_evidence": "decided to maintain the target range"}
    else:
        point = props["key_points"]["items"]["properties"]
        ids = point.get("fact_ids", {}).get("items", {}).get("enum", [])
        body = {"summary": "원문이 알린 사실의 요약(생성기 고정 응답).",
                "key_points": [{"point": "원문에서 확인된 핵심 수치", **({"fact_ids": ids[:2]} if ids else {})}],
                "risks": ["원문이 밝힌 위험 요인(생성기 고정 응답)"]}
    return {"message": {"content": json.dumps(body, ensure_ascii=False)}, "prompt_eval_count": 3000}


def main() -> None:
    snapshot = json.loads(read(LEGACY / "surface_snapshot.json"))
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        state, us_state, observe = root / "state", root / "us_state", root / "observe"
        for directory in (state, us_state, observe):
            directory.mkdir(parents=True)

        # ── disclosures: the fixture feed rows + cached DART originals + a fake SEC Archives
        rows = [dict(row) for row in snapshot["watchlist_disclosures"]["rows"]]
        (observe / "watchlist_disclosures.json").write_text(json.dumps(
            {"schema_version": "watchlist_disclosures.v1", "status": "LIVE",
             "fetched_at_utc": "2026-09-23T02:55:00+00:00", "rows": rows}, ensure_ascii=False), encoding="utf-8")
        cached = {
            "20260923000111": DOCS / "dart_prelim_earnings_samsung.html",
            "20260923000222": DOCS / "dart_supply_contract_drgem.html",
            "20260922000444": DOCS / "dart_supply_contract_samsung_display.html",
            "20260724000625": DOCS / "dart_supply_contract_samsung_display.html",
        }
        from stockbot.shared import analysis_lake
        from stockbot.shared.paths import analysis_lake_dir

        for receipt, path in cached.items():
            analysis_lake.store_filing_document(
                observe / "dart_analysis_cache", receipt, parser_revision="fixture",
                document=read(path), source_sha256="0" * 64,
            )
        for path in ANALYSIS.glob("*.json"):
            analysis_lake.deep_put(
                analysis_lake_dir(observe), path.name.split("_", 1)[0],
                [path.read_text(encoding="utf-8")], writer="fixture",
            )
        disclosures.COMPANY_ANALYSIS_WINDOW_DAYS = 90  # the analysis fixtures are July to September

        def sec(url: str) -> bytes:
            name = url.rsplit("/", 1)[-1]
            if name.endswith("-index.html"):
                return read(SEMANTIC_DOCS / "sec_8k_index.html").encode()
            if name == "ex991.htm":
                return read(SEMANTIC_DOCS / "sec_ex99_1.htm").encode()
            return read(SEMANTIC_DOCS / "sec_8k_primary.htm").encode()

        disclosures.run(classify_fn=classify, observe_dir=observe, now=NOW, llm=LLM, chat_fn=chat, sec_get_bytes=sec,
                        max_fetch=20, max_llm=20, company_analysis_days=3650, log=lambda _m: None)

        # ── news: the fixture feeds + instrument news behind a fake web
        (state / "kr_market_news.json").write_text(json.dumps(
            {"schema": "kr_market_news.v1", "generated_at_utc": "2026-09-23T02:50:00+00:00",
             "rows": snapshot["kr_market_news"]["rows"]}, ensure_ascii=False), encoding="utf-8")
        us_market = snapshot["us_market"]
        (state / "us_market_brief.json").write_text(json.dumps(
            {"schema_version": "us_market_brief.v1", "fetched_at_utc": "2026-09-23T02:40:00+00:00",
             "news": us_market["news"], "econ_calendar": us_market["econ_calendar"],
             "earnings": us_market["earnings"]}, ensure_ascii=False), encoding="utf-8")
        (state / "kis_sector_master.json").write_text(json.dumps(
            {"markets": {"KOSPI": {"005930": ["삼성전자", "ST"], "000660": ["SK하이닉스", "ST"]}}},
            ensure_ascii=False), encoding="utf-8")
        (state / "watchlist.json").write_text(json.dumps(
            {"version": 1, "records": {"005930": {"symbol": "005930", "active": True}}}), encoding="utf-8")
        allow = json.loads(read(REPO / "config" / "news_body_sources.json"))
        allow["hosts"] += [{"host": "news.example.com", "role": "DOCUMENT", "review": "fixture"},
                           {"host": "example.com", "role": "DOCUMENT", "review": "fixture"}]
        allowlist = root / "news_body_sources.json"
        allowlist.write_text(json.dumps(allow, ensure_ascii=False), encoding="utf-8")
        kr_article = read(SEMANTIC_DOCS / "news_kr_article.html").encode()
        us_article = read(SEMANTIC_DOCS / "news_us_article.html").encode()
        cnbc = "https://www.cnbc.com/2026/09/22/example-chips.html"

        def web(url: str) -> RawResponse:
            html = {"content-type": "text/html; charset=utf-8"}
            if url == "https://news.example.com/robots.txt":
                return RawResponse(200, {"content-type": "text/plain"}, b"User-agent: *\nDisallow: /a2\n")
            if url.endswith("/robots.txt"):
                return RawResponse(404, {}, b"")
            # The KR instrument news of the analysis fixture is synthetic (``news.example.com/
            # kr-005930-a..d``, analysis/gen_sources.py synthetic_news): the last one is a login
            # wall (too short), the others the synthetic KR article body.
            if url == "https://news.example.com/kr-005930-d":
                return RawResponse(200, html, "<html><body><p>로그인이 필요합니다.</p></body></html>".encode())
            if url == "https://news.example.com/a1" or url.startswith("https://news.example.com/kr-005930-"):
                return RawResponse(200, html, kr_article)
            if url == "https://example.com/fed-holds" or url == cnbc:
                return RawResponse(200, html, us_article)
            if url.startswith("https://finnhub.io/api/news?id=aca6"):
                return RawResponse(302, {"Location": cnbc}, b"")
            if url.startswith("https://finnhub.io/api/news"):
                return RawResponse(302, {"Location": "https://www.paywalled.example/story"}, b"")
            raise AssertionError(f"generator fetched an unexpected URL {url}")

        news.run(classify_fn=classify, state_dir=state, us_state_dir=us_state, observe_dir=observe, allowlist_path=allowlist,
                 now=NOW, llm=LLM, http_get=web, chat_fn=chat, max_fetch=40, max_llm=40,
                 company_analysis_days=3650, log=lambda _m: None)

        # ── calendar: the fixture schedules + a macro ledger with one released US event
        (state / "kr_macro_calendar.json").write_text(json.dumps(
            {"rows": snapshot["kr_macro_calendar"]["rows"]}, ensure_ascii=False), encoding="utf-8")
        # kr_earnings_calendar.v2 holds every KR instrument by symbol; the runner's open candidates
        # pick (one deployment whose candidates are the snapshot's symbols).
        earnings = snapshot["kr_earnings"]["by_symbol"]
        (state / "kr_earnings_calendar.json").write_text(json.dumps(
            {"schema": "kr_earnings_calendar.v2", "by_symbol": earnings, "unavailable": {}},
            ensure_ascii=False), encoding="utf-8")
        runner = root / "runner"
        runner.mkdir()
        conn = sqlite3.connect(runner / "runtime.sqlite")
        conn.executescript(
            "CREATE TABLE position_state (instrument_id TEXT, updated_at_ns INTEGER, state_json TEXT);"
            "CREATE TABLE candidate_record (instrument_id TEXT, state TEXT, created_at_ns INTEGER);")
        conn.executemany("INSERT INTO candidate_record VALUES (?, 'OBSERVING', 0)",
                         [(f"KR:{symbol}",) for symbol in earnings])
        conn.commit()
        conn.close()
        shadow_config = runner / "shadow_config.json"
        shadow_config.write_text(json.dumps({"instruments": [
            {"instrument_id": f"KR:{symbol}", "venue_symbol": {"market": "KR", "symbol": symbol}}
            for symbol in earnings]}), encoding="utf-8")
        ledger = [
            {"event_id": "US:BLS:CPI:2026-09-11", "kind": "CPI", "country": "US", "unit": "%",
             "scheduled_at_utc": "2026-09-11T12:30:00Z", "released_at_utc": "2026-09-11T12:30:02Z",
             "actual": 0.3, "survey_consensus": 0.2, "consensus_source": "FAIRECONOMY_WEEKLY_EXPORT",
             "consensus_captured_at_utc": "2026-09-10T00:00:00Z", "previous_initial": 0.2,
             "previous_revised": 0.1, "data_period": "2026-08",
             "reaction_timeline": {"NQ": {"5": -0.21, "30": 0.34}, "US2Y": {"5": 0.08, "30": -0.05},
                                   "DXY": {"5": 0.02, "30": -0.11}},
             "reaction_basis": {"NQ": "나스닥100 선물 %변화", "DXY": "달러지수 %변화",
                                "US2Y": "ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)"},
             "reaction_gaps": {"BTC": "봉 없음"}, "reaction_quality": "T30M_OBSERVED",
             "reaction_captured_at_utc": "2026-09-11T13:05:00Z",
             "reactions": {"NQ": 0.34, "US2Y": -0.05, "DXY": -0.11}},
            {"event_id": "US:FED:FOMC:2026-09-23", "kind": "FOMC", "country": "US",
             "scheduled_at_utc": "2026-09-23T18:00:00Z"},
            {"event_id": "EUR:ECB:RATE:2026-09-24", "kind": "RATE", "country": "EUR",
             "scheduled_at_utc": "2026-09-24T12:15:00Z", "importance_raw": "high",
             "title_raw": "ECB Main Refinancing Rate"},
        ]
        receipts = [{"event_id": row["event_id"], "captured_at_utc": "2026-09-20T00:00:00Z",
                     "raw_sha256": hashlib.sha256(row["event_id"].encode()).hexdigest()} for row in ledger]
        MacroReleaseStore(state / "macro_releases.sqlite3").capture(ledger, receipts)
        calendar.run(classify_fn=classify, state_dir=state, observe_dir=observe, now=NOW, llm=LLM, chat_fn=chat,
                     release_days=30, log=lambda _m: None, deployments=((runner, (shadow_config,)),))

        # ── figures: the Fed registry entry over a fixture feed and statement page
        registry = root / "public_figure_sources.json"
        registry.write_text(read(REPO / "config" / "public_figure_sources.json"), encoding="utf-8")
        figures.run(classify_fn=classify, state_dir=state, observe_dir=observe, registry_path=registry, now=NOW, llm=LLM,
                    chat_fn=chat, feed_fetch=lambda _url: read(SEMANTIC_DOCS / "fed_press_feed.xml"),
                    doc_fetch=lambda _url: read(SEMANTIC_DOCS / "fed_statement.html"),
                    max_reactions=0, log=lambda _m: None)

        for name in ("disclosure_semantic.json", "news_semantic.json", "calendar_semantic.json",
                     "figure_semantic.json"):
            document = json.loads((observe / "semantic" / name).read_text(encoding="utf-8"))
            (HERE / name).write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            print(f"wrote {name}: {len(document.get('items') or {})} items")


if __name__ == "__main__":
    main()
