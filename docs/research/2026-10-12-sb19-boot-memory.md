# SB-19 — 러너 부팅 메모리, 단계별 (2026-10-12)

- 요청: 리드 97/46. SB-19 는 런타임 부팅 메모리를 단계별로 분해하는 과제다. OPS-15 예산(512 MiB) 제안의 입력이 된다.
- 결론: 재기동 정점은 4.3 GB 이고, 그중 약 1.6 GB 는 **오늘 저널 첫 페이지를 `serde_json::Value` 로 쥔 몫**이다(가설 (a) 지지).
  - 다음 큰 몫은 intraday_seed 의 순간 +1.3 GB(약 29 s)다.
- 하네스는 운영을 재현한다. 운영 사본 부팅의 정점 4,285 MiB 는 33 의 리허설 재기동 정점 4,295 MB 와 10 MB 안에서 맞는다.

## 1. 방법

- 하네스는 `stock-host/tests/shadow_replay.rs` `boot_memory_by_stage`(scratch 브랜치 wk/5a-parity 96cf31cb, 본선 아님)다.
  - 운영 `C:\stock\deploy\shadow_config.json`·`C:\stock\etc\deploy.toml` 과 실제 lake 로 `Runner::boot_traced` 를 `recovered` 까지 돌린다(읽기 전용).
  - 단계마다 이 프로세스의 private commit·working set 을 기록한다. 단계 사이는 20 ms 간격으로 표본을 떠 단계 안 최고점을 함께 낸다.
  - restore 는 책별 하위 단계(`restore.*`)로 나눈다.
- 빌드: release, 설치 릴리스 521799c5 위.
- 실행: 1회성 예약 작업, 장 사이 창(17:35–17:58 KST).
  - 단계마다 여유 메모리 ≥ 6 GB 이고 스택이 SERVING 일 때만 시작했다. 3 GB 미만이면 중단하게 했고, 실제 중단은 없었다. 최저 여유는 3.61 GB 였다.
- 세 가지로 부팅했다.
  - **새 상태 첫 부팅**: 빈 state, regular_sessions 캐시 없음.
  - **새 상태 재기동**: 위가 남긴 캐시를 씀.
  - **운영 사본 재기동**: `C:\stock\state\runtime.sqlite` 만 백업했다. 방법은 리드 46 조건 ①–⑤를 따랐다.
    - `file:...?mode=ro`, SQLite backup API 한 단계(28 s, busy 0). execution.sqlite·계좌 원장은 뜨지 않았다.
    - 경로 가드: scratch `sb19` 아래만 허용하고 `C:\stock` 아래는 거부했다.
    - 사본은 끝나는 즉시 삭제했다. 두 번 떴고 매번 1.67 GB 를 확보했다.
    - 사본의 lease 는 TTL(30 s)이 지나 이어받았다. IPC 세션 id 는 사본에 저장된 것으로 열었다.

## 2. 결과 — 단계 끝 private MiB (단계 안 최고점) · 걸린 시간

| 단계 | 새 상태 첫 부팅 | 새 상태 재기동 | 운영 사본 재기동 |
|---|---|---|---|
| daily_backfill | 548 (653) · 38.8 s | 546 (630) · 38.5 s | **2,133 (2,182)** · 40.9 s |
| derivation · sources | 566 · 697 | 565 · 695 | 2,133 · 2,263 |
| restore.references | 862 (1,109) | 855 (1,116) | 2,553 (2,684) |
| restore.price_basis | 1,360 · 14.9 s | 1,357 · 7.9 s | 2,931 · 15.8 s |
| restore.lake_inputs | 1,662 · 13.4 s | 1,661 · 3.1 s | 3,240 · 12.5 s |
| restore.daily_values · regime_basis | 1,852 · 1,856 | 1,852 · 1,856 | 3,430 · 3,434 |
| restore.regular_sessions KR · US | 20.7 s · 41.2 s (최고 2,844) | 0.02 s · 0.01 s | 0.04 s · 0.02 s |
| warm_daily | 0 s | 0 s | 3,616 (3,634) · 14.3 s |
| journal_replay | 0 s | 0 s | 2,942 (**3,828**) · 53.3 s |
| intraday_seed | 2,464 (**3,739**) · 29.0 s | 2,440 (3,729) · 28.9 s | 3,254 (**4,285**) · 29.6 s |
| booted | 2,464 | 2,440 | 3,255 |
| runner 놓은 뒤 | 26 | 25 | 31 |
| 부팅 합계 | 163 s | 83 s | 173 s |

- 운영 사본의 오늘 저널은 KST 자정부터 370건, recorded_json 105 MB 였다. 그중 decisions 가 103 MB 이고, 가장 큰 항목은 1.03 MB 다.
  - 부팅이 읽는 첫 페이지(`runner.rs:2835`, `JOURNAL_PAGE` 1,024)가 곧 이 370건 전부다.
- regular_sessions 캐시는 첫 부팅에서 restore 를 93 s → 13 s 로 줄인다. 운영 `C:\stock\state\regular_sessions` 가 없을 때의 첫 Shadow 부팅이 앞쪽 경우다.

## 3. 가설 판정 — daily_backfill +1.6 GB

- 판정: **(a) 저널 첫 페이지를 쥔 몫 — 지지.** (b) restated/carried 처리는 따로 가르지 않았지만 몫이 작다.
- 근거
  - 새 상태와 운영 사본은 같은 lake 를 읽는다. 그래서 backfill 일 자체는 같고 다른 것은 state 뿐이다. 그 단계 차이가 **+1,585 MiB** 다.
  - 그 단계에서 state 로 읽는 큰 것은 오늘 저널 첫 페이지(105 MB JSON)다. `JournalEntry.recorded: serde_json::Value` 로 들면 약 ×15 로 부푼다.
  - 페이지를 놓는 journal_replay 끝에 private 이 3,616 → 2,942 로 줄어든다(−674 MiB).
- 남는 몫: booted 뒤에도 새 상태보다 +815 MiB 다. 힙 보유와 복원된 사실(truth) 몫을 아직 나누지 않았다.
- 장 후반 추정: 페이지는 1,024건 상한이라 오늘 저널이 쌓이면 105 MB 의 약 3배까지 커질 수 있다. 측정 전 추정이다. 미장 장중 또는 다음 장중에 같은 읽기 전용 질의로 잰다.

## 4. 처치 후보 (리드 46 지시 ② — 다음 릴리스)

1. **daily_backfill**: 페이지는 첫 Step 의 `now` 를 찾는 데만 쓴다. 그 값만 SQL 한 번으로 읽고 페이지를 쥐지 않는다.
2. **journal_replay**: 페이지를 `Value` 로 통째로 들지 않는다. 항목 하나씩 타입 레코드나 `RawValue` 로 읽어 처리하고 놓는다.
3. (별건) decisions 저널 항목이 항목당 1 MB 까지 크다. 생산 쪽 크기 문제다.
4. **intraday_seed**: 유니버스 M1 5세션을 한꺼번에 든다(+1.3 GB 순간, 29 s). 다음 대상으로 원장에 올린다(46).

- 기대 효과는 추정이다. 재기동 daily_backfill 에서 약 1.5 GB, 정점(intraday_seed)에서 약 0.8 GB 가 준다고 본다.
- 1·2 구현 뒤 같은 하네스로 전후를 재서 숫자로 확정한다.

## 5. OPS-15 예산 입력

- 정점: 새 상태 3.7 GB, 운영 재기동 4.3 GB. booted 뒤: 2.4 / 3.3 GB.
- 예산과 여유 조건은 **재기동 정점**에 맞춘다. 33 의 리허설 조건(여유 ≥ 6.6 GB)과 같은 근거다.
- 처치 1·2 뒤 다시 잰 값으로 바꾼다.

## 6. 곁에서 드러난 것

- `session_revision()`(`composition/boot.rs:15`)은 달력 소스 4개와 Cargo.lock 의 **작업 트리 원본 바이트**를 해시한다.
  - 운영 바이너리는 줄바꿈이 섞인 트리에서 빌드됐다(247755fe…). 같은 커밋이라도 다른 체크아웃에서 빌드하면 배포 boot.json 과 맞지 않아 거부된다.
  - af 가 고쳤다(wk/af-sb18 65402b62, CRLF→LF 정규화).
  - 측정 트리는 줄바꿈을 운영과 같게 맞춰 돌렸다. git 내용은 그대로다.
- 측정 산출물: CSV 3개, 상태 로그. 위치는 세션 scratch(`sb19\boot-*.csv`)다. 표는 이 문서가 정본이다.
