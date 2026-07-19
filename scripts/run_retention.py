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
from datetime import date, datetime, timedelta
from pathlib import Path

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
from trade.shared.market_session import KST as _KST  # noqa: E402 — O-6 리터럴 재선언 금지(SSOT)
from trade.shared.paths import (  # noqa: E402
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    first5m_volume_dir,
    measurement_reject_records_dir,
)


def _mtime_date(path: Path) -> date:
    return datetime.fromtimestamp(path.stat().st_mtime, tz=_KST).date()


# ── 런타임 로그 프루닝 (logs/ — 디스크풀→러너크래시 재발 방지) ────────────────────────
# restart_bot.sh 는 기동 시 10MB 초과분만 .prev 로 1회 로테이션한다. 실행 중 누적·구조 변경으로
# 버려진 로그(.out/.err/구 .log/.prev)는 아무도 안 치워 디스크를 채운다 — 2026-07-16 실사고:
# logs/ 280M 잔류(구 launchd_*.out·재설계前 trader_observe.log) → No space left → 러너 04:52 크래시
# → 08:30 장전스캔 미가동. 이 프루너가 keep_days 초과 로그 파일을 매일(launchd retention) 삭제한다.
#
# ⚠️ 2026-07-17 실사고(2회): 실행 중 러너가 열어둔 ``trade_runner.log`` 를 이 스윕이 삭제 → 프로세스는
# 고아 inode 에 계속 write(lsof 실증) → 장애 진단 관측 완전 유실. 근본원인 = mtime-only age 컷의 안전
# 가정("활성 로그는 mtime 최신이라 자동 보존")이 틀린 실패모드가 존재한다: ①러너가 crash/hang(당일 KIS
# 장애) 하면 held-open 로그의 mtime 이 **동결** → 컷오프 아래로 내려감 ②``--today`` 를 미래로 주거나
# ``--runtime-logs-keep-days`` 를 공격적으로 주면(디스크 firefighting) 활성 로그가 컷을 넘음. 열려 있는
# 파일을 unlink 하면 POSIX 상 inode 가 고아가 돼 관측이 조용히 소실된다. mtime 은 "비활성"의 신뢰 가능한
# 프록시가 아니므로, 현행 무날짜 활성 데몬 로그는 mtime/keep-days 와 **무관하게 구조적으로 제외**한다.
#
# 제외 집합 = restart_bot.sh 데몬(``ALL_NAMES="discord_bot trade_runner"`` → ``$name.log``) 이 계속 열어
# 두는 이름-고정 현행 로그뿐. ⚠️ "무날짜 파일 전부 제외" 는 오답 — 07-16 사고의 stale ``trader_observe.log``
# (재설계前 무날짜) 도 무날짜라 그러면 디스크풀 방어가 무력화된다. 정확히 현행 데몬 로그만 화이트리스트한다
# (defunct/rotated/.out/.err/.prev 는 mtime 컷으로 계속 프루닝). 하위 dir·.gitkeep 미접촉.
_ACTIVE_RUNTIME_LOGS = frozenset({"trade_runner.log", "discord_bot.log"})


def _prune_runtime_logs(
    logs_dir: Path, *, today: date, keep_days: int, apply: bool
) -> tuple[int, int]:
    """logs_dir 최상위의 keep_days 초과 파일 삭제. 반환=(삭제수, 해제바이트). dry-run 은 출력만.

    현행 데몬 활성 로그(``_ACTIVE_RUNTIME_LOGS``)는 mtime/keep-days 무관 구조적 제외 — 열린 파일
    unlink → 고아 inode → 관측 소실 재발 방지(2026-07-17 사고).
    """
    if not logs_dir.is_dir():
        return (0, 0)
    cutoff = today - timedelta(days=keep_days)
    label = "APPLY" if apply else "DRY-RUN"
    deleted = freed = 0
    for path in sorted(logs_dir.iterdir()):
        if not path.is_file() or path.name == ".gitkeep":
            continue  # 하위 dir(.retention 마커 등)·gitkeep 보존
        if path.name in _ACTIVE_RUNTIME_LOGS:
            continue  # 현행 데몬 활성 로그 — mtime/keep-days 무관 구조적 보존(열린 파일 unlink 방지)
        try:
            mdate = _mtime_date(path)
            size = path.stat().st_size
        except OSError:
            continue
        if mdate > cutoff:
            continue  # 활성/최근 로그 보존
        print(f"[{label}] DELETE-LOG {path}  (mtime {mdate} <= {cutoff}, keep_days={keep_days})")
        if apply:
            try:
                path.unlink()
            except OSError as exc:
                print(f"  prune skip {path}: {exc}")
                continue
        deleted += 1
        freed += size
    return (deleted, freed)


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
    p.add_argument(
        "--runtime-logs-dir", default=str(_REPO / "logs"),
        help="런타임 로그 디렉토리(logs/). keep-days 초과 최상위 로그파일 삭제(.gitkeep·하위dir 보존)",
    )
    p.add_argument(
        "--runtime-logs-keep-days", type=int, default=14,
        help="런타임 로그 보존일(기본 14). 초과분 삭제 — 활성 로그는 mtime 최신이라 자동 보존",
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

    # 런타임 logs/ 프루닝 — 파티션 원장과 별개(최상위 로그파일 age 컷·2026-07-16 디스크풀 사고 재발 방지).
    log_deleted, log_freed = _prune_runtime_logs(
        Path(args.runtime_logs_dir),
        today=today, keep_days=args.runtime_logs_keep_days, apply=args.apply,
    )
    print(
        f"runtime-logs prune {mode_label}: deleted={log_deleted} "
        f"freed_mb={log_freed / 1_048_576:.1f} keep_days={args.runtime_logs_keep_days}"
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
