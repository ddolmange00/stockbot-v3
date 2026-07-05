# S04 스윙 돌파 — manage prior 구현 계획 (2026-07-05 확정)

> 근거 = `../research/01_manage_priors.md`. R1-②(F12 inert 훅 실값) 첫 슬라이스 — 실후보 4/4가
> SWING_BREAKOUT + F2로 스윙 후보가 S04 정체성을 실제 획득 = 최대 실효 지점.

## 확정 값 (레지스트리 리터럴 = 전략 선언 SSOT)

```python
S04: manage=ManageParams(tp1_r=1.0, tp1_fraction=0.25, tp2_r=3.0, tp2_fraction=0.33, trail_r=2.0)
     grade_risk_mult=None  # 글로벌 유지(via-negativa — 등급차 확대 근거 없음·레짐 감쇠 별도 체인)
```

| 필드 | 글로벌 | S04 | 근거(검증도) |
|---|---|---|---|
| tp1_r | 1.0 | 1.0 유지 | throwback 존(+1R 부근·55% 되돌림) 소량 de-risk [중] |
| tp1_fraction | 0.4 | **0.25** | "TP1 두면 ≤1/3"·승자 보존(Odean·산술) [강(방향)] |
| tp2_r | 2.0 | **3.0** | 스윙 우측꼬리 수익원(터틀 구조) [방향 강·값 미검증] |
| tp2_fraction | 0.5 | **0.33** | runner 최대 보존 — 최종 runner 50%(글로벌 30%) [방향 강] |
| trail_r | 1.0 | **2.0** | mid-tier 2R≈3×ATR = chandelier(22,3.0) 정합·타이트 트레일 승자절단 [강/값 미검증] |

## 동반 작업 (잠재 결함 폐쇄 — 내부 조사 적발)

- `StrategySpec.__post_init__` 보강: ①grade_risk_mult 검증(키 ⊆ {A,B,C}·값 finite>0·**A≥B≥C 단조** —
  부분 dict는 명시 키끼리만 단조 검사) ②manage 존재 시 `tp2_r > tp1_r` 교차 검증(ManageParams 자체엔 없음).

## 검증 게이트

- 신규 테스트: S04 포지션 → override 값 발화(+1R TP1 25%·+3R TP2·trail 2R) · 타 전략 byte-identical 핀 ·
  검증 보강 fail-loud 3케이스(역전 grade dict·불량 키·tp2<=tp1) · conviction 등급 배수는 S04에서도 글로벌
  1.5/1.0/0.5 유지 확인.
- pytest 전체 green(4884+신규)·ruff clean·검수 v3-safety 1기(diff 한정)·`self-reviewed, no cross-model`.

## 잔여 위험 → 귀속 (공지-only 금지)

| 위험 | 해소 | 귀속 |
|---|---|---|
| 값 미검증(trail 2.0R·tp2 3.0R·fraction) | shadow cohort net-R(S04 축)로 조정 — n≥30 전 판정 보류 | 11 plan §④ 환류 절차(첫 캘리브레이션 대상) |
| trail-only 미표현(상태머신 TP1 선행 강제) | setup별 청산 분기 Stage(추세=runner)에서 구조 확장 | system_flow_map §6 ◻·13 plan |
| 타임스톱 부재(10일 prior만 확보) | time_stop 배선 시 S04 vertical=10거래일(5~15) 적용 | 09 plan(time_stop 미배선 항목) |
| KR 캘리브레이션(美 문헌 기반) | 질 필터 전제 유지 + shadow 실측 | 11 plan 환류 |
| TP1 불발 엣지(qty_open≤3 → fraction 0.25 floor 0 = breakeven 인상 기회 없음·검수 latent) | shadow에서 S04 최소 qty 분포 확인·발생 시 min-qty 가드/fraction 하한 | 13 plan §9.7 shadow 확인 합류 |

## 진행

- [x] research(내부+외부 2트랙) → 01_manage_priors.md
- [x] 구현(레지스트리 값 + grade 단조/tp2>tp1 검증 + 순환 import 해소 + 테스트 4) — pytest 4888·ruff clean
- [x] 검수 v3-safety PASS(REFUTE 5/5 기각·순환 import 8순서 fresh-interpreter 실증·trail raise-only 실코드
      확인·self-reviewed, no cross-model) — latent 2건 귀속(위 표 + 13 plan §1 절차 주의)
- [ ] result.md = shadow 성과 후(S04 cohort net-R·divergence 표본)
