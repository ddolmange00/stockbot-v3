"""Session brief producer — one market-specific brief per (market × phase) (``session_brief.v1``).

Owner 2026-09-27: "세션요약이 통합이랑 국장,미장이 똑같으면 안되지 국장탭에서는 국장 전용으로, 미장탭에서는
미장 전용으로 시장을 읽고 브리핑이 특화되어야지, 장중,장전,장마감 각각 에서."

* **Market** ``KR`` reads the KR market (KOSPI/KOSDAQ/VKOSPI/breadth from the lake, KR sector strength
  and sector investor flows, KR watchlist disclosures, the KR calendar, the KR Rust runner); overnight
  US is only an *input* section. KR market news is not an input: the feed is Naver News Search, whose
  terms bar feeding search results to AI (NAVER API terms 2.3, source-terms addendum K1, 2026-10-18). ``US`` reads the US market (index ETFs, breadth,
  sectors, US macro calendar and earnings, US news, SEC filings, the US runner); the Asian session is only
  an input. (CNN fear-greed left 2026-10-18 — its terms do not explicitly permit our automated use,
  source-terms addendum C5; the stored lake rows stay, owner decision.) ``ALL`` (통합) reads both sides to explain the links between them.
* **Phase** changes what is read (:data:`PLANS`): 장전 = the last close + overnight + today's calendar
  + the runner's plan; 장중 = live prints since the open + news/filings since the open + runner events;
  장마감 = the session's close + what moved + runner decisions + the next session's calendar.
* **Discipline** (filing/figure digest): the code extracts facts (each with provenance and as-of),
  a local LLM explains them under a forced JSON schema, and every sentence block must cite the fact
  ids it rests on (ids enum-bound — an unknown id rejects the whole answer). No template sentence
  is ever written as explanation: an LLM that is down, times out or answers out of contract leaves
  ``explanation: null`` with the reason (a gap), and inputs that cannot serve the phase are listed
  as gaps with their own reason.
* **Authority**: explanation only (``ARCHITECTURE`` §7). The brief never selects, sizes, enters or
  orders, and nothing reads it back as a trading input.

Storage (append-only, like ``market_briefs``): ``data/state/session_briefs/<MARKET>/<session_date>/
<PHASE>/<sequence:04d>_<brief_id>.json``. A brief carries its ``valid_until`` (the next phase's start),
which is the staleness rule the desk applies — a brief older than the current phase is shown with a
stale chip, never as current.
"""
from __future__ import annotations

import hashlib
import json
import logging
import re
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.analysis import session_brief_inputs as inputs
from stockbot.analysis.session_brief_inputs import (
    NS,
    Fact,
    FeatureRows,
    InputRead,
    Need,
    Roots,
    Session,
    iso_ns,
)
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_CONTEXT_TOKENS, DEFAULT_LOCAL_LLM_MODEL
from stockbot.shared.utils.text_hygiene import injection_reason

logger = logging.getLogger(__name__)

SCHEMA_VERSION = "session_brief.v1"
PROMPT_REVISION = "session-brief-v2"
BRIEFS_DIRNAME = "session_briefs"
MARKETS = ("KR", "US", "ALL")
PHASES = ("PRE", "INTRADAY", "CLOSE")
PHASE_LABEL = {"PRE": "장전", "INTRADAY": "장중", "CLOSE": "장마감"}
MARKET_LABEL = {"KR": "국장", "US": "미장", "ALL": "통합"}

_TEXT_MAX = 700
_HEADLINE_MAX = 240
_LLM_TIMEOUT_SEC = 600.0


class BriefError(ValueError):
    """A brief document that breaks the contract."""


# --------------------------------------------------------------------------- clock


@dataclass(frozen=True)
class MarketClock:
    code: str
    calendar: str
    tz: str
    #: 장전 opens this long before the session's open (KR 06:00, US 04:00 ET pre-market).
    pre_lead: timedelta


CLOCKS = {
    "KR": MarketClock("KR", "XKRX", "Asia/Seoul", timedelta(hours=3)),
    "US": MarketClock("US", "XNYS", "America/New_York", timedelta(hours=5, minutes=30)),
    # 통합 follows the KR session on the KST clock: the desk's day is Korean.
    "ALL": MarketClock("ALL", "XKRX", "Asia/Seoul", timedelta(hours=3)),
}

SessionsFn = Callable[[str, date, date], list[Session]]


def exchange_sessions(calendar: str, start: date, end: date) -> list[Session]:
    """Sessions of ``exchange_calendars`` (early closes and late opens included)."""
    import exchange_calendars as xc

    cal = xc.get_calendar(calendar)
    out = []
    for label in cal.sessions_in_range(start.isoformat(), end.isoformat()):
        out.append(Session(label.date(), int(cal.session_open(label).value),
                           int(cal.session_close(label).value)))
    return out


@dataclass(frozen=True)
class PhaseClock:
    market: str
    phase: str
    now_ns: int
    session: Session
    prev: Session
    next: Session
    window_start_ns: int
    valid_until_ns: int
    tz: str
    calendar: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "now": iso_ns(self.now_ns), "timezone": self.tz, "calendar": self.calendar,
            "session_open": iso_ns(self.session.open_ns), "session_close": iso_ns(self.session.close_ns),
            "previous_session": self.prev.day.isoformat(), "next_session": self.next.day.isoformat(),
            "window_start": iso_ns(self.window_start_ns), "valid_until": iso_ns(self.valid_until_ns),
        }


class OutOfWindow(Exception):
    """The phase cannot be produced now; ``trading_day`` says whether today is a session at all."""

    def __init__(self, reason: str, *, trading_day: bool) -> None:
        super().__init__(reason)
        self.trading_day = trading_day


def resolve_phase(market: str, phase: str, now_ns: int, sessions: SessionsFn) -> PhaseClock:
    """The session and window this (market, phase) run is for, or :class:`OutOfWindow`.

    A phase is produced only inside its own window on a session day (market-local clock):
    장전 = [open - lead, open) · 장중 = [open, close) · 장마감 = [close, local midnight). Anything else
    would describe a moment the brief was not written at (a 장마감 at 11:00 is not a close).
    """
    clock = CLOCKS[market]
    tz = ZoneInfo(clock.tz)
    local_now = datetime.fromtimestamp(now_ns / NS, tz)
    today = local_now.date()
    days = sessions(clock.calendar, today - timedelta(days=14), today + timedelta(days=14))
    days.sort(key=lambda s: s.day)
    index = next((i for i, s in enumerate(days) if s.day == today), None)
    if index is None:
        raise OutOfWindow(f"{today.isoformat()} 은 {clock.calendar} 거래일이 아님", trading_day=False)
    if index == 0 or index + 1 >= len(days):
        raise OutOfWindow("달력 범위 밖 — 전후 거래일을 모름", trading_day=True)
    session, prev, nxt = days[index], days[index - 1], days[index + 1]
    lead = int(clock.pre_lead.total_seconds() * NS)
    midnight = int(datetime.combine(today + timedelta(days=1), datetime.min.time(), tz).timestamp() * NS)
    windows = {
        "PRE": (session.open_ns - lead, session.open_ns, prev.close_ns, session.open_ns),
        "INTRADAY": (session.open_ns, session.close_ns, session.open_ns, session.close_ns),
        "CLOSE": (session.close_ns, midnight, session.open_ns, nxt.open_ns - lead),
    }
    start, end, window_start, valid_until = windows[phase]
    if not start <= now_ns < end:
        raise OutOfWindow(
            f"{MARKET_LABEL[market]} {PHASE_LABEL[phase]} 창 밖 — 창 [{iso_ns(start)}, {iso_ns(end)})",
            trading_day=True,
        )
    return PhaseClock(market, phase, now_ns, session, prev, nxt, window_start, valid_until,
                      clock.tz, clock.calendar)


def _latest_completed(sessions_list: Sequence[Session], now_ns: int) -> Session | None:
    done = [s for s in sessions_list if s.close_ns <= now_ns]
    return max(done, key=lambda s: s.close_ns) if done else None


# --------------------------------------------------------------------------- what each brief reads


@dataclass(frozen=True)
class Context:
    clock: PhaseClock
    roots: Roots
    feature_rows: FeatureRows
    sessions: SessionsFn


def _other_market_close(ctx: Context, calendar: str) -> Need | None:
    """The other market's last completed session (the overnight / Asia input)."""
    now = ctx.clock.now_ns
    today = datetime.fromtimestamp(now / NS, UTC).date()
    done = _latest_completed(ctx.sessions(calendar, today - timedelta(days=14), today + timedelta(days=1)), now)
    return Need.close_of(done) if done else None


def _own_need(ctx: Context) -> Need:
    clock = ctx.clock
    if clock.phase == "PRE":
        return Need.close_of(clock.prev)
    if clock.phase == "INTRADAY":
        return Need.live(clock.session, clock.session.open_ns)
    return Need.close_of(clock.session)


def _calendar_days(clock: PhaseClock) -> tuple[date, ...]:
    if clock.phase == "CLOSE":
        return (clock.session.day, clock.next.day)
    return (clock.session.day,)


def _plan(ctx: Context) -> list[InputRead]:
    c, r, f, now = ctx.clock, ctx.roots, ctx.feature_rows, ctx.clock.now_ns
    own = _own_need(ctx)
    start = c.window_start_ns
    days = _calendar_days(c)
    if c.market == "KR":
        reads = []
        if c.phase in ("PRE", "INTRADAY"):
            overnight = _other_market_close(ctx, "XNYS")
            reads += _us_side(ctx, overnight, role="INPUT", sectors=True)
        reads += [
            inputs.read_kr_index(own, r, now, f),
            inputs.read_kr_sectors(own, r, now),
            inputs.read_kr_sector_flow(own, r, now),
            inputs.read_disclosures("KR", own, r, now, start),
            inputs.read_kr_calendar(days, r, now),
            inputs.read_runner("KR", own, r, now, start),
        ]
        return reads
    if c.market == "US":
        reads = []
        if c.phase == "PRE":
            asia = _other_market_close(ctx, "XKRX")
            reads.append(_kr_index_or_gap(asia, r, now, f, role="INPUT"))
        reads += _us_side(ctx, own, role="PRIMARY", sectors=True)
        reads += [
            inputs.read_us_news(own, r, now, start),
            inputs.read_disclosures("US", own, r, now, start),
            inputs.read_us_calendar(_us_days(c), r, now),
            inputs.read_runner("US", own, r, now, start),
        ]
        return reads
    # 통합: both sides at the same KST instant — the KR session's own need, the US side's last close
    # (or its live prints while New York is open), both runners, both calendars for the KST day.
    us_need = _us_need_now(ctx)
    reads = [
        inputs.read_kr_index(own, r, now, f),
        *_us_side(ctx, us_need, role="PRIMARY", sectors=True),
        inputs.read_kr_sectors(own, r, now),
        inputs.read_kr_calendar(days, r, now),
        inputs.read_us_calendar(_us_upcoming_days(ctx), r, now),
        inputs.read_runner("KR", own, r, now, start),
        inputs.read_runner("US", own, r, now, start),
    ]
    return reads


def _us_days(clock: PhaseClock) -> tuple[date, ...]:
    return _calendar_days(clock)


def _us_upcoming_days(ctx: Context) -> tuple[date, ...]:
    """For 통합: the New York session in progress, else the next one (ET dates)."""
    now = ctx.clock.now_ns
    today = datetime.fromtimestamp(now / NS, UTC).date()
    us = sorted(ctx.sessions("XNYS", today - timedelta(days=2), today + timedelta(days=14)),
                key=lambda s: s.day)
    upcoming = next((s for s in us if s.close_ns > now), None)
    return (upcoming.day,) if upcoming else ()


def _us_need_now(ctx: Context) -> Need | None:
    now = ctx.clock.now_ns
    today = datetime.fromtimestamp(now / NS, UTC).date()
    us = ctx.sessions("XNYS", today - timedelta(days=14), today + timedelta(days=2))
    live = next((s for s in us if s.open_ns <= now < s.close_ns), None)
    if live is not None:
        return Need.live(live, live.open_ns)
    done = _latest_completed(us, now)
    return Need.close_of(done) if done else None


def _us_side(ctx: Context, need: Need | None, *, role: str, sectors: bool) -> list[InputRead]:
    r, f, now = ctx.roots, ctx.feature_rows, ctx.clock.now_ns
    if need is None:
        return [InputRead("us_index", "미장 지수(ETF)·시장 폭", role, "MISSING", "XNYS 달력",
                          reason="직전 미장 세션을 달력에서 찾지 못함")]
    reads = [inputs.read_us_index(need, r, now, f, role=role)]
    if sectors:
        reads.append(inputs.read_us_sectors(need, r, now, role=role))
    return reads


def _kr_index_or_gap(need: Need | None, roots: Roots, now: int, f: FeatureRows, *, role: str) -> InputRead:
    if need is None:
        return InputRead("kr_index", "국장 지수·변동성·시장 폭", role, "MISSING", "XKRX 달력",
                         reason="직전 국장 세션을 달력에서 찾지 못함")
    return inputs.read_kr_index(need, roots, now, f, role=role)


# --------------------------------------------------------------------------- LLM explanation

_FOCUS = {
    ("KR", "PRE"): "장전 브리핑이다. 밤사이 미장 결과(역할 INPUT 구획 — 입력일 뿐 주제가 아니다)가 오늘 국장에 줄 수 있는 "
                   "함의, 전일 국장 종가·업종 강도·업종별 수급, 오늘 국장 일정과 공시, 국장 러너의 오늘 준비 상태를 읽는다.",
    ("KR", "INTRADAY"): "장중 브리핑이다. 개장 이후 국장 지수·변동성·업종·수급의 흐름과 창 안의 공시, 국장 러너의 "
                        "발견·종결 사건을 읽는다. 실시간 값이 없으면 없다고 말한다.",
    ("KR", "CLOSE"): "장마감 브리핑이다. 오늘 국장 세션의 결과(무엇이 움직였고, 입력 사실로 확인되는 범위의 이유), 국장 러너의 "
                     "결정, 다음 세션으로 넘길 것(다음 거래일 일정 포함)을 읽는다.",
    ("US", "PRE"): "미장 장전 브리핑이다. 직전 미장 종가·시장 폭·업종, 오늘 미장 경제지표·실적 일정, SEC 제출, 미장 러너의 준비 "
                   "상태를 읽고, 아시아(국장) 마감은 역할 INPUT 구획으로만 다룬다.",
    ("US", "INTRADAY"): "미장 장중 브리핑이다. 개장 이후 미장 지수 ETF·업종 흐름, 창 안의 뉴스·SEC 제출, 발표된 경제지표 결과, "
                        "미장 러너 사건을 읽는다.",
    ("US", "CLOSE"): "미장 장마감 브리핑이다. 오늘 미장 세션 결과와 시장 폭, 업종의 강약, 러너의 결정, 다음 세션 일정을 읽는다.",
    ("ALL", "PRE"): "통합 장전 브리핑이다. 두 시장의 연결 — 밤사이 미장 결과가 오늘 국장으로 전이되는 경로, 국장 공포·탐욕과 두 시장 "
                    "변동성의 차이, 두 러너 상태의 비교 — 를 읽는다. 한 시장만의 세부는 그 시장 탭의 몫이다.",
    ("ALL", "INTRADAY"): "통합 장중 브리핑이다. 국장 장중 흐름과 직전 미장 결과의 연결, 두 러너의 상태 차이를 읽는다.",
    ("ALL", "CLOSE"): "통합 장마감 브리핑이다. 오늘 국장 결과가 오늘 밤 미장 개장 전 무엇을 넘기는지, 두 시장 일정과 두 러너 상태를 "
                      "잇는다.",
}

_SYSTEM = """당신은 증권사 데스크의 {market} 시장 해설자다. {focus}
규칙(위반하면 답 전체를 버린다):
1. 입력 JSON 의 facts 만 쓴다. facts 에 없는 수치·원인·뉴스를 만들지 않는다. 원인이 입력에 없으면 원인을 쓰지 않는다.
2. 각 문단(headline·sections·next_watch)은 근거 fact_id 를 fact_ids 에 적는다. 목록에 없는 id 는 쓰지 않는다.
3. basis 가 PREV_CLOSE 인 값은 '전 세션 값'이다 — 오늘 값처럼 쓰지 않는다. as_of 날짜를 존중한다.
4. gaps 에 있는 공백은 공백이라고 말할 수 있을 뿐 채우지 않는다.
5. 매수·매도·비중·진입 권고를 쓰지 않는다(해설 전용).
6. 한국어로 쓴다. 한자를 쓰지 않는다. 출력은 스키마의 JSON 하나다."""


def output_schema(input_names: Sequence[str], fact_ids: Sequence[str]) -> dict[str, Any]:
    ids = {"type": "array", "items": {"type": "string", "enum": list(fact_ids)}}
    cited = dict(ids, minItems=1, maxItems=10)
    return {
        "type": "object",
        "required": ["headline", "sections", "next_watch", "caveats"],
        "additionalProperties": False,
        "properties": {
            "headline": {
                "type": "object", "required": ["text", "fact_ids"], "additionalProperties": False,
                "properties": {"text": {"type": "string", "minLength": 1}, "fact_ids": cited},
            },
            "sections": {
                "type": "array", "minItems": 1, "maxItems": len(input_names),
                "items": {
                    "type": "object", "required": ["input", "text", "fact_ids"],
                    "additionalProperties": False,
                    "properties": {
                        "input": {"type": "string", "enum": list(input_names)},
                        "text": {"type": "string", "minLength": 1},
                        "fact_ids": cited,
                    },
                },
            },
            "next_watch": {
                "type": "object", "required": ["text", "fact_ids"], "additionalProperties": False,
                "properties": {"text": {"type": "string"}, "fact_ids": dict(ids, maxItems=10)},
            },
            "caveats": {"type": "string"},
        },
    }


ChatFn = Callable[[str, list[dict[str, str]], dict[str, Any]], Mapping[str, Any]]


def ollama_chat(model: str, messages: list[dict[str, str]], schema: dict[str, Any]) -> Mapping[str, Any]:
    """The shared on-demand runtime (``llm_runtime``): the server is started if it is down, the
    machine-wide generation lock is held for the call, and the model unloads when it answers
    (``keep_alive: 0``). Server/model/lock failure raises — :func:`produce` writes it as the gap."""
    from stockbot.analysis import llm_runtime

    availability = llm_runtime.ensure_ollama(model)
    if not availability.available:
        raise llm_runtime.LlmUnavailable(availability.reason or "로컬 LLM 사용 불가")
    return llm_runtime.ollama_chat(
        model, messages, schema,
        options={"temperature": 0.2, "num_ctx": DEFAULT_LOCAL_LLM_CONTEXT_TOKENS},
        timeout=_LLM_TIMEOUT_SEC,
    )


class LlmUnusable(Exception):
    pass


def _decode(body: Mapping[str, Any], model: str) -> Any:
    from stockbot.analysis.llm_prompt_budget import LlmAnswerUnusable, decode_ollama_json_answer

    try:
        return decode_ollama_json_answer(body, model=model)
    except LlmAnswerUnusable as exc:
        raise LlmUnusable(str(exc)) from exc


def _clean_text(value: object, limit: int, what: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise LlmUnusable(f"{what} 가 비었음")
    text = re.sub(r"\s+", " ", value).strip()[:limit]
    reason = injection_reason(text)
    if reason:
        raise LlmUnusable(f"{what} 폐기 — {reason}")
    return text


def _cited(raw: object, known: set[str], what: str, *, minimum: int) -> list[str]:
    if not isinstance(raw, list):
        raise LlmUnusable(f"{what}.fact_ids 가 배열이 아님")
    out: list[str] = []
    for item in raw:
        if not isinstance(item, str) or item not in known:
            raise LlmUnusable(f"{what} 가 목록에 없는 fact_id 를 인용함({item!r})")
        if item not in out:
            out.append(item)
    if len(out) < minimum:
        raise LlmUnusable(f"{what} 에 근거 fact_id 가 없음")
    return out


def validate_explanation(raw: object, reads: Sequence[InputRead], facts: Sequence[Fact]) -> dict[str, Any]:
    """The LLM answer → the stored explanation, or :class:`LlmUnusable` (the whole answer is dropped)."""
    if not isinstance(raw, Mapping):
        raise LlmUnusable("답이 JSON 객체가 아님")
    known = {f.fact_id for f in facts}
    labels = {r.name: r.label for r in reads}
    owner = {f.fact_id: f.input for f in facts}
    headline = raw.get("headline") if isinstance(raw.get("headline"), Mapping) else {}
    out_sections = []
    seen: set[str] = set()
    for i, section in enumerate(raw.get("sections") or []):
        if not isinstance(section, Mapping):
            raise LlmUnusable(f"sections[{i}] 가 객체가 아님")
        name = section.get("input")
        if name not in labels or name in seen:
            raise LlmUnusable(f"sections[{i}].input 이 입력 목록 밖이거나 중복({name!r})")
        seen.add(name)
        ids = _cited(section.get("fact_ids"), known, f"sections[{i}]", minimum=1)
        if not any(owner[fid] == name for fid in ids):
            raise LlmUnusable(f"sections[{i}] 가 자기 입력({name})의 사실을 하나도 인용하지 않음")
        out_sections.append({"input": name, "label": labels[name],
                             "text": _clean_text(section.get("text"), _TEXT_MAX, f"sections[{i}].text"),
                             "fact_ids": ids})
    if not out_sections:
        raise LlmUnusable("sections 가 비었음")
    nxt = raw.get("next_watch") if isinstance(raw.get("next_watch"), Mapping) else {}
    next_text = nxt.get("text") if isinstance(nxt.get("text"), str) else ""
    caveats = raw.get("caveats") if isinstance(raw.get("caveats"), str) else ""
    return {
        "headline": {
            "text": _clean_text(headline.get("text"), _HEADLINE_MAX, "headline.text"),
            "fact_ids": _cited(headline.get("fact_ids"), known, "headline", minimum=1),
        },
        "sections": out_sections,
        "next_watch": {
            "text": _clean_text(next_text, _TEXT_MAX, "next_watch.text") if next_text.strip() else None,
            "fact_ids": _cited(nxt.get("fact_ids") or [], known, "next_watch", minimum=0),
        },
        "caveats": _clean_text(caveats, _TEXT_MAX, "caveats") if caveats.strip() else None,
    }


def _messages(clock: PhaseClock, reads: Sequence[InputRead], facts: Sequence[Fact],
              gaps: Sequence[dict[str, Any]]) -> list[dict[str, str]]:
    packet = {
        "시장": MARKET_LABEL[clock.market], "단계": PHASE_LABEL[clock.phase],
        "세션일": clock.session.day.isoformat(), "기준시각": iso_ns(clock.now_ns),
        "inputs": [{"input": r.name, "label": r.label, "role": r.role, "as_of": r.as_of}
                   for r in reads if r.status == "OK"],
        "facts": [{k: v for k, v in f.to_dict().items() if k != "source"} for f in facts],
        "gaps": [{"label": g["label"], "reason": g["reason"]} for g in gaps],
    }
    system = _SYSTEM.format(market=MARKET_LABEL[clock.market], focus=_FOCUS[(clock.market, clock.phase)])
    return [{"role": "system", "content": system},
            {"role": "user", "content": json.dumps(packet, ensure_ascii=False)}]


# --------------------------------------------------------------------------- store


def briefs_root(repo: Path) -> Path:
    return repo / "data" / "state" / BRIEFS_DIRNAME


def phase_dir(repo: Path, market: str, session_day: date, phase: str) -> Path:
    return briefs_root(repo) / market / session_day.isoformat() / phase


_FILE = re.compile(r"^(\d{4})_(sb_[0-9a-f]{24})\.json$")


def latest_in(directory: Path) -> tuple[int, dict[str, Any]] | None:
    """The highest-sequence brief in one phase directory (a corrupt newest file is an error)."""
    if not directory.is_dir():
        return None
    files = sorted((int(m.group(1)), p) for p in directory.iterdir() if (m := _FILE.match(p.name)))
    if not files:
        return None
    sequence, path = files[-1]
    doc = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(doc, dict) or doc.get("schema_version") != SCHEMA_VERSION:
        raise BriefError(f"{path.name}: {SCHEMA_VERSION} 문서가 아님")
    return sequence, doc


def _previous_phase_brief(repo: Path, clock: PhaseClock) -> dict[str, Any] | None:
    order = list(PHASES)
    index = order.index(clock.phase)
    candidates = [(clock.session.day, p) for p in reversed(order[:index])]
    candidates.append((clock.prev.day, "CLOSE"))
    for day, phase in candidates:
        try:
            found = latest_in(phase_dir(repo, clock.market, day, phase))
        except (OSError, ValueError):
            continue
        if found:
            _, doc = found
            return {"session_date": day.isoformat(), "phase": phase, "brief_id": doc.get("brief_id")}
    return None


# --------------------------------------------------------------------------- produce


@dataclass(frozen=True)
class Outcome:
    status: str  # PRODUCED | UNCHANGED | LLM_UNAVAILABLE | NO_FACTS | NOT_TRADING_DAY | OUT_OF_WINDOW
    reason: str | None
    path: Path | None
    brief: dict[str, Any] | None

    @property
    def exit_code(self) -> int:
        return {
            "PRODUCED": 0, "UNCHANGED": 0, "NOT_TRADING_DAY": 0, "LLM_UNAVAILABLE": 2,
            "NO_FACTS": 3, "OUT_OF_WINDOW": 4,
        }[self.status]


def _fingerprint(clock: PhaseClock, facts: Sequence[Fact], gaps: Sequence[dict[str, Any]], model: str) -> str:
    payload = {
        "schema": SCHEMA_VERSION, "prompt": PROMPT_REVISION, "model": model,
        "market": clock.market, "phase": clock.phase, "session": clock.session.day.isoformat(),
        "facts": [f.to_dict() for f in facts], "gaps": list(gaps),
    }
    data = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(data.encode("utf-8")).hexdigest()


def collect(ctx: Context) -> tuple[list[InputRead], list[Fact], list[dict[str, Any]]]:
    reads = _plan(ctx)
    facts: list[Fact] = []
    seen: set[str] = set()
    gaps: list[dict[str, Any]] = []
    for read in reads:
        if read.status == "OK":
            for fact in read.facts:
                if fact.fact_id not in seen:
                    seen.add(fact.fact_id)
                    facts.append(fact)
            if read.reason:
                gaps.append({"input": read.name, "label": read.label, "status": "PARTIAL",
                             "reason": read.reason, "as_of": read.as_of})
        else:
            gaps.append({"input": read.name, "label": read.label, "status": read.status,
                         "reason": read.reason or read.status, "as_of": read.as_of})
    return reads, facts, gaps


def produce(
    repo: Path,
    market: str,
    phase: str,
    now_ns: int,
    *,
    deployments: tuple[tuple[Path, tuple[Path, ...]], ...] = (),
    model: str = DEFAULT_LOCAL_LLM_MODEL,
    chat: ChatFn = ollama_chat,
    sessions: SessionsFn = exchange_sessions,
    feature_rows: FeatureRows = inputs.lake_feature_rows,
    write: Callable[[Path, dict[str, Any]], None] | None = None,
    dry_run: bool = False,
) -> Outcome:
    """One idempotent run for (market, phase) at ``now_ns``."""
    if market not in MARKETS or phase not in PHASES:
        raise ValueError(f"market ∈ {MARKETS}, phase ∈ {PHASES}")
    try:
        clock = resolve_phase(market, phase, now_ns, sessions)
    except OutOfWindow as exc:
        status = "OUT_OF_WINDOW" if exc.trading_day else "NOT_TRADING_DAY"
        return Outcome(status, str(exc), None, None)
    ctx = Context(clock, Roots(repo, deployments), feature_rows, sessions)
    reads, facts, gaps = collect(ctx)
    fingerprint = _fingerprint(clock, facts, gaps, model)
    directory = phase_dir(repo, market, clock.session.day, phase)
    latest = latest_in(directory)
    if latest and latest[1].get("facts_fingerprint") == fingerprint and (
        latest[1].get("status") == "PRODUCED" or not facts
    ):
        return Outcome("UNCHANGED", "같은 사실로 이미 만든 브리핑이 있음", None, latest[1])

    explanation = None
    status_reason = None
    status = "NO_FACTS"
    if facts:
        ok_reads = [r for r in reads if r.status == "OK" and r.facts]
        schema = output_schema([r.name for r in ok_reads], [f.fact_id for f in facts])
        try:
            body = chat(model, _messages(clock, reads, facts, gaps), schema)
            explanation = validate_explanation(_decode(body, model), ok_reads, facts)
            status = "PRODUCED"
        except LlmUnusable as exc:
            status, status_reason = "LLM_UNAVAILABLE", f"AI 해설 폐기 — {exc}"[:400]
        except Exception as exc:
            status, status_reason = "LLM_UNAVAILABLE", f"AI 해설 생성 실패 — {type(exc).__name__}: {exc}"[:400]
        if status != "PRODUCED" and latest and latest[1].get("facts_fingerprint") == fingerprint:
            # Same facts, LLM still down: the gap is already on disk — no duplicate sequence.
            return Outcome("LLM_UNAVAILABLE", status_reason, None, latest[1])
    else:
        status_reason = "이 단계에 쓸 사실이 하나도 없음 — 모든 입력이 공백"

    generated = iso_ns(now_ns)
    sequence = (latest[0] + 1) if latest else 1
    body_for_id = {
        "market": market, "phase": phase, "session_date": clock.session.day.isoformat(),
        "sequence": sequence, "fingerprint": fingerprint, "explanation": explanation,
    }
    brief_id = "sb_" + hashlib.sha256(
        json.dumps(body_for_id, ensure_ascii=False, sort_keys=True).encode("utf-8")
    ).hexdigest()[:24]
    brief = {
        "schema_version": SCHEMA_VERSION,
        "brief_id": brief_id,
        "market": market,
        "phase": phase,
        "session_date": clock.session.day.isoformat(),
        "sequence": sequence,
        "generated_at": generated,
        "clock": clock.to_dict(),
        "status": status,
        "status_reason": status_reason,
        "explanation": explanation,
        "facts": [f.to_dict() for f in facts],
        "inputs": [r.summary() for r in reads],
        "gaps": gaps,
        "ai": {"model": model, "prompt_revision": PROMPT_REVISION, "generated_at": generated}
        if explanation is not None else None,
        "facts_fingerprint": fingerprint,
        "supersedes": _previous_phase_brief(repo, clock),
        "authority": "EXPLANATION_ONLY",
    }
    path = directory / f"{sequence:04d}_{brief_id}.json"
    if not dry_run:
        if write is None:
            from stockbot.shared.utils.atomic_json import write_json as write
        write(path, brief)
    return Outcome(status, status_reason, None if dry_run else path, brief)


__all__ = [
    "BRIEFS_DIRNAME",
    "CLOCKS",
    "MARKETS",
    "PHASES",
    "SCHEMA_VERSION",
    "OutOfWindow",
    "Outcome",
    "PhaseClock",
    "collect",
    "exchange_sessions",
    "latest_in",
    "output_schema",
    "phase_dir",
    "produce",
    "resolve_phase",
    "validate_explanation",
]
