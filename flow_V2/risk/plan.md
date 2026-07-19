# Risk — Phase 1 계획

> **소유 SH:** SH-4.2, SH-7. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

모든 신규·추가 진입에 동일한 1R·gross·heat·drawdown·buying-power·ownership 제한을 적용한다.
Risk는 허용량과 차단 이유를 결정하며 브로커 주문을 제출하지 않는다.

## ✅ 검증된 기준선

- risk engine·sizer·portfolio allocator·kill/trading arm 관련 계약이 존재한다.
- allocator cap이 live·shadow 런타임에서 소비되는 것은 2026-07-19 감사로 종결 기록됐다.
- 승격 계약은 아래 §승격 판정 계약에 있다(2단 구조). **승인 범위(2026-07-20 정직화)**: owner 명시
  승인 = 2단 구조·Tier1 표본 30·Tier1 net expectancy≥0·나머지 수치 "추천대로". MDD 배수 k 는
  owner 지시로 보수적 조임 없이 잠정 유지(Tier1 shadow 조정 가능·Tier2 관측 前 고정 — [learn/plan.md](../learn/plan.md) 조정 정책).
- risk 한도에 shadow/live 분기가 없다(`risk_engine.py` `TRADE_MODE` 분기 0건). Shadow에서도
  동일 한도가 걸려 표본 수집이 끊긴다. would-halt는 미배선(grep 0건)이다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-4.2 | 모든 진입·추가매수의 1R/gross/heat/DD/cash 불변식 | 경로별 차단 테스트 + reason ledger |
| SH-4.2b | **shadow 표본 최대화 + would-halt 마킹** — 아래 §표본 수집기 계약 | 두 계열 동시 산출 테스트 |
| SH-4.3 | anti-martingale·계획 tranche 제한 | manage/execute parity 테스트 |
| SH-4.5 | 손상·unknown·stale 상태 fail-closed | 재시작·corruption 테스트 |
| SH-7.2 | net expectancy·MDD·연속손실·집중도 기준 사전 고정 | 버전된 승격 계약 |
| SH-7.3 | 안전 운영 시간 비율·상태손상·누락event 기준 고정 | 계측 배선 + 판정 리포트 |

## 표본 수집기 계약 (SH-4.2b · owner 지시 2026-07-19)

Shadow의 1차 목적은 **표본 수집**이다(승격 판정에 필요한 n = 155~619거래, 아래 §SH-7.1).
현행 한도는 shadow/live 무분기라 관측을 끊는다. 단 5개 게이트를 **한 덩어리로 완화하면 안 된다**
— 코드 실사(2026-07-19 리서치)로 게이트가 두 부류로 갈림이 확인됐다.

**부류 A — 자본보존 시간차단기(완화 + would-halt 마킹): `daily_loss_limit_pct`·
`cumulative_drawdown_limit_pct`.** live에서는 그날 매매를 멈춘다. shadow에는 지킬 실자본이 없어
멈추면 표본만 깎인다 → 완화하고 마킹한다. **이미 구현됨(R1, owner 2026-07-19):**
`ShadowBook._capital_halt_mode`(기본 `record`) + `_capital_halt_note()` →
`capital_halt_episodes` 원장(`shadow_lifecycle.py`, D7 영속). live 한도값 env는 무변경
(`test_env_parity`가 파리티 강제) — 완화는 오직 `capital_halt_mode` shadow 전용 knob으로만.
두 계열 = ①raw(record 모드가 계속 매매 = 표본 최대) ②halt 적용(`capital_halt_episodes` 마크로
재구성 = shadow-live 파리티).

**부류 B — 구조 제약(shadow에서도 enforce 유지): `portfolio_heat_limit_pct`·`max_positions`.**
이건 북의 물리 용량이다. 완화하면 live가 절대 만들 수 없는 반사실-무효 표본(용량 초과 보유·
히트 초과)을 생성해 shadow-live 충실도를 깬다([[feedback-shadow-faithful-to-live-20260629]]).
"용량이 더 컸다면?"의 반사실은 게이트 완화가 아니라 **거절 코호트(SH-5.3)**가 deny_ledger로
측정한다. → **의도적으로 enforce 유지가 옳다**(R1 판정 채택).

**kill_switch auto-trip** = live 전용(`order_loop`). shadow는 operator/live 트립만 반영, 자동
트립 없음 — 이미 분기됨.

- **live 런타임 한도는 변경 대상이 아니다.** 안전 불변식은 교체 대상이 아니라 교체의 제약이다.
- 예시 하나(`daily_loss_limit_pct`)로 좁히지 않되(§3-K), 클래스를 잘못 넓히지도 않는다 —
  자본보존(완화)과 구조제약(enforce)은 다른 클래스다.

**SH-4.2b 완료(2026-07-20):** ①`capital_halt_episodes` 노출 — `build_shadow_performance_section`
이 `performance.capital_halt`(count·by_kind·most_recent) 투영(honest-empty·손상 스키마 일관·테스트
4건) + 대시보드 라이브 콘솔 "would-halt" KPI 렌더(차단 아닌 마커임을 툴팁 명시·count>0=warn).
②heat/max_positions 하드 블록 → `_emit_deny(action="BLOCK", source="shadow", hard_block=...)` →
deny_ledger(`shadow_lifecycle.py:1246·1115`) 확인. heat 는 정상시 allocator 축소진입(차단 아님)·
backstop 블록만 deny. must-fix 락(`test_max_positions_block_emits_shadow_deny`). daily/dd
would-halt(R1)+구조제약 enforce+반사실 포착(deny)+미러 노출 = 표본 수집기 계약 완결.

## 승격 판정 계약 (SH-7.2·7.3)

> 승인 범위 = 위 §검증된 기준선 참조(2단 구조·Tier1 표본 30·net expectancy≥0 = owner 명시 승인 ·
> 나머지 수치 = 문헌 근거 잠정값 "추천대로", Tier1 shadow 조정 가능·Tier2 관측 前 고정).

절대 퍼센트 임계를 쓰지 않는다. MDD·연속손실은 표본 길이·승률의 함수이므로 고정 %는
관측기간을 숨긴 채 짧은 표본을 통과시킨다.

### 성과 (SH-7.2)

| 항목 | 계약식 | Tier 1 | Tier 2 |
|---|---|---|---|
| net expectancy | `cohort_report.expectancy_r` | ≥ 0 | CI 하한 > 0 |
| Sharpe 하한 | 거래단위 `μ̂_R/σ̂_R` 연환산 | — | ≥ 0.4 (미만은 후보 제외) |
| MDD | `MDD_obs / E[MDD](σ̂,T) ≤ k`, `E[MDD]≈1.2533·σ̂·√T` | k ≤ 1.5 | k ≤ 1.2 |
| 연속손실 | `x₉₅ = ln(n·q / ln(1/0.95)) / ln(1/p)`, `p=1−승률` | 관측 ≤ x₉₅ | 동일 |
| 최대 거래 편중 | 단일 최대수익 거래 / 총 양수익 | ≤ 50% | ≤ 40% |
| 수익 집중 | HHI effective N = `1/Σ(w⁺)²` | ≥ 승거래수/3 | 동일 |
| 손실 집중 | HHI `h⁻` — 1R 고정·anti-martingale 작동의 직접 증거 | h⁻ ≤ h⁺ | 동일 |
| 회전 cushion | **거래당 gross 규모(절대값 평균)** / `DEFAULT_ROUND_TRIP_PCT`(0.33%) — "거래가 비용 대비 충분히 큰가"(회전 적정성). 엣지-비용 질문은 net expectancy 게이트 소관(owner 2026-07-20 (a)) | ≥ 2.0 | ≥ 2.0 |
| 다중검정 | `dsr_promote`(0.95)·`pbo_promote`(0.20) 기존 상수 재사용 | — | 적용 |

새 리터럴을 만들지 않는다. `MIN_CLOSED_N`(`trade_journal_cohort.py:31`)과
`improvement_loop.py:300-301` 상수를 참조한다.

### 안정성 (SH-7.3)

"uptime %"는 업계 지표가 아니다("up but unsafe"). 가용성을 안전 기준으로 정의한다.

```text
가용성 = (stale ≤ 120s ∧ reconcile 정상 ∧ 주문왕복 한도내) 장중 시간 / 전체 장중 시간  ≥ 99%
heartbeat 단절 > 180s   0회      (heartbeat_check 스케줄 미배선 = 선결)
stale 차단 발동          분포 수집 (max_data_age_seconds 하드코딩 None = 선결)
상태 손상                0회      (계측 신규)
누락 event(orphan)       0        (탐지기 부재 = 신규)
supervisor HALTED        0회
재시작 후 중복 주문      0        (거래소가 SSOT, 매 기동 시 reconcile 후 매매)
```

### 판정 모집단 (quant-review F1 · 2026-07-20)

승격 판정은 **alpha_eligible ∧ setup** 코호트에서만 한다(`ClosedTrade.alpha_eligible` =
CLOSED ∧ outcome ∧ 비제외 사유 — `trade_journal_cohort._eligible_pairs` 와 동일 모집단).
운영 청산(`RISK_GOVERNOR_FLATTEN`·`DATA_STALE_FORCED_EXIT`·`MANUAL_OVERRIDE`·
`UNKNOWN_RECONCILED_EXIT`·`EVICTED_NO_STRATEGY`)은 **전략 신호가 아니므로 표본·기대값에서 제외**한다 —
포함하면 비-전략 청산이 FAIL 을 PASS 로 뒤집고 표본 문턱을 패딩한다(검수 실측: −0.05R FAIL →
+0.255R PASS · n=27 INSUFFICIENT → n=30 PASS). 제외분은 `excluded_operational` 로 정직 카운트·표시.

> **owner 재검토 여지**: Tier-1 목적이 "파산 안 하는가"(생존)라면 운영 청산도 자본에 영향을 주므로
> 넓은 모집단이 옳다는 해석도 가능하다. 현재는 **계약 SSOT 일치**를 택했다(침묵 괴리 금지). 생존 축을
> 따로 보고 싶으면 별 지표로 추가하되, 승격 표본 카운트를 비-전략 청산으로 채우는 것은 금지.

### 근거

MDD 표본길이 의존 = Magdon-Ismail et al., *J. Applied Probability* 41(1) 2004.
연속손실 = Gordon·Schilling·Waterman, *PTRF* 72(2) 1986. 집중도 HHI = López de Prado,
*AFML* Snippet 14.3. Sharpe 0.4 하한 = Harvey & Liu, *JPM* 2015(일괄 50% haircut 반박).
최대 거래 편중 50% = FTMO·Topstep 실사용 기준. 위험지표 IS↔OOS 안정성 = Quantopian 888.

## 완료 조건

어떤 진입 경로도 risk choke point를 우회하지 않고, unknown 상태를 flat/healthy로 강등하지 않으며,
동일 입력에서 Shadow와 Live intent가 같은 수량·차단 사유를 가져야 한다.
