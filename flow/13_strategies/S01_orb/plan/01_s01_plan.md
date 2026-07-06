# S01 구현계획 — ORB 돌파 전략 (2026-07-03)

> 입력 = research ⓪(S00-03 §1 SSRN 원문)·①(KR 특화)·②(내부 경로). prior-first: 전 수치 즉시
> shadow 배선·cohort 조정. Q2·Q3 는 order-adjacent → v3-safety-reviewer(+필요시 deep-review 렌즈).

## 0. 확정 결정 (research 종합 — 근거 각 1줄)

1. **orb_high 트리거 레벨 = 5분 레인지로 채움**(15분에서 교체): Zarattini(Sharpe 2.81 vs 1.43)+
   Kim2022(첫 10분 σ 하루 최대·L자형) 독립 2중 수렴. **15분 레인지는 `orb_high_15m/orb_low_15m`
   측정 레벨로 병행 스탬프**(층화 측정·watcher 무접촉). → A/B 슬롯 경쟁 문제(5m 상시 선점) 자체가
   발생하지 않음(primary 단일·15m 은 측정 축).
2. **S03 전략 분리**: S03 이 단타+스윙 playbook 을 한 전략에 묶고 있어 단타 전용 규칙(EOD)을 못 실음
   → `S03d_pullback_day`(INTRADAY_PULLBACK_RETEST)·`S03s_pullback_swing`(SWING_PULLBACK_BUY)로 분리
   (playbook↔전략 1:1 유지·의미상으로도 별개 전략).
3. **EOD 하드컷 = 15:19**(research ① Q3): 연속체결 내 청산·동시호가 반전(−0.0267%) 회피.
   단타 전략(S01·S02·S03d·S05) `eod_flatten=True`, EVENT(S07·S08)·스윙은 False(측정 후 재검).
4. **손절 = 구조 레벨 기반(대표님 2026-07-03 [[feedback-dynamic-entry-exit-20260703]] 반영·정정)**:
   S01 의 1차 손절 기준 = **orb_low(레인지 하단 = 구조 지지)** − 소버퍼, ATR 은 폭 상한 sanity
   (paper 0.10×ATR 는 대조 prior 로 강등). 구현 = 사이저 support_floor 에 orb_low 운반... ⚠️ 단
   현 support_floor 는 lowering-only(더 깊게만)라 "타이트하게 올리는" 구조 스톱은 신규 훅 필요 —
   전략별 stop 소스 오버라이드(`stop_source="orb_low"`)로 설계. 상세·일반화는 S0D 트랙(전 전략
   공통 구조 스톱 레이어)과 정합 후 확정. 전략 값은 StrategySpec 코드 상수(선언의 일부), 글로벌
   노브만 env.
5. **09:06 스캔 슬롯 추가**: 현 첫 장중 스캔 10:00 은 09:05 레인지 확정 직후~10:00 돌파를 통째로
   놓침(ORB 황금 구간). restart_bot 스케줄러에 09:06 INTRADAY_HOT 슬롯 추가(분봉 6개로 5m 레인지
   산출 가능·research ②). 10:00/11:30 유지.
6. **v1 범위 제외(백로그)**: 첫5분 RVOL(베이스라인 persist 만 시작·warm-up 14일)·갭 층화 필터
   (측정 태그만)·레인지폭 함수 손절(0.10×ATR 측정 후). **probe 1건 선행**: 09:00 봉 auction 물량
   할당·stck_cntg_hour 라벨(다음 장중 1회 — Q1 구현과 병행 가능·RVOL v2 전제일 뿐).

## Q0 — orb 레벨 producer 배선 (선결 결함·scanner-side)

- [x] ✅(2026-07-03) `intraday_vote()` key_levels 에 5m 레인지 `{"orb_high","orb_low"}` 배선
  (`compute_orb(bars, IntradayParams(orb_range_end=time(9,5)))`) — **현재 producer 0 으로
  INTRADAY_ORB 트리거 dead 인 결함의 수정**. 15m 결과는 `orb_high_15m/orb_low_15m`(KeyLevels
  additive 필드+writer/parse) 측정 스탬프.
- [x] ✅ degenerate = compute_orb 기존 가드(high<=low→None) 재사용·**자격 게이트 추가**(마지막 연속체결가 ∈ [하단, 상단x1.035]에서만 진입권한 — PLAYBOOK_ORDER 1순위 hijack 차단)·도지 스킵은 롱-전용이라 v1 미적용(docstring 정직 명기). +잠재 결함 수정: derive_scenario 음수 stop 후보 사전 가드(crash→honest None).
- 검증: 레인지 산출 분기표(5m/15m·봉 부족·도지)·writer 왕복·pytest.

## Q1 — 09:06 스캔 슬롯 (스케줄러)

- [x] ✅(2026-07-03) restart_bot.sh `orb0906|intraday|0906|1000` 슬롯 추가(윈도우=10:00 슬롯 전까지·기존 dedup/catch-up 게이트 재사용). ⚠️ 실행 중 스케줄러는 재시작 시 반영.
  분봉 6개 시점 — provider max_pages 여유 확인됨(research ②).
- 검증: 스케줄러 유닛(있으면)+스크립트 문법·dry-run.

## Q2 — S01/단타 전략 값 + EOD 하드컷 ✅ 완료(2026-07-03·`0a435f1`+`96acdd9`)

- [ ] StrategySpec 필드 추가: `eod_flatten: bool = False`·`stop_atr_mult: float | None = None`
  (None=글로벌 tier 배수). S03 → S03d/S03s 분리(레지스트리·firewall 핀 갱신 동커밋).
- [ ] 사이저 오버라이드: `size_long(..., atr_mult_override: float | None = None)` — 호출부(order/
  shadow)가 `resolve_strategy(...)`.stop_atr_mult 전달. **stop 이 타이트해지는 방향만 존재**
  (0.10<tier 배수) — lowering-only 원칙과 무충돌(진입 시점 초기 stop 선택).
- [ ] EOD flatten(루프 레벨·stale-protection 선례 동형): `now_kst >= 15:19 ∧ spec.eod_flatten` →
  전량 시장가 청산. live=order_tick PROTECT 루프·shadow=`_run_shadow_step` step-1 인근.
  ExitReason 신설 여부는 기존 enum 확인 후(재사용 우선). env `EOD_FLATTEN_HHMM=1519`(글로벌 노브).
- 검증: 분기표(15:18/15:19/휴장/스윙 무접촉/복원 포지션)·order_loop 무접촉 항목 확인·
  **v3-safety-reviewer**(신규 강제청산 경로 = order-path).

## Q3 — 측정 축 + 첫5분 vol persist

- [ ] 진입 스탬프: orb 레인지폭 %·15m 레벨 대비 위치·갭 크기(있는 신호로) → feature_snapshot/raw.
- [ ] 첫5분 거래량 일별 persist(스캔 시 1줄 append — RVOL v2 베이스라인 축적 시작·소비자는 v2).
- 검증: 스탬프 왕복·persist 파티션 규약(log_partition 재사용).

## Q4 — 검수·result

- [ ] v3-safety-reviewer(Q2 diff)·narrow(“EOD flatten 은 eod_flatten=True 전략의 포지션만 건드린다”)
  → 반영 → `S01_orb/result.md` 박제 → OVERVIEW S01 🟢.

## 정직 한계 (v1)

- **커버리지**: 후보는 09:06/10:00/11:30 스캔에서 생성 — 09:05~09:06 사이 즉시 돌파 일부와 스캔
  간 신규 셋업은 여전히 놓침(근본 해소 = 웹소켓/장중 재계산 트랙).
- KR ORB 직접 실증 공백 → 성과 주장 없음, shadow cohort(S01 setup×grade net-R)가 판정자.
- ~~09:00 봉 auction probe 미확정(RVOL v2 전제)~~ → ✅ 2026-07-06 장중 실측 확정(research
  01_kr_specifics.md Q5: 동시호가=첫봉 포함·`stck_cntg_hour`=봉 시작·hazard 3건).


## 라이브 점화 게이트 확인 항목 (Q2 검수 S3 defer·2026-07-03)

> v3-safety-reviewer Q2 PASS(S0/S1/S2 없음). 아래 2건은 라이브 점화 前(소액+kill-switch+셰이크아웃
> 입회) 재확인 — shadow-only 현 단계엔 잠복(무영향):
> 1. **장후 시각 상한(S3)**: eod_flatten_due 는 상한 없음 — 15:20+ 틱에 잔존 단타 포지션(working
>    order로 15:19 deferred분)이 있으면 마감 동시호가/장후로 MARKET SELL(체결 or reject→UNKNOWN
>    escalation). order-loop 스케줄러 윈도우가 15:20+ 틱을 막는지 점화 前 확인(또는 EOD 상한 추가).
> 2. **마이그레이션 경계(S3)**: 구 코드가 `S03_pullback` 으로 stamp 한 잔존 포지션은 재기동 시
>    strategy_id→None → EOD 미적용(오버나이트). 점화 前 잔존 포지션 유무 확인(있으면 1회 restore-map).
> 검수 반영 완료(S3 2건): consider_eod per-symbol 격리 + priced EOD spread-aware slippage.


## Q3 완료 (2026-07-05·/loop 10회차) — S01 result 박제의 마지막 코드 잔여 해소
- 측정축 스탬프 3종(orb_range_pct[분모 orb_low 정규화 — 시가 부재 대안·docstring 정직 기록]·
  vs_orb15[15분 레인지 미완성 시 구조적 None = look-ahead 무결 검증]·gap[기존 GAP_FOLLOW 재사용]) +
  첫5분 vol persist(`shared/first5m_volume/`·dated jsonl·retention c90·run_id 각인).
- 검수 v3-quant PASS(look-ahead/측정오염/persist 방화벽/honest-None/byte-identity 5렌즈 무결).
  self-reviewed, no cross-model. pytest 4902→4914.
- **잔여 lock 2(공지-only 금지 귀속)**:
  - [x] **월요일 probe ✅(2026-07-06)**: 09:00 첫봉 = 동시호가 포함 실측(Σ분봉≈acml_vol·첫봉 4~8x)
    → `KR_AUCTION_IN_FIRST_BAR=True` 실값화(first5m_volume.py 상수·scan_orchestrator 주입·테스트 2건
    갱신). 상세 = research 01_kr_specifics.md Q5.
  - [ ] **v2 RVOL 소비자 스펙에 (date,symbol) dedupe 명기**(검수 S3-1 — intraday 스캔 3슬롯이 값-멱등
    중복 행 생성·행-멱등 아님. 소비자 구현 슬라이스에서 dedupe 1줄 필수).
- result.md 박제 = shadow 성과 후(이제 코드 잔여 0).
