# us_flow/entry — U4 구현 계약 (미장 shadow 매매 v1)

> 2026-07-12. 근거 = 같은 폴더 research.md(실사·반증 정정)·전역 research §1(철학)·§4(prior).
> prior-first: 좌표/버퍼 상수는 출처 있는 값만(env 노출)·shadow 실측으로 조정.

## 목표 결과 (완료 시 사실로 확인 가능한 상태)

1. U3 후보 파일을 소비해 시드 전략 3종(S01/S02/S04 — research §4)의 **진입 시나리오**(널널한 1차 limit +
   2차 사다리[shared build_tranche_plan]·구조 손절·1R 사이징[shared size_long]·us_tick 정렬)를 만든다.
2. **shadow book**이 pending limit 의 touch-fill·stop/target/time-stop·SL 올리기만 불변식으로
   포지션 수명주기를 돌리고 crash-only 로 `data/us/state/us_shadow_book.json` 에 영속한다.
3. 체결/청산이 shared `TradeEvent` 계약(Market=NASDAQ/NYSE/AMEX)으로
   `data/us/ledger/counterfactual/trade_events-<date>.jsonl` 에 기록된다(KR 리더 소비 가능 형상).
4. `python -m us_trade.infra.us_shadow_runner --once|--loop` 가 end-to-end 실행된다(read-only 시세·
   주문 0·정규장 게이트·비정규장 tick 은 no-op 정직 로그).
5. 전체 pytest 실패 0·ruff clean·경계 테스트 재통과·KR 거동 무변경(승격 3종 diff 는 import 경로뿐 —
   전체 스위트가 pin).

## 파일 계획 (us_trade 신설 5 + 테스트)

| 파일 | 내용 |
|---|---|
| `us_trade/strategy/us_catalog.py` | US 시드 3종 레지스트리(독립 — U3 판정 동형): strategy_id·대상 candidate_types·playbook(기존 PLAYBOOKS 어휘)·진입 geometry 파라미터(1차 오프셋·사다리 깊이·stop 버퍼·target R·time-stop 세션수 — 전부 prior 출처 주석+env 오버라이드) |
| `us_trade/entry/us_scenario.py` | 후보(CandidateItem 형상 dict) → `UsScenario`: 시드 매칭 → 1차/2차 좌표(shared tranche_plan·us_tick round)·stop(구조)·qty(shared size_long·USD equity)·honest-None(좌표 불가 시 사유) |
| `us_trade/manage/us_shadow_book.py` | book 상태(pending/open/closed)·fill 모델(touch: last≤limit)·manage(stop last≤stop→청산·target·time-stop·SL raise-only)·UsCostModel 왕복비용 net·atomic 영속 |
| `us_trade/manage/us_trade_journal.py` | shared TradeEvent 조립·append-jsonl(KR 라이터 얇은 미러·경로 = data/us/ledger/counterfactual) |
| `us_trade/infra/us_shadow_runner.py` | CLI: env/가드/클라이언트·후보 로드→시나리오 등록(중복 방지)→tick(현재가 폴링→fill/manage→persist/emit)·--once/--loop(정규장 게이트) |
| tests | `test_us_catalog.py`·`test_us_scenario.py`·`test_us_shadow_book.py`(fill/stop/불변식 분기 전수)·`test_us_trade_journal.py`(KR 리더 round-trip)·경계 재통과 |

## 불변식 (비타협 — KR 동일)

anti-martingale(사다리 가격 내림·수량 비증가 — shared tranche_plan 이 구조 강제) · **1R 예산 =
plan-time 고정**(넓은 stop = 작은 qty — 단 stop 청산은 관측가라 갭관통 시 실현손실 ≥ 1R: 정직 모델,
집계 캡은 포트폴리오 거버너 + U5 게이트) · SL 은 올리기만 · 충동 물타기 없음(계획 사다리만) ·
롱온리 · limit-only(진입 fill 은 REGULAR 세션만 — fills_enabled) · 포트폴리오 거버너(gross ≤ 100%·
집계 at-risk ≤ 2% 기본 — plan 간 합산 상한) · 실주문 0(shadow — KIS 계좌 무접촉·read-only client).

## 경계

KR `trade/` 무접촉(승격 3종 커밋 외 diff 0) · 주문 TR 미배선 · 테스트 실키 0(stub) ·
data/ 쓰기는 러너 실행 시에만(테스트 tmp_path).

## 검증 명령

```bash
.venv/bin/pytest tests/unit/test_us_catalog.py tests/unit/test_us_scenario.py \
  tests/unit/test_us_shadow_book.py tests/unit/test_us_trade_journal.py \
  tests/unit/test_us_layer_boundary.py -q
.venv/bin/pytest tests/ -q && .venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/
```

## 완료 조건 / 잔여 귀속

목표 결과 1~5 + quant-reviewer(측정/look-ahead) + strategy-reviewer(사이징 파산위험·전제) 검수 +
README(완료 설명). 잔여 = research §5(P-U4-1 touch-fill 편향→분봉 슬라이스·P-U4-2 무인 방어→U5·
P-U4-3 Protocol 승격→U5).
