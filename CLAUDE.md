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
**다음 착수순**: **I4b 런타임통합**(디스크 캐시 영속[paths.py]+live get_json[httpx·AUTH_KEY] live_providers 배선[dart_client 선례]+
consumer 배선[context_multipliers regime_mult·exit_forecast 레짐축]·264콜 warmup 캐시 1회화·정책급 shadow) → I3b(sector 필드) →
I6(keystone·측정후). 병행: 코어 manage 동적화(M2 S1 표본확대·OHLCV 익명). ⚠️STATUS 커서 ~10k — 다음 오래된 완료블록 trim(cap 20k).
키 env=owner(훅차단). Grok=order-path/점화직전. 각 완료마다 §14 lifecycle 기록.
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
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★U3c 섹터-RS family 배선 완료 + market_cap 관통 (owner "창의 아이디어 승인·남은 위험 처리·다음 작업 이어가")]**
**소스 판정(앞 커서) 이어받아 구현.** 신설/변경 6: ①`us_sector_provider.py`(NASDAQ 스크리너 download fetch/same-day캐시/
파싱·클래스주 `/`→`.` 정규화·blank 섹터 격리·marketCap[빈/0→None]·counts 가드·NASDAQ 12 taxonomy SSOT) ②`sector_rs.py`
**순수엔진 승격**(`trade/observe/market_context/`→`trade/shared/quant/` — us_trade 레이어경계[kernel-only] 준수·git mv R100
0-diff·KR 무변경·7 importer 일괄) ③`us_scout` sector_rs family prior 배선(FAMILY_WEIGHTS=1.0[중·AMP 2013]·이미 0-100
직접 fold·context+swing·**sector 없으면 byte-identical**) ④`us_scan` fail-soft load_sectors·`_return_pct_nday`(21일·완료봉)·
market_cap_usd 관통 ⑤`candidate_schema.market_cap_usd`(additive·통화명시·omit=KR byte불변·**P-U3-3 해소**) ⑥러너 주입.
**창의(owner 승인)**: 스크리너가 sector와 함께 주는 marketCap을 후보파일 각인 → 향후 시총-버킷 유동성/사이징 게이트 무료 개통.
**대형주 편향 완화 메커니즘 라이브 실증**: 강섹터(Energy) 극소형주 GBR = 메가캡 XOM 동일 sector_rs_pctile=100(직교 축이
소형주 동등 부양). **검수 quant-reviewer MERGE-OK**(S0/1/2=0·look-ahead REFUTED·이중정규화 REFUTED·fail-soft byte-identical
확인). **S3 2건 즉시 수정**: S3-1(pctile 발화 임계를 엔진 min_sectors_for_rank=3에 정렬·섹터<3 미발화·§3-J 결합제거)·
S3-2(paths.py 옛경로 주석). 테스트 +26·**전체 pytest 10399 passed·2 skipped·0 fail·ruff clean·러너 dry-run 정상**.
verdict=`self-reviewed, no cross-model`(scanner-side). sector_rs 가중=shadow net-R 실측 전까지 prior(미검증 edge).
**다음(별도 세션)**: ①**불타기 conviction**(exit_forecast 엔진 청산→승자선별 재타깃·"강섹터×승자"=이 sector_rs를 add 신호로
소비·대량표본 검증 후 배선) ②US sector_rs 스냅샷 export(대시보드 S7) ③평일 shadow 커토버로 sector_rs prior 보정(owner 게이트).
잔여=plan §U3c 잔여위험 (a)~(e)·R-U3b-1~4. **커밋 예정(main)**.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★U3c 섹터-RS 매핑 소스 판정 확정 + 설계 잠금 (제1 관문 완결 · owner "섹터 매핑 소스 판정=착수 제1 관문·진행하자")]**
**게이트 = 소스 판정(구현 아님).** 3트랙 자료조사 병렬(내부 researcher[KR sector_rs 인프라·US 펀넬 지형 file:line] +
외부 investigate[GICS/yfinance/스크리너/SIC 실사] + 직접 라이브 probe) → **적대 교차검증까지 수렴**.
**★판정 = NASDAQ 스크리너 download API** (`api.nasdaq.com/api/screener/stocks?download=true`) — 라이브 실측(2회 독립
0.46s/1.8s): **1콜·7018행·sector+industry+marketCap 동시 공급**·커버리지 89.8%(blank 10.2%=워런트/우선주/SPAC=이미
필터되는 비보통주)·12섹터·무료·무키·동일 nasdaq.com 소스계열. **결정적**: US 펀넬이 없는 load-bearing 필드(sector**와**
market_cap) 둘 다 한 콜로 공급 = KR pykrx "single authed call" 이점 재현. **기각**: yfinance `.info`(422~970ms/종목→콜드
49분~1.9h·429 rate-limit·벌크 우회 전부 부적합 → 갭필 폴백만)·정적 GICS CSV(지수 구성종목만)·SEC SIC(제조공정 기준·
GICS 크로스워크 없음)·FMP(250콜/일). **재사용성**: `sector_rs.py` RS엔진=순수·통화중립 완전 재사용(`SectorMemberReturn`만
조립)·`krx_sector.py`+pykrx provider=US 재사용 불가(신규 provider 필요)·현 US 펀넬엔 sector·cap 둘 다 0.
**설계 잠금**(`us_flow/observe/plan.md §U3c` 박제): ①신규 `us_sector_provider.py`(스크리너 fetch/same-day캐시/파싱·
blank="Unknown" 격리·counts 표면화 가드) ②taxonomy SSOT=NASDAQ 12섹터 1개 못박기(§3-J 혼용차단) ③삽입=quality/liquidity
루프 직후·score_cross_section 직전 US SectorRsLookup 1회 구성 ④랭킹=sector-momentum 문헌 prior로 family 즉시 채움(빈칸
금지·[[feedback-prior-first-not-defer]]·정책급→오프라인 검증 선행) ⑤불타기 conviction 축 주입("강섹터×승자"=피라미드 add).
**검증**: 코드 무변경(판정+설계 문서만)·라이브 probe 실측 인용·`self-reviewed, no cross-model`(scanner-side).
**다음 슬라이스(별도 세션)**: ①`us_sector_provider.py` 빌드(read-only 데이터 plumbing·비정책급·pytest 동반) →
②펀넬 삽입 + family prior 배선(정책급 → 백테·2-lens REFUTE 오프라인 검증 선행) → ③불타기 conviction 재타깃 병행.
잔여 위험=plan §U3c 잔여 위험 (a)~(e) 전부 귀속 등록됨.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★미장 전-유니버스 스캔 전면교체 완료: NASDAQ 상장파일 + yfinance 벌크 → 전종목 스캔 (owner "전-유니버스 US 스캔 빌드·나스닥 전종목·KR 방식 접목·진행하자")]**
**배경**: 미장 스캔이 KIS 거래대금순위 top-slice(오늘 57행·정규장 ~390)에 갇혀 breadth 부재였음(전 세션 진단). §7-9②
전면교체·§7-8③ 펀넬 무변경 재사용. 이중트랙 자료조사(내부 KR 전-유니버스 패턴 + 외부 NASDAQ파일/yfinance 1차출처) +
라이브 probe 실측(nasdaqlisted 5562·otherlisted 7461·yfinance 1.4.0 벌크 40ms/종목).
**구현(신설 2 + 전면교체 2 + 은퇴 3)**: ①`nasdaq_universe.py`(nasdaqlisted+otherlisted 다운로드/same-day캐시/파싱 —
footer절단·Test/ETF/특수심볼 필터·`.→-` 정규화·counts 표면화·**하드 ETF플래그가 ename 휴리스틱 대체**) ②`yf_bar_provider.py`
(배치 yf.download→DailyBar 어댑터·재시도·silent-drop 표면화·download 주입 offline테스트) ③`us_scan.py` **전면교체**
(run_us_scan DI·펀넬[gate/scout/writer] 무변경 재사용·deep_limit 제거·gap_pct=바에서 계산) ④러너 배선. 은퇴=`us_universe.py`
(build_us_universe 삭제)·`fetch_us_daily_bars_paged`+`_resolve_excd`(제거)+테스트.
**★대량검증(라이브 전종목 1회)**: 13023 raw→**6962 개별주**(ETF 5510 하드분리)→yfinance 6945 반환(17 empty 정직표면화·
failed_batches 0)→quality 6460→**liquidity 2758**→typed 1192→written 25, **348초(5.8분)**. Top=TD/TRP/JNJ/SPG/RY 등
실 강추세 대형주. **핵심 도약**: ctx=96.2가 이제 "상위150 중"이 아니라 **전 시장 2758 유동종목 중 상위 4%**(cross-section
품질 도약). **검수 quant-reviewer**: S0/S1=0·S2 1(flat N>1 fan-out latent)·S3 3(파일덮어씀·EOD타이밍·docstring과장) 전부
수정+pin, 키분기 테스트 추가. look-ahead/prior-first/경계/silent-drop/계약 clean 확인. verdict=`self-reviewed, no cross-model`
(scanner-side). **검증**: 전체 pytest **10373 passed·2 skipped·0 fail·ruff clean·KR diff 0**.
**다음(fresh 세션 — owner 승인 병행)**: ①**불타기 conviction + 섹터-RS 병행**(불타기=exit_forecast 엔진을 청산→승자선별
재타깃·대량표본 검증 후 배선 / 섹터-RS=U3c 시드 승인 = 전-유니버스 횡단면에 sector_rs family 추가로 대형주 편향 완화 + 강섹터×승자
conviction 입력 — 두 트랙 시너지, plan §U3c) ②스탑배치(진입TF·strategy층) ③평일 라이브 shadow 커토버(owner 게이트 — 러너
다음 호출부터 전-유니버스). 잔여=R-U3b-1~4(plan §U3b 귀속·심볼 정규화 잔여·yfinance 신뢰성·EOD 타이밍·CEF/REIT 펀드성 종목). **커밋됨(main)**.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★관리 edge 재발견(청산 아닌 승자/불타기) + 미장 shadow 라이브 + 미장 스캔 유니버스 진단 (owner "대량표본으로·토글금지·전면교체"·"승자쪽"·"미장 접목"·"나스닥 전종목 스캔")]**
**① exit-forecast 소프트청산 = 잘못된 레버(폐기)**: 다요인 4축 청산 설계·구현·safety-auditor(S0~S2=0) 통과했으나
**대량표본 백테스트(2571 trades·스캔후보 63종목×여러 진입점)에서 baseline 대비 −0.062R 열위**(승자 잘림·평균회귀
역edge·exit_thr/MFE/persist 스윕 전패). 7건 replay는 과적합 착시였음. **owner 지적 3건 교정**: measure-first
없이 배선(§7-9② 위반)·토글 설계 금지(전면교체)·대량표본 필수. → **소프트청산 wire-in 되돌림**(baseline 복원·green).
**② 진짜 승자 레버 실측**: 승자트레일 +0.027R·**불타기(pyramid) +0.087R·win% 41.9→51%** = baseline 압도.
크립토 conviction과 동형(승자 타고·불타기). **불타기는 이미 KR M-4로 배선·기본ON**(`PYRAMID_MAX_ADDS`3·shadow
실집행) = KR 관리는 win레버 있음(shadow 표본이 승자청산 미축적이라 안 보였을 뿐). 진짜 손실원인 = **−43% 스탑배치**(strategy층).
exit_forecast 엔진·축(ctx rvol/rsi/vwap/day_hl/regime)·RSI piggyback·caller 배선 = **보존**(불타기 conviction용 재타깃 예정).
**③ 미장 shadow 라이브(오늘밤)**: `us_scan` 저녁 1회 → `US_PREMARKET_2026-07-13.json` 23후보 → `us_shadow_runner --loop`
백그라운드 기동(12 pending·phase 게이트·PID 73860). US 개장(22:30 KST) 후 원장 축적 = KR 방식 shadow 데이터.
**④ 미장 스캔 유니버스 부실 진단(owner)**: 하드코딩 아님이나 universe=**KIS 거래대금순위 top-slice**(전 나스닥 아님·
오늘 57=pre-market 얇음·정규장 ~390). 근본=V3에 **전 유니버스 소스 없음**(U3가 yfinance/Finnhub 버림). Fix 무료 확인:
**NASDAQ 상장파일(5563+otherlisted≈8000) + yfinance 1.4.0 벌크 일봉 → 기본게이트 → 전-유니버스 스캔**(KR 방식 접목).
**검증**: 전체 pytest 10372 passed·2 skipped·ruff clean(되돌림 후). 신규=exit_forecast.py+test(17)·RSI piggyback.
**다음(fresh 세션)**: ①**전-유니버스 US 스캔 빌드**(NASDAQ파일+yfinance→게이트→스캔·대량검증 동반) ②**불타기 conviction**
(exit_forecast 엔진을 청산→승자선별 재타깃·conviction-pyramid vs plain 대량표본 검증 후 배선) ③스탑배치(진입TF·strategy층).
owner 액션: US 정규장 재스캔 관측·불타기 shadow 승자 확인. **커밋됨(main)**·US shadow 러너 백그라운드 유지 중.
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
