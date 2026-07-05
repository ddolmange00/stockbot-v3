# flow/13 — 전략 레이어 · research (자료조사 근거·출처)

> 이 stage 의 prior·이론 근거·출처. 관통 계약은 `flow/system_flow_map.md`, 구현현황은 `plan.md`.
> 전략별 상세 자료조사(출처 인용 원문) = `S00_common/research/01~04`·`S01_orb/research/`·
> `S0D_dynamic_plan/research/`. 여기는 stage 요지 + 출처 링크만(맹신 금지·실코드/원칙 대조 후 채택).

---

## 1. S00 자료조사 요지 (2026-07-02 · 상세 = S00_common/research/01~04)

**① 크립토 자매봇(내부 1차)** — 이식 패턴 4: 등급 = 사이즈 tier(차단은 하드플로어만) · scout floor
(1/8 Kelly·死의 나선 차단) · net-R cell Kelly 위생 · 2-Stage prior 규율. 수치는 전원 KR 재도출.

**② 사이징 문헌** — 등급=사이즈 이전에 자격 게이트(REJECT 먼저) · 실무 envelope 0.25~1%/스프레드
2~4배 → **prior A=1.5× / B=1.0× / C=0.5×**(base 0.5%) · Kelly 는 ¼ ceiling sanity-check 만 · 이산 3등급
(연속 점수 금지) · KR 신규 반영 = ±30% 갭 명목 캡 ≤10% + VI 슬리피지.

**③ 진입 기하** — 현 상수 3%/1.5%/1% 전부 유지 판정(반박 근거 없음) · **ORB 15분→5분이 유일 1차 직접
반박**(Sharpe 2.81 vs 1.43 · KR 개장 노이즈 미검증 → shadow 병행 측정) · 갭 분류 = ATR 배수 ·
KOSPI200 daytime reversal(KR 1차) = 대형주 갭 fade 지지.

**④ 레짐 컨텍스트** — vol-targeting 이 학술 최강(1순위 배선·Sharpe ~2배) · **BEAR = 돌파 ×0.5~0.7 감쇠**
(0 금지·소프트만) · 주도 섹터 ×1.1~1.3 · 테마 클러스터 2번째부터 사이징 체감 · 수급 = 스윙만(일간 ≈0).

**plan 확정(S00_common/plan/01)**: C급 = scout floor 0.5×(REJECT 아님) · ORB 5분 = S01 이관 · 등급 입력
5축(confluence·rvol밴드·trend·확장도·레짐 정합, 전부 실존 신호) 결정론 점수 → A/B/C. 페이즈
P0(왜곡 제거)→P1(overlay)→P2(등급 사이징)→P3(vol-target+레짐 소프트 곱셈)→P4(관리 차등 훅)→P5(검수).

> prior 검증도(원칙 A·G): ②③④ 수치는 문헌 prior — live load-bearing 금지, shadow cohort net-R 로 forward
> 보정 후 확정. ORB 5분·BEAR 감쇠는 KR 미검증 → shadow 병행 측정 대상.

## 2. Multi-Sleeve 자료조사 출처 (§system_flow_map §7 승계 · 원문 URL 보존)

- **LEAN Algorithm Framework** — 공유 universe → 독립 alpha → portfolio construction → risk → execution;
  Risk Management = 매 timeslice 재평가(트레일링 reference).
  https://www.quantconnect.com/docs/v2/writing-algorithms/algorithm-framework/overview
- **nautilus_trader** — NETTING `{instrument}-{strategy}`(종목×전략) 포지션 키잉, ExecutionEngine 이
  venue 단일합산 ↔ 전략별 가상포지션 reconcile.
  https://nautilustrader.io/docs/nightly/concepts/execution/
- **pod-shop 자본배분** — 분권 pod + 중앙 리스크, 성과로 자본 증감, 드로다운 한도시 즉시 회수,
  Kelly+risk-parity, notional dollar risk, 일/주 리밸런스.
  https://navnoorbawa.substack.com/p/how-multi-strategy-funds-generated ·
  https://oboe.com/learn/managing-multi-strategy-quantitative-funds-6kpdpu/study-guide
- **배분 방법론** — Equal Risk Contribution / Sharpe 가중 / fractional Kelly.
  https://quantpedia.com/risk-parity-asset-allocation/
- **충돌** — 브로커 레벨 합산(전략레벨 아님), 같은 티커 다전략 충돌.
  https://blog.traderspost.io/article/can-you-run-two-different-strategy-subscriptions-on-the-same-broker-in-traderspost

## 3. 근거 문서

- 2026-07-02 전면감사 5보고서(진입경로·전략구조·스캐너점수·하드코딩·측정폐회로) — 세션 기록·STATUS 커서.
- 2026-07-05 전면감사 = `flow/system_flow_map.md` §3(결함 등록부·file:line).
- 측정 백엔드: `flow/10_exit_attribution/`(trade_events→cohort net-R) — 전략별 성과 귀속 이미 배선.
- 살 프로그램(A~E) = memory `project-kr-alpha-flesh-track-20260630`.
