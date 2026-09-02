# us_flow/entry — 완료 시스템 설명 (U4 미장 shadow 매매 v1 · 2026-07-12)

> U4 산출: U3 후보 → 시드 전략 3종 시나리오 → limit-only shadow 체결/관리 → shared TradeEvent 원장.
> 검수 = quant-reviewer **FIX-FIRST→해소**(S2 시간외 leg 체결 = fills_enabled 세션 플래그로 즉시 수정) +
> strategy-reviewer **CONDITIONAL→등재/수정 완료**(F1 포트폴리오 거버너 배선·F4 stale 강제청산·F5 gap
> 앵커 정합·F2/F3/F6 등재 — research.md §5). verdict = `self-reviewed, no cross-model`(shadow/측정-측 —
> Grok 고위험 예약 비대상·라이브 점화 게이트에 net-R 편향 검증 귀속). 코드가 SSOT.

## 엔진 표

| 엔진 | 뭘 하나 | 원리·근거 | 구현 세부 | 위치 |
|---|---|---|---|---|
| **shared 승격 3종** | 1R 사이징·anti-martingale 사다리·limit reap 을 KR/US **단일 SSOT**로 | 순수 실증(risk_sizer=logging만·tranche_plan=limit_reaper만·limit_reaper=stdlib) — 킥오프 "재사용" 주장의 경계 반증 후 유일한 비이원화 경로. git mv 순수 이동(quant 검수: diff 본문 0·43참조 일괄) | `trade/shared/quant/{risk_sizer,tranche_plan,limit_reaper}.py` — KR 거동 byte-불변(전체 pytest pin) | trade/shared/quant |
| **us_catalog** | US 시드 3종 독립 레지스트리(S01 gap continuation·S04 volume surge·S02 52w pullback) | U7-a actual-open/time-adjusted-RVOL producer 뒤 S01/S04도 `SHADOW_ELIGIBLE`; ORB/PEAD는 여전히 제외. playbook 어휘 = shared PLAYBOOKS 재사용(KR pin 무접촉)·geometry = 전일 레인지 비율·**stop anchor 시드별**(gap 시드 = prior_high — 갭 메워진 가격대 물타기 차단) | `UsStrategySeed` 검증·`match_seed` 우선순위. 실행권은 별개 exact US approval manifest·limit-only·kill/event gate가 계속 소유 | `us_trade/strategy/us_catalog.py` |
| **us_scenario** | 후보 → 사다리 진입 계획(널널한 1차 + 계획 2차·구조 stop·1R·us_tick 정렬) | 철학 §1 직결. 좌표 = 후보 실측 레벨 파생·raw geometry 검증 → 라운딩 → 재검(음수/동일-틱 붕괴 차단). 사이징 = shared build_tranche_plan(불변식 구조 강제) | honest gap 사유 6종(no_capture/levels_absent/geometry_invalid/budget_unfundable/no_seed_match/max_scenarios_cut) | `us_trade/entry/us_scenario.py` |
| **us_shadow_book** | pending limit·포지션 수명주기·**관리 사다리**·net-R 원장 emit·crash-only 영속 | KR ShadowBook(3263줄·코어 8계층 결합 = 경계 밖) 축소 미러. touch-fill(낙관 편향 = P-U4-1 문서화)·stop=관측 last(보수)·target/TP=지정가(보수)·**fills_enabled**(검수 S2 — 진입은 REGULAR 만·청산 always)·**포트폴리오 거버너**(검수 F1 — gross/at-risk cap)·**stale 강제청산**(검수 F4 — 생존편향 sink 차단)·SL raise-only·plan invalidation 이 fill 선행(스톱 아래 체결 구조 불가) | **G8 KR 관리 파리티**: TP1(+1.0R·40%)→본전 래칫 · TP2(+2.0R·잔량 50%)→RUNNER 트레일 · pre-TP1 arm breakeven(MFE≥0.35R) · 래칫 위 미체결 leg disarm. **U7-f**: 완료 일봉 ATR14·확정 swing-low를 scenario revision→pending→position에 동결하고 `max(fixed-R, high_water−3ATR, swing_low−0.3ATR)` 후 raise-only; 러너는 per-date 원장의 새 higher-low만 승격하며 부재 시 기존 축으로 강등. **U7-i**: net/gross R은 실제 체결 평단−초기 스톱을 정본으로 쓰고 계획 R/basis를 별도 원장에 보존한다. 상수는 KR `ManageParams` 복사(`TestManageParity` 드리프트 잠금). net = UsCostModel **leg 단위 계상**·TradeEvent emit 콜백 주입 | `us_trade/manage/us_shadow_book.py` |
| **us_trade_journal** | shared TradeEvent 계약 원장(KR 리더 소비 가능 형상) | KR TradeJournalWriter 얇은 미러 — stem·파일명 규약 동일·경로 = `data/us/ledger/counterfactual/`. **KR 리더 round-trip 실계약 테스트**(load_shadow_closed_trades 로 US 이벤트 → ClosedTrade 복원) | `_krw` 필드명 = KR 유산·값 = USD(Market enum 이 도메인 구분 — 문서 명시) | `us_trade/manage/us_trade_journal.py` |
| **us_shadow_runner** | CLI(--once/--loop): 후보 로드→시나리오 등록→tick 폴링→persist/원장 | 등록 게이트 = 오늘 trading_date 후보만(과거 재무장 차단)·거버너/스테일 env 배선·pending-only 심볼은 시간외 폴링 skip(콜 절약) | `run_tick` 순수 주입형(stub e2e 테스트) | `us_trade/infra/us_shadow_runner.py` |

## 검증 (완료 게이트 증거)

신규 테스트 31(카탈로그/시나리오/북 분기 전수 + KR 리더 round-trip + run_tick e2e + 검수 pin 4) ·
전체 pytest **10278 passed·2 skipped·실패 0** · ruff clean · KR 승격 = git diff -M 본문 0 실증(검수).

## 잔여/미해결

research.md §5 표(전부 소유 트랙 등재): P-U4-1 touch-fill/폴링갭 낙관 → 분봉 fill(U4b)+파리티 게이트
(U6) · P-U4-4 현금/BP 원장 → **U5 라이브 hard gate**(전역 plan §6-6) · P-U4-5 레짐 게이트/코호트 →
레짐 소스 확정 후 · P-U4-8 저널 phantom → U5 원장 하드닝 · P-U4-2/3 → U5. 가동 절차 = 평일 저녁
US 스캔(u3) 후 `us_shadow_runner --loop`(관측 목적 — strategy-reviewer 조건부 허용 조건 = 등재 완료).
