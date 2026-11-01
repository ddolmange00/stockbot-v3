# STOCKBOT V3 — 프로젝트 고유 계약

공통 작업 방식·팀 편성·모델 선택·검수 금지사항은 `~/aibrain/main/instructions/PRINCIPLES.md`가 소유한다. 이 파일은 STOCKBOT의 안전선·명세 권위·실행 환경만 소유한다.

## 1. 명세와 현재 위치
- 목표·열린 작업·제품 인수 = `PLAN.md` + `plan/*.md`. 매매 의미 = `STRATEGY.md`, 구조·소유권 = `ARCHITECTURE.md`, 해당 구현 상세 = `plan/impl/`. 실제 구현 사실은 코드·실행 증거와 대조한다.
- 현재 커서는 `aibrain/state/STATUS.md` 한 곳에 둔다. `CLAUDE.md`에 진행 내역을 복제하지 않는다. 완료 기록은 `CHANGELOG.md`와 git 이력이다.
- 새 독립 계획·검수 원장을 만들지 않는다. 중앙 작업원장은 `C:/Users/ddolm/orca/control/tasks/stockbot-v3.jsonl`이다.
- 목표 코드 경계 = `rust/`(매매 커널·실행), `python/`(provider·연구·semantic), `ui/desk/`(화면), `strategies/`(패키지). 유지 중인 `stockbot/`와의 이관은 `ARCHITECTURE.md` §3이 정한다. 아직 이관되지 않은 경로를 추정으로 삭제하지 않는다.
- 다른 worktree·프로젝트·세션의 변경과 프로세스는 맡은 범위 밖이다. 루트 근거에 `.claude/worktrees/`의 별도 상태를 섞지 않는다.

## 2. 승인과 안전 — 완화 금지
- 실주문·prod/live 점화·Toss 주문 API 활성화·러너 기동/중지/재기동·킬 해제·launchd/예약작업 활성화·비밀/계좌 설정·의존성 설치·데이터 삭제·commit/push/PR은 각각 명시 승인 없이는 하지 않는다.
- Shadow 구현·UI 조회·모델 검수는 실거래 권한을 부여하지 않는다. Live 승격은 `PLAN.md`·`plan/LIVE.md`의 제품 게이트와 대표님 승인이 전제다.
- 주문 수량·가격 검사, 킬, 보호 청산, 중복 주문 방지(보내기 전 증권사 미체결 조회)는 우회하지 않는다. 보유·평단·현금의 정답은 증권사 조회 값이다(정민님 2026-10-25 — 자체 장부 대조로 진입을 막지 않는다). 신규 진입 차단이 보호 청산을 막아서는 안 된다. 손실 회피용 SL 확대와 충동적 물타기는 금지한다.
- 테스트나 예시를 통과시키려고 수량·회계·자본 예약·핀/버전·시각·시장별 계좌 분리·소유권 불변식을 약화하지 않는다.
- 실데이터 원장·증거·사용자 원본을 수정해 과거 결과를 바꾸지 않는다. `data/inbox/` 원본은 승인 없는 삭제 대상이 아니다.

## 3. 데이터와 전략 정직성
- 미래 정보·미확정 봉·가용 시각 이후 정정을 과거 판단에 섞지 않는다. as-of·source·거래일·완료봉·watermark·revision 출처를 유지한다.
- unknown/stale/corrupt/insufficient/NaN/Inf를 정상·0·빈 결과로 둔갑시키지 않는다. 필수 capability가 없으면 NOT_READY를 정직하게 드러낸다.
- 수수료·세금·슬리피지·갭·부분체결을 뺀 성과를 검증된 순수익으로 쓰지 않는다. 탐색 이력·표본·홀드아웃 잠금·사전등록·승격 조건은 정본 설계대로 유지한다.
- 전략 수정은 진입·청산·사이징·유니버스·리밸런스 주기·입력 정의와 구현의 의미가 맞아야 한다. 컴파일·테스트 통과만으로 같은 전략이라고 주장하지 않는다.
- 위 조건은 검증할 계약이지 특정 모델의 계획/코드 감사 횟수를 강제하는 절차가 아니다. 외부 검수 여부는 실제 사용대로 적는다.
- LLM은 승인된 공시·뉴스 해석 및 설명 역할과, 정민님 2026-11-01 지시의 **AI 최종 선정**(`ai_selection.v1`, `plan/impl/DESK-1101-RUN.md` I-4)만 가진다. AI 최종 선정은 종목 등급 S/A 후보 중 최종 후보(`FINAL`)만 신규 진입하게 **좁히기만** 하고(관심·제외 = `GATE_AI_NOT_FINAL`), 후보를 넓히거나 사이징·주문·손절·보호 청산·킬에 관여하지 않으며, 답이 없거나 늦거나 검사기를 못 넘으면 규칙대로 진입한다(`AI_FALLBACK_RULE`). 그 밖의 선정·진입·사이징·최종 발주 권한은 새로 부여하지 않는다.
- 화면은 백엔드 사실의 조회·표현이다. UI가 새 매매 점수·리스크 등급·추천·시나리오 상태를 만들어 빈 계약을 메우지 않는다.

## 4. 비밀·프로세스 경계
- 비밀값·API 키·계좌번호·토큰·env 전문을 출력하거나 외부 모델에 전달하지 않는다. `load_dotenv()`의 암묵 탐색 대신 명시 경로의 환경 로더를 사용한다.
- paper/prod 거래 가능 키를 한 프로세스에 섞지 않는다. 승인된 quote-split은 계좌 필드가 없는 `KisQuoteOnlyConfig`와 분리된 `KIS_QUOTE_*` 네임스페이스에만 한정한다.
- 기존 Discord 표면은 무키·무주문이며 `SurfaceEnvGuard`를 보존한다. 새 Rust 표면도 승인된 actor·명령·권한 계약 밖에서 주문 능력을 갖지 않는다.
- 유지보수 중인 legacy 주문 경로는 `TraderEnvGuard`, paper/prod URL 정합, `ENABLE_TRADING`·`CONFIRM_LIVE_TRADING` 잠금을 보존한다. Rust 경로의 집행 소유권은 `ARCHITECTURE.md`가 정한다.
- legacy 후보 export는 표시·관측 계약이지 매수 지시가 아니다. `action/buy/sell/order_side/trade_eligible/entry_signal/buy_signal`을 섞지 않고 기존 원자 쓰기를 보존한다. 새 패키지·IPC 계약을 legacy 필드와 혼용하지 않는다.
- `rm -rf`, `git reset --hard`, `git clean -fd`로 사용자/다른 세션 변경을 치우지 않는다. `aibrain/engine/*`는 명시 승인 없이 변경하지 않는다.

## 5. 검증 환경과 도구
- 검수에서 하지 않을 일은 전역 `PRINCIPLES.md` §4를 따른다. 별도 프로젝트 검수 모델·횟수·다수결 규칙은 두지 않는다.
- 계약에 필요한 검증을 선택한다. 테스트는 실제 `data/`에 쓰지 않는 격리 경로를 사용하고 기존 테스트 데이터 보호 훅을 유지한다.
- Python은 저장소 밖 개발 venv(`C:\stock\venv-dev\Scripts\python.exe`)를 사용한다(정민님 2026-10-11). 저장소 안 인터프리터(`.venv` 등)는 러너 컷오버 가드가 구 매매 데몬으로 세어 Shadow 신규 진입을 막으므로 실행하지 않는다(`.claude/hooks/guard_repo_venv.py`). 시스템 Python 결과를 릴리스 검증으로 바꾸지 않는다.
- 빌드·테스트는 Windows 저장소 환경에서만 한다(맥북 원격 실행 금지 — 대표님 2026-10-03). 메모리 여유에 맞춰 대상 단위로 나눠 돌리고, 플랫폼 실패를 성공으로 치환하지 않는다.
- 실행 명령·도구체인·플랫폼별 예외는 `DEVELOPMENT.md`에서 해당 부분만 참조한다. 명령 목록은 매 작업마다 전부 실행하라는 뜻이 아니다.
