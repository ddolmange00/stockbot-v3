# stockbot-v3

한국·미국 주식 자동매매 시스템(paper/shadow 운영). 실시간 시세 수집 → 전략 판정 → 주문까지를 한 파이프라인으로 돌리고, FastAPI 대시보드와 데스크톱 앱에서 상태를 봅니다.

## 구성
- `trade/` — `entry`, `execute`, `risk`, `manage`, `observe`, `learn` 등 매매 파이프라인 모듈
- `us_trade/`, `us_flow/`, `flow_V2/` — 미국장 트랙과 전략 흐름
- `dashboard/` — FastAPI·WebSocket 대시보드
- `desktop/` — Windows/macOS 데스크톱 셸
- `tests/` — 단위·통합 테스트

## 스택
- Python 3.11+, FastAPI, asyncio, WebSocket(discord.py·python-telegram-bot 알림 포함)

## 실행
```bash
pip install -e .
python -m pytest
```
증권사 키와 계좌 번호는 환경변수로만 넣습니다(레포에 값 없음).
