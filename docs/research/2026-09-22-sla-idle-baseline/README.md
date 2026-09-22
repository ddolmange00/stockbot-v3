---
title: OPS-15 SLA idle baseline (runtime+execd under stockctl, debug build)
date: 2026-09-22
owner: OPS-15
kind: benchmark
---

# 2026-09-22 SLA idle baseline

계획이 아니라 **사실 원료**다(PROJECT_LAYOUT §4). 결론은 `plan/OPS.md` OPS-15 와 `rust/stock-runtime/src/sla.rs` `SlaBudget::v2` 가 소유한다.

## 실행

- 격리 플랫폼 `C:\ptench_sla`(state·`.deploy/{deployment.json,release-bundle.json,legacy-deployment/}`·`stockctl.toml`) — 실제 `stock-runtime.exe`/`stock-execd.exe` 다이제스트, 빈 legacy root, `--human-*` 파이프 포함. 시장 피드·전략 없음(idle).
- `stockctl start` 17:23 → `stockctl stop` 17:33 (KST). 샘플 간격 60 s, 11 샘플, 스팬 10.0 분. 빌드 = `cargo build` dev 프로필(debug=1), HEAD e531f36f.
- 원본 = `rust/stock-runtime/tests/fixtures/sla_idle_baseline_2026-09-22.json` (`soak_samples.sample_json` 그대로).

## 실측 (min / max)

| axis | min | max |
|---|---|---|
| rss_bytes | 10.95 MiB | 12.31 MiB (p95 12.26) |
| private_commit_bytes | 2.43 MiB | 3.21 MiB |
| decision_p95_ns (host.step, = `HOST_STEP_P95_NS`) | 0.33 ms | 0.86 ms |
| decision_p99_ns (host.step, = `HOST_STEP_P99_NS`) | 0.33 ms | 2.68 ms |
| queue_depth | 0 | 0 |
| wal_bytes | 0.32 MiB | 1.61 MiB |
| open_handles | 87 | 89 |
| threads_and_tasks | 3 | 6 |
| cpu_ppm | 0 | 2,278 (0.23 %) |

counters(마지막 샘플): duplicate_orders 0 · restarts 0 · reconnects 1(최초 연결 계수) · reconcile_divergences 0 · deadline misses 0.
incidents 7 = 전부 `ExplainedOperational`(첫 샘플 cpu 간격 없음, arrow/cache/parquet/provider/websocket 생산자 없음).

## 축 의미 (2026-09-22 정정, GPT-0056 P0-7)

- `decision_p95_ns`/`decision_p99_ns`/`queue_depth` 는 **호스트 서비스 루프**(`HostService::step` 소요, 호스트가 들고 있는 pending/unacked) 측정치다. `SlaBudget::v2` 가 고정한 세 숫자도 이 축이며, 보고서에서 `SlaAxis::Host`(`HOST_STEP_P95_NS`·`HOST_STEP_P99_NS`·`QUEUE_DEPTH`) 로 게시된다.
- `ARCHITECTURE.md` §2-b 의 POSITION(포지션 변화→intent)·REACTION(시장 변화→후보 재평가)·THROUGHPUT(전 유니버스 처리) 은 **이 벤치마크가 측정한 적 없다**. 각 축은 자기 metric(`POSITION_INTENT_LATENCY_NS`·`REACTION_LATENCY_NS`·`UNIVERSE_SCAN_LATENCY_NS`) 을 갖고 생산자가 없으므로 `NOT_MEASURED`/`NO_PRODUCER` 로 보고된다. 호스트 루프 백분위수를 이 세 축의 대체값으로 읽지 않는다.
- 게시 스키마 = `sla_report.v2`.

## 한계

- idle·debug 빌드다. 라이브 부하(시장 시간·provider·스트림) 벤치는 별도이며 `v2` 의 메모리 예산은 그때 재조정 대상.
- 10 분으로는 slope/24h drift 를 고정할 수 없다 → `v2` 는 `None`(NOT_FIXED) 유지, ≥24 h 실측 뒤 고정.
- `reconnects` 가 최초 연결을 1 로 세는 것은 sampler 정의(연결 false→true 전이) — 재연결 카운터로 쓰려면 첫 전이를 제외해야 한다(잔여).
