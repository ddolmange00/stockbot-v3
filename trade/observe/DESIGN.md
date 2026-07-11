# trade/observe — 유니버스·데이터 수집·시장맥락 (흐름 1)

> S0 골격. 상세 설계(provider 계약·게이트 임계 근거)는 S1에서 채운다.

## 역할
매매 파이프라인의 눈. 유니버스 구성 → 데이터 수집(KIS·KRX·DART·Naver providers) → 데이터 품질·유동성
게이트 → cheap scout → 후보 유형 분류 → 시장맥락(regime·breadth·sector RS·theme) 산출. "무엇을 볼지"와
"볼 만한 품질인지"를 결정.

## 입력 → 출력
- 입력: 유니버스 seed(KRX 종목 + **strategy/ 워치리스트 강제 seed** — MASTER D2), 외부 시세/펀더멘털 API.
- 출력: 품질 게이트를 통과한 후보 원료 + 시장맥락(regime/breadth) → **strategy/** 가 소비(신호·랭킹 입력).
  인접 계약: observe는 "깨끗한 관측"까지만, 신호·점수 생산은 strategy 소유(역할 경계).

## 이주 소스 (engine/ 현 위치)
- `engine/discovery/` (~34) — `gates/`(data_quality_gate·universe_filter·cheap_scout_runner·stock_status)
  · `classify/candidate_type_classifier.py` · `orchestration/scan_orchestrator.py` · `providers/`(kis_*·krx_*·
  dart_client·naver_news 등 ~20 provider).
- `engine/market_context/` (~10) — kospi_regime·market_breadth·sector_rs·theme_cluster·market_context_builder.
- + `engine/shared/market_data/`(~4 → observe/market_data) · 피드 4종(v3_trader/execution/{kis_daily_records,
  kis_feed,kis_minute_feed}·feed/replay_feed → observe/feed, U7) · `engine/orchestration/scan_profile.py`(→ observe/scan_profile, U8).
- 대략 ~44파일. **S1-W1 이주 완료(경로): discovery→observe/{providers,gates,classify,orchestration} ·
  market_context·market_data·feed·scan_profile → trade/observe/*.**

## 불변식 / red line
- **데이터 품질 게이트**: stale·corrupt·유동성 미달·spread 과대는 하류 진입 전 걸러진다(쓰레기 거르기 우선).
- **look-ahead 금지**: 당일 partial 봉·미래 데이터로 관측 오염 금지(KIS NEWEST-FIRST index0 partial 처리 승계).
- regime = 소프트 prior 산출(방향 hard-veto 아님 — feedback-soft-gate-philosophy). 관측은 사실만, 판정은 하류.

## 귀속 스테이지
S1(수집·게이트·맥락 이주). 워치리스트 강제 seed 배선은 S2(D2)에서 observe universe 입력에 합류.

## 미해결 설계 질문
- 워치리스트 seed를 universe 구성의 어느 지점에 주입할지(universe_filter 이전 vs 이후 — 탈락 무관 합류
  보장이 목표) → S2에서 D2와 함께 확정.
