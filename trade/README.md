# trade — KR 단일 매매 파이프라인

**규칙 하나: 폴더 순서 = 매매 흐름 순서.** 각 폴더를 열면 그 단계가 무엇을 입력받아 어떤 결정을 내려 무엇을 내놓는지가 `README.md` 하나에 있다.

```
shared/   계약·수학·유틸·KIS 조회 — 모든 폴더의 아래(상위 import 0)         = 기저
observe/  유니버스·수집·시장맥락 → 후보 파일                                = 흐름 1
levels/   지지/저항 좌표 생산(소비처 재계산 금지)                            = 흐름 2
strategy/ 신호·랭킹·전략 부착 → 랭킹된 후보 + 시나리오 좌표                   = 흐름 3
entry/    시나리오 큐·활성화·감시·진입 결정                                  = 흐름 4
risk/     발주 직전 단일 초크포인트 + kill switch(fail-safe)                 = 흐름 5
execute/  브로커 발주 유일 지점(3중 게이트, 기본 잠김)                        = 흐름 6
manage/   스탑·트레일·사다리·익절·시간 손절                                  = 흐름 7
learn/    net-R 저널 → 귀인 → 측정·판정 → 다음 스캔 파라미터                  = 흐름 8
infra/    러너·스케줄러·크래시온리 영속·알림 sink·표면 export                 = 횡단
application/  분석·데스크·typed job 유스케이스 조립(주문 능력 0)              = 횡단
integrations/ 외부 브로커 조회 어댑터(토스, GET 전용)                         = 횡단
```

## 폴더

| 폴더 | 무엇을 하나 | 주요 진입 | 파일 수 |
|---|---|---|---|
| [`shared/`](shared/README.md) | 값객체·순수 수학·경로 SSOT·원자 쓰기·조회 전용 KIS | `paths.py` · `contracts/` · `quant/` · `utils/atomic_json.py` | 92 |
| [`observe/`](observe/README.md) | 수집·품질 게이트·스캔 펀넬 → `candidate.v1` | `orchestration/scan_orchestrator.run_scan` | 92 |
| [`levels/`](levels/README.md) | 멀티TF 지지/저항 존 병합 | `level_map.build_level_map` | 11 |
| [`strategy/`](strategy/README.md) | 디텍터·랭킹·전략 부착·진입 기하 | `matrix.resolve_row` · `trade_plan.build_trade_plan` | 103 |
| [`entry/`](entry/README.md) | 시나리오 큐·활성화·감시·진입 결정 | `scenario_queue.ScenarioQueueStore` · `entry_decider` | 28 |
| [`risk/`](risk/README.md) | 하드 블록·소프트 패널티·킬스위치·포트폴리오 게이트 | `risk_engine.RiskEngine.evaluate` · `kill_switch.KillSwitch` | 10 |
| [`execute/`](execute/README.md) | 주문 상태기계·브로커 발주·정합 대조 | `kis_order_client` · `order_state_machine` · `shadow_broker` | 11 |
| [`manage/`](manage/README.md) | 포지션 관리(스탑·익절·재평가·EOD) | `position_manager.PositionManager` · `stop_manager` | 21 |
| [`learn/`](learn/README.md) | 저널·귀인·코호트·리플레이·승격 판정 | `exit_attribution/` · `measurement/` | 55 |
| [`infra/`](infra/README.md) | 러너·루프·스케줄·표면 export·요청 마커 | `runner` · `runtime/observe_loop`·`order_loop` | 43 |
| [`application/`](application/README.md) | 종목분석·데스크·typed job 조립 | `produce_kr_company_analysis` · `refresh_desk_market_data` | 60 |
| [`integrations/`](integrations/README.md) | 토스 조회 전용 어댑터 | `toss/read_only_client` · `toss/sync_positions` | 4 |

## 계약·불변식 (개선 대상이 아니라 제약)

1. **발주 3중 게이트**: `KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`. 기본 잠김.
2. **리스크 단일 초크포인트**: 신규 진입은 `trade/risk/risk_engine.py`의 `RiskEngine.evaluate`를 반드시 지난다.
3. **발주 유일 지점**: `trade/execute` 한 곳(KIS order client). 토스는 조회 전용이라 주문 endpoint가 없다.
4. **kill switch는 fail-safe**: 상태를 못 읽으면 막는 쪽으로 판정한다. EXIT 경로를 ENTRY 게이트로 막지 않는다.
5. **후보 파일 ≠ 매수 신호**: `action`·`buy`·`sell`·`order_side`·`trade_eligible` 금지. 진입 권위는 in-process 시나리오 큐 하나다.
6. **SL은 올릴 수만 있다**(롱 기준). 손실 회피 목적의 스탑 확대 금지. 스탑 폭이 넓어지면 수량을 줄인다(1R 예산 고정).
7. **물타기는 계획된 사다리만**. 충동적 추가매수 금지(anti-martingale).
8. **좌표·net-R 단일 소유**: 가격 좌표는 `levels/`, net-R은 `learn/`에서만 생산한다.
9. **의존 방향 단방향**: `shared` ← 코어 ← 표면. 표면(`surface/`·`dashboard/`)은 주문 능력이 없고 export 스냅샷·요청 마커로만 코어와 만난다.
10. **LLM은 어드바이저**: 최종 BUY/SELL·스탑 무시·리스크 override 불가. 출력은 JSON 스키마 검증.

## 상태 파일·원장

경로 SSOT = `shared/paths.py`. 계층 = `data/state`(러너 상태·큐·마커) · `data/ledger`(체결·포지션·장부) · `data/learning`(측정·자본곡선) · `data/observe`(스캔 산출·표면 스냅샷) · `data/inbox`(owner 원본 PDF — 봇이 지우지 않고 `processed/`로만 옮긴다). 쓰기는 전부 `write_json`(fsync → replace) 원자 쓰기, 복구는 crash-only.

## 테스트

`tests/unit/`(평면, `test_<모듈>.py`) · `tests/integration/test_stock_desk_workflow.py` · fixture `tests/fixtures/`. 구조 가드 = `test_layer_boundary.py`(shared ↛ 코어) · `test_process_boundary.py`(코어 ↛ discord 표면, 표면·대시보드 ↛ 주문 경로, 토스 어댑터 격리).

```bash
.venv/Scripts/python.exe -m pytest tests/unit/test_process_boundary.py -q
```

## 알려진 한계

- 미장은 별도 코어 `us_trade/` 가 갖고 있다. 같은 골격이지만 코드 트리는 아직 합쳐져 있지 않다.

구조·프로세스 = `../ARCHITECTURE.md` · 전략 규칙·임계 = `../STRATEGY.md` · 작업 규칙 = `../DEVELOPMENT.md`.
