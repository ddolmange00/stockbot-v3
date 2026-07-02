# S00 자료조사 ④ — 시장 레짐×전략 컨디셔닝 이론 prior (2026-07-02)

> researcher 서브에이전트(WebSearch 13회+WebFetch 2회). 학술 1차(SSRN/NBER/JF/JFE/arXiv/KCI/KCMI) +
> 실무 백테스트(등급 구분 표기). 검수: self-reviewed, no cross-model.
> **prior-first**: 아래 prior는 소프트 가중으로 즉시 배선 후보 — 하드 게이트 금지(§③)·shadow로 조정.

## ① 레짐별 전략 성과 차등 (돌파/모멘텀 vs 평균회귀)

- **F1-1. 모멘텀 수익은 시장 상태 조건부 — UP +0.93%/월 vs DOWN −0.37%/월(부호 반전).**
  Cooper, Gutierrez & Hameed(2004 JF, 미국 1929–1995).
  [SSRN](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=299927) · [원문 PDF](https://rogutierrez.net/files/States_and_Momentum.pdf)
- **F1-2. 모멘텀 크래시 = "하락장 말미의 반등(panic state)"에서 발생.** Daniel & Moskowitz(2016 JFE):
  급락 후 고변동+지수 반등 국면 — 1932년 모멘텀 −91%, 2009년 패자 십분위 +163%. 패자 베타>3·승자<0.5.
  동적 스케일링이 정적 대비 알파·샤프 ~2배.
  [NBER w20439](https://www.nber.org/system/files/working_papers/w20439/w20439.pdf) · [Booth Review](https://www.chicagobooth.edu/review/understanding-momentum-crashes)
- **F1-3. 횡보장 돌파 whipsaw·평균회귀 우위** — 실무 합의(학술 정량 미발견, practitioner-grade).
- **V3 함의(정직)**: 위는 월간 cross-sectional 연구 — V3 일중 돌파(ORB/VWAP)에는 **구조적 유추 prior**
  (방향성)로만. 일중 레짐별 승률 차등 수치 = 미확인 → **shadow 측정으로 자체 확보**.

## ② breadth / 변동성 컨디셔닝 + vol targeting

- **F2-1. Vol targeting = 학술적으로 가장 견고한 "레짐→사이징" 수치.**
  - Barroso & Santa-Clara(2015 JFE): 직전 6개월 실현변동성으로 **연 12% 상수 vol 타깃** →
    Sharpe 0.53→0.97·첨도 18.24→2.68·왜도 −2.47→−0.42(크래시 제거).
    [SSRN](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2041429)
  - Moreira & Muir(2017 JF): 직전월 실현분산 **역수 스케일** → 광범위 팩터 알파·샤프 개선.
    [NBER w22208](https://www.nber.org/system/files/working_papers/w22208/w22208.pdf) ·
    반론: [Cederburg et al. 2020 JFE](https://www.sciencedirect.com/science/article/abs/pii/S0304405X2030132X)
- **F2-2. 고VIX 국면 = 평균회귀 강화**: VIX>20에서 10일 내 66% 회귀(vs <20에서 57%)·VIX 30 돌파→회귀
  직후 매수 승률 68.3%·5일 +1.84% — **단일 실무 백테스트·OOS 미검증·그대로 이식 금지**.
  [Harbourfront](https://blog.harbourfronts.com/2018/04/29/vix-mean-reversion-volatility-spike/)
- **F2-3. breadth→단타 승률 학술 정량 = 미발견**(추세 확인 도구 실무 합의만).
- **F2-4. VKOSPI는 S&P500·VIX에 종속적으로 예측됨**(HAR·미국 변수가 KR 매크로 압도).
  [EconStor](https://www.econstor.eu/handle/10419/107142)

## ③ 섹터/테마 동조성 (KR 특수)

- **F3-1. 산업 모멘텀이 개별주 모멘텀 대부분 설명** — Moskowitz & Grinblatt(1999 JF): 주도 섹터 소속
  = 개별 셋업 양(+)의 프리미엄 학술 원형. [AQR](https://www.aqr.com/Insights/Research/Journal-Article/Do-Industries-Explain-Momentum)
- **F3-2. 한국 = 허딩 유의 시장**(미국·홍콩 기각, 한국 유의·개인 증가가 증폭·attention 종목 집중 —
  V3 테마 클러스터와 동형). [Applied Economics 2025](https://www.tandfonline.com/doi/full/10.1080/00036846.2025.2515297) ·
  [개인 20만 거래 SSRN](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4096525)
- **F3-3. 정치테마주: 당선자 테마주조차 대선 후 5거래일 CAR −9.54%·매수 94–99% 개인**(KCMI) —
  테마 동조 급등 후반부 = 음(−) 기대값 구간. [KCMI 727](https://www.kcmi.re.kr/report/report_view?report_no=727)
- **F3-4. 섹터 집중 cap**: 단일 섹터 25% 상한 = 규제/실무 관행 등급(학술 최적값 아님).
- **V3 함의**: 같은 테마 클러스터 동시 보유 = 1개 포지션×N배 레버리지(허딩 시장). prior =
  **클러스터 내 2번째부터 사이징 체감 + 섹터 노출 ~25%선 소프트 감쇠 기준점**.

## ④ KR 미시구조 컨텍스트

- **F4-1. 자석효과 KR 직접 실증(비대칭)**: 최우석·이상빈(2003, 경영학연구) — 제한가 접근 시 유의한
  자석효과·상한/하한 비대칭·상한가 경험 종목 익일 상승 지속.
  [KCI](https://www.kci.go.kr/kciportal/ci/sereArticleSearch/ciSereArtiView.kci?sereArticleSearchBean.artiId=ART000861399) ·
  대만 고빈도 원형: Cho-Russell-Tiao-Tsay(2003).
  ⚠️ **±15% 시대 실증** — ±30%+VI 체제 재실증 미발견 → prior 강도 하향.
- **F4-2. 수급 방향 = 호라이즌별 상반(중요)**:
  - 외국인 공매도 → 음(−)의 미래 수익 예측(KR 공매도 ~88% 외국인). [PBFJ 2015](https://www.sciencedirect.com/science/article/abs/pii/S0927538X15000189)
  - 외국인 net arbitrage → **월간** 양(+) 예측·기관 예측력 없음. [PBFJ 2024](https://www.sciencedirect.com/science/article/abs/pii/S0927538X24003743)
  - **반증(일간)**: transfer entropy 분석 — 일간 호라이즌 방향성 우위 없음·상호정보 ≈0.
    [arXiv 2603.20271](https://arxiv.org/pdf/2603.20271)
  - → **prior: 수급 = 스윙 sleeve(주간+) 소프트 가중만, 일중 단타 prior 0(측정 대상)**.

## ⑤ 시간대×레짐 (갭다운 반전 vs 지속) — 전부 미국 지수·KR 미확인

- SPY 갭다운 52% 일중 반전(갭업 35%)·1%+ 갭다운일 open-to-close 평균 +0.21% — 단 **월요일은 지속 경향**.
  [QuantifiedStrategies](https://www.quantifiedstrategies.com/how-often-do-overnight-gaps-get-reversed/) ·
  [SharePlanner](https://www.shareplanner.com/blog/strategies-for-trading/fading-the-gap-how-large-overnight-moves-in-spy-and-qqq-play-out-during-the-trading-day.html)
- KOSPI/KOSDAQ 개별주 갭다운 반전율 = **미확인**(가격제한폭·동시호가 구조 상이 — 직접 이식 불가).

## ⑥ V3 소프트 가중 prior 제안 표

> ⚠️ 가중 배수 자체는 문헌의 방향·크기감에서 도출한 **제안값(조정 대상 자유 파라미터)** — 문헌 직접
> 수치 아님. 근거 열 수치만 출처 확정.

| 컨텍스트 축 | 전략/행동 | 가중 prior | 근거 1줄 | 출처 등급 |
|---|---|---|---|---|
| KOSPI=BEAR(고변동 동반) | 돌파/추세 conviction | ×0.5~0.7 감쇠(0 금지) | 모멘텀 UP +0.93→DOWN −0.37%/월 부호 반전 | 학술(JF04)·일중 유추 |
| BEAR→반등 전환(panic) | 추세 conviction | 최대 감쇠 구간·평균회귀 상대 가산 | 크래시=반등 국면·패자 베타>3 | 학술(JFE16) |
| 실현변동성/VKOSPI | 사이징 전체 | risk_budget ∝ 1/실현분산(vol 타깃) | Sharpe 0.53→0.97·크래시 제거 | **학술 최강 — 1순위 배선** |
| VKOSPI 스파이크 회귀 직후 | 눌림 셋업 | ×1.1~1.2 가산 | VIX 회귀 후 승률 68.3%(실무·OOS 미검증) | 실무 |
| SIDEWAYS | 돌파 | ×0.7~0.85 감쇠·눌림 상대 가산 | whipsaw 실무 합의 | 실무 |
| breadth 확장 | 돌파 | 소폭 가산(수치 없음 — 측정 우선) | 실무 합의만 | 실무·정량 미확인 |
| 주도 섹터(RS 상위) 소속 | 셋업 전반 | ×1.1~1.3 가산 | 산업 모멘텀이 개별주 설명(JF99) | 학술 |
| 동일 테마 기보유 | 신규 사이징 | 2번째부터 체감(예 ×0.5)·섹터 ~25% 소프트 | KR 허딩 유의·테마 후반 CAR −9.54% | 학술(KR)+관행 |
| 테마 급등 후반부 | 추격 진입 | 감쇠 | 정치테마 당선자도 −9.54% | KCMI |
| 상한가 근접(+25%↑) | 보유 홀드 편향 허용·신규 추격 중립 | 자석효과 상방 가속(±15% 시대) | KR 2003·대만 2003 | 학술·**±30% 재검증 필요** |
| 외국인 수급 방향 | 스윙만 가산/감쇠·**단타 prior 0** | 월간 예측력 有·일간 ≈0(상충=호라이즌 분리) | 학술 |
| BEAR×갭다운 개장 | 갭 fade 약우위(월요일형 예외) | SPY 52% 반전·KR 미확인 | 실무(미국 지수) |

## ⑦ 하드 게이트 금지 근거 (2026-06-13 소프트 정책 정합)

1. 모든 근거 = 조건부 평균이지 결정 경계 아님(하락장 내 돌파 승리 표본 다수).
2. 레짐 라벨은 전환점에서 가장 부정확한데 전환점이 기대값 급변 구간(DM) — 오분류가 매매 중단으로 증폭.
3. 문헌 처방 자체가 연속 스케일링(on/off 아님) — 연속 조절이 샤프 2배의 원천.
4. 하드 게이트 = 해당 레짐 shadow 표본 0 → prior 조정 영구 불가. 소프트 감쇠는 전 레짐 데이터 계속 생산.
5. 전례: kospi_trend_ok 하드 게이트 영구 삭제(memory project-shadow-default-trading-20260615).

## ⑧ 미확인 정직 표기

KR 일중 레짐별 승률 차등·breadth 셋업 정량·±30%+VI 자석효과·KR 개별주 갭다운 반전율·섹터 25% 최적성·
VIX 68.3% 셋업 OOS — 전부 미확인/미검증. 제안 배수는 자유 파라미터.

**채택 권고**: vol-targeting 축 1순위 배선(학술 최강), 레짐×전략 축은 낮은 강도(감쇠 하한 ×0.5)로
시작해 shadow cohort로 조정.
