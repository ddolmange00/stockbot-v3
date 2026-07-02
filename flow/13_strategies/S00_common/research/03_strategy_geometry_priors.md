# S00 자료조사 ③ — 전략별 진입 기하 이론 prior (2026-07-02)

> researcher 서브에이전트. SSRN 4729284 **원문 PDF 직접 추출** + WebSearch/WebFetch 12건 + V3 실코드
> 대조(watcher.py·intraday_signals.py). 표기 규율: 1차(논문 원문)＞2차(대규모 실측)＞3차(실무 관행)·
> 미확인 명시. 검수: self-reviewed, no cross-model.
> **prior-first**: 1차 근거 항목은 즉시 배선 후보, 2차 수치는 낮은 강도 prior(shadow 조정 대상).
> 실자본 반영만 shadow 성과 후.

## 코드 baseline (실측)
- `watcher.py:64-67` — `chase_cap_pct=3.0`(V2 유래)·`wait_buffer_pct=0.5`·`reclaim_chase_cap_pct=1.5`
  (V2 출처 없음·defer 명시)·`pullback_band_pct=1.0`(동일)
- `watcher.py:37-47` — 9 playbook → 3 archetype(BREAKOUT/RECLAIM/PULLBACK)
- `intraday_signals.py:61-66` — **V3 ORB = 15분 레인지(09:00–09:15 KST)**·vol_surge 2.0×·턴오버 50억

## 1. ORB (INTRADAY_ORB) — 1차 근거 최강 축

**Zarattini·Barbon·Aziz 2024 (SSRN 4729284, 원문 직접 추출)**:
- 유니버스: 시가>$5·14일 평균 거래량≥100만주·ATR>$0.50 → **첫 5분 RVOL≥100%** 상위 20종목("Stocks in Play")
- 진입: 첫 5분봉 방향으로 **레인지 고/저가에 stop order**(봉확인 없음)·도지 오프닝 스킵
- 손절: **진입가 − 0.10×14일 ATR**(레인지 반대편 아님)·목표가 없음·**EOD 청산**(추세 끝까지)
- 사이징: 손절 시 -1% fixed-R·레버리지 캡 4×·수수료 반영
- 성과(2016–2023 net): 총 1,637%·IRR 41.6%·**Sharpe 2.81**·hit 48.4%·alpha 35.8%/년·beta≈0
- **레인지 길이(Table 3): 5분 Sharpe 2.81 ≫ 15분 1.43 ≫ 60분 0.40 ≫ 30분 0.21**
- RVOL-PnL 단조: RVOL<100% 평균 **-0.02R** → ≥100% **+0.08R** → 30×+ 계속 증가(Fig.4)
- 선행(SSRN 4416622, QQQ): 연 alpha 33%(net)
- 2차 보강: ORBsetups 118만 트레이드 — 승률 5분 53.78% > 15분 50.97% > 30분 49.38%

| 파라미터 | 이론 prior | 근거 | 출처 |
|---|---|---|---|
| 레인지 길이 | **5분**(현행 15분) | 5분이 15분 대비 Sharpe 2배·hit +3.7%p | SSRN 4729284 Table 3 |
| 진입 방식 | 레인지 끝 stop order 즉시(봉확인 불필요) | 논문 규칙·확인 대기 근거 없음 | 동 §4 |
| 볼륨 필터 | 첫 레인지 RVOL≥1.0 + 상위 랭킹 | RVOL<1=-0.02R vs ≥1=+0.08R | 동 Fig.4 |
| 손절 | 0.10×14일 ATR(레인지 반대편 아님) | 타이트 스톱+런너 구조 | 동 §4 |
| 청산 | 목표가 없음·EOD(or 10R 캡) | 목표가 도입이 유해 | SSRN 4416622 |

**V3 대조**: ORB 15분·vol_surge 2.0×는 논문 대비 보수적. **제안 = 5분 변형을 shadow 병행 측정**
(KR 09:00 동시호가 직후 5분 노이즈는 한국 미검증 — 이식의 핵심 검증 포인트). chase 3%는 stop-order
진입이면 실질 무관(돌파가 체결).

## 2. VWAP 리클레임 — 근거 2~3차뿐 (정직 표기)

- 기관 벤치마크 논리(평균 참여자 손익분기선 → 리클레임=심리 반전)는 실무 통설.
- 실무 백테스트 주장(**미검증 2차**): 리클레임 승률 67%(journali.io)·"-1.5% 확장 후 볼륨 동반 리클레임"
  롱 78.9%(snappchart)·확인 규칙=리클레임 봉 **종가 확정+볼륨 ≥2×** — 표본 미공개, 신뢰 낮음.

| 파라미터 | prior | 근거 |
|---|---|---|
| 리클레임 확인 | 종가 1봉 VWAP 위 확정+볼륨 동반 | 틱 관통=노이즈(2차 수렴) |
| chase 캡 | **1.5% 유지** | 반박·지지 통계 모두 부재 — defer-to-shadow가 정직 |
| 선행 조건 | VWAP 하방 확장(≥1.5%) 후 리클레임 우위 | snappchart(미검증) |

**V3 대조**: 1.5% 유지. 봉확인(1봉 유지) 게이트는 V3에 없음 → shadow 측정 후보.

## 3. 눌림목 (PULLBACK 계열)

- **limit vs stop 진입(1차 — Handa & Schwartz 1996 JF)**: limit=스프레드 프리미엄 수취, 대신
  역선택(정보성 하락에 물림)+기회비용(반등 미체결). 일시적 변동성 환경에서 limit 우위 →
  "지지 터치=resting limit"의 학술 등가물. V3 현행 구조(resting-limit)와 정합.
- Bulkowski: 고볼륨 상방 돌파의 **74%가 throwback**(레벨 회귀) — 눌림 재진입 기회는 흔함.
- 되돌림 깊이(38.2/50/61.8%)별 승률 1차 통계 = **미확인**(2차만). → 고정 % 대신 **구조 지지(zone)
  우선**이 옳음(현 `_support_zone_override` 방향 맞음).
- anti-martingale = V3 내부 설계 원칙(외부 수치 날조 안 함).

| 파라미터 | prior | 근거 |
|---|---|---|
| 진입 방식 | 지지 zone resting-limit 기본(현행) | Handa-Schwartz 1996 |
| 되돌림 깊이 | 구조 지지(zone) 우선·고정 % 아님 | 피보 깊이별 1차 근거 없음 |
| band 폭 | **1% 유지**(zone 있으면 zone 우선) | 반박·지지 통계 부재 |

## 4. 돌파 chase 한계

- **IBD/O'Neil 5% 룰**(실무 표준): 피벗 +5% 초과 추격 금지. buy zone = 피벗~+5%.
- Bulkowski throwback 74% → 확장 진입은 높은 확률로 레벨 회귀를 견뎌야 함(기하 논리).
- retest 대기 vs 즉시 진입의 정량 EV 비교 = **미확인**. "X% 초과 시 EV 붕괴 지점" 직접 연구 = **미발견**.

| 파라미터 | prior | 근거 |
|---|---|---|
| chase 캡(스윙) | ≤5%·**V3 3% 유지**(안전측) | IBD 5% 룰 |
| chase 캡(장기 개선) | 고정 % → **ATR 비례**(예 0.5–1.0×당일 ATR%) | 고정%는 저변동 과관대·고변동 과긴축(기하 논리·직접 통계 미확인) |
| 확장 시 처리 | 레벨 회귀 limit 큐(현행 QUEUE 방향) | throwback 74% |

## 5. 갭 되돌림/지속 (EVENT_GAP_FILL / EVENT_CONTINUATION)

- 갭 크기별 fill 확률(NQ 2015–2025, 2,791일·2차): 0.15% 갭→**92% 당일 fill**·0.35%→69%·
  대형+고변동+전일범위 밖→**21%**(fade 함정). 최대 결정변수 = **ATR 대비 갭 크기**.
- 대형 갭+뉴스 촉매+고RVOL = continuation 우위(Zarattini stocks-in-play와 동일 대상, 1차 전용 가능).
- 반증(적대 교차): MNQ 연구(arXiv 2605.04004) — 지수 스캘프 갭 fade 견고하지 않음.
- **한국 1차(Finance Research Letters 2023, KOSPI200 2008–2022)**: 야간 과잉반응 → **주간 세션 반전
  (daytime reversal)** 실증 — KR 대형주 갭 fade prior에 통계 지지.
  [S1544612323001526](https://www.sciencedirect.com/science/article/abs/pii/S1544612323001526)

| 파라미터 | prior | 근거 |
|---|---|---|
| fade 대상 | 소형 갭(<0.3×ATR급)·무촉매 | fill 확률 단조(92→69→21%) |
| continuation 대상 | 대형 갭+뉴스 촉매+RVOL≥1 | 정보성 갭 지속(1차) |
| KR 보정 | 대형주 야간갭 = 주간 반전 편향 | KOSPI200 실증(1차) |
| 갭 분류 단위 | % 아닌 **ATR 배수** | fill 확률 최대 설명변수 |

⚠️ fill 수치는 미 지수선물 기준 — KR 개별주 직접 이식 금지, shadow 측정 항목.

## 6. 시간대 효과 (KR)

- U-shape(개장·마감 고변동) 이론 1차 = Admati-Pfleiderer(1988)·실증 다수 — 시장 일반 성립.
- KR: 정규장 09:00–15:30 연속(점심 휴장 2000-05 폐지)·마감 동시호가 15:20–15:30(V3 코드와 일치).
- **KOSPI 분봉 U-shape 직접 실증 = 미발견**(KR 학술 DB 미조회) → V3 자체 분봉으로 직접 측정 권장.
- KR 고유: 동시호가(08:30–09:00)·VI·±30% → 개장 5분 노이즈 구조가 미국과 다를 수 있음(ORB 5분
  이식의 핵심 검증 포인트). KOSPI200 daytime reversal은 "개장 방향 추종=대형주 불리" 시사.

## 7. 종합 판정 — 현 V3 상수 대조

| 상수 | 판정 | 근거 |
|---|---|---|
| `chase_cap_pct=3.0` | **유지** | IBD 5% 안쪽(안전측)·장기 개선=ATR 비례 정규화 |
| `reclaim_chase_cap_pct=1.5` | **유지** | 반박 없음·지지 약함 — shadow 조정 등록 |
| `pullback_band_pct=1.0` | **유지** | 1차 통계 부재·zone-override 구조가 이미 옳은 방향 |
| ORB 레인지 15분 | **수정 검토 1순위** | 유일한 1차 직접 반박(5분 Sharpe 2.81 vs 1.43) — KR 개장 노이즈 미검증 → 5분 변형 shadow 병행 측정 |
| (신규) ORB 손절 기하 | 0.10×14d ATR 변형 측정 | 논문 채택 규칙 — 레인지 반대편과 비교 실험 |

## 8. 미확인 정직 표기
"X% 초과 EV 붕괴 지점" 직접 연구 미발견 · VWAP 승률(67%/78.9%)=미검증 2차 · 되돌림 깊이별 1차 통계
미확인 · KOSPI 분봉 U-shape 미발견 · Zarattini 2023 건당 통계 원문 미추출(페이월) · 갭 fill의 KR
개별주 전이성 미검증.

## Sources
[SSRN 4729284](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4729284)(원문 추출) ·
[SSRN 4416622](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4416622) ·
[QuantConnect ORB 재현](https://www.quantconnect.com/research/18444/opening-range-breakout-for-stocks-in-play/) ·
[ORBsetups 실측](https://orbsetups.com/research/5-minute-vs-15-minute-vs-30-minute-opening-range-which-timeframe-has-the-best-win-rate/) ·
[Handa & Schwartz 1996](https://onlinelibrary.wiley.com/doi/10.1111/j.1540-6261.1996.tb05228.x) ·
[Bulkowski Throwbacks](https://thepatternsite.com/throwbacks.html) ·
[IBD 5% 룰](https://www.scribd.com/document/191223387/IBD-Sell-Buy-Rules2-7) ·
[tradingstats NQ 갭](https://tradingstats.net/gap-fill-strategy/) · [arXiv MNQ 반증](https://arxiv.org/pdf/2605.04004) ·
[KOSPI200 daytime reversal](https://www.sciencedirect.com/science/article/abs/pii/S1544612323001526) ·
[KR VI 실증 MDPI](https://www.mdpi.com/1911-8074/15/3/105) · VWAP 2차: snappchart·journali.io·quantifiedstrategies(전부 미검증 표기)
