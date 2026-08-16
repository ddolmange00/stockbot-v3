# Surface — Phase 1 최소 계획

> **소유 SH:** SH-3.4, SH-6.4의 최소 관측·알림. Dashboard 전체는 Phase 2, Telegram 조회는 Phase 3,
> Discord 확장은 Phase 5이며 [../../PHASES.md](../../PHASES.md)를 따른다.

## 목표와 경계

Phase 1에서는 Shadow가 이미 만든 사실과 위험 사건을 손실 없이 내보내는 최소 read-only 표면만 유지한다.
표면이 새로운 분석·매매 판단·브로커 제어를 만들면 안 된다.

## ✅ 검증된 기준선

- `trade/infra/surface_export.py`, `dashboard/`, `surface/telegram/`, `surface/discord/`의 부분 구현이 있다.
- Dashboard read-only 화면과 비동기 Telegram critical fan-out 일부가 존재한다.
- `BackgroundNotifier`가 stable message ID·status·attempt·failure detail을 구조화해 runner/observe/order
  partition receipt로 남긴다. 일일 digest는 실패 attempt별 영속+동기 retry·성공 ID dedup, watchdog은
  장애 episode dedup과 terminal receipt를 남긴다.
- 운영 배선과 조회형 기능은 각 후속 Phase 완료 상태가 아니다.

## Phase 1 허용 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-3.4 | 진입·대기·거절·만료·강등 이유의 무손실 export | ledger↔snapshot 대조 |
| SH-6.4 | [~] durable 기록 선행, bounded queue, terminal receipt, digest retry·성공-ID dedup | 단위 테스트 통과·실전송 probe 미수행 |
| SH-6.5 | 계좌·토큰·내부 경로 redaction | payload 회귀 테스트 |

## 후속 Phase로 넘기는 작업

- Phase 2: 거래 재생, 종목분석, deny/decision timeline, 브라우저 QA, dashboard 운영 배선
- P3-C: `[7] 내 계좌`가 토스 holdings+주문내역+로컬 성장곡선을 읽는다. 키는 데스크에 넣지 않고
  isolated sync 산출만 직독한다. 계약은 [`../infra/plan.md`](../infra/plan.md) P3-C.
- Phase 3: Telegram `/status`·`/positions`·`/today` 등 조회형 봇과 외부 watchdog
- Phase 5: Discord 종목분석·브리핑·스캔·외부 사용자 권한

## 완료 조건

표면 값이 ledger/snapshot과 자동 대조되고 stale·broken·offline을 구분하며, 알림 실패가 보호 SELL이나
핵심 런타임을 블로킹하지 않아야 한다.
