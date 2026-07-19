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
| SH-1.1 | detector·playbook·관리·청산 배선 정리(살아있는 전략 전부 유지·데이터 공급자 없는 수급 신호는 구현 대상) | **완료**(배선 실측) → owner 결정 없음. 수급 provider 구현 = SH-2.2 |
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

### SH-1.3 귀속 — 배선 판정(성과 판정 아님)

> **⚠️ 이 절은 "코드가 배선됐나"만 판정한다. "전략이 좋은가/유지할 가치가 있나"는 여기서 판정하지
> 않는다.** 매매 7건·entered 0 표본으로는 어떤 전략도 성과 제외할 수 없고, 애초에 shadow 목적이
> 표본 수집이라 살아있는 전략은 전부 돌려서 데이터를 모은다([[feedback-shadow-is-sample-collector-20260719]]·
> [[feedback-kill-measure-first-20260702]]). 발화 편중은 **제외 근거가 아니라 관측 대상**이다.

**엔진·배선은 있고 데이터 공급자(provider)만 없는 것 = 구현 대상(삭제 아님):**
> KR 수급 신호는 정밀 트레이더의 핵심 축이다(외국인·기관 수급·공매도). 데이터 공급자가 없다는
> 것은 **삭제 이유가 아니라 구현 이유**다 — 엔진·registry·enrich_runner 행이 이미 다 있고 데이터
> 파이프만 없으니, 그 파이프를 배선하면 즉시 알파가 켜진다. 이 전부 **SH-2.2(장중 provider 배선)**
> 소관이며 owner 결정 항목이 아니다.
- `foreign_member`(외국인 거래원 수급·매집 신호 — KR 핵심 알파): provider가 `ScannerProviderBundle`에
  **미배선**(`provider_bundle.py`·`scan_orchestration.py:706`). 엔진(`engine_registry.py:272`)·enrich_runner
  행 존재. → **KIS 거래원 수급 데이터 provider 구현**(SH-2.2). 외국계 순매수 우위는 OBI 동형 미시구조
  알파.
- `supply_short`+`SCREENER_SUPPLY_LEADER`·`SCREENER_SHORT_SQUEEZE_SETUP`(기관 매집·공매도 커버링 —
  KR 핵심 수급): live 에서 supply/short provider **None**(`scan_orchestration.py:903`). → provider 구현
  (SH-2.2·AB-0002 KR 미시구조·수급 신호 후보와 연동).
- `EARNINGS_SURPRISE_DRIFT`(DART 실적)·`SECTOR_ROTATION_LEADER`(sector_rs)·`THEME_LEADER`(news): 키
  주입 시 발화 — SH-2.2/2.4 연동.

**살아서 도는 전략(전부 유지 — shadow 표본 수집):**
- SWING_BREAKOUT·SWING_TREND_FOLLOW·SWING_PULLBACK_BUY·WYCKOFF_SPRING·EVENT_GAP_FILL·오버솔드 등
  — WIRED, 실발화 확인.
- 희소 발화 3종(`EVENT_CONTINUATION`·`VALUE_PULLBACK_BUY`·`INTRADAY_PULLBACK_RETEST`): 배선 정상,
  발화 조건이 tight해 6주간 0회. **이것도 유지** — 왜 안 잡히나는 표본 모아서 볼 것이지 지금 끄지
  않는다. 같은 INTRADAY_HOT 슬롯의 INTRADAY_ORB 는 48회 발화(슬롯은 돌고 이 태그만 희소).
- 측정/컨텍스트축 14개(COHORT_AXIS 3+CONTEXT 11): `emits_playbooks=()`라 시나리오로 직접 안
  이어지는 **의도된 no-scenario**(bearish 회피·레벨 합류·stratified 측정축). 삭제 금지.

### 스캔 슬롯 실스케줄(미확인 해소 — `runner.py:71 _SCAN_SLOTS`)

shadow/live 공통 in-process 스케줄러가 INTRADAY_HOT 을 **장중 3슬롯**(orb0906 09:06–10:00 ·
intraday1 10:00–11:30 · intraday2 11:30–15:20) 실스케줄. INTRADAY_* playbook 4종은 daily/EOD
스캔에선 미발화(설계)지만 **장중엔 WIRED**. "shadow가 INTRADAY_HOT 안 돎" 의심은 반증됨.

### 실 발화 편중은 진단 대상(제외 대상 아님)

allowed_playbooks 6주 표본에서 SWING_BREAKOUT 이 75%+로 잡힌다. 이건 **성과가 아니라 스캔 스탬프
분포**이고, 매매 7건·entered 0 이라 성과 판정 자체가 불가하다. 왜 편중되는지(스캔 조건·시장 국면·
표본 부족)는 shadow 를 돌려 표본을 모아야 답이 나온다 — 편중을 근거로 다른 전략을 끄면 답을 영원히
못 얻는다. family_scores 8축 1642/1642 전부 0 은 emit-only(랭킹 무소비·`candidate_ranker.py:5-8`)라
결함 아님. entered=0 = 진입 게이트 이슈(SH-3 소관, 전략 인벤토리와 무관).

### SH-1.1 결론 — owner 결정 없음(전부 유지·구현)

살아서 도는 전략은 전부 유지, 데이터 공급자만 없는 수급 신호(foreign_member·supply·short)는
**전부 구현 대상**(삭제 아님·SH-2.2). 삭제할 것도, 성과로 제외할 것도 없다. 대표님 목표(정밀
고수익 트레이더)에 KR 수급 신호는 필수 축이다.

강도 bypass·RVOL 부재 발화율 / generic scenario 점유율 / 급등일 되돌림·거래량 피벗은 **표본 수집
후** 볼 관측 항목이지 지금 제외/확정할 대상이 아니다. 조사 근거 = 배선 실측(2026-07-20).

## 완료 조건

필수 전략마다 단 하나의 전략 정의와 시나리오 변환 경로가 있고, 정적 등록·테스트 전용·실런타임
배선을 구분한 1:1 표가 완성돼야 한다.
