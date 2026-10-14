"""Market-specific fact readers for the session brief (``session_brief.v1``).

Each reader turns ONE on-disk source into an :class:`InputRead`: the facts it extracted (each with its
own label, unit, as-of instant and source), the source's own as-of, and a status the brief shows when
the input cannot serve the phase (``MISSING`` · ``UNREADABLE`` · ``STALE`` · ``EMPTY``). Nothing here
fetches, writes, selects or orders — the readers only read files other producers already write, the
lake (``stockcore``, read-only) and the Rust runner's ``runtime.sqlite`` opened ``mode=ro``.

What a reader must serve depends on the phase (:class:`Need`):

* ``close_of(session)`` — facts describing the close of that session (장전 reads the previous close,
  장마감 reads today's);
* ``live(session, since_ns)`` — observations made since ``since_ns`` inside that session (장중).

No look-ahead: a value whose own instant (or ``available_at``) is after the brief's ``now`` is never
read. A source older than the phase needs is ``STALE`` and its facts are left out of the packet — the
brief says so as a gap instead of presenting yesterday's number as today's.
"""
from __future__ import annotations

import json
import math
import sqlite3
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

# --------------------------------------------------------------------------- clock

NS = 1_000_000_000
MINUTE_NS = 60 * NS
#: A close-of-session print counts from this long before the scheduled close (the KIS intraday set
#: collects the last print a few minutes around it).
CLOSE_TOLERANCE_NS = 10 * MINUTE_NS
#: The Rust runtime generation this reader understands (``stock_domain::sqlite::RUNTIME_SCHEMA_VERSION``).
RUNTIME_SCHEMA_VERSION = 17
# Generations 11-15 add the IPC retention index, the truth checkpoint table, the restatement
# receipt index, the counterfactual arm ledger (14) and the candidate tag ledger (15); 16 lets the
# heartbeat say PAPER; 17 adds the runner's display facts (its sector cross-section and zones).
# None touches candidate_record or position_state, so the read contract is unchanged. A runner
# may now plan a KIS paper account beside its Shadow one (plan/LIVE.md LIVE-13 U4): that
# account's lots are position_state rows whose lot_id ends in '#<account_id>', and this brief
# reads the Shadow book only (_runner_rows).
SUPPORTED_RUNTIME_SCHEMA_VERSIONS = (10, 11, 12, 13, 14, 15, 16, RUNTIME_SCHEMA_VERSION)


@dataclass(frozen=True)
class Session:
    """One exchange session: its local date and its open/close instants (UTC ns)."""

    day: date
    open_ns: int
    close_ns: int


@dataclass(frozen=True)
class Need:
    """What the phase needs of a source."""

    kind: str  # "CLOSE_OF" | "LIVE"
    session: Session
    since_ns: int | None = None

    @staticmethod
    def close_of(session: Session) -> Need:
        return Need("CLOSE_OF", session)

    @staticmethod
    def live(session: Session, since_ns: int) -> Need:
        return Need("LIVE", session, since_ns)


@dataclass(frozen=True)
class Fact:
    fact_id: str
    input: str
    label: str
    value: Any
    unit: str | None
    as_of: str | None
    basis: str
    source: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "fact_id": self.fact_id, "input": self.input, "label": self.label, "value": self.value,
            "unit": self.unit, "as_of": self.as_of, "basis": self.basis, "source": self.source,
        }


@dataclass
class InputRead:
    name: str
    label: str
    role: str  # "PRIMARY" = this market's own reading · "INPUT" = another market's impact
    status: str  # OK | STALE | MISSING | UNREADABLE | EMPTY
    source: str
    as_of: str | None = None
    facts: list[Fact] = field(default_factory=list)
    reason: str | None = None

    def summary(self) -> dict[str, Any]:
        return {
            "input": self.name, "label": self.label, "role": self.role, "status": self.status,
            "as_of": self.as_of, "source": self.source, "reason": self.reason,
            "fact_count": len(self.facts),
        }


@dataclass(frozen=True)
class Roots:
    """Where the readers look. Paths are the repository defaults (``stockbot/shared/paths.py``)."""

    repo: Path
    deployments: tuple[tuple[Path, tuple[Path, ...]], ...] = ()

    @property
    def state(self) -> Path:
        return self.repo / "data" / "state"

    @property
    def observe(self) -> Path:
        return self.repo / "data" / "observe"

    @property
    def us_state(self) -> Path:
        return self.repo / "data" / "us" / "state"

    @property
    def lake_features(self) -> Path:
        return self.repo / "data" / "lake" / "features"


def iso_ns(ns: int | None) -> str | None:
    if ns is None:
        return None
    return datetime.fromtimestamp(ns / NS, UTC).isoformat().replace("+00:00", "Z")


def _kst_text(ns: int | None) -> str:
    """사유 문장 안의 시각(화면용) — "10-02 00:03 KST". as_of 필드는 iso_ns 그대로."""
    if ns is None:
        return "미상"
    return datetime.fromtimestamp(ns / NS, ZoneInfo("Asia/Seoul")).strftime("%m-%d %H:%M KST")


def parse_instant(value: object) -> int | None:
    """An aware ISO-8601 text or epoch seconds → UTC ns; a naive or unparseable time is ``None``."""
    if isinstance(value, bool):
        return None
    if isinstance(value, (int, float)) and math.isfinite(value):
        return int(value * NS)
    if not isinstance(value, str) or not value.strip():
        return None
    try:
        parsed = datetime.fromisoformat(value.strip().replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        return None
    return int(parsed.timestamp() * NS)


def _finite(value: object) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value) if math.isfinite(value) else None


def _round(value: float | None, digits: int = 4) -> float | None:
    return None if value is None else round(value, digits)


def _read_json(path: Path) -> tuple[Any, str | None]:
    """(document, None) · (None, "MISSING") · (None, reason) — read whole, then parsed."""
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return None, "MISSING"
    except OSError as exc:
        return None, f"읽을 수 없음 — {exc}"
    try:
        return json.loads(raw.decode("utf-8")), None
    except (UnicodeDecodeError, ValueError) as exc:
        return None, f"JSON 아님 — {exc}"


def _absent(name: str, label: str, role: str, source: str, error: str) -> InputRead:
    if error == "MISSING":
        return InputRead(name, label, role, "MISSING", source, reason="원천 파일 없음")
    return InputRead(name, label, role, "UNREADABLE", source, reason=error[:300])


FUTURE_FILE = "기준 시각 뒤에 쓰인 파일 — 그때 알 수 없던 내용이라 쓰지 않음"


def _written_after(stamp: object, now_ns: int) -> bool:
    """A cache written after the brief's instant holds what could not be known then."""
    at = parse_instant(stamp)
    return at is not None and at > now_ns


def _within(need: Need, at_ns: int | None, now_ns: int) -> bool:
    """Whether an observation at ``at_ns`` serves ``need`` (never after ``now``)."""
    if at_ns is None or at_ns > now_ns:
        return False
    if need.kind == "LIVE":
        return at_ns >= (need.since_ns or need.session.open_ns)
    return at_ns >= need.session.close_ns - CLOSE_TOLERANCE_NS


def _day_serves(need: Need, day: date | None) -> bool:
    """A daily value dated ``day`` serves a close-of need for that session (or a later one)."""
    return day is not None and need.kind == "CLOSE_OF" and day >= need.session.day


def _parse_day(value: object) -> date | None:
    if not isinstance(value, str):
        return None
    text = value.strip()
    for fmt in ("%Y-%m-%d", "%Y%m%d"):
        try:
            return datetime.strptime(text[:10] if fmt == "%Y-%m-%d" else text[:8], fmt).date()
        except ValueError:
            continue
    return None


# --------------------------------------------------------------------------- lake market features

FeatureRows = Callable[[Path, str, int], list[dict[str, Any]]]


def lake_feature_rows(lake_root: Path, market: str, now_ns: int) -> list[dict[str, Any]]:
    """Committed ``MKT:<market>`` feature rows of this UTC month and the one before (read-only)."""
    import stockcore  # the PyO3 lake reader; absent = the input is UNREADABLE, not empty

    moment = datetime.fromtimestamp(now_ns / NS, UTC)
    first = datetime(moment.year, moment.month, 1, tzinfo=UTC)
    previous = (first - timedelta(days=1)).replace(day=1)
    rows: list[dict[str, Any]] = []
    for month in (previous, first):
        partition = stockcore.market_features_partition(market, int(month.timestamp()) * NS)
        current = stockcore.lake_current_generation(str(lake_root), "features", partition)
        if current is None:
            continue
        outcome = stockcore.lake_read_features(str(lake_root), partition)
        if outcome["quarantined"] or outcome["generation"] != current:
            raise RuntimeError(f"{partition}: 격리 파일이 있거나 읽는 사이 세대가 바뀜")
        rows.extend(outcome["rows"])
    return rows


def _feature_value(row: Mapping[str, Any]) -> float | None:
    value = _finite(row.get("value"))
    if value is not None:
        return value
    raw, scale = row.get("value_raw"), row.get("value_scale")
    if isinstance(raw, int) and isinstance(scale, int) and not isinstance(raw, bool):
        return raw / (10 ** scale)
    return None


def _version_key(version: Any) -> tuple[int, int, int]:
    """``major.minor.patch`` compared as integers (a non-number part = 0, like the Rust reader's
    ``version_of``) — ``2.0.10`` after ``2.0.9``; a string comparison orders them the other way."""
    parts = [int(part) if part.isdigit() else 0 for part in str(version or "").split(".")[:3]]
    parts += [0] * (3 - len(parts))
    return parts[0], parts[1], parts[2]


def latest_features(rows: Iterable[Mapping[str, Any]], now_ns: int) -> dict[str, list[dict[str, Any]]]:
    """feature_id → rows known by ``now`` (``available_at_ns`` ≤ now), newest instant first; at one
    instant the highest ``feature_version`` wins, compared numerically (a restated method or a
    restatement over newer input — ``us_breadth`` ``2.0.1`` — replaces the old value)."""
    best: dict[tuple[str, int], dict[str, Any]] = {}
    for row in rows:
        feature, ts = row.get("feature_id"), row.get("ts_ns")
        available = row.get("available_at_ns")
        if not isinstance(feature, str) or not isinstance(ts, int):
            continue
        if isinstance(available, int) and available > now_ns:
            continue
        if ts > now_ns:
            continue
        key = (feature, ts)
        held = best.get(key)
        if held is None or _version_key(row.get("feature_version")) > _version_key(held.get("feature_version")):
            best[key] = dict(row)
    out: dict[str, list[dict[str, Any]]] = {}
    for (feature, _ts), row in best.items():
        out.setdefault(feature, []).append(row)
    for series in out.values():
        series.sort(key=lambda row: row["ts_ns"], reverse=True)
    return out


def _daily_day(row: Mapping[str, Any]) -> date:
    """A daily feature's ``ts_ns`` is the session date at 00:00 UTC (the collector's convention)."""
    return datetime.fromtimestamp(row["ts_ns"] / NS, UTC).date()


# KR daily closes (collector `kis_market_context` daily set + KRX/ECOS) and the intraday prints.
_KR_DAILY = (
    ("kr_mkt_kospi", "KOSPI 종가", "pt"),
    ("kr_mkt_kospi_change_pct", "KOSPI 전일 대비", "%"),
    ("kr_mkt_kosdaq", "KOSDAQ 종가", "pt"),
    ("kr_mkt_kosdaq_change_pct", "KOSDAQ 전일 대비", "%"),
    ("kr_mkt_vkospi", "VKOSPI 종가", "pt"),
    ("kr_mkt_vkospi_change_pct", "VKOSPI 전일 대비", "%"),
    ("kr_breadth_kospi_adv_close", "KOSPI 상승 종목 수(마감)", "종목"),
    ("kr_breadth_kospi_dec_close", "KOSPI 하락 종목 수(마감)", "종목"),
    ("kr_opt_k200_put_call", "KOSPI200 옵션 풋/콜 거래량 비율", "배"),
    ("kr_mkt_fear_greed_kospi_daily", "KOSPI 공포·탐욕 지수(일)", "점"),
)
_KR_LIVE = (
    ("kr_mkt_kospi_last", "KOSPI 현재", "pt"),
    ("kr_mkt_kosdaq_last", "KOSDAQ 현재", "pt"),
    ("kr_mkt_vkospi_last", "VKOSPI 현재", "pt"),
)
_US_DAILY = (
    ("us_mkt_fear_greed_cnn", "CNN 공포·탐욕 지수", "점"),
)


def read_market_features(
    name: str,
    label: str,
    role: str,
    market: str,
    daily: Sequence[tuple[str, str, str]],
    live: Sequence[tuple[str, str, str]],
    need: Need,
    roots: Roots,
    now_ns: int,
    feature_rows: FeatureRows,
) -> InputRead:
    source = f"lake features MKT:{market}"
    try:
        rows = feature_rows(roots.lake_features, market, now_ns)
    except Exception as exc:
        return InputRead(name, label, role, "UNREADABLE", source, reason=f"lake 읽기 실패 — {exc}"[:300])
    series = latest_features(rows, now_ns)
    if not series:
        reason = (f"{source} 에 이 시각까지 알려진 행 없음(모두 나중에 적재)" if rows
                  else f"{source} 에 행 없음")
        return InputRead(name, label, role, "MISSING", source, reason=reason)
    facts: list[Fact] = []
    newest: int | None = None
    served = False
    # Intraday prints: live since the phase began, or (for a close) printed at the close.
    for feature, text, unit in live:
        latest = next(iter(series.get(feature, [])), None)
        if latest is None or not _within(need, latest["ts_ns"], now_ns):
            continue
        value = _feature_value(latest)
        if value is None:
            continue
        basis = "LIVE" if need.kind == "LIVE" else "SESSION_CLOSE"
        facts.append(Fact(f"{name}.{feature}", name, text, _round(value), unit,
                          iso_ns(latest["ts_ns"]), basis, source))
        newest = max(newest or 0, latest["ts_ns"])
        served = True
    # Daily closes: the needed session's close, else the last close before it as a dated reference.
    for feature, text, unit in daily:
        for row in series.get(feature, []):
            day = _daily_day(row)
            if _day_serves(need, day):
                basis = "SESSION_CLOSE"
            elif day < need.session.day:
                basis = "PREV_CLOSE"
            else:
                continue
            value = _feature_value(row)
            if value is None:
                break
            served = served or basis == "SESSION_CLOSE"
            facts.append(Fact(f"{name}.{feature}", name, f"{text}({day.isoformat()})", _round(value),
                              unit, day.isoformat(), basis, source))
            newest = max(newest or 0, row["ts_ns"])
            break
    as_of = iso_ns(newest)
    if not facts:
        return InputRead(name, label, role, "STALE", source, as_of=as_of,
                         reason="이 단계에 쓸 값 없음")
    if not served:
        what = "장중 실시간 값" if need.kind == "LIVE" else f"{need.session.day.isoformat()} 마감 값"
        reason = f"{what} 미수집 — 전 세션 종가만 참고로 씀"
        return InputRead(name, label, role, "OK", source, as_of=as_of, facts=facts, reason=reason)
    return InputRead(name, label, role, "OK", source, as_of=as_of, facts=facts)


def read_kr_index(need: Need, roots: Roots, now_ns: int, feature_rows: FeatureRows,
                  *, role: str = "PRIMARY") -> InputRead:
    return read_market_features("kr_index", "국장 지수·변동성·시장 폭", role, "KR", _KR_DAILY, _KR_LIVE,
                                need, roots, now_ns, feature_rows)


def read_us_sentiment(need: Need, roots: Roots, now_ns: int, feature_rows: FeatureRows,
                      *, role: str = "PRIMARY") -> InputRead:
    return read_market_features("us_sentiment", "미장 공포·탐욕", role, "US", _US_DAILY, (),
                                need, roots, now_ns, feature_rows)


# --------------------------------------------------------------------------- US market cache

def _us_market(roots: Roots) -> tuple[Any, str | None, str]:
    path = roots.state / "us_market_brief.json"
    doc, error = _read_json(path)
    return doc, error, "data/state/us_market_brief.json"


def read_us_index(need: Need, roots: Roots, now_ns: int, feature_rows: FeatureRows | None = None,
                  *, role: str = "PRIMARY") -> InputRead:
    """S&P 500 · Nasdaq 100 · Dow through their ETFs (SPY · QQQ · DIA) + US breadth (lake features)."""
    name, label = "us_index", "미장 지수(ETF)·시장 폭"
    doc, error, source = _us_market(roots)
    if error:
        return _absent(name, label, role, source, error)
    if isinstance(doc, dict) and _written_after(doc.get("fetched_at_utc"), now_ns):
        return InputRead(name, label, role, "STALE", source, reason=FUTURE_FILE)
    quotes = doc.get("quotes") if isinstance(doc, dict) else None
    if not isinstance(quotes, list):
        return InputRead(name, label, role, "UNREADABLE", source, reason="시세 목록 없음")
    facts: list[Fact] = []
    newest: int | None = None
    for row in quotes:
        if not isinstance(row, dict):
            continue
        at = parse_instant(row.get("ts_epoch"))
        if not _within(need, at, now_ns):
            continue
        symbol = str(row.get("symbol") or "")
        text = str(row.get("label") or symbol)
        basis = "LIVE" if need.kind == "LIVE" else "SESSION_CLOSE"
        for key, suffix, unit in (("current", "가격", "USD"), ("change_pct", "전일 대비", "%")):
            value = _finite(row.get(key))
            if value is not None:
                facts.append(Fact(f"{name}.{symbol.lower()}_{key}", name, f"{text} {suffix}",
                                  _round(value), unit, iso_ns(at), basis, source))
        newest = max(newest or 0, at or 0)
    breadth = _us_breadth(need, roots, now_ns, feature_rows) if feature_rows is not None else []
    missing = "러셀2000(IWM) 시세는 수집 대상이 아님"
    if not facts:
        stamps = [parse_instant(r.get("ts_epoch")) for r in quotes if isinstance(r, dict)]
        latest = max((s for s in stamps if s is not None and s <= now_ns), default=None)
        return InputRead(name, label, role, "STALE", source, as_of=iso_ns(latest), facts=[],
                         reason=f"이 단계에 맞는 시세 없음(마지막 {_kst_text(latest)}) · {missing}")
    facts.extend(breadth)
    return InputRead(name, label, role, "OK", source, as_of=iso_ns(newest), facts=facts, reason=missing)


#: The US market internals the brief cites (lake ``features`` ``MKT:US``, ``stockbot_io.derive.us_breadth``
#: — derived from the lake's US ``D1`` since 2026-10-04; ``us_breadth_daily.json`` before).
_US_BREADTH = (
    ("advances", "us_breadth_advances", "상승 종목 수", "종목"),
    ("declines", "us_breadth_declines", "하락 종목 수", "종목"),
    ("above_ma50_pct", "us_breadth_above_ma50_pct", "50일선 위 비율", "%"),
    ("net_new_high_pct", "us_breadth_net_new_high_pct", "순 신고가 비율", "%"),
)


def _us_breadth(need: Need, roots: Roots, now_ns: int, feature_rows: FeatureRows) -> list[Fact]:
    """The US close breadth: the needed session's (close), or the last one before it (intraday).

    Rows known by ``now`` only (``latest_features``: ``available_at_ns`` ≤ now, the higher method version
    at one session). A lake read failure leaves the breadth out — the index quotes still serve.
    """
    try:
        rows = feature_rows(roots.lake_features, "US", now_ns)
    except Exception:
        return []
    series = latest_features(rows, now_ns)
    source = "lake features MKT:US"
    out: list[Fact] = []
    for field_, feature, text, unit in _US_BREADTH:
        dated = sorted(((_daily_day(row), row) for row in series.get(feature, [])), key=lambda item: item[0])
        if need.kind == "CLOSE_OF":
            picked = [(d, r) for d, r in dated if d >= need.session.day][:1]
            basis = "SESSION_CLOSE"
        else:
            picked = [(d, r) for d, r in dated if d < need.session.day][-1:]
            basis = "PREV_CLOSE"
        for day, row in picked:
            value = _feature_value(row)
            if value is not None:
                out.append(Fact(f"us_index.breadth_{field_}", "us_index",
                                f"미장 {text}({day.isoformat()})", _round(value), unit,
                                day.isoformat(), basis, source))
    return out


def read_us_sectors(need: Need, roots: Roots, now_ns: int, *, role: str = "PRIMARY") -> InputRead:
    name, label = "us_sectors", "미장 업종(섹터 ETF)"
    doc, error, source = _us_market(roots)
    if error:
        return _absent(name, label, role, source, error)
    at = parse_instant(doc.get("fetched_at_utc")) if isinstance(doc, dict) else None
    sectors = doc.get("sectors") if isinstance(doc, dict) else None
    if not isinstance(sectors, list) or not sectors:
        return InputRead(name, label, role, "EMPTY", source, as_of=iso_ns(at), reason="섹터 행 없음")
    if not _within(need, at, now_ns):
        return InputRead(name, label, role, "STALE", source, as_of=iso_ns(at),
                         reason=f"섹터 수집 시각 {_kst_text(at)} — 이 단계에 맞지 않음")
    rows = [r for r in sectors if isinstance(r, dict) and _finite(r.get("change_pct")) is not None]
    rows.sort(key=lambda r: float(r["change_pct"]), reverse=True)
    basis = "LIVE" if need.kind == "LIVE" else "SESSION_CLOSE"
    facts = [
        Fact(f"{name}.{str(r.get('symbol') or i).lower()}", name,
             f"{r.get('label') or r.get('symbol')}({r.get('symbol')}) 등락", _round(float(r["change_pct"])),
             "%", iso_ns(at), basis, source)
        for i, r in enumerate(rows)
    ]
    return InputRead(name, label, role, "OK", source, as_of=iso_ns(at), facts=facts)


# --------------------------------------------------------------------------- KR sector snapshots

def _sector_snapshot(roots: Roots, filename: str) -> tuple[Any, str | None, str]:
    doc, error = _read_json(roots.observe / filename)
    return doc, error, f"data/observe/{filename}"


def _daily_status(need: Need, day: date | None, source: str, what: str) -> str | None:
    """None when a daily snapshot dated ``day`` serves the phase, else the reason it does not."""
    if day is None:
        return f"{source} 기준일 없음"
    if need.kind == "CLOSE_OF" and day < need.session.day:
        return f"{what} 기준일 {day.isoformat()} < 필요한 {need.session.day.isoformat()}"
    if need.kind == "LIVE" and day < need.session.day - timedelta(days=7):
        return f"{what} 기준일 {day.isoformat()} — 일주일 넘게 갱신 없음"
    return None


def read_kr_sectors(need: Need, roots: Roots, now_ns: int, *, role: str = "PRIMARY") -> InputRead:
    name, label = "kr_sectors", "국장 업종 상대강도"
    doc, error, source = _sector_snapshot(roots, "sector_rs_snapshot_KR.json")
    if error:
        return _absent(name, label, role, source, error)
    day = _parse_day(doc.get("ref_date")) if isinstance(doc, dict) else None
    asof = doc.get("asof") if isinstance(doc, dict) else None
    at = parse_instant(asof)
    if at is not None and at > now_ns:
        return InputRead(name, label, role, "STALE", source, as_of=iso_ns(at),
                         reason="산출 시각이 브리핑 시각보다 늦음 — 과거 브리핑에 쓰지 않음")
    reason = _daily_status(need, day, source, "업종 RS")
    if reason:
        return InputRead(name, label, role, "STALE", source, as_of=iso_ns(at), reason=reason)
    rows = [r for r in (doc.get("sectors") or []) if isinstance(r, dict) and isinstance(r.get("rank"), int)]
    if not rows:
        return InputRead(name, label, role, "EMPTY", source, as_of=iso_ns(at), reason="업종 행 없음")
    rows.sort(key=lambda r: r["rank"])
    picked = rows[:5] + [r for r in rows[-3:] if r not in rows[:5]]
    basis = "SESSION_CLOSE" if need.kind == "CLOSE_OF" and day == need.session.day else "PREV_CLOSE"
    facts: list[Fact] = []
    for r in picked:
        sector = str(r.get("sector") or "")
        for key, text in (("rs_pct", "시장 대비 상대강도"), ("cap_weighted_return_pct", "시총가중 수익률")):
            value = _finite(r.get(key))
            if value is not None:
                facts.append(Fact(f"{name}.{r['rank']}_{key}", name,
                                  f"{sector} {text}(순위 {r['rank']}/{len(rows)}, 기준일 {day})",
                                  _round(value), "%p" if key == "rs_pct" else "%",
                                  day.isoformat() if day else None, basis, source))
    return InputRead(name, label, role, "OK", source, as_of=iso_ns(at), facts=facts)


#: sector_flow.v1 행 ``board``(분류 원천 market) → 사실 라벨 글자. 모르는 값은 원문 그대로.
_BOARD_KO = {"KOSPI": "코스피", "KOSDAQ": "코스닥"}


def read_kr_sector_flow(need: Need, roots: Roots, now_ns: int, *, role: str = "PRIMARY") -> InputRead:
    name, label = "kr_flows", "국장 업종별 투자자 수급"
    doc, error, source = _sector_snapshot(roots, "sector_flow_snapshot_KR.json")
    if error:
        return _absent(name, label, role, source, error)
    day = _parse_day(doc.get("data_date")) if isinstance(doc, dict) else None
    at = parse_instant(doc.get("asof")) if isinstance(doc, dict) else None
    if at is not None and at > now_ns:
        return InputRead(name, label, role, "STALE", source, as_of=iso_ns(at),
                         reason="산출 시각이 브리핑 시각보다 늦음 — 과거 브리핑에 쓰지 않음")
    reason = _daily_status(need, day, source, "업종 수급")
    if reason:
        return InputRead(name, label, role, "STALE", source, as_of=iso_ns(at), reason=reason)
    rows = [r for r in (doc.get("sectors") or []) if isinstance(r, dict)
            and _finite(r.get("total_net")) is not None]
    if not rows:
        return InputRead(name, label, role, "EMPTY", source, as_of=iso_ns(at), reason="업종 수급 행 없음")
    rows.sort(key=lambda r: float(r["total_net"]), reverse=True)
    picked = rows[:4] + [r for r in rows[-3:] if r not in rows[:4]]
    basis = "SESSION_CLOSE" if need.kind == "CLOSE_OF" and day == need.session.day else "PREV_CLOSE"
    unit = {"KIS_TR_PBMN": "백만원", "KRW": "원"}.get(str(doc.get("source_unit")))
    facts: list[Fact] = []
    for r in picked:
        sector = str(r.get("sector") or "")
        code = str(r.get("sector_code") or sector)
        # KIS 업종코드는 보드마다 따로라 같은 이름이 두 행(코스피 0013 · 코스닥 1028 '전기·전자') — 생산자 board 로 가른다.
        # board 없는 이전 스냅샷은 이름만(코드 앞자리로 보드를 추정하지 않는다).
        board = r.get("board")
        if isinstance(board, str) and board:
            sector = f"{sector}({_BOARD_KO.get(board, board)})"
        for key, text in (("foreign_net", "외국인 순매수"), ("institution_net", "기관 순매수")):
            value = _finite(r.get(key))
            if value is not None:
                facts.append(Fact(f"{name}.{code}_{key}", name, f"{sector} {text}({day})",
                                  _round(value, 0), unit, day.isoformat() if day else None, basis, source))
    return InputRead(name, label, role, "OK", source, as_of=iso_ns(at), facts=facts,
                     reason=None if unit else "수급 단위 미상(원천 source_unit 확인 필요)")


# --------------------------------------------------------------------------- news & disclosures

MAX_HEADLINES = 8


def read_kr_news(need: Need, roots: Roots, now_ns: int, window_start_ns: int,
                 *, role: str = "PRIMARY") -> InputRead:
    name, label = "kr_news", "국장 시장 뉴스(제목)"
    source = "data/state/kr_market_news.json"
    doc, error = _read_json(roots.state / "kr_market_news.json")
    if error:
        return _absent(name, label, role, source, error)
    if not isinstance(doc, dict) or doc.get("schema") != "kr_market_news.v1":
        return InputRead(name, label, role, "UNREADABLE", source, reason="국장 뉴스 파일 형식이 다름")
    if _written_after(doc.get("generated_at_utc"), now_ns):
        return InputRead(name, label, role, "STALE", source, reason=FUTURE_FILE)
    rows = []
    for row in doc.get("rows") or []:
        if not isinstance(row, dict) or not isinstance(row.get("title"), str):
            continue
        at = parse_instant(row.get("published_at"))
        if at is None or at > now_ns or at < window_start_ns:
            continue
        rows.append((at, row))
    return _headline_input(name, label, role, source, rows, doc.get("generated_at_utc"),
                           lambda row: row.get("title"), lambda row: row.get("source"))


def read_us_news(need: Need, roots: Roots, now_ns: int, window_start_ns: int,
                 *, role: str = "PRIMARY") -> InputRead:
    name, label = "us_news", "미장 뉴스(제목)"
    doc, error, source = _us_market(roots)
    if error:
        return _absent(name, label, role, source, error)
    if isinstance(doc, dict) and _written_after(doc.get("fetched_at_utc"), now_ns):
        return InputRead(name, label, role, "STALE", source, reason=FUTURE_FILE)
    rows = []
    for row in (doc.get("news") if isinstance(doc, dict) else None) or []:
        if not isinstance(row, dict) or not isinstance(row.get("headline"), str):
            continue
        at = parse_instant(row.get("ts_epoch"))
        if at is None or at > now_ns or at < window_start_ns:
            continue
        rows.append((at, row))
    return _headline_input(name, label, role, source, rows, doc.get("fetched_at_utc"),
                           lambda row: row.get("headline"), lambda row: row.get("source"))


def _headline_input(name, label, role, source, rows, generated_at, title_of, publisher_of) -> InputRead:
    as_of = iso_ns(parse_instant(generated_at))
    if not rows:
        return InputRead(name, label, role, "EMPTY", source, as_of=as_of,
                         reason="이 단계 창 안에 발행된 기사 없음")
    rows.sort(key=lambda item: item[0], reverse=True)
    facts = [
        Fact(f"{name}.{i + 1}", name, f"기사 제목({publisher_of(row) or '발행처 미상'})",
             str(title_of(row))[:200], None, iso_ns(at), "OBSERVED", source)
        for i, (at, row) in enumerate(rows[:MAX_HEADLINES])
    ]
    return InputRead(name, label, role, "OK", source, as_of=as_of, facts=facts,
                     reason="기사 본문 미수집 — 제목만")


_IMPORTANCE_ORDER = {"CRITICAL": 0, "HIGH": 1, "MEDIUM": 2, "INFO": 3}


def read_disclosures(market: str, need: Need, roots: Roots, now_ns: int, window_start_ns: int,
                     *, role: str = "PRIMARY") -> InputRead:
    name = f"{market.lower()}_disclosures"
    label = "국장 공시(관심종목)" if market == "KR" else "미장 SEC 제출(관심종목)"
    source = "data/observe/watchlist_disclosures.json"
    doc, error = _read_json(roots.observe / "watchlist_disclosures.json")
    if error:
        return _absent(name, label, role, source, error)
    if not isinstance(doc, dict) or not isinstance(doc.get("rows"), list):
        return InputRead(name, label, role, "UNREADABLE", source, reason="공시 목록 없음")
    rows = []
    for row in doc["rows"]:
        if not isinstance(row, dict) or row.get("market") != market or not isinstance(row.get("title"), str):
            continue
        at = parse_instant(row.get("accepted_at")) or parse_instant(row.get("first_seen_at_utc"))
        # Knowable only once this system saw it (first_seen), whatever the filing's own time.
        known = parse_instant(row.get("first_seen_at_utc")) or at
        if at is None or known is None or known > now_ns or at < window_start_ns:
            continue
        rows.append((at, row))
    as_of = iso_ns(parse_instant(doc.get("fetched_at_utc")))
    if not rows:
        return InputRead(name, label, role, "EMPTY", source, as_of=as_of,
                         reason="이 단계 창 안의 관심종목 공시 없음")
    rows.sort(key=lambda item: (_IMPORTANCE_ORDER.get(str(item[1].get("importance")), 9), -item[0]))
    facts = []
    for i, (at, row) in enumerate(rows[:MAX_HEADLINES]):
        symbol = row.get("symbol")
        facts.append(Fact(
            f"{name}.{i + 1}", name,
            f"{row.get('name') or symbol}({symbol}) {row.get('form_label') or row.get('form_type') or '공시'}"
            f" · 중요도 {row.get('importance') or '미상'}",
            str(row["title"])[:200], None, iso_ns(at), "OBSERVED", source,
        ))
    return InputRead(name, label, role, "OK", source, as_of=as_of, facts=facts,
                     reason="공시 본문 해석 없음 — 제목·분류만")


# --------------------------------------------------------------------------- calendars

def read_kr_calendar(days: Sequence[date], roots: Roots, now_ns: int, *, role: str = "PRIMARY") -> InputRead:
    name, label = "kr_calendar", "국장 일정(경제지표·실적)"
    tz = ZoneInfo("Asia/Seoul")
    facts: list[Fact] = []
    reasons: list[str] = []
    notes: list[str] = []
    stamps: list[int] = []
    macro, error = _read_json(roots.state / "kr_macro_calendar.json")
    if error:
        reasons.append("경제지표 일정 " + ("캐시 없음" if error == "MISSING" else error))
    elif isinstance(macro, dict) and _written_after(macro.get("generated_at_utc"), now_ns):
        reasons.append("경제지표 일정 " + FUTURE_FILE)
    elif isinstance(macro, dict):
        stamps.append(parse_instant(macro.get("generated_at_utc")) or 0)
        for row in macro.get("rows") or []:
            if not isinstance(row, dict):
                continue
            at = parse_instant(row.get("scheduled_at_utc"))
            if at is None:
                continue
            local = datetime.fromtimestamp(at / NS, tz).date()
            if local in days:
                facts.append(Fact(f"{name}.macro_{len(facts) + 1}", name,
                                  f"경제지표 발표 예정({row.get('owner_division') or '기관 미상'})",
                                  str(row.get("title") or "")[:160], None, iso_ns(at), "SCHEDULED",
                                  "data/state/kr_macro_calendar.json"))
    earnings, error = _read_json(roots.state / "kr_earnings_calendar.json")
    if error:
        reasons.append("실적 일정 " + ("캐시 없음" if error == "MISSING" else error))
    elif isinstance(earnings, dict) and _written_after(earnings.get("generated_at_utc"), now_ns):
        reasons.append("실적 일정 " + FUTURE_FILE)
    elif isinstance(earnings, dict) and earnings.get("schema") != "kr_earnings_calendar.v2":
        reasons.append("실적 일정 이전 판(후보 목록의 행) — 다음 수집이 종목별 판으로 다시 씀")
    elif isinstance(earnings, dict):
        # Every KR instrument by symbol (the Rust desk-collect kr_earnings axis): the runner's own
        # interest - its holdings, then its open candidates - picks (lead 6e 2026-10-14).
        from stockbot.analysis.holding_events import read_runner_interest

        stamps.append(parse_instant(earnings.get("generated_at_utc")) or 0)
        interest = read_runner_interest(roots.deployments, "KR")
        if interest.status in ("NOT_CONFIGURED", "UNREADABLE"):
            # Nothing to pick with: the earnings part gave nothing, and this is why.
            reasons.extend(f"실적 일정 {note}" for note in interest.notes)
        else:
            # Which statement picked (a stopped runner's last one) and when it was made.
            notes.append(f"실적 일정을 고른 러너 진술 as-of {interest.as_of_utc or '모름'}")
            notes.extend(f"실적 일정 {note}" for note in interest.notes)
        by_symbol = earnings.get("by_symbol") if isinstance(earnings.get("by_symbol"), dict) else {}
        for symbol in interest.symbols:
            row = by_symbol.get(symbol)
            if not isinstance(row, dict):
                continue
            day = _parse_day(row.get("date"))
            if day in days:
                estimated = "추정일" if row.get("estimated") else "확정일"
                facts.append(Fact(f"{name}.earn_{row.get('symbol')}", name,
                                  f"실적 발표({estimated}, 근거 {row.get('basis') or '미상'})",
                                  str(row.get("symbol") or ""), None, day.isoformat(), "SCHEDULED",
                                  "data/state/kr_earnings_calendar.json"))
    return _calendar_input(name, label, role, facts[:12], reasons, stamps,
                           "data/state/kr_macro_calendar.json · kr_earnings_calendar.json", days, notes)


def read_us_calendar(days: Sequence[date], roots: Roots, now_ns: int, *, role: str = "PRIMARY") -> InputRead:
    name, label = "us_calendar", "미장 일정(경제지표·실적)"
    doc, error, source = _us_market(roots)
    if error:
        return _absent(name, label, role, source, error)
    if isinstance(doc, dict) and _written_after(doc.get("fetched_at_utc"), now_ns):
        return InputRead(name, label, role, "STALE", source, reason=FUTURE_FILE)
    tz = ZoneInfo("America/New_York")
    facts: list[Fact] = []
    for row in doc.get("econ_calendar") or []:
        if not isinstance(row, dict):
            continue
        at = parse_instant(row.get("scheduled_at_utc"))
        day = datetime.fromtimestamp(at / NS, tz).date() if at is not None else _parse_day(row.get("date"))
        if day not in days:
            continue
        released = parse_instant(row.get("released_at_utc"))
        value: dict[str, Any] = {"지표": row.get("name")}
        # A result is a fact only once it was released before the brief's instant.
        if released is not None and released <= now_ns:
            value.update({"발표": _finite(row.get("actual")), "이전": _finite(row.get("previous"))})
        consensus = _finite(row.get("survey_consensus"))
        if consensus is not None:
            value["설문 예상"] = consensus
        facts.append(Fact(f"{name}.macro_{len(facts) + 1}", name,
                          f"경제지표({row.get('unit') or '단위 미상'})", value, row.get("unit"),
                          iso_ns(at) or (day.isoformat() if day else None),
                          "RELEASED" if "발표" in value else "SCHEDULED", source))
    for row in doc.get("earnings") or []:
        if not isinstance(row, dict):
            continue
        day = _parse_day(row.get("date"))
        if day in days:
            facts.append(Fact(f"{name}.earn_{row.get('symbol')}", name,
                              f"실적 발표({row.get('hour') or '시각 미상'})", str(row.get("symbol") or ""),
                              None, day.isoformat(), "SCHEDULED", source))
    stamp = parse_instant(doc.get("fetched_at_utc"))
    return _calendar_input(name, label, role, facts[:14], [], [stamp or 0], source, days)


def _calendar_input(name, label, role, facts, reasons, stamps, source, days, notes=()) -> InputRead:
    """``reasons`` = why a source gave nothing (two = both sources: ``MISSING``); ``notes`` = what the
    reading rests on (shown, not counted)."""
    as_of = iso_ns(max(stamps)) if stamps and max(stamps) > 0 else None
    span = " · ".join(d.isoformat() for d in days)
    reason = " · ".join([*reasons, *notes]) or None
    if facts:
        return InputRead(name, label, role, "OK", source, as_of=as_of, facts=facts, reason=reason)
    if reasons and len(reasons) == 2:
        return InputRead(name, label, role, "MISSING", source, as_of=as_of, reason=reason)
    return InputRead(name, label, role, "EMPTY", source, as_of=as_of,
                     reason=f"{span} 일정 없음" + (f" · {reason}" if reason else ""))


# --------------------------------------------------------------------------- the Rust runner (read-only)

# 데스크 glossary 와 같은 이름표 — candidateState · terminal · positionPhase(러너 코드 → 화면 말).
_CANDIDATE_STATE = {"DISCOVERED": "발견", "OBSERVING": "관찰", "SCENARIO_READY": "시나리오 준비"}
_STATE_ORDER = ("DISCOVERED", "OBSERVING", "SCENARIO_READY")
_TERMINAL = {
    "HORIZON_EXPIRED": "기간 만료", "STRUCTURE_LOST": "구조 이탈", "EVIDENCE_STALE": "근거 낡음",
    "THESIS_INVALIDATED": "논지 무효", "GRADE_DEMOTED": "등급 강등", "SUPERSEDED": "다른 후보로 대체",
    "LOT_CLOSED": "포지션 종료",
}
_POSITION_PHASE = {
    "OPEN": "보유", "REDUCING": "일부 청산 중", "EXITING": "전량 청산 중", "CLOSED": "청산 완료",
    "UNKNOWN_RECOVERY": "확인 필요(복구)",
}


def _by_state_text(by_state: Mapping[str, int]) -> str:
    """단계별 후보 수를 한 문장으로 — "관찰 2건 · 시나리오 준비 90건"(없으면 "0건"). 모르는 단계는 원 코드."""
    order = [k for k in _STATE_ORDER if k in by_state] + sorted(k for k in by_state if k not in _STATE_ORDER)
    return " · ".join(f"{_CANDIDATE_STATE.get(k, k)} {by_state[k]}건" for k in order) or "0건"


def _counts_text(counts: Mapping[str, int], labels: Mapping[str, str]) -> str:
    """사유별 건수 한 문장 — "구조 이탈 1건 · 기간 만료 2건". 모르는 코드는 원 코드."""
    return " · ".join(f"{labels.get(k, k)} {n}건" for k, n in sorted(counts.items()))


def _phases_text(phases: Mapping[str, list[str]]) -> str:
    """포지션 단계별 종목 한 문장 — "보유 005930, 000660 · 일부 청산 중 035720"(단계마다 앞 12종목)."""
    return " · ".join(f"{_POSITION_PHASE.get(k, k)} {', '.join(sorted(v)[:12])}" for k, v in sorted(phases.items())) or "없음"


def _instrument_markets(configs: Sequence[Path]) -> tuple[dict[str, tuple[str, str]], list[str]]:
    """``instrument_id → (market, symbol)`` from ``shadow_config.v1`` (the runner's own attribution)."""
    out: dict[str, tuple[str, str]] = {}
    notes: list[str] = []
    conflicts: set[str] = set()
    for path in configs:
        doc, error = _read_json(path)
        if error:
            notes.append(f"배포 설정 파일 {'없음' if error == 'MISSING' else '읽을 수 없음'}")
            continue
        for item in (doc.get("instruments") if isinstance(doc, dict) else None) or []:
            if not isinstance(item, dict):
                continue
            venue = item.get("venue_symbol") if isinstance(item.get("venue_symbol"), dict) else {}
            iid, market, symbol = item.get("instrument_id"), venue.get("market"), venue.get("symbol")
            if not isinstance(iid, str) or market not in ("KR", "US") or not isinstance(symbol, str):
                continue
            if iid in out and out[iid][0] != market:
                conflicts.add(iid)
            out[iid] = (market, symbol)
    for iid in conflicts:
        out.pop(iid, None)
    if conflicts:
        notes.append(f"시장이 설정마다 다른 종목 {len(conflicts)}건 제외")
    return out, notes


def read_runner(market: str, need: Need, roots: Roots, now_ns: int, window_start_ns: int,
                *, role: str = "PRIMARY") -> InputRead:
    """Counts and symbols from the Rust runner's ``runtime.sqlite`` — plain columns only, read-only."""
    name = f"{market.lower()}_runner"
    label = "국장 러너(섀도)" if market == "KR" else "미장 러너(섀도)"
    if not roots.deployments:
        return InputRead(name, label, role, "MISSING", "runtime.sqlite",
                         reason="러너 배포가 지정되지 않아 러너 상태를 모름")
    facts: list[Fact] = []
    notes: list[str] = []
    counted = False
    for state_dir, configs in roots.deployments:
        instruments, config_notes = _instrument_markets(configs)
        notes.extend(config_notes)
        ours = {iid: sym for iid, (m, sym) in instruments.items() if m == market}
        if not ours:
            continue
        db = state_dir / "runtime.sqlite"
        source = str(db)
        try:
            rows = _runner_rows(db)
        except FileNotFoundError:
            notes.append("러너 기록 없음 — 자동매매 시작 전")
            continue
        except (sqlite3.Error, RuntimeError) as exc:
            return InputRead(name, label, role, "UNREADABLE", source, reason=f"러너 기록을 읽지 못함 — {exc}"[:300])
        counted = True
        candidates = [r for r in rows["candidates"] if r["instrument_id"] in ours and r["created_at_ns"] <= now_ns]
        open_ = [r for r in candidates if r["state"] != "CLOSED"]
        by_state: dict[str, int] = {}
        for r in open_:
            by_state[r["state"]] = by_state.get(r["state"], 0) + 1
        facts.append(Fact(f"{name}.open_candidates", name, "살아 있는 후보(단계별)", _by_state_text(by_state),
                          None, iso_ns(now_ns), "OBSERVED", source))
        ready = sorted({ours[r["instrument_id"]] for r in open_ if r["state"] == "SCENARIO_READY"})
        if ready:
            facts.append(Fact(f"{name}.ready_symbols", name, "진입 준비(시나리오 확정) 종목", ready[:12], None,
                              iso_ns(now_ns), "OBSERVED", source))
        new = [r for r in candidates if r["created_at_ns"] >= window_start_ns]
        if new:
            facts.append(Fact(f"{name}.new_candidates", name, "이 단계 창 안에 새로 발견한 후보",
                              sorted({ours[r['instrument_id']] for r in new})[:12], None,
                              iso_ns(max(r["created_at_ns"] for r in new)), "OBSERVED", source))
        closed = [r for r in candidates if r["state"] == "CLOSED" and r["ended_at_ns"] is not None
                  and window_start_ns <= r["ended_at_ns"] <= now_ns]
        if closed:
            reasons: dict[str, int] = {}
            for r in closed:
                reasons[str(r["terminal_reason"])] = reasons.get(str(r["terminal_reason"]), 0) + 1
            facts.append(Fact(f"{name}.closed_candidates", name, "이 단계 창 안에 종결한 후보(사유별)",
                              _counts_text(reasons, _TERMINAL), None, iso_ns(max(r["ended_at_ns"] for r in closed)),
                              "OBSERVED", source))
        positions = [p for p in rows["positions"] if p["instrument_id"] in ours and p["updated_at_ns"] <= now_ns]
        phases: dict[str, list[str]] = {}
        for p in positions:
            phases.setdefault(str(p["phase"]), []).append(ours[p["instrument_id"]])
        facts.append(Fact(f"{name}.positions", name, "포지션(단계별 종목)",
                          _phases_text(phases), None,
                          iso_ns(now_ns), "OBSERVED", source))
    if not counted:
        return InputRead(name, label, role, "MISSING", "runtime.sqlite",
                         reason=" · ".join(notes) or f"{market} 종목을 가진 배포 없음")
    return InputRead(name, label, role, "OK", "runtime.sqlite", as_of=iso_ns(now_ns), facts=facts,
                     reason=" · ".join(notes) or None)


def _runner_rows(db: Path) -> dict[str, list[dict[str, Any]]]:
    if not db.exists():
        raise FileNotFoundError(db)
    uri = f"file:{db.as_posix()}?mode=ro"
    conn = sqlite3.connect(uri, uri=True, timeout=0.25)
    try:
        conn.execute("PRAGMA query_only = 1")
        version = conn.execute("PRAGMA user_version").fetchone()[0]
        if version not in SUPPORTED_RUNTIME_SCHEMA_VERSIONS:
            raise RuntimeError(
                f"러너 기록 판본 {version}(이 브리핑 작업의 지원 판본 "
                f"{SUPPORTED_RUNTIME_SCHEMA_VERSIONS} — 작업 갱신 필요)"
            )
        conn.execute("BEGIN")
        candidates = [
            {"instrument_id": r[0], "state": r[1], "terminal_reason": r[2], "created_at_ns": r[3],
             "ended_at_ns": r[4]}
            for r in conn.execute(
                "SELECT instrument_id, state, terminal_reason, created_at_ns, ended_at_ns FROM candidate_record"
            )
        ]
        positions = [
            {"instrument_id": r[0], "updated_at_ns": r[1], "phase": r[2]}
            for r in conn.execute(
                # A paper account's lot (its id suffixed '#<account_id>') is not the Shadow book's.
                "SELECT instrument_id, updated_at_ns, json_extract(state_json, '$.phase') FROM position_state"
                " WHERE substr(lot_id, -length(account_id) - 1) IS NOT '#' || account_id"
            )
        ]
        conn.execute("COMMIT")
    finally:
        conn.close()
    return {"candidates": candidates, "positions": positions}


__all__ = [
    "CLOSE_TOLERANCE_NS",
    "NS",
    "Fact",
    "FeatureRows",
    "InputRead",
    "Need",
    "Roots",
    "Session",
    "iso_ns",
    "lake_feature_rows",
    "latest_features",
    "parse_instant",
    "read_disclosures",
    "read_kr_calendar",
    "read_kr_index",
    "read_kr_news",
    "read_kr_sector_flow",
    "read_kr_sectors",
    "read_runner",
    "read_us_calendar",
    "read_us_index",
    "read_us_news",
    "read_us_sectors",
    "read_us_sentiment",
]
