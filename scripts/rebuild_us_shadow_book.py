#!/usr/bin/env python3
"""미장 shadow book 을 거래 저널에서 되감아 재구성한다(기본 읽기 전용).

**왜 있는가(2026-09-06 실사고)**: 정전으로 ``us_shadow_book.json`` 3개(본장부 + 비교군 2팔)가
전량 0x00 이 됐는데 되감을 도구가 저장소에 하나도 없었다. 원장(``trade_events-*.jsonl``)은
append-only 라 살아 있었으므로, 그 사건 열에서 그 시점의 북 상태를 복원할 수 있는 만큼 복원하고
**복원할 수 없는 것은 이름으로 보고**한다.

계산 본체는 이 파일에 없다 — ``us_trade.manage.us_shadow_book.replay_journal`` 이 소유한다
(평단 누적·leg 비용·상태 전이 산술이 책과 도구 두 곳에 생기면 규칙 변경 때 한쪽만 낡는다).
이 스크립트는 파일 입출력과 사람이 읽는 보고만 한다.

기본은 **읽기 전용**이다. ``--apply`` 를 줄 때만 쓰고, 그때도 청산 좌표가 결손된 거래가 하나라도
있으면(``blocked``) 쓰지 않고 종료한다 — target/보유상한을 지어내면 없는 익절·없는 time-stop 이
원장에 생긴다. 그 경우의 정답은 재구성이 아니라 유실 분류(``LOST_TO_CRASH`` — 영수증
``us_shadow_book.incident-*.json`` 과 ``dashboard/us_shadow_perf_reader.py``)다.

    # 읽기 전용 재구성 보고
    .venv/Scripts/python.exe scripts/rebuild_us_shadow_book.py \\
        --journal-dir data/us/ledger/counterfactual/comparison_arms/deterministic_baseline

    # 검토 후 실제 적용(사람이 명시)
    ... --book data/us/state/comparison_arms/deterministic_baseline/us_shadow_book.json --apply
"""
from __future__ import annotations

import argparse
import json
import os
import sys
from datetime import UTC, datetime
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[1]
if str(_REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(_REPO_ROOT))

from stockbot.execution.us_shadow_book import (  # noqa: E402
    UNRECOVERABLE_BOOK_FIELDS,
    UNRECOVERABLE_POSITION_FIELDS,
    UsShadowReplayResult,
    replay_journal,
)
from stockbot.shared.contracts.trade_journal import TradeEvent  # noqa: E402
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402
from stockbot.shared.utils.log_partition import dated_log_partition_paths  # noqa: E402

_JOURNAL_STEM = "trade_events"


def load_events(journal_dir: Path) -> tuple[list[TradeEvent], list[str]]:
    """파티션 전량 판독 → (사건, 판독 사유). 손상 행은 세어서 사유로 남긴다(조용한 드롭 금지)."""
    events: list[TradeEvent] = []
    notes: list[str] = []
    paths = dated_log_partition_paths(journal_dir, _JOURNAL_STEM)
    if not paths:
        notes.append(f"NO_JOURNAL_PARTITION: {journal_dir}")
        return events, notes
    broken = 0
    for path in paths:
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as exc:
            notes.append(f"UNREADABLE_PARTITION: {path.name} {type(exc).__name__}")
            continue
        for line in text.splitlines():
            stripped = line.strip()
            if not stripped:
                continue
            try:
                events.append(TradeEvent.from_dict(json.loads(stripped)))
            except (ValueError, KeyError, TypeError):
                broken += 1
    if broken:
        notes.append(f"MALFORMED_LINES: {broken}")
    notes.append(f"PARTITIONS: {len(paths)} · EVENTS: {len(events)}")
    return events, notes


def report(result: UsShadowReplayResult, *, journal_dir: Path, read_notes: list[str]) -> str:
    lines: list[str] = [f"journal: {journal_dir}"]
    lines += [f"  read: {note}" for note in read_notes]
    lines.append(
        f"  closed trades replayed: {len(result.closed_trade_ids)} · "
        f"open reconstructed: {len(result.positions)} · blocked: {len(result.blocked)}"
    )
    lines.append(f"  realized_net_usd_total: {result.realized_net_usd_total:.6f}")
    for symbol, pos in sorted(result.positions.items()):
        lines.append(
            f"  OPEN {symbol} trade_id={pos.trade_id} qty={pos.qty} "
            f"avg={pos.avg_price:.6f} stop={pos.stop:.6f} initial_stop={pos.initial_stop:.6f} "
            f"target={pos.target:.6f} state={pos.state} closed_qty={pos.closed_qty_sum} "
            f"net_sum={pos.realized_net_usd_sum:.6f} stop_moves={pos.stop_move_seq}"
        )
        fields = result.unrecoverable.get(pos.trade_id, ())
        lines.append(f"       UNRECOVERABLE_FIELDS: {', '.join(fields) or '(none)'}")
    for trade_id, missing in sorted(result.blocked.items()):
        lines.append(
            f"  BLOCKED trade_id={trade_id} — 청산 좌표 결손: {', '.join(missing)} "
            "(재구성 거부 · 유실 분류 LOST_TO_CRASH 대상)"
        )
        pos = result.blocked_positions.get(trade_id)
        if pos is not None:
            # 진단 출력 — 이 값들은 저널이 확정한 사실이고, 없는 것은 target·보유상한뿐이다.
            lines.append(
                f"       partial: {pos.symbol} qty={pos.qty} avg={pos.avg_price:.6f} "
                f"stop={pos.stop:.6f} initial_stop={pos.initial_stop:.6f} state={pos.state} "
                f"closed_qty={pos.closed_qty_sum} net_sum={pos.realized_net_usd_sum:.6f} "
                f"entry={pos.entry_trading_date} last_mark={pos.last_price:.6f} "
                "(target·time_stop = 원장에 없음 · 지어내지 않음)"
            )
    for note in result.notes:
        lines.append(f"  note: {note}")
    lines.append(f"  consumed_plan_ids: {len(result.consumed_plan_ids)}")
    lines.append("  book-level unrecoverable:")
    for name, why in UNRECOVERABLE_BOOK_FIELDS.items():
        lines.append(f"    - {name}: {why}")
    lines.append("  position-level unrecoverable (보수 기본값):")
    for name, why in UNRECOVERABLE_POSITION_FIELDS.items():
        lines.append(f"    - {name}: {why}")
    return "\n".join(lines)


def _pid_alive(pid: int) -> bool:
    """Windows/POSIX 공통 생존 판정(권한 오류는 '살아 있음'으로 보수 처리)."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except OSError:
        return True
    return True


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--journal-dir", required=True,
        help="trade_events-*.jsonl 파티션 디렉토리(운영/비교군 arm).",
    )
    parser.add_argument(
        "--book",
        help="재구성 결과를 쓸 us_shadow_book.json 경로(--apply 와 함께만 의미가 있다).",
    )
    parser.add_argument(
        "--apply", action="store_true",
        help="검토 후 실제로 북 파일을 쓴다(기본은 읽기 전용 보고).",
    )
    parser.add_argument(
        "--json", action="store_true",
        help="재구성된 북 문서(us_shadow_book.v2)를 표준출력으로 낸다.",
    )
    args = parser.parse_args(argv)

    journal_dir = Path(args.journal_dir)
    events, read_notes = load_events(journal_dir)
    result = replay_journal(events)
    print(report(result, journal_dir=journal_dir, read_notes=read_notes))
    if args.json:
        print(json.dumps(result.to_book_doc(), ensure_ascii=False, indent=2))

    if not args.apply:
        print("dry-run — 파일을 쓰지 않았습니다(--apply 로 적용).")
        return 0
    if not args.book:
        print("--apply 에는 --book 경로가 필요합니다.", file=sys.stderr)
        return 2
    if not result.complete:
        print(
            "적용 거부: 청산 좌표가 결손된 거래가 있습니다 — 지어내지 않고 멈춥니다. "
            "그 거래는 LOST_TO_CRASH 로 분류하십시오.",
            file=sys.stderr,
        )
        return 2
    target = Path(args.book)
    # 러너가 살아 있으면 그 프로세스가 북을 소유한다 — 덮어쓰면 in-memory 상태와 갈린다(safety S2-3).
    pidfile = Path(__file__).resolve().parents[1] / ".run" / "trade_runner.pid"
    if pidfile.exists():
        try:
            pid = int(pidfile.read_text(encoding="utf-8").strip() or "0")
        except ValueError:
            pid = 0
        if pid > 0 and _pid_alive(pid):
            print(f"적용 거부: trade_runner(PID {pid}) 가 살아 있습니다 — 먼저 러너를 내리십시오.", file=sys.stderr)
            return 2
    if target.exists():
        stamp = datetime.now(tz=UTC).strftime("%Y%m%dT%H%M%SZ")
        backup = target.with_name(f"{target.name}.bak-{stamp}")
        backup.write_bytes(target.read_bytes())
        print(f"backup → {backup}")
    write_json(target, result.to_book_doc())
    print(f"applied → {target}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
