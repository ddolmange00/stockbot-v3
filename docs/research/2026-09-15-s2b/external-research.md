---
type: research
status: final
date: 2026-09-15
owner_id: STRATEGY §참고
source: session 8517b372 scratchpad/research/external_research.md
---

# 개인 자동 스윙 매매 시스템 설계용 외부 근거 수집

작성: 2026-09-14 · 팀 research(외부 조사원) · 도구 = wigolo / exa 웹검색
근거 등급: **[C]** = 논문·원저·규제기관·법령 1차 출처 · **[S]** = 블로그·언론·실무서·비심사 리서치노트(단일 출처) · **[U]** = 확인 실패(지어내지 않고 미확인으로 남김)

> 이 문서는 **외부 근거만** 담는다. 저장소 코드·현재 구현 상태와의 대조는 하지 않았다.
> 표의 "값/조건"은 출처가 실제로 제시한 수치만 옮겼다. 출처에 없는 수치는 넣지 않았다.

---

## 1. 스케일인(사다리)·피라미딩(불타기)의 실증 근거

### ① 핵심 발견

터틀 규칙은 **원저 문서가 공개되어 있고 수치가 완전**하다: N = 20일 True Range의 지수이동평균(= ATR), 1 유닛 = "1N 움직임이 계좌자본의 1%"가 되는 수량, 추가는 **직전 체결가 기준 ½N 간격**, 단일 시장 최대 4유닛, 스탑 2N(= 2% 리스크). 즉 터틀의 피라미딩은 "리스크 예산 고정 + 간격 고정 + 상한 고정"의 3중 잠금 구조다.

학술 문헌에서 **"scale-in vs all-in" 직접 비교 논문은 찾지 못했다([U])**. 대신 근접 증거 두 건이 있다. (a) Quantica Capital이 50개 선물시장·30년·2,750트레이드로 정적 계약수 유지 vs 동적(변동성 타깃) 조정을 비교한 결과 **평균 수익 차이는 미미**하고 차이는 상위 25% 승리 트레이드에서만 나타났다(정적 2.0% vs 동적 1.6% per trade). (b) 40개 선물시장 트렌드 엔진에 피라미딩(2x 리스크 간격마다 1레이어 추가)을 얹은 비교에서 **총수익은 급증하되 변동성·MDD·승률이 모두 악화**했다(IRR 20% vs 12.83%, MDD 48.69%, 승률 39.3%, 평균 26.2bp인데 중앙값 −13.6bp).

결론: **피라미딩은 수익률 분포를 "복권형"으로 바꾸는 장치**이지 샤프 개선 장치가 아니다. 개인 집중 장부에서는 상한(유닛 수)과 리스크 예산 고정이 규칙의 본체다.

한편 Minervini/O'Neil의 "첫 매수 후 2~3% 상승 시 추가·비중 체감" 규칙의 **1차 출처(원저 본문)를 확보하지 못했다([U])**. 인용하려면 원서 페이지를 직접 확인해야 한다.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 변동성 단위 N 정의 | N = True Range의 20일 지수이동평균(= ATR). TR = max(H−L, H−PDC, PDC−L) | [C] | https://www.tradingblox.com/originalturtles/originalturtlerules.pdf |
| 1유닛 크기 | "1N 가격변동 = 계좌자본의 1%"가 되도록 수량 산출 (Unit = 1%×Equity ÷ (N × 포인트당금액)) | [C] | https://www.tradingblox.com/originalturtles/originalturtlerules.pdf |
| 추가 진입 간격 | 직전 **실제 체결가** 기준 **+½N**마다 1유닛 추가 (슬리피지가 났으면 그 체결가 기준으로 재계산) | [C] | https://www.tradingblox.com/originalturtles/originalturtlerules.pdf |
| 단일 종목 유닛 상한 | 4유닛 | [C] | 동상 |
| 상관 높은 군 상한 | 같은 방향 6유닛 | [C] | 동상 |
| 상관 낮은 군 상한 | 같은 방향 10유닛 | [C] | 동상 |
| 단일 방향(롱 또는 숏) 총 상한 | 12유닛 | [C] | 동상 |
| 기본 스탑 | 진입가 −2N (유닛당 2% 리스크). 유닛 추가 시 이전 유닛 스탑을 끌어올려 총 리스크 유지 | [C] | 동상 |
| 대안 스탑(Whipsaw) | 스탑 −½N (유닛당 0.5% 리스크), 원 진입가 회복 시 재진입. 승률은 떨어지나 수익성은 더 좋았다고 기록. 4유닛 만재에도 총 리스크 2% 유지 → 스탑 이동 불필요 | [C] | 동상 |
| 피라미딩 트리거(대안 프레임) | 초기 리스크 거리의 **2배**만큼 유리하게 움직일 때마다 1레이어 추가 | [S] | https://www.linkedin.com/pulse/position-sizing-trend-following-comparing-volatility-parity-carlo-2ucve |
| 피라미딩의 대가(실측) | 총수익 급증(IRR 12.83%→20%) 대신 MDD 48.69%, 승률 42.4%→39.3%, 트레이드 중앙값 −13.6bp | [S] | 동상 |
| 동적 사이징의 실효 | 30년·50시장·2,750트레이드: 전략 레벨 위험조정수익 차이 거의 없음. 상위 25% 승리 트레이드만 정적 2.0% vs 동적 1.6% | [S] (대표본 1차 실증, 비심사) | https://quantica-capital.com/publications/pdf/2024Q4_QuanticaQuarterlyInsights.pdf |
| 사이징 방식 비교(학위논문) | 47개 선물·1990~2012, 11개 사이징법 비교 → Target Volatility가 Fixed Fraction 대비 개선 | [S] | https://www.diva-portal.org/smash/get/diva2:730028/fulltext01.pdf |
| scale-in vs all-in 학술 비교 | — | [U] 미확인 (심사 논문 미발견) | — |
| Minervini/O'Neil "2~3% 상승 시 추가" 원저 | — | [U] 미확인 (원서 본문 미확인) | — |

### ③ 반증·주의

- 터틀 규칙은 **선물·레버리지·숏 양방향** 시스템이다. 롱온리 현물 주식 장부에 그대로 이식하면 유닛 상한(12유닛 = 12% 리스크)이 과대하다.
- 피라미딩은 **평균단가를 현재가 쪽으로 끌어올려** 반전 시 손실을 키운다. 실측에서 승률·중앙값이 모두 나빠졌다.
- 평균회귀형 전략에 피라미딩을 붙이면 오히려 악화된다는 백테스트 주장이 있으나 이는 [S] 단일 블로그 출처다(https://quantstrategy.io/blog/backtesting-pyramiding-strategies-does-scaling-in-actually/).
- Quantica 결과의 함의는 "**사이징 방식이 장기 샤프를 바꾸지 않는다**"이다. 즉 사다리 설계에 과도한 최적화 노력을 쓰는 것은 기대값이 낮다.

---

## 2. 물타기(averaging down)의 실증 — 양의 기대값 조건과 파멸 조건

### ① 핵심 발견

**처분효과는 가장 강하게 실증된 개인투자자 결함이다.** Odean(1998, Journal of Finance)은 1987~1993 할인증권사 1만 계좌를 분석해 이익 실현비율(PGR) > 손실 실현비율(PLR)을 t > 35로 기각 불가 수준에서 확인했고, 결정적으로 **팔아버린 승자가 그대로 들고 있는 패자보다 이후 1년간 시장 대비 각각 +2.4% / −1.0%** 로 약 3.4%p 앞섰다. 즉 "패자를 들고 있는 것"은 사후적으로도 정당화되지 않았다.

반대로 **하락 종목 매수가 양의 기대값을 갖는 조건은 "하락의 원인이 정보가 아니라 강제 매도일 때"** 로 특정된다. Coval & Stafford(2007, JFE)는 자금 유출로 강제 매도에 몰린 뮤추얼펀드 보유 종목이 화재매각 분기에 **−10.1% 비정상수익**을 내고, 강제 매도가 소멸한 뒤 **4~12개월에 +7.74%(t=4.43) 반등**함을 보였다. 유동성 공급자가 받는 보상이다.

국내에서는 **자사주 취득 공시**가 유사한 "하락 뒤 매수"의 조건부 근거가 된다(자본시장연구원 2023): 직접취득 공시 후 6개월 지수 대비 초과수익 19.66%, 1년 47.91%. 단 **분산이 극단적**이다 — 직접취득 564건 중 285건은 1년 BHAR이 시장 대비 평균 −43.92%p였다.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 원칙: 손실 회피 목적 추가매수 금지 | 팔린 승자가 보유된 패자보다 이후 12개월 +2.4% vs −1.0%(시장 대비) | [C] | https://doi.org/10.1111/0022-1082.00072 · https://faculty.haas.berkeley.edu/odean/Papers%20current%20versions/AreInvestorsReluctant.pdf |
| 처분효과 강도 | PGR > PLR, 단측검정 t > 35 (1987~1993, 1만 계좌) | [C] | 동상 |
| 12월 예외 | 12월에는 손실 실현이 역전(세금 목적 매도), t = 16 | [C] | 동상 |
| 물타기가 양의 기대값인 조건 A | **강제(비정보) 매도** — 펀드 자금유출 하위 10분위 보유주. 이벤트 분기 −10.1%, 4~12개월 +7.74%(t=4.43) | [C] | https://www.nber.org/system/files/working_papers/w11357/w11357.pdf |
| 조건 A 판별 힌트 | 강제 매도 분기에 평균적으로 **보유자의 약 20%가 순강제매도자** | [C] | 동상 |
| 반등의 한계 | +7.74% 반등은 초기 하락을 **완전히 회복하지 못한다** | [C] | 동상 |
| 물타기가 양의 기대값인 조건 B(KR) | 자사주 **직접취득** 공시: 6개월 지수 대비 +19.66%, 1년 +47.91% (통계 유의) | [C] | https://www.kcmi.re.kr/report/report_view?report_no=1523 |
| 조건 B의 소형주 가중 | 공시 후 30일 동종업종 대비 초과수익: 소형주 14.50% vs 대형주 8.17%(직접취득), 11.31% vs 4.07%(신탁취득) — 차이 유의 | [C] | https://www.kcmi.re.kr/report/report_view?report_no=1525 |
| 조건 B의 거짓신호 필터 | 신탁(간접)취득 공시인데 **내부자 지분이 감소**한 경우 6개월·1년 초과수익 모두 통계적 무의미 → 허위신호 가능성 | [C] | https://www.kcmi.re.kr/report/report_view?report_no=1523 |
| 파멸 조건(분산 경고) | 직접취득 564건 중 285건은 1년 BHAR 시장 대비 평균 −43.92%p | [C] | 동상 |
| 자사주 **처분** 공시 | 전체표본 CAR(−10,+10) 평균 **−2.36%** (유의한 음수) | [C] | https://www.e-kjfs.org/journal/view.php?number=1011&viewtype=pubreader |
| 자사주 **취득** 공시 단기 CAR | 전체표본 CAR(−10,+10) 평균 **+0.38%**(유의). 지배구조 상위군 0.814% vs 하위군 0.217%(1% 유의) | [C] | 동상 |
| 취득 목적별 부호 | 주가안정·이익소각 목적 = 양(+) 초과수익 / **임직원 인센티브 목적 = 음(−)** | [C] | https://www.kci.go.kr/kciportal/landing/article.kci?arti_id=ART001156345 |

### ③ 반증·주의

- Odean은 "패자를 파는 게 낫다"를 보인 것이지 "**계획된 2차 진입(사다리)이 나쁘다**"를 보인 게 아니다. 둘은 다른 행위다. 다만 시스템이 둘을 구분하지 못하면 실질적으로 같아진다 — **사전 계획 유무를 원장에 기록해야 구분 가능**하다.
- 자사주 공시 수익률(6개월 +19.66%)은 **이벤트 표본 평균**이며 개별 건 분산이 −43.92%p까지 벌어진다. 단일 종목 집중 베팅의 근거로 쓰면 위험하다.
- 국내 자사주 매입은 상당 부분 **지배주주 경영권 방어 목적**으로 쓰인다는 실증이 있다(2013~2021, KOSPI). 지배구조 등급이 낮을수록 공시효과가 작다.
- 화재매각(Coval-Stafford)은 **미국 뮤추얼펀드 보유 데이터 기반**이다. 국내에서 동등한 강제매도 관측 지표(펀드 자금유출×보유 겹침)를 구성할 수 있는지는 **[U] 미확인**.

---

## 3. 집중 스윙 장부의 사이징 — 고정분수 vs 변동성타깃 vs 분수 Kelly

### ① 핵심 발견

"종목당 리스크 0.5~2%"의 **가장 단단한 1차 근거는 터틀 원저**다: 1유닛 = 1N × 1% 자본, 스탑 2N → **유닛당 2% 리스크**, 대안 Whipsaw 스탑에서는 **0.5%**. 즉 0.5%~2%의 양 끝값이 모두 같은 원저 문서에 존재한다.

변동성 타깃팅 vs 고정분수: 47개 선물·1990~2012 비교에서 Target Volatility가 Fixed Fraction 대비 개선되었다는 결과([S] 학위논문)와, 30년·50시장에서 **전략 레벨 위험조정수익은 사실상 차이 없다**는 결과([S] 운용사 리서치)가 공존한다. **사이징 방식 선택이 샤프를 크게 바꾼다는 증거는 약하다.**

분수 Kelly(¼~½)의 **파산확률 수치를 담은 1차 출처는 확보하지 못했다([U])**. 확보한 것은 신흥시장에서 Vince의 optimal f를 분수 Kelly로 축소 적용하면 100% 투자 대비 우위가 있다는 SSRN 논문 정도다.

개인 계좌에 결정적으로 중요한 것은 사이징 공식보다 **수용한계(capacity)** 다. 한국 실증(Kim & Park 2019)에서 팩터 전략의 **손익분기 펀드규모 1.4조원, 최대이익 펀드규모 7,500억원**이다. 개인 계좌 규모는 이 임계의 1/1000 이하이므로 **가격충격 제약이 사실상 0**이다 — 이것이 개인 우위의 정량적 뒷받침이다.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 종목당 리스크 상단 | 2% (터틀 기본 스탑 2N) | [C] | https://www.tradingblox.com/originalturtles/originalturtlerules.pdf |
| 종목당 리스크 하단 | 0.5% (터틀 Whipsaw 스탑 ½N + 재진입) | [C] | 동상 |
| 리스크 예산 고정 방식 | 수량 = (자본 × 리스크%) ÷ (진입가 − 스탑가). 스탑이 넓으면 수량이 준다 | [C] | 동상(Unit 공식과 동형) |
| 방향 총노출 상한 | 롱 총 12유닛(= 12% 리스크) — 선물 기준. 현물 롱온리에는 하향 필요 | [C] | 동상 |
| 변동성 타깃팅 | 각 포지션 일간 변동성 기여를 동일하게(예: 0.10%/일) 맞추고 주기 리밸런싱 | [S] | https://www.linkedin.com/pulse/position-sizing-trend-following-comparing-volatility-parity-carlo-2ucve |
| 변동성 타깃팅의 실효 | 전략 레벨 장기 위험조정수익은 정적 사이징과 유의차 없음(2,750트레이드·50시장·30년) | [S] | https://quantica-capital.com/publications/pdf/2024Q4_QuanticaQuarterlyInsights.pdf |
| 변동성 타깃팅의 실제 효과 | 상위 25% 승리 트레이드 노출을 **중앙값 30% 축소** = 사실상 부분 이익실현 장치. 손실 트레이드 노출 변화는 중앙값 0% | [S] | 동상 |
| 분수 Kelly(¼~½) 파산확률 | — | [U] 미확인 (1차 수식·수치 출처 미확보) | — |
| 분수 Kelly 적용 실증 | MSCI 신흥시장 1988~2021: Vince optimal f + 분수 Kelly가 100% 투자 대비 일부 이동평균 전략에서 우위 | [C] | https://papers.ssrn.com/sol3/papers.cfm?abstract_id=5027918 |
| 개인 계좌의 capacity 여유(KR) | 팩터 전략 손익분기 펀드규모 **1.4조원**, 최대이익 규모 **7,500억원**(월 순익 19억) — 2000.1~2017.12 | [C] | https://www.wisdomlib.org/uploads/journals/mdpi-sust/2019-volume-11-issue-17--2071-1050-11-17-4797-.pdf (Sustainability 2019, 11, 4797) |
| 비용 반영 후 팩터 역전 | 가격충격 **전**에는 모멘텀·밸류 우수, **후**에는 수익성(profitability) 팩터가 더 우수 | [C] | 동상 |
| 실무 휴리스틱(1%/2%/6%) | Tharp 1% 리스크 + R-multiple, Elder 2%(종목)/6%(월 총손실) | [S] | https://completetradersedge.com/position-sizing-guide/ · https://vantharpinstitute.com/tools/position-sizing-calculator/ |

### ③ 반증·주의

- 터틀의 1%·2%는 **12개 이상 저상관 시장에 분산**된 포트폴리오 전제다. 5~10종목 집중 장부에 같은 숫자를 쓰면 실제 포트 리스크는 훨씬 크다(상관 1에 가까운 국내 소형주 동시보유).
- Kelly 계열은 **승률·페이오프 추정 오차에 극도로 민감**하다. 추정치가 과대하면 Kelly는 즉시 파산 경로로 간다. 수치 근거를 확보하지 못한 상태에서 ½ Kelly를 채택하는 것은 [U] 기반 결정이다.
- Kim & Park의 capacity 수치는 **팩터 리밸런싱 전략** 기준이다. 특정 소형주 집중 매매의 개별 종목 수용한계는 별도로 Q9의 충격 공식으로 계산해야 한다.

---

## 4. 국장 고유 데이터 엣지의 실증

### ① 핵심 발견

**(a) 외국인·기관 순매수**: 확보한 국내 실증은 대부분 **지수 레벨 인과관계**이지 종목 단면 예측력이 아니다. 부산대 학위논문은 "외국인 1억원 순매수 → KOSPI +0.0012p, 개인 1억원 순매수 → −0.0013p"를 보고한다([S]). **종목별 순매수의 다음날/다음주 초과수익 예측력을 심사 논문 수준에서 확인하지 못했다([U])** — 이 항목은 시스템 설계의 핵심 전제이므로, 채택 전에 **자체 백테스트로 검증**해야 한다.

**(b) 공매도 잔고·대차잔고**: 한국 공매도 실증 56편을 종합한 리뷰 논문(한국증권학회지 2024)의 결론은 "국내 공매도자는 **추세역행(contrarian) 전략**을 쓰며, 고평가 종목을 본질가격으로 되돌리는 **가격발견 기능**을 수행한다"이다. 즉 공매도 급증은 정보 신호로 읽을 근거가 있다. 미국 증거(Boehmer-Huszar-Jordan 2010, JFE)는 더 유용한 비대칭을 준다: **높은 공매도잔고 → 음의 비정상수익이나 일시적·경제적 유의성 논쟁적. 반면 거래가 활발한데 공매도잔고가 낮은 종목 → 통계·경제적으로 유의한 양의 비정상수익이고 그 크기가 더 크다.** 롱온리 시스템에는 "숏 회피"보다 "**저공매도 + 고거래 종목 선호**"가 더 쓸 만한 규칙이다.

**(c) DART 내부자·자사주**: §2 표 참조. 자사주 직접취득 공시 + 내부자 지분 증가의 **결합 조건**에서 6개월 30.56%, 1년 52.80% 초과수익.

**(d) 소외 중소형주**: 한국 실측(2025년, FnGuide 집계)에서 **KOSDAQ 상장 1,827사 중 리포트가 나온 곳은 691사(37.8%)**, KOSPI는 442사(52.1%). 시총 1위 에코프로도 해당 월 리포트 0건. 무커버리지 프리미엄은 20개국 중 15개국에서 관측(12개국 유의), 무커버리지 롱/고커버리지 숏 **월 알파 평균 0.34%**.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 외국인/기관 순매수 지수 탄력성 | 외국인 1억원 순매수 → KOSPI +0.0012p / 개인 1억원 순매수 → −0.0013p | [S] (석사논문) | https://www.dbpia.co.kr/journal/detail?nodeId=T14194114 |
| 외국인/기관 순매수의 **종목 단면** 예측력 | — | [U] 미확인 (심사 논문 미확보 → 자체 검증 필요) | — |
| 공매도 신호 해석(KR) | 국내 공매도자는 추세역행 전략 사용, 고평가 종목 가격발견 수행 (56편 종합) | [C] | https://doi.org/10.26845/KJFS.2024.12.53.6.637 · https://www.e-kjfs.org/journal/view.php?viewtype=pubreader&number=1009 |
| 공매도 규모 기준선(KR) | 유가증권시장 일평균 공매도 금액: 금융위기 前 394억원 → 코로나 後 4,622억원. 거래대금 대비 비율 1% 미만 → 4.6% | [C] | 동상 |
| 공매도 금지 이력(레짐 더미) | 1차 2008.10.01~2009.05.31 · 2차 2011.08.10~2011.11.09 · 3차 2020.03.16~2021.05.02 · 4차 2023.11.06~2025.03.30 | [C] | 동상 |
| 롱 후보 필터(US 근거) | **거래 활발 + 공매도잔고 낮음** → 통계·경제적 유의한 양의 비정상수익 (1988~2005, NYSE/AMEX/NASDAQ) | [C] | https://ideas.repec.org/a/eee/jfinec/v96y2010i1p80-97.html |
| 공매도잔고 高 회피 | 음의 비정상수익 존재하나 **일시적·경제적 유의성 논쟁적** | [C] | 동상 |
| 자사주 직접취득 + 내부자 지분 증가 | 6개월 초과수익 30.56%, 1년 52.80% | [C] | https://www.kcmi.re.kr/report/report_view?report_no=1523 |
| 자사주 공시 후 취득 완료 기한 | 직접취득·직접처분: 공시 다음날부터 **3개월** 내 완료 의무 (관측 창 설정 근거) | [C] | 동상 |
| 소외주 유니버스 정의(KR 실측) | KOSDAQ 1,827사 중 커버리지 있는 곳 691사(37.8%) / KOSPI 442사(52.1%). 2025년 리포트 KOSDAQ 5,600건 vs KOSPI 17,514건 | [S] (언론·FnGuide 집계) | https://en.sedaily.com/finance/2026/02/12/62-percent-of-kosdaq-listed-firms-receive-zero-analyst |
| 무커버리지 프리미엄(국제) | 20개국 중 15개국 양(+), 12개국 유의. 무커버리지 롱/고커버리지 숏 **월 알파 0.34%** | [C] | https://ideas.repec.org/a/eee/riibaf/v61y2022ics0275531922000538.html |
| 첫 커버리지 개시 이벤트 | 1년 이상 무커버리지 549종목, 커버리지 개시 공표일 **+4.86%** 비정상수익(긍정 커버리지가 동인) | [C] | https://onlinelibrary.wiley.com/doi/10.1111/j.1755-053X.2010.01084.x |
| 원조 neglected firm effect | 애널리스트 수 기준 저관심 기업의 초과수익은 소형주 효과와 **별개로** 존재 | [C] | https://onlinelibrary.wiley.com/doi/10.1111/j.1540-6288.1982.tb00504.x |
| 신용잔고·반대매매 실증 | — | [U] 미확인 (심사 논문 미확보. 제도 설명 [S] 블로그만 발견) | https://richmaninfo.tistory.com/entry/credit-loan-margin-call-140-collateral |

### ③ 반증·주의

- **소외주 전략의 최대 반증**: 한국 시장에서 브로커리지는 **소외주 리포트를 기관에 사전 귀띔(tipping)** 한다는 실증이 있다(1,907 firm-years, 2005~2010). 리포트 공표 전 비정상수익·순매수는 기관 쪽에 몰리고, **개인 → 국내 기관으로의 부의 이전**으로 결론난다. 즉 "커버리지 없는 종목에 커버리지가 붙는 순간"을 개인이 먹기는 어렵다. 출처: https://doi.org/10.1111/ajfs.12014
- 애널리스트 커버리지 개시는 **유동성 증가**와 **우하향 수요곡선** 효과도 포함한다 — 순수 정보효과로 해석하면 안 된다(Demiroglu & Ryngaert).
- neglected firm effect 자체가 **주가 수준(price level) 통제 후 사라진다**는 반박이 있다(Bhardwaj & Brooks 1992; Beard & Sias 1997 — 2차 인용, https://digitalcommons.odu.edu/cgi/viewcontent.cgi?article=1012&context=finance_facpubs).
- 공매도 잔고는 **금지 기간(위 4차례)에 데이터가 구조적으로 끊긴다**. 백테스트에서 이 구간을 그냥 결측 처리하면 룩어헤드·생존편향이 생긴다.
- 2026년 기준 금융당국이 **저가·부실주 대량 상장폐지**를 예고(연내 약 150사 추정)했다 — 소외 소형주 유니버스는 상장폐지 리스크가 구조적으로 높다([S], 위 서울경제).

---

## 5. 미장 데이터 엣지의 실증

### ① 핵심 발견

**내부자 매수는 미장에서 가장 수치가 단단한 엣지 중 하나**다. Cohen-Malloy-Pomorski(2012, Journal of Finance)는 Form 4 거래를 "루틴 vs 기회적"으로 분리해, **기회적 내부자만 추종하면 시총가중 월 82bp(연 9.8%), 동일가중 월 180bp(연 21.6%)**, 루틴 내부자는 사실상 0임을 보였다. 이벤트 타임으로 **6개월까지 상승 후 평탄, 반전 없음**(12개월 누적 VW 4%, EW 8%).

**PEAD·추정치 상향 모멘텀**도 스윙 보유기간과 정합적이다. Chan-Jegadeesh-Lakonishok(1996/1999, 1973~1993 전 미국주식): 과거 6개월 수익 정렬 → 이후 1년 스프레드 **15.4%p**; SUE 정렬 → **7.5%p**; 컨센서스 추정 변경 이동평균 정렬 → **9.7%p**. 셋은 서로를 흡수하지 않으며 **결합 시 개별보다 높다**.

**공매도 비율**은 §4 표 참조(저공매도+고거래 롱 필터가 더 유용).

**13F 지연**: 분기말 후 제출 시한의 1차 출처(SEC 규정 원문)를 확보하지 못했다 — **[U] 미확인**.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 기회적 내부자 매수 추종 | 시총가중 월 **82bp**(연 9.8%, t=2.15) / 동일가중 월 **180bp**(연 21.6%, t=6.07). 루틴 내부자 ≈ 0 | [C] | https://dash.harvard.edu/bitstream/handle/1/33785679/cohen,malloy,pomorski_decoding-inside-information.pdf |
| "루틴" 판정 규칙 | 같은 **달력 월**에 3년 연속 거래한 내부자 = 루틴. 나머지 = 기회적. 거래 단위 판정도 같은 결론 | [C] | 동상 |
| 기회적 매수의 증분 | 전체 내부자 거래 대비 다음 달 **+90bp**(t=4.64). 루틴 매수는 +14bp(t=0.81) | [C] | 동상 |
| 보유 기간 상한 | 이벤트 타임 수익은 **6개월까지 상승 후 평탄**, 12개월까지 반전 없음 | [C] | 동상 |
| 신호 강도 스케일링 | 한 기업에 기회적 매수가 많을수록 이후 양(+)의 수익이 커짐(군집 매수 유효). 루틴 매수는 건수와 수익 무관 | [C] | 동상 |
| Form 4 데이터 지연 | 2002년 이후 보고 기한 **2영업일**, 거래일→보고일 중앙값 **3일**(22년 표본) | [C] | 동상 |
| 내부자 매수 vs 매도 | 매수가 매도보다 정보적. 예측력은 **소형주**에 집중(Lakonishok & Lee 1975~1995) | [C] | https://doi.org/10.3386/w6656 |
| 내부자 매수 연 초과수익(성과평가 관점) | 6% 초과 / 매도는 유의하지 않음 (Jeng-Metrick-Zeckhauser 2003, 2차 인용) | [C] | https://dash.harvard.edu/bitstream/handle/1/33785679/cohen,malloy,pomorski_decoding-inside-information.pdf |
| 가격 모멘텀 스프레드 | 과거 6개월 수익 정렬 → 이후 1년 **15.4%p** (1973~1993) | [C] | https://ideas.repec.org/a/taf/ufajxx/v55y1999i6p80-90.html |
| SUE(어닝서프라이즈) 스프레드 | 이후 1년 **7.5%p** | [C] | 동상 |
| 추정치 상향 모멘텀 스프레드 | 컨센서스 추정 변경 이동평균 정렬 → 이후 1년 **9.7%p** | [C] | 동상 |
| 신호 결합 | 세 신호는 서로를 흡수하지 않음. **결합 포트폴리오가 개별보다 높은 수익** | [C] | 동상 |
| 대형주 한정 시 | 여전히 수익 발생하나 **스프레드는 축소** | [C] | 동상 |
| PEAD 정의 신호 선택 | I/B/E/S 애널리스트 예측 기반 서프라이즈가 Compustat 시계열 모델 기반보다 **드리프트가 유의하게 큼** | [C] | https://onlinelibrary.wiley.com/doi/10.1111/j.1475-679X.2006.00196.x |
| PEAD 약화 조건 | 발표 후 2영업일 내 예측을 수정하는 "반응 빠른 애널리스트"가 있는 기업은 드리프트가 유의하게 작음 | [C] | https://www.sciencedirect.com/science/article/abs/pii/S0165410108000220 |
| 저공매도 롱 필터 | 거래 활발 + 공매도잔고 낮음 → 유의한 양의 비정상수익 | [C] | https://ideas.repec.org/a/eee/jfinec/v96y2010i1p80-97.html |
| 13F 제출 지연 | — | [U] 미확인 (SEC 원문 미확인) | — |

### ③ 반증·주의

- 82bp/월은 **롱숏 스프레드(기회적 매수 − 기회적 매도)** 다. 롱온리 개인 장부는 절반만 취한다.
- Cohen 등의 루틴/기회적 분류는 **과거 3년 거래 이력**을 요구한다. 신규 상장·신규 임원은 분류 불가다.
- CJL의 모멘텀 수익은 **회전율이 높아 거래비용이 결과를 잠식**할 수 있음을 원저자들이 명시했다("practical implementation ... requires skillful management of trade execution").
- 팩터 모멘텀 논쟁: 개별주 모멘텀이 팩터 모멘텀의 부산물이라는 주장과 반박이 진행 중이다(Ehsani-Linnainmaa 2022 vs Caciki 등 2025). 개별주 모멘텀 신호를 단독 근거로 쓰면 안정성이 불확실하다. 출처: https://www.tandfonline.com/doi/full/10.1080/0015198X.2025.2562790

---

## 6. 보유 기간과 시간 손절

### ① 핵심 발견

수평선(horizon) 구조는 **세 구간이 명확히 분리**된다. (a) **1개월 이하 = 반전**(Jegadeesh 1990, Lehmann 1990) — 그래서 모멘텀 표준 설계는 formation과 holding 사이 1개월(또는 1주)을 건너뛴다. (b) **3~12개월 = 지속**(Jegadeesh-Titman 1993, 1965~1989 NYSE/AMEX에서 3·6·9·12개월 formation × 1~4분기 holding **모든 조합**에서 유의한 이익). (c) **12개월 이후 = 반전 시작** — 6개월 formation 포트폴리오는 이후 12개월에 누적 9.5%를 벌지만 **그다음 24개월에 절반 이상을 반납**한다.

Novy-Marx(2012)의 "중간 모멘텀"(12-7이 6-2보다 강함)은 후속 문헌에서 반복 인용되며 실무적으로 formation 창 선택의 근거가 된다.

**"N일 안에 진행 없으면 청산"(시간 손절)의 학술 근거는 찾지 못했다([U])**. 개념적 정당화는 Kaminski-Lo(§7)에서 온다 — 모멘텀이 없는 구간에서 포지션을 유지하는 것은 기대값을 깎는다. 그러나 **일수 임계값을 정당화하는 실증은 미확인**이다.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 진입 신호에서 직전 1개월 제외 | formation과 holding 사이 **1개월(또는 1주) skip** — 단기 반전·호가스프레드·가격압력 효과 제거 | [C] | https://www.bauer.uh.edu/rsusmel/phd/jegadeesh-titman93.pdf |
| 모멘텀 유효 구간 | formation 3·6·9·12개월 × holding 1~4분기, **전 조합 유의**(1965~1989) | [C] | 동상 |
| 보유 상한 근거 | 6개월 formation 포트: 이후 12개월 누적 **+9.5%**, 그 뒤 24개월에 절반 이상 반납. 비정상 음수 수익은 **형성일 후 약 12개월**부터 31개월까지 | [C] | 동상 |
| 어닝 발표 주변 우위 | 과거 승자는 형성일 후 **7개월간** 어닝 발표 주변에서 지속적으로 높은 수익. 이후 13개월은 역전 | [C] | 동상 |
| 중간 모멘텀 창 | t−12~t−7 성과 기반 모멘텀이 t−6~t−2 기반보다 강함(Novy-Marx 2012) | [C] (2차 인용) | https://www.sciencedirect.com/science/article/abs/pii/S1544612319300856 |
| 단기 반전 강화 변형 | 직전 1개월 수익 − 과거 12개월(t−2~t−13) 평균수익 을 반전 변수로 쓰면 표준 반전 대비 **월 +25bp** 개선 | [C] | 동상 |
| 반전 효과의 레짐 의존 | 하락장의 반전 이익이 상승장의 **약 3배** | [C] | 동상 |
| 모멘텀 1개월 gap의 실증 재확인 | 1개월 gap을 두면 팩터 노출로 설명되지 않는 성분이 유의하게 개선(US/EU/JP) | [C] | https://www.tandfonline.com/doi/full/10.1080/0015198X.2025.2562790 |
| 장기(24개월 formation, 12개월 lag) | 미국 연 **−6.11%**, 일본 −4.66%(업종조정 전) — 장기 과거 승자 회피 근거 | [C] | 동상 |
| "N일 내 미진행 시 청산" 임계 | — | [U] 미확인 (학술 근거 미발견. [S] 실무 설명만: https://pomegra.io/learn/library/track-e-trading-risk/risk-management/chapter-03-stop-losses/time-stops-explained) | — |

### ③ 반증·주의

- 위 수치는 전부 **월별 리밸런싱 단면 포트폴리오** 기준이다. 개인의 5~10종목 집중 장부에 그대로 적용되는 기대값이 아니다.
- 모멘텀 포트폴리오는 **급격한 크래시(momentum crash)** 를 겪는다 — 잔차 모멘텀 문헌의 출발점이 그 드로다운이다(위 FAJ 논문).
- "12개월 이후 반전"은 **평균 효과**이며 개별 종목에서는 3~5년 추세가 이어지기도 한다. 가치주 수개월 보유 트랙과는 규칙을 분리해야 한다.

---

## 7. 손절·트레일 규칙의 실증

### ① 핵심 발견

Kaminski & Lo(2014, *Journal of Financial Markets* 18:234-254)가 이 질문의 정본이다. 핵심 명제:

1. **랜덤워크 가정 하에서 단순 0/1 손절 규칙의 "stopping premium"은 항상 음수**다. 손절은 기대수익만 깎는다. (학계가 손절을 회의적으로 본 이유)
2. **수익률에 모멘텀(양의 자기상관)이 있으면 stopping premium은 양수이고, 그 크기는 지속성의 크기에 비례**한다.
3. **평균회귀(ρ<0)면 손절은 1차 근사에서 기대수익을 해친다.**
4. 실증: 1950~2004 미국 주식 buy-and-hold + 손절 자산 = 장기국채. 특정 손절 규칙은 **stop-out 기간 동안 월 50~100bp를 추가**했다. 선물(1993~2011)에서는 **긴 샘플링 주기(20일·60일 등)** 에서 기대수익을 올리면서 변동성을 크게 줄였다.

구조 기반 스탑 vs ATR 스탑 vs 고정 %를 **직접 비교한 심사 논문은 찾지 못했다([U])**. 터틀 원저가 ATR 기반(2N / ½N) 수치를 제공한다. **본절(breakeven) 이동의 효과에 대한 1차 근거도 확보하지 못했다([U])**.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 손절 적용 판정 원칙 | **모멘텀/레짐전환 구간에서만 손절이 기대수익을 올린다.** 평균회귀 구간에서는 손절이 기대수익을 깎는다 | [C] | https://www.smallake.kr/wp-content/uploads/2017/02/When_Do_Stop-Loss_Rules_Stop_Losses.pdf |
| 랜덤워크 하 손절 | stopping premium ≤ 0 (항상). 무위험자산 대체분만큼 리스크프리미엄을 잃음 | [C] | 동상 |
| 손절 재평가 주기 | **일간이 아니라 20일·60일(월간) 단위** 샘플링에서 양의 stopping premium이 넓은 임계값 범위에서 관측 | [C] | 동상 |
| 손절 효과 크기 | US 주식 1950~2004, stop-out 기간 동안 월 **50~100bp** 추가 | [C] | https://papers.ssrn.com/sol3/papers.cfm?abstract_id=968338 |
| 손절 부수효과 | 변동성 대폭 감소 → 샤프 개선. "고가매수/저가매도" 전략치고는 이례적 결과 | [C] | 동상 |
| ATR 스탑 기본값 | 진입가 −2N (N = 20일 ATR) = 자본 2% 리스크 | [C] | https://www.tradingblox.com/originalturtles/originalturtlerules.pdf |
| 타이트 스탑 + 재진입 | −½N(0.5% 리스크), 원 진입가 도달 시 재진입. 승률 하락·수익성 개선(원저 기술) | [C] | 동상 |
| 유닛 추가 시 스탑 처리 | 유닛 추가 시 **기존 유닛 스탑을 상향**해 총 리스크 유지. ½N 스탑 방식은 4유닛 만재에도 총 2%를 넘지 않아 스탑 이동 불필요 | [C] | 동상 |
| 구조 스탑 vs ATR 스탑 vs 고정% 비교 | — | [U] 미확인 | — |
| 본절(breakeven) 이동 효과 | — | [U] 미확인 | — |

### ③ 반증·주의

- Kaminski-Lo의 실증은 **포트폴리오(지수) 레벨 손절 오버레이**이지 개별 종목 손절이 아니다. 개별 종목으로 옮길 때 결론이 유지된다는 증거는 논문에 없다.
- 논문 자체가 "S&P 계약의 자기상관은 **시변**하며, 150일·75일 롤링 추정에서 모멘텀 구간과 평균회귀 구간이 교대"한다고 명시한다 → **손절 규칙의 유효성 자체가 레짐 의존적**이다. 레짐 판정 없이 상시 적용하면 음의 프리미엄 구간을 그대로 먹는다.
- 터틀의 "손절 후 원가 회복 시 재진입"은 **거래비용이 낮은 선물 전제**다. 국내 주식은 매도마다 0.20% 거래세가 붙어(§9) 재진입 규칙의 비용이 선물과 질적으로 다르다.

---

## 8. 트레이드 회고·귀속 프레임과 규칙 변경 주기

### ① 핵심 발견

"손실을 규칙 위반 / 규칙 오류 / 정상 분산으로 나눈다"는 프레임의 **학술 1차 출처는 찾지 못했다([U])**. Van Tharp의 R-multiple·expectancy, Elder의 2%/6% 규칙은 모두 **실무서**이며 확보한 것은 2차 소개 페이지([S])다. Brett Steenbarger의 저널링 프레임도 마찬가지로 [U]/[S]다. 원서 페이지 확인 없이 수치를 인용하면 안 된다.

반면 **"규칙 변경 주기"와 "정상 분산 판정"의 통계적 근거는 단단하다**. Bailey-Borwein-López de Prado-Zhu(2014, *Notices of the AMS*)는 시행 횟수 N과 백테스트 길이의 교환관계를 정량화했다:

- N개 독립 구성을 시도하면 **진짜 OOS 샤프가 0이어도 IS 최대 샤프의 기대값 ≈ √(2·ln N)**. N=10이면 IS 샤프 1.57이 "그냥 나온다".
- **MinBTL(년) < 2·ln[N] / E[max_N]²**. 구체적으로 **5년치 데이터면 독립 구성 45개 초과 시도 금지**, **2년치면 7개 초과 금지** — 그 이상이면 IS 샤프 1·OOS 샤프 0을 사실상 보장받는다.
- 메모리 효과가 있는 금융시계열에서는 과적합이 OOS **0이 아니라 음수**를 만든다. "과거 성과는 미래를 보장하지 않는다"는 문구는 **너무 낙관적**이라는 게 저자 결론.
- 보정 지표: PBO(Probability of Backtest Overfitting), **DSR(Deflated Sharpe Ratio)** — 시행 수 N, 시행 샤프의 분산, 표본길이, 왜도·첨도를 함께 반영. Harvey & Liu의 다중검정 임계값도 대안.

Walk-forward analysis 자체는 **[S] 실무 자료만 확보**했다.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 시행 횟수 기록 의무화 | **시도한 구성 수 N을 기록하지 않은 백테스트는 과적합 위험을 평가할 수 없다** → 평가 불가 = 채택 불가 | [C] | https://www.davidhbailey.com/dhbpapers/backtest-pseudo.pdf |
| 우연 샤프의 기대 상한 | E[max IS 샤프] ≈ √(2·ln N) (진짜 샤프 0일 때) | [C] | 동상 |
| 최소 백테스트 길이 | MinBTL(년) < 2·ln[N] / E[max_N]² | [C] | 동상 |
| 운영 규칙 A | 데이터 **5년** 보유 시 독립 구성 시도 **≤ 45개** | [C] | 동상 |
| 운영 규칙 B | 데이터 **2년** 보유 시 독립 구성 시도 **≤ 7개** | [C] | 동상 |
| 과적합의 방향 | 메모리 효과 존재 시 과적합 전략의 OOS 기대성과는 **0이 아니라 음수** | [C] | 동상 |
| 선택편향 보정 지표 | Deflated Sharpe Ratio(DSR) — N(독립시행수), 시행 샤프 분산, 표본길이 T, 왜도 γ3, 첨도 γ4 반영 | [C] | https://www.davidhbailey.com/dhbpapers/deflated-sharpe.pdf |
| 과적합 확률 지표 | PBO — 선택된 전략이 OOS에서 시행 중앙값 미달할 확률(비모수) | [C] | 동상 |
| 규칙 동결 절차 | "모델 격리(model sequestration)": 전략을 **사전 공표**하고 사전지정 기간의 실운용 결과를 공표 | [C] | https://www.davidhbailey.com/dhbtalks/battle-quants.pdf |
| 독립 시행수 산출 | 시행이 독립이 아니면 PCA 등 차원축소로 **유효 독립시행수 N**을 추정 | [C] | https://www.davidhbailey.com/dhbpapers/backtest-pseudo.pdf |
| R-multiple / expectancy | R = 초기 리스크 1단위. 시스템 평가 = 평균 R-multiple(기대값) | [S] | https://vantharpinstitute.com/tools/position-sizing-calculator/ · https://completetradersedge.com/position-sizing-guide/ |
| 종목/월 리스크 상한 실무 휴리스틱 | Elder 2%(종목) / 6%(월 누적 손실) | [S] | https://completetradersedge.com/position-sizing-guide/ |
| "규칙위반 / 규칙오류 / 정상분산" 3분류 프레임 | — | [U] 미확인 (원저 미확인) | — |
| walk-forward 창 길이 권고치 | — | [U] 미확인 (심사 근거 미확보; 실무 자료만) | https://usekeel.io/learn/walk-forward-optimization |

### ③ 반증·주의

- MinBTL은 **필요조건이지 충분조건이 아니다**(저자 명시). 백테스트가 MinBTL보다 길어도 과적합일 수 있다.
- 주간 회고에서 "이번 주 규칙을 바꾼다"를 반복하면 **N이 매주 증가**한다. 위 공식상 N이 커질수록 요구 샤프 임계가 올라가므로, **회고는 규칙 변경 장치가 아니라 실행 준수 점검 장치로 설계**하는 편이 통계적으로 안전하다.
- Tharp/Elder 수치는 실무 관행이며 **실증 검정을 통과한 임계값이 아니다**. §3의 터틀 원저(0.5%/2%)가 인용 가능한 유일한 1차 수치다.

---

## 9. 비용 현실 — 국장·미장

### ① 핵심 발견

**국장 매도 비용(2026년)은 법령으로 확정되어 있다.** 증권거래세법 시행령 제5조(탄력세율, 2025.12.31 개정): 유가증권시장 **1만분의 5(0.05%)**, 코넥스 1만분의 10, 그 외(코스닥 등) **1만분의 20(0.20%)**. 여기에 농어촌특별세법 제5조 제1항 제5호가 **증권시장 거래 증권 양도가액의 1만분의 15(0.15%)** 를 부과한다(농특세는 유가증권시장 대상).
→ **KOSPI 매도 = 0.05% + 0.15% = 0.20%. KOSDAQ 매도 = 0.20%(농특세 없음).** 왕복 1회당 최소 0.20%가 매도 시점에 확정 차감된다.

**미장은 2026년에 두 건의 큰 변화가 있다.**
(a) **SEC Section 31 수수료 = $20.60 / $1,000,000 (= 0.00206%), 2026-04-04 발효** (Release 34-104909). 매도 시에만 부과.
(b) **PDT(패턴 데이트레이더) 규칙 폐지.** SEC가 2026-04-14 FINRA 규칙변경을 승인(Release 34-105226)했고 FINRA Regulatory Notice 26-10이 **시행일 2026-06-04**를 고지했다. **$25,000 최소자기자본 요건, "5영업일 내 4회 데이트레이드" 패턴 데이트레이더 정의, day-trading buying power 규정이 전부 삭제**되고 intraday margin 기준으로 대체된다. 회원사는 2027-10-20까지 18개월 단계 적용 가능.

**시장충격**: 소액 계좌의 실질 임계는 "제곱근 법칙"으로 계산한다. I(Q) ≈ Y·σ·√(Q/V), Y는 1 근방, σ = 일간 변동성, V = 일간 거래량. 소량 구간에서는 Q에 **선형**이었다가 커지면 제곱근으로 넘어간다. 실무적 눈금: **시장 거래량의 1%를 차지하는 운용자는 변동성의 약 5%에 기여하며, 충격항의 R²는 약 2.5×10⁻³** — 즉 **참여율 1% 수준에서는 충격이 가격 불확실성에 압도된다.**

**국내 위탁수수료·해외주식 환전 스프레드의 1차 출처는 확보하지 못했다([U])** — 증권사별로 다르고 공시 위치가 분산되어 있다. 직접 확인 필요.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| KR 증권거래세(유가증권시장) | 양도가액 × **1만분의 5 = 0.05%** (탄력세율, 2025.12.31 개정) | [C] | https://law.go.kr/lsLinkCommonInfo.do?lspttninfSeq=64014&chrClsCd=010202 |
| KR 증권거래세(코스닥 등) | 양도가액 × **1만분의 20 = 0.20%** | [C] | 동상 |
| KR 증권거래세(코넥스) | 양도가액 × **1만분의 10 = 0.10%** | [C] | 동상 |
| KR 농어촌특별세 | 증권시장 거래 증권 **양도가액 × 1만분의 15 = 0.15%** (농특세법 제5조①5호) | [C] | https://casenote.kr/법령/농어촌특별세법/제5조 |
| **KR 매도 총 세부담** | **KOSPI 0.20% · KOSDAQ 0.20%** (위 두 법령의 합) | [C] (두 1차 출처의 합산) | 위 2건 |
| 손익분기 왕복 회전율 | 매도세 0.20% + 위탁수수료·슬리피지 → 왕복 1회에 최소 0.20% 이상 필요. 월 2회 왕복이면 연 ≥4.8% 세금만 | [C] (세율) + 계산 | 위 2건 |
| US SEC Section 31 수수료 | **$20.60 per $1,000,000 (0.00206%)**, 2026-04-04 발효, **매도 시에만** | [C] | https://www.sec.gov/files/rules/other/2026/34-104909.pdf · https://www.sec.gov/rules-regulations/fee-rate-advisories/2026-2 |
| US PDT 규칙 현황 | **폐지 확정.** $25,000 최소자기자본·"5영업일 4회 데이트레이드" 정의·day-trading buying power 전부 삭제 | [C] | https://www.finra.org/rules-guidance/notices/26-10 |
| PDT 폐지 시행일 | **2026-06-04** (Regulatory Notice 26-10 공표 45일 후). 회원사 단계적용 한도 2027-10-20 | [C] | 동상 |
| PDT 대체 규정 | Rule 4210(d)(2) intraday margin: "intraday margin deficit"를 IML-reducing transaction 발생일마다 산정 | [C] | https://www.sec.gov/files/rules/sro/finra/2026/34-105226.pdf |
| 유예 임계(신규) | intraday margin deficit이 **계좌 자본의 5%와 $1,000 중 작은 값** 이하이면 "상습 미충족"으로 보지 않음 | [C] | 동상 |
| 시장충격 공식 | I(Q,T) ≈ Y·σ·√(Q/V), Y ≈ O(1), σ = 일간 변동성, V = 일간 거래대금 | [C] | https://doi.org/10.1080/14697688.2019.1622768 |
| 소량 구간 보정 | Q가 작으면 충격은 **Q에 선형**, 커지면 제곱근으로 전이(crossover) | [C] | 동상 |
| 참여율 1%의 의미 | 시장 거래량의 1%를 차지 → 변동성 기여 약 5%, 충격항 R² ≈ 2.5×10⁻³ (= 충격이 가격 노이즈에 묻힘) | [C] | 동상 |
| 대안 함수형(경험) | Citigroup 미국주식 실데이터: 임시충격 지수 β = **3/5**(제곱근 β=1/2는 95% 신뢰수준에서 기각), 영구충격은 선형 α=1 | [C] | https://www.cis.upenn.edu/~mkearns/finread/costestim.pdf |
| 대형 메타오더 | 2007~2009 미국주식 메타오더: **로그 함수**가 5자리수 범위에서 제곱근보다 적합. 충격은 평균적으로 피크의 약 2/3로 완화 | [C] | https://ricerca.sns.it/retrieve/9f07ef9b-0fd2-40f1-900d-a571821f9803/Beyond%20the%20square%20root.pdf |
| 백테스트 비용 관행 | 미국주식 추세추종 연구에서 왕복 **0.5%**(수수료+슬리피지)를 차감 | [S] | https://quantpedia.com/strategies/trend-following-effect-in-stocks |
| KR 위탁수수료 실측 | — | [U] 미확인 (증권사별 상이, 1차 공시 미확보) | — |
| 해외주식 환전 스프레드 실측 | — | [U] 미확인 (증권사별 상이·우대율 상이) | — |
| KR 소형주 슬리피지 실측 | — | [U] 미확인 (국내 실측 논문 미확보) | — |

### ③ 반증·주의

- **PDT 폐지는 미장 자동 스윙 시스템의 설계 제약을 하나 없앤다.** 다만 시행일(2026-06-04) 이후에도 **개별 브로커가 18개월 유예로 구 규칙을 유지**할 수 있다 → 실제 계좌의 브로커 정책을 직접 확인해야 한다.
- Section 31 수수료율은 **FY2027 예산 확정 60일 후까지만** 유효하다(SEC 고시 명시). 매년 갱신 필요.
- 제곱근 법칙의 계수 Y는 "1 근방"으로만 알려져 있다. **국내 개별 소형주에 대한 Y 추정치는 확보하지 못했다** — 사용하려면 자체 추정이 필요하다.
- Almgren 등이 제곱근(1/2)을 기각하고 3/5를 제시한 반면 Bouchaud 계열은 제곱근을 지지하고, Zarinelli 등은 로그를 지지한다. **함수형에 대한 합의가 없다** → 시스템에 하드코딩할 때 민감도 분석 필요.
- 국장 매도세 0.20%는 **손실 매도에도 부과**된다. 손절 규칙의 실효 비용이 미장과 질적으로 다르다.

---

## 10. 개인 vs 기관의 구조적 우위 — 실증

### ① 핵심 발견

**대표님 논지("개인의 엣지는 기관이 못 들어가는 소형주·보유기간 자유·집중")를 지지하는 증거는 수용한계(capacity) 쪽에서 가장 단단하다.** Kim & Park(2019, *Sustainability* 11(17):4797)은 2000~2017 한국시장에서 가격충격 비용을 반영한 팩터 투자의 **손익분기 펀드규모를 1.4조원, 최대이익 펀드규모를 7,500억원(월 순익 19억원)** 으로 추정했다. 국민연금 국내주식 직접·위탁 투자규모(2017년 말 131조원)와 대조하면, **기관 자금은 소형주 팩터 수익을 스스로 소멸시킨다.** 개인 계좌는 이 제약이 없다.

**기관 강제 매도가 만드는 기회**는 Coval & Stafford(2007)가 정량화했다: 강제 매도 종목 −10.1% → 4~12개월 +7.74% 반등. 강제 거래가 **예측 가능**하므로 선행매매 전략은 연 15% 초과 비정상수익. 유입(inflow) 쪽도 같은 압력이 존재하며, 저자들은 가격효과가 **약 2분기 지속 후 수 분기에 걸쳐 되돌린다**고 기술한다.

**소형주 정보 우위**도 지지된다: 내부자 거래의 예측력은 소형주에 집중되고(Lakonishok & Lee), 자사주 공시 반응은 소형주에서 유의하게 크며(KCMI), 국내 KOSDAQ의 62%가 무커버리지다.

**그러나 반증이 무겁다.** Barber & Odean(2000, JF): 1991~1996 할인증권사 66,465가구 — 적극 매매 가구는 **심각한 성과 페널티**를 지불한다. Barber-Lee-Liu-Odean: 대만 전체 체결 데이터에서 **개인투자자 총손실이 연간 GDP의 2%를 초과**하며, 지속적으로 수익을 내는 데이트레이더는 **전체의 1% 미만**이다. 국내 소외주에서는 리포트 사전 귀띔으로 **개인 → 국내 기관 부의 이전**이 실증되었다.

윈도드레싱(분기말 기관 포트 화장)으로 생기는 기회에 대한 **1차 실증은 확보하지 못했다([U])**.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 개인 우위의 정량 근거(KR) | 팩터 전략 **손익분기 펀드규모 1.4조원 / 최대이익 규모 7,500억원**(2000~2017) → 그 이하 규모에만 수익 잔존 | [C] | https://www.wisdomlib.org/uploads/journals/mdpi-sust/2019-volume-11-issue-17--2071-1050-11-17-4797-.pdf |
| 비용 반영 후 우세 팩터 역전(KR) | 충격비용 전 = 모멘텀·밸류 우수 / 충격비용 후 = **수익성 팩터**가 우수 | [C] | 동상 |
| 기관 강제매도 기회 크기 | 화재매각 분기 **−10.1%**(t=−11.52), 다음 달 −1.4%, 4~12개월 **+7.74%**(t=4.43) | [C] | https://www.nber.org/system/files/working_papers/w11357/w11357.pdf |
| 기회의 지속 기간 | 가격효과는 **약 2분기 지속**, 되돌리는 데 추가 수 분기 | [C] | 동상 |
| 강제매도 판별 신호 | 자금유출 하위 10분위 펀드는 정상 펀드 대비 **매도·보유청산 확률 약 2배**. 보유 종목 수는 평균 대비 25% 적음(집중도 높음) | [C] | 동상 |
| 선행매매 수익 상한(참고) | 예상 강제매도 숏 + 예상 강제매수 롱 → 연 초과수익 15% 초과 | [C] | 동상 |
| 소형주 정보 우위(US) | 내부자 거래의 수익 예측력은 **소형주에 집중** | [C] | https://doi.org/10.3386/w6656 |
| 소형주 정보 우위(KR) | 자사주 취득 공시 후 30일 초과수익 소형주 14.50% vs 대형주 8.17%(유의차) | [C] | https://www.kcmi.re.kr/report/report_view?report_no=1525 |
| 보유기간 자유의 근거 | 모멘텀은 3~12개월 전 구간 유효하고 12개월 이후 반전 → 기관 분기 평가주기와 무관하게 창을 고를 수 있음 | [C] | https://www.bauer.uh.edu/rsusmel/phd/jegadeesh-titman93.pdf |
| **반증 1** | 적극 매매 개인 가구는 심각한 성과 페널티(66,465가구, 1991~1996) | [C] | https://faculty.haas.berkeley.edu/odean/Papers%20current%20versions/Individual_Investor_Performance_Final.pdf |
| **반증 2** | 대만 전체 체결데이터: 개인 총손실 **연 GDP의 2% 초과**. 지속 수익 데이트레이더 **1% 미만** | [C] | https://faculty.haas.berkeley.edu/odean/papers/Day%20Traders/Day%20Trading%20Skill%20110523.pdf |
| **반증 3(KR 소외주 특수)** | 브로커리지가 소외주 리포트를 기관에 사전 귀띔 → **개인 → 국내기관 부의 이전**(1,907 firm-years, 2005~2010) | [C] | https://doi.org/10.1111/ajfs.12014 |
| 윈도드레싱 기회 | — | [U] 미확인 (1차 실증 미확보) | — |

### ③ 반증·주의

- Kim & Park의 capacity는 **국민연금 규모 의사결정용**으로 추정된 값이다. "개인은 제약이 없다"를 지지하지만, **개인의 초과수익이 존재한다**를 지지하지는 않는다.
- Coval-Stafford 기회를 개인이 포착하려면 **펀드 자금흐름·보유 겹침 데이터**가 필요하다. 국내에서 동등 데이터 가용성은 **[U] 미확인**.
- 대만·미국 개인투자자 실증은 **평균**이다. 규칙 기반 자동화가 그 평균과 다른 분포를 만든다는 증거는 위 문헌 어디에도 없다 — **이는 가설이며, 자체 실적으로만 검증 가능**하다.
- 소외주 우위와 tipping 반증은 **같은 종목군에서 동시에 성립**할 수 있다. "커버리지가 붙는 순간"을 노리는 설계는 피하고, "**커버리지가 계속 없는 상태로 펀더멘털이 개선되는 종목**"을 노리는 설계가 문헌과 정합적이다.

---

## 11. 개인 자동 시스템이 흔히 실패하는 지점

### ① 핵심 발견

가장 치명적인 순서로: **(1) 과적합 → (2) 생존편향 → (3) 룩어헤드 → (4) 데이터 지연 → (5) 비용 과소 반영**.

과적합은 §8의 수치가 그대로 적용된다 — **N=7개 구성만 시도해도 2년치 데이터에서는 IS 샤프 1이 공짜로 나온다.** 그리고 금융시계열의 메모리 효과 때문에 과적합 전략의 OOS 기대값은 **0이 아니라 음수**다. 저자들의 문장: "When investment advisers do not control for backtest overfitting, good backtest performance is an indicator of negative future results."

생존편향의 교과서 사례가 문헌 안에 있다: Levy(1967)의 상대강도 규칙은 논문에서 68개 규칙 중 사후 선택된 것이었고, Jensen & Bennington(1970)이 표본 밖 기간에서 검증하자 **buy-and-hold를 이기지 못했다** — 선택편향으로 결론.

국내 구체 위험: KOSDAQ 소외주 유니버스는 **상장폐지 리스크가 구조적으로 높다**(2026년 당국이 연내 약 150사 상장폐지 예상). 상장폐지 종목을 뺀 데이터로 백테스트하면 결과가 통째로 무효다.

데이터 지연: Form 4는 거래일→보고일 중앙값 3일(2002년 이후 기한 2영업일)이다. **공시 기반 신호는 "이벤트 날짜"가 아니라 "정보 가용 날짜"로 정렬**해야 한다. 국내 공매도 잔고·기관 순매수의 실제 공표 시차는 **[U] 미확인** — 직접 확인 필요.

### ② 실행 가능한 규칙·수치

| 규칙 | 값/조건 | 근거 등급 | 출처 URL |
|---|---|---|---|
| 과적합 게이트 A | 데이터 5년 → 독립 구성 시도 ≤ 45개 / 2년 → ≤ 7개 | [C] | https://www.davidhbailey.com/dhbpapers/backtest-pseudo.pdf |
| 과적합 게이트 B | 시행 수 N을 원장에 기록. 미기록 백테스트는 채택 금지 | [C] | 동상 |
| 과적합 게이트 C | 선택된 전략의 샤프를 **DSR로 디플레이트**해 판정(N·시행분산·표본길이·왜도·첨도 반영) | [C] | https://www.davidhbailey.com/dhbpapers/deflated-sharpe.pdf |
| 과적합의 실제 피해 | 메모리 효과 존재 시 OOS 기대성과 **음수**. IS 성과가 좋을수록 OOS가 나쁜 **유의한 음의 선형관계** 관측 | [C] | https://www.davidhbailey.com/dhbtalks/battle-quants.pdf |
| 사후선택 편향 사례 | Levy(1967) 상대강도 규칙 = 68개 중 사후선택 → 표본 밖에서 buy-and-hold 미달(Jensen & Bennington 1970) | [C] | https://www.bauer.uh.edu/rsusmel/phd/jegadeesh-titman93.pdf |
| 생존편향 방지 | 상장폐지(delisted) 종목을 유니버스에 **포함**하고 기업행위(corporate action) 조정 적용 | [S] | https://quantpedia.com/strategies/trend-following-effect-in-stocks |
| 생존편향 방지(유동성) | **거래 시점 기준** 유동성 필터를 적용(사후 유동성으로 필터링 금지) + 최저가 필터로 동전주 제외 | [S] | 동상 |
| 국내 생존편향 리스크 크기 | 2026년 당국이 부실·저가주 **연내 약 150사 상장폐지** 예상 | [S] (언론) | https://en.sedaily.com/finance/2026/02/12/62-percent-of-kosdaq-listed-firms-receive-zero-analyst |
| 룩어헤드 방지(모멘텀) | formation과 holding 사이 **1개월 skip** 필수(단기 반전·호가스프레드·지연반응 제거) | [C] | https://www.bauer.uh.edu/rsusmel/phd/jegadeesh-titman93.pdf |
| 데이터 지연(US 내부자) | Form 4 보고기한 2영업일, 거래→보고 **중앙값 3일** → 정보 가용일 기준 정렬 | [C] | https://dash.harvard.edu/bitstream/handle/1/33785679/cohen,malloy,pomorski_decoding-inside-information.pdf |
| 공표 후 소멸 위험 | 알려진 이상현상은 논문 공표 시점과 맞물려 약화·소멸(Marquering 등) | [C] (2차 인용) | https://www.wisdomlib.org/uploads/journals/mdpi-sust/2019-volume-11-issue-17--2071-1050-11-17-4797-.pdf |
| 비용 과소 반영 방지 | KOSPI/KOSDAQ 매도 0.20% 세금을 **모든 매도에 무조건 차감**(손절 포함) + 충격비용 별도 | [C] | §9 법령 출처 2건 |
| 공매도 데이터 단절 | 국내 공매도 금지 4구간(2008-10~2009-05, 2011-08~2011-11, 2020-03~2021-05, 2023-11~2025-03)은 데이터 구조적 결측 | [C] | https://www.e-kjfs.org/journal/view.php?viewtype=pubreader&number=1009 |
| 국내 수급·공매도 잔고 공표 시차 | — | [U] 미확인 (KRX 공표 규정 1차 확인 필요) | — |
| walk-forward 창 길이 권고 | — | [U] 미확인 | — |

### ③ 반증·주의

- MinBTL 공식은 **시행이 독립이라는 강한 가정**을 쓴다(저자 명시: "quite conservative estimate"). 파라미터를 미세하게만 바꾼 시행들은 독립이 아니므로 유효 N은 더 작다 — PCA 등으로 추정하라는 것이 저자 권고.
- 생존편향 방지 방법론에 대한 확보 출처는 **[S] 실무 자료**다. 국내 상장폐지 이력 데이터의 가용성·품질은 별도 확인이 필요하다.
- "공표 후 소멸"은 2차 인용이며 원저(Marquering 등)를 직접 확인하지 않았다.

---

## 전체 출처 목록

### 법령·규제기관 (1차, [C])
1. 증권거래세법 시행령 제5조(탄력세율) — 국가법령정보센터 https://law.go.kr/lsLinkCommonInfo.do?lspttninfSeq=64014&chrClsCd=010202
2. 증권거래세법 시행령 — https://www.law.go.kr/법령/증권거래세법시행령
3. 농어촌특별세법 제5조(과세표준과 세율) — https://casenote.kr/법령/농어촌특별세법/제5조 (원본: https://law.go.kr/법령/농어촌특별세법/제5조)
4. SEC, Order Making Fiscal Year 2026 Annual Adjustments to Transaction Fee Rates (Release 34-104909, 2026-02-27) — https://www.sec.gov/files/rules/other/2026/34-104909.pdf
5. SEC, Section 31 Transaction Fee Rate Advisory for FY2026 — https://www.sec.gov/rules-regulations/fee-rate-advisories/2026-2
6. SEC Release 34-105226 (2026-04-14), FINRA Rule 4210 day-trading margin → intraday margin 승인 — https://www.sec.gov/files/rules/sro/finra/2026/34-105226.pdf
7. SEC Release 34-104572 (2026-01-09), 동 규칙변경 공고 — https://www.sec.gov/files/rules/sro/finra/2026/34-104572.pdf
8. FINRA Regulatory Notice 26-10 (2026-04-20), 시행일 2026-06-04 — https://www.finra.org/rules-guidance/notices/26-10
9. Federal Register 91 FR (2026-04-17) — https://www.govinfo.gov/content/pkg/FR-2026-04-17/html/2026-07485.htm

### 학술 논문 ([C])
10. Odean, T. (1998), "Are Investors Reluctant to Realize Their Losses?", *Journal of Finance* 53(5):1775-1798 — https://doi.org/10.1111/0022-1082.00072 · PDF: https://faculty.haas.berkeley.edu/odean/Papers%20current%20versions/AreInvestorsReluctant.pdf
11. Barber, B. & Odean, T. (2000), "Trading Is Hazardous to Your Wealth", *Journal of Finance* 55(2):773-806 — https://faculty.haas.berkeley.edu/odean/Papers%20current%20versions/Individual_Investor_Performance_Final.pdf
12. Barber, Lee, Liu & Odean, "The Cross-Section of Speculator Skill: Evidence from Day Trading", *JFM* 18:1-24 — https://faculty.haas.berkeley.edu/odean/papers/Day%20Traders/Day%20Trading%20Skill%20110523.pdf
13. Coval, J. & Stafford, E. (2007), "Asset Fire Sales (and Purchases) in Equity Markets", *JFE* 86(2):479-512 — https://www.nber.org/system/files/working_papers/w11357/w11357.pdf
14. Kaminski, K. & Lo, A. (2014), "When Do Stop-Loss Rules Stop Losses?", *Journal of Financial Markets* 18:234-254 — https://www.smallake.kr/wp-content/uploads/2017/02/When_Do_Stop-Loss_Rules_Stop_Losses.pdf · SSRN: https://papers.ssrn.com/sol3/papers.cfm?abstract_id=968338
15. Jegadeesh, N. & Titman, S. (1993), "Returns to Buying Winners and Selling Losers", *Journal of Finance* 48(1):65-91 — https://www.bauer.uh.edu/rsusmel/phd/jegadeesh-titman93.pdf
16. Jegadeesh, N. & Titman, S. (2001), "Profitability of Momentum Strategies" — https://doi.org/10.1111/0022-1082.00342
17. Chan, Jegadeesh & Lakonishok (1999), "The Profitability of Momentum Strategies", *FAJ* 55(6):80-90 — https://ideas.repec.org/a/taf/ufajxx/v55y1999i6p80-90.html · (1996 JF판) https://onlinelibrary.wiley.com/doi/10.1111/j.1540-6261.1996.tb05222.x
18. Cohen, Malloy & Pomorski (2012), "Decoding Inside Information", *Journal of Finance* 67:1009-1044 — https://dash.harvard.edu/bitstream/handle/1/33785679/cohen,malloy,pomorski_decoding-inside-information.pdf · NBER: https://www.nber.org/papers/w16454
19. Lakonishok, J. & Lee, I. (2001), "Are Insiders' Trades Informative?" — https://doi.org/10.3386/w6656
20. Boehmer, Huszar & Jordan (2010), "The Good News in Short Interest", *JFE* 96(1):80-97 — https://ideas.repec.org/a/eee/jfinec/v96y2010i1p80-97.html
21. Livnat & Mendenhall 계열 — Doyle 등, "Comparing PEAD for Surprises from Analyst and Time Series Forecasts" — https://onlinelibrary.wiley.com/doi/10.1111/j.1475-679X.2006.00196.x
22. Zhang, Y. (2008), "Analyst responsiveness and the post-earnings-announcement drift", *JAE* 46(1):201-215 — https://www.sciencedirect.com/science/article/abs/pii/S0165410108000220
23. Demiroglu, C. & Ryngaert, M. (2010), "The First Analyst Coverage of Neglected Stocks", *Financial Management* 39(2):555-584 — https://onlinelibrary.wiley.com/doi/10.1111/j.1755-053X.2010.01084.x
24. Arbel, A. & Strebel, P. (1982), "The Neglected and Small Firm Effects" — https://onlinelibrary.wiley.com/doi/10.1111/j.1540-6288.1982.tb00504.x
25. Cevheroğlu-Açar, Karahan & Yılmaz (2022), "Is there an analyst (un)coverage premium?" — https://ideas.repec.org/a/eee/riibaf/v61y2022ics0275531922000538.html
26. Kim, K.S., Park, Y.W. & Park, J.-W. (2013), "Analyst Tipping on Neglected Firms: Evidence from the Korean Stock Market", *AJFS* — https://doi.org/10.1111/ajfs.12014
27. Kim, J. & Park, Y.J. (2019), "Is Factor Investing Sustainable after Price Impact Costs? The Capacity of Factor Investing in Korea", *Sustainability* 11(17):4797 — https://www.wisdomlib.org/uploads/journals/mdpi-sust/2019-volume-11-issue-17--2071-1050-11-17-4797-.pdf
28. 이우백 (2024), "한국주식시장에서 공매도의 역할: 실증연구의 검토와 시사점", 한국증권학회지 53(6):637-680 — https://doi.org/10.26845/KJFS.2024.12.53.6.637 · 본문: https://www.e-kjfs.org/journal/view.php?viewtype=pubreader&number=1009
29. 자본시장연구원 (2023), "국내 상장기업의 자기주식 취득 및 처분 동기와 장기효과" — https://www.kcmi.re.kr/report/report_view?report_no=1523
30. 자본시장연구원 (2023), "자기주식 간접취득 문제점과 제도 개선방안" — https://www.kcmi.re.kr/report/report_view?report_no=1525
31. 설원식·김수정 (2005), "자기주식 취득 및 처분 공시가 주주의 부에 미치는 영향" — https://www.kci.go.kr/kciportal/landing/article.kci?arti_id=ART001156345
32. "자사주 매입과 지배구조: 한국 시장에서의 실증 증거", 한국증권학회지 54(1):41 — https://www.e-kjfs.org/journal/view.php?number=1011&viewtype=pubreader
33. "자사주 취득 공시와 내부자거래 관계 분석" — https://www.kci.go.kr/kciportal/ci/sereArticleSearch/ciSereArtiView.kci?sereArticleSearchBean.artiId=ART002854925
34. Bailey, Borwein, López de Prado & Zhu (2014), "Pseudo-Mathematics and Financial Charlatanism", *Notices of the AMS* 61(5) — https://www.davidhbailey.com/dhbpapers/backtest-pseudo.pdf · SSRN: https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2308659
35. Bailey & López de Prado, "The Deflated Sharpe Ratio", *JPM* 40(5):94 — https://www.davidhbailey.com/dhbpapers/deflated-sharpe.pdf
36. Bailey & López de Prado, "How to Spot Backtest Overfitting" (발표자료) — https://www.davidhbailey.com/dhbtalks/battle-quants.pdf
37. Almgren, Thum, Hauptmann & Li (2005), "Direct Estimation of Equity Market Impact", *Risk* 18(7) — https://www.cis.upenn.edu/~mkearns/finread/costestim.pdf
38. Bucci, Mastromatteo, Benzaquen & Bouchaud (2019), "Impact Is Not Just Volatility", *Quantitative Finance* — https://doi.org/10.1080/14697688.2019.1622768
39. Zarinelli, Treccani, Farmer & Lillo (2015), "Beyond the Square Root" — https://ricerca.sns.it/retrieve/9f07ef9b-0fd2-40f1-900d-a571821f9803/Beyond%20the%20square%20root.pdf
40. Durin, Rosenbaum & Szymanski (2023), "The two square root laws of market impact" — https://ar5iv.labs.arxiv.org/html/2311.18283
41. Gérard, X. (2025), "The Many Facets of Stock Momentum", *Financial Analysts Journal* — https://www.tandfonline.com/doi/full/10.1080/0015198X.2025.2562790
42. "Alternative reversal variable", *Finance Research Letters* — https://www.sciencedirect.com/science/article/abs/pii/S1544612319300856
43. "Application of Fractional Kelly Criterion to Enhance Profits in Emerging Markets" (SSRN) — https://papers.ssrn.com/sol3/papers.cfm?abstract_id=5027918
44. Yung, Rahman & Sun, "Do Neglected Firms Suffer from an Information Deficit?" — https://digitalcommons.odu.edu/cgi/viewcontent.cgi?article=1012&context=finance_facpubs

### 원저 매매 규칙 문서 ([C])
45. Curtis Faith 외, *The Original Turtle Trading Rules* — https://www.tradingblox.com/originalturtles/originalturtlerules.pdf · 사본: https://www.pipsologie.com/wp-content/uploads/2014/09/turtlerules.pdf · https://www.newtraderu.com/wp-content/uploads/2011/11/turtlerules.pdf
46. TurtleTrader.com 규칙 요약 — https://www.turtletrader.com/rules/

### 비심사 리서치·언론·실무 ([S])
47. Quantica Capital, *Quarterly Insights 2024Q4* (포지션 사이징 비교, 2,750트레이드/50시장/30년) — https://quantica-capital.com/publications/pdf/2024Q4_QuanticaQuarterlyInsights.pdf
48. "Position Sizing in Trend-Following: VT vs VP vs VP+P" (LinkedIn) — https://www.linkedin.com/pulse/position-sizing-trend-following-comparing-volatility-parity-carlo-2ucve
49. 스웨덴 KTH 학위논문, "Position sizing methods for a trend following CTA" — https://www.diva-portal.org/smash/get/diva2:730028/fulltext01.pdf
50. Quantpedia, "Trend-following Effect in Stocks" (24,000종목·22년, 상장폐지 포함, 왕복 0.5% 비용) — https://quantpedia.com/strategies/trend-following-effect-in-stocks
51. Seoul Economic Daily (2026-02-12), "62% of KOSDAQ-Listed Firms Receive Zero Analyst Coverage" — https://en.sedaily.com/finance/2026/02/12/62-percent-of-kosdaq-listed-firms-receive-zero-analyst
52. 투자주체별 순매수금액과 KOSPI 인과관계 (부산대 학위논문) — https://www.dbpia.co.kr/journal/detail?nodeId=T14194114
53. Van Tharp Institute, Position Sizing Calculator — https://vantharpinstitute.com/tools/position-sizing-calculator/
54. "Position Sizing: The 1% Rule" — https://completetradersedge.com/position-sizing-guide/
55. "Time Stops: Exiting When Price Stalls for Too Long" — https://pomegra.io/learn/library/track-e-trading-risk/risk-management/chapter-03-stop-losses/time-stops-explained
56. "Backtesting Pyramiding Strategies" — https://quantstrategy.io/blog/backtesting-pyramiding-strategies-does-scaling-in-actually/
57. Walk-forward optimization 설명 — https://usekeel.io/learn/walk-forward-optimization
58. 신용융자·반대매매 제도 설명 — https://richmaninfo.tistory.com/entry/credit-loan-margin-call-140-collateral
59. Impact 논문 접근 경로(Almgren 요약) — https://www.sciencedirect.com/science/article/abs/pii/S0957417425024030

---

## 미확인([U]) 항목 총괄 — 채택 전 반드시 자체 확인 필요

| # | 항목 | 왜 중요한가 | 다음 조치 |
|---|---|---|---|
| U1 | scale-in vs all-in 학술 비교 | 사다리 설계의 핵심 전제 | 자체 백테스트로 대체 검증 |
| U2 | Minervini/O'Neil 피라미딩 원저 수치 | "2~3% 상승 시 추가" 규칙의 근거 | 원서 페이지 직접 확인 |
| U3 | 분수 Kelly(¼~½) 파산확률 수치 | 사이징 상한 결정 | MacLean-Thorp-Ziemba 원저 확보 필요 |
| U4 | **외국인·기관 순매수의 종목 단면 예측력** | 시스템 신호의 핵심 축 | 자체 검증 필수(지수 레벨 증거만 존재) |
| U5 | 신용잔고·반대매매의 수익률 실증 | 국내 고유 신호 후보 | 심사 논문 재탐색 |
| U6 | 13F 제출 지연 규정 원문 | 미장 신호 룩어헤드 방지 | SEC 규정 직접 확인 |
| U7 | "N일 내 미진행 시 청산" 임계 근거 | 시간 손절 파라미터 | 자체 검증(사후선택 주의) |
| U8 | 구조 스탑 vs ATR 스탑 vs 고정% 비교 | 손절 방식 선택 | 자체 검증 |
| U9 | 본절(breakeven) 이동의 효과 | 관리 규칙 | 자체 검증 |
| U10 | "규칙위반/규칙오류/정상분산" 3분류 원저 | 회고 프레임 | Tharp·Steenbarger 원서 확인 |
| U11 | walk-forward 창 길이 권고 | 규칙 변경 주기 | 심사 근거 미발견 → §8 MinBTL로 대체 권장 |
| U12 | KR 위탁수수료·해외주식 환전 스프레드 실측 | 비용 모델 | 사용 증권사 공시 직접 확인 |
| U13 | KR 소형주 슬리피지 실측 | 비용 모델 | 자체 체결 원장으로 추정 |
| U14 | 국내 수급·공매도 잔고 공표 시차 | 룩어헤드 방지 | KRX 공표 규정 직접 확인 |
| U15 | 윈도드레싱 기회 실증 | 기관 강제거래 기회 | 1차 실증 재탐색 |
