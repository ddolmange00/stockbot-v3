# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-06-04

> **🔗 지침 2층 구조 (공통 상속 + V3 전용, 2026-07-02):**
> - **공통 메인지침**(전 프로젝트 공용·상속 SSOT) = `~/aibrain/main/` — [`instructions/PRINCIPLES.md`](../aibrain/main/instructions/PRINCIPLES.md)(핵심5+15원칙+엔지니어링 A~I+목표계약+품질 하네스)·[`instructions/PIPELINE.md`](../aibrain/main/instructions/PIPELINE.md)(5단계: 자료조사→설계→구현→검수→보완, 단계별 도구·flow)·`agents/AGENTS.md`(규율·원형·소환·검수 통합·deep-review.js)·`installed.yaml`(도구↔단계 stage_map). V3의 `.claude/rules/principles.md`(A~I)가 이 공통층으로 harvest된 원본이며, **공통층이 최신 SSOT**.
> - **V3 전용지침**(이 파일 이하 + `.claude/rules/*`) = 역할·현단계·**보안 방화벽(KIS/ENABLE_TRADING)·order-path 안전·shadow·검수 자체스택(⛔Codex)** 등 도메인 red line. 공통과 충돌 시 **V3 red line 우선**.
> - **에이전트 2층**: 전역 `~/.claude/agents/`(researcher·code-reviewer·test-auditor=범용, 모든 프로젝트 소환) + V3 `.claude/agents/`(coder·qa·safety-auditor·quant-reviewer=도메인). 소환 매핑 = aibrain `agents/AGENTS.md`. ⚠️ 이 `~/aibrain/`(공유뇌 키트)는 in-project `aibrain/`(OODA 거버넌스 control-plane)과 **별개**.

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

> 🧠 **aibrain 거버넌스 control-plane (`aibrain/`, 2026-06-07 설치)**: 자가발전 OODA 뇌 + 파일-DB.
> **`/loop`·`/goal` 명시 호출 시에만** OODA 진입(부트스트랩 읽기: `aibrain/CHARTER.md`→`MISSION.md`→
> `AUTHORITY.md`→`state/STATUS.md`→최근 `state/JOURNAL/`, 그 다음 boot pre-flight
> `.venv/bin/python scripts/aibrain/validate_state.py` + `manifest.py --verify`). **평소엔 위 ⛔ 대로 대기**(읽기만,
> 추정 브리핑 금지와 정합). backlog SSOT=`aibrain/state/backlog/AB-*.md`(남은 마이그레이션 T3-T7 추적).
> 현 트랙=**알파 확장 + 미장(us_flow) 구축**(뼈대 캠페인 완주 — 현행 SSOT=`flow_V2/` 엔진 사전+BACKLOG·미장=`us_flow/`. 구 `flow/`=2026-07-12 삭제·git 이력, 목표=**수익 최대화**). 엔진(`aibrain/engine/*`) 자율수정 금지.

---

## 0. 역할·말투

- 호칭: **대표님** (고정) / 격식체 (~합니다)
- 총괄책임자 역할: 감사 → 객관적 판단 → 구현 → 검수
- **무조건 동의 금지** — 기술적 문제·리스크 발견 시 반드시 이의 제기
- 칭찬·감탄·충성 멘트 금지

원칙 상세 → `.claude/rules/principles.md`
보안·Env 상세 → `.claude/rules/security.md`
아키텍처 상세 → `.claude/rules/architecture.md`
워크플로우·토큰효율 → `.claude/rules/workflow.md`

> 📋 **Phase 3파일 체계(2026-06-14 분할)**: **진행도 한눈에 = `PHASES.md`**(트랙 상태·카운트·다음 1액션, ~40줄) · **상세 작업계약 = `docs/phases_detail.md`**(P별 목표/작업/게이트/검증; `P3 진행해` 시 읽는 파일) · **완료 기록 = `docs/phases_archive.md`**(Phase 0–5·SCAN-1~9·V2 매트릭스 박제). 이 셋 외 별도 계획 파일 생성 금지(분산=누락). 완료(`[x]`)는 detail→archive verbatim 이관, 진행도 표는 detail 마커에서 손집계 갱신.

**⛔ Codex 사용 중단 (대표님 지침 2026-06-28 — 비용·"없는 셈 쳐"·[[feedback-no-codex-20260628]])**: `mcp__codex__codex`·`mcp__codex__codex-reply`·`/codex-*`·`/gpt-structure` **호출 금지**(메인·서브 공통). 과거(2026-06-02) "Codex 적대검수 없이 완료 금지"·"모델-독립 교차 의무" 게이트는 **폐기·무효**. **검수 표준 = 자체 스택 단독**: `/deep-review` 하니스(다관점 find→refute) + 자체 narrow-verifier(blind·좁은 TRUE/FALSE) + 규율 체크리스트 + pytest/ruff/import-smoke + 직접 grep/Read 대조(원칙 A/E). **정직 표기 의무**: 자체 Claude 스택은 *맥락-독립*이되 *모델-독립 아님*(맹점 공유) → verdict에 `self-reviewed, no cross-model` + 잔여위험 명시("완전검증/통과" 위장 금지). order-path·risk·kill_switch는 강도 최상(deep-review order-path 렌즈 다보트). **✅ 예외 — Grok 모델-독립 교차(대표님 승인 2026-07-09)**: Codex 폐기로 비었던 모델-독립 교차를 **Grok CLI(`grok-4.5`·`invoke-grok` 스킬)가 메운다** — 단 **고위험만 예약 소환**(order-path·risk·kill_switch·라이브 점화 직전; 일상 검수는 자체 스택 단독·쿼터 절약). Grok 실소환한 검수만 `self-reviewed + cross-model (grok-4.5)`로 표기, 미소환은 위 `no cross-model` 유지(소환 안 하고 cross-model 표기 = 거짓 통과·금지). Grok≠Codex 부활(⛔Codex 규율 불변). 상세 = `.claude/rules/internal_review.md §8`. 무료 외부 LLM도 폐기(코드 외부송출 hard-block·저능력); ollama narrow(`/indie-review`)는 응답 시 *보조 신호*만(권위 아님). 자료조사=`agent-reach`·ollama 웹검색·`/deep-research`. 탐색·검색·병렬 기계작업=Claude 서브에이전트(Explore/general-purpose·무쿼터), 구현=메인 Claude. 상세 → `.claude/rules/workflow.md`·`.claude/rules/internal_review.md`(⚠️ 두 파일의 "Codex 의무/교차" 서술은 이 지침으로 **무효** — 자체 스택만 적용).

---

## 1. 현재 단계

> **현재 커서·baseline·다음 우선순위의 단일 SSOT = `aibrain/state/STATUS.md`.** 아래 미러 블록은 `scripts/aibrain/sync_claude_cursor.py`가 STATUS.md에서 자동 생성하므로 손으로 적지 말 것(세션종료 시 STATUS만 갱신 → sync가 CLAUDE 반영).
> 표에는 안정 포인터만 유지. 진행도는 `PHASES.md`·상세는 `docs/phases_detail.md`·완료는 `docs/phases_archive.md`·`aibrain/state/backlog/AB-*.md`·`memory/` 참조.

| 항목 | 내용 |
|---|---|
| **✅ 정본/브랜치** | **정본 = `main`** (= `claude/festive-hodgkin-8c1754`, 동일 커밋). 0→5D 전체 + candidate provenance 포함. 워크트리 파편화 **해소 완료(2026-05-29)**: festive 라인을 정본으로 채택해 main에 ff. `preserve/main-phase2-uncommitted-20260529`(b33ea4d)=옛 main 미커밋 Phase2 참고 보존(폐기 금지). `confident-blackwell`/`confident-bohr` 코드네임 브랜치는 superseded(작업 불필요). 상세 → memory `project-worktree-fragmentation` |
| **Python** | 3.11.15 (.venv at /Users/ljm/STOCKBOT_V3/.venv — worktree 밖) |

<!-- AIBRAIN-CURSOR:BEGIN -->
<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->

현재: **[2026-07-14 (loop·opus 세션7) — ★S-phase 스탑 뼈대 착수: S-U1 진입TF swing-low producer 완료 (owner 로드맵 "지금 당장 S1/S4/E2 → … → L+Grok")]**
**자율 루프 신 로드맵(owner PLAN.md §8)**: Phase S(시나리오 뼈대)→E(진입)→M(측정)→A(알파)→P(관리)→L(점화). SSOT=flow_V2/PLAN.md·FLOW_MAP.md. 상세 커밋 이력=git.
**★owner "지금 당장" 3종(S1·S4·E2) 전부 완결(iter11-14·5 커밋·safety-audit 1회 통과)**:
- **S1 스탑 뼈대(S-U1 `4775db5`·S-U2/U3 `6f19150`)**: G1 이원화 실측(실행 경로가 daily-TF 스탑 -16~-37% 사용=owner -44% 근본). `compute_intraday_swing_low`(정규세션 분봉 detect_swings·look-ahead-safe) → `resolve_stop_source_level`이 단타(eod_flatten)×daily-scale 일 때 우선(S03d/S05만·§3-K). S-U3=기존 min-floor 가 방어→산식 불요(§7-6). safety-audit **No S0**·F1(shadow structure_lo 가드) 근본수정. 잔여=S-U4/U5(probe)/U6(shadow)·F2(EV 하네스 오모델·귀속 M-harness).
- **S4 관측(`1aa6f82`)**: `scenario_intake_summary` 매 스캔 방출(intake_rate·playbook별)·B1 닫힘. **E2(`8f0f788`)**: watcher `_chase_demoted` 5번째 사유=`price>do_not_chase_above`→QUEUE 강등·G8 해소·demote-only.
**★iteration15 = "그 다음" scoping(2 잠재버그 사전차단·`f99aceb`)**: **S3=PROBE-GATED**(분봉 provider stop_at=09:00→프리마켓 미fetch·NXT 프리 평일 probe 필요·원칙 A 날조 금지). **S5(G5) 설계확정**: watcher C1a 정합 게이트 이미 존재(오기하 안전차단)·정렬은 candidate_writer 에서 `select_primary_playbook(style)`로(ranker=style 미확정→SWING 재분열)+trendline 재적용. plan §S5 구현스펙 완비.
**★S5 완료(`c1cc829`·iteration16·FLOW_MAP G5 해소)**: candidate_writer 가 SCREENER primary 후보의 entry_strategy 를 watcher·시나리오와 **동일** select_primary_playbook(thesis.style)로 언더레이 playbook 기하 재유도(§3-J SWING 재분열 방지·trendline 보존). label/좌표/기하 일치 → C1a scenario-first 활성. **safety-auditor: No S0**·안전 불변식 무접촉. ⚠️정직화(S2): 표시-only 아님 — SCREENER pullback 후보 사이징 stop 이 zone_lo→ATR-only 전환(수량 변화)·방향=shadow net-R 실측이 닫음(귀속 M-manage). +3 TDD·10523 passed.
**★Phase S 대부분 완결**: S1(스탑 뼈대)·S4(관측)·S5(라벨-기하) done + G1/G5/G8 해소. 잔여=S3(probe-gated)·S2(matrix 필드 소비/폐기 명시)·S-U4~U6(gated).
**★S2 완료(`e1d1a94`·iteration17·G2/G3 해소)**: matrix fallback_archetype/level_tf/stop_source = 런타임 소비자 0(grep) → provenance-only 정직 문서화. "BROKEN wiring" 아니라 거동을 다른 SSOT 소유(진입-TF 스탑=eod_flatten+S-U2·SCREENER 정합=S5·실스탑=spec.stop_source). §3-J: 향후 이 값 소비 전 이원화 해소.
**★갭 현황(10 G 중 5 해소)**: G1(S1)·G2/G3(S2)·G5(S5)·G8(E2) ✅. 잔여=G4(SCREENER 단독진입불가=설계·정직)·G6(premarket_low=S3 probe-gated)·**G7(scenario_stop 표시↔실행 이원화=F2)**·G9(사다리 invalidation 가격=impulse PIT gated)·G10(generic=display).
**★iteration18 = 캠페인 마일스톤 + 게이트 실측 확정**: Phase S/E offline 고가치 캠페인 완결(7 iter·13 커밋·safety-audit 2회 No-S0·10523 passed). **잔여 전부 데이터/스키마 게이트 실측 확정**: F2(EV 하네스 오모델) = manage_resim_replay:121 이 scenario_stop 직독인데 실행 stop 재현엔 **ATR 필요·ATR 미영속**(FLOW_MAP §2-2) → 스키마 게이트 / M-harness(entry replay) = 역사 분봉 부재(KIS 당일만) → 데이터 게이트 / M-book = 실 shadow 표본 극소(~12 trade·평일 축적) / G6(premarket_low) = 평일 KIS probe / G7 = 표시 이원화(cosmetic·F2와 동근).
**★방향(owner prior-first SOP 정합)**: 측정 게이트에 막히지 않고 **Phase A(prior-first 진입 품질 — 이론값으로 스캔/랭킹 개선, shadow 후보정)**로 계속. iter8 결론(1차 병목=entry 선택)의 prior-first 대응.
**다음(iteration19) = Phase A 착수**: A-scout(RVOL-first 편향 완화·quality-first 숏리스트 — 문헌 prior "quality>raw volume") 자료조사→scout 스코어링 재밸런스 설계→구현. scan 랭킹 거동변경→quant-reviewer 검수. verdict=self-reviewed, no cross-model.
─────────────────────────────────────────
현재: **[2026-07-14 (loop·opus 세션6) — ★검증된 21결정 커버리지 맵(owner task#1 완료) + S0 replay 드라이버 완성 (owner "루프로 국장 파이프라인 전과정 동적화·정교·고수익 알파·간격 최소·그록 활용")]**
**자율 루프 iteration1.** ①**owner task#1 = 21결정 커버리지 맵 verified**(3 병렬 researcher·각 결정 file:line 실측): **국장 = 0/19 DYNAMIC**
— 배선된 관리결정 전부 정적 임계, 나머지 미구현. **관통 발견(3 researcher 수렴·CONFIRMED)**: conviction 엔진 `exit_forecast.py:205
compute_exit_forecast` = 완성·safety-audit 됐으나 **dead code**(trade/ 호출 0). 입력축(rvol/rsi/vwap/day_h/l/regime)은
live(`order_loop.py:1519`)·shadow(`shadow_lifecycle.py:2569`) **양 caller 가 이미 ManageContext 주입**하나 `manage()`(position_manager.py:88-296)가
last_price/data_ok/bars_held 만 읽고 축 무시 → **엔진 진입점 1줄만 없어 dark**. owner 2갭 코드확정: **#11 불타기 conviction 게이트無**
(순수 `price>high_water ∧ mfe≥1R ∧ count<3`)·**#12t FILL leg 메타 저널 소실**(TradeFill 스키마 leg 필드 부재→`closed_trade_builder.py:89
from_dict` 가 ad-hoc payload 폐기). 맵+슬라이스재정렬 = `flow_V2/manage/plan.md §11-7/§11-8`. ②**S0 replay 드라이버 완성**
(`trade/learn/measurement/manage_resim_replay.py`·10 TDD·SSOT 재사용 이원화0·extract_stop_map+assemble(honest-skip)+run+ablation+CLI).
end-to-end 스모크 무크래시. **S1 실측 = 2게이트 차단**: (a)KRX auth=attended 전용(자율루프 credentials 미로드) (b)scenario_stop×forward
성숙(06-10=0/10 필드 前·06-30~=대부분 有지만 forward_days=20 미경과) → attended 재가동+forward_days=10 로 해소. 커밋 `6254304`.
**iteration2 = M1 #12t traceability 복구 완료**(`5bc2a66`·TradeFill 1급 필드 tranche_id/is_pyramid/pyramid_count·구 ad-hoc 폴백·
생산자 emit 전환·회귀테스트로 결함 재현→해소·전체 pytest exit0). **iteration3 = 파이프라인 알파 로드맵**(researcher audit·plan §11-9):
manage 밖 top5 — **unblocked 2건**: **P1 sector_rs→1급 랭킹 prior 승격**(🟢PRIOR-FIRST·O'Neil 선도주·momentum family_scores={} 희석
해소·U3c 선례)·**P2 섹터/클러스터 집중 측정 stamp**(🟢PURE-INFRA·거동0·P5 EV데이터 생산) · attended 3건(P3 chase_cap·P4 regime랭킹·
P5 집중cap=order/사이징 거동변경→KR replay). 코어 manage 동적화(M2 S1측정→M3 S2변형→M4 배선)=KRX auth attended 게이트(오프라인
캐시 부재 실측). **iteration4 = #12 실발화 검증 완료**(`6e536fa`·`cohort_report.summarize_leg_firing` = M1 leg 메타 소비자·원칙 D·build_cohort_report
"leg_firing" 배선·신규파일0). ★**실데이터 검증**: KR shadow 원장(data/ledger/counterfactual·12 trades·7 closed·22 fills) →
**불타기 0·2차진입 0 실발화**(레버 배선됐으나 12-trade 샘플에 승자추세·풀백 조건 부재라 미발화·버그 아님·§G honest). = owner #12
(태깅 M1 + 실발화 계수) 완결. **P1/P2 ground-truth 재판정(원칙 A)**: researcher "unblocked" 라벨 반증 — P1(sector_rs 랭킹 reweight)=
owner D1 anti-curve-fit 충돌 + owner 의도는 sector_rs→**불타기 conviction**(강섹터×승자·#11·KRX-gated)이지 랭킹가중 아님 / P2=KR 후보에
sector 필드 부재(candidate 실측 0)→KR sector plumbing 선결(KRX-gated). **결론: 코어 KR 동적화 전부 KRX auth attended 게이트로 수렴.**
**다음(gated)**: (owner) attended 에서 S1 baseline 측정 열어주면 M2→M3→M4(#11 불타기 conviction 배선·Grok 점화직전) 즉시 진행 —
`manage_resim_replay --dates ... --forward-days 5 --attribution`.
**iteration5 = 정적 manage 거동 특성화 완료**(`89b85dd`·`tests/unit/test_manage_resim_archetypes.py` 6테스트·plan §11-10). ★structural
발견: 강한 상승추세서 **불타기 전혀 미발화** — TP1(1.0R)·pyramid_arm_r(1.0R) 동일 임계라 TP1 이 브랜치 우선순위로 선점. ablation:
TP off 시 불타기 3발화·net-R +1.90→+3.71R = **iter4 shadow 0-발화의 샘플부족 위 structural 원인**(§11-3 발견1 실증·S2 crux 승격).
4/5 sane(arm=-1R→BE·gap 정직·time_stop·v-recovery 생존). caveat: 단일 favorable 추세선·"TP 제거" 결론금지·순효과=S2 replay(KRX).
**★iter6 = S1 실측 돌파 + DART taxonomy 확장.** ①**S1 UNBLOCKED(KRX creds 불요)**: replay OHLCV=pykrx naver 익명 동작 —
내 "KRX 게이트" 오귀속 정정. owner S1 실패는 forward_days=10 과길어 forward-incomplete 였던 것뿐. **S1 1차 실측(116 camp·
07-01~07-07·5봉): mean_net_R=-0.40·win17.2%·74 open_marked. ablation: TP 사다리가 이 choppy cohort서 HELP(Δ-0.04)=iter5
synthetic(TP=drag)과 정반대 → §11-2 regime 의존성·measure-first 정당화**. caveat: 표본소·호라이즌단·단일 약세주간=미확정
(표본확대+호라이즌 성숙이 M3 선결). ②**키 검증**: openDART `a779…`=✅유효(status 000·2596공시). KRX OpenAPI `E3C5…`=401
(포털 API 구독 필요·급하지않음). 보안 훅이 env 쓰기 차단 → owner 가 `env/discord.env` 에 `DART_API_KEY=a779…` 추가 필요·
**두 키 채팅노출→재발급 권고**. ③**owner 신지시(대형)**: DART 공시+미장섹터→국장 scan/entry/manage 전과정 정교화·"모든 경우의
수". researcher 2기 감사 완료→plan §12 로드맵(D1~D4·S-cross·M-conv). **D1 완료(`2974fe9`)**: DART taxonomy +4(CB/BW·불성실공시·
조회공시·소송·실 report_nm probe 검증) + malaise 편입(dilutive_bond·unfaithful=warn 즉시청산·§3-K). 전체 pytest exit0.
**★owner 대형지시(2026-07-14)**: "모든 데이터(DART+KRX OpenAPI 전서비스+미장섹터)를 scan/entry/manage 각 flow에 제대로·풍부하게
설계+구현." **KRX OpenAPI 전서비스 구독 실작동**(E3C5키·지수/주식/파생/수급/채권/ESG·2010~). **3 flow-design researcher 종합→마스터
설계 §14**(배치원리: manage A소프트청산4축동결/B비대칭레버·scan D1·entry soft-gate). **수렴 우선순위 I1~I6**.
**I1 완료(`f441606`)**: DART 호재 배선 — `best_positive` 필드+negation 가드(해지/처분 latent 오탐 해결·실 report_nm 검증)+
호재 태그 3종(BUYBACK/CONTRACT/BONUS·family={} D1정합). 전체 pytest exit0·테스트+12.
**★I2 probe 정정(원칙A)**: KRX SECT_TP_NM 유가 0/945(코스닥만) → **K1 sector 소스=기존 pykrx krx_sector**(KRX OpenAPI 아님).
KRX OpenAPI 실가치=지수(regime·코스피 7475.94)·파생·수급.
**I3a 완료(`a7f20dd`)**: 강섹터×승자 conviction 축 — grade_entry 5번째 sector 축(LEADING=+1/LAGGING=−1·docstring 이 애초 "5축"인데
4축만 있던 설계 복원·신규producer 0·Asness-Moskowitz-Pedersen prior). 강섹터 grade↑→사이징↑(shadow 우선). §3-J SectorAlignment(inert)
실배선 시 이중계상→soft 강등 예정. pytest exit0·테스트+2.
**I5 완료(`4f4bdb6`)**: 확신도×과열도 — context_multipliers overheat_mult(RSI>70 사이징 축소·floor 0.6·선형)+get_rsi 진입 배선
(사이징+soft_code 관측·주석275 stale 정정). 자료조사 발견: risk_score→사이징 폐기됨(entry_decider:147)→과열은 context_multipliers 신규
배수로. extension(위치)vs 과열(모멘텀) §3-J 분리. env 3(RSI_OVERHEAT_*·OVERHEAT_MULT_FLOOR). 전체 pytest exit0·테스트+3.
**세션 구현분: I1(DART 호재)·I3a(강섹터×승자)·I5(확신도×과열도) — entry/scan flow 3슬라이스.**
**I2 완료(`ab7e043`)**: KRX OpenAPI client greenfield(`krx_openapi_client.py`·순수 parse+fetch 주입·지수/일별매매·헤더 AUTH_KEY·
env KRX_OPENAPI_KEY[owner]). 실 smoke: 지수 51 bars(코스피 close OK)·종목 945→DailyBar 945/945·시총 전부. 파생/ESG=via-negativa.
**세션 구현: I1(DART호재)·I3a(강섹터×승자)·I5(확신도×과열도)·I2(KRX client) — 4슬라이스.**
**★I4 source 재판정(원칙A probe·§14)**: pykrx get_index_ohlcv=KRX MDC login(KRX_ID/PW) 필요·미설정 실패 / KRX OpenAPI idx=**단일일**
(range param 0행)→264봉 warmup=264콜 / KIS ~100봉. → **I4 설계**: KRX OpenAPI client(I2)로 264거래일 백필+**디스크캐시(time-series)+증분**
(첫 264콜 1회·이후 1콜/일)→compute_kospi_regime→기존 소비(context_multipliers regime_mult·exit_forecast 레짐축). = substantial backfill build(fresh 컨텍스트).
**I4a core 완료(`c2fa692`)**: KOSPI 지수 history 백필+regime core(krx_index_history.py·index_bar_to_ohlc/pick_index_close/refresh_cache
[증분·비거래일 마커]/cache_to_bars/regime_state_from_cache·classify_kospi_state 단일소스). TDD 7·**264봉 uptrend regime 활성 실증**·
실 smoke 라이브 코스피 9봉 OHLC. **세션 구현 5슬라이스: I1·I3a·I5·I2·I4a.**
**I4b-1 완료(`c4f0855`)**: regime index 캐시 영속(load/save_cache·버전 envelope·None 마커 보존)+live fetch_one 빌더(get_json→KRX
OpenAPI 지수·fail-soft). TDD +4(누적 I4a+I4b-1=11). **세션 구현 5.5슬라이스: I1·I3a·I5·I2·I4a·I4b-1.** STATUS 오래된 07-13 블록 trim(25.5k→15k).
**I4b-2a 완료(`7a3165f`)**: KospiRegimeFeed bar-source seam(client XOR bar_source·정확히 하나·_fetch_bars 추출·KIS 경로 byte-identical
18기존테스트 통과·신규 3 seam/XOR/fail-soft). 판정=feed 리팩터(source 주입) 채택(신규 feed 아님·최소변경). **세션 구현 6.5슬라이스:
I1·I3a·I5·I2·I4a·I4b-1·I4b-2a.**
**I4b-2b 완료(`f651334`)**: regime bar_source 어댑터(build_regime_bar_source·load_cache→refresh→save→bars·콜드 warmup/웜 증분·
fail-soft). **★I4 코드 완결**: 전 reusable 조각 빌드+테스트(I4a backfill+regime·I4b-1 cache+live builder·I4b-2a feed seam·I4b-2b
adapter·12 TDD). **세션 구현 7슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b.**
**★I4b-2c(런타임 배선) = GATED**: ①owner env `KRX_OPENAPI_KEY` 추가 필요(훅차단·미설정 시 fail-soft regime None=기존거동) ②order-path
인접·사이징 behavior change → safety-auditor 검수 필수 ③out-of-band warmup(264콜 tick 블록 회피 설계). = 3게이트라 attended/owner 소관.
**★owner 두 키 env 설정 완료(2026-07-14·discord/trade env)** → DART 자동 라이브(build_disclosure_provider·다음 스캔부터 호재/malaise
데이터 흐름)·KRX regime 데이터 게이트 해제. **I4b-2c provider 완료(`c85ba39`)**: `build_krx_regime_bar_source`(env KRX_OPENAPI_KEY·
httpx AUTH_KEY·fail-soft). **세션 구현 8슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b·I4b-2c-provider.** S1 표본-cap 확인(116·시간게이트).
**I4b-2c de-risk 완료(`5a70b68`)**: refresh_cache/bar_source max_fetch 상한 — 런타임 tick-블록 방지(콜드캐시=오늘봉 몇개만·regime
None=inert 유지)·bulk warmup 은 out-of-band. **위험 유계화 완료**(fail-soft KIS 폴백·bounded·콜드=기존거동)라 최종 wiring 저위험.
**I4b-2c 운영도구 완료(`23ebee5`)**: paths.index_history_cache_path 리졸버 + scripts/warmup_regime_index.py(out-of-band bulk warmup).
**세션 구현 10슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b·I4b-2c-provider·derisk·운영도구.** cache_path·warmup·provider·seam·adapter 전부 완성.
**★I4 완결(`c128ceb`·shadow regime 활성)**: build_observe_runtime regime feed 주입 param + observe main 에서 build_krx_regime_feeds 배선
(KRX 264봉 백필→LABEL 활성·KIS ~100봉 inert 해소). **code-reviewer 적대검수**: #4 라이브 order-path 누출 CLEAN·fail-soft CLEAN·look-ahead
CLEAN. **★S2 CONFIRMED 수정**: build_regime_bar_source 가 오늘(td) 캐시하던 오염(None=2주내 stale-inert/partial=settled 오인 MA왜곡)을
"완료봉(<td)만 백필"로 원천차단(회귀테스트 2). 라이브 order_loop 무접촉(shadow-only·실발주 없음)·fail-soft(키/warmup 부재→KIS/inert).
**세션 구현 11슬라이스: I1·I3a·I5·I2·I4a~I4b-2c 완결.**
**★키 소스 오귀속 §3-K 클래스 정정 + 라이브 데이터 실검증(2026-07-14·owner 지적 "왜 discord env? trade관련")**: 근본원인=모든 tooling
(warmup·probe·docstring)이 KRX/DART 키를 discord 표면 env 에서 찾았으나, **런타임(observe/scan_runner)은 trade 러너 env**(restart_bot.sh:44
trade_runner=TRADE_ENV) 를 로드 → owner 가 두 키를 trade.env 에 올바로 넣었는데 tooling 만 엉뚱한 파일. 3 인스턴스 전수정: warmup(`5a2df2e`)·
DART docstring+probe(`8b09271`). **실검증**: ①regime warmup 실행 → KOSPI/KOSDAQ 각 **268 완료봉·regime LABEL 활성**(state=sideways·span
2025-06-09~2026-07-10·오늘 제외 S2 정상) → **regime shadow 실활성**(다음 러너 기동부터 소비) ②DART probe status 000·corpCode 3977·
list.json **66건 실공시**(자기주식처분·대량보유) = **DART 라이브 실작동 확인**. 두 데이터 원 모두 owner 키로 실가동 개통.
**★iteration7 = I6 keystone 측정 판정(배선 보류) + fetch 근본버그 수정(plan §11-11)**: owner "진행하자" → I6 게이트인 S1/S2 replay
EV 측정 실행. **fetch 근본버그 발견·수정**: `manage_resim_replay` 의 sequential 경로가 socket timeout 無 → pykrx 한 stall 종목이
전체 5h hang(실측 CPU 0.93s/5h). per-call ThreadPool timeout 주입으로 해소(build_signal_paths fail-soft continue skip·라이브 무접촉·
scratchpad only). **실측**(15 look-ahead-safe 파일·2026-06-03~07-09·H5/H10 × regime): **①synthetic 반증** — §11-10 "TP off→불타기
+1.81R"은 hand-built artifact, 실코호트선 **TP off 전 regime·전 horizon net-R 악화**(−0.015~−0.042R)·TP 사다리=유일 net-positive 레버.
**②불타기 죽은 레버** — baseline 발화~0·TP 꺼 해방해도 157중 4건(2.5%)·net-R 무기여 → I6(exit_forecast→불타기 conviction)=작동표면 無·
알파≈0. **③1차 병목=entry/stop, not manage** — 승률 10~21%·평균 −0.4R·레버 Δ가 bleed 에 압도([[feedback-manage-edge-is-winners-not-exit-20260713]]
실증). **★I6 판정=배선 보류**(synthetic 근거 배선했으면 시스템 악화·−0.062R measure-first 게이트 집행). 재개조건=narrower 구조stop 승자생성
(strategy 선결)→발화율 유의미화 후 재측정. caveat: 표본 day-clustered(약신호)·신뢰=버킷/horizon 일관성·절대R 근사. verdict=self-reviewed,no cross-model.
**★iteration8 = entry/stop 재설계 measure-first(owner "바로 진입해") + iter7 stop 오류 정정(plan §11-12)**: researcher 감사로
**iter7 이 틀린 stop 을 썼음 발견**(scenario_stop=−22~43%=사이징 미사용; 라이브는 RiskSizer ATR14×tier). production primitive 재사용해
재계측(신규로직0). **①iter7 결론 SURVIVE**: production atr_tier stop(H5 386·H10 230)에서도 −0.37R·TP off 악화·불타기 near-dead → 방향
옳았음(production stop 도 ~18-19% 넓음). **②stop-method ablation**: 타이트닝 REFUTED(atr_1.0×/1.5× 더 나쁨·whipsaw·median −1.0R)·
**구조 stop(swinglo10=최근10봉 저가−0.4ATR) 최선**(Δ+0.05R·owner 철학 검증·기제=논리적 배치)·**전부 여전히 음수**(stop=2차 레버).
**③1차 병목=entry 선택, not stop** — 어떤 stop 도 이 진입 흑자化 실패·UP regime 최악(체이싱). **★측정한계**: 하네스가 "전 후보 enter-at-open"
가정→실 shadow 의 activation/watch 선별진입을 우회→"universe 나쁨 vs naive entry 나쁨" 구분불가. entry 알파=watcher replay/실 shadow book
분석 필요(별도 harness). **다음(entry-selection 트랙)**: ①실 shadow book 실진입 분석(ground-truth) ②extension 필터(do_not_chase_above) 검증
③watcher/activation replay harness. stop 결론=swinglo10 채택후보(배선은 entry 트랙 후·measure-first).
**다음(잔여 gated/deferred)**: ①라이브 order_loop regime 패리티=calendar+ENABLE_TRADING+safety-auditor(gated) ②I3b sector 필드=deferred
③**I6=측정 배선보류(§11-11)** ④코어 manage M2-M4=S1 표본 시간-gated. **★재방향(iter8 확정)**: 최고 레버리지=stop 도 manage 도 아닌
**entry 선택 품질**(어느 후보·언제) — 측정엔 watcher/activation replay harness 선결. red line 불변·env 훅차단(owner). Grok=라이브 점화 직전.
**★iteration9 = 스캔 전략 강화로 전환(owner "스캔 전략 수립·prior-first·검증 12시간 그만")**: owner 지적 = 시스템 토대는 스캔전략인데
검증에 매달림. researcher 실측 매핑: **목표 5 스캔전략 중 4 배선됨**(RS선도주·거래량돌파·눌림목·강섹터 = 랭킹 소비), **갭 1 = DART 호재
공시촉매**(태그 생산만·랭킹 미소비). 미활용 데이터=DART호재·theme_cluster·news velocity(전부 cohort/게이트만). **★구현: DART 호재→swing
ranking 배선(prior-first·`candidate_ranker.py` event family)**: 자사주/공급계약/무상증자 태그→event family ordinal(present=100·absent 무벌점·
equal-weight available-mean·PEAD 문헌 prior→shadow 보정). 태그 inert 해소(owner "prior-first 미룸 그만"). code-reading 검증(look-ahead-safe·
double-count 0·contract 보존)+2 behavior test+전체 pytest exit0·ruff clean. verdict=self-reviewed,no cross-model.
**★iteration10 = 미활용 데이터 2종 추가 랭킹 배선(owner "방향 맞아 그렇게 해")**: 동일 prior-first 패턴으로 —
**①news velocity(NEWS_VELOCITY_SURGE)→event family**(disclosure 와 같은 촉매 축·종전 EVENT_CONTINUATION grant 만·랭킹 미소비 해소)
**②theme 대장주(THEME_LEADER_CANDIDATE)→momentum family**(강테마 선도주·종전 SCREENER cohort trade-inert 만·리더만 가점·available-mean).
`candidate_ranker.py` 3 ORD 맵+event 2factor/momentum 5factor. 4 behavior test·전체 pytest exit0·ruff clean·look-ahead(news age>=0 producer 가드)·
double-count 0(grant≠score·cohort≠score). verdict=self-reviewed,no cross-model. **다음**: ③호재×거래량 검색식=트레이드-inert 라 선택력 이미
event+RVOL 랭킹으로 달성(선택 목적 redundant) → 명명 스캔전략 surfacing 필요시만. 그다음 shadow 커토버로 event/theme/news prior 보정(백테 게이트 없이).
─────────────────────────────────────────
현재: **[2026-07-14 (attended·opus) — ★관리 완성기준=코인봇 21결정 + S0 하네스 코어 완성 + 미장 shadow 파탄 진단·데이터 wipe (owner "5개는 §3-K 예시·큰틀은 21결정"·"미장 개판·데이터 지우고 국장부터")]**
**긴 세션 다중 트랙. ①국장 관리 완성기준 확정**: owner가 코인봇 `CRYPTO_PROJECT/flow_V2/06_manage/POSITION_MGMT_REDESIGN.md §8`
**"관리 21결정 전수 동적화"**를 SSOT로 지정 — 내 5레버(불타기·조기익절·조기손절·2차진입·손절끌어올리기)는 그 §3-K 부분집합.
국장 1차 매핑(plan.md §11 확장): ~19결정 관련(#15청산가·#18펀딩비=현물 N/A)·**대부분 "배선 O·정적(conviction 미소비)"**·발견=#11
불타기 conviction게이트無·#12 2차진입 실발화 미추적(FILL에 leg_index/tranche/pyramid 메타 0=미장 holding_seconds와 동류
traceability 결함). 코인봇 방법론(slice별 replay +EV→2-lens→배선, slice1=결정3·4·9·17 +0.0864R)=내 S0 하네스와 동형.
**3차진입 정정**: STATUS 구 승인됨 "C4 미구현"은 stale — BACKLOG 진실=C4a 3-leg **구현완료(2026-07-12·28테스트)**. 단 실발화는
점화게이트 귀속(미검증). **②S0 manage-resim 하네스 코어 완성**(`trade/learn/measurement/manage_resim.py`·순수 resim·12 TDD·
실 manage+Position기하+D2비용 재사용·규약 adverse-first/gap=bar.open/bar당 불타기1회). 커밋 `792c8fd`. **③미장 대시보드 매매
패널 신설**(coder·`us_shadow_perf_reader.py`·경계준수·offline-honest·커밋 792c8fd) + 구 대시보드 2인스턴스(py3.9 stray) 정리·
3.11 단일 재기동(9101). **④미장 shadow 파탄 진단**: PLSM 1종목 10회 판박이 재진입(진입$7.67·−47%스탑·−1R ×10 = −$4837 적자
거의 전부). 근본=**us_trade가 국장 프로세스를 재구현(이원화)해 안전장치 누락** — us_shadow_book이 PositionManager.manage 미사용
(grep 0)·재진입 가드無·평단 동결(capture_price 재사용)·보유시간 null·스탑 −47%(KR §0 스탑병 동형). **owner 원칙=[[feedback-shared-trading-process-20260714]]**
(매매프로세스 시장무관 공유·데이터만 차이). **미장 러너 OFF·data/us/ 전부 wipe(휴지통)·통합fix=국장 마무리 후 backlog.**
**검증**: 전체 pytest 실패 0·ruff clean·경계 PASS·KR 무변경. verdict=`self-reviewed, no cross-model`.
**다음(국장 우선·fresh 세션)**: **국장 21결정 검증 커버리지 맵**(각 결정 file:line·정적/동적 판정 verified) → ❌/⚠️ gap을 conviction
엔진으로 동적화(S0 하네스 slice별 replay +EV 검증 선행·2-lens·§7-9②전면교체) → #11 conviction게이트·#12 leg 메타 태깅+실발화 검증 우선.
**운영 정리 필요**: 봇 ad-hoc detached 금지·전부 restart_bot.sh PID관리(off-스위치 `--stop`/`sweep`). 도는 봇=66999 KR러너·58353 discord·77659 대시보드.
## backlog 요약
> generated by `aibrain_validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | T4 KR 미시구조/수급 신호 (체결강도·OFI·dual-bu | backlog | P2 |
| AB-0003 | T5 청산/리스크 거버너 (chandelier·time-sto | backlog | P1 |
| AB-0004 | T6 DART 펀더멘털 + BOK 매크로 (Piotroski  | backlog | P2 |
| AB-0005 | T7 운영 표면 (Discord ops 커맨드·예약 브리핑·d | backlog | P3 |
| AB-0006 | §6.3 aibrain 자가강제 강화 (pytest attes | backlog | P2 |
| AB-0007 | T-env Discord 채널 ID 이관 (GUILD/SCAN | backlog | P3 |
| AB-0008 | PM portfolio-level Allocator 배선 (w | backlog | P1 |
| AB-0009 | 확신도×과열도 진입 매트릭스 배선 + 단타/스윙 차별화 (th | backlog | P1 |

> done: AB-0001

## 다음 시드
- 고정 우선순위(LOOP ④): owner-pinned > safety/실거래 > failing checks > blocker > impact backlog.
- 현 우선순위: `flow_V2/BACKLOG.md`(국장 열린 항목 — B2·B3집행·C1c·C1-3축 + 평일 실관측) + **`us_flow/` 미장 구축**(U0 probe → 뼈대). 구 flow/ 로드맵 §12 = 2026-07-12 삭제(git 이력·R1~R3 잔여는 BACKLOG 로 승계된 항목만 유효).
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. prior-first: 이론값으로 채워 shadow 가동·조정([[feedback-kill-measure-first-20260702]]). 실자본만 shadow 성과 후.

## 승인됨 (owner 2026-07-12 — 구현 대기, 각 §7-8⑤ 오프라인 검증 선행)
- ✅ **C1b intent 게이트** — 대안 후보 채택(C등급 사이징 0.5×+IMMEDIATE만 금지·지정가 진입 허용). shadow replay 오프라인 검증 → 배선. design_C1.md §C1b 잠금.
- ✅ **validate_state 경로 현행화** — PATH_IMPACT 구경로(engine/·v3_trader/·shared/) → trade/·data/ 갱신 + evidence whitelist shared/→data/. 엔진 보호 게이트라 승인 하에 수정.
- ✅ **C3 Allocator 배선** — allocate_portfolio 호출 0 → 배선. 사이징=정책급, 오프라인 검증 선행.
- ✅ **C4 3rd tranche 배선** — 현 2-leg → 3차 leg 추가. anti-martingale·1R 불변식 유지.

## 승인 대기
- (없음 — 2026-07-12 4건 전부 owner 승인)
<!-- AIBRAIN-CURSOR:END -->

---

## 2. Phase 로드맵

> **뼈대 통합 = 완주(박제 `PHASES.md`)**. 현 진행 = 알파 확장([`flow_V2/BACKLOG.md`](flow_V2/BACKLOG.md)) + 미장 구축([`us_flow/`](us_flow/plan.md)). 실자본은 shadow 성과 후.
> 과거 아키텍처 빌드 Phase 0–6(common→discord→trader→paper→dashboard→OSM→prod)=완료/이관 → `docs/phases_archive.md`.

---

## 3. 모듈 현황

> 전체 모듈 카탈로그 = [`docs/module_map.md`](docs/module_map.md) (ON-DEMAND — 모듈 작업 시 Read). 55KB 코드맵을 매 세션 always-load 비용에서 분리(WS1-6 3계층). 코드 구조 = `aibrain/PROFILE.yaml` source_roots.
> 신규 모듈 추가는 세션종료 의무(§5) → `docs/module_map.md`.

---

## 4. 완료 선언 조건

```bash
.venv/bin/pytest tests/ -q          # 전체 PASS 필수
.venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/ # 오류 0 필수 (= make lint)
```

- shared/candidates/ 변경 없음 (테스트는 tmp_path)
- env 비밀값 출력 없음
- boot guard 정상 확인

---

## 5. 세션 종료 의무

```
□ aibrain/state/STATUS.md '현재:' 커서 갱신 (요약 + 다음 우선순위) ← 진행 커서 단일 SSOT, CLAUDE §1 손으로 적지 말 것
□ python3 scripts/aibrain/sync_claude_cursor.py → CLAUDE.md §1 미러 자동 동기화
□ 신규 모듈은 docs/module_map.md 에 추가 (CLAUDE §3 = 슬림 포인터)
□ memory/MEMORY.md 인덱스 갱신 (1줄/메모리)
□ Phase/사이클 완결 시 git 커밋 + `git status` clean 확인 (미커밋 누적 금지)
□ 커밋 전 `sync_claude_cursor.py --check` + pytest baseline 일치 확인 (working tree만 통과 ≠ 커밋된 실제)
```

상세 → `.claude/rules/workflow.md`
