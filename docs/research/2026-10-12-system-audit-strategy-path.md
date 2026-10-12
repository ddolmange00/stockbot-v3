# 전략 경로 전체 점검: Shadow 첫 저녁 2026-10-12 (c2, 읽기 전용)

리드 46이 요청한 점검이다. "오늘 Shadow 러너 기록으로 발굴 → 시나리오 → 진입 판정 → 관리가 계약(STR-31·STRATEGY)대로 도는지 표로 대조"하고, HOT 40칸 점검을 더했다(33 운영 감사에서 나온 요청).

**근거**
- 실가동 상태를 `mode=ro`로 읽었다: `C:\stock\state\runtime.sqlite`의 candidate_record·candidate_tag·no_trade_record·decision_run·decision_tape_link·decision_tape_seal·runner_journal·execution_accounts·trial_registry.
- 그 밖의 파일: `runner_observations/2026-10-12_30296_1.arrows`, `hot_demand.v1.json`, `health/stock-{stream,runtime}.json`, `deploy/{boot,shadow_config}.json`, `logs/stack.log`(고정 문자열만).
- 코드 대조는 본선 6161b4f8 기준이다.
- 쓰기·재기동·키 실행은 하지 않았다.

**한 줄 결론**
- 유니버스·발굴·시나리오 좌표·진입 정직성은 계약대로 돈다.
- 다만 세 가지가 계약의 의도를 막는다.
  1. 장 마감 뒤 부팅에서는 발굴한 후보가 시나리오를 받지 못한다(1,691건 중 1건).
  2. HOT 40칸이 코드 알파벳순으로 배정된다. US는 WS 밖이면 판정 자체가 불가능하다.
  3. US 09-30 run이 열린 채 오늘 밤 판단을 받는다.
- 1·2·문구 버그·run 봉인은 worktree `C:\t\c2-hot`(브랜치 `c2-hot-priority`)에 코드로 준비했다. 빌드는 아직 안 했다(슬롯 대기).

## 1. 오늘의 사실

| 항목 | 값 |
|---|---|
| 배포 | rev 2: S03S 1.0.0 · S04 1.5.1 · S04R 1.0.0 · S06 · S07 · S08 · S09 · S10 1.0.1 ACTIVE, ACC RETIRED |
| 러너 | 16:31 부팅, 16:36:33~16:39:55 일봉 이력 재생 틱 29개(journal 61175–61543). 그 뒤 입력 없음 → 기록 없음 |
| 발굴 | 16:39:08(tick 30749) 한 틱에 1,691건, 전부 STRUCTURAL. KR 294 · US 1,397 |
| KR 판정일 | 2026-10-08(사건 15:30, 가용 10-09 08:15) |
| US 판정일 | 2026-10-09(사건 10-10 05:00 KST) |
| 시나리오 | 1건(003490 C5_H2_PULLBACK_T5)과 STOP_TOO_WIDE 종결 3건(003490 C2·A8·B1, 16:39:13). 나머지 1,689건은 OBSERVING |
| 진입 판정 | no_trade 1건(003490, DATA_NOT_READY, STALE). 트리거·주문·체결·lot 0 |
| 관리 | 열린 lot 0, manage_hold_record 0: 미가동 |
| 유니버스 제외 | 763건: KR BELOW_MARKET_CAP 391 · BELOW_LIQUIDITY 358 · DESIGNATED 7, US 7 |
| 결정 테이프 | 오늘 run 0개·링크 0개. 링크는 arm·trigger·no-trade 같은 scan 결정에서만 나오고, 발굴·종결은 링크가 아니다. 설계대로다 |
| HOT | 수요 KR 236 · US 1,159(전부 ENTRY_NEAR_CANDIDATE). wire 40/40, US ws 20 · rest 176 · unfed 792 |
| 런타임 | READY, new_risk_blocked = true(장 밖·시세 정지: §8 15분 규칙) |

## 2. 계약 대조표

| # | 단계 | 계약 | 관측 | 판정 |
|---|---|---|---|---|
| 1 | 유니버스(§2) | KR 시총 1,000억 · 재교정 유동성 하한 · HARD 지정 제외, 판단 불가는 NOT_READY. US $3억 · $10M | 하한 2,813,979,394(quantile_recalibrated, anchor 10-01), 판정일 10-08 기준. 제외 사유와 수치가 남는다 | **일치**. 결함 1: BELOW_MARKET_CAP 행의 detail에 유동성 하한 문구가 찍힌다 → 고침(§4 a5) |
| 2 | 발굴 시점(STR-31 §1) | detected_at = 판정 봉의 세션 끝, 가용 시각 이후에만 | KR은 10-08 봉으로 판정했다. 10-12 KR 일봉은 lake에 아직 없다(D1 세대가 매일 08:15에 쓰이며, 마지막 gen-9가 10-09 08:15). US는 10-09 봉 | **일치(PIT 정직)**. 다만 오늘 KR 후보는 하루 묵은 봉에서 나왔고, 10-13 08:15에 10-12 봉이 들어오면 SUPERSEDED/SETUP_NOT_LIVE와 새 epoch가 생긴다 |
| 3 | 발굴 규칙·쌍(STR-31 §2) | 패키지별 규칙의 쌍만, 범위 = `D1_SETUP_<SETUP>_<Tn>` | S03S: C2 EMA10·EMA21, C3, C4, C5 T5, D1, D2(121). S04: A1–A9 (A6 265, A7 136). S04R: B1 46, B2 206. S06: C1 T5, C6. S08: F1·F2 각 1. S09: D3 309, E4 T6 87. S10: E1 169. **S07 0건** | 쌍 구성 **일치**. S07 0건이 정상인지(그날 GAP_FILL 쌍이 없었는지)는 **미확인** |
| 4 | 셋업 사실 품질 | 사실이 HEALTHY가 아니면 판정하지 않는다(정직) | 02 발견(a299a93a): 창 최저 품질이 DEGRADED라 Unknown으로 건너뛴 lane이 러너 사실 품질 기준 KR 179 · US 61이다(af 정정, 1298c98e: US 498은 lake 원 품질 기준). DEGRADED는 이관 시계열 전체에 붙은 공백 표지이지 가격 의심이 아니다. 사유가 어디에도 안 남는다 | 정직성 **결함** → 관측 `SETUPS_NOT_HEALTHY` 추가(§4 a6, 02 데스크와 형식 합의). 원인은 af의 SB-32가 데이터 층에서 해결(다음 릴리스에 0, §5) |
| 5 | 시나리오 좌표(STR-31 §3) | H = X − ⌈cushion·ATR⌉ → 틱 내림. 폭 상한 8 %. 만료 = 5번째 거래일 | 003490: E 31,200 · X 30,300 · H 29,750(ATR 약 1,081–1,100, 50원 틱). 폭 4.65 %. 만료 10-19 16:39(= 결정 + 5거래일) | **일치** |
| 6 | 폭 상한 종결 | 폭 > 8 % → STRUCTURE_LOST / STOP_TOO_WIDE | 003490 C2·A8·B1 | **일치**. 시나리오가 실제로 만들어지기 시작하면 KR lake 쌍의 약 60 %가 이렇게 종결될 전망(33 감사 f6c35c70: 234건 중 141건). C3 v1.15 상한 30 %는 S03S 1.1.0부터 |
| 7 | 시나리오가 붙는 시점 | 발굴 → OBSERVING → 그 종목의 view에서 시나리오(discovery.rs "Scenarios") | 1,689건이 OBSERVING에 멈췄다. 발굴 틱 뒤 그 종목에 새 view가 없어서다(장 마감 뒤 부팅). 003490은 마침 다음 1,024 사실 묶음에 걸려 시나리오를 받았다 | 계약 위반은 아니지만 **설계 결함**: 시나리오 여부가 사실 묶음 경계에 달려 있다 → 승인안 a(§4 a1) |
| 8 | 진입 판정(STR-31 §4, STRATEGY §5) | 트리거 TF 완료봉, 데이터가 없거나 낡으면 DATA_NOT_READY | 003490: 마지막 M15가 10-08 15:30이고 사실 품질이 STALE → no_trade DATA_NOT_READY(POLICY_COUNTERFACTUAL) | **일치(정직)** |
| 9 | 진입 원천(HOT) | KR: lane = REST M1 테이프(모든 HOT 종목). US: lane = S1(WS)만, REST M1은 DEGRADED → DATA_NOT_READY(IMP-50 §11-1) | KR은 WS에서 거절돼도 판정 가능(실행 이벤트 나이도 M1 기준). US는 WS 20종목만 판정, 나머지 792종목은 공급 없음 | KR **일치**. US **계약대로지만 효과는 약 2 %** → 정민님 결정(e) |
| 10 | HOT 순위(IMP-50 §11) | rank → priority(READY 1 < OBSERVING 2) → distance_bp → FIFO → 코드 | 1,691건이 모두 같은 시각의 OBSERVING이고 거리가 없다 → 코드순: US WS = AA, AAL … ADSK | 계약대로지만 **의도 실패** → 승인안 b·c(§4 a2·a3) |
| 11 | REST 예산 | 페이서 8콜/초, M15 경계에 REST 계층 호가 | KR 196종목 × 분당 1콜 + 경계 호가 버스트. 하한을 10억·500억으로 낮추면 최대 약 446종목(+250종목, 상한 추정) | 내일 09:0x 실측 뒤 결정(d). 경계 호가 축소안을 준비(§4 a4) |
| 12 | 관리(PM·청산) | STRATEGY §5·§7, STR-31 사다리 | lot 0건 | **미가동**: 오늘은 판정할 수 없다 |
| 13 | 결정 run·trial(runner.rs "Runs and trials") | 세션마다 run, 마감 적용 뒤 평탄하면 봉인, trial 등록 | `run:US-SHADOW-1:2026-09-30`이 열려 있다(09-30 밤 정지). close_due는 오늘 세션만 보므로 오늘 밤 US 링크가 이 run에 붙는다. 10-13 05:00 뒤 봉인되며 trial 10개(ACC 1.0.0 RETIRED·S04 1.0.0 포함)가 함께 등록된다 | 주문 위험 없음, **귀속 결함**. 봉인은 될 것으로 판정(OrderingRegression 없음, 회계 등식 성립). 오늘은 그대로 두고(리드 결정) 코드 수정(§4 a7) |
| 14 | 자본 순서(STR-31 §5) | setup_priority rank(S1 등급 우선), 배포 때 고정 | 표는 고정돼 있다. 진입이 없어 미가동 | HOT 순위에는 안 쓰였다 → c |
| 15 | C3 통합 전제 | 재버전은 열린 후보·lot이 0일 때(packages.rs) | S03S 1.0.0 열린 후보 225건(KR 31 · US 194) | step o 인계는 handover/supersede로 한다(리드 확인) |

## 3. HOT 40칸 답(리드 ①②③)

- **①** 거절된 KR 후보는 REST M1 테이프로 15분봉과 실행 이벤트 나이를 갖는다(판정 가능). 수량 산정용 호가는 첫 트리거 때 REST 경계 호가뿐이고, PENDING_ENTRY(rank 3)로 올라가 WS나 pending_book 10초 폴을 받은 뒤 재트리거한다. US는 판정 불가(DATA_NOT_READY, 정직).
  - stack.log WARN 문구("its intraday facts stay not ready")는 KR에는 과장이다. 공급 여부는 health `tiers.unfed`로 봐야 한다.
- **②** 순위에 자본 순서는 없었다. 거리는 SCENARIO_READY에만 있었다.
- **③** 10억·500억: 오늘 제외 행 기준으로 신호 +297, 종목 +250(상한). KR 열린 후보 종목 196 → 최대 약 446.

## 4. 코드 준비(worktree `C:\t\c2-hot`, 6161b4f8 위, 미빌드·미커밋)

- **a1. 시나리오 follow-up**(runner.rs "Scenario follow-up"): 발굴 틱에 OBSERVING이 된 종목은 다음 결정 틱에 공통 진실 view를 받는다. 이 view는 discovery planner에만 가고, scan 진입 단계와 관리에는 안 간다. 부팅 첫 결정 틱은 모든 OBSERVING 종목에 같은 것을 준다. 커밋이 거부되면 다시 빚진다. `TickReport::followup_views`.
- **a2. OBSERVING 거리**(hot_set.rs "Band and capital order"): 판정일이 공시한 셋업 E(`<id>__entry`) 대비, 최신 trigger_tf 종가(없으면 D1 종가)로 계산한다. runner가 view를 관찰할 때 종목별 ATR과 셋업 선을 캐시한다(`discovery::view_hints`).
- **a3. 순위 키**: hot_demand.v1에 선택 필드 `band`(1 ATR 이내 0, 밖 1)와 `setup_rank`(`plan::rank_of`, 플래너와 같은 함수)를 더한다.
  - urgency = tier(56–63) | band(48–55) | rank(32–47) | distance(0–31).
  - 두 필드가 없는 문서는 기존 순서와 같다.
  - 시험: 같은 시각 1,000건을 40 wire 할당기에 넣으면 허용 20종목이 코드순 앞이 아니라 (band, rank, distance) 상위다.
- **a4. 경계 호가**(d 준비): `TapeTarget::book_due`. OBSERVING만으로 묶인 종목은 M15 경계 호가를 건너뛴다(트리거가 없으니 그 호가로 수량을 산정할 일이 없다). REST 폴링 순서는 이미 할당기 urgency 순이라 a3로 함께 바뀐다. rest-rate 상향은 키 공유 실측 뒤에 한다.
- **a5.** 시총 제외 detail은 자기 하한(§2 market-cap line)만 말한다. 시험에 반영했다.
- **a6. 관측 `SETUPS_NOT_HEALTHY`**(KINDS 17번째):
  - code = 사실 품질, session = 판정일.
  - detail = `STRUCTURE.SETUPS <q> as of <day>: worst bar <date> <q> (<route> r<rev>); <k>/<n> window bars below HEALTHY`.
  - 02(5b)가 데스크 `runner_gate.not_judged`를 같은 문자열로 맞췄다(C:\t\deskgate 4d641bb7). 문자열과 형식은 고정이다.
- **a7. 지난 run 봉인**(runner.rs "A run left open"): 부팅 채택 때 run 세션이 오늘이 아니고, 끝났고, 그 마감이 적용되지 않았으면 overdue로 표시한다. 첫 틱 맨 앞(⓪)에서 평탄하면 봉인해, 그 틱의 링크가 새 run을 열게 한다.
  - 시험 1: 09-22 run → 10-05 부팅 → 첫 틱 봉인 → 09:00 `run:…:2026-10-05`.
  - 시험 2: 같은 날 재기동은 봉인하지 않는다(회귀 방지).

## 5. 셋업 사실 품질(02 발견 ②): af가 데이터 층에서 해결, 러너 변경 없음

af(22)가 SB-32(wk/af-sb31 d366af18, SB-31과 한 슬롯, 컴파일 대기)에서 `TURNOVER_ABSENT_DAILY`에 이관 차트 시계열 원천을 더했다.
- 대상 원천: KR krx_daily_history · krx_kis_fallback_daily_history · kis_daily@membership=*_daily_history · kis_daily_history, US kis_us_daily_history.
- 결과: lake_daily의 행 → 사실 품질에서 가격·거래량은 HEALTHY, 거래대금 기반은 계속 '모름'으로 둔다.
- BREAKOUT·SETUPS·ATR(+avgvol·zones)이 함께 풀리는 것을 derive.rs 골든으로 고정했다(2a1f4164).
- 러너 사실 품질 기준 레인 수: KR 179 → 0, US 61 → 0(02의 US 498은 lake 원 품질 기준이고, yfinance 473종목은 F2로 이미 HEALTHY).

그래서 러너 쪽 '판정에 쓴 필드의 품질' 설계(봉 품질 근거 축·쌍별 거래량 플래그)는 하지 않는다. a6 관측은 남은 원인(가격 의심 등)으로 건너뛰는 lane을 계속 드러내는 정직성 장치로 유지한다.

## 6. 남은 확인

- S07 0건이 정상인지: lake `STRUCTURE.SETUPS`의 10-08·10-09 GAP_FILL 쌍 수와 대조.
- 오늘 밤 22:30 US: WS 20종목에서 시나리오·no_trade가 나오는지, REST 176종목이 DEGRADED view로 시나리오를 받는지(위 ②의 자기 교정 여부).
- 10-13 08:15 KR 10-12 봉 유입 뒤 SUPERSEDED·새 epoch, 09:0x health tiers·tape.last_cycle_ms.
- c2-hot 빌드·시험(슬롯 필요). 기존 boot_discovery 시험 두 개는 '발굴 다음 틱에도 OBSERVING'을 전제로 하므로 a1에 맞춰 고쳐야 한다(실행 결과를 보고 확정).
