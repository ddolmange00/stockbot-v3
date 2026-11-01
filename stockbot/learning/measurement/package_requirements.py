"""DAT-14 — 활성 패키지의 선언 입력 · 배포가 그 입력을 어디서 받는가 · 러너가 남긴 판정 기록(읽기 전용).

`data_completeness.v1` 리포트의 "패키지 요구" 절이 읽는 자리다. 2026-10-04 재정의(003e2e53)는 가동 생산자만
쟀다 — 활성 전략이 실제로 읽는 입력(진입 trigger TF·구조 존·세션 활동·호가)은 재지 않았다. 이 모듈은 셋을 준다:

* :func:`load_package` — ``strategies/packages/<ID>/<VERSION>/strategy.toml`` 의 ``data_contract``
  (required·optional)를 **실행 시점에** 읽는다. 패키지가 바뀌면 리포트가 바뀐다(하드코딩 없음).
* :func:`read_deployment` — 러너 ``shadow_config.v1``(``--shadow-config``)이 그 입력을 어디서 받는지:
  시장별 유니버스(``instruments``) · 장중 레인 TF 와 원천 테이프(``runner.bar_lanes``) · 러너가 직접 파생하는
  사실(``runner.derivations.facts``) · 주봉 = 일봉 집계(``weekly_from_daily``) · 호가(``runner.quotes``) ·
  장중 꼬리(``runner.feeds``).
* :func:`read_runner_records` — 러너 ``runtime.sqlite``(``mode=ro``, 세대 29)의 그날 기록: 그 세션에 러너가
  돌았는가(그 시장의 ``candidate_day`` 행 또는 ``candidate_day_names`` 이름), 그 전략의 A·B 후보 수와 그 시나리오
  좌표(``candidate_day.scenario_json``). 판정이 막힌 capability 는 더 재지 않는다 — 무거래 원장이 세대 29 에서
  폐기됐다(``plan/FIX-1025.md`` B7).

판단 권한 0: 어떤 판정도 바꾸지 않는다. 배포 계약(``rust/stock-host/src/deploy.rs`` ``plan``)의 의미를
읽기만 한다 — 장중 레인은 KR = 분봉 테이프(``bars_rest``)·US = 체결 테이프(``S1``)에서 롤업되고, 부팅 때
lake ``bars/tf=M1`` 이력으로 시드된다(``composition/lake_intraday.rs``). 존·돌파·세션 활동은 러너 안에서만
계산되고 lake 산출물이 없다(``composition/derive.rs``) — 그래서 lake 로는 ``runner_derived`` 이고, 러너가
돈 세션은 그날 기록으로 잰다.
"""
from __future__ import annotations

import json
import sqlite3
import tomllib
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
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
#: 그날 기록(``candidate_day`` · ``candidate_day_names``)이 있는 러너 세대(``stock_domain::sqlite`` 세대 29 —
#: 무거래 원장·판정 테이프·저널 폐기, 그날 후보 기록 추가). 30 · 31 = 정정 표 추가(읽는 표 그대로), 32 = ``candidate_day`` 에 종목 등급
#: 두 칸 추가(DESK-1101 P1-1, 읽는 칸 그대로) — 11-01 까지 29 만 받아 세대 30 · 31 파일을 '판본 미지원'으로 읽지 않았다.
DAY_RECORD_GENERATIONS: tuple[int, ...] = (29, 30, 31, 32)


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


# ── 러너 그날 기록(runtime.sqlite, 읽기 전용) ───────────────────────────────────────────────────
@dataclass
class RunnerRecords:
    """한 시장·창의 러너 그날 기록. 세션 날짜 = 시장 현지 날짜(기록의 ``session``)."""

    #: 그 시장의 후보 기록(A·B 행 또는 C·D 이름)이 있는 세션(러너가 돈 세션).
    observed: set[str] = field(default_factory=set)
    #: 창과 무관하게 그 시장 러너 기록의 마지막 세션.
    last_run: str | None = None
    #: 세션 → 그 전략의 A·B 후보 수.
    verdicts: dict[str, int] = field(default_factory=lambda: defaultdict(int))
    #: 세션 → [시나리오 수, entry·stop 좌표가 다 있는 수, entry·stop·target 이 다 있는 수].
    scenarios: dict[str, list[int]] = field(default_factory=lambda: defaultdict(lambda: [0, 0, 0]))
    #: 그 시장 계좌의 ``position_state`` 행 수(보유 관리 대상).
    positions: int = 0
    #: 기록에 나온 그 전략의 버전들.
    versions: set[str] = field(default_factory=set)


def read_runner_records(
    db: Path, *, market: str, start: str, end: str, strategy_id: str,
    accounts: Mapping[str, str], supported_versions: Sequence[int],
) -> RunnerRecords:
    """한 ``runtime.sqlite`` 에서 ``market`` · ``strategy_id`` 의 창 ``start..end`` 기록을 센다(``mode=ro``).

    ``accounts`` = account_id → 시장(shadow config 의 귀속). ``candidate_day.strategy`` = 패키지 ``ID@VERSION``.
    """
    out = RunnerRecords()
    ours_accounts = {a for a, m in accounts.items() if m == market}
    conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=0.25)
    try:
        conn.execute("PRAGMA query_only = 1")
        version = conn.execute("PRAGMA user_version").fetchone()[0]
        if version not in supported_versions:
            raise RuntimeError(f"러너 기록 판본 {version} — 지원 {tuple(supported_versions)}")
        for (session,) in conn.execute(
            "SELECT session FROM candidate_day WHERE market = ? "
            "UNION SELECT session FROM candidate_day_names WHERE market = ?", (market, market),
        ):
            day = str(session)
            out.last_run = day if out.last_run is None or day > out.last_run else out.last_run
            if start <= day <= end:
                out.observed.add(day)
        for session, strategy, scenario_text in conn.execute(
            "SELECT session, strategy, scenario_json FROM candidate_day "
            "WHERE market = ? AND session >= ? AND session <= ?", (market, start, end),
        ):
            package, _, package_version = str(strategy).partition("@")
            if package != strategy_id:
                continue
            if package_version:
                out.versions.add(package_version)
            day = str(session)
            out.verdicts[day] += 1
            if scenario_text is None:
                continue
            scenario = json.loads(scenario_text)
            coords = scenario.get("coordinates") or {} if isinstance(scenario, dict) else {}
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

    한 전략이 두 버전을 실을 수 있다(FIX-1025 C6(c)): 새 버전은 멤버, 옛 버전은
    ``deployment_held`` 에 남아 열린 lot 만 관리한다 — 그 옛 버전은 ``ID@VERSION=NO_NEW`` 로 함께 적는다.
    ``deployment_held`` 가 아직 없는 파일(그 표 이전 러너가 마지막으로 연 파일)은 멤버만 읽는다.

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
        has_held = conn.execute(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'deployment_held'"
        ).fetchone()[0]
        if has_held:
            rows += conn.execute(
                "SELECT p.strategy_id, p.version, 'NO_NEW' FROM active_pointer a "
                "JOIN deployment_held h ON h.revision = a.revision "
                "JOIN package_record p ON p.package_id = h.package_id"
            ).fetchall()
    finally:
        conn.close()
    return sorted(f"{sid}@{ver}={state}" for sid, ver, state in rows)


__all__ = [
    "DAY_RECORD_GENERATIONS",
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
    "read_active_packages",
    "read_deployment",
    "read_runner_records",
    "resolve_package_source",
]
