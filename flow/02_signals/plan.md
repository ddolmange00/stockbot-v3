# 02 signals — plan (stage 세부·구현현황·잔여)

> 상위 지도·불변식·로드맵 = `flow/system_flow_map.md`(§2 stage표 02행·§11 등록부). 이 문서 = 02 stage
> 세부만(중복 서술 금지). 검수 표기 = self-reviewed, no cross-model. 흡수 원본 = 구 `plan/`·`research/` 16파일.

## 1. 역할·입출력 계약

`01 discovery`의 `ClassifiedCandidate[]`를 받아 **신호 산출 + enrich** → `SpecialistVote[]`를 생산한다
(04 ranking이 소비). 순수 scanner-side 계층 — 주문·리스크 로직 0, hard-block 아님(전부 soft).

| 항목 | 계약 |
|---|---|
| 입력 | `ClassifiedCandidate` (01) + provider 번들(수급/뉴스/펀더멘털/지표 피드) |
| 출력 | `SpecialistVote[]` (`engine/shared/contracts/scanner_models.py:86`) — `family_scores: dict[str,float]`(엔진이 커버하는 family만)·`tags`·honest `NOT_IMPLEMENTED`/`NOT_EVALUATED` vote |
| 실행 경로 2종 | ①**route/specialist_runner** `_ENGINES` 균일 `(ClassifiedCandidate)->SpecialistVote`(ALWAYS+DAILY_STRUCTURE) ②**enrich/enrich_runner** provider-gated soft enricher 테이블(ENRICH) |

## 2. 현구현 매핑 (engine/signals/ — 8 하위폴더)

> 구 `v3_discord/scanner/*` 경로는 Stage 3에서 `git mv`(byte-identical R100)로 **현 위치 정착 완료**.
> 아래는 현행 실경로. 이동 순수성·소비처 재배선은 §3 참조.

| 폴더 | 모듈(핵심) | 역할 |
|---|---|---|
| `factors/` | rs_rating(133)·factor_momentum(403) | cross-sectional 모멘텀 팩터(RS 1-99·residual/dynamic) |
| `flow_signals/` | broker_flow·supply_flow·foreign_member_trend·credit_balance·short_interest·execution_strength·order_book_imbalance·close_strength(8) | KR 수급·호가 microstructure soft 신호 |
| `fundamentals/` | piotroski·sue_pead·dart_disclosure(3) | 회계품질·어닝서프라이즈·DART severity |
| `event/` | news_velocity(66) | 뉴스 velocity soft 신호 |
| `enrich/` | signal_enrichment 6서브(flow·momentum·intraday·fundamentals·news·**breadth**) + enrich_runner(146) | leaf 신호 소비→SpecialistVote 태그 합성. provider-gated |
| `route/` | engine_router(48)·specialist_runner(211) | 후보→엔진 라우팅(registry 파생)·엔진 실행 fan-in |
| `indicator_feed/` | kis_indicator_feed(319) | KisIndicatorFeed(rvol/atr over KIS 일봉) — read-only·order-path 인접 |
| `specialists/` | 33 .py + adapters 6 + 루트합류 6(anchored_vwap·connors_rsi·htf_support·weekly_bars·level_confluence·intraday_signals) = 45 | 차트패턴 16종·아키타입 디텍터·per-stock 지표 |

**과도기 잔재(추적)**: `indicator_feed/kis_indicator_feed`가 `v3_trader.execution.kis_client`(read-only)를
참조 — `engine/shared/kis` 승격 시 해소(system_flow_map §4-A2·shim 상향 import 청산과 동일 뿌리).
**breadth**: enrich에 transitional 동거 중, MIGRATION상 03 market_context 소속 → 03 유닛에서
`engine/signals/enrich/breadth` → `engine/market_context/breadth` 재이관 예정(__init__ re-export도 그때 정리).

## 3. 구현 현황 (Stage 3 — byte-identical relocation, 로직 변경 0·원칙 G 동결)

- **8 유닛 전량 이동 완료** — `git mv` R100(SHA-identical)·소비처 재배선 완전·pytest 4327 회귀 0·ruff clean·
  import smoke OK·manifest 무결성 OK. 커밋 = Stage 3.
- 소비처 재배선 규모: factors 10/10 · flow_signals ~20 · fundamentals ~10 · event ~4 · enrich ~25 ·
  route ~7(패키지-import 2 테스트 포함) · indicator_feed ~4(order_loop + 테스트 3) · specialists ~50(패키지-import 1).
- **02 stage 완료** = 8 하위폴더 정착 + specialists lookahead 보완 I(아래 §4).

## 4. 잔여 작업

- [x] **lookahead circular leak 보완 I**(2026-06-22) — 차트패턴 6 디텍터(head_shoulders_top·triple_bottom·
  symmetrical_triangle·price_channel·descending_triangle·vcp)가 최신봉을 pivot 확정∧breakout 판정에 동시
  사용하던 circular leak을 strictly-past(`base[:-1]`/`structure_bars`)로 정렬·최신봉은 breakout 트리거로만.
  잔여 leak 2건(price_channel containment 루프·vcp base_vols) 추가 적발·수정. 회귀테스트 2 신규(pytest 4329).
- [ ] **drift-guard 테스트 커버리지 follow-up** — sym_triangle·price_channel·descending_triangle·vcp 4종은
  fix 적용·검증됨이나 short-final-leg drift-guard 테스트 미비(`_build`에 final-leg param 없음). MIGRATION §5b I.
- [ ] **breadth 재이관**(03 유닛에서) — enrich→market_context.

## 5. 감사 findings 귀속 (2026-07-05 — system_flow_map §11.2에서 이 stage로 승계)

| # | 요지 | 심각도 | 근거(file:line) |
|---|---|---|---|
| **F(type-routed 스텁)** | type-routed 엔진 6종(momentum/orb/vwap/gap/swing/event) 미라우팅 — registry 미등록 stub. classifier가 candidate_type을 독립 배정(활성화로 전달)하므로 스텁 의존 없음이나, **실구현 부재 = 실후보 SWING_BREAKOUT 편향의 구조 원천** | 🔶 S2 | `route/engine_router.py:9-13`(docstring)·`route/specialist_runner.py:210` |
| **F10** | **ENRICH 드리프트 무가드** — registry 드리프트 가드가 ALWAYS+DAILY_STRUCTURE만 커버(`engine_registry.py:60-63`), ENRICH는 별도 enrich_* 경로라 **제외**. ENRICH spec ↔ `ENRICH_RUNNERS` toggle_name(`enrich_runner.py:91`)이 **손동기화** — 오타 시 침묵 미실행 | S3 | `engine_registry.py:60`·`enrich_runner.py:91,141` |
| **close_strength partial-bar** | `compute_close_strength`는 **완료 일봉** 계약(honest-None·clamp 날조 없음)이나 enrich 경로가 scout.bar 소비 → 비-premarket profile서 **미완료 종가**로 계산 가능. **측정만 오염**(실경로 data_quality_gate가 corrupt 제외) | S3 | `flow_signals/close_strength.py:50` |
| **family_scores 죽은 계층** | 전 엔진 `family_scores={}` (honest — calibration 전 점수 날조 금지, §6.7) → aggregate가 **0.0만 생산·결정 소비 0**. prior-first 정합상 "삭제 vs 채움" **owner 판정 대기** | S3 | `route/specialist_runner.py:84,100,122`·family_score_aggregator |
| **신규 specialist 확장 마찰** | specialist 1종 추가 = **4곳 손편집**(detector+adapter · specialists `__init__` 재노출 · `_ENGINES`(`specialist_runner.py:170`) · `ENGINE_REGISTRY`(`engine_registry.py`)). 확장 비용 기록 | 기록 | — |

> 인접 유닛으로 귀속된 findings(이 stage 코드 무관): credit lookahead(§5b D·providers) · E/F 펀더멘털 as-of
> (§5b·03/11) · G specialist_runner 예외 미하드닝(§5b·MAJOR availability, per-engine try 권고) · H family_score_aggregator
> None-vote crash(latent·04). 원문 = §11.1 등록부.

## 6. 불변식 (위반 시 stage 무효)

- **look-ahead 규율(강)**: 완료봉 전용 · forming bar 배제 · cross-sectional momentum 시점 정합 · 차트패턴
  detect_swings 인과성(strictly-past base) · residual β는 `[t-window,t)` prior만. 신규 누수 도입 0(보완 I 이후).
- **honest-None**: 미구현/미검증 신호 **날조 0** — `family_scores={}` + `NOT_IMPLEMENTED`/`NOT_EVALUATED` vote.
  clamp로 강/약 날조 금지(close_strength corrupt→None). 0-100 변환은 calibration 전 magic이라 금지(§6.7).
- **soft-only**: 이 stage 산출은 전부 soft 가중(하드 차단 아님). dart_disclosure severity만 소비처(게이트)가 hard 판정.
- **relocation 순수성**: 로직 변경 0(원칙 G 동결) — 룩백/임계/streak/z-score/percentile 파라미터 불변.


## 엔진 로스터 재균형 슬라이스 (2026-07-06 owner 문답 등재 — "진입이 S04 뿐" 근본원인 A축)
실측: 데일리 구조 authority 엔진 21개 중 **16개가 SWING_BREAKOUT emit**(삼각형·깃발·컵핸들 등 차트패턴
전부 돌파 계열) vs 눌림/추세/갭 = 5개 — 후보 25/28 SWING_BREAKOUT 편중의 직접 원인(§2 "SWING_BREAKOUT
편향의 구조 원천" = type-routed 스텁 6종 미구현과 동전의 양면). 진입권한 개방(R1 C축)만으로는 후보 풀이
얇아 진입 다양화 체감 불가.
- [~] 눌림/반전 공급 확충 1차 ✅(2026-07-06 2d859aa — Connors 반전 경로·QS 눌림 경로·52주고
      근접존 확장, 전부 문헌 verbatim·additive). 잔여 = ①emit-band 일반화(near 기하 출처 있는 곳만)
      ②SWING_BASE 신설 = defer(전 파라미터 C급 — research 박제) ③OVERSOLD_CONNORS/QS_PULLBACK 태그의
      _DETECTED 승격 여부 = owner 판단(registry 자동측정 대상화) ④KOSPI200 중형 유니버스 soft 축.
- [ ] zone 생산 품질(13 plan §7 기등재)과 합류 — 눌림 후보의 지지 zone 유효율(현 1/5)이 함께 올라야
      D3 사다리 실효.
- 선행 완화 = 04 ranking archetype quota(선별 B축 — 동일 문답에서 착수)·측정 = shadow 후보 구성/진입
  분포 주간 추이.
