# IMP-90-FAULT-SOAK — FAULT / RECOVERY / 5-DAY SOAK 구현 사양

## 목적

평소 happy path가 아니라 고장난 상태에서 잘못 거래하지 않는지 증명한다.

## 1. FaultHarness

    pub enum Fault {
        ProviderTimeout(CapabilityId),
        ProviderMalformed(CapabilityId),
        ProviderConflict(CapabilityId),
        FeedGap(SourceId),
        BrokerReadTimeout,
        BrokerAmbiguousSubmit,
        BrokerCancelTimeout,
        DuplicateEvent(EventId),
        OutOfOrderEvent,
        SqliteLocked,
        SqliteCorrupt,
        WriterLeaseLost,
        ProcessCrash(ServiceId),
        DiskLow,
        CpuPressure,
        MemoryPressure,
        ClockSkew(Duration),
        NetworkDisconnect,
    }

fixture에서 특정 engine_delivery_seq 직전에 fault 주입.

## 2. 기대 상태를 먼저 선언

예:

    FaultExpectation {
      new_risk: Blocked,
      protective_actions: ContinueIfPossible,
      reconcile: Required,
      affected_capabilities: [...],
      unrelated_strategies: Continue,
      duplicate_orders: 0,
    }

test가 실행 결과를 이 기대와 비교.

## 3. provider fault

테스트:
- timeout
- malformed
- 429
- auth
- fallback conflict
- flapping

필수:
- 관련 capability만 degrade
- open position protection unaffected where unrelated
- stale age reset 금지
- recovery hysteresis

## 4. broker fault

- read timeout
- submit timeout
- ambiguous submit
- fill stream disconnect
- auth expiry

Ambiguous submit:
- UnknownRecovery
- reconcile
- no blind retry

## 5. DB fault

- locked database
- truncated WAL
- schema mismatch
- corrupt page
- lease takeover

execution DB corruption:
- broker snapshot reconcile 가능/불가능 범위 구분
- new risk fail-close

## 6. process crash

주입 지점:
- reservation commit 전
- reservation+intent commit 후 broker send 전
- broker send 후 ack 전
- partial fill 후
- cancel request 후
- deployment activation 중

restart 후 expected state 비교.

## 7. resource pressure

Memory:
- optional cache pressure
- huge Arrow batch
- scan queue burst

CPU:
- full scan storm

Disk:
- Parquet write failure

Pressure 정책:
- P4/P5 먼저 degrade
- P0/P1/P2 SLA 유지
- Critical이면 new risk block

## 8. clock fault

- +30 sec jump
- -30 sec jump
- suspend/wake
- NTP unhealthy

duration deadline은 monotonic이라 영향 없어야 함.
wall-clock PIT는 health flag와 같이 기록.

## 9. network fault

- provider/broker 동시에 drop
- reconnect
- DNS failure
- interface change

reconnect storm이 duplicate subscription/order를 만들지 않는지 검사.

## 10. soak 시작 전 조건

5일 soak는 다음이 green일 때만:
- targeted fault suite PASS
- resource benchmark PASS
- old Python trading path off 예정 경로 검증
- metrics/alerts ready
- log retention enough
- ReleaseBundle fixed

## 11. soak metric

매 1~5분:
- RSS
- private commit
- nonpaged/paged process-independent host metric where useful
- CPU
- queue depth
- Arrow buffers
- cache bytes
- open file handles
- threads/tasks
- provider requests
- websocket subscriptions
- DB WAL size
- Parquet bytes
- orphan child count
- decision latency p95/p99
- PM/execution deadline misses
- reconnect count
- errors by code

## 12. memory slope

단순 시작/끝만 보지 않는다.

    slope_mb_per_hour
    peak_rss
    p95_rss

acceptance:
- linear unbounded growth 없음
- bounded cache expected sawtooth 허용
- known market-session spikes는 evidence로 설명

## 13. 5-day incident rule

soak 중:
- process crash
- unexplained memory growth
- duplicate order
- state corruption
- deadline miss above budget

발생하면 soak clock reset 여부를 명시.
핵심 safety failure는 반드시 reset.

## 14. restore drill

soak 도중/후:
- backup generation 선택
- temp root restore
- state/replay
- broker reconcile mock
- decision hash 검증

## 15. soak report

    SoakReport {
      release_bundle_id,
      started_at,
      ended_at,
      host_fingerprint,
      max_rss,
      rss_slope,
      deadline_misses,
      duplicate_orders,
      incidents,
      restarts,
      orphan_processes,
      result,
      evidence_refs,
    }

## Acceptance

- 5일
- linear memory growth 0
- orphan worker 0
- duplicate order 0
- unexplained reconcile divergence 0
- PM/execution SLA budget PASS
- restart recovery PASS
- backup restore replay PASS
- alert/incident evidence complete

## 금지

- 중간에 binary rebuild하고 같은 soak로 계속
- 오류 로그 삭제 후 PASS
- system reboot를 "환경 문제"로 제외
- metrics 없는데 안정적이었다고 주장
