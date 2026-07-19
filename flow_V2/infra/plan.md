# Infra — Phase 1 계획

> **소유 SH:** SH-2.1, SH-6. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

단일 Shadow 런타임을 장기간 무인 운영하면서 mode·boot·PID·heartbeat·데이터 상태를 외부에서
검증하고 bounded recovery를 수행한다.

## ✅ 검증된 기준선

- `trade.infra.runner`가 단일 진입점이며 기본 mode는 Shadow다.
- scan/order/observe orchestration, heartbeat, snapshot export 기반이 존재한다.
- STOCKBOT 전용 외부 watchdog과 전체 품질 게이트는 아직 운영 완료가 아니다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.1 | KIS limiter·앱키 단일 계약 | boot conflict 테스트 |
| SH-6.1 | active runtime manifest(mode·boot ID·PID·expected loops) | atomic round-trip·stale PID 테스트 |
| SH-6.2 | 외부 watchdog의 hard-death·hang 탐지 | 프로세스 kill 재현 |
| SH-6.3 | bounded restart와 crash-loop breaker | 반복 실패 시 중단 테스트 |
| SH-6.4 | durable alert 후 비동기 전송·retry·dedup | sender failure 테스트 |
| SH-6.5 | env/token cache 0600·redaction | 권한·로그 회귀 테스트 |
| SH-6.6 | pytest·ruff·mypy·coverage·문서 링크 게이트 — **KR 경로 AST 경계 홀 봉합(US 쪽 가드의 KR 이식 — 구 §7-2 잔여) 포함** | 현행 source 기준 CI 결과 + 경계 테스트 red→green |

## 완료 조건

프로세스 내부 heartbeat가 아니라 외부 관측으로 생존을 판정하고, 장애 복구가 무한 재시작·중복 작업·
stale 상태 위장을 만들지 않아야 한다.
