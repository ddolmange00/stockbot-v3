# stockbot/ — 단일 패키지 트리 조감

봇의 전 코드가 이 패키지 하나에 있다. **폴더 순서 = 매매 흐름 순서**다: 아래 표를 위에서 아래로 읽으면
데이터가 후보 → 시나리오 → 진입 → 주문 → 관리 → 측정 → 표시로 흐르는 순서 그대로다.

```
shared(기저) → market_data·structure·markets(데이터·구조·시장) → strategies(탐지·랭킹) → scenario(진입 계약서)
  → entry(활성화·감시·확인) → risk(단일 초크포인트) → execution(발주 유일 지점) → position(스탑·트레일·익절)
  → portfolio(자본·리밸런스) → learning(저널·측정) → analysis(분석·조언) → surface(표시) · app(러너)
```

## 16 패키지

| 폴더 | 역할 | 파일 수 | 대표 진입 모듈 |
|---|---|---:|---|
| `shared/` | 계약·경로 SSOT·원자 IO·순수 quant 커널·KIS 읽기 스택 (상위 의존 0) | 64 | `shared/paths.py` · `shared/contracts/candidate_schema.py` |
| `market_data/` | 시장 무관 봉 집계·무결성/품질 게이트·지표·레짐·breadth | 24 | `market_data/bar_integrity.py` · `market_data/gates/data_quality_gate.py` |
| `structure/` | 스윙·멀티TF 레벨 존·추세선 (지지·저항 좌표) | 12 | `structure/level_map.py` |
| `markets/` | 시장별 외부 소스·달력·세션·호가단위·왕복 비용 (`kr` 67 · `us` 41) | 121 | `markets/kr/sources/krx_universe.py` · `markets/us/sources/nasdaq_universe.py` |
| `strategies/` | 엔진 레지스트리·탐지 엔진·스캔→진입 매트릭스·랭킹·등급 | 102 | `strategies/matrix.py` · `strategies/engine_registry.py` |
| `scenario/` | 시나리오 템플릿·trade_plan·매처·큐·인테이크·무효화·rescue | 14 | `scenario/scenario_queue.py` · `scenario/trade_plan.py` |
| `entry/` | 활성화 → 감시(watcher) → 확인 → 밴드·사다리 → 진입 결정 | 26 | `entry/entry_decider.py` · `entry/activation/activation_engine.py` |
| `risk/` | 리스크 단일 초크포인트·kill switch·진입 정지·포트폴리오 배분 | 10 | `risk/risk_engine.py` · `risk/kill_switch.py` |
| `execution/` | 주문 상태기계·OSM·reconcile·shadow 반사실 체결·KIS 발주 유일 지점 | 17 | `execution/order_state_machine.py` · `execution/brokers/kis_order_client.py` |
| `position/` | 보유 중 관리 — 스탑·트레일·피라미딩·익절·시간 손절·재시나리오 | 22 | `position/position_manager.py` · `position/stop_manager.py` |
| `portfolio/` | 자본 회계·자본곡선·core 리밸런스·레짐 플랜·외부 계좌 원장 | 14 | `portfolio/capital_accounting.py` · `portfolio/portfolio_rebalance.py` |
| `learning/` | 저널·청산 귀속·forward 측정·코호트·리플레이·개선 거버넌스 | 69 | `learning/exit_attribution/closed_trade_builder.py` · `learning/measurement/` |
| `analysis/` | 종목 분석 정본·데스크 생산자·LLM 어드바이저 | 63 | `analysis/produce_company_analysis.py` · `analysis/desk_trader_advisor.py` |
| `surface/` | 무키 표시 표면 — 대시보드·디스코드·텔레그램 sink·export·요청 마커 | 55 | `surface/dashboard/app.py` · `surface/surface_export.py` |
| `integrations/` | 조회 전용 격리 어댑터(토스) — 주문 endpoint 0 | 4 | `integrations/toss/read_only_client.py` |
| `app/` | 러너·루프·스케줄러·워치독·env 가드·절전 (프로세스 진입점) | 37 | `app/runner.py` · `app/runtime/orchestrator.py` · `app/scan/scan_orchestrator.py` |

합계 655개 `.py`(각 패키지 `__init__.py` 포함). 각 폴더의 `README.md` 가 그 폴더의 모듈·계약·상태 파일을 담는다.

## 의존 방향 (단방향 · `tests/unit/test_process_boundary.py` 가 강제)

`shared` ← 나머지 15개. 코어는 `surface/discord` 를 import 하지 않는다(러너 headless 가동 — `surface/telegram` 알림 sink 는 예외로 코어가 주입받아 쓴다). 무키 표면은 order-path(`execution`·`risk`·`app.runtime`·`app.runner`·`app.scan.scan_runner`·`app.scan.scan_orchestration`)를 import 하지 않고, 대시보드는 거기에 더해 `app.scan` 전체와 `scenario.scenario_queue` 도 금지다(read projection). 표면→코어는 요청 마커 파일(`surface/surface_requests.py`), 코어→표면은 export 스냅샷(`surface/surface_export.py`) 하나씩만 지난다. `integrations/toss` 는 주문 그래프와 상호 import 0.

## 시장 축 (KR / US)

두 시장은 **같은 단계 패키지**를 탄다 — 스캔 → 후보 → 시나리오 → 진입 → 관리 → 측정. 시장별로 다른 것만 갈라진다.

| | KR | US |
|---|---|---|
| 시장 고유 코드 | `markets/kr/` | `markets/us/` + 각 계층의 `us_*` 모듈 |
| 세션 | 09:00~15:30 KST · 프리마켓 슬롯 06:30 | 22:30~05:00 KST(정규) |
| 스캔 시세 | KIS(paper + 시세 전용 2번째 키) | yfinance 일봉 원장 |
| 주문 계약 | KIS 국내 | KIS 해외(`app/us_order_runner.py`, 현재 미기동) |
| 데이터 루트 | `data/{state,ledger,learning,observe}` (`shared/paths.py`) | `data/us/…` (`shared/us_paths.py`) |

자본은 원화 환산 통합 NAV 하나로 본다(목표 비중은 `../STRATEGY.md`).

## 안전 경계 (요약 — 정본은 `../ARCHITECTURE.md` §5)

- 발주 3중 게이트(`KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING`), 기본 잠김.
- 리스크 단일 초크포인트 `risk/risk_engine.py` · 발주 유일 지점 `execution/`.
- 원장 쓰기는 `shared/utils/atomic_json.py` 의 fsync→replace, crash-only 복구.
- env 는 `load_env(명시 경로)` 만. 한 프로세스에 거래 가능 키 1종.

## 관련 문서

`../ARCHITECTURE.md`(구조 정본) · `../STRATEGY.md`(전략 정본) · `../PLAN.md`(열린 작업)
