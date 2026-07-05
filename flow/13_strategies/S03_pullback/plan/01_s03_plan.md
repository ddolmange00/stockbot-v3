# S03 눌림(단타/스윙) — prior 구현 계획 (2026-07-05 확정)

> 근거 = `../research/01_manage_priors.md`. R1-② 네 번째 실값. **범위 = S03s만** — S03d는 디텍터
> 부재(emit 0)라 값 채우면 사문(사문 선언 금지) → 디텍터 신설 슬라이스로 백로그 귀속.

## 확정 값 (S03s = SWING_PULLBACK_BUY)

```python
S03s: manage=ManageParams(tp1_r=1.0, tp1_fraction=0.6, tp2_r=1.5, tp2_fraction=0.5, trail_r=1.0)
      stop_source=None(유지)  ·  grade_risk_mult=None
```

| 항목 | 글로벌 | S03s | 근거(검증도) |
|---|---|---|---|
| tp1_fraction | 0.4 | **0.6** | 눌림 = 고승률·저RR 평균회귀(QS 82%·RR 0.83) — 빠른 다량 익절이 프로파일 정합 [B·2수렴] |
| tp2_r | 2.0 | **1.5** | 이익 첫 며칠 집중·6bar 후 손실 전환(Alvarez) — 2R 대기는 EV 누수 [B] |
| tp1_r/tp2_fraction/trail_r | 1.0/0.5/1.0 | 동일 | 차등 근거 없음(via-negativa)·잔량 trail = "지지 위 유지" 조건부 러너의 근사 |
| stop_source | None | **None 유지(결정)** | 사다리=자체 plan_stop 소유(무효과)·단일 경로=watcher zone-floor 기작동·설정 시 lowering-only→무조건 거동 변경인데 버퍼 실증 부재(통설 기각됨) |

**S03d 처분**: 레지스트리 무접촉(글로벌 유지) — **"intraday 눌림 디텍터 신설" 백로그 등재**(arm 윈도우
prior 개장 30~60분·VWAP형 11~13시 = 설계 입력·research §1 보존). 카탈로그 표에 "디텍터 부재" 정직 표기.

## 구현 명세 (소규모 — 레지스트리+핀)

1. `strategy_spec.py`: S03s에 manage 위 값(근거 주석 포함).
2. 테스트: ①S03s override 사다리 차등(+1.2R에서 60주/100·+1.7R TP2 발화 — 글로벌 +2R 대비 앞당김)
   ②manage None 핀 갱신(others 6→5·예외 S02/S03s/S04/S05) ③S03d는 None 유지 핀(사문 방지 대칭).

## 잔여 위험 → 귀속

| 위험 | 해소 | 귀속 |
|---|---|---|
| 값 미검증(0.6/1.5R — 지수 실증의 개별주 이전성 포함) | shadow S03s cohort(n≥30 전 보류) | 11 plan §④ 환류 |
| 60/40 사다리 배분 미검증 | 50/50 A/B = TRANCHE_SPLIT env로 shadow 비교 | 11 plan 환류 |
| S03d 디텍터 부재 | intraday 눌림 디텍터 신설 슬라이스(arm 윈도우 prior 보존) | 13 plan 백로그 |
| zone degenerate 빈발(유효 1/5)·앵커∈zone 미검증 | zone 생산 품질 슬라이스(confluence 조건 검토) | 13 plan 백로그 |
| 시간손절 5~9일 soft 미배선 | time_stop 배선 시 S03s vertical 적용 | 09 plan |

## 진행
- [x] research 2트랙 → 01_manage_priors.md
- [x] 구현(S03s 레지스트리 값 + 핀 갱신 others 5 + S03d 사문 방지 대칭 핀 + 사다리 차등 테스트)
- [x] 검수 v3-quant **PASS**(4렌즈 — 사다리 rebuild 즉발 TP1 = 기하상 불가 기각[체결 조건 price≤leg가]·
      anti-martingale 정합[TP1 후 leg2 즉시 reap]·의미 상충은 plan 귀속 확인·MINOR informational =
      qty=1 TP 스킵은 pre-existing 문서화 거동). self-reviewed, no cross-model. pytest 4897→4898·ruff clean.
- [ ] result.md = shadow 성과 후(S03s cohort·60/40 vs 50/50 A/B)
