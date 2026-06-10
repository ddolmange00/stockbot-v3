# VALUE_PULLBACK 아키타입 설계 (SSOT)

> 산출: 2-라운드 체계적 멀티에이전트 파이프라인. R1(리서치4→합성→검수→등급, 12에이전트)=등급 B.
> R2 다듬기(재조사4→델타→검수→재등급, 7에이전트)=**등급 A, ready_for_implementation=true(VP1-VP3 trade-inert 한정)**.
> 검증 티어: deep-review 렌즈 + ollama narrow(deepseek-r1, 모델 독립) + 규율 + **메인 Claude 실코드/실데이터 ground-truth**.
> 모델-독립 frontier 교차 없음(scanner-side·trade-inert → `internal_review.md §4` 자급 충분). order-path 슬라이스(L-VP*) 별도 게이트.
> 작성 2026-06-10. R2 갱신 반영.

---

## ★0. R2가 적발한 결정적 구조 사실 (대표님 결정 필요)

R2 재조사가 **실측 데이터로** 아키타입 전제를 흔드는 두 사실을 규명했다(메인이 직접 재검·확정):

1. **현 universe에서 HARD-AND는 후보를 0으로 붕괴시킨다.** 8일치 실 스캔(80 candidate-row) 직접 집계:
   `FUND_QUALITY_STRONG=1`, `TAIL_REVERSION_DETECTED=2`, `CONNORS_RSI_STRONG_OVERSOLD=0`, **AND-공존=0/80**.
   근본 원인은 설계가 처음 가설한 "소형주/IPO 펀더멘털 omit"이 **아니다**(반증). 둘이다:
   - ⒜ **universe_filter 하한(시총 1000억·거래대금 50억, `krx_universe.py:23-26`)이 소형주를 애초 배제** —
     이는 **워치리스트 시스템의 의도("성장 소형주 추적")와 모순**된다(VALUE_PULLBACK이 노출한 더 넓은 이슈).
   - ⒝ **우량(건강·안정 종목)과 oversold(급락 종목)는 같은 날 같은 종목에서 구조적으로 거의 disjoint.**
     QMJ 자체 thesis상 우량주는 하락장에서도 덜 빠진다 → oversold 영역 진입 자체가 희소. 아키타입 전제가 스스로와 충돌.
2. **measure-first 측정에 chicken-and-egg가 있다.** `tag_verdict`/`improvement_loop`는 **written top-10만** 소비
   (`tag_verdict.py:380` `candidates_file`, reject_records 미소비). family 무가중 → scout_score로만 랭크 → VP-eligible 후보가
   top-10에 0/80 진입 → **측정셋 영입 0 → 측정 불가 → 가중 정당화 불가**. 측정 모집단 영입 경로가 없으면 promotion은 **영구 INSUFFICIENT.**

→ 이 둘의 해법이 §4.4의 **3층 cohort + 측정 영입 경로**이며, **universe 모순은 별도 전략 결정**(§7-A).
**측정-우선 + 3층 cohort는 오히려 "우량이 reversal에 edge를 더하는가"를 싸게·trade-inert로 학습하는 올바른 길** —
AND-faithful cohort가 비어도 비교 cohort로 학습이 돈다. 그러나 **아키타입이 의도대로(소형주 우량 눌림목 사냥) 작동하려면 universe 결정이 선행**해야 한다.

---

## 1. 의도 (대표님)
우량주(Piotroski 우량 ∧ DART 부정공시 부재)가 주요 지지선까지 눌린 셋업을, activation에서 `kospi_trend_ok`를 제거해
**하락장이 주력 사냥터**가 되게 한다. 리스크 = falling knife / value trap → 우량 필터 + 지지선 위 구조 + (장차) 타이트 SL.

## 2. 실증 근거 (QMJ 1차출처 verbatim 확정 — 원칙 A)
- **우량이 falling-knife를 거르는 메커니즘 = 학술 근거 있음** (Asness-Frazzini-Pedersen "Quality Minus Junk",
  working-paper/AQR판, US 1956-2012 / Global 1986-2012; `/tmp/qmj.txt` pdftotext verbatim 대조):
  - QMJ 시장 베타 **−0.25**(t −17.02, US)·**−0.24**(t −14.36, Global) [Table VI].
  - 불황기 4-factor 알파 **0.95%/월**(t 5.61) > 평시 0.60%(t 8.63) [Table VII]; Severe Bear(시장 12m<−25%) 알파 0.87%(t 1.65, n=21).
  - QMJ Sharpe 0.58(US)/0.62(Global). 1/3/4-factor 알파 55/68/66 bps(US).
- **⚠️ 컨벡시티 정정(맹신금지 적용)**: abstract는 "mild positive convexity"이나 **본문 Figure 4는 quadratic term이
  positive이되 유의하지 않음("mild concavity", t 2.0은 profitability 부분요소만)** → 1차출처 내부 모순. 정직 표기:
  **꼬리위험 hedge는 음의 베타+불황기 양의 알파 수준에서 robust하나, 컨벡시티(가속완화)는 통계적으로 약한 증거.**
- **⚠️ QMJ는 long-short 팩터**(상위30% long ∧ 하위30% junk short). **long-only 진입은 short-junk 다리를 포기** →
  **QMJ 알파를 VALUE_PULLBACK에 그대로 귀속 금지.** 우량 필터 = 꼬리위험 완화 보조로만. KR 단독 성과 없음 → V3 forward 측정으로만 확정(원칙 G).
- **정통 MR-long(Connors RSI2)의 안전필터 = "200일선 위에서만"** — VALUE_PULLBACK이 빼려는 추세게이트와 동일 기능 → 종목 단위 대체 안전장치(우량+지지선) 필수.
- **KR**: ±30% 가격제한 + VI magnet effect → 하락 종목 제한가 가속·갭·체결왜곡(라이브 probe 영역).

## 3. 실코드 그라운딩 (메인 ground-truth — 추정 아님)
1. 기존 `oversold`/`pullback`은 uptrend HARD 요구 → **downbear 재사용 불가**. `tail_reversion`만 호환(`above_floor`=close>52w_low×mult, 반전봉 미확인=패닉봉 자체 발화).
2. `kospi_trend_ok`는 두 경로(✅ `candidate_ranker.py:48-69`): regime vote union + `policy.universal` 재추가 → 단일지점 차감 필요.
3. **opt-out은 START에서 구조적 NO-OP**: 발동=`allowed_playbooks ∋ VALUE_PULLBACK_BUY`인데 START엔 어떤 adapter도 emit 안 함 → kospi_trend_ok 제거는 측정후 승격 전까지 미발생.
4. 분류 seam은 `classify(scout: ScoutResult)`(가격-only, pre-enrichment)에 둘 수 없음 → **post-enrichment**.
5. 우량 태그=KIS 소스(`signal_enrichment.py:102` `"FUND_QUALITY_STRONG"`), 누락 시 omit이 이미 기본(fail-closed). `FUND_QUALITY_STRONG`=Piotroski F≥7 ∧ 2 annual period — 본질적 희소.
6. `risk_sizer.size_long`=ATR-only(support param 없음). promotion 백테스트=**고정 −3% triple-barrier 전 신호 동일**(`backtest_overfitting_runner.py:563,76-77`), support/ATR stop 미배선 → promotion PASS는 tight-SL thesis 미검증.
7. `CONNORS_RSI_STRONG_OVERSOLD`=CRSI<5(`connors_rsi.py:64`)는 80 row 중 **0회 발화**(사실상 죽은 조건). `CONNORS_RSI_OVERSOLD`=CRSI<15.
8. `VALUE_PULLBACK`/`VALUE_PULLBACK_BUY` 토큰 **부재**(신규).

## 4. 설계

### 4.1 자격(eligibility) — AND 구조필터 (랭킹 가중 아님, family 무접촉)
`VALUE_PULLBACK` 라벨 (전부 동시):
- **우량**: votes ∋ `"FUND_QUALITY_STRONG"` ∧ disclosure `block_entry=False`.
- **지지선 반전**: votes ∋ (`"TAIL_REVERSION_DETECTED"` ∨ **`"CONNORS_RSI_OVERSOLD"`(CRSI<15)**). ★R2 정정: STRONG(CRSI<5)는 0회 발화하는 죽은 조건이라 OVERSOLD로 완화. **단 falling-knife 방어는 tail_reversion 항만 `above_floor` 내장** → Connors 항은 above_floor 무가드이므로, Connors 경로의 knife 방어는 우량-AND + L-VP1의 D+1 reversal_candle 확정 게이트가 담당(§5).
- SUE는 AND 미포함(결측 흔함; cohort 가산축).
- **fail-closed**: 펀더멘털 누락/WEAK/block_entry=True → 라벨 미부여. 한쪽만 충족도 미부여.
- AND = eligibility 구조필터 ≠ score-weighting → `family_scores` 무접촉(원칙 G 정합).

### 4.2 activation opt-out 메커니즘
`ActivationPolicy.opt_out_by_playbook: dict[str, frozenset[str]]`(기본 `{'VALUE_PULLBACK_BUY': {'kospi_trend_ok'}}`).
`merge_activation_conditions` **끝**(union+baseline 누적 후)에 차감 — allowed_playbooks에 opt-out 키 실재 시만. 두 source 동시 제거. `spread_ok` 유지. universal 전역제거 기각. `by_playbook['VALUE_PULLBACK_BUY']=('level_respect',)`.

### 4.3 falling-knife 방어 3층
1. 우량 HARD AND(§4.1, QMJ flight-to-quality). 2. `above_floor` 구조(tail_reversion 항). 3. risk_flag `market_regime_bearish` 스탬프(blocker 아님). + (장차) key_levels.support 좌표 → tight-SL은 L-VP2.

### 4.4 원칙 G 준수 + 측정 계획 (★R2 핵심 정정)
- 출발 완전 trade-inert: 전 vote `family_scores={}`, `context_score=scout_score`만 → 순위 무변경.
- **★3층 측정 cohort**(전부 family 무접촉; AND-faithful이 0이어도 측정 substrate 생존):
  - `VALUE_PULLBACK_COHORT` = 우량 ∧ reversal (primary, AND-faithful)
  - `QUALITY_DIP_ONLY` = 우량 ∧ near-support but reversal 미발화 (비교)
  - `REVERSAL_ONLY` = reversal ∧ 우량태그 부재 (비교)
  → `tag_verdict`가 각 cohort net-of-cost lift 누적 → **"우량이 reversal에 edge를 더하는가"**를 측정. primary가 0이어도 비교 cohort로 학습.
- **★측정 영입 경로(chicken-and-egg 해소, 선결)**: substrate가 written top-10만 소비하는데 VP-eligible=0/80 written.
  → **measurement-shadow 엔트리**(VP-eligible 라벨 후보를 scout 랭킹 무관하게 candidate file에 별도 영속; 랭킹·entry 무영향, family 빈채)
  또는 reject_records 경유(reject_tracker에 VP-cohort 집계 추가, non-trivial). **이 경로 없이는 promotion 영구 INSUFFICIENT.**
- downbear = **cohort GROUPING 축**(engine_votes 태그 금지, `market_breadth.py` 위반 회피). 단일 정의 고정: `close<MA20 ∧ 20d<0`(엄격, ~18%) — 운영 `kospi_trend_ok` FAIL(OR, ~31%)과 표본율 1.7배 격차 명시.
- **측정-전략 mismatch 해소 옵션(§7-B)**: promotion 백테스트는 고정 −3% barrier. support-anchored stop sim을 VP3 측정에 포함(CandidateEntry에 support + `run_overfitting_analysis` per-signal Barriers, support=None→−3% fallback, (−100,0) 클램프) → promotion이 deploy exit를 검증. 데이터-실현 가능·회귀위험(회귀테스트 필수).
- promotion: ≥2 disjoint downbear-cohort 각 DSR>0.95 ∧ purged-PBO≤0.20 ∧ Sharpe>0 ∧ lift>1. small-T(희소) 시 보류·family 비움(원칙 D). BHY q 병행.

## 5. 시퀀싱 + 바운스확정 진입룰 (오너결정 #4 해소)
3단계: ⒜ **START(VP1-VP3, 지금)** = trade-inert + 여전히 market-gated, **측정만**(영입 경로 필수). ⒝ **PROMOTION(L-VP1, 게이트)** = ≥2 disjoint downbear-cohort 통과후 adapter 승격 → opt-out effective → downbear 진입. ⒞ **ORDER-PATH(L-VP2, 게이트)** = support-stop 집행.

**바운스확정 진입(2단, knife mid-fall 배제)**:
1. **스캐너**: 패닉日 D = 라벨+cohort 태그만(trade-inert). **D+1 완료봉에서 `reversal_candle`(close>open ∧ close>prior_close, `oversold.py:102` 동형) 확정 후에만 `VALUE_PULLBACK_BUY` emit**(신규 순수 함수, family 비움, look-ahead-safe 완료봉만). `key_levels.support`=**reclaim 기준레벨**=max(반전확정봉 저가, 직전 스윙저점) — **52주저점/패닉저점 스탬프 금지**(`adapters.py:389` thesis 역전 회피).
2. **트레이더**: `watcher._PLAYBOOK_SPEC`에 `VALUE_PULLBACK_BUY`를 **`_RECLAIM`-유사 분기**(`_PULLBACK` 아님)로 매핑 — trigger=key_levels.support, **price>trigger(위로 회복)에서만 진입**, 과확장 방지 price≤trigger×(1+chase_cap). resting-LIMIT 쓰면 limit은 trigger 위, **패닉저점 아래 절대 금지**(`watcher._pullback`은 limit=target=knife catch).

## 6. 슬라이스 (★R2 순서 정정)
| 슬라이스 | 파일 | trade-inert | 게이트 |
|---|---|---|---|
| **VP1** 스키마 토큰 + opt-out(NO-OP) + reversal 레그 완화 | `candidate_schema.py`·`activation_policy.py` | ✅ | none(자체스택) |
| **VP2** post-enrichment AND eligibility seam + 3층 cohort 태그 | `scan_orchestrator.py`·`models.py` | ✅ | none(deep-review + ollama narrow) |
| **VP-INTAKE** 측정 영입 경로(measurement-shadow 또는 reject_records) ★VP3 선결/동반 | `scan_orchestrator.py`·`candidate_writer`·(또는 reject_tracker) | ✅ | none — **없으면 promotion 영구 INSUFFICIENT** |
| **VP3** cohort 측정 substrate (+옵션 support-stop sim) | `thesis_cohort.py`·`tag_verdict.py`·(`backtest_overfitting_runner.py`) | ✅ | none(measurement-integrity 렌즈; per-signal Barriers는 회귀테스트) |
| **[GATED] L-VP1** D+1 reversal-confirmation 함수 + watcher _RECLAIM-유사 spec + reclaim-level support | `adapters.py`·`watcher.py` | ❌ | ≥2 disjoint downbear-cohort 통과 + order-path 검증 |
| **[GATED] L-VP2** support-anchored stop 집행 | `risk_sizer.py`·`stop_manager.py`·`order_loop.py` | ❌ | order-path /codex-safety(또는 자체+attended) + 라이브 점화 attended |

**신규 토큰**: `CANDIDATE_TYPES += 'VALUE_PULLBACK'`, `PLAYBOOKS += 'VALUE_PULLBACK_BUY'`. cohort 태그(VALUE_PULLBACK_COHORT/QUALITY_DIP_ONLY/REVERSAL_ONLY)=engine_votes 자유문자열(스키마 추가 불요). SWING_PULLBACK 재사용 기각(자동할당·opt-out 누출).

## 7. 오너 결정 대기
- **★A (universe 모순 — 최우선 전략 결정)**: HARD-AND가 현 universe에서 0/80. VALUE_PULLBACK을 의도대로(소형주 우량 눌림목) 작동시키려면 `universe_filter` 하한(시총 1000억)을 archetype별 완화해야 하나 유동성/슬리피지 리스크↑ + 전 스캐너 영향. 옵션: ⑴현 universe에서 3층 cohort로 측정·학습(AND-faithful은 오래 빌 수 있음, 비교 cohort로 학습) ⑵universe 하한 재검토(소형주 편입, 별도 큰 변경) ⑶아키타입 전제 재고. **이는 워치리스트 시스템 전체("성장 소형주")의 universe 정합성 이슈이기도 함.**
- **B**: support-anchored stop sim을 VP3 측정에 포함(strategy-faithful) vs ATR/−3% proxy로 먼저 측정+L-VP2 연기. (per-signal Barriers 회귀위험.)
- **C**: 신규 토큰 `VALUE_PULLBACK`/`VALUE_PULLBACK_BUY` 영구 등재 승인.
- **D**: AND=eligibility 구조필터(family 무접촉) 프레이밍을 measure-before-weight 위반 아님으로 수용.
- (해소됨) #4 바운스 진입룰=§5. #6 downbear 정의=§4.4 엄격 고정.

## 8. 잔여 위험
- **AND_coexist=0/80**은 8일·top-10 한정 표본. 구조적 recall 붕괴 vs top-10 미진입 판별 → 전체 universe(reject 포함) AND-intersection 빈도 며칠 dedicated probe(reject_records는 engine_votes 미보유라 A2는 reject_tracker 집계 추가 필요).
- downbear율 18~31%는 EWY(USD 프록시)=KRW 하한. KRX 1001 실측은 sandbox 로그인게이트로 미완.
- QMJ working-paper판=RAoS 2019 최종판 수치 미대조. KR 단독성과 없음 → forward 측정으로만(원칙 G).
- support-stop VP3 포함 시 `run_overfitting_analysis` per-signal Barriers 확장=단일-Barriers 구조변경 회귀위험(byte-faithfulness 보존).
- reclaim 기준레벨 정확정의 + KR ±30%/VI 갭 체결왜곡=라이브 probe(L3 BLOCKED). MR 진입확정 외부 모범사례 웹리서치 미완(OLLAMA_API_KEY).
- 모델-독립 frontier 교차 부재(자체스택만). order-path 슬라이스(L-VP1·L-VP2)는 별도 게이트 권장.
- 소형주 attach probe 우선순위 하향(universe 1000억 하한이 소형주 배제 → IPO/소형주 omit은 binding 아님; 진짜 제약=quality↔oversold disjointness + universe 모순).
