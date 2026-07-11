# trade/learn — 측정·귀인·환류 (흐름 8)

> S0 골격. 상세 설계는 S5에서 채운다.

## 역할
매매 결과의 측정·귀인·환류 폐회로. 청산 거래 → net-R SSOT 재구성 → cohort·tag edge 측정 → exit 귀인 →
prior 되먹임. thesis 측정 저널(자동 파생)도 여기 귀속(D2에서 워치리스트 큐레이션과 역할 분리). "무엇이
실제로 돈을 벌었나"를 소유.

## 입력 → 출력
- 입력: execute의 체결·청산, manage의 관리 이벤트, strategy의 신호 태그(cohort 귀속).
- 출력: net-R·cohort edge·tag verdict·exit attribution → strategy prior 되먹임(prior-first 조정)·운영표면 표시.
- 인접 계약: net-R은 learn/에서만 재구성(SSOT). 측정은 사실만, 라이브 자본 결정은 owner 게이트.

## 이주 소스 (engine/ 현 위치)
- `engine/measurement/` (~29) — reject_tracker/(signal_unit_registry·tag_edge_report·verdict·cohort류 ~18)·
  shadow_trade_summary·observation_history·factor_snapshot·dynamic_threshold·calibration_report·
  historical_replay·thesis_cohort·first5m_volume·event_logs.
- `engine/exit_attribution/` (~6) — closed_trade_builder·cohort_report·exit_reason_map·journal_writer·retention.
- `engine/ranking/{thesis_store,thesis_tracker}.py` — 측정 저널(D2 역할 분리로 learn/ 귀속 검토).
- 대략 ~35파일.

## 불변식 / red line
- **측정 무결**: net-R SSOT는 learn/ 재구성 단일 출처. 측정 환경 ≠ 실제 로직이면 그 결과로 라이브 파라미터
  변경 금지(원칙 G).
- **look-ahead-safe**: cohort·forward edge 측정은 관측 시점 이후 데이터만(미래 누수 금지).
- prior-first: 이론 prior로 채우고 shadow로 조정(measure-first 게이트 금지 — feedback-kill-measure-first).

## 귀속 스테이지
S5(관리·학습 이주 — 측정 무결·환류 폐회로 보존).

## 미해결 설계 질문
- thesis_store/thesis_tracker를 learn/(측정)으로 옮길 때 strategy/ 워치리스트(D2)와의 데이터 소스 경계 —
  같은 thesis를 두 저장소가 중복 소유하지 않게(R6) → S2/S5 확정.
