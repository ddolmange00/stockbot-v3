# Stock Desk Final UI Evidence

2026-07-30 구현된 4주제 curses Desk를 실제 `data/observe/surface_snapshot.json`으로 투영한 정적 캡처다.

- `manifest.json`은 원본 snapshot SHA-256, 생성 시각, 화면별 크기와 출력 SHA-256을 고정한다.
- 전역 주제는 `오늘`, `종목분석`, `자동매매`, `시스템`이다.
- `discover/watchlist/auto`는 종목분석의 `스캔 후보/관심종목/매매 시나리오` 로컬 탭이다.
- `positions-tab1`~`tab4`는 자동매매의 `현황/포지션/수익률/봇 제어` 로컬 탭이다.
- `briefing`, `TOOLS`, `OPERATION`, `COMPANY_ANALYSIS`는 문맥·보조·상세 화면이다.
- `80x24`, `120x32`, `160x42` 출력은 캡처 시 폭·높이 경계를 기계적으로 검증했다.
- 원본 snapshot은 `STALE`이므로 화면도 주문·진입을 잠그고 `[지연]`으로 표시한다.

이 디렉터리는 화면 구현 증거이며 제품·UI 설계 권위는
`docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md`의 2.20이다.
