---
type: research
status: final
date: 2026-09-21
owner_id: PLAN S8 §E (plan/S8.md:79 "lake 파티션 상수 실측 벤치(8,500 종목 listing/file-count, row-group·파일 크기)" + plan/S8.md:76 E-5a 잔여 "월 파티션 재작성 비용 벤치" · `rust/stock-domain/src/lake.rs:48` "Measured tuning is S8 E")
source: rust/stock-lake/examples/bench_s1.rs (seed 20260921) + rust/stock-migrate bars --apply 실행 출력 — 원시 수치 = 이 폴더의 bench_result.json
---

# S8 E — lake 파티션 상수 실측 (`ARCHITECTURE.md` §6)

> 측정만 한다. 계약 코드(`rust/stock-domain/src/lake.rs`·`rust/stock-lake/src/**`)는 한 줄도 바꾸지 않았고
> 상수도 그대로다. `HEARTBEAT_ROWS` A/B 는 상수 수정이 아니라 `CommitRequest::heartbeat_rows` 인자로만 했다.
> `data/` 아래에는 아무것도 쓰지 않았다 — 모든 산출물은 세션 scratch 디렉터리에 있다.
> 수치의 1차 출처 = `bench_result.json`(이 폴더). 아래 표는 그 파일의 요약이다.

측정 대상 상수 (실측 확인 `stockcore.lake_constants()` = `{'intraday_default_buckets': 16, 'max_buckets': 256,
'min_file_bytes': 8388608, 'target_row_group_rows': 1048576}`):

| 상수 | 값 | 정의 위치 |
|---|---:|---|
| `TARGET_ROW_GROUP_ROWS` | 1,048,576 | `rust/stock-domain/src/lake.rs:50` |
| `MIN_FILE_BYTES` | 8,388,608 (8 MiB) | `rust/stock-domain/src/lake.rs:53` |
| `INTRADAY_DEFAULT_BUCKETS` | 16 | `rust/stock-domain/src/lake.rs:56` |
| `MAX_BUCKETS` | 256 | `rust/stock-domain/src/lake.rs:59` |
| `HEARTBEAT_ROWS` (실제 방출 row group) | 131,072 | `rust/stock-lake/src/commit.rs:46` |
| 파티션 기간 | intraday = 일(+bucket) · D1 = 월 · W1 = 연 | `rust/stock-domain/src/lake.rs:bars_period` |

## 1. 측정 조건

| 항목 | 값 |
|---|---|
| 장비 | AMD Ryzen AI 7 350 w/ Radeon 860M · 8 코어 / 16 스레드 · 기준 클럭 2,000 MHz |
| RAM | 32,811,500 KB (`Get-CimInstance Win32_OperatingSystem`) |
| 디스크 | SK hynix PC801 HFS001TEJ9X101N NVMe SSD 1,024,209,543,168 B · C: NTFS (scratch·lake 모두 이 볼륨) |
| OS | Microsoft Windows 11 Home 10.0.26200 |
| 툴체인 | rustc 1.97.1 (8bab26f4f 2026-07-14) x86_64-pc-windows-msvc · cargo 1.97.1 |
| 빌드 | `--release` |
| Parquet | `parquet` 58.4.0 · 압축 ZSTD(기본 레벨) · `set_max_row_group_row_count(TARGET_ROW_GROUP_ROWS)` |
| 합성 시드 | `SEED = 20_260_921` (LCG + SplitMix64). 같은 시드 = 같은 바이트 |

## 2. D1 실데이터 — `data/observe/chart_series/*_1d.json` → `bars.v1` Parquet

`stock-migrate bars --apply`(승인 파일 불필요 — `rust/stock-migrate/README.md` §3 "`bars --apply` 는 lake 에
**추가만** 하므로 승인 파일을 요구하지 않는다"). `--lake-root` 는 scratch 의 빈 디렉터리이고 `data/` 는 읽기만 했다.

### 2-1. 실행 3회 (매번 빈 lake)

| 회차 | wall (ms) | peak working set (MiB) | files_ok | partitions | rows | mismatches |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 6,556.7 | 172.2 | 1,155 | 88 | 794,854 | 0 |
| 2 | 6,988.9 | 167.6 | 1,155 | 88 | 794,854 | 0 |
| 3 | 6,831.1 | 164.4 | 1,155 | 88 | 794,854 | 0 |

### 2-2. 입력 대 산출

| 축 | 값 |
|---|---:|
| 입력 JSON 파일 | 1,155 |
| 입력 JSON 바이트 | 130,927,940 (124.86 MiB) |
| 산출 Parquet 바이트 | 13,275,485 (12.66 MiB) |
| lake 전체 on-disk 바이트 | 15,614,324 |
| lake 파일 수 / 디렉터리 수 | 264 / 358 |
| 파티션 수 | 88 (KR 38 + US 50, 2022-08 ~ 2026-09) |
| 행 수 | 794,854 |

파일 264 = Parquet 88 + manifest 88 + `CURRENT` 88.

### 2-3. 파티션 수치 (88개 집계)

| 집계 | 파티션 | rows 합 | Parquet bytes 합 | bytes/row | row group 합 | 파티션당 row group | footer 합 | ZSTD 배율 | manifest+CURRENT 합 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 전체 | 88 | 794,854 | 13,275,485 | 16.70 | 88 | 1 | 272,180 | 1.82× | 2,338,839 |
| KR | 38 | 705,596 | 11,045,288 | 15.65 | 38 | 1 | 119,037 | 1.81× | 2,061,801 |
| US | 50 | 89,258 | 2,230,197 | 24.99 | 50 | 1 | 153,143 | 1.89× | 277,038 |

| 분포 | rows min / med / max | bytes min / med / max | manifest+CURRENT min / med / max | ≥ 8 MiB 파티션 |
|---|---|---|---|---:|
| 전체 | 5 / 2,181 / 23,135 | 4,577 / 52,438 / 350,809 | 579 / 6,510 / 59,979 | 0 |
| KR | 878 / 18,980 / 23,135 | 21,021 / 297,175 / 350,809 | 8,448 / 54,450 / 59,979 | 0 |
| US | 5 / 1,828 / 2,430 | 4,577 / 46,072 / 59,424 | 579 / 5,570 / 6,910 | 0 |

최대 파티션 = `market=KR/tf=D1/period=2025-07`: 23,135행 · 350,809 B(0.335 MiB) · 1 row group([23,135]) ·
footer 3,138 B · 미압축 621,924 B · manifest+CURRENT 58,041 B.

### 2-4. 파티션 1개 전체 읽기

`market=KR/tf=D1/period=2025-07`(23,135행, 350,809 B), 7회 중앙값.

| 경로 | verify | 중앙값 (ms) | 최솟값 (ms) |
|---|---|---:|---:|
| Rust `stock_lake::read_partition` | sha256 | 3.978 | 3.543 |
| Rust `stock_lake::read_partition` | none | 3.667 | 3.353 |
| Python `stockcore.lake_read_bars` | sha256 | 47.294 | 43.314 |
| Python `stockcore.lake_read_bars` | none | 42.182 | 40.368 |

두 경로 모두 `quarantined = []`, generation 1, 23,135행을 돌려줬다.

## 3. S1 합성 — HOT 종목 × 하루 1초봉, 16 버킷

`bars_partition_bucketed(KR, S1, 2026-09-18, id, buckets)` 규칙대로 버킷을 나누고 **버킷 하나 = 파티션 하나 =
commit 하나**로 썼다. 행 정렬 키 `(instrument_id, ts_ns, revision)`·스키마·`turnover` 비-NULL 은
`stock-stream` production 경로(`pipeline.rs::take_ready` → `LakeWriter::commit`)와 같게 맞췄다.

### 3-1. HOT 40 종목 × 23,400초 = 936,000행 (계약 구성: buckets = 16)

| heartbeat_rows | 파티션 | rows | Parquet bytes | bytes/row | row group 합 | 생성 (ms) | commit 합 (ms) | 프로세스 wall (ms) | peak WS (MiB) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 131,072 | 14 | 936,000 | 20,467,413 | 21.867 | 14 | 104.5 | 3,418.1 | 3,659.1 | 154.1 |
| 1,048,576 | 14 | 936,000 | 20,467,413 | 21.867 | 14 | 105.9 | 3,470.1 | 3,724.6 | 156.2 |

버킷별 (heartbeat 131,072; 1,048,576 은 바이트가 같다):

| bucket | 종목 | rows | bytes | row group | row group rows | footer | 미압축 | manifest+CURRENT | commit (ms) |
|---|---:|---:|---:|---:|---|---:|---:|---:|---:|
| 00 | 5 | 117,000 | 2,490,464 | 1 | [117,000] | 3,189 | 3,089,318 | 570 | 420.8 |
| 02 | 3 | 70,200 | 1,518,940 | 1 | [70,200] | 3,168 | 1,945,278 | 569 | 263.3 |
| 03 | 2 | 46,800 | 1,081,881 | 1 | [46,800] | 3,165 | 1,366,489 | 569 | 176.1 |
| 05 | 2 | 46,800 | 1,079,014 | 1 | [46,800] | 3,165 | 1,387,255 | 569 | 175.9 |
| 06 | 2 | 46,800 | 1,044,169 | 1 | [46,800] | 3,130 | 1,316,211 | 569 | 185.3 |
| 07 | 3 | 70,200 | 1,524,458 | 1 | [70,200] | 3,168 | 1,926,860 | 569 | 246.4 |
| 08 | 2 | 46,800 | 1,048,971 | 1 | [46,800] | 3,130 | 1,316,988 | 569 | 168.8 |
| 09 | 2 | 46,800 | 1,105,055 | 1 | [46,800] | 3,165 | 1,399,332 | 569 | 177.9 |
| 10 | 4 | 93,600 | 1,960,152 | 1 | [93,600] | 3,184 | 2,462,589 | 569 | 315.1 |
| 11 | 4 | 93,600 | 1,957,147 | 1 | [93,600] | 3,184 | 2,440,903 | 569 | 322.5 |
| 12 | 2 | 46,800 | 1,081,758 | 1 | [46,800] | 3,165 | 1,394,044 | 569 | 183.6 |
| 13 | 4 | 93,600 | 1,965,777 | 1 | [93,600] | 3,183 | 2,460,611 | 569 | 285.4 |
| 14 | 3 | 70,200 | 1,535,906 | 1 | [70,200] | 3,168 | 1,916,391 | 569 | 232.8 |
| 15 | 2 | 46,800 | 1,073,721 | 1 | [46,800] | 3,165 | 1,343,284 | 569 | 172.1 |

버킷 01·04 는 **비었다**(40 종목이 16 버킷에 2~5개씩). 버킷당 바이트 min/med/max = 1,044,169 / 1,311,997 /
2,490,464, 최대 2.375 MiB, **8 MiB 이상 0개**.

### 3-2. `heartbeat_rows` A/B — 같은 936,000행, buckets = 1 (한 파티션)

계약 구성(3-1)에서는 어떤 버킷도 131,072행에 닿지 않아 두 설정이 **바이트 동일**하다. 차이를 보려면 한
파티션이 131,072행을 넘어야 하므로 같은 데이터를 buckets = 1 로 다시 썼다.

| heartbeat_rows | rows | bytes | MiB | bytes/row | row group | row group rows | footer | 미압축 | ZSTD 배율 | commit (ms) | peak WS (MiB) |
|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|---:|---:|
| 131,072 | 936,000 | 19,663,130 | 18.752 | 21.008 | 8 | [131,072 ×7, 18,496] | 14,588 | 24,572,238 | 1.250× | 3,040.5 | 506.9 |
| 1,048,576 | 936,000 | 16,441,964 | 15.680 | 17.566 | 1 | [936,000] | 3,233 | 23,132,303 | 1.407× | 2,920.0 | 511.5 |

차이 = **3,221,166 B (19.6% 큼)**. 그중 footer 증가분은 11,355 B = 차이의 **0.35%** 뿐이다 — 나머지는
row group 경계마다 사전(dictionary)과 인코딩 상태가 초기화되면서 생긴 압축률 손실이다.

읽기 (7회 중앙값):

| 구성 | rows | sha256 (ms) | none (ms) |
|---|---:|---:|---:|
| buckets=1, hb 131,072 (8 RG, 18.75 MiB) | 936,000 | 103.546 | 92.818 |
| buckets=1, hb 1,048,576 (1 RG, 15.68 MiB) | 936,000 | 89.944 | 92.313 |
| buckets=16, hb 131,072, bucket=00 (1 RG, 2.375 MiB) | 117,000 | 14.811 | 12.783 |

### 3-3. 160 종목 × 23,400초 = 3,744,000행 (buckets = 16 — 버킷이 131,072행을 넘는 구간)

| heartbeat_rows | 파티션 | rows | bytes | MiB | bytes/row | row group 합 | footer 합 (비율) | 생성 (ms) | commit 합 (ms) | wall (ms) | peak WS (MiB) |
|---:|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|---:|
| 131,072 | 16 | 3,744,000 | 79,162,982 | 75.5 | 21.144 | 34 | 80,292 (0.10%) | 500.6 | 12,186.1 | 12,891.5 | 556.9 |
| 1,048,576 | 16 | 3,744,000 | 72,986,410 | 69.6 | 19.494 | 16 | 51,331 (0.07%) | 376.7 | 11,686.0 | 12,267.8 | 557.0 |

차이 = 6,176,572 B (**8.5% 큼**). 버킷 적재 편차: 종목 4 ~ 16개(중앙값 10), rows 93,600 ~ 374,400(중앙값
234,000), bytes 1,994,366 ~ 7,781,985. **8 MiB 이상 0개**(최대 7.42 MiB). 131,072 설정에서 파티션당 row
group 은 1·2·3 으로 갈렸고, 93,600행 버킷(=131,072 미만)은 두 설정의 바이트가 1,994,366 으로 동일하다.

읽기 (bucket=02, 374,400행, 7회 중앙값): hb 131,072 → sha256 42.864 / none 39.029 ms,
hb 1,048,576 → sha256 39.696 / none 36.059 ms.

## 4. 월 누적 스냅샷 재작성 비용 (실측)

`python/stockbot_io/jobs/ingest_bars.py` 는 거래일마다 직전 세대를 읽어 그날 행과 합친 뒤 **월 파티션 전체를
다음 세대로** 쓴다(모듈 docstring: "lake 세대는 델타가 아니다"). 실데이터 `market=KR/tf=D1/period=2025-07`
(23,135행 · 23 거래일)을 하루씩 누적 커밋해 그 비용을 쟀다.

| 축 | 값 |
|---|---:|
| 거래일 | 23 |
| 마지막 세대 rows / bytes | 23,135 / 350,809 |
| 첫날 세대 rows / bytes | 1,003 / 29,813 |
| 한 달 누적 기록 바이트 | 4,597,210 |
| write amplification | 13.10× (산술 하한 (D+1)/2 = 12.0×) |
| 파티션 디렉터리 on-disk (세대 23개 전부, gc 없음) | 5,932,133 |
| 총 소요 / 하루 commit 중앙값 | 1,851.0 ms / 76.9 ms |

부수 관측(같은 데이터, 커밋 모양만 다름): reader 가 돌려주는 1,024행 배치를 **합치지 않고** 그대로 커밋하면
"한 배치 = 한 Parquet 파일" 규칙 때문에 마지막 세대가 파일 23개가 되고, 같은 23,135행이 350,809 B → 503,086 B
(**43% 증가**), 읽기 4.175 ms → 13.018 ms(**3.1배**)가 된다. production 경로
(`stockcore.lake_commit_bars` → `let batches = [batch]`, `rust/stock-py/src/lake_io.rs:602`)는 파티션마다
파일 하나를 쓰므로 현재는 해당되지 않는다.

## 5. 외삽 [추정 — 측정값이 아니다]

측정한 bytes/row 를 그대로 곱한 산술 추정이다. 실제로는 행이 많아질수록 압축률이 좋아지므로(3-1 21.867 →
3-3 19.494 B/row) **상한에 가깝다**. 거래일 = 연 250일, 월 21일 가정.

| 시나리오 | 근거 bytes/row | rows | bytes | 파티션 | 파일 |
|---|---:|---:|---:|---:|---:|
| ①-a 8,500 종목 D1 5년 (KR) | 15.65 (§2-3 KR 실측) | 10,625,000 | 166,281,250 (158.6 MiB) | 60 (월) | 180 (parquet 60 + manifest 60 + CURRENT 60) |
| ①-b 위의 한 달 파티션 | 15.65 | 178,500 | 2,793,525 (2.66 MiB) | 1 | 3 |
| ② HOT 40 S1 250일 | 21.867 (§3-1 실측) | 234,000,000 | 5,116,853,250 (4.77 GiB) | 3,500 (일 14 × 250) | 10,500 |
| ③ 전 유니버스 8,500 S1 하루 (금지 구성) | 19.494 (§3-3 실측) | 198,900,000 | 3,877,356,600 (3.61 GiB) | 16 | 48 |
| ③′ 같은 구성, 40종목 기준 bytes/row | 21.867 | 198,900,000 | 4,349,346,300 (4.05 GiB) | 16 | 48 |

①-b 의 월 파티션은 `MIN_FILE_BYTES` 의 **33.3%**, row group 은 131,072 기준 2개 / 1,048,576 기준 1개다.
③ 의 버킷 하나는 12,431,250행 ≈ 231 MiB 이고 row group 은 131,072 기준 **95개** / 1,048,576 기준 12개다.
①-a 의 월 누적 재작성(§4 공식)은 월 2.66 MiB × (21+1)/2 ≈ 30.7 MiB/월 ≈ 368 MiB/년, 5년 세대를 gc 없이
전부 남기면 약 1.80 GiB(최종 데이터 0.16 GiB의 11배)다.

## 6. 결론 후보 (수치 근거)

① **`MIN_FILE_BYTES` 8 MiB 는 D1 월 파티션에서 지금도, 8,500 종목 유니버스에서도 발동하지 않는다.**
실측 88개 월 파티션 중 8 MiB 이상은 0개이고 최대가 350,809 B = 상한의 **4.2%**다. 8,500 종목으로 채워도
월 파티션은 추정 2.66 MiB = **33.3%**라 여전히 미달이다. 즉 이 상수를 "D1 의 컴팩션 바닥"으로 읽으면 모든
D1 파티션이 영구 컴팩션 대상이 되고, 실제로 의미를 갖는 곳은 intraday 버킷(§3-3 에서 1.90 ~ 7.42 MiB 로
8 MiB 문턱에 처음 접근)뿐이다. 상수를 timeframe 별로 갈라 읽거나, D1 에 대해서는 "파티션이 곧 컴팩션 단위"라고
명시하는 편이 수치와 맞는다.

② **버킷 16 은 HOT 40 종목에서 여유가 크고, 160 종목 규모에서 `MIN_FILE_BYTES` 와 맞아떨어진다.**
HOT 40 에서는 16 버킷 중 **14개만** 쓰이고(01·04 는 파일 0) 버킷당 2~5 종목 · 1.00~2.38 MiB 로 8 MiB 의
12~30% 에 머문다. 부속물 비용 자체는 문제가 아니다 — 파티션당 manifest+`CURRENT` 가 569~570 B 로
Parquet 의 0.05% 미만이다. 160 종목에서는 16 버킷이 전부 차고 1.90~7.42 MiB 로 8 MiB 바로 아래에 정렬된다. 즉
**16 은 "HOT 유니버스 약 150~170 종목"에 맞춰진 값**이고, 지금의 HOT 40 에서는 파일이 작은 쪽으로,
유니버스가 더 커지면 큰 쪽으로 어긋난다. FNV-1a 적재 편차는 40 종목에서 2~5(2.5배), 160 종목에서
4~16(4배)이라 버킷 수를 고정하는 한 최대/최소 버킷 격차 4배는 감수해야 한다.

③ **row group 131,072 의 비용은 footer 가 아니라 압축률이다.** 936,000행 한 파티션에서 131,072 는
1,048,576 대비 파일이 19.6% 크지만(19,663,130 vs 16,441,964 B) footer 증가분은 11,355 B = 차이의 **0.35%**에
불과하다. 3,744,000행/16버킷에서도 파일은 8.5% 크고 footer 비중은 0.10% vs 0.07%다. 읽기 시간 차이도
sha256 경로에서만 나타나고(103.5 vs 89.9 ms) verify=none 에서는 사라진다(92.8 vs 92.3 ms) — **더 읽는 게
아니라 더 해싱하는 것**이다. 반대로 131,072 가 사는 이유(lock heartbeat 간격 상한)는 그대로이고, HOT 40 ×
16 버킷이라는 계약 구성에서는 어떤 버킷도 131,072행에 닿지 않아 **두 설정이 바이트까지 동일**하다. 즉 이
상수의 비용은 "HOT 유니버스가 버킷당 131,072행(= 종목 5.6개/버킷)을 넘는 순간"부터 발생한다.

④ **월 누적 스냅샷 재작성은 D1 규모에서 무시 가능하다.** 23 거래일을 하루씩 누적 커밋했을 때 최종 350,809 B
파티션을 만드는 데 4,597,210 B 를 썼다(13.1×, 총 1.85 s / 하루 77 ms). 8,500 종목으로 외삽해도 월 약
30.7 MiB · 연 368 MiB 쓰기다. 실제 부담은 쓰기량이 아니라 **세대 누적**이다 — gc 를 돌리지 않으면 같은 달
디렉터리가 최종 350,809 B 대신 5,932,133 B(16.9배)를 차지하고, 5년 전체로는 추정 1.80 GiB(최종 0.16 GiB)다.
`ARCHITECTURE.md` §6 의 "벌크 인덱스는 최신 1 + 직전 1만 보존" 규칙이 lake 세대에도 적용돼야 한다는 뜻이다.

## 7. 재현

```bash
cd C:/Users/ddolm/orca/stockbot-v3/rust
cargo build -p stock-migrate --release
cargo build -p stock-lake --release --example bench_s1

# ② D1 실데이터 (data/observe 는 읽기만, lake 는 scratch)
target/release/stock-migrate.exe bars \
  --observe-root <repo>/data/observe --lake-root <scratch>/lake_d1 --out <scratch>/d1 --apply
target/release/examples/bench_s1.exe inspect --root <scratch>/lake_d1
target/release/examples/bench_s1.exe read --root <scratch>/lake_d1 \
  --partition "market=KR/tf=D1/period=2025-07" --reps 7 --verify sha256

# ③ S1 합성
target/release/examples/bench_s1.exe s1 --root <scratch>/lake_s1 --buckets 16 --heartbeat 131072
target/release/examples/bench_s1.exe s1 --root <scratch>/lake_s1b --buckets 16 --heartbeat 1048576

# ④ 월 누적 재작성
target/release/examples/bench_s1.exe monthly --src-root <scratch>/lake_d1 \
  --src-partition "market=KR/tf=D1/period=2025-07" --root <scratch>/lake_monthly
```

peak working set 은 위 실행만으로는 안 나온다 — PowerShell `Start-Process -PassThru` 로 띄우고 종료까지
`Process.Refresh()` + `WorkingSet64` 를 20 ms 간격으로 폴링해 최댓값을 취했다(회당 83~334 샘플).
Python 읽기 시간은 `.venv/Scripts/python.exe` + `stockcore.lake_read_bars`, `time.perf_counter` 7회 중앙값이다.

검증:

```bash
cargo clippy -p stock-lake --all-targets -- -D warnings   # 통과
rustfmt --edition 2024 --check stock-lake/examples/bench_s1.rs
cargo test -p stock-lake                                   # 통과 (예제 추가로 기존 골든 변화 없음)
```

## 8. 측정하지 않은 축 (NOT_MEASURED)

- **8,500 종목 실데이터 D1** — 디스크의 `chart_series` 1d 파일은 1,155개(KR 1,043 · US 112)뿐이다. §5 의
  8,500 종목 수치는 전부 외삽이고, 행 수가 늘면 압축률이 좋아지는 방향이라 상한에 가깝다.
- **전 유니버스 S1 하루 실측** — 198.9M 행을 실제로 쓰지 않았다. §5 ③ 은 산술 외삽이다.
- **`instrument_id` 술어 pruning 효과** — row group 통계로 한 종목만 골라 읽는 비용(이 lake 의 설계 목적)은
  재지 않았다. 측정한 읽기는 전부 **파티션 전체 읽기**다. row group 크기가 선택도에 주는 영향은 NOT_MEASURED.
- **compaction·gc 실행 비용** — `stock_lake::compaction::{compact, gc}` 는 호출하지 않았다. §6-④ 의 세대
  누적 수치는 "gc 를 돌리지 않았을 때"의 값이다.
- **W1(연 파티션)** — 커밋된 W1 데이터가 없어 한 건도 재지 않았다.
- **canonical 3종(`fundamentals`·`events`·`corporate_actions`) 연 파티션** — 이번 범위 밖.
- **20 ms 폴링 사이의 순간 RSS 첨두** — 기록한 peak working set 은 하한이다.
- **동시 writer/reader** — 전부 단일 프로세스·순차. 파티션 lock 경합 비용은 NOT_MEASURED.
- **다른 장비·전원 프로필·부스트 클럭** — 이 PC 1대, 1개 조건. 2,000 MHz 는 기준 클럭이고 부하 중 실클럭은
  NOT_MEASURED. 파일 캐시가 더운 상태의 반복 읽기라 콜드 캐시 읽기는 NOT_MEASURED.
- **합성 S1 데이터의 현실성** — 가격은 KR 호가단위 랜덤워크, 거래량은 U 자 가중 난수다. 실제 체결 분포
  (가격 군집·거래량 꼬리·`DEGRADED` 구간·revision > 0)와 다르면 압축률이 달라진다. `revision` 은 전부 0이다.
