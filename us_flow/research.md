# us_flow — 미장 구현 전 종합 자료조사 (SSOT · 단일 파일)

> **이 파일 = 미장(US) 자동매매 구축의 "구현 전 자료조사" 전부를 담은 단일 진입점.**
> 자매 문서 = `us_flow/plan.md`(stage 계약·구현 순서 U0~U6 = **어떻게 구축**) · `flow/system_flow_map.md §9`
> (상위 골격). 이 파일 = **무엇을·왜**(철학·전략·팩터·데이터·API 사실).
>
> 워크플로: **[현] 자료조사 종합(이 파일) → 뼈대 설계 → 세부 설계 → 파일 작성.**
> 규율: prior-first + shadow-first. 미검증은 §13 probe로 — 설계에 사실로 박지 않는다.
> 검수: self-reviewed, no cross-model. (통합 이력: 2026-07-05 인프라조사 + 2026-07-09 전략/철학조사 → 1파일.)

---

## §0. 이 파일 안내 — 무엇이 어디에

| 알고 싶은 것 | 절 |
|---|---|
| **왜 이렇게 매매하나 (철학·북극성)** ★ | §1 |
| 왜 미장인가 (국장 대비) | §2 |
| 어떤 전략/신호 (논문 자료조사) | §3 |
| 팩터 효율 prior (US/KR) | §4 |
| us_flow 현재 코드 상태 | §5 |
| 매매흐름 구조 초안 | §6 |
| 브로커·KIS 해외 API TR·시장구조·데이터 추출 (사실) | §7 |
| 최적화 방식 | §8 |
| 필요한 API key | §9 |
| V2/V2_1 재사용 자산 인벤토리 | §10 |
| ★ V2 미장 자동매매 사고 (postmortem) | §11 |
| 열린 결정 · 다음 단계 | §12 |
| probe 목록 (미확인) | §13 |
| 출처 · 미검증 | §14 |
| 외부 차용 (좋아요 vetting 2026-07-11) | §15 |

> **stage 순서·구현 게이트는 여기 없음 → `plan.md`.**

---

## §1. ★ 북극성 — 트레이딩 철학 (대표님 2026-07-09) — 최상위 설계 입력

미장 시스템은 이 철학을 **설계 1급 입력**으로 바닥부터 짓는다. 신호·게이트·사이징·관리 로직은 전부
이 철학에 종속. (관련: `feedback-us-priority-aggressive-20260709`·`feedback-pro-trader-dynamic-20260707`·
`feedback-dynamic-entry-exit-20260703`·`feedback-two-trading-modes-20260708`·`feedback-sl-philosophy`)

### 1-1. 핵심 정체성 — 비대칭 공격 트레이더
- **미장 = 실제 수익 목표(1순위).** 국장 = 시스템을 성숙시키는 샌드박스(수익 기대 낮음 — 모멘텀 붕괴·
  소형주 편중·공매도 규제·밸류트랩, §2).
- **비대칭 페이오프가 본질**: "벌 때 확실하게 벌고, 잃을 때 조금 잃는다." 손절 짧게·수익 길게.
  **"1%씩 100번 잃으면 파산"** — 과도한 안전추구 거부. 무모함이 아니라 정통 비대칭(수익곡선 우측 두껍게).
- **성격**: 유동적·공격적. 현 국장처럼 "안전·안정만 신경 써 진입 전면차단·물타기 전면차단"은 대표님
  스타일이 **아니다** — 그건 트레이더가 아니다.

### 1-2. 진입 철학 — 널널한 1차 + 계획된 2차 사다리
- **1차 진입은 널널하게(편하게)** — 타이트하게 완벽점만 노리지 말고 먼저 발을 담근다.
- **2차 진입 대기** — 1차 후 지지선/사다리 2차 진입선에서 **계획된 추가매수**로 평단 관리.
- **후보 수 확대** — 진입을 잘 못 할 거면 스캔 후보라도 넓혀 "뭐라도 건진다"(현 국장 = 후보 적고 진입 0 =
  이중 실패). 미장 = 넓은 그물 + 편한 1차 진입.
- **능동 셋업 = 종가 배팅 포함** (국장 예: 어제 삼성전자·하이닉스 종가 배팅했으면 익절 — 놓침). 미장은
  **LOC(Limit-On-Close·매수 34) 종가 배팅**이 KIS 해외 주문유형으로 기계적 지원(§7). 종가 셋업 = 1급 시나리오.

### 1-3. 포지션 관리 철학 — 동적·공격적
- **계획된 물타기 허용**: 2차 진입선(지지 사다리) 근처면 추가매수 OK. 보유 종목이 2차 진입선 근처인데
  아무것도 안 하는 것 = 관리 실패.
- **수익 중 불타기 허용**: 이익 포지션에 사다리 추가(1R 불변식 유지).
- **동적 재평가**: 뉴스 체크·구조 변화에 선제 손절 상향·2차 앞당김·부분익절 등 풍부한 액션.
- **차단선(비타협)**: **충동적 손실 물타기(마틴게일) = 금지.** "허용 물타기 = 사전계획 지지선 사다리"만
  (계획 O / 충동 X). 손실 회피 목적 SL 확대·무계획 평단 낮추기 금지.

### 1-4. 엔지니어 주석 — 공격성을 "구조"로 (band-aid 금지)
공격과 안전은 충돌하지 않는다. 조건 = **"구조적 공격성"** 으로 구현:
- 공격 = 넓은 후보 + 편한 1차 + 사전계획 2차/3차 사다리 + 동적 관리 (무계획 martingale 아님).
- 안전 = **리스크 예산(1R 고정)** + 사다리 총노출 cap + 구조 손절(차트 지지 이탈) — 진입을 "차단"하지
  않고 사이징으로 조절.
- **∴ 전면 하드차단(현 국장 증상)을 걷어내고 "차단 대신 사이징·구조"로 전환 = 미장 설계 핵심.**
- **load-bearing 선결(§12-B)**: "국장이 왜 진입 0건인가"를 근본 진단(어느 게이트가 전량 차단)해야 미장
  진입게이트를 같은 실수로 안 짓는다. 증상 패치 아닌 backward-tracing.

---

## §2. 왜 미장인가 — 국장 대비 (팩터 방향이 정반대)

| 축 | 국장(KR) | 미장(US) | 함의 |
|---|---|---|---|
| **모멘텀** | ≈ 0 (유니버스 민감·단기 반전 우세) | **강·강건** (연 ~12%·decay 없음) | 미장은 추세추종·돌파 살아있음 |
| 유동성/유니버스 | 소형주 편중(알파 마이크로캡 의존) | 대형주도 알파·깊은 유동성 | 미장 실거래 유니버스 큼 |
| 공매도 | 규제·금지 이력(2020~2025 반복) | 개인 해외주식 공매도 불가(롱온리 강제) | 양쪽 롱온리·미장은 규제리스크 없음 |
| 회전 제약 | — | PDT 소멸(2026-06)·T+1 | 미장 당일 회전 제약 없음 |
| 밸류에이션 | 코리아 디스카운트(밸류트랩) | 정상 | — |
| 운영 시간 | 주간(attended 가능) | KST 심야(**무인 전제**) | 미장은 auto-kill·장애복구 상위 요건 |

**결론**: 미장은 "벌 때 확실히"의 비대칭·추세 트레이딩에 구조적으로 더 맞는 시장. 국장에서 얻는 것은
**시스템 성숙**(파이프라인·리스크·shadow 규율)이지 수익이 아니다.

---

## §3. 논문 자료조사 — "151 Trading Strategies" (Kakushadze & Serur 2018)

### 3-1. 정체 & 필터
- **백과사전형 편람** — 11개 자산군 150+ 전략·550+ 공식. 신규 엣지 아님.
- V3(롱온리·단일종목·현물)에 관련된 건 **3장 Stocks(pp.40–60)뿐.**
- **원천 배제**: 2장 옵션·5~14장(채권/FX/선물/구조화/전환사채/세금/원자재) = 자산군 무관 · 3.8 페어/
  3.9~3.10 클러스터 평균회귀/3.18 stat-arb 최적화 = 숏·달러중립 필수 · 3.16 M&A·3.19 마켓메이킹·
  3.17 단일종목 KNN(과적합) = 부적합.
- **논문 핵심 메시지(3.21)**: *단일종목 TA(MA·S/R·채널)는 근거 약함. 통계적 엣지는 **횡단면**을 봐야 나옴
  — 같은 업종 상관성 → 평균회귀, 팩터(가치·모멘텀·사이즈·저변동)로 **층화**할 때 견고.* → 미장 스캐너는
  처음부터 **횡단면 랭킹 + 팩터 층화**로 짜라(단일종목 TA만으로 짓지 말 것).

### 3-2. 미장에 가져올 전략 (3장에서)
| 논문 § | 전략 | 미장 배선 위상 | 공식 |
|---|---|---|---|
| 3.1 | Price-momentum (위험조정 12-1 skip) | **미장 1급 랭킹 팩터** | 식 269 `R_riskadj = R_mean/σ` |
| 3.7 | Residual momentum (FF3 잔차) | 정련 모멘텀(변동성↓) | 식 278–282 |
| 3.4 | Low-volatility anomaly | 소프트 랭킹 틸트 + 사이징 | σ 126–252d |
| 3.2 | Earnings-momentum (SUE/PEAD) | 이벤트 셋업(Finnhub SUE) | 식 274 `SUE=(E−E')/σ` |
| 3.3 | Value (B/P) | 보조 틸트(모멘텀과 결합·단독 금지) | B/P |
| 3.6 | Multifactor (demeaned rank 평균) | **랭커 결합 방법론**(과적합 저항) | 식 276–277 |
| 3.14–3.15 | S/R 피벗·Donchian 채널 | 레벨 primitive 보조 | 식 325–331 |
| 3.5 | Implied volatility (콜 IV↑ 매수) | **미장 전용 가능성** — KIS 해외 IV 데이터 여부 미확인 → probe | — |

주: 3.5는 미장에만 해당(국장 단일종목 옵션 얇음). KIS 해외 API의 US 옵션 IV 제공 여부 미확인 → 데이터
확인 전 설계에 넣지 않음(honest gate·§13).

---

## §4. 팩터 효율 prior — 미장 우선 / 국장 대조 (문헌 근거·prior-first)

> 값은 방향·강도의 이론 prior. **shadow cohort net-R로 사후 보정**. 롱숏 프리미엄은 롱 다리 기여분만·
> 유동성 필터 후 할인.

| 팩터 | **US prior** | KR prior | 핵심 출처 |
|---|---|---|---|
| **모멘텀 12-1** | **강(+)** 1급 | ≈0 (유니버스 민감) | Jegadeesh-Titman 1993/2023 · Han-Lee-Kang 2020 · Daniel-Moskowitz(crash) |
| **저변동성/저IVOL** | **강(+)** | 중강(+) KOSDAQ | Ang 2006 · Baker-Bradley-Wurgler 2011 · Sustainability 2019(KR) |
| **PEAD/SUE** | 중(+) (감쇠 중) | 중강(+) 저관심 소형 | Bernard-Thomas 1989 · Columbia CEASA · Eom-Hahn-Sohn 2019(KR) |
| **가치 B/M** | 약~중(+) (정의개선 시 중) | 중(+) 밸류트랩 주의 | Arnott 2020 · Fama-French · Han-Lee-Kang 2020 |
| **섹터-상대 반전** | stat-arb 유효·회전 민감 | 업종레벨≈0 / 개별반전(+) | Avellaneda-Lee · Moon SSRN 2804906 |
| 랭크-결합 방법론 | 시장무관 | 시장무관 | Kakushadze-Serur 2018 §3.6 |

**미장 배선 함의**:
- **미장은 모멘텀을 1급 팩터로** 랭커에 둔다(국장과 정반대). 저변동·PEAD 동반. 가치는 보조.
- **모멘텀 crash risk**(음의 왜도·급락) 방어 = 레짐 게이트(약세장 축소) + 구조 손절.
- US PEAD 감쇠 반영 → 보수적 prior. Value 순수 book-value HML은 할인(무형자산 미포착).

**국장 고유 제약이 준 교훈(미장에도 규율로 이식)**:
①문헌 롱숏 수치는 롱온리·유동성필터로 **할인** ②단기반전/저점매수는 투매소진+질필터 결합(순진한
oversold는 net-negative) ③가격제약(US=LULD/서킷) 거리를 진입·타깃에 반영 ④shadow cohort로 사후 보정.

---

## §5. us_flow 현재 상태 (실행 코드 0 — 순수 설계 단계)

- **실재**: 설계문서(`plan.md`·이 파일)만. **실행 코드 zero**(us_engine/·us_shared/ 패키지 없음, 미장
  시세 호출 코드 0건, probe 스크립트 미커밋).
- **KR 커널의 US seam 4곳만 개방**(R6 정화): `run_context.py:47 KNOWN_MARKETS={KR,US}` · `Market` enum
  (NASDAQ/NYSE/AMEX) · `live_boot.py TRADER_MARKET` env · `time_utils MARKET_TIMEZONES(US=America/New_York)`.
- **재사용 가능 공유 커널**(통화-중립 primitive): `level_map`·`candidate_ranker` 산술·`risk_sizer` 산술·
  차트패턴 detector·`market_trading_date`.
- **KR-baked(분기 필요)**: `_krw` 계약필드·`kr_tick`·국내 TR feed·세션 게이트(`is_kr_continuous_session`)·
  시총 tier(KRW). **R6이 `_krw` rename 기각** → **미장 계약은 `us_shared`에 신설**(KR 계약 재사용 금지).
- **설계 원칙**: 신호 detector를 **통화-중립**(레벨키·비율·정규화 팩터)으로 짜서 `_krw` 계약에 직접
  결합하지 않아야 us_engine이 동일 detector를 재사용. **skeleton조차 없음 → U0(probe)부터 시작.**

---

## §6. 매매흐름 구조 (초안 — §1 철학 반영 · 뼈대설계서 확정 대상)

> ⚠️ 초안. 다음 단계(뼈대 설계)에서 확정. 철학이 각 단계에 어떻게 박히는지 스케치.

```
[유니버스] KIS 해외 조건검색/순위 + Finnhub mcap + 정적 지수 (넓게 — 후보 수 확대)
   ↓
[게이트] 데이터품질·유동성(축약피드 보정)·세션(정규장 우선·시간외는 관측/입력)
   ↓
[스카우트→스페셜리스트] 모멘텀(1급)·돌파·눌림·PEAD·저변동 — 통화중립 detector
   ↓
[랭킹] demeaned-rank 평균(§3.6) · 미장 팩터 prior 가중(모멘텀 高) · 넓은 통과폭
   ↓
[진입 1차] 널널한 limit(구조 근처·완벽점 대기 X) · LOO/LOC(종가배팅) 지원
   ↓
[2차 사다리] 사전계획 지지선 2차/3차 진입선 대기 → 계획된 추가매수(평단 관리)
   ↓
[동적 관리] 수익중 불타기 · 계획선 물타기 · 구조 트레일 손절 · time-stop · 뉴스 무효화
   ↓            (충동적 손실 물타기 = 차단 / 리스크 예산 1R 고정 / 사다리 총노출 cap)
[청산] 구조 이탈 · 타깃 · time-stop · 뉴스 · giveback
```

**철학 → 구조 매핑**: "널널한 1차+2차 대기"=하드차단 대신 작게 편입 후 사다리로 키움 · "후보 확대"=하드컷을
소프트/사이징으로 이동 · "종가 배팅"=LOC 진입 · "동적 관리"=관리 액션 카탈로그 1급 배선 · "잃을 때 조금"=
구조 손절+1R 예산+사다리 총노출 cap.

---

## §7. 브로커·API·데이터 추출 (사실 — 공식 1차 소스)

### 7-1. KIS 해외주식 API (1순위 채택)
- **주문 TR**: 미국 매수 `TTTT1002U` / 매도 `TTTT1006U` · **모의 `VTTT1002U`/`VTTT1006U` 실존**. 정정취소·
  예약·미체결·잔고·체결내역 전 세트 존재.
- **✅ 공식 재확정(2026-07-06 · open-trading-api 원문)**: 매도 TR 정합 — **V2 실코드의 `VTTT1001U`는 오류**
  (공식 order.py "미국 매도[모의] VTTT1006U"·1001U 부재) → 승계 금지. 추가: **시세 REST `HHDFS00000300`**
  (실전·모의 공통·`/uapi/overseas-price/v1/quotations/price`) · 체결내역 `TTTS3035R`/모의 `VTTS3035R` ·
  잔고 `TTTS3012R`/모의 `VTTS3012R` · **rate limit = 실전 20건/초·모의 2건/초**(kis_auth.py _smartSleep
  0.05/0.5·계좌단위 단일유량·초과 EGW00201) · **주간거래(daytime) 매수 `TTTS6036U`/매도 `TTTS6037U` =
  지정가 only·모의 미지원**. 프리/애프터 전용 독립 TR 공식 코드 미발견(ORD_DVSN 확장세션 코드 미확인 = probe ①).
- **✅ probe ③ 도달성 실측(2026-07-06)**: 현 read-only 앱키(discord env)로 `HHDFS00000300` 3/3 정상
  (rt_cd=0·NAS AAPL/NVDA·NYS KO·output 11필드·마감 last-close). 한도 스트레스는 공식 수치 확정으로 불요.
- **주문유형 제약(설계 강제)**: 미국 **매수 = 지정가 계열만**(00 지정가·32 LOO·34 LOC — 시장가 코드 없음).
  매도 = 00/31 MOO/32/33 MOC/34. **모의는 지정가만**. → limit-only 진입 설계 필수. (**34 LOC = 종가배팅
  매수 지원 — §1-2 종가 셋업 근거.**)
- **실시간 시세(WS)**: `HDFSCNT0` 체결가 — "미국 실시간무료(0분지연)". 단 **축약 피드**(통합테이프 아님·
  커버리지 ~50%) → 체결량 과소계상 가능(probe ⑤). `HDFSASP0` 호가 — "미국 실시간 1호가 무료" = **심도 1단계
  상한**. 체결통보 WS 존재.
- **스크리닝**: 해외주식조건검색 + 시세분석(가격급등락·거래량급증·거래대금/시총 순위·신고저가) API 실존 —
  장전 모멘텀 스캔 축을 KIS만으로 구성 가능.
- **주간거래**: `/uapi/overseas-stock/v1/trading/daytime-order` 실존(대체거래소·10:00~16:00 KST·지정가만).
  시세 시장구분 `BAQ`(나스닥)/`BAY`(뉴욕)/`BAA`(아멕스).
- **KIS 세션(서머 기준)**: 정규 22:30~05:00 · 프리 17:00~22:30 · 애프터 05:00~07:00(신청 시 ~09:00 연장).
- 출처: apiportal.koreainvestment.com + github.com/koreainvestment/open-trading-api 샘플 원문
  (delayed_ccnl.py·asking_price.py·order.py·daytime_order.py) + truefriend.com 매매안내.

### 7-2. ✅ US shadow 데이터 축 확정 (2026-07-06 — 정본 OpenAPI/저장소 대조)
- **US 분봉 이력 TR = `HHDFS76950200`**(`/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice` —
  NMIN 1/2/5분·**120봉/콜**·KEYB 시각커서로 정규장 다일 소급·주간거래 BAY/BAQ 는 1일치). 국내 분봉
  (당일-only·30봉)보다 이력 접근 우수 → **US shadow 봉 데이터 축 단독 충족**. 일봉 = `HHDFS76240000`
  (~100건/콜·전 US 종목·지수용 `FHKST03030100` 은 Dow30/NDX100/SPX 구성종목 한정).
- **US shadow 시세원 판정 = KIS 해외 단독 주력**(rate 20/s·방화벽 정합·이력봉). 토스 = 보조만.
- **⚠️ 토스 스코프 결함(S2·다출처)**: 단일 OAuth 토큰이 시세·잔고·**주문 전부** 개방 → KIS의
  "계좌 미주입=구조적 주문불가" 분리 불가 → **TOSS_API_KEY discord 주입 절대 금지**·trader에서도 거래가능
  키 취급(소비 배선 시 OrderGate 동형 필수). rate = 그룹별 1~10회/초 추정(실측 8/10 거절·정확치 미확정).

### 7-3. 토스증권 Open API (실거래 승격 후보 — 단타 시세원 부적합)
- 미국주식 시세·주문 API 지원 확정(공식 llms.txt + 2026-05-21 보도 "새벽 자동매매" 홍보). 주문 생성/정정/
  취소 + 매수여력/수수료 조회. **WS 없음이 우세 판정**(공식 문서 WS 부재·2독립 출처). REST 폴링 1초.
  **모의투자 API 없음**. → 단타 부적합·스윙 OK 판정 유지. 미확인: rate 공식 수치·시세 실시간 등급·IOC/FOK.

### 7-4. 미국 시장구조 (사실)
- **PDT 룰 사실상 소멸**: FINRA 26-10 — PDT 지정·$25k·데이트레이드 카운트 **폐지**(발효 2026-06-04). 종전에도
  한국 증권사 경유(현금 기반·비미국 브로커)라 미적용. → **당일 왕복 횟수 = 설계 제약 아님**.
- **T+1 결제**(2024-05-28~): 매도대금 즉시 재사용 — 회전 제약 아님. 원화 인출만 지연.
- **환전**: 통합증거금(KIS·신한·미래에셋)으로 원화 증거금 매수→자동환전. 환리스크 = 별도 축(측정 스탬프에 환율 기록).
- **공매도 불가**: 한국 개인 해외주식 공매도 불가(신한·KIS 명시). → **미장도 롱온리 강제**(인버스 ETF만 대체·현 설계 제외).
- **세션 특성**(FINRA 2265·SEC): 시간외 = 유동성↓·스프레드↑·변동성↑·실적 거래 중 발표(프리/애프터 과장반응).

| 세션 | ET | KST(서머) | KST(표준) |
|---|---|---|---|
| 프리마켓 | 04:00~09:30 | 17:00~22:30 | 18:00~23:30 |
| **정규장** | 09:30~16:00 | **22:30~05:00** | 23:30~06:00 |
| 애프터 | 16:00~20:00 | 05:00~09:00 | 06:00~10:00 |

- 출처: finra.org(26-10·Rule 2265)·schwab·sec.gov·miraeasset(T+1)·shinhansec(공매도·통합증거금)·truefriend.

### 7-5. 데이터 추출 요약 (설계용)
- **시세(주력)**: KIS 해외 REST — 현재가 `HHDFS00000300`(도달성 3/3 ✅)·분봉 `HHDFS76950200`(120봉/콜·다일
  소급)·일봉 `HHDFS76240000`. rate 실전 20/s.
- **실시간(보조)**: `HDFSCNT0`(축약피드 ~50% → RVOL 보정·probe ⑤)·`HDFSASP0`(1호가 → 스프레드 게이트 1단계).
- **유니버스**: KIS 조건검색/시세분석 순위 + Finnhub 시총 + 정적 지수(V2 `build_us_universe` 3단·페니 $300M 컷).
- **레짐**: 미장 지수(SPX/QQQ) — **소스 미정** → §12 열린 결정.
- **교차검증(옵션)**: Alpaca 무료 WS(IEX) — 축약피드 보정(probe ④).
- **캘린더**: NYSE 세션 SSOT = V2 `us_market_calendar.py` REUSE(휴일·13:00 단축장·DST 자동).
- **환율**: USD/KRW 노출 → 측정 스탬프에 환율 기록(성과 이중 축).

---

## §8. 최적화 방식

- **prior-first**: 문헌 prior(§4)로 팩터 가중을 채워 shadow 즉시 가동 → **cohort net-R로 사후 보정.** 빈 값·
  측정통과 게이트 금지(`feedback-kill-measure-first-20260702`).
- **시장별 prior 분리**: 미장 모멘텀 高·국장 ≈0 등 시장 상수를 분기(같은 detector·다른 prior).
- **과적합 방어**: walk-forward/OOS · 유동성 필터 후 할인 · 시장 상수 남발 금지 · detector는 통화중립 primitive로 재사용성 유지.
- **shadow-first 충실도 = 실거래(live) 기준**(paper 아님·`feedback-shadow-faithful-to-live-20260629`):
  limit-only 체결 모델 · 축약피드 왜곡 · 미장 비용(수수료·SEC fee·FINRA TAF) · 슬리피지 · 세션 게이트.
  net-R 좋으면 소액 실계좌 전환(구조 불변·env+ENABLE_TRADING).

---

## §9. 필요한 API key 정리

> **★ 5종 데이터 API 완전 분석(2026-07-18) = [data_apis.md](data_apis.md)** — 무료 한도·지수·뉴스·펀더멘털·
> 경제지표·유료·한국 접근·Python 라이브러리 전수 + 용도별 판정(전일 지수 = KIS 1순위·Finnhub ETF 폴백,
> 뉴스 = Finnhub, 지표 시계열 = Alpha Vantage, 나중 실시간 = Massive/Polygon). 클라이언트 = us_trade 구축·국장 소비.

| key | 용도 | 프로세스 | 현황 |
|---|---|---|---|
| **KIS 해외 앱키**(주문+시세) | 주력 브로커·시세·주문 | trader(US)·`US_KIS_*` 네임스페이스 | 현 read-only discord 앱키로 시세 도달성 3/3 실측 ✅. 주문용 계좌키는 실거래 전환 시 |
| **TOSS_API_KEY** | 실거래 승격 보조·USD 금액주문 | trader만(거래가능 키) | **discord 주입 절대 금지**(스코프 결함 S2). trader.paper.env 주입됨(값 미확인·소비 0) |
| **FINNHUB_API_KEY** | 시총·어닝캘린더·SUE | trader.paper.env·discord | ✅ **실값 있음**(2026-07-12 env 이름-대조 실측 — placeholder 아님·값 미확인). PEAD 시드 데이터원 |
| FRED_API_KEY | 매크로 레짐 | trader.paper.env·discord | ✅ **실값 있음**(동 실측) |
| POLYGON/TIINGO/TWELVE_DATA/ALPHA_VANTAGE/SIM_FIN/NEWS/DART/BOK | 시세·분석·펀더 | trader.paper.env(+discord 일부) | ✅ **실값 있음**(동 실측 — 데이터 공급자 10종 전부 채워짐) |
| ALPACA(옵션) | 무료 WS 교차검증 | discord | ❌ 미발급 — probe ④(한국 거주자 계좌 가능?)·owner 수동 |
| USD_KRW_RATE | 환율 스탬프 | 공용 | ❌ 소스 확정 필요(v1 비차단 — U4 net 은 USD 축) |

- **불가침 방화벽**: 거래가능 키 2개 동시 주입 금지 · discord엔 시세/분석 키만(계좌키·토스키 금지) · env 값
  절대 로깅/출력 금지. US판 boot guard = **KIS_* 재사용**(U2 재기준 — US_KIS_* 전제 폐기). env 값은 원칙상
  접근 안 함 — 위 현황은 **키 이름-대조 실측**(2026-07-12 V2→V3 마이그레이션 시도 결과: V3 에 이미 전부
  채워져 있어 이동 불필요·값 미출력)이며 각 키의 **유효성**(만료·쿼터)은 미확인.

---

## §10. V2/V2_1 자산 인벤토리 (실코드 확인 — 재사용 판정)

**총평**: V2(구 /Users/ljm/STOCKBOT_V2) = 실가동됐던 완성형 미장 시스템(2026-05 라이브까지·postmortem 존재).
V2_1 = 시장 1급 enum(KR/US) 스캐폴딩. **골격은 V2_1, 실동작 레퍼런스는 V2.**
> ⚠️ **V2/V2_1 폴더 삭제(owner 지시 2026-07-12)** — U5 급소 2건만 리포로 수확:
> `docs/reference/v2_us_kis_broker_reference.py.txt`(해외 주문 페이로드·거래소코드 1차 레퍼런스) ·
> `docs/reference/v2_us_autotrade_postmortem_2026-05-15.md`(PENDING churn 사고 원문). 그 외 자산은
> 이 절(§10)의 요지 기록으로 소모 완료(캘린더 pin 대조·kis_readonly 정제판·스캐너 아이디어 목록).

**REUSE (그대로 이식 가치)**
- `V2/utils/us_market_calendar.py`(170L)+`market_calendar.py` — NYSE 세션 SSOT(휴일·13:00 단축장·zoneinfo ET DST). 연도만 갱신.
- `V2/data/providers/polygon_api.py`·`twelve_data_api.py` rate-limit 패턴 — 429→60s 재시도·일일한도(`_DAILY_CALLS`)·**Lock 밖 sleep**·negative cache.
- `V2_1/app/market/session.py`(61L) — ET zoneinfo 세션 phase. `V2_1/app/candidates/schema.py` MARKETS={KR,US} ·
  `V2_1/adapters/marketdata/kis_readonly.py` — KIS 해외 read-only 정제판(`_RateLimiter(qps)`·3s 캐시).

**ADAPT (구조/아이디어만)**
- `V2/data/brokers/kis.py`(1693L) — KIS 해외 주문 페이로드·거래소코드 매핑(`_EXCG_NYSE/_EXCG_AMEX`·기본 NASD)
  **1차 레퍼런스**(문서보다 정확). 단 V3 order-path 안전규율 위에 재구축.
- `V2/data/providers/finnhub_api.py`(1197L) — 시총/어닝캘린더 부분만.
- `V2/engine/universe_builder.build_us_universe` — 3단 합집합(스크리너→Finnhub mcap→정적 지수)·페니 $300M 컷.
- V2 미장 스캐너 11종 — **신호 아이디어 카탈로그**: gap-up continuation·52w-high pullback·volume/money surge
  (어닝 D-3 제외)·insider buy acceleration·intraday ORB·WSB buzz/velocity·KR↔US sentiment transfer·PEAD(SUE>2)·
  13F tracker. 코드 직이식 불가(V3 StrategySpec 3계층 재작성).
- `V2/data/providers/us_orderbook.py` — 1-level NBBO→microstructure 스키마 호환 아이디어만(KIS HDFSASP0 1호가로 대체).

**DISCARD**: V2 backtest_round*.py 40+(yfinance·오버피팅·prior-first와 배치) · alpha_vantage/simfin/stooq/cboe/gdelt/options 6종 provider(MVP 과다).

**env 변수명(V2 .env.example·값 제외)**: `FINNHUB_API_KEY`·`POLYGON_API_KEY`·`TIINGO_API_KEY`·`TWELVE_DATA_API_KEY`·
`ALPHA_VANTAGE_API_KEY`·`FRED_API_KEY`·`US_CHANNEL_ID`·`USD_KRW_RATE`. 주문은 KIS 계좌키 공유. Alpaca/IBKR/IEX env=미발견.

---

## §11. ★ V2 미장 자동매매 사고 (postmortem 승계 — 설계 1급 입력)

`docs/reference/v2_us_autotrade_postmortem_2026-05-15.md`(V2 원본 수확 사본 — V2 폴더 삭제 2026-07-12):
2026-05-14 KIS 해외 모의투자 실매매에서 **주문 `PENDING` 상태를 실패로 오해석 → STUB 반복 매도/재매수
churn → daily DD -15.9% → FULL AUTOEXEC NO-GO.**
→ us_flow 주문경로 요건(plan.md §4): KIS 해외 주문 상태 semantics 실측 → OSM 전이표에 PENDING 합법 상태로
정의 → fill poller·ledger reconciliation을 V3 order-path 규율로 재구축. **V2 주문 코드 직이식 금지.**

---

## §12. 열린 결정 · 다음 단계

### A. 열린 결정 (owner/설계 게이트 — plan.md §5 + 신규)
- **레짐 소스**: 미장 지수(SPX/QQQ)를 무엇으로(KIS 지수구성 TR vs 지수 ETF vs Finnhub) — §7-5.
  **사이징 함의(U4 검수 F3·2026-07-12)**: 레짐 소스 미정 = v1 crash 방어 부재·U4 시드 3종 전부
  롱-모멘텀이라 약세 레짐 crowding — shadow net-R 은 레짐-조건부이며 **단일 레짐 표본으로 라이브
  사이징 금지**(§15-2 레짐 사이징 오버레이가 해소 후보).
- 브로커: KIS 주력 확정 · 토스 실거래 승격 여부 · Alpaca 데이터 이중화(probe ④).
- 프리/애프터 세션 매매 범위(v1 권고: 정규장만·시간외는 관측/게이트 입력).
- 비용모델 요율(수수료·SEC fee·FINRA TAF — U4 자료조사).
- us_engine 패키지 실명·리포 구조(권고: 같은 리포·같은 .venv·패키지 분리).

### B. ★ load-bearing 선결 진단 (미장 진입게이트 설계 전 필수)
**"국장이 왜 진입 0건 / 후보 적나"** 를 근본 규명(증상 패치 금지·backward-tracing). 어느 게이트(레짐·
activation·spread·MA200·conviction)가 어떤 조건에서 전량 차단하는지 확정 → 미장 진입게이트를 같은 실수
(과도한 하드차단)로 안 짓기 위한 설계 입력. §1-4 참조.

### C. 워크플로 다음 단계
1. **[완료]** 자료조사 종합(이 파일).
2. **뼈대 설계** — 매매흐름 구조(§6 초안) 확정 + us_engine/us_shared stage 구조 + 철학→구조 매핑.
3. **세부 설계** — stage별 계약(detector·랭커 prior·진입/사다리/관리·주문 OSM·비용모델).
4. **파일 작성** — U0(probe)부터 슬라이스 구현(plan.md §3 순서).

---

## §13. probe 목록 (미확인 — 실측 전 설계에 사실로 박지 않는다)

> **⚡ 모의투자 트랙 전면 배제(owner 2026-07-06)**: KR 동형 **shadow-first**(read-only 시세 모델링) → 성과 →
> 실거래 전환. 모의계좌·모의 주문 probe 조사 안 함. probe ①② = "실거래 전환 시점" 게이트로 이월(모의 아닌
> 실계좌 소액). TOSS_API_KEY 사전발급분 trader.paper.env 주입(값 미확인·env 접근 금지).

| # | 질문 | 방법 | 상태 |
|---|---|---|---|
| ① | KIS 프리/애프터 주문 접수 여부 | 실거래 전환 시점 소액 실측(+ORD_DVSN 확장세션 코드 원문) | ⏳ 이월(shadow 비차단) |
| ② | 실거래 체결 충실도 | 실거래 전환 시점 소액 왕복 | ⏳ 이월(shadow는 실시세 모델링) |
| ③ | KIS 해외 rate limit | — | **✅ 해소(2026-07-06)**: 공식 확정(20/s·2/s)+도달성 3/3(§7-1) |
| ④ | Alpaca 한국 거주자 계좌/무료 데이터 | 가입 시도 | ⏳ owner 수동 액션 |
| ⑤ | HDFSCNT0 축약피드가 RVOL류에 주는 왜곡 | KIS vs Alpaca 병렬 기록 비교 | ⏳ 미장 정규장 + ④ 선결 |
| ⑥ | 토스 rate/시세 등급(실거래 승격 시) | 공식 문의/실측 | ⏳ 검토 시 |
| ⑦ | KIS 해외 US 옵션 IV 제공 여부(§3 3.5) | API 카탈로그 확인/실측 | ⏳ 저변동/IV 팩터 검토 시 |

---

## §14. 출처 · 미검증 항목 (정직 표기)

- **미검증 문헌 3건**(본문 403 차단 → 검색요약 삼각검증): KR 단기반전 정량 크기 · KR PEAD 2012년 이후 크기 ·
  US 섹터-상대 반전 프리미엄 강도. load-bearing하게 쓰기 전 원문 PDF 확보 권고.
- **미확인 데이터 사실**: KIS 해외 US 옵션 IV 제공 여부(§3 3.5·probe ⑦) · 미장 레짐 소스(§7-5) · 프리/애프터
  주문 접수(probe ①) · 축약피드 왜곡 크기(probe ⑤).
- 팩터 prior(§4)는 이론값 — shadow cohort 보정 전까지 live 자본 결정에 쓰지 않음.
- self-reviewed, no cross-model (모델-독립 교차 부재 — 맹점 공유 잔여위험).

---
## §15. 외부 차용 — owner 트위터 좋아요 vetting (2026-07-11)

> 국장·공통 후보의 현재 판정은 `flow_V2/{strategy,levels,infra}/plan.md`에 통합했다. 여기는
> **미장 관련분만** 승계한다.

1. **US 관측 데이터 소스맵 9종** (@AI_Caffeine 좋아요): Finviz(히트맵·스크리너·섹터 강도) ·
   StockAnalysis(종목 1차 필터) · Seeking Alpha(실적·퀀트 점수) · ETF Database · CompaniesMarketCap ·
   Koyfin(섹터·매크로 연결) · MacroMicro(거시 사이클) · **FRED(미 공식 거시 끝판왕 — API 무료·§9 키 후보)** ·
   Reddit(r/stocks·wallstreetbets — 개미 관심 초기 감지). → us_flow observe 데이터 소스 후보(§7 보강).
   스크레이핑 가능 여부·API 유무는 probe 대상(§13에 사실로 박기 전 실측).
2. **Regime 사이징 오버레이** (@BostonRobTrades — 실전 계좌 before/after 제시): 검증된 전략은 **건드리지
   않고**(복잡도·규칙 추가 = 과적합) 포지션 사이징만 regime으로 조절 — ①vol이 1년 평균 위/아래 = High/Low
   Vol ②세션 VWAP×주간 VWAP 정렬 = 추세 강도 ③High Vol→숏/방어 전략 +1 유닛, 강추세→추세 전략 +1 유닛
   (유닛 상한 3). 주장 효과 = MaxDD·몬테카를로 DD 절반·sharpe/PF 상승(자기보고 — 미검증, 방향성 prior로만).
   → §1 철학(비대칭 공격)·§8 최적화와 정합. KR에도 이식 가능(sleeve 노출 오버레이). shadow 실측 게이트.
3. **포트폴리오 > 전략 원칙** (@ZorveX_Trader): 수익 원천 = 리서치 방법론·데이터 품질·강건 검증·포트폴리오
   엔지니어링·사이징·리스크·집행 — "평범한 전략 + 뛰어난 포트폴리오가 뛰어난 전략 단독을 이긴다".
   §1 북극성·§8과 정합(수렴 확인 — 신규 작업 아님).
4. **regime→action 해석가능 lookup 표** (arxiv 2605.27848, HMM+RL): 학습 정책이 3행 표(저변동=SPY·
   고변동=GLD)로 응축 — regime별 노출을 감사 가능한 명시 표로 관리하는 설계 원칙. §6 구조 설계 입력.
5. (참고 1줄) Heston 폐형해(@ch3nweiii): US 옵션은 기관이 SDE 수학으로 호가 — **옵션 진출 시** 상대 인지
   입력. 현 롱온리 주식 범위 밖.
