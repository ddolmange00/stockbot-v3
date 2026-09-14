#!/usr/bin/env python3
"""SH-3.6 1단계 집계 — 진입 게이트 **유지율 r** + 필요 엣지 증가분 표 (읽기 전용·봇-off 불요).

플랜 근거 = ``STRATEGY.md`` §5-1(안전은 게이트, 품질은 스케일러). 이진 게이트로 거래를 걸러내면 표본이 줄어 같은
t-stat 을 유지하는 데 필요한 엣지가 ``1/√r - 1`` 만큼 는다. 판정표의 ``미측정`` 열을 채우는 것이 이
스크립트의 유일한 목적이다.

읽는 두 소스(둘 다 이미 있는 원장 — 새로 생산하지 않는다):

1. **스캔 단계** = ``data/observe/reject_records/<MKT>_<date>.jsonl``
   (:mod:`trade.learn.measurement.reject_tracker`). 행마다 ``blocked_gate`` + ``universe_baseline.
   universe_size`` 를 들고 있어 분모·분자가 이미 완비다 — 펀넬 순서대로 차감해 게이트별 r 을 낸다.
   plan.md 대응: B21·B22(universe) · A17(data_quality) · B23·B24(scout) · A16(stock_status).
2. **진입 단계** = ``<log_dir>/gate_funnel-<date>.jsonl``(:mod:`trade.learn.gate_funnel`, SH-3.6 신설).
   pass 별 ``entered``/``passed``/사유별 ``denied``. plan.md 대응: B7~B14(activation) ·
   B15~B18(entry_confirm) · B1~B6(entry_gate, RiskEngine hard-block + 사이징 거절).

READ-ONLY: 로컬 jsonl 을 읽어 stdout 에 표를 찍는다. 어떤 상태·원장·설정도 쓰지 않는다(라이브 봇이
돌고 있어도 안전 — 네트워크·KIS·계좌 무접촉).

사용:
  python scripts/report_gate_funnel.py
  python scripts/report_gate_funnel.py --log-dir data/ledger/counterfactual --since 2026-09-01
  python scripts/report_gate_funnel.py --json
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from collections import Counter, defaultdict
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.gate_funnel import parse_funnel_record  # noqa: E402
from stockbot.learning.measurement.reject_tracker.models import GATES_IN_ORDER  # noqa: E402
from stockbot.shared.paths import GATE_FUNNEL_LOG_FILENAME  # noqa: E402
from stockbot.shared.utils.log_partition import dated_log_partition_paths  # noqa: E402

#: 스캔 원장 기본 위치(거래 코호트 reject jsonl).
DEFAULT_REJECT_DIR = "data/observe/reject_records"
#: 진입 원장 기본 파티션(shadow/counterfactual 러너 홈 — entry_deny.jsonl 형제).
DEFAULT_LOG_DIR = "data/ledger/counterfactual"


def required_edge_increase(r: float) -> float | None:
    """유지율 r 로 걸렀을 때 같은 t-stat 유지에 필요한 엣지 증가분 ``1/√r - 1``(r≤0 이면 None)."""
    if not (math.isfinite(r) and r > 0.0):
        return None
    return 1.0 / math.sqrt(r) - 1.0


def _iter_jsonl(path: Path):
    with path.open(encoding="utf-8") as fh:
        for raw in fh:
            line = raw.strip()
            if not line:
                continue
            try:
                yield json.loads(line)
            except ValueError:
                continue  # 부분 write 한 줄이 집계 전체를 막지 않는다


def scan_stage_counts(
    reject_dir: Path, *, since: str | None, until: str | None
) -> tuple[list[dict[str, Any]], list[str]]:
    """reject_records 로 스캔 단계 게이트별 (entered, passed, 사유) 산출.

    펀넬은 short-circuit 이라 한 행은 **처음 막힌 게이트** 하나만 들고 있다. 따라서 게이트 g 의 분모는
    ``universe_size - Σ(g 보다 앞선 게이트의 차단 수)`` 이고 분자는 그 분모에서 g 의 차단 수를 뺀 값이다.
    같은 거래일에 스캔이 여러 번 돌면 scan_id 별로 따로 세고 합산한다(pass 단위 합산 = Σpassed/Σentered).

    반환 = (행 목록, 경고 목록). 마지막 게이트 통과분과 ``accepted_count`` 가 어긋나면 경고로 남긴다 —
    조용히 맞추지 않는다(시드 편입·미기록 탈락 등 원인이 원장 밖에 있을 수 있다)."""
    per_scan_blocks: dict[str, Counter[str]] = defaultdict(Counter)
    per_scan_universe: dict[str, int] = {}
    per_scan_accepted: dict[str, int] = {}
    warnings: list[str] = []
    files = sorted(p for p in reject_dir.glob("*.jsonl") if p.is_file())
    for path in files:
        # 파일명 = ``<MKT>_<YYYY-MM-DD>.jsonl``. 날짜 필터는 파일명으로만(행마다 파싱 불요).
        date_part = path.stem.split("_")[-1]
        if since and date_part < since:
            continue
        if until and date_part > until:
            continue
        for row in _iter_jsonl(path):
            sid = f"{path.stem}:{row.get('scan_id', '')}"
            gate = str(row.get("blocked_gate") or "")
            if gate:
                per_scan_blocks[sid][gate] += 1
            base = row.get("universe_baseline") or {}
            size = base.get("universe_size")
            if isinstance(size, int):
                per_scan_universe[sid] = size
            acc = base.get("accepted_count")
            if isinstance(acc, int):
                per_scan_accepted[sid] = acc

    order = [g.value for g in GATES_IN_ORDER]
    entered_tot: Counter[str] = Counter()
    blocked_tot: Counter[str] = Counter()
    for sid, blocks in per_scan_blocks.items():
        remaining = per_scan_universe.get(sid)
        if remaining is None:
            warnings.append(f"{sid}: universe_baseline.universe_size 부재 — 이 스캔은 분모 미상(제외)")
            continue
        for gate in order:
            entered_tot[gate] += remaining
            blocked_tot[gate] += blocks.get(gate, 0)
            remaining -= blocks.get(gate, 0)
        accepted = per_scan_accepted.get(sid)
        if accepted is not None and accepted != remaining:
            warnings.append(
                f"{sid}: 최종 통과 {remaining} != accepted_count {accepted}"
                " (차이 = 원장에 남지 않은 탈락/시드 편입 — 날조하지 않고 그대로 보고)"
            )

    rows: list[dict[str, Any]] = []
    for gate in order:
        entered = entered_tot.get(gate, 0)
        if entered == 0:
            continue
        blocked = blocked_tot.get(gate, 0)
        rows.append({
            "source": "reject_records",
            "stage": gate,
            "entered": entered,
            "passed": entered - blocked,
            "denied": {gate: blocked} if blocked else {},
        })
    return rows, warnings


def entry_stage_counts(
    log_dir: Path, *, since: str | None, until: str | None
) -> tuple[list[dict[str, Any]], list[str]]:
    """gate_funnel 원장으로 진입 단계 stage 별 (entered, passed, 사유별 denied) 합산."""
    base_log = log_dir / GATE_FUNNEL_LOG_FILENAME
    entered: Counter[str] = Counter()
    passed: Counter[str] = Counter()
    denied: dict[str, Counter[str]] = defaultdict(Counter)
    lost = 0
    warnings: list[str] = []
    for path in dated_log_partition_paths(log_dir, base_log.stem):
        for raw in _iter_jsonl(path):
            try:
                rec = parse_funnel_record(raw)
            except (KeyError, TypeError, ValueError):
                continue
            if since and rec.trading_date and rec.trading_date < since:
                continue
            if until and rec.trading_date and rec.trading_date > until:
                continue
            stage = rec.tally.stage
            entered[stage] += rec.tally.entered
            passed[stage] += rec.tally.passed
            denied[stage].update(rec.tally.denied)
            lost = max(lost, rec.write_failures_before)
    if lost:
        warnings.append(
            f"gate_funnel: 유실된 행 {lost}건 관측(write_failures_before) — 이 구간 표본은 하한이다"
        )
    rows = [
        {
            "source": "gate_funnel",
            "stage": stage,
            "entered": entered[stage],
            "passed": passed[stage],
            "denied": dict(denied[stage]),
        }
        for stage in sorted(entered)
        if entered[stage] > 0
    ]
    return rows, warnings


def format_table(rows: list[dict[str, Any]]) -> str:
    head = (
        f"{'source':<15} {'stage':<18} {'entered':>10} {'passed':>9} "
        f"{'r':>7} {'필요 엣지 증가분':>16}  주요 사유"
    )
    out = [head, "-" * len(head)]
    for row in rows:
        entered = row["entered"]
        r = row["passed"] / entered if entered else float("nan")
        inc = required_edge_increase(r)
        inc_s = f"{inc * 100:+.1f}%" if inc is not None else "n/a"
        top = ", ".join(
            f"{k} {v}" for k, v in sorted(row["denied"].items(), key=lambda kv: -kv[1])[:3]
        )
        out.append(
            f"{row['source']:<15} {row['stage']:<18} {entered:>10,} {row['passed']:>9,} "
            f"{r:>7.3f} {inc_s:>16}  {top}"
        )
    return "\n".join(out)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--reject-dir", default=DEFAULT_REJECT_DIR, help=f"기본 {DEFAULT_REJECT_DIR}")
    ap.add_argument("--log-dir", default=DEFAULT_LOG_DIR, help=f"기본 {DEFAULT_LOG_DIR}")
    ap.add_argument("--since", default=None, help="YYYY-MM-DD 이상만 집계")
    ap.add_argument("--until", default=None, help="YYYY-MM-DD 이하만 집계")
    ap.add_argument("--json", action="store_true", help="표 대신 JSON 출력")
    args = ap.parse_args(argv)

    rows: list[dict[str, Any]] = []
    warnings: list[str] = []
    reject_dir = Path(args.reject_dir)
    if reject_dir.is_dir():
        scan_rows, scan_warn = scan_stage_counts(reject_dir, since=args.since, until=args.until)
        rows += scan_rows
        warnings += scan_warn
    else:
        warnings.append(f"{reject_dir} 부재 — 스캔 단계 미집계(0 으로 날조하지 않음)")
    log_dir = Path(args.log_dir)
    if log_dir.is_dir():
        entry_rows, entry_warn = entry_stage_counts(log_dir, since=args.since, until=args.until)
        rows += entry_rows
        warnings += entry_warn
        if not entry_rows:
            warnings.append(
                f"{log_dir}: gate_funnel 표본 0 — SH-3.6 계측 배선 후 실가동 표본이 아직 없다"
                " (진입 단계 r 은 여전히 미측정)"
            )
    else:
        warnings.append(f"{log_dir} 부재 — 진입 단계 미집계")

    if args.json:
        payload = {
            "rows": [
                {**row, "retention_r": (row["passed"] / row["entered"] if row["entered"] else None),
                 "required_edge_increase": required_edge_increase(
                     row["passed"] / row["entered"] if row["entered"] else 0.0)}
                for row in rows
            ],
            "warnings": warnings,
        }
        print(json.dumps(payload, ensure_ascii=False, indent=2))
        return 0

    if rows:
        print(format_table(rows))
    else:
        print("집계할 표본이 없습니다.")
    print()
    print("※ r = passed/entered(행 기준). 사유 카운터는 귀속 전용 — activation 은 한 후보가 여러")
    print("  조건에 동시 미충족일 수 있어 사유 합이 탈락 행 수보다 클 수 있습니다.")
    print("※ entry_confirm 의 X-1(RVOL·거래대금)은 breakout-family 후보에만 걸립니다 — 사유별 r 을")
    print("  보려면 분모를 그 family 로 좁혀야 하고, 위 stage r 은 전 후보 기준입니다.")
    for line in warnings:
        print(f"⚠️ {line}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
