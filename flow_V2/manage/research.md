---
component: manage
updated: 2026-07-17
---

# manage — Research

## 조사 기록

(캠페인 웨이브가 채움 — 현재 비어있음)

## 참고

- [goal.md](goal.md)
- [plan.md](plan.md)
- [plan_rescenario_pattern.md](plan_rescenario_pattern.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W4 검수 결과 (lead 판정 2026-07-17 — iter-6)

핵심: manage/risk = 크립토 lattice 대비 상당 정합(time_stop 승자보호·soft-band conviction·style-aware RR/stop+시나리오/돌파 면제 기구현·과차단 없음). M-book(−0.041R·TIME_STOP 5/7·TP 0/7) 인과 = strategy층 wide stop→MFE<0.5R→dead-money 정상컷 — **manage 무죄, 바인딩 제약 = 스탑배치+진입선별**(§11-12 결론B swinglo10 Δ+0.05R·결론C 진입선별). 크립토 구조 결함 4건만 신규:

| 슬라이스 | 내용 | 게이트 | 상태 |
|---|---|---|---|
| M-F1 | pyramid 이중 compute_exit_forecast 수정(manage() lean 전달 — position_manager.py:546·주석:543 모순) | 무(거동보존) | [x] ea23ecd |
| M-F2 | _chk_rr_ratio(abs 1.5) live 휴면+돌파 미면제 latent 이중게이트 — (b) enforce_min_rr 면제 정합 채택(rr_ratio 파라미터가 rr_checked 계약+테스트 소비 → (a) 삭제 STOP·risk_engine.py:512) | 무 | [x] 1af8575 |
| M-L1 | 우선순위 lattice + inversion 수정 | — | [x] `d63dcf2` — 이동=3.2→3.43(giveback/reverse 뒤)·그 외 byte-identical·위험 감소 방향 확정(auditor)·P0~P5 lattice docstring |
| M-L3 | RUNNER 구조 트레일 | — | [x] `d63dcf2` — 소스=live_swing_low(구 structure_lo는 entry-캡이라 러너 inert 실측)·3항 max·raise-only grok 교차 TRUE·버퍼 0.3ATR prior |
| M-L2 | EOD 승자 EXIT_OR_REDUCE(promote 불발 winner 15:19 전량컷 → 부분+잔량 오버나이트) | 🔴 **owner 정책 게이트**(갭리스크·잔량 1R 상한 설계 동반) | [ ] 승인 대기 |
| M-L4 | AddSpec 계획-기반 불타기 | 승자 생성 후 defer(§11-11 실증) | [ ] |

risk 잔여 = sleeve-heat 분리·상관캡(기존 P2/P5 추적 유지). verdict: 검수=self-reviewed, no cross-model.

### W5-I1 파생 확인 항목 (lead 등재 2026-07-17 iter-18)
- anticipatory_stop fallback(order_loop.py:4389 `exit_sub is None` 가드)이 reverse_signal(#6·forecast EXIT+n_axes≥2)에 상시 선점됨 — anticipatory는 저확신(n_axes<2·NullFeed) 경로에서만 도달. 현재 무해(의도 precedence)이나 **prod 도달성 재확인** 필요. 귀속: W4 M-L1(우선순위 lattice 명시화) 슬라이스에서 분기표로 함께 검증.

### A-트랙 착수 (owner 지시 2026-07-17 저녁 — "게이트 없는 것부터 싹 배선")
- [x] A3=M-L3 + A4=M-L1 완료(`d63dcf2` — auditor 통과·grok raise-only 교차). **파생 잔여(비차단·auditor S3)**: ①stop-above-price 최적fill 클래스(기존 트레일 공유·M-L3가 빈도 확대) → 라이브 attended 소액 실측 시 stop-fill 캡 보정 트랙 ②buffer 0.3ATR prior → shadow 발화 표본 보정 ③resim live_swing_low 미재현 갭 주석 = A2 코더 위임
- [x] A2 catalyst 축 완료(`6e1e256`+`729acec`+`dd2d203`) — DART best_positive(기생산·기폴링·추가 콜 0)→catalyst_bias(양성 전용·min_axes 우회 불가·EXIT 불생성)·양 루프+resim 갭 주석·PYRAMID_ADD 관측·prior 3노브 env(w 0.4/cap 0.4/scale 30 — 이론 prior·shadow 보정). Ollama 감성안은 기각(코드베이스 자체 기각 경로). **잔여(비차단)**: ladder_forecast_gate ctx에 catalyst 미관통(inert — 사다리 reap에 호재 반영 여부는 별도 설계 판단)
