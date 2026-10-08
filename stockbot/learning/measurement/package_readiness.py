"""DAT-14 — 활성 패키지가 이 세션에 신규 진입을 할 수 있었나: 러너 자신의 판정으로 잰 입력 준비도.

``data_completeness.v1`` 의 ``package.readiness`` 블록을 만든다. 판정은 여기서 하지 않는다 — Rust
``stock-research readiness`` (``rust/stock-host/src/readiness_probe.rs``)가 배포 설정(``shadow_config.v1``)으로
러너를 **새 상태 폴더**에 부팅해 시각 ``at`` 까지 돌리고, 유니버스 종목마다 러너 스캔의 준비도 판정
(``scan.rs`` "Readiness" — 같은 나이·warmup·게이트, ``ScanRuntime::readiness``)을 ``package_readiness.v1`` 로
낸다. 주봉·존·돌파·세션 활동은 러너의 파생기(``derive.rs``)가 만든 그대로다 — 파이썬이 다시 계산하지 않는다.

## 시각

세션 S 의 준비도 = **S 정규장 개장 5분 전**의 부팅 판정(:data:`OPEN_LEAD`). 그 시각 러너는 lake 가 그때까지
커밋한 것(일봉 = S 직전 세션 P 까지, 장중 레인 = P 의 분봉 시드 — 러너는 매 개장 30분 전에 다시 시드한다)만
안다. 미래 시각은 판정하지 않는다(아직 쓰이지 않은 lake 를 결손으로 세게 된다) — S = 달력의 최근 **완료**
세션이라 휴장일·장중 미완료 세션은 대상이 아니다. 계속 돌던 러너는 P 의 라이브 테이프도 가졌을 수 있으므로
이 판정은 재기동 직후의 하한이다.

## 사유(러너 필드에서만)

준비 안 됨의 사유는 Rust 판정 필드로 정한다: 나이를 못 잼(달력 모름·미래) = ``unknown`` · 세션 테이프로만
생기는 capability(:data:`LIVE_TAPE_CAPABILITIES`)가 개장 전이라 없음 = ``live_tape_only`` · warmup 미달 =
``insufficient_warmup`` · 뷰에 상태 없음(배포가 결합 안 함) = ``unbound`` · ``STALE``/전 세션 = ``stale`` · 상태·사실 없음 = ``source_missing`` · ``DEGRADED`` =
``degraded`` · ``CONFLICTED`` = ``corrupt``. 그 위에 lake 구조 사실(P 에 거래정지 = ``halted``, P 에 체결 없음 =
``no_trade``, 첫 일봉이 P 뒤 = ``not_yet_listed``)이 있으면 그 사유로 바꾼다 — 판정을 바꾸지는 않는다
(준비 안 됨은 그대로).

unknown·stale·corrupt 는 READY 도 0 도 아니다. 탐침이 못 돌았으면 블록 전체가 ``not_measured`` 이고 수는
``None`` 이다. 보호 청산은 이 판정과 무관하다(진입 게이트만).
"""
from __future__ import annotations

import json
import shutil
import subprocess
import tempfile
from collections import Counter
from collections.abc import Mapping, Sequence
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

REPORT_SCHEMA = "package_readiness.v1"
#: 탐침 시각 = 정규장 개장 이 시간 전.
OPEN_LEAD = timedelta(minutes=5)
#: 러너 부팅 → 탐침 시각까지 돌리는 시간(일봉 피드 따라잡기 포함).
BOOT_LEAD_SECONDS = 600
#: 세션 테이프(S1/M1 라이브 바)로만 생기는 capability — 개장 전 부팅 판정에서는 사실이 없다(``derive.rs``
#: "Session activity"). 이것만 막힌 종목은 lake 입력 결손이 아니라 테이프 대기다.
LIVE_TAPE_CAPABILITIES = frozenset({"SESSION.ACTIVITY"})
#: 일봉에서 파생되는 capability(``derive.rs`` 표: 돌파·존) — 일봉 warmup 미달이면 생산자가 아무것도 내지 않는다.
DAILY_DERIVED = frozenset({"STRUCTURE.BREAKOUT", "STRUCTURE.ZONES"})
#: 기본 Rust 탐침(배포본).
DEFAULT_READINESS_BIN = Path(r"C:\stock\bin\stock-research.exe")
#: 탐침 한 번의 상한(초).
DEFAULT_TIMEOUT_S = 1800

STATUS_OK = "ok"
STATUS_NOT_MEASURED = "not_measured"

READY = "READY"
NOT_READY = "NOT_READY"

REASON_UNKNOWN = "unknown"
REASON_LIVE_TAPE = "live_tape_only"
REASON_WARMUP = "insufficient_warmup"
REASON_STALE = "stale"
REASON_SOURCE_MISSING = "source_missing"
REASON_DEGRADED = "degraded"
REASON_CORRUPT = "corrupt"
REASON_HALTED = "halted"
REASON_NO_TRADE = "no_trade"
REASON_NOT_YET_LISTED = "not_yet_listed"
#: 뷰에 상태가 없다 = 배포 부트 문서가 그 capability 를 어떤 경로에도 결합하지 않았다(러너는 결합마다 상태를 둔다).
REASON_UNBOUND = "unbound"
STRUCTURAL_REASONS = (REASON_HALTED, REASON_NO_TRADE, REASON_NOT_YET_LISTED)
REASONS = (
    REASON_STALE, REASON_UNKNOWN, REASON_WARMUP, REASON_SOURCE_MISSING, REASON_NO_TRADE, REASON_HALTED,
    REASON_NOT_YET_LISTED, REASON_CORRUPT, REASON_DEGRADED, REASON_LIVE_TAPE, REASON_UNBOUND,
)

_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
_EXAMPLES = 5


def probe_instant(market: str, session: str) -> datetime:
    """세션의 실제 정규장 개장(특수 개장일 포함) 빼기 :data:`OPEN_LEAD`, UTC. 거래일이 아니면 예외."""
    from stockbot.shared.calendar_sessions import session_bounds_ns

    open_ns = session_bounds_ns(market, session)[0]
    return datetime.fromtimestamp(open_ns / 1e9, UTC) - OPEN_LEAD


def run_probe(
    *,
    binary: Path,
    config: Path,
    packages: Sequence[tuple[str, Path]],
    market: str,
    at: datetime,
    scratch: Path | None = None,
    timeout_s: int = DEFAULT_TIMEOUT_S,
) -> dict[str, Any]:
    """``stock-research readiness`` 한 번 — ``package_readiness.v1``. 상태 폴더는 임시 폴더 안에 새로 만들고
    끝나면 지운다(성공·실패 모두). 실패 = 예외(호출자가 측정 불가로 적는다)."""
    holder = Path(tempfile.mkdtemp(prefix="dat14-readiness-", dir=str(scratch) if scratch else None))
    try:
        argv = [str(binary), "readiness", "--config", str(config), "--market", market,
                "--at", at.astimezone(UTC).isoformat(), "--state", str(holder / "state"),
                "--lead-seconds", str(BOOT_LEAD_SECONDS)]
        for ref, source in packages:
            argv += ["--package", str(source), "--member", ref]
        done = subprocess.run(argv, capture_output=True, timeout=timeout_s, check=False)
        if done.returncode != 0:
            tail = done.stderr.decode("utf-8", "replace").strip().splitlines()[-3:]
            raise RuntimeError(f"stock-research readiness exit {done.returncode}: {' | '.join(tail)}"[:400])
        report = json.loads(done.stdout)
        if report.get("schema") != REPORT_SCHEMA:
            raise RuntimeError(f"stock-research readiness: schema {report.get('schema')!r} ≠ {REPORT_SCHEMA}")
        return report
    finally:
        shutil.rmtree(holder, ignore_errors=True)


def reason_of(line: Mapping[str, Any], structural: str | None, *, daily_cold: bool = False) -> str | None:
    """한 capability 판정 줄 → 준비 안 됨의 사유(준비됐으면 None). 모듈 머리말 "사유".

    ``daily_cold`` = 같은 종목의 ``OHLCV.D1`` 이 warmup 미달 — 일봉 파생(:data:`DAILY_DERIVED`)이 없는 이유."""
    if line.get("available"):
        return None
    age = (line.get("age") or {}).get("kind")
    quality = line.get("quality")
    # 세션 테이프 capability: 이 세션의 사실이 아직 없다(사실 없음 = 러너는 나이를 못 재 UNKNOWN 으로 둔다,
    # 전 세션 사실 = PRIOR_SESSION). 사실이 있는데 낡은 것은 아래 stale.
    if line.get("capability") in LIVE_TAPE_CAPABILITIES and (line.get("fact_route") is None
                                                              or age == "PRIOR_SESSION"):
        return REASON_LIVE_TAPE
    if age == "NO_STATE":
        return REASON_UNBOUND
    if age in ("UNKNOWN", "FUTURE"):
        return REASON_UNKNOWN
    if structural is not None:
        return structural
    if not line.get("warm", False):
        return REASON_WARMUP
    if daily_cold and line.get("capability") in DAILY_DERIVED and line.get("fact_route") is None:
        return REASON_WARMUP
    if quality == "STALE" or age == "PRIOR_SESSION":
        return REASON_STALE
    if quality == "DEGRADED":
        return REASON_DEGRADED
    if quality == "CONFLICTED":
        return REASON_CORRUPT
    return REASON_SOURCE_MISSING


def _session_of(ns: int | None, market: str) -> str | None:
    if ns is None:
        return None
    return datetime.fromtimestamp(ns / 1e9, _TZ[market]).date().isoformat()


def not_measured(session: str | None, at: datetime | None, reason: str) -> dict[str, Any]:
    """탐침을 못 돌린 블록 — 수는 None(0 이 아니다)."""
    return {
        "status": STATUS_NOT_MEASURED, "reason": reason, "producer": "stock-research readiness",
        "session": session, "probe_at": at.isoformat() if at else None, "packages": {},
    }


def summarize(
    report: Mapping[str, Any],
    *,
    market: str,
    session: str,
    prior_session: str | None,
    at: datetime,
    structural: Mapping[str, str],
) -> dict[str, Any]:
    """``package_readiness.v1`` → 패키지 × capability 판정표(``package.readiness``).

    ``structural`` = 종목 → P(직전 세션)의 lake 구조 사유(:data:`STRUCTURAL_REASONS`).

    ``daily_history`` (탐침 보고, 2026-10-08): 탐침 시각 뒤에 lake 가 다시 쓴 커밋 시계 일봉 달은 그 시각에
    커밋된 세대로 읽고(``read_generation``), 그 세대가 디스크에 없으면 ``not_measured`` 다 — 그 시장의 일봉
    판정은 이 시각에 잴 수 없으므로 블록 전체를 :data:`STATUS_NOT_MEASURED` 로 둔다(``source_missing`` 이 아니다)."""
    daily_history = [read for read in report.get("daily_history") or [] if read.get("market") == market]
    unmeasured = [read for read in daily_history if read.get("not_measured")]
    caught_up = bool(report.get("caught_up")) and not unmeasured
    packages: dict[str, dict[str, Any]] = {}
    for item in report.get("instruments") or []:
        iid = item["instrument"]
        for pkg in item.get("packages") or []:
            ref = f"{pkg['strategy_id']}@{pkg['version']}"
            slot = packages.get(ref)
            if slot is None:
                slot = packages[ref] = {
                    "steps": pkg.get("steps"), "not_ready": pkg.get("not_ready"),
                    "on_required_missing": pkg.get("on_required_missing"),
                    "on_optional_missing": pkg.get("on_optional_missing"),
                    "instruments": Counter(), "capabilities": {},
                    "blocked_examples": [],
                }
            caps = slot["capabilities"]
            daily_cold = any(not line.get("warm", True) for line in pkg.get("capabilities") or []
                             if line.get("capability") == "OHLCV.D1")
            blocked_lake = False
            blocked_any = False
            for line in pkg.get("capabilities") or []:
                cap = line["capability"]
                required = bool(line.get("required"))
                row = caps.get(cap)
                if row is None:
                    row = caps[cap] = {
                        "required": required,
                        "action_when_missing": (pkg.get("on_required_missing") if required
                                                else pkg.get("on_optional_missing")),
                        "blocks_new_entry": required,
                        "warmup_bars": line.get("warmup_bars"), "max_staleness_ms": line.get("max_staleness_ms"),
                        "ready": 0, "not_ready": 0, "reasons": Counter(), "first_gap": None, "examples": {},
                    }
                if not caught_up:
                    continue
                reason = reason_of(line, structural.get(iid), daily_cold=daily_cold)
                if reason is None:
                    row["ready"] += 1
                    continue
                row["not_ready"] += 1
                row["reasons"][reason] += 1
                gap = {
                    "instrument": iid, "reason": reason, "quality": line.get("quality"),
                    "view_quality": line.get("view_quality"), "age": line.get("age"),
                    "observations": line.get("observations"),
                    "source": line.get("fact_route"), "provider": line.get("fact_provider"),
                    "session": _session_of(line.get("fact_occurred_at_ns"), market),
                }
                if row["first_gap"] is None:
                    row["first_gap"] = gap
                examples = row["examples"].setdefault(reason, [])
                if len(examples) < _EXAMPLES:
                    examples.append(gap)
                if required:
                    blocked_any = True
                    if reason != REASON_LIVE_TAPE:
                        blocked_lake = True
            if not caught_up:
                slot["instruments"]["unknown"] += 1
            elif not blocked_any:
                slot["instruments"]["entry_eligible"] += 1
            elif blocked_lake:
                slot["instruments"]["blocked"] += 1
                if len(slot["blocked_examples"]) < _EXAMPLES:
                    slot["blocked_examples"].append({"instrument": iid, "blocked": list(pkg.get("blocked") or [])})
            else:
                slot["instruments"]["awaiting_live_tape"] += 1
    for slot in packages.values():
        counts = slot["instruments"]
        # lake_ready = 개장 전에 판정 가능한 필수 입력이 모두 준비(진입 가능 + 세션 테이프만 대기). 세션 테이프
        # capability 를 필수로 둔 패키지는 개장 전 entry_eligible 이 늘 0 이다 — 그 경우 lake_ready 가 lake 의 답이다.
        slot["instruments"] = {
            "total": sum(counts.values()), "entry_eligible": counts["entry_eligible"],
            "blocked": counts["blocked"], "awaiting_live_tape": counts["awaiting_live_tape"],
            "lake_ready": counts["entry_eligible"] + counts["awaiting_live_tape"],
            "unknown": counts["unknown"],
        }
        for row in slot["capabilities"].values():
            row["reasons"] = dict(sorted(row["reasons"].items()))
            row["verdict"] = (None if not caught_up else READY if row["not_ready"] == 0 else NOT_READY)
    if unmeasured:
        reason = "탐침 시각 기준 일봉 이력을 읽을 수 없다(그 시각의 세대가 디스크에 없다) — " + " · ".join(
            f"{read.get('partition')}: {read.get('not_measured')}" for read in unmeasured)
    elif not caught_up:
        reason = "탐침 시각까지 러너가 일봉 피드를 다 따라잡지 못했다 — 판정 전 상태"
    else:
        reason = None
    return {
        "status": STATUS_OK if caught_up else STATUS_NOT_MEASURED,
        "reason": reason,
        "producer": "stock-research readiness",
        "session": session,
        "prior_session": prior_session,
        "probe_at": at.isoformat(),
        "basis": ("부팅 판정: 정규장 개장 5분 전, lake 는 그 시각까지 커밋된 것만 · 세션 테이프 capability"
                  f"({', '.join(sorted(LIVE_TAPE_CAPABILITIES))})는 개장 전 사실이 없어 awaiting_live_tape 로 따로 센다"),
        "shadow_config_sha256": report.get("shadow_config_sha256"),
        "ticks": report.get("ticks"),
        "caught_up": caught_up,
        "packages_not_ready": dict(report.get("packages_not_ready") or {}),
        "daily_history": daily_history,
        "packages": packages,
    }


def summary_line(block: Mapping[str, Any] | None) -> dict[str, Any] | None:
    """``summary.package_readiness`` — 데스크 요약에 그대로 실리는 작은 판정(패키지별 종목 수)."""
    if block is None:
        return None
    return {
        "status": block.get("status"), "reason": block.get("reason"), "session": block.get("session"),
        "probe_at": block.get("probe_at"),
        "packages": {
            ref: {
                **slot["instruments"],
                "not_ready_required": sorted(c for c, r in slot["capabilities"].items()
                                             if r["required"] and r.get("verdict") == NOT_READY),
                "degraded_optional": sorted(c for c, r in slot["capabilities"].items()
                                            if not r["required"] and r.get("verdict") == NOT_READY),
            }
            for ref, slot in (block.get("packages") or {}).items()
        },
    }


__all__ = [
    "BOOT_LEAD_SECONDS", "DAILY_DERIVED", "DEFAULT_READINESS_BIN", "DEFAULT_TIMEOUT_S", "LIVE_TAPE_CAPABILITIES", "NOT_READY",
    "OPEN_LEAD", "READY", "REASONS", "REPORT_SCHEMA", "STATUS_NOT_MEASURED", "STATUS_OK", "STRUCTURAL_REASONS",
    "not_measured", "probe_instant", "reason_of", "run_probe", "summarize", "summary_line",
]
