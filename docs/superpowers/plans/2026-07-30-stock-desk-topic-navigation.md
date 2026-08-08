# Stock Desk Topic Navigation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stock Desk 전역 메뉴를 `오늘/종목분석/자동매매/시스템` 네 주제로 축소하고, 종목 리서치와 자동매매 관제를 각각 로컬 탭으로 묶는다.

**Architecture:** 기존 surface snapshot과 내부 `DISCOVER/WATCHLIST/AUTO/POSITIONS` page code는 보존한다. 전역 rail은 주제 라우터로만 동작하고, 종목분석 주제는 기존 후보·관심종목·매매계획 페이지를 로컬 탭으로 전환하며 자동매매 주제는 포지션 페이지 안에서 현황·포지션·수익률·봇 제어를 투영한다. 봇 제어는 기존 request-only 계약만 노출하고 runner를 직접 실행하지 않는다.

**Tech Stack:** Python 3.11, curses, pytest, 기존 `DeskState` projection.

---

## 파일 구조

- 수정: `surface/desk/tui.py` — 4개 주제 rail, 리서치 로컬 탭, 자동매매 로컬 탭과 본문
- 수정: `tests/unit/test_stock_desk_tui.py` — 전역 IA·로컬 탭·운용 요약 회귀
- 수정: `docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md` — D-063과 최종 화면 계약
- 갱신: `docs/superpowers/evidence/2026-07-30-stock-desk-final-ui/` — 실제 snapshot 캡처와 manifest

### Task 1: 4개 전역 주제

- [x] 실패 테스트에서 rail이 `오늘/종목분석/자동매매/시스템` 네 개만 표시하고 `관심종목/매매계획/포지션`을 전역 항목으로 표시하지 않는지 확인한다.
- [x] 실패 테스트에서 종목분석 그룹의 내부 페이지가 바뀌어도 rail의 종목분석 활성 표시와 메뉴 위치가 유지되는지 확인한다.
- [x] `CORE_PAGE_ORDER`를 주제 진입 페이지 네 개로 축소하고 내부 페이지를 주제에 매핑하는 함수를 구현한다.
- [x] 메뉴 Enter가 각 주제의 기본 로컬 탭으로 안전하게 진입하도록 구현한다.

### Task 2: 종목분석 로컬 탭

- [x] 실패 테스트에서 종목분석 화면에 `[1 스캔 후보] [2 관심종목] [3 매매 시나리오]`가 표시되는지 확인한다.
- [x] 실패 테스트에서 숫자 1~3이 각각 `DISCOVER/WATCHLIST/AUTO`로 전환되고 행 선택 기억을 보존하는지 확인한다.
- [x] `D` 전체 종목분석 상세는 선택한 후보·관심종목·시나리오의 exact analysis revision만 계속 사용하게 한다.
- [x] 브리핑의 후보 진입 단축키가 종목분석 기본 탭으로 이동하도록 유지한다.

### Task 3: 자동매매 관제 로컬 탭

- [x] 실패 테스트에서 자동매매 화면에 `[1 현황] [2 포지션] [3 수익률] [4 봇 제어]`가 표시되는지 확인한다.
- [x] 현황에는 봇 의도·관측·주문·진입·보유 건수·당일 실현손익을 저장된 snapshot만으로 표시한다.
- [x] 포지션 탭은 기존 봇/토스 포지션 목록과 상세를 그대로 사용한다.
- [x] 수익률 탭은 손익 데이터 health가 유효할 때만 값을 표시하고 stale이면 판단 보류로 표시한다.
- [x] 봇 제어 탭은 request-only 상태와 기존 확인 절차만 안내하고 직접 runner를 호출하지 않는다.

### Task 4: 문서·캡처·검증

- [x] 메인 설계에 D-063을 추가해 D-062의 6메뉴 전역 IA를 대체하고 화면 예시를 고정한다.
- [x] 실제 snapshot으로 80x24·120x32·160x42 핵심 화면을 다시 캡처한다.
- [x] Desk unit/integration 테스트와 Ruff, AIBRAIN 검사, `git diff --check`를 실행한다.
- [x] 실행 전후 봇 프로세스가 계속 없는지 확인한다.

## 완료 경계

- 전역 주제는 네 개지만 내부 데이터 identity와 page code는 바꾸지 않는다.
- 종목분석의 시나리오는 자동매매 승인과 동일한 것이 아니라 자동매매가 나중에 참조할 리서치 원장이다.
- 자동매매 화면은 관제·포지션·수익률·request-only 제어만 소유한다.
- 대표님 실제 화면 확인 전 최종 시각 승인 체크박스는 완료하지 않는다.
