> ⚠️ **아카이브 (2026-07-10 · flow-upgrades 브랜치 삭제 시 verbatim 이식)**: 이 문서는 삭제된
> `feat/flow-upgrades` 브랜치의 검색식 레이어 설계 SSOT 원본이다. **완성 3종(SWING_QUALITY·MEGA_MULTIDAY·
> SEPA/trend_template)은 main `engine/ranking/screeners.py`에 재구현 완료**(+ MEGA_MULTIDAY_NEAR·
> MEGA_MULTIDAY_TEMPLATE_NEAR 완화 변종). 아래 본문의 **위치 서술(`pipeline/screener_runner.py`·
> `v3_discord.scanner.*` 경로)은 브랜치 원본이라 STALE** — main 실제 위치 = `engine/ranking/screeners.py`
> (`compute_screener_cohorts`·`_SCREENERS` 레지스트리) + `candidate_ranker._build_ranked` 배선 +
> `signal_unit_registry` 측정등록. **보존 이유 = 미완성 3종(LIMIT_UP_IMMINENT·DAY_SCALP_VOLATILITY·
> THEME_LEADER)의 설계 명세·아키텍처 결함 근거**(향후 검색식 확장 시 참조). 미완성 3종은
> intraday-gated / under-constrained / theme_cluster 배선 선결이라 별도 트랙.

---

# A 발굴 핵심 — 복합 검색식(조건검색) 레이어 설계 SSOT

> 대표님 비전: A 핵심 = "어떤 조건으로 스캔하면 잘 갈 종목이 나오나"를 **명시적 복합 검색식**(HTS 조건검색식)으로 구현.
> 봇 무관(스캐너-측 SELECT). 측정은 "어느 검색식이 실제 적중하나" 사후 검증(measure-first 정합).
> 설계 = 박사패널 5종 + **Codex 적대검증**(wf screener-formula-design, 10 agent). 검증이 잡은 핵심 결함 ↓.

## ★ 아키텍처 결함 → 올바른 형태 (Codex 검증 입증)

- ❌ **순진한 검색식**: `base_cv<6% ∧ contraction_count≥2 ∧ rvol≥2` 식 수치조건. → **구현 불가**: 엔진은 **이진 태그**(VCP_DETECTED 등)만 emit, 내부 수치(base_cv·contraction_count)는 **다운스트림 미노출 = 날조**. 게다가 탐지기 내부 재필터 = **measure-first 위배**(원칙 G).
- ✅ **올바른 형태**: 검색식 = **이미 있는 이진 태그 + raw scout fact**의 명시적 AND/OR 조합 코호트.
  - **신호 소스 2경로 통합 필수**: `specialist_votes`(일봉 탐지기) + `enrich_votes`(signal_enrichment: FUND_QUALITY·RS_LEADER·theme). 검색식은 **합친 vote 리스트**를 읽어야 함(SWING_QUALITY 검증 MAJOR-1).
  - raw fact: `BarData.rvol·atr_14·turnover_krw·market_cap_krw`(존재 확인) + `key_levels`.
  - ⛔ **day-level 신호 제외**: SECTOR_LEADING은 같은 날 같은 섹터 전체가 동시 수령 = day-clustering 편향 → per-candidate 필터 금지(원칙 F).
- **위치**: aggregate(A-8) 후 candidate_writer 전. 신규 `pipeline/screener_runner.py`. 매칭 시 `SCREENER_<NAME>` 코호트 태그 부착(family={}·랭킹 무영향).

## ⚠️ 우선 갭 (대표님 2026-06-20 지적) — raw 수치 임계값 미구현, 인터페이스 절반만

> **현 구현(#1·#2)은 이진 태그 AND/OR만 조합했고 raw 수치 임계값(거래량·시총·거래대금)을 안 씀 = 진짜 HTS
> 조건검색식의 절반.** 근본 원인: `screeners.runner.screener_tags(engine_votes)`가 **이진 태그 리스트만 받고
> `BarData`를 안 받음** → 수치 조건을 넣을 통로가 없음. 위 §아키텍처 "raw fact 사용"이 인터페이스에서 미배선.
> **다음 우선작업(새 검색식보다 선행)**: ①`screener_tags(engine_votes, bar)`로 확장(`candidate_ranker`에서 bar 전달
> — 그 지점에 bar 이미 캡처됨 candidate_ranker.py:195) ②각 검색식에 raw 임계값 추가 — `BarData.volume`(거래량)·
> `market_cap_krw`(시총)·`turnover_krw`(거래대금)·`rvol`·`atr_14`·`close`. 예: MEGA에 거래대금 floor, DAY_SCALP에
> `rvol≥2.0 ∧ 거래대금≥X`, LIMIT_UP에 시총 상한(초소형). ③임계값=**env 설정**(하드코딩 금지)·값 자체는 변종
> 코호트로 측정(곡선맞춤 선최적화 금지=measure-first의 진짜 의미). ⛔여전히 금지=**탐지기 내부 수치**(VCP base_cv 등
> 미노출)→이진 태그로만. raw 시장사실(거래량/시총/거래대금)≠탐지기 내부수치 — 전자는 임계값 OK, 후자만 금지.

## 5 검색식 (수정판 — available 이진 태그만)

| 검색식 | 조건(available 신호 조합) | 검증 | 비고 |
|---|---|---|---|
| **SWING_QUALITY** ✅가장 깨끗 | `STOCK_TREND_UPTREND ∧ LEVEL_CONFLUENCE_n ∧ VOLUME_DRYUP_PULLBACK_DETECTED ∧ FUND_QUALITY_STRONG ∧ REVERSAL_CANDLE_CONFIRMED ∧ RS_LEADER` | real_signals_ok·look-ahead OK·과대/과소/중복 0 | **첫 구현 후보**. vote 2경로 통합만 하면 됨 |
| **MEGA_MULTIDAY** | `TREND_TEMPLATE_PASS ∧ (VCP_DETECTED ∨ MOMENTUM_52W_BREAKOUT_DETECTED) ∧ (VOLUME_DRYUP_PULLBACK_DETECTED ∨ VOLUME_MONEY_SURGE_DETECTED) ∧ RS_LEADER ∧ (LIMIT_UP_FAR ∨ MID) ∧ (OVERHEAD_SUPPLY_CLEAR ∨ LIGHT)` | 수정 후 SOUND | VCP+MOMENTUM은 **OR**(둘 다 base돌파=중복). 기존 SWING_BREAKOUT보다 엄격 |
| **LIMIT_UP_IMMINENT** | daily-proxy: `VOLUME_MONEY_SURGE_DETECTED ∧ CLOSE_STRENGTH 강세 ∧ OVERHEAD_SUPPLY_CLEAR ∧ market_cap<게이트 ∧ (LIMIT_UP_NEAR ∨ MID)` | under-constrained | intraday(ORB/VWAP/호가) = ⛔gated → Phase2. market_cap 게이트 신설 필요 |
| **DAY_SCALP_VOLATILITY** | daily-proxy: `rvol≥2.0(rvol_momentum_min) ∧ turnover_krw≥유동성floor ∧ atr_14 높음 ∧ CLOSE_STRENGTH` | over-constrained 주의 | intraday(호가회전·체결가속) = ⛔gated. rvol≥3은 코드에 없음→2.0 사용 |
| **THEME_LEADER** | ⛔ **blocked**: `theme_cluster` 모듈 존재하나 **enrich_runner 미배선(dangling)** | real_signals_ok=False | 선결=theme_cluster enrich 통합. 그 후 `THEME_CLUSTER_member ∧ RS 1등 ∧ turnover` |

## Phase 2 (검색식 정밀화 — 별도 additive)
1. **탐지기 내부 수치 노출**: `VcpResult.contraction_count`·`VolumeDryupResult.chg_5d` 등을 SpecialistVote facts로 emit → 미세 수치조건 검색식 가능(현재 이진 태그만).
2. **theme_cluster enrich 배선** → THEME_LEADER 활성화.
3. **intraday 신호**(ORB/VWAP/호가 불균형·체결강도) → LIMIT_UP/DAY_SCALP 완성(분봉 데이터-게이트).
4. **market_cap 게이트**(초소형주 상한가 포함 여부) = owner 결정(유니버스 하한과 연동).

## 구현 순서 (loop)
1. **SWING_QUALITY** — ✅ **완료(wiring까지)**. `screeners/swing_quality.py`(6 AND 순수 판정)·`screeners/runner.py`(검색식 레지스트리·`screener_tags`·`SCREENER_COHORT_TAGS`)·`candidate_ranker.py:210-211` 배선(통합 engine_votes에 매칭 시 `SCREENER_SWING_QUALITY` 부착, family={}·랭킹/진입 무영향)·`signal_unit_registry`에 `screener` family 등록(PER_STOCK 76→77 = edge report 자동 측정). 테스트: 판정 6건 + 등록 partition/count + ranker end-to-end 통합 2건 + 드리프트 가드(AST). **Codex 2-cycle GO**(CRITICAL/MAJOR 0): 통합 검증 A~E 전부 TRUE(삽입점 완전성·trade-inert·look-ahead 무·dedup·순환 무), 드리프트 가드를 **producer-스코프 + AST**로 정밀화(import 가능 3종=import 바인딩 드리프트 불가; f-string/리터럴 3종=해당 producer 파일의 AST 노드로만 핀 → 주석/registry stale 카피 false-pass 차단). **잔여(별 슬라이스)**: ③fundamentals as-of trading_date 인자 부재 → replay/backfill 시 look-ahead 위험(pre-existing·Codex RISK, 라이브 스캔엔 무관). 4199 passed.
2. **MEGA_MULTIDAY** 동형(다음). 조건 — `TREND_TEMPLATE_PASS ∧ (VCP ∨ MOMENTUM_52W_BREAKOUT) ∧ (VOLUME_DRYUP ∨ VOLUME_MONEY_SURGE) ∧ RS_LEADER ∧ (LIMIT_UP_FAR ∨ MID) ∧ (OVERHEAD_SUPPLY_CLEAR ∨ LIGHT)`. 전부 기존 이진 태그라 `runner._SCREENERS` 한 줄 + 판정 함수.
   **★grounding 완료(emit 실재 확정, 2026-06-20)** — 전 태그 존재, 구현 가능:
   - **import 바인딩**(constant 존재 → 드리프트 불가): `TREND_TEMPLATE_PASS`(trend_template.py:30)·`TAG_RS_LEADER`(momentum.py:23)·`LIMIT_UP_FAR`/`LIMIT_UP_MID`(limit_up.py:31-32)·`OVERHEAD_SUPPLY_CLEAR`/`OVERHEAD_SUPPLY_LIGHT`(overhead_supply.py:30-31).
   - **literal + producer-스코프 AST 가드**(list-literal, 상수 없음): `VCP_DETECTED`(chart_patterns.py:44)·`MOMENTUM_52W_BREAKOUT_DETECTED`(breakout_volume.py:129)·`VOLUME_DRYUP_PULLBACK_DETECTED`(breakout_volume.py:279)·`VOLUME_MONEY_SURGE_DETECTED`(breakout_volume.py:247).
   - ⚠️ SWING_QUALITY보다 엄격(TREND_TEMPLATE_PASS=7/7 SEPA Stage-2). recall(상한가/대박 누락 0)이 목표면 PASS 대신 NEAR 포함 OR-완화안도 측정축으로 병행 검토(둘 다 family={} 코호트라 forward edge가 어느 쪽이 적중하나 판정).
   - **✅ 구현 완료(MEGA_MULTIDAY 슬라이스)**: `screeners/mega_multiday.py`(6 AND·OR 게이트 순수)+runner 등록+측정 자동(PER_STOCK 77→78). Codex GO(CRITICAL/MAJOR 0): 태그 grounding 10종(literal 4+import 6) 전건 일치·OR 로직 정합·trade-inert(랭킹/진입 무영향, 엄격함이 recall 미손상=코호트만 좁힘)·드리프트 가드 AST list-literal로 정밀화(docstring false-pass 차단, swing도 동일 일관화). 판정 5+드리프트 2+ranker 통합 2 테스트.
   - **후속 측정 변종(Codex MINOR-2, measure-first 병행)**: ⓐ`MEGA_MULTIDAY_NEAR` = 상방 OR 게이트에 `LIMIT_UP_NEAR` 포함(NEAR=momentum/exhaustion 양면이라 producer 주석 명시 — 대박형엔 near-limit 러너도 포함될 수 있음) ⓑ`MEGA_MULTIDAY_TEMPLATE_NEAR` = `TREND_TEMPLATE_PASS` 대신 `(PASS ∨ NEAR)`. 둘 다 *별도 검색식*(현 것 변경 X)으로 등록해 forward edge가 엄격 vs 완화 중 어느 쪽이 그날 강세주를 더 잘 잡나 측정.
3. LIMIT_UP/DAY_SCALP = daily-proxy 부분만(intraday gated 표기).
4. THEME_LEADER = theme_cluster 배선 후.
> 각 검색식 = family={} 코호트 → forward edge 측정으로 "어느 검색식이 그날 강세주를 잘 잡나" 검증(measure-then-weight).
