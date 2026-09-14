#!/bin/bash
# SC 선별력 트랙 — 일일 core 스크린 파이프 (launchd 평일 16:25 1회 · 상주 아님 · 주문 능력 0).
# 승인: 2026-08-05 대표님 "오케이 등록하자" (하루 1회 one-shot·봇 ON/OFF 무관 확인 후).
#
# 4단계 순차 — 앞 단계 실패 시 뒤 단계는 기존 캐시로 진행(스크린 자체 신선도 게이트가 2세션
# 초과 지연이면 fail-closed 하므로, 여기서 조용히 낡은 데이터로 새 등재일을 만드는 일은 없다):
#   1) 일봉 캐시 최근분 백필 (KRX read-only · 결측 날짜만 fetch)
#   2) KIS 마스터 zip 재다운로드 → 업종+밸류 스냅샷 갱신 (무인증 정적 zip · API 콜 0)
#   3) 1층 횡단면 스크린 + forward 판정 갱신 (오프라인·무키)
#   4) 2층 DART 정본 심화 + 분석 자동 트리거 (DART 키만 · KIS 콜 0)
set -u
cd /Users/ljm/STOCKBOT_V3 || exit 1
PY=.venv/bin/python
ENV_FILE=env/trade.env
echo "=== core_screen_daily $(date '+%Y-%m-%d %H:%M:%S') ==="

echo "--- [1/4] 일봉 백필 (결측 날짜만)"
$PY -m stockbot.markets.kr.sources.krx_ohlcv_cache --env-file "$ENV_FILE" \
  --lookback-days 10 --throttle-ms 400 || echo "[1/4] 백필 실패 — 기존 캐시로 진행"

echo "--- [2/4] KIS 마스터 업종+밸류 스냅샷 갱신"
$PY -c "
from stockbot.markets.kr.sources.kis_sector_master import load_or_build_taxonomy
from stockbot.shared.paths import (
    kis_sector_master_cache_path, kis_sector_names_cache_path, kis_value_master_cache_path,
)
t = load_or_build_taxonomy(
    master_cache_path=kis_sector_master_cache_path(),
    names_cache_path=kis_sector_names_cache_path(),
    value_cache_path=kis_value_master_cache_path(),
)
print('taxonomy:', 'OK' if t is not None else 'FALLBACK(마지막 성공 캐시)')
" || echo "[2/4] 마스터 갱신 실패 — 기존 캐시로 진행"

echo "--- [3/4] 1층 스크린 + forward"
$PY scripts/run_core_screen.py || { echo "[3/4] 스크린 실패 — 2층 건너뜀"; exit 1; }

echo "--- [4/4] 2층 DART 심화 + 분석 트리거"
$PY scripts/run_core_screen_deep.py --env-file "$ENV_FILE" || echo "[4/4] 2층 실패 — 1층 산출은 유효"

echo "=== done $(date '+%H:%M:%S') ==="
