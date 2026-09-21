# IMP-60-HUMAN-OPS — HUMAN / OPS 구현 사양

## 목적

대시보드와 사람 명령은 trading core와 분리하면서도 결정 이유·상태·운영권한을 정확히 전달한다.

## 1. process

    stock-runtime.exe
    stock-execd.exe
    stock-surface.exe

surface 장애는 core trading을 멈추지 않는다.
execd 장애는 broker truth 관련 health를 내리고 신규 risk를 막는다.

## 2. Axum route target

예:

    Router::new()
      .route("/api/state", get(get_state))
      .route("/api/candidates", get(get_candidates))
      .route("/api/decisions/:id", get(get_decision))
      .route("/api/human-command", post(post_human_command))
      .route("/ws/market", get(ws_market))
      .with_state(app_state)

Surface는 broker client를 가지지 않는다.

## 3. HumanCommand

    pub struct HumanCommand {
        pub command_id: CommandId,
        pub actor: ActorId,
        pub kind: HumanCommandKind,
        pub target: EntityRef,
        pub expected_revision: u64,
        pub issued_at_ns: i64,
        pub expires_at_ns: i64,
        pub payload: HumanPayload,
    }

apply:

    if now > expires_at { reject(EXPIRED); }
    if current_revision != expected_revision {
        // 위험 증가·중립 = reject(STALE_COMMAND). 보호/축소(§4, IN-0037 요구4) = 통과하되
        // StaleObserved{stage, expected, current, at} 를 같은 원장 행에 기록(자동 재해석 0).
        if !kind.fail_safe_when_stale() { reject(STALE_COMMAND); } else { record_stale(); }
    }
    persist(command, RECEIVED);
    runtime.evaluate(command);
    persist(final_state, reason);

더블클릭/reconnect 재전송은 command_id idempotent.

## 4. 위험 증가 명령

ADD / new entry / kill release / live enable:
- latest state refresh
- expected revision
- explicit confirm
- actor auth
- approval event

위험 축소/kill activate는 더 fail-safe하게 허용 가능하되 audit 필수.

## 5. Human read model

카드 최소 필드:
- current state + revision
- strategy package/version/hash
- scenario id/revision
- decision reason
- why-not
- data quality/capability freshness
- capital denial
- broker order state
- protection coverage
- last contiguous feed seq
- last update age
- ReleaseBundle id

## 6. Arrow WS

시장맵 대량 델타:
- Arrow IPC batch
- bounded outbound queue
- per-client slow consumer limit
- slow UI 때문에 core producer block 금지
- snapshot + delta sequence
- gap 발생 시 client full snapshot request

## 7. Named Pipe

small control message:
- length-prefixed
- max frame bytes
- protocol version
- authenticated/local ACL
- runtime/execution pipe와 surface telemetry pipe 분리

oversized/corrupt frame은 process panic이 아니라 connection reject.

## 8. service lifecycle

    Starting
    Recovering
    Ready
    Degraded
    Draining
    Stopped

Runtime Ready 조건:
- schema migration done
- state recovered
- calendar loaded
- common truth health
- execd handshake

Execd Ready:
- credential health
- broker read
- reconcile
- execution mode loaded

## 9. startup order

PowerShell/runbook 목표:

    Start-Service StockExecd
    Wait-Health StockExecd
    Start-Service StockRuntime
    Wait-Health StockRuntime
    Start-Service StockSurface

실제 dependency direction은 구현 시 broker read/reconcile 요구에 따라 정본화.
"프로세스 떴음"을 Ready로 간주 금지.

## 10. graceful shutdown

    runtime:
      stop new risk
      enter Draining
      flush durable transitions
      handoff/reconcile pending execution
      release lease
      stop

    execd:
      stop new intents
      reconcile pending broker state
      persist
      release lease

surface 먼저 죽어도 core는 계속 가능.

## 11. orphan reaper

supervisor가 관리하는 child만 종료.
무조건 python/node kill 금지.

child metadata:
- owner service
- pid
- start time
- lease id
- heartbeat
- command hash

lease expiry + parent gone + ownership 일치할 때만 reap.

## 12. alerts

durable AlertRecord:

    Alert {
      alert_id,
      fingerprint,
      severity,
      incident_id,
      first_seen,
      last_seen,
      count,
      state,
      evidence_refs,
    }

Telegram은 sink.
전송 실패로 AlertRecord 삭제 금지.

## 13. incident

    Detected
    Contained
    Recovering
    Resolved
    Reviewed

Reviewed 전:
- regression/fault fixture 추가
- evidence bundle
- root invariant gap 기록

## 14. resource pressure

    Normal
    Pressure
    Critical

Pressure:
- research stop
- full scan throttle
- optional enrichment defer
- HOT/PM/execution 유지

Critical:
- new risk block
- reconcile/protection priority

## 15. Windows host

Production mode:
- sleep/hibernate 금지 또는 readiness fail
- service auto recovery
- reboot 후 old Python daemon 0
- Windows Time health
- low disk alert
- power profile evidence
- log/crash dump secret redaction

## 16. break-glass

최소 console:
- health
- activate kill
- pause new risk
- request reconcile
- controlled shutdown

kill release/live enable은 기본 break-glass에서 더 강한 confirmation.

## Acceptance

- stale HumanCommand reject
- double click idempotent
- surface crash core unaffected
- service start random order no premature Ready
- graceful shutdown pending order safety
- restart old daemon 0
- alert storm dedup
- slow WS client no trading blockage
- orphan reaper ownership test

## 금지

- surface direct DB write to runtime/execution DB
- UI string issued_by를 인증으로 사용
- dashboard provider direct fetch
- unbounded WS client queue
- raw DB edit를 정상 runbook으로 사용
