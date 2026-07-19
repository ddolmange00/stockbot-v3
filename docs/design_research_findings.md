# STOCKBOT V3 뼈대 설계 — 외부 딥리서치 근거 (1차 웨이브)

> **역사 참고자료.** 2026-06 뼈대 설계의 외부 근거이며 현재 코드 구현 사실이나 작업 큐가 아니다.
> 현재 제품 계획은 [`PHASES.md`](../PHASES.md)와 [`flow_V2/PLAN.md`](../flow_V2/PLAN.md), 현행
> 아키텍처 규칙은 [`.claude/rules/architecture.md`](../.claude/rules/architecture.md)를 따른다.
>
> 작성: 2026-06-17
> 방법: 6-에이전트 병렬 웹리서치(WebSearch/WebFetch 1차출처 + GPT Pro xhigh 종합) + 메인 종합. 출처 URL 인용·원칙 A(날조 금지).
> 목적: 척추·통합 설계(2026-06-16 초안, 현재 `trading_system_skeleton.md`로 흡수)를 외부 전문지식으로 검증·보강.
> ⚠️ 모든 수치는 **prior(참조)**이지 처방 아님 — 봇 가중·임계는 forward 측정 후(원칙 G).

---

## R1. KR/NXT 시장구조·세션

### KRX 정규장 (출처: 교보·한국투자·미래에셋·삼성증권 공식)
| 세션 | 시각 | 체결 |
|---|---|---|
| 장전 동시호가(시가 단일가) | 08:30–09:00 | 단일가 |
| 정규장 연속매매 | 09:00–15:20 | 연속 |
| 장마감 동시호가(종가 단일가) | 15:20–15:30 | 단일가 |
| 시간외 종가 | 15:40–16:00 / (장전)08:30–08:40 | 종가 고정 |
| 시간외 단일가 | 16:00–18:00 | 10분 단일가, 종가±10% |

### NXT(넥스트레이드) — 2025-03-04 출범 (출처: 신한·넥스트레이드 공식·다올·Lexology)
| 세션 | 시각 | 체결 |
|---|---|---|
| 프리마켓 | 08:00–08:50 | 연속 |
| 메인마켓 | 09:00:30–15:20 | 연속 |
| 애프터 시가단일가 | 15:30–15:40 | 단일가 |
| 애프터 연속 | 15:40–20:00 | 연속 |

- **기준가 = KRX 종가/시가만 인정**(NXT 종가 무관). 가격제한 = **KRX 기준 ±30%**.
- **VI 비대칭**: KRX는 VI 시 2분 단일가(체결 계속), **NXT는 2분 거래정지(체결 불가)**. 동적 VI만 적용(정적 VI 없음).
- 프리·애프터 **공매도 금지**. SOR(미지정 시 증권사가 KRX/NXT 유리한 쪽). 수수료 KRX 대비 20~40%↓. 중간가·스톱지정가 신규 호가.

### VI / 가격제한 / 틱 / 공매도
- VI: 동적(코스피200 3%/일반·코스닥 6%, 마감직전 하향) · 정적(±10%) · 2분~2분30초 랜덤 종료. ETF/ETN 포함. (출처: KB·MDPI 논문)
- 가격제한 ±30%(전일 종가), 신규상장 시가기준가·ETF NAV 기준. 상한가 = 기준가×1.30 호가단위 내림.
- 틱사이즈 2023-01-25 KOSPI=KOSDAQ 일원화(가격대별 1~1000원). **NXT 일원화 여부 미확인**.
- 공매도 2025-03-31 전면 재개. 결제 T+2.

### V3 함의
- **scan_profile은 KRX 기준으로 정의해야 안전**(기준가=KRX 종가). 상한가/scenario 클램프도 KRX 기준.
- **단일가 구간(08:30–09:00, 15:20–15:30, VI 2분, NXT 애프터 15:30–15:40)은 진입 부적합** — 스냅샷가가 "체결가능 진입가"가 아님 → "계획 진입가==노릴 진입가" 불변식과 직결. order-path가 구조적으로 구분.
- NXT dual-venue 시세 사용 시 venue별 VI/세션 상태 구분 필수(NXT는 VI 중 호가 stale).
- 공매도 재개·과열종목 = 코호트 축 후보(가중은 prior-first 조정).
- T+2 = 단일 유동자본풀에서 매도 현금 즉시 재매수 불가.

### 미확인
- KRX 시간외 종가 15:30↔15:40 경계, 동적VI 종목별% 원문, NXT 애프터 공매도/틱 원문, 증거금률 → **KIS API 세션코드·규정 원문 재확인**.

---

## R2. 장전 vs 장중 vs 장마감 역할분담

### 외부 근거: **"분담(split-roles)" 일관 수렴 — "장전 몰빵" 기각**
- Zipline `before_trading_start`(장전 1회) / `handle_data`(바 단위) 분리. LEAN `BeforeMarketOpen`·`BeforeMarketClose`·`Every(TimeSpan)` 스케줄. Qlib PIT DB로 leakage 차단. (출처: ML4T·QuantConnect·Qlib)
- **분리축**: `event_time`(완료) / `availability_time`(가용) / `decision_time`(의사결정). 세션 D 완료봉 산출물은 D+1 장전부터 가용; D 장중 결정에 D 종가/고가 쓰면 look-ahead.
- LEAN 경고: 일봉 해상도로 장중 스케줄 시 stale fills; 개장 직후 비유동 진입은 체결 악화.

### 정답 구조
```text
EOD 배치(마감 후) — heavy precompute: 완료봉 유니버스·팩터/시그널·랭킹·워치리스트 seed·레벨/시나리오·thesis 전이
  → Pre-Open(장전) — delta/invalidation layer: 갭·오버나이트 뉴스·정지/관리·장전호가가 레벨/thesis 무효화했나만
  → Intraday — 트리거 모니터링/실행(ORB·VWAP·트리거), top/rising subset capped refresh
  → Close-Review — attribution(검증·정리): 놓친 종목·thesis 전이·miss 측정 (생성 아님=selection bias 차단)
```
- 시나리오 레벨 = **EOD carry + 장전 invalidation**. 같은 봉이면 장전 재계산 결과 동일해야(다르면 revision/버그 신호) → 재계산은 낭비+PIT 흐림.
- 모든 산출물에 `asof_session·cutoff_ts·source_snapshot·code_sha·selection_policy·scan_profile` 부착(PIT 추적). late data는 조용히 덮지 말고 revision.

### V3 함의
- V3 이미 4-profile(`market_session.py`: PREMARKET_DAILY/INTRADAY_HOT/CLOSE_REVIEW/NXT_AFTER) 보유 = 외부 모범사례와 **구조 정합**. spine §3 명문화하면 됨.
- 시나리오 레이어(`derive_scenario`)는 완료봉 기반 = EOD carry 자연스러움. 장전 = invalidation(S2-d `evaluate_candidate_invalidation`)이 갭/붕괴 잡는 자리.
- **갭: 실제 "EOD precompute job"이 존재하는지 미확인**(현 launchd는 장중 observe/order 중심). spine §3 설계 시 이 갭 먼저 확정.

### Fork
1. 시나리오 레벨 = EOD carry(권고) vs 장전 재계산.
2. 장전 = carry+delta(권고) vs full rescan.
3. 장중 재스캔 = top/rising subset capped(권고) vs 전체.
4. launchd = EOD/pre-open/intraday/close 4-job 분리(권고, idempotent+manifest+lock) vs 단일 09:00.

### 미확인
- KRX 특유(동시호가·NXT·09:00 단일가) 분담 모범사례 직접 출처 미발견(대부분 미국 RTH). V3가 실제 EOD 배치를 도는지는 코드 확인 별도.

---

## R3. 차트패턴 TF·시간범위(lookback)

### 패턴 × TF × Lookback (출처: Bulkowski thepatternsite·O'Neil·Minervini·Lo/Mamaysky/Wang)
| 패턴 | 권장 TF | lookback | 보유 |
|---|---|---|---|
| VCP | 주봉추세+일봉베이스 | 3~65주 베이스 | 스윙 |
| 컵앤핸들 | 주봉 선호 | 컵 7~65주, 핸들≥1주 | 스윙 |
| 불 플래그/페넌트 | 일봉 단기 | ≤3주(≈15봉) | 단기 모멘텀 |
| 삼각형 | 일봉/주봉 | 20~120봉, ~5터치 | 스윙 |
| 더블바텀 | 일봉/주봉 | 저점간 2~7주, 20~120봉 | 스윙 반전 |
| H&S/역H&S | 일봉/주봉 | 40~160봉 | 스윙 반전 |
| 박스/쐐기 | 일봉/주봉 | >3주/≥3주, 15~150봉 | 스윙 |

- **일반 원칙**: TF 길수록 신뢰도↑. 주봉이 일봉 노이즈 필터 → "주봉 인지 → 일봉 진입/스톱 정밀화"(Bulkowski).
- **Lookback 사이징**: 고정 성숙 윈도우(패턴 정의)에 적용 / ATR 적응은 **swing pivot materiality·tolerance에만**(V3 `_swings.py` 정합). "고변동성이니 7주컵 10봉 압축" 금지.
- **MTF = Elder Triple Screen**: 주봉(추세, 먼저) → 일봉(셋업) → 시간/분봉(트리거).
- **장전 daily 탐지 가능**: 성숙 일/주봉 패턴·swing pivot·레벨·어제 확정 돌파/실패·거래량 dry-up·아일랜드(양 갭 어제 이전 완료시).
- **Intraday-only(장전 불가)**: ORB/오프닝레인지·VWAP reclaim·오프닝 드라이브·첫시간 거래량페이스·Market Profile day type. → **장전 detector가 오늘 ORB/VWAP 안다고 가정 금지**.
- look-ahead: t-1까지만, pivot일≠신호일, 미확정 leg=forming/armed, 종가 확정 기준(Bulkowski). V3 `detect_swings(base[:-1])` 정합.
- Bulkowski priors(컵 실패5%/플래그44%/페넌트~15%/상승삼각17%/역H&S 11%) = 전부 **미국·"완벽거래"·저자특이**. KR 전이 주의(±30%·VI·단일가가 분포 왜곡) → 패턴=tag/feature, hard truth 아님.

### V3 함의 / Fork
- 장전 TF: 일봉 기본 + **주봉 정렬 soft cohort 축**(권고: 일봉 swing에서 주봉추세 라벨 파생 먼저, 주봉 detector 신규는 측정 후).
- MTF confluence를 trade-inert cohort 축(family={})으로.
- **현 16 detector가 단일 lookback 가정인지 점검**(플래그≤15봉 vs H&S 160봉 미스매치 가능) → 패턴별 TF/lookback 메타 분리 검토.
- KR 패턴 통계 공개자료 미발견 → V3 forward 측정이 유일 정답.

---

## R4. 매물대·지지/저항 방법론

### Volume Profile (출처: TradingView·Trader-Dale·Schwab·Brian Shannon)
- POC(최대거래량 가격=자석) · Value Area 70%(VAH/VAL) · HVN(합의=강한 S/R) · LVN(rejection=돌파가속) · **Naked POC**(미재방문=mean-reversion target).
- **매물대(overhead supply) = 현재가 위 HVN = trapped longs 본전탈출 매도압력 = 저항**.
- **앵커드 VWAP**(Brian Shannon): swing 고/저점·갭·대량거래일·이벤트·기간시작 앵커 → 동적 S/R(이벤트 이후 진입자 평균 손익분기).
- **zone > line**: 시장은 가격 영역에 흩어진 주문집합 → 구간이 false break 감소.

### 일봉-only 매물대 근사
- 표준 = **uniform allocation**(V3 현재). 체계적 오차: 추세봉(상승=하단과대/종가과소)·갭봉(acceptance vs rejection 불가)·도지(꼬리과대). 보정(close/body/path-weighted)은 **측정 variant로만, truth 교체 금지**(model-risk↑).
- **4상태 retest(일봉 산출)**: naked/untested · touched-rejected · accepted/absorbed · invalidated(flip). look-ahead-safe.

### V3 보강 (overhead_supply.py 기 보유 = 정통 우회)
- strength를 **feature vector 분해**: mass·recency·distance·untestedness·absorption·confluence·rejection_history(하드결합·임계 없이).
- **retest 상태축 추가**(현 strength는 retest 미고려).
- **AVWAP × 매물대 confluence**(V3 anchored_vwap 보유) → naked imputed node 단독보다 신뢰도↑.
- zone 폭 = **source-native**(node=bin dispersion, swing=cluster spread), ATR=정규화축(magic number 회피).
- 기록할 cohort 축: nearest_supply_distance·strength_bucket·status·untested/retested·above/below·confluence·rr_to_supply·breakout-through vs entry-below + 사후 MFE/MAE/hit_target/rejected. **하드필터 금지**(원칙 G).

### Fork
- (a) 분봉 VAP: 샘플/상위후보·보유종목에만(전수 X, KIS rate-limit). 개선여부 미검증→측정 후.
- (b) AVWAP 앵커: **고정 결정론 roster**(최근 major swing·major gap·period-start) — 자유앵커=line soup·누수.
- (c) zone 폭: source-native.
- (d) naked/retest 4상태 채택.

---

## R5. 워치리스트·진입 시나리오·분할진입

### (출처: O'Neil·Minervini·Van Tharp·SEC Investor.gov·프롭펌)
- 워치리스트 = 상태기계 `DISCOVERED→STALKING→ARMED→TRIGGERED→RETIRED/BROKEN`. **반복 등장=기관 누적**. 기록: first_seen·반복·랭크추이·base stage·피벗·RS/거래량·thesis 유지.
- 성숙도(Minervini): 추세템플릿(200MA 위·3개월↑·52주고 25%내)+VCP 수축+공급고갈+RS개선. 주간 마감후 리스트, 주봉 VCP, 가격·거래량만.
- **시나리오 객체** = thesis + 진입메커니즘 + 무효화 + **do-not-chase 상단(피벗+5~10%=O'Neil "늦음")** + 구조 stop + target/매물대 + 주문유형 + no-entry 사유.
- **Van Tharp**: stop/exit를 진입 전 정의 필수 = "계획 진입가==노릴 가격" 근거. 주문유형 의미론(buy stop=돌파확인·가격양보, buy limit=풀백·가격통제·미체결위험).
- **분할진입 = anti-martingale ONLY**: 호의적 증거 후만 add, 손실 후 add 금지(물타기 절대금지). 수량 감소 add + stop을 본전/수익으로 → 원 리스크 유지하며 수익만 확장. 1R 고정. pilot→confirmation→continuation. 트리거 훼손 시 잔여 취소. Kelly=참조만(robust 측정 전 자동화 금지).
- **Pre-trade 15c3-5 게이트**: 모드/세션·거래가능·자본/리스크예산·중복 working order 없음·max size/notional·**stop 수학 present**·collar/슬리피지·kill·reconciled·idempotency·scale-in 1R 합계.
- **No-entry("왜 못 샀나") 기록 중요**: 트리거 미도달·limit 미체결·chase 초과·진입전 무효화·중복·유동성/리스크·촉매 stale. MFE/MAE 사후.

### V3 함의 / Fork
- Candidate lifecycle(WATCHING→READY→ARMED→ENTRY_ELIGIBLE)이 문헌과 정합. 보강 = 성숙도 신호 + retire 트리거 enum(구조무효화/촉매stale/랭크쇠퇴/반복실패/섹터붕괴/측정edge부재).
- scenario에 do-not-chase 상단(피벗거리)·주문유형 선택축 명시. entry는 stop이 진입 전 결정가능할 때만 valid.
- tranche: pilot→confirmation→continuation 3단 + stop·잔여 1R 재계산 + 무효화시 자동취소(limit_reaper 연결).
- **Fork**: 보유기간 체계(DAY/SWING/POSITION) · carry 정책 · scale-in(고정ladder vs 이벤트조건) · 진입유형 라우팅(임계 prior-first).
- **창의 아이디어(채택검토)**: no-entry "counterfactual fill" 측정 — 미체결 limit/미도달 트리거에 그날 봉이 시나리오대로 갔으면 MFE/MAE 사후계산 → 진입유형(stop/limit/reclaim)별 기회비용 edge를 forward 측정.

---

## R6. 퀀트 시스템 아키텍처 (Codex가 V3 설계문서 직접 대조)

### (출처: QuantConnect LEAN·FIX·AFML/LdP·SEC 15c3-5·arXiv)
- LEAN: **Universe→Alpha(Insight)→PortfolioConstruction(Target)→Risk→Execution**. 불변식=컴포넌트가 서로 상태 비의존.
- FIX OrdStatus: pending cancel/replace는 **terminal 아님** → "cancel을 cancelled로 가정 금지" 표준. Order(Mass)StatusRequest로 세션리셋 재동기화.
- Promotion: confidence gating + materiality + **신규 전략은 attended 유지**. paper trading = **deployment-consistency QA**(alpha 증명 아님).
- AFML: DSR·PBO·CPCV·purged+embargo·triple-barrier+meta-labeling. walk-forward도 과적합 가능(순서 바꿔 결과 다르면 과적합 증거).
- 15c3-5: 사전 credit/capital·restricted·erroneous/duplicative(size/price/notional/throttle)·authorized·즉시 audit·정기 자기검토·**자동화**.

### V3 갭(보강점) — Codex가 spine/unification 실제 대조
1. **Portfolio Construction/Allocator 층 부재(최대 갭)**: ranking→risk 사이 cross-candidate 자본배분(sector·correlation·cash·pending) seam 없음 → 뒤늦은 hard block 위험. **Risk 앞 별도 Allocator 권장**(Risk는 차단/축소 전담).
2. **U7 promotion이 S8보다 느슨**(DSR/PBO/disjoint cohort/CPCV/effective trials 누락) → **S8 수준으로 통일**(spine 권위).
3. **REFERENCE_ON 누수 위험**: §U6 "activation context/risk soft penalty"면 측정전 sizing leak(원칙 G 위반) → **dashboard-only 못박기** 결정 필요.
4. **Candidate Lifecycle이 Trade/Position 상태 흡수**: SUBMITTED/POSITION_OPEN/CLOSED를 Candidate에 → 실 owner는 OSM/ledger. **CONVERTED_TO_TRADE(trade_id)까지만, 이후 derived view**.
5. **post-trade attribution 이름만**: slippage/fill quality/missed-opp/cost/tax/market-impact 분해 + promotion_state 반영 경로 닫기.
6. **AFML 라벨 계약 부재**: triple-barrier event start/end·profit/stop/time·side·horizon 명시(meta-labeling 재현성).
7. **FIX cancel/replace 세부 약함**: cancel-reject·pending-replace·CumQty/LeavesQty. filled qty 보호 vs leaves qty working 분리 불변식.
8. **S4 "기록 실패가 주문 안 막음"이 신규 BUY엔 위험**: trade-eligible 모드서 eligibility/audit ledger 죽으면 BUY 차단해야(보호 SELL은 계속).

### Owner Fork
1. Promotion 자동 vs attended(신규=attended 권장).
2. Allocator 별도 층 vs Risk 흡수(Codex=별도 층).
3. SUBMITTED 이후 SSOT = OSM/ledger(Codex 권고) vs CandidateFile.
4. REFERENCE_ON = dashboard-only(원칙G 안전) vs activation context 허용.
5. paper를 alpha promotion 근거로? (Codex=execution QA만).
6. partial fill 시 잔량 유지+보호 vs 잔량 cancel.
7. READY owner = scanner label + trader 공동write(drift위험) vs 분리.

---

## 종합: 구조적 수렴점 + 대표님 결정 fork

### 수렴(외부 근거 일치 → 설계 확정 방향)
1. **역할분담 채택**(장전 몰빵 기각): EOD precompute → pre-open delta/invalidation → intraday 트리거 → close-review attribution.
2. **시나리오 레벨 = EOD carry + 장전 invalidation**(재계산 아님).
3. **KRX 기준 세션 정의**, 단일가/VI 구간 = 진입 부적합(구조 분리).
4. **장전=일봉/주봉 패턴·레벨, 장중=ORB/VWAP 트리거**(경계 코드 강제).
5. **매물대 = look-ahead-safe daily VAP + retest 4상태 + AVWAP confluence + feature 분해**(전부 cohort 측정축).
6. **시나리오 불변식**: entry valid ⟺ stop 진입전 결정가능("계획==노릴").
7. **anti-martingale 분할 + pre-trade 15c3-5 게이트 + no-entry 기록**.
8. **아키텍처 보강**: Allocator 층·promotion 통일(S8)·REFERENCE_ON dashboard-only·Candidate↛Trade 상태 분리·attribution 분해·triple-barrier 라벨 계약.

### 대표님 결정 필요(skeleton을 좌우, sub-agent가 못 정함)
- **A. NXT 범위**: KRX-only vs NXT 시세 read-only(측정만) vs NXT 거래 포함.
- **B. 보유기간 체계**: DAY/SWING 2종 vs DAY/SWING/POSITION 3종.
- **C. EOD precompute job 신설**: 현 장중중심 launchd에 마감후 배치 추가 vs 장전 단일.
- **D. Allocator 층 도입**: ranking↔risk 사이 cross-candidate 자본배분 seam.
- **E. promotion·REFERENCE_ON**: 자동 vs attended / dashboard-only 못박기.

---

## 출처 (대표)
KRX/NXT: 교보·한국투자·미래에셋·삼성증권 공식·[신한 NXT](https://open.shinhansec.com/mobilealpha/html/CS/NXTPolicyGuide.html)·[넥스트레이드](https://www.nextrade.co.kr/marketOverview/content.do)·[Lexology ATS](https://www.lexology.com/library/detail.aspx?g=b7449ec3-44e7-406a-b2dc-2c67bd37dba3)·[MDPI VI](https://www.mdpi.com/1911-8074/15/3/105) · 워크플로우: [LEAN Scheduled](https://www.quantconnect.com/docs/v2/writing-algorithms/scheduled-events)·[Zipline/ML4T](https://stefan-jansen.github.io/machine-learning-for-trading/08_ml4t_workflow/04_ml4t_workflow_with_zipline/)·[Qlib](https://qlib.readthedocs.io/en/latest/component/workflow.html) · 패턴: [Bulkowski](https://thepatternsite.com/BestPatterns.html)·[Elder Triple Screen](https://blog.elearnmarkets.com/triple-screen-trading-method-alexander-elder-way-trading/)·[Lo/Mamaysky/Wang](https://onlinelibrary.wiley.com/doi/abs/10.1111/0022-1082.00265) · 매물대: [TradingView VP](https://www.tradingview.com/support/solutions/43000502040-volume-profile-indicators-basic-concepts/)·[Alphatrends AVWAP](https://alphatrends.net/archives/2017/12/use-anchored-vwap-avwap/) · 워치/사이징: [17 CFR 240.15c3-5](https://www.law.cornell.edu/cfr/text/17/240.15c3-5)·Van Tharp·O'Neil·Minervini · 아키텍처: [LEAN Framework](https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/overview)·[DSR SSRN](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2460551)·[FIX OrdStatus](https://www.onixs.biz/fix-dictionary/4.4/msgType_8_8.html)
