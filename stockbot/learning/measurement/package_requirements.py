"""DAT-14 — 활성 패키지의 선언 입력 · 배포가 그 입력을 어디서 받는가 · 러너가 남긴 판정 기록(읽기 전용).

`data_completeness.v1` 리포트의 "패키지 요구" 절이 읽는 자리다. 2026-10-04 재정의(003e2e53)는 가동 생산자만
쟀다 — 활성 전략이 실제로 읽는 입력(진입 trigger TF·구조 존·세션 활동·호가)은 재지 않았다. 이 모듈은 셋을 준다:

* :func:`load_package` — ``strategies/packages/<ID>/<VERSION>/strategy.toml`` 의 ``data_contract``
  (required·optional)를 **실행 시점에** 읽는다. 패키지가 바뀌면 리포트가 바뀐다(하드코딩 없음).
* :func:`read_deployment` — 러너 ``shadow_config.v1``(``--shadow-config``)이 그 입력을 어디서 받는지:
  시장별 유니버스(``instruments``) · 장중 레인 TF 와 원천 테이프(``runner.bar_lanes``) · 러너가 직접 파생하는
  사실(``runner.derivations.facts``) · 주봉 = 일봉 집계(``weekly_from_daily``) · 호가(``runner.quotes``) ·
  장중 꼬리(``runner.feeds``).
* :func:`read_runner_records` — 러너 ``runtime.sqlite``(``mode=ro``)의 판정 기록: 그 세션에 러너가 돌았는가
  (``decision_run``), 판정 수(``no_trade_record`` + ``ENTRY_PM_INTENT`` 링크), 판정이 막힌 필수 capability
  (``missing_condition`` "blocked required capabilities: CAP=STATE"), 시나리오 좌표(``candidate_record``).

판단 권한 0: 어떤 판정도 바꾸지 않는다. 배포 계약(``rust/stock-host/src/deploy.rs`` ``plan``)의 의미를
읽기만 한다 — 장중 레인은 KR = 분봉 테이프(``bars_rest``)·US = 체결 테이프(``S1``)에서 롤업되고, 부팅 때
lake ``bars/tf=M1`` 이력으로 시드된다(``composition/lake_intraday.rs``). 존·돌파·세션 활동은 러너 안에서만
계산되고 lake 산출물이 없다(``composition/derive.rs``) — 그래서 lake 로는 ``runner_derived`` 이고, 러너가
돈 세션은 판정 기록으로 잰다.
"""
from __future__ import annotations

import json
import re
import sqlite3
import tomllib
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_REPO = Path(__file__).resolve().parents[3]
PACKAGES_ROOT = _REPO / "strategies" / "packages"

#: 첫 Shadow 활성 패키지 — 대표님 결정 2026-10-06 "S04 1.4.0(SWING_PM_V4 구조 사다리) 첫 Shadow 활성"
#: (``aibrain/state/STATUS.md`` 결정 대기 절, 배포 o 단계 기본값). 러너 레지스트리의 실제 활성 집합은
#: 리포트가 따로 읽어(``runtime_active``) 갈리면 적는다 — 이 기본값이 레지스트리를 대신하지 않는다.
DEFAULT_PACKAGES: tuple[str, ...] = ("S04_SWING_BREAKOUT@1.4.0",)

#: ``shadow_config.v1`` ``runner.bar_lanes.source`` 가 시장을 안 적으면 그 시장 레인은 ``S1`` 에서 롤업
#: (``rust/stock-host/src/shadow_config.rs`` ``LanesDecl.source``).
DEFAULT_LANE_TAPE = "S1"
#: 장중 꼬리 테이프 → lake dataset(``composition/lake_tail.rs``: S1 = ``bars``, REST 분봉 = ``bars_rest``).
TAPE_DATASET = {"S1": "bars", "M1": "bars_rest"}
QUOTES_DATASET = "quotes"

_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
_NS = 1_000_000_000
_BLOCKED = re.compile(r"blocked required capabilities:\s*(.+)")
_UNDECIDABLE = re.compile(r"undecidable inputs:\s*(.+)")
#: ``DATA_NOT_READY`` 의 시장 사건 시계 낡음("market event Nns old, new risk stops at Nns") — capability 가
#: 아니라 테이프 나이로 막힌 판정.
_TAPE_AGE = re.compile(r"market event \d+ns old")


# ── 패키지 선언 ─────────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class Requirement:
    """``data_contract.required`` / ``optional`` 한 줄(값 그대로)."""

    capability: str
    required: bool
    timeframe: str | None
    warmup_bars: int | None
    max_staleness_ms: int | None
    authority: str
    trigger: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "capability": self.capability, "required": self.required, "timeframe": self.timeframe,
            "warmup_bars": self.warmup_bars, "max_staleness_ms": self.max_staleness_ms,
            "authority": self.authority, "trigger": self.trigger,
        }


@dataclass(frozen=True)
class Package:
    strategy_id: str
    version: str
    source: Path
    requirements: tuple[Requirement, ...]
    #: ``entry.trigger_tf`` 와 ``discovery.trigger_tf`` 의 합 — 진입 단계 입력의 TF.
    trigger_tfs: tuple[str, ...]
    #: ``scenario.coordinates`` — ``target = "NONE"`` 이면 시나리오 target 결측이 계약이다.
    coordinates: Mapping[str, str]

    @property
    def ref(self) -> str:
        return f"{self.strategy_id}@{self.version}"

    def to_dict(self) -> dict[str, Any]:
        try:
            source = self.source.resolve().relative_to(_REPO).as_posix()
        except ValueError:
            source = self.source.as_posix()
        return {
            "ref": self.ref, "strategy_id": self.strategy_id, "version": self.version, "source": source,
            "requirements": [r.to_dict() for r in self.requirements],
            "trigger_tfs": list(self.trigger_tfs), "coordinates": dict(self.coordinates),
        }


def resolve_package_source(ref: str, root: Path = PACKAGES_ROOT) -> Path:
    """``ID@VERSION`` → ``<root>/<ID>/<VERSION>/strategy.toml``; ``….toml`` 경로는 그대로."""
    if ref.endswith(".toml"):
        return Path(ref)
    strategy_id, sep, version = ref.partition("@")
    if not sep or not strategy_id.strip() or not version.strip():
        raise ValueError(f"패키지 지정은 ID@VERSION 또는 strategy.toml 경로다: {ref!r}")
    return root / strategy_id / version / "strategy.toml"


def _opt_int(value: object) -> int | None:
    return int(value) if isinstance(value, int) and not isinstance(value, bool) else None


def load_package(ref: str, root: Path = PACKAGES_ROOT) -> Package:
    """패키지 원문의 데이터 계약을 읽는다. 없는 파일·필수 절 결손 = 예외(추정 금지)."""
    path = resolve_package_source(ref, root)
    doc = tomllib.loads(path.read_text(encoding="utf-8"))
    identity = doc["identity"]
    contract = doc["data_contract"]
    requirements: list[Requirement] = []
    for key, required in (("required", True), ("optional", False)):
        for item in contract.get(key, []):
            requirements.append(Requirement(
                capability=str(item["capability"]), required=required,
                timeframe=item.get("timeframe") if isinstance(item.get("timeframe"), str) else None,
                warmup_bars=_opt_int(item.get("warmup_bars")),
                max_staleness_ms=_opt_int(item.get("max_staleness_ms")),
                authority=str(item.get("authority", "")), trigger=str(item.get("trigger", "")),
            ))
    if not any(r.required for r in requirements):
        raise ValueError(f"{path}: data_contract.required 가 비었다")
    trigger: list[str] = []
    for value in (doc.get("entry", {}).get("trigger_tf"), doc.get("discovery", {}).get("trigger_tf")):
        trigger.extend([value] if isinstance(value, str) else list(value or []))
    coordinates = doc.get("scenario", {}).get("coordinates", {})
    return Package(
        strategy_id=str(identity["strategy_id"]), version=str(identity["version"]), source=path,
        requirements=tuple(requirements), trigger_tfs=tuple(dict.fromkeys(trigger)),
        coordinates={str(k): str(v) for k, v in coordinates.items()},
    )


# ── 배포(shadow_config.v1) ──────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class DeploymentView:
    universe: Mapping[str, frozenset[str]]
    lane_timeframes: frozenset[str]
    lane_tape: Mapping[str, str]
    derived_facts: frozenset[str]
    weekly_from_daily: bool
    quotes_source: str | None
    quotes_buckets: int | None
    tails: Mapping[str, tuple[str, ...]]
    accounts: Mapping[str, str]
    notes: tuple[str, ...] = ()

    def tape(self, market: str) -> str:
        return self.lane_tape.get(market, DEFAULT_LANE_TAPE)


def read_deployment(configs: Sequence[Path]) -> DeploymentView | None:
    """``shadow_config.v1`` 들(여러 개면 합집합). 하나도 못 읽으면 None — 사유는 호출자가 적는다."""
    universe: dict[str, set[str]] = defaultdict(set)
    lanes: set[str] = set()
    tape: dict[str, str] = {}
    facts: set[str] = set()
    weekly = False
    quotes: str | None = None
    buckets: int | None = None
    tails: dict[str, list[str]] = defaultdict(list)
    accounts: dict[str, str] = {}
    notes: list[str] = []
    read_any = False
    for path in configs:
        try:
            doc = json.loads(Path(path).read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            notes.append(f"{Path(path).name}: {type(exc).__name__}")
            continue
        if not isinstance(doc, dict) or doc.get("schema") != "shadow_config.v1":
            notes.append(f"{Path(path).name}: shadow_config.v1 아님")
            continue
        read_any = True
        for item in doc.get("instruments") or []:
            venue = item.get("venue_symbol") if isinstance(item, dict) else None
            if isinstance(venue, dict) and venue.get("market") in _TZ and isinstance(item.get("instrument_id"), str):
                universe[venue["market"]].add(item["instrument_id"])
        for account in doc.get("accounts") or []:
            if isinstance(account, dict) and account.get("market") in _TZ:
                accounts[str(account.get("account_id"))] = account["market"]
        runner = doc.get("runner") or {}
        bar_lanes = runner.get("bar_lanes") or {}
        lanes.update(str(tf) for tf in bar_lanes.get("timeframes") or [])
        source = bar_lanes.get("source")
        if isinstance(source, str):
            tape.update(dict.fromkeys(_TZ, source))
        elif isinstance(source, dict):
            tape.update({str(m): str(tf) for m, tf in source.items()})
        derivations = runner.get("derivations") or {}
        facts.update(str(f) for f in derivations.get("facts") or [])
        weekly = weekly or bool(derivations.get("weekly_from_daily"))
        book = runner.get("quotes") or {}
        if isinstance(book, dict) and book.get("source"):
            quotes = str(book["source"])
            buckets = _opt_int(book.get("buckets")) or buckets
        for feed in runner.get("feeds") or []:
            if isinstance(feed, dict) and feed.get("kind") == "TAIL" and feed.get("market") in _TZ:
                tails[feed["market"]].append(str(feed.get("timeframe") or "S1"))
    if not read_any:
        return None
    return DeploymentView(
        universe={m: frozenset(v) for m, v in universe.items()}, lane_timeframes=frozenset(lanes),
        lane_tape=tape, derived_facts=frozenset(facts), weekly_from_daily=weekly, quotes_source=quotes,
        quotes_buckets=buckets, tails={m: tuple(dict.fromkeys(v)) for m, v in tails.items()},
        accounts=accounts, notes=tuple(notes),
    )


# ── 러너 판정 기록(runtime.sqlite, 읽기 전용) ───────────────────────────────────────────────────
@dataclass
class RunnerRecords:
    """한 시장·창의 러너 판정 기록. 세션 날짜 = 시장 현지 날짜."""

    #: 그 시장 계좌의 ``decision_run`` 이 있는 세션(러너가 돈 세션).
    observed: set[str] = field(default_factory=set)
    #: 창과 무관하게 그 시장 러너 기록의 마지막 세션.
    last_run: str | None = None
    #: 세션 → 판정 수(``no_trade_record`` 행 + ``ENTRY_PM_INTENT`` 링크).
    verdicts: dict[str, int] = field(default_factory=lambda: defaultdict(int))
    #: 세션 → capability → 막힌 판정 수(``DATA_NOT_READY`` 의 "blocked required capabilities").
    blocked: dict[str, dict[str, int]] = field(default_factory=lambda: defaultdict(lambda: defaultdict(int)))
    #: 세션 → capability → 막힌 상태별 수(MISSING/STALE/DEGRADED …).
    blocked_states: dict[str, dict[str, dict[str, int]]] = field(
        default_factory=lambda: defaultdict(lambda: defaultdict(lambda: defaultdict(int))))
    #: 세션 → 시장 사건 시계 낡음으로 막힌 판정 수.
    tape_age: dict[str, int] = field(default_factory=lambda: defaultdict(int))
    #: 세션 → 판정 불가 입력 이름 → 수("undecidable inputs").
    undecidable: dict[str, dict[str, int]] = field(default_factory=lambda: defaultdict(lambda: defaultdict(int)))
    #: 세션 → [시나리오 수, entry·stop 좌표가 다 있는 수, entry·stop·target 이 다 있는 수].
    scenarios: dict[str, list[int]] = field(default_factory=lambda: defaultdict(lambda: [0, 0, 0]))
    #: 그 시장 계좌의 ``position_state`` 행 수(보유 관리 대상).
    positions: int = 0
    #: 기록에 나온 그 전략의 버전들.
    versions: set[str] = field(default_factory=set)


def _day(ts_ns: int, market: str) -> str:
    return datetime.fromtimestamp(ts_ns / _NS, _TZ[market]).date().isoformat()


def _bounds_ns(market: str, start: str, end: str) -> tuple[int, int]:
    tz = _TZ[market]
    lo = datetime.combine(date.fromisoformat(start), datetime.min.time(), tz)
    hi = datetime.combine(date.fromisoformat(end) + timedelta(days=1), datetime.min.time(), tz)
    return int(lo.timestamp()) * _NS, int(hi.timestamp()) * _NS


def _run_day(run_id: str, opened_at_ns: int | None, market: str) -> str | None:
    """``run:<account>:<YYYY-MM-DD>`` 의 세션 날짜(러너 run id 규약); 못 읽으면 개시 시각의 시장 날짜."""
    tail = run_id.rsplit(":", 1)[-1]
    try:
        return date.fromisoformat(tail).isoformat()
    except ValueError:
        return _day(int(opened_at_ns), market) if opened_at_ns else None


def parse_missing_condition(text: str) -> tuple[dict[str, str], bool, list[str]]:
    """``missing_condition`` → (막힌 capability → 상태, 시장 사건 시계 낡음 여부, 판정 불가 입력)."""
    caps: dict[str, str] = {}
    undecidable: list[str] = []
    blocked = _BLOCKED.search(text)
    if blocked:
        for part in blocked.group(1).split(","):
            cap, _, state = part.strip().partition("=")
            if cap:
                caps[cap.strip()] = state.strip() or "UNKNOWN"
    found = _UNDECIDABLE.search(text)
    if found:
        undecidable = [p.strip().partition("=")[0] for p in found.group(1).split(",") if p.strip()]
    return caps, bool(_TAPE_AGE.search(text)), undecidable


def read_runner_records(
    db: Path, *, market: str, start: str, end: str, strategy_id: str,
    instruments: Mapping[str, str], accounts: Mapping[str, str], supported_versions: Sequence[int],
) -> RunnerRecords:
    """한 ``runtime.sqlite`` 에서 ``market`` · ``strategy_id`` 의 창 ``start..end`` 기록을 센다(``mode=ro``).

    ``instruments`` = instrument_id → 시장, ``accounts`` = account_id → 시장(둘 다 shadow config 의 귀속).
    """
    out = RunnerRecords()
    ours_accounts = {a for a, m in accounts.items() if m == market}
    lo, hi = _bounds_ns(market, start, end)
    tag = f":{strategy_id}@"
    conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=0.25)
    try:
        conn.execute("PRAGMA query_only = 1")
        version = conn.execute("PRAGMA user_version").fetchone()[0]
        if version not in supported_versions:
            raise RuntimeError(f"러너 기록 판본 {version} — 지원 {tuple(supported_versions)}")
        run_days: dict[str, str] = {}
        for run_id, account, opened in conn.execute("SELECT run_id, account_id, opened_at_ns FROM decision_run"):
            if account not in ours_accounts:
                continue
            day = _run_day(str(run_id), opened, market)
            if day is None:
                continue
            run_days[str(run_id)] = day
            out.last_run = day if out.last_run is None or day > out.last_run else out.last_run
            if start <= day <= end:
                out.observed.add(day)
        for _cid, decided, record in conn.execute(
            "SELECT candidate_id, decided_at_ns, record_json FROM no_trade_record "
            "WHERE decided_at_ns >= ? AND decided_at_ns < ?", (lo, hi),
        ):
            doc = json.loads(record)
            if instruments.get(str(doc.get("instrument_id"))) != market:
                continue
            package = doc.get("strategy_package") or {}
            if package.get("strategy_package_id") != strategy_id:
                continue
            if package.get("package_version"):
                out.versions.add(str(package["package_version"]))
            day = _day(int(decided), market)
            out.verdicts[day] += 1
            if "DATA_NOT_READY" not in (doc.get("reasons") or []):
                continue
            caps, tape_age, undecidable = parse_missing_condition(str(doc.get("missing_condition") or ""))
            for cap, state in caps.items():
                out.blocked[day][cap] += 1
                out.blocked_states[day][cap][state] += 1
            if tape_age:
                out.tape_age[day] += 1
            for name in undecidable:
                out.undecidable[day][name] += 1
        for run_id, link_id in conn.execute(
            "SELECT run_id, link_id FROM decision_tape_link WHERE kind = 'ENTRY_PM_INTENT'"
        ):
            day = run_days.get(str(run_id))
            if day is not None and start <= day <= end and tag in str(link_id):
                out.verdicts[day] += 1
        for instrument, version_text, record in conn.execute(
            "SELECT instrument_id, strategy_version, record_json FROM candidate_record WHERE strategy_id = ?",
            (strategy_id,),
        ):
            if instruments.get(str(instrument)) != market:
                continue
            doc = json.loads(record)
            ready = doc.get("ready_at_ns")
            scenario = doc.get("scenario")
            if not isinstance(ready, int) or not isinstance(scenario, dict):
                continue
            day = _day(ready, market)
            if not start <= day <= end:
                continue
            out.versions.add(str(version_text))
            coords = scenario.get("coordinates") or {}
            row = out.scenarios[day]
            entry_stop = coords.get("entry") is not None and coords.get("stop") is not None
            row[0] += 1
            row[1] += int(entry_stop)
            row[2] += int(entry_stop and coords.get("target") is not None)
        if ours_accounts:
            marks = ",".join("?" * len(ours_accounts))
            out.positions = int(conn.execute(
                f"SELECT count(*) FROM position_state WHERE account_id IN ({marks})", tuple(sorted(ours_accounts)),
            ).fetchone()[0])
    finally:
        conn.close()
    return out


def read_active_packages(db: Path, supported_versions: Sequence[int]) -> list[str]:
    """러너 레지스트리의 현재 배포 집합(``active_pointer`` → ``deployment_member`` ⋈ ``package_record``).

    ``ID@VERSION=STATE`` 목록(정렬). 읽기 전용."""
    conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=0.25)
    try:
        conn.execute("PRAGMA query_only = 1")
        version = conn.execute("PRAGMA user_version").fetchone()[0]
        if version not in supported_versions:
            raise RuntimeError(f"러너 기록 판본 {version} — 지원 {tuple(supported_versions)}")
        rows = conn.execute(
            "SELECT p.strategy_id, p.version, m.runtime_state FROM active_pointer a "
            "JOIN deployment_member m ON m.revision = a.revision "
            "JOIN package_record p ON p.package_id = m.package_id"
        ).fetchall()
    finally:
        conn.close()
    return sorted(f"{sid}@{ver}={state}" for sid, ver, state in rows)


__all__ = [
    "DEFAULT_LANE_TAPE",
    "DEFAULT_PACKAGES",
    "PACKAGES_ROOT",
    "QUOTES_DATASET",
    "TAPE_DATASET",
    "DeploymentView",
    "Package",
    "Requirement",
    "RunnerRecords",
    "load_package",
    "parse_missing_condition",
    "read_active_packages",
    "read_deployment",
    "read_runner_records",
    "resolve_package_source",
]
