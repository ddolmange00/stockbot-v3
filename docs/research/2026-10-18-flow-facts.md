# 매매 흐름 1–11 대비 지금 코드 — 사실 판독 (2026-10-18)

> 리드 a2 가 띄운 읽기 전용 조사 3건의 결과 원문(요지 보존). 기준 = 통합 `wk/33-tonight-base` **6a14831de**(`C:\t\6e-int`, 미빌드), 설치·가동 여부는 보지 않음. 경로는 따로 적지 않으면 그 트리 기준. 실행 계획 = `plan/FINAL-FORM.md`, 결정 = owner-decisions 10-18 05:4x.

## A. 1–3단계 — 거르개 · 셋업 · 후보 선정

**1단계 거르개**
| 규칙 | KR | US |
|---|---|---|
| 시총 | 500억 이상 (`rust/stock-strategy/src/universe.rs:64,326`) | 3억 USD 이상 (`rust/stock-strategy/src/us_universe.rs:54`) |
| 대금 | 직전 20세션 공식 거래대금 평균 10억 이상, 값 있는 세션 < 5 면 NOT_READY (`universe.rs:69-87`, `rust/stock-host/src/composition/universe_gate.rs:141-171`) | 20세션 평균 1,000만 USD, 같은 5세션 규칙 (`us_universe.rs:56-62`) |
| 지정 | 관리·투자위험·투자경고·거래정지·정리매매 제외, 투자주의·단기과열은 표시만 (`rust/stock-data/src/kr_status.rs:41-76`, `universe_gate.rs:291-307`) | 지정 원천 없음 — 통과 (`rust/stock-host/src/composition/plan.rs:59`) |
| 공시 | 90일 안 감사거절·횡령·상폐·부도·거래정지 → 신규 거부 (`rust/stock-strategy/src/disclosure.rs:19-25,160`) | 8-K 4.02·1.03·3.01 같은 방식 (`rust/stock-host/src/composition/disclosure.rs:40-49`) |
| 종류 | ETF·ETN 만 제외, 리츠·인프라·DR·외국주·투자회사는 멤버 + 기록 (`rust/stock-host/src/deploy.rs:1761-1777`) | 보통주만(워런트·유닛·우선주·채권·신탁·펀드 이름 규칙 제외, NAS·NYS·AMS) (`stockbot/markets/us/sources/nasdaq_universe.py:50,63-133`, `us_universe.rs:67,182-203`) |
| 우선주·스팩·가격 하한·상장 기간 | 규칙 없음(5세션 규칙이 사실상 상장 기간 하한) | 스팩 규칙 없음, $1 은 등급 비교 풀에만 (`derive_grade.rs:159,713`) |
- 적용 위치: 러너가 신호 **뒤** 검사(`runner.rs:11061-11131` KR, `11141-11204` US), 진입 직전 지정·공시 재확인(`plan.rs:56-59`). US 거래소·보통주 판정은 월간 판본 파일에만(`us_universe.rs:9-14`). KR 판본 = 배포 때 일봉 있는 전 종목, 매일 08:15 아침 연쇄(`scripts/ops/bin/kr-morning-chain.cmd:18-23,57`). US = 매월 1일 08:00 `US_LIQUIDITY_FLOOR@<valid_from>.json`(`us_universe_monthly.cmd:2`), 신규 상장 매일 추가.
- **잡주 거르개 없음**: D3(영업손실·756일 낙폭)는 관측 태그(`rust/stock-analysis/src/screen_inputs.rs:18`).

**2단계 셋업** — 러너가 완료 일봉마다 33쌍(셋업 × 진입 타이밍) 계산(`rust/stock-data/src/screen/setups.rs:84,207-241`, `derive.rs:24,460`).
| 계열 | 셋업 | 패키지 | 상태 |
|---|---|---|---|
| A 돌파 | A1 52주 신고가·A2 박스·A3 컵핸들/VCP/쌍바닥/플랫·A5 하이타이트플래그·A6/A7 돈치안·A8 주봉 Stage 2·A9 수렴선 | S04@1.6.2 | 배선 / A4 발굴 제외 (`policy.rs:89-98`) |
| B 리테스트 | B1 피벗·B2 저항→지지 | S04R@1.1.1 | 배선 |
| C 눌림 | C2 EMA10/21·C3 SMA50 첫 터치·C4 지지존·C5 H2 / C1 Holy Grail·C6 급등 뒤 눌림 | S03S@1.2.1 / S06@1.2.0 | 배선 |
| D 지지 | D1 박스 하단·D2 존 합류 / D3 하락추세 지지 분할 | S03S / S09@1.2.0 | 배선 |
| E 반전 | E1 스프링 / E3 투매 소진 리클레임·E4 RSI(2) | S10@1.1.1 / S09 | 배선 / E2 제외 |
| F 이벤트 | F1 에피소딕 피벗·F2 갭 후 눌림 / F3 갭다운 리클레임 | S08@1.1.1 / S07@1.1.1 | 배선 |
| 장중 모멘텀 | KRX 순위표 (KR만) | S11@1.0.0 | 배선 |
- 정민님 예시: 상승초입 **부분**(A8·C3) · 피보 0.618 **없음**(`key_levels.rs:24-25`, 스타터 사다리 59/67 % 만 `swing_ladder.rs:190-192`; 명세 "62 % 피보 기각" STRATEGY:353) · 추세선 지지 **부분**(D2 합류 근거 `setups.rs:3508-3513`) · 지지선·눌림·저항 돌파 **있음** · 모멘텀 축적 **부분**(C6·S11, 수급 연속은 기록) · FVG **없음**(차트·연구 통계 `stock-data/src/edge/events.rs:26`, `stock-analysis/src/edge.rs:1-3`).
- 한 종목 여러 셋업: 셋업마다 후보(`policy.rs:70-73`), 포지션은 종목당 하나 → 둘째는 `INSTRUMENT_HELD`·`INSTRUMENT_WORKING`·`INSTRUMENT_TAKEN` 거절(`plan.rs:115-118`). 같은 틱 순서 = 카드 등급 → 점수 → 먼저 트리거(`plan.rs:1872-1895`), `setup_priority` 순위·동시 보유 상한은 기록만(`plan.rs:157-169`).

**3단계 후보 선정**
- 거부 관문: 유니버스·지정·공시·VI·세션·계좌 대조·호가·손절폭 8 %(돌파 12 %)(`plan.rs:52-64`).
- 고르는 장치 = 플레이북 점수 하나(`rust/stock-strategy/src/playbook/score.rs:1-9`): 셋업 → 플레이북(PULL/BRK/RET/REV/EVT, `playbook/mod.rs:181-215`). 항목 = 구조·거래량·추세·상대강도·업종 열기 3행(`score.rs:344-346`)·'기간 중 공시 없음'(눌림·반전)·'오늘 촉매 공시'(S11 만, `score.rs:1030-1126`). 0.35 미만(D) 진입 없음(`plan.rs:3442`, `gate.toml:803`). 등급 단계 A 1.25·B 1.0·C 0.75·D 0.5(`score.rs:103-110`). 가중 = 사전값(`score.rs:77-80`).
- 기록만: 감액 곱수(`plan.rs:192-198`) · §3-3 후보 등급·HIDDEN_GEM(`plan.rs:5786-5789`) · 확신 6축은 Rust 에 없음(`plan.rs:209`) · §3-2a 선정 품질·수급·재무·D3 태그(`candidate_tags.rs:20-28`) · 스프레드·손익비(`plan.rs:64-66`).
- 스토리: 경로 없음(테마 검색식·급등주 확률 등급 STR-29 = 목표 명세, 테마 태그 Rust 생산자 없음 `screeners.rs:10-14`).
- 그날 후보 목록: 없음 — runtime.sqlite `candidate_record` 등록부, 미체결 TTL 5거래일(`lifecycle.sql:102`, `strategies/judge/candidate.toml:1-30`).
- 명세 어긋남: US 지정(명세 "동일" vs 코드 통과) · 셋업별 동시 보유 상한(STRATEGY:124 '2' vs :143 '기록만') · §3-2b 표가 S04 1.5.1·S11 누락(배포 기본값은 S04 1.6.2·S11).

## B. 4–7단계 — 시나리오 · 사이징 · 악재 · 본절 · TP · 불타기

- **시나리오**: 후보 = 종목 × (셋업, 타이밍) 쌍, 후보당 시나리오 하나 + 개정(Own/BrkPb/Support/Closed, `strategies/judge/scenario.toml:1-4`). V2 공장 X = 셋업 X 와 E 사이 지지 띠 중 폭 상한 안 가장 깊은 하단 × (1−b)(`lifecycle/factory/v2.rs:13-17`), 돌파 폭 상한 12 %(`v2.rs:63-67`). 사다리 = KR PB-PULL T4 프로필(S03S C2×2·C3·C4·D1·D2, S06 C6, S09 D3) 금액 1:2:2(`S03S 1.2.1 strategy.toml:223-229`, `v2.rs:1036-1043`), 그 밖 C4·D2·D3 균등 3분할(`plan.rs:120-127`), 스타터 = T2 쌍만 1R 1/3(`plan.rs:1862-1870`). **US 는 `ladder_profile_markets=["KR"]` → 1:2:2 없음.** 다리 = 1 % 안 지정가(`manage.rs:737`, `ladder.toml:119`), X 위 관통이면 즉시 체결가(l9 :111), X 아래 관통·손절 아래면 버림(l10 :103, l8 :95), 체결 뒤 시간 회수 없음. T4 진입 보류 = S03S 프로필만(toml:231-232), **WaitBetter 커널 미배선**(`wait_better.rs:19-20`). 체결 전 `setup_x_broken` → 닫힘(`entry.toml:32`), V2 는 다음 지지 개정(`scenario.toml:51`). 체결 뒤 X 종가 이탈 → 전량 EXIT_BY_AVG(`exit.toml:106/115`), H 장중 터치 보호 매도(:48).
- **사이징**: 수량 = ⌊자본 × risk_bp × 등급 단계 ÷ (10,000 × (지정가 − 손절))⌋ + ADV 1 % + 종목 30 %(`plan.rs:177-187,561`), final_mult 기록만(:192-197), 기준 50 bp(:260). 프로필 사다리 L = 4 % NAV × 단계(A 5·B 4·C 3 %)(`score.rs:26-28`, `plan.rs:3916-3918`). 알려진 점수 행 0 → 진입 거절(`score.rs:20-25`). 섹터 강도 = 점수 행(`rs_3m_vs_sector_pp` 0.045~0.055, 섹터 열기 묶음 0.20, `score.rs:329-346,734-741`), 같은 섹터 비교 없음, 섹터 한도 1,000,000 ppm 실효 없음(`plan.rs:270`). → **눌림 매집 4 % vs 즉시형 0.5 % — 정민님 4′ 와 반대**.
- **악재**: BLOCK ≤ −70, WARN ≤ −40, 90일(`disclosure.rs:156-160`), 청산 범주 6(:391-398), 동결 범주(:403,:441-443), 8-K 4.02·1.03·3.01·3.03·3.02·1.01(:297-308). 보유 중 청산 범주 → `ADVERSE_DISCLOSURE` 전량(`exit.toml:24`), block/warn → 그 lot 다리·본진입·불타기 보류(`gate.toml:475-508`) + 걸린 것 취소(`ladder.toml:200`). 부분 축소 = 사람 `HUMAN_REDUCE` 뿐(`exit.toml:166`), 저가 추가 없음, PB-PULL 점수에 '뉴스 없음' 가점(`score.rs:733`). **측정 근거**: docs/research·plan/MEA 에 "악재로 빠진 종목 매수 → 나중에 더 큰 수익" 측정 없음. 문헌 요약은 반대("정보성 하락은 반전하지 않는다", `weight-priors-literature.md:132,446`), 가장 가까운 자체 측정 = F3 갭다운 리클레임(공시 조건 없음) n 49 순 R +0.083(`RESULTS-E1prime.md:49`).
- **본절·손절 사다리**:
  | 관리 방식 | 본절 | 트레일 | 근거 |
  |---|---|---|---|
  | V4(V1 공장 판) | H1 저점 ≥ 본절, 또는 MFE ≥ 1.5R | 일봉 HL − 0.3 ATR | `stock-position/src/policies/ladder.rs:9-16,186-199` |
  | PM-PULL(PULL·REV) | MFE ≥ 1R ∧ 다리 다 참 → 평단 + 30 bp | M15 스윙 저점 → 본절 뒤 D1 EMA21 | `playbook/pm.rs:11-17,183-193` |
  | PM-BRK(BRK·BRK-PB·RET·EVT) | MFE ≥ 1R(다리 안 기다림 → 본절 아래 다리 버려짐 `ladder.toml:95`) | M15 스윙 저점 → 3R 부터 EMA10 | `pm.rs:194-204` |
  | PM-MOM | 없음 | M3 → 첫 세션 뒤 구조 저점 + M15 | `pm.rs:205-217` |
  핵심 무효화 올림: B2(피벗 − ⌈0.5 ATR⌉ − (X−H)) · R2(스프링 저점) · M2(진입봉 저가)(`pm.rs:42-51`, `levels.rs:62-75`). 존 돌파(r1, M15 종가 > 띠 상단 ∧ RVOL ≥ 1.5) → max(X, 띠 하단×(1−b)) − 쿠션(`zone_resist.toml:31`, `zone.rs:1080-1087`) — 가장 가까운 저항 띠 하나만(`manage.rs:6475-6490`). 지지 재시험 s1 = 불타기만 요청(`zone_support.toml:15`). **"반등 확인 → 지지 존 하단" 규칙 없음.** "본절 90 %" 수치 출처 없음(10-06 시뮬은 0.75R 고정 본절의 본절 청산 30–37 %).
- **TP**: 기계 부분 익절 0. `PM_TP_ZONE_REJECT` = 플레이북 lot ∧ 존 기계 시작 ∧ 띠 터치 뒤 M15 종가 < 하단×(1−b) ∧ 강도 ≥ 4.159 ∧ 종가 > 평단 → **전량**(`zone_resist.toml:63`, `manage.rs:6492-6496`, `effect.rs:1072-1087`), 관문 막히면 봉마다 재시도(`zone_tp.toml:13-35`). `HUMAN_TP` 도 전량(`take_profit.rs:7-8`). TP1 커널은 V1–V3 와 퇴역(`pm.toml:14-17`). 문서 불일치: STRATEGY:421 "⑥ 부분 손절 기본 OFF" vs STAGE-BOUNDARIES:93 "⑥ 부분 익절" — 코드 행 없음.
- **불타기**: 플레이북 lot = 트리거 하나 ∧ 손절 ≥ 평단 ∧ 3회 미만 ∧ 1주 이상 ∧ 추가 뒤 손절 < 가격(`pm.toml:100-125`); 트리거 PULL = 체결 전 10일 고가 돌파 + RVOL 1.5, BRK = M5 되찾기, MOM = 새 고가 + RVOL; **과열·구조 검사 면제**(`ladder.rs:254-276`). V4 lot = EMA20 + 3 ATR 과열 검사(`ladder.rs:224-252`). 크기 = 직전 leg × 0.5, 추가 뒤 손절 = max(현재, ⌈(새 원가 − 1R)/새 수량⌉) → 총위험 ≤ 1R(`ladder.rs:284-305`, `policies/pyramid.rs:165-187`), ADV·30 %·현금 상한(`judge/pyramid.rs:7-10,45-65`). 불타기 전 다리 회수(`ladder.toml:155-178`), 평단 이하면 추가 주문 취소(:44). US 는 플레이북 규칙 lot 만(`bar.rs:615-618`). 존 돌파 시 `SCENARIO_STRENGTHENED` + 새 E′·X′·다리(`scenario.toml:68`, `zone.rs:30-45`). **없음: 본절 근처 금지·고점 금지(플레이북 lot)·TP1 뒤.**
- **트레일**: 올리기만, PULL D1 EMA21 · BRK 3R 부터 EMA10 · MOM M3 → M15 · V4 일봉 HL − 0.3 ATR(`pm.rs:183-217`), 약한 띠 거부 → M15 스윙 저점(`zone_resist.toml:96`). 과열 조임 미구현.

## C. 데스크 · 데이터 현황 (전문 데스크 기능용)

| 기능 | UI | 데이터 | 격차 |
|---|---|---|---|
| 주문 팝업 | `ui/desk/src/lib/pages/analysis/OrderTicket.svelte`(923줄, 떠 있는 창·접기) — 지정가·시장가, TIF 당일·시가·종가, 계좌 3종, 실거래 밀어서 확정, 1억 이상·금액 모름 재확인, ADD·STOP_RAISE·TP_LINE·정정·취소(`WorkingOrders.svelte`), 플레이북 선택, 수수료·호가단위·상하한가·현금 미리보기, 차트 선 연동 | `order_preview.v1`(`surface_http/analysis/order_preview.rs:15` — 시장가 매수 최대 체결가 = 매도1호가×(1+3 %) 호가단위 내림, 상한가 이하; `HUMAN_MANUAL 1.0.0 strategy.toml:145 chase_cap_pct = 3.0`) | 수량 = 주 정수 한 칸, 금액·% 입력·슬라이더 없음, 토스 한도 칸 대기 |
| 관계·섹터 지도 | 종목분석 = `SectorPlace.svelte` 카드, 그림 = `atlas/ConstellationCanvas.svelte`(Canvas 2D, d3/force 없음, 서버 front-chain packing `atlas/graph.rs:26-32`, 시총 제곱근 크기, 상대강도 5단 색), 클릭 = 흐리게만(알파 0.14~0.35, `ConstellationCanvas.svelte:154,192,250`) | `relations.v1` 원천: `sec_nport`(펀드 보유, 지도 X) · `sampoq_sc`(US 고객·공급, 지도 점선) · `hp_tnic3`/`hp_vtnic10`(소비자 못 찾음) · `dart_business_table`(KR 고객·매입처, 리포트만) · `sec_xbrl_concentration`(US 10-K 고객 집중, 리포트만). 지도 간선 = 국장↔미장 대응 분야·동일 발행사·연계 자산·US 공급·고객·같은 섹터 ETF. 테마·KR 공급망·상관 생산자 없음. kr-relations 브랜치 Python 은 미병합, Rust 이식(`relations_kr.rs`·`segments_lake.rs`·`business_reports.py`)은 통합에 있음 | KR 공급망·테마·상관 지도 미연결 |
| 포트폴리오 | `auto/PortfolioTab.svelte` 도넛 = 원가 장부 구성(섹터 아님), NAV 곡선, 토스 일 손익(`TossAccount.svelte`) | 종목 베타(`factor.rs` `compute_market_risk`) | 업종 노출·포트 베타·상관·지수 오버레이·실시간 상대강도 없음 |
| 알림 | `Annunciator`·`CautionDrawer` = 연결·낡음·위험·조치만 | 공시 `dart_filings`·악재 폴 300초, US `company_news`, 실적일·보유 일정 `ui.runtime_holding_events.v1`, 후보·결정·`setup_events` | 관심종목 알림 없음. 거절 사유 이중 표시: `analysis/sections/BotSection.svelte` 타임라인(:117-130) + 목록(:134-146), 서버 `bot.rs:398-425` 가 no_trades 를 섞음, 목록 (후보, 결정 시각)당 1행 최대 50 |
| 수급·체결 | 일별 투자자·추정 가집계·10단계 호가(`OrderBookPanel.svelte`, 바뀐 줄 플래시) | `investor_flows.v1` 15그룹 · 장중 = KIS 추정 가집계 `HHPTJ04160200` 4–5회(외국인·기관만) · `quotes.v3` · `trade_flow.v1`(초 단위 매수·매도 주도·체결강도, 미표시) · US Reg SHO 일 공매도량 | 시간대 연속 수급·프로그램매매·대량체결·잔량 변화 추적 없음 |
| 매크로 | 테이프 7(KOSPI·KOSDAQ·야간선물·USDKRW·ES·NQ·VIX), 공포·탐욕 게이지 | ECOS 국고채 3·10년·회사채(`ecos_rates.py`), Cboe 지수 이력, CFTC COT, `reference_etfs`(QQQ + SPDR 11, 수집 전용), `sector_index_snap`(KIS 업종 장중) | 금리·ETF·업종 지수 화면 없음 |
| 옵션 체인 | 없음 | KRX K200 풋·콜 거래량·미결제 집계, Cboe P/C 아카이브(2019 종료) | 체인 공급원 없음 |
| 모바일 | ≤ 760px 하단 탭(`Tabbar.svelte`, `@media` 67개 파일), 지도 핀치 | — | 주문 창 모바일 동작 미확인 |
