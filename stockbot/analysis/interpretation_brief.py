"""해석 브리핑 producer — 봇 산출 사실을 로컬 LLM(Ollama)이 증권사 리포트체로 해석(Advisor).

⚠️ "Advisor" = **집행 게이트가 아니라는 뜻이지 표시 전용이라는 뜻이 아니다.** 이 파일 하단의
D-1/D-2/D-3 로더(`load_severity_map`·`load_add_caution`·`load_caution_sectors`)를 통해 봇이 실제로
소비한다(뉴스 severity·불타기 보류·섹터 강등). 최종 주문권자는 여전히 Risk/Policy 계층이다.

owner 2026-07-19: "지수·뉴스 띡띡 나열이 아니라 왜/어디에/무슨 영향인지 해석이 있어야 한다. 단
대시보드 따로 구현 금지 — 봇이 해석하고 화면은 투영만"(거울 원칙). 이 모듈이 그 해석의 producer 다:

- **입력 = surface_snapshot.json 그대로**(러너 자신이 export 한 사실 — 대시보드가 보는 것과 동일
  원천 = 거울 정합·해석이 화면에 없는 사실을 참조할 수 없음): market_context(레짐·posture)·
  us_market(지수·섹터·뉴스)·국장 시장 영향 뉴스·news_digest(봇 실참조 종목 뉴스)·candidates 상위.
- **LLM = Advisor only**(architecture.md): 해석·설명문 생성만. 매매 결정 무접촉(집행 게이트 아님).
  출력은 JSON 스키마 검증 + **입력에 없는 헤드라인 발명 차단**(news_note 는 입력 헤드라인과 매칭될
  때만 채택 — 환각 뉴스 드롭). illegal 출력 = 전체 드롭 + 로그(부분 신뢰 금지).
- **fingerprint 캐시**: (kst_date, 스캔 created_at, us kst_date) 가 같으면 재생성 0 — 스캔이 돌 때만
  1회 생성(로컬 LLM 이라 비용 0·시간만). 러너의 전용 데몬 스레드가 주기 폴.
- fail-soft 전 계층: ollama 미가동/타임아웃/스키마 불일치 = 구 브리핑 유지 또는 honest blank.
"""
from __future__ import annotations

import json
import logging
import re
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx

from stockbot.analysis.knowledge_base import (  # KN-2 지식 주입(입력 자료까지 · 출력 스키마 무변경)
    attach_knowledge,
    investment_knowledge_query,
    knowledge_fingerprint,
    search_knowledge,
)
from stockbot.shared.local_llm import (
    DEFAULT_LOCAL_LLM_CONTEXT_TOKENS,
    DEFAULT_LOCAL_LLM_MODEL,
    OLLAMA_CHAT_URL,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

logger = logging.getLogger(__name__)

INTERPRETATION_FILENAME = "interpretation_brief.json"
_DEFAULT_MODEL = DEFAULT_LOCAL_LLM_MODEL  # owner 승격(2026-07-19) — 한국어 품질↑·실측 단독 47s.
                                # 폴백 = env INTERPRETATION_MODEL=qwen2.5:7b(구 기본·설치 유지). ⚠️ 14b 는
                                # 타 모델과 동시 상주 시 16GB 스왑(실측 7분+) — ollama 에 이 모델만 상주 전제.
_OLLAMA_URL = OLLAMA_CHAT_URL
_TIMEOUT_SEC = 900.0            # 로컬 LLM 생성 여유(데몬 스레드 전용 — 매매 틱 무접촉·실측 7B 3분+ →
                                # 14b 승격에 맞춰 margin 확장. 표시 전용이라 늦음 = 구 브리핑 유지일 뿐)
_MAX_FIELD = 700                # 필드당 클램프(폭주 방지)
_MAX_NOTES = 5                  # 입력·출력 다이어트(로컬 LLM 생성 시간 실측 보정 — 뉴스 상위 5)
_MAX_KR_NOTES = 8               # 종목 3 + 시장 3 + 저장 종목분석 2의 균형 풀
_LIVE_REFRESH_MIN_SEC = 15 * 60  # live timestamp만 바뀐 경우 GPU 독점 방지; scan/지식 변경은 즉시
_BRIEF_CONTRACT_REVISION = "desk-explain-market-news-v5"

_SYSTEM_PROMPT = """당신은 증권사 데스크의 시장 해석 애널리스트다. 아래 JSON 의 '사실'만 사용해
한국 주식 데이트레이딩 데스크용 해석을 쓴다. 규칙(위반 시 출력 폐기):
1. 입력에 없는 사실·수치·뉴스를 절대 만들지 마라. 모르는 것은 "입력에 없음"으로 비워라.
2. 각 해석은 '왜'(원인)와 '그래서'(함의)를 담아라 — 나열 금지.
3. 국장_최신지수의 등락은 같은 날 방향 판정에서 국장_시장국면보다 우선한다. 시장국면은 느린 구조
   신호일 뿐이다. KOSPI·KOSDAQ이 모두 상승했는데 국장을 전반 약세·부진·하락으로 표현하지 마라.
   상승 원인이 입력에 없으면 원인을 만들지 말고, 상승폭 상위 업종과 다음 확인 항목만 적어라.
4. 출력은 반드시 아래 스키마의 JSON 만: {"market_thesis": "국장 국면 해석(왜 이 국면인가·오늘 데스크가
   유의할 것·2~4문장)", "us_impact_on_kr": "미장이 오늘 국장에 갖는 함의(어느 국장 섹터/성격에
   파급인지·2~4문장). **전일_미장(확정 종가)과 실시간 축(실시간_미국선물·실시간_미국지수·
   실시간_미국섹터 = 지금 값)을 반드시 구분해 서술하고, 둘이 어긋나면(종가는 상승인데 지금은 하락 등)
   그 괴리를 명시하라.** 실시간_미국섹터에서 어느 섹터가 강하고 약한지를 근거로 국장의 대응 섹터
   파급을 짚어라(전일 섹터 순위가 아니라 지금 값 우선). 실시간 축의 값이 비어 있으면 미수신_사유를
   근거로 '실시간 미확인'이라 쓰고 종가만으로 추정하지 마라", "news_notes": [{"headline": "입력 미장 뉴스 제목
   그대로", "why_matters": "이 뉴스가 왜 시장에 중요한가 1~2문장", "kr_impact": "국장 어느
   섹터/종목군에 어떤 방향 영향 1~2문장"}], "kr_news_notes": [{"title": "입력 국장 뉴스 제목 그대로",
   "implication": "이 기사가 해당 종목 관측에 갖는 함의 1~2문장", "severity": 0.0}], "caveats": "이
   해석의 한계·확인 필요한 것 1~2문장", "add_caution": false}. severity = 그 기사의 **호재성 강도**
   0.0~1.0(0=무관/악재/불확실 · 1=강한 확정 호재 — 확신 없으면 0). add_caution = 오늘 해석상 보유
   종목 **추가매수(불타기)를 보류**할 만한 명확한 시장 위험(패닉·급락·중대 악재)이 있으면 true —
   불확실하면 false. "kr_sector_hints": [{"sector": "입력의 국장_섹터명단 에 있는 이름 그대로",
   "direction": "약세" 또는 "강세"}] — 전일 미장·뉴스가 **오늘 국장 특정 섹터**에 주는 방향 힌트
   (명단에 없는 섹터명 금지·확신 있는 것만 0~4개·없으면 빈 배열).
5. ownership_summary는 큰손_지분_관측을 읽고 실제 원주 공시와 파생 심리를 분리하여 "무엇이
   관측됐고 그래서 무엇을 다음에 확인할지" 2~4문장으로 쓴다. flow_summary는 섹터_가격수급_결합의
   가격 순위·수익률·합산 순매수를 함께 인용해 강세 확인/괴리를 설명한다. external_products_summary는
   외부_주식상품의 24시간 변동률 상하위와 원주 권리 부재를 함께 설명한다. 입력 행이 없으면 해당
   필드는 "입력에 없음"이라고 쓴다. 한국어로 써라."""


def _facts_from_snapshot(snap: dict[str, Any]) -> dict[str, Any] | None:
    """스냅샷 → LLM 입력 사실 축약(화이트리스트·토큰 절약). 핵심 결측 = None(해석 생략)."""
    cand = snap.get("candidates") or {}
    mc = cand.get("market_context") or {}
    us = snap.get("us_market") or {}
    kr_live = snap.get("kr_index_live") or {}
    if not mc.get("kospi") and not us.get("quotes") and not (kr_live.get("index") or {}).get("rows"):
        return None  # 해석할 사실 자체가 없음(봇 export 전) — honest 생략
    sector_rows = [
        {
            "code": row.get("code"),
            "name": row.get("name"),
            "change_pct": row.get("change_pct"),
        }
        for row in (kr_live.get("sectors") or {}).get("rows") or []
        if isinstance(row, dict)
        and isinstance(row.get("change_pct"), (int, float))
        and re.fullmatch(r"00(?:0[5-9]|1\d|2\d|30)", str(row.get("code") or ""))
    ]
    sector_rows.sort(key=lambda row: float(row["change_pct"]), reverse=True)
    # Candidate provenance is the highest-authority pool because the bot actually consumed it.
    # Add latest persisted CompanyAnalysis news so watchlist/report articles can also receive an
    # Advisor interpretation.  Every added row still carries its stored title/symbol/timestamp;
    # the output schema below enum-binds titles, so this does not loosen hallucination guards.
    kr_news: list[dict[str, Any]] = []
    seen_news: set[tuple[str, str]] = set()
    for row in (cand.get("news_digest") or []):
        if not isinstance(row, dict) or not row.get("title"):
            continue
        key = (str(row.get("symbol") or ""), str(row["title"]))
        if key in seen_news:
            continue
        seen_news.add(key)
        kr_news.append({
            "symbol": key[0], "title": key[1], "tags": row.get("tags") or [],
            "published_at": row.get("published_at"), "basis": "SCAN_REFERENCED",
        })
        if len(kr_news) >= 3:
            break
    market_news = [
        row for row in (snap.get("kr_market_news") or {}).get("rows") or []
        if isinstance(row, dict) and row.get("title")
    ]
    market_news.sort(key=lambda row: str(row.get("published_at") or ""), reverse=True)
    for row in market_news:
        key = ("", str(row["title"]))
        if key in seen_news:
            continue
        seen_news.add(key)
        kr_news.append({
            "symbol": "", "title": key[1], "tags": [str(row.get("topic") or "MARKET")],
            "published_at": row.get("published_at"), "basis": "KR_MARKET_FEED",
        })
        if len(kr_news) >= 6:
            break
    analysis_news: list[dict[str, Any]] = []
    for item in (snap.get("company_analysis") or {}).get("items") or []:
        if not isinstance(item, dict):
            continue
        symbol = str(item.get("symbol") or "")
        full = item.get("full") if isinstance(item.get("full"), dict) else {}
        for row in full.get("news") or []:
            if isinstance(row, dict) and row.get("title"):
                analysis_news.append({
                    "symbol": symbol,
                    "title": str(row["title"]),
                    "tags": [],
                    "published_at": row.get("published_at"),
                    "basis": "COMPANY_ANALYSIS",
                })
    analysis_news.sort(key=lambda row: str(row.get("published_at") or ""), reverse=True)
    for row in analysis_news:
        key = (row["symbol"], row["title"])
        if key in seen_news:
            continue
        seen_news.add(key)
        kr_news.append(row)
        if len(kr_news) >= _MAX_KR_NOTES:
            break
    return {
        "국장_최신지수": {
            "기준_완료세션": (
                (snap.get("briefing_session") or {}).get("session_date")
                or mc.get("asof_session")
            ),
            "KOSPI": (kr_live.get("index") or {}).get("rows"),
            "KOSDAQ": (kr_live.get("kosdaq") or {}).get("rows"),
            "업종_등락상위": sector_rows[:8],
            "관측시각_utc": (kr_live.get("index") or {}).get("fetched_at_utc"),
            "주의": "장중이면 실시간 관측, 장 종료 뒤에는 마지막 포착값. 느린 시장국면보다 방향 판정 우선.",
        },
        "국장_시장국면": {
            "종합": mc.get("market_regime"),
            "코스피": {k: (mc.get("kospi") or {}).get(k) for k in
                       ("trend_state", "volatility_state", "composite_regime", "posture",
                        "kr_flow_state", "breadth_state")},
            "코스피_단기": (mc.get("kospi") or {}).get("short"),
            "코스닥": {k: (mc.get("kosdaq") or {}).get(k) for k in
                       ("trend_state", "volatility_state", "composite_regime", "posture")},
        },
        "전일_미장": {
            "지수": us.get("quotes"),
            "섹터_로테이션_등락순": us.get("sectors"),
            "뉴스": [{"headline": n.get("headline"), "summary": n.get("summary")}
                     for n in (us.get("news") or [])[:_MAX_NOTES]],
        },
        # SH-8.14-A 배선(owner 2026-07-22: "미국지수 변동성, 미국 우량 섹터 이거도 실시간 ·
        # 봇이 읽는거 확실하게"). KIS 해외주식 시세 실시간 — 그동안 이 두 축은 전일 종가 일 캐시뿐이라
        # 봇이 **어제 값으로** 미장을 판단했다. 위 `전일_미장`(확정 종가)과 **키를 분리**한다 —
        # 나이가 다른 사실을 한 묶음에 넣으면 모델이 어느 쪽이 지금인지 구분하지 못한다(미국선물·
        # 국장지수 축과 동일 규율).
        "실시간_미국지수": {
            "값": (us.get("index_live") or {}).get("rows"),
            "관측시각_utc": (us.get("index_live") or {}).get("fetched_at_utc"),
            "미수신_사유": (us.get("index_live") or {}).get("blank_reason"),
        },
        # 섹터는 11행뿐이라(국장 업종 38행과 달리) 입력 토큰을 잠식하지 않고 그대로 싣는다.
        "실시간_미국섹터": {
            "값": (us.get("sectors_live") or {}).get("rows"),
            "관측시각_utc": (us.get("sectors_live") or {}).get("fetched_at_utc"),
            "미수신_사유": (us.get("sectors_live") or {}).get("blank_reason"),
        },
        # owner 2026-07-22: "봇이 참고하게 해야 할 거 아니야" — 실시간 미국 지수선물(ES/NQ·야후·
        # 90s TTL)은 그동안 surface_export 가 표시 전용으로만 만들고 코어가 소비하지 않았다.
        # 국장 장중엔 미국 현물이 닫혀 있어 **선물이 그 시간대 유일한 실시간 미국 신호**인데
        # 봇은 전일 종가로만 판단하고 있었다. 이제 해석 입력에 실제로 넣는다 = 봇 소비.
        # "전일_미장"(종가·확정)과 **의도적으로 분리**한다 — 나이가 다른 사실을 한 묶음에 넣으면
        # 모델이 어느 쪽이 지금인지 구분하지 못한다(owner 지적: "하나는 실시간이고 하나는 전날").
        "실시간_미국선물": {
            "값": (us.get("futures_live") or {}).get("rows"),
            "관측시각_utc": (us.get("futures_live") or {}).get("fetched_at_utc"),
            "미수신_사유": (us.get("futures_live") or {}).get("blank_reason"),
        },
        # SH-8.12 그룹 C 배선: KIS 실시간 국장 지수(코스피/KOSPI200·코스닥 종합). 위 미국선물과
        # 같은 이유로 **국면 블록(완료봉 기반 regime)과 분리**한다 — regime 은 어제 완료봉 해석이고
        # 이건 지금 값이라 나이가 다르다. 한 묶음에 넣으면 모델이 어느 쪽이 현재인지 구분 못 한다.
        # 업종(섹터) 행은 여기 싣지 않는다 — 38행이라 입력 토큰을 잠식하고, 섹터 방향 힌트는 이미
        # `국장_섹터명단`+`sector_rs` 채널이 담당한다(축 중복 = 모델 혼선).
        "실시간_국장지수": {
            "값": ((snap.get("kr_index_live") or {}).get("index") or {}).get("rows"),
            "코스닥": ((snap.get("kr_index_live") or {}).get("kosdaq") or {}).get("rows"),
            "관측시각_utc": (
                ((snap.get("kr_index_live") or {}).get("index") or {}).get("fetched_at_utc")
            ),
            "미수신_사유": (
                ((snap.get("kr_index_live") or {}).get("index") or {}).get("blank_reason")
            ),
        },
        "국장_뉴스": kr_news[:_MAX_KR_NOTES],
        "국장_섹터명단": [
            str(r.get("sector")) for r in (snap.get("sector_rs") or {}).get("sectors") or []
            if isinstance(r, dict) and r.get("sector")
        ][:30],
        "관찰_상위후보": [
            {"symbol": r.get("symbol"), "전략": r.get("scan_strategy"),
             "섹터RS": r.get("sector_rs_flag")}
            for r in (cand.get("top") or [])[:5]
        ],
        "큰손_지분_관측": [
            {
                "symbol": row.get("symbol"),
                "name": row.get("name"),
                "원주_공시": [
                    {
                        "type": event.get("event_type"),
                        "reporter": event.get("reporter") or event.get("officer_role"),
                        "delta_shares": event.get("delta_shares"),
                        "reported_ratio": event.get("reported_ratio"),
                        "filing_date": event.get("filing_date"),
                    }
                    for event in (row.get("underlying_events") or [])[:3]
                    if isinstance(event, dict)
                ],
                "파생_심리": (
                    {
                        "linked_asset": row["derivative_proxy"].get("linked_asset"),
                        "long_ratio": row["derivative_proxy"].get("notional_long_ratio"),
                        "net_notional_usd": row["derivative_proxy"].get("net_notional_usd"),
                    }
                    if isinstance(row.get("derivative_proxy"), dict) else None
                ),
            }
            for row in (snap.get("stock_ownership_radar") or {}).get("rows") or []
            if isinstance(row, dict)
            and ((row.get("underlying_events") or []) or row.get("derivative_proxy"))
        ][:10],
        "섹터_가격수급_상태": {
            "status": (snap.get("market_flow_analysis") or {}).get("status"),
            "price_date": (snap.get("market_flow_analysis") or {}).get("price_date"),
            "flow_date": (snap.get("market_flow_analysis") or {}).get("flow_date"),
            "blank_reason": (snap.get("market_flow_analysis") or {}).get("blank_reason"),
        },
        "섹터_가격수급_결합": [
            {
                "sector": row.get("sector"),
                "return_pct": row.get("return_pct"),
                "price_rank": row.get("price_rank"),
                "foreign_net_million_krw": row.get("foreign_net"),
                "institution_net_million_krw": row.get("institution_net"),
                "total_net_million_krw": row.get("total_net"),
                "signal": row.get("signal"),
            }
            for row in (snap.get("market_flow_analysis") or {}).get("rows") or []
            if isinstance(row, dict)
        ][:10],
        "외부_주식상품": [
            {
                "name": row.get("display_name"),
                "symbol": row.get("symbol"),
                "product_kind": row.get("product_kind"),
                "price": row.get("underlying_equivalent_price") or row.get("mark_price") or row.get("last_price"),
                "change_24h_pct": row.get("change_24h_pct"),
                "shareholder_rights": row.get("shareholder_rights"),
            }
            for row in sorted(
                [r for r in (snap.get("tokenized_markets") or {}).get("rows") or [] if isinstance(r, dict)],
                key=lambda item: abs(float(item.get("change_24h_pct") or 0)), reverse=True,
            )[:10]
        ],
    }


def _fingerprint(snap: dict[str, Any], kst_date: str) -> str:
    """재생성 트리거 지문. 여기에 없는 입력은 **바뀌어도 브리핑이 갱신되지 않는다.**

    실시간 축의 관측시각을 전부 포함한다(owner 2026-07-22): 어떤 값을 해석 입력에 넣고도 지문에서
    빠뜨리면 스캔/미장 캐시가 그대로인 동안 옛 브리핑이 유지돼 "넣었는데 반영 안 되는" 상태가 된다
    (배선 미완료의 전형). 대상 = 미국선물(Yahoo 90s TTL) · 미국지수(KIS 60s) · 미국섹터(KIS 300s).
    한 축이 실패해 blank 여도 다른 축이 갱신을 끌기 때문에 브리핑이 얼지 않는다.

    TTL 이 분 단위라 지문이 그 주기로 바뀌므로, LLM 과호출을 막기 위해 **분 단위로 절삭**한다
    (초 단위 변동 무시 — 국장 판단에 분 이하 해상도는 불필요).
    """
    cand = snap.get("candidates") or {}
    us = snap.get("us_market") or {}
    kr = snap.get("kr_index_live") or {}
    flow = snap.get("market_flow_analysis") or {}

    def _minute(section: str) -> str:
        """그 축의 관측시각을 분까지(YYYY-MM-DDTHH:MM). 미수신이면 빈 문자열."""
        return ((us.get(section) or {}).get("fetched_at_utc") or "")[:16]

    live_at = "/".join(_minute(s) for s in ("futures_live", "index_live", "sectors_live"))
    kr_live_at = "/".join(
        str((kr.get(section) or {}).get("fetched_at_utc") or "")[:16]
        for section in ("index", "kosdaq", "sectors")
    )
    return (
        f"{_BRIEF_CONTRACT_REVISION}|{kst_date}|{cand.get('created_at_utc')}|"
        f"{us.get('kst_date')}|{live_at}|{kr_live_at}|"
        f"{(snap.get('stock_ownership_radar') or {}).get('as_of')}|"
        f"{flow.get('status')}:{flow.get('data_date')}:{flow.get('price_date')}:{flow.get('flow_date')}|"
        f"{(kr.get('index') or {}).get('basis')}:{(kr.get('index') or {}).get('data_date')}|"
        f"{(snap.get('tokenized_markets') or {}).get('as_of')}|"
        f"{(snap.get('kr_market_news') or {}).get('generated_at_utc')}"
    )


def _structural_fingerprint(
    snap: dict[str, Any], kst_date: str, knowledge_key: str,
) -> str:
    """Fingerprint inputs that warrant an immediate refresh rather than a live-only cooldown."""
    cand = snap.get("candidates") or {}
    us = snap.get("us_market") or {}
    kr = snap.get("kr_index_live") or {}
    flow = snap.get("market_flow_analysis") or {}
    analysis_news_key = "|".join(
        f"{item.get('symbol')}:{((item.get('full') or {}).get('news') or [{}])[0].get('published_at')}"
        for item in (snap.get("company_analysis") or {}).get("items") or []
        if isinstance(item, dict)
        and isinstance(item.get("full"), dict)
        and (item.get("full") or {}).get("news")
    )[:1000]
    return (
        f"{_BRIEF_CONTRACT_REVISION}|{kst_date}|{cand.get('created_at_utc')}|"
        f"{us.get('kst_date')}|{flow.get('status')}:{flow.get('data_date')}:"
        f"{flow.get('price_date')}:{flow.get('flow_date')}|"
        f"{(kr.get('index') or {}).get('basis')}:{(kr.get('index') or {}).get('data_date')}|"
        f"{(snap.get('stock_ownership_radar') or {}).get('as_of')}|"
        f"{(snap.get('tokenized_markets') or {}).get('as_of')}|{analysis_news_key}|{knowledge_key}"
        f"|{(snap.get('kr_market_news') or {}).get('generated_at_utc')}"
    )


def _inside_live_refresh_cooldown(cached: dict[str, Any]) -> bool:
    raw = cached.get("generated_at_utc")
    if not isinstance(raw, str) or not raw.strip():
        return False
    try:
        generated = datetime.fromisoformat(raw.replace("Z", "+00:00"))
    except ValueError:
        return False
    if generated.tzinfo is None or generated.utcoffset() is None:
        return False
    age = (datetime.now(UTC) - generated.astimezone(UTC)).total_seconds()
    return 0 <= age < _LIVE_REFRESH_MIN_SEC


def _clip(v: Any, n: int = _MAX_FIELD) -> str | None:
    return str(v)[:n] if isinstance(v, str) and v.strip() else None


def _kr_close_summary(facts: dict[str, Any]) -> str | None:
    """Build a minimal factual KR direction line used to guard contradictory LLM prose."""
    latest = facts.get("국장_최신지수")
    if not isinstance(latest, dict):
        return None

    def primary(rows: object) -> dict[str, Any] | None:
        return next((row for row in rows or [] if isinstance(row, dict)), None)

    kospi = primary(latest.get("KOSPI"))
    kosdaq = primary(latest.get("KOSDAQ"))
    kp = kospi.get("change_pct") if kospi else None
    kd = kosdaq.get("change_pct") if kosdaq else None
    if not isinstance(kp, (int, float)) and not isinstance(kd, (int, float)):
        return None
    parts = []
    if isinstance(kp, (int, float)):
        parts.append(f"KOSPI {float(kp):+.2f}%")
    if isinstance(kd, (int, float)):
        parts.append(f"KOSDAQ {float(kd):+.2f}%")
    if isinstance(kp, (int, float)) and isinstance(kd, (int, float)):
        direction = "동반 강세" if kp > 0 and kd > 0 else "동반 약세" if kp < 0 and kd < 0 else "혼조"
    else:
        one = kp if isinstance(kp, (int, float)) else kd
        direction = "강세" if one > 0 else "약세" if one < 0 else "보합"
    leaders = [
        row for row in latest.get("업종_등락상위") or []
        if isinstance(row, dict) and isinstance(row.get("change_pct"), (int, float))
        and float(row["change_pct"]) > 0
    ][:2]
    leader_text = ""
    if leaders:
        leader_text = " 업종 등락 상위는 " + ", ".join(
            f"{row.get('name') or row.get('code')}({float(row['change_pct']):+.2f}%)"
            for row in leaders
        ) + "입니다."
    confirmed = next((
        row for row in facts.get("섹터_가격수급_결합") or []
        if isinstance(row, dict)
        and row.get("signal") == "PRICE_FLOW_CONFIRMATION"
        and isinstance(row.get("return_pct"), (int, float))
        and isinstance(row.get("total_net_million_krw"), (int, float))
        and float(row["return_pct"]) > 0.0
        and float(row["total_net_million_krw"]) > 0.0
    ), None)
    observed_driver = ""
    if confirmed:
        total_million = float(confirmed["total_net_million_krw"])
        flow = (
            f"{total_million / 1_000_000:+.2f}조원"
            if total_million >= 1_000_000
            else f"{total_million / 100:+.0f}억원"
        )
        observed_driver = (
            f" 관측된 상승 중심은 {confirmed.get('sector')}"
            f"({float(confirmed['return_pct']):+.2f}%, 외국인+기관 {flow} 순유입)으로,"
            " 가격과 수급이 함께 확인됐습니다."
        )
    verification = (
        " 뉴스·정책 기반 촉발 원인은 저장된 원문 근거와 가격 반응을 추가 확인해야 합니다."
        if isinstance(kp, (int, float)) and kp >= 2.0
        and isinstance(kd, (int, float)) and kd > 0.0
        else ""
    )
    return (
        f"국장 최신 관측은 {' · '.join(parts)}로 {direction}입니다."
        f"{leader_text}{observed_driver}{verification}"
    )


def _guard_kr_thesis(thesis: str | None, facts: dict[str, Any]) -> str | None:
    """Ensure a slow regime label cannot reverse a strong same-session index observation."""
    summary = _kr_close_summary(facts)
    if summary is None:
        return thesis
    latest = facts.get("국장_최신지수") or {}
    kospi_rows = latest.get("KOSPI") or []
    kosdaq_rows = latest.get("KOSDAQ") or []
    kp = kospi_rows[0].get("change_pct") if kospi_rows and isinstance(kospi_rows[0], dict) else None
    kd = kosdaq_rows[0].get("change_pct") if kosdaq_rows and isinstance(kosdaq_rows[0], dict) else None
    strongly_positive = (
        isinstance(kp, (int, float)) and float(kp) >= 2.0
        and isinstance(kd, (int, float)) and float(kd) > 0.0
    )
    conflict = bool(
        thesis and strongly_positive
        and re.search(r"전반\s*약세|약세\s*국면|하락\s*국면|부진|약한\s*흐름|약세가\s*지속", thesis)
    )
    if conflict or thesis is None:
        return summary
    if summary in thesis:
        return thesis
    return _clip(f"{summary} {thesis}")


def _guard_context_summary(
    raw: str | None, rows: list[Any], *, kind: str,
) -> str | None:
    """Replace an LLM false-empty with exact facts from the same prompt input."""
    summary = _clip(raw)
    dict_rows = [row for row in rows if isinstance(row, dict)]
    if not dict_rows or (summary is not None and "입력에 없음" not in summary):
        return summary
    if kind == "flow":
        parts = []
        for row in dict_rows[:3]:
            ret = row.get("return_pct")
            net = row.get("total_net_million_krw")
            price = f"가격 {float(ret):+.2f}%" if isinstance(ret, (int, float)) else "가격 미확인"
            money = f"·합산 순매수 {float(net):+,.0f}백만원" if isinstance(net, (int, float)) else ""
            parts.append(f"{row.get('sector')} {price}{money}({row.get('signal') or 'NEUTRAL'})")
        return _clip("섹터 가격·수급 결합 관측은 " + ", ".join(parts) + "입니다.")
    official = sum(len(row.get("원주_공시") or []) for row in dict_rows)
    proxy = sum(isinstance(row.get("파생_심리"), dict) for row in dict_rows)
    return _clip(
        f"등록 종목에서 원주 소유 공시 {official}건과 파생 심리 {proxy}건을 관측했습니다. "
        "원주 증감은 제출 지연·사유를, 파생 포지션은 다음 정규장 가격·거래량 동행을 확인합니다."
    )


def _guard_external_products_summary(raw: str | None, rows: list[Any]) -> str | None:
    summary = _clip(raw)
    available = [
        row for row in rows if isinstance(row, dict)
        and isinstance(row.get("change_24h_pct"), (int, float))
    ]
    if not available:
        return summary
    if summary is not None and "%" in summary and "입력에 없음" not in summary:
        return summary
    leaders = sorted(
        available, key=lambda row: abs(float(row["change_24h_pct"])), reverse=True,
    )[:4]
    exact = ", ".join(
        f"{row.get('name') or row.get('symbol')} {float(row['change_24h_pct']):+.2f}%"
        for row in leaders
    )
    return _clip(
        f"외부 주식 상품 24시간 변동 상위는 {exact}입니다. backed 토큰과 perp 모두 직접 원주 "
        "의결권·배당권은 없어 야간 심리 참고값으로만 봅니다."
    )


# ``format: "json"`` 은 **문법만** 보장한다 — 키 이름·enum·헤드라인 멤버십은 보장하지 않는다.
# 아래 스키마는 :func:`_validate` 가 받아들이는 구조를 그대로 옮겨 생성 자체를 구속하고, 뉴스
# 제목·섹터명은 **이 호출의 입력 풀**로 enum 바인딩한다(풀이 비면 해당 배열을 0개로 잠근다).
# 사후 검증(`_validate`)은 그대로 유지된다 — 스키마는 1차 방어이고 환각·오염 판정 권한은 계속
# 검증기가 갖는다(접두 매칭·symbol 바인딩·severity 범위).
_SCHEMA_STRING = {"type": "string", "minLength": 1}


def _enum_array(pool: list[str], *, item: dict[str, Any], max_items: int) -> dict[str, Any]:
    if not pool:
        return {"type": "array", "items": _SCHEMA_STRING, "maxItems": 0}
    return {"type": "array", "items": item, "maxItems": max_items}


def output_schema_for(facts: dict[str, Any]) -> dict[str, Any]:
    """입력 사실에 enum 바인딩된 출력 스키마(호출 시점 조립 — 뉴스 풀이 호출마다 다르다)."""
    us_heads = sorted({
        str(n.get("headline")) for n in (facts.get("전일_미장") or {}).get("뉴스") or []
        if isinstance(n, dict) and n.get("headline")
    })
    kr_titles = sorted({
        str(r.get("title")) for r in facts.get("국장_뉴스") or []
        if isinstance(r, dict) and r.get("title")
    })
    sectors = sorted({
        str(name) for name in facts.get("국장_섹터명단") or [] if name
    })
    return {
        "type": "object",
        "required": [
            "market_thesis", "us_impact_on_kr", "news_notes", "kr_news_notes",
            "caveats", "add_caution", "kr_sector_hints", "ownership_summary",
            "flow_summary", "external_products_summary",
        ],
        "properties": {
            "market_thesis": _SCHEMA_STRING,
            "us_impact_on_kr": _SCHEMA_STRING,
            "news_notes": _enum_array(us_heads, max_items=_MAX_NOTES, item={
                "type": "object",
                "required": ["headline", "why_matters", "kr_impact"],
                "properties": {
                    "headline": {"type": "string", "enum": us_heads},
                    "why_matters": _SCHEMA_STRING,
                    "kr_impact": _SCHEMA_STRING,
                },
                "additionalProperties": False,
            }),
            "kr_news_notes": _enum_array(kr_titles, max_items=_MAX_KR_NOTES, item={
                "type": "object",
                "required": ["title", "implication", "severity"],
                "properties": {
                    "title": {"type": "string", "enum": kr_titles},
                    "implication": _SCHEMA_STRING,
                    "severity": {"type": "number", "minimum": 0.0, "maximum": 1.0},
                },
                "additionalProperties": False,
            }),
            "caveats": _SCHEMA_STRING,
            "add_caution": {"type": "boolean"},
            "kr_sector_hints": _enum_array(sectors, max_items=4, item={
                "type": "object",
                "required": ["sector", "direction"],
                "properties": {
                    "sector": {"type": "string", "enum": sectors},
                    "direction": {"type": "string", "enum": ["강세", "약세"]},
                },
                "additionalProperties": False,
            }),
            "ownership_summary": _SCHEMA_STRING,
            "flow_summary": _SCHEMA_STRING,
            "external_products_summary": _SCHEMA_STRING,
        },
        "additionalProperties": False,
    }


def _validate(raw: Any, facts: dict[str, Any]) -> dict[str, Any] | None:
    """LLM 출력 스키마 검증 + 환각 뉴스 차단. 불일치 = None(전체 드롭 — 부분 신뢰 금지)."""
    if not isinstance(raw, dict):
        return None
    thesis = _guard_kr_thesis(_clip(raw.get("market_thesis")), facts)
    us_impact = _clip(raw.get("us_impact_on_kr"))
    if thesis is None and us_impact is None:
        return None  # 핵심 해석 전무 = 폐기
    in_us_heads = [
        str(n.get("headline") or "") for n in
        (facts.get("전일_미장") or {}).get("뉴스") or []
    ]
    # title → (원문, symbol) — 검증 매칭이 곧 심볼 바인딩(D-1: 봇 소비는 심볼 키·title 발명 차단과 동일 관문).
    kr_rows = [(str(r.get("title") or ""), str(r.get("symbol") or ""))
               for r in facts.get("국장_뉴스") or []]
    in_kr_titles = [title for title, _s in kr_rows]

    def _match(txt: str | None, pool: list[str]) -> str | None:
        """LLM 제목 → 입력 풀 정규화. 정확 일치 우선 · 접두 매칭은 **유일할 때만**(safety-audit R1:
        40자 접두를 공유하는 두 제목이 있으면 severity 가 다른 실보유 종목에 오바인딩될 수 있어
        모호 = 드롭 — 트레이딩 신호 바인딩 관문이므로 보수측). 미매칭 = None(발명 드롭)."""
        if not txt:
            return None
        if txt in pool:
            return txt
        hits = [orig for orig in pool if txt[:40] in orig or orig[:40] in txt]
        return hits[0] if len(hits) == 1 else None

    notes = []
    for n in (raw.get("news_notes") or [])[:_MAX_NOTES]:
        if not isinstance(n, dict):
            continue
        head = _match(_clip(n.get("headline"), 300), in_us_heads)
        if head is None:
            continue  # 입력에 없는 뉴스 해석 = 환각 → 드롭
        notes.append({"headline": head, "why_matters": _clip(n.get("why_matters")),
                      "kr_impact": _clip(n.get("kr_impact"))})
    kr_notes = []
    for n in (raw.get("kr_news_notes") or [])[:_MAX_KR_NOTES]:
        if not isinstance(n, dict):
            continue
        title = _match(_clip(n.get("title"), 300), in_kr_titles)
        if title is None:
            continue
        symbol = next((s for t2, s in kr_rows if t2 == title), None)
        sev = n.get("severity")
        sev = float(sev) if isinstance(sev, (int, float)) and 0.0 <= float(sev) <= 1.0 else None
        kr_notes.append({"title": title, "symbol": symbol,
                         "implication": _clip(n.get("implication")), "severity": sev})
    return {
        "market_thesis": thesis,
        "us_impact_on_kr": us_impact,
        "news_notes": notes,
        "kr_news_notes": kr_notes,
        "caveats": _clip(raw.get("caveats")),
        "ownership_summary": _guard_context_summary(
            _clip(raw.get("ownership_summary")), facts.get("큰손_지분_관측") or [],
            kind="ownership",
        ),
        "flow_summary": _guard_context_summary(
            _clip(raw.get("flow_summary")), facts.get("섹터_가격수급_결합") or [],
            kind="flow",
        ),
        "external_products_summary": _guard_external_products_summary(
            _clip(raw.get("external_products_summary")), facts.get("외부_주식상품") or [],
        ),
        # D-2: 불타기 보류 권고(bool 만 채택 — 그 외 = False 보수측 아님! veto 는 위험 감소라 False
        # 가 "veto 없음" = 기존 거동. LLM 이 명확히 true 라고 한 경우만 발동).
        "add_caution": raw.get("add_caution") is True,
        # D-3: 섹터 방향 힌트 — **입력 명단 멤버십 필수**(환각 섹터명 드롭·헤드라인 관문 동형)·방향 2값만.
        "kr_sector_hints": [
            {"sector": str(h.get("sector")), "direction": str(h.get("direction"))}
            for h in (raw.get("kr_sector_hints") or [])[:4]
            if isinstance(h, dict)
            and str(h.get("sector")) in (facts.get("국장_섹터명단") or [])
            and str(h.get("direction")) in ("약세", "강세")
        ],
    }


def _default_generate(model: str, facts: dict[str, Any]) -> Any:
    """Ollama /api/chat (format=JSON Schema·저온). 실패는 caller 가 잡는다.

    num_ctx 명시 + 절단 감지 = position_advisor 와 동일 결함 계열 수리(2026-08-02 실측:
    num_ctx 미지정 시 기본 창을 넘는 입력이 **조용히 잘리고** 모델이 잘린 근거 위에서 그럴듯한
    답을 생성한다). 입력이 창의 90% 를 넘게 소모되면 잘렸을 수 있으므로 폐기하고 실패 —
    caller 의 fail-soft(구 브리핑 유지)가 받는다.
    """
    resp = httpx.post(_OLLAMA_URL, json={
        "model": model,
        "messages": [
            {"role": "system", "content": _SYSTEM_PROMPT},
            {"role": "user", "content": json.dumps(facts, ensure_ascii=False)},
        ],
        "format": output_schema_for(facts),
        "stream": False,
        # 사고형 모델(gemma4·qwen3.5)은 think 를 끄지 않으면 사고 토큰이 출력 예산을 먹어 스키마
        # JSON 이 잘린다(실측 2026-09-05 A/B: gemma4:12b 총점 94.6→28.3). 스키마 강제 경로는 전부 OFF.
        "think": False,
        "options": {"temperature": 0.2, "num_ctx": DEFAULT_LOCAL_LLM_CONTEXT_TOKENS},
    }, timeout=_TIMEOUT_SEC)
    resp.raise_for_status()
    body = resp.json()
    prompt_tokens = body.get("prompt_eval_count")
    if (
        isinstance(prompt_tokens, int)
        and prompt_tokens > DEFAULT_LOCAL_LLM_CONTEXT_TOKENS * 0.9
    ):
        raise ValueError(f"ollama context near-truncation: prompt_eval_count={prompt_tokens}")
    return json.loads(body["message"]["content"])


def refresh_interpretation_brief(
    state_dir: str | Path, observe_dir: str | Path, *,
    model: str = _DEFAULT_MODEL, now=None, generate_fn=None,
    knowledge_root: str | Path | None = None,
) -> dict[str, Any] | None:
    """해석 브리핑 갱신(fingerprint 캐시 — 스캔/미장 데이터가 바뀐 경우에만 LLM 1회). 절대 raise 없음.

    반환 = 현재 브리핑 dict(생성 실패 = 구 브리핑 유지·전무 = None). 화면 정직성: model·
    source_fingerprint·generated_at 을 함께 영속(표시층이 "AI 해석(모델·시점)" 라벨).

    KN-2(2026-08-05): 축적 지식 상위 N건을 **격리된 자료 블록**으로 입력에 붙인다. 이 브리핑은 시장
    수준이라 종목 축으로 좁히지 않고 **최신순**으로 고른다(섹터 관점·전략 노트가 오늘 국면 해석의
    배경이 된다). 지식 0건이면 블록 자체가 없다. 지식은 지문에도 들어가므로 새 리포트를 등록하면
    브리핑이 갱신된다 — 넣고 지문에서 빠뜨리면 "쌓았는데 반영 안 되는" 상태가 된다(이 파일
    :func:`_fingerprint` 도크스트링의 같은 교훈).

    🔴 주입은 **입력 자료까지**다. 출력 스키마·검증(:func:`_validate`)·소비 축(severity·add_caution)은
    무변경이고, 지식이 늘어도 브리핑이 새 권한을 얻지 않는다.
    """
    lock_file = None
    try:
        state_root = Path(state_dir)
        state_root.mkdir(parents=True, exist_ok=True)
        out_path = state_root / INTERPRETATION_FILENAME
        lock_file = (state_root / ".interpretation_brief.lock").open("a+", encoding="utf-8")
        if not try_lock_exclusive(lock_file, nonblocking=True):
            cached = read_json_or_none(out_path)
            return cached if isinstance(cached, dict) else None
        snap = read_json_or_none(Path(observe_dir) / "surface_snapshot.json")
        if not isinstance(snap, dict):
            return read_json_or_none(out_path) if out_path.exists() else None
        kst_date = market_trading_date("KR", now)
        knowledge = search_knowledge(
            knowledge_root,
            semantic_query=investment_knowledge_query(
                None, focus="시장 레짐 수급 리스크와 현재 스캔 후보 해석",
            ),
        )
        knowledge_key = knowledge_fingerprint(knowledge)
        fp = f"{_fingerprint(snap, kst_date)}|{knowledge_key}"
        structural_fp = _structural_fingerprint(snap, kst_date, knowledge_key)
        cached = read_json_or_none(out_path)
        if isinstance(cached, dict) and cached.get("source_fingerprint") == fp:
            return cached  # 같은 사실 = 재생성 0
        if (
            isinstance(cached, dict)
            and cached.get("structural_fingerprint") == structural_fp
            and _inside_live_refresh_cooldown(cached)
        ):
            # 60~90초마다 바뀌는 live 관측시각만으로 20~180초짜리 14B 호출을 연속 실행하면
            # 수동 기업/포지션 분석이 Ollama 큐에서 굶는다. 구조/스캔/지식 변경은 위 지문이 달라져
            # 즉시 통과하고, live-only 변화만 15분에 한 번 묶어 해석한다.
            return cached
        facts = _facts_from_snapshot(snap)
        if facts is None:
            return cached if isinstance(cached, dict) else None
        gen = generate_fn if generate_fn is not None else _default_generate
        raw = gen(model, attach_knowledge(facts, knowledge))
        brief = _validate(raw, facts)
        if brief is None:
            logger.warning("interpretation_brief: LLM 출력 스키마 불일치 — 이번 사이클 폐기(구 브리핑 유지)")
            return cached if isinstance(cached, dict) else None
        brief.update({
            "kst_date": kst_date,
            "generated_at_utc": utc_now_iso(),
            "model": model,
            "source_fingerprint": fp,
            "structural_fingerprint": structural_fp,
        })
        write_json(out_path, brief)
        logger.info("interpretation_brief: 재생성(model=%s notes=%d/%d)",
                    model, len(brief["news_notes"]), len(brief["kr_news_notes"]))
        return brief
    except Exception as exc:  # 데몬 무중단 계약
        logger.warning("interpretation_brief refresh skipped (fail-soft): %s", exc)
        try:
            cached = read_json_or_none(Path(state_dir) / INTERPRETATION_FILENAME)
            return cached if isinstance(cached, dict) else None
        except Exception:
            return None
    finally:
        if lock_file is not None:
            unlock(lock_file)
            lock_file.close()


# D-1 소비 로더: interpretation_brief.json → {symbol: severity[0,1]} (mtime 캐시·fail-soft {}).
# 봇(양 루프) caller 가 보유 심볼 조회 → ManageContext.interpretation_catalyst_severity 주입.
_BRIEF_CACHE: dict[str, tuple[float, dict]] = {}


def _load_brief_cached(path: str | Path | None) -> dict:
    """브리핑 파일 mtime 캐시 직독(틱당 stat 1회). 부재/파손 = {}(byte-inert)."""
    if path is None:
        return {}
    try:
        pth = Path(path)
        mtime = pth.stat().st_mtime
        key = str(pth)
        hit = _BRIEF_CACHE.get(key)
        if hit is not None and hit[0] == mtime:
            return hit[1]
        raw = read_json_or_none(pth)
        raw = raw if isinstance(raw, dict) else {}
        _BRIEF_CACHE[key] = (mtime, raw)
        return raw
    except OSError:
        return {}


def load_severity_map(path: str | Path | None) -> dict[str, float]:
    """kr_news_notes 의 (symbol, severity) 맵. 부재/파손/미상 = {}(byte-inert)."""
    raw = _load_brief_cached(path)
    out: dict[str, float] = {}
    for n in raw.get("kr_news_notes") or []:
        if not isinstance(n, dict):
            continue
        sym = n.get("symbol")
        sev = n.get("severity")
        if (isinstance(sym, str) and sym
                and isinstance(sev, (int, float)) and 0.0 <= float(sev) <= 1.0):
            out[sym] = max(out.get(sym, 0.0), float(sev))
    return out


def load_caution_sectors(path: str | Path | None) -> frozenset[str]:
    """D-3: **약세** 방향 섹터 힌트만(강등 only — 강세 힌트는 의도적 미소비 = 추격 격상 금지).
    부재/파손 = frozenset()(byte-inert)."""
    raw = _load_brief_cached(path)
    return frozenset(
        h["sector"] for h in raw.get("kr_sector_hints") or []
        if isinstance(h, dict) and h.get("direction") == "약세" and isinstance(h.get("sector"), str)
    )


def compute_morning_sector_caution(
    symbol: str, *, now, enabled: bool,
    caution_sectors: frozenset[str], sector_rs_lookup,
) -> bool:
    """D-3 순수 판정(양 루프 단일 소스): 개장 첫 창(KR_MORNING_PRIME_*) ∧ 약세 힌트 섹터 소속 ∧
    게이트 ON → True(watcher 7축 강등 입력). 어느 입력이든 결측 = False(fail-open·byte-identical)."""
    if not enabled or not caution_sectors or now is None or sector_rs_lookup is None:
        return False
    from stockbot.markets.kr.calendar.market_session import (
        KR_MORNING_PRIME_END,
        KR_MORNING_PRIME_START,
        is_in_kr_window,
    )
    if not is_in_kr_window(now, KR_MORNING_PRIME_START, KR_MORNING_PRIME_END):
        return False
    try:
        sig = sector_rs_lookup.get_sector_rs(symbol)
    except Exception:
        return False
    return sig is not None and getattr(sig, "sector", None) in caution_sectors


def load_add_caution(path: str | Path | None) -> bool:
    """D-2: 불타기 보류 권고(bool). 부재/파손/비-True = False(veto 없음 = 기존 거동)."""
    return _load_brief_cached(path).get("add_caution") is True


__all__ = ["INTERPRETATION_FILENAME", "compute_morning_sector_caution", "load_add_caution", "load_caution_sectors", "load_severity_map", "output_schema_for", "refresh_interpretation_brief"]
