# plan/STR — 전략 배선 (`STRATEGY.md` 규칙 → Rust, 사다리 40 LIFECYCLE)

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 정의 = `PLAN.md` 머리·§0-1. 설계 원문을 길이 때문에 요약하지 않는다 — 항목 아래 들여쓴 불릿이 단계 세부다(계획 페이지가 3단으로 읽는다).
> 원칙: STR 항목은 Python 을 고치지 않고 S8 D(Rust position/capital/safety) 사양으로 흡수한다(IN-0011 §1-8, 이중 구현 금지). 현행 Python 은 S8 G 패리티 기준선으로만 남는다.

## 2. STR — 전략 배선

- [ ] STR-1 `[100·C]` 잔여: 입출금 flow-adjusted 자본곡선·HWM(`STRATEGY.md` §1, 현행 = 원장까지만 구현) · 계좌별 외부 유입(매월 시드 투입) → 계좌 총액 분모 갱신.
  - 40 D: `stock-position` capital accounting 에 `CAPITAL_FLOW_EVENT`(입금·출금·환전) 를 P&L 과 분리 기록, 자본곡선은 flow-adjusted 로 계산, HWM 은 flow 반영 뒤 갱신.
  - (IN-0023) 계좌 보존식 `cash_available + cash_reserved + deployed_cost + unsettled + fees/tax + external_flow` 를 불변식으로 검사 · cancel ack 전·UNKNOWN_RECOVERY 중 예약 해제 금지 · 음수 현금/수량 = fail-close.
  - 70: S4 리플레이 입력에 `CAPITAL_FLOW_EVENT` 포함(`STRATEGY.md` §11 버전 축 7 행).
- [ ] STR-2 `[100·C]` 자본 = KR/US 계좌 완전 독립(OWN-10, `STRATEGY.md` §1 에 코드 지점): 합산 NAV 분모·7:3·`market_band`·HWM 환율 재평가·교차 kill 판독 제거 → 계좌 총액이 분모, 상대 계좌 무지. CORE 레인·`SLEEVE_CAPITAL_BUCKET` 지평 태그 통합. 잔여: US 세션별 실현 이력·OWN-9 청산분 표시 분자 제외.
  - 10 A(완료): `MarketId` 별 `CapitalAccount` 는 서로를 모른다 — 도메인 타입에 교차 참조 필드 없음.
  - 40 D: `stock-position` `CapitalAccount{market}` 두 인스턴스, 분모 = 자기 계좌 총액(+외부 유입), kill 은 `state/runtime.sqlite` 계좌별 행(OPS-7).
  - 95 H: Python `portfolio_gates`·`market_band`·합산 NAV 코드 삭제(구 경로 OFF 와 함께).
- [ ] STR-20 `[100·C]` 본절 구조 우선(§7-1): 구조 본절 사다리 1순위 · 0.75R 폴백 · 0.35R 고정 폐지(`position_manager` ③.5). 설계 승인 2026-09-19, 집행은 S8 D 에서 순서대로.
  - 40 D: PM 정책 = `이전 상태 + 이벤트 + 알 수 있던 데이터 → 다음 상태 + intent + reason`; 본절 후보 = 구조 레벨(멀티TF S/R) 우선, 없으면 0.75R, 0.35R 상수 제거. SL 은 롱 기준 올리기만(불변식).
- [ ] STR-21 `[100·C]` Candidate Registry 객체(§3-1·§4): `candidate_id = instrument_id:strategy_id@strategy_version:structural_scope:horizon:discovery_epoch`(§3-5:151 identity 6요소, 4차 수정) · `opportunity_reason` · `originating_strategy_id/version` · `scenario_ref` · `horizon` · `revision`(thesis 객체 없음), 상태 `DISCOVERED→OBSERVING→SCENARIO_READY→CLOSED(+terminal_reason 6종, ended_at)`, 후보 파일 = Registry export.
  - 10 A(완료): `CandidateId`·`CandidateState`·`CandidateTerminalReason`·Arrow `candidates` 스키마(discovery_epoch·terminal_reason·ended_at_engine_ns).
  - 30 C: Registry = `stock-strategy` 소유, Scanner Core 는 플러그인 의미론을 하드코딩하지 않음(`STRATEGY.md` §3-5 Family 1:N).
  - 60 F: 후보 파일 export 는 Registry 스냅샷(표시·측정용, 진입 권위 아님 — `.claude/rules/security.md` 후보 계약 유지).
- [ ] STR-22 `[100·C]` 손실 한도 표시화(§8): A8·A9·A13 차단·`AUTO_KILL_ON_BREACH` 제거, `risk_sizer` dd·loss_streak·market_band 축 삭제(5축), Allocator throttle·heat clip 제거.
  - 40 D: `stock-position` safety = HARD_GATE 17종만 차단(§5-1); daily-loss auto-stop·DD/loss-streak 곱수·market-band throttle 은 관측 축(§8 표시)으로만 남김.
  - 60 F: 데스크가 표시축을 읽는다(차단 아님).
- [ ] STR-4 `[100·C]` 잔여: leg2/3 집행층 resting LIMIT(`_submit_ladder_leg2` 는 터치 후 MARKET) · 스타터만 체결 시 `total_1r`=1/3R 피라미딩 스톱 과타이트(측정 후) · reader net-R 분모 이원(진입 psr vs 재앵커 psr).
  - 40 D: 사다리 leg 는 `OrderKind::Limit` + 유효 창(트리거 밴드·시간) 밖이면 회수(`STRATEGY.md` §14 호가 기반 지정가), 미체결 leg 는 `PENDING/UNKNOWN` 원장.
  - 70: net-R 분모 = 진입 시점 planned loss 로 단일화(재앵커는 별도 지표).
- [ ] STR-14 `[100·C]` 잔여: US 사이징도 `final_size_multiplier` 경유 · ACCUMULATE 는 별도 계약(§7-2 매수 계획, grade×regime 2축만) · rr 축 `min_rr_swing` 3.0 뒤라 거의 미발화. market_band·loss_streak 는 STR-22.
- [ ] STR-23 `[100·C]` ACCUMULATE(꿀종목) 실가동 막힘 4건 — **대표님 결정 대기**(2026-09-29 실측: `ACC_HIDDEN_GEM` 배포 revision 1 ACTIVE 이나 후보 0; acc_inputs 첫 생산 KR 2,638·US 135, 스냅샷 평가 KR 241종목 전부 C·A 0, US 확정 0).
  - ① 발견 규칙 없음: 패키지에 `discovery.policy_ref` 부재 → 후보 미생성. 안 (가) 매일 acc_inputs 수집 뒤 전 종목 등급, A = 후보·B = 관찰 (나) SWING 승격만. **추천 (가)** — §7-2 편입 자격이 "A 또는 승격" 두 경로.
  - ② 필수 입력 `PROMOTION.SWING_TO_ACCUMULATE` 생산자 없음 → 항상 NOT_READY. 안 (가) 승격 입력을 A 직접 경로에서는 선택 입력으로 (나) 승격 생산자 먼저(§7-3: TP1 +1R ∧ HIDDEN_GEM ≥ 3 ∧ 시장 방향 게이트). **추천 (가) 먼저, (나)는 SWING 체결이 생긴 뒤.**
  - ③ W1 200봉 요구 vs 이력 약 69주(2025-06~). 안 (가) 패키지 요구를 §3-2 ④(완료 일봉: SMA50/150/200·252일 고가·8주 박스)에 맞춤 (나) 주봉 4년 백필. **추천 (가)** — W1 200 요구의 출처는 코드 재확인 필요.
  - ④ 조건 ② 소외의 "외국인·기관 합산 보유율" 원천 없음 → A 등급 원천 불가. 안 (가) "최근 6개월 리포트 0건 ∧ 외국인 보유율 하위 절반"으로 규칙 변경(STRATEGY §3-2 개정, 승인 필요) (나) 기관 보유율 원천 확보 (다) 유지. **추천 (가)**; US 는 13F(최대 45일 지연) 검토.
  - 결정 뒤: ①②③ 코드·패키지 수정 → Shadow 에서 KR A 등급 수·후보·트랜치 계획 실측 보고. 실거래 여부는 별도 결정.
  - 30 C: `CapitalPolicy` 에서 SWING = `RISK_BASED`, ACCUMULATE = `TARGET_WEIGHT`(12 tranche 균등, `STRATEGY.md` §7-2) 로 선언.
  - 40 D: runtime 이 `CapitalRequest` 인스턴스 생성 — 곱수 5축(§5-3)은 SWING 만, ACCUMULATE 는 grade×regime 2축.
- [ ] STR-16 `[100·C]` 잔여: US `trading_days_held` 미주입(보유 상한 US 미발화) · §7-3 승격 조건 입력이 `ManageContext` 에 없어 60일 초과 시 기본 청산 · `decide_scenario_verdict` 큐 상태 전이 미소비.
  - 40 D: `ManageContext` 를 Rust 타입으로(§7-2 논지 영향 축 포함), 세션 달력 기반 `trading_days_held` 는 `stock-data` calendar 커널(20 B).
- [ ] STR-10 `[100·C]` 잔여: §7-2 "재평가 미처리 시 신규 트랜치 정지" 집행 미배선 — `forced_agenda`(`enforced:false`) 만, 트랜치 경로가 기한을 읽지 않음.
  - 40 D: ACCUMULATE 트랜치 실행 전 재평가 기한 검사 → 미처리면 `WAIT` intent + reason.
- [ ] STR-19 `[100·C]` 잔여: live 진입 경로가 진입 유형(즉시·leg·지정가)을 운반하지 않아 FILL `reason_code` 미각인(shadow 완료) · 보유 카드 사유 미부착 · `us_order_runner` emit 미각인.
  - 40 D: `OrderIntentV1` 에 진입 유형은 `execution_mode`/`kind` + `entry_decision_id` 로 각인(`ipc_domain`), FILL 이벤트가 `reason_code` 를 원장에 남김.
- [ ] STR-7 `[R]` 진입 밴드 재교정: BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0% prior 를 실측 표본으로(S4 뒤, `STRATEGY.md` §15 [U]).
  - 70: 표본이 쌓인 뒤 prior 표 "현행값·측정값" 열로 교정(BP-7). 100 전 필수 아님.
