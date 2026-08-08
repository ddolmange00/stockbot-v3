# STOCK DESK TUI readability — 2026-07-30

## 판정

**PASS — sparse page의 무경계 빈 캔버스를 구조화된 전체 화면 패널과 명시적 empty state로 교체했다.**

## 재현된 근본 원인

- 변경 전 실제 `198x42` snapshot 렌더에서 `AUTO/LAB/AI`의 빈 줄 비율은 각각 `71.4%`였다.
- `build_frame()`이 고정 높이를 맞추기 위해 sparse body 뒤를 빈 문자열로 패딩했다.
- 데이터 0건은 한 줄로만 표시되고 모든 조작이 footer 한 줄에 섞여 정상 empty와 paint 실패를 구분하기 어려웠다.
- 실행기는 canonical `scripts/run_stock_desk.py → surface.desk.tui.run_tui` 경로를 사용했다.

## 변경 계약

- 기존 header를 `┌─ <PAGE> STOCK DESK ... ┐` 패널 상단으로 재사용한다.
- 기존 page footer를 `└─ PAGE ... ┘` 패널 하단으로 재사용해 상세 본문 높이를 보존한다.
- `GLOBAL ←→/1~9 화면 R 새로고침 Q 종료`를 별도 마지막 행으로 둔다.
- `AUTO/LAB/AI`와 모든 빈 목록은 `EMPTY STATE`, 현재 의미, 다음 행동을 표시한다.
- 컬러 지원 시 semantic role별 색을 쓰고, 미지원 시 bold/reverse/dim fallback을 사용한다.
- 선택 행은 색 여부와 관계없이 `▶`와 reverse 속성을 함께 유지한다.

## 실제 snapshot 캡처

- source: `data/observe/surface_snapshot.json`
- dimensions: `198x42`
- 확인 page: `AI`, `AUTO`, `DISCOVER`
- 각 frame: 정확히 42행, page panel 41행, `PAGE` footer와 `GLOBAL` footer 존재
- `AI/AUTO`에는 `EMPTY STATE`와 page별 다음 행동이 표시됨
- `DISCOVER`의 후보 행과 운영 상세는 패널 도입 뒤에도 유지됨

## 회귀 검증

```bash
.venv/bin/python -m pytest -q \
  tests/unit/test_stock_desk_tui.py \
  tests/unit/test_run_stock_desk.py \
  tests/unit/test_capture_stock_desk.py \
  tests/unit/test_stock_desk.py \
  tests/unit/test_stock_desk_components.py \
  tests/unit/test_stock_desk_chart.py \
  tests/unit/test_stock_desk_commands.py
.venv/bin/python -m ruff check surface/desk/tui.py tests/unit/test_stock_desk_tui.py
git diff --check
```

결과: 관련 테스트 109개 통과, Ruff 통과, `git diff --check` 통과.

## 함께 제거한 테스트 불안정성

AUTO ARM 회귀 fixture가 실제 현재시각과 같은 날의 고정 만료시각을 사용해 시간이 지나면 실패했다.
제품 검증 의미는 유지하면서 만료시각을 장기 미래 fixture로 바꿔 wall-clock 의존을 제거했다.
