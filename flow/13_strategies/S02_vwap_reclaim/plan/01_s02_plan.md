# S02 VWAP 리클레임 — manage/stop_source prior 구현 계획 (2026-07-05 확정)

> 근거 = `../research/01_manage_priors.md`. R1-② 두 번째 실값. 핵심 = **kl.vwap 생산자 1곳을 채워
> stop_source="vwap"과 anticipatory 재이탈 청산을 동시 활성화**(사문 선언 금지 — 배선과 동커밋).

## 확정 값

```python
S02: stop_source="vwap"                    # _STOP_SOURCES += "vwap" 동반(화이트리스트)
     manage=ManageParams(tp1_r=1.0, tp1_fraction=0.5, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0)
     grade_risk_mult=None
```

| 항목 | 글로벌 | S02 | 근거(검증도) |
|---|---|---|---|
| tp1_fraction | 0.4 | **0.5** | "1차 목표에서 절반 익절, 잔량 트레일" 실무 수렴 [C·2출처+B 방향] |
| tp1_r/tp2_r/tp2_fraction/trail_r | 1.0/2.0/0.5/1.0 | 동일 | RR prior 1.5~2.0R·단타 스케일에 글로벌이 이미 정합 — 차등 근거 없음(via-negativa) |
| stop_source | None(tier-ATR) | **"vwap"** | `min(리클레임 저가, VWAP−버퍼)` 문헌 수렴의 표현 가능 절반 — 구조 스톱 = vwap−0.4ATR(buffer가 최소거리 보장자 — 별도 floor 파라미터는 제거됨·검수 정정) |
| (파생) structure_lo | None | vwap 동결 | anticipatory(3연속 이탈+rvol≥1.5) = "종가 재이탈 청산"[C·3출처]의 근사 활성화 |

## 구현 명세 (동커밋 3점 — 사문 방지)

1. **kl.vwap stamp**(스캐너 emit측): `engine/signals/enrich/intraday.py` — reclaimed 승격 블록에서
   `key_levels["vwap"] = vwap.vwap_price`(정확 필드명은 compute_vwap 반환 계약 Read 후 — 원칙 A).
   승격 시에만 stamp(비승격 후보 무접촉·byte-additive).
2. **화이트리스트**: `strategy_spec.py` `_STOP_SOURCES` += "vwap".
3. **레지스트리**: S02에 stop_source="vwap" + manage 위 값.
4. 테스트: ①S02 override 해석(+1R에서 50% 익절) ②stamp 존재(승격 시 kl.vwap == vwap가·비승격 무접촉)
   ③stop 해석(kl.vwap 유효→구조 스톱·부재(구 후보)→tier-ATR 폴백) ④S04 "타 전략 None" 핀 동반 수정
   ⑤vwap≥entry 케이스→tier 폴백(기하 가드 기존).

## 잔여 위험 → 귀속

| 위험 | 해소 | 귀속 |
|---|---|---|
| 값 미검증(0.5 fraction·vwap 스톱 버퍼) | shadow S02 cohort net-R(n≥30 전 보류) | 11 plan §④ 환류 |
| 동결 VWAP vs running VWAP 괴리(anticipatory 근사) | shadow에서 재이탈 청산 발화 표본 검토 | 13 plan §9.7 확인 항목 합류 |
| kl.vwap 스캔시점 stale이 watcher 폴백 트리거로 소비 | trigger_chain 우선순위 snapshot 선행(설계 의도) — 폴백 발화율 shadow 카운트 | 13 plan §9.7 |
| RVOL 자격 게이트 부재(무볼륨 리클레임 45%↓) | S02 튜닝 슬라이스(emit 자격 게이트 — ORB 3.5% 밴드 동형) | 13 plan 백로그 |
| 오후 진입 잔여시간 컷오프 부재 | KOSPI 마감 모멘텀 실증 후(shadow 시간대별 cohort) | 11 plan 환류 |

## 진행
- [x] research 2트랙 → 01_manage_priors.md
- [x] 구현(3점 동커밋 + 테스트 4: stamp 값동등·override 사다리·stop 해석·가드 회귀)
- [x] 검수 v3-quant PASS with fix(REFUTE 5렌즈): **MAJOR-1 즉시 반영** — 동결 structure_lo ≥ entry 무가드
      (stale vwap × 라이브 트리거 결합이 anticipatory 즉발 오청산 경로를 처음 개방) → 양 루프 동결 시점
      가드(< entry 만 운반·사이저 게이트 미러) + 회귀 테스트. MINOR 2건 반영(floor 문구 정정·stamp 동등 핀).
      수정분 재검 PASS(정상 케이스 오차단 없음·live/shadow 기준가 괴리 = bps 폭·무해 방향). 이월 1 =
      live fill 재가드 → **점화 체크리스트 등재됨**(system_flow_map §10). self-reviewed, no cross-model.
      pytest 4888→4892·ruff clean.
- [ ] result.md = shadow 성과 후(S02 cohort·재이탈 청산 발화 표본)
