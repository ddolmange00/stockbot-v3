# V3 스캔 엔진 설계 레포트

> 작성 2026-05-31. 근거: V2 분석기능 카탈로그(`docs/v2_analysis_feature_catalog.md`) + 데이터 가용성(자격증명 승계 확정) + V3 원칙.
> 이 문서는 **무엇을 구현할지의 SSOT**다. 구현 시 각 엔진은 reject_tracker로 효용 검증 후 본채택(원칙 G).

---

## 0. 설계 원칙 (모든 엔진이 따른다)

1. **책임경계 A**: 스캐너 = **고recall 후보 생성기**. 정밀 진입 판단은 trader activation/entry. → 스캐너는 "버릴 건 버리고, 나머지는 태그·점수만". 과도한 정밀도 추구 금지.
2. **hard filter ↔ soft score 칼분리**:
   - **hard(0/1 제외)** = **객관적 거래 불가만** (관리종목·거래정지·유동성·스프레드·시총·가격밴드·STALE/CORRUPT).
   - **soft(태그·랭킹)** = 그 외 전부(품질·모멘텀·수급·뉴스·섹터·레짐). decile/percentile 가중, gate 아님.
3. **매직넘버·단일100점 금지**: V2 안티패턴(F≥7 binary·8축 100점·N/A→0). family별 독립 + 상대 percentile.
4. **archetype별 top-N quota**: 한 archetype이 후보를 독식하지 않도록 종류별 정원.
5. **반과적합**: 새 신호는 reject_tracker 검증(놓친 기회 회수 측정) 통과분만 본채택.
6. **data-honest**: 데이터 부재 = None/omit(날조 금지). N/A flag 분리, 결손 많으면 confidence 하향.
7. **LLM=advisor only**(아키텍처): 뉴스/카탈리스트 해석에 Ollama 사용 가능하나 최종 후보 채택·점수 override 금지.

데이터 가용성 태그: 🟢keyless(pykrx/FDR/KRX) · 🟡KIS(키 보유, 일부 필드 probe) · 📄DART(키 승계) · 🏦BOK(키 승계) · 📰Naver(뉴스 검색, 무료) · ⏳probe(분봉, 월요일) · 🛠built(V3 구현됨) · 🧩stub · ➕new.

---

## 1. 펀넬 구조 (5 레이어)

```
L1 HARD FILTER     거래 불가 제외(0/1)
      ↓
L2 SCOUT           경량 신호로 관심종목 surface (soft)
      ↓
L3 CLASSIFIER      archetype 배정
      ↓
L4 SPECIALIST      archetype별 깊은 분석 (차트/펀더/수급/컨텍스트/뉴스)
      ↓
L5 SCORE & RANK    family 집계 + archetype quota + ARMED/WATCH 티어
      ↓
   CandidateFile → 브리핑(채널별) → trader
```

컨텍스트 엔진(시장레짐·섹터·매크로)은 L1 직전에 1회 평가해 전 레이어에 주입(종목별 아님).

**평가 방식(§6.2 확정)**: L1 hard + L2 scout = **evaluate-all**(탈락해도 전 게이트 통과/실패를 reject_tracker에 기록 — over-filter 측정). L4 specialist/LLM = **short-circuit**(상위 통과분만, 비용 보호). 즉 "어디서 왜 죽었나"는 앞단에서 다 잡히고, 비싼 단은 통과분만 돈다.

---

## 2. 엔진 로스터

### L1 — HARD FILTER (거래 불가 제외)

| 엔진 | 무엇 | 데이터 | 상태 | hard/soft |
|---|---|---|---|---|
| Universe Filter | 시총·거래대금·가격밴드 | 🟢 | 🛠built | hard |
| Data Quality Gate | STALE/CORRUPT | 🟢 | 🛠built | hard |
| Liquidity Filter | 거래대금 하한 | 🟢 | 🛠built(gate) | hard |
| Spread Filter | 호가 스프레드 과대 | 🟡 | 🧩 | hard |
| **관리종목/투자위험/거래정지 제외** | KRX 제재 지정 종목 컷 | 🟢(KRX) | ➕new | hard |
| ~~공매도 과열종목~~ | → **soft 리스크 태그로 이동(L2)**, hard 아님 | 🟢(KRX) | ➕new | **soft(§6.3 확정)** |

→ L1은 "후보가 될 자격"만 본다. 품질·매력도 판단 금지.

### L2 — SCOUT (경량 신호, soft)

| 엔진 | 무엇 | 데이터 | 상태 | 비고 |
|---|---|---|---|---|
| RVOL Scout | 상대거래량 밴드 | 🟢/🟡 | 🛠built | 지표 계산층(아래 5절) 필요 |
| Level Proximity | key level 근접도 | 🟢 | 🛠built | |
| **수급 Scout (외국인/기관 streak)** | N일 연속 순매수+가속 | 🟢pykrx | ➕new | KR 고유 alpha·차트와 직교 |
| **공매도/대차 변화 Scout** | 공매도 급증/급감, squeeze 후보 | 🟢KRX | ➕new | 급증=리스크, 급감+가격강세=squeeze |
| **공매도 과열 리스크 태그** | KRX 공매도 과열 지정 (L1서 이동) | 🟢KRX | ➕new | soft penalty (hard 제외 금지=국장 squeeze 기회 보존, §6.3). 페널티 크기는 매직넘버 박지 말고 calibration |

### L3 — CLASSIFIER (archetype 배정)

후보 archetype(quota 단위): **BREAKOUT · PULLBACK · VWAP_RECLAIM · EVENT_GAP · SWING_BASE · SMALLCAP_MOMENTUM · OVERSOLD_REVERSAL**.
- 현 `candidate_type_classifier`(🛠built)가 rvol/gap/vwap/atr/level로 1차 배정. archetype 세트를 위 quota 단위로 정렬·확장 필요(➕).

### L4 — SPECIALIST (archetype별 깊은 분석)

#### A. 차트 setup 엔진 (archetype 판정) — V2 검증 로직 포팅+재검증

| 엔진 | archetype | 데이터 | 상태 | 우선 |
|---|---|---|---|---|
| **VCP Pivot** (거래량 수축+피벗 돌파) | SWING_BASE | 🟢 일봉 | ➕(V2 포팅) | P-now |
| **Oversold Bounce** (RSI(2) 과매도 반전) | OVERSOLD_REVERSAL | 🟢 일봉 | ➕ | P-now |
| **Gapdown Recovery** (-5% gap 후 회복) | EVENT_GAP | 🟢 일봉 | ➕ | P-now |
| **ORB Breakout** (첫 N분 고점 돌파+거래량) | BREAKOUT | ⏳분봉 | ➕ | probe 후 |
| **VWAP Reclaim** (VWAP 재돌파) | VWAP_RECLAIM | ⏳분봉 | ➕ | probe 후 |
| Breakout/Pullback (기존) | BREAKOUT/PULLBACK | 🟢 | 🧩→실구현 | |

> 차트 엔진은 thresholds(거래량 배수·수축률·RSI 컷 등)를 **매직넘버로 박지 말 것** — V2 값은 출발점, calibration은 reject_tracker 측정 기반.

#### B. 펀더멘털 엔진 (품질·성장) — DART 승계로 가능

| 엔진 | 무엇 | 데이터 | 상태 | 비고 |
|---|---|---|---|---|
| **Piotroski F-Score** | 9항목 회계 품질 | 📄DART | ➕(V2 포팅) | **soft decile**(binary gate 금지) |
| **EPS YoY Surprise Proxy** | 전년동기比 이익 점프(드리프트 proxy) | 📄DART | ➕ | ⚠️**SUE/PEAD 아님**: 컨센서스 부재→YoY 대체는 별개·약한 신호. 라벨 과적합 금지(§6.4) |
| **CANSLIM-Lite** | EPS YoY 성장 + RS | 📄DART+🟢OHLCV | ➕ | 중기 성장주 |

> DART는 `dart_cache`(SQLite) 패턴 재사용(rate-limit). 펀더는 **단타 아닌 SWING/중기 후보**에 가중.

#### C. 수급 엔진

| 엔진 | 무엇 | 데이터 | 상태 |
|---|---|---|---|
| **Foreign/Inst Buying Streak** | 외인+기관 동반 연속매수 | 🟢pykrx/🟡KIS | ➕ |
| **Program Net Acceleration** | 프로그램 순매수 가속 | 🟡KIS | ➕(probe) |

#### D. 컨텍스트 엔진 (종목 아님 — 시장/섹터, 1회 평가 후 주입)

| 엔진 | 무엇 | 데이터 | 상태 | 역할 |
|---|---|---|---|---|
| **시장 레짐 (VKOSPI/지수)** | bull/neutral/bear + 패닉 kill | ⏳VKOSPI fetch경로 미확인/🟡KIS | ➕(V2 포팅) | 전 스캔 컨텍스트. ⚠️**VKOSPI가 fdr로 받아지는지 미실측**(§6.8)→실측 전 KOSPI 변동성 fallback 결정 필요 |
| **섹터 로테이션 (5d RS)** | 주도/약세 섹터 | 🟡KIS업종/🟢ETF | ➕ | 주도섹터 종목 가점 |
| **매크로 레짐 (BOK)** | 기준금리·CPI 국면 | 🏦BOK | ➕ | 리스크온/오프 보조 |

#### E. 뉴스/카탈리스트 엔진

| 엔진 | 무엇 | 데이터 | 상태 | hard/soft |
|---|---|---|---|---|
| **거래불가 공시 hard 차단** | 상폐·거래정지·관리지정 (객관 사실) | 📄DART공시/🟢KRX | ➕ | **hard** (L1과 동일 부류) |
| **텍스트성 악재 strong soft** | 횡령·감리·유증 등 (분류기 추정) | 📰Naver+📄DART공시 | ➕ | **strong soft penalty** (hard 금지=오분류시 영구차단 방지, §6.5) |
| **한국어 감성 가점** | 호재 키워드 | 📰Naver+kr dict | ➕ | soft(노이즈 주의) |
| **카탈리스트 등급 N0~N5** | 이벤트 강도+half-life | 📄DART공시+텍스트 | ➕ | soft 신선도 |

> 뉴스는 노이즈·과적합 1순위 위험. **객관 거래불가(상폐/정지/관리)만 hard, 텍스트성 악재는 strong soft**(분류기 정밀도에 봇 생존 안 건다). 호재 감성(알파)은 보수적. LLM은 해석 보조만(advisor).

### L5 — SCORE & RANK (soft 통합)

| 단계 | 무엇 | 상태 |
|---|---|---|
| Family Score 집계 | 8 family별 max(평균 금지), risk 역전 | 🛠built |
| Context Score 가중합 | family 가중→context/intraday/swing | 🛠built (가중치 **재설계 대상**) |
| **Archetype Quota** | archetype별 top-N 정원 | ➕new |
| **ARMED/WATCH 티어** | ARMED 좁게/WATCH 넓게 + trader 폴링 cadence | ➕new |

> 가중치는 매직넘버 curve-fit 폐기. family 상대 percentile + archetype 내 정규화. 최종 임계는 절대 floor 아닌 상대 top_n.

---

## 3. 데이터 의존성 요약

| 데이터소스 | 키 | 쓰는 엔진 | 비고 |
|---|---|---|---|
| pykrx **OHLCV(naver 백엔드)** | 🟢 무료 | universe 가격·차트 지표 | **유일하게 keyless 확인**(2026-05-31 probe). |
| pykrx **KRX MDC**(수급·공매도·시총·관리종목·펀더) | 🔴 **KRX 로그인** | 수급·공매도·관리종목·시총 | ⚠️**probe 실측: 익명접근 차단**(`getJsonData.cmd`→HTTP 400 `'LOGOUT'`). pykrx 1.2.8 `KRX_ID/KRX_PW` 필요. 설계 초안 "🟢keyless" **오류 정정**. 대표님 결정=KRX 무료계정. `load_env`가 os.environ 미주입→`build_krx_session(id,pw)`+`set_auth_session` 명시주입 어댑터 필요(internal API). investor-flow bld=MDCSTAT02601. |
| KIS (읽기) | 🟡 승계 | 실시세·호가·업종지수·프로그램매매·(재무?) | 계좌번호 미주입=주문불가. 일부 필드 probe. |
| DART | 📄 승계 | Piotroski·SUE·CANSLIM·부정공시·카탈리스트 | dart_cache 재사용. |
| BOK ECOS | 🏦 승계 | 매크로 레짐 | 보조. |
| Naver 검색 | 📰 무료등록 | 한국어 뉴스 헤드라인 | **증권 API 없음 — 뉴스 텍스트만**. |
| (분봉) | ⏳ probe | ORB·VWAP·program | 월요일 실측 게이트. |

---

## 4. 지표 계산층 (모든 차트 엔진의 전제 — 별도 foundation)

스캐너는 `BarData`의 지표를 **읽기만** 한다. raw OHLCV/history → rvol·atr·avg_volume·vwap·prior_high/low·premarket 계산하는 **지표 계산층이 discord에 없음**(현재 BarData는 입력 가정). 이게 L2~L4 차트 엔진 전부의 전제.
- 계산 공식: known(wilder ATR·avg_volume은 trader에 선례, vwap/rvol/level은 표준). 추정 아님.
- 위치 결정: trader `daily_indicators` import 불가 → **공식 수학은 `common/`으로 승격**(도메인 중립) 권장.
- 데이터 절반(history fetch, universe 규모)은 월요일 probe(rate-limit) 게이트.

---

## 5. 구현 우선순위 (제안)

- **✅ P0(완료)**: reject_tracker 측정 코어 + 스캔 오케스트레이터 + 브리핑 포매터.
- **P1 — 데이터 관문**: env 슬라이스(DiscordEnvGuard 완화 + KisReadOnlyConfig + DART/BOK/Naver 키 분류 주입) → **지표 계산층(common 승격)** → BarProvider 라이브 어댑터(월요일 probe 후).
- **P2 — keyless 고차별 신호**: 수급(외국인/기관) + 공매도/관리종목 필터. (오늘도 일부 가능)
- **P3 — 차트 specialist(일봉)**: VCP·Oversold·Gapdown 포팅+재검증.
- **P4 — 컨텍스트**: 시장 레짐(VKOSPI) + 섹터 로테이션.
- **P5 — 펀더멘털**: Piotroski(soft decile) + SUE + CANSLIM(DART).
- **P6 — 분봉 specialist**: ORB·VWAP(probe 후).
- **P7 — 뉴스**: 부정공시 차단 → 한국어 감성(보수).
- **P8 — quota/티어 + 펀넬 오케스트레이터 생산 트리거 + activation 연동**.

각 단계 본채택은 reject_tracker 효용 측정 통과 조건.

---

## 6. 결정 사항 (2026-05-31 대표님 확정 — ✅ 본채택 방향, 일부 calibration 보류)

1. **지표 계산 위치** → ✅ **`common/indicators/`로 승격**. 단 **새로 작성 금지 — 기존 `v3_trader/indicators/daily_indicators.py`(wilder_atr/avg_volume) 이동 + import 갱신**(ATR 구현 2개 생기면 진입조건 불일치·백테스트 재현불가). 순수 수학이라 probe 무관(오늘 착수 가능).
2. **펀넬 short-circuit vs evaluate-all** → ✅ **단 분리**: cheap hard filter + scout 게이트 = **evaluate-all**(over-filter 측정 목적, NOT_EVALUATED 대신 전 게이트 기록). specialist/LLM = **short-circuit 유지**(상위 통과분만, 비용·아키텍처 "LLM 상위만" 원칙). "전부 evaluate-all" 박제 금지. → recorder를 앞단 evaluate-all 지원하도록 확장 필요.
3. **공매도 과열** → ✅ **soft 리스크 태그**(hard 제외 금지=국장 squeeze 기회 보존). 페널티 크기는 매직넘버 금지→calibration. L1→L2로 이동 완료.
4. **펀더 가중 비중** → ✅ **DAY=0%(DART fetch 자체 skip, 5%는 노이즈·비용만)** / SWING=20~30% / LONG=50%+. 비율 세부는 calibration. 라벨 무결성: ⚠️ "SUE/PEAD"는 컨센서스 없으면 성립 안 함→`EPS YoY Surprise Proxy`로 정직 명명(PEAD 효과 주장 금지).
5. **뉴스 채택 범위** → ✅ **거래불가 객관사실(상폐/거래정지/관리지정)만 hard, 텍스트성 악재(횡령/감리/유증)는 strong soft**(분류기 오분류시 영구차단 방지). 호재 감성=보수적 soft. LLM=advisor only.
6. **archetype quota N** → ⏳ 미확정(Quant/대표님). 잠정: DAY Breakout4/Pullback4/Momentum4/Reversal2, SWING Trend4/Earnings3/SectorRS3/BaseBreak3, LONG Quality5/Growth5/Value3 + **sector_cap 30%**. 확정 전 잠정값 표기.
7. **모든 thresholds** → ✅ V2 값=출발점, reject_tracker + MFE/MAE EV 기반 **자동 calibration**. ⚠️ **시간(월말) 트리거 아닌 표본 N 도달 트리거**(국장 일일 admit 적어 월 단위 통계 유의성 부족→과적합 위험).
8. **VKOSPI fetch 경로** → ⏳ **미실측**(fdr 커버리지 불확실, 원칙 A). P4 착수 전 probe 항목. 실패시 KOSPI 변동성(지수 ATR%) fallback 여부 사전 결정.
