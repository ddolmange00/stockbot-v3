# Risk — Phase 1 계획

> **소유 SH:** SH-4.2, SH-7. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

모든 신규·추가 진입에 동일한 1R·gross·heat·drawdown·buying-power·ownership 제한을 적용한다.
Risk는 허용량과 차단 이유를 결정하며 브로커 주문을 제출하지 않는다.

## ✅ 검증된 기준선

- risk engine·sizer·portfolio allocator·kill/trading arm 관련 계약이 존재한다.
- allocator cap이 live·shadow 런타임에서 소비되는 것은 2026-07-19 감사로 종결 기록됐다.
- 승격 임계는 2026-07-19 owner 승인으로 아래 §승격 판정 계약에 고정됐다(2단 구조).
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
현행 한도는 shadow/live 무분기라 관측을 끊는다. 다음으로 분리한다.

- **shadow 런타임**: `daily_loss_limit_pct`·`cumulative_drawdown_limit_pct`·
  `portfolio_heat_limit_pct`·`max_positions`·kill_switch auto-trip을 표본 수집이 끊기지 않는
  수준으로 완화한다. 완화값은 owner 확정 대상이며 코드 기본값과 분리해 명시한다.
- **would-halt 마킹**: 완화된 한도로 계속 매매하되, live 한도였다면 정지했을 지점을 이벤트로
  기록한다. 판정 시점에 두 계열을 산출한다 — ①raw(표본 최대, 통계 판정용)
  ②halt 적용(shadow-live 파리티·실전 예상용).
- **live 런타임 한도는 변경 대상이 아니다.** 안전 불변식은 교체 대상이 아니라 교체의 제약이다.
- 예시 하나(`daily_loss_limit_pct`)로 좁히지 않는다. 위 5개 게이트 전부가 같은 성질이다.

## 승격 판정 계약 (SH-7.2·7.3 · owner 승인 2026-07-19)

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
| 회전 | 거래당 gross edge / `DEFAULT_ROUND_TRIP_PCT`(0.33%) | ≥ 2.0 | ≥ 2.0 |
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

### 근거

MDD 표본길이 의존 = Magdon-Ismail et al., *J. Applied Probability* 41(1) 2004.
연속손실 = Gordon·Schilling·Waterman, *PTRF* 72(2) 1986. 집중도 HHI = López de Prado,
*AFML* Snippet 14.3. Sharpe 0.4 하한 = Harvey & Liu, *JPM* 2015(일괄 50% haircut 반박).
최대 거래 편중 50% = FTMO·Topstep 실사용 기준. 위험지표 IS↔OOS 안정성 = Quantopian 888.

## 완료 조건

어떤 진입 경로도 risk choke point를 우회하지 않고, unknown 상태를 flat/healthy로 강등하지 않으며,
동일 입력에서 Shadow와 Live intent가 같은 수량·차단 사유를 가져야 한다.
