"""M-harness offline — 실경로 진입 expectancy vs enter-at-open baseline 비교 (PLAN Phase M · §11-12).

owner 질문(manage/plan.md §11-12): ``manage_resim_replay`` 의 "전 후보 enter-at-open" 하네스는
activation+watch **선택층**을 우회한다 → 측정된 음수 expectancy 가 "후보 universe 가 나쁜가"(a) vs
"naive enter-at-open 이 나쁜가"(b) 중 무엇인지 **구분 못 한다**. 이 모듈은 두 수치를 **같은 날짜·같은
gross-R 정규화**로 나란히 놓아 그 갭을 닫는다:

  - **real-path** = 봇이 실제로 진입한 shadow 원장(``trade_events``) = 선택층 **적용**. ``summarize_shadow_trades``.
  - **enter-at-open** = 같은 날 candidate 파일 전 후보를 open 진입 = 선택층 **無**. ``load_and_replay``.

real-path 의 gross-R 이 baseline 보다 높으면 → naive enter-at-open 대비 실 시스템이 낫다(= "universe 가
균일하게 나쁘다"는 반증). 이 lift 방향이 owner 의 "M 결과 보고 방향 결정" 입력이다.

**⚠️ lift 를 "선택층 알파"로 읽지 말 것 (quant 검수 2026-07-15 — 3 confound 확인)**: lift 는 선별 단독이
아니라 (a)선별 (b)**스탑 폭** (c)관리 fidelity 가 **혼재**한다. 실측 기간(06-30~07-06) 은 candidate 파일에
``atr_at_scan`` 이 전무해 baseline 이 **전부 wide fallback ``scenario_stop``(13~86%)** 로 재현됐다(=실행
tight intraday 스탑이 아님·`manage_resim_replay._execution_stop` 폴백) → **stop-폭 confound 가 lift 를 지배**
할 개연. 또한 open 처리가 **비대칭**이다: baseline 은 미해결 campaign 을 마지막봉 종가 MTM 으로 **포함**
(fwd5 서 66%), real-path 는 미해결(OPEN)을 **drop**(표본 42%) → 하락주간엔 gap 을 인위 확대. win% 도
real=gross-부호 vs baseline=net-부호(정의 상이). ∴ 이 리포트가 지지하는 것은 **"enter-at-open-with-wide-
stops 의 -0.4R 이 harness artifact"까지**이고, **선택층 알파 증명은 아니다**. clean 귀속 = ①baseline 을 동일
tight 실행 스탑으로 재현(``atr_at_scan`` 역사 백필) ②open 대칭 처리(양쪽 MTM 또는 양쪽 drop) ③표본 확대
(multi-week·n↑) — M-harness-v2 트랙(PLAN Phase M).

**SSOT 재사용(이원화 금지·§7-8③)**: real-path=``shadow_trade_summary``(dashboard ``/pnl``·digest 공용 로더),
baseline=``manage_resim_replay``. 이 모듈은 두 **기산출**을 조합·정렬만 한다 — 로더·집계·사이징·비용을 한 줄도
재구현하지 않는다.

**정직(원칙 A·G·[[feedback-example-is-principle]])**: real-path n 은 작다(봇 가동 주만·day-clustered·단일
약세 주간일 수 있음). 이 리포트는 **방향성 프레임워크**이지 통계 유의성이 아니다(7건에 curve-fit 금지 — n 을
함께 보고). 양측 **gross-R 만**(비용 미배선·``net_available=False``). baseline 은 일봉 fidelity 상속(intrabar
adverse-first·add=관측가). 두 코호트는 완전 동일 universe 가 아니다(real-path 는 KR_INTRADAY 스캔분도 포함할
수 있으나 baseline 은 caller 가 넘긴 candidate 파일 한정) → caller 가 비교 universe 를 명시한다.
verdict = ``self-reviewed, no cross-model``.
"""
from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

from stockbot.learning.measurement.manage_resim_replay import (
    DEFAULT_FORWARD_DAYS,
    DEFAULT_RISK_BUDGET_KRW,
    _resolve_paths,
    load_and_replay,
)
from stockbot.learning.measurement.shadow_trade_summary import (
    entry_date,
    exit_reason_distribution,
    load_shadow_closed_trades,
    summarize_shadow_trades,
)


@dataclass(frozen=True)
class EntrySelectionReport:
    """real-path(선택층 적용) vs enter-at-open(선택층 無) 비교. ``gross_r_lift`` 이 1급 방향 지표."""

    dates: tuple[str, ...]           # 비교 대상 날짜(빈 튜플 = real-path 전 청산분·필터 없음)
    # real-path (봇이 실제 진입한 것 — 선택층 적용)
    real_n_closed: int
    real_win_rate: float | None
    real_avg_gross_r: float | None
    real_exit_reasons: dict[str, int]
    # enter-at-open baseline (전 후보 open 진입 — 선택층 無). 코호트 0건(NO_EVIDENCE)이면 통계 None.
    baseline_n_campaigns: int
    baseline_n_skipped: int
    baseline_win_rate: float | None
    baseline_mean_gross_r: float | None
    baseline_exit_reasons: dict[str, int]
    # 비교 (real - baseline · gross-R). 어느 한쪽 표본 0(None)이면 None(정직 — 날조 0 금지).
    gross_r_lift: float | None

    def to_dict(self) -> dict:
        return {
            "dates": list(self.dates),
            "real_path": {
                "n_closed": self.real_n_closed,
                "win_rate": self.real_win_rate,
                "avg_gross_r": self.real_avg_gross_r,
                "exit_reasons": dict(self.real_exit_reasons),
            },
            "enter_at_open_baseline": {
                "n_campaigns": self.baseline_n_campaigns,
                "n_skipped": self.baseline_n_skipped,
                "win_rate": self.baseline_win_rate,
                "mean_gross_r": self.baseline_mean_gross_r,
                "exit_reasons": dict(self.baseline_exit_reasons),
            },
            "gross_r_lift": self.gross_r_lift,
        }


def build_entry_selection_report(
    *,
    partition_dir: str | Path,
    candidate_paths: Sequence[str],
    now_iso: str,
    dates: Sequence[str] | None = None,
    forward_days: int = DEFAULT_FORWARD_DAYS,
    risk_budget_krw: float = DEFAULT_RISK_BUDGET_KRW,
    fetch_fn=None,
    history_provider=None,
    market: str = "KR",
) -> EntrySelectionReport:
    """real-path(선택층) vs enter-at-open(무선택) expectancy 를 조합한다.

    ``dates`` 지정 시 real-path 는 ``entry_date ∈ dates`` 로 필터(baseline candidate 파일과 정렬 —
    swing 은 진입≠스캔일 근사). ``None`` 이면 파티션 전 청산분. baseline 은 ``candidate_paths`` 전 후보.

    baseline forward 봉 소스는 **필수**다(DK-18 S8-c): 운영 경로 = ``history_provider``
    (=``ArchiveBarSource.history_fn`` · 로컬 아카이브), 오프라인 테스트 = ``fetch_fn`` 프레임 스텁.
    둘 다 없으면 ``load_and_replay`` → ``build_signal_paths`` 가 ``ValueError`` 로 즉시 실패한다
    (구 "기본=pykrx(MDC 로그인)" 서술은 그 암묵 기본값과 함께 삭제됐다)."""
    trades = load_shadow_closed_trades(partition_dir)
    if dates is not None:
        dset = set(dates)
        trades = [t for t in trades if entry_date(t) in dset]
    real = summarize_shadow_trades(trades)
    real_exit = exit_reason_distribution(trades)

    _inputs, base = load_and_replay(
        candidate_paths, now_iso=now_iso, forward_days=forward_days,
        risk_budget_krw=risk_budget_krw, fetch_fn=fetch_fn,
        history_provider=history_provider, market=market,
    )

    lift = (
        round(real.avg_gross_r - base.mean_gross_r, 4)
        if real.avg_gross_r is not None and base.mean_gross_r is not None else None
    )
    return EntrySelectionReport(
        dates=tuple(dates) if dates is not None else (),
        real_n_closed=real.n_closed,
        real_win_rate=real.win_rate,
        real_avg_gross_r=real.avg_gross_r,
        real_exit_reasons=real_exit,
        baseline_n_campaigns=base.n_campaigns,
        baseline_n_skipped=base.n_skipped,
        baseline_win_rate=base.win_rate,
        baseline_mean_gross_r=base.mean_gross_r,
        baseline_exit_reasons=dict(base.exit_reason_counts),
        gross_r_lift=lift,
    )


def _format(report: EntrySelectionReport) -> str:
    r_avg = "None" if report.real_avg_gross_r is None else f"{report.real_avg_gross_r:+.4f}"
    r_win = "None" if report.real_win_rate is None else f"{report.real_win_rate:.1%}"
    b_avg = ("None(코호트 0)" if report.baseline_mean_gross_r is None
             else f"{report.baseline_mean_gross_r:+.4f}")
    b_win = "None" if report.baseline_win_rate is None else f"{report.baseline_win_rate:.1%}"
    lift = "None(어느 한쪽 표본 0)" if report.gross_r_lift is None else f"{report.gross_r_lift:+.4f}"
    lines = [
        f"[entry-selection] dates={list(report.dates) or 'ALL'}",
        f"  real-path(선택층 적용) : n_closed={report.real_n_closed} win%={r_win} "
        f"gross_R={r_avg} exits={report.real_exit_reasons}",
        f"  enter-at-open(무선택) : n={report.baseline_n_campaigns} skip={report.baseline_n_skipped} "
        f"win%={b_win} gross_R={b_avg} "
        f"exits={report.baseline_exit_reasons}",
        f"  gross_R lift(real-baseline) = {lift}  "
        f"(>0 = 실 시스템이 naive enter-at-open 우위 · ⚠️선별 알파 ≠ · 스탑폭+open비대칭 confound 지배 "
        f"· n 작음=방향성만 — docstring 참조)",
    ]
    return "\n".join(lines)


def main(argv: Sequence[str] | None = None) -> int:
    from stockbot.app.runtime.run_mode import RunModeError, parse_mode, resolve_partition
    from stockbot.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR

    repo = Path(__file__).resolve().parents[3]
    ap = argparse.ArgumentParser(
        description="M-harness: real-path vs enter-at-open expectancy 비교 (PLAN Phase M·§11-12)")
    ap.add_argument("--dates", required=True,
                    help="쉼표구분 YYYY-MM-DD (baseline=KR_PREMARKET_<date>.json · real-path=entry_date 필터)")
    ap.add_argument("--bars-archive", required=True,
                    help="로컬 봉 아카이브(SQLite) — baseline forward 봉의 단일 소스(네트워크·로그인 0)")
    ap.add_argument("--mode", default="counterfactual", help="RunMode 파티션(기본 counterfactual=shadow)")
    ap.add_argument("--forward-days", type=int, default=DEFAULT_FORWARD_DAYS)
    ap.add_argument("--risk-budget", type=float, default=DEFAULT_RISK_BUDGET_KRW)
    ap.add_argument("--state-root", default=str(repo / DATA_STATE_DIR))
    ap.add_argument("--log-root", default=str(repo / DATA_LEDGER_DIR))
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)

    dates = [d.strip() for d in args.dates.split(",") if d.strip()]
    try:
        mode = parse_mode(args.mode)
    except RunModeError as exc:
        print(f"invalid --mode {args.mode!r}: {exc}", file=sys.stderr)
        return 2
    partition = resolve_partition(mode, state_root=args.state_root, log_root=args.log_root)

    # baseline 봉 소스 = 로컬 아카이브 하나(DK-18 S8-c) — history_fn seam 을 그대로 넘긴다.
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource

    archive = ArchiveBarSource(args.bars_archive)
    try:
        report = build_entry_selection_report(
            partition_dir=partition.log_dir,
            candidate_paths=_resolve_paths(dates),
            now_iso=datetime.now(UTC).isoformat(),
            dates=dates,
            forward_days=args.forward_days,
            risk_budget_krw=args.risk_budget,
            history_provider=archive.history_fn,
        )
    finally:
        archive.close()
    print(json.dumps(report.to_dict(), ensure_ascii=False, indent=2) if args.json else _format(report))
    return 0


if __name__ == "__main__":  # pragma: no cover
    raise SystemExit(main())
