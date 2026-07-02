"""주식봇(스캐너) read-only 리더 — 오늘의 스캔 상태 + 랭킹 후보를 surface.

문제: 기존 대시보드는 주식봇 상태를 v3_trader **트레이딩 루프**(`shared/state/dashboard.json`)에서만
읽었다. 그 루프는 셰이크아웃 전까지 dormant → loop_running=False → "stock 정지"로 오표시되고
화면이 텅 빈다. 그러나 실제로 살아있는 주식봇 = **v3_discord 스캐너**(launchd 평일 구동)이고,
그 산출물 `shared/candidates/<MARKET>_<MODE>_<DATE>.json`(candidate.v1)에는 랭킹 후보·점수·소프트
신호·key_levels·activation 게이트가 풍부하게 들어 있다.

이 리더는 그 후보 파일들을 read-only로 읽어:
  1. 스캐너 status — 마지막 스캔 시각·신선도(하트비트 파일이 없으므로 created_at_utc age로 도출)·
     모드·후보 수·data_quality·provenance. (트레이딩 루프 loop_running 아님 = 오표시 해소)
  2. 오늘의 후보 — 랭킹 테이블(점수·candidate_types·발화 소프트신호·levels·게이트)
  3. recent_scans — 최근 스캔 이력(날짜·모드·후보수)

crypto_reader.py와 동형(별도 producer 스냅샷 계약 아님 = 기존 파일을 읽으며 구성). 부재/손상/구스키마
→ honest offline(무raise·무날조). 경로는 호출자 주입(env). 하트비트가 없으므로 "가동/정지"를
단언하지 않고 **마지막 스캔 시각 + age**라는 관측 가능한 사실만 노출(원칙: 못 보는 liveness 날조 금지).
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from engine.shared.utils.atomic_json import read_json_or_none

SCAN_DASHBOARD_SCHEMA = "scan_dashboard.v1"

_MAX_CANDIDATE_ROWS = 60
_MAX_RECENT_SCANS = 10

# engine_votes 중 표시 가치 없는 noise(미구현/미발화). 나머지 = 실제 발화한 소프트 신호.
_VOTE_NOISE_PREFIX = "NOT_IMPLEMENTED:"
_VOTE_NOISE_SUFFIX = "_EVALUATED_FALSE"

# 신선도 임계(분). 하트비트 부재 → created_at age 기반 색 힌트만(하드 "정지" 단언 안 함).
# fresh = 당일~익일 세션 범위, recent = 주말 갭(금→월 ~72h) 허용, stale = 그 이상.
_FRESH_MAX_MIN = 26 * 60
_RECENT_MAX_MIN = 90 * 60


def _parse_iso(ts: Any) -> datetime | None:
    if not isinstance(ts, str) or not ts:
        return None
    raw = ts.strip()
    if raw.endswith("Z"):
        raw = raw[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(raw)
    except ValueError:
        return None
    return dt if dt.tzinfo is not None else dt.replace(tzinfo=UTC)


def _age_minutes(created_iso: Any, now: datetime) -> float | None:
    dt = _parse_iso(created_iso)
    if dt is None:
        return None
    return round((now - dt).total_seconds() / 60.0, 1)


def freshness(age_minutes: float | None) -> str:
    """age(분) → fresh/recent/stale/unknown 색 힌트(하드 '정지' 단언 회피)."""
    if age_minutes is None:
        return "unknown"
    if age_minutes <= _FRESH_MAX_MIN:
        return "fresh"
    if age_minutes <= _RECENT_MAX_MIN:
        return "recent"
    return "stale"


def _signal_votes(votes: Any) -> list[str]:
    """engine_votes에서 실제 발화한 소프트 신호만(미구현/미발화 noise 제거)."""
    if not isinstance(votes, list):
        return []
    out = []
    for v in votes:
        if not isinstance(v, str):
            continue
        if v.startswith(_VOTE_NOISE_PREFIX) or v.endswith(_VOTE_NOISE_SUFFIX):
            continue
        out.append(v)
    return out


def _float_or_none(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if f == f and f not in (float("inf"), float("-inf")) else None


def _int_or_none(v: Any) -> int | None:
    """정수면 int, 아니면 None. malformed 파일의 rank=NaN 등이 JSON 직렬화를 깨지 않게 sanitize."""
    try:
        return int(v)
    except (TypeError, ValueError):
        return None


def _str_list(v: Any) -> list[str]:
    """list면 원소를 str로 강제(비-list→[]). NaN/객체가 응답에 새어 JSONResponse가 깨지는 것 차단."""
    return [str(x) for x in v] if isinstance(v, list) else []


def shape_candidate(c: dict[str, Any]) -> dict[str, Any]:
    """candidate.v1 종목 레코드 → 대시보드 행(필드 선별·JSON-safe sanitize, 날조 없음)."""
    kl = c.get("key_levels") if isinstance(c.get("key_levels"), dict) else {}
    return {
        "rank": _int_or_none(c.get("rank")),
        "symbol": str(c.get("symbol") or ""),
        "context_score": _float_or_none(c.get("context_score")),
        "intraday_potential_score": _float_or_none(c.get("intraday_potential_score")),
        "swing_context_score": _float_or_none(c.get("swing_context_score")),
        "candidate_types": _str_list(c.get("candidate_types")),
        "signal_votes": _signal_votes(c.get("engine_votes")),
        "key_levels": {str(k): _float_or_none(v) for k, v in kl.items()},
        "activation_required": _str_list(c.get("activation_required")),
        "risk_flags": _str_list(c.get("risk_flags")),
    }


def type_distribution(candidates: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """candidate_types 분포(KPI/막대용), 빈도 내림차순."""
    counts: dict[str, int] = {}
    for c in candidates:
        if not isinstance(c, dict):
            continue
        types = c.get("candidate_types")
        if not isinstance(types, list):
            continue
        for t in types:
            if isinstance(t, str):
                counts[t] = counts.get(t, 0) + 1
    rows = [{"type": t, "count": n} for t, n in counts.items()]
    rows.sort(key=lambda r: r["count"], reverse=True)
    return rows


def _count_rows(counts: dict[str, int]) -> list[dict[str, Any]]:
    rows = [{"name": k, "count": v} for k, v in counts.items()]
    rows.sort(key=lambda r: r["count"], reverse=True)
    return rows


def signal_inventory(candidates: list[dict[str, Any]]) -> dict[str, Any]:
    """raw engine_votes를 3버킷으로 집계 — soft-tag 규율 투명화(family score가 전부 0인 이유 설명).

      · fired           = 실제 발화한 소프트 신호(빈도순). 가중 배선(prior-first) 대상이지만 아직 family 미반영.
      · evaluated_false = 디텍터가 돌았으나 미발화(``_EVALUATED_FALSE``) = 구현됨·오늘 발화 안 함.
      · not_implemented = 아직 미구현 엔진(``NOT_IMPLEMENTED:``).
    raw votes가 필요(shape_candidate의 signal_votes는 noise를 이미 stripping) → 여기서 원본 집계."""
    fired: dict[str, int] = {}
    evaluated_false: dict[str, int] = {}
    not_implemented: dict[str, int] = {}
    for c in candidates:
        if not isinstance(c, dict):
            continue
        votes = c.get("engine_votes")
        if not isinstance(votes, list):
            continue
        for v in votes:
            if not isinstance(v, str):
                continue
            if v.startswith(_VOTE_NOISE_PREFIX):
                name = v[len(_VOTE_NOISE_PREFIX):]
                not_implemented[name] = not_implemented.get(name, 0) + 1
            elif v.endswith(_VOTE_NOISE_SUFFIX):
                name = v[: -len(_VOTE_NOISE_SUFFIX)]
                evaluated_false[name] = evaluated_false.get(name, 0) + 1
            else:
                fired[v] = fired.get(v, 0) + 1
    return {
        "fired": _count_rows(fired),
        "evaluated_false": _count_rows(evaluated_false),
        "not_implemented": _count_rows(not_implemented),
        "fired_distinct": len(fired),
        "implemented_distinct": len(fired) + len(evaluated_false),
    }


def activation_summary(candidates: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """activation_required 게이트 빈도(어떤 진입 확인조건이 가장 자주 요구되나, 빈도순).

    candidate는 매수신호가 아니라 '활성화 게이트 통과 시 감시'다 — 운영자가 무엇이 확인돼야
    진입 가능한지 보게 함(GPT: candidate ≠ buy signal)."""
    counts: dict[str, int] = {}
    for c in candidates:
        if not isinstance(c, dict):
            continue
        gates = c.get("activation_required")
        if not isinstance(gates, list):
            continue
        for g in gates:
            if isinstance(g, str):
                counts[g] = counts.get(g, 0) + 1
    rows = [{"gate": g, "count": n} for g, n in counts.items()]
    rows.sort(key=lambda r: r["count"], reverse=True)
    return rows


class ScanReader:
    """스캐너 후보 파일을 read-only로 집계. 부재/손상 → honest offline(무raise)."""

    def __init__(self, candidates_dir: str | Path, market: str = "KR", name_resolver: Any = None) -> None:
        self._dir = Path(candidates_dir)
        self._market = market.upper()
        # name_resolver: 코드→한글명(TickerNameResolver). None이면 이름 미해결(테스트=네트워크 회피, name=코드).
        self._names = name_resolver

    def _scan_files(self) -> list[Path]:
        """이 시장의 후보 파일들(sample_ 제외). 못 읽으면 []."""
        try:
            return [
                p for p in self._dir.glob(f"{self._market}_*.json")
                if p.is_file() and not p.name.startswith("sample_")
            ]
        except OSError:
            return []

    def _load(self, path: Path) -> dict[str, Any] | None:
        try:
            raw = read_json_or_none(path)
        except (ValueError, OSError):
            return None
        if not isinstance(raw, dict) or raw.get("schema_version") != "candidate.v1":
            return None
        return raw

    def state(self, now: datetime | None = None) -> dict[str, Any]:
        now = now or datetime.now(UTC)
        if now.tzinfo is None:  # naive 주입 시 aware-subtraction TypeError 차단
            now = now.replace(tzinfo=UTC)
        parsed: list[tuple[datetime | None, Path, dict[str, Any]]] = []
        for p in self._scan_files():
            doc = self._load(p)
            if doc is None:
                continue
            parsed.append((_parse_iso(doc.get("created_at_utc")), p, doc))

        if not parsed:
            return {
                "schema_version": SCAN_DASHBOARD_SCHEMA,
                "status": _offline_status(),
                "candidates": [],
                "type_distribution": [],
                "signal_inventory": signal_inventory([]),
                "activation_summary": [],
                "recent_scans": [],
                "data_status": {"scan": "offline"},
            }

        # 최신 = created_at_utc 최신(없으면 맨 뒤로). 동률은 파일명.
        parsed.sort(key=lambda t: (t[0] or datetime.min.replace(tzinfo=UTC), t[1].name), reverse=True)
        _, _, latest = parsed[0]

        cands = latest.get("candidates") if isinstance(latest.get("candidates"), list) else []
        rows = [shape_candidate(c) for c in cands if isinstance(c, dict)]
        # 코드→한글명 부여(resolver 없으면 코드 그대로). 미해결도 코드로 fail-soft → 화면 안 비움.
        nm = self._names.name_map([r["symbol"] for r in rows]) if self._names is not None else {}
        for r in rows:
            r["name"] = nm.get(r["symbol"], r["symbol"])
        dq = latest.get("data_quality") if isinstance(latest.get("data_quality"), dict) else {}
        prov = latest.get("provenance") if isinstance(latest.get("provenance"), dict) else {}
        age = _age_minutes(latest.get("created_at_utc"), now)
        scores = [r["context_score"] for r in rows if r["context_score"] is not None]

        recent = []
        for _created, _path, doc in parsed[:_MAX_RECENT_SCANS]:
            dcands = doc.get("candidates")
            recent.append({
                "trading_date": doc.get("trading_date"),
                "scan_mode": doc.get("scan_mode"),
                "candidate_count": len(dcands) if isinstance(dcands, list) else 0,
                "created_at_utc": doc.get("created_at_utc"),
                "age_minutes": _age_minutes(doc.get("created_at_utc"), now),
            })

        return {
            "schema_version": SCAN_DASHBOARD_SCHEMA,
            "status": {
                "market": self._market,
                "last_scan_utc": latest.get("created_at_utc"),
                "last_scan_mode": latest.get("scan_mode"),
                "trading_date": latest.get("trading_date"),
                "expires_at": latest.get("expires_at"),
                "age_minutes": age,
                "freshness": freshness(age),
                "candidate_count": len(rows),
                "top_score": round(max(scores), 2) if scores else None,
                "data_quality": dq.get("status"),
                "data_provider": dq.get("provider"),
                "stale_symbol_count": len(dq.get("stale_symbols")) if isinstance(dq.get("stale_symbols"), list) else 0,
                "git_sha": prov.get("git_sha"),
                "generator": prov.get("generator"),
                "run_id": prov.get("run_id"),
            },
            "candidates": rows[:_MAX_CANDIDATE_ROWS],
            "type_distribution": type_distribution(rows),
            "signal_inventory": signal_inventory(cands),
            "activation_summary": activation_summary(cands),
            "recent_scans": recent,
            "data_status": {"scan": "live"},
        }


def _offline_status() -> dict[str, Any]:
    return {
        "market": None, "last_scan_utc": None, "last_scan_mode": None,
        "trading_date": None, "expires_at": None, "age_minutes": None,
        "freshness": "unknown", "candidate_count": 0, "top_score": None,
        "data_quality": None, "data_provider": None, "stale_symbol_count": 0,
        "git_sha": None, "generator": None, "run_id": None,
    }
