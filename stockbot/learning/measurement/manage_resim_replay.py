"""manage-resim replay driver — 과거 KR_PREMARKET 코호트를 S0 ``resim_campaign`` 으로 대량 재시뮬.

설계 SSOT = ``flow_V2/manage/plan.md §11-6`` (S0 잔여 = replay 드라이버). ``manage_resim.py`` 의
``resim_campaign``(단일 캠페인)을 과거 N일 candidate 코호트로 구동하고 멀티-leg net-R 을 집계한다 —
S1(baseline 대량표본 측정)·S2(변형 비교)의 실행 하네스.

**SSOT 재사용(이원화 금지·§7-8③)**:
  - look-ahead 게이트 + forward OHLC 추출 = ``load_candidate_entries`` / ``build_signal_paths``(커밋·테스트됨).
  - 단일 캠페인 관리 재시뮬 = ``resim_campaign``(실 ``PositionManager.manage``·``Position`` 기하·D2 비용).
  - **신규 = 이 파일뿐**: candidate ``scenario_stop`` → ``initial_stop`` 매핑 + R-예산 qty 사이징 +
    코호트 집계 + 레버 ablation + CLI. 관리 판단·기하·비용은 한 줄도 재구현하지 않는다.

**qty 사이징**: net-R 은 ``initial_1r`` 로 정규화되므로 절대 예산은 상대비교에 무관하나, 부분청산·
불타기 수량이 정수라 예산이 너무 작으면 반올림이 거칠어진다 → 명목 R 예산(기본 100만원)으로 나눠
``qty = max(1, floor(risk_budget / per_share_risk))``. 실 사이저(1R 예산 고정)의 measure-판이다.

**정직(일봉 fidelity·plan §11-5)**: ``resim_campaign`` 의 한계를 상속(intrabar 순서 불명→adverse-first·
add=관측가 체결). ``scenario_stop`` 은 현 스캐너 산출(일봉 스케일·넓음 — 알려진 -22~43% 스탑 문제)이라
R 정규화가 넓어 forward 소진 전 미해결(open_marked) 비율이 높을 수 있다. 상대비교(baseline vs 변형)는
유효하나 절대 net-R 은 근사. verdict = ``self-reviewed, no cross-model``.
"""
from __future__ import annotations

import argparse
import json
import statistics
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass, replace
from dataclasses import fields as _dc_fields
from datetime import UTC, datetime

from stockbot.learning.backtest import SignalPath
from stockbot.learning.measurement.manage_resim import ResimBar, ResimResult, resim_campaign
from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
    build_signal_paths,
    load_candidate_entries,
)
from stockbot.markets.kr.cost_model import DEFAULT_KR_COST, KrCostModel
from stockbot.position.models import ManageParams
from stockbot.scenario.trade_plan import resolve_structure_stop_floor
from stockbot.shared.contracts.candidate_schema import (
    KeyLevels,
    parse_candidate_file,  # noqa: F401
)
from stockbot.shared.paths import candidates_dir
from stockbot.shared.quant.risk_sizer import DEFAULT_STOP_BUFFER_ATR, DEFAULT_STOP_MIN_ATR
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.strategies.strategy_spec import (
    resolve_strategy,
    select_primary_playbook,
)

_KL_FIELDS = frozenset(f.name for f in _dc_fields(KeyLevels))


def _execution_stop(c: dict, scenario_stop: float) -> float:
    """F2(2026-07-14 owner 검수): 표시 ``scenario_stop`` 대신 **실행 경로 stop 을 재현**한 initial_stop.

    실행(order_loop/observe_loop)은 ``resolve_stop_source_level``(단타=intraday_swing_low 우선·S-U2) →
    ``size_long`` structure buffer(floor - 0.4·ATR·min-floor entry-1·ATR)로 stop 을 놓는데, 하네스가
    scenario_stop(daily-scale·-22~43%)을 직독하면 eod_flatten 코호트를 오모델(F2). atr_at_scan(ATR stamp)·
    scenario_entry·playbook 이 있으면 structure branch 를 재현하고, 없거나 structure floor 부재(tier-ATR
    폴백 경로)면 scenario_stop 으로 정직 폴백(구파일 하위호환·재현 범위 밖 명시)."""
    atr = c.get("atr_at_scan")
    entry = c.get("scenario_entry")
    pbs = c.get("allowed_playbooks") or []
    kl = c.get("key_levels") or {}
    if not (isinstance(atr, (int, float)) and not isinstance(atr, bool) and atr > 0
            and isinstance(entry, (int, float)) and not isinstance(entry, bool) and entry > 0
            and pbs and isinstance(kl, dict)):
        return scenario_stop
    primary = select_primary_playbook(tuple(pbs), style=c.get("style"))
    spec = resolve_strategy(primary) if primary else None
    if spec is None:
        return scenario_stop
    # W2-5: 실행 경로(order/observe_loop·trade_plan)와 같은 floor SSOT — 돌파 셋업의 base_low 대체 구조
    # 를 여기서도 해석해야 돌파 코호트 재현이 실행 경로와 갈라지지 않는다(계획 진입 앵커·일봉 ATR 동일 입력).
    floor, _floor_source = resolve_structure_stop_floor(
        spec, KeyLevels(**{k: v for k, v in kl.items() if k in _KL_FIELDS}),
        entry_anchor=float(entry), daily_atr=float(atr),
    )
    if floor is None:
        return scenario_stop  # tier-ATR 폴백 경로 = structure 재현 범위 밖 → 표시값 유지(정직)
    stop = floor - DEFAULT_STOP_BUFFER_ATR * atr
    min_floor = entry - DEFAULT_STOP_MIN_ATR * atr
    if stop > min_floor:
        stop = min_floor
    return float(stop) if 0.0 < stop < entry else scenario_stop

# 명목 1R 예산(원) — qty 사이징 분모. net-R 정규화라 절대값은 상대비교 무관, 정수 반올림 완화용.
DEFAULT_RISK_BUDGET_KRW = 1_000_000.0
# manage-resim 은 홀드-through 동학(트레일·불타기·time-stop)을 봐야 해 reject-tracker 기본(5봉)보다 길게.
DEFAULT_FORWARD_DAYS = 20


@dataclass(frozen=True)
class CampaignInput:
    """한 재시뮬 캠페인의 입력(진입가·초기스탑·qty·forward 봉). ``resim_campaign`` 인자 그대로."""

    symbol: str
    entry_date: str
    entry_price: float
    initial_stop: float
    qty: int
    bars: tuple[ResimBar, ...]
    rank: int = 0
    tags: tuple[str, ...] = ()


# 코호트 판정 status: OK = 캠페인 >= 1 실측 · NO_EVIDENCE = 코호트 0건(측정 불가 — 통계 전부 None).
# 0건을 mean_net_r=0.0 등 실수 지표로 내면 "측정 불가"가 "무효 엣지 0R"로 둔갑해 COMPLETED 영수증과
# 대시보드에 그대로 실린다(SB-4 MAJOR — forward 미경과 코호트에서 100% 재현). 날조 금지.
STATUS_OK = "OK"
STATUS_NO_EVIDENCE = "NO_EVIDENCE"


@dataclass(frozen=True)
class ReplaySummary:
    """코호트 재시뮬 집계. ``mean_net_r`` 이 1급 비교 지표(baseline vs 변형).

    ``status``: ``OK``(n>=1) | ``NO_EVIDENCE``(n==0 — 이때 mean/median/win 통계는 전부 ``None``,
    0.0 위장 금지). 소비자는 통계를 읽기 전 status 또는 ``n_campaigns`` 를 먼저 판정한다.
    """

    n_campaigns: int
    n_skipped: int
    skip_reasons: dict[str, int]
    status: str
    mean_net_r: float | None
    median_net_r: float | None
    mean_gross_r: float | None
    win_rate: float | None
    total_pyramid_adds: int
    campaigns_with_add: int
    total_partials: int
    campaigns_with_partial: int
    mean_bars_held: float | None
    exit_reason_counts: dict[str, int]
    results: tuple[tuple[str, ResimResult], ...]  # (label, result) — 드릴다운·attribution

    def to_dict(self) -> dict:
        return {
            "status": self.status,
            "n_campaigns": self.n_campaigns,
            "n_skipped": self.n_skipped,
            "skip_reasons": dict(self.skip_reasons),
            "mean_net_r": self.mean_net_r,
            "median_net_r": self.median_net_r,
            "mean_gross_r": self.mean_gross_r,
            "win_rate": self.win_rate,
            "total_pyramid_adds": self.total_pyramid_adds,
            "campaigns_with_add": self.campaigns_with_add,
            "total_partials": self.total_partials,
            "campaigns_with_partial": self.campaigns_with_partial,
            "mean_bars_held": self.mean_bars_held,
            "exit_reason_counts": dict(self.exit_reason_counts),
        }


def extract_stop_map(candidate_path: str) -> dict[tuple[str, str], float]:
    """candidate 파일 → ``{(symbol, entry_date_yyyymmdd): scenario_stop}``.

    ``load_candidate_entries`` 는 stop 을 반환하지 않으므로(rank/tags 만) initial_stop 은 여기서 직접
    읽는다. ``scenario_stop`` 이 None(gap_reason)·비유한·비양수면 omit(honest — assemble 이 no_stop skip).
    ``entry_date`` = 파일 ``trading_date``(YYYYMMDD) — 심볼이 여러 날 등장해도 날짜별 stop 을 구분.
    """
    data = read_json_or_none(candidate_path)
    if not data:
        return {}
    trading_date = str(data.get("trading_date") or "").replace("-", "")
    if len(trading_date) != 8 or not trading_date.isdigit():
        return {}
    out: dict[tuple[str, str], float] = {}
    for c in data.get("candidates", []):
        if not isinstance(c, dict):
            continue
        sym = c.get("symbol")
        stop = c.get("scenario_stop")
        if not sym or not isinstance(stop, (int, float)) or isinstance(stop, bool):
            continue
        # F2: 표시 scenario_stop 대신 실행 경로 stop 재현(atr_at_scan 있을 때·구파일은 폴백).
        stop_f = _execution_stop(c, float(stop))
        if stop_f > 0 and stop_f == stop_f:  # finite & positive (NaN != NaN)
            out[(str(sym), trading_date)] = stop_f
    return out


def _path_to_bars(path: SignalPath) -> tuple[ResimBar, ...]:
    """``SignalPath``(highs/lows/closes/opens 동일 길이) → forward ``ResimBar`` tuple.

    ``opens`` 없으면 open=close 로 폴백(갭 판정 무력화 = 보수적으로 장중가 체결). bar 0 = 진입일
    (open = path.entry_price = 진입-일 시가)이라 ``resim_campaign`` 의 "forward_bars[0]=진입일" 규약과 정합.
    """
    n = len(path.closes)
    opens = path.opens if path.opens is not None else path.closes
    bars: list[ResimBar] = []
    for i in range(n):
        bars.append(ResimBar(open=float(opens[i]), high=float(path.highs[i]),
                             low=float(path.lows[i]), close=float(path.closes[i])))
    return tuple(bars)


def assemble_campaign_inputs(
    entries: Sequence,  # Sequence[CandidateEntry] — (symbol, entry_date, rank, tags)
    paths: dict[tuple[str, str], SignalPath],
    stop_map: dict[tuple[str, str], float],
    *,
    risk_budget_krw: float = DEFAULT_RISK_BUDGET_KRW,
    skip_reasons: dict[str, int] | None = None,
) -> list[CampaignInput]:
    """look-ahead-gated entries + forward paths + stop 맵 → 재시뮬 입력(honest-skip).

    skip 사유(모두 표면화): no_path(경로 미평가·완성게이트 탈락)·no_stop(scenario_stop 부재)·
    gap_below_stop(진입-일 시가가 스탑 이하 → per_share_risk<=0, 즉 진입 시점 이미 무효). 추측 채움 없음.
    """
    skips: Counter = Counter()
    out: list[CampaignInput] = []
    for e in entries:
        key = (e.symbol, e.entry_date)
        path = paths.get(key)
        if path is None:
            skips["no_path"] += 1
            continue
        stop = stop_map.get(key)
        if stop is None:
            skips["no_stop"] += 1
            continue
        entry_price = float(path.entry_price)
        per_share_risk = entry_price - stop
        if per_share_risk <= 0:
            skips["gap_below_stop"] += 1
            continue
        qty = max(1, int(risk_budget_krw / per_share_risk))
        out.append(CampaignInput(
            symbol=e.symbol, entry_date=e.entry_date, entry_price=entry_price,
            initial_stop=stop, qty=qty, bars=_path_to_bars(path),
            rank=getattr(e, "rank", 0), tags=tuple(getattr(e, "tags", ())),
        ))
    if skip_reasons is not None:
        skip_reasons.update(skips)
    return out


def run_manage_replay(
    inputs: Sequence[CampaignInput],
    *,
    params: ManageParams | None = None,
    cost: KrCostModel = DEFAULT_KR_COST,
    skip_reasons: dict[str, int] | None = None,
) -> ReplaySummary:
    """캠페인 입력 코호트를 ``resim_campaign`` 으로 구동 → 집계 ``ReplaySummary``. 순수·결정론."""
    results: list[tuple[str, ResimResult]] = []
    for ci in inputs:
        res = resim_campaign(
            ci.entry_price, ci.initial_stop, ci.qty, list(ci.bars),
            params=params, cost=cost,
            run_id=f"resim:{ci.symbol}@{ci.entry_date}", symbol=ci.symbol,
        )
        results.append((f"{ci.symbol}@{ci.entry_date}", res))

    n = len(results)
    reasons = dict(skip_reasons) if skip_reasons else {}
    n_skipped = sum(reasons.values())
    if n == 0:
        # 코호트 0건 = 측정 불가(NO_EVIDENCE). 통계를 0.0 으로 내면 "무효 엣지 0R"로 위장된다 — None.
        return ReplaySummary(
            n_campaigns=0, n_skipped=n_skipped, skip_reasons=reasons, status=STATUS_NO_EVIDENCE,
            mean_net_r=None, median_net_r=None, mean_gross_r=None, win_rate=None,
            total_pyramid_adds=0, campaigns_with_add=0, total_partials=0,
            campaigns_with_partial=0, mean_bars_held=None, exit_reason_counts={}, results=(),
        )
    net_rs = [r.net_r for _, r in results]
    return ReplaySummary(
        n_campaigns=n, n_skipped=n_skipped, skip_reasons=reasons, status=STATUS_OK,
        mean_net_r=statistics.fmean(net_rs),
        median_net_r=statistics.median(net_rs),
        mean_gross_r=statistics.fmean([r.gross_r for _, r in results]),
        win_rate=sum(1 for r in net_rs if r > 0) / n,
        total_pyramid_adds=sum(r.pyramid_adds for _, r in results),
        campaigns_with_add=sum(1 for _, r in results if r.pyramid_adds > 0),
        total_partials=sum(r.n_partials for _, r in results),
        campaigns_with_partial=sum(1 for _, r in results if r.n_partials > 0),
        mean_bars_held=statistics.fmean([r.bars_held for _, r in results]),
        exit_reason_counts=dict(Counter(r.exit_reason for _, r in results)),
        results=tuple(results),
    )


# ── 레버 ablation(S1) — 각 레버를 "도달불가 임계"로 꺼서 기여 분해 ────────────────────────
# __post_init__ 불변식(0<frac<=1 등)을 지키려 fraction 0 대신 임계를 도달불가로 밀어 무력화한다.
def lever_variants(base: ManageParams) -> dict[str, ManageParams]:
    """baseline + 레버별 off 변형(pyramid/TP사다리/giveback/trail). S1 기여 분해용."""
    return {
        "baseline": base,
        "pyramid_off": replace(base, pyramid_max_adds=0),
        "tp_ladder_off": replace(base, tp1_r=999.0, tp2_r=1000.0),      # TP 도달불가 → 순수 트레일 runner
        "giveback_off": replace(base, giveback_arm_r=999.0),            # giveback 미발화
        "trail_chandelier_off": replace(base, chandelier_mult=None),   # 순수 fixed-R 트레일
    }


def attribution_sweep(
    inputs: Sequence[CampaignInput],
    *,
    base_params: ManageParams | None = None,
    cost: KrCostModel = DEFAULT_KR_COST,
) -> dict[str, ReplaySummary]:
    """baseline + 각 레버 off 변형을 같은 코호트에 돌려 mean_net_r 기여를 분해."""
    base = base_params or ManageParams()
    return {
        name: run_manage_replay(inputs, params=p, cost=cost)
        for name, p in lever_variants(base).items()
    }


# ── 오케스트레이션 + CLI ──────────────────────────────────────────────────────
def load_and_replay(
    candidate_paths: Sequence[str],
    *,
    now_iso: str,
    forward_days: int = DEFAULT_FORWARD_DAYS,
    risk_budget_krw: float = DEFAULT_RISK_BUDGET_KRW,
    params: ManageParams | None = None,
    fetch_fn=None,
    history_provider=None,
    market: str = "KR",
) -> tuple[list[CampaignInput], ReplaySummary]:
    """candidate 파일 목록 → look-ahead-gated 코호트 재시뮬. (inputs, summary) 반환.

    inputs 를 반환해 caller 가 attribution_sweep 을 추가로 돌릴 수 있게 한다(코호트 1회 조립).

    봉 소스는 **필수**다(DK-18 S8-c 이후 ``build_signal_paths`` 가 fail-loud): 운영 경로는
    ``history_provider=ArchiveBarSource.history_fn``, 오프라인 테스트는 ``fetch_fn`` 프레임 스텁.
    둘 다 없으면 ``ValueError`` — 구 "인자 없으면 pykrx(MDC 로그인)" 암묵 기본값은 삭제됐다.
    """
    all_entries: list = []
    stop_map: dict[tuple[str, str], float] = {}
    for p in candidate_paths:
        all_entries.extend(load_candidate_entries(p, market=market))
        stop_map.update(extract_stop_map(p))
    build_stats: dict[str, int] = {}
    paths = build_signal_paths(
        all_entries, forward_days=forward_days, fetch_fn=fetch_fn,
        history_provider=history_provider,
        now_iso=now_iso, market=market, stats=build_stats,
    )
    skip_reasons: dict[str, int] = {}
    if build_stats.get("excluded_incomplete"):
        skip_reasons["forward_incomplete"] = build_stats["excluded_incomplete"]
    inputs = assemble_campaign_inputs(
        all_entries, paths, stop_map,
        risk_budget_krw=risk_budget_krw, skip_reasons=skip_reasons,
    )
    summary = run_manage_replay(inputs, params=params, skip_reasons=skip_reasons)
    return inputs, summary


def _resolve_paths(dates: Sequence[str]) -> list[str]:
    cdir = candidates_dir()
    return [str(cdir / f"KR_PREMARKET_{d}.json") for d in dates]


def main(argv: Sequence[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="manage-resim replay driver (S0 잔여·S1/S2 하네스)")
    ap.add_argument(
        "--bars-archive", required=True,
        help="로컬 봉 아카이브(SQLite) — forward 봉의 단일 소스(네트워크·로그인 0)",
    )
    ap.add_argument("--dates", help="쉼표구분 YYYY-MM-DD(KR_PREMARKET_<date>.json)")
    ap.add_argument("--all-premarket", action="store_true", help="candidates_dir 의 모든 KR_PREMARKET 파일")
    ap.add_argument("--forward-days", type=int, default=DEFAULT_FORWARD_DAYS)
    ap.add_argument("--risk-budget", type=float, default=DEFAULT_RISK_BUDGET_KRW)
    ap.add_argument("--attribution", action="store_true", help="레버 off ablation 스윕도 출력")
    ap.add_argument("--json", action="store_true", help="집계를 JSON 으로 출력")
    args = ap.parse_args(argv)

    if args.all_premarket:
        paths = sorted(str(p) for p in candidates_dir().glob("KR_PREMARKET_*.json"))
    elif args.dates:
        paths = _resolve_paths([d.strip() for d in args.dates.split(",") if d.strip()])
    else:
        ap.error("--dates 또는 --all-premarket 중 하나 필요")

    now_iso = datetime.now(UTC).isoformat()
    # 봉 소스 = 로컬 아카이브 하나(DK-18 S8-c). ``backtest_overfitting_runner.main`` 과 동일 패턴 —
    # history_fn seam 을 그대로 넘기고 소스 수명은 여기서 닫는다(재구현 0).
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource

    archive = ArchiveBarSource(args.bars_archive)
    try:
        inputs, summary = load_and_replay(
            paths, now_iso=now_iso, forward_days=args.forward_days,
            risk_budget_krw=args.risk_budget,
            history_provider=archive.history_fn,
        )
    finally:
        archive.close()

    if args.json:
        out = {"baseline": summary.to_dict()}
        if args.attribution:
            out["attribution"] = {k: v.to_dict() for k, v in attribution_sweep(inputs).items()}
        print(json.dumps(out, ensure_ascii=False, indent=2))
        return 0

    print(f"[manage-resim replay] {len(paths)} 파일 · forward={args.forward_days}봉 · "
          f"risk_budget={args.risk_budget:,.0f}원")
    print(f"  campaigns={summary.n_campaigns} skipped={summary.n_skipped} {summary.skip_reasons}")
    if summary.status == STATUS_NO_EVIDENCE:
        # 통계는 전부 None — 측정 불가를 그대로 말한다(0R 위장 금지).
        print("  status=NO_EVIDENCE — 코호트 0건(예: forward 미경과·no_stop). 통계 미산출.")
        print(f"  exit_reasons={summary.exit_reason_counts}")
        return 0
    print(f"  mean_net_R={summary.mean_net_r:+.4f} median={summary.median_net_r:+.4f} "
          f"gross_R={summary.mean_gross_r:+.4f} win%={summary.win_rate:.1%}")
    print(f"  pyramid_adds={summary.total_pyramid_adds}(in {summary.campaigns_with_add} camp) "
          f"partials={summary.total_partials}(in {summary.campaigns_with_partial}) "
          f"mean_bars_held={summary.mean_bars_held:.1f}")
    print(f"  exit_reasons={summary.exit_reason_counts}")
    if args.attribution:
        print("  ── 레버 ablation(off 시 mean_net_R Δ) ──")
        sweep = attribution_sweep(inputs)
        base = sweep["baseline"].mean_net_r
        for name, s in sweep.items():
            if name == "baseline":
                continue
            # inputs 가 동일하므로 status 도 동일(OK) — mean_net_r 은 실수. 방어적으로만 가드.
            if s.mean_net_r is None or base is None:
                print(f"    {name:22s} net_R=NO_EVIDENCE")
                continue
            print(f"    {name:22s} net_R={s.mean_net_r:+.4f}  Δvs_base={s.mean_net_r - base:+.4f}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
