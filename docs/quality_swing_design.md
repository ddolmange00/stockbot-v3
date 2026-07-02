# 우량주 워치리스트 → regime별 진입 → 지지선 분할매수 통합 설계 (SSOT)

> 산출: ultracode 멀티에이전트 파이프라인(그라운딩→4축 병렬조사→합성→7렌즈 적대검증→등급, 61 에이전트).
> 등급 **B**, `ready_for_implementation=true`(trade-inert 슬라이스 한정). confirmed 9/47 raw(find→refute).
> 검증 티어: deep-review(Claude 계열=상관 맹점) + 메인 Claude 실코드 ground-truth. **모델-독립 frontier 교차 없음**
> (order-path 슬라이스 L0~L3은 attended + Codex/자체스택 별도 게이트). 작성 2026-06-11.
> 흡수: value_pullback 설계(하락 regime 칸 1개로 재배치·원문 2026-07-02 정리 삭제·git 이력 보존) + 워치리스트 W1-W3 + M-INTAKE.

---

## ★0. 대표님 핵심 우려와 해소 방향

**우려**: "하락장 지지선 저점매수만 고집하면 삼성전자·SK하이닉스처럼 안 떨어지고 몇백% 오르는 우량주를
영원히 놓친다(opportunity cost)." → 저점매수는 전략의 *일부*여야지 전부가 아니다.

**해소 = regime별 진입 전환.** 단 **정직 표기(MF-2 MAJOR)**: "상승장 얕은 눌림에 올라타기(TREND_PULLBACK)"는
방향은 맞고 부품도 일부 있으나(POCKET_PIVOT/MOMENTUM_52W adapter 실재) **composite emit 함수는 미구현이고
forward edge가 측정된 적 없는 가설**이다. measure-first(원칙 G): 측정이 "TREND_PULLBACK < 저점매수"를
부정하면 이 진단 자체가 무너질 수 있음 — 며칠 측정 후 ≥2 disjoint cohort 통과 전엔 family={} 태그-only.

---

## 1. regime별 진입 매트릭스 (설계 핵심)

| regime | 판정(룰베이스, 완료봉) | 진입 방식 | archetype/playbook | 측정 cohort |
|---|---|---|---|---|
| **BULL**(상승추세) | MA 정배열(20>60>120) ∧ ADX≥임계 ∧ price>MA20 | **추세 올라타기** — 돌파(TREND_BREAKOUT) 또는 **얕은 눌림(MA20/50)+D+1 반전봉**에 진입(큰 조정 안 기다림) | TREND_PULLBACK / TREND_BREAKOUT(=SWING_BREAKOUT 재사용 검토) | per-stock 추세×archetype |
| **SIDEWAYS**(횡보) | ADX<임계 ∧ price가 박스 내 | 박스 하단 매수 / 상단 부근 회피(mean-reversion) | SWING_PULLBACK_BUY(기존) | confluence_count 버킷 |
| **BEAR**(하락추세) | MA 역배열 ∧ price<MA20 | **우량주 지지선 저점 분할매수** + 더 보수적·현금비중↑ | VALUE_PULLBACK_BUY(우량∧반전, kospi_trend_ok opt-out) | VALUE_PULLBACK 3층 cohort |

★핵심: regime은 **시장 전체(KOSPI)** 와 **종목 per-stock** 둘 다 본다. 시장이 하락장이어도 *개별 우량주가
상승추세*면 TREND_PULLBACK으로 올라탄다(삼전·하닉 놓침 방지). 시장 게이트(`kospi_trend_ok`)를 종목 추세
게이트(`per_stock_uptrend_ok`)로 대체하는 게 L1.

---

## 2. 4축 조사 결론

### 축1 — 우량주 식별 (대/중/소형)
- **3축 quality**: Piotroski F-score(값, binary gate 금지) + SUE-PEAD + QMJ(profit/safety/growth). KR 적용은
  forward 측정으로만(QMJ는 US long-short, long-only는 알파 귀속 불가 — 꼬리위험 완화 보조로만).
- **섹터 로테이션/자금흐름**: sector_rs ∧ supply_flow(외국인+기관 동반순매수) ∧ broker_flow(외국계 우위)
  컴포지트 = `SECTOR_ROTATION_INFLOW` 태그(S6). cross-sectional 비용 0.
- **운영모델(대표님 결정 필요 — 결정 A)**: ⓐClaude 루틴(유망섹터·발전가능성 human-in-loop 선별→봇 전달)
  vs ⓑ봇 자동(뉴스+재무+핫섹터+자금흐름 매주 갱신) vs **하이브리드**(봇이 라벨 자동생성 + Claude가 섹터
  내러티브 검토, 측정 통과 후 가중). 권고=하이브리드(봇 라벨=trade-inert 즉시, Claude 검토=measure 후).
- **우량 마스터 명단(MF-6 정정)**: START 범위 = **라벨 부착+캐시(trade-inert, family 무접촉)**까지. "랭킹/진입
  유일 권위" 아님. quality-first funnel seam(우량 먼저 거르고 가격 조건)은 측정 통과 후 PROMOTION 게이트.
- **비용(CC-3 MAJOR·결정 H)**: 현 `kis_fundamentals._cache`는 in-memory per-process(launchd one-shot=cross-scan
  0적중). 디스크 백킹 신규 필요(`shared/quality_master/<YYYY-MM>.json`). KIS 일일 호출한도 **라이브 probe 선결**
  (2500종목×5콜≈12500콜, ~5-8h 추정·한도 미확인). 확정 전 measurement universe 일부만.

### 축2 — 지지선 (단일 vs 범위)
- **결론: confluence 범위 > 단일 레벨**(여러 지지가 겹치는 zone이 robust). 단 승률 수치(블로그 출처 70%/40%)는
  **V3 가중 근거 사용 금지**(peer-review 아님) — 방향성만, 수치는 forward 측정으로(원칙 G).
- **`level_confluence.py` 신규(S3)**: 현존 5 support 소스(MA50 pullback.py:73, MA20 volume_dryup.py:140,
  recent_low oversold.py:108, 52w풀백, anchored_vwap) + 라운드넘버 → ATR-비례 톨러런스(config, 매직넘버 금지)
  클러스터링 → confluence_count/zone_lo/zone_hi. `playbook_levels`(candidate_schema.py:148) 재사용=스키마 무변경.
  `_merge_level`(candidate_ranker.py:39 보수 collapse)과 별도 계산이라 충돌 없음.
- **TF**: 스윙엔 일봉 우선. 멀티-TF confluence는 주봉 specialist의 support 좌표 emit 여부 미확인(보류).
- **falling-knife 판별(S4)**: oversold.py:102 reversal_candle(close>open ∧ close>prior.close, D+1 완료봉)·
  in_uptrend(close>MA200)·capitulation volume·prior support 거리 4중 confirmation. ⚠️reversal_candle은 현재
  deep-dip 아키타입에만 배선 → rising-trend 얕은 풀백 경로엔 **신규 look-ahead-safe 함수 별도 구현**(oversold.py:102
  동형). RSI divergence는 트리거 금지(필터로만).

### 축3 — regime별 진입 (대표님 우려 직접)
- **3-state 분류기(S2·결정 D)**: 현 `compute_kospi_regime`(kospi_regime.py:48)는 2-state(추세 절반).
  `KospiRegimeState{BULL/BEAR/SIDEWAYS}` 룰베이스(MA배열+**ADX 신규**+ATR-ratio, **HMM 금지**=CLAUDE ⛔hmm/gmm,
  완료봉만). ⚠️ADX는 코드·문서 전체 0건 = 신규 구현. scanner-side context 태그만, activation 무영향.
  ⏸**후순위 판단(2026-06-11)**: regime별 진입의 *1차 축은 per-stock 추세(S1, 완료)* — 종목이 상승추세면
  시장이 횡보여도 올라탄다(삼전 케이스). 시장 regime(S2)은 KOSPI 지수를 **scanner가 fetch하는 배선이
  선행**(현재 트레이더 kospi_regime_feed에만 존재, scanner는 market_breadth=전종목 internals만 봄). 순수
  함수만 만들면 소비처 없는 dead code(원칙 D) → KOSPI 지수 scanner 배선 + 즉시 소비처(측정 cohort 태그
  or 진입 분기) 확보와 묶어 후속. per-stock(S1)으로 regime별 진입의 핵심은 이미 substrate 확보됨.
- **per-stock 추세 태그(S1, ✅구현 `trend_state.py`)**: pullback.py:80 `in_stage2`(close>MA50 ∧ close>MA200 ∧
  MA50>MA200, 실재 확인)를 **3-state로 확장** — `STOCK_TREND_UPTREND`(정배열=Stage-2)/`STOCK_TREND_DOWNTREND`
  (역배열)/`STOCK_TREND_SIDEWAYS`(혼조) always-tag engine_vote(binary 아님 — 측정 cohort가 상승/횡보/하락
  3분류로 풍부해짐). windowed validity(소비 윈도우만 검증·history 길이 편향 제거). cohort 분류축 = 측정 전제.
  family={}. ⚠️M1 cohort 소비자는 이 `STOCK_TREND_*` 문자열을 키로(prose의 옛 `TAG_STAGE2_UPTREND` 아님).
- **trend-following vs mean-reversion**: regime-conditional(상승=TF, 횡보=MR). 학술 방향성만 채택, V3 측정으로 확정.

### 축4 — 엔진 격차
| 격차 | 현 상태 | 슬라이스 |
|---|---|---|
| regime 3-state 분류기 | 2-state(kospi_trend_ok)만 | S2(신규 ADX+ATR) |
| confluence 지지선 | 단일 레벨들(key_levels) | S3(신규 클러스터링) |
| falling-knife 판별 | oversold 아키타입에만 | S4(rising-trend 경로 신규) |
| 우량 마스터 명단 | scout 통과분만·in-memory | S5(신규 월배치+디스크) |
| 섹터 자금흐름 컴포지트 | 개별 신호 분산 | S6 ⏸보류(supply/broker 라이브 provider 미배선=probe-gated → 라이브 0 샘플, deep-review MAJOR) |
| anti-martingale 분할진입 | 단일 진입만(grep 0) | L3(신규, 최후순위) |
| opt-out(하락장 진입) | **미구현(BL-1 MAJOR)** | L0(첫 order-path 게이트) |
| 워치리스트→트레이더 연결 | 의도적 차단(scanner-private) | L2(producer-side 투영) |

---

## 3. 구현 슬라이스 (trade-inert 먼저 → 측정 → 게이트된 order-path)

| 슬라이스 | 내용 | 파일 | trade-inert | 게이트 |
|---|---|---|---|---|
| **S0** | 문서 정정(이 문서가 흡수) | docs | ✅ | none |
| **S1** ✅구현 | per-stock 추세 3-state `STOCK_TREND_{UPTREND,DOWNTREND,SIDEWAYS}` always-tag | specialists/trend_state.py·adapters.py·engine_router·specialist_runner | ✅ | none |
| **S2** ⏸후순위 | 3-state regime 분류기(MA+**ADX 신규**+ATR, HMM 금지) | kospi_regime.py·scanner 신규 | ✅ | none |
| **S3** ✅구현 | `level_confluence.py` 클러스터링 + ranker `LEVEL_CONFLUENCE_N` 태그 | scanner 신규·candidate_ranker | ✅ | none |
| **S4** ✅구현 | falling-knife 반전확정 always-tag(`REVERSAL_CANDLE_CONFIRMED`/`NO_REVERSAL_CANDLE`/`CAPITULATION_VOLUME`) | specialists/reversal_confirmation.py·adapters·router·runner | ✅ | none |
| **S5** | 우량 마스터 월배치+디스크 캐시 | kis_fundamentals.py·신규 배치 | ✅ | **KIS 한도 probe** |
| **S6** ⏸보류 | 섹터 자금흐름 태그(`SECTOR_ROTATION_INFLOW`=sector_rs∧supply∧broker) | scanner | ✅ | **supply/broker 라이브 provider 배선(probe-gated)** |
| **S7a** ✅구현 | VALUE_PULLBACK 3층 cohort(`VALUE_PULLBACK_COHORT`/`QUALITY_DIP_ONLY`/`REVERSAL_ONLY`, 우량×반전·자유문자열·스키마 무변경) | quality_reversal_cohort.py·candidate_ranker | ✅ | none |
| **S7b** [GATED] | VALUE_PULLBACK candidate_type/playbook 토큰 등재 + opt-out + adapter emit | candidate_schema·activation_policy·adapters | ❌ | 결정 E/B + 측정 통과 |
| **M1a** ✅구현 | cohort 태그 forward 측정 경로 확인(tag_verdict가 화이트리스트 없이 全 engine_votes per-tag 측정 → S1/S3/S4/S7a 자동) + 회귀 가드 | tag_verdict.py(무변경)·테스트 | ✅ | none |
| **M1b** 후속 | measurement candidate(소형주) forward verdict 배선 + 교차 cohort(추세×archetype, thesis_cohort) | run_eod_verdict·launchd | ✅ | **measurement 데이터 누적 + launchd 승인** |
| **L0** | opt-out 메커니즘(SUBTRACTIVE 패스 + corroboration 재주입 차단) | activation_policy.py·defaults.py | ❌ | **측정 통과 + attended** |
| **L0b** | 측정코호트 오염 방화벽(loader _classify scan_profile 거부) | candidate_loader/loader.py | ❌ | order-path |
| **L1** | `per_stock_uptrend_ok` activation 조건 신설 | conditions.py | ❌ | 측정 후 |
| **L2** | activation 매트릭스 분기 + 워치리스트 producer-side 투영 | activation_policy·scan_orchestrator | ❌ | L0/L0b 후 |
| **L3** | `plan_tranches` anti-martingale 분할진입 | risk_sizer.py·order_loop.py | ❌ | **최후순위, L3 reaper(probe-BLOCKED) 선결** |

**M1 측정 cohort 5종**: ①per-stock 추세×archetype(TREND_PULLBACK vs 저점매수 net-of-cost edge — ★대표님
우려를 데이터로 판정) ②confluence_count 버킷(count↑→바운스 hit↑?) ③VALUE_PULLBACK 3층 ④fund_flow 컴포지트
⑤quality-first 스크린(RVOL-only vs 우량-우선). BHY q 유의 ∧ ≥2 disjoint cohort probation 통과 후에만 가중/게이트.

---

## 4. 오너(대표님) 결정 항목

- **A. 우량주 운영모델**: Claude 루틴 vs 봇 자동 vs **하이브리드**(권고). 결정에 따라 S5 방향 갈림.
- **B. 상승 regime 칸 추가 승인**: VALUE_PULLBACK을 '전부→하나'로 격하 + TREND_PULLBACK/TREND_BREAKOUT 추가
  (권고=승인, 대표님 우려 직접 해소). ★부품 정직: TREND_PULLBACK composite emit 미구현=S1/S4 신규.
- **C. universe**: ⑶ M-INTAKE 측정universe만 소형주 검증 후 통과분 편입(권고, 누수0·이미 가동).
- **D. regime 분류기**: 룰베이스(MA+ADX+ATR) 권고(HMM=CLAUDE ⛔). ADX 신규 구현.
- **E. 토큰 등재**: candidate_type `VALUE_PULLBACK`/`TREND_PULLBACK`, playbook `VALUE_PULLBACK_BUY`/`TREND_PULLBACK`
  영구 등재(by_playbook 등록 필수). 권고=등재.
- **F. support-stop sim**: ATR/−3% proxy 먼저 측정+L-VP2 연기(권고, 회귀위험). [대표님 이미 채택]
- **G. opt-out(L0) 선결 승인**: BL-1 — opt-out 미구현이면 하락장 후보 영구 정체→측정 불가. L0를 order-path
  첫 게이트 슬라이스로(corroboration 2차 재주입 차단 포함). 권고=승인.
- **H. 우량 마스터 비용**: KIS 일일 호출한도 라이브 probe 선결. 확정 전 measurement universe 일부만.
- **I. 분할진입(L3) 시점**: L3 reaper(probe-BLOCKED) 선결 + _grow_position 책임분리. 권고=최후순위.

---

## 5. 잔여 위험 (정직 표기)

- **모델-독립 교차 부재**: deep-review(Claude 계열 상관) + 메인 ground-truth만. order-path(L0~L3)는 attended +
  /codex-safety(쿼터 가용 시) 또는 자체스택+규율. verdict에 잔여위험 명시(internal_review §2-4).
- **TREND_PULLBACK 가설**: 진입로직 미구현·미측정. forward edge가 '저점매수보다 낫다'를 부정하면 §0 진단이
  무너질 수 있음. M1 ≥2 disjoint-cohort 통과 전엔 family={} 태그-only.
- **F8(MINOR)**: READY 후보가 며칠 뒤 진입될 때 D+1 reversal 신선도가 candidate 파일로 운반 안 됨(scan일에만 계산).
  value trap이 며칠 단위로 무너지면 미감지 가능. M1 측정 후 필요시 archetype-scoped daily recheck.
- **검색 수치 금지**: confluence 70%/40%·volume profile 70-80%는 블로그 출처 → 가중 근거 금지, 방향성만.
- **BL-3 방화벽**: 측정/거래 dir 분리가 유일 방화벽(name-only 가드는 둘 다 동일 커스텀경로 오설정 시 우회)
  → L0b로 in-file scan_profile 2차 방화벽.
- **미확인(원칙 A)**: KIS CFO 엔드포인트·QMJ payout 축·주봉 support 좌표·KIS 일일 호출한도.
