# Manage — Phase 1 계획

> **소유 SH:** SH-4.3~4.5. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

보유 포지션을 사전 계획과 최신 확정 정보로 재평가하고 추가매수·유지·부분청산·완전청산을 결정한다.
손실 포지션의 사후 물타기와 stop 완화는 금지한다.

## ✅ 검증된 기준선

- position manager·stop/TP/time-stop·rescenario·forecast·shadow lifecycle 배선이 존재한다.
- stop ratchet, 부분청산, winner/loser 분기 등 다수 기능이 테스트돼 있다.
- 모든 상황 조합의 런타임 관통과 재시작 복구는 아직 전체 완료로 판정하지 않았다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-4.3 | 사전 tranche와 수익 중 증량만 허용, `pyramid_add_unwired` 종결 | add 분기표·1R parity |
| SH-4.4 | stop 단조상승·부분익절·time-stop·뉴스/패턴 invalidation·EOD 정책 관통 | 상황 조합 테스트 + event ledger |
| SH-4.5 | position/HWM/tranche/rescenario 상태 복구 — **`risk_cut_done` 영속(position_store 1필드) 포함: 미영속 시 재기동 재컷 = 라이브 점화 前 게이트** | crash·구스키마·손상 store 테스트 + risk_cut 재기동 멱등 테스트 |
| SH-5.2 | 각 관리 결정과 MFE/MAE·최종 청산 사유 귀인 | trade journal round-trip |

## 통합된 세부 계약

- **Rescenario:** 진입 후 구조 변화는 기존 보호 stop을 완화하지 않고 hold/add/reduce/exit 판단의
  보조 입력으로만 사용한다.
- **Situational context:** regime·sector·flow·catalyst는 단일 bias 계산에 합류하며 같은 사실을 여러
  점수로 중복 가산하지 않는다.
- **Pyramid:** 계획된 tranche, 수익 상태, 총 risk budget, 종목/포트폴리오 cap을 모두 통과해야 한다.
- **Exit:** kill이나 신규진입 차단이 보호 SELL을 막지 않는다.

## 완료 조건

모든 상태 전이가 이유와 이전/이후 risk를 남기고, stop·수량·현금·원장의 불변식이 재시작 전후에
동일해야 한다.
