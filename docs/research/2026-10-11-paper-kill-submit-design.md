# 모의 계좌 kill 경로 · `SUBMIT=0` 규칙 — 설계 노트 (2026-10-11, 2a → 리드 97 검토용)

> 리드 결정(2026-10-11): ⓐ 모의 계좌 kill 경로는 `SUBMIT=1` 전에 배선 ⓑ 멈춤 수단 = kill, `SUBMIT` 은 첫 기동 전용 — 보유 중 `SUBMIT=0`
> 부팅은 사유 코드와 함께 거부. 이 노트는 "사람 파이프 편입 vs runtime kill 이 모의 venue 에도 집행됨을 증명 + execd `set_kill` 배선" 중
> 무엇이 정본(ARCHITECTURE 집행 소유권)에 맞는지 코드 근거로 답한다. 읽기 전용 조사, 코드 변경 0. 런북 = `2026-10-11-paper-keyday-runbook.md`.

## 1. 지금 kill 이 흐르는 길 (코드)

| 단계 | 어디서 | 계좌별? | 모의 계좌에 닿나 |
|---|---|---|---|
| 명령 입구 | 데스크 명령 경로만(KILL_ACTIVATE·PAUSE·RELEASE·RESUME·RECONCILE, `surface_http/command.rs:114-138`). 계좌 = 시장별 하나(`market_account(market)` = shadow_config `accounts` ∩ `--human-account`, `:1063-1080`). stockctl 은 drain·stop·reconcile 뿐(`bin/stockctl.rs:275`) | 시장 단위 | **아니오** — KR 시장 = `KR-SHADOW-1` |
| 사람 파이프 | runtime 이 `--human-account` 목록만 받음, 그 밖은 "account is not served by this runtime's human pipe"(`human_ipc.rs:109-127`). 생성기는 `markets.<code>.account_id` 만 넣음(`deploy.rs:1874-1878`) | 계좌별 | **아니오** |
| 기록 | runtime `apply_human` 이 `kill_switch`·`human_account_control` 행을 `runtime.sqlite` 에 씀(`service/durable/control.rs:228-325`, ServiceKind::Runtime 만) | 계좌별 | 행이 생길 수 없음 |
| runtime 승인 | 새 BUY 는 `kill_view(conn, order.account_id())` 가 Engaged·Unreadable 이면 거부(`execution/runtime.rs:141-154`, `execution/view.rs:62-64`) | 계좌별 | 행만 있으면 **예**(모의 intent 도 같은 승인) |
| 대기 매수 취소(§5-8) | 러너가 매 틱 모든 계좌(모의 포함 `runner.rs:5608-5627`, 편입 `:3519`)의 kill 을 읽어 `on_kill`(`runner.rs:7489-7520`) → 그 계좌 열린 lot 의 작동 중 매수 취소 `KILL_RESTING_BUY`(`manage.rs:2982-3016,9490-9534`), 청산은 그대로 | 계좌별 | 행만 있으면 **예** |
| execd 재검증 | preflight check 1: kill 이면 새 BUY/ADD 거부, 보호 SELL/REDUCE 는 경고와 통과(`stock-execution/src/preflight.rs:1464-1487`). 입력 = `ShadowExecutionAdapter.kill` — **시장 venue 하나에 래치 하나**(`shadow_adapter.rs:837,1496-1500`), 모의 preflight 도 같은 함수로 읽음(`:1466-1469`). `set_kill`(`:852-856`) 호출처 0 → 늘 Clear | **아니오(venue 단위)** | 아니오 |

결론: runtime 쪽 집행(승인 거부·대기 매수 취소)은 이미 계좌별이고 모의 계좌를 포함한다. 막힌 곳은 **입구 두 개**(사람 파이프 미서비스, 데스크
명령의 시장=계좌 하나)와 **execd 재검증**(venue 단위 래치, 미배선)이다.

## 2. 정본 대조

- ARCHITECTURE §5-2(목표): "kill 상태는 계좌별 행으로 `state/runtime.sqlite`(single writer = `stock-runtime`)가 소유하고 각 계좌 루프는 자기
  행만 본다" → kill 의 **진실은 runtime.sqlite 의 계좌 행 하나**. 두 번째 사본을 만들지 않는 쪽이 맞다.
- §5-8: kill 시 ACK 된 미체결 신규위험 주문도 노출 — resting BUY 전량 취소(집행 FSM 소유) → 이미 runner `on_kill` 이 함.
- 프로세스 표(§3, `stock-execd` 행): "집행 안전 재검증" → execd 가 보내기 직전 kill 을 다시 본다(지금 빠진 것).
- §5-9: 판독 불가 = 신규 위험 차단(`KillView::Unreadable` = 차단, `view.rs:54-63`).
- 리드 결정 2026-10-11 '주문 경로 하나·어댑터 교체': kill 은 공통 층 — Shadow·모의가 같은 경로.

→ 두 선택지는 대안이 아니라 **둘 다 필요**하다: 사람 파이프가 모의 계좌를 받지 않으면 kill 행 자체가 생길 수 없고(증명할 대상이 없음),
execd 재검증은 승인 뒤·전송 전 틈(감사 지적: kill 직전 승인된 BUY 가 취소보다 먼저 나갈 수 있음)을 닫는다.

## 3. 제안

**ⓐ-1 입구(필수, 작음)**
1. 생성기: `[[paper]]` 계좌마다 `--human-account <account_id>` 추가(`deploy.rs:1874-1878` 옆) — stockctl 의 계좌 검사도 같은 목록을 쓴다
   (`stockctl.rs:34-39`). 골든: `deploy` 시험에 모의 선언 시 runtime_args 에 `KR-PAPER-1` 이 있음.
2. 명령 입구 — 둘 중 리드 선택:
   - (권고) **stockctl `kill`·`release`·`pause`·`resume` 동사**(`--account` 필수, drain·stop·reconcile 과 같은 감사 경로: 운영자 SID 서명 →
     stock-human → 사람 파이프 → `apply_human`). 데스크 화면 변경 없이 운영 안전선 확보 — 내 레인(stock-host bin) 안.
   - 데스크 모의투자 탭에 그 계좌 명령 행 추가(`command.rs` 의 계좌 결정을 시장 → 계좌로 넓힘 + UI) — 5a 레인, 뒤에.
3. 증명 시험(runtime 집행이 모의 계좌에도 그대로): kill 행 `KR-PAPER-1` → ① 모의 BUY 승인 거부("new risk requires fresh reconcile and
   disengaged kill") ② 열린 모의 lot 의 작동 중 매수에 `KILL_RESTING_BUY` 취소 요청 ③ 같은 lot 의 보호 매도는 계속 ④ `KR-SHADOW-1` kill 은
   `KR-PAPER-1` 을 막지 않음(계좌 독립, 역도 같음).

**ⓐ-2 execd 재검증(필수 — '미배선 = 완료 아님')**
- 래치를 **계좌별**로: `ShadowExecutionAdapter` 의 단일 `kill` → 계좌 → `KillState`, check 1 이 그 intent 계좌의 상태를 받게
  (`market_inputs` 에 계좌 인자, Shadow·모의 공통). 시장 단위 래치는 한 계좌 kill 이 같은 시장의 다른 계좌를 막는 오류라 남기지 않는다.
- 상태의 출처 — 둘 중 리드 선택:
  - (권고) **읽기 통과**: execd 가 새 위험 preflight 직전 `runtime.sqlite` 를 읽기 전용으로 열어 runtime 과 **같은 함수**
    `control::kill_view(conn, account)` 로 그 계좌 행을 읽는다. 진실 하나·사본 0·스키마 변경 0. 판독 실패 = Engaged(§5-9). 비용 = 색인
    조회 1회. 선례: 데스크(stock-surface)가 이미 runtime.sqlite 를 읽기 전용으로 읽어 kill 을 보인다(`surface_http/safety.rs:13`).
    단점: execd 가 runtime 스키마를 읽는 결합(같은 릴리스 번들로 함께 배포되므로 세대 어긋남은 부팅 검사가 막음).
  - 사본 전달: runtime 이 kill 행을 쓸 때 같은 트랜잭션으로 `Wire` 메시지(계좌·revision·engaged)를 execution 외부함에 넣고(사람 handoff 와
    같은 길 `control.rs:327-370`), execd 가 계좌별 래치로 적용. execd 재시작 뒤에도 유지하려면 execution.sqlite 에 보관(세대 증가) 또는
    runtime 이 접속 때 현재 행을 다시 보냄 — 일이 더 크고 사본이 생긴다.
- 시험: ① kill 뒤 이미 승인돼 execd 에 있는 모의 BUY(아직 안 나감) → check 1 `KILL_ENGAGED`·POST 0(감사 추가안 2-④의 '의도적 실패'가
  통과로 바뀜) ② 같은 상태의 보호 매도 → 경고(`Warn::KillRiskReducingOnly`, `preflight.rs:1485`)와 POST 1 ③ runtime.sqlite 판독 실패 → 새 BUY 거부, 보호 매도 통과
  ④ `KR-SHADOW-1` kill 이 `KR-PAPER-1` BUY 를 막지 않음.

**ⓑ `SUBMIT=0` = 첫 기동 전용**
- 규칙: `KIS_PAPER_SUBMIT=0` 으로 열린 모의 venue 는 그 계좌에 **보유가 없을 때만** 정상. 보유 판정 = ① 부팅 때 execd 자기 장부(execution.sqlite:
  그 계좌의 순체결 수량 > 0 또는 종결되지 않은 주문) ② 첫 신선한 브로커 잔고(`VTTC8434R` `hldg_qty > 0`).
- ①이 참이면 venue 를 열지 않는다: `DISABLED` + 새 사유 코드 `PAPER_SUBMIT_OFF_WITH_HOLDINGS`("보유 중에는 SUBMIT=0 으로 띄우지 않는다 —
  멈춤은 kill") — Shadow 는 계속(U5b 원칙). ②가 참이면(장부엔 없는데 브로커에 보유) venue 결함으로 같은 코드를 `degraded` 에 싣고 운영자에게
  넘긴다(전송은 원래 0). 둘 다 데스크 모의투자 탭·`paper_venue_status.json` 에 그대로 보인다.
- 왜 '보호 청산만 허용' 이 아닌가: `SUBMIT=0` 은 "프로세스 밖으로 0"(템플릿 계약 `env/kis-paper.env.example`, check 5 `PAPER_AUTHORITY_MISSING`
  `preflight.rs:1703-1718`)이라 그 의미를 바꾸지 않고, 보유 중 멈춤은 보호 청산을 살려 두는 kill(check 1 통과)로 한다 — AGENTS §2 와 맞음.
- 시험: 장부 보유 + `SUBMIT=0` → DISABLED `PAPER_SUBMIT_OFF_WITH_HOLDINGS`·Shadow READY · 장부 0 + 브로커 보유 + `SUBMIT=0` → degraded 같은 코드 ·
  장부 0 + 브로커 0 + `SUBMIT=0` → 지금 동작(ENABLED·주문 능력 없음) 그대로.
- 문서: `plan/LIVE.md:34` 되돌리기 = "보유가 있으면 kill(보호 청산 유지), `SUBMIT=0` 은 보유 0 일 때만"(리드 검토 뒤).

## 4. 작업 순서 (승인 뒤, worktree `C:/t/2a-paper` → 리드가 준 cargo 슬롯에서 본선 공유 `rust/target`)

1. ⓐ-1 생성기 `--human-account` + stockctl 동사 4개 + 시험(deploy·stockctl·runner 증명 4건).
2. ⓐ-2 계좌별 래치 + 출처(리드 선택) + 시험 4건.
3. ⓑ 사유 코드 + 부팅·첫 잔고 판정 + 시험 3건.
4. ⓒ `verify_repo.py` `step_rust` 에 `cargo test -p stock-broker-kis --features order` · `cargo test -p stock-host --features kis-paper-order
   --test paper_execution --test shadow_config --test execd_driver` 추가 + 슬롯에서 1회.
5. 감사 추가안 P2~P3(런북 §6) — 같은 시험 파일이라 1~3 뒤 같은 브랜치에서.
6. 원화 NAV(stock-broker-view, 별도 커밋): `holdings_krw` = 국장 평가 + 미장 평가 × 환율(환율 못 쓰면 미장 보유가 있을 때도 `FX_UNUSABLE`),
   과거 `capital_samples` 는 `snapshot_history` 포지션으로 파생값만 재계산(원 스냅샷 불변).

리드에게 물을 것: ⓐ-1 입구(stockctl 동사 권고 vs 데스크) · ⓐ-2 출처(읽기 통과 권고 vs 사본 전달).
