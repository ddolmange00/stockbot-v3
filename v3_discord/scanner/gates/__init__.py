"""스캐너 게이트/필터 엔진 — 펀넬 초기 단계의 hard 필터 + cheap scout.

data_quality_gate(STALE/CORRUPT) · stock_status(거래정지/관리종목 hard 필터) ·
universe_filter(시총/거래량/가격) · cheap_scout_runner(RVOL+레벨 scout).
2026-06-14 역할별 그룹화(대표님 "gate 엔진 전용 파일"). 동작 불변.
"""
