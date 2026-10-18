"""US 종목 정체성 이력의 Massive 참조 API 수집(DAT-30 P2·④, `plan/DAT.md`) — **멈춤**(리드 2026-10-18).

Massive(구 Polygon)는 명시 허락이 없는 불분명한 상업 원천이라 수집을 멈췄다. 이 job 은 더 이상 아무것도 부르지 않고,
어떤 인자로 불려도 그 사유를 표준 오류에 한 줄로 쓰고 종료코드 1 로 끝난다 — 아직 등록된 예약 작업(21:20 ``--lists-only``,
작업 목록의 "Data us_identity … lists")이 돌면 그 로그 줄이 이 정지를 말한다(작업은 끄는 대상).

이미 받은 원본(``data/state/us_identity`` 의 ``snapshots/date=<YYYY-MM-01>.parquet`` · ``lists/{active,inactive}.parquet`` ·
``lists/date=<YYYY-MM-DD>/{active,inactive}.parquet`` · ``events/part-<NNNN>.parquet``)은 그대로 남는다(지우는 것은 대표님 결정).
`stock-migrate symbols us-history`(``--source``)와 `symbols us-daily`(``--inactive`` · ``--lists-dir``)는 주어진 저장 파일만 읽고,
새 날의 ``lists/date=<D>/inactive.parquet`` 이 없으면 그날을 "no Massive evidence" 로 판정한다.
"""

from __future__ import annotations

import sys
from collections.abc import Sequence

JOB = "fetch_us_identity"
EXIT_STOPPED = 1
STOPPED = (
    f"[{JOB}] Massive 수집 정지(리드 2026-10-18: 명시 허락이 없는 상업 원천) — 호출하지 않는다. "
    "저장된 us_identity 원본은 그대로(대표님 결정), 이 예약 작업은 끄는 대상"
)


def main(argv: Sequence[str] | None = None) -> int:
    del argv
    print(STOPPED, file=sys.stderr, flush=True)
    return EXIT_STOPPED


if __name__ == "__main__":
    sys.exit(main())
