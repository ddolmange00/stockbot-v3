# T5.1 계획 문서 판정표 (2026-10-18, T5 = stockbot-v3-82, 읽기 전용 판독)

> 기준 = `plan/FINAL-FORM.md`(8a9ab8c50) · 본 트리 HEAD 572993935 · 통합 머리 6a14831de. **옮기거나 지운 것 없음** — 아래 '제안'은 리드 승인 뒤 집행한다.
> 근거 열: 마지막 갱신 = `git log -1 --format=%cs -- <파일>`. 링크 = `git grep -l -F <저장소 경로>` 파일 수(전체 / 그중 코드·설정 = `*.py *.rs *.ts *.svelte *.ps1 *.json *.toml *.cmd *.sh`, `docs/` 제외). 코드 쪽 링크는 거의 전부 **주석·docstring 의 근거 표기**다(실행 경로가 파일을 읽는 것은 아래 §1의 셋뿐).

## 0. 결론 (한 줄씩)

- **이동(`docs/archive/`)은 사실상 handoff-20261014 의 6개 노트만 안전하다.** plan/ 의 주제 문서와 IMP-* 는 코드 주석 수백 곳과 시험 1개(`tests/unit/test_impl_guide_contract.py`)가 경로로 묶여 있어, 옮기면 링크 깨짐 0 이라는 T5.1 인수 기준을 못 맞춘다 → **그 자리에 두고 머리에 보관 표지**를 다는 것을 제안한다.
- 구식 판정의 공통 원인: PLAN.md §1·§3·§7 과 plan/STR·DAT·MEA·OPS·LIVE·S8 은 09월~10-11 의 PLATFORM-100 사다리 틀(`[100]/[R]/[L]/[H]` 레인, IN-0013)로 쓰였고, 10-13 TRADING-PIPELINE → 10-18 FINAL-FORM 이 실행 순서를 대체했다. 다만 **절 단위로는 아직 쓰이는 정본**(UI 계약 §14–§24, DAT 원천 항목, LIVE 게이트)이 섞여 있다.

## 1. 실행 경로가 읽는 것 (옮기면 깨짐)

| 읽는 곳 | 무엇을 | 영향 |
|---|---|---|
| `tests/unit/test_impl_guide_contract.py` | `plan/impl/` 의 README·IMP-CODE-RULES·IMP-10…IMP-95 11개가 **그 경로에 있고** 표지 문자열(`Acceptance`·`PLATFORM-100` 등)을 가질 것 · `PLAN.md` 에 `plan/impl/README.md` 문자열 · `plan/S8.md` 에 `IMP-10-CONTRACT`·`IMP-95-100-RELEASE` · README 에 `SPEC_CONFLICT` · plan/impl/*.md 에 `TODO_IMPLEMENT_ME` 등 금지 | IMP-*·README·S8 이동 = 시험 실패. PLAN.md 에서 README 링크를 지워도 실패. 보관 표지는 표지 문자열만 지키면 무해 |
| `scripts/aibrain/sync_claude_cursor.py --check` | `PLAN.md` 의 `## 1. 슬라이스 순서` 절과 그 표의 `**완료 …**` 마지막 행 ↔ STATUS '현재:' | §1 제목·표를 바꾸거나 지우면 --check 판정이 바뀜(절이 없으면 None). 바꿀 거면 스크립트·`tests/unit/test_sync_claude_cursor.py` 를 같이 |
| 커맨더센터 레지스트리 `C:\Users\ddolm\orca\control\registry\projects.json` stockbot-v3 `docs` | md 패널 = README·ARCHITECTURE·STRATEGY·DEVELOPMENT·**PLAN.md**·CHANGELOG + `stockbot/surface/dashboard/templates/stockbotplan.html` | `stockbotplan.html` 은 **10-04 db8a9920c 에서 이미 삭제** → 레지스트리 docs 첫 줄이 없는 파일을 가리킴(이미 깨진 링크, 리드 판단 — git 밖 파일). `plan/*.md` 는 패널에 없음 |
| 대시보드 `/plan` (web-rs `reads.rs` plan_route) | 레지스트리의 `plan` 키가 가리키는 **HTML** 과 `<stem>-<장>.html` 자매 장만 | stockbot-v3 항목엔 `plan` 키가 없음 → `/plan` 버튼 자체가 안 뜸. **PLAN.md 머리의 "계획 페이지(/plan)는 루트 + plan/*.md 를 함께 읽는다" 문장은 지금 사실이 아님**(옛 plan_reader, 10-11 시험 소멸). plan/*.md 를 옮겨도 대시보드 영향 0 |
| `scripts/aibrain/validate_state.py` | `aibrain/state/STATUS.md`·backlog 만(PLAN·plan/ 읽지 않음) | 영향 0 |
| 메모리(`~/.claude/projects/…/memory/handoff-reset-20261014.md` 등 5개) | handoff-20261014·plan/impl 경로를 글로 인용 | 실행 영향 0, 이동하면 회상 링크만 낡음 |

## 2. 판정표

판정: **현행** = FINAL-FORM 아래에서 그대로 정본 · **부분** = 일부 절만 아직 쓰임 · **구식** = 대체됨(참조·근거로만).

### PLAN.md (99줄, 10-18 갱신, 링크 192 — 대부분 `PLAN.md` 일반 언급)

| 절 | 판정 | 근거 | 제안 |
|---|---|---|---|
| 머리 | 부분 | 첫 줄이 이미 FINAL-FORM 을 가리킴(10-18). 그러나 "/plan 이 루트 + plan/*.md 를 읽는다"는 문장은 사실 아님(§1). 종결 규칙 IN-0013(PLATFORM-100 green 하나뿐)은 FINAL-FORM §5 G0–G4 와 다른 틀 | 머리의 /plan 문장 삭제, IN-0013 종결 규칙은 "옛 틀, FINAL-FORM §5 가 우선" 표지 |
| §0 큰 그림 | 구식 | 09-15·09-19 그림. FINAL-FORM §0 목표·원칙이 대체 | 보관 표지 |
| §1 슬라이스 | 구식(단, 기계가 읽음) | S1~S3 완료, S8·S7·S4·S6·S5 의 진행 서술은 10-0x 기준. 실행 순서는 FINAL-FORM §4–§5 | **그대로 둠**(sync_claude_cursor 가 읽음) + "역사 표, 진행은 FINAL-FORM" 한 줄 |
| §2 주제별 표 | 부분 | plan/*.md 색인 기능은 유효, 레인 집계 수치는 낡음 | 색인으로 유지, 집계 열 삭제 또는 표지 |
| §3 검수 반영 순서(10-01) | 구식 | 10-01 순서, ACC(STR-23)는 10-06 정민님 결정으로 폐지 | 보관 표지 |
| §7 OWN | 구식 | "현재 전략 결정 = STR-23 ACC"는 10-06 폐지로 무효. 현재 결정 대기는 STATUS '결정 대기' + owner-decisions 맨 위 | §7 을 "결정 대기 = STATUS·owner-decisions" 한 줄로 바꿈 |

### plan/ 주제 문서

| 문서 | 줄 · 갱신 · 열린 항목 | 링크(전체/코드) | 판정 | 근거 | 제안 |
|---|---|---|---|---|---|
| `plan/STR.md` | 223 · 10-11 · 19 열림 | 25 / 5 | **구식** | STR-1~30 = PLATFORM-100 틀. 매매 의미는 STR-31/32·TRADING-PIPELINE·FINAL-FORM T1 이 대체. STR-23 ACC 는 10-06 폐지, STR-20 본절 0.75R 폴백 등은 T1.6(지지 확인 본절)과 충돌, STR-26 공시 청산은 T1.5 가 새 규칙 | 그 자리 보관 표지("FINAL-FORM T1 + STR-31/32 가 대체, 항목 ID 는 코드 주석 근거로만"). 코드 링크 5 라 이동도 가능하나 이동 시 주석 5곳 수정 필요 |
| `plan/DAT.md` | 545 · 10-08 · 23 열림 | 136 / 94 | **부분** | Python provider·job docstring 94곳이 DAT-13·17·22·24 를 근거로 인용(현행 수집기 설명). 열린 항목의 '할 일' 순서는 FINAL-FORM T4 가 대체 | 그대로 + 머리 표지("항목 정의는 원천 계약 근거, 실행 순서는 FINAL-FORM T4") |
| `plan/MEA.md` | 197 · 10-08 · 17 열림 | 48 / 27 | **부분→구식** | 측정 축(MEA-12 지표 검산·MEA-15 승격 거버넌스)은 개념만 유효. 10-12 정민님 "백테스트 = 선정력만" 이후 측정 방향 바뀜. FINAL-FORM 에 MEA 단위 없음 | 그대로 + 보관 표지 |
| `plan/OPS.md` | 367 · 10-03 · 18 열림 | 112 / 35 | **부분** | `[H]` 11개는 구 Python 경로 수리(10-04 Python 데스크 퇴역 등으로 대부분 소멸). OPS-15 SLA·OPS-17 운영 완성·OPS-18~20(검증 진입점·ReleaseBundle·DR)은 설치 래퍼·게이트로 일부 실재. ⚠ 본 트리에 **미커밋 수정(M)이 있음** — 다른 세션 것, 손대지 않음(원장 SB-29 가 이 파일 OPS-15 줄 수정 대기) | 그대로. `[H]` 절만 보관 표지. 미커밋 수정 주인 확인은 리드 |
| `plan/LIVE.md` | 52 · 10-11 · 13 열림 | 85 / 50 | **현행(게이트)** | `AGENTS.md` §2 가 "Live 승격은 PLAN.md·plan/LIVE.md 의 제품 게이트"라고 **이름으로** 인용 → 정본 지위. LIVE-13 모의 venue 는 T2 와 겹침 | 그대로. 옮기면 AGENTS.md 계약 수정 필요(지침 변경 = 정민님 요청만) |
| `plan/S8.md` | 342 · 10-03 | 136 / 58 | **부분(시험이 읽음)** | A~H 이관 단계 설계 원문. 단계 상태 표는 10-03 기준. 코드 주석 58곳이 §C~§H 를 근거로 인용. 시험이 IMP-10/IMP-95 문자열 요구 | 그대로 + 머리 표지("단계 상태는 10-03 기준, 진행은 FINAL-FORM") |
| `plan/UI.md` | 2301 · 10-12 | 213 / 192 | **현행** | §14–§24 조회 모델 계약을 `ui/desk`·`stock-surface` 192 파일이 근거로 인용. FINAL-FORM §8 도 현행으로 둠(T3.0 이 위에 얹음). §1 실측·§13 순서는 09-23 기준 | 그대로. T3.0(DESK-1018.md)이 대체하는 절이 생기면 그 절에만 표지 |

### plan/impl/

| 문서 | 줄 · 갱신 | 링크(전체/코드) | 판정 | 근거 | 제안 |
|---|---|---|---|---|---|
| `README.md` | 113 · 10-04 | 8 / 3(정확 경로) | **부분(시험이 읽음)** | PLATFORM-100 구현 가이드 색인 + 권위 순서. 권위 순서 "STRATEGY > ARCH > PLAN > plan/* > impl"는 TRADING-PIPELINE 머리의 "10-12~13 결정이 STRATEGY 본문보다 우선"과 어긋남 | 그대로(시험). 권위 순서 줄에 "10-18~ FINAL-FORM·owner-decisions 최신 결정 우선" 한 줄 |
| `IMP-10`~`IMP-95`(10개) + `IMP-CODE-RULES` | 09-21~10-11 | IMP- 접두 172 / 141 | **부분(시험이 읽음)** | 구현 모양(불변식·트랜잭션·금지 패턴)은 Rust crate 주석이 근거로 인용 — 계약으로 살아 있음. Acceptance·순서는 PLATFORM-100 틀 | 그대로. 보관 표지 대신 README 한 곳에 "Acceptance 절은 옛 틀" 표지 |
| `IMP-TASK-TEMPLATE.md` | 148 · 09-21 | 0 / 0 | **구식** | 링크 0, 시험 REQUIRED 목록에 없음(단 glob 금지 토큰 검사 대상일 뿐) | `docs/archive/plan-impl/` 이동 가능(유일하게 깨끗한 이동 후보) |
| `STAGE-BOUNDARIES.md` | 215 · 10-15 | 2 / 0 | **현행** | FINAL-FORM §8 현행. §7 의도된 차이·§9 실거래·수동 주문. 머리의 "판단 층 = …(wk/de-codemap)" 경로는 T5.2(f41f8168c)로 본 트리에 들어옴 → "(wk/de-codemap)" 꼬리표만 낡음 | 그대로. 꼬리표 정정은 리드 소유 문서라 제안만 |
| `STR-31-setups.md` | 162 · 10-12 | 65 / 52 | **현행(T1.10 갱신 대상)** | 셋업 동결 계약 v1.14. 10-18 결정(새 셋업·사다리·본절)으로 T1.10 이 갱신 | 그대로 |
| `STR-32-playbooks.md` | 236 · 10-13 | 7 / 3 | **현행(T1.10 갱신 대상)** | "보유 시간·고정 익절 없음(10-06)"은 10-18 TP1 절반 결정으로 뒤집힘 → T1.10 이 명시 갱신해야 | 그대로 |
| `strategy-conformance.md` | 262 · 10-11 | 8 / 1 | **구식** | 10-04 기준 STRATEGY ↔ Rust 대조표, 줄 번호 낡음. TRADING-PIPELINE-CODEMAP(10-13)이 같은 일을 새로 함 | 보관 표지(코드 링크 1이라 이동하면 주석 1곳 수정) |
| `TRADING-PIPELINE.md` | 448 · 10-14 | 4 / 0 | **현행** | 목표 파이프라인 정본 v1. 10-18 결정 일부(TP1·본절·악재)는 T1.10 으로 갱신 | 그대로 |
| `TRADING-PIPELINE-CODEMAP.md` | 780 · 10-14 | 2 / 0 | **부분** | 대조 기준 = rel/20261013 + 그날 브랜치. 통합 6a14831de 기준으로는 줄·공백 판정이 낡음(리드 10-18 판독 `572993935` 가 대체 입력) | 그대로 + 머리 "기준 6a14831de 이전" 표지 |

### docs/research/handoff-20261014/

| 문서 | 줄 · 갱신 | 정확 경로 링크 | 판정 | 근거 | 제안 |
|---|---|---|---|---|---|
| `6e-lead.md` | 190 · 10-18 | 3 | **현행** | FINAL-FORM §3·§5·§8 이 빌드·설치 할 일 원장으로 지정(§0-000·§0-00·§2-9·§3) | 그대로 |
| `build-checklist.md` | 322 · 10-15 | 0(FINAL-FORM §8 이 이름으로 인용) | **현행** | 6e-lead 10-15 판에서 추출, "빌드 직전 한 번 더 대조" | 그대로 (빌드 전 6e-lead 와 재대조 — T5.3 때 내가 함) |
| `BRIEFING.md` | 51 · 10-14 | 0 | **구식** | 10-14 초기화 시작점. 이어받기 진입점은 FINAL-FORM 머리로 바뀜. 메모리 `handoff-reset-20261014.md` 가 "시작 = BRIEFING" 이라고 적고 있음 | `docs/archive/handoff-20261014/` 이동 + 메모리 줄 갱신 |
| `46-lead.md` | 50 · 10-14 | 0 | **구식** | 6e-lead 가 이어받음 | 이동 |
| `33.md` | 123 · 10-14 | 0 | **구식** | 33 세션 소멸. §5 설치 체크리스트·운영 변경은 6e-lead §3·build-checklist 가 흡수(빌드 전 대조 때 한 번 확인) | 이동 |
| `5a.md` | 132 · 10-14 | 0 | **부분→구식** | §2 기업 리포트·§16 B 는 T4.1·SEC16-B 로 이어짐(원장). `plan/impl/COMPANY-REPORT.md` 는 wk/5a-report 에만 | 이동(T4 인계 t4.md 가 필요한 줄을 인용한 뒤) |
| `b6.md` | 108 · 10-14 | 0 | **구식** | b6(2a) 모의 경로 — §5 "첫 모의 점검 확인 목록"만 G4 리허설에 쓸 수 있음 | 이동(§5 는 6e-lead §0-2 와 대조 뒤) |
| `c2.md` | 51 · 10-14 | 0 | **구식** | c2 세션 소멸, 남은 것은 원장 SB-* 로 | 이동 |

## 3. 집행 순서 제안 (리드 승인 뒤, 내가 문서만으로)

1. handoff-20261014 의 구식 6개 → `git mv` 로 `docs/archive/handoff-20261014/`(6e-lead·build-checklist 는 남김). FINAL-FORM §8 마지막 행의 경로 문구를 같이 고침(FINAL-FORM 은 리드 소유 → 그 한 줄은 리드가 하거나 승인).
2. `plan/impl/IMP-TASK-TEMPLATE.md` → `docs/archive/plan-impl/`.
3. 보관 표지 한 줄(머리 `>` 줄)을 STR·MEA·S8·strategy-conformance·TRADING-PIPELINE-CODEMAP·PLAN §0·§3·§7 에. 표지 문안: `> **보관(2026-10-18)**: 실행 계획은 plan/FINAL-FORM.md. 이 문서는 <무엇의> 근거로만 남는다(코드 주석이 경로로 인용).`
4. PLAN.md 머리의 /plan 문장 삭제, §7 을 한 줄로. §1 은 손대지 않음(sync_claude_cursor).
5. 확인: `git grep -l -F` 로 옮긴 경로 잔여 0 · `C:\stock\venv-dev\Scripts\python.exe -m pytest tests/unit/test_impl_guide_contract.py tests/unit/test_sync_claude_cursor.py --basetemp <짧은 경로>`.
6. 레지스트리 docs 의 죽은 `stockbotplan.html` 줄은 control 저장소(git 밖) — 리드/정민님 판단.
