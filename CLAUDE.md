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

현재: **[2026-07-19 — ★슬라이스 B 구현 완료: 후행섹터 chase 강등 — watcher 6번째 축 (커밋 dcf5bdb·tree clean·11673/0)]**
**구현(SSOT §5-B ✅)**: `_chase_demoted` OR-체인에 `SECTOR_LAGGING` engine_vote 축 추가 — breakout-family IMMEDIATE→QUEUE(리테스트 resting 허용·soft) 강등만. `SECTOR_LEADING` 미소비 = 격상(QUEUE→IMMEDIATE) **구조적 불가**(owner 비대칭: 추격 열기 = 위험 증가 금지). candidate 기운반 vote 직독(신규 배선·추가 콜 0). env `SECTOR_CHASE_DEMOTE_ENABLED`(prior true·opt-out·load_watcher_params 양 루프 단일 인스턴스 = shadow==live 자동). 로컬 리터럴 + producer SSOT 드리프트 가드 잠금.
**검수(safety-auditor 좁은 감사·self-reviewed, no cross-model)**: 6계약(격상 불가 S1 red-line·soft 유지·fail-open·이중 강등 무해·플립플롭 latent·manage 무접촉) 전부 반증 실패 = **S0/S1/S2 = 0·apply now**. 검증 = TestSectorChaseDemote 6분기 + env roundtrip·전체 11673/0·ruff clean. 잔여 = QUEUE↔IMMEDIATE 플립플롭 latent S3(**inherited** — 기존 5축[VI·점심·dnc·상한가·rr] 공통 클래스) → 평일 shadow flip 빈도 관측 귀속(plan §5-B).
**다음**: 슬라이스 C(뉴스 velocity → catalyst 합류·owner 착수 지시 시) · 월요일 = sector_bias+sector 강등 첫 실가동 관측·F-P probe·FHPUP02140000·F-5 집행 재정의.
─────────────────────────────────────────
현재: **[2026-07-18 밤 — ★슬라이스 A 구현 완료: 섹터 상대 RS → exit_forecast sector_bias 축 (커밋 340b940·tree clean·11667/0)]**
**구현(설계 SSOT = flow_V2/manage/plan_situational_context.md §5-A ✅)**: 섹터 강도를 manage() 애매 경계(불타기/트레일/손절)의 margin tiebreaker 로만 배선 — `_sector_bias`(±·eff 만·**action_ok 불변** = 강/약섹터 단독 lean flip 불가·knife-edge 차단) + `normalize_sector_strength`(rank 정규화·시장중립·min_sectors_for_rank(3) 하한) + env prior 2노브(SECTOR_BIAS_W/CAP 기본 0.3/0.3·boot fail-loud·양 루프 SAME env). 3경로 관통: shadow(`_run_shadow_step`→`consider_manage_key`)·live(`_tick_protect` catalyst 동형 working SELL/BUY 스킵)·producer(`build_sector_rs_lookup_for_session` = 두 조립 단일 진입점·`KrxBarProvider._cutoff` 미러 look-ahead-safe·전체 fail-soft None=inert).
**검수(safety-auditor·self-reviewed, no cross-model)**: S0/S1/S2 = 0 — 6초점(action_ok 우회·caller 파리티·look-ahead·fail-soft·env fail-loud·red-line 도달성) 전부 코드 증거 SAFE. finding A(S3 latent: n_sectors=2 정규화 ±1 풀강도 vs is_leading rankable n≥3 자격 불일치) = **즉시 봉합**(하한 SSOT 정합·demote-only·경계 테스트 잠금). 검증 = TestSectorBias 8케이스(margin-tiebreaker·단독 flip 불가 포함)·전체 11667/0·ruff clean·주말 KRX 빈응답 fail-soft 실측(월요일 개장 = 첫 live build).
**잔여(귀속)**: w_sector/cap prior 0.3 = 이론값 → 평일 shadow 보정 · 모델-독립 교차 = 라이브 점화 attended Grok 체크리스트 귀속 · W1 후 장중 실시간 섹터 승격(§7).
**다음**: 슬라이스 B(진입 chase-demote 약섹터 강등·owner 착수 지시 시) · 월요일 = F-P probe·FHPUP02140000·F-5 집행 재정의·sector_bias 첫 실가동 관측.
─────────────────────────────────────────
현재: **[2026-07-17 심야 — ★신선도 감사→W0+S2-1+F-4: "봇이 과거 데이터로 매매하나" owner 가설 CONFIRMED·근본 3축 수정 (커밋 3종 f28401f·40f79a7·df37801·tree clean·11586/0)]**
**감사(2렌즈+lead 대조)**: 공칭 5s 틱 = N≥2 에서 허구(실측 종목 재폴 28~76s vs HOT 목표 2s = 14~38배). 틱 콜 산식 `1+2(N+C)+13N`. 정당 판정(기각): 일봉 ATR/레벨/레짐 전일 기준 = look-ahead 의도·확정봉 필터 = 모범. 전 결함 = PLAN §6-1 F-표 등재.
**W0(`f28401f`)**: F-1 스톱 선평가(manage 前 blocking 분봉 fetch 제거 — 보호스톱은 price 만 소비·결과 동등성 테스트 고정) + F-2 스냅샷 나이 계측(ts_iso 첫 소비·ManageEvalRow.snapshot_age_sec) + **F-3 MAX_POSITIONS 회귀 복원**(2026-06-02 must-fix 가 flow_V2 재설계서 **테스트째 소실** — HardBlockCode+_chk+양 루프 env+shadow 미러). ⚠️적대검수가 초판 S1 2건 적발·수정: ①ShadowBook 오배선 크래시 ②**나이 클럭 역전**(ts_iso=fetch 시각 > 틱클럭 → age 항상 음수 = 게이트 영원 inert·테스트는 프로덕션 불가능 배치로 거짓 초록) → manage 시점 벽시계로 정정·재검수 4/4 FIXED.
**S2-1(`40f79a7`)**: priced-but-stale 무음 동결 해소 — `_note_snapshot_age`(age_staleness 연속 카운터→DATA_STALE CRITICAL 1회/에피소드·fresh 재무장) + **F-2 차단 활성**(기본 120s prior·SSOT=feed_models.DEFAULT_MAX_SNAPSHOT_AGE_SEC·env STALE_PROTECTION_MAX_AGE_SEC 양 루프 SAME·shadow 는 ShadowBook 생성자 소유+age_now_fn 벽시계).
**F-4(`df37801`)**: 분봉 TTL 자기무력화 절단 — 만료 시 증분 fetch(마지막 캐시 봉 stop_at·13콜→1콜·병합 신규우선). 검수 MAJOR 적발·수정: 빈 증분 transient 의 fetched_at 전진 = forming 봉 stale-partial 승격(C1c 오염) → 재전송 시에만 전진.
**KIS 조사(문서·probe 0회)**: 334 API 중 V3 27 사용. ①실시간 섹터 자금이동 = FHPUP02140000 1콜 ✅ ②섹터별 강한종목 = volume-rank+마스터 조인 ✅ ③실시간 수급 = 반만(정확치 EOD·장중 4회 수동추정·진짜 실시간은 프로그램매매 웹소켓뿐) ④전일 미장 = FHKST03030100 ✅. **대시보드 5핵심 API 모의투자 미지원 확증 → 모의 롤백 금지·실전 조회 전용이 구조적 정답**. 신규 앱키 3일 3건/초 유예 → 발급 앞당기기 권고. ⚠️발주 TR_ID 구세대 의심(TTTC0802U vs 공식 현행 TTTC0012U+EXCG_ID_DVSN_CD 미전송) = 라이브 점화 前 필수 확인.
**F-6(`4c852c0`·07-18)**: 시간 임계 현실화 — ①stale 판정 = 틱→**경과 초**(grace 60s·alert 180s·blind_since/age_stale_since 에피소드 시각·env GRACE_SEC/ALERT_SEC·구 TICKS 폐기) ②heartbeat = **진행 심장**(make_progress_pulse 30s 스로틀 — 틱 내부 폴/manage 가 스탬프 → 긴 정상 틱 오탐 0·임계 180s 유지). safety-auditor 6/6 + latent(prune 백스톱) 즉시 봉합. 잔여 = shadow stale_ticks 미러 초 축(F-7 파리티·persist 스키마 결부).
**F-5(`fcac092`·07-18)**: 계측 완료 — `total_calls` 단조 카운터 + `kis_calls_this_tick`/`_pass` 리포트(양 앱키·틱 전후 차 = 실측 축). "~121콜/틱" 문서 드리프트 정정. 집행 재정의 본체 = 월요일 벌크 후 실측 재평가(벌크 前 스케줄러 정교화 = 곧 버릴 구조물·기각).
**F-7(07-18)**: shadow-live 파리티 — shadow stale flatten 초 축(blind_since persist·SAME env GRACE_SEC)·후보 예산 공통 키 CANDIDATE_SNAPSHOTS_PER_TICK 기본 8 통일(구 order 12)·interval 2.0 통일. 잔여 = 체결 모델링(deferred-fill)·구 예산 키 단독 설정 여부 owner 1회 확인.
**F-8(`266a350`·07-18)**: limiter 앱키 단위 공유 완료 — `shared_limiter` 레지스트리(SHA-256 지문·cap 충돌 warning 으로 env 불일치 표면화)+스레드 안전(락·sleep 락 밖·재검사)·생성 5곳 전수 배선. safety-auditor PASS 6/6 refuted. latent: quote-split 미구성 시 주 키 쿨다운 공유(≤2s) — 주/시세 키 분리가 원천 제거.
**잔여(PLAN §6-1)**: F-5 집행 재정의(월요일 벌크 실측 후)·F-P prod 콜지연 probe(**월요일 개장**)·체결 모델링(deferred-fill)·prior 보정(shadow).
─────────────────────────────────────────
현재: **[2026-07-18 오후 — ★키 배선 완료·재기동 검증: 뉴스 태그 봇 역사상 첫 산출 (owner 키 이동→검증 전판 성공)]**
**재기동(restart_bot.sh)** 후 /scan refresh 마커로 CLOSE 스캔 1회(66후보·품질 OK·시나리오 36 전환): ①**NAVER 첫 작동** — NEWS_VELOCITY_SURGE 2·CATALYST_ORDER_WIN 2·CATALYST_EARNINGS 1·THEME_CLUSTER 23·THEME_LEADER 8("키 부재" warning 0) ②KRX authed — SECTOR_LEADING 16/LAGGING 20 ③DART 정상 ④**W0 프로덕션 관통** — 신버전 export 데몬이 market_context(bull_panic/bear_elevated)·board 를 스냅샷에 적재 = 대시보드 "오늘의 판"이 실봇 데이터로 가동. 러너 재시작 필요 항목 해소.
**W2 뉴스 표시(같은 날 오후)**: Provenance.news_digest(봇 실참조 기사만·캐시-only·추가 콜 0) → export 투영 → 브리핑 "주요 뉴스" 패널(태그 칩·상대시각). 실스캔 20건 영속·브라우저 실렌더 확인. NAVER 하이라이트 마크업 정리(양쪽 방어). ⚠️실데이터가 드러낸 한계 = 종목명 문자열 검색이라 무관 기사 혼입(카카오←축구 뉴스) — 화면 정직 표기·**뉴스 관련성 필터 = 신호 품질 트랙 후보**.
**뉴스 관련성 필터(같은 날 오후·owner 지시)**: is_relevant_article 위치 기반(제목 종목명=유지·desc-only=금융문맥 필요·무포함=제외 — 블랙리스트 아님: 엔터 종목 연예뉴스 역오탐 방지). fetch 1곳 관통(velocity·catalyst·theme·digest). 실스캔 = **위양성 첫 정량화(한국석유 11/100·한화갤러리아 16/100 kept)**·digest 축구/007 소멸. quant APPLY NOW·MINOR 3 인지(velocity 하방 편향 prior 수용·07-18 분포 regime break cohort 경계 주의·desc-only 광의어 shadow 튜닝).
**desc-only 튜닝(이어서·owner 지시)**: explain_relevance+desc_kw 히스토그램 관측 로그 → 실스캔 증거로 가설 수정(광의어 아니라 **시황/나열 상투어가 지배** — 증권 118=언론사 매칭·매수 121=매수세 확산). 제거 5어(증권·상장·매수·매도·인수)+계약→공급계약 좁힘·진성어 유지(high-recall). 재스캔 = 제거어 발화 0·digest 정화. 잔여 = 나열 시황 기사(진성어 경유) — desc_kw 로그 상시 관측.
**나열 시황 판별(이어서·owner 지시)**: _is_enumeration_mention — desc 내 전 등장이 나열 표지(·,콤마·" 등")면 제외·주체 문맥 1회면 유지(사전 불요·순수). 실스캔 = **69종목 1,267건 드롭(한화갤러리아 68/100 = 나열이 지배 모드 실증)**. 3층 필터(위치→상투어→나열) 완성. 잔여 경계 = 주체 문맥/계열사 부분매칭(기지·수용)·velocity 분포 재변동(cohort 경계 07-18).
**계열사 부분매칭 차단(이어서·owner 지시)**: _mention_indices 토큰 일치(좌확장 기각·suffix=조사 완전일치만 언급·사전 불요) — "카카오페이는"=비언급/"한화에서"=언급. 실스캔 = 카카오 kept 7/100·digest 키옥시아→**카카오 본체 기사(실적·목표주가)** 교정. **4층 필터(위치→상투어→나열→토큰) 완성**. 잔여 = 희귀 조사 위음성(관측 보정).
**상장사명 사전 모드(이어서·owner 지시)**: 위음성 재진단 — 희귀 조사보다 **서비스명 확장("카카오톡")이 큰 위음성**. 판정을 "조사냐"→"실존 타 상장사명이냐"로: KRX 섹터 분류 부산물(추가 콜 0·krx_sector 종목명 컬럼 추출)→provider 주입·미주입=조사 폴백. 실스캔 = 카카오 kept 7→10(회복 실증)·digest 본체 유지. **뉴스 필터 최종형 = 위치→상투어→나열→토큰→사전 5층**.
**비상장 자회사 처리(이어서·owner 지시)**: DART corpCode 전 법인명 사전(110,584개·일 캐시·비상장 포함 — 카카오 계열 25개 확보)을 상장사명과 합집합 주입. 판정 일관성 = "확장 토큰이 회사면 그 회사 기사"(자회사 중대 재료는 모회사 명시 언급으로 생존). 실스캔 = 캐시 생성·kept 안정. **뉴스 필터 최종형 6층**(위치→상투어→나열→토큰→상장사전→전법인사전). 관측 잔여 = 스포츠 '공시'(KBO 웨이버) 류 — desc_kw 로그 지속.
**KBO '공시' 위양성 재진단(이어서·owner "섹션 필터")**: 실측이 방법을 기각 — NAVER 검색 API 섹션 메타 無(코드 박제 probe)·originallink=언론사 원문이라 스포츠 도메인 경로 안 남음(URL 관측 118건 전수 일반 경제/언론·sports.naver 0건). KBO 기사는 극단 1건(desc-only 통과 목록서 부재)·잔여 표본 대부분 정당(HLB/로봇주/삼성전기 급등). **섹션 URL 필터 = 데이터 미지원·불요 판정**. NewsArticleRow.url 보존 인프라만 커밋(향후 유용·무해). 결론 = 6층 필터로 충분·미세 잔여는 로그 관측 지속.
**상황인지 컨텍스트 설계 확정(이어서·owner 지시)** = flow_V2/manage/plan_situational_context.md. 결정적 발견 = manage 애매 분기 6종이 전부 exit_forecast.lean 하나 소비 → sector bias 축 1개로 일괄 전파(regime/catalyst_bias 템플릿 재사용). 진입 = watcher chase-demote 약섹터 강등. quant 적대검증 2 필수결함 정정(①시장 전체 flow=regime 공선성→배제·상대 RS 만 ②min_axes 우회 금지=knife-edge 차단). 슬라이스 A(섹터 manage)→B(진입)→C(뉴스 velocity)→D(대시보드). prior-first·shadow 관측. **설계 확정·코드 0·구현 대기**.
**다음**: 슬라이스 A 구현(owner 착수 지시 시) · 월요일 = F-P probe·FHPUP02140000 장중 실시간·F-5 집행 재정의·촉매 태그 첫 실장중 관측(**필터 후 분포 기준**).
─────────────────────────────────────────
현재: **[2026-07-18 낮 — ★키 실사 정정→미장 API 5종 분석·Finnhub 클라이언트 + entry 제2벽시계 버그픽스 (커밋 2종 c660c2a·fcc6391·11630/0)]**
**키 실사 정정(owner 지적)**: "키 없어 신규 수집기 필요" = 오판 — 실상 **키 10종 전부 발급 완료·코드(클라이언트)만 부재**(원칙 E 위반 — 3개 env 파일만 보고 확대 단정. us_flow/research.md §9 에 2026-07-12 실측 기록이 이미 있었음). NAVER 는 코드+키 둘 다 있는데 **러너가 trade.env 단독 로드라 naver.env 를 못 읽던 배선 단절**. owner 결정 = 키를 trade.env 로 직접 이동(변수명 안내 완료: NAVER_CLIENT_ID/SECRET·DART_API_KEY·KRX_ID/PW). ⚠️ owner 스크린샷에 KRX_PW 등 노출 — 재발급 권고함.
**미장 API(`fcc6391`)**: 5종(POLYGON·FINNHUB·TIINGO·AV·TWELVE_DATA) investigate 3라운드 → `us_flow/data_apis.md`(무료 티어 지수 직접 = 사실상 전멸·ETF 우회 표준 / 뉴스 = Finnhub 압승 / 지표 시계열 = AV / 발표 캘린더 = 무료 부재 / 나중 실시간 = Massive$29~). **Finnhub 클라이언트 = us_trade 구축**(ETF 3종 1콜 pc+dp + market news·fail-soft·테스트 12종). 전일 지수 1순위 = KIS FHKST03030100(지수 직접). 국장 소비 배선 = 상황인지 컨텍스트 설계와 합류.
**entry 버그픽스(`c660c2a`)**: `_confirm_now = utc_now()` 가 주입 틱 now 무시(observe 는 `now or utc_now()` 인데 order 만) — 실행 시각이 점심 창에 들자 X-5 가 테스트 40건 breakout 을 QUEUE 강등하며 발견. now 를 order_tick→_tick_entry→_evaluate_and_submit_entry 관통 + 회귀 잠금 2종. safety PASS 4/4(VI hold 근사 불변·보수측만).
**컨텍스트 소비 원칙(owner)**: 섹터·자금·뉴스 = 고정 가중치 금지 — 애매한 결정 경계(손절 애매·스윙 전환·단타 연장)에서 상황 의존 참조. 대시보드 = 봇 사고과정 투영만(없는 사실 생성 절대 금지).
─────────────────────────────────────────
현재: **[2026-07-18 — ★대시보드 W0 완료: market_context 관통·"오늘의 판"·섹터 압축 (커밋 f219bc1·11616/0·브라우저 실렌더 확인)]**
**감사 최대 발견 해소**: 봇이 매일 산출하는 시장 서사(레짐·수급·breadth)를 표면 provenance 화이트리스트(3키)가 전부 드롭 → 대시보드가 "오늘의 판"을 못 그렸다. `_read_market_context` 화이트리스트 투영 + board(KOSPI/KOSDAQ) 관통.
**화면**: "오늘의 판"(보드별 레짐 카드 bull_panic/bear_elevated·결정적 한 줄 서사 "코스피 주도 위주·코스닥 보수·스탑 못 버티는 국면"·종합 DETERIORATING) + 섹터 압축(상위5/하위5·절대+RS 병기·"시장 −6.04% 급락일 RS 플러스 27/28 오독" 경고·28개 토글) + 미사용 라우트 6·죽은 패널 2 제거 + freshness 26h 정직화. 브라우저 실데이터 렌더 확인(콘솔 에러 0).
**검수**: code-reviewer MERGE-OK·MINOR 3 즉시 봉합(market_context _finite=손상 NaN 이 Starlette 500→전 패널 blank 차단·blank shape 통일·섹터 중복). cum 단위 외부 교차검증(언론 "11일 ~22조"=일평균 2조 ↔ cum20 -40.6조/20일·파서 버그 아님).
**⚠️ 러너 재시작 필요**: 실가동 봇(PID)의 surface_export 는 구버전 데몬이라 스냅샷을 구스키마로 덮음 — W0 프로덕션 반영은 봇 재기동 후.
**다음**: 대시보드 W1(KIS 실시간 섹터 FHPUP02140000·미장 FHKST03030100·후보 sector 스탬프·뉴스) = 월요일 probe 게이트. 신선도 F-5 집행 재정의·F-P probe 도 월요일.
─────────────────────────────────────────
현재: **[2026-07-17 밤 — ★A-트랙(게이트 없는 미배선) 완주: 러너 구조 트레일·lattice inversion·DART 호재 conviction 축 (커밋 5종·11541/0)]**
**A3+A4(`d63dcf2`)**: RUNNER 구조 트레일(live_swing_low 3항 max — 구 structure_lo는 entry-캡이라 러너 inert 실측·raise-only grok 교차 TRUE·버퍼 0.3ATR prior) + 관리 우선순위 inversion 수정(이익보호 EXIT가 스탑상향 TIGHTEN 선점·위험 감소 방향·P0~P5 선언 lattice). safety-auditor 통과.
**A2(`6e1e256`·`729acec`·`dd2d203`)**: DART 호재(자사주+30·공급계약+20·무상증자+10 — 기생산·기폴링인데 미소비였던 "최대 알파 갭")→catalyst_bias 배선. 양성 전용·min_axes≥2 우회 불가(호재 단독 불타기 불가)·EXIT 불생성·추가 API 콜 0·prior env 3노브. owner 비전 "추세 좋고 뉴스 좋고 눌릴 때 불타기" = 축≥2+문턱+catalyst 문턱 넘김으로 구현.
**잔여**: ladder_forecast_gate catalyst 미관통(설계 판단)·stop-fill 캡(라이브 attended)·buffer/prior 보정(평일 shadow)·눌림-재개 AddSpec(승자 표본 게이트)·P-1~P-5 owner.
─────────────────────────────────────────
현재: **[2026-07-17 저녁 — ★W7 polish까지 전부 마감: MINOR/latent 16건 해소·활성로그 프루닝 S2 근본수정 (커밋 5종·tree clean)]**
**polish 커밋**: `9078294`(enqueue 병합 재설계=coord_source 정직+raise-only 단일로직·plan_risk 전-leg 재계산·resolve_state_dir 12사이트)·`1ef2674`(2-lane 표시 보완)·`81aed64`(retention 활성 데몬 로그 구조 제외 — 'mtime 최신=활성' 가정 오류 근본수정)·원장 정산 2종. 발주 경로 diff 0(git 실측)·전체 **11482 passed/0 failed**·code-reviewer 합산 MERGE-OK. 봇 = 실전 조회 전용 건강 가동(18:54 로그 활성).
**owner 결정 대기**: 모의서버 복구 시 롤백 여부·월요일 신규 실전 앱키 주/시세 키 분리 + UPGRADE_CAMPAIGN §7 P-1~P-5.
**월요일 개장 = re-intake·rescue·워치 강등·2-lane·사건확증 발화의 첫 실전 관측 → prior 보정 사이클 시작.**
─────────────────────────────────────────
현재: **[2026-07-17 오후 — ★W7 운영 정상화 + 2-lane/re-intake 완주 (owner 주도·커밋 6종·tree clean)]**
**배경**: 캠페인 완주 직후 운영 조사에서 발견 — 시나리오 생성이 스캔 슬롯에만 묶임(re-intake 부재)·무효화→워치 강등 미배선·KIS 모의서버 종일 장애(09:04~ 서버측).
**해소(커밋)**: W7-1a re-intake(부팅+5분 주기·origin lane 축·`9f72d48`)·W7-2 무효화→워치 강등(`6658b55`)·W7-3 대시보드 2-lane(`c6c3d98`)·W7-1b 장중 stop 재산출 rescue+지표피드 prod 허용+rewrite_preentry 기하 버그픽스(`0b88666`). code-reviewer 4회 MERGE-OK·전체 pytest green·발주/risk/kill 무접촉.
**운영 전환(owner)**: 주 키 = **실전 조회 전용**(ENABLE_TRADING=false·주문 4중 방어 잠김) — 모의서버 의존 제거. 봇 실가동 검증(관찰 패스 0실패·re-intake 41/9·prod 잔고 정상).
**다음**: 월요일 장 = rescue/re-intake/워치 강등 첫 실데이터 관측 → prior 보정 · W7 polish 슬라이스(MINOR 10·로그 프루닝 S2) · 신규 실전 앱키로 주/시세 키 분리(owner) · UPGRADE_CAMPAIGN §7 P-1~P-5 owner 확인.
─────────────────────────────────────────
현재: **[2026-07-17 (loop·fable 캠페인) — ★★UPGRADE_CAMPAIGN 완주: 완료 게이트 5종 ✅ (iter-52·총 40+커밋)]**
**SSOT = flow_V2/UPGRADE_CAMPAIGN.md §2 완료 선언.** findings 15건 = 14 해소 + A-2 축소만 평일 실측 게이트(계측 배선 완료). qa 최종 검증 PASS: **11386 passed/0 failed·ruff 0·import 10/10·boot guard 60/60·안전 불변식 diff 0**.
**핵심 변화**: 발화=사건확증 기반(S-1 강등 브리지·리테스트 래치 승격), leg2 SetupValidityGate(S-2), TP situation 분기 8종(S-3), enter2/leg2 단일 SSOT, 접근성격 돌파/유지 라우팅, deny 원장(검열 방지), 분봉 확정봉 사건 어휘, 대시보드 트레이더 화면(W6-S1~5: R/MFE/MAE·도면·퍼널·cohort·SL 발산 감시). order-path 2건 = grok-4.5+codex 교차(owner 캠페인 한정 재승인).
**다음(owner)**: ①§7 승인 대기 P-1~P-5(EOD 승자·arm_r 확인·M-harness 처분·at-touch·leg2-우위 분배) ②평일 shadow 가동 → prior 보정 항목 일괄(각 plan.md 등재) ③라이브 점화 전 Grok 교차(attended 체크리스트).
─────────────────────────────────────────
현재: **[2026-07-17 (loop·fable 캠페인) — ★UPGRADE_CAMPAIGN: 완성 캠페인 iter-39 — findings 15중 14 해소·전 스위트 green]**
**SSOT = flow_V2/UPGRADE_CAMPAIGN.md** (10분 크론·fable=지휘만·opus/sonnet 구현·grok+codex 교차[owner 재승인 캠페인 한정]).
**해소(커밋)**: S-1 발화 사건확증 재배선(84bd227·3채널)·S-2 leg2 ValidityGate(41492f2·3채널)·S-3 TP situation 분기(ab74a49)·A-1 enter2 단일 resolver(608bb1a)·A-4 종가 하방 무효화(d56f1c1)·A-5 min-floor style 완결(2319a6b+3140eb0)·A-6 접근성격 라우팅(dc60621)·B-1~B-5 전부·W5-I1 baseline 14건 수복(8f68fec·"KIS 404 플래키"=오진 정정)·W5-I2 scan_runner 분리(396596c)·W5-L1/L1b situation·regime 귀속(d587f42·a9583c6)·W6-S1~S3 대시보드 판독 정직화+도면(8bc821c·0852332).
**진행 중**: W1-C6(A-3 분봉 사건 어휘·auditor 검수 예정)·W6-S4(퍼널 패널). **잔여**: W5-L2(deny 원장)·W5-E1(rename)·W6-S5·종합 검증(G-E).
**owner 확인 대기(§7)**: P-1 EOD 승자 EXIT_OR_REDUCE·P-2 arm_r 0.35 사후 확인·P-3 M-harness 처분·P-4 at-touch 게이트(정보)·P-5 계획 사다리 leg2-우위 분배.
**검증**: 매 슬라이스 전체 pytest green(현재 11306 passed/0 failed)·ruff clean·원자 커밋. verdict = 슬라이스별 표기(order-path 2건 = cross-model grok-4.5/codex).
─────────────────────────────────────────
현재: **[2026-07-15 — ★C1c RETEST = 매매 루프 기본 ON (env true 강요 폐기)]**
**owner 정정**: flag default OFF·"env에 true 넣어야 동작" 금지 — EntryBand 동형으로 **시스템 기본 경로**.
**구현**: observe+order `advance` → `advance_retest` default **True** · `RETEST_LATCH_ENABLED` default True(opt-out only) · order_loop 파리티 배선 · wait_ctx 항상 주입(day_low). 발주 권위는 기존 fire_gate 불변(큐 상태만 전진).
**검증**: C1c TDD default-ON · ruff. verdict=self-reviewed, no cross-model.
**다음**: 평일 가동 표본(C1c-2) · 봇 켜면 래치 바로 동작(env 조작 불요).
─────────────────────────────────────────
현재: **[2026-07-15 (loop·opus 세션8) — ★자율루프 재진입 · S1 F2②·M-harness·C1c foundation(1a/1b-i)]**
(상세 git 이력 · 아래 세션7 블록 참고)
─────────────────────────────────────────
현재: **[2026-07-14 (loop·opus 세션7) — ★S-phase 스탑 뼈대 착수: S-U1 진입TF swing-low producer 완료 (owner 로드맵 "지금 당장 S1/S4/E2 → … → L+Grok")]**
**자율 루프 신 로드맵(owner PLAN.md §8)**: Phase S→E→M→A→P→L. SSOT=flow_V2/PLAN.md·FLOW_MAP.md. 상세=git 이력.
**★iter11-20·18 커밋·safety-audit 3회 No-S0·10531 passed. ⚠️owner 검수(2026-07-14): iter18 정지=성급·과대표현 정정.**
- **하드 배선(코드로 닫힘)**: S1 스탑TF(S-U1 `4775db5`·S-U2/U3 `6f19150`·단타×daily-scale intraday_swing_low 우선·F1 shadow structure_lo 가드·**범위=단타 일부·스윙/이벤트 일봉 유지**)·S4 관측(`1fb4404`[정정·구 1aa6f82=amend前 stale]·intake_summary·B1)·E2(`8f0f788`·do_not_chase→QUEUE·G8)·S5(`c1cc829`·SCREENER entry_strategy 언더레이 정합·G5·⚠️pullback 사이징 zone→ATR 전환 shadow 검증 잔여).
- **문서/부분**: S2(`e1d1a94`·matrix 필드 provenance-only=**의도적 미소비 재라벨**·G2/G3 기능해소 아님)·G1=**부분**(단타 경로만·표시↔실행 F2 잔여). A-scout(`16e152d`·prior-first·효과 미측정). **∴ "10갭 중 5해소"=과장. 실상 하드2(G5·G8)+부분1(G1)+문서2(G2·G3).**
- **★M-book 착수(`fede0b3`·정지 정정)**: 실 원장(n=7 closed) 산출 — mean_gross_R=**-0.041**·win 2/7·**TIME_STOP 5/7·TP히트 0·pyramid 0**·S04_breakout -0.47R → iter8 "진입/스탑 병목·승자 목표 미도달" **실데이터 확증**. exit_reason_distribution 재사용 배선.
**게이트 정직 재분류(owner 검수)**: **지금 가능(오프라인)**=M-book✅한·F2 하네스(resim→resolve_stop_source_level·ATR 일봉 재계산)·S3 producer 뼈대·ATR stamp·PLAN 갱신. **진짜 게이트**=역사 분봉 activation 완전재현(KIS 당일only)·Phase P 발화표면 통계(표본=시간)·라이브 점화(owner)·A-scout 임계 튜닝(측정前=과적합).
**★재개 실행(owner 검수 후·정지 성급 입증)**: **M-book**(`fede0b3`·실 원장 −0.041R·TIME_STOP 5/7 진단) + **F2+ATR stamp**(`60d34ec`·extract_stop_map 이 실행 stop[resolve_stop_source_level·intraday 우선] 재현·CandidateItem.atr_at_scan 영속·+6 TDD) 완료 = **"게이트라 못함" 2건을 코드로 반증**. 10534 passed.
**★owner 검수1(정지 성급·과대표현) 반증 — 5 offline-doable 실구현**: M-book(`fede0b3`)·F2+ATR stamp(`60d34ec`)·S3 producer(`b932b28`)·M-excursions(`56e3f22`·`003bcbd`·Position low_water→shadow MFE/MAE=M-book 3축 완결). safety-audit No-S0.
**★★owner 검수2(핵심 정정): measure-first 재발 금지.** 내가 "표본 후 배선"·"발화 표면 있을 때만"(=대표님 지시 아님·내 오귀속)로 관리/알파 동적화를 measure-first 게이트로 묶은 게 [[feedback-kill-measure-first]] 위반. **정답=이론/논문/상식 prior 로 지금 배선→shadow 돌리며 보정.** 표본은 검증용이지 배선용 아님. 확인: 내 전 변경은 shadow(observe_loop)에 이미 적용(라이브 점화=실자본만 별개). pykrx 일봉만이나 역사재현(M-harness) 자체가 measure-first 목발=불요.
**★관리 동적화 착수(prior-first) — #1 불타기 conviction 게이트(`3ce3ca9`)**: 완성된 conviction 엔진(exit_forecast·dead code)을 승자 레버로 배선 — 신고가·MFE 후 다축 conviction(ADD lean)일 때만 추가(EXIT lean=2571 prior 존중 미사용). env PYRAMID_CONVICTION_GATED 기본 ON·shadow 보정. safety-auditor No-S0/S1 demote-only·불변식 assertion 추가. 24 테스트 마이그레이션·10548 passed.
**다음(계속·prior-first)**: 관리 21결정 나머지 동적화를 prior 로 배선(동적 트레일 conviction·2차진입 계획 물타기·동적 TP 등)·add_thr env 노출. red line(raise-only/1R/anti-martingale) 제약 유지. 봇 평일 가동 시 shadow 가 발화 데이터 산출→보정. verdict=self-reviewed, no cross-model.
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
