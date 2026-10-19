# R2 — 설계된 매매 파이프라인 (문서 기준, 단계별)

- 원천: 릴리스 worktree `C:\t\33-int` HEAD `ada257c59`(2026-10-13). 읽은 문서 = `STRATEGY.md` 전문 · `ARCHITECTURE.md` 전문 · `PLAN.md` 전문 · `plan/STR.md` 전문 · `plan/LIVE.md` 전문 · `plan/MEA.md`(항목 + L2/L3/no-trade/holdout 절) · `plan/DAT.md`(항목 DAT-10~14·17·23·26·27·29 + 검수 반영 §1~6) · `plan/S8.md`(A~H) · `plan/OPS.md`(OPS-7·15~17 항목) · `plan/UI.md`(§2·§3·§5.2·§5.3만) · `plan/impl/README.md`·`IMP-40` 전문 · `IMP-50`(§8~19) · `IMP-70`(§9·§15) · `IMP-80`(§1~9) · `strategy-conformance.md`(집계·§5-1·§5-2·§5-3/§6·§8·결정 대기) · `STR-32-playbooks.md`(§0·§0-1~0-3·§1·§1-1·§2~5만, 상세는 다른 에이전트) · `docs/research/2026-10-05-owner-decisions.md`(10-12~10-13 절).
- 태그: `[정본]` = STRATEGY.md 본문 그대로 · `[결정 10-13, 정본 미반영]` = 릴리스에 들어 있는 정민님 결정(owner-decisions 문서·STR-32, 커밋 7a4711119 포함)이 STRATEGY.md 본문보다 새로운데 본문은 아직 안 고침 · `[릴리스 밖]` = 본선에는 있으나 ada257c59 에 없음(1259a1cf6 확인) · `[목표]` = 문서가 미구현 목표로 표기 · `[코드]` = 문서가 현행 코드라고 적은 것(이 조사에서 코드 대조는 하지 않음).
- 권위 순서(문서 자체 규정, `plan/impl/README.md` 머리): STRATEGY > ARCHITECTURE > PLAN > plan/*.md > impl. 단 정민님 결정이 나중이면 STRATEGY 본문이 낡은 것이다(STRATEGY 머리 "개정은 `DEVELOPMENT.md` §4 경로로만").

---

## 1. 데이터 수집 (원천·주기·가용시각·PIT)

- 목적: 활성 패키지 required capability 결손 0 + 공통 truth 결손 0(PLAN BP-2, ARCH §9-1 조건 6). "모든 연구 데이터 100%"가 아님.
- 입력/원천(STRATEGY §9 표·DAT-17 배정): REQUIRED = KR/US 일봉(완료 세션, COLD→WARM) · 유니버스·유동성 바닥(일 1회) · 섹터 마스터·RS·팩터·시장폭·레짐 · KIS 분봉·호가·US KIS 시세(HOT만) · 마켓 클락·비용 모델. CONFIRMATORY(가중 0) = KR 수급(`investor_flows`, DAT-29)·공매도·신용·DART 재무/Piotroski·US SEC facts·Form 4·FINRA·Finnhub. RISK_ONLY = DART 공시 화이트리스트(WARM 스캔 + HOT 보유 300초 폴)·종목 상태(`kr_status`). EVENT 계기 = 실적 캘린더·매크로·SEC 8-K. CONTEXT_ONLY = 뉴스·ECOS·관세청·FRED·Bigdata·Alpaca. OFF = 옵션·short flow(U13).
- 주기/시각 [정본 §12 · DAT-23]: KR D1 = KRX Open API 공개 S+1 07:30~08:15 → 08:15 아침 연쇄(`kr-morning-chain`: 일봉 적재 → 셋업 사실 → 검색식 입력 → 시장 폭 → 분석 유니버스 → core 스크린), 늦으면 09:20 재시도. US D1 = 07:15 KST 잠정(시간외 진행 중 누적, S+2 에 거의 전 종목 정정) → `STOCK Ingest D1 US final` 20:20 KST(ET 07:20) 확정 재수집 → screen_inputs 20:45 · setup_facts 20:50 · core_screen 20:55. 서머타임은 `scripts/ops/us_task_clock.py` 가 ET 고정으로 옮김. DART DS005 19:40(`--dividend-filings`), 예탁원 20:00, kr_flow 20:30, kr_short 20:50(DAT-27). 장중: `stock-stream` WS 체결+호가(HOT만), REST M1 매분, REST 호가 M15 경계마다, VI `inquire-price` 10초 폴(STR-25), 지도 스윕은 표시 전용(ARCH §2-b, 러너 미사용).
- PIT 규칙: 봉 = `pit_cutoff`(완료봉) · 이벤트성 원천만 `available_at` · `Pit4` 불변식 occurred ≤ available ≤ ingested ≤ decision(DAT-11, 10 A 완료) · DART 시각 없는 당일 공시 = 다음 세션부터(00:00 stamp 금지) · SEC `acceptance` = available_at · 재무 = 공개일 < 판정 세션, 정정 = 새 행(덮어쓰기 없음), 고르는 규칙 = as-of 까지 가장 새 사업연도·그 안 가장 늦은 접수, `dart`/`dartmulti` 칸별 합침, 연결 우선(DAT-11 10-07 실측) · D1 정정 = 같은 원천 다른 값이면 `revision+1`, 다른 원천 다른 값 = 거부(자동 winner 금지) · NO_TRADE ≠ MISSING(계보 표지 `bar-status:D1:<date>:NO_TRADE|MISSING`) · 마감 전 거래일 거부(KR 15:30 · US 16:00 ET, 실제는 달력의 조기폐장 반영 — DAT §검수 3) · 호가 신선도 기준 = WS 는 `occurred_at`, REST 스냅샷은 `available_at`(정민님 10-08, IMP-50 §11-1).
- 저장 계약(ARCH §6 · S8 E): Parquet ZSTD, D1 월 파티션·W1 연·intraday 일+16버킷, 원자 커밋(temp→fsync→checksum→rename), committed generation 만 읽기, 대량 JSON 신규 write 0, Python = one-shot job(raw→normalize→Arrow→Parquet→manifest→exit, 판단 권한 0). 기업행위 4층 분리(raw event / adjustment factor / strategy price policy / account mutation, DAT-13·IMP-50 §14).
- KR vs US: US D1 원천 = KIS `HHDFS76240000`(원가) — ARCH §4 표의 "yfinance" 는 낡음. US 과거 깊이 = 135종목 2022-08~ + KIS 명부 ≈6,100 2024-08~, Tiingo 무료 한도로 2010~ 일부(DAT-17), US 생존편향 없는 유니버스는 무료로 불가. US REST M1 = DEGRADED(비통합 거래량) → US 판단은 WS 20종목만(STR-32 F9).
- 공백/TODO: DAT-14(완결성 리포트를 활성 패키지 필수 입력 × 시장 × 세션으로 재정의 필요) · DAT-10(stale 임계 실분포 보정) · DAT-12(US spread/RVOL 생산자) · DAT-13(배당 DART 과거 이력·예탁원 잘림) · DAT-29(`investor_flows` 정본 데이터셋 — 현재 780종목 JSON + ACC 캐시 이중 원천) · 월 유니버스 1일 08:00 실행 시 마지막 세션 잠정 · KOSDAQ 지수 D1 원천 없음(conformance 6.13) · Provider/Capability Registry 미완(DAT-17, ARCH §5-9 `[목표]`).

## 2. 유니버스

- 목적: "들어갈 수 있는가"가 아니라 "참여율 1% 로 5거래일 안에 나올 수 있는가"(포지션 notional ≤ ADV × 1% × 5) [정본 §2].
- KR 규칙 [정본 §2, 10-12~13 결정 반영됨]: 매수 관문 시총 ≥ **500억**(`GATE_MIN_MARKET_CAP_KRW`, 규칙 id `kr_universe.cap-500eok.liquidity-10eok-mean20.2026-10-13`) · 유동성 = 고정 **10억**, 판정 = 기준 세션까지 직전 20개 완료 세션의 공식 거래대금(KRX `ACC_TRDVAL`) 평균, 값 있는 세션 n ≥ 5 면 n세션 평균 + `TURNOVER_MEAN_N:n`, n < 5 면 `TURNOVER_HISTORY_SHORT:n` 보류(`universe_gate.rs` `mean_turnover`) · 비교 기준(유동성 재교정 코호트 `MIN_MARKET_CAP_KRW`, S04 등급 RS 풀 `derive_grade::KR_MIN_MARKET_CAP_KRW`)은 1,000억 유지 · HARD 제외 = 거래정지·관리·투자위험·경고·정리매매 · 구성 = `LAKE_D1` 일봉 있는 전 종목 + 발견 신호마다 게이트. 장중 MOM 신호도 같은 관문.
- US 규칙 [정본 §2]: NASDAQ Symbol Directory 보통주(NASDAQ·NYSE·AMEX) · 시총 ≥ $3억(스크리너 시총, as-of 세션) · 20세션 평균 **공식** 거래대금 ≥ $1,000만(세션 기준: 무체결 표지 = 0, 봉·표지 없음 또는 공식 대금 없는 봉 = `NOT_READY`) · 월 1회 판본 `US_LIQUIDITY_FLOOR@<valid_from>.json`(근거 Parquet 동봉, 덮어쓰기 없음) · 발견 신호마다 같은 두 하한(`us_universe_gate.rs`) · 보유 lot 종목은 판본에서 빠져도 배포에 남음(`deploy.rs keep_held`).
- 셋업 사실 판정 범위: lake `facts_floor` = KR 10억(scan_setup 1.4.0) · US $1,000만 [정본 §2]. (IMP-50 §19 본문은 KR ₩50억 — 낡음, §A 모순 8.)
- 소유: `stock_strategy::universe`·`us_universe`, `stock-host` `us_universe` bin, `universe_gate.rs`.
- 불변식: 생존편향 — 백테스트 유니버스는 상폐 포함, 유동성 필터는 거래 시점 기준 · PIT 유니버스 membership valid_from/to 보존(DAT-17 IN-0086) · 판정 불가 = NOT_READY(통과 아님) · 영구 `instrument_id`(`^(KR|US)-[0-9]{9}$`) 소비, ticker 문자열 아님.
- 공백: KR 상폐 이력 apply 잔여(DAT-17 symbol master) · US 상폐 종목 무료 원천 없음 · 대회 종목(코스피200 201 + 코스닥150 150, DAT-26) 모의 주문 경로 목록 밖 차단 미구현.

## 3. 발굴 (검색식·스캔·rank)

- 원칙 [정본 §3]: Scanner Core 는 전략 의미론을 모른다 — 활성 패키지가 Hit 를 내고 Candidate Registry 에 넘김 · 하드 게이트 → 점수 → 등급 → 등급별 접근 · 자동 전체시장·워치리스트·사용자 지정은 같은 Core 에 Universe·Enabled Strategy Set 만 다르게(§3-5).
- 후보 소스 [정본 §3-1]: `CHART_SETUP` · `SCREENER`(12종, 측정축 `family={}`·trade-inert, 단독 큐 적재 불가) · `HIDDEN_GEM`(§3-2 → **10-07 대체**: 신규 진입 조건 아님, §3-2a 선정 품질 축 = 관측 태그 가중 0) · `WATCHLIST` · `THEME_SCREEN`([목표], OPTIONAL capability).
- 실제 러너 발굴 [정본 §3-2b · STR-31 · IMP-50 §19-C]: 셋업 카탈로그 22종 + D3 의 33쌍(셋업 × 타이밍 T1~T6) → 결정 c(10-12)로 A4(T2)·E2(T3) 제외 = **31쌍**, 패키지 8개(`S04_SWING_BREAKOUT@1.5.1` · `S04_SWING_RETEST@1.0.0` · `S03S…@1.0.0` · `S06…@1.0.0` · `S09…@1.0.0` · `S10_WYCKOFF_SPRING@1.0.1` · `S07…@1.0.0` · `S08…@1.0.0`). 러너는 자기 D1 레인에서 `setups::scan` 커널을 완료 D1 마다 돌려 사실 `STRUCTURE.SETUPS` 게시(260봉부터, 최대 310봉) — lake `scan_setup` 은 연구·데스크 거울(`setup_parity.rs`). 후보 모양 = READY ∧ `proximity_ok`(진입선 0.5 ATR 안, 추격 상한 E×1.05) ∧ 관측 전용 아님. S04 1.4.0(`D1_BREAKOUT_DETECTORS_V1` = momentum52w·rectangle)은 1.5.0 활성 때 NO_NEW.
- 순위/자본 순서 [정본 §3-2b 결정 c]: 같은 틱 안에서만 작동 — C3 → B2(잠정) → 무판정 27쌍(측정 기대값 수축 순) → D1 → A6 맨 뒤, 표 = `strategies/capital/setup_priority.v1.json`(배포 때 핀). 틱이 다르면 먼저 트리거된 것이 먼저. [결정 10-13, 정본 미반영] STR-32 §0-2: "상대 분배 = 등급 높은 진입부터, 같은 등급 안은 점수 순" 으로 rank 를 바꾼다(다음 릴리스 설계).
- 측정 전용 태그(ARCH §8): `candidate_tag`(runtime.sqlite 세대 15, 1분 발행) — 결정은 읽지 않음. 등록 130 태그(select_quality·supply_flow·fundamentals 가족 포함, STR-30).
- 급등주 [정본 §3-7 · STR-29 `[R]` · MEA-17]: 표적 라벨 사전 고정(KR UL_D0·UL_W1·UP30/50_W1·UP100_M1·UP200_Q1, US UP20_D0), 등급 = 보정 확률 구간 — 권한 사다리 관측 → Shadow 발견 → 사이징 → live. 장중 발굴(PB-MOM, `S11_INTRADAY_MOMENTUM@1.0.0`, KR 순위 스냅샷 `kr_rank_snap` 매분 ≈7콜)은 STR-32 §3 설계(새 수집기 코드 필요).
- KR vs US: US 는 검색식 층 OFF(`scan.us_screener_layer`) — 미장 후보 = 러너 발굴. US 등급은 screener/support 축 부재로 A 도달 구조적 불가 [코드, §3-3].
- 공백: 장중 발굴 경로 없음(STR-32 F1 — 31쌍 모두 D1 하루 1회) · 마감 뒤 부팅에서 시나리오 붙은 후보 1/1,691(F8) · ACC 발견 경로 폐지(§7-2) · D1(T4)는 ADVERSE 지만 Shadow 확인 대상.

## 4. 셋업·패턴 판정

- 목적: 시장 사실(구조·관계·전이·맥락·근거)과 Brain 행동 상태를 분리 [정본 §3-5, 대부분 `[목표]`].
- Family [정본 §3-5]: 8 Core(F01~F08) + `UNRESOLVED` · Primary Family 하나/심볼×구조×horizon · BREAK ≠ 즉시 전환(히스테리시스: PROVISIONAL → ACCEPT 시 COMMIT) · `eligible_families[]` 선언 시 Entry 직전 불일치 = `WAIT/NO_ENTRY`, UNRESOLVED 는 명시 허용 없으면 진입 금지. 러너 구현: Family v0, 선언 + 사실 없음 = UNRESOLVED → `DATA_NOT_READY`, 목록 밖 = `FAMILY_MISMATCH`(S8 S-4a).
- 셋업 판정 규칙: 셋업 정의 = `docs/research/2026-10-04-scan-setups/README.md` §2 · X 정의 = `docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md` §3(규칙 `.4`/`.5`) · 버킷 READY/WATCH · 판정 불가(봉·ATR 부족) = MISSING 품질 행(0 아님) · 수정주가 단절을 건너면 행 없음(IMP-50 §19 A).
- 레거시 차트 판정(HIDDEN_GEM ④, 9-27 확정): SMA50>150>200 ∧ SMA200 22일 상승 ∧ 52주 고가 −25% 이내 ∧ 사각 베이스(80봉, 레일 각 ≥2, 폭 4~35%) — 10-07 이후 신규 진입 조건 아님.
- 확정 저점 정의 [정본 §7-1]: 완료봉 저가가 앞뒤 2봉보다 낮음(뒤 2봉 닫힐 때 확정, `fractal_pivots`).
- 다음 설계 [결정 10-13, 정본 미반영 — STR-32 §0-3 "다음 릴리스"]: `STRUCTURE.TIERS`(단기 M15 · 중기 H1 · 장기 D1·W1, 정렬 코드 ALIGNED_UP·PULLBACK_IN_UPTREND·COUNTER_TREND·RANGE), zone hold score, 시나리오 나무, 국면 4개별 가중치 세트.
- 불변식: 미래 봉 추가가 과거 판정 불변(`appending_bars_never_changes_a_past_verdict`) · pivot 발생 시각 ≠ 확정 가용 시각(STR §검수 2) · 미지원 family 를 F02 로 자동 승격 금지.
- 공백: Context 사다리·Family classifier 대부분 `[목표]` · `STRUCTURE.SWINGS` 생산자·readiness 연결(STR §검수 2) · H1 은 D1/W1 구조를 H1 종가에 앵커한 것이지 실제 H1 스윙이 아님.

## 5. 레벨·존

- 목적: 지지·저항은 한 줄이 아니라 **존**(정본 §3-5). 손절·사다리 좌표를 같은 존에서(STR-24).
- 현행 [STR §검수 2]: `stock-data/structure/key_levels.rs`(전일·주간 스윙·MA·추세선·탐지 레벨) + `level_map.rs`(군집·출처) · `STRUCTURE.ZONES` 러너 게시(`runner_structure_zone.v1`, 표시 전용) · `screen::confluence::level_confluence`(0.5 ATR 군집, MIN_COUNT 2).
- STR-24 `[100·C]` 계약: 존마다 lo/hi·created_at·confirmed_at·접촉 횟수·마지막 반응·출처(swing/VP/weekly/AVWAP/OB/FVG/sweep)·TF·상태(ACTIVE/BROKEN/FLIPPED)·available_at, 위·아래 각 N(기본 3) · 화면 박스 = 러너 stop/leg 좌표 동일 값 · 인수 = 손계산 fixture(병합·확정 지연·역할 전환).
- 레벨 엔진 v0 [결정 10-12 23:5x, 정본 미반영 — STR-32 §1-1]: 고정 봉 수 창 금지, 근거 E1 ATR 비례 지그재그 피벗(TF별 k·하한 표) · E2 매물대(POC·VAH/VAL 70%·HVN/LVN, KR 장기 = 크레온 5분 보관본, D1 만이면 `VP_FROM_D1` 표지) · E3 앵커 VWAP · E4 이전 기간 레벨 · E5 이평 · E6 역할 전환. 묶기 = `max(0.5 × D1-ATR, 3틱)`, 강도 = Σ(근거 가중 × TF 가중 W1>D1>H1>M15) × 시험 × 반응 × 최근성. 장중 = 세션 VWAP·σ밴드·developing POC·시초 범위(5·15·30분)·M15 BOS/CHoCH. 실차트 골든 플레이북당 ≥ 20.
- 소유: 순수 커널 `stock-data`, 사실 생산자 `stock-host` `derive.rs`(STR-32 §1 L1 `STRUCTURE.CONFLUENCE`).
- KR vs US: US 장기 분봉 무료 원천 없음 → 매물대는 D1 대리 + 표지. lake M1 은 KR 34·US 25세션뿐(af 실측 10-12).
- 공백: 다중 TF(W1·H1) 겹침·하위 TF 확인 없음(STR-32 F2) · 존 경계 생산자(STR-27 ⑦ 잔여) · DAT-25(BOS/OB/FVG) 관측 전용.

## 6. 시나리오 생성 (E·X·H·다리·만료)

- 좌표 6축 [정본 §4]: entry · stop · target · invalidation(가격+어휘) · wait 라벨 · expiry — 전부 진입 전 결정 가능해야 큐 적재. 큐 hard gate = playbook grant + entry + stop(skip 4종), target 부재 허용.
- 셋업 시나리오 [정본 §4-1 셋업 문단 · STR-31 §3]: `SETUP_SCENARIO_FACTORY_V1` — X 틱 아래·E 틱 위(T4 는 아래) 반올림, **H = X − ⌈0.5 ATR⌉**, (E − H)/E > `stop_width_cap_pct` **8%** 면 시나리오 단계에서 `STOP_TOO_WIDE` 로 닫음. 진입 전 X 확인 이탈 또는 H 터치 = `setup_x_broken` → THESIS_INVALIDATED. 구조 없으면 시나리오 미생성(ATR 만으로 X 날조 금지). 다음 판 = `SETUP_SCENARIO_FACTORY_V2::{Pull,Brk,Ret,Rev}`(STR-32 §2, 레벨 엔진 사용).
- 플레이북별 X [정본 §4-1 표]: S04 = 돌파한 베이스 존 하단 · S03s = 매수 지지존 하단 · S06 = 지지존 하단과 직전 스윙 저점 중 깊은 쪽 · S09 = 투매 소진 저점 · S10 = 스프링 저점 · S07 = 갭다운 당일 저점 · S08 = 이벤트 직전 베이스 하단 · S04R B1 = 돌파 전 20봉 저점, B2 = 전환 존 아래 다음 유효 지지존 하단(8% 넘으면 전환 존 하단, 규칙 `.5`) · D3 = 진입 존 아래 다음 유효 지지존 하단(같은 `.5` 대체).
- 사다리 대역 [정본 §4-1]: 불변식 **H < X < 모든 leg < 진입 앵커** · 트랜치 = 스타터(leg0) + 본진입(leg1) + 2·3차(MAX_TRANCHES=3) · 가중 3:2:2:2 [U](3개 이하면 균등) · 사다리 leg 0개면 스타터 1/3 + 본진입 2/3 · Σqᵢ(pᵢ − H) ≤ 1R(계획 평단 기준) · D3·C4·D2 = 균등 3분할 E · ⌊(E+X)/2⌋ · ⌊X+(E−X)/4⌋.
- C3 사다리 프로필 [정본 §4-1, 10-12]: 금액 1:2:2(아래 다리가 큼 — 수량 비증가 예외, `DECLARED_RISING`) · 계획 손실 L = **NAV 4%**(곱수·다이얼 미적용) · 쌍별 손절폭 상한 30% [U](바깥 한계 50%) · 다리 수명 = 1차 체결 뒤 20거래일 · 부분 체결 다리는 끝 · 2·3차 몫을 새 진입 현금에서 미리 빼지 않음(`ladder_leg_cash_short`) · T4 진입 보류(E+1 ATR 안에서 M15 3연속 하락 종가 ∧ 세션 RVOL ≥ 1.5 → 1차 보류, C3 만 켬).
- 만료 [정본 §4]: 큐 TTL **5 거래일**(휴장 건너뜀, 미체결 시나리오에만) · 만료 = 논지 무효화 ∨ TTL ∨ 등급 C 강등 · 후보 terminal = `CLOSED` + `terminal_reason` 7종(HORIZON_EXPIRED·STRUCTURE_LOST·EVIDENCE_STALE·THESIS_INVALIDATED·GRADE_DEMOTED·SUPERSEDED·LOT_CLOSED) · revive 금지, 새 근거 = 새 `discovery_epoch`.
- 불변식: Scenario = 불변 revision(`scenario_id`·`revision`, SCENARIO_STRENGTHENED/WEAKENED/INVALIDATED 이벤트) · 포지션은 `originating_scenario_id/revision` 단일 귀속(LIVE-7) · revision CAS, stale revision 주문 0.
- 공백: C3 외 쌍의 사다리 프로필은 R1·R3 결과 뒤 · L2 하네스 v2(사다리 leg) 전까지 사다리 의존 쌍 순위 미사용 · 종목 성격 스케일(쿠션·버퍼·STOP_TOO_WIDE tier) 결정 대기(conformance 14) · 10-12 READY 287건 중 59% 가 8% 상한 밖(owner-decisions 12:0x) — "상한 유지 + X 정의 고침(SB-44)" 결정(10-13 03:1x).

## 7. 점수·등급·배분

- 정본 [§3-3]: 플레이북 점수 0~100(`score_axes` 선언 축만 available-weight, 등가중 [U], absent 축 분모 제외) → 후보 등급 A/B/C(`candidate_grade` 커널, 컷 50.0) — 사이징 배수와 intent 강등(A 무변경·B IMMEDIATE→QUEUE·C 0.5×) · 진입 시점 conviction 6축 → A(1.5)/B(1.0)/C(0.5), 플레이북 점수가 사이징에 닿는 유일 경로 · 레짐 = 곱수만(§3-4: BREAKOUT bear 0.6·sideways 0.8, 그 외 bear 0.8·sideways 0.9, 하한 0.5).
- 코드 상태 [conformance 6.2]: `grade_mult` NOT_READY(정본 6축 vs 코드 3축, 결정 대기 1) — 현재 1.0.
- [결정 10-13, 정본 미반영 — 결정 h · STR-32 §0-1/§0-2 · owner-decisions 05:3x]: 곱수 감액 전부 폐지(축은 CAPITAL_DECISION 에 기록만). 대신 **플레이북별 가중 점수** Σwᵢfᵢ/Σwᵢ(알려진 지표만, coverage 기록) → 등급 A ≥ 0.75 · B 0.55–0.75 · C 0.35–0.55 · D < 0.35 [U] → 위험 단계 A ×1.25 · B 기준 · C ×0.75 · D ×0.5(PB-PULL 사다리 기준 4% → A 5%·B 4%·C 3%·D 2%). coverage < 0.5 = B(`coverage_low`) · 표 없는 플레이북(PB-RET·PB-EVT) = B 고정 · **점수 < 0.35 = 진입 안 함 + '진입했다면' 기록**(05:3x 확정 — STR-32 §0-2 "가장 낮은 등급도 0 아님" 문장과 충돌, 05:3x 가 나중) · 섹터 열기(섹터 수익률·섹터 내 강세 수·섹터 RS)를 전 플레이북 점수에 추가 · 국면별 가중치 · 가중치 근거 = 문헌 + Shadow(전방 n ≥ 100 마다 재보정). 지표 표 = STR-32 §0-2(PB-BRK·BRK-PB·PULL·REV·MOM).
- 배분: 계좌 단위 Capital Brain(§3-5 자본 요청), 같은 틱 FIFO 중재·COMPETING(S8 wave 2 `composition::plan`), 결정론 tie-break(IN-0035, S8 D).
- KR vs US: US 등급 A 도달 구조적 불가 [코드 §3-3] · 레짐 기준 KR = KOSPI(KOSDAQ 지수 없음), US = 섹터별 QQQ/SPY(`regime_basis.v1.json`).
- 공백: 점수 지표 26개 생산자 대부분 없음(owner-decisions 04:1x — "생산자 없는 값은 만든다") · 등급 → 사이징 연결 별도 승인(STR-29 c).

## 8. 진입 트리거 (TF, 확인)

- 상태기계 [정본 §5-2 · IMP-40 §5]: `WATCH → ARMED → TRIGGERED → (STARTER_PENDING → STARTER_FILLED → ADD_ELIGIBLE) | INVALIDATED | EXPIRED`, 런타임 = `WATCH→ARMED→TRIGGERED→ORDER_PENDING→ACTIVE`. Undecidable 은 절대 Arm/Trigger 아님(`Wait(DataNotReady)`), Kleene 3값(S8 S-3 VM). Scanner 점수만으로 즉시 매수 금지.
- TF [정본 §3-2b]: 트리거 TF = M15(S08 만 M1, M1 lane 당일만) · 선제손절 관찰 TF = 트리거 TF 와 같아야 함 · 타이밍 T1~T6(T4 = E 지정가 대기, 미체결이면 다음 세션 다시) · 추격 상한 S04 3.0% · S03s/S06/S09 1.0% · S10/S07 1.5% · S08 3.0% · S04R 없음(E 지정가).
- 게이트 [정본 §5-1]: HARD_GATE 17종(정합성 6 = A4 손절선 존재·A2 신선도·A5 중복·유동성 하한·A11 공시 하드블록(90일 block 5종)·A1/A18 kill + 운영 11 = A3·A6·A7·A10·A12·A14·A15 세션(정규장)·A16 종목 상태·A17 dirty·A19/A20 US) · X-1 발화 틱 RVOL ≥ 2.0 ∧ 장중 누적 거래대금 ≥ 하한(KR 세션별 재교정 `x1_floor`, US $1,000만 × 정규장 거래소 체결 비중) · X-3 VI 발동/재개 60초 보류(KR; VI 원천 = 10초 폴, 30초 넘은 행 = `VI_UNKNOWN` 보류) · RVOL tri-band(롤링 백분위 65/45, cold-start 1.5/1.2, 절대하한 1.2/1.0), NA ≠ PASS · 스프레드 상한 50bp 단일(`MAX_SPREAD_BP`) · 추격 강등 4축(코드는 DIFFERENT: IMMEDIATE/QUEUE 없음, cap 지정가 DAY 1종 — conformance 5.19/5.20).
- [결정 10-13, 정본 미반영 — 결정 h · 03:1x]: AND 금지 — 플레이북마다 **정의 조건 1 + 확인 1** 만 거름. S04 RVOL·대금 AND = 기록만 · 스프레드 50bp = 기록만 · STALE_BREAKOUT·ENTRY_UNREACHABLE = 기록만 · RR < 1.5 거절·RR 곱수 제거 · CALENDAR_UNKNOWN = 닫지 않고 기다림. 유지 = kill·VI·공시 block·지정 종목·세션·broker truth·데이터 판정 불가 NOT_READY.
- 다음 플레이북 트리거 [STR-32 §2, 부분 다음 릴리스]: PB-BRK = M1 종가 > 피벗(chase ≤ 3%, 피벗 +5% 넘으면 추격 안 함) · PB-BRK-PB = 유효 돌파 뒤 1–10세션 내 가벼운 거래량 되돌림 + M5 반전 확인 · PB-PULL = 구간 지정가 사다리 또는 M5 되찾기 · PB-REV = M5 되찾기 · PB-MOM = ORB(첫 5분)/VWAP 되찾기 M1. 릴리스 ada257c59 는 STR-32 WP2 여섯 패키지에 `OHLCV.M5` optional(confirm_tf) 템플릿을 넣음 — M5 확인은 부분 반영. 지연 목표: HOT KR REST M1 = M1 종가 + 60초 이하, WS = 체결 5초 이하(지금 최대 15분, §5).
- 공백: 하위 TF 확인 없음(F4, C3 하방 압력 보류만) · 호가 사실(IMBALANCE·CTTR·AGGRESSOR·`kr_book_levels`)은 기록 먼저·수집기 변경 필요(STR-32 §4) · 실 VI `N` 아닌 코드 실관측 없음.

## 9. 사이징·자본 예약

- 정본 공식 [§5-3 · §6]: `qty = ⌊계좌자본 × risk% × final_mult / (entry − stop)⌋`, `final_mult = clamp(grade × vol × regime × overheat × rr, 0.25, 2.0)` · 1R = **0.5% NAV**(등급 A 0.75/B 0.5/C 0.25%) · `vol_mult = clamp(목표/실현 연변동성, 1.0, 1.5)`(하한 1.0 — 변동성 크다고 안 줄임) · overheat RSI 70→85 1.0→0.6 · rr_mult RR<3.0 ×0.5·≥3.0 ×1.0(floor 폐지) · MacroDial 창 열림 ×0.5(§9) · 참여율 ADV × 1% clip · notional 20% 캡 · 1주 미만 무진입 · heat 6%·상관 25%·섹터 40% = 경고선(차단 아님) · Kelly 미채택 · 사다리 프로필(C3) = 계획 손실 L 4% NAV, 곱수 미적용, 종목 금액 상한 30%.
- [결정 10-13, 정본 미반영 — 결정 h]: **수량 = 위험 예산만** `qty = ⌊capital_base × risk_bp ÷ (10,000 × 1주 위험)⌋` — final_mult·MacroDial·DD/연패 축 전부 기록만. 남는 상한 = 실행 가능성(종목 30%·ADV·호가단위·가격제한·현금). 위험 크기는 §7 의 등급 → 위험 단계로(STR-32 §0-2). 셋업별 동시 보유 상한 2(`SETUP_CAP_REACHED`) 폐지 → 계좌 상한만(03:1x).
- [릴리스 밖] 1259a1cf6(10-13 15:0x): 종목 금액 상한 **30% 전 종목**(이전 = 사다리 프로필 30%, 그 외 20%). 릴리스 STRATEGY §6 은 20% 그대로.
- 자본 예약 [정본 §1 · S8 D]: 수명 FREE → PLANNED → CONDITIONAL_RESERVE → DEPLOYED → RELEASING → FREE · 클래스 3(HARD_RESERVED = 주문 직전만 현금 잠금 · CONDITIONAL_CLAIM = 2·3차 우선권 · OPPORTUNISTIC) × saga 11(REQUESTED·PREPARED·SUBMITTING·BROKER_ACK·PARTIAL·REJECT·UNKNOWN·COMMITTED·RELEASED·RECOVERY_LOCK·EXPIRED) · **UNKNOWN 이면 해제 금지** · 부분 체결 = filled 분만 DEPLOYED · cancel 요청만으로 해제 금지(ack 뒤) · 예약 + OrderIntent = 한 트랜잭션, 브로커 전송은 commit 뒤(IMP-40 §7) · 가용현금 = 계좌 현금 − hard_reserved · 보존식(STR-1 IN-0023: cash_available + cash_reserved + deployed_cost + unsettled + fees/tax + external_flow).
- 계좌 [정본 §1]: KR(KRW)·US(USD) 완전 독립, 교차 참조 필드 없음 · Shadow 분모 = 시장별 명목자본(STRATEGY §1 "현 2,000만원 자본곡선", 시장별 1개) · 입금 = `CAPITAL_DEPOSIT`, 자본곡선 flow-adjusted 미구현(STR-1).
- 소유: `stock-position`(`CapitalAccount`·`ReservationLedger`·arbitration) · `composition::plan`(1R 사이징·추격 상한·FIFO 중재·outbox 예산).
- 공백: STR-1 flow-adjusted HWM · capital_base 원가 기준(NAV 아님, S8 wave 2 잔여) · US 사이징 `final_size_multiplier` 경유(STR-14, 결정 h 로 의미 변동) · 스타터만 체결 lot 의 피라미딩 1R 분모(STR-4).

## 10. 사전검사·주문·실행 (execd, 모의, 실계좌 경계)

- 권한 [ARCH §2·§5 · IMP-40 §1]: broker write = `stock-execd` 단독(credential 단독 소유) · `stock-runtime` = `OrderIntent` 만 · surface/LLM/Graph/Scanner 권한 0 · IPC = Protobuf + Named Pipe(length-prefixed, 실행 64KiB) · 토스 = `stock-broker-view` GET 전용.
- 경로 [IMP-80 §2]: OrderIntent → execd 수신 → IPC 검증 → preflight → idempotency → would-submit 기록 → (Shadow: simulated fill adapter | PAPER/Live: broker adapter) → FillEvent → position mutation.
- OrderIntent [IMP-40 §9]: intent_id·idempotency_key(재시작에도 동일)·account·instrument·side·kind·tif·qty·limit·expected_position_revision·scenario_pin·package_pin·entry_decision_id.
- preflight [IMP-40 §10 · LIVE-3]: account truth healthy·mode·approval·session·instrument status·tick/lot·buying power·position revision·quote freshness(`quote_max_age_ns`) — 전략 판단 재실행 아님, deny = reason code(JSON) 로 Decision Tape.
- 주문 FSM [정본 §14 · IMP-40 §11]: INTENT → PREFLIGHT → SUBMITTED → ACK → PARTIAL → FILLED | CANCELLED | REJECTED | UNKNOWN_RECOVERY · `PENDING_CANCEL`(비 terminal) · UNKNOWN 재발사 금지(reconcile 먼저) · 오류 분류 6(RETRYABLE_TRANSPORT·RATE_LIMIT·PERMANENT_REJECT·AUTH·MARKET_STATE·AMBIGUOUS_SUBMIT — 마지막은 retry 금지).
- 주문 유형: 진입 = 지정가(트리거 × (1+cap) DAY), 사다리 leg = resting LIMIT, 갭이 leg 가격 관통해도 X 위면 계획가 지정가 즉시(더 나은 가격 체결), X 아래 관통이면 폐기(X10, 10-13) · 정규장 끝 1분 전(KR 15:19) 걸린 leg 회수(`LEG_WINDOW_CLOSED`) · VI 단일가 중 걸린 leg 는 안 거둠(알려진 위험) · 시장가 = 확인 게이트 통과 돌파와 보호 청산만([목표] 호가 기반 지정가 §14).
- 모드 [정본 §14 · LIVE-3/13]: REPLAY / SHADOW / LIVE_DRY_RUN / LIMITED_LIVE / PRODUCTION_LIVE + **PAPER**(KIS 모의, 실돈 0, `PaperVenueAuthority`·`KIS_PAPER_SUBMIT`, 실거래 잠금과 독립) · 실전 submit = mode ≥ LIMITED_LIVE ∧ `ENABLE_TRADING` ∧ `CONFIRM_LIVE_TRADING` ∧ approval 이벤트(`human.sqlite`). 모의 계좌 = Shadow 와 같은 결정(RunnerPaperAccount), venue 별 intent·lot·장부. 모의 장부 개설 = 첫 HEALTHY 현금 + 잔고 보유 0 일 때만(`PAPER_ACCOUNT_HOLDINGS_PRESENT` 면 제외).
- [결정 10-13 05:4x, 정본 미반영]: 삼성전자 1주 시험 + 통합 설치 통과 시 10-14 장부터 KR-PAPER-1 SUBMIT 켬, 스위치는 env 밖 `deploy.toml [[paper]] submit`(SB-38).
- Shadow 체결 [정본 §11 · IMP-80]: 반사실 `kr_l1_counterfactual.v3` · 3 arm(IDEAL/REALISTIC/STRESSED), headline = REALISTIC, 승격 = realistic/stressed · LIMIT touch=fill 금지 · VI/HALT/lock 중 불가능 fill 생성 금지.
- KR vs US: KR 주문 TR `TTTC0012U`/`0011U`(would-submit 검증), US `TTTT1002U`/`1006U`, US 정규장 시장가 코드 없음 → MARKET 매도 = marketable limit(−30bp), MARKET 매수 거부 · KIS US 클래스 표기 `BRK/B` ↔ 마스터 `BRK.B`(`to_kis_us`/`from_kis_us`) · 모의 대회 = KR 만.
- 공백: LIVE-1 KIS 가 본문 수락하는지 실전송 미확인 · LIVE-12 Golden Market Matrix · TIF/replace chain(IN-0024·0057) · 실계좌 토스 주문 어댑터 = S5 `[L]`.

## 11. 보유 관리 (PM, 불타기, 사다리)

- 원칙 [정본 §7, 10-06]: **보유 시간 없음**(time-stop·보유 상한·재평가 기한 폐지) · 고정 익절(분할 매도) 없음 · 장투 = 관리의 결과(ACC 경로 폐지 §7-2).
- 손절선 사다리 [정본 §7-1, `SWING_PM_V4` + `STRUCTURE_LADDER_V1`, S04 1.4.0~ 및 셋업 패키지 8개 공유]: 0 진입 H = X − 쿠션 · 1 장중 본절(H1 확정 저점이 평단 + 왕복비용 위 → 본절까지만) [U] · 1′ 폴백 본절 MFE ≥ **1.5R** → 평단 + 30bp(KR 값) · 2 구조 트레일 = 일봉 HL 확정 → HL − **0.3 ATR14** · 2′ LL = 변경 없음 + WEAKENED · 3 과열 조임 [U, 기본 끔, 미구현] · `raise_only`(current < initial = PositionError) · 일봉 단계 = 완료 일봉만, 오늘 종가 HL 은 다음 세션 첫 판정 봉(KR 09:15 M15 마감)에 반영 · S04 = 돌파 레벨 리테스트 지지도 확정 저점.
- 불타기 [정본 §7-1b]: 조건 AND ① 손절선 ≥ 평단 ② 새 HL 확정 ③ 직전 스윙 고점 돌파 종가 ④ 추가 < 패키지 상한(≤ 3) ⑤ 비과열(종가 ≤ EMA20 + 3 ATR) ∧ 상한가 5% 밖 ∧ VI 60초 아님 ⑥ 약화·warn 공시 없음 · 크기 = 직전 leg × 0.5 · 추가 뒤 (평단 − 손절선) × 수량 ≤ 최초 1R · 첫 불타기 전 미체결 2·3차 leg 전량 회수 · 한 HL 에 1회. [결정 10-13 03:3x X6] C3 도 프로필 상한 30% 까지 불타기 허용.
- 사다리 [정본 §4-1]: 본진입 뒤에도 leg 유지 · 미체결 DAY leg 재무장(X 유지 ∧ 시나리오 유효 ∧ Horizon 안, `RungRearmed`) · kill 이 걸린 lot·닫힌 후보·X 이탈 판정 lot 은 재무장 안 함 · 계획 밖 물타기 금지(§7-1c, Odean).
- 집중관찰 K [정본 §4-1]: 평소 보유 lot 은 체결 틱(S1)으로 H 만, 관리 격자는 닫힌 M15 · 레벨 ± 0.3 ATR [U] → `FOCUS_ENTER/EXIT` · ① 선제손절은 X 구간 안에서만(M15 종가 3개 ∧ RVOL ≥ 1.5 [U]).
- 세션 창: 관리 09:00~15:40 KST / US REGULAR, 장외 합성 청산 금지(§7-1c).
- 결정 우선순위 [정본 §7-1d]: ①EXITED ②데이터 불량 → HOLD ③손절선 터치 → FULL_EXIT ④X 확인 이탈 ⑤사건 ⑥손절선 갱신 ⑦불타기 ⑧재시나리오(⑥.6 = NOT_READY).
- 다음 설계 [STR-32 §2, v0, 측정 미검증 §6-2]: PM-BRK(+1R 본절, M15 스윙 저점 → +3R 부터 D1 EMA10/21) · PM-PULL(다리 다 찬 뒤 평균 +1R 본절) · PM-MOM(M3 스윙 저점, 마감 뒤 스윙 관리로 전환) — 정본 1.5R 폴백·구조 트레일과 다름(§A 모순 5).
- 포지션 핀: lot 은 진입 시점 패키지·시나리오·PM 버전에 고정, 마이그레이션 = 명시 이벤트만 · lot 당 `management_owner_strategy` 1, 다른 전략은 ADVISORY_INTENT(§3-5).
- 기업행위 [LIVE-12 설계 af, 10-11]: `PositionEvent::CorporateAction`, ex 세션 개장 전 PROVISIONAL 재기준(가격 ×p, 수량 ×q), 브로커 잔고 일치 뒤 CONFIRMED, 미확인 = `CORPORATE_ACTION_UNRESOLVED` 추가 차단·보호 청산 유지.
- 공백: 단계 3 과열 조임 미구현 · 손절선이 평단 위일 때 터치 = 익절 귀속(`PROFIT_STOP` 후속 구현) · 8개 패키지가 같은 관리(단타형·스윙형 구분 없음, STR-32 F6) · 피라미딩 KR 만(US 장부 집행 지원 뒤).

## 12. 청산 (무효, 손절, 트레일, 보호 청산)

- 청산은 세 가지뿐 [정본 §7]: ① 손절선 터치(H 또는 올라간 손절선 — 평단 위면 곧 익절) ② 무효화 확인(X 종가 이탈 → EXIT_BY_AVG) ③ 사건(block 공시).
- X 확인 이탈 [정본 §4-1]: 패키지 확인 TF·봉 수로 X 아래 종가(기본 D1 종가 1개 · 버퍼 50bp [U]) · 판정 시점 근사 = KR 종가 단일가(15:20~15:30) 직전 마지막 체결가 / US 정규장 종료 5분 전(15:55 ET, 조기폐장 = 종료 5분 전) 고정 시점 1회, 남은 시간에 청산 주문 · VI 연장 시 연장 종료까지 · 근사 오차 기록 · EXIT_BY_AVG = 평단 아래 `EXIT_BY_AVG_STOP_LOSS` / 이상 `EXIT_BY_AVG_TAKE_PROFIT`(전량), 결정은 lot 닫힐 때까지 유지, 그동안 신규 매수 `SCENARIO_INVALIDATED`.
- H 터치 [정본 §4-1]: 장중 체결가 H 터치 = 확인 대기 없이 보호 청산(갭 보호), raise_only.
- 이벤트 [정본 §7-1c ⑤]: DART 화이트리스트 block 5종(감사거절·횡령·상폐·부도·거래정지) = 즉시 전량, warn(감자·유증) = 불타기 동결, 폴 300초, assessment 없음 = 발동 안 함 · US = RISK_ONLY 원천 없음 → NotApplicable(conformance 5.11).
- 약화(무효 아님): 지표 악화·섹터 약세·돌파 후 트리거 아래 재진입·LL·warn 공시 → `SCENARIO_WEAKENED` + 집중관찰. 지표 악화는 단독 무효화 사유 아님.
- 보호 청산 계약 [AGENTS §2 · 정본 §8]: 신규 진입 차단이 보호 청산을 막지 않음 · 청산·보호 SELL 은 kill 게이트 밖 · stale 틱에 보유 HOLD · 보호·위험 축소는 새 데이터·LLM·coverage 실패로 차단 안 함 · 물리적 불가(HALT·VI·lock) = `FAILED_TO_EXECUTE_PROTECTION`, 가상 체결 0(LIVE-12 IN-0064).
- 폐지 [§7-1d]: TP1/TP2·time-stop·SWING 60일·0.75R 본절·chandelier·giveback·목표 도달 당일 청산 · US 계획 target 전량청산(V4 에서 생략).
- 측정 분류: `alpha_eligible` 제외 사유 5종 · EXIT_BY_AVG 2종 · ANTICIPATORY_STOP·CLOSE_CONFIRM_BREAK·THESIS_INVALIDATED = SIGNAL 군(conformance 11.1).
- 공백: 배당락일 시가 하락이 보호 손절을 낼 수 있음(원가 표시 판정, DAT-13 ④ — 보고만) · 부분 손절 M-9 기본 OFF · Shadow 체결기가 15:30 이후 VI 연장 단일가 주문을 받는지 미확인(STR-27).

## 13. 킬·리스크·복구 (UNKNOWN, 대조, 정지)

- kill [정본 §8 · IMP-40 §17]: fail-SAFE(부재 = inactive, 판독불가 = ACTIVE) · 매 틱 재읽기 · 해제 수동만 · 손실 자동 트립 폐지 · 계좌별 스위치(교차 판독 폐지 — 목표 = `runtime.sqlite` `kill_switch` 계좌별 행, OPS-7) · 발동 시 미체결 BUY 전량 취소(취소 확인 전 신규 전이 금지, PENDING_CANCEL 비 terminal) · 미송신 계획 leg 보류, 해제 뒤 자동 재무장 없음 · 보호 SELL 허용.
- 손실 한도 [정본 §8, 정답지 v2]: 일손실·누적 DD·heat·연패·상관 = 표시·경고·회고 의제만(차단·감쇠·auto-kill 폐지, STR-22).
- stale [정본 §8]: ≥ 5분 경고 · ≥ 15분 신규 진입·피라미딩 정지 · ≥ 30분 운영자 호출 · 보호 청산 무접촉.
- 기능 저하 [ARCH §5-9 `[목표]`]: Capability Registry, 관련 후보·전략·포지션만 fail-closed, 가격·브로커·계좌 truth 불신 = 신규 위험 즉시 금지, 무관 포지션 자동청산 금지 · 자원 저하 사다리 NORMAL → PRESSURE → CRITICAL(OPS-15 IN-0042) · ClockHealth 편차 초과 = 신규 위험만 차단(OPS-17).
- UNKNOWN [정본 §14]: Reconciliation FSM `MATCHED / LAGGING / DIVERGED_KNOWN / DIVERGED_UNKNOWN / RECOVERING / MANUAL_INTERVENTION_REQUIRED` · 재시작 = 브로커 truth(보유·미체결)로 reconcile 후 resume · rung 귀속은 order_id 로만, 귀속 불가 = `UNKNOWN_RECONCILED`(신규 차단·보호 허용) · **SB-50(10-13)**: 보유 lot 의 매수 ack 유실은 lot 동결 안 함 — 모든 매도 허용(확정 보유분 상한), 새 매수·불타기·재무장만 막음; 매도 UNKNOWN·보유 0 매수 UNKNOWN·주문 특정 불가 = 동결 · SB-49: 모의 매도 UNKNOWN 60초 뒤 사람에게.
- orphan [LIVE-5 · IMP-40 §18]: 브로커만 = `ORPHAN_BROKER_STATE`, 로컬만 = `MISSING_BROKER_STATE`, 임의 전략 귀속 금지(HumanCommand + 증거만).
- 복구 계약 [S8 D · IMP-40]: lease TTL 30.000s·heartbeat 5s, >30.000s takeover · duplicate/retry/restart 가 자본·수량·주문 두 번 움직이지 않음 · `commit_tick` 1 트랜잭션 · counted_fill_ids 완전 목록 아닐 땐 `None`.
- 공백: execd kill latch 생산자·reconcile 행 보존 정책(S8 wave 2 잔여) · LIVE-11 가격·브로커 truth 단절 보호주문.

## 14. 감시·데스크 표시

- 원칙 [ARCH §2-c · UI §2 · S8 F]: 데스크 = 봇 정본의 read-only 투영 — 새 점수·등급·판정 금지, 없는 값은 backend contract gap. [결정 10-13 04:1x, UI 미반영 가능] '모름·없음·gap' 뭉뚱그림 금지 → 원인(수집 오류 코드·지연 시각·진행도·어느 입력이 어떤 상태) 명시, 원천 없는 항목은 화면에서 빼고 개발 목록에만.
- 서버: `stock-surface serve` 127.0.0.1:9120, 조회 모델 `ui.*.v1`, 운영 명령 = `/api/v1/commands` durable intake(HumanCommand: expected revision + TTL, 위험 증가 명령 = 최신 read-model + confirm, RiskReducing 은 stale 이어도 통과 + `StaleObserved`).
- 화면 [UI §3·§5.2·§5.3]: 7페이지(브리핑·자동매매·시장 후보·종목분석·계좌·시스템·지도). 자동매매 국장/미장 = Z1 운용 상태 띠(SHADOW·kill·진입 정지·주문 능력) · Z2 오늘 판독줄 · Z3 파이프라인 노선도(REQUESTED → WATCHING → READY → ENTERED, 종결 레인 건수만) · Z4 대기 목록 · Z5 보유·관리(가격 사다리 게이지) · Z6 왜 못 샀나(why_not 9종) · Z7 타임라인 · Z8 성과·검증 한 줄. 시장 후보 = 발굴 깔때기·후보 표·셋업 화면(`ui.setup_screen.v1`, 서버 정렬 capital_rank → proximity_score). 종목분석 차트 = 셋업 겹침(E·X·H 선, 상자) · `ui.symbol_plan.v1`(러너와 같은 규칙으로 계획 재현, 골든 일치).
- [결정 10-13 04:1x, 정본 미반영]: 종목 검색(후보 아님) 시 백엔드가 그 종목 D1 로 31셋업 판정 → `of_pair` → 같은 V2 공장으로 시나리오 표시('러너 후보 아님 — 종목 자체 패턴'), 주문·후보 등록 권한 없음.
- 러너 표시 사실(결정은 읽지 않음, ARCH §8): `candidate_tag`·`runner_sector_rs`·`runner_structure_zone`·`runner_session_floor`(runtime.sqlite 세대 15·17, 1분).
- 관측 [ARCH §8 · OPS-15]: 5축(funnel·perf·data health·API health·trading health) · SLA `SlaBudget::v3`(step p95 10ms·p99 25ms·RSS 512MiB·POSITION p95/p99 100/250ms·REACTION 1/2s [U]) · 알림 v2(쿨다운 600s·escalation 30분) · Event sourcing = 결정 전이만 durable(CandidateCreated·ScenarioRevised·CapitalReserved·EntryIntent·OrderSubmitted·FillObserved·PMIntent·PositionClosed·HumanOverride·CapabilityDegraded).
- KR vs US: 같은 배치, 시장별 데이터(UI §8 패리티 표, 미지원 = 사유 칩) · 통화 분리(KRW·USD, 합산은 환산 명시).
- 공백: 주간 회고 카드 미배선(§13) · `capital_snapshot` v1 '미장 보유 미포함' 구분 표시 미구현(§1) · 실시간 지도 Arrow WS·DuckDB-WASM `[목표]` · 데스크 실시간 맥동·차트 델타·호가창은 수집기 `stock-stream` 과 같은 스트림에 의존(ARCH §2-b STREAM ⑤).

## 15. 측정·재보정·리뷰

- 원칙 [정본 §11]: 엣지 존재 증명이 인프라보다 앞 · prior-first 파라미터 vs 측정-후-가중(신호 랭킹·사이징 가중은 forward 유의 뒤) · evidence-only(판정 라벨만, 자동 조정 금지) · 권한 사다리 OBSERVE_ONLY → SHADOW_DECISION → PAPER_DECISION → LIVE_DECISION · 확률 모델 = `SHADOW_PROBABILITY_SURFACE`(authority 0) → 곱수 1축 → 진입 권한 마지막.
- 지표·표본 [정본 §11]: primary = 가설별 net R(비용 차감, size-aware) + n + CI, 중앙값·p10/p90 · `alpha_eligible` 모집단 · cohort 3축(setup·setup|grade·strategy_id) shrinkage k=10, 승격 관문 n_closed ≥ 50 ∧ disjoint cohort ≥ 2 ∧ top trade share < 30% · 대조군 3종(같은 청산 + 무작위 진입 / 등가중 보유 / 지수) · MinBTL(5년 ≤ 45 구성, 2년 ≤ 7)·DSR·PBO · trial 원장 append-only(버전 축 7) · 판정 = 월 단위 독립 관측 12개 후 t ≥ 2, 전에는 PENDING · Tier 1 n ≥ 30·net ≥ 0·MDD k ≤ 1.5·편중 ≤ 50% / Tier 2 CI 하한 > 0·Sharpe ≥ 0.4·MDD k ≤ 1.2·편중 ≤ 40%·DSR 0.95·PBO 0.20 · 킬 룰 12개월 CI 상한 < 0 자동 중단 · 규칙 변경 월 1회(첫 일요일 판정 창, effective = 다음 거래일 장전 주 스캔).
- 백테스트 역할 [결정 10-12 03:4x, owner-decisions — 정본 미반영]: 일봉 하네스 = 검색식 **선정력**(S1: 다음 날 시가부터 ×1.10 먼저 vs ÷1.10 먼저, 변동성 짝 무작위 대비)만, 진입·관리 성과 = Shadow(분봉·실진입). 결과 신뢰 기준 = Shadow 실측(05:3x).
- No-Trade [정본 §11 · IMP-70 §15]: why_not 9종(DATA_NOT_READY·FAMILY_MISMATCH·ENTRY_NOT_TRIGGERED·SAFETY_DENY·CAPITAL_DENY·LIQUIDITY_DENY·EXPIRED·COMPETING_OPPORTUNITY·THESIS_INVALIDATED) · 반사실 3종(POLICY/CAPITAL/EXECUTION) · outcome = 10거래일·touch 체결·같은 봉 stop 먼저·gross.
- 검증 3층 [§11 · MEA · IMP-70]: L1 Micro → L2 Weapon(Discovery~Outcome 전체 수명) → L3 Portfolio(공유자본, 단순 합산 금지) · DEV/VALIDATION/FINAL_UNTOUCHED, holdout 개봉 원장 · Golden Decision Tape + replay_hash · capsule(ReleaseBundle + package set + dataset generation + seed) · replay 모드 IdealPit/Delivery/Shadow · 분기 리플레이 · 비교표 열 고정(MEA "첫 비교 결과의 전달 계약").
- 측정 도구(코드 있음): `stock-analysis tag-edge`(두 층 BHY 0.10, 적중 = 다음 세션 고가 ≥ +5% 비용 뒤) · MEA-16 edge stats(Wilson 95%, 10/30 규칙) · U5 반사실 arm(IMMEDIATE·ACTIVE_RULE·STARTER_ONLY, `counterfactual_arm` 세대 14) · `setup_events.v1` 기저율 · `review_alternative_exits.v1` · STR-32 가중치 = Shadow 전방 n ≥ 100 마다 재보정(탐색 횟수 기록).
- 리뷰 [정본 §12·§13]: 03:00 cohort · 일요일 10:00 주간 회고(손실 3분류 — ①규칙 위반 ②규칙이 틀림만 행동 항목, `weekly_review.v1`, 텔레그램) · 매월 첫 일요일 월간 판정(사람이 적용).
- 공백: MEA-15 단계 2(보유 중 창 종료 처리·holdout_id·L2/L3 arm) · PBO 매트릭스 없음 = NOT_RUN · 주간 회고 CI·대조군·소스 태그 축 미배선 · 사다리 의존 쌍 측정 = 하네스 v2 뒤.

---

## A. 문서 간 모순

| # | 항목 | 문서 A | 문서 B | 더 새로운 쪽 | 릴리스 포함 |
|---|---|---|---|---|---|
| 1 | 사이징 곱수 | STRATEGY §5-3 `final_mult` 5축 + §4-1 rr_mult + §9 MacroDial ×0.5 + §3-3 등급 A1.5/B1.0/C0.5 | owner-decisions 10-13 03:0x 결정 h · STR-32 §0-1: 수량 = 위험 예산만, 축 기록만 → §0-2 점수·등급·위험 단계(A×1.25/B/C×0.75/D×0.5) · 05:3x D(<0.35) 진입 안 함 | 결정 h(10-13). 3층 순서: §5-3(낡음) → 결정 h(곱수 폐지) → STR-32 §0-2(점수→등급→위험 단계, 곱이 아니라 단일 단계) | 결정·STR-32 문서는 릴리스 안(7a4711119), STRATEGY §5-3·§6·§9 본문 미수정 |
| 2 | 셋업별 동시 보유 | STRATEGY §3-2b "쌍별 동시 보유 상한 2" | owner-decisions 03:1x "SETUP_CAP_REACHED 없애고 계좌 상한만" | 03:1x | 결정만, 정본 미반영 |
| 3 | 진입 AND 게이트 | STRATEGY §5-1 스프레드 50bp 상한 · X-1 RVOL ≥ 2.0 ∧ 대금 하한 | 03:1x "스프레드 기록만" · 결정 h "S04 RVOL·대금 AND 기록만" | 10-13 | 결정만 |
| 4 | 종목 금액 상한 | STRATEGY §6 notional 20%(C3 30%) · conformance 6.9 | 1259a1cf6 "30% 전 종목" · STR-32 머리 "종목 30%" | 1259a1cf6(10-13 15:0x) | **릴리스 밖**(ada257c59 미포함) |
| 5 | 본절 폴백 | STRATEGY §7-1 1′ MFE 1.5R(0.75R 폐지, 10-06) | IMP-40 §16 · plan/STR STR-20 "구조 없으면 0.75R" · STR-32 §2 PM-BRK/PULL "+1R 본절"(v0, §6-2 미검증) | STRATEGY §7-1(10-06) 이 IMP-40/STR-20 보다 새로움. STR-32 는 다음 판 설계 | 모두 릴리스 안, 서로 다름 |
| 6 | 주 스캔 시각 | STRATEGY §12 KR 08:15~08:30(D1 도착 반응)·US 20:20~21:00 | ARCH §2-b "KR 07:00 · US 21:00" · MEA-17 라벨 결정 시점 "KR 07:00·US 21:00" · STR-29 (a) "07:00 일봉 스캔" | STRATEGY §12(10-06·10-07) | ARCH·MEA 낡음 |
| 7 | kill 판독 | ARCH §5-2 "[코드] 시장 교차 판독, 각 러너 auto-trip" | STRATEGY §8 "코드 = 교차 → 목표 = 계좌 독립" · conformance 8.3 "계좌별 CapitalView, PRESENT" · 8.1 "자동 트립 없음" | conformance(10-04 이후 갱신) | ARCH §5 낡음 |
| 8 | 셋업 사실 바닥 | IMP-50 §19 "KR ₩50억 · US $1천만" | STRATEGY §2 `facts_floor` 10억(10-12 14:0x 결정) | STRATEGY | IMP-50 본문 낡음 |
| 9 | KR 매수 관문 시총 | conformance 5.6 "≥ 1,000억"(10-05) | STRATEGY §2 "500억, 규칙 id 2026-10-13" | STRATEGY | conformance 낡음 |
| 10 | 보유 상한·익절 | ARCH §1-1 "보유 상한(60거래일)" · ARCH §1-2 "익절·시간 손절" | STRATEGY §7(10-06) 보유 시간·고정 익절 폐지 | STRATEGY §7 | ARCH 낡음 |
| 11 | ARCH §4 KR/US 표 | "프리마켓 슬롯 06:30 · US 스캔 시세 yfinance · shadow book + core book + 통합 자본곡선" | STRATEGY §1(계좌 독립·CORE 폐지) · DAT-23(US D1 = KIS `kis_us`) | STRATEGY/DAT | ARCH 낡음 |
| 12 | 스타터 조건 | STRATEGY §5-2 "등급 A ∧ HIDDEN_GEM 또는 SWING_QUALITY/SEPA/MEGA" | §7-2(HIDDEN_GEM 폐지) · conformance 5.22 "정본 우선(A 만)" · 셋업 패키지는 사다리/타이밍 계약(STR-31) | §7-2·STR-31 | §5-2 본문 미정리 |
| 13 | 사다리 좌표 산식 | STRATEGY §5-2 `place_dynamic_ladder`(앵커 −0.5/−1.0 ATR·되돌림 59%·무효 67%·50/50) | §4-1 X 기준 3:2:2:2 · STR-25 "loose_entry·place_dynamic_ladder = 구 Python" · conformance 5.24 V1 사다리 | §4-1(10-04) | §5-2 본문은 레거시 설명 |
| 14 | leg 집행 유형 | STRATEGY §5-2 "집행 층은 아직 가격 터치 후 MARKET(`order_loop`)" | conformance 5.24 Rust resting LIMIT IMPLEMENTED · STR-25(order_loop 삭제) | conformance | §5-2 문구 낡음 |
| 15 | 등급 축 | STRATEGY §3-3 conviction 6축 | 코드 3축(conformance 6.2 NOT_READY, 결정 대기 1) | 미결 — 결정 h·STR-32 §0-2 로 grade_mult 자체가 무의미해짐 | 미결 |
| 16 | 트리거 TF | STRATEGY §3-2b M15(S08 M1) | STR-32 §2 M1(BRK)·M5(확인)·M3(MOM) · 릴리스 ada257c59 = WP2 6패키지 `OHLCV.M5` optional | STR-32(10-12~13) | M5 부분 반영, STRATEGY 표 미수정 |
| 17 | 갭 관통 leg | STRATEGY §4-1·§5-2 본문은 X10 반영됨(X 위면 계획가 즉시) | owner-decisions 03:3x "§4-1 '갭 관통 = leg 폐기' 문장을 고친다" | 반영 완료 | 일치(참고) |
| 18 | STR-32 내부 | §0-2 "거르지 않는다, 가장 낮은 등급도 0 아님" | §0-3 ⑤·owner 05:3x "점수 < 0.35 진입 안 함" | 05:3x | 둘 다 릴리스 안 |
| 19 | ACC 관련 잔재 | STRATEGY §3-4 "시장 방향 하드 게이트 = ACCUMULATE 신규 편입에만" · §9 "ACCUMULATE 물타기 예외 A/B" · §13 "ACCUMULATE 재평가 기한" · ARCH §9-3 "ACCUMULATE target-weight 12 tranche" 골든 행 | §7-2 ACC 경로 폐지(10-06), STR-23 "고치지 않는다" | §7-2 | 잔재 문구 |
| 20 | 초기 stop 버퍼 | STRATEGY §6 사이저 0.4 ATR · 1.0 ATR floor · tier 폴백 | §4-1 H = X − 0.5 ATR 쿠션(구조 없으면 미생성) · §7-1 트레일 쿠션 0.3 ATR | §4-1(구 핀 1.0.0~1.2.0 에만 남음) | 폐기 표시는 됨 |

## B. 읽지 않은 범위·불확실성

- 코드와 대조하지 않았다(설계 문서만). `[코드]` 표기는 문서의 주장이다.
- `plan/UI.md` 는 §2·§3·§5.2·§5.3 만, `plan/OPS.md` 는 항목 OPS-7·15·16·17 만, `plan/DAT.md` 는 열거한 항목과 검수 §1~6 만, `plan/MEA.md` 는 항목과 §3~7 만, `plan/S8.md` 는 A~H 본문만(‘검수 반영’ 이하 실행 묶음 절 미독) 읽었다. IMP-10·20·30·60·90·95, STR-31 본문, STR-32 §6 이하는 읽지 않았다(STR-31/32 상세는 다른 에이전트 몫).
- `cut` 으로 잘라 읽은 긴 줄(DAT-13·DAT-29·S8 D/G 일부)의 꼬리에 정정이 있을 수 있다 — 위에 인용한 수치는 잘리지 않은 부분에서만 가져왔다.
- 운영 상태(배포 `deploy.toml`, 실제 활성 패키지 집합, 예약 작업)는 열지 않았다. 문서상 "다음 릴리스" 항목이 ada257c59 코드에 들어갔는지는 확인하지 않았다(결정 h 의 문서 커밋 7a4711119 포함만 확인).
- US Shadow 명목자본 금액은 이번에 읽은 문서에서 확인하지 못했다.
