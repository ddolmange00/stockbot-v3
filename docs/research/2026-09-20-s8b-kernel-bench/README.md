---
type: research
status: final
date: 2026-09-20
owner_id: PLAN 20 PURE KERNEL (plan/impl/IMP-20-KERNEL.md §12 · Acceptance "benchmark evidence 저장")
source: rust/stock-data/examples/kernel_bench.rs (seed 20260920) 실행 출력 — 원시 6회분 = bench_result.json `raw_runs`
---

# S8 B — `stock-data` 순수 커널 성능 fixture 측정 (IMP-20 §12)

> 측정만 한다. 커널 코드(`rust/stock-data/src/**`)는 한 줄도 바꾸지 않았다.
> 수치의 1차 출처 = `bench_result.json`(이 폴더). 아래 표는 그 파일의 요약이다.

## 1. 측정 조건

| 항목 | 값 |
|---|---|
| 장비 | AMD Ryzen AI 7 350 w/ Radeon 860M · 8 코어 / 16 스레드 · 기준 클럭 2,000 MHz |
| RAM | 32,811,500 KB (실측 `Get-CimInstance Win32_OperatingSystem`) |
| OS | Microsoft Windows 11 Home 10.0.26200 |
| 툴체인 | rustc 1.97.1 (8bab26f4f 2026-07-14) x86_64-pc-windows-msvc · cargo 1.97.1 |
| 빌드 | `--release` |
| 반복 | 프로세스 1회 실행 = 1 반복. `cargo run` 3회의 **중앙값**을 보고하고 원시 3회 값을 병기 |
| 합성 데이터 | 고정 시드 LCG + SplitMix64 finalizer, `SEED = 20_260_920`. 가격 = KR 정수 원(`Price` scale 0), 전 봉 `Bar::new` 통과(봉 불변식 만족) |

유니버스: 8,500 심볼 × D1 300봉 생성(= 2,550,000봉) + HOT 50 심볼 × M1 390봉(= 19,500봉), 합계 2,569,500봉.
①② 단계는 그중 **뒤 252봉**("D1 1년")만 읽는다. 300봉을 생성한 이유는 §4-③에 적었다.

측정 대상 커널(모두 `rust/stock-data` 현행 API):

| 단계 | 호출 |
|---|---|
| ① `indicators_universe` | 심볼당 `wilder_atr(14)` + `wilder_rsi(14)` + `sma(20)` + `bollinger_bands(20, 2.0)` + `avg_volume(20)` 5개를 한 계측 구간으로 |
| ② `swings_universe` | `structure::detect_swings(bars, &SwingParams::default(), Some(volumes))` |
| ③ `trend_state_warm_252` / `_300` | `regime::compute_trend_state` — 252봉(warmup 게이트 아래)과 300봉(게이트 통과) 두 벌 |
| ④ `resample_hot_m1_h1` | `resample::resample` M1→H1, KR 세션(anchor 09:00 KST, left-closed, start label, grace 0) |

유니버스 생성과 심볼별 `Vec<Price>`/`Vec<i64>` 컬럼 추출은 **계측 구간 밖**이다(호출자의 데이터 적응이지 커널 비용이 아니다).
생성 시간은 따로 적는다: 중앙값 **129.8 ms**(원시 136.084 / 129.834 / 125.755), 할당 298,693,200 B / 25,554건.

## 2. 측정값

wall = 해당 단계 전체 벽시계, p50/p95/max = **항목(심볼) 1건당** 소요. 원시 3회는 실행 순서대로다.

| 단계 | 항목 수 | wall 중앙값 | wall 원시 3회 (ms) | p50 | p95 | max 원시 3회 (µs) | 할당 바이트 | 할당 횟수 | warmup `None` |
|---|---:|---:|---|---:|---:|---|---:|---:|---:|
| ① indicators_universe | 8,500 | **42.58 ms** | 41.917 / 42.580 / 42.607 | 4.8 µs | 5.9 µs | 38.8 / 23.4 / 20.5 | 51,272,120 | 25,502 | 0 (5개 커널 전부) |
| ② swings_universe | 8,500 | **2,235.87 ms** | 2235.872 / 2251.034 / 2203.391 | 258.8 µs | 285.4 µs | 791.5 / 981.9 / 904.8 | 2,160,546,840 | 2,051,508 | 빈 결과 0 |
| ③-a trend_state_warm_252 | 500 | **0.76 ms** | 0.756 / 0.695 / 0.874 | 1.3 µs | 2.4 µs | 3.9 / 9.1 / 5.2 | 4,024 | 2 | **500 / 500** |
| ③-b trend_state_warm_300 | 500 | **12.62 ms** | 12.894 / 12.547 / 12.618 | 24.6 µs | 27.8 µs | 69.9 / 74.3 / 51.1 | 9,368,024 | 4,002 | 0 |
| ④ resample_hot_m1_h1 | 50 | **0.34 ms** | 0.291 / 0.343 / 0.401 | 6.2 µs | 10.6 µs | 11.3 / 13.4 / 19.9 | 116,424 | 152 | 빈 결과 0 |

**peak RSS = 291.4 MiB** (3회 모두 291.4 — 원시 291.4 / 291.4 / 291.4. PowerShell `1MB` = 2^20).
프로세스 전체 벽시계 = 6.537 / 6.394 / 6.258 s. 이 값은 생성 + 5개 단계를 **두 번**(계측 패스 + 할당 프로파일 패스) 돈 합계라서 단계 wall 합의 약 2배다.

각 단계 checksum 은 6회 실행(cargo 3회 + 직접 실행 3회) 전부 동일했다 — 최적화로 계산이 삭제되지 않았다는 증거(`bench_result.json` 의 `checksum_stable: true`).

## 3. 측정 방법 — 축별로 어떻게 재었나

- **wall / p50 / p95** — 예제 안 `std::time::Instant`. Windows QPC 분해능 때문에 개별 항목 값은 100 ns 격자에
  양자화된다(표의 µs 소수 첫째 자리까지가 유효). 백분위는 nearest-rank.
- **peak RSS** — 프로세스 **밖에서** 실측. PowerShell `Start-Process -PassThru` 로
  `target/release/examples/kernel_bench.exe` 를 띄우고 종료까지 `Process.WorkingSet64` 를 20 ms 간격으로
  폴링해 최댓값을 취했다(회당 175~183 샘플). `Process.PeakWorkingSet64` 는 종료 후 읽히지 않아(-1)
  쓰지 않았다. 폴링 방식이므로 **20 ms 사이의 순간 첨두는 놓칠 수 있다**(§6).
- **allocation bytes** — 예제 파일 안에서 `System` 을 감싼 계수 `GlobalAlloc` 로 실측.
  계측 패스에서는 **꺼져 있고**(할당당 relaxed atomic load 1회), 켠 상태의 별도 패스에서만 세며 그 패스의
  시간은 버린다. 값은 **요청 바이트 누계(churn)** 이고 해제를 상계하지 않는다 — 상주 첨두는 peak RSS 쪽이다.
- 전역 할당자 교체·`Instant`·`expect` 는 **예제 타깃 안에서만** 쓰였다. `rust/stock-data/src/**` 는 무변경이고
  `#![forbid(unsafe_code)]` 도 그대로다.

## 4. 해석 (측정값이 말하는 것만)

① **`detect_swings` 가 전체를 지배한다.** 유니버스 한 바퀴에서 ①③④ 합이 56.3 ms 인데 ② 혼자 2,235.9 ms —
전체 2,292.2 ms 의 **97.5%** 다. 심볼당 258.8 µs 는 지표 5종 합(4.8 µs)의 **54배**다.

② **원인은 알려진 O(n²) 재계산이고, 할당 계수가 그것을 자릿수까지 재현했다.** `detect_swings` 는 봉마다
`reversal_threshold` → `wilder_atr(&bars[..=index], 14)` 를 다시 부르고(`rust/stock-data/src/structure/swings.rs:119`),
그 호출이 매번 `Vec<f64>` 하나를 새로 잡는다(`rust/stock-data/src/indicators.rs:148`).
ATR warmup(`index < 14`)에서는 Vec 을 잡기 전에 `Ok(None)` 으로 빠지므로 심볼당 할당은 index 14~251 의
**238회** + 출력 `Vec<Swing>` 증설 몇 회여야 하는데, 실측은 (2,051,508 − 집계용 2건) ÷ 8,500 = **241.4회** 다.
할당량도 2,160,546,840 ÷ 8,500 = 254,182 B 로, `Σ(i=14..251) i × 8 B = 252,280 B` + 출력 Vec 증설분과 맞는다.
**증분 ATR 이 없다**는 워커 보고가 수치로 확인됐다. (개선은 이 작업 범위 밖 — 측정만 했다.)

③ **`compute_trend_state` 는 252봉에서 전부 `Ok(None)`** 이다(500/500). `regime::MIN_TREND_BARS = 264`
(`rust/stock-data/src/regime.rs:42`)가 D1 1년(252봉)보다 크기 때문이다. 이때의 1.3 µs 는 계산이 아니라
`check_series` 한 바퀴 + 길이 게이트 비용이다 — 할당 2건(4,024 B)은 전부 이 예제의 집계용 `Vec` 이고
**커널 자체 할당은 0** 이다. 커널을 실제로 돌린 값을
남기려고 같은 심볼의 300봉 계열을 따로 쟀고(③-b), 24.6 µs/심볼 · 500건 12.6 ms 가 나왔다.
**252봉 결과를 0 이나 sideways 로 강등하지 않았다** — 500건 모두 warmup `None` 으로 집계했다.

④ **지표·리샘플은 병목이 아니다.** 8,500 심볼 지표 5종이 42.6 ms(심볼당 4.8 µs, p95 5.9 µs),
HOT 50 리샘플이 0.34 ms(건당 6.2 µs, p95 10.6 µs)다. ①의 할당 25,502건 = 8,500 심볼 × 3회
(`wilder_atr` 의 TR `Vec` + `wilder_rsi` 의 gains/losses `Vec` 2개) + 집계용 2건으로, 심볼당 상수 할당이다.

⑤ **RSS 291.4 MiB 는 대부분 입력 데이터다.** 실측 `size_of::<Bar>() = 96 B` × 2,569,500봉 = 246.7 MB
(235.2 MiB)에 심볼별 closes(8,500 × 252 × 16 B = 34.3 MB) · volumes(= 17.1 MB)를 더하면 298.1 MB
(284.3 MiB) — 관측 peak 의 97.6% 다. 즉 이 수치는 커널의 작업 메모리가 아니라 **유니버스 상주 비용**이고,
②가 만드는 2.16 GB 는 즉시 해제되는 churn 이라 RSS 를 밀어올리지 않았다.

## 5. 재현

```bash
cd C:/Users/ddolm/orca/stockbot-v3/rust
cargo run -p stock-data --release --example kernel_bench     # 3회, JSON 한 줄 + 사람용 표
cargo clippy -p stock-data --all-targets -- -D warnings
rustfmt --edition 2024 --check stock-data/examples/kernel_bench.rs
```

peak RSS 는 위 실행만으로는 안 나온다 — §3 의 외부 폴링이 따로 필요하다.

## 6. 측정하지 않은 축 (NOT_MEASURED)

- **20 ms 폴링 사이의 순간 RSS 첨두** — 폴링 방식의 구조적 한계. 기록한 291.4 MiB 는 하한이다.
- **단계별 상주 메모리 분리** — RSS 는 프로세스 단위로만 쟀다. 커널별 상주 증분은 NOT_MEASURED.
- **해제를 상계한 순(net) 메모리** — 계수 할당자는 요청 바이트만 센다. 단계별 순 사용량은 NOT_MEASURED.
- **멀티스레드·병렬 처리량** — 전부 단일 스레드 순차 측정. 병렬 확장성은 NOT_MEASURED.
- **Python 원본과의 성능 대비** — 같은 fixture 의 Python 측 시간은 재지 않았다. 속도 비교 근거 없음.
- **다른 장비·전원 프로필·실제 부스트 클럭** — 이 PC 1대, 1개 조건. `Get-CimInstance` 가 준 2,000 MHz 는
  기준 클럭이고 부하 중 실클럭은 NOT_MEASURED.
- **계수 할당자 OFF 상태의 잔여 오버헤드** — 할당당 relaxed atomic load 1회가 남는다. 그 크기를 따로
  대조 실행으로 재지 않았으므로 NOT_MEASURED(표의 wall 은 그만큼 상한이다).
- **③-b 의 300봉 조건** — IMP-20 §12 가 정한 "D1 1년"이 아니라 warmup 게이트를 넘기려고 이 fixture 가
  덧붙인 조건이다. 실제 운용 히스토리 길이에서의 값은 이 수치가 아니다.
- **`quant`·`calendar`·`cost`·`factor`·`breadth`·`tick` 등 나머지 `stock-data` 모듈** — IMP-20 §12 가 지정한
  대표 4종만 쟀다. 나머지 모듈 비용은 NOT_MEASURED.

## 2026-09-21 증분 ATR 후 재측정

> §4-② 가 지목한 `detect_swings` 의 봉당 `wilder_atr(&bars[..=index], 14)` 재호출을 **결과가
> bit-identical 인 증분 계산**(`indicators::wilder_atr_prefixes` — 한 번의 전진 패스로 모든 prefix ATR)
> 으로 바꾼 뒤 같은 fixture·같은 장비(§1)로 다시 쟀다. 커널 의미는 바꾸지 않았다(아래 ③).
> 위 §1~§6 은 2026-09-20 변경 **전** 측정이고 그대로 둔다.

### ① `swings_universe` 전 / 후

같은 바이너리(`--release`)를 전/후 각각 빌드해 연속 실행했다. 전 = `detect_swings` 가 봉마다
`reversal_threshold`(내부에서 `wilder_atr` 재호출)를 부르던 코드, 후 = 현행 코드.

| 축 | 전 | 후 | 배수 |
|---|---:|---:|---:|
| wall 중앙값 (8,500 심볼) | **2,222.79 ms** | **48.26 ms** | **46.1×** |
| wall 원시 3회 (ms) | 2213.38 / 2222.94 / 2222.79 | 48.79 / 47.42 / 48.26 | — |
| 심볼당 p50 | 257.9 µs | 5.4 µs | 47.8× |
| 심볼당 p95 | 278.1 µs | 6.7 µs | 41.5× |
| 할당 횟수 | **2,051,508** | **45,508** | **45.1×** |
| 할당 바이트 | 2,160,546,840 | 84,642,840 | 25.5× |
| checksum | 131672 | 131672 | 동일 |

전 쪽은 checksum 확보용 4회차를 더 돌렸고 2,226.88 ms 였다. 후 쪽은 아래 ④의 공식
`cargo run` 1회가 47.35 ms 였다.

심볼당 할당 횟수는 (2,051,508 − 집계용 2) ÷ 8,500 = **241.35회** → (45,508 − 2) ÷ 8,500 = **5.35회**.
§4-② 가 세어둔 대로 전 쪽 241.35 = ATR 재호출 `Vec<f64>` **238회**(index 14~251) + 출력 `Vec<Swing>`
증설 3.35회였고, 후 쪽 5.35 = prefix `Vec<Option<AtrValue>>` 1회 + true-range `Vec<f64>` 1회 +
**같은** 출력 Vec 증설 3.35회다. 즉 없어진 것은 정확히 봉당 ATR 재계산분이다.

### ② 유니버스 한 바퀴에서의 비중

후 측정 1회(④의 원시 출력) 기준 ① 40.41 + ② 47.35 + ③-a 0.54 + ③-b 6.90 + ④ 0.16 = **95.36 ms**,
그중 `detect_swings` 는 **49.7%** 다(전: 2,292.2 ms 중 97.5%). 이제 지표 5종(40.41 ms)과 같은 자릿수다.
③-b 가 이 실행에서 6.90 ms 로 나온 것은 §2 표(12.62 ms)와 다르며 이 커밋의 변경과 무관하다 —
`compute_trend_state` 코드는 무변경이고 실행 시점 조건 차이다. 비중 계산은 같은 실행 안의 값끼리만 했다.

### ③ 의미 보존 근거 (측정이 아니라 대조)

- `wilder_atr_prefixes(&bars, p)[i]` 와 `wilder_atr(&bars[..=i], p)` 를 500봉 결정론 fixture ×
  period {2, 14, 20} 전 인덱스에서 `f64::to_bits()` 로 대조 — 일치
  (`rust/stock-data/tests/golden_indicators.rs::wilder_atr_prefixes_are_bit_identical_to_the_per_prefix_calls`).
- `detect_swings` 결과를 **봉당 `wilder_atr` 재호출 알고리즘을 테스트 안에 그대로 옮긴 참조 구현**과
  대조 — 500봉 × 파라미터 4벌 + 손계산 12봉 fixture × 3벌에서 pivot 개수·index·kind·price·
  `vol_strength`(bit 단위)가 전부 일치
  (`rust/stock-data/tests/golden_structure.rs::detect_swings_equals_the_per_bar_atr_reference_on_a_500_bar_walk`).
- 벤치 `swings_universe` checksum(8,500 심볼의 확정 pivot 총수)이 전·후 **131672 로 동일**.
- 기존 손계산 golden 은 한 건도 수정하지 않았고 전부 통과한다(`cargo test -p stock-data` 487 passed).

### ④ 원시 출력 (후, `cargo run -p stock-data --release --example kernel_bench` 1회)

```text
kernel_bench — seed 20260920, 8500 symbols x 300 D1 bars + 50 x 390 M1 bars
generation: 121.6 ms, 298693200 alloc bytes / 25554 allocs

stage                    items     wall ms     p50 us     p95 us     max us     alloc bytes      allocs
--------------------------------------------------------------------------------------------------------
indicators_universe       8500       40.41      4.600      5.300     23.500        51272120       25502
swings_universe           8500       47.35      5.400      6.000     18.400        84642840       45508
trend_state_warm_252       500        0.54      1.000      1.400      7.900            4024           2
trend_state_warm_300       500        6.90     13.500     14.000     55.900         9368024        4002
resample_hot_m1_h1          50        0.16      3.100      3.500      6.100          116424         152

honest-None / empty counts (never downgraded to 0):
  indicators_universe    wilder_atr=0 wilder_rsi=0 sma=0 bollinger_bands=0 avg_volume=0
  swings_universe        detect_swings_empty=0
  trend_state_warm_252   compute_trend_state=500
  trend_state_warm_300   compute_trend_state=0
  resample_hot_m1_h1     resample_empty=0

checksums (guard against dead-code elimination):
  indicators_universe    6197505392.294445
  swings_universe        131672
  trend_state_warm_252   0
  trend_state_warm_300   -97
  resample_hot_m1_h1     300
```

해당 실행의 JSON 한 줄 중 `swings_universe`:

```json
{"id":"swings_universe","label":"8,500 x D1 252: detect_swings(SwingParams::default())","items":8500,"wall_ms":47.3508,"per_item_p50_us":5.4,"per_item_p95_us":6.0,"per_item_max_us":18.4,"warmup_none":[{"kernel":"detect_swings_empty","none":0}],"alloc_bytes":84642840,"alloc_count":45508,"checksum":131672.0}
```

전 쪽 같은 항목:

```json
{"id":"swings_universe","label":"8,500 x D1 252: detect_swings(SwingParams::default())","items":8500,"wall_ms":2226.8816,"per_item_p50_us":256.8,"per_item_p95_us":278.0,"per_item_max_us":1237.4,"warmup_none":[{"kernel":"detect_swings_empty","none":0}],"alloc_bytes":2160546840,"alloc_count":2051508,"checksum":131672.0}
```

### ⑤ 이번에 측정하지 않은 축 (NOT_MEASURED)

- **peak RSS** — §3 의 외부 폴링을 다시 돌리지 않았다. 할당 churn 이 2.16 GB → 84.6 MB 로 줄었지만
  그 churn 은 애초에 RSS 를 밀어올리지 않았으므로(§4-⑤) RSS 변화는 **미측정**이다.
- **Python 원본 대비 성능** — 여전히 재지 않았다.
- `bench_result.json` — 이 폴더의 파일은 2026-09-20 전 측정치 그대로다. 위 수치의 1차 출처는 이 절의
  원시 출력이다.
