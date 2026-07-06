# 02 signals — research (자료조사 근거·출처·검증도)

> 상위 지도 = `flow/system_flow_map.md`. 이 문서 = 02 stage 신호 근거·prior·검수 이력(유실 금지).
> 흡수 원본 = 구 `research/` 8파일 + `plan/` 완료 로그의 검수 결과. 검수 표기 = self-reviewed, no cross-model.

## 1. 신호 카탈로그 — 이론 근거·prior 출처

전부 **scanner-side soft 신호**(SpecialistVote 태그, family={} measure-then-weight). 임계·룩백·streak·
z-score·percentile 파라미터는 **측정-게이트 동결**(원칙 G) — 이론 prior로 채우고 shadow로 조정.

### factors
| 모듈 | 근거 | prior/파라미터 |
|---|---|---|
| rs_rating(133) | IBD Relative Strength Rating 1-99 — per-stock cross-sectional momentum | percentile rank(self-inclusive=누수 아님·검증) · T4/AB-0002 |
| factor_momentum(403) | Residual & Dynamic momentum(V2 engine port) | residual β = `[t-window,t)` prior만 · skip window 제외 |

### flow_signals (KR 수급·microstructure)
| 모듈 | 근거·역할 | 유의 |
|---|---|---|
| broker_flow(188) | 거래원(회원사) 외국계 순매수 우위 | 수급 데이터 T+1~T+2 공시 지연 → 시점 정합 |
| supply_flow(153) | 외국인+기관 동반 순매수 streak | streak 길이 = 측정-게이트 |
| foreign_member_trend(145) | 외국계 회원사 순매수 추세 | 동상 |
| credit_balance(176) | 신용잔고 급감(forced-deleveraging clearing) | ⚠️ credit lookahead(§5b D 참조) |
| short_interest(161) | 공매도 잔고(급증 리스크/급감 squeeze) | 공시 지연 |
| execution_strength(107) | 분봉 매수강도(directional-volume) | — |
| order_book_imbalance(138) | 호가 OFI-family microstructure | z-score std div0 가드 |
| close_strength(88) | 종가 강도("그날 잘나간 종목") | ⚠️ 완료봉 계약(partial-bar 오염 주의·plan §5) |

### fundamentals
| 모듈 | 근거 | 시점(as-of) |
|---|---|---|
| piotroski(138) | Piotroski(2000) F-Score 9항목 회계품질 | 직전 회계연도 as-of |
| sue_pead(140) | SUE-PEAD 표준화 어닝 서프라이즈 모멘텀 | 어닝 발표일 as-of |
| dart_disclosure(190) | DART 공시 severity 분류(부정공시 hard-risk) | as-of=완료봉 앵커(⚠️ §5b F 설계결정) |

### event / specialists
- **news_velocity(66)**: 뉴스 빈도/velocity soft 신호(자기완결·scanner import 0). div0=window_hours≤0 가드.
- **specialists(45)**: 차트패턴 16종·VCP·oversold·pullback·momentum·gapdown/up·squeeze·volume_surge/dryup·
  tail_reversion·trend_state·reversal_confirmation·overhead_supply·limit_up + 루트합류 6(anchored_vwap·
  connors_rsi·htf_support·weekly_bars·level_confluence·intraday_signals). high-recall 디텍터.
  내부 SSOT: `_swings`(causal zigzag)·`_util`. 차트패턴 lookahead 이력 → §3.
  chart-patterns 라이브러리 근거 = `[[project-chart-patterns-library-20260614]]`.

## 2. 실행 배관 근거

- **engine_router(48)**: 후보→specialist 라우팅. run list = `engine_registry`(SSOT) **파생**(정적 리스트 아님).
  ALWAYS + (일봉 attach 시)DAILY_STRUCTURE, EngineToggleConfig 필터. 토글 없으면 legacy list와 byte-identical
  (test_engine_registry 핀). **type-routed 6종(momentum/orb/vwap/gap/swing/event)은 미등록 stub·의도적 미라우팅**
  — 라우팅 시 NOT_IMPLEMENTED 노이즈가 engine_votes/tag_verdict 오염(원칙 D). 실구현 시 EngineSpec 추가.
- **specialist_runner(211)**: 엔진 실행 fan-in. 미등록 엔진 = 점수 날조 stub 대신 `NOT_IMPLEMENTED` vote만
  (family_scores 비움·랭킹 무영향). ⚠️ `run_all_specialists` handler 예외 미감쌈(§5b G — availability 리스크).
- **enrich_runner(146)**: provider-gated soft enricher 테이블 `ENRICH_RUNNERS`(toggle_name·intraday_capped·run).
  table order == 원 if-chain order(vote order 보존). supply_short만 provider-present 게이트 없음(None 자체 처리).
  ⚠️ ENRICH는 registry 드리프트 가드 밖(plan §5 F10).

## 3. 검수 이력 (Stage 3 relocation·자체+구 Codex 검수)

> ⛔ 아래 "Codex 적대검수"는 **2026-06-22 당시 기록**(Codex 중단 2026-06-28 이전). 현행 재검수는
> 자체 스택 단독(self-reviewed, no cross-model). 검증 사실 자체는 실코드 대조로 확인됨(맹신 금지 적용).

- **8 유닛 이동 검수**: A)이동 순수 R100(SHA-identical)·소비처 재배선 완전·잔여 0 B)수치 clean
  (div0/std0/NaN/inf 가드·None/False 경로·완료봉 계약·forming bar 배제).
- **factors**: lookahead clean — 완료봉 계약·residual β prior만·percentile self-inclusive(누수 아님)·
  zero-dispersion 빈결과 차단.
- **enrich**: __init__ re-export 73 공개 API 보존(breadth 포함)·순환 0.
- **specialists MAJOR lookahead 재현→보완 I(2026-06-22)**: 6 디텍터가 최신봉 pivot 확정∧breakout 동시 사용
  =circular leak 적발. strictly-past(`base[:-1]`) 정렬로 수정. **2라운드 검증**: R1서 잔여 leak 2건 추가 적발
  (①price_channel containment 루프 `range(n)`→structure bars ②vcp base_vols `for b in base`→structure_bars),
  R2 검증 통과. 회귀테스트 2 신규(head_shoulders·triple_bottom short-final-leg, pytest 4329).
  double_top·rectangle은 이미 `base[:-1]` 사용(precedent grep 확인).

## 4. 인접 유닛 결함 (이동 파일 무관 — §5b/§11.1 등록부 승계, 유실 금지)

| # | 위치 | 요지 | 상태 |
|---|---|---|---|
| D | `kis_credit_provider.get_credit_balances` | `FID_INPUT_DATE_1=""`(최신 30건)·파서 date-cap 없음 → 과거 replay/backfill에 미래 신용잔고 부착(lookahead). **라이브 scan은 정상**(trading_date=today). 결함 위치=providers, flow_signals 무관 | ⏳ deferred(권고: 파서 date-cap `date≤trading_date`) |
| E | `kis_fundamentals` | 최신 annual EPS None → `continue`로 prior year를 latest 승격 → SUE 신선도 오류 | ⏳ deferred |
| F | DART as_of=`latest_completed_date`(가격봉) | 월요일 장전 스캔이 주말/장전 hard-risk 공시(상폐/횡령) 누락 fail-open. PIT 일관성 vs 신선도 = **설계결정** | ⏳ owner |
| G | `specialist_runner.py:69,73` | `run_all_specialists` handler 예외 미감쌈·comprehension → 한 엔진 예외가 전체 스캔 사망. `scan_orchestrator:318` 호출 try 밖. enricher는 의도적 fail-soft(317-325)인데 specialist는 미하드닝=평행 리스크 | ⏳ 우선(권고: enricher 패턴 정렬·per-engine try→loud log+ranking-inert error vote) |
| H | `family_score_aggregator:28`·`candidate_ranker:115` | `vote.family_scores`/votes 무조건 접근 → None vote crash. 현 38 엔진 None 미생산(latent). 04 ranking 영역 | ⏳ latent |
| I | specialists 6 디텍터 | lookahead circular leak — **보완 완료**(§3). 잔여 = 4종 drift-guard 테스트 커버리지 | ⏳ follow-up |


## 비-돌파 진입 자격 prior (2026-07-06 외부조사 — 로스터 재균형 A축 값 근거)
> 조사 = 4트랙 병렬·전 수치 1차 출처 원문 대조(스니펫-only 기각). 진입-측 자격만(관리 prior 는 S03 research).

**눌림(QS 규칙·B급)**: close>MA200 ∧ close<MA20 ∧ RSI(5)<45 (SPY 1993~2021 승률 82%·QS 백테스트
verbatim) ∧ 되돌림≤67%(Bulkowski ⅔ 생존 분포 — **피보 레벨 판정 = 실증 기각** "no spikes at 38/50/62")
∧ 눌림 거래량<0.6×50일 평균(C·단일출처·40~60% 범위 상단 = 덜 배제적). 지지 근접 단일 임계 = 실증
부재(미확정 — 기존 confluence 계층 위임). KR 직접 실증 = 공백(정직).
**과매도 반전(Connors 계열)**: RSI(2)<10 ∧ close>MA200 (C 규칙+B 백테스트·다출처 수렴·<5 = 강신호).
개별주 최강 실증 = cumulative RSI(2) 2일합<10 (미 대형주 1998~2022 승률 65%·CAGR 26.6% — Quantitativo·
후속 검토 대상). Alvarez 변형(-5% 지정가 대기) = D3 사다리와 방향 정합.
**52주고 근접존 0.88–0.97(A-1 채택 값·검수 F1 박제)**: George-Hwang(2004)의 52주고 근접도는 연속
팩터(경계 임계 실증 없음) → 구 [0.90,0.95] 관측 밴드를 대칭 ±0.02 확장한 파생 prior(더 넓은 관측 =
덜 배제적·검출 감소 방향 아님). 문헌 verbatim 아님 — 미검증·shadow cohort 로 폭 조정.
**베이스/VCP**: 전 파라미터 등급 상한 C(학술 분리검증 부재) → **신설 defer 판정 정합**(내부 조사 3순위).
**KR 이전성(A/B·핵심)**: KR 광역 유니버스 = 모멘텀 통계적 무의미·단기 반전 우세(arXiv 1208.2775·
1211.6517·김영희-엄찬영) → **반전/눌림 확충은 KR 팩터 결에 정합**(돌파 16/21 편중이 역행이었음). 단
CKS 1999 재해석: 지지선 저가매수 = 초과손실 리테일 흐름과 같은 편 — 진입만으론 부족·청산 엣지 필수
(S03s 평균회귀 manage 실값이 그 역할·shadow 필수). 반전 엣지 최적 유니버스 = KOSPI200 중형(초대형
회피) — soft 측정축으로만(over-filter 금지).
**내부 실측(같은 날)**: 편중 직접 원인 = 엔진 수(16:5)가 아니라 **emit-band 비대칭**(돌파 = detected
OR near 255건 vs 비돌파 = 완전확정만 6건/433). 베이스/바닥 6종 재분류 기각(돌파 진입 기하 —
tail_reversion 오배선 선례). V2 카탈로그 미이식 비돌파 진입 엔진 = 없음(전량 기이식).
