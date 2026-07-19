# Strategy — Phase 1 계획

> **소유 SH:** SH-1, SH-3.1~3.2, SH-5. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

대표님이 사용할 전략 카탈로그를 확정하고 각 detector를 실행 가능한 시나리오 계약으로 변환한다.
전략은 의견·셋업·무효화 의미를 소유하고 주문 제출은 소유하지 않는다.

## ✅ 검증된 기준선

- 전략 spec·signal·ranking·scenario template 계층이 `trade/strategy/`와 관련 entry 조립부에 존재한다.
- situation·entry strategy·stop/target policy 등 다수 계약이 구현돼 있다.
- 과거 캠페인에서 구현된 항목과 실제 필수 전략 전체의 runtime 관통 여부는 아직 별개다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-1.1 | detector·playbook·관리·청산을 필수/보류/제외로 분류 | **초안 완료**(아래 §SH-1.1 재판정 후보) → **owner 방향 대기** |
| SH-1.2 | detector → scenario → watcher → risk → shadow consumer 1:1 추적 | **완료**(아래 §배선 판정 — orphan 0·근거 file:line) |
| SH-1.3 | placeholder·generic fallback·미배선 producer를 구현/제외/삭제로 귀속 | **완료**(아래 §SH-1.3 귀속 — 계층 A~D·미소유 0) |
| SH-3.1 | 필수 전략의 entry/stop/target/invalidation/wait/expiry 완전성 | 시나리오 분기표 테스트 |
| SH-3.2 | 전략별 확인 사건으로 YES/WATCH/DISCARD 판정 | 사건 어휘·확정봉 테스트 |
| SH-5 | strategy/situation/regime별 비용 차감 성과 귀인 | forward cohort 리포트 |

## SH-1 전략 인벤토리 1:1 추적 (SH-1.2/1.3 — 조사 2026-07-20, researcher 3기 + lead 실측)

### 배선 판정 요약

**orphan(참조 0) = 0.** specialists 39파일 → 46엔진, scan strategy 15 + playbook 11 전부
**코드-WIRED**. drift-guard(`test_engine_registry.py:53`)가 등록-무함수를 구조적으로 차단.
매트릭스 32행(11 playbook identity + 15 SCREENER provenance + 6 candidate_type fallback)도
import-time 가드로 어휘 무결. 즉 "코드에 죽은 detector" 없음 — 문제는 **실런타임 발화 편중**이다.

**실 지배(6주 표본·`allowed_playbooks` 1642후보):** SWING_BREAKOUT **75%+ 단일 지배**.
SWING_TREND_FOLLOW(197)·SWING_PULLBACK_BUY(64)·WYCKOFF_SPRING(47) 뒤따르고, INTRADAY_*·DAY
style·SCREENER 축은 극소. `entered=0`(아직 진입 없음 — 진입 게이트는 SH-3 소관). family_scores
8축은 **1642/1642 전부 0**(emit-only·랭킹 무소비 — `candidate_ranker.py:5-8`, 결함 아님).

### SH-1.3 귀속 — 3계층(삭제 대상과 재검토 대상을 구분)

**계층 A — live dead/dormant(producer 부재 = 실제 REGISTERED_ONLY):**
- `foreign_member` 엔진(`engine_registry.py:272`): provider가 `ScannerProviderBundle`에 **영구
  누락**(`provider_bundle.py` "never wired in live"). → **구현 or 삭제 owner 결정 필요**.
- `supply_short` 엔진 + `SCREENER_SUPPLY_LEADER`·`SCREENER_SHORT_SQUEEZE_SETUP`: live 에서
  supply/short provider **None 고정**(`scan_orchestration.py:903` "supply/short stay None"). →
  **SH-2.2(장중 provider 배선)** 소관. 배선 전까지 이 3개는 상시 불매칭.

**계층 B — 희소 발화(producer WIRED·조건 tight·6주 0회) = 삭제 아님, 조건 재검토/표본 축적:**
- `EVENT_CONTINUATION`(ranker cross-vote composite·multi-tag ∧ policy gate `candidate_ranker.py:303`)
- `VALUE_PULLBACK_BUY`(ranker cross-vote CRR dip `:366`)
- `INTRADAY_PULLBACK_RETEST`(intraday 태그 `enrich/intraday.py:247`·조건 미충족)
- 셋 다 배선은 정상이나 발화 조건이 까다로워 6주간 0회. 대조: 같은 INTRADAY_HOT 슬롯의
  INTRADAY_ORB 는 48회 실발화 → 슬롯은 돌고 이 태그만 희소. **삭제하면 알파 후보를 잃음 —
  owner 판정: 조건 완화 vs 현행 유지 vs 표본 더 축적.**

**계층 C — 키 조건부(키 있으면 WIRED):** `EARNINGS_SURPRISE_DRIFT`(DART)·`SECTOR_ROTATION_LEADER`
(sector_rs)·`THEME_LEADER`(news). enrich provider 키 주입 시 발화 — SH-2.2/2.4 진행분과 연동.

**계층 D — 의도된 no-scenario(측정/컨텍스트·삭제 금지):** COHORT_AXIS 3(trend_state·
trend_template·reversal_confirmation) + CONTEXT 11(bearish 회피·레벨 합류·MTF confluence). 실행돼
engine_votes/key_levels emit하나 `emits_playbooks=()`라 시나리오로 직접 안 이어짐 — 삭제 시
stratified 측정축·bearish 회피 붕괴. **PARTIAL이지 dead 아님.**

### 스캔 슬롯 실스케줄(미확인 해소 — `runner.py:71 _SCAN_SLOTS`)

shadow/live 공통 in-process 스케줄러가 INTRADAY_HOT 을 **장중 3슬롯**(orb0906 09:06–10:00 ·
intraday1 10:00–11:30 · intraday2 11:30–15:20) 실스케줄. 즉 INTRADAY_* playbook 4종은 daily/EOD
스캔에선 dead지만 **장중엔 WIRED**(설계대로). "shadow가 INTRADAY_HOT 안 돎" 의심은 반증됨.

### SH-1.1 재판정 후보(대표님 결정 = SH-1.4)

- **핵심 결정**: 실 지배가 SWING_BREAKOUT 단일이다. 이걸 "필수 코어"로 확정하고 나머지를
  보류/제외로 정리할지, 아니면 다양성(희소 발화 계층 B·키 조건부 C)을 살려 shadow 표본을 더
  모을지. **owner 방향 필요.**
- foreign_member(계층 A): 구현 vs 삭제.
- 계층 B 3종: 조건 완화 vs 현행 유지.
- 강도 bypass·RVOL 부재 처리의 평일 발화율 / generic scenario 점유율 / 급등일 되돌림·거래량
  피벗·추가 수급 신호 / 다중 sleeve 확장 여부.

이 후보들은 과거 문서에 있었다는 이유만으로 구현 대상으로 간주하지 않는다. 조사 근거 =
계층 A~D 실측(2026-07-20).

## 완료 조건

필수 전략마다 단 하나의 전략 정의와 시나리오 변환 경로가 있고, 정적 등록·테스트 전용·실런타임
배선을 구분한 1:1 표가 완성돼야 한다.
