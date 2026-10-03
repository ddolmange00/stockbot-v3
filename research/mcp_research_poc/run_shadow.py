"""US scan runner — manual one-shot CLI for the full-universe scanner (read-only, no order path).

Usage:
    .venv/bin/python -m stockbot.app.us_scan_runner [--env-file PATH] [--slot HHMM] [--dry-run]

전면교체 (U3b): the universe is the NASDAQ Symbol Directory files and daily bars come from
yfinance in bulk. U7-a adds a bounded REGULAR-session enrichment: only the shortlist ranked by the
completed-daily 일중 잠재력 prior (U-A, ``us_scan._intraday_shortlist`` — 구 context_score 순은
저변동 상위에게 분봉 예산을 줘 S01/S04 임계 도달이 0 이었다) uses the account-less KIS minute
quotation client. It remains read-only and fail-soft.
env is loaded (US_SCAN_* knobs + data root) and TraderEnvGuard asserts an order-disabled posture.

Scan knobs (env-tunable, sourced defaults — us_flow/observe/plan.md U3b):
  US_SCAN_MIN_PRICE_USD  default 1.0    (NYSE/Nasdaq $1 continued-listing rule)
  US_SCAN_MIN_ADV_USD    default 1e7    (20d average dollar-volume liquidity floor — the durable cut)
  US_SCAN_TOP_N          default 25     (candidate pass width — 슬리브 합집합의 최종 상한)
  US_SCAN_SWING_TOP_N    default 20     (EOD 스윙 슬리브 상한 — 실측상 **실제 바인딩 컷**)
  US_SCAN_EVENT_TOP_N    default 5      (완료세션 이벤트 지속 슬리브 상한)
  US_SCAN_EXCLUDE_ETF    default true   (개별주 셋업 시스템 — hard ETF flag from the listing files)
  US_SCAN_YF_PERIOD      default 2y     (history depth — >=252 sessions for 12-1 momentum)
  US_SCAN_YF_BATCH       default 200    (yfinance tickers per download call — probe-measured ~8s/200)
  US_SCAN_INTRADAY_PROBE_TOP_N default 10 (KIS minute enrichment call budget PER SLOT)
  US_SCAN_INTRADAY_TOP_N default 5        (intraday cohort output cap)
  US_SCAN_FACTOR_TOP_N   default 500    (역행 강도 잔차 모멘텀 횡단면 폭 — ADV 상위 N)
  US_SCAN_FACTOR_HISTORY_DAYS default 700 (그 축의 창 달력일수 — 필요 401 세션 + 여유)
PREMARKET one-shot 의 스케줄 권위는 **trade 러너의 21:00 KST 슬롯**(``stockbot/app/runner.py``
``_SCAN_SLOTS`` 의 ``us_premarket``)이고, 분석 워커는 그 창이 지나도 산출이 없을 때만 같은 one-shot
을 띄우는 러너-OFF 폴백이다. REGULAR/AFTER 슬롯은 계속 워커가 소유한다. 호출자가 ``--env-file`` 을
주면 그 파일을, 없으면 :func:`resolve_env_file` 의 cwd 상대 기본을 로드한다. CLI 수동 실행도 같은
잠금(``.us_scan.lock``)을 공유한다.

U-D: REGULAR 슬롯은 하루 N회(워커 ``_us_auto_scan_slot`` · env ``US_SCAN_INTRADAY_SLOTS``)라
``--slot HHMM`` 으로 어느 슬롯인지 받아 관측 원장(``<US ledger>/observe/us_intraday_evidence-
<date>.jsonl``)의 행에 각인한다. 인자가 없으면(수동 실행) 슬롯은 ``null`` 로 남는다 — 지어내지
않는다. 후보 파일은 종전대로 덮어쓰므로 러너의 ``_latest_candidate_file`` 은 무영향이고, 슬롯마다
사라지는 관측값은 이 원장에만 남는다. KIS 분봉 예산은 슬롯당 shortlist(기본 10종목)이다.

FROZEN (STR-25 S4, 2026-10-03): this is a research shadow copy of the retired US display scan, and
the scan modules it imported (``stockbot.strategies.us_scan``, ``us_intraday``, ``us_scout``,
``us_candidate_writer``, ``stockbot.app.us_scan_runner``) were deleted with the ``us_scan`` job —
the desk shows the Rust runner's discovery, and the market data the scan wrote as side effects is
collected by ``scripts/ops/data_jobs/us_market_daily.py``. Outputs already written under
``output/`` stay the research record. To run it again, check the last runnable revision out into a
scratch worktree (``git worktree add <dir> b2689011``) and run it there. It imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 S4); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
