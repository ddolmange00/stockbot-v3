# flow/13 — 전략 레이어 (L1) · plan (구현현황·계약)

> stage 세부 설계·구현현황 SSOT. 관통 계약·불변식·로드맵은 최상위 `flow/system_flow_map.md`(§2 stage 13·
> §6 매매 로직 관통·§7 multi-sleeve)에만 — 여기서 중복 서술 안 함(포인터로 연결).
> 근거·prior·출처 = `flow/13_strategies/research.md` · 전략별 3단 기록 = `S##_*/{research,plan,result}`.
> 표기: ✅ 구현·가동 / 🔶 부분(한쪽 경로·훅만) / ◻ 목표형(코드 0). 검수 = self-reviewed, no cross-model.

---

## 1. L1 전략 계층 — StrategySpec 레지스트리 계약

**전략 1개 = 선언 단위 1개(`StrategySpec`).** `engine/strategy/strategy_spec.py` 레지스트리가 유일 SSOT —
9 spec 이 9 playbook 을 전량커버(import-time assert·전략 삭제 침묵 무트리거 차단). L1 불변식 5 =
전략은 주문을 모른다 · 실행은 전략을 모른다 · 리스크 한도는 전략 위 · 정체성 키 = strategy_id 단일 ·
같은 기하 계산은 한 곳(§system_flow_map §1·§5).

**StrategySpec 필드(현행)**: `strategy_id` · `playbooks` · `archetype` · `trigger_chain`(R2 흡수) ·
`activation_required`(R2 흡수) · `stop_source`(D0) · `eod_flatten`(Q2) · `manage: ManageParams|None`(P4 훅·
값 0) · `grade_risk_mult: dict|None`(P2 훅·값 0). 트리거 기하·확인 조건은 레지스트리 파생
(`derive_watcher_spec`·`derive_scenario_geometry`·`derive_activation_by_playbook`) — watcher·thesis·
activation 은 손댈 필요 없다(단일 소스).

**신규 전략 추가 절차(2단·동커밋)**:
1. `strategy_spec.py` 레지스트리에 `StrategySpec(...)` 1줄 등록(playbook·archetype·trigger_chain·
   activation_required + 관리/사이징 오버라이드).
2. `tests/unit/test_entry_authority_firewall.py` firewall pin 을 **같은 커밋**에서 갱신(진입권한 부여·
   diff 가시화 — 누락 시 진입권한 미개방으로 votes-only 에 머묾. S02 사고 = b0977a8).
   근거 이력용 `S##_*/` 3단 폴더는 선택(대표님 기록 계약).
3. ⚠️ **부분 grade_risk_mult override 첫 사용 시 숙제**(검수 latent 2026-07-05): override 내부 단조는
   `__post_init__`이 강제하나 **override+env 공통값 교차-소스 단조는 미검증**(`conviction.py:140-141` —
   예: override A=2.0 + env GRADE_RISK_MULT_B=3.0 → 유효 B>A 침묵 통과). 부분 dict를 처음 쓰는 전략
   슬라이스가 유효 배수(merge 후) 단조 검증을 conviction 조립 지점에 추가할 것.

## 2. 전략 카탈로그 · 진행 상태 (2026-07-05 현행화)

> 상태: ⬜ 선언만(레지스트리 등록·3단 미착수) · 🔍 자료조사 · 📐 plan · 🔨 구현중 · 🟢 shadow 가동 · ✅ result 박제
> **"선언"은 9/9 전량**(레지스트리) · **R1-② 카탈로그 완주(2026-07-05)**: 실값 7 = S01(stop)·S02·S03s·S04·S05·S06·S07(manage) ·
> 정직 lock 1 = S08(생산자 0+catalyst dead gate — 인프라 슬라이스 선결). S03d 는 2026-07-06 디텍터 신설로 개방(§7 [x]).

| ID | 전략 | playbook | 선언 | stop_source | eod_flatten | 3단·차등 |
|---|---|---|---|---|---|---|
| S01 | ORB 돌파(개장 레인지 단타) | INTRADAY_ORB | ✅ | `orb_low` ✅유일실값 | true | 🔨 plan✅·Q0/Q1/Q2✅·result◻·Q3◻ |
| S02 | VWAP 리클레임(단타 회복) | INTRADAY_VWAP_RECLAIM | ✅ | **`vwap` ✅**(kl stamp 동커밋) | true | 🟢 **manage+stop 실값 ✅**(2026-07-05·tp1 50% 절반익절·vwap 구조스톱+anticipatory 재이탈 근사 — `S02_vwap_reclaim/` 3단) |
| S03d | 눌림 단타 | INTRADAY_PULLBACK_RETEST | ✅ | ◻ | true | 🟢 **디텍터 신설 ✅**(2026-07-06·above_vwap∧비리클레임∧고가밴드밖∧VWAP근접 자격 게이트 — `S03_pullback/plan/02_s03d_detector.md`·manage 값=emit 가동 후 후속) |
| S03s | 눌림 스윙 | SWING_PULLBACK_BUY | ✅ | ◻(None 유지 결정) | false | 🟢 **manage 실값 ✅**(2026-07-05·평균회귀 프로파일 tp1 60%·tp2 1.5R — `S03_pullback/` 3단) |
| S04 | 스윙 돌파 | SWING_BREAKOUT | ✅ | ◻ | false | 🟢 **manage 실값 ✅**(2026-07-05·tp1 1R/25%·tp2 3R/33%·trail 2R — `S04_swing_breakout/` 3단·shadow 조정 중) |
| S05 | 모멘텀 추격(단타) | INTRADAY_MOMENTUM_CHASE | ✅ | **`prior_high` ✅** | true | 🟢 **emit 개방+실값 ✅**(2026-07-05·자격=above_vwap∧신고가1%·tp1 1.5R/50% — `S05_momentum_chase/` 3단·style union 근본수정 동반) |
| S06 | 추세추종 스윙 | SWING_TREND_FOLLOW | ✅ | ◻(None 유지 — 자가 반증 철회) | false | 🟢 **manage 실값 ✅**(2026-07-05·러너 보존 보간 tp1 25%·tp2 2.5R·trail 1.5R — `S06_trend_follow/` 3단) |
| S07 | 갭 되돌림 | EVENT_GAP_FILL | ✅ | ◻(None — 표본 0·거동 변경 금지) | false | 🟢 **manage 실값 ✅**(2026-07-05·얇은 차등 tp1 50%만 — 표본 0 과설계 금지·`S07_gap_fill/` 3단) |
| S08 | 이벤트 연속 | EVENT_CONTINUATION | ✅ | ◻ | false | ⚠️ **이중 반죽음**(생산자 0 + catalyst_confirm dead gate — 신설+AB-0004 선결·값 무주입·유형분기 prior는 `S07_gap_fill/research` §1 박제) |

전 전략 `enabled=true` 기본(shadow=실자본 아님·매매 돌려 데이터 축적·[[feedback-kill-measure-first-20260702]]).
false = 성과 부진 전략 일시 격리·수리 중만. **공통 능력(전략 아님)** = S00(graded conviction 사이징 +
레지스트리 + 관리 차등 훅 · 🟢 P0~P5 완료 `S00_common/result.md`) · S0D(동적 진입·청산 계획 · D0/D1 ✅ ·
D3=R3 TradePlan 위에서 ✅). 상세 = §2 아래 폴더.

## 3. R-트랙 R1~R4 완료 요지 (구 plan/ 4파일 압축 — 상세는 해당 파일)

| R | 요지 | 커밋 |
|---|---|---|
| R1 | 정체성 통일 — EntrySnapshot.strategy_id 1급화(구레코드→None 하위호환)·live 제출 직전 None 진입 거부 게이트(shadow f6d94cc 미러)·cohort strategy_cohorts 축 | `00f21b8` |
| R2 | 분산 테이블 흡수 — watcher `_PLAYBOOK_SPEC`·thesis `_SCENARIO_GEOMETRY`·activation `by_playbook` 3개를 StrategySpec 파생 단일 소스로(값 EQUAL 기계증명·전략 추가=레지스트리 1곳) | `ffb2738` |
| R3 | TradePlan 단일화 — `engine/strategy/trade_plan.py` 신설(진입 기하 L1 1곳·thesis thin adapter)·D3 사다리+2차 앞당김 shadow 가동(60/40·1R 고정·내림차순·비증가 property) | `4868cdf`·`e10a154` |
| R4 | 실행 얇게 — eod_flatten L1 위임(byte-identical)·orphan evict 강제청산 이벤트화(EVICTED_NO_STRATEGY·alpha-excluded)·plans-before-manage 재배선 + shadow 충실도 회계 정합(MTM 게이트·low_liquidity 미러) | `efc8bda`·`106f1eb` |

R0(문서 정지)·R5(system_flow_map 흡수)는 문서작업. 검수 = v3-safety(fable) 6라운드(FAIL 2 적발→수정→PASS).

## 4. 01_IMPL_SPEC 잔여 단계 (git·실코드 대조 2026-07-05)

| 단계 | 내용 | 상태 |
|---|---|---|
| 0 (D0) | 전략별 구조 스톱 훅 | ✅ 완료(S01 orb_low 소비) |
| 1 (Q2) | S03 day/swing 분리 + EOD 15:19 하드컷 | ✅ 완료(`0a435f1`·`96acdd9`) |
| 2 (D1) | 선제 손절(anticipatory·3중 게이트) | ✅ 완료(`63c0825`·`76eba98`) |
| 3 (D3) | TranchePlan shadow 사다리 + 2차 앞당김 | ✅ 완료(shadow — `e10a154`·`ShadowPlan`/`consider_plan(_entry)` 실존·live◻ 후속) |
| 4 (Q3) | 측정 축(orb_range_pct·vs_orb15) + 첫5분 vol persist | ◻ **미착수**(grep 0건: `first5m_volume`·`orb_range_pct`·`auction_in_first_bar` 부재) — S01 result 박제의 잔여 1건 |

## 5. sleeve 배선 현황 (§system_flow_map §7 아키텍처 — 여기는 배선 상태만)

- eligible_sleeves 라벨 **생산 ✅**(`thesis_classifier.py:209,237`→candidates JSON) · day/swing 분리 점수
  산출 ✅(`candidate_ranker.py:220-221`)이나 정렬키는 scout_score(선별 미구동).
- 트레이더 **소비 0 ◻**(포크·(종목×sleeve)원장·메타-배분기 전부 미배선). **F2 sleeve-aware primary 가 첫
  배선 슬라이스**(§6). 실측 편향: 실후보 SWING_BREAKOUT 4/4·RECLAIM 0·PULLBACK≈0(§2 S04 원천).

## 6. 2026-07-05 감사 findings 귀속 (§system_flow_map §11.2 등록부)

- **F2 (S2) — primary=allowed_playbooks[0] 단일 소비** (6 사이트: `watcher.py:160`·`conviction.py:128`·
  `order_loop.py:2071,2078,2141`·`strategy_spec.py:225`): 복수 playbook 후보의 2번째 진입경로 구조적 부재
  + SWING×RECLAIM 동시 시 스윙 후보가 단타 EOD 강제청산(실측 006040·241710). → **sleeve-aware primary**
  ([[project-multi-sleeve-book-20260623]] F2). allowed_playbooks[0]-only 해소 = 다음 우선순위 ①.
- ~~**F9 (S2)**~~ ✅ **해소(2026-07-05·§10)**: `_PLAYBOOK_THESIS` → StrategySpec.thesis_type 레지스트리
  파생(커버 가드 편승 — 신규 playbook 침묵 None 폴백 근본 차단) + thesis-키 3테이블 전량 커버
  import-가드 신설. 값 EQUAL AST 기계증명·검수 PASS. 잔여 = range_breakout_long dead row(백로그).
- **F12 (S2) — inert 훅**: `StrategySpec.manage`·`grade_risk_mult` 소비 훅 실존(`position_manager.py:52-55`·
  `conviction.py:138`)이나 **레지스트리 값 0건**(9 spec 전부 None) = 현재 전 전략 글로벌 기본으로 작동.
  ⚠️ "전략별 차등 관리·사이징 작동"으로 서술 금지 — **이 값들을 채우는 것이 S01~S08 3단의 실작업**.
  time_stop·arm_breakeven 미배선(호출자 0)도 같은 등록부(§9 plan).
- **candidate_types[0] primary 정렬 미보장**(`order_loop.py:1961`): canonical 정렬은 allowed_playbooks
  에만 적용 — candidate_types 순서 의존 시 비결정 primary 선택 가능(S3·정렬 확장 시 해소).

## 7. 발굴 백로그 (담당 트랙 배정)

- [ ] **단타 EOD 마감 규칙** — ✅ Q2 로 소화(eod_flatten 4 단타 전략). 잔여 = pending 사다리 reap 실경로 확인.
- [ ] **sleeve 라우팅·자본 분리**(AB-0009) — eligible_sleeves→트레이더 소비. F2 sleeve-aware primary 가 착수점.
- [ ] **전략 생애주기 v2**(S01~S08 baseline 측정 후) — 장중 재배정·secondary playbook 폴백(돌파실패→눌림
      재진입)·한 종목 복수 전략 동시 arm. 지금 넣으면 측정 귀속 오염 = 의도적 후순위.
- [ ] **장중 시나리오/레벨 갱신** — 11:30 이후 고정 문제. 데이터 계층(웹소켓/분봉)과 묶어 설계.
- [x] **S03d intraday 눌림 디텍터 신설 ✅(2026-07-06)**: intraday_vote 자격 게이트(3점 동커밋) —
      `S03_pullback/plan/02_s03d_detector.md`. arm 윈도우 prior 는 게이트 아닌 shadow 시각 층화로 측정.
- [ ] **zone 생산 품질**(2026-07-05 조사): support_zone degenerate 빈발(유효 1/5·채움 37%) + consider_plan_entry
      가 watcher 앵커∈zone 미검증(현재 degenerate라 미발화 — 잠복). confluence 조건·앵커 검증 묶어 설계.
- [ ] **intraday 태그 signal_unit_registry 일괄 등록 검토**(S05 검수 MINOR): CHASE·ORB_RANGE 등 tag lift 미측정.

## 8. 다음 우선순위

~~① F2 sleeve-aware primary~~ ✅ 완료(2026-07-05·§9.6) → ② F12 inert 훅 실값 채움(S01~S08
prior-first: research→plan→구현→shadow→cohort 조정→result 박제) → ③ F9 thesis 매핑 파생 흡수 →
④ S01 Q3 측정 축 + result 박제 → ⑤ RECLAIM/PULLBACK + 스윙우선 divergence 표본 shadow 확인(§9.6 측정축).

## 9. 구현 스펙 — F2 sleeve-aware primary (2026-07-05 설계 확정 · 실측 = 16사이트 전수)

> **근본원인(실데이터 확정)**: `PLAYBOOK_ORDER`가 INTRADAY_*를 SWING_* 앞에 두는 결정론 enumeration이라
> (`candidate_schema.py:43-53`·정렬 집행 `candidate_ranker.py:301-302`), 장중 스캔에서 INTRADAY 계열이
> emit되면 `style="SWING"` 후보도 `[0]`에 탈취된다 — 006040·241710 실값: `allowed_playbooks=
> ["INTRADAY_ORB","SWING_BREAKOUT"]`·`style="SWING"` → ORB(eod_flatten=True)로 스탬프 → 스윙 강제청산.
> **해법 = 정렬 불변 + 소비측 선택 함수**: 스윙우선(대표님 7/4 확정)을 순수함수 1곳에 코드화.

### 9.1 신규 순수함수 (engine/strategy/strategy_spec.py — L1 소속)
```python
def select_primary_playbook(allowed_playbooks: Sequence[str], *, style: str | None) -> str | None:
    """sleeve-aware primary 선택. style=SWING이면 첫 SWING_* playbook(리스트 순서 유지),
    그 외(None/DAY/SWING_* 부재)는 기존 [0] — 단일-playbook·비스윙 후보는 byte-identical."""
    if not allowed_playbooks: return None
    if style == "SWING":
        for pb in allowed_playbooks:
            if pb.startswith("SWING_"): return pb
    return allowed_playbooks[0]
```

### 9.2 소비 수렴 (16사이트 실측 — 실행측 11 + 생산측 1 + provenance 4)
- **candidate-보유 실행측 11**: `watcher.py:160` · `conviction.py:128` · `order_loop.py:2071,2078,2141`
  (한 틱 내 3회 → 지역변수 1회 계산 재사용) · `strategy_disabled`(`strategy_spec.py:230` — 시그니처
  `(candidate_playbooks, disabled, *, style=None)` 확장·내부 select 사용. 콜사이트 `order_loop:1986`·
  `observe_loop:973`은 `strategy_disabled(candidate.allowed_playbooks, ..., style=candidate.style)` —
  기존 소스 문자열 핀 `"strategy_disabled(candidate.allowed_playbooks"` 유지됨) · `observe_loop.py:870,959` ·
  `shadow_lifecycle.py:669`(consider_arm_limit)·`:798`(consider_plan_entry).
- **스캐너 생산측 1**: `thesis_classifier.py:204` — style 도출(`_derive_style`은 [0] 무관·실데이터 검증)을
  primary 선택 **앞으로** 이동 → `primary = select_primary_playbook(allowed, style=style)`.
  thesis_type·scenario_*·측정축이 원천에서 정합. ⚠️ SWING 복수-playbook 후보의 스캐너 JSON 산출이
  변함 = **의도된 거동 변경**(F2 해소 그 자체) — 변경 전후 diff를 테스트로 가시화.
- **shadow provenance 4**(`_open:1105`·EOD reap `:1633,1649`·entry_snapshot `:1781` — candidate 부재):
  `_provenance()`(`:471-479`)에 `"primary_playbook"` 키 동결 추가. 소비 4곳은 `prov.get("primary_playbook")`
  우선, **부재(구 레코드·D7 복원) 시 기존 `[0]` fallback**(하위호환 필수).

### 9.3 분기표 (테스트 필수 — F2 실패 테스트부터)
| 케이스 | 기대 |
|---|---|
| allowed=[] | None |
| 단일 [X]·style 무관 | X — byte-identical 핀 |
| style∈{None,"DAY"}·복수 | [0] — 현행 동일 핀 |
| **style=SWING·[INTRADAY_ORB, SWING_BREAKOUT]** (006040 실형상) | **SWING_BREAKOUT** — eod_flatten 미발동·strategy_id=S04 |
| style=SWING·SWING_* 부재([INTRADAY_ORB]만) | [0] fallback(honest) |
| style=SWING·[INTRADAY_VWAP_RECLAIM, SWING_PULLBACK_BUY] | SWING_PULLBACK_BUY |
| provenance 구 레코드(primary_playbook 키 부재) | [0] fallback — D7 재시작 왕복 |
| order/observe/shadow parity | 동일 입력 → 동일 primary·strategy_id·stop_source |

### 9.4 기존 테스트 영향 (실측 §5)
- `test_ranking_honesty.py:240`(정렬 핀) = **무변**(정렬 불변·선택은 소비측). `test_entry_authority_firewall`
  = 무변(어휘 표면). `test_strategy_spec.py:101`(primary-only) = style=None 경로 유지 + style=SWING 케이스
  추가로 의미 정직화. `test_shadow_lifecycle` setup_archetype 픽스처 = 단일 playbook이라 무변 예상(다중+
  SWING 픽스처만 갱신).

### 9.5 불변식·경계
선택 순수함수 1곳(이원화 금지) · 단일-playbook byte-identical · style≠SWING 현행 동일 · D7 구 레코드
fallback · **PLAYBOOK_ORDER·정렬 불변** · 주문 제출/리스크게이트/kill/ENABLE_TRADING/KIS 방화벽 무접촉.
검수 = v3-safety-reviewer 1기(order_loop 접촉) → 수정 → diff 한정 재검([[feedback-deep-review-scale-20260703]]).

### 9.6 구현·검수 결과 ✅ (2026-07-05)
- **구현 완료**: 16사이트 수렴(실행 11·생산 1·provenance 동결+소비 4 fallback)·신규 테스트 6(006040 실형상
  F2 실패 테스트부터·분기표 전 케이스·DAY 대조 byte-identical·D7 fallback). 스펙 이탈 1건 채택 =
  `eligible_sleeves`는 raw [0] union 유지(선택 primary로 좁히면 DAY sleeve 소실 lossy — §3-J).
- **검수 v3-safety PASS**(self-reviewed, no cross-model): 정체성 분열·D7·byte-identity·order-path 무접촉·
  생산측 한정성 6렌즈 REFUTE 가설 5건 전부 기각. S3 3건 — ①`strategy_disabled` style 기본값 latent →
  **즉시 폐쇄**(keyword 필수화) ②setup_archetype cohort 2026-07-05 전후 축 단절 ③style=SWING∧SWING_* 부재
  → [0] fallback(§9.3 명시).
- **잔여 위험 해소 귀속(공지-only 금지 규칙·principles §B)**: ①no cross-model 검수 한계 → 흡수 게이트 =
  **라이브 점화 체크리스트**(system_flow_map §10 — attended 입회+소액+kill-switch 대기·order-path 재검) ·
  ②cohort 축 단절 → **flow/11 plan §④ 재라벨 항목 등록됨**(캘리브레이션 첫 실행 시 provenance 소급 재계산·
  닫기 전 혼합 cohort로 prior 조정 금지) · ③SWING∧SWING_* 부재 fallback → **아래 §9.7 측정 항목**(발생
  카운트 → 발생 시 스캐너 emit 정합 슬라이스·근본 = multi-sleeve 공존 §7 = 로드맵 내 존재).
- **스윙우선 근거 정직화(대표님 문답 2026-07-05)**: "스윙>단타" 명제 아님 — style 분류와 전략 정체성의
  **정합 규칙** + 실패 모드 비대칭(스윙→단타 오배정 = 테제 강제청산 파괴 / 역방향 = 기회비용). 상황 의존의
  완전한 답 = multi-sleeve 공존(§system_flow_map §7)·레짐 조건부 라우팅(생애주기 v2). provenance에
  `primary_playbook`+`allowed_playbooks` 동결 = 선택이 [0]과 갈린 표본의 cohort net-R 비교로 **shadow 가
  이 prior 를 측정·반증 가능**. 현행 유지 = owner 확정.
- 검증: pytest **4884 passed, 2 skipped**(baseline 4878+6)·ruff clean·소스 핀 2건 잔존 확인.

### 9.7 F2 사후 측정 (shadow — 이 두 항목이 닫혀야 F2 트랙 완결)
- [ ] **divergence 표본 cohort**: `primary_playbook ≠ allowed_playbooks[0]`인 trade의 net-R vs 동기간
  [0]-동일 trade — 스윙우선 prior 실측 판정(표본하한 n≥30·부족 시 판정 보류만, 롤백 아님).
- [ ] **fallback 형상 카운트**: style=SWING ∧ SWING_* playbook 부재 후보의 발생 빈도(shadow 로그 grep
  기준) — 0이면 항목 닫음, 발생 시 스캐너 emit 정합 슬라이스 기안(SWING type→playbook 미승격 지점 추적).
  근본 해소 = multi-sleeve 공존(system_flow_map §7·로드맵 내).

## 10. 구현 스펙 — R1-③ F9: thesis 매핑 파생 흡수 (2026-07-05 설계 확정·실측 = 테이블 전문·소비처·핀 전수)

> **근본원인(실증)**: 신규 playbook 추가 시 watcher/geometry/activation 축은 레지스트리 커버 가드가
> fail-loud하나, `_PLAYBOOK_THESIS`(thesis_classifier.py:34-44)는 손편집 — 누락 시 `.get()→None` 침묵
> 관통(thesis_type=None → invalidation=() → **무효화 조건 0으로 진입 감시**·candidate_writer까지 실증).
> **해법 = 2단**(키 축이 다름 — votes-override thesis 3종·dead row 때문에 전부를 StrategySpec에 못 실음):

### 10.1 ①단 — playbook→thesis_type을 레지스트리 파생으로 (R2 패턴 verbatim)
- `StrategySpec.thesis_type: str` 필드 신설 — `__post_init__`에서 `THESIS_TYPES`(candidate_schema) ∈
  fail-loud(archetype/stop_source 검증과 동형).
- 레지스트리 9 spec에 현 `_PLAYBOOK_THESIS` 값 verbatim 이식(S01/S04/S05=breakout_momentum_long ·
  S02=oversold_reversion_long · S03d/S03s=pullback_to_support_long · S06=trend_follow_long ·
  S07=gap_continuation_long · S08=event_catalyst_long).
- `derive_playbook_thesis() -> dict[str, str]` 신설(derive_watcher_spec 동형·인자 0 순수) →
  `thesis_classifier._PLAYBOOK_THESIS = derive_playbook_thesis()`로 소비 치환(리터럴 삭제).
  전량 커버는 기존 `_BY_PLAYBOOK == PLAYBOOKS` 가드에 자동 편승 = **F9 침묵 폴백 근본 해소**.

### 10.2 ②단 — thesis_type-키 3테이블은 어휘 축 잔류 + 전량 커버 import-가드 신설
- `_THESIS_PATH`·`_THESIS_INVALIDATION`·`_CHASE_TYPES`/`_PULLBACK_TYPES`는 thesis_classifier 잔류
  (votes-override 3종[oversold/supply/sector]과 dead row가 playbook 축 밖 — 이동 금지 판정).
- **신설 가드**(thesis_classifier import 시점 fail-loud): `set(_THESIS_PATH) == set(THESIS_TYPES)` ∧
  `set(_THESIS_INVALIDATION) == set(THESIS_TYPES)` ∧ `(_CHASE_TYPES | _PULLBACK_TYPES) ==
  set(THESIS_TYPES)` ∧ `_CHASE_TYPES & _PULLBACK_TYPES == ∅` — 신규 thesis_type 추가 시 3테이블
  누락이 침묵 대신 boot fail-loud.
- `range_breakout_long` = **producer 0 dead row(실증)**이나 THESIS_TYPES 어휘 정합상 유지(삭제는
  어휘 개정 별도 슬라이스 — 여기 기록으로 lock).
- votes-키 2테이블(_OVERSOLD/_SUPPLY_VOTES)은 흡수 범위 제외(playbook 축 아님 — 정합).

### 10.3 검수 계약 (R2 동형)
- **동결 리터럴 EQUAL 핀**: 치환 이전 HEAD `_PLAYBOOK_THESIS` 리터럴을 `_FROZEN_PLAYBOOK_THESIS`로
  테스트에 동결 복사 → `derive_playbook_thesis() == FROZEN` ∧ 소비 모듈 dict == FROZEN 왕복 anchor
  (test_strategy_spec.py:334-393 형식 그대로).
- 신규 가드 fail-loud 테스트(THESIS_TYPES에 가짜 항목 추가 monkeypatch → ValueError).
- byte-identical: 전 thesis 값 무변(기존 test_thesis_classifier 값 핀 전부가 그대로 green이 증명).
- 거동보존 리팩터 — 스캐너 산출 JSON 무변.

### 10.4 잔여 위험 → 귀속
| 위험 | 해소 | 귀속 |
|---|---|---|
| range_breakout_long dead row | 어휘 개정 슬라이스(THESIS_TYPES에서 제거 or producer 신설 판단) | 13 plan 백로그 |
| thesis_type 필드와 votes-override의 이중 진실(spec 선언 ≠ 최종 thesis 가능) | 설계 사실(override는 의도) — spec.thesis_type = "base" 의미를 필드 주석에 명시 | 이번 구현 주석 |
