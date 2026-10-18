#!/usr/bin/env python3
"""KR events (DAT-24, observe-only) — one source of ``stockbot_io.jobs.ingest_kr_events``.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\kr_events.py
        --phase dart_ds005|kis_ksd|kis_vi|kis_us_rights [--env-file env\\trade.env] [--lake-root data\\lake\\canonical]
        [--symbol-master data\\lake\\canonical] [--state-dir data\\state] [--days N] [--dry-run]
        [--vi-from YYYY-MM-DD [--vi-to YYYY-MM-DD] --vi-ledger data\\state\\kis_vi_backfill\\kis_vi.json] [--max-calls N]

| phase | collector call | when |
|---|---|---|
| ``dart_ds005`` | ``--provider dart_ds005 --split-filings --dividend-filings`` (OpenDART 주요사항보고서 36종 + 거래소공시 주식분할·병합 결정 + 현금ㆍ현물배당결정 원문, 최근 3일 재수집) | KR 19:40 KST weekdays (DART 접수 마감 뒤) |
| ``kis_ksd`` | ``--provider kis_ksd --back-days 90 --cursor <state-dir>/kis_ksd/cursor.json`` (예탁원 일정 12종, 기준일 -90 ~ +90일 — 확정발행가·변경상장일은 기준일 뒤에 채워진다; 예산이 끊긴 자리는 다음 실행이 이어 받는다) | KR 20:00 KST weekdays (outside both session windows) |
| ``kis_vi`` | ``--provider kis_vi`` (VI 현황, 최근 7일의 평일 — 재수집 = 재관측; ``--vi-from/--vi-to/--vi-ledger`` = 날짜 단위 재개 재수집, 수동) | KR 16:10 KST weekdays (after the KR window, before the US one) |
| ``kis_us_rights`` | ``--provider kis_us_rights`` (해외 권리종합, 패키지 US 유니버스 135종목 · -7 ~ +90일) | 07:10 KST Tue-Sat (``market=US`` partition, its own lock) |

The collector writes ``data/lake/canonical/events/market=KR/source=<source>/period=<year>`` (DAT-24c source-family
layout) and keys every row by the
symbol-master id, so it commits nothing until the symbol master exists under ``--symbol-master``
(it then exits 2 with the unresolved count — a visible failure, not a silent empty day). No
decision reads these rows (observe-only; STR-26 will consume DS005 once wired).

No ``massive_ca`` phase (lead 2026-10-18): Massive (formerly Polygon) is a commercial source with no
explicit permission, so its collection stopped. A still-registered task ``STOCK Data kr_events massive_ca``
(07:20 KST Tue-Sat) now exits 2 with argparse's "invalid choice: 'massive_ca'" — that line means this
stop, and the task is to be disabled. The stored ``events/market=US/source=massive_ca`` rows stay and the
``corporate_actions`` US commit still reads them (deleting them is the owner's decision).

Credentials: only the names the phase needs are loaded from ``--env-file`` through the existing
loader (``DART_API_KEY`` · ``KIS_QUOTE_*`` with the quote namespace's forbidden names so
the provider's own firewall still fires) and handed to the collector's ``environ`` — nothing enters
``os.environ`` and no value is printed. Both phases write the same partitions, so they share one
lock (``kr_events-KR``) and wait for each other.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import EXIT_USAGE, JobLog, add_common_arguments, call_collector, enter_cwd, run_job

JOB = "kr_events"
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
PHASES = ("dart_ds005", "kis_ksd", "kis_vi", "kis_us_rights")
#: phase -> the events partition market (and the lock).
MARKET = {
    "dart_ds005": "KR",
    "kis_ksd": "KR",
    "kis_vi": "KR",
    "kis_us_rights": "US",
}
#: phase -> the one key name it loads (the kis_* phases load the quote namespace instead).
KEY_NAME = {"dart_ds005": "DART_API_KEY"}
LOCK_WAIT_S = 900.0
#: 예탁원 일정의 뒤 창(기준일 기준, 일). 가격 기준 칸은 기준일 **뒤에** 채워진다 — 유상 확정발행가 ``fix_price``(청약 3거래일
#: 전, 실 lake 2023~2026: 기준일 뒤 34~63일)와 액면교체·감자·분할의 변경상장일 ``list_dt``(기준일 뒤 2~9주). 기본 7일 창은 그
#: 행을 다시 받지 않아 효력일·발행가를 끝내 모른다(DAT-13c). 같은 행 = 재관측, 바뀐 행 = 새 사건이라 다시 받아도 원장이 늘지 않는다.
KSD_BACK_DAYS = 90
#: 예탁원 커서 파일(상태 폴더 아래) — `stockbot_io.jobs.ingest_kr_events` ``--cursor``.
KSD_CURSOR = Path("kis_ksd") / "cursor.json"


def credential_names(phase: str) -> tuple[str, ...]:
    if phase in KEY_NAME:
        return (KEY_NAME[phase],)
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS

    return (*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS)


def load_names(env_file: str | Path, names: tuple[str, ...]) -> dict[str, str]:
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    return {name: settings.get(name) or "" for name in names if name in settings}


def collector_argv(
    phase: str,
    *,
    lake_root: str,
    symbol_master: str,
    state_dir: str,
    dry_run: bool,
    days: int | None = None,
    vi_from: str | None = None,
    vi_to: str | None = None,
    vi_ledger: str | None = None,
    max_calls: int | None = None,
) -> list[str]:
    argv = ["--provider", phase, "--lake-root", lake_root, "--symbol-master", symbol_master]
    if phase.startswith("kis_"):
        argv += ["--token-cache-dir", state_dir]
    if phase == "kis_ksd":
        argv += ["--back-days", str(KSD_BACK_DAYS)]
        # 예산이 끊긴 자리를 다음 실행이 이어 받는다(리드 2026-10-08) — 커서는 토큰 캐시와 같은 상태 폴더에.
        argv += ["--cursor", str(Path(state_dir) / KSD_CURSOR)]
    if days is not None and phase == "dart_ds005":
        argv += ["--days", str(days)]
    if phase == "dart_ds005":
        # DAT-13: 액면분할·병합 결정·배당결정은 DS005 에 없다 — 거래소공시 목록에서(예탁원 액면교체·배당과 교차 확인).
        argv += ["--split-filings", "--dividend-filings"]
    if phase == "kis_vi" and vi_from:
        argv += ["--from", vi_from, *(["--to", vi_to] if vi_to else [])]
        if vi_ledger:
            argv += ["--ledger", vi_ledger]
    if max_calls is not None:
        argv += ["--max-calls", str(max_calls)]
    argv.append("--dry-run" if dry_run else "--commit")
    return argv


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=PHASES)
    parser.add_argument("--lake-root", default="data/lake/canonical")
    parser.add_argument("--symbol-master", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state", help="token cache · logs · lock")
    parser.add_argument("--days", type=int, default=None, help="dart_ds005 one-off backfill window")
    parser.add_argument("--dry-run", action="store_true", help="collector dry-run (no commit)")
    parser.add_argument("--vi-from", default=None, help="kis_vi: re-collect weekdays from this date")
    parser.add_argument("--vi-to", default=None, help="kis_vi: last date of --vi-from (default today)")
    parser.add_argument("--vi-ledger", default=None, help="kis_vi: per-date resume ledger")
    parser.add_argument("--max-calls", type=int, default=None, help="collector call cap of this run")
    return parser


def main(argv: list[str] | None = None, *, collector=None) -> int:
    args = build_parser().parse_args(argv)
    if (args.vi_from or args.vi_to or args.vi_ledger) and args.phase != "kis_vi":
        print(f"[{JOB}] --vi-from/--vi-to/--vi-ledger are kis_vi only", file=sys.stderr)
        return EXIT_USAGE
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)

    def body(log: JobLog) -> int:
        if not Path(args.env_file).is_file():
            log(f"[{JOB}] {args.phase}: credential file not found — {args.env_file}")
            return EXIT_USAGE
        environ = load_names(args.env_file, credential_names(args.phase))
        log(f"[{JOB}] {args.phase}: names loaded {sorted(environ)}")
        run = collector
        if run is None:
            from stockbot_io.jobs.ingest_kr_events import main as run
        return call_collector(
            log,
            f"[{JOB}] {args.phase}:",
            run,
            collector_argv(
                args.phase,
                lake_root=args.lake_root,
                symbol_master=args.symbol_master,
                state_dir=str(state_dir),
                dry_run=args.dry_run,
                days=args.days,
                vi_from=args.vi_from,
                vi_to=args.vi_to,
                vi_ledger=args.vi_ledger,
                max_calls=args.max_calls,
            ),
            environ=environ,
        )

    return run_job(
        JOB, state_dir, body, lock_name=f"{JOB}-{MARKET[args.phase]}", lock_wait_s=LOCK_WAIT_S
    )


if __name__ == "__main__":
    raise SystemExit(main())
