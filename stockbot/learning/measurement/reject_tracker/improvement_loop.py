"""V3-native measurement-calibration CLOSED LOOP — the self-improvement engine (AB-0001 capstone).

V2 had a hypothesis→probation→auto-apply loop (``pipeline/hypothesis_engine.py`` +
``pipeline/paper_probation.py``, seeded by ``daily_retrospect._detect_defects``). The audit
(``docs/v2_migration/07_completeness_audit.md``) confirmed V3 has every MEASUREMENT piece but no
ORCHESTRATION tying them into a self-developing loop. This module is that orchestration, ADAPTED
to V3's substrate (not copied — V2 mutated env params; V3 measures candidate-SELECTION configs over
look-ahead-gated cohorts and PRODUCES EVIDENCE, never flips a weight).

The loop (over accumulated or replayed candidate cohorts):

  1. **Hypothesis proposal** (mirrors V2 defect→hypothesis, driven by V3's verdict). The "defect/edge
     signal" is ``tag_verdict``: tags it flags ``significant`` (FDR-controlled positive lift) are the
     edge candidates; we propose configs = per-significant-tag filters (``tag:<TAG>``), promising
     2-tag INTERSECTIONS of significant tags (``tag2:<A>+<B>``), plus top-K variants (``topk:<K>``)
     and the ``all`` baseline. The count is BOUNDED (``max_hypotheses``) so the multiple-testing
     surface does not explode — and note every extra config raises N in the DSR deflation (the runner
     deflates by the FULL searched config count — M5/MINOR-2: valued-only counting would condition
     the trial count on observed results = under-deflation; a degenerate all-flat config still
     counts as a trial), so over-proposing is self-penalizing, not free.

     pre-screening selection bias — RESOLVED via held-out (Codex MAJOR F2; was deferred, now fixed).
     The tag pre-filter (only ``significant`` tags become configs) is a SECOND selection that, if done
     on the SAME data the DSR then deflates, is unaccounted on top of the DSR's "best of N configs"
     correction. The CLI now runs HELD-OUT by default (``split_files_propose_measure``): the hypothesis
     SEED (tag_verdict ``significant``) is computed on an EARLIER propose window, and DSR/PBO are
     measured on DISJOINT, unseen later dates — the data that generates a hypothesis never tests it.
     A second guard remains: the multi-cohort persistence bar (step 3) over >= 2 disjoint MEASURE
     cohorts. Only when there are too few distinct dates to hold out does the CLI fall back to the
     pooled single-population mode, recording the F2 caveat honestly. So a promotion is a genuinely
     out-of-sample, selection-bias-controlled candidate (still owner-reviewed before any weight).

  2. **Measurement** — the EXISTING ``run_overfitting_analysis`` (NOT reimplemented) over each cohort
     → per-config Sharpe / DSR / PBO / purged-PBO / rank-IC.

  3. **Probation gate** (adapts V2's probation rigor; thresholds are frozen-dataclass params, no
     magic numbers). A config PROMOTES only if it clears a MULTI-EVIDENCE bar **on EACH of >= 2
     INDEPENDENT cohorts** (the V2 "probation" = out-of-sample persistence, not a one-shot fit):
       - DSR > ``dsr_promote`` (selection-bias-corrected, deflated by N trials), AND
       - purged-PBO <= ``pbo_promote`` (leak-safe overfit probability low), AND
       - per-config Sharpe > 0 (the config's own per-period edge is positive), AND
       - a positive ``tag_verdict`` lift for the tag(s) the config is built on (the independent
         forward-hit signal agrees), AND
       - the above hold on >= ``min_cohorts`` independently-windowed cohorts (genuinely
         out-of-sample: cohort 2's dates never appear in cohort 1).
     With small T most runs PROMOTE NOTHING — that is CORRECT (§G), not a bug; the record says so.

  4. **Promotion record** — surviving configs/tags + their per-cohort DSR/PBO/lift evidence + cohort
     dates → a JSON record under ``data/learning/improvement/`` (``paths.improvement_dir`` —
     gitignored, like ``verdict_reports``; 구 ``shared/improvement/`` 루트는 S7-W2 에서 폐지). This
     is the CALIBRATION INPUT: "these tags/configs have measured, out-of-sample,
     non-overfit edge → candidates for family-weight." It does NOT auto-assign family weights (that
     stays a deferred human/calibration decision per V3 ⑤). The loop PRODUCES the evidence.

  5. **CLI** — run over the last N replayed trading days (reuse ``historical_replay`` to build cohorts
     if no candidate files are passed) → emit the record. The LOCAL BAR ARCHIVE (``--bars-archive``)
     is the single primary source for snapshots, history and the trading-day calendar (KRX MDC 로그인
     경로는 DK-18 S8-c 에서 폐지); ``--kis-env-file`` opts into the shared account-less KIS quote
     fallback for the snapshot/history paths when the archive lacks a session.

GOVERNANCE — the record is a clean artifact a future aibrain cycle can read. It embeds an
``aibrain_trial_contract_hint`` mapping each promoted config to the aibrain trial-contract fields
(``scripts/aibrain/validate_state.py::_check_trial_contract`` requires trial_id / start /
sample_floor / success_metric / rollback_trigger). The loop does NOT write into aibrain state
(engine self-modification is forbidden) — it only proposes a contract a human/owner could freeze.

v3_discord-only (never imports v3_trader). No look-ahead: the loop consumes ``run_overfitting_analysis``
/ ``historical_replay`` / ``tag_verdict``, which are ALREADY look-ahead-gated — it adds NO new data
path that bypasses their gates.

CLI: ``python -m trade.learn.measurement.reject_tracker.improvement_loop --bars-archive <db>
[--candidates-file <f...>] [--last-n-days N] [--min-cohorts M] [--out <record.json>]``.
"""
from __future__ import annotations

import argparse
import math
import tempfile
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path

from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
    _DEFAULT_FORWARD_DAYS as _RUNNER_DEFAULT_FORWARD_DAYS,
)
from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
    CandidateEntry,
    OverfittingReport,
    StrategyConfig,
    build_signal_paths,
    load_candidate_entries,
    run_overfitting_analysis,
)
from stockbot.learning.measurement.reject_tracker.models import VerdictParams
from stockbot.learning.measurement.reject_tracker.tag_verdict import (
    TagReport,
    build_tag_report,
    load_candidate_tags,
    partition_by_forward_complete,
    run_tag_verdicts,
)
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.markets.kr.cost_model import DEFAULT_ROUND_TRIP_PCT
from stockbot.shared.paths import improvement_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

# 단일 출처: runner의 forward 지평 기본값을 그대로 사용(이중정의 드리프트 차단).
_DEFAULT_FORWARD_DAYS = _RUNNER_DEFAULT_FORWARD_DAYS
_DEFAULT_TOPK_GRID = (1, 3, 5)


# ─────────────────────────────────────────────────────────────────────────────
# 1. Hypothesis proposal (V2 defect→hypothesis intent, driven by V3's tag_verdict)
# ─────────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class HypothesisGrid:
    """The bounded set of candidate-selection configs to test, + provenance.

    ``configs`` is what we feed ``run_overfitting_analysis`` (the trial set = the N for DSR
    deflation). ``tag_lift`` / ``significant_tags`` carry forward the tag_verdict evidence so the
    probation gate can require the independent forward-hit signal to AGREE with the backtest.
    """

    configs: tuple[StrategyConfig, ...]
    significant_tags: tuple[str, ...]          # tags tag_verdict flagged significant + positive-lift
    tag_lift: dict[str, float]                 # tag -> tag_verdict lift (None lifts dropped)
    rationale: str

    def config_names(self) -> tuple[str, ...]:
        return tuple(c.name for c in self.configs)


def _significant_positive_tags(report: TagReport) -> list[tuple[str, float]]:
    """tag_verdict ``significant`` tags with a positive lift (>1.0), best-lift first.

    The "defect/edge" signal: a tag whose forward hit-rate over-performs the pooled baseline AND
    survives FDR (``significant``). We additionally require lift > 1.0 (over-, not under-performing)
    — an under-performer is an AVOID signal, surfaced separately, never proposed as a PROMOTE config.
    """
    out: list[tuple[str, float]] = []
    for t in report.per_tag:
        if t.significant and t.lift is not None and t.lift > 1.0:
            out.append((t.tag, t.lift))
    out.sort(key=lambda kv: kv[1], reverse=True)
    return out


def propose_hypotheses(
    tag_report: TagReport,
    *,
    max_hypotheses: int = 24,
    topk_grid: Sequence[int] = _DEFAULT_TOPK_GRID,
    max_pairs: int = 6,
) -> HypothesisGrid:
    """Build the BOUNDED trial set from tag_verdict's significant-positive-lift tags.

    Configs proposed (in priority order, truncated at ``max_hypotheses``):
      - ``all`` baseline + each ``topk:K`` (K in ``topk_grid``) — these are structural, always present
        so the multiple-testing benchmark has a non-tag reference.
      - one ``tag:<TAG>`` per significant-positive tag (best lift first).
      - ``tag2:<A>+<B>`` intersections of the top significant tags (best-lift pairs), capped at
        ``max_pairs`` — promising COMBINATIONS (V2's grid-search analogue), but bounded because each
        adds to N in the DSR deflation.

    Bounding rationale (§G + multiple-testing honesty): more configs = larger N = the runner deflates
    the best Sharpe harder, so an unbounded grid would mechanically suppress DSR. We cap so the trial
    set is meaningful, not a noise mine. If tag_verdict found NO significant tag, only the structural
    configs are proposed (the loop will almost certainly promote nothing — the honest small-evidence
    posture).
    """
    if max_hypotheses < 2:
        raise ValueError(f"max_hypotheses must be >= 2, got {max_hypotheses}")
    sig = _significant_positive_tags(tag_report)
    sig_tags = [t for t, _ in sig]
    tag_lift = dict(sig)

    configs: list[StrategyConfig] = [StrategyConfig("all")]
    seen = {"all"}
    for k in sorted({int(k) for k in topk_grid if int(k) >= 1}):
        name = f"topk:{k}"
        if name not in seen:
            configs.append(StrategyConfig(name))
            seen.add(name)

    # one config per significant tag (best lift first)
    for tag in sig_tags:
        name = f"tag:{tag}"
        if name not in seen and len(configs) < max_hypotheses:
            configs.append(StrategyConfig(name))
            seen.add(name)

    # 2-tag intersections of the top significant tags (best-lift pairs), bounded
    pairs_added = 0
    for i in range(len(sig_tags)):
        for j in range(i + 1, len(sig_tags)):
            if pairs_added >= max_pairs or len(configs) >= max_hypotheses:
                break
            a, b = sorted((sig_tags[i], sig_tags[j]))  # canonical order → stable name
            name = f"tag2:{a}+{b}"
            if name not in seen:
                configs.append(StrategyConfig(name))
                seen.add(name)
                pairs_added += 1
        if pairs_added >= max_pairs or len(configs) >= max_hypotheses:
            break

    rationale = (
        f"{len(sig_tags)} significant-positive tag(s) from tag_verdict "
        f"(FDR<={tag_report.fdr_level}); proposed {len(configs)} configs "
        f"({len([c for c in configs if c.name.startswith('tag:')])} single-tag, "
        f"{pairs_added} intersections, {len(topk_grid)} top-K) — bounded at {max_hypotheses}."
    )
    return HypothesisGrid(
        configs=tuple(configs),
        significant_tags=tuple(sig_tags),
        tag_lift=tag_lift,
        rationale=rationale,
    )


# ─────────────────────────────────────────────────────────────────────────────
# Cohort = an independent time-window of candidate entries (the out-of-sample unit)
# ─────────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class Cohort:
    """An independent measurement cohort: a disjoint set of entry_dates + its entries.

    Independence (the whole point of multi-cohort probation) = the date sets are DISJOINT, so a
    config surviving on >= 2 cohorts has out-of-sample persistence, not a one-window fit.
    """

    label: str
    dates: tuple[str, ...]                 # YYYYMMDD entry dates in this cohort (disjoint across cohorts)
    entries: tuple[CandidateEntry, ...]


def split_into_cohorts(
    entries: Sequence[CandidateEntry], *, n_cohorts: int, embargo_dates: int = 0
) -> list[Cohort]:
    """Partition entries into ``n_cohorts`` DISJOINT-DATE, time-ordered cohorts (out-of-sample units).

    Splits by the SORTED distinct entry_dates into ``n_cohorts`` contiguous date-blocks (so a whole
    trading day stays in ONE cohort — never split a day across cohorts, which would couple them via a
    shared market regime). Each cohort gets every entry whose date falls in its block. A cohort with
    no entries is dropped (returns fewer than ``n_cohorts``). Pure (no network).

    ``embargo_dates`` (deep-review 2026-06-10 MAJOR — cohort 경계 forward-label 겹침): 인접 cohort는
    날짜로는 disjoint지만 forward 윈도우(forward_days 세션)는 경계를 넘는다 — cohort A 마지막 진입의
    라벨 윈도우가 cohort B 첫 진입들의 윈도우와 겹쳐, 한 번의 시장 이벤트가 "독립" probation 두 코호트를
    동시에 통과시킬 수 있다. 첫 블록 이후 각 블록의 앞 ``embargo_dates``개 distinct 날짜를 DROP하면
    겹침이 사라진다(distinct entry date들은 강증가 세션이라 date-step ≥ session-step — 보수 방향).
    호출자는 ``forward_days - 1``을 넘긴다. 기본 0 = 종전 동작(fd=1이면 겹침 자체가 없음). 트레이드오프
    정직 명시: 날짜 드랍 = 표본 축소(small-T에서 cohort가 비어 떨어질 수 있음 — 독립성 > 표본).
    """
    if n_cohorts < 1:
        raise ValueError(f"n_cohorts must be >= 1, got {n_cohorts}")
    if embargo_dates < 0:
        raise ValueError(f"embargo_dates must be >= 0, got {embargo_dates}")
    distinct = sorted({e.entry_date for e in entries})
    if not distinct:
        return []
    n = min(n_cohorts, len(distinct))
    # contiguous date-blocks (balanced by date count)
    block = math.ceil(len(distinct) / n)
    cohorts: list[Cohort] = []
    for ci in range(n):
        block_dates = distinct[ci * block : (ci + 1) * block]
        if ci > 0 and embargo_dates:
            block_dates = block_dates[embargo_dates:]  # 경계 forward-겹침 제거(앞쪽 드랍)
        if not block_dates:
            continue
        ds = set(block_dates)
        c_entries = tuple(e for e in entries if e.entry_date in ds)
        if not c_entries:
            continue
        cohorts.append(
            Cohort(
                label=f"cohort{ci + 1}",
                dates=tuple(block_dates),
                entries=c_entries,
            )
        )
    return cohorts


# ─────────────────────────────────────────────────────────────────────────────
# 3. Probation gate (multi-evidence + multi-cohort out-of-sample persistence)
# ─────────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class ProbationThresholds:
    """Frozen promotion thresholds (no magic numbers — adapt V2 probation rigor).

    A config promotes only if it clears ALL of these on EACH of >= ``min_cohorts`` independent
    cohorts. Defaults are deliberately STRICT (the §G honesty default = promote nothing until the
    evidence is overwhelming and out-of-sample).
    """

    dsr_promote: float = 0.95       # DSR > this on a cohort = selection-bias-corrected significant
    pbo_promote: float = 0.20       # purged-PBO <= this = low overfit probability (leak-safe)
    min_sharpe: float = 0.0         # per-config per-period Sharpe must be > this (positive edge)
    min_lift: float = 1.0           # tag_verdict lift must be > this (forward signal agrees)
    min_cohorts: int = 2            # survive on >= this many INDEPENDENT cohorts (out-of-sample)
    min_obs_per_cohort: int = 4     # a cohort with fewer obs than this can't support DSR → no evidence

    def __post_init__(self) -> None:
        if not (0.0 < self.dsr_promote < 1.0):
            raise ValueError("dsr_promote must be in (0,1)")
        if not (0.0 <= self.pbo_promote <= 1.0):
            raise ValueError("pbo_promote must be in [0,1]")
        if self.min_cohorts < 2:
            raise ValueError("min_cohorts must be >= 2 (probation = out-of-sample persistence)")
        if self.min_obs_per_cohort < 4:
            raise ValueError("min_obs_per_cohort must be >= 4 (DSR needs >= 4 obs)")


@dataclass(frozen=True)
class CohortEvidence:
    """One config's measured evidence on ONE cohort (the per-cohort probation inputs)."""

    cohort_label: str
    cohort_dates: tuple[str, ...]
    n_obs: int
    sharpe: float | None
    dsr: float | None
    dsr_significant: bool
    purged_pbo: float | None             # the leak-safe PBO number (None if T too small to split)
    pbo: float | None                    # canonical (leaky) PBO, kept for transparency
    tag_lift: float | None               # tag_verdict lift for this config's tag (None=baseline/missing)
    clears: bool                         # did this cohort clear the bar?
    reasons: tuple[str, ...]             # why it did/didn't (audit trail)

    def to_dict(self) -> dict:
        return {
            "cohort_label": self.cohort_label,
            "cohort_dates": list(self.cohort_dates),
            "n_obs": self.n_obs,
            "sharpe": self.sharpe,
            "dsr": self.dsr,
            "dsr_significant": self.dsr_significant,
            "purged_pbo": self.purged_pbo,
            "pbo": self.pbo,
            "tag_lift": self.tag_lift,
            "clears": self.clears,
            "reasons": list(self.reasons),
        }


@dataclass(frozen=True)
class ConfigVerdict:
    """A config's promotion decision across all cohorts."""

    config_name: str
    promoted: bool
    n_cohorts_cleared: int
    n_cohorts_evaluated: int
    evidence: tuple[CohortEvidence, ...]
    summary: str

    def to_dict(self) -> dict:
        return {
            "config_name": self.config_name,
            "promoted": self.promoted,
            "n_cohorts_cleared": self.n_cohorts_cleared,
            "n_cohorts_evaluated": self.n_cohorts_evaluated,
            "evidence": [e.to_dict() for e in self.evidence],
            "summary": self.summary,
        }


def _config_for_name(name: str, report: OverfittingReport):
    for c in report.configs:
        if c.name == name:
            return c
    return None


def _lift_for_config(name: str, tag_lift: dict[str, float]) -> float | None:
    """tag_verdict lift relevant to a config. ``tag:<TAG>`` → that tag's lift. ``tag2:<A>+<B>`` → the
    MIN lift of its components (the weakest leg; an intersection is only as trustworthy as its weakest
    significant tag). ``all``/``topk:`` are structural (no tag) → None (the lift gate is skipped for
    them — they can still promote on DSR/PBO/Sharpe alone, which is the honest structural-edge case).
    """
    if name.startswith("tag2:"):
        legs = [t for t in name[5:].split("+") if t]
        lifts = [tag_lift[t] for t in legs if t in tag_lift]
        if not lifts or len(lifts) != len(legs):
            return None  # a leg without a measured lift → can't vouch for the intersection
        return min(lifts)
    if name.startswith("tag:"):
        return tag_lift.get(name[4:])
    return None  # all / topk → structural, lift gate skipped


def evaluate_cohort_for_config(
    config_name: str,
    report: OverfittingReport,
    tag_lift: dict[str, float],
    thresholds: ProbationThresholds,
) -> CohortEvidence:
    """Score ONE config on ONE cohort's OverfittingReport against the probation bar.

    A cohort clears only if it has enough obs (>= ``min_obs_per_cohort``) AND the config is the
    cohort's best config with DSR>bar (the DSR is computed ONLY for the best config by the runner —
    so a non-best config can never clear on DSR, which is the correct conservative behavior: DSR is a
    BEST-of-N statistic) AND purged-PBO<=bar AND Sharpe>0 AND (lift>bar OR structural config).
    """
    cfg_result = _config_for_name(config_name, report)
    reasons: list[str] = []
    purged = report.purged_pbo.get("pbo") if report.purged_pbo else None
    plain_pbo = report.pbo.get("pbo") if report.pbo else None
    lift = _lift_for_config(config_name, tag_lift)
    sharpe = cfg_result.sharpe if cfg_result is not None else None

    clears = True
    if report.n_obs < thresholds.min_obs_per_cohort:
        clears = False
        reasons.append(f"n_obs={report.n_obs} < min_obs_per_cohort={thresholds.min_obs_per_cohort}")

    # DSR is the BEST-config statistic: a config only earns the DSR pass if IT is the cohort's best
    # AND that DSR clears the bar. (Runner computes DSR for best_config only — same-basis honesty.)
    is_best = report.best_config == config_name
    dsr = report.deflated_sharpe_ratio if is_best else None
    if not is_best:
        clears = False
        reasons.append(f"not the cohort best_config (best={report.best_config!r}); DSR is best-of-N")
    elif dsr is None:
        clears = False
        reasons.append("DSR not computable (T too small / degenerate)")
    elif dsr <= thresholds.dsr_promote:
        clears = False
        reasons.append(f"DSR={dsr:.4f} <= dsr_promote={thresholds.dsr_promote}")

    if purged is None:
        clears = False
        reasons.append("purged_pbo not computable (T too small to split) — no leak-safe overfit evidence")
    elif purged > thresholds.pbo_promote:
        clears = False
        reasons.append(f"purged_pbo={purged:.4f} > pbo_promote={thresholds.pbo_promote}")

    if sharpe is None:
        clears = False
        reasons.append("per-config Sharpe None (degenerate column)")
    elif sharpe <= thresholds.min_sharpe:
        clears = False
        reasons.append(f"sharpe={sharpe:.4f} <= min_sharpe={thresholds.min_sharpe}")

    # lift gate applies only to tag-based configs (structural all/topk have no tag → skipped)
    if config_name.startswith(("tag:", "tag2:")):
        if lift is None:
            clears = False
            reasons.append("tag_verdict lift unavailable for this config's tag(s)")
        elif lift <= thresholds.min_lift:
            clears = False
            reasons.append(f"tag_lift={lift:.4f} <= min_lift={thresholds.min_lift}")

    if clears:
        reasons.append("CLEARS: DSR>bar, purged-PBO<=bar, Sharpe>0, lift agrees")

    return CohortEvidence(
        cohort_label=report.label,
        cohort_dates=report.candidate_dates,
        n_obs=report.n_obs,
        sharpe=sharpe,
        dsr=dsr,
        dsr_significant=report.dsr_significant and is_best,
        purged_pbo=purged,
        pbo=plain_pbo,
        tag_lift=lift,
        clears=clears,
        reasons=tuple(reasons),
    )


def adjudicate(
    grid: HypothesisGrid,
    cohort_reports: Sequence[OverfittingReport],
    thresholds: ProbationThresholds,
) -> list[ConfigVerdict]:
    """Decide each config's promotion across cohorts (PROMOTE iff cleared on >= min_cohorts).

    ``cohort_reports`` = one OverfittingReport per independent cohort (each run over the SAME trial
    set ``grid.configs``, so a config's identity is consistent across cohorts). A config promotes
    only if it clears the per-cohort bar on at least ``min_cohorts`` of them = genuine out-of-sample
    persistence (V2 probation intent).
    """
    verdicts: list[ConfigVerdict] = []
    for cfg in grid.configs:
        evidence = tuple(
            evaluate_cohort_for_config(cfg.name, rep, grid.tag_lift, thresholds)
            for rep in cohort_reports
        )
        n_cleared = sum(1 for e in evidence if e.clears)
        promoted = (
            len(cohort_reports) >= thresholds.min_cohorts
            and n_cleared >= thresholds.min_cohorts
        )
        if promoted:
            summary = (
                f"PROMOTED: cleared {n_cleared}/{len(evidence)} independent cohorts "
                f"(>= {thresholds.min_cohorts}) — out-of-sample, non-overfit edge candidate."
            )
        else:
            summary = (
                f"not promoted: cleared {n_cleared}/{len(evidence)} cohorts "
                f"(need >= {thresholds.min_cohorts} of >= {thresholds.min_cohorts})."
            )
        verdicts.append(
            ConfigVerdict(
                config_name=cfg.name,
                promoted=promoted,
                n_cohorts_cleared=n_cleared,
                n_cohorts_evaluated=len(evidence),
                evidence=evidence,
                summary=summary,
            )
        )
    return verdicts


# ─────────────────────────────────────────────────────────────────────────────
# 4. Promotion record (the calibration input + aibrain hint)
# ─────────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class PromotionRecord:
    """The loop's output artifact: promoted configs + evidence + small-T honesty + governance hint."""

    label: str
    generated_at_utc: str
    git_sha: str | None
    forward_days: int
    n_cohorts: int
    cohort_dates: tuple[tuple[str, ...], ...]
    thresholds: dict
    hypothesis_rationale: str
    n_configs_tested: int
    significant_tags: tuple[str, ...]      # the tag_verdict edge signal that seeded the grid
    promoted: tuple[ConfigVerdict, ...]    # configs that cleared (may be empty — that's honest)
    not_promoted: tuple[ConfigVerdict, ...]
    insufficient_evidence: bool            # True if nothing could promote (small T / <min_cohorts)
    note: str
    # selection-bias control (Codex F2): "held_out" = hypotheses seeded on a disjoint earlier window,
    # measured on unseen later dates (double-selection-bias eliminated). "pooled" = fallback (too few
    # dates to hold out) where the tag pre-screen and the DSR share one population → F2 caveat APPLIES.
    selection_mode: str = "held_out"
    f2_caveat_applies: bool = False        # True in pooled mode — a promotion here is NOT bias-controlled
    # Where the candidate cohort came from (SB-4 funnel honesty): "accumulated_files" = live-produced
    # candidate files passed in; "historical_replay_reduced_funnel" = files built by historical_replay,
    # whose funnel omits status/news/fundamentals/disclosure providers → those tag families are
    # definitionally absent, so any promotion here is evidence about the REDUCED funnel only.
    cohort_source: str = "accumulated_files"
    aibrain_trial_contract_hint: tuple[dict, ...] = field(default_factory=tuple)

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "generated_at_utc": self.generated_at_utc,
            "git_sha": self.git_sha,
            "forward_days": self.forward_days,
            "n_cohorts": self.n_cohorts,
            "cohort_dates": [list(d) for d in self.cohort_dates],
            "thresholds": self.thresholds,
            "hypothesis_rationale": self.hypothesis_rationale,
            "n_configs_tested": self.n_configs_tested,
            "significant_tags": list(self.significant_tags),
            "promoted": [v.to_dict() for v in self.promoted],
            "not_promoted": [v.to_dict() for v in self.not_promoted],
            "insufficient_evidence": self.insufficient_evidence,
            "selection_mode": self.selection_mode,
            "f2_caveat_applies": self.f2_caveat_applies,
            "cohort_source": self.cohort_source,
            "note": self.note,
            "aibrain_trial_contract_hint": list(self.aibrain_trial_contract_hint),
        }


_INSUFFICIENT_NOTE = (
    "INSUFFICIENT EVIDENCE: no config cleared the multi-cohort probation bar. With few accumulated "
    "trading days T is small, DSR/purged-PBO are wide/unstable, and out-of-sample persistence over "
    ">= min_cohorts independent windows cannot be established. Promoting nothing here is CORRECT "
    "(§G) — the loop accumulates daily and tightens; do NOT flip any family weight on this run."
)

_PROMOTED_NOTE = (
    "These configs/tags cleared DSR>bar AND purged-PBO<=bar AND Sharpe>0 AND a positive tag_verdict "
    "lift on >= min_cohorts INDEPENDENT cohorts (out-of-sample, non-overfit). They are CANDIDATES "
    "for family-weight — EVIDENCE, not an auto-applied weight. Family-weight assignment stays a "
    "deferred human/calibration decision (V3 ⑤); this loop never flips a weight."
)


def _aibrain_trial_hint(verdict: ConfigVerdict, *, cohort_dates: Sequence[Sequence[str]]) -> dict:
    """Map a promoted config to the aibrain trial-contract shape (a HINT, not a written contract).

    Mirrors the fields ``scripts/aibrain/validate_state.py::_check_trial_contract`` requires of a
    frozen trial (trial_id / start / sample_floor / success_metric / rollback_trigger). The loop does
    NOT write into aibrain state — a human/owner would freeze this contract before any loosen event.
    ``trial_id`` is a safe slug ([A-Za-z0-9._-]) so it would pass ``_TRIAL_ID_RE``.
    """
    slug = verdict.config_name.replace(":", "-").replace("+", "_AND_").replace(" ", "")
    first_date = min((d for ds in cohort_dates for d in ds), default="")
    n_obs_total = sum(e.n_obs for e in verdict.evidence)
    return {
        "trial_id": f"improve-{slug}",
        "start": utc_now_iso(),
        "sample_floor": max(n_obs_total, 30),  # don't loosen below the evidence we already have
        "success_metric": (
            "forward net-of-cost lift over baseline persists significant (DSR>0.95, purged-PBO<=0.20) "
            "across >= 2 independent cohorts on live-accumulated candidates"
        ),
        "rollback_trigger": (
            "lift drops below 1.0 OR purged-PBO rises above 0.20 on a subsequent cohort"
        ),
        "_note": f"first observed {first_date}; promote evidence in this record's 'promoted' entry",
    }


def build_promotion_record(
    label: str,
    grid: HypothesisGrid,
    cohorts: Sequence[Cohort],
    cohort_reports: Sequence[OverfittingReport],
    verdicts: Sequence[ConfigVerdict],
    thresholds: ProbationThresholds,
    *,
    forward_days: int,
    git_sha: str | None,
    selection_mode: str = "pooled",
    cohort_source: str = "accumulated_files",
) -> PromotionRecord:
    """Assemble the promotion record from the adjudicated verdicts (honest small-T posture).

    ``cohort_source`` ("accumulated_files" | "historical_replay_reduced_funnel") is PERSISTED
    (SB-4): a replay-built cohort ran a REDUCED funnel (no status/news/fundamentals/disclosure
    providers — those tag families definitionally absent), so its promotion evidence is about the
    reduced price/daily-structure funnel, not the full live strategy. The note says so explicitly.

    ``selection_mode`` ("held_out" | "pooled") is PERSISTED so a consumer can tell a bias-controlled
    promotion from a pooled one (Codex F2): in pooled mode the F2 caveat applies and the note says so.
    Defaults to the conservative ``"pooled"`` — ``"held_out"`` is a CLAIM of selection-bias control
    that only a caller which actually held the propose window out of the measure data can truthfully
    make (e.g. ``split_files_propose_measure`` after its disjointness check). It is never granted by
    default (Codex audit-2 #5: an unearned "held_out" would mislabel a pooled promotion as bias-controlled).
    """
    if selection_mode not in ("held_out", "pooled"):
        # Fail loud: anything not exactly "pooled" would otherwise be treated as bias-controlled
        # ("held_out") by the `pooled = selection_mode == "pooled"` test below — a typo must not
        # silently claim selection-bias control (Codex audit-2 #5).
        raise ValueError(f"selection_mode must be 'held_out' or 'pooled', got {selection_mode!r}")
    if cohort_source not in ("accumulated_files", "historical_replay_reduced_funnel"):
        # Same fail-loud posture: a typo must not silently claim the cohort was live-accumulated.
        raise ValueError(
            "cohort_source must be 'accumulated_files' or 'historical_replay_reduced_funnel', "
            f"got {cohort_source!r}"
        )
    promoted = tuple(v for v in verdicts if v.promoted)
    not_promoted = tuple(v for v in verdicts if not v.promoted)
    # insufficient = we couldn't even run the multi-cohort test (fewer than min_cohorts cohorts), OR
    # nothing promoted. The note distinguishes "no evidence possible" from "tested, nothing cleared".
    too_few_cohorts = len(cohort_reports) < thresholds.min_cohorts
    insufficient = too_few_cohorts or not promoted
    if too_few_cohorts:
        note = (
            f"INSUFFICIENT: only {len(cohort_reports)} cohort(s) with usable signals (< min_cohorts="
            f"{thresholds.min_cohorts}); out-of-sample persistence cannot be tested. " + _INSUFFICIENT_NOTE
        )
    elif not promoted:
        note = _INSUFFICIENT_NOTE
    else:
        note = _PROMOTED_NOTE
    pooled = selection_mode == "pooled"
    if pooled:
        note = (
            "⚠️ POOLED selection mode (too few distinct dates to hold out): the tag pre-screen and "
            "the DSR share ONE population → F2 selection-bias is NOT controlled; treat any promotion "
            "as a WEAK candidate (not out-of-sample bias-controlled). " + note
        )
    if cohort_source == "historical_replay_reduced_funnel":
        note = (
            "⚠️ REPLAY COHORT — REDUCED FUNNEL: candidates were built by historical_replay, which "
            "runs the scanner with ONLY daily bars (no status/news/fundamentals/disclosure "
            "providers → 수급·공시·펀더·뉴스 계열 태그는 정의상 0건). Promotion evidence here is "
            "about the reduced price/daily-structure funnel, NOT the full live strategy funnel. "
            + note
        )
    cohort_dates_all = [list(c.dates) for c in cohorts]
    hints = tuple(
        _aibrain_trial_hint(v, cohort_dates=cohort_dates_all) for v in promoted
    )
    return PromotionRecord(
        label=label,
        generated_at_utc=utc_now_iso(),
        git_sha=git_sha,
        forward_days=forward_days,
        n_cohorts=len(cohort_reports),
        cohort_dates=tuple(tuple(c.dates) for c in cohorts),
        thresholds={
            "dsr_promote": thresholds.dsr_promote,
            "pbo_promote": thresholds.pbo_promote,
            "min_sharpe": thresholds.min_sharpe,
            "min_lift": thresholds.min_lift,
            "min_cohorts": thresholds.min_cohorts,
            "min_obs_per_cohort": thresholds.min_obs_per_cohort,
        },
        hypothesis_rationale=grid.rationale,
        n_configs_tested=len(grid.configs),
        significant_tags=grid.significant_tags,
        promoted=promoted,
        not_promoted=not_promoted,
        insufficient_evidence=insufficient,
        selection_mode=selection_mode,
        f2_caveat_applies=pooled,
        cohort_source=cohort_source,
        note=note,
        aibrain_trial_contract_hint=hints,
    )


# ─────────────────────────────────────────────────────────────────────────────
# Loop orchestration (pure given entries + a tag_report + a measure fn)
# ─────────────────────────────────────────────────────────────────────────────
def run_improvement_loop(
    entries: Sequence[CandidateEntry],
    tag_report: TagReport,
    *,
    forward_days: int = _DEFAULT_FORWARD_DAYS,
    thresholds: ProbationThresholds | None = None,
    max_hypotheses: int = 24,
    label: str = "KR_improvement_loop",
    git_sha: str | None = None,
    fetch_fn=None,
    history_provider=None,
    selection_mode: str = "pooled",
    cohort_source: str = "accumulated_files",
    now_iso: str | None = None,
) -> PromotionRecord:
    """Pure core: entries + tag_verdict report → promotion record (network only via ``fetch_fn``).

    ``selection_mode`` defaults to the conservative ``"pooled"`` (F2 caveat applies). This core cannot
    itself verify that the ``tag_report`` was built on data DISJOINT from ``entries``, so it never
    claims ``"held_out"`` by default — a caller that genuinely held the propose window out (e.g.
    ``split_files_propose_measure``) passes ``selection_mode="held_out"`` explicitly (Codex audit-2 #5).

    Steps: propose hypotheses from the tag report → split entries into independent cohorts → run the
    EXISTING ``run_overfitting_analysis`` per cohort over the SAME trial set → adjudicate multi-cohort
    probation → build the record. ``fetch_fn`` is the KRX history fetcher injected straight into
    ``build_signal_paths`` (None = live; a stub = offline test). The look-ahead gate lives entirely
    in ``build_signal_paths`` / ``run_overfitting_analysis`` — this orchestration adds none.
    """
    thresholds = thresholds or ProbationThresholds()
    grid = propose_hypotheses(tag_report, max_hypotheses=max_hypotheses)
    # 경계 엠바고 = forward_days - 1 (인접 cohort 라벨 윈도우 겹침 제거 — 독립 probation 보장)
    cohorts = split_into_cohorts(
        entries, n_cohorts=thresholds.min_cohorts, embargo_dates=max(0, forward_days - 1)
    )

    # Forward-completeness clock (deep-review 2026-06-10 MAJOR): the MEASUREMENT side now rides the
    # same session-close gate the tag side already had (partition_by_forward_complete) — a not-yet-
    # elapsed horizon must not enter the DSR/PBO matrix as a premature VERTICAL. None → wall clock
    # (live default); tests pass an explicit now to stay clock-independent.
    resolved_now_iso = now_iso or utc_now_iso()

    cohort_reports: list[OverfittingReport] = []
    used_cohorts: list[Cohort] = []
    for cohort in cohorts:
        path_stats: dict[str, int] = {}
        paths = build_signal_paths(
            cohort.entries,
            forward_days=forward_days,
            fetch_fn=fetch_fn,
            history_provider=history_provider,
            now_iso=resolved_now_iso, stats=path_stats,
        )
        if not paths:
            log.warning(
                "improvement_loop: cohort %s has no signal paths (no forward bars; "
                "%d incomplete-horizon excluded) — skipped",
                cohort.label, path_stats.get("excluded_incomplete", 0),
            )
            continue
        report = run_overfitting_analysis(
            cohort.entries,
            grid.configs,
            paths,
            forward_days=forward_days,
            label=cohort.label,  # so each report self-identifies its cohort
            excluded_incomplete_count=path_stats.get("excluded_incomplete", 0),
        )
        cohort_reports.append(report)
        used_cohorts.append(cohort)

    verdicts = adjudicate(grid, cohort_reports, thresholds)
    return build_promotion_record(
        label,
        grid,
        used_cohorts,
        cohort_reports,
        verdicts,
        thresholds,
        forward_days=forward_days,
        git_sha=git_sha,
        selection_mode=selection_mode,
        cohort_source=cohort_source,
    )


def strict_gated_files(candidate_files: Sequence[str], market: str) -> list[str]:
    """The candidate files that pass the BACKTEST loader's STRICTER look-ahead gate.

    ``load_candidate_entries`` (backtest) enforces BOTH premarket-time AND ``scan_kst_date ==
    trading_date`` (same-day basis); ``load_candidate_tags`` (tag_verdict) enforces only premarket
    time. If the tag_report (the edge SIGNAL) were built over a LOOSER population than the backtest
    MEASUREMENT, a file premarket-created several days before its trading_date would seed a tag's lift
    but be absent from the cohort that measures it — two different populations, and the looser one can
    carry a post-creation entry anchor (Codex MAJOR). We therefore intersect: the loop derives BOTH
    the edge signal and the measurement from the files that clear the STRICTER gate, so they share one
    look-ahead-safe population. A file with no strict-gated entry is dropped from both.
    """
    return [p for p in candidate_files if load_candidate_entries(p, market)]


def _tag_report_from_files(
    candidate_files: Sequence[str],
    market: str,
    now_iso: str,
    *,
    snapshot_provider,
) -> TagReport:
    """Build the tag_verdict report (the edge signal) over the STRICT-gated file population.

    Same net-of-cost, forward-complete path tag_verdict's own ``main`` runs, but restricted to the
    files that also pass the backtest loader's date-equality gate (so signal and measurement share one
    look-ahead-safe population). ``snapshot_provider`` is REQUIRED (live = the archive forward
    source): the edge SIGNAL and the DSR MEASUREMENT must read the same bars, so an optional/None
    source would let the two halves silently diverge (DK-18 S8-c — 소스 이원화 금지).
    """
    records = []
    for path in candidate_files:
        records.extend(load_candidate_tags(path, market))
    complete, incomplete = partition_by_forward_complete(records, now_iso, market)
    pairs = run_tag_verdicts(
        complete,
        VerdictParams(round_trip_cost_pct=DEFAULT_ROUND_TRIP_PCT),
        snapshot_provider=snapshot_provider,
    )
    return build_tag_report(
        f"{market}_tag_verdict", pairs, excluded_incomplete=len(incomplete)
    )


def _entries_from_files(candidate_files: Sequence[str], market: str) -> list[CandidateEntry]:
    entries: list[CandidateEntry] = []
    for path in candidate_files:
        entries.extend(load_candidate_entries(path, market))
    return entries


def _file_trading_date(path: str, market: str) -> str | None:
    """The strict-gated file's trading_date (all its entries share it); None if no gated entry."""
    ents = load_candidate_entries(path, market)
    return ents[0].entry_date if ents else None


def split_files_propose_measure(
    gated_files: Sequence[str], market: str, *, min_measure_dates: int
) -> tuple[list[str] | None, list[str] | None]:
    """F2 FIX (held-out): partition strict-gated files by trading_date into a PROPOSE window (the
    EARLIEST dates, used ONLY to generate hypotheses from tag_verdict) and a DISJOINT MEASURE window
    (the latest ``>= min_measure_dates`` dates, used for the DSR/PBO measurement).

    The data that GENERATES a hypothesis must not be the data that TESTS it (López de Prado held-out).
    Proposing tags on the SAME pool the DSR then deflates is a second, unaccounted selection on top of
    the DSR's N-deflation (the documented F2 limit). Held-out eliminates it: a tag's lift on the
    propose window is the SEED; whether it survives is decided on entirely unseen measure dates.

    Returns ``(propose_files, measure_files)``, or ``(None, None)`` when there are too few DISTINCT
    trading dates to carve out a non-empty propose window AND ``min_measure_dates`` measure dates
    (caller falls back to the pooled mode, recording the F2 caveat honestly).
    """
    by_date: dict[str, list[str]] = {}
    for f in gated_files:
        d = _file_trading_date(f, market)
        if d is not None:
            by_date.setdefault(d, []).append(f)
    dates = sorted(by_date)
    # need at least 1 propose date + min_measure_dates measure dates (disjoint).
    if len(dates) < 1 + min_measure_dates:
        return None, None
    # reserve the LATEST min_measure_dates for measurement; propose = the earlier remainder (>= 1).
    n_propose = len(dates) - min_measure_dates
    propose_dates = dates[:n_propose]
    measure_dates = dates[n_propose:]
    propose_files = [f for d in propose_dates for f in by_date[d]]
    measure_files = [f for d in measure_dates for f in by_date[d]]
    return propose_files, measure_files


# ─────────────────────────────────────────────────────────────────────────────
# 5. CLI
# ─────────────────────────────────────────────────────────────────────────────
def _default_out_path() -> Path:
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%SZ")
    return improvement_dir() / f"promotion_record_{stamp}.json"


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="V3-native prior-calibration loop: propose candidate-selection "
        "hypotheses from tag_verdict, measure them with the DSR/PBO overfitting runner over "
        "independent cohorts, and emit a promotion record (calibration evidence for prior-first tuning)."
    )
    p.add_argument(
        "--bars-archive", required=True,
        help="로컬 봉 아카이브(SQLite) — 스냅샷·일봉·거래일 캘린더의 단일 소스(네트워크·로그인 0)",
    )
    p.add_argument(
        "--kis-env-file",
        default=None,
        help="아카이브 forward 실패(as-of 이후·수집 결손) 시 KIS quote-only 폴백용 trader env. "
             "미지정=아카이브 단독",
    )
    p.add_argument("--market", default="KR")
    p.add_argument(
        "--candidates-file", nargs="+", default=None,
        help="accepted candidate JSON(s). If omitted, replay the last N trading days "
        "(--last-n-days) via historical_replay to build the cohort.",
    )
    p.add_argument(
        "--last-n-days", type=int, default=20,
        help="when --candidates-file is omitted: replay this many past trading days (default 20)",
    )
    p.add_argument("--end-date", default=None, help="YYYYMMDD; last replay date (default today KST)")
    p.add_argument("--forward-days", type=int, default=_DEFAULT_FORWARD_DAYS)
    p.add_argument("--min-cohorts", type=int, default=2, help="independent cohorts to require (>=2)")
    p.add_argument("--max-hypotheses", type=int, default=24)
    p.add_argument("--git-sha", default=None, help="record this cohort's git_sha provenance")
    p.add_argument(
        "--out", default=None,
        help="promotion record JSON (atomic). default=data/learning/improvement/ (paths.improvement_dir)",
    )
    p.add_argument("--log-json", action="store_true")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)

    from stockbot.learning.measurement.archive_bar_source import (
        ArchiveBarSource,
        ArchiveEmptyError,
    )
    from stockbot.learning.measurement.reject_tracker.verdict_runner import (
        ArchiveForwardSource,
        build_forward_source,
    )

    archive = ArchiveBarSource(args.bars_archive)
    try:
        bars_provenance = archive.provenance()
    except ArchiveEmptyError as exc:
        log.error("archive unusable: %s", exc)
        archive.close()
        return 1
    log.info("bars source = archive", extra=bars_provenance)
    # 스냅샷·history 는 한 소스 객체(같은 DB 핸들)를 공유한다 — tag 신호와 DSR 측정이 서로 다른
    # 데이터에서 나오면 held-out 논증 자체가 무의미해진다(§③ 소스 이원화 금지).
    forward_source = build_forward_source(
        archive_source=ArchiveForwardSource(archive),
        kis_env_file=args.kis_env_file,
        today_yyyymmdd=datetime.now(KST).strftime("%Y%m%d"),
    )

    try:
        candidate_files: list[str]
        if args.candidates_file:
            candidate_files = list(args.candidates_file)
            cohort_source = "accumulated_files"
        else:
            # No files passed → reuse historical_replay to BUILD a cohort of look-ahead-gated files.
            from stockbot.learning.measurement.historical_replay import (
                last_n_trading_dates,
                replay_dates,
            )

            end = args.end_date or datetime.now(UTC).astimezone().strftime("%Y%m%d")
            # 거래일 캘린더도 아카이브(index_bars U001)에서 온다 — 봉만 로컬이고 캘린더만 네트워크인
            # 반쪽 오프라인을 만들지 않는다.
            dates = last_n_trading_dates(
                args.last_n_days, end, calendar_fn=archive.calendar_fn
            )
            if not dates:
                log.error("no past trading dates resolved for last %d on/before %s", args.last_n_days, end)
                return 1
            replay_dir = Path(tempfile.mkdtemp(prefix="improve_replay_"))
            log.info("improvement_loop: replaying %d dates into %s", len(dates), replay_dir)
            summary = replay_dates(dates, replay_dir, market=args.market, **archive.seams())
            candidate_files = [str(p) for p in summary.candidate_files]
            # SB-4 funnel honesty: replay runs a REDUCED funnel (daily bars only) — stamp the record.
            cohort_source = "historical_replay_reduced_funnel"
            if not candidate_files:
                log.error("historical_replay produced no candidate files — nothing to measure")
                return 1

        # Intersect to the STRICT-gated population so the edge signal (tag_report) and the measurement
        # (entries) share ONE look-ahead-safe set of files (Codex MAJOR — tag loader's gate is looser).
        gated_files = strict_gated_files(candidate_files, args.market)
        if not gated_files:
            log.error("no candidate file passes the backtest look-ahead gate — nothing to measure")
            return 1
        if len(gated_files) < len(candidate_files):
            log.warning(
                "dropped %d candidate file(s) failing the strict date-equality gate (edge signal and "
                "measurement share one population)", len(candidate_files) - len(gated_files),
            )
        now_iso = utc_now_iso()
        thresholds = ProbationThresholds(min_cohorts=max(2, args.min_cohorts))

        # F2 FIX (held-out propose/measure): build the hypothesis SEED (tag_verdict) on an EARLIER
        # propose window and MEASURE DSR/PBO on disjoint, unseen later dates — so the tag pre-screen is
        # not a second selection on the same data the DSR deflates. Falls back to the pooled mode (single
        # population, F2 caveat recorded) only when there are too few distinct dates to hold out.
        propose_files, measure_files = split_files_propose_measure(
            gated_files, args.market, min_measure_dates=thresholds.min_cohorts
        )
        if propose_files is not None and measure_files is not None:
            tag_report = _tag_report_from_files(
                propose_files,
                args.market,
                now_iso,
                snapshot_provider=forward_source.get_snapshot,
            )
            entries = _entries_from_files(measure_files, args.market)
            selection_mode = "held_out"
            log.info(
                "improvement_loop: HELD-OUT mode — propose on %d earlier file(s), measure on %d "
                "disjoint later file(s) (F2 double-selection-bias eliminated)",
                len(propose_files), len(measure_files),
            )
        else:
            tag_report = _tag_report_from_files(
                gated_files,
                args.market,
                now_iso,
                snapshot_provider=forward_source.get_snapshot,
            )
            entries = _entries_from_files(gated_files, args.market)
            selection_mode = "pooled"
            log.warning(
                "improvement_loop: POOLED fallback — too few distinct trading dates for a held-out "
                "propose/measure split; tag pre-screen and DSR share one population (F2 caveat applies)",
            )
        if not entries:
            log.error("no look-ahead-gated candidate entries loaded — nothing to measure")
            return 1
        record = run_improvement_loop(
            entries,
            tag_report,
            forward_days=args.forward_days,
            thresholds=thresholds,
            max_hypotheses=args.max_hypotheses,
            label=f"{args.market}_improvement_loop",
            git_sha=args.git_sha,
            selection_mode=selection_mode,
            cohort_source=cohort_source,
            now_iso=now_iso,  # same clock as the tag-side completeness gate (single convention)
            history_provider=forward_source.get_daily_history,
        )

        out = record.to_dict()
        out["bars_provenance"] = bars_provenance  # 데이터 출처·as-of·가격기준 각인(정직성)
        out_path = Path(args.out) if args.out else _default_out_path()
        write_json(out_path, out)
        log.info(
            "promotion_record_written",
            extra={
                "path": str(out_path),
                "n_cohorts": record.n_cohorts,
                "n_configs": record.n_configs_tested,
                "promoted": len(record.promoted),
                "insufficient_evidence": record.insufficient_evidence,
            },
        )
        # surface the headline honestly to stdout
        if record.insufficient_evidence:
            print(f"[improvement_loop] INSUFFICIENT EVIDENCE — promoted 0 config(s). {record.note}")
        else:
            names = ", ".join(v.config_name for v in record.promoted)
            print(f"[improvement_loop] promoted {len(record.promoted)} config(s): {names}")
        return 0
    finally:
        archive.close()


if __name__ == "__main__":
    raise SystemExit(main())
