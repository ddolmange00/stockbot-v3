# S07 갭 되돌림 (+S08 처분) — prior 구현 계획 (2026-07-05 확정)

> 근거 = `../research/01_manage_priors.md`. R1-② 마지막 실값.

## 확정 값

```python
S07: manage=ManageParams(tp1_r=1.0, tp1_fraction=0.5, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0)
     stop_source=None 유지 · grade_risk_mult=None
S08: 무접촉(값 주입 금지 — 사문 방지) + None 유지 핀
```

- S07 차등 = tp1_fraction 0.5 뿐("갭 상단 도달 시 절반 익절+트레일" 실무 수렴·지속형 thesis 정합).
  표본 사실상 0이라 **과설계 금지** — 얇은 차등만(나머지 글로벌). stop_source None(표본 0에서 stop
  거동 변경 금지·premarket_low는 미생산이라 어차피 사문).
- S08 = S03d 동형 처분: 생산자 0 + catalyst dead gate → 백로그 lock.

## 잔여 위험 → 귀속

| 위험 | 해소 | 귀속 |
|---|---|---|
| S07 값 미검증(표본 0) | 후보 등장 시 shadow cohort — 그 전 판정 보류 | 11 plan §④ 환류 |
| 갭 유형 게이트 부재(breakaway 1% 메움인데 미구분) | gapdown_reclaim 디텍터 개선 슬라이스(유형 분류 입력 §1) | 13 plan 백로그 |
| premarket_low 전 파이프라인 미생산(S07 trigger 1순위 사문) | 생산자 배선 or trigger_chain 정리(동결 리터럴 동반) | 13 plan 백로그 |
| S08 생산자 0 + catalyst_confirm dead gate | 생산자 신설 + catalyst_age_sec 인프라(AB-0004 연계) — 유형 분기 테이블(어닝 보유/수주 익일 익절/정치테마 배제)은 research §1 박제 | 13 plan 백로그·AB-0004 |
| S07 실표본 0의 원인(primary 탈취 6/8) | divergence·S04 흡수 관찰과 합류 | 13 plan §9.7 |

## 진행
- [x] research 2트랙(S07+S08 통합) → 01_manage_priors.md
- [x] 구현(S07 레지스트리 + 핀 4→3 + S08 사문 방지 핀 + stale 주석 정정)
- [x] 검수 v3-quant **PASS**(S08 처분 실증 확정[생산자 0·catalyst NA-never-passes]·S02 값 일치 =
      우연 수렴 허용 판정·MINOR 주석 정정). self-reviewed, no cross-model. pytest 4899→4900·ruff clean.
- [ ] result.md = shadow 성과 후(후보 등장부터)
