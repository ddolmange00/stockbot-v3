"""Write ranked candidates as candidate.v1 JSON to shared/candidates/.

S4-6b (E5) — EXPORT ARTIFACT 역할
=================================
이 파일(candidate.v1 JSON)은 더 이상 트레이더의 **입력 경계**가 아니다. S4 진입·집행 직결 이후
트레이더는 진입 좌표를 시나리오 큐(``trade/entry/scenario_queue``)에서 받는다. 이 writer 가 내는
파일은 과도기 **export 아티팩트**(대시보드·discord 표시용·감사 로그)로만 산출된다(S6 에서 D4
export 스키마로 교체·표면 무중단). ``write_candidate_file`` 은 파일을 쓰고 그 안에 담긴
:class:`CandidateItem` 튜플(``CandidateWriteResult.items``)을 반환 — orchestrator 가 이 튜플을
시나리오 큐 enqueue 입력으로 재사용한다(파일 재파싱 없이·이원화 0).
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, replace
from pathlib import Path

from stockbot.scenario.scenario_matcher import build_scenario_match_set
from stockbot.scenario.scenario_template import resolve_scenario_template
from stockbot.scenario.thesis_classifier import classify_thesis
from stockbot.scenario.thesis_store import ThesisRecord, WatchlistStore
from stockbot.scenario.trade_plan import place_dynamic_ladder
from stockbot.scenario.watchlist import SEED_PROVENANCE_TAGS
from stockbot.shared.contracts.candidate_schema import (
    ACTIVATION_CONDITIONS,
    BOARDS,
    PLAYBOOKS,
    RISK_FLAGS,
    SCHEMA_VERSION,
    ApproachFacts,
    CandidateFile,
    CandidateItem,
    CandidateSchemaError,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
    Provenance,
    parse_candidate_file,
)
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence, ScanRunEvidence
from stockbot.shared.contracts.scanner_models import RankedCandidate
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.provenance import current_git_sha, hostname, new_run_id
from stockbot.shared.utils.time_utils import candidate_expires_at, utc_now_iso
from stockbot.strategies.labels import derive_entry_strategy_v0
from stockbot.strategies.ranking.candidate_ranker import _refine_entry_strategy_trendline
from stockbot.strategies.ranking.screeners import SCREENER_TAGS
from stockbot.strategies.strategy_spec import resolve_strategy, select_primary_playbook
from stockbot.structure.level_map import build_structures_below

log = get_logger(__name__)

_GENERATOR = "stockbot.app.scan.scan_runner"


class CandidateWriterError(RuntimeError):
    """writer가 스키마-무효 파일을 만들려 함(writer/엔진 버그 — fail-loud)."""


@dataclass(frozen=True)
class CandidateWriteResult:
    """write_candidate_file 반환계약. ``written_count`` = 파일에 실제 기록된 후보 수.

    §5b-C: per-candidate whitelist-quarantine가 후보를 drop하고 ranked가 thin하면(backfill 부족)
    실제 기록 수가 ``min(len(ranked), top_n)`` 보다 적어질 수 있다(희귀). 호출자(orchestrator)가
    ScanReport.candidate_count='파일에 기록' 주장을 진실되게 채우려면 이 실제 count가 필요하다.

    §5b-C2 (F 등록부 항목 '5'): ``written_symbols`` = 파일에 실제 기록된 후보 심볼 tuple(기록 순서).
    orchestrator가 reject_tracker의 accepted_count/RANK_QUOTA를 **위치(ranked[top_n:])가 아니라 실제
    written set** 기준으로 계산해 quarantine∧backfill 로 인한 accepted_hit_rate 분모/quota 분류 왜곡을
    없앤다(measure-integrity).

    S4-6b (④-1): ``items`` = 파일에 실제 기록된 :class:`CandidateItem` 튜플(``written_symbols`` 와
    동일 순서·동일 집합). orchestrator 가 파일을 재파싱하지 않고 이 튜플을 시나리오 큐 enqueue 입력으로
    재사용한다(candidate→scenario 변환의 단일 소스 = 파일에 실린 바로 그 후보, 이원화 0).

    S4-6c1: ``expires_at`` = 파일 루트 만료 시각(ISO8601·``candidate_expires_at``). orchestrator 가
    시나리오 큐 enqueue 시 candidate_view 에 per-item 으로 stamp 해 트레이더 루프의 per-tick 만료 드롭
    (구 loader 의 C1 ``replace(c, expires_at=cf.expires_at)`` 승계)이 큐 경로에서도 충실히 작동한다.
    """

    path: Path
    written_count: int
    written_symbols: tuple[str, ...]
    items: tuple[CandidateItem, ...]
    expires_at: str


def write_candidate_file(
    ranked: list[RankedCandidate],
    trading_date: str,
    market: str,
    scan_mode: str,
    data_quality: DataQuality,
    output_dir: Path,
    top_n: int = 10,
    expires_hours_from_open: float = 7.0,
    run_id: str | None = None,
    scan_profile: str | None = None,
    market_regime: str | None = None,
    market_context: dict | None = None,
    news_digest: list[dict] | None = None,
    thesis_store: WatchlistStore | None = None,
    scan_run_evidence: ScanRunEvidence | None = None,
    candidate_evidence_by_symbol: Mapping[str, CandidateEvidence] | None = None,
) -> CandidateWriteResult:
    """Build CandidateFile and atomic-write to output_dir.

    Stamps a Provenance block (run_id/generator/git_sha/host) so the file can
    be traced back to the run that produced it. The same run_id is logged here,
    letting a single grep correlate producer logs, the file, and consumer logs.

    ``scan_profile`` (SCAN-2): the fine-grained ScanProfile that produced this file
    (e.g. "premarket_daily"). Stamped into the file for consumer cohort precision —
    scan_mode alone can't tell NXT_AFTER from CLOSE_REVIEW. The FILENAME still keys on
    scan_mode (profile-keyed filename is deferred to NXT activation — slice B — since the
    collision is dormant while NXT is not runnable; see scan_profile.py). None on
    on-demand /scan paths that don't carry a profile.

    Returns CandidateWriteResult(path, written_count) — ``written_count`` is the ACTUAL number of
    candidates written (<= top_n; can be < min(len(ranked), top_n) when whitelist-quarantine drops
    candidates and ``ranked`` is too thin to backfill). §5b-C: lets the orchestrator report a
    truthful file-content count instead of the pre-write ``min(len(ranked), top_n)`` estimate.
    Raises AtomicWriteError on write failure.
    """
    output_dir.mkdir(parents=True, exist_ok=True)

    # per-candidate quarantine(Codex): 비화이트리스트 값을 가진 후보는 그 후보만 skip(전체
    # scan을 raise로 죽이지 않음)+log.error 표면화, 다음 ranked로 top_n을 채운다. 조용한 drop은
    # 금지(activation/risk_flag drop이 게이트·리스크컨트롤을 약화시킴).
    # 슬라이스 1b-2: prior thesis store(어제까지 누적)를 1회 로드해 후보에 state/days/text 전달.
    # 후보 쓰기 후 _update_thesis_tracking이 store를 갱신하므로(W3) 이 시점 load = prior가 맞다
    # ("어제까지 며칠 watching"을 stamp). fail-soft: thesis 못 읽어도 후보 생산은 계속(trade-inert).
    prior_thesis: dict[str, ThesisRecord] = {}
    if thesis_store is not None:
        try:
            prior_thesis = thesis_store.load()
        except Exception as exc:  # thesis=파생 측정 레이어 — 절대 후보 생산 abort 금지(W3 _update와 동형)
            log.warning(
                "thesis_store_load_failed_stamp_skipped",
                extra={"error_type": type(exc).__name__, "error": str(exc)},
            )

    # top_n 은 universe-origin 후보만 센다. seed 태그 후보(``SEED_PROVENANCE_TAGS`` — 큐레이션
    # 워치리스트 seed + KIS 실시간 순위 seed)는
    # top_n 밖 가산 슬롯으로 항상 실린다 — 그러지 않으면 orchestrator가 seed를 ranked 후미에 이어붙일 때
    # (ranked_for_write=[*universe, *seed]) top_n 포화 시 seed가 무음 절단돼 candidate 파일에서 소실되고,
    # 큐레이션 훅의 last_seen 미터치 → stale 오제거 연쇄를 일으킨다(S2-1). seed는 universe 랭킹 뒤에
    # 있으므로 universe 선택은 seed 유무와 무관하게 동일(byte-identical, seed 없으면 종전과 완전 동일).
    items: list[CandidateItem] = []
    universe_written = 0
    ladder_split_dist: dict[str, int] = {}  # W2-S4b: situation 별 leg 분배 사유 분포(관측·1줄 집계)
    for r in ranked:
        is_seed = not SEED_PROVENANCE_TAGS.isdisjoint(r.engine_votes)
        if not is_seed and universe_written >= top_n:
            continue  # universe 초과분만 절단(뒤따르는 seed는 계속 스캔해 가산 포함)
        item, split_reason = _to_candidate_item(r, prior_thesis)
        if item is None:
            continue
        items.append(item)
        if split_reason is not None:  # 사다리 좌표 산출된 후보만 집계(placement None=미포함·honest)
            ladder_split_dist[split_reason] = ladder_split_dist.get(split_reason, 0) + 1
        if not is_seed:
            universe_written += 1

    if run_id is None:
        run_id = new_run_id()
    if scan_run_evidence is not None and scan_run_evidence.scan_run_id != run_id:
        raise CandidateWriterError("scan_run_evidence.scan_run_id must match writer run_id")
    if candidate_evidence_by_symbol:
        attached: list[CandidateItem] = []
        for display_rank, item in enumerate(items, start=1):
            evidence = candidate_evidence_by_symbol.get(item.symbol)
            if evidence is None:
                raise CandidateWriterError(
                    f"candidate evidence missing for written symbol {item.symbol!r}"
                )
            if evidence.scan_run_id != run_id or evidence.symbol != item.symbol:
                raise CandidateWriterError(
                    f"candidate evidence identity mismatch for {item.symbol!r}"
                )
            attached.append(replace(
                item,
                candidate_evidence=replace(evidence, display_rank=display_rank),
            ))
        items = attached
    if scan_run_evidence is not None and scan_run_evidence.candidate_count != len(items):
        # quarantine/backfill/가산 seed가 반영된 파일의 실제 기록 수가 정본이다.
        scan_run_evidence = replace(scan_run_evidence, candidate_count=len(items))
    provenance = Provenance(
        run_id=run_id,
        generator=_GENERATOR,
        git_sha=current_git_sha(),
        host=hostname(),
        market_regime=market_regime,
        market_context=market_context,
        news_digest=news_digest,
    )

    file_expires_at = candidate_expires_at(trading_date, expires_hours_from_open)
    strategy_revision = (
        scan_run_evidence.generator_revision
        if scan_run_evidence is not None else f"git:{current_git_sha() or 'unavailable'}"
    )
    items = [
        replace(
            item,
            scenario_match_set=build_scenario_match_set(
                item,
                expires_at=file_expires_at,
                strategy_revision=strategy_revision,
            ),
        )
        for item in items
    ]
    candidate_file = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market=market,
        scan_mode=scan_mode,
        created_at_utc=utc_now_iso(),
        expires_at=file_expires_at,
        data_quality=data_quality,
        candidates=tuple(items),
        provenance=provenance,
        scan_profile=scan_profile,
        scan_run_evidence=scan_run_evidence,
    )

    filename = f"{market}_{scan_mode}_{trading_date}.json"
    dest = output_dir / filename

    # 최종 self-validate(Codex): 쓰기 직전 스키마 round-trip. 실패 = writer/엔진 버그
    # (quarantine를 빠져나온 무효값)이므로 조용히 쓰지 않고 hard-fail.
    payload = candidate_file.to_dict()
    try:
        parse_candidate_file(payload)
    except CandidateSchemaError as exc:
        raise CandidateWriterError(
            f"writer가 스키마-무효 candidate 파일을 생성: {exc}"
        ) from exc

    write_json(dest, payload)

    log.info(
        "candidate_file_written",
        extra={
            "run_id": run_id,
            "file": filename,
            "candidates": len(items),
            "market": market,
            "scan_mode": scan_mode,
            "scan_profile": scan_profile,
            "data_quality": data_quality.status,
            "git_sha": provenance.git_sha,
            # W2-S4b: situation 별 사다리 leg 분배 사유 분포(관측·trade-inert). default_even=situation
            # 부재/미등록/prior clamp 폴백. situation prior 발화가 배선됐는지 스캔마다 1줄로 계측.
            "ladder_split_by_reason": ladder_split_dist,
        },
    )
    return CandidateWriteResult(
        path=dest,
        written_count=len(items),
        written_symbols=tuple(item.symbol for item in items),
        items=tuple(items),  # S4-6b ④-1: 시나리오 큐 enqueue 재사용(파일 재파싱 없이)
        expires_at=file_expires_at,  # S4-6c1: candidate_view per-tick 만료 stamp 소스
    )


def _build_approach_facts(ranked: RankedCandidate, key_levels: KeyLevels) -> ApproachFacts:
    """접근 성격 raw facts(W3-4) 조립 — 이미 있는 primitive 재사용(재fetch/재compute 0)·판정 라벨 없음.

    obi 방향(OBI_*)·overhead_supply bucket(OVERHEAD_SUPPLY_*)은 engine_votes 로 이미 운반 → 여기 재스탬프
    안 함(이원화 금지). 후보에 부재하던 numeric 만:
      - ``rvol``: BarData.rvol 사실값(무효 0/NaN/음수는 None 정직 강등).
      - ``buy_strength_pct``: intraday_measurement 의 raw_factors["buy_strength_pct"] 재사용(INTRADAY
        프로파일 + intraday_top_n 게이팅 → 대개 부재 → None honest). 첫 non-None vote 값 채택.
      - ``nearest_level_dist_atr``: capture price(bar.close)에서 최근접 plain support/resistance 까지 거리를
        완료봉 ATR14 로 나눈 값(atr_at_scan 과 동일 소스). 최근접 선택은 pre-derive 편의(scenario_rr 선례).
        atr 무효 또는 두 레벨 모두 부재 → None. plain support/resistance 만 사용(네임스페이스 격리 레벨은
        L-6 병합 전 원료라 배제 — 검수 F1 과 정합).
    """
    bar = ranked.scored.classified.scout.bar

    rvol: float | None = None
    if (
        isinstance(bar.rvol, (int, float))
        and not isinstance(bar.rvol, bool)
        and math.isfinite(bar.rvol)
        and bar.rvol >= 0
    ):
        rvol = float(bar.rvol)

    # 분봉 체결강도(측정 raw_factors 재사용): 첫 유효(finite 0-100) 값. 게이팅으로 대개 부재 → None.
    buy_strength_pct: float | None = None
    for vote in ranked.scored.specialist_votes:
        raw = vote.raw_factors.get("buy_strength_pct")
        if (
            isinstance(raw, (int, float))
            and not isinstance(raw, bool)
            and math.isfinite(raw)
            and 0.0 <= raw <= 100.0
        ):
            buy_strength_pct = float(raw)
            break

    # 최근접 구조 레벨(plain support/resistance)까지 ATR 거리. atr/레벨 무효 → None(honest).
    nearest_level_dist_atr: float | None = None
    atr = bar.atr_14
    price = bar.close
    if (
        isinstance(atr, (int, float)) and not isinstance(atr, bool)
        and math.isfinite(atr) and atr > 0
        and isinstance(price, (int, float)) and not isinstance(price, bool)
        and math.isfinite(price)
    ):
        dists = [
            abs(price - lvl) / atr
            for lvl in (key_levels.support, key_levels.resistance)
            if lvl is not None and math.isfinite(lvl)
        ]
        if dists:
            nearest_level_dist_atr = min(dists)

    return ApproachFacts(
        rvol=rvol,
        buy_strength_pct=buy_strength_pct,
        nearest_level_dist_atr=nearest_level_dist_atr,
    )


def _to_candidate_item(
    ranked: RankedCandidate, prior_thesis: dict[str, ThesisRecord] | None = None
) -> tuple[CandidateItem | None, str | None]:
    """(CandidateItem | None, ladder_split_reason | None) 반환. split_reason(W2-S4b) 은 write 배치가
    situation 별 leg 분배 분포를 1줄 집계하도록 surface — 후보 quarantine/사다리 미생성 = (item|None, None)."""
    bar = ranked.scored.classified.scout.bar

    # 화이트리스트 위반 검출 → 그 후보 quarantine(None 반환, 호출자가 skip+다음으로 채움).
    # 조용히 필드만 떨구면 게이트(activation_required)·리스크컨트롤(risk_flags)이 침묵 약화됨.
    invalid_playbooks = [p for p in ranked.allowed_playbooks if p not in PLAYBOOKS]
    invalid_activation = [c for c in ranked.activation_conditions if c not in ACTIVATION_CONDITIONS]
    invalid_risk_flags = [f for f in ranked.risk_flags if f not in RISK_FLAGS]
    if invalid_playbooks or invalid_activation or invalid_risk_flags:
        log.error(
            "candidate_quarantined_invalid_whitelist",
            extra={
                "symbol": bar.symbol,
                "invalid_playbooks": invalid_playbooks,
                "invalid_activation": invalid_activation,
                "invalid_risk_flags": invalid_risk_flags,
            },
        )
        return None, None

    key_levels = KeyLevels(
        prior_high=ranked.key_levels.get("prior_high") or bar.prior_high,
        prior_low=ranked.key_levels.get("prior_low") or bar.prior_low,
        premarket_high=ranked.key_levels.get("premarket_high") or bar.premarket_high,
        premarket_low=ranked.key_levels.get("premarket_low") or bar.premarket_low,
        support=ranked.key_levels.get("support"),
        resistance=ranked.key_levels.get("resistance"),
        vwap=ranked.key_levels.get("vwap") or bar.vwap,
        orb_high=ranked.key_levels.get("orb_high"),
        orb_low=ranked.key_levels.get("orb_low"),
        orb_high_15m=ranked.key_levels.get("orb_high_15m"),
        orb_low_15m=ranked.key_levels.get("orb_low_15m"),
        # S3 지지 confluence zone(ranker stamp, bar 백필 없음 — 계산값이지 bar 필드 아님).
        support_zone_lo=ranked.key_levels.get("support_zone_lo"),
        support_zone_hi=ranked.key_levels.get("support_zone_hi"),
        support_zone_count=ranked.key_levels.get("support_zone_count"),
        # A-2-6 돌파 저항 confluence zone(ranker stamp, support_zone 동형·bar 백필 없음).
        resistance_zone_lo=ranked.key_levels.get("resistance_zone_lo"),
        resistance_zone_hi=ranked.key_levels.get("resistance_zone_hi"),
        resistance_zone_count=ranked.key_levels.get("resistance_zone_count"),
        # 매물대(overhead_supply_engine stamp·daily VAP 천장, bar 백필 없음). 전파 누락 시 측정축이
        # 파일에서 소실(A-2-6 resistance 실버그 재발 — 회귀 테스트로 고정, Codex MF-4).
        supply_zone_lo=ranked.key_levels.get("supply_zone_lo"),
        supply_zone_hi=ranked.key_levels.get("supply_zone_hi"),
        supply_zone_strength=ranked.key_levels.get("supply_zone_strength"),
        # 상한가(limit_up_engine stamp·±30% 하드 천장, bar 백필 없음). 전파 회귀 핀(supply_zone 동형).
        limit_up_price=ranked.key_levels.get("limit_up_price"),
        # 직전 종가(limit_up_engine stamp·L-7 정적 VI base, bar 백필 없음). 전파 누락 시 L-6 병합기의
        # vi_static_up 산출이 소실 → 회귀 핀(limit_up_price 동형).
        prior_close=ranked.key_levels.get("prior_close"),
        # 멀티TF 레벨 L-1~L-3(weekly/ma/fibonacci_levels_engine stamp·네임스페이스 격리, bar 백필
        # 없음). plain support/resistance 와 절대 혼합 금지(검수 F1) — L-6 병합기 원료. 전파 회귀 핀.
        weekly_support=ranked.key_levels.get("weekly_support"),
        weekly_resistance=ranked.key_levels.get("weekly_resistance"),
        ma_support=ranked.key_levels.get("ma_support"),
        ma_resistance=ranked.key_levels.get("ma_resistance"),
        fib_support=ranked.key_levels.get("fib_support"),
        fib_resistance=ranked.key_levels.get("fib_resistance"),
        # 빗각 추세선 레벨(L-8, trendline_levels_engine stamp·네임스페이스 격리, bar 백필 없음). plain
        # support/resistance 와 절대 혼합 금지(검수 F1) — L-6 병합기 원료. 전파 회귀 핀(weekly 동형).
        trendline_support=ranked.key_levels.get("trendline_support"),
        trendline_resistance=ranked.key_levels.get("trendline_resistance"),
        # 진입TF swing-low(S-U1, intraday_signals stamp·네임스페이스 격리, bar 백필 없음). plain support
        # 와 절대 혼합 금지 — S-U2 스탑 배선 원료. 전파 누락 시 스탑 원료가 파일에서 소실(회귀 핀·supply_zone 동형).
        intraday_swing_low=ranked.key_levels.get("intraday_swing_low"),
        # 차트패턴 measured-move 목표가(L-4, chart_patterns/breakout_volume 어댑터 stamp·네임스페이스
        # 격리, bar 백필 없음). plain support/resistance 와 절대 혼합 금지(검수 F1) — T-1/T-2 목표
        # 산출기 원료. 전파 회귀 핀(supply_zone 실버그 동형).
        pattern_target=ranked.key_levels.get("pattern_target"),
        # Volume Profile Value Area(L-5, overhead_supply_engine stamp·bar 백필 없음). 전파 누락 시
        # 측정축 소실(supply_zone 실버그 동형) — 회귀 핀. T-1 target 소스 원료.
        vp_poc=ranked.key_levels.get("vp_poc"),
        vp_vah=ranked.key_levels.get("vp_vah"),
        vp_val=ranked.key_levels.get("vp_val"),
        # catalyst age(news_velocity enrich stamp, bar 백필 없음 — 뉴스 시각 파생). 전파 누락 시
        # 트레이더 catalyst_confirm 이 영구 NA → EVENT_CONTINUATION 진입 불가(supply_zone 실버그 동형).
        catalyst_age_sec=ranked.key_levels.get("catalyst_age_sec"),
    )

    # Playbook-짝 레벨(M1): 엔진 thesis 그대로 — bar 백필 없음(백필은 flat 합성 필드의 편의일 뿐,
    # 특정 thesis의 주장이 아님). 키는 allowed_playbooks의 부분집합만(스키마 계약), 빈 레벨은 생략.
    playbook_levels: dict[str, KeyLevels] = {}
    for pb, levels in ranked.playbook_levels.items():
        if pb not in ranked.allowed_playbooks or not levels:
            continue
        playbook_levels[pb] = KeyLevels(
            prior_high=levels.get("prior_high"),
            prior_low=levels.get("prior_low"),
            premarket_high=levels.get("premarket_high"),
            premarket_low=levels.get("premarket_low"),
            support=levels.get("support"),
            resistance=levels.get("resistance"),
            vwap=levels.get("vwap"),
            orb_high=levels.get("orb_high"),
            orb_low=levels.get("orb_low"),
            orb_high_15m=levels.get("orb_high_15m"),
            orb_low_15m=levels.get("orb_low_15m"),
        )

    # 접근 성격 raw facts(W3-4·A-6 재료 절반): 이미 있는 primitive(rvol·체결강도·레벨) 재사용·판정 없음.
    # engine_votes 의 obi/overhead 는 재스탬프 안 함(이원화 금지). W3-5 라우팅 입력으로 classify_thesis 에
    # 주입(단일 생산·strategy 는 로컬 재계산 없이 소비). trade-inert(랭킹/사이징 무영향).
    approach_facts = _build_approach_facts(ranked, key_levels)

    # 슬라이스 1b: 매매 논리 메타를 결정론적으로 도출해 stamp(trade-inert 분류·랭킹 무영향, 원칙 G).
    # 입력은 이미 만든 candidate_types/playbooks/votes/key_levels — 새 데이터 fetch 없음.
    # capture_price(완료봉 close = look-ahead-safe) — thesis 의 generic 시나리오 가격이자(아래 재사용)
    # 사다리 앵커(owner 2026-07-21 설계②: "사다리 앵커=진입가가 아니라 현재가")의 SSOT.
    _capture_price = (
        float(bar.close) if math.isfinite(bar.close) and bar.close > 0 else None
    )
    thesis = classify_thesis(
        ranked.scored.classified.candidate_types,
        ranked.allowed_playbooks,
        ranked.engine_votes,
        key_levels,
        daily_atr=bar.atr_14,  # 시나리오 손절 ATR 버퍼(완료봉·look-ahead-safe·이미 부착=fetch 0)
        playbook_levels=playbook_levels,  # 진입 앵커 paired 우선(watcher 정합, Codex MAJOR-1)
        # S0D S3: playbook 없는 후보의 generic 지지-눌림 시나리오 산출용 현재가(bar.close = capture_price).
        # playbook 있는 후보는 무시(scenario_* byte-identical). 완료봉 close = look-ahead-safe.
        price=_capture_price,
        # ST5: SCREENER 템플릿 오버라이드(stale/chase 가족) + ST6 template_id 해석 입력.
        scan_strategy=ranked.scan_strategy,
        # W3-5: 매물대 접근 라우팅 입력. NEUTRAL/미판정 → allowed_playbooks 원 순서(byte-identical).
        approach_facts=approach_facts,
    )
    # W3-5 soft 라우팅 결과: 재정렬된 진입권한(BREAK/HOLD_LEAN 은 family 우선·NEUTRAL/CONFLICT 원 순서).
    # 이후 written allowed_playbooks·primary 재유도(SCREENER 정합·scenario_template)를 이 값으로 일관 사용
    # (grant 확대 0 = ranked.allowed_playbooks 와 동일 집합·순서만 변경). scenario_gap_reason(CONFLICT →
    # evidence_conflict)도 thesis 가 이미 스탬프 → scenario_intake 가 큐 미적재.
    routed_playbooks = list(thesis.allowed_playbooks)
    # S5(G5·2026-07-14 PLAN): SCREENER primary 는 grant=() 자세 seed(matrix)라 언더레이 engine-grant
    # playbook 기하와 분열 가능 → watcher C1a 정합 게이트(_scenario_evaluate:353)가 scenario-first 를
    # 폴백시키고(정밀경로 상실) 표시 라벨도 오도. 실제 진입권한이 있으면 2차 라벨을 watcher·시나리오
    # record 와 **동일한** select_primary_playbook(style)로 재유도 → label/좌표/기하 archetype 일치
    # (C1a scenario-first 활성). style 이 확정된 여기서만 정확(ranker 시점 style 미확정 → SWING 후보
    # [0] 재분열·§3-J). trendline 정밀화는 ranker(779)와 동일 재적용(SSOT 재사용). primary/aligned 부재
    # → ranked.entry_strategy 유지(byte-identical). SCREENER 아님 = 무변경(ranker 라벨 그대로).
    # ⚠️ 표시-only 아님(safety-audit S2·2026-07-14): entry_strategy 는 라이브 watcher.evaluate 가 소비 →
    # SCREENER pullback 후보(지지 zone override)는 legacy `_pullback`(support_floor=zone_lo) 대신
    # scenario-first(support_floor=None)로 라우팅되어 **RiskSizer 사이징 stop 이 zone_lo→ATR-only 로 전환**
    # (수량 변화). 안전 불변식(1R·anti-martingale·raise-only) 무접촉이나 라이브 진입 기하/사이징 변경 =
    # shadow net-R 로 방향 검증(귀속 = M-manage·PLAN §S5 잔여).
    entry_strategy = ranked.entry_strategy
    if ranked.scan_strategy in SCREENER_TAGS and routed_playbooks:
        primary_pb = select_primary_playbook(routed_playbooks, style=thesis.style)
        if primary_pb is not None:
            aligned = derive_entry_strategy_v0((primary_pb,))
            if aligned is not None:
                entry_strategy = _refine_entry_strategy_trendline(
                    aligned, ranked.key_levels, bar.close
                )

    # 슬라이스 1b-2: prior thesis record(어제까지 누적)의 state/days/text 전달. 없으면 None(honest —
    # 오늘 처음 보는 종목은 아직 thesis 없음). state는 StrEnum.value(WATCHING/READY/RETIRED).
    trec = (prior_thesis or {}).get(bar.symbol)

    # S0D S2(2026-07-08): 후보 시점 2-leg 사다리 좌표. anchor = 계획 진입가(scenario_entry — playbook
    # archetype 또는 generic 지지-눌림). 트레이더 order_loop/shadow 와 **동일 순수함수**(build_structures_
    # below → place_dynamic_ladder, impulse=None 강제)를 재사용(이원화 0). scenario_entry 부재/degenerate
    # → placement None → 사다리 필드 None(honest·구파일 byte-동일). trade-inert(참고/가시성) — 진입은
    # 트레이더가 candidate.key_levels 로 재산출.
    ladder_leg1: float | None = None
    ladder_leg2: float | None = None
    ladder_leg_source: str | None = None
    ladder_split_reason: str | None = None  # W2-S4b: 관측 집계용(write 배치 로그가 분포화)
    if thesis.scenario_entry is not None:
        # W2-S4b: situation 별 leg 분배 prior 배선(트레이더 order_loop/shadow 와 동일 resolve_strategy SSOT·
        # 이원화 0). primary 미등록/부재 → situation None → default_even(placement 좌표·필드 byte-identical).
        _ladder_pb = select_primary_playbook(routed_playbooks, style=thesis.style)
        _ladder_spec = resolve_strategy(_ladder_pb) if _ladder_pb else None
        # owner 2026-07-21 설계②: 사다리 앵커 = 진입가(scenario_entry)가 아니라 현재가(capture_price).
        # 217590 실사고: anchor=진입가(11,490) 로 build_structures_below 를 돌리면 구조가 [3,020]뿐이지만
        # anchor=현재가(11,590) 로 돌리면 [11,494, 3,020] 정상 산출된다 — 진입가는 이미 zone 상단으로
        # 조정된 값이라 그 바로 아래 구조 레벨(예: 11,494)이 "< anchor" 필터에서 빠지기 때문(진입가가
        # 구조보다 근소하게 아래로 반올림되면 근접 구조를 통째로 잃는다). scenario_entry 는 여전히
        # "이 후보가 사다리를 시도할 대상인가"의 게이트로만 쓴다 — 좌표 산출 성공이 대상 확정이고, 앵커
        # 값 자체는 현재가로 분리한다. capture_price 비유한이면 기존 scenario_entry 로 honest 폴백.
        _ladder_anchor = _capture_price if _capture_price is not None else thesis.scenario_entry
        placement = place_dynamic_ladder(
            anchor=_ladder_anchor,
            structures_below=build_structures_below(key_levels, anchor=_ladder_anchor),
            atr=bar.atr_14,
            impulse=None,  # 스캔 시점 당일 임펄스 부재(분봉 OHLC PIT 접근 불가) → 되돌림 밴드/invalidation 생략
            situation=(_ladder_spec.situation if _ladder_spec is not None else None),
        )
        if placement is not None:
            ladder_leg1 = placement.leg1
            ladder_leg2 = placement.leg2
            ladder_leg_source = placement.leg2_source
            ladder_split_reason = placement.split_reason

    efs = ranked.engine_family_scores
    engine_family_scores = EngineFamilyScores(
        liquidity=efs.get("liquidity", 0.0),
        volume=efs.get("volume", 0.0),
        trend=efs.get("trend", 0.0),
        level=efs.get("level", 0.0),
        event=efs.get("event", 0.0),
        regime=efs.get("regime", 0.0),
        risk=efs.get("risk", 0.0),
        playbook=efs.get("playbook", 0.0),
    )

    # 위 quarantine 가드를 통과 = 전부 화이트리스트 값(조용한 필터링 아님, 원본 그대로 기록).
    item = CandidateItem(
        symbol=bar.symbol,
        rank=ranked.rank,
        context_score=ranked.context_score,
        intraday_potential_score=ranked.intraday_potential_score,
        swing_context_score=ranked.swing_context_score,
        candidate_types=tuple(ranked.scored.classified.candidate_types),
        engine_family_scores=engine_family_scores,
        # W3-5: 접근 라우팅 재정렬된 진입권한(grant 확대 0·집합 불변·NEUTRAL/CONFLICT = 원 순서 byte-동일).
        allowed_playbooks=tuple(routed_playbooks),
        key_levels=key_levels,
        activation_required=tuple(ranked.activation_conditions),
        risk_flags=tuple(ranked.risk_flags),
        engine_votes=tuple(ranked.engine_votes),
        playbook_levels=playbook_levels,
        # 시총 사실값 스탬프(M4): KRX 스냅샷 외 소스(분봉/테스트 bar)는 0/NaN일 수 있음 →
        # 무효는 None(omit)으로 정직 강등(스키마가 양수 유한만 허용, 날조 금지).
        market_cap_krw=(
            bar.market_cap_krw
            if isinstance(bar.market_cap_krw, (int, float))
            and not isinstance(bar.market_cap_krw, bool)  # bool⊂int — 파서는 거부(파일 전체 abort 방지)
            and math.isfinite(bar.market_cap_krw) and bar.market_cap_krw > 0
            else None
        ),
        # ATR stamp(F2 측정 정합): 진입-일 완료봉 ATR14. 오프라인 EV 하네스의 실행 stop 재현 +
        # R2(7db21fe)부터 watcher chase 밴드 ATR 정규화가 라이브 소비(trade-affecting).
        # 무효는 None 정직 강등(스키마 양수 유한 강제·소비측은 부재 = base cap byte-identical).
        atr_at_scan=(
            float(bar.atr_14)
            if isinstance(bar.atr_14, (int, float)) and not isinstance(bar.atr_14, bool)
            and math.isfinite(bar.atr_14) and bar.atr_14 > 0 else None
        ),
        # 포착시점 가격/거래량 스탬프(DASH-2b): 스캔 순간 bar의 close/volume(사실값·관찰 메타·trade-inert).
        # 무효(0/NaN/음수)는 None으로 정직 강등(스키마가 양수 유한/≥0 정수만 허용, 날조 금지).
        capture_price=(
            float(bar.close)
            if math.isfinite(bar.close) and bar.close > 0 else None
        ),
        capture_volume=(
            int(bar.volume) if isinstance(bar.volume, int) and bar.volume >= 0 else None
        ),
        # 슬라이스 1b 매매 논리 메타(thesis_classifier 결정론 도출, trade-inert). thesis_text/state/
        # days_tracked는 thesis_store 전달(슬라이스 1b-2)이라 여기선 비움(None).
        thesis_type=thesis.thesis_type,
        style=thesis.style,
        eligible_sleeves=thesis.eligible_sleeves,
        invalidation=thesis.invalidation,
        expected_path=thesis.expected_path,
        do_not_chase_above=thesis.do_not_chase_above,
        thesis_text=((trec.thesis_text or None) if trec is not None else None),
        thesis_state=(trec.state.value if trec is not None else None),
        thesis_days_tracked=(trec.days_tracked if trec is not None else None),
        # 매매 시나리오(Action 슬라이스, trade-inert). 대시보드가 읽기만 — 스캐너가 계획 산출.
        scenario_entry=thesis.scenario_entry,
        scenario_stop=thesis.scenario_stop,
        scenario_target=thesis.scenario_target,
        scenario_rr=thesis.scenario_rr,
        scenario_basis=thesis.scenario_basis,
        scenario_stop_floor_source=thesis.scenario_stop_floor_source,
        scenario_gap_reason=thesis.scenario_gap_reason,
        # ST6: ScenarioTemplate id 스탬프(표시·관측). 해석=scan+primary playbook(ST1 동형).
        scenario_template_id=resolve_scenario_template(
            scan_strategy=ranked.scan_strategy,
            primary_playbook=select_primary_playbook(
                routed_playbooks, style=thesis.style,  # W3-5: 재정렬된 primary 와 정합
            ),
        ).template_id,
        # 동적 사다리 좌표(S0D S2, trade-inert 참고). place_dynamic_ladder(트레이더 동일 함수) 산출.
        ladder_leg1=ladder_leg1,
        ladder_leg2=ladder_leg2,
        ladder_leg_source=ladder_leg_source,
        # 소속 보드(KOSPI|KOSDAQ) 사실값 스탬프(안 B board별 레짐 라우팅 축). bar.board 는 페치 서브마켓
        # origin(krx_bar_provider). 화이트리스트 밖(테스트/비-KR bar)은 None 으로 정직 강등(파서가 무효
        # board 로 후보 전체를 quarantine 하지 않게 — market_cap_krw 무효값 강등과 동일 규율, 날조 금지).
        board=(bar.board if bar.board in BOARDS else None),
        # 2단 전략 라벨(S3 SL1a): 랭커가 도출한 provenance/진입 라벨을 그대로 전파(trade-inert 표시 메타).
        scan_strategy=ranked.scan_strategy,
        scan_strategies=ranked.scan_strategies,
        entry_strategy=entry_strategy,  # S5(G5): SCREENER primary = 언더레이 playbook 정합 재유도
        # 접근 성격 raw facts(W3-4·A-6 재료 절반): 위에서 조립한 값 재사용(재fetch/재compute 0).
        approach_facts=approach_facts,
        # 접근 라우팅 4분류(W3-5): classify_thesis 가 도출한 provenance(대시보드/측정 소비·additive).
        # None=미판정(재료 부재/NEUTRAL). CONFLICT 는 scenario_gap_reason=evidence_conflict 로 큐 미적재.
        approach_route=thesis.approach_route,
        # 후보 결정론 등급(S7(b) 꿀종목 선별층): 랭커 산출값을 그대로 전파(재산출 0·이원화 0).
        # trade-inert — 이 필드를 읽는 진입/사이징 경로는 없다(측정 없는 가중 금지).
        candidate_grade=ranked.candidate_grade,
    )
    return item, ladder_split_reason
