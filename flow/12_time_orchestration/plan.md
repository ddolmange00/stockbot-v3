# Stage 12_time_orchestration — 시간축 (스캔 4-job + observe/order 루프)

> 매매흐름 stage 12(시간축). 스캔 4-job 스케줄 + 장중 observe/order 루프 + 오프타임 배치를 시간에 걸어
> 무인 운용한다. 관통 계약·감사 = `flow/system_flow_map.md`(§2 지도·§3 관찰·§10 점화 체크리스트).
> 이 문서 = stage 실체·현구현 매핑·잔여. (구 README 포인터 승격 — 코드 이관이 문서보다 먼저 완결됨.)

## ① 역할·입출력 계약

- **역할**: 시간축 4-job(EOD_PRECOMPUTE / PRE_OPEN_DELTA / INTRADAY / CLOSE_REVIEW) + 장중 order/observe 틱 루프 +
  오프타임 배치(cohort·retention)를 스케줄러가 시간 직교로 구동. 시스템별 독립(§1 launchd 네임스페이스 분리·KR 스케줄러가 US job 모름).
- **입력**: KST 세션 시각·candidate·runtime_state. **출력**: job 산출물(스캔 후보·observe 관측·order 제출·cohort/retention).
- **불변식**: manifest/PIT 없이 orchestration "닫힘" 선언 금지(asof_session·cutoff_ts·code_sha)·per-tick 1-read(now_fn 추가 read 0)·프로세스 방화벽.

## ② 현구현 파일 매핑 (engine/orchestration/ — 이관 완결)

| 파일 | 역할 |
|---|---|
| `engine_registry.py`·`scan_profile.py` | 스캔 프로파일·job 레지스트리(4-job 정의) |
| `orchestrator.py` | 스캔 오케스트레이션(funnel 구동) |
| `runtime/order_loop.py`(4,239줄) | order_tick 4-phase(SYNC/PROTECT/ASSESS/ENTRY)·**단일 스레드 5s 폴링**(`interval_sec=5.0`) |
| `runtime/observe_loop.py` | observe(shadow) 루프·read-only 관측·`interval_sec=5.0` |
| `runtime/observe_scheduler.py` | tier×style 폴링 간격(HOT/INTRADAY 2.0s·HOT/SWING 5.0s) |
| `runtime/{live_boot,run_context,run_mode,supervisor}.py` | 부팅·run context·RunMode 파티션·supervisor(crash 재기동) |
| `runtime/{heartbeat,heartbeat_check,candidate_state}.py` | heartbeat·상태 |

**launchd 인벤토리**(`scripts/launchd/`): `com.stockbot.v3.discord.scan.plist`·`.scan.intraday`·`.scan.measurement`(스캔 4-job) ·
`com.stockbot.v3.trader.cohort.plist`(**03:00 KST 가동 중**) · `com.stockbot.v3.trader.retention.plist`(**03:30 KST 가동 중**).

## ③ 구현 현황

- **12/12 stage 이관 완결**(v3_trader/{runtime,loop} 소멸·byte-identity 기계증명 — 구 MIGRATION.md, 2026-07-05 흡수·git 이력 보존·deferred 결함은 system_flow_map §11.1).
- 스캔 4-job + observe(shadow)·order 루프 **가동 중**. 단일 스레드 5s 폴링(§3.1 판정: KIS REST 폴링이 데이터 상한 → 이벤트 아키텍처는
  이득 없이 복잡도만·병렬화도 rate-limit 바운드라 무의미. 재검 트리거 = KIS/토스 웹소켓 실사용 도입).
- cohort/retention launchd 평일(Weekday 1-5) 03:00/03:30 가동(구 문서 "승인 대기"는 stale·§3.3 정정).

## ④ 잔여 작업 (◻)

- **carry-seed / PRE_OPEN_DELTA 잔여**: EOD_PRECOMPUTE 산출을 PRE_OPEN이 delta로 이어받는 carry-seed 경로가 미완(◻ 목표형).
- KIS read-only stack 승격(discord 라이브피드 묶음·`PHASES.md` 12행·attended).

## ⑤ 감사 findings 귀속 (2026-07-05)

- **KIS transport 명시 timeout 미확인(S3·점화 체크리스트)**: `engine/shared/kis/transport.py`는 httpx.Client를 **주입받아** 사용 —
  transport 자체에 명시 timeout 없음. `live_boot.py:200`이 `httpx.Client(timeout=15.0)`을 주입하나, 실 order/quote 경로 클라이언트의 timeout 정합은 미확인.
  **단일 스레드 5s 폴링에서 timeout 없는 hang = 합성스톱 무장/관리가 마비**(무인 방어 공백 F1과 결합) → 라이브 점화 전 order/quote 경로 클라이언트 timeout 실증(§10 체크리스트 항목).
- **공휴일 캘린더 미인식(S3)**: 스케줄러가 KR 거래소 공휴일/단축장을 인식하지 못함 → 휴장일에도 job 점화(무해하나 로그 노이즈·PRE_OPEN delta 오정렬 여지). 거래일 캘린더 게이트 배선(US 시스템 NYSE 캘린더와 동형).

## ⑥ 불변식·latent coupling

- **불변식**: 시스템별 스케줄러 독립(KR↔US import 0)·per-tick 1-read·PIT 없이 닫힘 선언 금지·오프타임 배치 순서보장(retention 03:30 > cohort 03:00).
- **latent coupling(§3-J)**: ①단일 스레드 + timeout 없는 KIS 호출은 "지금 라이브 무해(shadow)"이나 실자본 점화 시 hang이 order-path 전체를 얼림 → 점화 전 timeout 실증을 미루면 F1과 겹쳐 무인 급락에서 방어 소실. ②공휴일 미인식은 carry-seed/PRE_OPEN delta 배선 시 휴장일 기준일 오정렬을 유발 → carry-seed 착수 시점에 거래일 캘린더를 함께 배선(반쪽 금지).
