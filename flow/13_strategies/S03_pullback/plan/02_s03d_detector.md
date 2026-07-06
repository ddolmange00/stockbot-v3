# S03d — INTRADAY_PULLBACK_RETEST 디텍터 신설 (2026-07-06)

> 백로그 해소(13 plan §7 "S03d intraday 눌림 디텍터 신설"). **S02(승격 누락 개방)·S05(자격 게이트
> 신설)와 동형의 3점 정합 개방** — intraday_vote 자격 게이트 + registry emits + firewall 핀 동커밋.
> 근거 = `../research/01_manage_priors.md` §1(시간 prior)·§2(부재 실측). 스킬 = v3-quant-design 통과.

## 1. 문제 (실측)

- S03d(`S03d_pullback_day`)는 레지스트리 선언만 존재 — **INTRADAY_PULLBACK_RETEST emit 생산자 0**
  (2026-07-05 조사: 실후보 0/435·adapter/EngineSpec 없음). 후보 등장 자체가 불가 = 전략 사문.
- 트레이더 측은 이미 실행 가능: watcher `_PLAYBOOK_SPEC`(레지스트리 파생) = `(PULLBACK, ("support",))`,
  D3 사다리 `_LADDER_PLAYBOOKS` 포함, manage 값은 사문 방지로 미주입(None) 유지 중.

## 2. 설계 — 자격 게이트 (intraday_vote · 분봉 자기완결)

**S03d 형상 = "VWAP 위를 지켜낸 채 세션 고가에서 VWAP 지지로 되돌림"** (지속 지지 리테스트).
S02(리클레임 = VWAP *붕괴 후 회복*)·S05(추격 = 신고가 *근접*)과 상호배타 분할:

```
above_vwap                                          # 지지(VWAP) 위 생존 — 논지 전제
∧ NOT near_high                                     # last_close < session_high×(1 − _CHASE_NEAR_HIGH_PCT/100)
                                                    #   → S05 chase 조건의 정확 보수(같은 상수 재사용·새 매직넘버 0)
∧ NOT reclaimed                                     # VWAP 붕괴 이력 = S02 소유(cohort 귀속 오염 방지 — 구조적으로
                                                    #   elif 아닌 명시 가드)
∧ vwap_dev_pct ≤ _PULLBACK_NEAR_VWAP_PCT(2.0)       # 되돌림이 VWAP 근접까지 진행 = retest 상태.
                                                    #   2.0 = V2 anchored_vwap is_near ±2% 승계(미검증 prior·shadow 조정)
```

### 분기표 (원칙 H)

| # | above_vwap | reclaimed | close vs high 밴드 | vwap_dev_pct | emit |
|---|---|---|---|---|---|
| 1 | T | F/T | ≥ ×(1−1%) (근접) | any | CHASE(기존) — RETEST 없음(배타) |
| 2 | T | F | < ×(1−1%) | ≤ 2.0 | ABOVE + **PULLBACK_RETEST** ← 신설 |
| 3 | T | F | < ×(1−1%) | > 2.0 | ABOVE만(중간지대 — 눌림 미완) |
| 4 | T | T | < ×(1−1%) | any | RECLAIM — RETEST 없음(지지 붕괴 이력 = S02) |
| 5 | F | — | — | — | 기존 그대로 |
| 6 | vwap None | — | — | — | 없음 |

- look-ahead 무결: 전 조건이 완료 봉 last까지의 자기완결 계산(compute_vwap 누적·session max).
- **arm 윈도우 prior(개장 30~60분·VWAP형 11~13시·C급)는 게이트에 넣지 않는다** — 스캔 슬롯
  (09:06/10:00/11:30)이 이미 시간 이산화 + over-filter 금지(고recall). 시각별 성과는 shadow cohort
  의 entry_decision_ts 로 사후 층화 측정(§4).

### v3-quant-design 자가점검
- hard 아님(진입권한 태그 = soft 자격) ✓ · 새 매직넘버 1개(2.0)뿐 — V2 승계 출처 명시·calibration
  대상 ✓ · 부재=None(compute_vwap honest None 승계) ✓ · 데이터 = 기존 분봉(가용) ✓ ·
  archetype = PULLBACK(레지스트리 파생 그대로) ✓ · 측정 = shadow cohort(S03d strategy_id 자동 귀속) ✓

## 3. 변경점 (3점 동커밋 — S02/S05 선례)

1. `engine/signals/enrich/intraday.py` — `_PULLBACK_NEAR_VWAP_PCT=2.0` 상수 + TAG + 게이트(§2)
2. `engine/orchestration/engine_registry.py` — intraday_signals `emits_playbooks` += INTRADAY_PULLBACK_RETEST
3. `tests/unit/test_entry_authority_firewall.py` — `_PINNED_ENGINE_PLAYBOOKS` += (사유 주석 동반)

무접촉: 레지스트리 S03d manage/stop 값(후속 슬라이스 — emit 가동 후 S03s 프로파일 미러 검토)·
order-path·S03s 스윙 경로.

## 4. 검증·측정

- [x] dead-open 선제 반증: 오늘 INTRADAY 후보 8/8 `kl.support` 채움(트리거 체인 도달 가능) +
      watcher spec 파생 실존 + D3 사다리 대상 포함 — 2026-07-06 실측.
- [x] TDD: 분기표 1~4 케이스 테스트 red→구현→green(pytest 6022→6026·ruff clean)
- [x] style/eligible_sleeves union 파생 자동 포섭 — `_derive_style` prefix-union(S05 수정)이라
      INTRADAY_PULLBACK_RETEST 는 구조 불변으로 DAY 기여(코드 접촉 0·2026-07-06 확인)
- [x] 검수 v3-quant-verifier **PASS**(2026-07-06·REFUTE 5축[look-ahead·dead-open·CHASE byte-동등·
      배타 반례·style-flip 반례] 전부 기각·MINOR 2 = 문서 드리프트 4곳 동커밋 정리 + 아래 관찰 항목
      귀속·self-reviewed, no cross-model)
- [ ] shadow: S03d 첫 후보/진입 등장 확인 → **"RETEST emit ∧ kl.support None" 카운트 관찰**(검수
      MINOR-2 dead-arm 축 — 빈발 시 자격에 support 존재 조건 추가 검토) → cohort 시각 층화(arm 윈도우
      prior 검증) → manage 값 후속 슬라이스(S03s 평균회귀 프로파일 미러 여부 = 표본 후 판단)

## 5. 잔여 위험 (공지-only 금지 — 귀속)

| 위험 | 해소 메커니즘 | 귀속 |
|---|---|---|
| 2.0%·1.0% 밴드 미검증 | shadow S03d cohort net-R + 캘리브레이션 리포트 | 11 plan §④ 폐회로 |
| zone degenerate(유효 1/5) → 사다리 미발화 잦음 | zone 생산 품질 슬라이스 | 13 plan §7 백로그(기등재) |
| S03d manage 값 None(글로벌 기본 적용) | emit 가동 후 값 채움 슬라이스 | 본 문서 §4 마지막 항목 |
