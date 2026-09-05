"""US candidate file writer v1 — thin assembly onto the SHARED candidate.v1 contract (U3).

The KR writer (trade/observe/orchestration/candidate_writer.py) is FORBIDDEN territory for
us_trade (layer boundary) and is coupled to KR-only stages (thesis store, level map). This
module re-assembles only the shared pieces: ``candidate_schema`` + ``atomic_json`` +
``provenance``, and inherits the KR writer's two hard disciplines verbatim:

  1. filename ``{market}_{scan_mode}_{trading_date}.json`` (consumer convention), and
  2. WRITE-TIME SELF-VALIDATION: the payload round-trips through ``parse_candidate_file``
     before touching disk — a schema-invalid file is a writer/engine bug and must fail
     loud, never be written quietly.

Currency discipline: ``market_cap_krw`` is NEVER stamped (a USD value in a KRW-named field is
silent semantic corruption — research §5-E). The USD cap goes in the currency-EXPLICIT
``market_cap_usd`` field (U3c / P-U3-3 resolved — additive, omitted when absent so KR files stay
byte-identical). ``allowed_playbooks``/``activation_required`` stay empty — U3 makes watch
candidates only; the US entry-strategy seeds are U4's contract.

Candidate grade (S11-g): the deterministic A/B/C grade + axis coverage + the FROZEN measurement
contract is stamped per row when the caller supplies one. Same shared contract as KR
(``CandidateGrade``), so ONE forward settler measures both markets — without it the US settler had
zero observations forever. Grade computation lives in the kernel (``trade.shared.quant.
candidate_grade``); this writer only carries the value.

Funnel evidence (DK-4 2b): an optional ``scan_run_evidence`` block is stamped with the SAME shared
contract the KR writer uses (``ScanRunEvidence``) — same keys, same validation, so one desk strip
renders both markets. The KR writer's two evidence disciplines are inherited verbatim: the
evidence run_id must equal the file run_id (identity, never a second lineage), and the written
item count is the authority for ``candidate_count`` (the file content, not the caller's estimate).
"""
from __future__ import annotations

import logging
from dataclasses import dataclass, replace
from datetime import datetime, timedelta
from pathlib import Path

from trade.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateGrade,
    CandidateItem,
    CandidateSchemaError,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
    Provenance,
    parse_candidate_file,
)
from trade.shared.contracts.instrument_evidence import CandidateEvidence, ScanRunEvidence
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import ET
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.provenance import current_git_sha, hostname, new_run_id
from trade.shared.utils.time_utils import utc_now_iso

from us_trade.observe.us_scout import UsScoutResult

logger = logging.getLogger(__name__)

_GENERATOR = "us_trade.observe.us_scan"
# Scan profile identity stamped into BOTH the file and its scan_run_evidence — one literal so the
# two can never drift (the desk correlates a funnel strip with the file by this tag + run_id).
US_SCAN_PROFILE = "us_scan_v1"


class UsCandidateWriterError(RuntimeError):
    """A schema-invalid US candidate payload (writer/engine bug — fail loud)."""


@dataclass(frozen=True)
class UsCandidateInput:
    """One scored symbol + its observation metadata, ready for contract assembly."""

    result: UsScoutResult
    capture_price: float
    capture_volume: int
    bar_revision: str
    prior_close: float | None = None      # current session's completed prior close
    prior_high: float | None = None       # last completed session's high
    prior_low: float | None = None
    swing_support: float | None = None    # completed daily bars' nearest confirmed swing low
    atr_at_scan: float | None = None      # completed-session Wilder ATR14
    resistance_52w: float | None = None   # 252-session high (when history suffices)
    vwap: float | None = None             # completed regular-minute close-volume VWAP
    orb_high: float | None = None         # completed first 5 regular minutes
    orb_low: float | None = None
    orb_high_15m: float | None = None
    orb_low_15m: float | None = None
    origin: str = "US_EOD_SCAN"
    feature_revision: str = "us_eod_reliability_v2"
    missing_capabilities: tuple[str, ...] = (
        "premarket_bars",
        "opening_price",
        "time_adjusted_volume",
    )
    market_cap_usd: float | None = None   # NASDAQ-screener market cap (U3c/P-U3-3) — None when
    #                                       the sector provider is absent/blank for this symbol
    sector: str | None = None             # NASDAQ-screener sector label verbatim — None when the
    #                                       provider is absent or the cell is blank (never "UNKNOWN")
    # 결정론 등급 A/B/C + 축 커버리지 + 동결 판정 계약(S11-g). 산출 SSOT = 커널
    # ``trade.shared.quant.candidate_grade``(us_scan 이 US 어휘를 주입해 부른다) — 이 writer 는
    # 재계산하지 않고 그대로 스탬프한다. None = 등급 미산출(구 호출자) → to_dict 가 키를 생략해
    # 구파일과 byte-동일. **trade-inert**: 랭킹·사이징·진입 무영향이고 소비처는 표시와
    # ``trade.learn.measurement.candidate_grade_forward`` forward 정산뿐이다.
    candidate_grade: CandidateGrade | None = None


def us_expires_at(trading_date: str, *, scan_mode: str = "PREMARKET") -> str:
    """Return the market-calendar validity boundary for one US scan.

    PREMARKET/INTRADAY observations expire at 20:00 ET that day. CLOSE observations are made
    after the regular close for the *next* trading session, so they expire at 20:00 ET of that
    next NYSE trading day (weekends, holidays and declared ad-hoc closures skipped). ET anchoring
    is deliberate: the shared
    ``candidate_expires_at`` counts hours from UTC midnight (a KR-friendly anchor whose
    docstring says callers override per market) and would drift ±1h across DST."""
    observed_date = datetime.strptime(trading_date, "%Y-%m-%d").date()
    if str(scan_mode).strip().upper() == "CLOSE":
        calendar = UsTradingCalendar()
        observed_date += timedelta(days=1)
        while not calendar.is_trading_day(observed_date):
            observed_date += timedelta(days=1)
    base = datetime(
        observed_date.year, observed_date.month, observed_date.day, tzinfo=ET,
    )
    return base.replace(hour=20, minute=0, second=0, microsecond=0).isoformat()


def _clamp_score(value: float) -> float:
    """Schema scores are 0-100; percentile math already lands inside, this is a guard
    against float dust (e.g. 100.00000000001), not a fabrication device."""
    return min(100.0, max(0.0, round(value, 4)))


def _to_item(
    rank: int, inp: UsCandidateInput, *, run_id: str, pit_cutoff: str,
) -> CandidateItem:
    r = inp.result
    fams = r.family_pctiles
    return CandidateItem(
        symbol=r.symbol,
        rank=rank,
        context_score=_clamp_score(r.context_score),
        intraday_potential_score=_clamp_score(r.intraday_score),
        swing_context_score=_clamp_score(r.swing_score),
        candidate_types=tuple(r.candidate_types),
        engine_family_scores=EngineFamilyScores(
            liquidity=_clamp_score(fams.get("liquidity", 0.0)),
            volume=_clamp_score(fams.get("volume", 0.0)),
            trend=_clamp_score(fams.get("trend", 0.0)),
            level=_clamp_score(fams.get("level", 0.0)),
            event=_clamp_score(fams.get("eod_continuation", 0.0)),
            regime=0.0,   # US regime source undecided (전역 research §12-A) — 미배선 정직 0
            risk=_clamp_score(fams.get("risk", 0.0)),
            playbook=0.0,  # US playbook 어휘는 U4 시드 — 미주장
        ),
        allowed_playbooks=(),
        key_levels=KeyLevels(
            prior_close=inp.prior_close,
            prior_high=inp.prior_high,
            prior_low=inp.prior_low,
            support=inp.swing_support,
            resistance=inp.resistance_52w,
            vwap=inp.vwap,
            orb_high=inp.orb_high,
            orb_low=inp.orb_low,
            orb_high_15m=inp.orb_high_15m,
            orb_low_15m=inp.orb_low_15m,
        ),
        activation_required=(),
        risk_flags=tuple(r.risk_flags),
        engine_votes=tuple(r.votes),
        capture_price=inp.capture_price if inp.capture_price > 0 else None,
        capture_volume=inp.capture_volume if inp.capture_volume > 0 else None,
        atr_at_scan=(
            inp.atr_at_scan
            if inp.atr_at_scan is not None and inp.atr_at_scan > 0
            else None
        ),
        market_cap_usd=(
            inp.market_cap_usd
            if inp.market_cap_usd is not None and inp.market_cap_usd > 0
            else None
        ),
        # 섹터는 사실 스탬프 그대로 — 공란/미제공은 None(호출자가 이미 정규화). 계획 계층의
        # 섹터 집중도 캡이 유일한 소비처이며 스캔 랭킹에는 영향이 없다.
        sector=(inp.sector.strip() or None) if inp.sector is not None else None,
        candidate_grade=inp.candidate_grade,
        candidate_evidence=CandidateEvidence(
            candidate_id=f"{run_id}:{r.symbol}",
            scan_run_id=run_id,
            symbol=r.symbol,
            market="US",
            selection_rank=rank,
            display_rank=rank,
            origin=inp.origin,
            pit_cutoff=pit_cutoff,
            feature_revision=inp.feature_revision,
            bar_revision=inp.bar_revision,
            missing_capabilities=inp.missing_capabilities,
        ),
    )


def write_us_candidate_file(
    inputs: list[UsCandidateInput],
    *,
    output_dir: Path,
    trading_date: str,
    scan_mode: str,
    data_quality: DataQuality,
    run_id: str | None = None,
    scan_profile: str = US_SCAN_PROFILE,
    pit_cutoff: str | None = None,
    scan_run_evidence: ScanRunEvidence | None = None,
) -> tuple[Path, str]:
    """Assemble + self-validate + atomically write the US candidate file.

    ``inputs`` must already be the FINAL ranked selection (typed, sorted, cut) — this
    writer stamps rank by position and does not re-rank (single ranking authority =
    orchestrator). Returns (path, run_id) for log/journal correlation (traceability).

    ``scan_run_evidence`` (optional, DK-4 2b) is the funnel receipt for this pass. Omitted →
    the file is byte-identical to before (old consumers unaffected, the key simply stays absent).
    """
    if run_id is None:
        run_id = new_run_id()
    if scan_run_evidence is not None and scan_run_evidence.scan_run_id != run_id:
        raise UsCandidateWriterError("scan_run_evidence.scan_run_id must match writer run_id")
    effective_cutoff = pit_cutoff or utc_now_iso()
    items = tuple(
        _to_item(i + 1, inp, run_id=run_id, pit_cutoff=effective_cutoff)
        for i, inp in enumerate(inputs)
    )
    if scan_run_evidence is not None and scan_run_evidence.candidate_count != len(items):
        # The file's actual content is the authority (KR writer discipline) — a caller estimate
        # never outranks what was written.
        scan_run_evidence = replace(scan_run_evidence, candidate_count=len(items))
    candidate_file = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market="US",
        scan_mode=scan_mode,
        created_at_utc=utc_now_iso(),
        expires_at=us_expires_at(trading_date, scan_mode=scan_mode),
        data_quality=data_quality,
        candidates=items,
        provenance=Provenance(
            run_id=run_id,
            generator=_GENERATOR,
            git_sha=current_git_sha(),
            host=hostname(),
        ),
        scan_profile=scan_profile,
        scan_run_evidence=scan_run_evidence,
    )
    payload = candidate_file.to_dict()
    try:
        parse_candidate_file(payload)  # KR writer discipline: never write an invalid file
    except CandidateSchemaError as exc:
        raise UsCandidateWriterError(
            f"US writer produced a schema-invalid candidate file: {exc}"
        ) from exc
    dest = output_dir / f"US_{scan_mode}_{trading_date}.json"
    output_dir.mkdir(parents=True, exist_ok=True)
    write_json(dest, payload)
    logger.info(
        "us_candidate_file_written",
        extra={"run_id": run_id, "file": dest.name, "candidates": len(items)},
    )
    return dest, run_id
