# af 인계 노트 — 2026-10-14 00:5x (정민님 지시로 세션 초기화)

작성: af(stockbot-v3-22, 데이터·레벨 작업자). 리드 = 46. 통합·cargo 슬롯 = 33.

## 1. 브랜치와 머리

- worktree `C:\t\af-intraday\wt`, 브랜치 `wk/af-intraday`, 머리 = 이 노트 커밋(바로 앞 `22fc9f7fe`).
- 미리보기(`wk/33-tonight-base`)에 들어간 것: `3e3441ada`(인벤토리 #2)까지. 그 뒤 두 커밋은 **아직 미리보기 밖**이다 —
  #1·#2 가 컴파일 녹색인지 본 뒤 보내기로 했다(리뷰 권고: 미빌드 Rust 를 한꺼번에 쌓지 않는다).
  - `210ec5eba` features read-merge-commit(#3 features)
  - `22fc9f7fe` canonical rows read-merge-commit(#3 rows)
- 작업 트리 깨끗함. 1회성 예약 작업(`STOCK OneOff af*`) 0개 — 오늘 밤 둘 다 등록 해제 확인.
- 33 의 Windows 회차(`33-46ok-slot-win1`)가 휠을 만드는 중이었다(미리보기 + `50d6aac18`·`3e3441ada` 포함). 휠 경로는 33 이
  `scratchpad\33-release\wheel-unpacked-<head8>\` 로 알려 주기로 했다. 옛 휠 `wheel-unpacked-2b05005a8` 은 af 남은 데이터 단계가
  끝날 때까지 지우지 말라고 33 에게 말해 두었다(새 휠로 돌리면 그 뒤 지워도 된다).

## 1-1. 새 휠 (33, 00:35 — 인계 지시 뒤라 af 는 측정하지 않았다)

- `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\89478966-7727-420b-90f6-86c3b11865af\scratchpad\33-release\wheel-unpacked-8fc1e404b`
  — `50d6aac18`·`3e3441ada`(#1·#2)와 5a 의 필드별 품질 포함. pytest 결과 = `33-release\win1\pytest-wheel.log`.
- 이 휠을 PYTHONPATH 맨 앞에 두고 §3 의 1(후 피크·동일성)부터. 옛 휠 `wheel-unpacked-2b05005a8` 은 남은 데이터 단계가 끝나면 지워도
  된다(33 동의). 33 인계 = `docs/research/handoff-20261014/33.md`.

## 2. 끝낸 것 (미빌드 = Rust 컴파일·시험 아직)

| 커밋(미리보기 기준) | 내용 | 상태 |
|---|---|---|
| `50d6aac18` | `stockcore.bars_snapshot_commit` + `ingest_bars.commit_snapshot` — 분봉 하루 파티션(약 60만 행)이 파이썬 dict 로 오가던 커밋 경로 제거. backfill_minute_bars·move_closing_auction 사용 | Rust 미빌드. 전 피크 실측: 20.6k 행 +119 MB, 60.8k 행 +211 MB(행당 ≈2.3 KB → 60만 행 ≈1.45 GB/커밋). 후 피크 미측정 |
| `d264e0ff3` | 크레온 로더 종목 단위 계산 | Python. 실측 1,373 → 444 MB, 61,680행 동일(재관측) |
| `5a9b52f43` | KIS 시세 클라이언트 EGW00201 지수 백오프(0.5·1·2·4·8·8 s, 따로 센 6회) | Python 시험 통과 |
| `12ab561af` | 분봉 결손 원인 코드(SOURCE_PENDING_RECHECK/LATE_FILL/PERMANENT_GAP) + `--recheck-incomplete` + `scripts/ops/bin/minute-kr-recheck.cmd` | Python 시험 통과. **09:35 예약 등록은 46 몫(미등록)** |
| `b150e86b8` | quotes.v3 level-one 장부는 사다리 없음, golden_manifest v4 거부 | rustfmt 만 |
| `76134cafd` | runner E0382(`ExtendedTapeBook` 을 리터럴 앞에서) | rustfmt 만 |
| `1b49a7a5d` | CONFLUENCE 장중 재묶음도 `volume_basis` 를 싣는다 + derive 시험 기대값 | rustfmt 만, 02 확인 |
| `8ad9c1630` | #1 `stock_lake::read_partition_where` + `stockcore.lake_read_bars_instrument`, KR 분석 분봉 세션이 그 종목 행만 읽음 | Rust 미빌드. 전 피크 1,111 MB(005930 10-12, 381봉, 3.67 s, bars digest 03abd0c8…). 후 미측정 |
| `3e3441ada` | #2 남은 8개 호출부 → `commit_snapshot`(write=·idempotent_retry= 추가), `raw_daily_refs` → `stockcore.bars_day_refs` | Rust 미빌드. raw_daily_refs 전 피크 +34 MB(2,651종목, 0.12 s), 출력 저장(scratch `af-mem/refs_old_1012.json`) |
| `210ec5eba` | #3 features: `stockcore.features_snapshot_commit`(병합 규칙 = stock-data `merge_features`, `FeatureLike` 로 일반화), ingest_symbol_features·ingest_market_context·_open_commit | 미리보기 밖, Rust 미빌드. kr_ssts 2026-09(1,084,700행) scratch 사본 2벌 준비(af-mem/features/a·b), 전/후 미측정 |
| `22fc9f7fe` | #3 rows: `stockcore.rows_snapshot_commit`(stock-py `rows_commit.rs`) — relations·fundamentals·daily_values·investor_flows·volume_profiles·regular_session_values·sec_fetch_receipts | 미리보기 밖, Rust 미빌드. 동일성 시험 `tests/unit/test_rows_snapshot_commit.py`(파이썬 병합 = 정답, 픽스처는 옛 휠에서 행 규칙 통과 확인) |

오늘 밤 데이터 작업: 크레온 매물대 KR **완료** — volume_profiles KR 0 → 63 파티션(2021-07..2026-09), 2026-08 만 gen 2, 나머지 gen 1,
`--no-gc`(세대 삭제 없음). 로그 `data/state/logs/session_profiles/`.

## 3. 남은 데이터 단계 (새 휠 뒤에만)

46 결정: cargo(33 최종 빌드) 우선, 데이터는 설치 전에만 끝나면 된다. 33 이 회차 사이 cargo 0 인 틈을 알려 주면 여유 ≥ 2.5 GB 일 때
그 틈에, 못 끝나면 10-14 15:40 장 마감 뒤. **장중(09:00–15:30) lake 쓰기 금지.**

1. 새 휠로 커밋 경로 후 피크 재측정(scratch 하네스 `af-mem/harness.py measure_new`) — 1.45 GB 가 어떻게 줄었는지.
2. SB-43b dry → 하루 표본 → 전체(`move_closing_auction.py`, 2026-08-20~).
3. lake_m1 KR 매물대 09-02~10-13, lake_m1 US 09-04~10-13(표본 dry → 표본 → 전체, `--no-gc`).
4. 10-13 KR 재수집 4종목(469900·290560·487720·012205): `C:\stock\bin\py-module.cmd scripts.ops.backfill_minute_bars --market KR
   --lake-root data\lake\canonical --state-dir data\state --sessions 1 --to 2026-10-13 --symbols "469900,290560,487720,012205"`
   (옵션은 `--symbols`, `--only` 없음) → 그 뒤 SB-43b 10-13 만 dry → 실제. 운영 래퍼는 아직 옛 커밋 경로라 메모리를 크게 쓴다(20:45 에
   16 초 만에 0.21 GB 로 정지선).
- 실행 틀: `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\d11f834b-162c-4203-b265-cc2b9ad6efaf\scratchpad\af-vp\night\job46c.ps1 -Wheel <새 휠 폴더>`
  (Windows PowerShell 5.1, ASCII, 단계별 2.5 GB 시작·0.5 GB 정지선·세대 기록·`taskc.log`). 1회성 예약 작업으로 등록해 돌리고 끝나면 해제.
  이름에 "46-approved" 와 날짜.
- 남은 확인: `raw_daily_refs` 새 출력 = `refs_old_1012.json`(scratch `af-mem/refs_peak.py`), KR 세션 digest 동일(`kr_session_peak.py`).

## 4. Python→Rust 이관(46 인벤토리 `fff6f02c…/py-inventory/py-inventory.md`)

- #1 완료(미빌드) · #2 완료(미빌드) · #3 features·rows 완료(미빌드, 미리보기 밖).
- #3 남은 것: events·kr_events·corporate_actions·DART fundamentals(ingest_events/ingest_fundamentals/ingest_kr_events/
  commit_corporate_actions)의 읽기·커밋도 Rust 로 — 병합 규칙은 이미 Rust(`stock_data::rows_merge::{events, immutable,
  fundamentals}`), Arrow → 타입 행 변환과 `commit_batch` 경로만 필요. 파이썬 merge_*_rows 는 동일성 확인 뒤 지운다(지금은 정답으로 남김).
- #4 investor_flows 열 단위 입력: **#3 만으로 피크를 먼저 재고** 새 행 dict(81k × 92열) 비용이 크면 생산자(`ingest_investor_flows.flow_row`·
  `Collected`)를 열 누적으로 바꾸고 `rows_snapshot_commit` 에 열 입력을 더한다.
- #8 미착수(조사만): (a) `analysis_universe.lake_recent_instruments` → `stockcore.bars_instruments`(같은 집합, 단 격리 파일이면
  그 달을 건너뛰는 차이). (b) `ingest_benchmarks._committed_view` → 새 바인딩(기준지수 행 (ts, revision, source) + 다른 종목 라벨
  ts 집합만 Rust 에서, 날짜 변환은 파이썬). (c) `backfill_kr_values.held_values` → 열 키 집합 바인딩(Arrow cast 로 날짜 ISO).
- #9 미착수: us_nport 파서 Rust(주 1회, 43분). 전환 전에 일요일 05:00 실행 피크를 먼저 잰다.
- 각 건: 전/후 피크 실측을 커밋에 적고, 결과는 행 단위로 같아야 한다(골든). 추정으로 주장하지 않는다.

## 5. D 골든

`rust/stock-data/tests/golden_level_engine_real.rs` 의 `fixtures/level_engine_real_golden.json` 미생성. Windows 실 lake 에서
`STOCK_DATA_UPDATE_GOLDEN=1` 로 만들어 5종목 띠 요약을 검토·커밋 → 46 의 C 승인 자료. 33 에게 Windows 슬롯 요청해 둠.

**10-14 생성(리드 6e w8, 9284119cb) · 사람 검토(8f, 같은 날)** — 5종목(KR 000660·005930·247540, US AAPL·TSLA) × 일봉 기준(D1+W1
증거) · 시간봉 기준(+H1 존) × SINGLE/PER_TF. 띠는 D1-ATR 단위로 읽음(읽기 전용 요약 스크립트 `golden_review.py`, 8f scratch).

- **일봉 기준: 두 모드가 5종목 모두 띠 하나까지 같다.** PER_TF 는 두 항목 중 작은 허용폭을 쓰므로 D1 항목이 끼면 SINGLE 과
  같은 0.5×D1-ATR 이고, W1 끼리 0.5~1.0 D1-ATR 사이에 붙은 쌍은 이 표본에 없었다. 일봉만 읽는 소비자에겐 전환의 차이가 없다.
- **시간봉 기준: PER_TF 가 가격 근처 H1 구조를 제 띠로 남긴다.** SINGLE 은 H1 스윙을 0.5×D1-ATR 안의 D1 띠로 흡수해 가격 근처
  띠를 부풀린다: TSLA 가격을 품은 띠 2개가 364.02–404.35(≈3.6 D1-ATR)를 덮어 "다음 저항"이 0.77 ATR 위로 밀리는데, PER_TF 는
  품은 띠 372.88–378.17(0.47 ATR) · 다음 저항 379.71(0.15 ATR) · 다음 지지 364.02–371.15(0.60 ATR). 000660 저항
  1653000–1743000(1.07 ATR, 증거 9)이 1653000–1681000(0.33, 7) + 1686000–1743000(0.68, 2)로, 005930 은 0.09 ATR 아래 H1
  지지 247500–249500 이 새로 보이고, 247540·AAPL 도 근처 지지가 0.1~0.7 ATR 폭으로 갈린다. 띠 수 88 → 101(시간봉). 강도는
  나뉘어 낮아지지만 표시·정렬 전용(§6-1)이라 판단 입력이 아니다.
- **판단: STRUCTURE.CONFLUENCE = PER_TF 유지(46d737da0 승인 근거).** 진입 E·X 띠·`next_resistance_r`·`zone_hold_at_e` 는
  가격 근처 띠의 폭과 거리를 읽는데, SINGLE 은 그 둘을 H1 흡수로 체계적으로 넓힌다. 일봉 소비자는 동일.
- **생산 코드 이상(두 모드 공통, 골든 맞추기 아님): 띠 겹침·중첩.** 5종목 모두 모든 모드에서 같은 쪽 띠끼리 겹치는 쌍이 있다
  (합계 일봉 5쌍, 시간봉 SINGLE 8 · PER_TF 13), 한 띠가 다른 띠 안에 통째로 든 중첩 4~6쌍, 품은 띠와 저항 띠가 겹치는
  교차 1~3쌍(TSLA 일봉: 품은 띠 377.58–404.35 안에 "저항" 386.83–390.07 · 393.63–401.84). 원인 = 첫 구성원 고정 접기
  (`build_bands`: `e.lo − first.hi ≤ tol`) — 넓은 W1/존 상자가 띠의 합집합을 늘린 뒤 그 안의 항목이 첫 구성원 hi 에서 멀어
  새 띠를 연다. 문서대로의 동작이지만 소비자(띠 하나로 E 를 품는지, 다음 저항이 어디인지)에 앞뒤가 안 맞는 띠를 준다.
  **제안(리드 승인 대기):** 열린 띠의 합집합 안에 통째로 든 항목(`e.hi ≤ band.hi`)은 합류 — hi 를 늘리지 않으므로 전이 표류
  없음; 그 밖은 지금 규칙. 중첩·교차 겹침이 사라지고 부분 겹침만 남는다. 바꾸면 이 골든과 level_engine 골든을 Windows 에서
  다시 만들고 다시 읽어야 한다.

## 6. 다음 순서

1. 33 의 새 휠 알림 → 후 피크·동일성(커밋 경로, KR 세션, raw_daily_refs) → 데이터 단계(§3, 46 순서).
2. `210ec5eba`·`22fc9f7fe` 를 그때의 미리보기 위로 rebase 해 33 에게 보낸다(시험 목록: test_rows_snapshot_commit,
   test_stockbot_io_symbol_features, test_stockbot_io_market_context, test_session_profiles, test_kr_regular_session_values,
   test_ingest_investor_flows, test_backfill_kr_values, stock-data golden_rows_merge). kr_ssts 전/후 피크(`af-mem/features_peak.py
   old|new|compare`).
3. D 골든(Windows 슬롯).
4. #3 나머지 → #4(측정 뒤) → #8 → #9.
5. 10-14 장 마감 뒤: SB-43c 실시간 수집기 15:30/09:00 봉 대 KRX D1 대조(남은 점검).
6. 정리: scratch `af-vp/src`·`src3`(옛 트리 사본 약 10 MB), `af-vp/night/sb43b_scratch*`(dry 사본, 생기면), `af-mem/lake`·`features`(하네스
   사본), `C:\t\afpt`(pytest basetemp). 다른 세션 것은 지우지 않는다.

## 7. 함정

- **Start-Process 에 `bash.exe` 이름만 주면 System32 WSL bash** — WSL VM(1 GB)이 뜬다. Git Bash 는 전체 경로.
- **taskkill /T 가 MSYS bash 루프를 놓친다** — 끈 뒤 명령줄로 다시 찾아 0 개 확인(오늘 재개 루프가 살아 크레온을 끝까지 씀, 결과는 같은 재관측).
- **백그라운드 Bash/Monitor 는 저메모리에 잘린다** — 긴 lake 작업은 1회성 예약 작업(PS 5.1)으로.
- `commit_partition`·`build_session_profiles` 는 **기본이 GC** — 오늘 밤 같은 작업은 `--no-gc`.
- `snapshot.rows` 를 쓰는 새 호출부를 만들지 말 것 — `commit_snapshot`/`features_snapshot_commit`/`rows_snapshot_commit` 을 쓴다.
- 크레온 전체 실행은 2025-01 뒤 조용히 죽었다(exit 127, 원인 미확인). 메모리 피크는 이제 444 MB.
- 패치 스크립트: CRLF 파일은 정규화 후 1회 일치 단언, `#[test]` 앞 끼우기는 doc 주석 위로, heredoc 이 막히면 Write 로 .py.
- `Result<T>` 별칭 함정(33 공지): 바꾼 파일에서 `Result<.*,` 를 grep 해 어느 Result 인지 확인.
- 저장 위치: 운영 lake = 저장소 `data/lake/canonical`(features 는 `data/lake/features`). 테스트는 실 data 에 쓰지 않는다.
