# S1 — 커널·관측·좌표 재설계 (결과)

> 2026-07-11 완료. 체제 = Fable(lead: 조사설계·판정 P1~P14·검수 ground-truth·커밋) + opus 서브 7기
> (researcher 3 병렬 → coder W1 1 → coder W2 3 병렬) + v3-quant 검수 1기.
> 커밋: W1 = `4c28179`(469파일) · W2 = `ae5ee66`(26파일).

## [원인/목표]
flow_V2 S1 — engine/shared 커널·스캔 파이프라인·좌표 레이어를 trade/ 트리로 재설계 이주(W1 byte-identical
이주 + W2 업그레이드 분리 — 회귀 절연 전략).

## [수정 내용]
- **W1**: 91모듈 이주(trade/shared 5폴더·trade/observe 5영역·trade/levels+producers 6종) + import 재배선
  408파일/1113건 + 구 파일 삭제(shim 0) + Makefile/pyproject trade/ 편입 + 문서 교정(P13).
- **W2-a**: `trade/levels/cluster.py` 단일 클러스터 프리미티브(§9③ 이원화 해소) · LevelZone.{tf,role,zone_id}·
  RawLevel.tf(멀티TF 1급·A3 스키마) · _swings vol_strength(A3 거래량 피벗 메타) · 분봉 리샘플 유틸(60m/240m).
- **W2-b**: DailyBar canonical 통일 · quality gate corrupt/stale 병렬 수집 계약 · scan_orchestrator dirty
  union·사유별 reject · daily_bar partial-봉 look-ahead 경고 문서화.
- **W2-c**: `quant/_numeric.py` 헬퍼 5종 통합(드리프트 위험 제거).

## [영향 범위]
scanner-side 전체(순수 로직 — 거동보존 증명 첨부). order-path = import 경로 갱신만(W1 AST LOGIC-DIFFERS=0).
실매매 게이트·kill_switch·발주 경로 무접촉.

## [검증 결과]
- W1: pytest 9386 passed/0 failed(coder junit·baseline 정확 일치) + lead 재실행 2회 exit=0 · ruff clean ·
  구경로 잔존 grep 0 · order-path 33파일 AST 로직差 0.
- W2 통합: **9413 중 9378 passed/33 failed/2 skipped** — 실패 6파일 전부 KIS 네트워크 의존(주말 API 404),
  **HEAD와 실패집합 IDENTICAL 2중 증명**(W2-a 격리 워크트리 diff -q IDENTICAL·W2-b stash 대조 동일) = 신규
  회귀 0. 신규 테스트 +25.
- 거동보존 probe: _norm_ppf 200,019포인트 mismatch 0 · cluster 70,000 trial diverge 0 · 오류경로 parity.
- 검수: **v3-quant MERGE-OK, S0~S2 결함 0**(S3 findings 6건 전부 accepted/uncertain — 아래 잔여위험).
  self-reviewed, no cross-model(scanner-side — Grok 고위험 예약 미소환).

## [판정 기록 (조사→구현 중 정정된 것)]
- **P9 철회**: market_breadth(시장 폭)와 kospi_regime(지수 추세)은 이원화가 아니라 **직교 신호**(coder 반증).
  진짜 중복 = kospi_regime(ma20) vs quant/market_regime(5-factor trend) — order-path·소유권 걸침 → S3 canonical
  판정으로 귀속.
- **theme 배선(P구 W2-b④)**: MarketContext에 market-wide theme 필드 부재 + ThemeHeat와 의미 불일치 → 스키마
  소유 결정 필요. S3의 `PULLBACK_MOMENTUM_LEADER` "테마 대장주" 게이트와 결합 설계로 귀속.

## [남은 위험 요소 — 전건 귀속]
| # | 위험 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | regime canonical 미판정(kospi_regime vs market_regime trend) | S3 결정핵 설계에서 canonical 확정·단일화 | S3 |
| 2 | theme_cluster 미배선(테마 대장주 게이트 없음) | S3 눌림목 스캔의 테마 1등 게이트와 결합 설계(스키마 필드 신설 포함) | S3 |
| 3 | LevelZone.tf = max-멤버 규칙(majority 아님) · vol 창 literal 20 · 리샘플 버킷 커버리지 | S3 매트릭스 소비자 배선 시 계약 재확인·파라미터화 | S3 |
| 4 | MinuteBar 분 라벨 관례(시작분/종료분) 미확정 → 60m/240m 경계 ±1분 | 실봉 probe로 확정(look-ahead는 어느 관례든 불가 — 검수 확인) | S3(소비 배선 전) |
| 5 | DataQuality.stale_symbols 필드명 거짓말 codify(legacy byte-compat 우선) | candidate 스키마 차기 rev에서 필드 분리 | S4(스키마 승계) |
| 6 | validate_state.py PATH_IMPACT가 구 경로 참조(재배치된 안전/학습 경로 거버넌스 미커버) | **owner 승인 대기**(aibrain 엔진 보호 대상 — 자율수정 금지) → 승인 시 PATH_IMPACT 갱신+manifest 재생성 | 승인 대기 |
| 7 | KIS_QUOTE_* rate 실한도 미측정 | probe 신설·**평일 장중에만 실행**(측정 4항 — research §1) | 독립 probe(다음 평일) |
| 8 | pre-existing order_loop 3-fail(HEAD 재현·fake transport 404·날짜 민감 의심) + 주말 네트워크 33-fail | 근본조사 별도 트랙(candidate_loader date-bug 동류 가능성) | 별도 조사 트랙 |
| 9 | v3_trader/feed/__init__ 재-export 잔재·docstring 구경로 참조 ~40건 | S4 러너 통합·S7 청산에서 제거 | S4/S7 |
