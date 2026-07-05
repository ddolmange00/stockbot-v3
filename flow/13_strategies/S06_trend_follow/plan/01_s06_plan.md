# S06 추세추종 스윙 — prior 구현 계획 (2026-07-05 확정)

> 근거 = `../research/01_manage_priors.md`. R1-② 다섯 번째 실값.

## 확정 값

```python
S06: stop_source=None        # ★ 자가 반증 후 철회 — 아래 결정 기록
     manage=ManageParams(tp1_r=1.0, tp1_fraction=0.25, tp2_r=2.5, tp2_fraction=0.4, trail_r=1.5)
     grade_risk_mult=None
```

| 항목 | 근거 |
|---|---|
| tp1 1R/25% | 부분익절 ≤1/3·≥1R 상한(blended-R 훼손 최소) — Wilcox 러너 보존 |
| tp2 2.5R/40%·trail 1.5R | **보간**(Wilcox 수개월 러너 ↔ Llorente 1~5일 지속) — S04(3R/2R)보다 한 단계 완화 |
| stop_source=None(철회) | **자가 반증(2026-07-05 구현 중)**: PULLBACK 진입 앵커≈support → 구조 스톱 거리 ~0.4×ATR(tier 1.5×ATR 대비 ~4배 타이트) = 오버나이트 갭 관통 형상·추세추종 느슨-스톱 실증(Wilcox 8~12ATR 무차별) 정면 배치. "바닥 사수"는 invalidation(vwap_loss)의 영역이지 하드스톱 아님. S05(단타·ORB 타이트 스톱 실증 有)와 결정이 갈리는 이유 = 보유 지평 |

## 구현: 레지스트리 값 + 핀(others 5→4·S06 값-핀·stop 해석 테스트). 사문 아님(실후보 130·단독 61).

## 잔여 위험 → 귀속
| 위험 | 해소 | 귀속 |
|---|---|---|
| 보간값 미검증 | shadow S06 cohort(단독-emit 61 모집단·n≥30 전 보류) | 11 plan §④ 환류 |
| (철회로 소멸) stop 거동 변경 없음 — S06 스톱 = 현행 tier ATR + watcher zone-floor 유지 | — | — |
| 시간손절(1~5일 근거) 미배선 | time_stop 배선 시 S06 vertical=5~7일 | 09 plan |
| BREAKOUT 동시 63건 S04 흡수(표본 반토막) | divergence cohort와 함께 관찰 — 필요 시 multi-sleeve 공존이 근본 | 13 plan §9.7·system_flow_map §7 |

## 진행
- [x] research 2트랙 → 01_manage_priors.md
- [x] 구현(manage 보간값 + stop_source 자가 반증 철회 + 핀 others 4) — 구현 중 자가 적발이 이 슬라이스의
      핵심 수확: "support 구조 스톱 = ~0.4ATR 초근접"을 커밋 전 반증(검수도 수치 재현으로 성립 확정)
- [x] 검수 v3-quant **PASS**(4렌즈 — 자가 반증 수치 성립 3.75x·S04↔S06 차등 실효 시뮬 실증·byte-identity)
      + MINOR(diff 밖) risk_sizer stale docstring 즉시 정정. self-reviewed, no cross-model.
      pytest 4898→4899·ruff clean.
- [ ] result.md = shadow 성과 후(단독-emit 61 모집단)
