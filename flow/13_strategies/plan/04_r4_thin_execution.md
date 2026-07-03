# R4 — 실행 얇게 구현 스펙 (a: 위임·orphan·배선순서 / b: 충실도 비대칭 5건)

> R-트랙 SSOT = `docs/phases_detail.md` §R. 불변식 ②(실행은 전략을 모른다) 집행 + R3-f1 이월.
> 작성 2026-07-03 (Fable). R4-a = 이 문서로 즉시 구현. R4-b = 비대칭 5건 실측 grounding 후 별도.

## R4-a-1 — order_loop EOD 인라인 분기 → L1 위임 (기본 byte-identical)

- 현행: `order_loop._tick_protect`(~:2646-2664)가 `resolve_strategy_id(position.strategy_id)` 후
  `.eod_flatten` 속성을 직접 해석 — 실행 계층이 전략 스펙 필드를 아는 구조(불변식 ② 위반 지점).
- 정정: `engine/strategy/strategy_spec.py`에 순수 함수 `eod_flatten_enabled(strategy_id: str | None)
  -> bool`(None/미등록=False) 신설 → order_loop·shadow `consider_eod` 양쪽이 이 함수만 호출
  (스펙 필드 직접 접근 제거). 반환 semantics 현행과 완전 동일 — 게이트: 관련 기존 테스트 무수정 green.

## R4-a-2 — R4-orphan: evict = 강제 청산 이벤트화

- 명세 = `docs/phases_detail.md` §R R4-orphan 항목(2026-07-03 대시보드 진단 세션 등재)이 SSOT —
  그대로 집행: `_restore` evict 경로(shadow_lifecycle.py `shadow_book_restore_evict_no_strategy`)가
  book 제거만 하고 TRADE_CLOSED 미emit → trade_events orphan(영구 OPEN) 발생.
- 정정: evict를 flatten 계열(`EXIT_SIGNAL`+exit FILL+TRADE_CLOSED, shadow_lifecycle.py:1143-1179
  패턴)로 typed 사유 `EVICTED_NO_STRATEGY` emit. **alpha-excluded 분류 필수**(전략 부재 leg 손익이
  cohort net-R 오염 금지 — R1 sink governor 매핑과 정합, exit_reason_map 확인). 체결가=복원 시점
  가용 최선 관측가(last_seen_price·부재 시 entry가 — 날조 금지·사용 소스 이벤트에 명기).
- 테스트: evict 로그 1:1 대응(evict n건 → TRADE_CLOSED n건)·orphan이 build_closed_trades에서
  OPEN으로 안 남음·alpha_eligible=False.

## R4-a-3 — R3-f1: plans 틱을 manage 앞으로 (live 체결 순서 정합)

- 근거(R3 재검 잔여 S2): 한 틱 full gap-through(leg1 체결 후 leg2→plan_stop 밴드 관통) 시
  `_run_shadow_step`이 manage 먼저 실행 → stop-out·plan reap → leg2 fill 미저널(leg2 몫 손실 과소).
  live에선 resting BUY LIMIT이 하락 경로에서 **스톱보다 먼저** 체결됨(limit가 > plan_stop 불변식).
- 정정: `observe_loop._run_shadow_step`에서 plans 처리(현 step 2.5)를 manage(step 1) **앞**으로
  이동. 안전 논거(구현자가 테스트로 재확인): ①TP1↔leg2 동시 발화 불가(price가 entry 위/아래 동시
  불가) ②plan-entry(leg1)가 manage보다 먼저여도 manage는 같은 패스에서 여전히 실행(청산 기아 없음)
  ③consider_plan 내부 fill→reap 순서(R3 수정)는 불변.
- 테스트(핵심): **배선 순서 기준 통합 테스트** — `_run_shadow_step`(또는 observe_once) 경유로
  leg1 체결 상태에서 한 틱 gap-through → leg2 FILL 저널 + 같은/다음 패스 stop_hit TRADE_CLOSED
  (q1+q2)·총손실≤1R. 기존 행4 직접호출 테스트는 유지하되 배선 테스트가 실경로를 핀.

## R4-b — shadow 충실도 비대칭 해소 (2026-07-03 실측 grounding 완료 — 스펙 확정)

> 실측(researcher·file:line): live daily_pnl = realized+unrealized MTM(`order_loop._compute_mtm`
> :1856-1890) vs shadow realized-only(`_entry_risk_gate_blocked`:388) · live gross = 시가평가 우선
> (`capital_accounting.compute_gross_exposure`:33-109, snap.price→last_price→current→avg 폴백) vs
> shadow entry_price 고정(:403-405) · live equity = 실계좌 조회(sync :2400-2403) vs shadow 고정
> 명목+realized만(:305-308,:393) · anticipatory = live ledger transient(RuntimeState에 필드 없음
> — 재시작 유실)·shadow D7 왕복 · low_liquidity = live `_chk_liquidity`(risk_engine.py:341-346)
> hard-block vs **shadow 3 진입경로 전부 부재**(grep 0건·disclosure_block만 미러).

- **b-1 (mark-to-market 회계 정합 — ①②③ 통합)**: shadow에 순수 helper `_unrealized_mark_krw()`
  = Σ(last_seen_price − entry_price)×qty_open (priced 포지션만·미관측=0 honest) 신설 →
  ⑴ daily_pnl_pct = (realized_net_today + unrealized) / eq_base (live `_compute_mtm` 미러)
  ⑵ gross committed = 보유분 last_seen_price 우선 시가평가(부재 시 entry_price 폴백 — live 폴백
  사다리와 동형) ⑶ eq_now = eq_base + realized_net_total + unrealized. 게이트 임계·순서 무변경
  (입력값 충실도만 정정). 테스트: 미실현 드로다운 중 daily-loss 게이트 발화(realized-only면 통과
  했을 케이스)·보유 상승 시 gross 캡 조기 발화·기존 게이트 테스트 회귀 0.
- **b-2 (low_liquidity 미러)**: 진입 3경로(consider_entry·consider_arm_limit·consider_plan_entry)에
  disclosure_block과 동형으로 `"low_liquidity" in candidate.risk_flags → 거부` 추가(리젝 사유
  typed). live라면 안 샀을 저유동 trade의 cohort 오염 차단.
- **b-3 (anticipatory streak — 문서화만)**: live transient·shadow durable은 정직한 근사 차이로
  유지(양쪽 안전 방향). live RuntimeState에 anticipatory 영속 추가는 order-path 저장 스키마 변경
  → **라이브 점화 전 체크리스트 등재**(01_r1_identity.md §검수 결과 S3-4와 동급) — 이번 스코프 아님.

전부 shadow 전용(order_loop/RiskEngine 무접촉). 게이트: 기존 shadow 게이트 테스트 회귀 0 + 신규
발화 케이스 테스트. R4-a 커밋 후 착수(같은 파일 직렬화).

## 경계 (R4-a)

- order_loop 접촉 = R4-a-1의 호출 치환 1지점만(행동 byte-identical). RiskEngine·kill_switch 무접촉.
- R4-a-2/3 = shadow·observe 전용. 완료 = pytest 전체 green(baseline 4864)+ruff — order-path 검수.
