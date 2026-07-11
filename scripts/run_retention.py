#!/usr/bin/env python3
"""flow/10 D4-S3 — 날짜파티션 retention 배치 (launchd 래퍼·봇-off·dry-run 기본).

닫힌 ``trade_events-<date>.jsonl`` 파티션을 90일 後 gzip 압축한다(가역·아카이브). **trade_events 삭제 금지**
(정책 delete_after_days=None·감사필수). 활성 파티션(오늘 date / 최근 mtime)은 절대 미접촉. 순수 plan 은
``engine.exit_attribution.retention``(결정론·단위테스트), 이 래퍼는 os.stat + gzip/unlink I/O + launchd.

**안전**: ``--apply`` 없으면 dry-run(무엇을 할지 출력만·파일 무접촉). 압축은 멱등(.gz 존재 시 skip)·.done
마커(``<log_root>/.retention/<date>.done``)로 같은 날 재실행 no-op(--force 우회). READ 외 네트워크/KIS/주문 무접촉.

수동:
  .venv/bin/python scripts/run_retention.py                    # dry-run 전 모드
  .venv/bin/python scripts/run_retention.py --apply            # 실제 압축
  .venv/bin/python scripts/run_retention.py --mode counterfactual --today 2026-09-30 --apply
"""
from __future__ import annotations

import argparse
import gzip
import shutil
import sys
from datetime import date, datetime
from pathlib import Path
from zoneinfo import ZoneInfo

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from trade.infra.runtime.run_mode import (  # noqa: E402
    RunMode,
    RunModeError,
    parse_mode,
    resolve_partition,
)
from trade.learn.exit_attribution.retention import (  # noqa: E402
    DEFAULT_POLICIES,
    FIRST5M_VOLUME_POLICY,
    REJECT_POLICY,
    RetentionOp,
    RetentionPolicy,
    parse_partition_file,
    plan_partition_dir,
)
from trade.learn.measurement.reject_rollup import (  # noqa: E402
    REJECT_PARQUET_NAME,
    pyarrow_available,
    rollup_reject_to_parquet,
)
from trade.shared.paths import (  # noqa: E402
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    first5m_volume_dir,
    measurement_reject_records_dir,
)

_KST = ZoneInfo("Asia/Seoul")


def _mtime_date(path: Path) -> date:
    return datetime.fromtimestamp(path.stat().st_mtime, tz=_KST).date()


def _collect(partition_dir: Path, policy: RetentionPolicy) -> list:
    """파티션 디렉토리에서 ``<stem><sep><date>.jsonl[.gz]`` 만 PartitionFile 로(legacy/무관 파일 미접촉)."""
    out = []
    if not partition_dir.is_dir():
        return out
    for p in sorted(partition_dir.iterdir()):
        if not p.is_file():
            continue
        pf = parse_partition_file(p, policy.stem, _mtime_date(p), separator=policy.separator)
        if pf is not None:
            out.append(pf)
    return out


def _compress(path: Path) -> Path:
    """gzip 압축(가역) — <name>.gz.tmp 로 쓰고 rename 後 원본 unlink(부분상태 회피). 반환=.gz 경로."""
    gz = path.with_suffix(path.suffix + ".gz")
    tmp = gz.with_name(gz.name + ".tmp")
    with path.open("rb") as src, gzip.open(tmp, "wb") as dst:
        shutil.copyfileobj(src, dst)
    tmp.replace(gz)
    path.unlink()
    return gz


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="flow/10 D4-S3 날짜파티션 retention 배치")
    p.add_argument("--mode", default="all", help="RunMode 파티션 또는 'all'(전 모드). 기본 all")
    p.add_argument("--today", default=None, help="기준일 YYYY-MM-DD(미지정=오늘 KST·결정론 테스트용)")
    p.add_argument("--state-root", default=str(_REPO / DATA_STATE_DIR))
    p.add_argument("--log-root", default=str(_REPO / DATA_LEDGER_DIR))
    p.add_argument("--apply", action="store_true", help="실제 압축/삭제 수행(미지정=dry-run)")
    p.add_argument("--force", action="store_true", help=".done 마커 무시하고 재실행")
    p.add_argument(
        "--reject-dir", default=str(_REPO / measurement_reject_records_dir()),
        help="reject_records 디렉토리(KR_<date>.jsonl·측정·모드 무관). 압축 90d/삭제 180d",
    )
    p.add_argument(
        "--first5m-dir", default=str(_REPO / first5m_volume_dir()),
        help="first5m_volume 원장 디렉토리(first5m_volume-<date>.jsonl·측정·모드 무관). 압축 90d/삭제 없음",
    )
    p.add_argument(
        "--parquet-rollup", action="store_true",
        help="reject jsonl→parquet 누적 롤업(pyarrow 필요·미설치 시 graceful skip). 압축/삭제 前 실행",
    )
    args = p.parse_args(argv)

    try:
        today = date.fromisoformat(args.today) if args.today else datetime.now(_KST).date()
    except ValueError:
        print(f"invalid --today {args.today!r} (expected YYYY-MM-DD)")
        return 2

    if args.mode == "all":
        modes = list(RunMode)
    else:
        try:
            modes = [parse_mode(args.mode)]
        except RunModeError as exc:
            print(f"invalid --mode {args.mode!r}: {exc}")
            return 2

    log_root = Path(args.log_root)
    marker_dir = log_root / ".retention"
    marker = marker_dir / f"{today.isoformat()}.done"
    if marker.exists() and not args.force:
        print(f"retention already done for {today.isoformat()} ({marker}) — skip (--force to rerun)")
        return 0

    reject_dir = Path(args.reject_dir)
    first5m_dir = Path(args.first5m_dir)

    # reject parquet 롤업(옵트인·pyarrow 선택 의존·압축/삭제 前 = raw 보존 後 cutoff). graceful skip.
    if args.parquet_rollup:
        raw_rejects = [pf.path for pf in _collect(reject_dir, REJECT_POLICY) if not pf.compressed]
        if not pyarrow_available():
            print("parquet rollup skipped: pyarrow 미설치 (gzip retention 은 그대로 적용·owner gzip-우선)")
        elif not raw_rejects:
            print(f"parquet rollup: no raw reject jsonl in {reject_dir} — skip")
        elif args.apply:
            n = rollup_reject_to_parquet(raw_rejects, reject_dir / REJECT_PARQUET_NAME)
            print(f"[APPLY] PARQUET rollup {reject_dir / REJECT_PARQUET_NAME} (rows={n})")
        else:
            print(f"[DRY-RUN] PARQUET rollup would write {reject_dir / REJECT_PARQUET_NAME} "
                  f"({len(raw_rejects)} raw partitions)")

    # 적용 대상 = (디렉토리, 정책) 목록. 모드 파티션 x log 클래스 정책 + reject_dir(모드 무관·측정).
    targets: list[tuple[Path, RetentionPolicy]] = []
    for mode in modes:
        partition = resolve_partition(mode, state_root=args.state_root, log_root=args.log_root)
        targets.extend((partition.log_dir, policy) for policy in DEFAULT_POLICIES)
    targets.append((reject_dir, REJECT_POLICY))
    targets.append((first5m_dir, FIRST5M_VOLUME_POLICY))

    mode_label = "DRY-RUN" if not args.apply else "APPLY"
    compressed = deleted = kept = skipped = 0
    for partition_dir, policy in targets:
        files = _collect(partition_dir, policy)
        for action in plan_partition_dir(files, policy, today=today):
            if action.op is RetentionOp.COMPRESS:
                compressed += 1
                print(f"[{mode_label}] COMPRESS {action.path}  ({action.reason})")
                if args.apply:
                    _compress(action.path)
            elif action.op is RetentionOp.DELETE:
                deleted += 1
                print(f"[{mode_label}] DELETE   {action.path}  ({action.reason})")
                if args.apply:
                    action.path.unlink()
            elif action.op is RetentionOp.KEEP:
                kept += 1
            else:  # SKIP_ACTIVE / SKIP_COMPRESSED
                skipped += 1

    print(
        f"retention {mode_label} done (today={today.isoformat()} modes={[m.value for m in modes]}): "
        f"compress={compressed} delete={deleted} keep={kept} skip={skipped}"
    )
    # .done 마커는 실제 적용(--apply) 성공 시에만 기록(dry-run 은 미기록 — 다음에 실제 실행 가능).
    if args.apply:
        marker_dir.mkdir(parents=True, exist_ok=True)
        marker.write_text(
            f"compress={compressed} delete={deleted} keep={kept} skip={skipped}\n", encoding="utf-8"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
