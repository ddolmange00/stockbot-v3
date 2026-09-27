"""Calendar semantic producer — declared importance, expectation sources, release reading (KR + US).

Input (read-only): ``<state>/us_market_brief.json`` (US econ calendar + earnings),
``<state>/kr_macro_calendar.json`` (MODS release schedule), ``<state>/kr_earnings_calendar.json``,
and the macro release ledger ``<state>/macro_releases.sqlite3`` opened **read-only**
(``mode=ro``) through the ledger's own fold (``MacroReleaseStore.latest`` — accumulated schedule →
consensus → actual → observed reactions).

Per calendar row (keyed by the id the desk uses: the producer's ``event_id``, or
``{KR|US}:EARN:{symbol}:{date}`` for earnings):

* **importance** — ``semantic.importance.calendar_importance`` (release tier table · foreign
  source tier · covered earnings);
* **expectation** — where it comes from, or why there is none. US survey consensus = the macro
  collector's ``consensus_source`` (FairEconomy weekly export) *only when captured before the
  release* (a consensus without a capture stamp or captured at/after the release is not offered
  as an expectation — no look-ahead); US model nowcast = its ``model_nowcast_source``;
  KR has no public survey-consensus source (paid surveys only) — stated, not filled;
* **release reading** (US, released within ``--release-days``) — the observed facts (actual vs
  usable consensus vs previous, the deterministic ``interpret_macro_release`` codes, and the
  reaction-observation layer's +5/+30-minute timeline per axis) and an AI explanation over exactly
  those facts (``semantic.digest``, ``RELEASE``). An outcome is only read after its release instant.

Output: ``<observe>/semantic/calendar_semantic.json`` (``calendar_semantic.v1``).
"""
from __future__ import annotations

import sqlite3
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.analysis.macro_interpretation import interpret_macro_release
from stockbot.analysis.semantic.digest import (
    ClassifyFn,
    cached_digest,
    classification_input,
    classify_direction,
    digest_view,
    input_fingerprint,
    produce_digest,
)
from stockbot.analysis.semantic.importance import (
    CALENDAR_IMPORTANCE_VERSION,
    calendar_importance,
    rule_tables,
)
from stockbot.analysis.semantic.llm import ChatFn, LlmAvailability
from stockbot.market_data.macro_release_store import MACRO_RELEASE_STORE_FILENAME, MacroReleaseStore
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

SCHEMA = "calendar_semantic.v1"
OUTPUT_FILENAME = "calendar_semantic.json"
LOOKBACK_DAYS = 90
LOOKAHEAD_DAYS = 45
KR_CONSENSUS_REASON = (
    "국장 지표의 설문 예상치를 공개하는 원천 없음(유료 설문만 존재) — 공식 일정만"
)
KR_ACTUAL_REASON = (
    "국장 지표 발표값 원천 미연결 — 국가데이터처 KOSIS 공개 API 로 받을 수 있음(키·통계표 확인 필요)"
)
US_CONSENSUS_SOURCES = {
    "FAIRECONOMY_WEEKLY_EXPORT": "FairEconomy(ForexFactory) 주간 공개 일정 파일 — 발표 전 수집분만",
}
AXIS_LABELS = {"US2Y": "미국 2년물(수익률 방향 대리)", "DXY": "달러지수", "NQ": "나스닥100 선물",
               "BTC": "비트코인 선물", "USDKRW": "원/달러"}


class _ReadOnlyMacroStore(MacroReleaseStore):
    """The ledger's fold over a read-only connection — no DDL, no WAL switch, no write."""

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)

    def _connect(self) -> sqlite3.Connection:
        return sqlite3.connect(f"file:{self.path.as_posix()}?mode=ro", uri=True, timeout=10.0)


def _date(value: object) -> str | None:
    text = str(value or "").strip()
    if len(text) == 8 and text.isdigit():
        return f"{text[:4]}-{text[4:6]}-{text[6:]}"
    if len(text) == 10 and text[4] == "-" and text[7] == "-":
        return text
    return None


def _number(value: object) -> float | None:
    try:
        number = float(value)  # type: ignore[arg-type]
    except (TypeError, ValueError):
        return None
    return number if number == number and abs(number) != float("inf") else None


def usable_consensus(event: Mapping[str, Any]) -> tuple[float | None, str | None]:
    """(survey consensus, why it is not usable) — captured before the release, not rejected."""
    # A later capture the collector rejected (``consensus_rejected_reason``) carries no value; the
    # folded value is an earlier capture's, judged here by its own capture stamp.
    consensus = _number(event.get("survey_consensus"))
    if consensus is None:
        return None, "설문 예상치 없음"
    captured = str(event.get("consensus_captured_at_utc") or "")
    released = str(event.get("released_at_utc") or event.get("scheduled_at_utc") or "")
    if not captured:
        return None, "설문 예상치 수집 시각 없음 — 발표 전 값인지 확인 불가"
    if released and captured >= released:
        return None, "설문 예상치가 발표 뒤에 수집됨 — 예상으로 쓰지 않음"
    return consensus, None


def release_facts(event: Mapping[str, Any], interpretation: Mapping[str, Any]) -> list[dict[str, Any]]:
    """The observed facts of one released event (ids ``R-…``) — what the AI reading may cite."""
    unit = str(event.get("unit") or "") or None
    kind = str(event.get("kind") or "")
    facts: list[dict[str, Any]] = []

    def add(fact_id: str, kind_: str, label: str, value: Any, text: str, unit_: str | None = unit) -> None:
        facts.append({"fact_id": fact_id, "kind": kind_, "label": label, "text": text,
                      "value": value, "unit": unit_})

    actual = _number(event.get("actual"))
    if actual is not None:
        add("R-ACTUAL", "ACTUAL", f"{kind} 실제치({event.get('data_period') or '기간 미상'})",
            actual, f"{actual:g}{unit or ''}")
    consensus, _why = usable_consensus(event)
    if consensus is not None:
        add("R-CONSENSUS", "CONSENSUS", f"설문 예상({event.get('consensus_source')})",
            consensus, f"{consensus:g}{unit or ''}")
    nowcast = _number(event.get("model_nowcast"))
    if nowcast is not None:
        add("R-NOWCAST", "NOWCAST", f"모델 예측({event.get('model_nowcast_source')})",
            nowcast, f"{nowcast:g}{unit or ''}")
    for key, label in (("previous_initial", "이전치(최초)"), ("previous_revised", "이전치(수정)")):
        value = _number(event.get(key))
        if value is not None:
            add(f"R-{key.upper()}", "PREVIOUS", label, value, f"{value:g}{unit or ''}")
    add("R-WHAT_CHANGED", "CODE", "예상 대비", interpretation.get("what_changed"),
        str(interpretation.get("what_changed")), None)
    surprise = _number(interpretation.get("surprise"))
    if surprise is not None and consensus is not None:
        add("R-SURPRISE", "SURPRISE", "실제-예상", surprise, f"{surprise:+g}{unit or ''}")
    timeline = event.get("reaction_timeline")
    if isinstance(timeline, Mapping):
        for axis in sorted(timeline):
            points = timeline.get(axis)
            if not isinstance(points, Mapping):
                continue
            for window in sorted(points, key=lambda w: int(w) if str(w).isdigit() else 0):
                value = _number(points.get(window))
                if value is None:
                    continue
                add(f"R-RX-{axis}-{window}", "REACTION",
                    f"{AXIS_LABELS.get(axis, axis)} 발표 뒤 +{window}분", value,
                    f"{value:+.4g}%", "PERCENT")
    confirmation = interpretation.get("confirmation")
    if confirmation:
        add("R-CONFIRMATION", "CODE", "반응 정렬(결정론 규칙)", confirmation, str(confirmation), None)
    return facts


def reaction_rows(event: Mapping[str, Any]) -> list[dict[str, Any]]:
    """One row per observed axis: ``{axis, label, basis, windows[{minutes, change_pct}], gap}`` —
    the reaction-observation layer's timeline as structured values (percent change vs the last
    completed 5-minute bar before the release)."""
    timeline = event.get("reaction_timeline") if isinstance(event.get("reaction_timeline"), Mapping) else {}
    basis = event.get("reaction_basis") if isinstance(event.get("reaction_basis"), Mapping) else {}
    gaps = event.get("reaction_gaps") if isinstance(event.get("reaction_gaps"), Mapping) else {}
    rows: list[dict[str, Any]] = []
    for axis in sorted(set(timeline) | set(gaps)):
        points = timeline.get(axis) if isinstance(timeline.get(axis), Mapping) else {}
        windows = [
            {"minutes": int(window), "change_pct": _number(points.get(window))}
            for window in sorted(points, key=lambda w: int(w) if str(w).isdigit() else 0)
            if str(window).isdigit()
        ]
        gap = gaps.get(axis)
        rows.append({
            "axis": axis,
            "label": AXIS_LABELS.get(axis, axis),
            "basis": basis.get(axis),
            "windows": windows,
            "gap": gap if isinstance(gap, str) else (None if gap is None else str(gap)),
        })
    return rows


@dataclass
class RunResult:
    record: dict[str, Any]
    partial: bool
    no_input: bool


def run(
    *,
    state_dir: Path,
    observe_dir: Path,
    now: datetime,
    llm: LlmAvailability,
    chat_fn: ChatFn | None = None,
    classify_fn: ClassifyFn | None = None,
    release_days: int = 14,
    max_llm: int = 4,
    log: Callable[[str], None] = print,
) -> RunResult:
    now_utc = now.astimezone(UTC)
    now_iso = now_utc.isoformat()
    out_dir = observe_dir / "semantic"
    digest_cache = out_dir / "cache" / "digests"
    inputs: dict[str, Any] = {}
    items: dict[str, Any] = {}

    def put(row_id: str, market: str, kind: str, code: str | None, **extra: Any) -> dict[str, Any]:
        item = items.setdefault(row_id, {
            "id": row_id, "market": market, "kind": kind, "code": code,
            "importance": calendar_importance(market=market, kind=kind, code=code,
                                              importance_raw=extra.pop("importance_raw", None)),
            "expectation": None, "release_reading": None,
        })
        item.update(extra)
        return item

    brief = read_json_or_none(state_dir / "us_market_brief.json")
    if isinstance(brief, dict):
        econ = [e for e in brief.get("econ_calendar") or [] if isinstance(e, Mapping)]
        earnings = [e for e in brief.get("earnings") or [] if isinstance(e, Mapping)]
        inputs["us_market_brief"] = {"status": "READ", "econ": len(econ), "earnings": len(earnings),
                                     "as_of": brief.get("fetched_at_utc")}
        for row in econ:
            name = str(row.get("name") or "")
            row_id = str(row.get("event_id") or "") or f"US:ECON:{name}:{_date(row.get('date')) or ''}"
            put(row_id, "US", "MACRO", name or None)
        for row in earnings:
            symbol = str(row.get("symbol") or "")
            put(f"US:EARN:{symbol}:{_date(row.get('date')) or ''}", "US", "EARNINGS", symbol or None)
    else:
        inputs["us_market_brief"] = {"status": "MISSING" if not (state_dir / "us_market_brief.json").exists() else "UNREADABLE"}

    kr_macro = read_json_or_none(state_dir / "kr_macro_calendar.json")
    if isinstance(kr_macro, dict):
        rows = [r for r in kr_macro.get("rows") or [] if isinstance(r, Mapping)]
        inputs["kr_macro_calendar"] = {"status": "READ", "rows": len(rows),
                                       "as_of": kr_macro.get("generated_at_utc")}
        for row in rows:
            kind = str(row.get("kind") or "")
            row_id = str(row.get("event_id") or "")
            if not row_id:
                continue
            put(row_id, "KR", "MACRO", kind or None,
                expectation={"status": "NO_SOURCE", "survey_source": None, "model_source": None,
                             "reason": KR_CONSENSUS_REASON},
                release_reading={"status": "NO_SOURCE", "reason": KR_ACTUAL_REASON})
    else:
        inputs["kr_macro_calendar"] = {"status": "MISSING" if not (state_dir / "kr_macro_calendar.json").exists() else "UNREADABLE"}

    kr_earn = read_json_or_none(state_dir / "kr_earnings_calendar.json")
    if isinstance(kr_earn, dict):
        rows = [r for r in kr_earn.get("rows") or [] if isinstance(r, Mapping)]
        inputs["kr_earnings_calendar"] = {"status": "READ", "rows": len(rows)}
        for row in rows:
            symbol = str(row.get("symbol") or "")
            put(f"KR:EARN:{symbol}:{_date(row.get('date')) or ''}", "KR", "EARNINGS", symbol or None)
    else:
        inputs["kr_earnings_calendar"] = {"status": "MISSING" if not (state_dir / "kr_earnings_calendar.json").exists() else "UNREADABLE"}

    store_path = state_dir / MACRO_RELEASE_STORE_FILENAME
    events: list[dict[str, Any]] = []
    if store_path.exists():
        try:
            events = _ReadOnlyMacroStore(store_path).latest(
                (now_utc - timedelta(days=LOOKBACK_DAYS)).isoformat(),
                (now_utc + timedelta(days=LOOKAHEAD_DAYS)).isoformat(),
            )
            inputs["macro_releases"] = {"status": "READ", "events": len(events)}
        except (sqlite3.Error, ValueError, TypeError) as exc:
            inputs["macro_releases"] = {"status": "UNREADABLE", "error": type(exc).__name__}
    else:
        inputs["macro_releases"] = {"status": "MISSING"}

    llm_left = max(0, max_llm)
    counts = {"rows": 0, "direction_decided": 0, "direction_undecided": 0, "direction_unavailable": 0, "readings_produced": 0, "readings_cached": 0,
              "readings_unavailable": 0, "readings_rejected": 0}
    release_floor = (now_utc - timedelta(days=release_days)).isoformat()
    for event in events:
        country = str(event.get("country") or "US").upper()
        row_id = str(event.get("event_id") or "")
        if not row_id:
            continue
        if country in {"US", "USD"}:
            if row_id not in items:
                put(row_id, "US", "MACRO", str(event.get("kind") or "") or None)
            item = items[row_id]
            consensus, why = usable_consensus(event)
            source = str(event.get("consensus_source") or "") or None
            item["expectation"] = {
                "status": "SURVEY" if consensus is not None else "NONE",
                "survey_source": source,
                "survey_source_label": US_CONSENSUS_SOURCES.get(source or ""),
                "model_source": event.get("model_nowcast_source"),
                "reason": why,
            }
            released = str(event.get("released_at_utc") or "")
            if _number(event.get("actual")) is None or not released or released > now_iso:
                item["release_reading"] = {"status": "BEFORE_RELEASE",
                                           "reason": "발표 전 — 발표 뒤 실제치·반응으로 읽음"}
                continue
            if released < release_floor:
                item["release_reading"] = {"status": "OUT_OF_WINDOW",
                                           "reason": f"발표 {release_days}일 지남 — 해석 대상 밖"}
                continue
            reactions = event.get("reactions") if isinstance(event.get("reactions"), Mapping) else {}
            # The surprise codes are read against a *usable* consensus only — one captured after
            # the release (or rejected by the collector) is not an expectation.
            interp_event = dict(event)
            if consensus is None:
                interp_event["survey_consensus"] = None
            interpretation = interpret_macro_release(interp_event, reactions)
            facts = release_facts(event, interpretation)
            text = "\n".join(f"[{f['fact_id']}] {f['label']}: {f['text']}" for f in facts)
            reading: dict[str, Any] = {
                "status": "OBSERVED",
                "released_at_utc": released,
                "actual_first_captured_at_utc": event.get("actual_first_captured_at_utc"),
                "reaction_captured_at_utc": event.get("reaction_captured_at_utc"),
                # Structured, not strings: the codes (glossary domains on the desk) and one row per
                # observed axis with its windows — what the popup renders as a table.
                "codes": {
                    "what_changed": interpretation.get("what_changed"),
                    "confirmation": interpretation.get("confirmation"),
                    "reaction_quality": event.get("reaction_quality"),
                    "policy_version": interpretation.get("policy_version"),
                },
                "numbers": {
                    "actual": _number(event.get("actual")),
                    "consensus": consensus,
                    "surprise": _number(interpretation.get("surprise")) if consensus is not None else None,
                    "previous_initial": _number(event.get("previous_initial")),
                    "previous_revised": _number(event.get("previous_revised")),
                    "unit": event.get("unit"),
                },
                "reactions": reaction_rows(event),
                "facts": facts,
                "digest": digest_view(None),
            }
            if not llm.available:
                counts["readings_unavailable"] += 1
                reading["digest"] = digest_view(None, unavailable_reason=llm.reason)
            else:
                hit = cached_digest(digest_cache, kind="RELEASE", key=row_id,
                                    fingerprint=input_fingerprint(text, facts), model=llm.model)
                if hit is not None:
                    counts["readings_cached"] += 1
                    reading["digest"] = digest_view(hit)
                elif llm_left > 0:
                    llm_left -= 1
                    record = produce_digest(kind="RELEASE", key=row_id,
                                            title=f"{event.get('kind')} {event.get('data_period') or ''}".strip(),
                                            document_text=text, facts=facts, cache_dir=digest_cache,
                                            model=llm.model, chat_fn=chat_fn, now=now_iso)
                    status = record.get("status")
                    counts["readings_produced" if status == "PRODUCED" else
                           "readings_unavailable" if status == "UNAVAILABLE" else
                           "readings_rejected"] += 1
                    reading["digest"] = digest_view(record)
                else:
                    reading["digest"] = {**digest_view(None), "status": "PENDING",
                                         "reason": "이번 실행 AI 해석 예산 소진 — 다음 실행"}
            title = f"{event.get('kind')} {event.get('data_period') or ''}".strip()
            state, basis = classification_input(title, reading["digest"].get("summary"), text)
            reading["direction"] = classify_direction(
                kind="RELEASE", key=row_id, text=state, input_basis=basis, cache_dir=digest_cache,
                classify_fn=classify_fn, now=now_iso)
            counts[f"direction_{str(reading['direction'].get('status')).lower()}"] += 1
            item["release_reading"] = reading
        elif country != "KR":
            if event.get("actual") is not None:
                continue
            put(row_id, country, "MACRO", str(event.get("kind") or "") or None,
                importance_raw=event.get("importance_raw"),
                expectation={"status": "NONE", "survey_source": None, "model_source": None,
                             "reason": None,  # the row already says it: 미국 밖 일정이라 예상 숫자 없음
                             "note": "해외 보조 일정은 숫자 예상치를 싣지 않음(원문 문자열만)"})
    counts["rows"] = len(items)
    no_input = all(block.get("status") != "READ" for block in inputs.values())
    partial = counts["readings_unavailable"] > 0 or counts["direction_unavailable"] > 0
    record = {
        "schema": SCHEMA,
        "generated_at_utc": now_iso,
        "producer": "stockbot.analysis.semantic.calendar",
        "authority": "EXPLANATION_ONLY",
        "inputs": inputs,
        "llm": llm.to_dict(),
        "rule_version": CALENDAR_IMPORTANCE_VERSION,
        "rule_table": rule_tables()[CALENDAR_IMPORTANCE_VERSION],
        "expectation_sources": {
            "US": {"survey": US_CONSENSUS_SOURCES, "model": "CLEVELAND_FED_NOWCAST 등 매크로 수집기의 model_nowcast_source"},
            "KR": {"survey": None, "reason": KR_CONSENSUS_REASON},
        },
        "counts": counts,
        "items": dict(sorted(items.items())),
    }
    write_json(out_dir / OUTPUT_FILENAME, record)
    log(
        f"[semantic_calendar] rows={counts['rows']} readings produced={counts['readings_produced']} "
        f"cached={counts['readings_cached']} unavailable={counts['readings_unavailable']} "
        f"rejected={counts['readings_rejected']} llm={llm.status}"
    )
    return RunResult(record=record, partial=partial, no_input=no_input)


__all__ = ["OUTPUT_FILENAME", "SCHEMA", "release_facts", "run", "usable_consensus"]
