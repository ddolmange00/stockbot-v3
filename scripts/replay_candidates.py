#!/usr/bin/env python3
"""SH-8.1 오프라인 검증 하네스 — 저장된 후보를 현재 HEAD 코드로 재실행 (read-only).

owner 문제제기: "뭐 하나 수정하면 다음날 기다리고, 또 결함 발견하면 또 다음날 — 한 달이 후딱
간다." 장 시작을 기다리지 않고 시나리오 좌표 로직 수정을 검증하려면 이미 저장된 후보 파일
(``data/observe/candidates/KR_{PREMARKET,INTRADAY}_YYYY-MM-DD.json``)의 입력(``capture_price``·
``atr_at_scan``·``key_levels``·``playbook``)으로 :func:`trade.strategy.trade_plan.build_trade_plan`
을 다시 호출해, 저장된 산출과 새 산출을 비교하면 된다.

이 스크립트는 프로덕션 경로(``candidate_writer.classify_thesis`` → ``derive_scenario`` →
``build_trade_plan``)와 **동일한 인자**로 재호출한다(재구현 0 — SSOT 재사용):
``primary_playbook = select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)``·
``paired_kl = candidate.playbook_levels.get(primary)``·``price = candidate.capture_price``·
``daily_atr = candidate.atr_at_scan``·``scan_strategy = candidate.scan_strategy``.
prefer_stop_source/preserve_entry_anchor는 스캔 경로처럼 기본값(False)을 그대로 둔다.

읽기 전용: 후보 파일·원장·상태 파일을 절대 수정하지 않는다. KIS/외부 호출 0(저장된 데이터만
사용). 출력은 stdout만.

사용:
    .venv/bin/python scripts/replay_candidates.py                # 오늘(KST) KR 후보 전부
    .venv/bin/python scripts/replay_candidates.py 2026-07-21      # 특정 날짜
    .venv/bin/python scripts/replay_candidates.py data/observe/candidates/KR_INTRADAY_2026-07-21.json

exit code: 변경 0건이면 0, 변경 있으면 1 (수동/CI 겸용).
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 스크립트 경로 실행(`python scripts/replay_candidates.py`)은 repo root가 sys.path에 없어
# trade 패키지 import가 실패 → repo root를 선삽입(다른 run_*.py 스크립트와 동일 패턴).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.kr.calendar.market_session import KST as _KST  # noqa: E402
from stockbot.scenario.trade_plan import TradePlan, build_trade_plan  # noqa: E402
from stockbot.shared.contracts.candidate_schema import (  # noqa: E402
    CandidateFile,
    CandidateItem,
    CandidateSchemaError,
    parse_candidate_file,
)
from stockbot.shared.paths import candidates_dir  # noqa: E402
from stockbot.strategies.strategy_spec import select_primary_playbook  # noqa: E402

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_MARKET = "KR"

# 재현 대상 3필드(스펙 명시) — 순서 고정(불변 판정 키).
_ScenarioTuple = tuple


@dataclass(frozen=True)
class ReplayDiff:
    symbol: str
    category: str  # 불변 | 좌표변경 | 신규차단 | 신규허용
    capture_price: float | None
    old_entry: float | None
    new_entry: float | None
    old_stop: float | None
    new_stop: float | None
    old_gap: str | None
    new_gap: str | None


@dataclass
class FileReplayResult:
    path: Path
    total: int = 0
    unchanged: int = 0
    diffs: list[ReplayDiff] | None = None
    failures: list[tuple[str, str]] | None = None  # (symbol, error repr)

    def __post_init__(self) -> None:
        if self.diffs is None:
            self.diffs = []
        if self.failures is None:
            self.failures = []


def _scenario_key(entry: float | None, stop: float | None, gap: str | None) -> tuple:
    return (entry, stop, gap)


def _classify(
    old_entry: float | None, new_entry: float | None
) -> str:
    if old_entry is not None and new_entry is None:
        return "신규차단"
    if old_entry is None and new_entry is not None:
        return "신규허용"
    return "좌표변경"


def _pct_str(old: float | None, new: float | None) -> str:
    if old is None or new is None or old == 0:
        return ""
    pct = (new - old) / old * 100.0
    return f"  ({pct:+.1f}%)"


def replay_candidate(candidate: CandidateItem) -> TradePlan:
    """저장된 후보 입력으로 build_trade_plan을 재실행(프로덕션 classify_thesis 경로와 동일 인자)."""
    primary = select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
    paired_kl = (candidate.playbook_levels or {}).get(primary or "")
    return build_trade_plan(
        primary,
        candidate.key_levels,
        paired_kl,
        candidate.atr_at_scan,
        price=candidate.capture_price,
        scan_strategy=candidate.scan_strategy,
    )


def replay_file(path: Path) -> FileReplayResult:
    result = FileReplayResult(path=path)
    raw = json.loads(path.read_text(encoding="utf-8"))
    cand_file: CandidateFile = parse_candidate_file(raw)
    result.total = len(cand_file.candidates)
    for candidate in cand_file.candidates:
        try:
            plan = replay_candidate(candidate)
        except Exception as exc:  # 후보 하나 실패가 전체 replay 를 죽이지 않는다(원칙 H — 예외 삼키지 않고 명시 보고)
            result.failures.append((candidate.symbol, repr(exc)))
            continue
        old_key = _scenario_key(
            candidate.scenario_entry, candidate.scenario_stop, candidate.scenario_gap_reason
        )
        new_key = _scenario_key(plan.entry_anchor, plan.plan_stop, plan.gap_reason)
        if old_key == new_key:
            result.unchanged += 1
            continue
        category = _classify(candidate.scenario_entry, plan.entry_anchor)
        result.diffs.append(
            ReplayDiff(
                symbol=candidate.symbol,
                category=category,
                capture_price=candidate.capture_price,
                old_entry=candidate.scenario_entry,
                new_entry=plan.entry_anchor,
                old_stop=candidate.scenario_stop,
                new_stop=plan.plan_stop,
                old_gap=candidate.scenario_gap_reason,
                new_gap=plan.gap_reason,
            )
        )
    return result


def _resolve_files(target: str | None) -> list[Path]:
    """date(YYYY-MM-DD) → candidates_dir 의 KR_*_<date>.json 전부. 파일 경로면 그 파일 하나."""
    base = _REPO / candidates_dir()
    if target is None:
        target = __import__("datetime").datetime.now(_KST).strftime("%Y-%m-%d")
    if _DATE_RE.match(target):
        return sorted(base.glob(f"{_MARKET}_*_{target}.json"))
    p = Path(target)
    if not p.is_absolute():
        p = _REPO / p
    return [p] if p.exists() else []


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "target",
        nargs="?",
        default=None,
        help="거래일 YYYY-MM-DD(미지정=오늘 KST) 또는 후보 파일 경로",
    )
    args = parser.parse_args(argv)

    files = _resolve_files(args.target)
    if not files:
        print(f"[replay] 후보 파일 없음: target={args.target!r}")
        return 0

    print(f"[replay] {len(files)}개 파일 재실행")
    results: list[FileReplayResult] = []
    for path in files:
        try:
            result = replay_file(path)
        except (CandidateSchemaError, json.JSONDecodeError, OSError) as exc:
            print(f"[replay] {path.name}: 파일 파싱 실패 — {exc!r}")
            continue
        results.append(result)
        print(f"\n=== {path.name} ({result.total}건) ===")
        by_cat: dict[str, int] = {}
        for d in result.diffs:
            by_cat[d.category] = by_cat.get(d.category, 0) + 1
        print(
            f"불변 {result.unchanged} / 좌표변경 {by_cat.get('좌표변경', 0)} / "
            f"신규차단 {by_cat.get('신규차단', 0)} / 신규허용 {by_cat.get('신규허용', 0)} / "
            f"실패 {len(result.failures)}"
        )
        for d in sorted(result.diffs, key=lambda x: x.symbol):
            price_str = f"{d.capture_price:,.0f}" if d.capture_price is not None else "?"
            old_e = f"{d.old_entry:,.0f}" if d.old_entry is not None else "None"
            new_e = f"{d.new_entry:,.0f}" if d.new_entry is not None else "None"
            print(
                f"  [{d.category}] {d.symbol}  현재가={price_str}  "
                f"entry {old_e} -> {new_e}{_pct_str(d.old_entry, d.new_entry)}  "
                f"gap={d.old_gap} -> {d.new_gap}"
            )
        for symbol, err in result.failures:
            print(f"  [실패] {symbol}: {err}")

    total_candidates = sum(r.total for r in results)
    total_unchanged = sum(r.unchanged for r in results)
    total_diffs = sum(len(r.diffs) for r in results)
    total_failures = sum(len(r.failures) for r in results)
    cat_totals: dict[str, int] = {}
    for r in results:
        for d in r.diffs:
            cat_totals[d.category] = cat_totals.get(d.category, 0) + 1

    print(
        f"\nTOTAL: 불변 {total_unchanged} / 좌표변경 {cat_totals.get('좌표변경', 0)} / "
        f"신규차단 {cat_totals.get('신규차단', 0)} / 신규허용 {cat_totals.get('신규허용', 0)} / "
        f"실패 {total_failures}  ({total_candidates}건, {len(results)}개 파일)"
    )
    if total_failures:
        print(f"[replay] 경고: {total_failures}건 replay 실패(위 상세 참조)")

    return 1 if (total_diffs > 0 or total_failures > 0) else 0


if __name__ == "__main__":
    raise SystemExit(main())
