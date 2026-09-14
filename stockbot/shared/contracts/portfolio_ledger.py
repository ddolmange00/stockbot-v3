"""KP-2b — 포트폴리오 **목표(target)** 원장 계약.

## 왜 있나 (2026-08-03 실측이 만든 구멍)

지금 코드에는 **상한(cap)만** 있다 — ``trade/risk/portfolio_gates.py`` 의 gross 노출 캡,
``trade/risk/portfolio_allocator.py`` 의 R 예산 배분, ``RiskSizer.params.max_position_pct`` 의 단일
포지션 notional 캡. 전부 "여기까지만"이고 "**여기로 간다**"가 없다. 목표비중이 없으면 드리프트도
리밸런스도 정의되지 않는다(무엇에서 얼마나 벗어났는지가 성립하지 않는다).

이 모듈이 그 목표를 계약으로 만든다: 어떤 종목을 총자본의 몇 %로 들고 갈 것인가 · 그 편입은 어떤
리서치 산출물을 근거로 했는가 · **어떤 조건에서 팔 계획인가**(KP-5a :class:`ExitThesis`) ·
제거·감축은 어떤 사유였는가 · 리밸런스는 무엇에서 무엇으로 갔는가.

## 경계 (이 모듈이 하지 **않는** 것 — KP-3 소관)

드리프트에서 **주문을 만들지 않는다** · allocator·risk 에 배선되지 않는다 · 집중 캡을 집행하지
않는다 · 현금 도착 적립을 돌리지 않는다. 여기 있는 것은 계약 타입·영속·순수 계산 함수뿐이고
주문 경로를 import 하지 않는다(``trade/shared`` 기저 규약 — 상위 레이어 비의존).

## 표면 스냅샷 판독기들이 왜 여기 사는가 (DK-5 ⓐⓑ · 2026-08-17)

파일 맨 아래 두 함수는 이 원장 파일이 아니라 **표면 스냅샷**을 읽는다:

  · :func:`sector_by_symbol`          종목 → 섹터 색인(집중도의 **분류 축**)
  · :func:`position_row_market_value` 보유 1행 → 평가금액·단가·수량·단가 basis(집중도의 **분자**)

그런데도 여기 사는 이유는 둘의 소비 목적이 같은 **섹터 노출·집중도 축**이고, 그 축의 임계 상수
(:data:`SINGLE_NAME_ENTRY_CAP_FRAC`·:data:`CONCENTRATED_NAME_FRAC`·
:data:`CONCENTRATED_TOTAL_CAP_FRAC`)가 이 모듈에 있기 때문이다 — 임계와 판독이 한 계약에 모여야
"같은 보유가 화면과 LLM 에서 다르게 판정"되지 않는다. 특히 단가 사다리는 한 단만 갈라져도 같은
보유가 두 표면에서 **다른 크기**가 되어 비중·HHI·캡 관측이 통째로 어긋난다. 같은 관례가 이미
:func:`trade.shared.contracts.core_book.read_live_marks` 에 있다(자기 원장이 아닌 ``marks.json`` 을
읽되 집행·회계·표시가 같은 값을 보게 하려고 계약 안에 둔다).

소비자는 :mod:`dashboard.portfolio_reader`(화면)와 :mod:`trade.application.desk_trader_advisor`
(LLM 사실시트) 둘이고, 2026-08-16 까지 두 판독기 모두 각 계층에 **두 벌씩** 있었다(테스트 대조가
이원화 가드였다). ⚠️ ``equity_curve`` producer 는 같은 단가 사다리를 걷지만 여기로 합치지 않는다 —
입력이 표면 행이 아니라 **원장 객체**(position dict + record ``last_seen_price``)라 필드 이름부터
다르다. 규약 동일성은 양쪽 docstring 의 상호참조로 각인한다.

## 원장 구조 (저널 = SSOT · 스냅샷 = 파생)

  · ``portfolio_events.jsonl`` = append-only 사건 저널. 편입·제거·재목표·리밸런스가 일어난 **사실**
    이고 이것이 SSOT 다.
  · ``portfolio_targets.json``  = 현재 목표 집합 스냅샷(파생). 읽기 편의를 위한 투영이지 진실의
    출처가 아니다.

⚠️ **두 원장의 상호 강제는 여전히 없다**: :func:`save_target_set` 이 대응 사건의 존재를 요구하지
않고, :func:`append_ledger_event` 도 스냅샷을 갱신하지 않는다. 쓰기 경로가 보장하는 것은 사건마다
찍히는 ``revision`` 각인 하나뿐이다. 그 둘이 실제로 맞는지는 **읽기 시점에 대조**한다 —
:func:`reconcile_targets_with_journal` (KP-3a) 이 저널을 replay 해 스냅샷과 대조하고 MATCH/GAP/
UNKNOWN 을 낸다. 계보 = KP-2a 실사고(스칼라 증분 누적기가 도입 이전 청산을 영원히 잃었는데 스칼라
하나만 보면 아무 신호도 나지 않았다 — ``equity_curve`` 모듈 참조): **대조하지 않는 원장은 조용히
틀린다**. 센서는 판정만 하고 값은 절대 고치지 않는다(조용히 맞추면 "언제부터 틀렸는지"를 잃는다).

복원은 별도 함수다(KP-3b): :func:`rebuild_target_set_from_journal` 이 저널을 재생해 **스냅샷을 다시
만든다**(순수 계산 — 저장은 호출자 몫). 센서가 "어긋났다"를 말하고 이 함수가 그것을 되돌린다. 쓰기
경로(worker)는 매 적용 전에 스냅샷이 저널보다 뒤처졌는지 보고 뒤처졌으면 먼저 복원하므로, 저널
append 와 스냅샷 save 사이의 크래시 창이 다음 요청에서 스스로 닫힌다. 복원은 저널이 **자기일관**일
때만 한다 — 모순(중복 ADD·근거 없는 REMOVE)·구 사건(sleeve 부재)이면 추측하지 않고 fail-loud.

## 시장 범위 (KR·KRW 전용)

이 원장은 **KR 시장·KRW 기준** 포트폴리오의 목표를 담는다: 비중 분모(``equity_krw``)·보유가치·
세금 문턱(거래세 0.20%)이 전부 KR 기준이다. 미장 목표는 ``us_flow`` 별도 트랙이 소유하며 이 원장에
섞지 않는다(한 파일에 두 통화의 비중이 들어가면 합계 자체가 무의미해진다). 다만 **심볼 포맷은
강제하지 않는다** — KR 종목코드 체계(6자리 숫자 외 우선주·ETN·스팩 등)를 전수 확인하지 않았으므로
정규식으로 좁히면 정당한 종목이 거부된다(원칙 A: 확인 못 한 것은 강제하지 않는다).

## 북극성 (방향 벡터 · 성과 판정 기준 아님)

봇 정체성은 포트폴리오 운용이고 목표 라벨은 KR 지수 +100% / US +200% 다. 이 수치는 **방향
벡터**이지 달성 여부로 전략을 판정하는 기준이 아니다 — 역사 상한이 메달리온 수수료 전 연 66%·후
39% [C] 로 위 라벨은 그 상한을 넘는다(``flow_V2/strategy/plan.md`` §KP 냉정 좌표). 성과 판정은
사전 고정 기준 + 실측 표본으로만 한다(원칙 E).
"""
from __future__ import annotations

import contextlib
import json
import logging
import math
import re
from collections.abc import Iterator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.candidate_schema import SLEEVES
from stockbot.shared.paths import portfolio_events_path, portfolio_targets_path
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    append_jsonl,
    read_json_state,
    write_json,
)
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.time_utils import market_trading_date


class PortfolioLedgerError(ValueError):
    """포트폴리오 목표·원장 계약 위반. 조용한 강등 대신 항상 fail-loud."""


PORTFOLIO_TARGETS_SCHEMA = "portfolio_targets.v1"
PORTFOLIO_EVENT_SCHEMA = "portfolio_ledger_event.v1"

# run 파티션 모드 allowlist = ``stockbot/infra/runtime/run_mode.RunMode`` 값 집합의 **사본**이다
# (stockbot/shared 는 기저라 infra 를 import 할 수 없다 — 값 드리프트는 test_portfolio_ledger 의
# drift lock 이 RunMode 를 직접 import 해 잡는다). 자유 문자열을 허용하면 ①대소문자 변형
# ("Live"/"live")이 macOS 의 대소문자 무시 파일시스템에서 **같은 파일에 섞여 append** 되고
# ②오타 모드가 조용히 새 파티션을 만들어 원장이 갈라진다.
LEDGER_MODES = frozenset({"live", "paper", "counterfactual"})

# 북극성 라벨(성과 판정 기준 아님 — 모듈 docstring 참조). 문자열로 두는 이유 = 이 값으로 무엇도
# 계산하지 않기 위해서다(수치 상수면 언젠가 임계로 쓰인다).
NORTH_STAR_DIRECTION_LABEL: dict[str, str] = {"KR": "지수 대비 +100%", "US": "지수 대비 +200%"}
NORTH_STAR_CEILING_NOTE = (
    "역사 상한 = 메달리온 수수료 전 연 66%·후 39% [C]. 위 라벨은 그 상한을 넘으므로 방향 벡터로만 "
    "쓰고, 성과 판정은 사전 고정 기준 + 실측 표본으로 한다."
)

# ── 자본 버킷 (core = 장기 모아가기 · satellite = 단타) ────────────────────────────────
CAPITAL_BUCKET_CORE = "CORE"
CAPITAL_BUCKET_SATELLITE = "SATELLITE"
# sleeve → 자본 버킷. sleeve 축(어느 팀이 다루나)과 자본 축(어느 지갑에서 나가나)은 다른 축이라
# 이 매핑이 유일 접점이다. DAY/SWING 은 같은 satellite 예산을 공유하되, 그 예산 안에서 별도
# **지평 슬리브**로 분리 계상된다(``stockbot.portfolio.regime_plan.split_attack_budget`` — 공격 예산을
# DAY/SWING 으로 additive 분해). 자본 버킷 축은 여기서 2종 그대로다.
SLEEVE_CAPITAL_BUCKET: dict[str, str] = {
    "CORE": CAPITAL_BUCKET_CORE,
    "DAY": CAPITAL_BUCKET_SATELLITE,
    "SWING": CAPITAL_BUCKET_SATELLITE,
}
if set(SLEEVE_CAPITAL_BUCKET) != set(SLEEVES):
    raise RuntimeError(
        "SLEEVE_CAPITAL_BUCKET must cover every candidate_schema.SLEEVES member "
        "(sleeve 하나가 예산 버킷 없이 남으면 satellite 상한 검증이 그 sleeve 를 통째로 놓친다): "
        f"missing={sorted(set(SLEEVES) - set(SLEEVE_CAPITAL_BUCKET))} "
        f"extra={sorted(set(SLEEVE_CAPITAL_BUCKET) - set(SLEEVES))}"
    )

# core 여유분 하한 = 총자산의 50%(§KP 운용 루프 ① — Quisenberry 2003 · Bouchey 2017 [C]. 80/20 류
# 고정비율은 1차 근거가 없어 채택하지 않는다).
# ⚠️ **이 계약이 실제로 강제하는 것은 "satellite 목표 합 ≤ 1 - 이 값"뿐이다.** "core 투자비중이
# 50% 에 도달했나"는 여기서 검증하지 않는다 — 축적 초기(목표 3종목 15%)에 하드 플로어를 걸면
# 정당한 sparse 목표 집합이 전부 거부되기 때문이다. core 비중을 실제로 채우는 것은 KP-3 적립
# 루프(현금 도착 즉시 최대 언더웨이트 투입)의 **진행형 목표**다. 그래서 여기의 미배분 잔여 현금은
# plan §① 이 금지한 dry powder(시장 타이밍을 노린 의도적 현금 보유)가 아니라 **적립 대기분**이다.
CORE_MIN_TOTAL_FRAC = 0.50

# satellite(단타) 기본 **예산**. 위 satellite 상한(0.50 = 구조적 최대 허용치)과 다른 층이다 —
# 상한은 "여기 넘으면 계약 위반", 이 값은 "평상시 이만큼만 쓴다"이고 항상 상한보다 훨씬 작다.
# **자본 % 로 정해진 값이 아니라** TE 예산 ÷ 단타 단독 TE 의 착지값이다(§KP 운용 루프 ①):
# TE 예산 1~2% ÷ 단독 TE 15~25%(추정) → 4~7% 구간이고, 라이브 엣지가 증명되기 전에는 그 **하단**을
# 쓴다. 실측(shadow 단독 TE)이 나오면 교체될 값이라 상수 직결 대신 :func:`bucket_budget_fracs` 의
# override 가능한 기본 인자로만 노출한다.
SATELLITE_DEFAULT_FRAC = 0.04

# KP-3b 편입 기본 목표비중 = 총자본 4%. §KP ③ 동일가중 20~25종목의 1/25 이고, 25종목 만석이면
# 합 100%(총합 ≤ 1.0 계약과 정확히 맞물린다) · 단일종목 캡 10% 대비 여유가 크다.
#
# ⚠️ **편입 때 기존 목표를 1/N 으로 재정규화(cascade)하지 않는 이유**: 재정규화는 편입 1건마다 기존
# 전 종목의 목표를 깎는 TARGET_RETARGET 감축을 만드는데, 그 감축의 사유가 :data:`REMOVE_REASONS`
# 어휘에 **없다**(펀더멘털·모멘텀·클러스터·유동성·무결성·thesis·세금·owner 지시 — "N 이 늘어서"는
# 그 어느 것도 아니다). 기계적 재정규화를 재량 매도 어휘로 적으면 원장이 "왜 줄였나"를 잃는다.
# 그래서 신규 편입은 **잔여 미배분분에서만** 가져오고 기존 목표는 건드리지 않는다.
#
# 측정 후 조정 대상이라 job 층이 caller-override 할 수 있는 기본값으로만 쓴다(상수 직결 금지).
DEFAULT_CORE_TARGET_WEIGHT_FRAC = 0.04

# 단일종목 진입 캡 = 총자본 10%. §KP 운용 루프 ③ "단일종목 진입 8~10% 캡" 의 **상단**이다.
# 평가익으로 자란 비중(15% 초과 시 10% 로 트림)은 여기서 다루지 않는다 — 승자 강제매도 금지가
# 걸린 런타임 규칙이라 KP-3 소관.
SINGLE_NAME_ENTRY_CAP_FRAC = 0.10

# UCITS 5/10/40 앵커: 5% 초과 종목들의 **합계** ≤ 40%(개별 10% 상한과 짝). 규제 원문에서 온 구조적
# 상한이지 측정된 최적값이 아니다 — 집중 폭주를 막는 바닥재로만 쓴다.
CONCENTRATED_NAME_FRAC = 0.05
CONCENTRATED_TOTAL_CAP_FRAC = 0.40

# 리밸런스 밴드 = 5/25 룰(Swedroe): 절대 5%p 또는 상대 25%(= target × 0.25) 중 **먼저 걸리는 쪽**
# → 적용 밴드 = min(둘). ⚠️ 단일종목 캡이 10% 라 상대 밴드는 항상 ≤ 2.5%p 이고, 그래서 종목 행에서는
# 사실상 **상대 밴드가 항상 먼저 걸린다**(절대 밴드는 target > 20% 이거나 caller 가 상대 밴드를
# 넓혔을 때만 바인딩되는 바깥 가드다). 둘 다 caller-override 기본값이다(측정 후 조정 대상).
DEFAULT_DRIFT_ABS_BAND_PP = 5.0
DEFAULT_DRIFT_REL_BAND_FRAC = 0.25

# 합계 비교 허용오차. 목표비중은 사람이 0.05 같은 십진수로 적는데 float 는 그것을 정확히 담지
# 못해 20종목 합이 1.0000000000000002 가 되기도 한다. 1e-9 = 자본 2천만원 기준 0.02원 — 그 잡음으로
# 계약을 거부하지 않되, 의미 있는 초과(0.0001 = 2천원)는 그대로 잡는다.
_SUM_EPSILON = 1e-9

# 드리프트 밴드(%p) 비교 허용오차. 비중은 float 나눗셈 산출이라 "정확히 경계"가 마지막 자리에서
# 흔들린다(3.0%p 가 2.9999999999999996 이 되는 식) — 그 잡음으로 밴드 판정이 매일 깜빡이면
# 제안·집행이 같이 깜빡인다. %p 단위라 비중 epsilon 보다 두 자리 크게 잡는다(1e-7%p = 자본
# 2천만원 기준 0.02원 수준).
_PP_EPSILON = 1e-7

# ── 편입 게이트 provenance ────────────────────────────────────────────────────────────
# 목표는 리서치 데스크 산출물에서만 나온다. 사람이 "그냥 사고 싶어서" 만든 목표는 계약상 불가.
ADMISSION_SOURCES = frozenset({"COMPANY_ANALYSIS", "CANDIDATE_FILE"})

# 편입·증액 사유 어휘. §KP 운용 루프 ② 종목 선정 축(복합 z-score 구성요소)의 라벨이고 **점수가
# 아니다** — 랭킹·사이징 입력이 아니라 원장에 남는 계약 라벨이다(candidate_schema 어휘 규율 동형).
ADMIT_REASONS = frozenset({
    "quality_composite",        # GP/A · QMJ
    "value_composite",          # E/P·CF/P·S/P·B/P 산업내
    "momentum_intermediate",    # KR 12-7 중간모멘텀(Jang 2017·Shin 2017)
    "momentum_12_1",            # US 12-1
    "low_asset_growth",         # 투자(자산성장 역)
    "dividend_tax_qualified",   # KR 배당성향 ≥40%·미감소 = 분리과세 적격(2026~2028 한시·직접보유)
    "core_accumulation",        # core sleeve 장기 모아가기 편입
    "satellite_tactical",       # satellite(단타) sleeve 전술 편입
    "owner_directive",
})

# 제거·감축 사유 어휘(기계 전용 경로). §KP 운용 루프 ⑥·⑧.
#
# :data:`REASON_THESIS_TARGET_REACHED`(KP-5a 신설) = **편입 때 서명한 계획의 실행**이다. 아래
# :data:`FORBIDDEN_REMOVE_INPUTS` 가 막는 "가격이 올라서 판다"(수익률 순위·평단 대비를 매도 시점에
# 즉석 입력으로 쓰는 것)와 **다른 축**이다 — Akepanidtaworn(JF 2023 [C])이 잰 기관의 -80bp 결함은
# *무계획* 현저성 매도이지 사전 계획된 익절이 아니다(§운용 철학 재정의 2항, owner 2026-08-04).
# 그래서 이 사유를 쓰려면 그 목표가 **편입 시점에** :class:`ExitThesis` 로 원장에 박혀 있어야 하고
# (ADMIT 의무화 = job 층), 도달 판정·집행은 KP-5b(``core_rebalance._execute_exit_theses``) 소관이다.
# 이 어휘 자체는 그 판정을 하지 않는다.
REASON_THESIS_TARGET_REACHED = "thesis_target_reached"
REMOVE_REASONS = frozenset({
    "fundamental_deterioration",
    "momentum_bottom_decile",
    "cluster_cap_exceeded",
    "liquidity_degraded",
    "data_integrity",
    "thesis_invalidated",
    REASON_THESIS_TARGET_REACHED,
    "tax_threshold_met",
    "owner_directive",
})

# 🔴 매도 사유 **라벨** 차단. 기관 트레이더도 매도 결정에서 연 -80bp 를 잃고(Akepanidtaworn,
# Journal of Finance 2023 [C]), 원인은 포폴 내 수익률 순위·평단 대비 같은 **현저성 휴리스틱**이다
# (Ben-David & Hirshleifer V자 [C]). 어휘에서 빼기만 하면 "unknown reason" 으로 뭉뚱그려져 왜
# 막혔는지가 사라지므로, 별도 집합으로 명시해 전용 사유 메시지로 거부한다(전 kind 공통).
# ⚠️ **이것은 라벨 층의 차단이다** — 원장에 그 사유를 적을 수 없게 할 뿐, 그 값을 계산에 쓰는 것을
# 물리적으로 막지는 못한다(누군가 평단을 보고 매도한 뒤 사유만 `thesis_invalidated` 로 적을 수
# 있다). 입력 차단의 최종 집행은 KP-3 매도 결정 함수의 **시그니처**(평단·pnl 순위를 애초에 인자로
# 받지 않는 것)가 소유한다.
FORBIDDEN_REMOVE_INPUTS = frozenset({
    "pnl_rank",
    "price_vs_avg_entry",
    "unrealized_loss",
    "unrealized_gain",
})
if FORBIDDEN_REMOVE_INPUTS & (ADMIT_REASONS | REMOVE_REASONS):
    raise RuntimeError(
        "FORBIDDEN_REMOVE_INPUTS 가 허용 어휘와 겹친다 — 하드 차단이 무력화된다: "
        f"{sorted(FORBIDDEN_REMOVE_INPUTS & (ADMIT_REASONS | REMOVE_REASONS))}"
    )

# ── exit thesis (KP-5a — 편입 시 계획을 계약으로 박는다) ──────────────────────────────
# 도달 시 무엇을 하나. 두 가지뿐인 이유 = 이 값이 **집행 분기**(KP-5b)라서다 — 자유 문자열이면
# 소비자가 매번 파싱 규칙을 만들고, 3번째 선택지("일부 트림 %")는 비율을 함께 받아야 하는 다른
# 계약이라 지금 만들지 않는다(측정 후 필요하면 그때 필드와 함께 늘린다).
EXIT_ACTION_TRIM_TO_HALF = "TRIM_TO_HALF"   # 목표가 도달 → 목표비중 절반으로 축소
EXIT_ACTION_FULL_EXIT = "FULL_EXIT"         # 목표가 도달 → 목표 제거(전량 청산)
EXIT_THESIS_ACTIONS = frozenset({EXIT_ACTION_TRIM_TO_HALF, EXIT_ACTION_FULL_EXIT})
# 기본 선택 = 절반 축소. 목표가 도달을 곧바로 전량 청산으로 두면 §KP ③ "승자 강제매도 금지"와
# 정면으로 부딪힌다(목표가는 계획이지 상단의 끝이 아니다) — 전량은 사람이 명시로 고르게 한다.
# 계약이 이 값으로 무엇을 판정하지는 않는다(화면 프리필 기본값을 계약이 소유할 뿐).
DEFAULT_EXIT_ACTION = EXIT_ACTION_TRIM_TO_HALF

# 재평가 기한 기본값 = 90일. §KP 운용 루프 ④ "모멘텀 점수 월간·**재구성 분기**" 의 분기(≈90 달력일)
# 이고, 이 값은 **화면 프리필**이지 임계가 아니다(무엇도 이 값으로 판정하지 않는다 — 기한은 선택
# 필드이고 None 이면 "기한 없음"이다).
DEFAULT_REVIEW_HORIZON_DAYS = 90
# 상한은 오타 방어다(900 을 9000 으로 치는 것). 10년 넘는 "재평가 기한"은 기한이 아니다.
MAX_REVIEW_HORIZON_DAYS = 3650
# 자유문 길이 상한. 사람이 적는 논지·무효화 조건이라 형식을 강제하지 않지만, 원장 한 줄이 무한정
# 커지면 저널 판독·화면 렌더가 그 한 줄에 끌려간다(job ``detail`` 300자 관례의 형제 — 여기는 계획
# 본문이라 더 길게 잡는다).
MAX_THESIS_NOTE_CHARS = 500

# ── 원장 사건 종류 ────────────────────────────────────────────────────────────────────
EVENT_TARGET_ADD = "TARGET_ADD"
EVENT_TARGET_REMOVE = "TARGET_REMOVE"
EVENT_TARGET_RETARGET = "TARGET_RETARGET"
EVENT_REBALANCE_RECORD = "REBALANCE_RECORD"
LEDGER_EVENT_KINDS = frozenset({
    EVENT_TARGET_ADD, EVENT_TARGET_REMOVE, EVENT_TARGET_RETARGET, EVENT_REBALANCE_RECORD,
})

# ── 원장 판독 결과(MISSING ≠ UNREADABLE) ──────────────────────────────────────────────
LEDGER_PRESENT = "PRESENT"        # 목표 집합이 있다
LEDGER_MISSING = "MISSING"        # 파일 없음 = 아직 목표를 안 정했다(정상)
LEDGER_UNREADABLE = "UNREADABLE"  # 파일은 있는데 손상/계약 위반 = 빈 목표로 강등 금지

# ── 드리프트 판정 ─────────────────────────────────────────────────────────────────────
DRIFT_IN_BAND = "IN_BAND"
DRIFT_BAND_EXCEEDED = "BAND_EXCEEDED"
DRIFT_NOT_HELD = "NOT_HELD"        # 목표는 있는데 보유 0
DRIFT_UNTARGETED = "UNTARGETED"    # 보유는 있는데 목표 없음


# ══════════════════════════════════════════════════════════════════════════════════════
# 0. 공통 검증기 (전부 fail-loud — 무효값을 None·0 으로 강등하지 않는다)
# ══════════════════════════════════════════════════════════════════════════════════════

def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise PortfolioLedgerError(f"{name} must be a non-empty string, got {value!r}")
    return value


def _number(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise PortfolioLedgerError(f"{name} must be a number, got {value!r}")
    out = float(value)
    if not math.isfinite(out):
        raise PortfolioLedgerError(f"{name} must be finite, got {value!r}")
    return out


def _utc_stamp(value: object, name: str) -> str:
    """tz-aware ISO-8601 → **UTC 정규화된 canonical isoformat**. naive 는 거부.

    naive 스탬프는 나중에 어느 시각인지 복원할 수 없어 받지 않는다. tz-aware 라도 원문 오프셋을
    그대로 두면(``+09:00`` 과 ``+00:00`` 이 섞이면) **문자열 정렬 소비자**가 시간순을 잘못 읽는다 —
    같은 순간의 ``2026-08-03T11:00:00+09:00`` 이 ``2026-08-03T05:00:00+00:00`` 보다 뒤로 간다.
    그래서 값을 UTC 로 변환해 저장한다(정보 손실 0 — 같은 순간).
    """
    text = _text(value, name)
    try:
        stamp = datetime.fromisoformat(text)
    except ValueError as exc:
        raise PortfolioLedgerError(
            f"{name} must be an ISO-8601 timestamp, got {value!r}"
        ) from exc
    if stamp.tzinfo is None:
        raise PortfolioLedgerError(f"{name} must be timezone-aware, got {value!r}")
    return stamp.astimezone(UTC).isoformat()


# 달력일 형식. strptime 만으로는 "2026-8-3"·"2026-08-03 " 같은 변형이 통과해 문자열 키·정렬이
# 어긋난다(0-padding 을 정규식이 강제).
_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


def _calendar_date(value: object, name: str) -> str:
    """``YYYY-MM-DD`` 달력일. **거래일 여부는 검증하지 않는다**(휴장일 달력 주입이 없다)."""
    text = _text(value, name)
    if _DATE_RE.fullmatch(text) is None:
        raise PortfolioLedgerError(
            f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}"
        )
    try:
        datetime.strptime(text, "%Y-%m-%d")
    except ValueError as exc:
        raise PortfolioLedgerError(
            f"{name} must be a calendar date (YYYY-MM-DD), got {value!r}"
        ) from exc
    return text


def _symbol(value: object, name: str) -> str:
    """심볼 문자열. 앞뒤 공백은 **조용히 다듬지 않고 거부**한다.

    normalize 하면 ``"005930 "`` 과 ``"005930"`` 이 서로 다른 키로 원장·보유맵에 공존하다가
    드리프트에서 같은 종목이 NOT_HELD + UNTARGETED 두 행으로 갈라진다(= 정반대 지시 2개).
    """
    text = _text(value, name)
    if text != text.strip():
        raise PortfolioLedgerError(
            f"{name} must not have leading/trailing whitespace, got {value!r} "
            "(조용한 normalize 금지 — 같은 종목이 두 키로 갈라진다)"
        )
    return text


def _ledger_mode(value: object, name: str) -> str:
    """run 파티션 모드. :data:`LEDGER_MODES` allowlist 밖은 거부(대소문자 변형 포함)."""
    text = _text(value, name)
    if text not in LEDGER_MODES:
        raise PortfolioLedgerError(
            f"{name} must be one of {sorted(LEDGER_MODES)}, got {value!r}"
        )
    return text


def _weight(value: object, name: str, *, upper: float, allow_zero: bool = False) -> float:
    out = _number(value, name)
    if out < 0.0 or (out == 0.0 and not allow_zero):
        floor = ">= 0" if allow_zero else "> 0"
        raise PortfolioLedgerError(f"{name} must be {floor}, got {value!r}")
    if out > upper + _SUM_EPSILON:
        raise PortfolioLedgerError(f"{name} must be <= {upper}, got {value!r}")
    return out


def _forbidden_input_guard(code: str, name: str) -> None:
    """매도 입력 하드 차단. 어휘 미등록(unknown)과 **다른 사유**로 거부해야 왜 막혔는지가 남는다."""
    if code in FORBIDDEN_REMOVE_INPUTS:
        raise PortfolioLedgerError(
            f"{name}: 매도 입력에서 수익률 순위·평단 대비는 하드 차단 — {code!r} "
            "(Akepanidtaworn, Journal of Finance 2023 — 기관도 매도에서 연 -80bp, 원인 = 현저성 "
            "휴리스틱). 제거·감축 사유는 원장 어휘로만 쓴다 — 계획된 익절이면 편입 때 서명한 "
            f"계획의 도달(thesis_target_reached)로 남긴다: {sorted(REMOVE_REASONS)}"
        )


def _reason_codes(raw: object, name: str, vocabulary: frozenset[str], *,
                  allow_empty: bool = False) -> tuple[str, ...]:
    """사유 코드 tuple 검증. 금지 입력 → 전용 메시지 · 미등록 → unknown · 중복 → fail-loud."""
    if not isinstance(raw, tuple):
        raise PortfolioLedgerError(
            f"{name} must be a tuple (JSON list 는 from_dict 가 변환한다), got {type(raw).__name__}"
        )
    codes: list[str] = []
    for index, item in enumerate(raw):
        code = _text(item, f"{name}[{index}]")
        _forbidden_input_guard(code, f"{name}[{index}]")
        if code not in vocabulary:
            raise PortfolioLedgerError(
                f"{name}[{index}] unknown reason code {code!r} — allowed: {sorted(vocabulary)}"
            )
        codes.append(code)
    if len(set(codes)) != len(codes):
        raise PortfolioLedgerError(f"{name} has duplicates: {list(raw)!r}")
    if not codes and not allow_empty:
        raise PortfolioLedgerError(f"{name} must not be empty — 사유 없는 기록은 원장이 아니다")
    return tuple(codes)


def _tuple_from_json(raw: object, name: str) -> tuple:
    """JSON list → tuple(계약 타입). 문자열을 문자 tuple 로 쪼개는 사고를 구조적으로 막는다."""
    if raw is None:
        return ()
    if not isinstance(raw, list):
        raise PortfolioLedgerError(f"{name} must be an array, got {type(raw).__name__}")
    return tuple(raw)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 편입 게이트 — provenance 없이는 목표가 생길 수 없다
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class PortfolioAdmission:
    """목표를 만든 **리서치 산출물 참조**. 값을 복사하지 않고 소유 레코드를 가리키기만 한다.

    ``source`` 가 말하는 산출물의 식별자가 반드시 있어야 한다(COMPANY_ANALYSIS → analysis_revision ·
    CANDIDATE_FILE → candidate_run_id). 없으면 그 label 은 검증 불가능한 자기주장이라 거부한다.

    ⚠️ 여기서 강제하는 것은 **식별자 문자열의 존재**까지다 — 그 revision·run_id 가 실제로 존재하는
    산출물을 가리키는지(실존 확인)는 이 계약이 보지 않는다. 참조 실존 검증은 목표 생성기를 실제
    파이프라인에 붙이는 KP-3 배선 지점이 소유한다.
    """

    source: str
    asof_utc: str
    analysis_revision: str | None = None
    candidate_run_id: str | None = None

    def __post_init__(self) -> None:
        if self.source not in ADMISSION_SOURCES:
            raise PortfolioLedgerError(
                f"admission.source must be one of {sorted(ADMISSION_SOURCES)}, got {self.source!r}"
            )
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "admission.asof_utc"))
        for field_name in ("analysis_revision", "candidate_run_id"):
            value = getattr(self, field_name)
            if value is not None:
                _text(value, f"admission.{field_name}")
        if self.analysis_revision is None and self.candidate_run_id is None:
            raise PortfolioLedgerError(
                "admission requires analysis_revision or candidate_run_id — 리서치 데스크 "
                "파이프라인(CompanyAnalysis·candidate 파일) 통과 없이는 목표를 만들 수 없다"
            )
        required = (
            "analysis_revision" if self.source == "COMPANY_ANALYSIS" else "candidate_run_id"
        )
        if getattr(self, required) is None:
            raise PortfolioLedgerError(
                f"admission.source={self.source} requires {required} "
                "(source label 과 식별자가 어긋나면 근거를 되짚을 수 없다)"
            )

    def to_dict(self) -> dict[str, str]:
        return {
            key: value
            for key, value in (
                ("source", self.source),
                ("asof_utc", self.asof_utc),
                ("analysis_revision", self.analysis_revision),
                ("candidate_run_id", self.candidate_run_id),
            )
            if value is not None
        }

    @classmethod
    def from_dict(cls, raw: object) -> PortfolioAdmission:
        if not isinstance(raw, dict):
            raise PortfolioLedgerError("admission must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise PortfolioLedgerError(f"admission has unknown fields: {sorted(unknown)}")
        return cls(
            source=raw.get("source"),          # type: ignore[arg-type]  # __post_init__ 이 검증
            asof_utc=raw.get("asof_utc"),      # type: ignore[arg-type]
            analysis_revision=raw.get("analysis_revision"),
            candidate_run_id=raw.get("candidate_run_id"),
        )


@dataclass(frozen=True)
class ExitThesis:
    """KP-5a — 편입 시점에 적어두는 **퇴출 계획**. 계획된 익절이 성립하는 유일한 근거다.

    owner 운용 철학(2026-08-04): *"수익좋으면 익절하거나 비중 줄이고 … 익절을 하면 그돈으로 또
    다른종목 매수"* — 그런데 매도 입력 하드 차단(:data:`FORBIDDEN_REMOVE_INPUTS`)은 그대로 유지된다.
    두 요구를 동시에 만족시키는 방법은 하나뿐이다: **익절 조건을 살 때 정해 원장에 박고**, 팔 때는
    그 계획의 도달 여부만 본다. 그러면 매도 시점에 평단·수익률 순위를 입력으로 쓸 일이 없다
    (§운용 철학 재정의 2항 · 이 계약이 그 판정의 기반이고 도달 판정·집행은 KP-5b 소관).

    필드 4개 + 선택 1개:
      · ``target_price_krw``   익절 목표가(원). **미래 계획 가격**이지 현재 수익률 입력이 아니다 —
        이 값과 평단·현재가를 비교하는 것은 이 계약이 하지 않는다(KP-5b 가 현재가만 본다).
        ⚠️ 계약은 **가격 자체의 유효성**(>0·유한)까지만 본다: 진입 근거가와의 상방 관계를 검증할
        기준가가 이 계약에 없기 때문이다(그 대조는 편입 화면·KP-5b 소비자 몫).
      · ``target_action``      도달 시 무엇을 하나(:data:`EXIT_THESIS_ACTIONS`).
      · ``thesis_note``        왜 이 종목인가(편입 논지 요약). 필수 — 근거 없는 계획은 계획이 아니다.
      · ``invalidation_note``  무엇이 깨지면 논리가 무효인가. **자유문이고 기계 판정이 아니다** —
        사람이 리뷰 카드에서 읽고 수동 제거(``thesis_invalidated``)를 판단하는 근거다. 이것을
        기계 조건식으로 강제하면 적을 수 없는 조건("점유율 서사가 깨지면")이 전부 탈락한다.
      · ``review_horizon_days``  재평가 기한(달력일·선택). 없으면 기한 없음이고 지어내지 않는다.
    """

    target_price_krw: float
    target_action: str
    thesis_note: str
    invalidation_note: str
    review_horizon_days: int | None = None

    def __post_init__(self) -> None:
        price = _number(self.target_price_krw, "exit_thesis.target_price_krw")
        if price <= 0.0:
            raise PortfolioLedgerError(
                f"exit_thesis.target_price_krw must be > 0, got {self.target_price_krw!r}"
            )
        if self.target_action not in EXIT_THESIS_ACTIONS:
            raise PortfolioLedgerError(
                f"exit_thesis.target_action must be one of {sorted(EXIT_THESIS_ACTIONS)}, "
                f"got {self.target_action!r}"
            )
        for field_name in ("thesis_note", "invalidation_note"):
            text = _text(getattr(self, field_name), f"exit_thesis.{field_name}")
            if len(text) > MAX_THESIS_NOTE_CHARS:
                raise PortfolioLedgerError(
                    f"exit_thesis.{field_name} exceeds {MAX_THESIS_NOTE_CHARS} characters "
                    f"({len(text)})"
                )
        horizon = self.review_horizon_days
        if horizon is not None:
            if isinstance(horizon, bool) or not isinstance(horizon, int):
                raise PortfolioLedgerError(
                    f"exit_thesis.review_horizon_days must be an integer or None, got {horizon!r}"
                )
            if not (1 <= horizon <= MAX_REVIEW_HORIZON_DAYS):
                raise PortfolioLedgerError(
                    "exit_thesis.review_horizon_days must be between 1 and "
                    f"{MAX_REVIEW_HORIZON_DAYS} days, got {horizon!r}"
                )

    def to_dict(self) -> dict[str, Any]:
        return {
            "target_price_krw": self.target_price_krw,
            "target_action": self.target_action,
            "thesis_note": self.thesis_note,
            "invalidation_note": self.invalidation_note,
            "review_horizon_days": self.review_horizon_days,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ExitThesis:
        if not isinstance(raw, dict):
            raise PortfolioLedgerError("exit_thesis must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise PortfolioLedgerError(f"exit_thesis has unknown fields: {sorted(unknown)}")
        return cls(
            target_price_krw=raw.get("target_price_krw"),      # type: ignore[arg-type]
            target_action=raw.get("target_action"),            # type: ignore[arg-type]
            thesis_note=raw.get("thesis_note"),                # type: ignore[arg-type]
            invalidation_note=raw.get("invalidation_note"),    # type: ignore[arg-type]
            review_horizon_days=raw.get("review_horizon_days"),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 목표 1건 / 목표 집합
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class PortfolioTarget:
    """한 종목의 목표비중 계약. 보유량·평단·현재가는 여기 들어오지 않는다(목표는 상태가 아니다).

    ⚠️ :class:`ExitThesis` 의 ``target_price_krw`` 는 이 규칙의 예외가 아니다 — **살 때 정한 미래
    계획가**이지 관측된 시세·평단이 아니고, 이 계약은 그것을 어떤 현재값과도 비교하지 않는다.

    ``exit_thesis`` (KP-5a · **additive optional**): 편입 시 서명한 퇴출 계획(:class:`ExitThesis`).
    계약이 ``None`` 을 허용하는 이유는 관대해서가 아니라 **구 저널을 재구성할 수 있어야 하기
    때문**이다 — KP-5a 이전 사건에는 이 필드가 없고, 그것을 계약이 거부하면
    :func:`rebuild_target_set_from_journal` 이 과거 원장을 영영 복원하지 못한다.
    **의무화는 편입 경로가 한다**(``portfolio_admission_jobs`` ADMIT job 이 계획 없는 편입을 거부).
    계약은 관대하고 경로는 엄격하다.
    """

    symbol: str
    sleeve: str
    target_weight_frac: float
    admission: PortfolioAdmission
    added_date: str
    reason_codes: tuple[str, ...]
    exit_thesis: ExitThesis | None = None

    def __post_init__(self) -> None:
        _symbol(self.symbol, "target.symbol")
        if self.sleeve not in SLEEVES:
            raise PortfolioLedgerError(
                f"target.sleeve must be one of {sorted(SLEEVES)}, got {self.sleeve!r}"
            )
        _weight(
            self.target_weight_frac, "target.target_weight_frac",
            upper=SINGLE_NAME_ENTRY_CAP_FRAC,
        )
        if not isinstance(self.admission, PortfolioAdmission):
            raise PortfolioLedgerError(
                "target.admission must be a PortfolioAdmission — 편입 근거 없는 목표는 만들 수 없다"
            )
        _calendar_date(self.added_date, "target.added_date")
        _reason_codes(self.reason_codes, "target.reason_codes", ADMIT_REASONS)
        if self.exit_thesis is not None and not isinstance(self.exit_thesis, ExitThesis):
            raise PortfolioLedgerError(
                "target.exit_thesis must be an ExitThesis or None "
                "(dict 를 그대로 싣지 않는다 — from_dict 가 계약으로 변환한다)"
            )

    @property
    def capital_bucket(self) -> str:
        """이 목표가 쓰는 자본 버킷(CORE | SATELLITE)."""
        return SLEEVE_CAPITAL_BUCKET[self.sleeve]

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "sleeve": self.sleeve,
            "target_weight_frac": self.target_weight_frac,
            "admission": self.admission.to_dict(),
            "added_date": self.added_date,
            "reason_codes": list(self.reason_codes),
            # 계획 없는 구 목표는 ``None`` 으로 **그대로 남긴다** — 키를 지우면 소비자가 "계획이
            # 있었는데 판독에서 빠진 것"과 "원래 없던 것"을 구분할 수 없다.
            "exit_thesis": None if self.exit_thesis is None else self.exit_thesis.to_dict(),
        }

    @classmethod
    def from_dict(cls, raw: object) -> PortfolioTarget:
        if not isinstance(raw, dict):
            raise PortfolioLedgerError("target must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise PortfolioLedgerError(f"target has unknown fields: {sorted(unknown)}")
        thesis = raw.get("exit_thesis")
        return cls(
            symbol=raw.get("symbol"),                            # type: ignore[arg-type]
            sleeve=raw.get("sleeve"),                            # type: ignore[arg-type]
            target_weight_frac=raw.get("target_weight_frac"),    # type: ignore[arg-type]
            admission=PortfolioAdmission.from_dict(raw.get("admission")),
            added_date=raw.get("added_date"),                    # type: ignore[arg-type]
            reason_codes=_tuple_from_json(raw.get("reason_codes"), "target.reason_codes"),
            exit_thesis=None if thesis is None else ExitThesis.from_dict(thesis),
        )


@dataclass(frozen=True)
class PortfolioTargetSet:
    """한 시점의 목표 집합 = 계약 불변식이 걸리는 단위.

    강제하는 것(전부 fail-loud): ①심볼 중복 없음 ②단일종목 ≤ 10%(각 target 이 자체 검증)
    ③5% 초과 종목 합 ≤ 40% ④**satellite 목표 합 ≤ 50%** ⑤총합 ≤ 1.0(레버리지 1.0배 고정, §KP ①).

    ④의 정확한 의미: **"core 투자비중 ≥ 50%"는 검증하지 않는다.** 미배분 잔여는 현금이고 현금은
    core 버킷 몫으로 보되, 축적 초기(목표 3종목 15%)에 core 투자비중 하드 플로어를 걸면 정당한
    sparse 목표 집합이 전부 거부되기 때문이다. core 를 실제로 채우는 것은 KP-3 적립 루프의 진행형
    목표이고, 여기 남는 현금은 plan §① 이 금지한 dry powder(타이밍 노림 현금)가 아니라 적립 대기분이다.
    총합 < 1.0 은 그래서 정상이다.
    """

    revision: int
    asof_utc: str
    mode: str
    targets: tuple[PortfolioTarget, ...]

    def __post_init__(self) -> None:
        if isinstance(self.revision, bool) or not isinstance(self.revision, int):
            raise PortfolioLedgerError(f"target_set.revision must be an integer, got {self.revision!r}")
        if self.revision < 0:
            raise PortfolioLedgerError(f"target_set.revision must be >= 0, got {self.revision!r}")
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "target_set.asof_utc"))
        _ledger_mode(self.mode, "target_set.mode")
        if not isinstance(self.targets, tuple):
            raise PortfolioLedgerError("target_set.targets must be a tuple")
        for index, target in enumerate(self.targets):
            if not isinstance(target, PortfolioTarget):
                raise PortfolioLedgerError(f"target_set.targets[{index}] must be a PortfolioTarget")

        symbols = [t.symbol for t in self.targets]
        if len(set(symbols)) != len(symbols):
            duplicates = sorted({s for s in symbols if symbols.count(s) > 1})
            raise PortfolioLedgerError(
                f"target_set has duplicate symbols {duplicates} — 한 종목의 목표는 하나뿐이다"
            )

        concentrated = math.fsum(
            t.target_weight_frac for t in self.targets
            if t.target_weight_frac > CONCENTRATED_NAME_FRAC
        )
        if concentrated > CONCENTRATED_TOTAL_CAP_FRAC + _SUM_EPSILON:
            raise PortfolioLedgerError(
                f"{CONCENTRATED_NAME_FRAC:.0%} 초과 종목 비중 합 {concentrated:.4f} > "
                f"{CONCENTRATED_TOTAL_CAP_FRAC} (UCITS 5/10/40 앵커)"
            )

        satellite = self.weight_by_bucket().get(CAPITAL_BUCKET_SATELLITE, 0.0)
        satellite_cap = 1.0 - CORE_MIN_TOTAL_FRAC
        if satellite > satellite_cap + _SUM_EPSILON:
            raise PortfolioLedgerError(
                f"satellite(단타) 목표 합 {satellite:.4f} > {satellite_cap} — core 여유분 "
                f"{CORE_MIN_TOTAL_FRAC:.0%} 를 침범한다(미배분 잔여 = 현금 = core 몫)"
            )

        total = math.fsum(t.target_weight_frac for t in self.targets)
        if total > 1.0 + _SUM_EPSILON:
            raise PortfolioLedgerError(
                f"목표비중 총합 {total:.4f} > 1.0 — 레버리지 1.0배 고정(§KP 운용 루프 ①)"
            )

    def by_symbol(self) -> dict[str, PortfolioTarget]:
        return {t.symbol: t for t in self.targets}

    def weight_by_bucket(self) -> dict[str, float]:
        """자본 버킷별 목표비중 합(미배분 현금은 포함하지 않는다 — 배분된 목표만)."""
        out: dict[str, float] = {}
        for target in self.targets:
            bucket = target.capital_bucket
            out[bucket] = out.get(bucket, 0.0) + target.target_weight_frac
        return out

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": PORTFOLIO_TARGETS_SCHEMA,
            "revision": self.revision,
            "asof_utc": self.asof_utc,
            "mode": self.mode,
            "targets": [t.to_dict() for t in self.targets],
        }

    @classmethod
    def from_dict(cls, raw: object) -> PortfolioTargetSet:
        if not isinstance(raw, dict):
            raise PortfolioLedgerError("target set must be an object")
        schema = raw.get("schema")
        if schema != PORTFOLIO_TARGETS_SCHEMA:
            raise PortfolioLedgerError(
                f"target set schema must be {PORTFOLIO_TARGETS_SCHEMA!r}, got {schema!r}"
            )
        unknown = set(raw) - set(cls.__dataclass_fields__) - {"schema"}
        if unknown:
            raise PortfolioLedgerError(f"target set has unknown fields: {sorted(unknown)}")
        revision = raw.get("revision")
        return cls(
            revision=revision,                       # type: ignore[arg-type]  # __post_init__ 이 검증
            asof_utc=raw.get("asof_utc"),            # type: ignore[arg-type]
            mode=raw.get("mode"),                    # type: ignore[arg-type]
            targets=tuple(
                PortfolioTarget.from_dict(item)
                for item in _tuple_from_json(raw.get("targets"), "target set targets")
            ),
        )


def bucket_budget_fracs(*, satellite_frac: float = SATELLITE_DEFAULT_FRAC) -> dict[str, float]:
    """자본 버킷 예산(core/satellite). satellite 는 caller-override(실측 TE 가 나오면 그 값으로).

    반환은 **예산**이지 집행이 아니다 — 실제 사이징 배선은 KP-3(``portfolio_allocator``) 소관.
    core 는 잔여 전부(= 미배분 현금 포함)라 여유분 하한 :data:`CORE_MIN_TOTAL_FRAC` 이 구조적으로
    성립한다(투자비중이 그만큼 찼다는 뜻이 아니다 — 채우는 것은 KP-3 적립 루프).
    satellite 0(= 전량 core)은 유효한 예산이다 — 단타 sleeve 를 끈 상태.
    """
    frac = _weight(
        satellite_frac, "satellite_frac", upper=1.0 - CORE_MIN_TOTAL_FRAC, allow_zero=True
    )
    return {CAPITAL_BUCKET_SATELLITE: frac, CAPITAL_BUCKET_CORE: 1.0 - frac}


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 원장 사건 (append-only 저널 = SSOT)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class PortfolioLedgerEvent:
    """목표에 무슨 일이 있었나 한 건. **주문이 아니다** — 주문 생성은 KP-3 소관이고 이 저널은
    "무엇에서 무엇으로, 왜" 만 남긴다.

    kind 별 계약:
      · ``TARGET_ADD``        편입. ``admission`` 필수 · 사유 = :data:`ADMIT_REASONS` ·
        ``weight_after_frac`` 필수(0 초과 ~ 단일종목 캡 이하).
      · ``TARGET_REMOVE``     제거. 사유 = :data:`REMOVE_REASONS` · ``weight_after_frac`` 는 0.
      · ``TARGET_RETARGET``   **기존 목표**의 변경. 두 비중 필수 · ``before > 0``(0 에서 올리는 것은
        편입이므로 ADD 전용) · 감축이면 REMOVE 어휘, 증액이면 ADMIT 어휘 **+ admission 필수**
        (목표 상향도 리서치 재평가 근거가 있어야 한다 — ADD 와 대칭).
      · ``REBALANCE_RECORD``  밴드 복귀 기록. 두 비중 필수 · 둘 다 0 초과(0 으로 만드는 것은 정의상
        제거라 TARGET_REMOVE 전용) · 사유는 선택(기계적 복귀는 thesis 변경이 아니다).

    ⚠️ **REBALANCE_RECORD 의 한계**: 이 사건은 밴드 컨텍스트(목표 집합·밴드 파라미터·그날의 자본)를
    들고 있지 않으므로, 기록된 before→after 가 **정말 밴드 복귀 범위였는지 여기서 검증할 수 없다**.
    "밴드 이탈분만, 경계까지만"(§KP ⑤)의 집행은 그 컨텍스트를 가진 KP-3 리밸런스 루프가 소유한다 —
    여기 계약이 막는 것은 이 kind 를 **제거 경로로 쓰는 것**(after = 0)까지다.

    :data:`FORBIDDEN_REMOVE_INPUTS` 는 kind 와 무관하게 **모든** 사유 코드에서 거부된다.
    ``revision`` = 이 사건이 만든/따른 목표 집합 revision — 스냅샷(``portfolio_targets.json``)과
    저널을 나중에 대조할 수 있게 하는 유일한 끈이다.

    ``sleeve`` (2026-08-04 KP-3b 추가 · additive optional): **저널만으로 스냅샷을 재구성할 수 있게**
    하는 필드다. 저널이 SSOT 인데 그것으로 파생 투영을 복원할 수 없으면 부분 커밋(사건은 났고
    스냅샷이 없는 상태)에서 영원히 손으로 고쳐야 한다 — :func:`rebuild_target_set_from_journal` 이
    이 값을 요구한다. 구 사건(필드 없음)은 ``None`` 이고 재구성은 그 사실을 **fail-loud** 로 말한다
    (sleeve 를 추측하면 자본 버킷이 바뀌어 satellite 상한 검증이 통째로 어긋난다).

    ``exit_thesis`` (2026-08-05 KP-5a 추가 · additive optional): 편입 계획(:class:`ExitThesis`)을
    **사건에도** 싣는다 — 같은 이유다(저널이 SSOT 이면 저널만으로 목표를 복원할 수 있어야 한다).
    ``TARGET_ADD``(편입 계획)와 ``TARGET_RETARGET``(계획 갱신)에서만 허용하고, ``TARGET_REMOVE``·
    ``REBALANCE_RECORD`` 에서는 거부한다: 제거는 계획의 **종료**이고 밴드 복귀는 계획과 무관한
    기계적 기록이라, 거기 계획을 실으면 replay 가 "제거됐는데 계획은 살아 있는" 상태를 만든다.
    """

    kind: str
    symbol: str
    mode: str
    revision: int
    asof_utc: str
    reason_codes: tuple[str, ...] = ()
    weight_before_frac: float | None = None
    weight_after_frac: float | None = None
    admission: PortfolioAdmission | None = None
    note: str | None = None
    sleeve: str | None = None
    exit_thesis: ExitThesis | None = None

    def __post_init__(self) -> None:
        if self.kind not in LEDGER_EVENT_KINDS:
            raise PortfolioLedgerError(
                f"event.kind must be one of {sorted(LEDGER_EVENT_KINDS)}, got {self.kind!r}"
            )
        _symbol(self.symbol, "event.symbol")
        _ledger_mode(self.mode, "event.mode")
        if isinstance(self.revision, bool) or not isinstance(self.revision, int):
            raise PortfolioLedgerError(f"event.revision must be an integer, got {self.revision!r}")
        if self.revision < 0:
            raise PortfolioLedgerError(f"event.revision must be >= 0, got {self.revision!r}")
        object.__setattr__(self, "asof_utc", _utc_stamp(self.asof_utc, "event.asof_utc"))
        if self.note is not None:
            _text(self.note, "event.note")
        if self.admission is not None and not isinstance(self.admission, PortfolioAdmission):
            raise PortfolioLedgerError("event.admission must be a PortfolioAdmission")
        if self.sleeve is not None and self.sleeve not in SLEEVES:
            raise PortfolioLedgerError(
                f"event.sleeve must be one of {sorted(SLEEVES)}, got {self.sleeve!r}"
            )
        if self.exit_thesis is not None:
            if not isinstance(self.exit_thesis, ExitThesis):
                raise PortfolioLedgerError("event.exit_thesis must be an ExitThesis")
            if self.kind not in (EVENT_TARGET_ADD, EVENT_TARGET_RETARGET):
                raise PortfolioLedgerError(
                    f"{self.kind} 에는 exit_thesis 를 실을 수 없다 — 계획은 편입(TARGET_ADD)에서 "
                    "정하고 재목표(TARGET_RETARGET)에서 갱신한다. 제거는 계획의 종료이고 "
                    "밴드 복귀 기록은 계획과 무관하다"
                )

        # 비중 상한이 kind 마다 다르다: TARGET_* 의 비중은 **목표**라 진입 캡(10%)에 묶이지만,
        # REBALANCE_RECORD 의 before/after 는 **보유 비중**이라 1.0 까지 허용한다 — 평가익으로 15%
        # 까지 자란 승자의 상태를 기록할 수 있어야 하고(승자 강제매도 금지), 그 기록을 캡으로 막으면
        # 원장이 사실을 못 담는다.
        cap = 1.0 if self.kind == EVENT_REBALANCE_RECORD else SINGLE_NAME_ENTRY_CAP_FRAC
        before = self._weight_or_none(self.weight_before_frac, "event.weight_before_frac", cap)
        after = self._weight_or_none(self.weight_after_frac, "event.weight_after_frac", cap)

        if self.kind == EVENT_TARGET_ADD:
            if self.admission is None:
                raise PortfolioLedgerError(
                    "TARGET_ADD requires admission — 편입 근거 없는 목표는 만들 수 없다"
                )
            if after is None or after <= 0.0:
                raise PortfolioLedgerError("TARGET_ADD requires weight_after_frac > 0")
            _reason_codes(self.reason_codes, "event.reason_codes", ADMIT_REASONS)
        elif self.kind == EVENT_TARGET_REMOVE:
            if after not in (None, 0.0):
                raise PortfolioLedgerError(
                    f"TARGET_REMOVE weight_after_frac must be 0, got {self.weight_after_frac!r}"
                )
            _reason_codes(self.reason_codes, "event.reason_codes", REMOVE_REASONS)
        elif self.kind == EVENT_TARGET_RETARGET:
            if before is None or after is None:
                raise PortfolioLedgerError(
                    "TARGET_RETARGET requires both weight_before_frac and weight_after_frac"
                )
            if before <= 0.0:
                raise PortfolioLedgerError(
                    "TARGET_RETARGET requires weight_before_frac > 0 — 0 에서 올리는 것은 신규 "
                    "편입이므로 TARGET_ADD(+ admission) 로 기록한다"
                )
            if after <= 0.0:
                # 🔴 RETARGET 으로 0 을 쓰면 replay 가 **목표비중 0 짜리 목표**를 만들고
                # (``_replay_target_weights`` 는 RETARGET 을 "비중 갱신"으로만 본다) 그 값으로
                # ``PortfolioTarget`` 을 재구성하면 ``target_weight_frac > 0`` 계약이 거부해
                # **저널만으로 스냅샷을 복원할 수 없는 상태**가 영구히 남는다(부분 커밋 자가 치유 붕괴).
                # 목표를 0 으로 만드는 것은 정의상 제거이고 그 kind 는 TARGET_REMOVE 다.
                raise PortfolioLedgerError(
                    "TARGET_RETARGET weight_after_frac must be > 0 — 목표를 0 으로 만드는 것은 "
                    "정의상 제거다. TARGET_REMOVE 로 기록하고 REMOVE 사유를 남긴다"
                    "(0 을 RETARGET 으로 쓰면 저널 replay 로 스냅샷을 복원할 수 없게 된다)"
                )
            if abs(after - before) <= _SUM_EPSILON:
                # 무변화 판정도 합계 검증과 **같은 허용오차**를 쓴다 — 여기만 정확 비교면
                # 0.04 와 0.040000000000000008 이 "사건"으로 통과해 의미 없는 사건이 쌓인다.
                raise PortfolioLedgerError(
                    "TARGET_RETARGET must change the weight (before == after 는 사건이 아니다)"
                )
            if after > before and self.admission is None:
                raise PortfolioLedgerError(
                    "TARGET_RETARGET 증액에는 admission 이 필요하다 — 목표 상향도 리서치 재평가 "
                    "근거가 있어야 한다(TARGET_ADD 와 대칭)"
                )
            vocabulary = REMOVE_REASONS if after < before else ADMIT_REASONS
            _reason_codes(self.reason_codes, "event.reason_codes", vocabulary)
        else:  # EVENT_REBALANCE_RECORD
            if before is None or after is None:
                raise PortfolioLedgerError(
                    "REBALANCE_RECORD requires both weight_before_frac and weight_after_frac"
                )
            if after <= 0.0:
                raise PortfolioLedgerError(
                    "REBALANCE_RECORD weight_after_frac must be > 0 — 목표를 0 으로 만드는 것은 "
                    "정의상 제거다. TARGET_REMOVE 로 기록하고 REMOVE 사유를 남긴다"
                )
            _reason_codes(
                self.reason_codes, "event.reason_codes",
                ADMIT_REASONS | REMOVE_REASONS, allow_empty=True,
            )

    @staticmethod
    def _weight_or_none(value: object, name: str, cap: float) -> float | None:
        if value is None:
            return None
        return _weight(value, name, upper=cap, allow_zero=True)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": PORTFOLIO_EVENT_SCHEMA,
            "kind": self.kind,
            "symbol": self.symbol,
            "mode": self.mode,
            "revision": self.revision,
            "asof_utc": self.asof_utc,
            "reason_codes": list(self.reason_codes),
            "weight_before_frac": self.weight_before_frac,
            "weight_after_frac": self.weight_after_frac,
            "admission": self.admission.to_dict() if self.admission is not None else None,
            "note": self.note,
            "sleeve": self.sleeve,
            "exit_thesis": None if self.exit_thesis is None else self.exit_thesis.to_dict(),
        }

    @classmethod
    def from_dict(cls, raw: object) -> PortfolioLedgerEvent:
        if not isinstance(raw, dict):
            raise PortfolioLedgerError("event must be an object")
        schema = raw.get("schema")
        if schema != PORTFOLIO_EVENT_SCHEMA:
            raise PortfolioLedgerError(
                f"event schema must be {PORTFOLIO_EVENT_SCHEMA!r}, got {schema!r}"
            )
        unknown = set(raw) - set(cls.__dataclass_fields__) - {"schema"}
        if unknown:
            raise PortfolioLedgerError(f"event has unknown fields: {sorted(unknown)}")
        admission = raw.get("admission")
        thesis = raw.get("exit_thesis")
        return cls(
            kind=raw.get("kind"),            # type: ignore[arg-type]  # __post_init__ 이 검증
            symbol=raw.get("symbol"),        # type: ignore[arg-type]
            mode=raw.get("mode"),            # type: ignore[arg-type]
            revision=raw.get("revision"),    # type: ignore[arg-type]
            asof_utc=raw.get("asof_utc"),    # type: ignore[arg-type]
            reason_codes=_tuple_from_json(raw.get("reason_codes"), "event.reason_codes"),
            weight_before_frac=raw.get("weight_before_frac"),
            weight_after_frac=raw.get("weight_after_frac"),
            admission=PortfolioAdmission.from_dict(admission) if admission is not None else None,
            note=raw.get("note"),
            sleeve=raw.get("sleeve"),
            exit_thesis=None if thesis is None else ExitThesis.from_dict(thesis),
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 영속 (스냅샷 atomic write · 저널 append-only)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class TargetSetRead:
    """목표 스냅샷 판독 결과. ``MISSING``(목표 미설정 = 정상)과 ``UNREADABLE``(손상)을 구분한다 —
    손상을 "목표 없음"으로 강등하면 그 순간 원장이 조용히 리셋된다."""

    status: str
    path: Path
    target_set: PortfolioTargetSet | None = None
    error: str | None = None

    @property
    def present(self) -> bool:
        return self.status == LEDGER_PRESENT


@dataclass(frozen=True)
class PortfolioEventLog:
    """저널 판독 결과. ``error`` 가 있으면 ``events`` 는 신뢰 대상이 아니다(부분 파싱 금지).

    ``malformed`` = 계약 위반이거나 JSON 이 깨진 줄 수 · ``mode_mismatch`` = 요청 파티션과 다른
    ``event.mode`` 를 가진 줄 수(events 에서 제외하고 센다 — 오염을 조용히 섞지도, 버리지도 않는다).
    """

    events: tuple[PortfolioLedgerEvent, ...] = ()
    malformed: int = 0
    mode_mismatch: int = 0
    error: str | None = None


def load_target_set(*, mode: str, ledger_dir: str | Path | None = None) -> TargetSetRead:
    """목표 스냅샷 판독. 유효한 ``mode`` 인자에 대해서는 raise 하지 않고 결과를 typed 로 돌려준다.

    무효 ``mode``(allowlist 밖)는 **호출자 버그**라 fail-loud 다 — 오타 파티션을 조용히 "목표 없음"
    으로 돌려주면 그 순간부터 다른 원장을 보게 된다.
    """
    _ledger_mode(mode, "mode")
    path = portfolio_targets_path(ledger_dir, mode=mode)
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return TargetSetRead(status=LEDGER_MISSING, path=path)
    if raw is JsonStateRead.UNREADABLE:
        return TargetSetRead(
            status=LEDGER_UNREADABLE, path=path,
            error=f"포트폴리오 목표 원장 손상/판독 불가({path}).",
        )
    try:
        target_set = PortfolioTargetSet.from_dict(raw)
    except PortfolioLedgerError as exc:
        return TargetSetRead(
            status=LEDGER_UNREADABLE, path=path,
            error=f"포트폴리오 목표 원장 계약 위반({path}): {exc}",
        )
    if target_set.mode != str(mode):
        return TargetSetRead(
            status=LEDGER_UNREADABLE, path=path,
            error=(
                f"포트폴리오 목표 원장의 mode 가 파티션과 다르다({path}): "
                f"파일={target_set.mode!r} 요청={mode!r}"
            ),
        )
    return TargetSetRead(status=LEDGER_PRESENT, path=path, target_set=target_set)


def save_target_set(
    target_set: PortfolioTargetSet, *, ledger_dir: str | Path | None = None
) -> Path:
    """목표 스냅샷을 atomic 저장. revision 후퇴·같은 revision 의 내용 변경·손상 덮어쓰기는 거부한다.

    저널(:func:`append_ledger_event`)이 SSOT 이고 이 파일은 그 파생 투영이다 — 그래서 revision 이
    뒤로 가거나(과거 상태를 현재로) **같은 revision 이 다른 내용을 가리키면** 저널과 스냅샷의 대조가
    영구히 어긋난다(사건은 revision 으로만 스냅샷을 지목한다). 같은 revision + 완전히 같은 payload 의
    재저장은 멱등이라 허용한다.

    ⚠️ 이 함수는 대응 사건의 존재를 요구하지 않는다(저널↔스냅샷 상호 강제 = KP-3 정합 센서).
    """
    if not isinstance(target_set, PortfolioTargetSet):
        raise PortfolioLedgerError("save_target_set requires a PortfolioTargetSet")
    existing = load_target_set(mode=target_set.mode, ledger_dir=ledger_dir)
    if existing.status == LEDGER_UNREADABLE:
        raise PortfolioLedgerError(
            f"{existing.error} 새 목표로 덮어쓰지 않는다(과거 유실 방지) — 수리 후 재저장."
        )
    payload = target_set.to_dict()
    if existing.target_set is not None:
        if target_set.revision < existing.target_set.revision:
            raise PortfolioLedgerError(
                f"revision 후퇴 금지: 기존 {existing.target_set.revision} → 신규 {target_set.revision}"
            )
        if (
            target_set.revision == existing.target_set.revision
            and payload != existing.target_set.to_dict()
        ):
            raise PortfolioLedgerError(
                f"같은 revision({target_set.revision})에 다른 목표를 저장할 수 없다 — 내용이 바뀌면 "
                "revision 을 올린다(사건 저널이 revision 으로만 스냅샷을 지목한다)"
            )
    write_json(existing.path, payload)
    return existing.path


def append_ledger_event(
    event: PortfolioLedgerEvent, *, ledger_dir: str | Path | None = None
) -> Path:
    """사건을 저널에 append(줄단위 JSON). 파티션은 ``event.mode`` 가 정한다.

    ``append_jsonl`` = 저장소 공용 append 관례(entry_deny·trade_events 형제)로, per-record fsync 는
    하지 않는다(그 관례를 여기서만 바꾸면 원장별 내구성 등급이 갈린다). 사건은 append-only 이며
    **수정·삭제 API 를 제공하지 않는다** — 정정이 필요하면 새 사건을 추가한다.

    **2-writer 방어(KP-3d)**: 이 저널에는 이제 **두 프로세스**가 쓴다 — 데스크 워커(TARGET_ADD/
    REMOVE)와 러너의 core 집행기(REBALANCE_RECORD). 같은 파일에 두 append 가 겹치면 한 줄이 다른 줄
    가운데로 끼어들어 **둘 다** 깨질 수 있고, 그 손상은 ``load_ledger_events`` 가 "파일 중간 손상"으로
    전량 신뢰 불가 판정하는 상태다(수리 전까지 편입·집행이 모두 멈춘다). 그래서 write 구간만
    advisory OS lock 으로 직렬화한다. Windows ``msvcrt`` 는 빈 파일을 잠그려면 잠금 바이트를
    실제로 써야 하므로, 데이터 저널 자체가 아니라 같은 이름의 ``.lock`` sidecar 를 잠근다. 모든
    writer 가 이 helper 를 공유하므로 플랫폼과 무관하게 같은 자물쇠를 본다.

    락 실패는 **집행을 막지 않는다**: ``flock`` 미지원 파일시스템(일부 네트워크 마운트)에서 예외가
    나면 락 없이 append 한다(경고 로그). 락은 손상 확률을 줄이는 장치이지 계약의 전제가 아니다 —
    없다고 원장 기록 자체를 포기하면 사실이 사라진다.
    """
    if not isinstance(event, PortfolioLedgerEvent):
        raise PortfolioLedgerError("append_ledger_event requires a PortfolioLedgerEvent")
    path = portfolio_events_path(ledger_dir, mode=event.mode)
    with journal_write_lock(path):
        append_jsonl(path, event.to_dict())
    return path


@contextmanager
def journal_write_lock(path: Path) -> Iterator[None]:
    """append-only 저널 write 구간의 cross-platform advisory lock. 락 실패 = 락 없이 진행.

    **공용 helper**: 이 원장(``portfolio_events``)과 core 체결 원장(``core_fills``)이 같은 것을 쓴다 —
    두 파일 다 여러 프로세스가 append 할 수 있고, 겹친 append 가 한 줄을 반으로 가르면 판독기가
    "파일 중간 손상"으로 전량 신뢰 불가를 내 편입·집행이 함께 멈춘다.
    ⚠️ 여기 사는 이유는 **이 저널이 먼저 필요했기 때문**이고, 형제가 더 늘면 ``atomic_json``
    (``append_jsonl`` 의 집) 으로 올리는 것이 제자리다.
    """
    path.parent.mkdir(parents=True, exist_ok=True)
    lock_path = path.with_suffix(path.suffix + ".lock")
    handle = None
    try:
        handle = lock_path.open("a", encoding="utf-8")
        if not try_lock_exclusive(handle, nonblocking=False):
            raise OSError("journal lock not acquired")
    except OSError as exc:
        # 락을 못 걸어도 append 는 한다(사실 기록 > 손상 확률 축소). 사유는 남긴다.
        logging.getLogger(__name__).warning(
            "portfolio_journal_lock_unavailable",
            extra={"path": str(lock_path), "error": f"{type(exc).__name__}: {exc}"},
        )
        if handle is not None:
            with contextlib.suppress(OSError):
                handle.close()
            handle = None
    try:
        yield
    finally:
        if handle is not None:
            with contextlib.suppress(OSError):
                unlock(handle)
            with contextlib.suppress(OSError):
                handle.close()


def load_ledger_events(
    *, mode: str, ledger_dir: str | Path | None = None
) -> PortfolioEventLog:
    """저널 판독. 유효한 ``mode`` 인자에 대해서는 raise 하지 않는다(무효 mode = 호출자 버그 fail-loud).

    줄 파싱을 이 모듈이 직접 한다(공용 ``read_jsonl`` 위임 아님) — 그 함수는 **한 줄이라도** JSON 이
    깨지면 전체를 예외로 던지는데, append-only 저널에서 가장 흔한 손상은 **마지막 줄의 절단**
    (프로세스가 write 중간에 죽음)이고 그때 앞의 온전한 이력 전부를 잃으면 안 되기 때문이다.

    판정:
      · **마지막 줄**의 JSON 절단 = crash-tail → 그 줄만 ``malformed`` 로 세고 앞 이력은 그대로 반환.
      · **마지막이 아닌 줄**의 JSON 손상 = 파일 중간이 망가진 것(절단으로는 생길 수 없다) → 외부
        손상으로 보고 ``error`` (전량 신뢰 불가·부분 파싱 금지).
      · 계약 위반 줄(스키마·어휘·비중) → ``malformed`` 로 계수(JSON 은 온전하므로 파일 자체는 유효).
      · 요청 파티션과 다른 ``event.mode`` → ``mode_mismatch`` 로 계수하고 events 에서 제외.
    """
    _ledger_mode(mode, "mode")
    path = portfolio_events_path(ledger_dir, mode=mode)
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return PortfolioEventLog()
    except (OSError, ValueError) as exc:
        return PortfolioEventLog(
            error=f"포트폴리오 원장 저널 읽기 실패({path}): {type(exc).__name__}"
        )

    lines = text.splitlines()
    last_index = len(lines) - 1
    events: list[PortfolioLedgerEvent] = []
    malformed = 0
    mismatched = 0
    for index, line in enumerate(lines):
        stripped = line.strip()
        if not stripped:
            continue
        try:
            row = json.loads(stripped)
        except ValueError:
            if index == last_index and not text.endswith("\n"):
                malformed += 1          # crash-tail: 개행 없이 끝난 마지막 줄 = 절단
                continue
            return PortfolioEventLog(
                error=(
                    f"포트폴리오 원장 저널 {path}:{index + 1} 줄 JSON 손상 — 파일 중간이 깨졌다"
                    "(절단으로는 생길 수 없다). 전량을 신뢰할 수 없어 부분 파싱하지 않는다."
                )
            )
        try:
            event = PortfolioLedgerEvent.from_dict(row)
        except PortfolioLedgerError:
            malformed += 1
            continue
        if event.mode != mode:
            mismatched += 1
            continue
        events.append(event)
    return PortfolioEventLog(
        events=tuple(events), malformed=malformed, mode_mismatch=mismatched
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 드리프트 (순수 계산 — 주문 생성 없음)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class DriftRow:
    """데스크 정본 4열(``목표% | 현재% | 드리프트 | 상태``)의 한 행 + 판정에 쓴 밴드.

    ``drift_pp`` 는 **부호를 유지한다**(현재 - 목표, %p): 양수 = 오버웨이트, 음수 = 언더웨이트.
    절대값으로 접으면 "무엇을 팔고 무엇을 살지"가 사라진다.

    ``exceeds_band`` 는 ``status`` 와 **독립**이다: ``abs(drift_pp) > band_pp`` 그 자체이며 status 가
    NOT_HELD·UNTARGETED 여도 계산된다. status 로만 필터하면(``== BAND_EXCEEDED``) **목표가 있는데
    아직 한 주도 없는 최대 언더웨이트**(NOT_HELD, 드리프트 = -target)를 통째로 놓친다 — 적립 루프가
    가장 먼저 사야 할 종목이 바로 그것이다. UNTARGETED 는 밴드가 0 이라 보유가 있으면 항상 True 이고,
    그게 의도다(목표 없는 보유는 언제나 처리 대상).
    """

    symbol: str
    sleeve: str | None          # 목표가 없는 보유(UNTARGETED)면 None
    target_frac: float
    current_frac: float
    current_value_krw: float
    drift_pp: float
    band_pp: float
    status: str
    exceeds_band: bool

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "sleeve": self.sleeve,
            "target_frac": self.target_frac,
            "current_frac": self.current_frac,
            "current_value_krw": self.current_value_krw,
            "drift_pp": self.drift_pp,
            "band_pp": self.band_pp,
            "status": self.status,
            "exceeds_band": self.exceeds_band,
        }


def compute_drift(
    target_set: PortfolioTargetSet,
    holdings_value_by_symbol: Mapping[str, float],
    equity_krw: float,
    *,
    abs_band_pp: float = DEFAULT_DRIFT_ABS_BAND_PP,
    rel_band_frac: float = DEFAULT_DRIFT_REL_BAND_FRAC,
) -> tuple[DriftRow, ...]:
    """목표 vs 실제 보유 → 드리프트 행들(심볼 오름차순·결정론). 순수 함수 — I/O·주문 0.

    ``holdings_value_by_symbol`` = 종목별 **시가평가 가치**(원). ``equity_krw`` = 같은 시점 총자본
    (``equity_curve.EquityPoint.equity_krw`` 와 같은 자). 둘의 시점이 어긋나면 비중이 거짓이 되므로
    호출자가 같은 스냅샷에서 뽑아 넣는다.

    밴드 = 5/25 룰(:data:`DEFAULT_DRIFT_ABS_BAND_PP` / :data:`DEFAULT_DRIFT_REL_BAND_FRAC`) 중 **먼저
    걸리는 쪽** = ``min(절대 5%p, target × 25%)``. 단일종목 캡 10% 아래에서는 상대 밴드가 항상 먼저
    걸린다(≤ 2.5%p) — 절대 밴드는 caller 가 상대 밴드를 넓히거나 더 큰 단위(버킷)에 이 함수를 쓸 때만
    바인딩되는 바깥 가드다.

    ``fail-loud``: 총자본이 0 이하·비유한이면 비중 자체가 정의되지 않는다 · 보유 가치가 음수면
    파싱 오류이거나 이 시스템이 다루지 않는 숏이다(0 으로 강등하지 않는다).
    """
    if not isinstance(target_set, PortfolioTargetSet):
        raise PortfolioLedgerError("compute_drift requires a PortfolioTargetSet")
    equity = _number(equity_krw, "equity_krw")
    if equity <= 0.0:
        raise PortfolioLedgerError(
            f"equity_krw must be > 0 to define weights, got {equity_krw!r}"
        )
    abs_band = _number(abs_band_pp, "abs_band_pp")
    rel_band = _number(rel_band_frac, "rel_band_frac")
    if abs_band <= 0.0 or rel_band <= 0.0:
        raise PortfolioLedgerError(
            f"drift bands must be > 0, got abs_band_pp={abs_band_pp!r} rel_band_frac={rel_band_frac!r}"
        )
    if not isinstance(holdings_value_by_symbol, Mapping):
        raise PortfolioLedgerError("holdings_value_by_symbol must be a mapping of symbol -> KRW")

    holdings: dict[str, float] = {}
    for symbol, value in holdings_value_by_symbol.items():
        key = _symbol(symbol, "holdings symbol")
        amount = _number(value, f"holdings[{key}]")
        if amount < 0.0:
            raise PortfolioLedgerError(
                f"holdings[{key}] must be >= 0, got {value!r} — 음수 보유가치는 파싱 오류다"
            )
        holdings[key] = amount

    targets = target_set.by_symbol()
    rows: list[DriftRow] = []
    for symbol in sorted(set(targets) | set(holdings)):
        target = targets.get(symbol)
        target_frac = target.target_weight_frac if target is not None else 0.0
        value = holdings.get(symbol, 0.0)
        if target is None and value <= 0.0:
            continue                                    # 목표도 보유도 없다 = 행 자체가 없다
        current_frac = value / equity
        band = min(abs_band, target_frac * 100.0 * rel_band)
        drift_pp = (current_frac - target_frac) * 100.0
        # 경계 비교에 허용오차를 둔다: 목표 4% · 밴드 1%p 에서 보유가 정확히 3%면 드리프트는
        # 0.9999999999999999%p 로 나와 "이탈"이 되고, 같은 상태가 반올림 방향에 따라 하루는 이탈·
        # 하루는 정상으로 깜빡인다. **정확히 경계 = 이탈 아님**(밴드는 닫힌 구간)이 규약이다.
        exceeds = drift_pp > band + _PP_EPSILON or drift_pp < -(band + _PP_EPSILON)
        if target is None:
            status = DRIFT_UNTARGETED
        elif value <= 0.0:
            status = DRIFT_NOT_HELD
        elif exceeds:
            status = DRIFT_BAND_EXCEEDED
        else:
            status = DRIFT_IN_BAND
        rows.append(DriftRow(
            symbol=symbol,
            sleeve=target.sleeve if target is not None else None,
            target_frac=round(target_frac, 8),
            current_frac=round(current_frac, 8),
            current_value_krw=round(value, 4),
            drift_pp=round(drift_pp, 6),
            band_pp=round(band, 6),
            status=status,
            exceeds_band=exceeds,
        ))
    return tuple(rows)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 저널 ↔ 스냅샷 정합 센서 (KP-3a — 진단만·값 수정 0)
# ══════════════════════════════════════════════════════════════════════════════════════

# 판정 어휘는 ``equity_curve`` 의 실현-누적 센서(RECONCILE_MATCH/_GAP/_UNKNOWN)와 **같은 3분류**다 —
# 원장이 둘로 늘어도 "맞다/어긋난다/판정 불가"의 뜻이 화면·로그에서 같아야 한다. 이름에 TARGETS_ 를
# 붙인 이유는 한 소비자(대시보드 reader)가 두 센서를 동시에 import 하기 때문이다(충돌 회피).
TARGETS_RECONCILE_MATCH = "MATCH"
TARGETS_RECONCILE_GAP = "GAP"
TARGETS_RECONCILE_UNKNOWN = "UNKNOWN"


@dataclass(frozen=True)
class TargetsReconcile:
    """저널 replay ↔ 목표 스냅샷 대조 결과. **판정이지 수정이 아니다**(양쪽 원장 무접촉).

    ``status``:
      · ``MATCH``   저널을 재생한 목표와 스냅샷이 같고 스냅샷 revision 이 저널을 따라잡았다.
        목표 미설정 + 저널 0건(= 아직 아무것도 안 한 정상 초기 상태)도 여기다.
      · ``GAP``     둘이 어긋난다 — 어긋난 심볼·비중·revision 을 전부 열거한다.
      · ``UNKNOWN`` 판정 불가(저널 손상/절단·다른 파티션 사건 혼입·스냅샷 손상). **MATCH 로 강등하지
        않는다** — 못 본 것을 "이상 없음"으로 적으면 센서가 있으나 마나다.
    """

    status: str
    targets_status: str                                     # TargetSetRead.status 그대로
    snapshot_revision: int | None = None
    journal_max_revision: int | None = None
    event_count: int = 0
    replayed_symbol_count: int = 0
    # 저널 replay 에는 있는데 스냅샷에 없다 = 편입 사건이 스냅샷에 반영되지 않았다.
    missing_from_snapshot: tuple[str, ...] = ()
    # 스냅샷에는 있는데 저널 이력이 없다 = 사건 없이 목표가 생겼다(또는 저널이 유실됐다).
    unexpected_in_snapshot: tuple[str, ...] = ()
    # (symbol, 저널 replay 비중, 스냅샷 비중) — 같은 종목인데 비중이 다르다.
    weight_mismatches: tuple[tuple[str, float, float], ...] = ()
    # 저널 자체의 이력 모순(ADD 없이 RETARGET 등). 스냅샷과 무관하게 저널만으로 성립하는 결함.
    journal_anomalies: tuple[str, ...] = ()
    note: str | None = None                                 # MATCH 는 None(조용) · 나머지는 사유

    @property
    def diverged(self) -> bool:
        return self.status == TARGETS_RECONCILE_GAP

    def to_dict(self) -> dict[str, Any]:
        return {
            "status": self.status,
            "targets_status": self.targets_status,
            "snapshot_revision": self.snapshot_revision,
            "journal_max_revision": self.journal_max_revision,
            "event_count": self.event_count,
            "replayed_symbol_count": self.replayed_symbol_count,
            "missing_from_snapshot": list(self.missing_from_snapshot),
            "unexpected_in_snapshot": list(self.unexpected_in_snapshot),
            "weight_mismatches": [
                {"symbol": symbol, "journal_frac": journal, "snapshot_frac": snapshot}
                for symbol, journal, snapshot in self.weight_mismatches
            ],
            "journal_anomalies": list(self.journal_anomalies),
            "note": self.note,
        }


def _admission_key(admission: PortfolioAdmission | None) -> tuple[str, str | None, str | None] | None:
    """편입 근거의 **비교 키**(source + 식별자). 시각은 뺀다 — 재저장으로 바뀔 수 있는 값이라
    그것까지 비교하면 정상 상태가 GAP 으로 뜬다. 근거의 **정체**(무엇을 보고 넣었나)만 본다."""
    if admission is None:
        return None
    return (admission.source, admission.analysis_revision, admission.candidate_run_id)


@dataclass(frozen=True)
class _ReplayedTarget:
    """저널 replay 가 복원한 목표 1건의 **대조 축**(비중 + sleeve + 편입 근거 + 퇴출 계획).

    비중만 비교하면 sleeve 가 바뀐 스냅샷(= 자본 버킷이 바뀌어 satellite 상한 검증이 통째로 달라진
    상태)이나 근거가 뒤바뀐 스냅샷이 **MATCH 로 통과**한다 — 센서가 있으나 마나다.
    ``exit_thesis`` 도 같은 이유로 본다(KP-5a): 계획이 조용히 사라진 스냅샷은 그 종목의 계획된 익절
    근거가 사라진 상태이고, 그걸 MATCH 로 넘기면 "왜 팔았나"를 되짚을 수 없게 된다.
    """

    weight: float
    sleeve: str | None
    admission: tuple[str, str | None, str | None] | None
    exit_thesis: ExitThesis | None = None


def _replay_target_weights(
    events: tuple[PortfolioLedgerEvent, ...],
) -> tuple[dict[str, _ReplayedTarget], tuple[str, ...]]:
    """저널을 기록 순서대로 재생 → ``{symbol: _ReplayedTarget}`` + 이력 모순 사유들.

    kind 별 효과: ``TARGET_ADD`` 는 목표 생성 · ``TARGET_REMOVE`` 는 제거 · ``TARGET_RETARGET`` 은
    비중(+ 있으면 sleeve·근거) 갱신. ``REBALANCE_RECORD`` 는 **목표를 바꾸지 않는다** — 그 사건의
    before/after 는 목표가 아니라 **보유 비중**이라(계약 docstring 의 cap 분기 참조) 목표 집합에
    섞으면 밴드 복귀 기록이 목표 상향으로 둔갑한다.

    모순(제거된/없는 종목에 RETARGET, 중복 ADD, 없는 종목 REMOVE)은 재생을 멈추지 않고 **열거**한다 —
    멈추면 그 뒤 이력이 통째로 안 보이고, 조용히 넘기면 저널이 스스로 모순인 사실이 사라진다.
    """
    targets: dict[str, _ReplayedTarget] = {}
    anomalies: list[str] = []
    for index, event in enumerate(events, start=1):
        if event.kind == EVENT_TARGET_ADD:
            if event.symbol in targets:
                anomalies.append(
                    f"#{index} {event.symbol}: 이미 목표가 있는데 TARGET_ADD 가 다시 기록됐다"
                )
            targets[event.symbol] = _ReplayedTarget(
                weight=float(event.weight_after_frac or 0.0),
                sleeve=event.sleeve,
                admission=_admission_key(event.admission),
                exit_thesis=event.exit_thesis,
            )
        elif event.kind == EVENT_TARGET_REMOVE:
            if targets.pop(event.symbol, None) is None:
                anomalies.append(
                    f"#{index} {event.symbol}: 목표가 없는데 TARGET_REMOVE 가 기록됐다"
                )
        elif event.kind == EVENT_TARGET_RETARGET:
            current = targets.get(event.symbol)
            if current is None:
                anomalies.append(
                    f"#{index} {event.symbol}: TARGET_ADD 이력 없이 TARGET_RETARGET 이 기록됐다"
                )
            # RETARGET 은 비중을 바꾸고, sleeve·근거는 **사건이 실어준 경우에만** 갱신한다
            # (``rebuild_target_set_from_journal`` 의 ``event.sleeve or current.sleeve`` 와 같은 규칙 —
            # 두 재생기가 다른 값을 내면 센서가 자기 자신과 어긋난다).
            targets[event.symbol] = _ReplayedTarget(
                weight=float(event.weight_after_frac or 0.0),
                sleeve=event.sleeve or (current.sleeve if current is not None else None),
                admission=(
                    _admission_key(event.admission)
                    or (current.admission if current is not None else None)
                ),
                exit_thesis=(
                    event.exit_thesis
                    or (current.exit_thesis if current is not None else None)
                ),
            )
    return targets, tuple(anomalies)


def rebuild_target_set_from_journal(
    events: tuple[PortfolioLedgerEvent, ...], *, mode: str
) -> PortfolioTargetSet:
    """저널(SSOT) → 목표 스냅샷 **재구성**. 순수 함수 — I/O 0 · 파일 무접촉(저장은 호출자 몫).

    :func:`reconcile_targets_with_journal` 이 "둘이 어긋났다"를 **판정**한다면 이 함수는 그 어긋남을
    **복원**한다: 스냅샷이 없거나 저널보다 뒤처졌을 때(= 저널 append 와 스냅샷 save 사이에서 죽은
    부분 커밋) 저널을 재생해 그 시점의 목표 집합을 다시 만든다. 이것이 없으면 크래시 창에서 같은
    종목의 재요청이 **중복 ADD** 를 만든다(스냅샷이 비었으니 "이미 목표에 있다" 검사가 통과한다).

    복원 규칙(``_replay_target_weights`` 의 비중-only 재생과 같은 kind 의미론, 여기는 목표 **전체**):
      · ``TARGET_ADD``       목표 생성 — ``admission``·``weight_after_frac``·``sleeve``·``asof_utc``
        에서 :class:`PortfolioTarget` 을 만든다. ``added_date`` 는 사건 시각의 **KR 달력일**로,
        원래 편입 때 쓴 값과 같은 산식이다(추측이 아니라 같은 함수의 재계산).
      · ``TARGET_REMOVE``    목표 제거.
      · ``TARGET_RETARGET``  기존 목표의 비중 갱신(나머지 필드는 보존).
      · ``REBALANCE_RECORD`` 목표를 바꾸지 않는다(그 before/after 는 보유 비중이지 목표가 아니다).

    **fail-loud 지점**(자동 복원은 저널이 스스로 일관될 때만 — 추측 복원 금지):
      · 사건 0건 · 파티션(mode) 혼입 · ADD 없는 REMOVE/RETARGET · 같은 종목 중복 ADD
      · ``sleeve`` 가 없는 구 ``TARGET_ADD``(자본 버킷을 지어내면 satellite 상한이 무너진다)
      · 재구성 결과가 집합 불변식(캡·총합)을 깨는 경우 — 그건 저널 자체가 무효라는 뜻이다.
    """
    _ledger_mode(mode, "mode")
    if not isinstance(events, tuple):
        raise PortfolioLedgerError("rebuild_target_set_from_journal requires a tuple of events")
    if not events:
        raise PortfolioLedgerError(
            "재구성할 사건이 없다 — 빈 저널은 '목표 없음'이지 복원 대상이 아니다"
        )
    foreign = sorted({e.mode for e in events if e.mode != mode})
    if foreign:
        raise PortfolioLedgerError(
            f"저널에 다른 파티션 사건 {foreign} 이 섞여 있다(요청 파티션 {mode!r}) — 서로 다른 "
            "원장을 하나로 재구성할 수 없다"
        )

    targets: dict[str, PortfolioTarget] = {}
    for index, event in enumerate(events, start=1):
        if event.kind == EVENT_TARGET_ADD:
            if event.symbol in targets:
                raise PortfolioLedgerError(
                    f"#{index} {event.symbol}: 이미 목표가 있는데 TARGET_ADD 가 다시 기록됐다 — "
                    "저널이 자기모순이라 자동 재구성하지 않는다"
                )
            if event.sleeve is None:
                raise PortfolioLedgerError(
                    f"#{index} {event.symbol}: TARGET_ADD 에 sleeve 가 없어 목표를 재구성할 수 "
                    "없다(자본 버킷을 추측하면 satellite 상한 검증이 어긋난다). 구 사건이면 "
                    "스냅샷을 손으로 복원한다"
                )
            if event.admission is None or event.weight_after_frac is None:
                raise PortfolioLedgerError(     # 계약이 이미 막지만 재구성은 방어적으로 확인
                    f"#{index} {event.symbol}: TARGET_ADD 에 admission/weight 가 없다"
                )
            targets[event.symbol] = PortfolioTarget(
                symbol=event.symbol,
                sleeve=event.sleeve,
                target_weight_frac=event.weight_after_frac,
                admission=event.admission,
                added_date=market_trading_date("KR", datetime.fromisoformat(event.asof_utc)),
                reason_codes=event.reason_codes,
                # 계획도 복원한다(KP-5a) — 구 사건은 None 이고 그것이 "계획 없이 편입된 목표"라는
                # 사실 그대로다(sleeve 와 달리 추측할 필요가 없어 fail-loud 대상이 아니다).
                exit_thesis=event.exit_thesis,
            )
        elif event.kind == EVENT_TARGET_REMOVE:
            if targets.pop(event.symbol, None) is None:
                raise PortfolioLedgerError(
                    f"#{index} {event.symbol}: 목표가 없는데 TARGET_REMOVE 가 기록됐다 — "
                    "저널이 자기모순이라 자동 재구성하지 않는다"
                )
        elif event.kind == EVENT_TARGET_RETARGET:
            current = targets.get(event.symbol)
            if current is None:
                raise PortfolioLedgerError(
                    f"#{index} {event.symbol}: TARGET_ADD 이력 없이 TARGET_RETARGET 이 기록됐다 — "
                    "편입 근거가 없어 목표를 재구성할 수 없다"
                )
            targets[event.symbol] = PortfolioTarget(
                symbol=current.symbol,
                sleeve=event.sleeve or current.sleeve,
                target_weight_frac=float(event.weight_after_frac or 0.0),
                admission=event.admission or current.admission,
                added_date=current.added_date,          # 편입일은 재목표로 바뀌지 않는다
                reason_codes=current.reason_codes,
                # 계획은 사건이 새 것을 실어준 경우에만 갈아끼운다(sleeve·근거와 같은 규칙 —
                # ``_replay_target_weights`` 와 두 재생기가 같은 값을 내야 센서가 자기 자신과
                # 어긋나지 않는다).
                exit_thesis=event.exit_thesis or current.exit_thesis,
            )
        # REBALANCE_RECORD 는 목표를 바꾸지 않는다(보유 비중 기록).

    return PortfolioTargetSet(
        revision=max(e.revision for e in events),
        asof_utc=max(e.asof_utc for e in events),   # UTC 정규화 저장이라 문자열 max = 최신 시각
        mode=mode,
        targets=tuple(targets[symbol] for symbol in sorted(targets)),
    )


def reconcile_targets_with_journal(
    target_set_read: TargetSetRead, event_log: PortfolioEventLog
) -> TargetsReconcile:
    """목표 스냅샷 ↔ 사건 저널 대조. 순수 함수 — I/O 0 · 두 원장 무접촉 · never raises(입력 타입 제외).

    저널이 SSOT 이므로 **저널을 재생한 결과가 기준**이고 스냅샷이 그것을 따라왔는지 본다:

      ① 스냅샷 ``revision`` 이 저널 최대 ``revision`` 보다 뒤 = 사건은 났는데 스냅샷이 안 갱신됐다.
      ② replay 심볼 집합 ↔ 스냅샷 심볼 집합의 대칭차 = 편입/제거가 한쪽에만 있다.
      ③ 같은 종목의 목표비중 불일치 = ②와 같은 결함의 값 층(심볼은 맞는데 숫자가 다르다).
      ④ 저널 자체의 이력 모순(ADD 없이 RETARGET 등).

    판정 불가(UNKNOWN)로 두는 경우 — 이때 ①~④는 **보지 않는다**(못 읽은 사건을 없는 것으로 세면
    "스냅샷에만 있다"는 거짓 GAP 이 난다):
      · 저널 ``error``(파일 중간 손상) · ``malformed``(계약 위반/crash-tail 절단 줄)
      · ``mode_mismatch``(다른 파티션 사건 혼입) · 스냅샷 ``UNREADABLE``
      · 스냅샷 파티션과 사건 ``mode`` 불일치(= 호출자가 서로 다른 원장을 붙였다)

    계보(KP-2a): 증분 누적 스칼라가 도입 이전 청산을 영원히 잃고도 **아무 신호를 내지 않았다**.
    파생 투영(스냅샷)과 append-only 사실(저널)을 분리한 이 원장도 대조하지 않으면 같은 방식으로
    조용히 갈라진다 — 이 함수가 그 대조다.
    """
    if not isinstance(target_set_read, TargetSetRead):
        raise PortfolioLedgerError(
            "reconcile_targets_with_journal requires a TargetSetRead (load_target_set 산출)"
        )
    if not isinstance(event_log, PortfolioEventLog):
        raise PortfolioLedgerError(
            "reconcile_targets_with_journal requires a PortfolioEventLog (load_ledger_events 산출)"
        )

    target_set = target_set_read.target_set
    events = event_log.events
    journal_max = max((e.revision for e in events), default=None)
    snapshot_revision = target_set.revision if target_set is not None else None
    base = {
        "targets_status": target_set_read.status,
        "snapshot_revision": snapshot_revision,
        "journal_max_revision": journal_max,
        "event_count": len(events),
    }

    if event_log.error is not None:
        return TargetsReconcile(
            TARGETS_RECONCILE_UNKNOWN,
            note=f"{event_log.error} 저널을 신뢰할 수 없어 목표 정합을 판정하지 않는다.",
            **base,
        )
    if event_log.malformed or event_log.mode_mismatch:
        parts = []
        if event_log.malformed:
            parts.append(f"판독 불가 줄 {event_log.malformed}건(계약 위반 또는 crash-tail 절단)")
        if event_log.mode_mismatch:
            parts.append(f"다른 파티션 사건 {event_log.mode_mismatch}건")
        return TargetsReconcile(
            TARGETS_RECONCILE_UNKNOWN,
            note=(
                f"포트폴리오 사건 저널에 {' · '.join(parts)} — 못 읽은 사건을 없는 것으로 세면 "
                "거짓 GAP 이 나므로 판정을 보류한다."
            ),
            **base,
        )
    if target_set_read.status == LEDGER_UNREADABLE:
        return TargetsReconcile(
            TARGETS_RECONCILE_UNKNOWN,
            note=f"{target_set_read.error or '목표 스냅샷 판독 불가.'} 저널과 대조할 수 없다.",
            **base,
        )
    if target_set is not None:
        foreign = sorted({e.mode for e in events if e.mode != target_set.mode})
        if foreign:
            return TargetsReconcile(
                TARGETS_RECONCILE_UNKNOWN,
                note=(
                    f"스냅샷 파티션({target_set.mode})과 다른 mode 사건 {foreign} 이 저널 인자에 "
                    "섞여 있다 — 서로 다른 원장을 대조하고 있다(호출부 배선 확인)."
                ),
                **base,
            )

    replayed, anomalies = _replay_target_weights(events)
    snapshot_targets = (
        {} if target_set is None else {t.symbol: t for t in target_set.targets}
    )
    missing = tuple(sorted(set(replayed) - set(snapshot_targets)))
    unexpected = tuple(sorted(set(snapshot_targets) - set(replayed)))
    shared = sorted(set(replayed) & set(snapshot_targets))
    mismatches = tuple(
        (symbol, replayed[symbol].weight, snapshot_targets[symbol].target_weight_frac)
        for symbol in shared
        if abs(replayed[symbol].weight - snapshot_targets[symbol].target_weight_frac)
        > _SUM_EPSILON
    )
    # ②sleeve·근거 대조: 비중만 보면 자본 버킷이 바뀐 스냅샷(satellite 상한 검증이 통째로 달라진
    # 상태)이나 근거가 뒤바뀐 스냅샷이 MATCH 로 통과한다.
    attribute_mismatches: list[str] = []
    for symbol in shared:
        journal_row, snapshot_row = replayed[symbol], snapshot_targets[symbol]
        if journal_row.sleeve is not None and journal_row.sleeve != snapshot_row.sleeve:
            attribute_mismatches.append(
                f"{symbol} sleeve {journal_row.sleeve}→{snapshot_row.sleeve}"
            )
        snapshot_admission = _admission_key(snapshot_row.admission)
        if journal_row.admission is not None and journal_row.admission != snapshot_admission:
            attribute_mismatches.append(
                f"{symbol} 편입근거 {journal_row.admission}→{snapshot_admission}"
            )
        if (
            journal_row.exit_thesis is not None
            and journal_row.exit_thesis != snapshot_row.exit_thesis
        ):
            attribute_mismatches.append(
                f"{symbol} 퇴출계획 {journal_row.exit_thesis.target_price_krw:g}원/"
                f"{journal_row.exit_thesis.target_action}→"
                + (
                    "없음" if snapshot_row.exit_thesis is None
                    else f"{snapshot_row.exit_thesis.target_price_krw:g}원/"
                         f"{snapshot_row.exit_thesis.target_action}"
                )
            )
    # ①revision 은 **양방향**으로 본다. 뒤처짐(저널 append 후 크래시)은 복원 가능한 정상 창이지만,
    # **앞섬**(스냅샷 revision > 저널 최대)은 사건 없이 목표가 바뀌었다는 뜻이라 복원 불가다 —
    # 저널이 SSOT 인데 그것보다 앞선 스냅샷은 근거 없는 상태이고, 그 위에 새 revision 을 얹으면
    # 그 오염이 영구 고착된다.
    behind = journal_max is not None and (
        snapshot_revision is None or snapshot_revision < journal_max
    )
    ahead = (
        snapshot_revision is not None
        and journal_max is not None
        and snapshot_revision > journal_max
    )
    detail = {
        **base,
        "replayed_symbol_count": len(replayed),
        "missing_from_snapshot": missing,
        "unexpected_in_snapshot": unexpected,
        "weight_mismatches": mismatches,
        "journal_anomalies": (*anomalies, *attribute_mismatches),
    }
    if not (behind or ahead or missing or unexpected or mismatches or attribute_mismatches
            or anomalies):
        return TargetsReconcile(TARGETS_RECONCILE_MATCH, **detail)

    reasons: list[str] = []
    if behind:
        reasons.append(
            f"스냅샷 revision {snapshot_revision if snapshot_revision is not None else '없음'}"
            f" < 저널 최대 revision {journal_max} — 사건이 기록됐는데 스냅샷이 따라오지 않았다"
        )
    if ahead:
        reasons.append(
            f"스냅샷 revision {snapshot_revision} > 저널 최대 revision {journal_max} — 사건 없이 "
            "목표가 바뀌었다(저널이 SSOT 이므로 이 스냅샷은 근거가 없다·저널 replay 로 복원 불가)"
        )
    if attribute_mismatches:
        reasons.append("sleeve·편입근거 불일치: " + ", ".join(attribute_mismatches))
    if missing:
        reasons.append(f"저널에는 있고 스냅샷에 없는 목표: {list(missing)}")
    if unexpected:
        reasons.append(f"스냅샷에는 있고 저널 편입 이력이 없는 목표: {list(unexpected)}")
    if mismatches:
        reasons.append(
            "목표비중 불일치(저널→스냅샷): "
            + ", ".join(f"{s} {j:.4f}→{k:.4f}" for s, j, k in mismatches)
        )
    if anomalies:
        reasons.append("저널 이력 모순: " + " / ".join(anomalies))
    return TargetsReconcile(
        TARGETS_RECONCILE_GAP,
        note=" · ".join(reasons) + ". 값은 고치지 않는다 — 어느 쪽이 진실인지는 저널(SSOT) 기준으로 "
        "판단해 스냅샷을 다시 만든다.",
        **detail,
    )


# ── 표면 스냅샷 판독: 종목 → 섹터 색인 (DK-5 ⓐ SSOT) ──────────────────────────────────
# 섹터 라벨 상한. 화면 카드 행과 LLM 사실시트 행이 같은 길이로 잘려야 한다(한쪽만 길면 같은 섹터가
# 두 표면에서 다른 문자열이 되어 눈으로도 기계로도 대조가 깨진다).
SECTOR_LABEL_MAX_LEN = 40


def _snapshot_rows(section: Any, key: str) -> list[Mapping[str, Any]]:
    """스냅샷 하위 절의 행 리스트. 절·값·행이 계약 모양이 아니면 빈 리스트(추측해 채우지 않는다)."""
    if not isinstance(section, Mapping):
        return []
    value = section.get(key)
    if not isinstance(value, list):
        return []
    return [row for row in value if isinstance(row, Mapping)]


def sector_by_symbol(snapshot: Mapping[str, Any]) -> dict[str, str]:
    """표면 스냅샷 → ``{종목: 섹터}`` 색인. 소스는 스냅샷 하나이고 **추정하지 않는다**(없으면 없다).

    세 자리에서 읽는다(셋 다 같은 상류 = 분석 identity — ``surface_export`` 는 수동 lane 행에
    ``identity.sector`` 를 그대로 복사한다):

      ① ``positions.rows[].sector`` — 봇 shadow 보유 행
      ② ``positions.lanes.<lane>.items[].sector`` — 수동 외부(토스) 등 별도 lane 행
      ③ ``company_analysis.items[].quick.identity.sector`` — 분석 산출

    **먼저 본 값이 이긴다**(``setdefault``): 보유 행의 섹터가 분석 항목보다 앞선다. 빈 문자열·공백·
    비문자열은 색인에 넣지 않는다 — 모르는 종목은 색인에서 빠지고, 소비자가 그 수를 "미상"으로
    표시한다(0·빈 섹터로 강등 금지).

    **SSOT (DK-5 ⓐ · 2026-08-17)**: 소비자는 둘이다 —
    :meth:`dashboard.portfolio_reader.PortfolioReader._concentration` 계열(집중도·구성 제안 카드)과
    :func:`trade.application.desk_trader_advisor.build_portfolio_concentration`(LLM 사실시트).
    2026-08-16 까지 두 벌 구현이 각 계층에 있었고 테스트 대조가 이원화 가드였다. 이제 이 함수가
    유일 구현이라 같은 스냅샷은 화면과 LLM 에서 **정의상** 같은 섹터 노출을 낸다.
    """
    index: dict[str, str] = {}

    def _put(symbol: Any, sector: Any) -> None:
        if not isinstance(symbol, str) or not symbol.strip():
            return
        if not isinstance(sector, str) or not sector.strip():
            return
        index.setdefault(symbol.strip(), sector.strip()[:SECTOR_LABEL_MAX_LEN])

    section = snapshot.get("positions")
    section = section if isinstance(section, Mapping) else {}
    for row in _snapshot_rows(section, "rows"):
        _put(row.get("symbol"), row.get("sector"))
    lanes = section.get("lanes")
    if isinstance(lanes, Mapping):
        for lane in lanes.values():
            for row in _snapshot_rows(lane, "items"):
                _put(row.get("symbol"), row.get("sector"))
    for item in _snapshot_rows(snapshot.get("company_analysis"), "items"):
        quick = item.get("quick") if isinstance(item.get("quick"), Mapping) else {}
        identity = quick.get("identity") if isinstance(quick.get("identity"), Mapping) else {}
        _put(item.get("symbol"), identity.get("sector"))
    return index


# ── 표면 스냅샷 판독: 보유 1행 → 평가금액·단가 사다리 (DK-5 ⓑ SSOT) ────────────────────

def _finite_or_none(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(bool·비수치·NaN/inf 는 값이 아니다).

    §0 의 fail-loud 검증기(:func:`_number`)와 **다른 층**이다: 저기 입력은 우리가 쓴 계약 필드라
    무효값이면 원장이 깨진 것이고, 여기 입력은 **표면 스냅샷 행**이라 한 종목의 결측이 화면 전체를
    죽이면 안 된다. 그래서 예외 대신 None 을 내고, 그 사실은 basis 라벨이 말한다(0 강등 아님).
    """
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    out = float(value)
    return out if math.isfinite(out) else None


def position_row_market_value(
    row: Mapping[str, Any],
) -> tuple[float | None, float | None, int | None, str]:
    """보유 1행 → (평가금액, 단가, 수량, 단가 basis). 판독 불가면 (None, 단가, 수량, basis).

    단가 사다리는 ``current_price``(마크) 우선, 없으면 ``actual_avg_entry`` → ``entry_price``
    (취득가) 폴백이다 — ``trade.learn.measurement.equity_curve`` producer 의 ``last_seen→entry``
    규약과 **같은 사다리**다(둘이 다르면 화면 합계와 원장 보유가치가 구조적으로 어긋난다). 그
    producer 는 입력이 원장 객체라 이 함수로 합치지 않고 규약만 같이 간다(모듈 docstring 참조).

    basis 3분류(값이 무엇에 근거했는지 항상 동반 — "마크가 있는 척" 금지):
      · ``"MARK"``     현재가 마크로 평가했다
      · ``"COST"``     마크가 없어 취득가로 평가했다
      · ``"UNKNOWN"``  가격 자체를 못 읽었다(평가금액도 None)

    **평가금액만 None 이고 나머지는 그대로 낸다**: 수량이 비정상(정수 아님·0 이하)이거나 가격이
    없으면 곱을 만들 수 없지만, 읽어낸 단가·수량·basis 는 소비자가 "왜 못 냈나"를 표시하는 재료다
    (0·빈 값으로 강등 금지 — 원칙 D).

    **SSOT (DK-5 ⓑ · 2026-08-17)**: 소비자는 둘이다 —
    :func:`dashboard.portfolio_reader._snapshot_positions`(화면 보유행·집중도·구성 제안)와
    :func:`trade.application.desk_trader_advisor.build_portfolio_concentration`(LLM 사실시트).
    2026-08-16 까지 두 벌 구현이 각 계층에 있었고(대시보드 = 4-튜플 · 조언 층 = 평가금액 스칼라)
    같은 사다리를 각자 걸었다. 이제 이 함수가 유일 구현이라 같은 보유는 화면과 LLM 에서 **정의상**
    같은 크기다. 조언 층은 4-튜플의 첫 값(평가금액)만 소비하며, 그 값은 구 스칼라 구현과 전
    분기에서 동일하다(수량 비정상·가격 결측 → 둘 다 None).
    """
    qty_raw = row.get("qty_open")
    qty = qty_raw if isinstance(qty_raw, int) and not isinstance(qty_raw, bool) else None
    mark = _finite_or_none(row.get("current_price"))
    if mark is not None and mark > 0.0:
        price, basis = mark, "MARK"
    else:
        cost = _finite_or_none(row.get("actual_avg_entry"))
        if cost is None or cost <= 0.0:
            cost = _finite_or_none(row.get("entry_price"))
        price, basis = (cost, "COST") if (cost is not None and cost > 0.0) else (None, "UNKNOWN")
    if price is None or qty is None or qty <= 0:
        return None, price, qty, basis
    return round(price * qty, 2), price, qty, basis


__all__ = [
    "ADMISSION_SOURCES",
    "ADMIT_REASONS",
    "CAPITAL_BUCKET_CORE",
    "CAPITAL_BUCKET_SATELLITE",
    "CONCENTRATED_NAME_FRAC",
    "CONCENTRATED_TOTAL_CAP_FRAC",
    "CORE_MIN_TOTAL_FRAC",
    "DEFAULT_CORE_TARGET_WEIGHT_FRAC",
    "DEFAULT_DRIFT_ABS_BAND_PP",
    "DEFAULT_DRIFT_REL_BAND_FRAC",
    "DEFAULT_EXIT_ACTION",
    "DEFAULT_REVIEW_HORIZON_DAYS",
    "DRIFT_BAND_EXCEEDED",
    "DRIFT_IN_BAND",
    "DRIFT_NOT_HELD",
    "DRIFT_UNTARGETED",
    "EVENT_REBALANCE_RECORD",
    "EVENT_TARGET_ADD",
    "EVENT_TARGET_REMOVE",
    "EVENT_TARGET_RETARGET",
    "EXIT_ACTION_FULL_EXIT",
    "EXIT_ACTION_TRIM_TO_HALF",
    "EXIT_THESIS_ACTIONS",
    "FORBIDDEN_REMOVE_INPUTS",
    "LEDGER_EVENT_KINDS",
    "LEDGER_MISSING",
    "LEDGER_MODES",
    "LEDGER_PRESENT",
    "LEDGER_UNREADABLE",
    "MAX_REVIEW_HORIZON_DAYS",
    "MAX_THESIS_NOTE_CHARS",
    "NORTH_STAR_CEILING_NOTE",
    "NORTH_STAR_DIRECTION_LABEL",
    "PORTFOLIO_EVENT_SCHEMA",
    "PORTFOLIO_TARGETS_SCHEMA",
    "REASON_THESIS_TARGET_REACHED",
    "REMOVE_REASONS",
    "SATELLITE_DEFAULT_FRAC",
    "SECTOR_LABEL_MAX_LEN",
    "SINGLE_NAME_ENTRY_CAP_FRAC",
    "SLEEVE_CAPITAL_BUCKET",
    "TARGETS_RECONCILE_GAP",
    "TARGETS_RECONCILE_MATCH",
    "TARGETS_RECONCILE_UNKNOWN",
    "DriftRow",
    "ExitThesis",
    "PortfolioAdmission",
    "PortfolioEventLog",
    "PortfolioLedgerError",
    "PortfolioLedgerEvent",
    "PortfolioTarget",
    "PortfolioTargetSet",
    "TargetSetRead",
    "TargetsReconcile",
    "append_ledger_event",
    "bucket_budget_fracs",
    "compute_drift",
    "journal_write_lock",
    "load_ledger_events",
    "load_target_set",
    "position_row_market_value",
    "rebuild_target_set_from_journal",
    "reconcile_targets_with_journal",
    "save_target_set",
    "sector_by_symbol",
]
