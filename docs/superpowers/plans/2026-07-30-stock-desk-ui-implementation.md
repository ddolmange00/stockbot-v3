# Stock Desk Final TUI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Grok 검수를 통과한 2.20 화면 기획을 실제 curses Desk에 적용하고, macOS에서 더블클릭하면 적정 터미널 크기와 로딩 화면으로 실행되는 진입점을 제공한다.

**Architecture:** `surface/desk/tui.py`의 기존 데이터 조회·상세·명령 계약은 유지하고 전역 탐색과 chrome만 6메뉴 한국어 IA로 교체한다. 전역 메뉴는 `HOME/DISCOVER/WATCHLIST/AUTO/POSITIONS/SYSTEM` 내부 코드에 대응하며, 브리핑·LAB·AI는 문맥 화면 또는 보조 도구로 접근한다. macOS 실행은 비밀값을 읽지 않는 Python preflight와 `.command` 파일로 분리하고 자동매매 runner는 실행하지 않는다.

**Tech Stack:** Python 3.11, curses, pytest, macOS Terminal AppleScript/xterm resize escape, 기존 `DeskState` surface snapshot.

---

## 파일 구조

- 수정: `surface/desk/tui.py` — 6메뉴 탐색, 공통 안전 chrome, 로딩 화면, 문맥 복귀, 한국어 footer
- 생성: `surface/desk/launcher.py` — 터미널 종류별 크기 조정 명령과 실행 preflight
- 확인: `scripts/run_stock_desk.py` — 기존 canonical Desk 진입점 유지; 로딩은 TUI 첫 paint에서 수행
- 생성: `scripts/launch_stock_desk.command` — Finder 더블클릭 실행 진입점
- 수정: `tests/unit/test_stock_desk_tui.py` — 최종 IA·80x24·탐색·상태 화면 회귀
- 생성: `tests/unit/test_stock_desk_launcher.py` — 크기 조정·경로·봇 비기동 계약
- 수정: `docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md` — 구현 증거와 승인 상태만 갱신

### Task 1: 6메뉴 탐색 계약

- [x] 실패 테스트: 전역 메뉴가 `오늘/시장·후보/관심종목/매매계획/포지션/시스템` 여섯 개뿐이고 LAB/AI가 보조 도구임을 검증한다.
- [x] 실패 테스트: `Tab`이 메뉴/본문 포커스를 전환하고 메뉴 포커스의 `↑/↓+Enter`만 전역 페이지를 바꾸며 좌우키가 전역 순환하지 않음을 검증한다.
- [x] `TuiModel`에 `focus`, `menu_index`, `context_stack`을 추가하고 기존 행별 cursor 기억을 유지한다.
- [x] 상세·브리핑·도구 진입 시 문맥을 push하고 `Esc`가 한 단계만 pop하도록 구현한다.
- [x] 관련 TUI 테스트를 통과시킨다.

### Task 2: 한국어 workstation shell

- [x] 실패 테스트: 80x24 프레임에 한국어 위치·포커스, 6메뉴, 보조 구분선, 최대 5개 action이 존재하고 `HOME/AUTO/LAB/AI`, `GLOBAL ←→/1~9`가 기본 chrome에 없음을 검증한다.
- [x] 실패 테스트: 의도·관측·주문·신규진입·긴급중지·데이터 health가 색 없이 구분되는지 검증한다.
- [x] 기존 `_page_body` 결과를 왼쪽 rail과 본문 viewport에 합성하고 120x32 이상에서는 rail을 고정한다.
- [x] 80x24에서는 같은 rail+단일 본문, 더 작은 화면에서는 요구 크기 안내만 표시한다.
- [x] 페이지별 footer를 한국어 동사 우선·최대 5개로 축소하고 전체 키는 도움말로 이동한다.

### Task 3: 로딩·빈 상태·보조 도구

- [x] 실패 테스트: 로딩 프레임이 `환경 확인→데이터 불러오기→화면 준비` 단계와 자동매매 미기동 문구를 표시한다.
- [x] 실패 테스트: EMPTY/STALE/PARTIAL/BROKEN/OFFLINE/UNSUPPORTED가 무색상 태그와 다음 행동으로 구별된다.
- [x] `build_loading_frame`을 추가하고 `_main`이 snapshot I/O 전에 첫 paint를 수행한다.
- [x] 도구 화면에서 `실험실`과 `설명 도우미`를 열되 주문·runner 시작 경로를 만들지 않는다.
- [x] 기존 분석·차트·워치리스트·시나리오·포지션 상세 shortcut 기능을 새 shell 안에서 회귀시킨다.

### Task 4: macOS 더블클릭 실행

- [x] 실패 테스트: launcher가 저장소 절대경로, `.venv/bin/python`, `scripts/run_stock_desk.py`만 실행하고 `restart_bot.sh`, `trade.infra.runner`, env source를 포함하지 않음을 검증한다.
- [x] 실패 테스트: Apple Terminal은 160x42 AppleScript, 그 외 터미널은 표준 resize escape 또는 현재 창 유지 fallback을 선택함을 검증한다.
- [x] `surface/desk/launcher.py`에 순수 명령 생성기와 안전 preflight를 구현한다.
- [x] `scripts/launch_stock_desk.command`를 생성하고 실행 권한을 부여한다.
- [x] 실패 시 창이 즉시 닫히지 않고 한국어 원인과 종료키를 표시하게 한다.

### Task 5: 캡처·통합 검증

- [x] 80x24, 120x32, 160x42와 `NO_COLOR` 프레임이 폭·높이를 넘지 않는지 테스트한다.
- [x] Desk unit/integration 테스트 전체를 실행한다.
- [x] Ruff, AIBRAIN 해당 게이트, `git diff --check`를 실행한다.
- [x] `scripts/launch_stock_desk.command`가 봇이 꺼진 상태를 바꾸지 않는지 실행 전후 프로세스로 검증한다.
- [x] 메인 계획의 D-062와 2.20.16에 실제 코드·테스트·캡처 증거만 연결한다.

## 완료 경계

- 이 계획은 화면·탐색·실행 진입점만 변경한다.
- 자동매매 runner, launchd, env, 실주문, 스캔 스케줄을 시작하거나 변경하지 않는다.
- 넓은 설명 화면보다 `2.20.3`, `2.20.14`, `2.20.15-A/B`가 구현 권위다.
- 대표님이 실제 캡처를 확인하기 전에는 최종 시각 승인 체크박스를 완료 처리하지 않는다.
