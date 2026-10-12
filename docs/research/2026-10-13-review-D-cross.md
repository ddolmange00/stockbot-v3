# 검수 D 교차 (주문·실행·모의·킬) — 33, 1차 문서 전 코드 직독 (2026-10-13 02:3x)

> 1차는 2a다. 1차 문서가 아직 없어서 오늘 모의 한 종목 시험 경로부터 코드로 직접 읽었다. 1차 문서가 나오면 대조해서 합치거나 고친다.
> 범위: KIS 모의 송신(`service/durable/chain.rs` `drive_broker`), 모의 venue(`execution/kis_venue.rs`), 가격 정렬, 관리 게이트 표(`composition/manage.rs` 모듈 문서), 킬.
> 표기: **확인** = 코드 줄을 봤다. **미확인** = 추론.

## 1. 결함

### D-X1 P1 — 보호 매도가 UNKNOWN이 되면 그 lot은 최대 10분 동안 손절 판단도, 데스크의 사람 보호 명령도 받지 않는다 (체크 7, F-4와 연결)

**위치 (확인)**
- `manage.rs:142`(게이트 표): `UNKNOWN_RECOVERY`는 보호·재량·축소·상향 네 열 모두 `UNKNOWN_RECOVERY`로 막힌다.
  - 사람 보호 명령(`on_protect`)도 보호 열에 속하므로 막힌다.
- 모의 해소는 둘 중 하나다:
  - 브로커 증거가 유일하게 맞으면 해소;
  - 아니면 `wait_or_escalate`(`kis_venue.rs:2301-2312`)가 `unknown_escalate_after_ns`가 지나서야 운영자 몫으로 넘긴다.
  - 운영 설정은 `unknown_escalate_after_ms: 600000`, 10분이다(`C:\stock\deploy\shadow_config.json` `paper`).

**무엇이 잘못되나**
- 모의 보호 매도 송신이 모호하게 끝나면(대기 시간 초과·연결 끊김), 그 lot은 최대 10분 동안 아무 판단도 받지 않는다.
- 그 사이 가격이 더 떨어져도 두 번째 매도는 나가지 않는다. 이것은 의도다(이중 매도 방지, 체크 5).
- 그런데 사람이 데스크에서 보호 명령을 눌러도 막힌다.
- 10분 뒤 운영자 몫이 되어도 알림은 데스크 화면뿐이다(F-4).

**고침 제안**
1. 보호 매도(SELL, 보호 원인)의 UNKNOWN은 운영자 이관을 짧게 한다. 예: 60 s(SB-48 기준값). 진입 매수는 10분 그대로 둔다.
2. UNKNOWN 보호 매도는 바로 알린다(SB-49).
3. 런북: UNKNOWN 중에는 데스크 명령이 듣지 않으니 KIS 화면에서 직접 확인하고 처리한다.
   - 직접 판 뒤에는 잔고 대조가 불일치로 그 종목의 신규 위험을 막는다(설계상).
   - 그 정리 절차도 런북에 적는다.

**확인 시험**: `a_protective_sell_left_unknown_is_escalated_within_the_protective_window`.

**오늘 시험 수칙**: 모의 매도가 UNKNOWN으로 보이면 기다리지 말고 KIS 화면으로 체결 여부를 확인한다.

## 2. 확인했고 결함이 없는 경로

| 경로 | 근거 (확인) | 판정 |
|---|---|---|
| 모의 송신은 intent당 평생 1회 | `chain.rs:1881-2120`: `PENDING` 시도를 자기 트랜잭션으로 먼저 커밋하고, 송신은 1회다. 재송신은 이 프로세스가 '떠나기 전 철회'를 증명한 경우만이고, 그것도 `BROKER_RESEND_WINDOW_NS` 안에서만 한다. 그 밖의 `PENDING`은 `UNKNOWN`이 된다 | 중복 없음 |
| 송신 직전 다시 판정 | 같은 함수: 재송신도 admit·preflight를 다시 거친다. would-submit 본문이 바뀌면 `WOULD_SUBMIT_PAYLOAD_CHANGED`로 거부되고 아무것도 나가지 않는다 | 결함 없음 |
| 가격이 호가단위에 맞음 (체크 9) | 진입: `plan.rs:3106`(Down)·`3203`. starter: `4035`·`4307`(Nearest). 손절: `stock-position/src/policies/mod.rs:607` `align_stop`(Down). 익절 지정가: `619` `align_limit`(Up). add 손익분기: `manage.rs:9434`(Up). 모의 본문은 원 단위가 아니면 거부한다(`kis_venue.rs:1175`) | 결함 없음 |
| 보호 매도 우선 | `driver.rs` `MAX_PAPER_SENDS_PER_TICK = 1`, 보호 청산·취소가 신규 위험보다 먼저. 계획 커밋도 청산 먼저(`runner.rs` `protective_first`) | 결함 없음 |
| 킬은 신규만 막음 (체크 16) | `kill_source.rs` 모듈 문서: preflight check 1은 BUY/ADD만 거부하고 보호 SELL/REDUCE는 통과. 킬을 못 읽으면 신규는 보류하고 보호는 통과. `manage.rs` `kill_step`: 걸린 매수만 취소(`KillRestingBuy`), 매도는 둔다 | 결함 없음 |
| 체결 중복 | 체결 id = 통지 필드. 재전달은 같은 id라 버려진다(`kis_venue.rs` 모듈 문서 "Fill identity") | 과다 집계 없음 |
| 통지 끊김 뒤 체결 | 끊김·첫 연결 때 일하던 주문은 일별 주문 행을 기다린다(`kis_venue.rs:1306-1336`). 행이 없으면 운영자 몫이다. 추측으로 체결을 만들지 않는다 | 결함 없음. 모의 서버가 행을 주는지는 `[U]` |

## 3. 읽지 않은 것 (1차 2a 문서와 대조할 것)

- `stock-execution` preflight 13개 검사 본문, `fill_model`, `stock-broker-kis` config·notice 파서.
- `kis_venue.rs`: `check_working` 판정 분기 전부, 취소 재시도(`CANCEL_NOT_SENT_LIMIT`).
- `safety.rs`, `human.rs`, Shadow venue(`shadow_adapter.rs`).
- 가격제한폭(상·하한가) 밖 지정가: KR 진입 지정가가 상한가를 넘는 경우 KIS가 거부하는지, 그때의 처리. **미확인**.
