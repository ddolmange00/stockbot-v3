# stockbot/ — 단일 패키지 트리 조감

봇의 전 코드가 이 패키지 하나에 있다. **폴더 순서 = 매매 흐름 순서**다: 아래 표를 위에서 아래로 읽으면
데이터가 후보 → 시나리오 → 진입 → 주문 → 관리 → 측정 → 표시로 흐르는 순서 그대로다.

```
shared(기저) → market_data·structure·markets(데이터·구조·시장) → strategies(탐지·랭킹) → scenario(진입 계약서)
  → entry(활성화·감시·확인) → position(스탑·트레일·익절) → learning(저널·측정) → analysis(분석·조언)
  → surface(데스크 수집기·알림 sink) · app(세션 시계·모드 파티션)
```

매매 판단·주문·집행·포지션 장부의 정본은 Rust(`rust/stock-host`·`stock-strategy`·`stock-position`·
`stock-execd`)다. 이 패키지의 판단 계층(`strategies`·`scenario`·`entry`·`position`)은 아직 Rust 로 옮기지 않은
측정·분석·표시 스캔 소비자가 남아 있어 남은 것이며 매매 권한이 없다(STR-25 이관 진행 중). 구 러너·주문 경로·
구 데스크(9101)와 그 export·`execution` 패키지는 삭제됐다.

## 14 패키지

| 폴더 | 역할 | 파일 수 | 대표 진입 모듈 |
|---|---|---:|---|
| `shared/` | 계약·경로 SSOT·원자 IO·순수 quant 커널·KIS 읽기 스택 (상위 의존 0) | 72 | `shared/paths.py` · `shared/contracts/candidate_schema.py` |
| `market_data/` | 시장 무관 봉 집계·무결성·지표·레짐·breadth | 15 | `market_data/bar_integrity.py` · `market_data/market_context/market_breadth.py` |
| `structure/` | 스윙·멀티TF 레벨 존·추세선 (지지·저항 좌표) | 12 | `structure/level_map.py` |
| `markets/` | 시장별 외부 소스·달력·세션·호가단위·왕복 비용 (`kr` 51 · `us` 41) | 103 | `markets/kr/sources/krx_universe.py` · `markets/us/sources/nasdaq_universe.py` |
| `strategies/` | 엔진 레지스트리·탐지 엔진·스캔→진입 매트릭스·랭킹·등급 | 92 | `strategies/matrix.py` · `strategies/engine_registry.py` |
| `scenario/` | 시나리오 템플릿·trade_plan·매처·큐·인테이크·무효화·rescue | 13 | `scenario/scenario_queue.py` · `scenario/trade_plan.py` |
| `entry/` | 활성화 → 감시(watcher) → 확인 → 밴드·사다리 → 진입 결정 | 18 | `entry/entry_decider.py` · `entry/activation/activation_engine.py` |
| `risk/` | 진입 판정 입력 모델·포트폴리오 게이트 함수(측정 소비자용) | 3 | `risk/models.py` · `risk/portfolio_gates.py` |
| `position/` | 보유 관리 계약·Rust 미이식 레버/TP 변조(`STRATEGY.md` 미정의 — 대표님 결정 대기, 결정기는 Rust) | 7 | `position/models.py` · `position/conviction_modulate.py` |
| `portfolio/` | 자본곡선(측정)·토스 계좌 원장 판독 | 3 | `portfolio/equity_curve.py` · `portfolio/toss_account_ledger.py` |
| `learning/` | 저널·청산 귀속·forward 측정·통계 프리미티브 | 23 | `learning/exit_attribution/closed_trade_builder.py` · `learning/measurement/` |
| `analysis/` | 종목 분석 정본·데스크 생산자·LLM 해석 | 62 | `analysis/produce_company_analysis.py` · `analysis/session_brief.py` |
| `surface/` | 데스크 수집기(`desk_sections`)·owner 요청 원장·텔레그램 sink | 10 | `surface/desk_sections/build.py` · `surface/owner_requests.py` |
| `app/` | 세션 시계·모드 파티션(구 스캔 조립은 2026-10-04 삭제) | 5 | `app/runtime/idle_policy.py` · `app/runtime/run_mode.py` |

합계 442개 `.py`(각 패키지 `__init__.py` 포함). 각 폴더의 `README.md` 가 그 폴더의 모듈·계약·상태 파일을 담는다.

## 의존 방향 (단방향 · `tests/unit/test_process_boundary.py` 가 강제)

`shared` ← 나머지. 코어는 표면을 import 하지 않는다(`surface/telegram` 알림 sink 는 예외). 데스크 수집기·텔레그램
sink 는 order-path(`execution`·`risk`·`app.runtime` — 세션 시계 `idle_policy` 만 예외)를 직접·전이적으로
import 하지 않고, 수집기는 거기에 더해 스캔·시나리오·진입·포지션·포트폴리오 그래프도 금지다. 데스크(Rust)는
원천 저장소를 직독하고, 운영 명령은 Rust `/api/v1/commands` 로만 들어간다(Python 요청 마커 경로는 삭제).

## 시장 축 (KR / US)

두 시장은 **같은 단계 패키지**를 탄다 — 스캔 → 후보 → 시나리오 → 진입 → 관리 → 측정. 시장별로 다른 것만 갈라진다.

| | KR | US |
|---|---|---|
| 시장 고유 코드 | `markets/kr/` | `markets/us/` + 각 계층의 `us_*` 모듈 |
| 세션 | 09:00~15:30 KST · 프리마켓 슬롯 06:30 | 22:30~05:00 KST(정규) |
| 스캔 시세 | KIS(paper + 시세 전용 2번째 키) | yfinance 일봉 원장 |
| 주문 계약 | Rust `stock-execd` | Rust `stock-execd` |
| 데이터 루트 | `data/{state,ledger,learning,observe}` (`shared/paths.py`) | `data/us/…` (`shared/us_paths.py`) |

자본은 원화 환산 통합 NAV 하나로 본다(목표 비중은 `../STRATEGY.md`).

## 안전 경계 (요약 — 정본은 `../ARCHITECTURE.md` §5)

- 발주 3중 게이트(`KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING`) — `TraderEnvGuard`, 기본 잠김.
- 발주·리스크·kill 의 정본은 Rust(`stock-execd`·`stock-runtime`)이고, 이 패키지에는 발주 경로가 없다.
  퇴역 모듈 이름은 `shared/legacy_retirement.py` `RETIRED_MODULES` 에 남아 컷오버 뒤 import 가 거부된다.
- 원장 쓰기는 `shared/utils/atomic_json.py` 의 fsync→replace, crash-only 복구.
- env 는 `load_env(명시 경로)` 만. 한 프로세스에 거래 가능 키 1종.

## 관련 문서

`../ARCHITECTURE.md`(구조 정본) · `../STRATEGY.md`(전략 정본) · `../PLAN.md`(열린 작업)
