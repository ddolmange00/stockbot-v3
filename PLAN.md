# PLAN — 열린 작업만

> 규칙: 열린 항목만 둔다. 닫히면 줄을 지우고 `CHANGELOG.md` 로 옮긴다. 상한 16KB. 우선순위는 이 파일 하나로만 읽는다.
> 전략 규칙의 정본은 `STRATEGY.md`. 여기의 STR 항목은 그 규칙을 코드에 배선하는 작업이다.

## 0. 큰 그림 (대표님 2026-09-15 · 09-19 — 완성 = ddol-XM 위에서 섀도우만 돌리며 전략 튜닝만 하는 상태)

모드 Shadow. 현재 커서 = `aibrain/state/STATUS.md`. 계획 페이지 = 대시보드 `/plan`(`stockbotplan.html`, 이 표를 직독). 골격 = Brain(`ARCHITECTURE.md` §1-1), 규칙 = 정답지 v2 → `STRATEGY.md`.

| BP | 목표 | 완성 기준 | 관련 ID |
|---|---|---|---|
| BP-1 | 전략·시나리오·포지션 관리 = STRATEGY 규칙 그대로. 스캔 전략 성격이 시나리오에, 관리는 시나리오북 + 시장·공시 입력으로 적응 | 지도 M절 "[계획·미구현]" 0 · 플레이북별 채점→등급→사이징 | S3-a·b·c·d, STR-1~22 |
| BP-2 | 데이터 수집 완결: 요구 입력 전축 생산자·신선도·채움률 100% | 완결성 리포트 결손 0 | DAT-0~18 |
| BP-3 | 데이터 계산 정밀: 지표마다 검산 fixture·look-ahead 감사 | 지표 검산 테스트 전수 통과 | MEA-12, MEA-4 |
| BP-4 | 통합 검수 2회(S4 전·섀도우 전환 전): 파이프라인·데이터 품질·측정·전략 | S0·S1·S2 결함 0 | OPS-9~14, LIVE-1~10 |
| BP-5 | 전략 패키지별 백테스트 하네스 | Family 1:N Strategy 레지스트리 + Scenario/PM 버전 참조 · 리플레이 · 홀드아웃 | S4, S7, MEA-10 |
| BP-6 | 파라미터 민감도: 수치가 바뀔 때 결과 변화를 표로 | 스윕 축 = 단일 배수 함수·좌표 규칙표 | S4, STR-14, STR-6 |
| BP-7 | 이론값 정리: 지표·임계마다 이론값·출처·현행값·측정값 4열(prior 표, STRATEGY §15 [U] 15건) | STRATEGY prior 표 완성 | MEA-12, STR-7 |
| BP-8 | LLM 역할 고정: 공시·뉴스 해석 → 보유 포지션 가중치 + 데스크 해석 표시만, 선정·진입·사이징 관여 0, 환각 금지 | 경계 테스트 통과 · US 비교 arm 삭제 | STR-18 |
| BP-9 | DDOL-X M 런타임 이관(ARCH §2-b): 계산 = Rust, I/O·집행·표면 = Python. 접점 = Strategy Package | 플레이북 7행 Package 화 · DDOL-X Golden parity | S7, S4 |
| BP-10 | Brain 데이터: 테마 taxonomy·섹터→종목 전파 맵(≈8,500)·Candidate Registry·Human Decision Ledger | 전파 맵 U14 · taxonomy T1 · Registry 객체 · divergence 기록 | DAT-15·17·18, STR-21, MEA-13 |

## 1. 슬라이스 순서

| # | 슬라이스 | 내용 | 승인 |
|---|---|---|---|
| S1 | 문서 재편 + `STRATEGY.md` | **완료 2026-09-14** | 승인 2026-09-14 |
| S2-A | 코드 트리 개편 | **완료 2026-09-15**(잔여 = OPS-14) | 승인 2026-09-14 |
| S2-B | US 파이프라인 단계 일치 | **완료 2026-09-15**(관리 위임·단일 NAV 게이트·kill 교차·21:00 러너 슬롯). 잔여 = STR-2·DAT-12·LIVE-10 | 승인 2026-09-15 |
| S3-a | 매매 규칙 정합 | **완료 2026-09-15**(`CHANGELOG.md`): STR-3 삭제 · STR-6 · STR-14·4·16 본체(잔여는 각 ID) | 승인 2026-09-15 |
| S3-b | 서킷·안전 | **완료 2026-09-15**(STR-5·15·12·11, `CHANGELOG.md`) | 승인 2026-09-15 |
| S3-d | 채점·LLM 역할 | **완료 2026-09-15**(STR-17·18 본체; 자연어 서술 제거는 S6) | 승인 2026-09-15 |
| S3-c | 자본·일과·회고 + STR-19 | **완료 2026-09-15**(STR-1·13·8·9·10·19 본체, `CHANGELOG.md`; 잔여는 STR-10·19·2) | 승인 2026-09-15 |
| DAT/MEA | 데이터 완결·검산 | DAT-0 완결성 감사 · MEA-12 지표 검산 → 통합 검수 1차 | S3 후 |
| S4 | 검증 3층 하네스 | Family 1:N Strategy 레지스트리 + L1 Micro → L2 Weapon(리플레이·홀드아웃) → L3 Portfolio(공유자본) + 버전 축 7 + 대조군 3종 + net R + 스윕 표 + MinBTL/DSR(§11). Python = Golden oracle, 계산 = DDOL-X M → 통합 검수 2차 → 섀도우 튜닝 | S7 병행. 순서(OWN-11): STR-2·22 → DAT-11·12·14·MEA-12 → STR-20 → S7 → S4. 착수 = 언어·도구 확정 후 |
| S7 | 전략 패키지 계약 + 컴파일러 | `STRATEGY.md` §3-5 패키지 계약 전체 + 계약 코드 SSOT(`shared/contracts/semantic_abi`, import-time 가드) + 제한 문법 컴파일러 + Registry(STR-21) + Golden fixture. acceptance = **S04 + ACCUMULATE 같은 계약 5사례** + Plug-and-Play 7. HOT 스트림은 하위 분리 | S4 병행 |
| S6 | 데스크 v2 시장 맵 캔버스 + LLM 축소 | `ARCHITECTURE.md` §2-c: Svelte 5·Motion·deck.gl·DuckDB-WASM·Arrow WS 스택, 6단계(정적 맵 → 실시간 → 테마 계층·끌어놓기 → 전파 간선 → 예측 밴드 → 화면 family 흡수). 자연어 서술 템플릿화(LLM 0)·Ollama 종료 | S3~S4 뒤(①② 먼저 가능) |
| S5 | 토스 주문 경로 | 브로커 중립 주문표 → 토스 주문 API 어댑터. safety 감사·Live 게이트(§6) 전제 | 대표님 2026-09-14 "실거래 들어갈 때" — S4 뒤 |

## 2. STR — 전략 배선 (`STRATEGY.md` 규칙 → 코드)

- [ ] STR-1 잔여: 입출금 flow-adjusted 자본곡선·HWM(§1, 원장까지만 구현) · 계좌별 외부 유입(매월 시드) → 계좌 총액 분모 갱신.
- [ ] STR-2 자본 = KR/US 계좌 완전 독립(OWN-10, `STRATEGY.md` §1 에 코드 지점): 합산 NAV 분모·7:3·`market_band`·HWM 환율 재평가·교차 kill 판독 제거 → 계좌 총액이 분모, 상대 계좌 무지. CORE 레인·`SLEEVE_CAPITAL_BUCKET` 지평 태그 통합. 잔여: US 세션별 실현 이력·OWN-9 청산분 표시 분자 제외.
- [ ] STR-20 본절 구조 우선(§7-1): 구조 본절 사다리 1순위 · 0.75R 폴백 · 0.35R 고정 폐지(`position_manager` ③.5). 설계 승인 2026-09-19, 집행은 설계 완성 후 순서대로.
- [ ] STR-21 Candidate Registry 객체(§3-1·§4): 큐 키 `(symbol, playbook)` → `candidate_id + opportunity_reason + originating_strategy_id/version + scenario_ref + horizon + revision`(thesis 객체 없음), 상태 `DISCOVERED→OBSERVING→SCENARIO_READY`, 후보 파일 = Registry export.
- [ ] STR-22 손실 한도 표시화(§8): A8·A9·A13 차단·`AUTO_KILL_ON_BREACH` 제거, `risk_sizer` dd·loss_streak·market_band 축 삭제(5축), Allocator throttle·heat clip 제거.
- [ ] STR-4 잔여: leg2/3 집행층 resting LIMIT(`_submit_ladder_leg2` 는 터치 후 MARKET) · 스타터만 체결 시 `total_1r`=1/3R 피라미딩 스톱 과타이트(측정 후) · reader net-R 분모 이원(진입 psr vs 재앵커 psr).
- [ ] STR-14 잔여: US 사이징도 `final_size_multiplier` 경유 · ACCUMULATE 는 별도 계약(§7-2 매수 계획, grade×regime 2축만) · rr 축 `min_rr_swing` 3.0 뒤라 거의 미발화. market_band·loss_streak 는 STR-22.
- [ ] STR-16 잔여: US `trading_days_held` 미주입(보유 상한 US 미발화) · §7-3 승격 조건 입력이 `ManageContext` 에 없어 60일 초과 시 기본 청산 · `decide_scenario_verdict` 큐 상태 전이 미소비.
- [ ] STR-7 진입 밴드 재교정: BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0% prior 를 실측 표본으로(S4 뒤).
- [ ] STR-10 잔여: §7-2 "재평가 미처리 시 신규 트랜치 정지" 집행 미배선 — `forced_agenda`(`enforced:false`) 만, 트랜치 경로가 기한을 읽지 않음.
- [ ] STR-19 잔여: live 진입 경로가 진입 유형(즉시·leg·지정가)을 운반하지 않아 FILL `reason_code` 미각인(shadow 완료) · 보유 카드 사유 미부착 · `us_order_runner` emit 미각인.

## 3. DAT — 데이터 (가설이 있는 것만)

- [ ] DAT-14 완결성 리포트 결손 해소(`data_completeness.v1`, KR actionable 54/96·US 25/63): ① `MANAGE_DECISION` 에 `ManageContext` 22축 미각인 ② 시나리오 `target/rr` 90% null 사유 미각인 ③ `entry.rvol_band`·`spread_bps` 각인 부재 ④ `premarket_low` INTRADAY 40% 실채움 — S07 `absent` 재판정(STR-17) ⑤ US 후보 `scenario_*` 각인 없음.
- [ ] DAT-1 외국인·기관 순매수의 **종목 단면** 예측력 자체 검증(외부 문헌 부재). 통과 전 가중 0(구 AB-0002·S12-c).
- [ ] DAT-2 섹터 RS 수치축(대표님 2026-09-15): 종목→섹터 매칭 후 섹터별 구성종목 수익률 평균(KRX 지수 불요, 일변화율). 대조 소스 = 아카이브 index_bars·KIS `FHPUP02140000`.
- [ ] DAT-3 KIS 신용잔고 일별추이 provider(구 RD-8.11①). 반대매매 압력 가설. 나머지 4종(ETF NAV·배당일정·체결강도·우선주 괴리)은 STR-9 배당일정만 취함.
- [ ] DAT-4 MOTIE/관세청 수출 → 섹터 지수 선행 상관 백테스트(release-date PIT). 통과 전 보조 배점만(구 SH-9.3).
- [ ] DAT-5 공매도 금지 4구간(`STRATEGY.md` §2) 레짐 단절 표기를 측정 산출물에 명시(구 SH-5.6).
- [ ] DAT-6 KR 일봉 백필 잔여 34세션(381/415, KRX 서버측 장애 재시도).
- [ ] DAT-7 SC-2 잔여: raw_factors momentum 3키 부활·스냅샷 1.7MB/일 retention 등록.
- [ ] DAT-8 US 실적·추정·애널리스트·감성 축(Bigdata·Alpaca 실측 = `STRATEGY.md` §9): CONTEXT_ONLY, UNKNOWN≠0, `BIGDATA_API_KEY` 필요. 승인 2026-09-14.
- [ ] DAT-15 섹터→종목 전파 맵(§9, BP-10): 일봉 원장으로 `empirical_transmission` 산출, `business_relationship` 과 분리, KR↔US 방향 edge. U14 전 가중 0.
- [ ] DAT-16 US 옵션·short flow 역할 검증(U13) — 가설 있는 feature 만. **DAT-17** 원천×온도×역할 배정 = `STRATEGY.md` §9 반영 완료(결정 a~f 2026-09-19); 잔여 = Form 4·FINRA 스캔 경로 승격 · 백업 키 5종 배선(`docs/research/2026-09-19-data-plane/providers-backup.md`).
- [ ] DAT-18 테마·관계 taxonomy v1(`STRATEGY.md` §3-6, `data/knowledge/theme_taxonomy.v1`): T2 섹터(자동) → T1 테마 seed ≈30(lock 아님, `theme_id` 안정·registry ≠ ABI; 초안 대표님 검토 → 조사원+LLM 추출) → T0 간선. `valid_from` PIT · 월 1회+공시 트리거 재분류 큐 · `THEME_SCREEN` 태그 · U15.
- [ ] DAT-9 KIS 벌크 다중종목 시세 구분 검증.
- [ ] DAT-10 데이터 신선도 임계 실분포 보정·live 경로.
- [ ] DAT-11 이벤트성 원천 `available_at` 계약(공시·뉴스·실적·매크로·8-K, 봉은 `pit_cutoff` 유지): DART 접수 시각 없는 당일 공시 00:00 stamp 룩어헤드 수리 → `available_at ≤ decision_at`, 시각 없으면 다음 세션부터(codex S0) · SEC `acceptance` = `available_at`.
- [ ] DAT-13 배당락일 provider 부재(`holding_events.v1` 배당락 = ABSENT): KR = KRX 기준일·DART 배당결정 공시 파싱, US = Massive corporate actions.
- [ ] DAT-12 US 섀도우 진입 시점 spread·RVOL 입력 부재 → `RiskEngine` 전체 체인을 US 에 적용 못 함(S2-B 는 `portfolio_gates` 4판정식만). 생산자 후보 = Alpaca 스냅샷(호가 포함, 100종목 ≈1s) — 검증 시작(2026-09-19).

## 4. MEA — 측정

- [ ] MEA-1 conviction A등급 도달률 실측.
- [ ] MEA-2 강등·loose 사유 디스크 영속.
- [ ] MEA-3 슬리피지 분해 영속.
- [ ] MEA-4 ASOF 태그 무한 카디널리티 → provenance 필드 이관(구 F3, quant).
- [ ] MEA-5 tag_edge 데스크 카드.
- [ ] MEA-6 잔여: narrative_coverage 분자·정산기·COUNTER_TREND registry 등록.
- [ ] MEA-7 DK-16 이벤트 창 forward 성과 비교(조정은 측정 후).
- [ ] MEA-8 DK-17 국면 판정 정산기(+5/+21 세션)·US SPY 축.
- [ ] MEA-9 S11 US 역행 강도 발화 분포·`min_symbols/min_down_days` 적정성.
- [ ] MEA-10 SB-4: replay 산출 라이브 덮어쓰기 가드·resim n=0 위장·"LIVE funnel" 라벨·`/api/shadow` 소비자 0. S4 선행.
- [ ] MEA-11 DK-8 잔여: shadow deny 원장 스탬프·us_shadow_book 무배선·사다리 스탬프 누락·번들 2-writer TOCTOU.
- [ ] MEA-12 지표 검산(대표님 2026-09-15): 지표마다 기준값 fixture(수작업 계산·문헌 예제)로 단위 테스트 + look-ahead 감사(완료봉·as_of)를 quant-reviewer 가 1회 전수. 결과 = STRATEGY prior 표(BP-7) 의 "현행값" 열.
- [ ] MEA-13 Human/Brain cohort(§11·§14): 토스 수동 체결 → `HUMAN_DECISION_EVENT` + Brain intent 스냅샷 + divergence, Decision/Outcome Quality 분리.
- [ ] MEA-14 관측 5축(`ARCHITECTURE.md` §8) + 유효 베팅 수·섹터 합산 노출 표시(§8 표) — `gate_funnel.v1`·`data_completeness.v1` 확장.

## 5. OPS — 운영·표면

- [ ] OPS-1 실가동 잔여: typed verdict·정책 계보 지문·fixed 모드 재판독·match-set 동결 어휘·US perf reader 파티션 대조·why-not 참여율.
- [ ] OPS-2 관측 잔여: US approval/scenario gaps 출력·job submit 실패 사유·`candidate_file_expired` 노이즈.
- [ ] OPS-3 잔여: operator 마커 TTL·bars_held 과소계상·close-confirm 스킵 마커·자본곡선 장외 기록·KIS 휴장 달력 prod.
- [ ] OPS-4 DK 실가동 확인: 즉시 드레인·실 job 렌더·toss 폴러 주말 판정·sessionChip.
- [ ] OPS-5 S10 잔여: `_PremarketPlanPublisher` 연속 실패 통지·salt 원천 보류.
- [ ] OPS-6 소형 수리 묶음: 체결/미체결 UX 라벨·`improvement_loop` 도움말·SB-4 티켓 5건·미장 축 blank_reason·`test_surface_export` stub·`/api/improvement` 미소비.
- [ ] OPS-7 kill 파일 경로 split-brain 봉쇄(절대경로 또는 `KILL_SWITCH_PATH`).
- [ ] OPS-8 KP-4.1 코스피/코스닥 TR 지수 ISCD probe(owner 게이트).
- [ ] OPS-9 주석·docstring·desk.html 의 구 경로(`trade/`·`us_trade/`·`flow_V2/`) 포인터 제거 — OPS-14 와 함께.
- [ ] OPS-13 US shadow 테스트 실원장 폴백: run_tick 계열 `US_DATA_*_DIR` 미주입 → conftest 가드 — tmp 주입 수리.
- [ ] OPS-14 S2-A 후속: SPLIT_LATER 19파일 분리(`surface_export` app 참조·`core_rebalance` 러너 루프·재수출 `__init__`), 역행 간선 106건/28쌍 → `test_layer_boundary` 확장, 구 경로 포인터 제거(OPS-9 통합).
- [ ] OPS-10 낡은 docstring 수리(`shared/contracts/candidate_schema` 등 구 계약 서술) — OPS-14 와 함께.
- [ ] OPS-15 런타임 SLA 계측(`ARCHITECTURE.md` §2-b): 관리 틱이 풀스캔에 막히는지 POSITION/REACTION/THROUGHPUT 지연 → 우선순위·세션 엔진 입력.
- [ ] OPS-16 보존·월간 아카이브(ARCH §6): SEC 세대 1+1 보존·캐시 TTL(즉시, ≈9GB) · 보존 3등급 · 월 컴팩션(Parquet) → 월간 요약(대시보드 과거 기록) → checksum·restore-test → Google Drive(credential 승인) → 검증 후 로컬 삭제.

## 6. LIVE — 실거래 게이트 (전부 통과 + 대표님 명시 승인 전 실주문 0)

- [ ] LIVE-1 발주 TR_ID 현행화(`TTTC0802U` → `TTTC0012U` + `EXCG_ID_DVSN_CD`) KIS 문서 대조.
- [ ] LIVE-2 두 장부 명목 현금 이중 계산 → 현금 예약(STR-2 로 구조 해소 여부 확인) · core 집행기 kill_switch 연동.
- [ ] LIVE-10 `us_order_runner` open-risk 집계 현재 스톱 기준 → 진입 동결 R 통일 · 일손실/DD 임계는 STR-22 표시화에 맞춤 · US kill 경로 cwd 상대 → 절대화.
- [ ] LIVE-3 집행 권한 모드 5종(`STRATEGY.md` §14)·쓰기 파티션·부트 가드 계약(현재 live/counterfactual 2종). 운영·전략 게이트 분리 승격.
- [ ] LIVE-4 실잔고·주문가능현금·미체결·체결·취소 조회 + would-submit 영속 + parity + 수동 체결 Human Ledger 귀속(MEA-13).
- [ ] LIVE-11 가격·브로커 truth 단절 시 보호 정책(S5 전): 신규 진입 금지 + 브로커측 보호주문 검증(stop-market vs market·갭·장외), 복구 후 PM 복원.
- [ ] LIVE-5 부분체결·응답유실·중복응답·재시작·unknown fail-closed 실증 · env 전환 preflight·rollback.
- [ ] LIVE-6 live 관리루프 세션 게이트 전면화.
- [ ] LIVE-7 포지션 ↔ `originating_scenario_id/revision` 단일 귀속 · confirmation/block/invalidation/expiry 분리 fail-closed 검증.
- [ ] LIVE-8 사전 고정 기준 통과: Shadow 표본·국면·net 성과·MDD(Tier 2 = `STRATEGY.md` §11) · 무인운영 안정성(가용성≥99%·heartbeat 단절 0) · live-dry-run parity.
- [ ] LIVE-9 점화 직전 safety-auditor + 외부 모델 교차 검수 + 최소 시드·종목당 한도·일손실·DD·동시 포지션 확정 + 대표님 승인.

## 7. OWN — 대표님 결정 대기 (각 "내가 못 하는 이유")

(열린 결정 없음 — OWN-1~11 은 `CHANGELOG.md`.)
