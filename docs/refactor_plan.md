# V3 아키텍처 리팩토링 로드맵 (2026-06-14 착수, /loop)

> **SUPERSEDED / 완료된 구 캠페인 보존본.** 삭제된 `engine/`, `v3_trader/`, `v3_discord/` 구조를
> 대상으로 한 실행 로드맵이다. 현재 작업 큐가 아니며, 현행 계획은 [`PHASES.md`](../PHASES.md)와
> [`flow_V2/PLAN.md`](../flow_V2/PLAN.md)를 따른다.
>
> 대표님 지시: 업그레이드 시 신규 env-gated 시스템을 만들지 말고 **기존 알고리즘을 수정**.
> god-file을 함수화·분리하고, 잔재는 삭제/외부백업해 **항시 최신만** 남긴다. 폴더는 프로세스 내
> 단계별로 정리. 토글은 게이트/진입엔진에만. **본 문서 = 실행 로드맵(슬라이스 체크리스트)**.

## 확정 결정 (대표님 승인 2026-06-14)
- **폴더 타깃 = 프로세스 내 단계폴더 (D안)**: 방화벽(v3_discord↔v3_trader) 유지 + trader=진입전/중/후
  (preentry/inentry/postentry), scanner=펀넬(gates/signals/context/scoring/pipeline/measurement).
- **백업 = repo 밖 외부 폴더** `/Users/ljm/STOCKBOT_V3_archive/` (삭제/잔재 이동처).

## 정찰 핵심 사실 (원칙 A, 실측)
- **per-engine 토글(#3)은 이미 완성**: `engine_registry.py`가 48엔진을 `SCAN_DISABLED_ENGINES`로 개별
  on/off(off=vote/playbook 미생성=매매 불참). 차트패턴 엔진들도 이미 개별 파일(specialists/).
- **dead 파일 0개**: 모든 모듈이 참조됨(import 그래프 검증). "잔재"=고아파일이 아니라 **god-file 내부
  혼재 + 파일 내 dead/중복 코드**(분할 과정에서 제거).
- **env 중앙화**: scattered getenv 거의 없음(config dataclass `from_settings`). 대부분 합법(고정수치·키·
  엔진토글). **위반 후보 = `STALE_PROTECTION_ENABLED`·`OLLAMA_ENABLED`**(시스템 통째 on/off → #4 위반).
- **진짜 남은 일 = god-file 분할(#2) + 폴더 재배치(#2) + env 시스템토글 2개 제거(#4)**.

## God-file 목록 (라인수·위험도)
| 파일 | 줄 | 위험 | 비고 |
|---|---|---|---|
| `v3_trader/runtime/order_loop.py` | 3805 | 🔴 최고 | 라이브 주문경로 — **맨 마지막·attended+Codex** |
| `v3_trader/runtime/observe_loop.py` | 1374 | 🟡 | trader runtime |
| `scanner/reject_tracker/backtest_overfitting_runner.py` | 1357 | 🟢 | 측정(trade-inert) |
| `v3_discord/scan_runner.py` | 1254 | 🟢 | 스캐너 오케스트레이션 |
| `scanner/reject_tracker/improvement_loop.py` | 1001 | 🟢 | 측정 |
| `scanner/specialists/adapters.py` | 936 | 🟢 | specialist 어댑터 |
| ~~`scanner/signal_enrichment.py`~~ | ~~934~~ | ✅ | **분할 완료(slice 1)** → 패키지 |
| `scanner/scan_orchestrator.py` | 708 | 🟢 | 스캐너 오케스트레이션 |

## 슬라이스 시퀀스 (안전순 — 각 슬라이스 pytest 그린 + ruff + order-path는 Codex)
1. ✅ **[완료]** `signal_enrichment.py` → `signal_enrichment/` 패키지(flow/momentum/intraday/fundamentals/
   news/breadth). 모듈→패키지(공개 API `__init__` 재노출=소비처 무변경). AST byte-identical 분할.
2. ✅ 스캐너 god-file 분할: `specialists/adapters`(slice 2) · `scan_runner`(1254→983, provider builder
   13종+_WindowedDisclosure → `scanner/live_providers.py` 338줄 추출, 외부 churn 0·import-back 14) ·
   `scan_orchestrator`=**판단 skip**(핵심이 단일 거대함수 run_scan 370줄 = "여러 모듈 혼재" 아님,
   억지 분할 금지). ⚠️AST 추출이 slice1 signal_enrichment·live_providers 데코레이터 드롭 → 복원(아래 교훈).
3. ⬜ 측정 god-file 분할: backtest_overfitting_runner · improvement_loop (trade-inert).
4. ⬜ env 정책 정리(#4): STALE_PROTECTION/OLLAMA 시스템토글 고정화 (order-path adjacent=Codex /codex-safety).
5. 🔄 스캐너 역할별 그룹화 (대표님 정제 2026-06-14: "signal/gate 엔진 전용 파일"=full 펀넬 reorg보다
   간단·안전). 엔진은 이미 대부분 그룹화(specialists/·adapters/·signal_enrichment/·engine_registry 카탈로그).
   남은 평면 65파일을 관심사별 점진 그룹화(한 그룹=한 슬라이스):
   - ✅ **gates/ 완료(2026-06-14)**: data_quality_gate·stock_status·universe_filter·cheap_scout_runner
     (펀넬 필터링 단계, 소비처 ~6, git mv·3819 passed).
   - ✅ **datasources/ 완료(2026-06-14)**: kis_*(8)·krx_*(10)·naver_news·dart_client = 20 provider/fetcher
     → scanner/datasources/ (엔진/데이터배관 분리). signal 수식(broker_flow·news_velocity·dart_disclosure
     등)은 scanner/ 잔류(provider만 이동). 46 consumer 치환·seam-safe(문자열-patch 0)·scanner 평면 65→41.
   - ✅ **pipeline/ 완료(2026-06-14)**: engine_router·specialist_runner·candidate_type_classifier·
     family_score_aggregator·candidate_ranker·candidate_writer·scan_orchestrator(펀넬 처리단계 7) →
     scanner/pipeline/. ⚠️engine_registry(토글 SSOT)·scan_profile·activation_policy·historical_replay는
     config/policy라 scanner/ **잔류**(대표님 지침). scanner 평면 41→34. seam-safe.
   - ⏸️ **signals/ 보류(2026-06-14 결정)**: 신호수식 flat 그룹화는 대표님 Ultimate Equity 비전(IN-0005,
     레이어 기반 거시→지수→섹터→테마→종목)과 충돌소지(sector_rs[섹터레이어]+connors_rsi[종목신호]가 한
     폴더로 섞임). 미래 레이어-재배치와 어긋날 수 있어 무리한 그룹화 보류. **스캐너 청소는 정착점 도달**
     (6 서브패키지·평면 65→34·god-file 전부 분할 = "검수/관리 편함" 달성).
   - ✅ **module_map.md 갱신(2026-06-14)**: 32 경로 치환(gates/datasources/pipeline)+패키지 2전환+재구성
     헤더 노트(외부 interface·스캐너 서브패키지·intake·signals 보류).

## 다음 고가치 (비전 IN-0005, 대표님 지시 대기 — 원칙 G 큰 트랙=attended)
- **Sector/Theme/수급 forward edge 측정** = 코인봇과 차별화 핵심. 토대 존재(sector_rs·breadth·수급·
  theme_cluster·RG-M1). measurement substrate(family={} cohort 축)로 시작 — 자율 시작 금지, 대표님 명시 지시 시.
6. ⬜ 트레이더 진입전/중/후 폴더 재배치: preentry/inentry/postentry (순수 이동+import).
7. ⬜ 🔴 `order_loop.py` 분할(entry-submit/exit-manage/fills-reconcile/tick) — **attended + Codex /codex-safety**.

## 신규 워크스트림 (2026-06-14 대표님 추가 — 설계 workflow 진행 중)
대표님 추가 지시 3건. `reorg-design` Workflow(understand→design→review 9에이전트)로 exhaustive 설계 중,
완료 시 아래를 구체 슬라이스로 확정·집행.
- **N1. 외부시스템 관리 폴더** (방화벽상 프로세스별 분리·no-shim 전 importer 갱신):
  - ✅ **N1-b 완료(2026-06-14)**: `v3_discord/{bot,formatters,llm}` → `v3_discord/interface/{bot,formatters,llm}`
    (atomic git mv·rename 추적·9 importer 치환[외부+내부 self-import+llm __init__]·monkeypatch seam 무손상=
    경로이동이라 alias 유지). 방화벽 가드(test_process_boundary) 통과·3804 passed.
  - ✅ **N1-a 완료(2026-06-14)**: `v3_trader/telegram` → `v3_trader/interface/telegram` (git mv·7 importer
    치환·ruff import 재정렬). order_loop.py:172 import+:3285 docstring 터치 → **/codex-safety 통과**(4항목
    TRUE: 기능 변경 0·방화벽 불변·import 무결성·알림 비차단 보호SELL 무영향). 3804 passed. ⬜ N1-c(대시보드
    reader 그룹화)=드롭(과설계).
- **N2. aibrain 인테이크/분류 시스템 ✅완료(2026-06-14)**: `aibrain/intake/`(IN-*.md frontmatter[필수 5종]·
  자동 `INDEX.md`·`_schema.md` SSOT+vocab·`README.md` 승격규칙) + `scripts/aibrain/intake_index.py`
  (--generate/--check, frontmatter 파서 **독립복제**[validate_state 미import]·INDEX 그룹핑 임계 10·terminal
  접힘) + github 연구 worked example IN-0001~4. engine 무접촉(manifest 핀 제외)·backlog/ideas 역할분담·
  measurement_gate는 승격 시 backlog trial 이관. 12 테스트·aibrain 게이트 무손상.
- **N3. PHASES 3분할 ✅완료(2026-06-14)**: `PHASES.md`(at-a-glance 51줄)·`docs/phases_detail.md`(상세 211줄·
  verbatim)·`docs/phases_archive.md`(완료). [x]/[~]/[ ] 3상태 카운트([~]≠done). 포인터 4곳 갱신(CLAUDE·
  workflow·AUTHORITY·archive). drift/sync/validate/manifest 통과. STATUS.md 커서 불변.

## 원칙 (불변)
- 분할은 **동작 보존**(byte-identical 바디). 측정-후-가중(원칙 G)·프로세스 방화벽·order-path 게이트 불변.
- 잔재는 슬라이스마다 즉시 제거/백업(누적 금지). 신규 env-gated 시스템 생성 금지(기존 수정만).

## AST 추출 교훈 (scan_runner 분할 디버그 — slice1 잠복버그 적발)
- **`ast.get_source_segment(text, node)`는 데코레이터를 제외**한다(node.lineno=def/class 라인, 데코레이터는
  그 위). → 데코레이터 있는 def/class를 이 방식으로 추출하면 `@dataclass`·`@runtime_checkable` 등이 **silent
  드롭**. signal_enrichment(slice1)의 Provider Protocol 15종 `@runtime_checkable`가 전부 누락됐었음(isinstance
  미사용이라 테스트 미적발=잠복). live_providers `_WindowedDisclosure` `@dataclass`도 드롭(이건 즉시 TypeError).
- **수정/예방**: AST 추출 시 데코레이터 포함하려면 `lines[start-1:end]` 슬라이스(start=decorator_list[0].lineno).
  추출 후 **데코레이터 수 검증**(원본 `@` 카운트 == 결과 카운트) 필수. 회귀 가드=Protocol runtime_checkable
  isinstance 테스트 추가(test_signal_enrichment). ruff가 미사용 import(runtime_checkable)까지 프루닝해 이중 누락.

## 폴더 이동(git mv) 교훈 (N1-b·gates 디버그)
- **`from 패키지 import 서브모듈` 스타일 누락(pipeline 디버그)**: 모듈 X를 P→P.sub로 이동 시 dotted-path
  `P.X` 치환만으론 부족. `from v3_discord.scanner import engine_router`(패키지가 서브모듈을 이름으로 import)는
  `P.X` 부분문자열이 없어 치환·stale-check 둘 다 놓침 → pytest **collection error**(import 실패로 수집 중단).
  → 이동 후 반드시 `from <P> import <X>`도 `from <P.sub> import <X>`로 치환 + stale-check에 두 패턴 모두 포함.
- **zsh는 unquoted `$VAR` 워드분할 안 함**(bash와 다름) → `for f in $FILES; do git mv ...`가 zsh에선 전체를
  한 단어로 → git mv 실패. 명시적 파일명 나열 또는 `${=VAR}`(zsh) 사용. (gates 이동서 적발: 파일 미이동인데
  import만 갱신돼 broken — 명시 git mv로 교정. 항상 이동 후 import 스모크 + git status R 확인.)
- **BSD(macOS) sed는 `\b` 미지원** → import 치환은 `sed`(특히 word-boundary) 대신 **Python str.replace**로.
  `v3_discord.bot`→`v3_discord.interface.bot`는 부분매치 없어 idempotent 안전.
- **`git add <이동돼-없는-옛경로>`는 전체 git add를 abort** → 수정분 미스테이징·rename만 커밋(working tree만
  통과·커밋된 실제 깨짐=사고패턴). git mv 후 staging은 **존재하는 경로만**(`git add v3_discord/interface ...`),
  옛 경로는 git mv가 이미 rename으로 스테이징. 커밋 후 `git show HEAD:<new>` 로 stale import 0 확인.
- **monkeypatch seam**: 폴더 *이동*은 module→package *분할*과 달리 패치 대상 이름이 모듈과 함께 이동 →
  alias(`import ... as mod`) 경로만 갱신하면 setattr 타깃 유효(adapters 분할처럼 재지정 불필요).

## 분할 교훈 (slice 2 디버그)
- **모듈→패키지 분할 전 monkeypatch seam 확인 필수**: 모듈-레벨 import를 `monkeypatch.setattr(<module>,
  "name", ...)`로 패치하는 테스트는, 그 name이 서브모듈로 이동하면 패치 대상이 깨진다(adapters의 detector
  22 테스트 실패→사용처 서브모듈로 재지정해 해결). **분할 착수 전 `grep "setattr(<module>" tests/` + 다중행
  `setattr(\n  <module>,` 형태**도 확인. 프로덕션 소비처는 `__init__` 재노출로 무변경이나 테스트 패치 seam은
  사용처를 따라간다.
