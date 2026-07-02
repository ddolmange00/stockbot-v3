# S00 자료조사 ② — Graded Conviction 진입+사이징 외부 문헌 (2026-07-02)

> researcher 서브에이전트(WebSearch 10회+WebFetch 4회·1차 출처 정독: MacLean–Thorp–Ziemba 원문 PDF·
> qullamaggie.com/faq·Wikipedia Kelly). 모든 수치에 출처 URL·1차/2차 구분·미확인 정직 표기.
> 검수: self-reviewed, no cross-model. **prior-first 계약**: 아래 prior는 즉시 배선하고 shadow 등급별
> net-R로 조정한다(차단 게이트 아님·조정 체크포인트).

## 1. 셋업 품질 등급화 (setup grading)

### ① 발견 사실

**Minervini (SEPA·VCP·Trend Template)** — *2차 출처(저서 요약), 원저 미확인*
- Trend Template 8기준은 **all-or-nothing 게이트**(하나라도 실패=후보 탈락 — 등급이 아니라 자격 필터):
  MA 스택(50>150>200일)·200일선 1개월+ 상승·52주 저점 대비 +30%↑·52주 고점 대비 25% 이내·RS ≥70 등.
  출처: [FinancialTechWiz](https://www.financialtechwiz.com/post/mark-minervini-trading-strategy/),
  [FinerMarketPoints](https://www.finermarketpoints.com/post/what-is-mark-minervini-s-trading-strategy-the-complete-sepa-vcp-guide)
- VCP 품질(등급 입력): **수축 2~6회 좌→우 점진 축소** + **조정 구간 거래량 dry-up** + 대칭성.
  출처: [TradingMomentum](https://tradingmomentum.substack.com/p/the-minervini-blueprint-the-sepa),
  [AronGroups](https://arongroups.co/technical-analyze/vcp-pattern-strategy/)
- 트레이드당 리스크 **1.25%~2.5% 상한** — 스톱 거리가 포지션 크기를 결정(스톱 -7%→포지션 ≈18%).
  출처: [FinancialTechWiz](https://www.financialtechwiz.com/post/mark-minervini-trading-strategy/)

**O'Neil (CANSLIM)** — *2차 출처*
- 피벗 대비 **+5% 이내에서만 매수**(초과 추격 금지).
  출처: [note.com](https://note.com/stock1/n/n87aea5831d88?hl=en-US), [Macro Ops](https://macro-ops.com/william-oneils-can-slim-trading-strategy-explained/)
- 피라미딩: **+2~3% 상승으로 증명된 뒤에만 추가**·추가분<최초·물타기 금지.
  출처: [note.com](https://note.com/stock1/n/n87aea5831d88?hl=en-US), [TradersSecondBrain](https://traderssecondbrain.com/guides/pyramiding-strategy), [Wikipedia](https://en.wikipedia.org/wiki/CAN_SLIM)

**Qullamaggie** — *1차 출처(본인 FAQ 직접 fetch)*
- 리스크/트레이드: "**대부분 0.3~0.5%, 1% 초과는 드묾** — 유동성·conviction에 따라". 포지션:
  "**일반 5~25%, 대부분 10~15%**". 출처: [qullamaggie.com/faq](https://qullamaggie.com/faq/)
- 셋업 품질 입력: 선행 급등 30~100%+ → 2~8주 질서있는 조정 → 10/20일선 서핑 중 돌파, 스톱=조정 저점.
  출처: [Qullamaggie 3 setups](https://qullamaggie.com/my-3-timeless-setups-that-have-made-me-tens-of-millions/)
- 성적 나쁠 때 사이즈 축소·일관 수익 전 0.25~0.5% 시작.
  출처: [Interview Notes](https://tradingresourcehub.substack.com/p/interview-qullamaggie-chat-with-traders-part1)
- ⚠️ "A+/A/B/C" 명시 등급표는 미발견 — conviction·유동성에 따른 0.25~1% 연속 조절로 서술.

**van Tharp (R-multiple)** — *2차 출처*
- R=최초 리스크, expectancy=평균 R, SQN=(평균R/σR)×√N.
  출처: [P&L Ledger](https://www.pnlledger.com/expectancy-r-multiples-the-plain-english-guide/), [Van Tharp Institute](https://vantharpinstitute.com/tharp-think-trading-concepts/)
- "사이징이 성과 변동성의 91% 설명" 주장 — **원 연구 미확인·과장 논란 → 미확인 취급**.

**공통 구조(교차검증)**: 4계열 모두 등급 입력이 수렴 — ①추세 정렬 ②선행 모멘텀 ③변동성 수축+거래량
고갈 ④레벨 근접·이탈 최소화 ⑤시장 레짐. **"등급"은 사이즈 조절 이전에 자격 게이트로 먼저 작동**
(템플릿 실패=탈락, +5% 초과=매수 금지).

### ② V3 이론 prior 제안
- **이산 3등급 + REJECT**(자격 미달): A/B/C. 근거=all-or-nothing 게이트 + §3 캘리브레이션 소표본 제약.
- 등급 입력(기존 V3 신호 축과 대응): trend 정렬·선행 레그(30%+)·수축 품질(ATR 수축+volume dry-up)·
  레벨 confluence·확장 이탈 페널티(피벗 +5% 초과=REJECT 또는 강등, 근거=O'Neil).

### ③ 미확인/상충
- Minervini·O'Neil 수치=2차 출처(원저 대조 미실시). Qullamaggie 공식 등급표 부재. Tharp 91% 미확인.

## 2. 등급→사이징 매핑

### ① 발견 사실

**Kelly 학술 근거** — *1차: MacLean·Thorp·Ziemba "Good and Bad Properties of the Kelly Criterion"(2010)
원문 정독* ([PDF](https://www.stat.berkeley.edu/~aldous/157/Papers/Good_Bad_Kelly.pdf))
- **edge 추정 오차 민감도 20:2:1**(평균:분산:공분산, Chopra-Ziemba 1993) — full Kelly는 edge가 조금만
  틀려도 대량 과베팅.
- **2×Kelly 베팅 = 성장률이 무위험수익률**(초과성장 0, 연속시간 증명).
- full Kelly 극단 변동성: 14% edge 700회에서도 $1000→$18 가능(동시에 16.6%로 $100k+).
- 결론: "E log는 평균 추정 오차에 극도로 민감 → 베팅을 줄여 안전 마진 확보."
- 보조(2차): half Kelly≈성장 75%·변동성 절반, quarter≈성장 50%·분산 25%(**unverified-secondary**);
  실무 표준 25~50% Kelly. [Wikipedia Kelly](https://en.wikipedia.org/wiki/Kelly_criterion)
  (60% 코인 실험서 full 20%보다 12% 베팅이 우수).

**Fixed fractional vs fixed ratio** — *2차*
- fixed fractional(계좌 x%/트레이드)=드로다운 중 자동 축소로 자본 보호. fixed ratio(Ryan Jones)=
  테스트에서 드로다운 열위. 출처: [Adaptrade](http://www.adaptrade.com/MSA/fixratio.htm),
  [TTT Markets](https://tttmarkets.com/articles/fixed-fractional-vs-fixed-ratio-position-sizing/)

**Volatility targeting** — *학술(초록)*
- Moreira & Muir(2017 JF): vol-managed가 알파·Sharpe 개선, **특히 모멘텀 계열 유의**.
  [SSRN](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2659431)
- **상충**: Cederburg 등(JFE 2020) 광범위 표본서 체계적 우위 없음(모멘텀만 일관 개선).
  [ScienceDirect](https://www.sciencedirect.com/science/article/abs/pii/S0304405X2030132X)

**실무 리스크 배수·포트폴리오 캡**
- 트레이드당: Qullamaggie **0.25~1%**(1차) / Minervini **1.25~2.5%**(2차) → 고확신:저확신 스프레드
  실무 **2~4배**.
- Elder 2%/6% 룰: 포지션당 ≤2% + **오픈 리스크 총합 ≤6%**(초과 시 신규 금지).
  출처: [A Discounted View 6%](http://adiscountedview.blogspot.com/2016/03/minimizing-portfolio-risk-with-dr.html)

### ② V3 이론 prior 제안 (shadow nominal-R 기준)
- **등급→리스크 배수: A=1.5× / B=1.0× / C=0.5×** (base 0.5% → A=0.75% / B=0.5% / C=0.25%).
  근거=Qullamaggie envelope(0.25~1%) 내 정확 안착·스프레드 3배=실무 2~4배 범위.
- **Kelly = 사이저 아님, ¼ Kelly ceiling sanity-check**만(등급별 승률·payoff 표본 축적 후).
  근거=MTZ 20:2:1 민감도 — 초기 edge 추정 오차 큼.
- **골격 = fixed fractional(R 기반) + ATR 정규화**(기존 ATR sizer와 정합). fixed ratio 불채택.
- **포트폴리오 캡**: 오픈 리스크 총합 ≤3%(Elder 6%의 보수 절반, 봇 초기)·동일 테마/섹터 상관 포지션
  ≤2개·단일 종목 명목 ≤10%(§4 하한가 갭: 10%×-30%=최악 -3% 계좌).
- **피라미딩 = 등급과 별개 레이어**(+2~3% 증명 후·추가분<최초·물타기 금지 — V3 포지션 원칙과 정합,
  C트랙 scale-in으로 이관).

### ③ 미확인/상충
- half=75%/quarter=50% 성장 수치=2차(원문서 정성 그래프만 확인). vol targeting 학술 상충(모멘텀엔
  유효 우세). "상관 포지션 ≤2개" 자체의 정량 문헌 근거 미발견(Elder 총량 룰에서 유도).

## 3. 확신도 점수의 함정 (캘리브레이션)

### ① 발견 사실
- 금융 ML OOS 정확도 실범위 **0.52~0.65**인데 0.60~0.80대 확률 출력(과신)·라벨 동시성이 유효 표본 축소.
  출처: [MQL5 Probability Calibration](https://www.mql5.com/en/articles/21938)
- **Isotonic regression은 캘리브레이션 표본 수백 개 미만이면 과적합**(step function 불안정).
- **Meyer·Barziy·Joubert(JFDS 2023 "Meta-Labeling: Calibration and Position Sizing")**: 고정(fixed)
  사이징은 캘리브레이션으로 유의 개선, 데이터-추정 함수(ECDF류)는 이득 미미.
  출처: [PM Research(초록)](https://www.pm-research.com/content/iijjfds/early/2023/03/08/jfds20231119),
  [hudson-and-thames GitHub](https://github.com/hudson-and-thames/meta-labeling)

### ② V3 이론 prior 제안
- **연속 confidence score 금지 → 이산 3등급**. 근거=소표본에서 연속 캘리브레이션 추정 불가,
  등급당 net-R 비교(3 bin)가 유일하게 감당 가능. (V2 Conviction AUC 0.49 사고와 정합.)
- **등급 조정 체크포인트(prior-first)**: 등급→배수는 이론 prior로 **즉시 배선·가동**하고, shadow에서
  등급별 net-R 단조성(A>B>C)·등급별 n≥30이 쌓이면 배수를 조정한다. 단조성 붕괴 = 등급 입력 재설계 신호.
- 등급 판정 = **결정론 규칙**(임계 명시). ML 메타모델(meta-labeling)은 표본 축적 후 Stage-2(E 트랙).

### ③ 미확인/상충
- "AUC 0.5 실패 사례" 특정 논문 미확보(MQL5 정확도 서술로 대체). JFDS 본문 미열람(유료·초록+재현 코드).

## 4. KR 시장 특수성

### ① 발견 사실
- **거래세(매도, 2026)**: KOSPI 0.05%+농특세 0.15%=**0.20%**, KOSDAQ 0.20% — **V3 D2 모델과 일치(변경 불요)**.
  출처: [키움AM 2026 정책](https://www.kiwoomam.com/lounge/KI0502010102M?kijaNo=554)
- **가격제한폭 ±30%**(2015-06-15~). 출처: [신한투자증권](https://open.shinhansec.com/notice/notice_150605_02.html)
- **VI**: 정적=±10%→2분 단일가·동적=직전 체결가 급변(코스닥 6%). 소형/테마주 빈발 — **VI 중 2분 시장가
  청산 불가 = 스톱 슬리피지 원천**. 출처: [KB](https://kbthink.com/investment/101/vi.html)
- **호가단위 2023-01-25 개편**: 1천~2천 1원·1만~2만 10원·10만~20만 100원(비율 최대 0.25%).
  출처: [삼성증권](https://samsungpop.com/ux/kor/customer/notice/notice/noticeViewContent.do?MenuSeqNo=19236)

### ② V3 이론 prior 제안
- **갭-스루-스톱 내장**: 단일 종목 명목 캡 ≤10% → 최악 오버나이트(하한가) 손실 ≤ -3% 계좌(스윙).
- **VI 인접(전일比 ±8~10% 급변 중) 진입 = 등급 강등 또는 사이즈 半減** prior(슬리피지 소스).
- **왕복 비용 바닥 ≈ 0.20%+수수료+슬리피지** → C급 소액 트레이드는 비용이 edge 잠식 —
  C급의 기본은 "사이징 축소"보다 "진입 거부" 방향 지지(등급=게이트 우선). 단, 크립토 레퍼런스의
  scout floor(死의 나선 차단) 논리와 상충 — plan에서 결정 필요: **C=scout 최소 사이즈 vs C=REJECT**.
- 호가단위비율 0.25%: 저가 구간 스프레드 하한을 tick이 결정 → spread_ok 게이트와 등급 유동성 축 공유.

### ③ 미확인/상충
- KIS 위탁수수료 현행 요율 미확인(D2 commission rate가 SSOT — 코드 대조 별도). 동적 VI 코스피 정확
  표 미확인(코스닥 6%만 2차). 유동성 분포 정량 미확보.

## Findings 요약 (설계 직결 5)
1. 실전 4계열 모두 "등급"은 **사이즈 이전에 자격 게이트**(REJECT 티어가 A/B/C보다 먼저).
2. conviction 사이징 실무 envelope = **0.25~1%/트레이드·스프레드 2~4배**(1차 확인) —
   A=0.75%/B=0.5%/C=0.25% prior가 안착.
3. Kelly는 **edge 오차 20:2:1 민감**·2×Kelly=성장 0 → ¼ Kelly ceiling sanity-check로만.
4. **고정 사이징+캘리브레이션 유의 개선**(JFDS 2023)·isotonic 소표본 과적합 → 이산 3등급+shadow
   등급별 net-R 단조성 조정이 문헌적으로 정당.
5. KR 신규 반영 = **±30% 갭(명목 캡)·VI 정지(슬리피지)** 2가지. 거래세 0.20%는 D2와 이미 일치.
