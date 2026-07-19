# Learn — Phase 1 계획

> **소유 SH:** SH-5, SH-7. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

체결·미체결·거절을 비용 차감 성과와 원인에 연결한다. 학습층은 측정과 제안만 수행하며 risk·주문
정책을 자동 변경하지 않는다.

## ✅ 검증된 기준선

- trade journal·attribution·reject tracker·cohort·verdict·prior 관련 모듈이 존재한다.
- entry deny 원장과 EOD 측정 경로 일부가 배선돼 있다.
- 표본 하한과 시장 국면별 승격 기준, 첫 실데이터 폐회로 실행은 아직 완료되지 않았다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-5.1 | 세금·수수료·슬리피지·갭을 반영한 strategy/regime별 net-R | 비용 parity 테스트 + 리포트 |
| SH-5.2 | 입력 provenance·MFE/MAE·관리·청산 사유 연결 | 거래 1건 end-to-end 재생 |
| SH-5.3 | 거절 후보 반사실 성과와 과필터 측정 | reject/accepted 동시 cohort |
| SH-5.4 | 일일 edge → prior 제안 → 승인된 적용 → 재측정 첫 사이클 | 버전·rollback 포함 실행 기록 |
| SH-5.5 | alpha prior와 risk/sizing 정책 변경 분리 | validator·승인 경계 |
| SH-7.1 | 표본 계약(아래 §) + **시행 수 N 카운터** | 카운터 영속 + 계약 참조 테스트 |
| SH-7.4 | 표본·성과·안정성 승격 리포트 | PASS/FAIL/표본부족 자동 판정 |

## 표본 계약 (SH-7.1)

> **승인 상태(2026-07-20 정직화):** owner 승인 = ①2단 구조 ②Tier1 표본 하한 30 ③Tier1 net
> expectancy ≥ 0 ④Sharpe 0.4·편중 50/40·cushion·MDD 배수는 **문헌 근거 잠정값(owner "추천대로")**.
> MDD k 는 owner 지시로 보수적 조임 없이 잠정 유지하고 shadow 관측으로 조정한다(아래 조정 정책).

승격 판정은 2단이다. Phase 1 완료는 **엣지의 통계적 증명이 아니다** — 검정력 기준 필요 표본이
155~619거래(μ_R +0.30R~+0.15R, σ_R 1.5R 가정)이고 실측 진입율로 28개월 이상이라 Phase 1
완료 조건이 될 수 없다. Tier 1은 "정확히 작동하고 파산하지 않는가", Tier 2가 엣지를 묻는다.

| | Tier 1 (Phase 1 졸업) | Tier 2 (실자본) |
|---|---|---|
| 판정 축 | pooled 단일. archetype·strategy_id는 정보용(판정 비귀속) | archetype 3 × trend_state 3, 셀별 |
| 최소 청산 | **n ≥ 30**(owner 2026-07-20 — "정상작동 확인엔 30 충분"). ≠ `MIN_CLOSED_N`(=50, net-R **prior 신뢰** 임계·별개 축) | `n ≥ max( ((z_α+z_β)·σ̂_R/μ̂_R)², 25·γ̂₃², 30 )` |
| 기간 | **달력 기간 게이트 없음.** 진입 발생일 ≥ 15일 | 서로 다른 trend_state ≥ 2 |
| 미커버 레짐 | — | 명세에 명기 + 해당 레짐 비활성 규칙 성문화 |

**조정 정책 (owner 2026-07-20):** **Tier1 임계는 shadow 관측 중 조정 가능**(운영 건전성 축 — 실자본
아님·유연). **Tier2 임계는 관측 데이터 보기 前 고정**(실자본 게이트 — 원칙 E·커브핏 방지, 데이터 본
뒤 유리하게 못 바꿈). 두 Tier 모두 변경은 owner 승인 + 변경 시각·사유 기록.

- 층화 축을 "strategy_id 11 × regime 12"로 쓰지 않는다. 실측상 shadow 거래를 생성한 전략은
  1개(S04_swing_breakout, CLOSED 7건)이고 기존 거래의 regime 귀속은 0건이다.
- **시행 수 N**(임계·전략 조합 전수)을 지금부터 기록한다. N 없이는 표본을 아무리 쌓아도
  판정할 수 없다(MinBTL: 독립 파라미터 7개면 참 엣지 0에서도 기대 최대 IS Sharpe 2.6).
- 유효 표본은 명목 거래수가 아니다 — 계열상관 `n_eff ≈ n(1−ρ)/(1+ρ)`, 레짐 게이팅 시 해당
  레짐 내 거래수만 유효.

### 판정 규칙

```text
verdict = PASS | FAIL | INSUFFICIENT        표본부족은 FAIL이 아니다
net SSOT = data/ledger/counterfactual/cohort_report_*.json
임계 변경 = owner 승인 + 변경 시각·사유 기록 + 변경 이후 표본으로만 재판정
```

성과·안정성 임계 본문은 [risk/plan.md](../risk/plan.md) §승격 판정 계약이 소유한다.

## 잔여 세부 계약

- deny 원장이 모든 armed-but-denied 경로를 빠짐없이 포착하는지 확인한다.
- 미래 데이터, reject 이전 분봉, 생존 종목만 남은 universe를 성과 계산에 섞지 않는다.
- 측정 결과가 좋더라도 사전 기준과 변경 규칙 없이 가중을 올리지 않는다.
- `shadow_trade_summary.py:141` `net_available=False`가 살아 있어 `/pnl`·daily digest·
  dashboard가 gross를 보여준다. SH-7.4가 여기서 값을 끌면 비용 미차감 판정이 된다 — net 승격이
  SH-7.4 선결이다.

## 완료 조건

거래와 거절 각각에서 “어떤 입력으로 어떤 결정을 했고 비용 후 결과가 어땠는가”를 재현할 수 있고,
승격 판정이 데이터 변경 뒤 유리하게 움직이지 않아야 한다.
