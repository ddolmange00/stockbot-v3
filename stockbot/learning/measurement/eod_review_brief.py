"""EOD 매매 회고 브리핑 producer — 장마감 후 로컬 LLM(qwen2.5:14b)이 당일 매매를 회고(Advisor·표시 전용).

owner 2026-07-22(SH-8.3): "14b 모델이 할 수 있는게 실시간성이 부족하니까 장마감하고 자가회고나,
매매복기, 그리고 나한테 어디를 보완해야할지를 대시보드에 브리핑해주도록 하자. 코드 어디가 문제가
있다. 어디가 제대로 데이터가 안들어온다 등등 내가 일일이 확인 못하는 부분을 14b가 그래도 좀
브리핑하게 해주자." — ``interpretation_brief``(실시간 국면 해석) 파이프라인과 **같은 패턴**(fingerprint
캐시·절대 raise 없음·JSON 스키마 검증·환각 차단)을 장마감 1회 배치로 얹는다. 별도 LLM 배선 신설 아님.

입력(전부 이미 디스크에 있다 — 새 fetch 0):
  - 당일 청산 거래: ``<ledger_partition_dir>/trade_events-<date>.jsonl`` → :func:`build_closed_trades`
    (결정론·멱등). 이 파일 단독만 읽는다(스팬 아님) — day-sleeve 는 진입=청산 같은 날 파일에 공존하므로
    귀속이 정확하고, verdict/digest EOD 슬롯과 동일하게 "그 날짜의 원장"이라는 owner 의도와 정합한다.
  - 거절 코호트: ``<verdict_dir>/KR_eod_<date>.json``(verdict_runner 산출 — 이 브리핑보다 먼저 돌아야
    한다, ``scripts/run_eod_review.py`` 참조).
  - 데이터 건강: ``dashboard.progress_reader.ProgressReader`` — **방어적 조회**(SH-8.7 미완성 가정,
    hasattr/키 존재 확인만 — 부재해도 얼어붙지 않는다).

**계약(owner 실측 근거 2026-07-22, M4: 같은 판정과제 7b=1/8·14b=7/8, Fisher p=0.0101 — 14b 도 8번 중
1번은 틀린다)**: 기계적 비교("이 값이 범위 안인가"·"몇일 결손인가")는 LLM 에 시키지 않고 이 모듈이
미리 계산해 사실로 넘긴다. LLM 은 "왜"·"그래서"만 서술한다. 표본 부족(당일 청산 0건)은 LLM 을
호출하지 않고 honest blank 로 남긴다(과일반화 방지 — 대표님 이미 알려진 실패 모드).

날조 차단: 출력에 나온 6자리 종목코드가 ``당일_청산_거래`` 의 실제 종목 집합에 없으면 전체 폐기
(``interpretation_brief._match`` 뉴스 헤드라인 매칭의 선례를 종목코드 검증으로 옮긴 것).
"""
from __future__ import annotations

import hashlib
import json
import logging
import re
from pathlib import Path
from typing import Any

import httpx

from stockbot.analysis.interpretation_brief import _DEFAULT_MODEL
from stockbot.learning.exit_attribution.closed_trade_builder import (
    build_closed_trades_with_diagnostics,
)
from stockbot.learning.exit_attribution.journal_writer import trade_events_filename
from stockbot.learning.measurement.shadow_trade_summary import gross_pnl, net_pnl, net_r
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_CONTEXT_TOKENS, OLLAMA_CHAT_URL
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

logger = logging.getLogger(__name__)

_OLLAMA_URL = OLLAMA_CHAT_URL
_TIMEOUT_SEC = 900.0  # interpretation_brief 동형(로컬 LLM·데몬 아닌 배치 스크립트라 여유 그대로)
_MAX_FIELD = 700
_MAX_ASKS = 6
_MIN_SAMPLE_FOR_GENERALIZATION = 10  # 이 미만이면 LLM 에게 일반화 금지를 프롬프트로 강제

_VALID_AREAS = frozenset({"코드", "데이터", "전략", "운영"})
_SYMBOL_RE = re.compile(r"\b\d{6}\b")

_SYSTEM_PROMPT = f"""당신은 한국 주식 자동매매 봇의 장마감 후 회고를 쓰는 담당 애널리스트다. 아래
JSON 의 '사실'만 사용해 오늘 매매를 복기하고 봇 운영자(대표)에게 보완할 점을 보고한다.
규칙(위반 시 출력 폐기):
1. 입력 '당일_청산_거래' 에 없는 종목코드·수치·사실을 절대 만들지 마라.
2. 표본이 적으면(청산 건수가 {_MIN_SAMPLE_FOR_GENERALIZATION}건 미만) "이 전략은 안 된다/된다" 같은
   일반화된 결론을 내리지 말고 표본 수를 명시하며 잠정(provisional)으로만 서술하라.
3. "이 값이 범위 안인가"·"임계를 넘었는가" 같은 판정은 입력에 이미 계산돼 들어있다(승률·평균 R·
   결측률 등). 네가 다시 계산하거나 판정하지 말고, 주어진 숫자를 그대로 인용해 '왜'와 '그래서'만
   서술하라.
4. 출력은 반드시 아래 스키마의 JSON 만:
{{"today_review": "당일 매매 복기 2~4문장(무엇을 했고 결과가 어땠나 — 당일_청산_요약·당일_청산_거래
 근거)", "self_critique": "자가 회고 2~4문장(무엇을 놓쳤나·어떤 판단이 얕았나 — 청산사유·MFE/MAE·
 거절_코호트 근거로)", "owner_asks": [{{"area": "코드" 또는 "데이터" 또는 "전략" 또는 "운영" 중 하나만,
 "what": "무엇이 문제인가 1문장", "evidence": "입력의 어느 수치/사실에 근거하는가 1문장",
 "severity": 0.0~1.0}}], "caveats": "이 회고의 한계 1~2문장(표본 크기·결측 데이터 등)"}}.
severity = 그 문제의 심각성(0=사소, 1=긴급). owner_asks 는 최대 6개, 근거 없는 추측은 넣지 마라(빈
배열 허용). 한국어로 써라."""


def _clip(v: Any, n: int = _MAX_FIELD) -> str | None:
    return str(v)[:n] if isinstance(v, str) and v.strip() else None


def _closed_trades_for_date(
    ledger_partition_dir: str | Path, date_str: str
) -> tuple[list[ClosedTrade], int]:
    """``<ledger_partition_dir>/trade_events-<date>.jsonl`` 만(스팬 아님) 관용(honest-skip) 로드.

    반환 = (그 날짜 파일에서 조립된 CLOSED 상태 ClosedTrade[], malformed 라인 skip 수). 파일 부재
    (휴장/봇 미가동) = ([], 0). ``shadow_trade_summary`` 의 span 로더와 의도적으로 분리 — 이 브리핑은
    "그 날짜 원장"이 입력이라는 owner 의도이지 전체 히스토리 스팬이 아니다.
    """
    path = Path(ledger_partition_dir) / trade_events_filename(date_str)
    if not path.exists():
        return [], 0
    events: list[TradeEvent] = []
    malformed = 0
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
            if not isinstance(row, dict):
                raise TypeError("trade event is not a JSON object")
            events.append(TradeEvent.from_dict(row))
        except (TypeError, ValueError, json.JSONDecodeError):
            malformed += 1
    result = build_closed_trades_with_diagnostics(events)
    closed = [t for t in result.trades if t.status is TradeStatus.CLOSED]
    return closed, malformed


_MAX_DATA_HEALTH_CHARS = 4000  # 로컬 LLM 프롬프트 다이어트(interpretation_brief _MAX_NOTES 동형 의도)


def _load_data_health(progress_root: str | Path | None) -> dict[str, Any] | None:
    """``dashboard.progress_reader.ProgressReader`` 방어적 조회(SH-8.7 병행 작업 — 미완성 가정).

    ``data_health`` 섹션이 없거나 reader 자체가 실패해도(다른 에이전트가 동시 편집 중일 수 있음)
    honest None — 이 브리핑을 죽이지 않는다."""
    if progress_root is None:
        return None
    try:
        from stockbot.surface.dashboard.progress_reader import ProgressReader

        report = ProgressReader(progress_root).report()
    except Exception:  # SH-8.7 미완성/충돌 가능 — 방어적(hasattr 동형) 조회
        return None
    if not isinstance(report, dict):
        return None
    dh = report.get("data_health")
    return _trim_data_health(dh) if isinstance(dh, dict) else None


def _trim_data_health(dh: dict[str, Any]) -> dict[str, Any]:
    """data_health 가 과대(리스트형 위반 다건)면 건수+표본 3건만 남긴다(로컬 LLM 프롬프트 다이어트).

    SH-8.7 스키마는 병행 개발 중이라 특정 키를 가정하지 않고 리스트형 값 전부에 일반 적용한다."""
    try:
        encoded = json.dumps(dh, ensure_ascii=False, default=str)
    except (TypeError, ValueError):
        return dh
    if len(encoded) <= _MAX_DATA_HEALTH_CHARS:
        return dh
    trimmed: dict[str, Any] = {}
    for k, v in dh.items():
        trimmed[k] = {"count": len(v), "sample": v[:3]} if isinstance(v, list) else v
    return trimmed


def _trade_row(t: ClosedTrade) -> dict[str, Any]:
    """1 청산 거래 → LLM 입력 행. 비교/판정 없이 사실만(§계약 1)."""
    outcome = t.outcome
    feat = t.entry.feature_snapshot or {}
    conv = feat.get("conviction") if isinstance(feat.get("conviction"), dict) else {}
    exc = outcome.excursions if outcome is not None else None
    return {
        "symbol": t.entry.symbol,
        "strategy_id": t.entry.strategy_id,
        "setup_archetype": t.entry.setup_archetype,
        "exit_reason": outcome.exit_reason.value if outcome is not None else None,
        "exit_tier": outcome.exit_tier.value if outcome is not None else None,
        "holding_seconds": outcome.holding_seconds if outcome is not None else None,
        "net_pnl_krw": net_pnl(t),
        "net_r": net_r(t),
        "gross_pnl_krw": gross_pnl(t),
        "mfe_r": exc.mfe_r if exc is not None else None,
        "mae_r": exc.mae_r if exc is not None else None,
        "giveback_r": outcome.giveback_r if outcome is not None else None,
        "conviction_grade": conv.get("grade"),
        "conviction_score": conv.get("score"),
        "market_regime": feat.get("market_regime"),
        "scenario_entry": feat.get("scenario_entry"),
        "scenario_stop": feat.get("scenario_stop"),
    }


def _reject_cohort_facts(verdict: dict[str, Any] | None) -> dict[str, Any] | None:
    """verdict_reports/KR_eod_<date>.json → LLM 입력(결측률 등 비교값은 여기서 미리 계산·§계약 1)."""
    if not isinstance(verdict, dict):
        return None
    total = verdict.get("total_rejects")
    missed = verdict.get("missed_rejects")
    good = verdict.get("good_rejects")
    missed_rate = (
        missed / total
        if isinstance(total, (int, float)) and total and isinstance(missed, (int, float))
        else None
    )
    gates: list[dict[str, Any]] = []
    for g in verdict.get("per_gate") or []:
        if not isinstance(g, dict):
            continue
        gates.append({
            "게이트": g.get("gate"),
            "필수차단": g.get("is_hard"),
            "차단_건수": g.get("blocked_count"),
            "결측_건수": g.get("missed_count"),
            "회수가능_결측_100건당": g.get("recoverable_missed_per_100_admitted"),
        })
    return {
        "라벨": verdict.get("label"),
        "총_거절": total,
        "결측_거절": missed,
        "우량_거절": good,
        "결측률": missed_rate,
        "게이트별": gates,
    }


def _facts(
    date_str: str,
    closed: list[ClosedTrade],
    verdict: dict[str, Any] | None,
    data_health: dict[str, Any] | None,
) -> dict[str, Any]:
    """당일 청산 + 거절 코호트 + 데이터 건강 → LLM 입력(비교/집계는 전부 여기서 코드가 계산·§계약 1)."""
    rows = [_trade_row(t) for t in closed]
    net_pnls = [r["net_pnl_krw"] for r in rows if r["net_pnl_krw"] is not None]
    net_rs = [r["net_r"] for r in rows if r["net_r"] is not None]
    win = sum(1 for v in net_pnls if v > 0)
    loss = sum(1 for v in net_pnls if v < 0)
    flat = len(net_pnls) - win - loss
    summary = {
        "청산_건수": len(closed),
        "net_계산가능_건수": len(net_pnls),
        "승": win,
        "패": loss,
        "보합": flat,
        "승률": (win / len(net_pnls)) if net_pnls else None,
        "총_net_손익_krw": sum(net_pnls) if net_pnls else None,
        "평균_net_R": (sum(net_rs) / len(net_rs)) if net_rs else None,
    }
    return {
        "날짜": date_str,
        "당일_청산_요약": summary,
        "당일_청산_거래": rows,
        "거절_코호트": _reject_cohort_facts(verdict),
        "데이터_건강": data_health,
    }


def _unknown_symbols(text: str | None, known: frozenset[str]) -> set[str]:
    if not text:
        return set()
    return {m for m in _SYMBOL_RE.findall(text) if m not in known}


def _validate(raw: Any, facts: dict[str, Any]) -> dict[str, Any] | None:
    """LLM 출력 스키마 검증 + 환각 종목코드 차단. 불일치/환각 = None(전체 드롭·부분 신뢰 금지)."""
    if not isinstance(raw, dict):
        return None
    known_symbols = frozenset(
        r["symbol"] for r in facts.get("당일_청산_거래") or [] if r.get("symbol")
    )
    today_review = _clip(raw.get("today_review"))
    self_critique = _clip(raw.get("self_critique"))
    caveats = _clip(raw.get("caveats"))
    if today_review is None and self_critique is None:
        return None  # 핵심 서술 전무 = 폐기
    for text in (today_review, self_critique, caveats):
        if _unknown_symbols(text, known_symbols):
            return None  # 입력에 없는 종목코드 발명 = 환각 → 전체 폐기

    asks: list[dict[str, Any]] = []
    for item in (raw.get("owner_asks") or [])[:_MAX_ASKS]:
        if not isinstance(item, dict):
            continue
        area = item.get("area")
        what = _clip(item.get("what"), 300)
        evidence = _clip(item.get("evidence"), 400)
        sev = item.get("severity")
        sev = float(sev) if isinstance(sev, (int, float)) and 0.0 <= float(sev) <= 1.0 else None
        if area not in _VALID_AREAS or what is None or evidence is None or sev is None:
            continue
        if _unknown_symbols(what, known_symbols) or _unknown_symbols(evidence, known_symbols):
            continue  # 항목 단위 환각 드롭(interpretation_brief news_notes 동형)
        asks.append({"area": area, "what": what, "evidence": evidence, "severity": sev})

    return {
        "today_review": today_review or "",
        "self_critique": self_critique or "",
        "owner_asks": asks,
        "caveats": caveats or "",
    }


# ``format: "json"`` 은 문법만 보장한다 — 키 이름도 area enum 도 보장하지 않는다. 아래 스키마는
# :func:`_validate` 가 받아들이는 구조 그대로이며, area 는 `_VALID_AREAS` 로 enum 바인딩한다.
# 종목코드 환각 차단은 스키마로 표현할 수 없으므로 사후 검증이 계속 소유한다(이중 방어).
_SCHEMA_STRING = {"type": "string", "minLength": 1}
_OUTPUT_SCHEMA: dict[str, Any] = {
    "type": "object",
    "required": ["today_review", "self_critique", "owner_asks", "caveats"],
    "properties": {
        "today_review": _SCHEMA_STRING,
        "self_critique": _SCHEMA_STRING,
        "owner_asks": {
            "type": "array",
            "maxItems": _MAX_ASKS,
            "items": {
                "type": "object",
                "required": ["area", "what", "evidence", "severity"],
                "properties": {
                    "area": {"type": "string", "enum": sorted(_VALID_AREAS)},
                    "what": _SCHEMA_STRING,
                    "evidence": _SCHEMA_STRING,
                    "severity": {"type": "number", "minimum": 0.0, "maximum": 1.0},
                },
                "additionalProperties": False,
            },
        },
        "caveats": _SCHEMA_STRING,
    },
    "additionalProperties": False,
}


def _default_generate(model: str, facts: dict[str, Any]) -> Any:
    """Ollama /api/chat(format=JSON Schema·저온). 실패는 caller 가 잡는다(형제 경로 동형)."""
    resp = httpx.post(_OLLAMA_URL, json={
        "model": model,
        "messages": [
            {"role": "system", "content": _SYSTEM_PROMPT},
            {"role": "user", "content": json.dumps(facts, ensure_ascii=False)},
        ],
        "format": _OUTPUT_SCHEMA,
        "stream": False,
        "think": False,  # 스키마 JSON 경로 — 사고 토큰이 예산을 먹어 본문이 잘림(실측 2026-09-05)
        "options": {"temperature": 0.2, "num_ctx": DEFAULT_LOCAL_LLM_CONTEXT_TOKENS},
    }, timeout=_TIMEOUT_SEC)
    resp.raise_for_status()
    return json.loads(resp.json()["message"]["content"])


def _fingerprint(
    date_str: str,
    closed: list[ClosedTrade],
    verdict: dict[str, Any] | None,
    data_health: dict[str, Any] | None,
) -> str:
    """재생성 트리거 지문. 같은 날 재실행(같은 청산·verdict·데이터건강) = LLM 재호출 0(§계약 4)."""
    ids = sorted(t.entry.trade_id for t in closed)
    ids_hash = hashlib.sha1("|".join(ids).encode("utf-8")).hexdigest()[:12]
    verdict_label = verdict.get("label") if isinstance(verdict, dict) else None
    dh_json = json.dumps(data_health, sort_keys=True, default=str) if isinstance(data_health, dict) else ""
    dh_hash = hashlib.sha1(dh_json.encode("utf-8")).hexdigest()[:8]
    return f"{date_str}|{len(ids)}|{ids_hash}|{verdict_label}|{dh_hash}"


def refresh_eod_review_brief(
    out_dir: str | Path,
    ledger_partition_dir: str | Path,
    verdict_dir: str | Path,
    *,
    date_str: str | None = None,
    now=None,
    model: str = _DEFAULT_MODEL,
    generate_fn=None,
    progress_root: str | Path | None = None,
) -> dict[str, Any] | None:
    """장마감 EOD 회고 브리핑 갱신(fingerprint 캐시 — 같은 입력이면 LLM 1회만). 절대 raise 없음.

    반환 = 현재 브리핑 dict(생성 실패=구 리포트 유지·전무=None). 당일 청산 0건이면 LLM 미호출·
    honest blank(``trade_count=0``)로 영속(§계약 — 표본 부족 시 침묵). 산출 경로 =
    ``<out_dir>/KR_eod_review_<date_str>.json``(verdict_reports/improvement 동형 dated 계약).
    """
    resolved_date = date_str
    try:
        resolved_date = date_str or market_trading_date("KR", now)
        out_path = Path(out_dir) / f"KR_eod_review_{resolved_date}.json"
        cached = read_json_or_none(out_path)

        closed, _malformed = _closed_trades_for_date(ledger_partition_dir, resolved_date)
        if not closed:
            blank = {
                "today_review": "",
                "self_critique": "",
                "owner_asks": [],
                "caveats": f"{resolved_date} 청산 거래 0건 — 표본 부족으로 회고 생략",
                "kst_date": resolved_date,
                "generated_at_utc": utc_now_iso(),
                "model": None,
                "source_fingerprint": f"{resolved_date}|0",
                "trade_count": 0,
            }
            write_json(out_path, blank)
            return blank

        verdict_raw = read_json_or_none(Path(verdict_dir) / f"KR_eod_{resolved_date}.json")
        verdict = verdict_raw if isinstance(verdict_raw, dict) else None
        data_health = _load_data_health(progress_root)

        fp = _fingerprint(resolved_date, closed, verdict, data_health)
        if isinstance(cached, dict) and cached.get("source_fingerprint") == fp:
            return cached  # 같은 입력 = 재생성 0

        facts = _facts(resolved_date, closed, verdict, data_health)
        gen = generate_fn if generate_fn is not None else _default_generate
        raw = gen(model, facts)
        brief = _validate(raw, facts)
        if brief is None:
            logger.warning(
                "eod_review_brief: LLM 출력 스키마 불일치/환각 — 이번 배치 폐기(구 리포트 유지)"
            )
            return cached if isinstance(cached, dict) else None
        brief.update({
            "kst_date": resolved_date,
            "generated_at_utc": utc_now_iso(),
            "model": model,
            "source_fingerprint": fp,
            "trade_count": len(closed),
        })
        write_json(out_path, brief)
        logger.info(
            "eod_review_brief: 재생성(date=%s trades=%d asks=%d)",
            resolved_date, len(closed), len(brief["owner_asks"]),
        )
        return brief
    except Exception as exc:  # 배치 스크립트 무중단 계약(interpretation_brief 동형)
        logger.warning("eod_review_brief refresh skipped (fail-soft): %s", exc)
        try:
            if resolved_date is not None:
                cached = read_json_or_none(Path(out_dir) / f"KR_eod_review_{resolved_date}.json")
                return cached if isinstance(cached, dict) else None
        except Exception:
            pass
        return None


__all__ = ["refresh_eod_review_brief"]
