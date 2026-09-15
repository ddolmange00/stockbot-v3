"""US candidate file writer v1 — thin assembly onto the SHARED candidate.v1 contract (U3).

The KR writer (trade/observe/orchestration/candidate_writer.py) is FORBIDDEN territory for
us_trade (layer boundary) and is coupled to KR-only stages (thesis store, level map). This
module re-assembles only the shared pieces: ``candidate_schema`` + ``atomic_json`` +
``provenance``, and inherits the KR writer's two hard disciplines verbatim:

  1. filename ``{market}_{scan_mode}_{observed_date}.json`` (consumer convention — the name
     always carries the date the pass RAN, which is what the worker's per-day scan marker and
     every "when did we look" consumer keys on; the payload's ``trading_date`` is the TARGET
     session and for CLOSE they differ — see :func:`us_target_session_date`), and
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
from collections.abc import Mapping
from dataclasses import dataclass, replace
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import ET
from stockbot.shared.contracts.candidate_schema import (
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
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence, ScanRunEvidence
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.provenance import current_git_sha, hostname, new_run_id
from stockbot.shared.utils.time_utils import utc_now_iso
from stockbot.strategies.us_scout import UsScoutResult

logger = logging.getLogger(__name__)

_GENERATOR = "stockbot.strategies.us_scan"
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
    # ``stockbot.shared.quant.candidate_grade``(us_scan 이 US 어휘를 주입해 부른다) — 이 writer 는
    # 재계산하지 않고 그대로 스탬프한다. None = 등급 미산출(구 호출자) → to_dict 가 키를 생략해
    # 구파일과 byte-동일. **trade-inert**: 랭킹·사이징·진입 무영향이고 소비처는 표시와
    # ``stockbot.learning.measurement.candidate_grade_forward`` forward 정산뿐이다.
    candidate_grade: CandidateGrade | None = None
    # STR-17 플레이북 채점(us_scan 이 KR 과 같은 채점기로 산출) — writer 는 재계산 없이 스탬프.
    # None = 채점 가능한 셋업 부재 = 결측(0 아님) → to_dict 가 키를 생략해 구파일과 byte-동일.
    playbook_score: float | None = None
    score_breakdown: dict | None = None


def us_target_session_date(observed_date: str, *, scan_mode: str = "PREMARKET") -> str:
    """관측일 → 그 관측이 **행동 대상으로 삼는 세션일**(SSOT).

    PREMARKET/INTRADAY 은 그날 장중에 쓰는 관측이라 대상 세션 = 관측일이다. CLOSE 는 정규장이
    끝난 뒤 **다음 세션을 위해** 만드는 관측이므로 대상 세션 = 다음 NYSE 거래일(주말·휴장·
    ad-hoc 폐장 건너뜀)이다.

    이 함수가 만료 시각(:func:`us_expires_at`)과 파일 ``trading_date`` 스탬프의 **단일 출처**다 —
    둘이 서로 다른 날을 가리키면 "다음 세션까지 유효한 파일인데 다음 세션에는 등록될 수 없는"
    구조적 사각이 생긴다(2026-09-05 실측: 러너 등록 게이트가 ``cf.trading_date == today`` 라
    금요일 CLOSE 파일은 당일 AFTER 에 1건 등록됐다가 ET 자정 reap 으로 사라지고 다음 정규장
    pending 이 0 이었다)."""
    target = datetime.strptime(observed_date, "%Y-%m-%d").date()
    if str(scan_mode).strip().upper() == "CLOSE":
        calendar = UsTradingCalendar()
        target += timedelta(days=1)
        while not calendar.is_trading_day(target):
            target += timedelta(days=1)
    return target.isoformat()


def us_expires_at(trading_date: str, *, scan_mode: str = "PREMARKET") -> str:
    """Return the market-calendar validity boundary for one US scan.

    The boundary is 20:00 ET of the scan's TARGET session (:func:`us_target_session_date`) —
    same day for PREMARKET/INTRADAY, the next NYSE trading day for CLOSE. ET anchoring is
    deliberate: the shared ``candidate_expires_at`` counts hours from UTC midnight (a KR-friendly
    anchor whose docstring says callers override per market) and would drift ±1h across DST."""
    target = datetime.strptime(
        us_target_session_date(trading_date, scan_mode=scan_mode), "%Y-%m-%d",
    ).date()
    base = datetime(target.year, target.month, target.day, tzinfo=ET)
    return base.replace(hour=20, minute=0, second=0, microsecond=0).isoformat()


def read_observed_trading_date(doc: Mapping[str, Any]) -> str | None:
    """후보 파일 원본 dict → **관측일**(스캔이 실제로 돈 날).

    구 파일(2026-09-05 이전)은 ``observed_trading_date`` 가 없고 ``trading_date`` 가 곧 관측일이라
    그때만 폴백한다. 계약 파서(:func:`parse_candidate_file`)는 미지 루트 키를 버리므로 관측일이
    필요한 소비자는 **원본 dict** 를 봐야 한다 — 그 규칙을 여기 한 곳에만 둔다."""
    if not isinstance(doc, Mapping):
        return None
    for key in ("observed_trading_date", "trading_date"):
        value = doc.get(key)
        if isinstance(value, str) and value.strip():
            return value
    return None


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
            # US 레짐 축은 **후보별로** 미배선(정직 0). 시장 내부지표(W4-P0c)는 이 자리에 오지
            # 않는다 — 시장 전체 값이라 모든 행이 같아지고 family score 는 후보별 축이기 때문이다
            # (KR 에서 이 필드는 specialist vote 의 max 다). 그 값은 파일 레벨
            # ``provenance.market_context`` 로 간다(KR RG-M1 과 같은 자리).
            regime=0.0,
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
        playbook_score=inp.playbook_score,
        score_breakdown=inp.score_breakdown,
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
    market_context: dict[str, Any] | None = None,
    sec_8k_event: dict[str, Any] | None = None,
) -> tuple[Path, str]:
    """Assemble + self-validate + atomically write the US candidate file.

    ``inputs`` must already be the FINAL ranked selection (typed, sorted, cut) — this
    writer stamps rank by position and does not re-rank (single ranking authority =
    orchestrator). Returns (path, run_id) for log/journal correlation (traceability).

    ``scan_run_evidence`` (optional, DK-4 2b) is the funnel receipt for this pass. Omitted →
    the file is byte-identical to before (old consumers unaffected, the key simply stays absent).

    ``market_context`` (optional, W4-P0c) is the scan-level US market-internals dict
    (``UsBreadthProvider.market_context()``) and lands on **file-level** provenance — the same seat
    KR's RG-M1 uses. It is NOT projected onto candidate rows: a market-wide value repeated per row
    would read as a per-stock edge (``signal_unit_registry`` red line). Omitted/None → ``Provenance.
    to_dict`` drops the key, so the file stays byte-identical to before.

    ``sec_8k_event`` (optional, W11-A) is the 8-K event projection for THIS pass's selected
    candidates (``us_edgar_fts.project_events_for_facts`` + symbol/rank). It rides on the same
    file-level provenance seat as ``market_context`` because it is an observation axis with
    ``decision_weight = 0.0``: it never enters rank, score, or sizing. Omitted/None → the key is
    dropped by ``Provenance.to_dict`` and the file stays byte-identical to before.

    ``trading_date`` is the OBSERVED date (when this pass ran). The stamped
    ``CandidateFile.trading_date`` is the **target session** (:func:`us_target_session_date`) and
    the observed date rides along in ``observed_trading_date`` — the file NAME keeps the observed
    date (consumer convention + the worker's per-day scan marker). See
    :func:`us_target_session_date` for why the two must not be conflated.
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
    session_date = us_target_session_date(trading_date, scan_mode=scan_mode)
    candidate_file = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=session_date,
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
            market_context=market_context,
            sec_8k_event=sec_8k_event,
        ),
        scan_profile=scan_profile,
        scan_run_evidence=scan_run_evidence,
    )
    payload = candidate_file.to_dict()
    # 관측일은 별 키로 보존한다(``trading_date`` 는 대상 세션). 등급 forward · 스캔 마커 · 관심종목
    # 수명주기처럼 "언제 봤나"가 축인 소비자는 이 키를 읽고, 없으면(구 파일) ``trading_date`` 로
    # 폴백한다. 계약 파서는 미지 루트 키를 무시하므로 구 소비자는 무영향.
    payload["observed_trading_date"] = trading_date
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
