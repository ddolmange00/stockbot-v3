# Risk — Phase 1 계획

> **소유 SH:** SH-4.2, SH-7. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

모든 신규·추가 진입에 동일한 1R·gross·heat·drawdown·buying-power·ownership 제한을 적용한다.
Risk는 허용량과 차단 이유를 결정하며 브로커 주문을 제출하지 않는다.

## ✅ 검증된 기준선

- risk engine·sizer·portfolio allocator·kill/trading arm 관련 계약이 존재한다.
- allocator cap이 live·shadow 런타임에서 소비되는 것은 2026-07-19 감사로 종결 기록됐다.
- Shadow 성과 승격 임계와 live-dry-run 정책은 아직 고정되지 않았다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-4.2 | 모든 진입·추가매수의 1R/gross/heat/DD/cash 불변식 | 경로별 차단 테스트 + reason ledger |
| SH-4.3 | anti-martingale·계획 tranche 제한 | manage/execute parity 테스트 |
| SH-4.5 | 손상·unknown·stale 상태 fail-closed | 재시작·corruption 테스트 |
| SH-7.2 | net expectancy·MDD·연속손실·집중도 기준 사전 고정 | 버전된 승격 계약 |

## 완료 조건

어떤 진입 경로도 risk choke point를 우회하지 않고, unknown 상태를 flat/healthy로 강등하지 않으며,
동일 입력에서 Shadow와 Live intent가 같은 수량·차단 사유를 가져야 한다.
