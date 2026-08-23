"""US-1 — 미장 스크린 **forward 판정 계약 등록부**(결과를 보기 전에 지표를 고정한다).

## 왜 정산보다 등록이 먼저인가

미장 가격 원장(``UsMarketOhlcvStore``)은 2026-08-23 에 신설돼 **완료 세션 축적이 이제 시작**이다.
그래서 +21거래일 forward 수익을 오늘 잴 수 있는 등재일은 하나도 없다. 그런데 지표를 나중에
정하면 "결과를 보고 유리한 지표로 갈아타기"(사후 선택 편의)가 구조적으로 가능해진다 — KR §SC-2 가
같은 이유로 판정 계약을 결과 확인 전에 못 박았다. 이 모듈은 그 규율의 미장 판이다: **스크린이
나올 때마다 그날의 예측을 계약과 함께 등록**하고, 정산은 표본이 도래한 뒤 후속 슬라이스가 한다.

## 판정 계약 (결과 확인 **전** 고정 — 2026-08-23)

* **primary = +21거래일 · ``NEXT_OPEN_TO_CLOSE`` · 전 단면 rank-IC(Spearman)** — KR §SC-2 와 같다.
  두 시장에서 다른 지표를 쓰면 "미장이 국장보다 낫다"를 비교할 근거가 사라진다.
* 판정 시점 = **월 단위 독립 관측 12개**(≈1년) 축적 후 mean IC 의 t ≥ 2. 그 전에는 어떤 방향도
  결론이 아니다(겹치는 21일 창은 서로 독립이 아니므로 월 1관측으로 환산해 센다).
* secondary(참고) = 5분위 스프레드 · +5/+63 지평 · 상위/중위 2군 비교.
* 이 계약을 바꾸려면 사유를 ``us_flow/plan.md`` 에 등재해야 한다.

## 계약 동결 (소급 변경 차단 — 2026-08-23 quant 감사 A5)

계약을 사후에 갈아끼우면 위 규율이 통째로 무의미해진다(등록은 구 계약으로 해놓고 판정만 새 계약으로
하면 그게 곧 사후 선택이다). 그래서 두 겹으로 막는다.

1. **등록 항목마다 ``contract_hash``** — 그 등재일의 예측이 **어느 계약 아래에서** 이뤄졌는지 항목이
   스스로 들고 있다. 문서 상단 계약이 바뀌어도 옛 항목의 결속은 남는다.
2. **문서 레벨 계약은 첫 기록 시 동결** — 이후 다른 계약으로 쓰려 하면 :class:`UsForwardContractChanged`
   로 **fail-loud** 한다. 정말 바꿔야 하면 호출자가 ``allow_contract_change=True`` 를 명시해야 하고,
   그때 ``contract_revision`` 이 1 오르며 구 계약은 ``contract_history`` 에 보존된다(등록 항목의
   ``contract_hash`` 로 어느 항목이 어느 revision 소속인지 추적 가능).

``frozen_at`` 은 리터럴이 아니라 **그 계약이 이 문서에 처음 기록된 날**이다 — 코드에 날짜를 박아
두면 계약을 바꾼 뒤에도 옛 날짜가 남아 "그때 고정했다"는 거짓이 된다.

## 이 파일이 담는 것 / 담지 않는 것

담는 것 = 등재일별 **예측 등록**(어느 스냅샷을, 어느 계약으로, 상위 N 은 누구였나)과 각 지평의
``PENDING`` 사유. 담지 **않는** 것 = 전 단면 점수 사본이다 — 그것은 스냅샷 파일이 이미 갖고
있고(전 종목 행), 두 곳에 두면 정산이 어느 쪽을 믿을지 갈린다. 정산기는 등록부의 ``snapshot_file``
을 따라가 그날의 cross-section 을 원본에서 읽는다.

## 정직 규약

* 정산이 **아직 구현되지 않았다**는 사실을 ``settlement.implemented=false`` + 사유로 파일에 각인
  한다. 화면이 "측정 0건"을 "측정했더니 효과 없음"으로 오독하지 않게 하기 위함이다.
* 등록은 upsert 다(같은 등재일 재실행 = 그 항목만 교체). 스냅샷이 남아 있으므로 어떤 항목도
  스냅샷에서 재생 가능하다 — 원장이 아니라 파생물이다.
"""
from __future__ import annotations

import hashlib
import json
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from trade.shared.contracts.core_screen import FAMILY_MOMENTUM, CoreScreenSnapshot
from trade.shared.paths import us_core_screen_forward_path
from trade.shared.utils.atomic_json import read_json_or_none, write_json

US_CORE_SCREEN_FORWARD_SCHEMA = "us_core_screen_forward.v1"

# 측정 지평(거래일) — 주·월·분기 상당(KR DEFAULT_HORIZONS 와 같은 축).
DEFAULT_HORIZONS: tuple[int, ...] = (5, 21, 63)

PRIMARY_HORIZON_DAYS = 21
BASIS_NEXT_OPEN_TO_CLOSE = "NEXT_OPEN_TO_CLOSE"
PRIMARY_ESTIMATOR = "rank_ic_spearman"
REQUIRED_MONTHLY_OBSERVATIONS = 12
SCORE_LAYER = "L1"

STATUS_PENDING = "PENDING"

_SETTLEMENT_BLANK_REASON = (
    "정산 미구현 — 미장 per-date OHLCV 원장(us_market_ohlcv_history)이 2026-08-23 신설이라 "
    "+21거래일 지평이 도래한 등재일이 아직 없다. 등록만 하고 판정은 후속 슬라이스가 한다."
)


class UsForwardContractChanged(ValueError):
    """동결된 판정 계약과 다른 계약으로 쓰려 했다 — 조용한 소급 변경 대신 fail-loud."""


@dataclass(frozen=True)
class UsForwardRegistration:
    """한 등재일의 예측 등록 1건 — 무엇을 언제 어떤 기준으로 판정할지."""

    screen_date: str
    generated_at_utc: str
    price_asof: str
    snapshot_file: str
    universe_count: int
    ranked_count: int
    top_n: int
    top_symbols: tuple[str, ...]
    horizons: tuple[int, ...] = DEFAULT_HORIZONS
    contract_hash: str = ""
    contract_revision: int = 1
    # 표본 구성 사실(감사 A6) — 축이 몇 개 살아 있는 단면이었나. 이것 없이 등록만 쌓으면 모멘텀
    # 0% 단면과 22% 단면이 한 표본으로 섞여, 나중에 잰 IC 가 무엇의 IC 인지 말할 수 없게 된다.
    families_present_counts: Mapping[str, int] = field(default_factory=dict)
    momentum_coverage_pct: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "screen_date": self.screen_date,
            "generated_at_utc": self.generated_at_utc,
            "price_asof": self.price_asof,
            "snapshot_file": self.snapshot_file,
            "universe_count": self.universe_count,
            "ranked_count": self.ranked_count,
            "top_n": self.top_n,
            "score_layer": SCORE_LAYER,
            "contract_hash": self.contract_hash,
            "contract_revision": self.contract_revision,
            "families_present_counts": dict(sorted(self.families_present_counts.items())),
            "momentum_coverage_pct": self.momentum_coverage_pct,
            "top_symbols": list(self.top_symbols),
            "horizons": [
                {
                    "horizon_days": days,
                    "status": STATUS_PENDING,
                    "pending_reason": (
                        f"등재일 +{days}거래일 종가 미도래 또는 정산 미구현"
                    ),
                }
                for days in self.horizons
            ],
        }


def judgment_contract_terms() -> dict[str, Any]:
    """판정 계약의 **내용**(동결 대상). ``frozen_at``·revision 같은 기록 메타는 포함하지 않는다."""
    return {
        "primary_horizon_days": PRIMARY_HORIZON_DAYS,
        "primary_basis": BASIS_NEXT_OPEN_TO_CLOSE,
        "primary_estimator": PRIMARY_ESTIMATOR,
        "required_monthly_observations": REQUIRED_MONTHLY_OBSERVATIONS,
        "secondary": [
            "quintile_spread_q1_q5",
            "horizon_5d",
            "horizon_63d",
            "top_vs_control_median",
        ],
        "note": (
            "월 독립관측 12개 축적 후 mean IC 의 t ≥ 2 로 판정한다. 그 전 표본으로 방향을 "
            "말하지 않는다. 지표 변경은 us_flow/plan.md 에 사유 등재 필수."
        ),
        "cohort_note": (
            "축 구성 국면이 바뀌면(예: 모멘텀 결측 100% → 0%) 그 전후는 서로 다른 신호이므로 "
            "관측 카운터를 분리해 센다 — 항목의 families_present_counts·momentum_coverage_pct 가 "
            "그 분리 키다. 두 국면을 한 표본으로 합쳐 t 를 만들지 않는다."
        ),
    }


def contract_hash(terms: Mapping[str, Any]) -> str:
    """계약 내용의 정본 해시 — 등록 항목이 이 값으로 자기 계약에 결속된다."""
    encoded = json.dumps(terms, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return "us-fwd-contract-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def judgment_contract(
    *, frozen_at: str = "", revision: int = 1
) -> dict[str, Any]:
    """파일 상단에 실리는 계약 = 내용 + 동결 기록(해시·최초 동결일·revision).

    ``frozen_at`` 은 **문서가 이 계약을 처음 기록한 날**이고 호출자(등록기)가 넘긴다 — 코드에
    리터럴로 박으면 계약을 바꾼 뒤에도 옛 날짜가 남아 거짓이 된다(감사 A5).
    """
    terms = judgment_contract_terms()
    return {
        **terms,
        "contract_hash": contract_hash(terms),
        "contract_revision": revision,
        "frozen_at": frozen_at,
    }


def registration_from_snapshot(
    snapshot: CoreScreenSnapshot,
    *,
    snapshot_file: str | Path,
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    contract_hash_value: str = "",
    contract_revision: int = 1,
) -> UsForwardRegistration:
    """스냅샷 → 등록 1건. 상위 N 심볼만 싣는다(전 단면 사본은 스냅샷이 소유)."""
    families = dict(snapshot.family_row_counts)
    momentum_rows = families.get(FAMILY_MOMENTUM)
    return UsForwardRegistration(
        screen_date=snapshot.trading_date,
        generated_at_utc=snapshot.generated_at_utc,
        price_asof=snapshot.price_asof,
        snapshot_file=str(snapshot_file),
        universe_count=snapshot.universe_count,
        ranked_count=snapshot.ranked_count,
        top_n=snapshot.top_n,
        top_symbols=tuple(row.symbol for row in snapshot.top()),
        horizons=tuple(horizons),
        contract_hash=contract_hash_value or contract_hash(judgment_contract_terms()),
        contract_revision=contract_revision,
        families_present_counts=families,
        momentum_coverage_pct=(
            round(100.0 * momentum_rows / snapshot.ranked_count, 4)
            if momentum_rows is not None and snapshot.ranked_count
            else None
        ),
    )


def read_us_forward_report(path: str | Path) -> dict[str, Any] | None:
    """등록부 판독. 부재·손상·스키마 불일치는 ``None``(빈 정상으로 위장하지 않는다)."""
    try:
        raw = read_json_or_none(path)
    except (OSError, ValueError, TypeError):
        return None
    if not isinstance(raw, dict) or raw.get("schema") != US_CORE_SCREEN_FORWARD_SCHEMA:
        return None
    return raw


def _frozen_contract(
    existing: Mapping[str, Any] | None,
    *,
    generated_at_utc: str,
    allow_contract_change: bool,
) -> tuple[dict[str, Any], list[Mapping[str, Any]]]:
    """(이번에 쓸 계약, 보존할 구 계약 이력) — 첫 기록 시 동결하고 이후 변경은 fail-loud.

    구 문서(계약 해시 이전 판)는 해시가 없으므로 **내용 비교**로 같은 계약인지 본다 — 같으면 그
    문서의 ``frozen_at`` 을 이어받아 최초 동결일을 보존하고, 다르면 변경으로 판정한다.
    """
    terms = judgment_contract_terms()
    digest = contract_hash(terms)
    prior = existing.get("contract") if isinstance(existing, Mapping) else None
    history = [
        item for item in (existing or {}).get("contract_history", [])
        if isinstance(item, Mapping)
    ]
    if not isinstance(prior, Mapping):
        return judgment_contract(frozen_at=generated_at_utc[:10], revision=1), history
    prior_hash = str(prior.get("contract_hash") or "")
    prior_terms = {key: prior.get(key) for key in terms}
    unchanged = prior_hash == digest if prior_hash else prior_terms == terms
    prior_revision = prior.get("contract_revision")
    revision = prior_revision if isinstance(prior_revision, int) and prior_revision >= 1 else 1
    if unchanged:
        frozen = str(prior.get("frozen_at") or "") or generated_at_utc[:10]
        return judgment_contract(frozen_at=frozen, revision=revision), history
    if not allow_contract_change:
        raise UsForwardContractChanged(
            "판정 계약이 동결값과 다르다 — 결과를 본 뒤 지표를 갈아끼우는 경로를 막는다. "
            f"기존 revision={revision} hash={prior_hash or 'n/a'} · 새 hash={digest}. "
            "정말 바꾸려면 us_flow/plan.md 에 사유를 등재하고 allow_contract_change=True 로 "
            "호출한다(구 revision 등록은 그대로 보존된다)."
        )
    return (
        judgment_contract(frozen_at=generated_at_utc[:10], revision=revision + 1),
        [*history, dict(prior)],
    )


def register_us_core_screen_forward(
    snapshot: CoreScreenSnapshot,
    *,
    learning_dir: str | Path,
    snapshot_file: str | Path,
    generated_at_utc: str,
    horizons: Sequence[int] = DEFAULT_HORIZONS,
    allow_contract_change: bool = False,
) -> Path:
    """그날의 스크린 예측을 등록부에 upsert 하고 파일 경로를 돌려준다(atomic write).

    같은 등재일이 이미 있으면 **그 항목만** 교체한다 — 하루에 스크린을 두 번 돌리면 나중 것이
    그날의 등록이다(스냅샷도 같은 규칙으로 덮인다). 다른 등재일 항목은 손대지 않는다.

    문서 레벨 계약은 첫 기록 시 동결된다. 코드의 계약이 그와 달라지면
    :class:`UsForwardContractChanged` 로 멈추고, ``allow_contract_change=True`` 일 때만
    ``contract_revision`` 을 올리며 구 계약을 ``contract_history`` 에 보존한다 — 이미 등록된
    항목들은 자기 ``contract_hash`` 를 그대로 갖고 있어 어느 계약 아래 예측인지 잃지 않는다.
    """
    path = us_core_screen_forward_path(learning_dir)
    existing = read_us_forward_report(path)
    contract, history = _frozen_contract(
        existing, generated_at_utc=generated_at_utc,
        allow_contract_change=allow_contract_change,
    )
    registrations: list[Mapping[str, Any]] = []
    if existing is not None and isinstance(existing.get("registrations"), list):
        registrations = [
            item for item in existing["registrations"]
            if isinstance(item, Mapping) and item.get("screen_date") != snapshot.trading_date
        ]
    registrations.append(
        registration_from_snapshot(
            snapshot,
            snapshot_file=snapshot_file,
            horizons=horizons,
            contract_hash_value=str(contract["contract_hash"]),
            contract_revision=int(contract["contract_revision"]),
        ).to_dict()
    )
    registrations.sort(key=lambda item: str(item.get("screen_date", "")))
    path.parent.mkdir(parents=True, exist_ok=True)
    payload: dict[str, Any] = {
        "schema": US_CORE_SCREEN_FORWARD_SCHEMA,
        "market": snapshot.market,
        "generated_at_utc": generated_at_utc,
        "contract": contract,
        "settlement": {
            "implemented": False,
            "blank_reason": _SETTLEMENT_BLANK_REASON,
            "owner": "us_flow/plan.md — US-1 후속(가격 원장 축적 후)",
        },
        "screen_count": len(registrations),
        "measured_cell_count": 0,
        "registrations": registrations,
    }
    if history:
        payload["contract_history"] = [dict(item) for item in history]
    write_json(path, payload)
    return path


__all__ = [
    "BASIS_NEXT_OPEN_TO_CLOSE",
    "DEFAULT_HORIZONS",
    "PRIMARY_ESTIMATOR",
    "PRIMARY_HORIZON_DAYS",
    "REQUIRED_MONTHLY_OBSERVATIONS",
    "SCORE_LAYER",
    "STATUS_PENDING",
    "US_CORE_SCREEN_FORWARD_SCHEMA",
    "UsForwardContractChanged",
    "UsForwardRegistration",
    "contract_hash",
    "judgment_contract",
    "judgment_contract_terms",
    "read_us_forward_report",
    "register_us_core_screen_forward",
    "registration_from_snapshot",
]
