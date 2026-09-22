# plan/OPS — 운영 (사다리 60 HUMAN/OPS · 90 FAULT/SOAK · 95 LEGACY RETIRE)

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 = `PLAN.md`. 설계 원문을 길이 때문에 요약하지 않는다.
> `[H]` 항목은 구 Python 러너·표면의 수리 요구다. S8 H(95)에서 구 경로가 꺼지면 소멸하며, **같은 요구가 신 경로에도 있으면 그 사다리 단의 acceptance 로 승계**한다(아래 각 항목에 승계 대상을 적었다). 구 경로를 살려 두고 고치지 않는다(IN-0011 §1-12).

## 5. OPS — 운영·표면

- [ ] OPS-7 `[100·C]` kill 파일 경로 split-brain 봉쇄(절대경로 또는 `KILL_SWITCH_PATH`) → 목표 = `state/runtime.sqlite` `kill_switch` 계좌별 행(single writer = stock-runtime, ARCH §5), 파일은 이관 전까지만.
- [ ] OPS-15 `[100·C]` 런타임 SLA 계측(`ARCHITECTURE.md` §2-b) — **생산자 실재(2026-09-22)**: `stock-host::observability` sampler → runtime.sqlite 세대 6 `soak_samples`/`alerts` → `health/sla.json`; `stock-runtime::sla::SlaBudget::v2`(2026-09-22 idle 벤치마크 → step p95 10ms·p99 25ms·queue 64·RSS 512MiB·private 512MiB·WAL 64MiB; slope/24h drift 는 ≥24h 실측 뒤). 잔여 = 라이브 부하 벤치(시장 시간)·slope/drift·알림 sink·execd 축·arrow/parquet/provider 카운터: 관리 틱이 풀스캔에 막히는지 POSITION/REACTION/THROUGHPUT 지연 → 우선순위·세션 엔진 입력. IN-0011 §18 = RSS/private commit/24h drift·events/sec·decision latency·scan latency·Arrow bytes·Parquet write volume·5일 선형 증가 없음.
  - bounded backpressure(IN-0014 P0-4): 모든 channel/queue 에 max messages 또는 max bytes · overload 정책 = P0 SAFETY/P1 EXECUTION/P2 POSITION drop 금지, scanner/research 는 coalesce/defer/drop · 같은 symbol market delta 는 최신값 coalesce · PM/execution 은 독립 queue·자원 풀 · queue depth/high-water/drop/coalesce 지표 · burst/flood fault test + RSS 상한 acceptance(90).
  - (IN-0021) 스케줄러 결정론: P4/P5 starvation budget = 최대 지연을 계측·표시(P0~P2 안전성 침해 금지), 병렬 실행이 매매 의미를 바꾸지 않음(같은 Tape·ABI·seed = 같은 intent 순서, STRATEGY §3-5 숨은 결합 5).
  - (IN-0042) 자원 저하 사다리: NORMAL → PRESSURE(research·full scan·optional enrichment 축소, HOT·PM·execution 유지) → CRITICAL(신규 위험 중단·보호/reconcile 최우선), OOM/저용량 직전 durable flush 1회.
  - (IN-0097) 성능 baseline: 대표 workload(8,500 D1 스캔·WARM 배치·HOT burst·PM tick·preflight/reconcile)의 p50/p95/p99·throughput·peak RSS·allocation·IO 를 EnvironmentFingerprint 와 저장하고 단계별 회귀 budget 고정 · PM/execution deadline 초과는 평균이 좋아도 FAIL, ReleaseBundle promotion = 기능 PASS ∧ 성능 budget PASS.
  - (IN-0039) 인과 관측: discovery→candidate→scenario→decision→intent→order→fill→position→outcome 을 correlation chain 으로 연결(도메인 id 대체 아님), latency 는 queue wait/compute/provider/broker/serialization 으로 분해, P0/P1 은 sampling 제외.
  - (IN-0072) 관측 예산: metrics label allowlist — symbol·candidate·order id 는 label 금지(고카디널리티는 log/trace/Parquet evidence) · series count/high-water 자체 계측 · exporter 는 async bounded sink 로 trading path 를 막지 않고 drop 은 counter 로만.
- [ ] OPS-16 `[100·C]` 보존·월간 아카이브(ARCH §6): SEC 세대 1+1 보존·캐시 TTL(즉시, ≈9GB) · 보존 3등급 · 월 컴팩션(Parquet) → 월간 요약(대시보드 과거 기록) → checksum·restore-test → Google Drive(credential 승인) → 검증 후 로컬 삭제 · disk quota/저용량 알람 · Parquet compaction 정책(lake 상수 실측 벤치 = 50 E).
  - (IN-0043) SQLite 무결성: DB 별 checkpoint 정책·최대 WAL 크기 · online backup = SQLite backup API/트랜잭션 일관 스냅샷만 · 부팅 시 `quick_check` + schema version 검사(손상 = 자동 정상 취급 금지) · VACUUM 장중 금지.
  - (IN-0070) 이벤트 로그 스냅샷: authoritative event 와 derived snapshot 분리(snapshot 은 event_seq/hash 포함 replay accelerator, event 대체 아님) · open position/order 관련 event 는 lifecycle 종료 전 삭제 금지, retention 삭제는 archive+restore replay 검증 후 · full replay 와 snapshot+tail replay 가 같은 hash.
  - (GPT-0011·0014, a4) 디스크 위생: `stock-migrate` 인벤토리·보존 계획이 E-4b 로 실재(retention 규칙 R1 SEC 세대 최신1+직전1·R2 dart TTL·R3 고아 tmp·R4 surface 중복; apply = 대표님 승인 파일 + 전체 preflight + journal/resume). 잔여 = R5 패키지 캐시(Cargo registry·uv·pnpm) 크기 상한·age 규칙 + `--min-free-gb` 경고 + 리포트에 free/target/temp/cache bytes(런타임 텔레메트리 배선은 OPS-15/17) · 비활성 `target` 트리 수명 정책(공용 `rust/target` 55G 는 여유 30GB 미만 시 cargo clean 합의) · 대표님 결정 3(apply 승인·SEC "최신 1만"·dart TTL).
  - (IN-0047) 보존·사용권 경계: data class 별 owner/provider·entitlement·retention·surface scope registry + 삭제 tombstone/retention job(백업에도 적용) · 연구 export 가 entitlement 다른 원천을 섞지 못하게 guard.
- [ ] OPS-17 `[100·C]` 운영 완성 목록(ARCH §9-4, IN-0013 §9) — 100 전 명시적으로 닫는다:
  - Process Supervisor + child lease/heartbeat + orphan reaper — **`stockctl` 실재(2026-09-22)**: start/health/drain/stop, OS lock+고아 회수, 레거시 daemon/autostart 감지 FAIL; 컷오버 절차서 = `rust/stock-host/README.md` "Cutover runbook"(대표님 결정 2026-09-22: 순서대로 검증, 허용 목록 없음). **Task Scheduler = 저장소 `%SystemRoot%\System32\Tasks` 직접 재귀 열거로 관측(GPT-0056 P0-6, 1f47ebd5)**: 미열거(기본 권한 거부 포함)·candidates·errors = `legacy_scan_incomplete` = `stockctl start` 거부·`health` LEGACY_UNKNOWN exit 1(unknown ≠ green); 수동 `schtasks /query` 는 개발 증거일 뿐. **ClockHealth 정책(대표님 승인 2026-09-23)**: wall/monotonic 편차 예산 = lease heartbeat, 초과 시 신규 위험만 차단(보호·reconcile·drain·kill 유지), re-anchor 명령 없음 — 재기동이 곧 운영자의 re-anchor 행위(GPT-0056 P0-4, 57c386dc). `legacy_autostart_dirs` 선언은 Startup 폴더 스캔 위치만 바꾸며 Task 저장소는 항상 관측(GPT-0059 P0-2)(재부팅 뒤 구 daemon 자동 기동 = FAIL, `~/.claude/hooks/reap-orphans` 류는 개발 환경용이지 production 이 아님).
  - config/schema migration + rollback(`PRAGMA user_version` 1→2 마이그레이션 러너, S8 D).
  - secrets/credential 소유·회전 실패 동작(`stock-execd` 단독 소유).
  - (IN-0094) 회전 절차 = stage new → health check → atomic active ref 교체 → old revoke, credential id/version 과 secret 값 분리(secret 은 log/config snapshot 금지) · 실패 시 신규 위험 차단 범위와 read-only fallback 정의, 재기동 필요 여부 runbook 명시, redaction test 에 old/new 패턴 모두.
  - clock/timezone/calendar revision(KRX·NXT·US 세션 달력 판본).
  - provider rate-limit/backoff/circuit breaker(Capability Registry 와 연결).
  - 기동 의존 순서(runtime → execd → surface, health 확인 뒤 다음).
  - (IN-0041) 서비스 상태 = STARTING/RECOVERING/READY/DEGRADED/DRAINING/STOPPED. runtime READY = migration·state recovery·calendar·execd handshake 뒤 · execd READY = credential·broker read/reconcile·mode 확인 뒤 · surface 장애는 core READY 를 내리지 않음 · dirty-shutdown marker → recovery path.
  - (IN-0071) 교차버전 복원: backup manifest 에 platform version·DB user_version·package set revision·config hash, 복원 전 compatibility matrix 로 직접복원/마이그레이션/거부 판정 · breaking migration 은 copy-on-write staging 에서 검증(원본 backup 불변) · 복원 뒤 broker reconcile 전 READY 금지.
  - (IN-0074) 업그레이드 순서: 신규 위험 drain → pending intent 정리 → state checkpoint → runtime/execd/surface 호환성 확인, protocol version mismatch 는 연결 거부 · execd 교체 전 broker open orders 스냅샷, runtime 교체 후 reconcile 완료 전 READY 금지 · 실패 = 이전 ReleaseBundle rollback.
  - graceful shutdown 이 pending order/capital reservation 을 깨뜨리지 않음.
  - backup/checksum/restore-test(OPS-16 과 같은 파이프라인).
  - observability retention/alert routing(텔레그램 sink, durable-before-notify).
  - (IN-0038) 알림: severity(INFO/WARN/CRITICAL/PAGING) + root-cause fingerprint dedup·cooldown·count 누적 · operator ack/mute/resolve(mute 가 safety action 을 끄지 않음) · escalation timeout·storm budget.
  - RSS/CPU/IO/network 회귀 예산(OPS-15 수치를 예산으로 고정).
  - hidden manual step 0 runbook(one-command cold boot/health/controlled shutdown).
  - clock health(IN-0014 P0-6): duration/deadline/retry 는 monotonic clock · PIT 4시각은 wall clock + clock-health 동반 기록 · Windows Time/NTP offset 측정 + 허용 skew 예산 · 초과 시 신규 위험노출 fail-safe · DST/세션 경계 fixture + clock jump forward/backward fault test.
  - 로컬 권한 경계(IN-0014 P1·IN-0019): Named Pipe ACL = 허용 Windows user/service SID 만 · `stock-surface` HumanCommand endpoint 는 local-bind + 인증된 actor provenance(`issued_by` 문자열만으로 권한 판단 금지) · runtime/surface 의 broker write credential 0(execd 단독) · approval/kill/package activation = append-only audit event.
  - (IN-0093) break-glass: surface 장애 시에도 status/readiness·kill activate·신규위험 pause·reconcile 요청·controlled shutdown 만 가능한 localhost/console 경로(인증 actor), kill 해제·live enable 은 제외 또는 강한 확인 · 모든 명령은 동일 HumanCommand/audit 원장 통과, raw DB 수정은 정상 절차 아님.
  - (IN-0037) HumanCommand 동시성: expected entity revision + TTL(`expires_at`) 동반, 불일치 = `REJECT_STALE_COMMAND`(자동 재해석 금지) · 위험 증가 명령(ADD·신규 진입·kill 해제)은 최신 read-model 확인 + 명시 confirm.
- [ ] OPS-1 `[H]` 실가동 잔여: typed verdict·정책 계보 지문·fixed 모드 재판독·match-set 동결 어휘·US perf reader 파티션 대조·why-not 참여율. 승계 = 40 D(typed verdict = `StateTransition`·fingerprint) · 60 F(why-not 표면).
- [ ] OPS-2 `[H]` 관측 잔여: US approval/scenario gaps 출력·job submit 실패 사유·`candidate_file_expired` 노이즈. 승계 = 60 F 관측 5축(MEA-14).
- [ ] OPS-3 `[H]` 잔여: operator 마커 TTL·bars_held 과소계상·close-confirm 스킵 마커·자본곡선 장외 기록·KIS 휴장 달력 prod. 승계 = 20 B 달력 커널 · 40 D `trading_days_held`(STR-16) · 60 F HumanCommand durable intake(마커 파일 폐기).
- [ ] OPS-4 `[H]` DK 실가동 확인: 즉시 드레인·실 job 렌더·toss 폴러 주말 판정·sessionChip. 승계 = 60 F(토스 thin adapter 세션 판정).
- [ ] OPS-5 `[H]` S10 잔여: `_PremarketPlanPublisher` 연속 실패 통지·salt 원천 보류. 승계 = 60 F 알림 라우팅.
- [ ] OPS-6 `[H]` 소형 수리 묶음: 체결/미체결 UX 라벨·`improvement_loop` 도움말·SB-4 티켓 5건·미장 축 blank_reason·`test_surface_export` stub·`/api/improvement` 미소비. 승계 = 60 F 데스크 v2(`surface_export` 퇴역).
- [ ] OPS-8 `[H]` KP-4.1 코스피/코스닥 TR 지수 ISCD probe(owner 게이트). 승계 = 50 E provider 조사 8항목(Provider Registry).
- [ ] OPS-9 `[H]` 주석·docstring·desk.html 의 구 경로(`trade/`·`us_trade/`·`flow_V2/`) 포인터 제거 — 구 코드 삭제로 소멸.
- [ ] OPS-13 `[H]` US shadow 테스트 실원장 폴백: run_tick 계열 `US_DATA_*_DIR` 미주입 → conftest 가드 — tmp 주입 수리. 승계 = 70 S4 하네스는 `data/` 실파일을 열지 않는다(격리 계약).
- [ ] OPS-14 `[H]` S2-A 후속: SPLIT_LATER 19파일 분리(`surface_export` app 참조·`core_rebalance` 러너 루프·재수출 `__init__`), 역행 간선 106건/28쌍 → `test_layer_boundary` 확장, 구 경로 포인터 제거(OPS-9 통합). 승계 = 95 H 구 패키지 retire(경계 테스트는 Rust workspace 경계로 대체).
- [ ] OPS-10 `[H]` 낡은 docstring 수리(`shared/contracts/candidate_schema` 등 구 계약 서술) — `rust/stock-domain` 이 계약 SSOT 가 되며 소멸.
- [ ] OPS-18 `[100·C]` **단일 검증 진입점 + PLATFORM-100 acceptance runner**(IN-0014 P0-1·IN-0015): 100 종결 증거의 SSOT(ARCH §9-5).
  - `verify_repo`(사다리 전 단계 공통): Rust build/test/clippy/fmt → Python pytest/ruff/mypy → schema/conformance → UI build/typecheck → doc/state validation 을 순서대로, **NOT_RUN 을 PASS 로 취급하지 않는다**(현행 수동 명령 = `DEVELOPMENT.md` §2 블록을 그대로 스크립트화).
  - `verify_platform_100` → `platform_acceptance.v1.json` + 사람용 report: gate 마다 PASS/FAIL/NOT_RUN + evidence path + artifact/version + timestamp. 자동 판정 가능한 gate 는 자동화, owner approval·성과 표본은 external gate 로 분리. report 가 green 이 아니면 100 선언 불가. PLAN ID ↔ acceptance check ID 를 1:1 또는 N:1 로 추적.
  - 초판 실재(S8 A): `strategies/schema/contract_trace.v1.json` + `tests/unit/test_contract_trace.py` — 정본 문장(원문 인용) → 구현 심볼 → golden 테스트, 셋 중 하나라도 없으면 FAIL.
  - (IN-0049) 추적행렬: check_id 는 stable · 연결된 코드 변경이 test/evidence 를 invalidate 하면 status 를 STALE/NOT_RUN 으로 자동 강등 · manual verification 은 영구 PASS 아님 · 중복 요구는 canonical check 하나로 병합.
  - (IN-0099) 인테이크 병합: IN-0011~0099 의 P0/P1 요구를 canonical check_id 로 병합해 PLAN 단계·구현 경로·테스트·evidence·status 를 1행으로 연결(orphan requirement/test/evidence 링크 0) · 코드에 있고 테스트 없으면 NOT_VERIFIED, 최신 ReleaseBundle evidence 아니면 STALE.
  - 의존성 취약점 스캔(cargo audit + Python/JS 동등 도구) 결과·예외 사유를 증거로 · Protobuf/schema/SQLite migration backward/forward compatibility fixture(reader/writer version mismatch 가 조용히 잘못 읽히면 FAIL) · parser/IPC/compiler/state transition/serialization 경계 fuzz·property 최소 세트(malformed = typed error, panic 0) · 테스트 격리 temp-root guard(`data/`·`state`·`ledger`·prod env 열지 못함) · ReleaseBundle 마다 검증 결과 hash + 테스트 목록 보존.
  - P1: coverage 숫자보다 safety-critical branch 미검증 0 · mutation testing 은 execution/safety 불변식에만.
- [ ] OPS-19 `[100·C]` **ReleaseBundle = 검증된 그 artifact 로 승격**(IN-0014 P0-2): manifest = git commit/tree hash · `Cargo.lock` hash · rust toolchain · Python lock(`uv.lock`) · UI lock(`pnpm-lock.yaml`) · schema hash · Strategy Package set hash · binary/wheel/asset checksum · build timestamp/target. Shadow soak·Live-Dry 가 쓴 ReleaseBundle id 를 원장에 각인 · 승격은 rebuild 가 아니라 같은 artifact promote · rollback = 이전 ReleaseBundle id 로 원자적 복귀 · lockfile 없는 toolchain 은 100 전에 고정(Python `uv.lock` 신설 = 50 E).
  - (IN-0044) 런타임 설정 스냅샷: 부팅 시 완전 전개 `RuntimeConfigSnapshot` + hash 를 run/decision 에 각인(precedence = compiled default < file < env < approval) · unknown key = fail · secret 은 hash/provenance 만 · safety/execution 설정 hot-reload 금지.
  - (IN-0081) 파라미터 registry: id·단위·default/prior·허용 범위·출처·scope·version 등록, compile 시 out-of-range/unknown 거부 · 코드 상수·env·UI 직접 읽기 금지(compiled package/config snapshot 경유), 최적화 탐색 공간도 같은 범위 · deprecated 파라미터의 조용한 무시 금지.
  - (IN-0045) 호스트 지문: `EnvironmentFingerprint`(OS/build·arch·tzdata·locale·Rust target·CPU feature·Python version)를 bundle 과 함께 기록 · decimal/date 파싱 locale 독립 · 허용 밖 host clock/tz = READY 차단 또는 DEGRADED.
  - (IN-0048) 공급망: SBOM(또는 동등 manifest) + license/provenance 를 bundle 에 포함 · critical 취약점 = promotion 차단(예외는 owner 승인+만료) · 다운로드 바이너리·스크립트는 checksum/source 고정(자동 최신화 금지).
  - (IN-0051) 재현 빌드: release build 는 clean checkout 만(dirty = promotion 불가) · 같은 capsule 입력 2회 빌드 시 binary/wheel/schema/UI asset 의미 hash 동일, 차이는 허용 metadata 로 분리 보고.
  - (IN-0096) 의존성 canary: dependency 갱신은 별도 ReleaseBundle candidate 로 만들고 transitive diff·golden tape·replay hash·성능 baseline 을 이전 bundle 과 비교 · semantic 출력이 바뀌면 patch upgrade 취급 금지(FAIL 또는 명시 platform revision) · rollback 은 이전 lock/artifact 선택으로 종결.
- [ ] OPS-20 `[100·C]` **호스트·보안·포렌식·DR**(IN-0019, OPS-17 의 호스트 계약 하강): `stock-execd` = 별도 최소권한 Windows service identity + broker credential 단독 · secret/token/account 원문이 log/crash dump/telemetry 에 남지 않는 redaction test · Windows Service auto-start/recovery 순서 + old daemon disabled 검증 · sleep/hibernate·Windows Update/reboot·AC/배터리 전환 runbook · crash dump/structured log/correlation id 보존(redaction) · RPO/RTO 를 runtime state/market lake/archive 별로 정의 + restore drill 실측 · backup 은 credential 없이 integrity 확인 가능, 민감정보 저장 위치 분리 · low disk/DB corruption/service crash = 신규 위험 fail-safe, 보호/reconcile 유지. 종결 = 재부팅·crash·부분 손상 뒤 사람이 파일을 손으로 고치지 않아도 health → reconcile → resume 또는 명확한 fail-closed.
  - (IN-0040) 인시던트 수명주기: `DETECTED → CONTAINED → RECOVERING → RESOLVED → REVIEWED` + evidence bundle(ReleaseBundle·config snapshot·logs·alerts·decision ids) · 동일 fault 재현 regression fixture 없이 REVIEWED 금지.
