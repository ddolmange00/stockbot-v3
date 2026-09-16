# ARCHITECTURE — 한 페이지

> 코드가 1차 진실이다. 이 문서는 코드 대조 미러이며, 구조가 바뀌면 같은 커밋에서 갱신한다. 기준일 2026-09-14.

## 1. 파이프라인

```
Universe ─ 데이터 품질 ─ 유동성 하한 ─▶ Scan(검색식·스카우트·스페셜리스트) ─▶ Candidate(등급 A/B/C · 2단 라벨)
   ─▶ Scenario(진입·손절·목표·무효화 좌표, 큐 적재) ─▶ Entry(활성화 → 감시 → 확인 → 등급 → 사이징 → 리스크 → 결정)
   ─▶ Execution(shadow 반사실 체결 · live 는 KIS 단일 발주 지점, 기본 잠김) ─▶ Position(스탑·트레일·사다리·익절·시간 손절)
   ─▶ Journal(net R · MFE/MAE · 사유) ─▶ Learn(가설별 측정 · 주간 회고 · 월간 판정) ─▶ 다음 스캔 파라미터
```

- 후보 파일은 "오늘 감시할 계약서"이지 매수 신호가 아니다. 진입 권위는 in-process 시나리오 큐 하나다.
- 자리에 안 온 유효 후보는 워치리스트로 남고, 만료(논지 무효화·TTL)되면 지워진다.
- 전략 규칙·임계·사이징의 정본은 `STRATEGY.md`. 이 문서는 그것이 흐르는 관(管)만 적는다.

## 2. 프로세스

| 프로세스 | 진입점 | 역할 | 키 |
|---|---|---|---|
| trade 러너(단일) | `python -m stockbot.app.runner` (`scripts/restart_bot.py`) | KR 스캔 슬롯(06:30·08:00·09:06·10:00·11:30·16:10) + **US 주 스캔 슬롯 21:00**(NYSE 개장일만·`stockbot.app.us_scan_runner` 자식 프로세스로 격리 실행·산출 검증 후 done) + 시나리오 큐 + 진입·집행·관리·측정 + US shadow 계획 합성(in-process) + 표면 export | KIS(`env/trade.env`) + 시세 전용 2번째 앱키(계좌 없음) |
| 대시보드 | `stockbot.surface.dashboard.app` (uvicorn :9101) | export 스냅샷 직독 표시 | 무키 |
| 분석 워커 | `scripts/ops/stock_analysis_worker.py` | 종목 분석·keyless 요청 드레인(워치리스트·포폴 편입·리포트 인박스) + US 스캔 one-shot 호출(REGULAR/AFTER 슬롯 + PRE 러너-OFF 폴백 21:45 KST~, `stockbot.app.us_scan_runner`, yfinance) | 무키 |
| US 주문 러너 | `python -m stockbot.app.us_order_runner` | US live 주문 루프(REGULAR 세션 게이트). 별도 프로세스, 현재 미기동 | KIS 해외 |
| ~~discord 표면~~ | `stockbot.surface.discord.main` | **폐기 2026-09-16**(대표님 지시) — 운영 표면 = 대시보드 + 텔레그램. 코드·경계 테스트는 남아 있고 `scripts/restart_bot.*` 기동 목록에서 빠져 자동 기동되지 않는다 | 무키(`KIS_*` 전부 금지) |
| 토스 폴러 | `scripts/ops/toss_position_poller.py` | 계좌·보유 GET 전용 스냅샷 | `env/toss-readonly.env` |
| EOD 배치 | `scripts/run_*.py` (launchd/스케줄러) | 다이제스트·판정·코호트·보존 | 읽기 위주 |

러너 수명은 데스크 화면 ON/OFF 토글이 공식 런처에 위임해 소유한다. 데스크 기동은 러너를 켜지 않는다.

## 3. 경계 (테스트로 강제: `tests/unit/test_process_boundary.py`)

```
stockbot/
  shared/        기저 — 계약(contracts)·경로 SSOT·atomic 유틸·순수 quant 커널·KIS 읽기 스택 (상위 의존 0)
  market_data/   시장 무관 봉·품질 게이트·피처   structure/  레벨맵·지지저항   markets/{kr,us}/  소스·검색식·비용·달력·세션·틱
  strategies/    엔진 레지스트리·탐지 엔진·매트릭스·랭킹·등급
  scenario/      시나리오 템플릿·trade_plan·매처·큐·인테이크·무효화·rescue
  entry/ · position/ · risk/     활성화·watcher·사다리 · 관리·스탑·피라미딩 · 엔진·kill·allocator
  execution/ · portfolio/        주문표·OSM·reconcile·shadow 체결 · 원장·core book·자본곡선
  learning/ · analysis/          저널·귀속·측정·리플레이 · 종목분석·데스크 생산자·LLM 어드바이저
  surface/{dashboard,discord,telegram}   export·요청 마커·알림 sink·무키 표면
  integrations/toss/             조회 전용 격리 어댑터(주문 그래프와 상호 import 0)
  app/           러너·루프·스케줄러·워치독·env 가드·절전
  ▲ data/{state,ledger,learning,observe,inbox}  경로 SSOT = stockbot/shared/paths.py
```

- trade 코어 ↛ stockbot.surface.discord(러너는 headless 가동). surface ↛ execute·risk·infra.runtime·runner·scan_runner(무주문 능력).
- 표면→코어 = 요청 마커 파일만(`stockbot.surface.surface_requests`). 코어→표면 = export 스냅샷만(`stockbot.surface.surface_export`).
- `stockbot.surface.telegram` 은 프로세스가 아니라 코어가 주입받는 알림 sink(durable-before-notify).
- `data/inbox/` 는 owner 가 넣은 원본(리포트 PDF)이라 봇이 지우지 않는다(처리 후 `processed/` 이동만).

## 4. KR / US

| | KR (`markets/kr` + 공통 단계) | US (`markets/us` + 공통 단계, `us_*` 모듈) |
|---|---|---|
| 세션 | 09:00~15:30 KST · 프리마켓 슬롯 06:30 | 22:30~05:00 KST(정규) · CLOSE→REGULAR 등록 |
| 시세·주문 계약 | KIS paper + 시세 전용 키 | 스캔 시세 yfinance(일봉 원장 10년 백필) · 주문 계약 KIS 해외(미기동) |
| 고유 데이터 | 외국인·기관 수급, 공매도 잔고, 신용, DART, KRX | EDGAR(8-K·13F·FTD·N-PORT), breadth, 섹터(NASDAQ SSOT) |
| 장부 | shadow book + core book + 통합 자본곡선 | us shadow book + us core book |

두 시장은 같은 단계 패키지를 타고(스캔→후보→시나리오→진입→관리), 시장별 세부는 `markets/kr`·`markets/us` 와 `us_*` 모듈에 둔다.
자본은 원화 환산 통합 NAV 하나로 본다(목표 KR:US = 7:3, `STRATEGY.md`). US 단계 일치 심화 = `PLAN.md` S2-B.

## 5. 안전

1. 발주 3중 게이트: `KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`(기본 잠김).
2. kill switch(fail-safe) · entry pause(운영자 진입 정지) · daily loss 서킷. kill 은 **시장 교차 판독**이다 —
   파일은 KR·US state 루트에 하나씩(각 러너가 자기 루트에서 auto-trip) 두되 US 섀도우 진입은 둘 중 하나라도
   ACTIVE/손상이면 보류한다(구현 = `stockbot/risk/kill_switch.py` 단일 모듈, 경로 해석 = `resolve_kill_switch_path`).
3. 섀도우 진입 한도의 판정식·env 임계는 KR/US 공통이지만(`risk/portfolio_gates.py` +
   `load_portfolio_risk_limits`), **합산 NAV(KRW·FX 환산 · `portfolio/capital_accounting.py`)를 분모로
   소비하는 것은 US 등록 게이트뿐**이다 — KR 게이트는 아직 자기 장부만 본다(역방향 배선 = `PLAN.md` STR-2 잔여).
   환율 미확보/낡음은 분모 부재라 US 신규 진입을 보류한다(0·1.0 대체 금지).
4. 리스크 단일 초크포인트 `stockbot/risk/risk_engine.py` 의 `RiskEngine.evaluate`.
5. 발주 유일 지점 `stockbot/execution`(KIS order client 1곳). 토스는 `stockbot/integrations/toss` 조회 전용 allowlist(주문 endpoint 0).
6. env 는 명시 경로 `load_env(path)` 만. 한 프로세스에 거래 가능 키 1종. 비밀 값은 어디에도 출력하지 않는다.
7. 원장 쓰기는 fsync → replace 락(`stockbot/shared/utils/atomic_json.py`), crash-only 복구.

## 6. 데이터 계층

| 계층 | 내용 | 예 |
|---|---|---|
| `data/state` | 러너 내부 상태·큐·마커·정책 | 시나리오 큐, 유동성 하한, entry_pause, 토스 주문 이력(GET) |
| `data/ledger` | 체결·포지션·장부 원장(모드별 파티션) | shadow book, core book, 저널 |
| `data/learning` | 측정·자본곡선·샘플 | equity curve, 토스 P&L 샘플, 스코어카드 |
| `data/observe` | 스캔 산출·표면 스냅샷·감사 | candidates, surface snapshot, live_session_audit |
| `data/inbox` | owner 원본 자산 | 증권사 리포트 PDF |

## 7. LLM

Ollama 는 어드바이저다. 허용 = 뉴스·이벤트 해석, 설명문, ADD veto, EXTEND 검토. 금지 = 최종 BUY/SELL, 스탑 무시, 리스크 override,
데이터 stale 상태 승인. 출력은 JSON 스키마 검증, 불법 액션은 무시하고 로그만 남긴다.
