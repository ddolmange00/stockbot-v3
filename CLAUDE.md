# STOCKBOT V3 — Claude 프로젝트 지침

> 마지막 재기준: 2026-07-19. 코드·문서의 현재 경로를 직접 확인한 뒤 작업한다.

## 0. 기본 규율

공통 에이전트 계약은 `AGENTS.md`가 우선하며, 이 파일은 Claude 전용 세부 규칙을 추가한다.

- 호칭은 **대표님**으로 통일한다.
- 대표님 의견도 자동 동의하지 않고 코드·런타임·테스트 근거로 판단한다.
- 경로·식별자·구현 여부를 추정하지 않는다. `rg`와 실제 파일을 확인한다.
- 오류는 발생 환경과 호출 흐름을 추적해 근본 원인을 해결한다.
- 기존 dirty worktree와 다른 작업자의 변경을 보존한다.
- 실주문, prod 점화, env/비밀 수정, kill 해제, launchd 활성화는 대표님 명시 승인 없이는 수행하지 않는다.

상세 규칙:

- 원칙: `.claude/rules/principles.md`
- 아키텍처: `.claude/rules/architecture.md`
- 작업 흐름: `.claude/rules/workflow.md`
- 보안·실거래: `.claude/rules/security.md`
- 검수: `.claude/rules/internal_review.md`
- 서브에이전트: `.claude/agents/README.md`

## 1. 현행 문서 권위

```text
README.md          무엇인가 · 실행 · 상태 · 명령어
ARCHITECTURE.md    파이프라인 · 프로세스 · 경계 · 데이터 계층 (코드 미러)
STRATEGY.md        매매 전략 정본 — 전략 연구 5단 절차로만 개정
DEVELOPMENT.md     작업 규칙 · 검증 명령 · 문서 규칙
PLAN.md + plan/*.md  열린 작업만 (루트 = 큰 그림·종결 게이트·슬라이스·색인 / plan/<주제>.md = STR/DAT/MEA/OPS/LIVE 세부·S8 단계 설계)
CHANGELOG.md       완료·폐기 한 줄 기록
<package>/README.md  현재 구현 사실만
```

- 현재 실행 커서: `aibrain/state/STATUS.md`(지금·다음만) → 이 파일 §2 에 자동 미러.
- 역사는 git 이력이 담당한다. 문서에 "구 경로"·"예전에는" 서술을 남기지 않는다.
- 위 7종 밖에 계획·설계·체크리스트 파일을 만들지 않는다(`.claude/rules/workflow.md` §2).

## 2. 현재 단계

> 아래 블록은 `aibrain/state/STATUS.md`에서 자동 생성된다. 직접 편집하지 않는다.

<!-- AIBRAIN-CURSOR:BEGIN -->
<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->

현재: **[2026-09-23 KST — S8 Shadow 러너 3차 **S-3 표현식 VM 완료**(7c2ca73d: `stock-strategy::eval` 닫힌 문법·Kleene 3값·27행 entry 표·entry 타입 통일·`bindings()`, 골든 26, 맥 crate 187 통과·clippy 0·fmt clean; opus 워커 구현 + lead 통합, code-reviewer opus S2 1·S3 6 채택 7 반영, codex 불통 = cross-model 미실행; 잔여·SPEC_CONFLICT = plan/S8.md S8 C) + 대표님 '승인 all' 집행 = `uv cache clean` 16.9GB(C: 여유 165GB) · 맥 `~/orca/marketdata` 복사 · momentum 회귀 락 상대오차 1e-12(9713122e) · Agent OS 원장 `stockbot-v3-20260923-s3-expression-vm`(medium; 독립 provider 미가용). 앞서 = 디스크 회수·Rust incremental off·맥 회귀 러너·테스트의 실 `data/` 쓰기 결함 봉합(대표님 승인 A·B·근본 해결·주의 해결). 커밋 = aa4d84c5(incremental off) · 8decf5f0(문서) · 046a63d4(retention 심링크) · 44aea104(주문 런타임 state 디렉터리 관통) · cda8e8a8(실 data/ 가드·주입·fixture·cfg). C: 여유 17.9GB → 186GB(`rust/target` 136.2GB `cargo clean` 등, CHANGELOG 09-23). **맥 기준선 2차(15:45, 빈 클론)**: 전수 pytest 실 트리 쓰기 0(audit hook 가드) · 실패 2 = 플랫폼(momentum 회귀 락 마지막 ulp · `marketdata` 저장소 부재) · cargo `--workspace --exclude stock-host` 실패 0(retention 골든 26/26) · clippy -D warnings 0 · fmt clean · `stock-host --all-targets` 맥 컴파일 OK(프로세스 골든 실행은 Windows 전용). Windows: 변경 파일 테스트 통과(tripwire·live_providers 26·order_loop_tick·win32 5파일 등) · `cargo check -p stock-host --tests` OK · `rust/target` 3.25GB(= stock-host 범위 clean rebuild baseline). 생산 결함 수정 = 주문 런타임의 업종 마스터·밸류·OHLCV 캐시가 설정된 state 디렉터리를 따름(`order_loop.py`·`live_providers.py`). GPT 트리 = V108 데스크 후보(커밋 12·미커밋 UI 17) 루트 미반영 → 소스 보존. Ollama 삭제 0(전부 사용 중). 같은 트리 세션 d2 = **데스크 단계 0 완료**(61dc833a Rust `stock-surface serve` 읽기 전용 조회 모델 5 + `/ws/v1` · 567e6daa `ui/desk` Svelte 5 셸·RewampUI 모션·성능 게이트 실데이터 1440/390 88/88 · 2f73bb59 훅 인터프리터 교체 = 워커 4시간 정지의 근본 원인; 검증 전부 맥) → 단계 1(브리핑 4서브탭) 진행]**
가동: 2026-09-23 18:35 실측 — legacy `stockbot.app.runner`·`stock_analysis_worker` 정지(09-22 20:22부터 돌고 있던 것을 대표님 승인으로 18:34 정지 · 되살리는 예약 작업 없음) · dashboard(9101)·Toss thin 폴러+무키 소비자 가동(변경 없음) · Rust `stock-runtime.exe`/`stock-execd.exe`/`stockctl`/stock-surface 미기동(컷오버 미집행; **런북 3단계 완료 2026-09-23 18:12** = 대표님 관리자 콘솔 `stockctl legacy-attest data\state` → `legacy_attestation.v1.json` 295 정의 봉인·마커 0·exit 0; 남은 전제 = 배포 매니페스트 `host_deployment.v1`) · 맥 `macbookair` 회귀 러너 준비 완료(클론 `~/orca/stockbot-v3` = 38f97be7 기준, `~/orca/stockbot-v3-logs/run.sh`, stockcore 설치, `DEVELOPMENT.md` §맥 회귀 러너) · ACL 잠금 잔존(관리자 콘솔 필요) = `C:\pt\wt_lake_pins`·`C:\pt\wt_legacy_retire`·`.pytest_tmp` 의 codex/관리자 생성 하위 폴더 · live 주문·Toss 주문 API·env·kill 변경 없음. 워크트리 잔존 = `wt_ui_original_migrate`(UI 후보)·`stockbot-v3-gpt`(GPT 세션).
다음: ① 대표님 관리자 콘솔: ACL 잠금 폴더 3곳 삭제(`wt_lake_pins`·`wt_legacy_retire`·`.pytest_tmp`, 명령 전달됨; legacy-attest 는 완료) ② Shadow 러너 3차 배치(S-3 완료): S-4 Candidate/Scenario/Entry(why_not §15 8종 생산자; `EntryPrograms`·`EvalInput`·`Program::bindings()` 소비, 입력 capability→타입 원장으로 ACC `trading_days` SPEC_CONFLICT 해소) → S-6 계획 생산자+자본 중재 → S-7 관리 tick+Protect→ExitOrder → S-8 DecisionTape → S-9 SLA POSITION/REACTION+trial 등록 → S-10 fault 프로세스 주입 → `local.rs` 배선(`local.rs:390/514`) — S-4 착수는 대표님 OK 1줄로 진행 ③ Windows `rust/target` 증가 실측(baseline 3.25GB 기록, 다음 풀 빌드 delta·반복 증가 = `plan/S8.md` 잔여) ④ 승인됐으나 미착수(의존·스키마 변경): IN-0083 RNG `rand_chacha` · `human_commands` §3 축 3개 + stale waiver(human 세대 4) · `arrow.bars.v2` 독립 계약 id · Python 일봉 ingest 의 bars.v2 승격 · `stockctl rollback` 집행기 ⑤ 맥 플랫폼 잔여 2 = momentum 회귀 락(플랫폼 허용오차 결정) · `marketdata` 클론 여부 ⑥ UI = d2 세션 — 데스크 단계 1(브리핑 4서브탭 조회 모델·위젯) + 단계 0 잔여(스냅샷 스트리밍 파싱 · 사유 절대 시각 · 경보 발생 id · Windows 실측 1회, `plan/UI.md` §13). 빌드·테스트는 맥 `~/orca/stockbot-v3-d2`.
결정 대기: ⓐ S-4 착수 OK ⓑ `C:\pt` 09-13~16 실험 폴더 약 70GB = crypto 저장소 테스트 산출(crypto 세션 소관, 대표님 지시 시만) ⓒ GPT 트리 `target` 27GB(GPT 세션 종료 시 `cargo clean`) ⓓ 사용자 캐시 = `AppData\Local\Temp` 19.9GB · Downloads 10.3GB(대표님 직접; uv 캐시는 정리 완료, Ollama 모델은 전부 사용 중이라 유지) ⓔ 관리자 콘솔 = ACL 잠금 폴더 3곳 삭제(legacy-attest 는 완료) ⓕ 데스크 Windows 실측 1회의 시점(Windows Rust 빌드 필요 — 대표님 "테스트는 맥" 지시로 보류, 부하 적은 시간 지정). 미측정 `[U]` 유지 항목(SNTP skew 1s · IN-0038 상수 3종 · FillModel `QUEUE_SHARE_PPM`/`MAX_CARRY_POINTS`/StressProfile · KIS 주문 payload 필드명 · Task 저장소 봉인 실측) 변경 없음.

## backlog 요약
> generated by `scripts/aibrain/validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | KR 미시구조·수급 신호 후보 | backlog | P2 |
| AB-0003 | 청산·리스크 거버너 완성 | backlog | P1 |
| AB-0004 | DART·ECOS 외부 데이터 후보 | rejected | P2 |
| AB-0005 | Discord 운영·분석 표면 | rejected | P3 |
| AB-0006 | aibrain forward-evidence 강제 고도화 | rejected | P2 |
| AB-0007 | Discord 채널 환경 구성 | rejected | P3 |

> done: AB-0001, AB-0008, AB-0009

## 승인 대기

- 실주문·live 점화·토스 주문 API 구현(S5)·runner 재기동·env·kill 해제는 각각 대표님 별도 승인 대상(`PLAN.md` §6·§7).
<!-- AIBRAIN-CURSOR:END -->

## 3. 현행 코드 경계

- 현행 코드: `stockbot/` 단일 패키지(폴더 순서 = 매매 흐름 순서). 목표 형태(대표님 2026-09-20, IN-0011): `rust/`·`python/`·`ui/desk/`·`strategies/` 언어별 패키지 — `ARCHITECTURE.md` §3 이관표 기준, 구 경로는 S8 acceptance 통과 후 retire
- 시장별 세부: `stockbot/markets/kr`, `stockbot/markets/us`(+ `us_*` 모듈)
- 운영 표면: `stockbot/surface/{dashboard,discord,telegram}`(무키)
- 영속 데이터: `data/{state,ledger,learning,observe}`
- 테스트: `tests/`
- 운영/검증 스크립트: `scripts/`

삭제된 `trade/`, `us_trade/`, `dashboard/`, `surface/`(→ `stockbot/`), `engine/`, `v3_trader/`, `v3_discord/`, `out_discord/`,
`out_telegram/`, 구 `shared/`, 구 `flow/` 경로를 현재 구현 대상으로 사용하지 않는다. 코드 주석이나 역사 문서에서 발견하면 현재 경로를 직접 추적한다.

`.claude/worktrees/`는 별도 Git 작업트리다. 현재 루트 작업의 권위·검색·참조 대상에서 제외한다.
그 안의 파일은 해당 작업트리 담당 작업에서만 읽거나 수정하며 루트의 최신 지침으로 사용하지 않는다.

## 4. 현재 제품 순서

1. Shadow 자동매매 완성
2. 증권사급 Dashboard
3. Telegram 모바일 관제
4. Live 환경 무발주 검증
5. Discord 외부 사용자 표면
6. Micro-live
7. 검증 기반 증액

일부 코드가 있다는 이유로 뒤 Phase를 앞당기지 않는다. 실거래 승격은 `PLAN.md` §6 LIVE 게이트 전부 통과와
대표님 승인으로만 한다. 슬라이스 순서는 `PLAN.md` §1.

## 5. 검증과 완료 선언

- 저장소 Python: `.venv/bin/python` 3.11 이상. 시스템 `/usr/bin/python3`를 테스트 기준으로 쓰지 않는다.
- 코드 변경: 영향 테스트 + ruff + import/경계 검사. 고위험이면 해당 감사 에이전트를 추가한다.
- 문서 변경: 링크, 삭제 문서 참조, 권위 드리프트, `git diff --check`를 확인한다.
- 실행하지 않은 검증은 통과했다고 말하지 않는다.
- 실제 runtime composition, 테스트 wiring, 정적 registry, 문서 의도를 구분해 보고한다.

기본 명령:

```bash
.venv/bin/python -m pytest tests/ -q
.venv/bin/ruff check stockbot/ tests/ scripts/
python3 scripts/aibrain/validate_state.py
python3 scripts/aibrain/sync_claude_cursor.py --check
```

## 6. 세션 종료

- 현재 커서가 바뀐 경우 `aibrain/state/STATUS.md` 한 곳만 갱신하고 cursor sync를 실행한다.
- 열린 작업은 `PLAN.md`, 전략은 `STRATEGY.md`, 구조는 `ARCHITECTURE.md`, 구현 사실은 패키지 README에 반영한다.
- 닫힌 항목은 `PLAN.md` 에서 지우고 `CHANGELOG.md` 에 한 줄 적는다.
- 대표님 요청 없이 커밋·push·PR·실행환경 활성화를 하지 않는다.
