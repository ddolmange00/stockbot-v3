# 동적 트레이딩 프로그램 — 시나리오·진입·관리 전면 재설계 (2026-07-07)

> **발주**: 대표님 /loop 지시 2026-07-07. **정책 정정 포함** — ①불타기(수익 중 추가) 금지 아님·허용 ②물타기는 **충동적만 금지**, 계획된 물타기·관리 중 적절한 추가는 허용 ③ATR 고정 손절 폐기 → 차트 구조(멀티TF 지지저항·피보나치·패턴·이평) 기반 ④북극성 = "실제 전문 트레이더의 동적 방식"(상황 적응 진입·뉴스 체크 등 풍부한 관리). memory `feedback-pro-trader-dynamic-20260707`.
> **근거**: research/03(외부 4축 다출처)·research/04(내부 실코드 인벤토리)·2026-07-07 5축 감사(S1 확정: tier-ATR 손절 22~44% → R 임계 도달 불가 → STOP_MOVED=0·익절 반납. shadow 5포지션 실증).
> **원칙**: prior-first(문헌 prior→env 노출→shadow forward 보정), 파라미터 하드코딩 단정 금지, look-ahead-safe, SL 올리기만(monotone-up), 총리스크 1R 고정, 실자본 게이트 별도 유지.

## 0. 진단 요약 (왜 갈아엎나)

| 증상 | 근본원인 | 위치 |
|---|---|---|
| 스탑 못 올림·익절 반납 (5포지션 STOP_MOVED=0) | tier-ATR 손절 22~44% → R 단위 임계(arm 0.75R/TP1 1R) 구조적 미도달. **손절폭 상한·백스톱 전무** | `engine/risk/risk_sizer.py:247-262` (atr_mult×일봉ATR, micro=2.5) |
| stop_source 미지정 6/9 전략 → 전부 ATR fallback·선제손절 비활성 | S03d/S03s/S04/S06/S07/S08 = None | `engine/strategy/strategy_spec.py:131-212` |
| 시나리오 target/rr 채움률 ~55%·rr<1.0 만연 | breakout 진입앵커=저항인데 target도 "진입 위 저항"에서 찾음(소스 충돌) + stop폭 과대 | `engine/strategy/trade_plan.py:112-128` |
| 계획 stop ≠ 실행 stop (이원화) | scenario `floor−0.5ATR` vs sizer `atr_mult×ATR` | trade_plan.py:41 vs risk_sizer |
| 레벨이 사실상 일봉 단일 TF | 주봉 저항 부재·분봉 멀티데이 부재·피보/measured-move/MA엔진 부재 | research/04 §3-4 |
| 관리 액션 1차원 (hold/TP/trail만) | 피라미딩 스키마 미지원·뉴스/공시 관리루프 미배선·time_stop 미배선(F12) | `engine/position/models.py:44-49` 등 |

## 1. Phase 0 — 손절 구조화 즉효 수리 (S1 제거) ★최우선

> 목표: "손절은 진입 근거 무효화 지점이 정하고, 폭이 과대하면 셋업을 버린다". shadow 전용 경로(실주문 없음)·order_loop 동일 primitive라 라이브 전파도 함께 수리됨.

- [x] **P0-1 stop_source 전 전략 배선** (`46590a0`): `_STOP_SOURCES`에 `resistance` 추가, S04/S08=`resistance`·S03d/S03s=`support_zone_lo`·S06/S07=`support` — 전 9전략 non-None.
- [x] **P0-2 buffer 표준화** (`16448c6`): `STOP_BUFFER_ATR` env 0.4 SSOT — sizer structure 경로 + trade_plan `_K_STOP_ATR` 통일(byte-identity 테스트·드리프트 가드).
- [x] **P0-3 min-floor** (`16448c6`): `STOP_MIN_ATR` env 1.0, structure 경로만(`stop_basis="structure+floor"`), scenario 미러.
- [x] **P0-4 손절폭 상한 skip 게이트** (`4714aca`): `MAX_STOP_PCT_DAY/SWING`(0.03/0.08, (0,0.5) fail-loud) — 공통 판정식 `portfolio_gates.stop_width_breached` → RiskEngine `_chk_stop_width` 하드블록(`STOP_TOO_WIDE`, entry-only) + shadow 3 진입 사이트 미러. reject 사유 로깅(silent-0 방지).
- [x] **P0-5 회귀 가드** (`4714aca`): 신규 42 테스트(`test_s0d_phase0_structure_stop.py` 270줄 포함). **6232 passed 2 skipped·ruff clean**(committed-state).
- ✅ **검수·병합**: v3-safety 1기(2026-07-07) — 방화벽/submit/kill/reconcile/EXIT 무접촉 diff 실증·stop<entry 보장·게이트 entry-only·fail-loud·판정식 SSOT 단일 CONFIRMED, S0/S1 실피해 0 → **MERGE OK**(`self-reviewed, no cross-model` — 진입 게이트 additive라 실피해 벡터가 안전 방향). skeleton-flow에 ff 병합(4714aca). 잔여: scanner 경로 scenario stop env 미전파(default 동일·드리프트 가드로 닫힘, 귀속 P2 T-4)·style None→DAY 보수(귀속 multi-sleeve).
- 효과 정량(감사 실측): stop폭 7%였다면 007610 +13.3%=1.90R → TP1+BE 발동. 5포지션 중 3개가 익절 실행됐을 것.

## 2. Phase 1 — 멀티TF 레벨 맵 엔진 (foundation)

> "종목 하나 → 멀티TF 레벨 존 맵(가격·소스·TF·강도)". research/03 E1 스펙.

- [x] L-1 주봉 레벨 (`cdd7667`+`2800219`): `weekly_levels.py` — 주봉 swing N=3 확정 스윙, 주봉 저항 신설. KeyLevels `weekly_support/weekly_resistance`.
- [x] L-2 MA-레벨 엔진 (`cdd7667`+`2800219`): `ma_levels.py` — SMA 5/20/60/120/224·근접 게이트 2×ATR·strict 경계. `ma_support/ma_resistance`.
- [x] L-3 피보나치 (`cdd7667`+`2800219`): `fibonacci_levels.py` — 임펄스 ≥3×ATR, 되돌림 38.2/50/61.8·확장 127.2/161.8. `fib_support/fib_resistance`.
  - ✅ 검수 1기(code-reviewer): look-ahead/수학/honest-None SOUND, **F1(S2) 적발** — plain support/resistance 방출이 level_respect arming·support_break veto를 침묵 변경(min-merge가 veto 약화) → **네임스페이스 격리로 수정**(KeyLevels optional 6필드, supply_zone 선례 동형·전용 병합 집합·plain/confluence 비합류 핀 테스트·가드 3종). F2(경계 strict) 동반 수정. 병합 `0c30e41`, 병합 트리 pytest exit 0·ruff clean. **네임스페이스 레벨 소비자 = L-6 병합기(귀속)**.
- [x] L-4 패턴 measured-move (`51ce6e4`+`ebe3d2d`): KeyLevels `pattern_target`(min 병합·전용 집합 격리). **9패턴 커버**(rect/asc_tri/sym_tri/cup/flag/pennant/double·triple_bottom/iH&S — 공식 검수로 전 패턴 등가 확정, cup 깊이 base 정합 수정), 모멘텀류(52w/squeeze/pocket/surge)=패턴폭 없음 → honest 무방출(트레일 대상). bearish CONTEXT 미방출(정확).
- [x] L-5 Value Area (`9fecceb`+`ebe3d2d`): `compute_value_area`(POC 동률 중앙근접·70% 2-bin 확장) → `vp_poc/vah/val`(all-or-nothing). `_build_vap_histogram` SSOT 추출 = pre-refactor 교차 실행으로 byte-identity 실증 + 하드 스냅샷 가드.
  - ✅ 검수 1기: 공식 정합·VA 알고리즘·look-ahead·가드 3종 전부 SOUND, MINOR 2건 정합 수정 후 병합(pytest 6345·ruff clean). 소비자 = L-6/T-1(슬라이스 C 진행 중).
- [x] L-6 멀티TF 병합기 (`6e86ca9`): `engine/strategy/level_map.py` `build_level_map` — **영속 KeyLevels 스칼라 24소스로부터의 순수 함수**(계약 list 필드 없음·결정론·TF가중 주3.0/일2.0/MA·패턴1.5/피보·intraday1.0·다양성 보너스·0.5ATR greedy 존 병합·limit_up=hard_ceiling 별도). `level_confluence` 재사용 불가 판정(메타 운반 불가) — 동형 규율 신규. **LEVELMAP_* env = 정직 미배선 확정**(`6cbeed0` — 프로덕션 소비자가 scanner 단독[Settings 부재]·검수 grep 재확인 → dead-config 회피, default SSOT+드리프트 가드. 트레이더 소비자 생기면[P6-4/5 live ladder] 그때 배선). 잔여: F5 셔플 테스트 강화(MINOR).
- [x] L-7 KR 하드 오버레이 (`f7268fe`): 상한가 hard_ceiling(L-6) + **정적 VI 상방 트리거가**(`LevelMap.vi_static_up = prior_close×1.10`) — limit_up 역산은 probe 실측 오차(~4틱·49% mismatch)로 REJECT, `KeyLevels.prior_close` 원본 운반(limit_up producer가 기보유·additive-optional). 라운드넘버 = 합의 약함(관통 빈번) → 의도적 미구현(E1 근거 lock). 트레이더 소비(진입 시 VI 벽 인지)는 P6-4/5 귀속.
- 재사용: `_swings.py`·`level_confluence.py`·`htf_support.py`(레퍼런스 패턴)·`overhead_supply.py`·`anchored_vwap`·`limit_up.py`. 분봉 멀티데이 저장층(4H/1H)은 데이터-게이트로 후순위 유지.

## 3. Phase 2 — 익절/목표 산출 고도화 + RR 게이트

- [x] T-1 target 소스 재설계 (`0a60556`): `_scenario_target` → level_map 기반(entry+0.25ATR 위 최근접 존·24소스·자기참조 배제). 신고가=트레일 모드 None(honest·docstring 명시). limit_up 클램프·degenerate 가드 보존(검수 실행 확인). 구 후보 폴백 동등. 채움률 실측 +0~+3(구 후보는 신규 생산자 이전 산출물 — 다음 스캔부터 실효).
- [x] T-2 익절 사다리 완결 (`79f4b76`): R-사다리·R검증·트레일 전환 = 기실재(재평가 확정) + **target-앵커 TP1 모드 신설** — `tp1_price = min(entry+tp1_r×R, target_at_entry)`(env `TP1_ANCHOR`, 기본 r_multiple=byte-불변 그리드 증명·structure_target은 owner A/B 노브). Position.target_at_entry 동결 배관(M-2 동형·live 미스탬프=자동 폴백). ✅ 검수 MERGE-OK(경계 정합·폴백 단일지점·realized-R 왜곡 불가[shadow 체결가=관측가·live exit_price 미소비] 전부 CONFIRMED)·병합. 잔여: live target 스탬프 = P6-4/5.
- [x] T-3 최소 R:R 게이트 (`abf29fc`): `portfolio_gates.rr_too_low` + RiskEngine `_chk_min_rr`(RR_TOO_LOW·stop_width 직후) + shadow 3사이트 미러(P0 동형 SSOT). target None=면제(트레일 허용). env MIN_RR_DAY 2.0/SWING 3.0 fail-loud. ✅ v3-safety MERGE 승인(entry-only·fail 방향 전분기 실행검증·기존 RR_BELOW_ABSOLUTE_MIN은 라이브 dormant 확인). 잔여: scan-time target vs live entry 미세편차=shadow 관측(fail-open 안전)·진입가 개선 대기 전환은 X-2 귀속.
- [ ] T-4 시나리오 커버리지: top_n 제한(candidate_writer:112) 재검 — 전 스캔 종목 시나리오 필요성 owner 확인 후 확장.

## 4. Phase 3 — 동적 포지션 관리 (액션 풍부화)

> 상태머신: `INITIAL → PARTIAL_1 → RUNNER` (+PYRAMIDING 플래그). research/03 E4 §6 매트릭스.

- [x] M-1 BE 노브 (`5e3fc12`): arm_r/lock_r **이미 env 노출 확인**(ARM_R/LOCK_R — 조사로 중복 배선 회피). 현행 0.75R arm=giveback-arm 축(E2 "+1R BE trap"과 다른 축) docstring 정리. E2 권고 2.0은 ARM_R 상향으로 shadow A/B 대상. 구조 higher-low BE=데이터-게이트 잔여(M-8 귀속).
- [x] M-2 Chandelier-근사 트레일 (`5e3fc12`): RUNNER/TP2-start trail = `max(fixed-R, high_water−TRAIL_CHANDELIER_MULT(3.0)×atr_at_entry)` — **20k fuzz로 완화 불가 기계 증명**·raise-only 재사용. atr_at_entry=진입 시 일봉 Wilder ATR 동결(3경로 동일 소스·plan은 build-시점 anchor·ADD 후 불변 — 검수 CONFIRMED)·None=미평가(live byte-불변). ✅ 검수 GO(결함 0)·병합. 잔여: 구조 트레일(스윙로우)=데이터-게이트·소형주 5× tier 분기=shadow 후·trail_basis cohort 스탬프(창의 제안, 후속 슬라이스 후보).
- [x] M-3 giveback 청산 (`0aac925`): manage 분기 3.4 — arm=MFE≥`GIVEBACK_ARM_R`(1.0) ∧ 반납률≥`GIVEBACK_FRAC`(0.4) → FULL_EXIT. v3-safety GO(수학·precedence·live FULL_EXIT 보호 상속 CONFIRMED). ff 병합. 잔여 문서 lock: price<entry 시 gb_frac>1 = 보수 방향(무해).
- [x] M-4 피라미딩(불타기) shadow-first (`82a6dc7`·`aef2121`·`45c934b`): manage 분기 6.5 ADD(신고가 ∧ MFE≥PYRAMID_ARM_R 1.0 ∧ count<PYRAMID_MAX_ADDS 3·크기=직전×0.5). `pyramid_new_stop` SSOT(1R 불변 검증식 수치 고정: 100주@100/stop90 +50주@110 → new_stop 96.67·총리스크 정확 1R). Position 불변식 `qty_open<=qty_initial+qty_added_total` 재정의(added=0 byte-identity 테스트). shadow 집행(gross/DD 캡)·live=명시 no-op(stop 미적용 실증 — raise-only 위반 경로 0). ✅ v3-safety MERGE-OK(6초점 SOUND·손실중추가 구조 불가 증명·병합 8b84485·pytest exit 0). 잔여 귀속: live ADD 실배선+high_water 갱신 = P6-4/5 별도 order-path 검수 필수.
- [x] M-5 계획된 물타기 확장 (`ae3a170`): breakout 계열이 X-2 chase-강등 QUEUE에 들어갈 때 **2-leg 리테스트 사다리**(leg1=돌파선 리테스트·leg2=support_zone_hi·stop=zone_lo−buf, trig>hi>lo 강제·1R 캡=TranchePlan 무변경 재사용). zone 부재=fail-open(단일 진입도 금지 — chase-강등의 유일 진입로=리테스트). `_finalize_ladder_plan` 공유 추출(눌림·리테스트 이원화 0 — 검수 line-by-line 거동보존 CONFIRMED). env BREAKOUT_LADDER_ENABLED(기본 true). ✅ 검수 APPROVE(결함 0)·병합. shadow 전용 — live 사다리 = P6-4/5+L3 귀속.
- [x] M-6 NEWS_INVALIDATION shadow-first (`bc6f751`): 순수 평가기 `news_invalidation.py`(tri-state·anticipatory 미러) + observe 폴링(보유 심볼·300s·fail-soft 전건) + shadow FULL_EXIT(`news_invalidation`→FINAL·unpriced=pending flush·persist 라운드트립). 화이트리스트=기존 classify_disclosure 7종(상폐/횡령/감사거절/부도/거래정지/감자/유증). DART=observe 세션-수명 싱글턴(cap 소진 bounded·warning 표면화). ✅ 검수 GO(크래시/오청산/이중청산/rate폭주 REFUTED)·병합·pytest exit 0. **정책 결정: news 청산은 cohort net-R에 포함**(제외 시 공시위험 셋업 낙관 편향). 잔여 귀속: ~~live 배선(별 슬라이스)~~ **✅ live 배선 완료(2026-07-08 §5.5 참조)**·분류기 4유형 확장(CB/BW·불성실공시·5%매도·실적악화 — 어휘 부재, owner)·overnight 윈도우 2일 확장(1줄, owner)·trader env DART_API_KEY 주입(owner 운영).
- [x] M-7 time-stop 실배선 (`0aac925`, F12 부분 해소): manage 분기 7(최하위·선점 없음)·shadow `seen_trading_dates`→bars_held persist round-trip·env 4종. ~~잔여(귀속 AB-0003)~~ **✅ live bars_held 배선 완료(2026-07-08 §5.5 — AB-0003의 time-stop 축 해소·sector cap/쿨다운 등 잔여 축은 AB-0003 유지)**.
- [x] M-8 레벨 이탈 종가확정 (`14bebb5`): 마감 윈도우(15:20+ KST) 관측가=종가 근사로 structure_lo 이탈 판정 → shadow FULL_EXIT `close_confirm_break` + 대기주문 reap(`decide_support_lost` 소비처 — X-4 defer 논거 해소). anticipatory(장중 지속이탈)와 병행·DAY는 eod_flatten 선점(이중처리 REFUTED). ✅ 검수 MERGE-OK. 윈도우 상한 미강제=의도(15:30+ 관측가=확정 종가, 문서 lock).
- [x] M-9 부분 손절 (`14bebb5`): manage 분기 3.45 — INITIAL_RISK ∧ 손실 ∧ stop 거리 60% 침투 시 잔량 50% 축소(1회 한정·stop 무접촉). **기본 off**(`RISK_CUT_ENABLED` — E4 합의 약함, owner shadow A/B 노브·off=byte-불변 핀). manage 오버라이드 전략은 spec-level opt-in 필요(owner 정책 귀속).

## 5. Phase 4 — 동적 진입 집행

- [x] X-1 RVOL 확인 게이트 (`197d7b9`+`055bbae`): breakout-family 한정 절대 floor 2.0(rvol_confirm 트리밴드와 별개 축·이원화 회피) + 장중 turnover 하한(50억 재사용·price×acml_vol 보수 근사). 발화 틱 소프트 보류(WATCH·reject 아님). 패밀리 파티션 fail-loud 가드. **time-of-day 정밀 정규화 = 데이터-게이트 잔여**(first5m_volume 원장 14d 축적 후 v2 — 현행 session-elapsed 정규화로 게이트).
- [x] X-2 chase-cap R:R 정규화 (`1ec3eda`+NIT 정정): `_chase_demoted` 3판정(rr_now<2.0 / 상한가 dist≤5%[정타 >= 포함] / vi_recent 재개창) → IMMEDIATE→QUEUE 강등(기존 % cap 병존·더 보수 우선). target/stop None=면제(fail-open)·T-3와 동일 persisted 소스(이원화 0). ✅ 검수 병합 가(CRITICAL/MAJOR/MINOR 0)·live 거동 변경은 strictly 보수(진입 억제만). 상방 VI chase 강등 = X-3 2부 완료.
- [x] X-3 VI 게이트 1부 (`78fb8d8`+`197d7b9`): `PriceSnapshot.vi_active`(inquire-price 기존 payload의 vi_cls_code/ovtm — **추가 API 콜 0**·probe 정합·None fail-open) → VI 중 진입 PAUSE + 재개 후 60s 보류(ViResumeTracker·prune). shadow==live 같은 순수함수·env SSOT. ✅ 검수 MERGE OK(파서 시맨틱·entry-only·fail-open 실증)·병합. 잔여: 상방 VI→chase 강등(2부·X-2와 함께).
- [x] X-4 reap 강화 부분 (`672257e`): VOLUME_GONE(rvol<1.0 건조·fail-open) shadow pending/plan 양 사이트 배선. **SUPPORT_LOST = primitive만**(장중-터치 취소는 resting BUY 체결모델상 기대수익 상방편향 — fill-before-stop 논거 검수 CONFIRMED) → **종가 확정판 M-8 귀속**. live reap 사이트는 L3(probe-gated) 귀속.
- [x] X-5 점심 소프트 억제 (`6cbeed0`+docstring 정밀화): breakout-family IMMEDIATE→QUEUE 강등(11:30-13:00 KST 반개구간·`is_in_kr_window` SSOT·env LUNCH_SUPPRESS_* fail-loud·off/now-None=byte-불변). ✅ 검수 MERGE-OK(MINOR=docstring 과잉단정 정정 — 멀티타입 겸유 후보는 reclaim 라우팅이어도 억제, 의도). EOD 규칙은 기존 eod_flatten 기실재.
- [x] X-6 probe 진입 — **M-4로 충족 판정**(`f7268fe` ⑤ 재평가): E3 §2-1의 base=100%/Add=halving 프로토콜이 M-4 트리거·크기·깊이·1R 불변과 정확 일치. "축소 첫 진입"(구 ENTER_SMALL)은 owner가 P2에서 의도 폐기 — 잔여 스코프 0.

## 5.5 야간 캠페인 (2026-07-08 새벽 — 사다리 이론구현·live 배선·전략 주입 배선 ①②③)

> owner 지시(07-07 밤): "사다리 이론값 구현(픽스 금지·종목별 동적) + 동적관리 완벽 구현 + 배선 ①②③ 전부 병렬".
> Fable 지휘·opus 서브 8기(조사 3·구현 5)·검수 5기(전부 MERGE-OK)·직렬 병합 7·pytest 6717→6805·ruff clean 유지.

- [x] **배선① 화이트리스트 파생 붕괴** (`a664e61`): `strategy_catalog.py` 신설(contracts층 데이터-only·전략 정체성 1행) → PLAYBOOK_ORDER/PLAYBOOKS/_RANKER_GRANTED 파생(byte-identical equality 테스트 박제). firewall 핀=리터럴 유지+일치 assert(tautology 회피 — 진입권한 브레이크 보존). ✅ 검수 MERGE-OK(MINOR 3 — "중복 0"→"이원+등식가드" 정직화·행 재배열=CI 테스트 커버·producer 어휘는 배선② 착수 시 재검 귀속). **전략 추가 = 카탈로그 1행+정책 1행+테스트 핀**.
- [x] **배선②-s1 관찰 승격** (`c69e71f`): P1 ORB·P3 chase 판정의 암묵 원시 관찰 → measurement raw_factors 스탬프(`orb5_pos_pct`·`session_high_offset_pct` — 판정과 동일 완결봉 입력·additive·invariance 테스트). lead 직접 diff 전문 검수. 잔여 = ②-s2 판정 재구성 트레이더측 이동(dual-run divergence 측정 후 컷오버).
- [x] **배선③-a shadow 포지션 정체성 재키잉** (`0978546`): book 3딕셔너리 `symbol|strategy_id` 복합키·persist v2+구 v1 무손실 복원·거동 byte-identical(dedup은 symbol 단위 유지). ✅ v3-safety MERGE-OK(8각도 기각·산술 diff 0 기계증명). 잔여 = resolver 1:1 전제 해제(③-b 필수 숙제).
- [x] **배선③-b shadow 복수 setup 공존** (`e44c7ec`+`2af0c1d`, **F2 완전해소 — shadow**): dedup=`has_setup(symbol,strategy)`·종목 합산 cap(max_position_pct 재사용 — 신규 매직넘버 0)·복수 setup 순회(PLAYBOOK_ORDER 결정론·vote 반전 불변)·resolver 다중화(V-3 숙제 해소)·heat/gross 자연 포함. ✅ v3-safety **FIX-THEN-MERGE → 수정 → 좁은 재검 PASS**: **F-1 MAJOR 적발**(공존+악재공시 시 monitor interval-gate가 같은 틱 2번째 setup에 None → 악재 종목 두 번째 setup ~5분 생존·실행 재현) → 근본수정(패스당 심볼 1회 폴+캐시 공유·추가 API 콜 0·red→green+폴 1회 기계 핀). EOD per-position 격리 = F2 원사고(스윙이 day EOD에 강제청산) 재발 없음 확인. **잔여 귀속**: live 공존 = 브로커 reconcile ★최난관 별도 트랙(§7 가상원장 Phase 3)·공존 cohort 첫 표본 관측(shadow).
- [x] **사다리 동적 배치 — 기하** (`0d70652`): `place_dynamic_ladder` 순수함수 — leg1=max(최근접 구조, anchor−0.5·ATR[Alvarez B급])·leg2=max(2번째 구조, anchor−1.0·ATR[미검증 prior])·임펄스 되돌림 59% 클램프/67% 무효화[Bulkowski n=1,956 실증]·ttl 힌트. 기본 dormant(coordinate-identical). ✅ v3-quant MERGE-OK. **[정정·검수 V-2 F3]** 무효화 밴드 서술 = "(59%,67%) 강제"가 아니라 **retrace_mid=하향 소프트 클램프·실효 hard 제약 = leg2>invalidation(67%가)** 단 하나.
- [x] **사다리 동적 배치 — 실배선** (`c11dac5`): `build_structures_below`(24소스 _collect 재사용)·두 호출부 주입·env `LADDER_DYNAMIC_PLACEMENT`(기본 true·prior-first)·`DEFAULT_TRANCHE_SPLIT` 60/40→**50/50**(QS SPY 유일 실증 — 60/40은 env A/B)·provenance 측정축. ✅ v3-quant MERGE-OK. **잔여 귀속**: ①임펄스 밴드 미발화(분봉 스윙 데이터 게이트 — F11 계열, `detect_swings` 배관 시 활성) ②invalidation_price reap/취소 집행(placement 소비 후속 슬라이스) ③50/50 vs 60/40 = shadow cohort A/B(`provenance ladder_*` 축) ④**structure_lo 이동(zone_lo→leg2)의 선제청산 앞당김 거동 = shadow cohort 관찰**(M-8/X-4/anticipatory 3소비자 — 검수 V-5 MINOR-2·내적 정합 판정·발화 타이밍 실측으로 확정) ⑤leg_source family 입도(창의 후보).
- [x] **live time-stop bars_held 배선** (`ba50531`+스큐수정 `b79703e`, **AB-0003의 time-stop 축 해소** — chandelier ✅(M-1/2)·장마감 ✅(기존 EOD)·MDD ✅(R2)이나 sector cap·재진입 쿨다운은 AB-0003 잔존): LoopLedger.seen_trading_dates(shadow 의미론 동형·priced-only add)+RuntimeState additive 영속(구 state 하위호환·크래시 윈도우=과소=HOLD 보수 방향). shadow 실함수 parity 테스트. ✅ v3-safety MERGE-OK(8각도 기각). 잔여 귀속: F9 EOD-skip 미세 비대칭(eod_flatten↔time_stop 구조적 배타=무해) = shadow cohort 관측.
- [x] **live NEWS_INVALIDATION 배선** (`48f003f`): M-6 순수 판정기 재사용(SSOT 단일·로직 복제 0)·중복 DART 폴 0(shadow XOR paper 데몬 상호배타)·exit-side only·governor 어휘 등록. ✅ v3-safety MERGE-OK(S0/S1/MAJOR 0). **잔여 귀속**: ①anticipatory↔news 동시발화 순서 의존 회귀 테스트 1건(현재 코드 순서상 정확·미래 재배치 방어 — 이 plan 항목이 등록처) ②30s 동기 DART 폴의 다중보유 tick cadence 지연 = shadow 가동 실측 후 `NEWS_CHECK_INTERVAL_SEC`/timeout 조정 ③동시 데몬 수동 기동 금지(운영 규율·최대 2배 폴 bounded).
- [x] **live 피라미딩 ADD 실배선** (`85c2fe3`+S2수정 `014fe7d` — live 배선 3종 완주): **편차 승인** = paper 브로커 view가 position-level이라 order-level deferred-fill 구조 불가(검수 QTY_OVER_ORDER 실증·대안 부재 CONFIRMED) → shadow `_apply_pyramid_add` 동형 관측가 즉시 grow(두-모드 원칙 정합·pyramid_new_stop SSOT 1R 손계산 재현). 6게이트 선평가(kill·daily·DD·session·working·gross 증분)·raise-only·pyramid 필드 영속(재시작 브릭 실결함 동반 수리). ✅ v3-safety **FIX-THEN-MERGE → S2 수정 → 좁은 재검 PASS**: **S2 적발**(pre-grow 크래시 창 → 재부팅 후 ADD 재발화 = 이중 매수) → 제출 前 durable 멱등 마커(진입 open_buys 패턴 + fail-open 특성상 즉시-persist 강화·persist 실패=롤백+no_submit)+boot 5분기(B2 회복 grow가 **S3도 폐쇄**·B3 미체결=차단+day-order 만료 자동해소)·red→green 기계증명. **잔여 귀속**: B4 부분체결 크래시=기존 surplus fail-safe(변경 0)+order-level 정밀 흡수 = §7 가상원장/prod order-inquiry 트랙 · 관측가≈체결가 슬리피지 1R 편차 = 동일 트랙 · 실자본 첫 ADD = attended 관측.
- [x] **배선②-s2 판정 재구성 dual-run** (`08416e9`): 카탈로그 자격 선언(grant_trigger_tags — emit 1:1 cross-ref)·순수 재구성·loader divergence 측정 3축(agree/divergence/unreconstructable). EVENT_CONTINUATION = 정직 UNRECONSTRUCTABLE(랭커 복합 게이트 재구현 = 이원화). producer↔재구성성 불변식 pin(V-1 MINOR-3 해소). **잔여 = 컷오버**(재구성이 권위) — 게이트: shadow divergence 0 실측 + S08 랭커 게이트 이동 owner 결정.
- [x] **공존 live A: 재키잉** (`33d265f`+S2수정 `fdab87c`): live 관리 상태 복합키(keys.py 중립 승격)·구 v1 무손실·legacy None=bare 보수 유지. ✅ v3-safety FIX-THEN-MERGE → S2(base_gross 복합키 이중계상 — 4호출부 symbol-view 정합화) → 재검 PASS.
- [x] **공존 live B: 개방** (`ec1d70a`+MAJOR 3 수정 `55cd109` — **파리티 게이트 완주**): 진입 복수 setup 순회(열거 SSOT 승격)·dedup=(symbol,strategy)·종목합산 cap(추출 순수함수 소비)·SELL sidecar 귀속·마커 setup 귀속·rehydrate **setup별 배분**(R0~R4)·틱스코프 직렬화(4페이즈)·뉴스 F-1 캐시 미러. ✅ v3-safety FIX-THEN-MERGE: **MAJOR 3 적발·수정·재검 전건 CLOSED** — ①크래시윈도우에서 정상 setup 스톱 상실(→durable 무조건 re_adopt+잔여 귀속) ②크로스페이즈 직렬화 붕괴(→ordered_symbols 틱 승격) ③deferred escalation 유실(→직접 수집·구조 예방). **잔여 귀속**: ①실계좌 공존 크래시윈도우 재부팅 셰이크아웃 = 점화 attended 항목 ②R2 유도 체결가 근사 = shadow 공존 첫 실측 ③R3 n==1 비대칭(byte-identity 보수 유지) = 관찰 ④pyramid×ladder R 회계 owner 갈림(기등재).
- [x] **사다리+동적배치 live 배선** (`65e0751`+MAJOR수정 `d7d058d` — 파리티 갭 폐쇄): live QUEUE 진입 개통(기존 = 사다리 후보 진입 0 실측) — leg1=**정식 RiskEngine 16 하드블록 경유** resting LIMIT(부분 재구현 0 검수 실증)·leg2=합성 트리거(동시 복수 브로커 주문 금지 — 피라미딩 마커 기계 재사용·이중매수 0)·grow=shadow `_rebuild_position_on_leg` 동형·placement/앞당김 parity 수치 대조. ✅ v3-safety FIX-THEN-MERGE → **MAJOR 수정**(arm_breakeven×leg2 whipsaw: 래칫 후 leg2 체결 = 즉시 스톱아웃 매수 + Q2 1틱 미보호) = **stop래칫 disarm 게이트 양측 공동 배치**(`current_stop≥leg2 → disarm`·red→green 4종) → 재검 PASS. **잔여 귀속**: ①leg2 체결가=관측가 편차(계획가 대비 우호 방향) + order-level 정밀 = §7 가상원장/prod order-inquiry ②**pyramid×ladder 공존 R 회계 = owner 갈림**(불타기+물타기 동일 포지션 공존 허용 vs 상호배타 — 검수 MINOR·현재 마커 분리로 이중매수는 차단·R 분모 회계만 이원) ③3-leg 확장 시 앞당김 수학 재검 lock(현 2-leg 수학 동일 증명) ④boot B1 등가 방어층(원자 save 전제 무해·corruption 시 재검).

## 5.6 대시보드 정직화 + 구조 시나리오 + 하락장 저점매수 (2026-07-08 오후 — owner 대시보드 문답)

> owner 지적: ①대시보드 빈칸 = 설계 부족(모든 후보에 계획 필요) ②하락장 저점매수 왜 하나도 안 됨.
> 진단 감사(fabrication 0·빈칸=playbook 종속·저점매수 원천차단 아님/coverage공백) → 설계 확정 → 구현.

- [x] **대시보드 fabrication 감사** — 대시보드 3계층(렌더·observe 투영·candidate_writer) **임의 생성 0건**(전부 시스템값 read-through·sanitize-only). 빈칸 = `build_trade_plan`이 playbook 없으면 scenario 전 None 연쇄(설계 종속·누락 아님). 스캔 출처(engine_votes)는 이미 "관점" 컬럼 표시 중.
- [x] **②+③ 구조 시나리오 탈종속 + 사다리 후보적재** (`739d304`): `build_trade_plan`에 레벨맵 기반 generic 지지-눌림 시나리오(archetype None일 때만·playbook 있으면 setup 기하 byte-identical) + `nearest_support_zone_below`(셋업 독립 레벨맵 SSOT — vp/weekly/ma/supply 병합으로 degenerate 급감) + `ladder_leg1/2` 후보적재(트레이더 동일 순수함수·impulse=None). `scenario_basis=structure_generic` 라벨. TradePlan.legs dead 제거. ✅ v3-quant MERGE-OK: **override airtight**(registry SSOT 단일화 — primary 非None⟹archetype 非None⟹generic 진입 불가·243케이스)·**진입 격리 이중게이트**(watcher:222+shadow — allowed_playbooks 없으면 진입 0)·order-path diff 0. **모든 후보에 1/2차·손절·타깃 표시(참고)·봇은 그것만으론 진입 안 함.** **잔여 귀속(§3-J)**: generic 후보를 진입 대상으로 승격 시 role-reversal 지지 semantic 게이트 필요(현 격리라 무해·승격 시점 귀속).
- [x] **CRR 하락장 저점매수 셋업** (`13d6f50` — 개방·shadow-first): 진단 = 저점매수 **원천차단 아님·coverage 공백**(dip-buy 엔진 3종 전부 `close>MA200` 우상향 필수 → 하락장 SWING_PULLBACK_BUY 0). 조사(양트랙) = 순수 oversold net-negative(Choe-Kho-Stulz KR 반증 포함)·**투매소진+반전확인+질필터 결합만 조건부 net-positive**. 설계 = CRR(하드 ④volume reclaim 종가·⑤질필터 = falling-knife 방어선 / soft ①②③ env) → DOWNTREND에 MA200 대신 CRR → **VALUE_PULLBACK_BUY 신규 playbook**(SWING_PULLBACK 재사용 금지=thesis 역전). 이미 배선된 quality_reversal_cohort 진입 게이트 승격. **shadow 관측 = CRR이 순진한 저점매수와 실제 다른지(cohort net-R 비교로 반증)**.

## 6. 실행 규율

- **순서**: P0(즉효 수리) → Phase 1(레벨 맵) → 2 → 3 → 4. P0는 독립·즉시. M-3(giveback)·M-7(time-stop)·M-8은 레벨 맵 불요 — P0 직후 조기 슬라이스 가능.
- **모델 라우팅**: fable=설계·지휘, 구현=opus, 기계 편집=sonnet. 검수=safety-auditor 1기 선행→수정→좁은 재검(deep-review 남발 금지).
- **브랜치**: 구현은 `refactor/skeleton-flow` 기반 feature 브랜치(동시세션 write-race 회피, 명시 pathspec 커밋). skeleton→main 승격(ff 가능 확인됨)은 owner 게이트.
- **파라미터**: 전부 env + 문헌 prior 명기 → shadow forward 보정(prior-first SOP). 유파 갈림(손절 상한·BE 시점·트레일 배수·giveback %)은 문서에 [이견] 보존.
- **불변식(유지)**: SL 올리기만·총리스크 1R·충동적 물타기 구조 차단·look-ahead-safe·honest-None·실자본 게이트.
- **감사 잔여 연계**: high_water 정체=정직한 미상승 확정(피드 정상)·관리 로그에 last_price 부재(관측성 S3)는 M 슬라이스에서 동반 수리.
