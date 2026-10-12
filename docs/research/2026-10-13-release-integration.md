# 통합 릴리스 2026-10-13 — 브랜치 지도·병합 순서·예상 충돌 (33)

> 리드 46 지시(10-13 04:xx): 33이 통합 릴리스를 맡는다. 할 일은 통합 브랜치, 충돌 정리, 게이트(빌드·시험 1회), 설치 체크리스트다.
> 실제 병합과 게이트는 각 담당의 '마무리' 신호가 모이면 한 번에 한다. 설치는 오늘 밤 장 마감 뒤가 목표다.
> 이 문서는 지도 단계다. 측정 방법:
> - `git merge-tree --write-tree`로 작업 트리를 건드리지 않고 병합을 시뮬레이션했다(참조 없는 개체만 생김).
> - 스크립트는 scratch `33-release/conflict_map.py`.
> - 머리는 측정 시각(04:5x, 기준 6cd8780a·wp5 b1a7cdf3로 다시 돌림) 기준이다. 브랜치는 계속 움직이므로 마무리 신호 뒤 다시 돌린다.

## 1. 대상과 머리

| 담당 | 브랜치 | 머리 | 기준(123f7407+본선) 밖 고유 파일 | 비고 |
|---|---|---|---|---|
| 기준 | `c2-wp3` @ **6cd8780a** | 6cd8780a | 122 | c2-hot·c2-c3-int·02 confirm·intraday_levels·2a order_price·점수 커널·WP2/WP3·**SB-40 (a)(b)(c)**·V2 공장 기록·discovery.rs 중복 import 고침(없으면 컴파일 오류)·str32-wp5(738f6b5f까지). 리드 지정(04:4x). 123f7407에서 올라감. c2가 계속 올리므로 병합 직전에 다시 확인 |
| 02 | `str32-wp5` @ **b1a7cdf3** | b1a7cdf3 | 6 | 기준에 없는 2커밋: intraday_momentum 커널, IntradayMomentumV1, LakeRanks·discovery, S11, 점수 생산자 7개, rvol_tod(`REGULAR_SESSION_TOTALS_RULE` v2). 기준 바로 뒤에 한 번 더 병합한다. 충돌 나면 c2-wp3 쪽이 정본(리드) |
| 본선 | `s2a-stockbot` | 3dc43dfa | 39 | 운영 스크립트 정본(ee23a8c6·84bb79a1·68f79408·4d67eaf1·4a9f8c19), 검수 문서 |
| 33 | `wk/33-kr-regvol` | **c0fd7618** | 29 | 정규장 거래량. 04:3x에 WIP 커밋(미빌드, 09:00 슬롯에서 빌드·시험) |
| 33 | `wk/33-kisq2` | e4a39054 | 5 | SB-42 두 번째 시세 키(WIP, 미빌드) |
| 2a | `wk/2a-sb50` | 97ecb40f | 5 | SB-50 position |
| af | `wk/af-sb31` | d366af18 | 5 | SB-31/32 |
| af | `wk/af-sb43` | 03d5e6d9 | 5 | SB-43b 파이썬 |
| af | `wk/af-wp4a` | 1212818c | 28 | level_engine·volume_profile·CONFLUENCE 생산자, volume_profiles (a) |
| ec | `wk/ec-reviewC` | 67b1c6d5 | 10 | C1·C2·C3, 진행 중(다리 철회·X1·X2·X6·X10) |
| 5a | `worktree-agent-a6d30fa7e1375b66a` | eeb14c02 | 12 | G-01 데스크 계획·시나리오(골든 7개는 스크립트로 수정) |
| 5a | `wk/5a-brief` | 8bed7b09 | 158 | UI |

**넣지 않는 것**
- `str32-wp5`를 따로 넣지는 않는다. b1a7cdf3을 기준 바로 뒤에 한 번 병합하는 것으로 끝낸다(리드 04:5x).
- `c2-sb40` 1dcaeca9: 옛 WIP다. 같은 내용이 기준에 0bcf7dfd·123f7407로 다시 들어 있다.
- `wk/2a-paper-one-name`: 모의 도구, 별도 빌드(리드).

## 2. 병합 순서와 예상 충돌

| 순서 | 병합 | 결과 | 정리 |
|---|---|---|---|
| 0 | 6cd8780a ← s2a-stockbot | **깨끗함** | 운영 버튼은 본선 판 그대로 남는다(opsbuttons 전체 blob 일치 확인). 기준 쪽 변경 둘은 정당하다: deploy 기본 패키지 세트와 shadow_first_hour 기대값이 S03S 1.1.0(b2c4ff89). str32-wp5가 가져온 opsbuttons 사본은 본선의 조상이라 본선 판이 이긴다 |
| 0.5 | + str32-wp5 b1a7cdf3 | 깨끗함 | 기준과 겹치는 파일은 `runner.rs` 하나이고 글자 충돌은 없다 |
| 1 | + wk/33-kisq2 | 깨끗함 | — |
| 2 | + wk/af-sb31 | 깨끗함 | — |
| 3 | + wk/af-sb43 | 깨끗함 | — |
| 4 | + wk/2a-sb50 | 깨끗함 | — |
| 5 | + wk/33-kr-regvol | 깨끗함 | — |
| 6 | + wk/af-wp4a | **충돌 4파일** | 아래 §3 |
| 7 | + wk/ec-reviewC | 깨끗함 | — |
| 8 | + G-01(eeb14c02) | 깨끗함 | 리드가 걱정한 8071fa42(포지션 행 x)와도 글자 충돌은 없다 |
| 9 | + wk/5a-brief | 깨끗함 | 가장 크다(UI 158파일). 그래서 마지막에 둔다 |

**순서의 근거**
- 작고 서로 독립인 것을 먼저 넣는다.
- 공유 파일을 크게 건드리는 것(regvol·wp4a·ec·5a의 `runner.rs`)은 뒤로 몰아, 충돌이 나면 한 곳에서 본다.
- 각 단계 단독으로 기준 위에 얹어 보면 af-wp4a만 기준과 `structure/mod.rs` 한 곳에서 부딪힌다. 나머지는 단독으로 모두 깨끗하다.

## 3. 충돌 정리 방법 (af-wp4a)

모두 **둘 다 살린다**. 두 쪽이 같은 자리에 서로 다른 것을 하나씩 추가했다.

| 파일 | 상대 | 내용 | 정리 |
|---|---|---|---|
| `rust/stock-data/src/structure/mod.rs` | 기준 | 모듈 문서. wp4a가 `level_engine` 설명 두 줄을 넣은 자리 | wp4a 줄을 넣는다 |
| `rust/stock-lake/src/schema.rs` | regvol | 데이터셋 표 한 줄, import, 상수, 등록 표 항목 | `regular_session_values`와 `volume_profiles`를 둘 다 넣는다 |
| `rust/stock-lake/tests/golden_manifest.rs` | regvol | 데이터셋 이름 목록 | 둘 다 |
| `python/stockbot_io/jobs/_open_commit.py` | regvol | 두 병합 함수가 diff에서 엇갈림. 재관측·정정·보류 블록과 id 줄 | **손으로**: 두 함수를 각자 온전히 복원한다. regvol은 `REGULAR_SESSION_VALUES`·`row_id`, wp4a는 `_volume_profile`·`coarser`·`profile_id`. 섞인 줄이 없어야 한다 |

**글자 충돌은 없지만 함께 고친 파일**: 빌드에서 의미 충돌을 확인한다.
- `composition/runner.rs`: 기준·wp5·regvol·wp4a·ec·5a-brief 여섯 곳이 고쳤다.
- `stock-domain` `canonical.rs`·`lake.rs`·`arrow_schema.rs`, `stock-py/src/lake_io.rs`: regvol과 wp4a가 둘 다 새 데이터셋을 더했다. 데이터셋 개수를 단언하는 시험이 있으면 둘의 합으로 맞춘다.
- `stock-stream/src/collector.rs`: 기준·SB-42·5a-brief.
- `stock-data/src/volume_basis.rs`(regvol·af-sb31), `stock-host/tests/derive.rs`(af-sb31·wp4a), `surface_http/symbol_plan.rs`(regvol·G-01).

## 4. 게이트 (1회, 리드 슬롯)

정민님 지시(04:2x)에 따라 반복하지 않는다. 통합 머리 하나에 한 번만 돈다.

**조건**: 통합 worktree 하나에 자기 target을 둔다. 외부 crate만 씨앗으로 쓴다. JOBS=2. 1회성 예약 작업으로 돌린다.

**순서**
1. fmt;
2. clippy `-D warnings`(작업 공간 전체);
3. `cargo test` crate별로 나눠서(stock-data·domain·lake·analysis·position·strategy·execution·stream·host lib+tests);
4. release 빌드;
5. stockcore 휠;
6. pytest(전체 `tests/unit`, 그 휠로).

**실패 규칙**
- 실패는 그 단계 로그로 판단하고 담당에게 돌린다. 고친 뒤에는 실패한 단계부터 다시 돈다.
- G-01 골든 7개가 틀리면 그 7개만 `STOCK_HOST_UPDATE_GOLDEN=1`로 재생성하고 diff를 확인한다(리드).
- 09:00 regvol·SB-42 슬롯 결과로 그 두 브랜치가 미리 통과했는지 본다. 통과했다면 게이트에서 다시 따로 돌리지 않는다.

## 5. 설치 체크리스트 초안 (마무리 뒤 확정)

**0. regvol 백필 완료 확인 — 이것이 설치의 전제다** (리드 46 결정 04:5x)
- 이유: 설치 뒤 KR SETUPS는 2026-09-14(KRX 애프터마켓 개설) 이후 창 안의 **모든 KR 세션**이 `regular_session_values`에 행을 가져야 판정한다. 하나라도 없으면 그 종목은 `REGULAR_VOLUME_UNKNOWN`이 되어 판정을 안 한다(`derive.rs` `kernel_volumes`·`unknown_from`).
  - 백필 없이 설치하면 국장 Shadow 셋업이 전부 멈춘다.
- 순서:
  1. 09:00 슬롯에서 regvol(c0fd7618)·SB-42를 빌드한다.
  2. 백필 스크립트와 dry run을 준비한다. 새 휠로, 커밋 검증기(`stockcore.lake_validate_rows`)까지 거친다.
  3. 20:00 SB-43b lake 작업 뒤 **리드가** 백필을 실행한다. 표본 → 전체. 범위 `--from 2026-09-14`.
  4. 그다음 통합 설치를 한다.
- **확인 기준** (20세션이 아니라 이것이 정확한 조건이다):
  - KR 유니버스에서 '세션 ≥ 09-14이고 D1 봉이 있는데 regular_session_values 행이 없는 (종목, 세션)'이 **0건**이어야 한다.
  - 0건이 아니면 그 종목 목록을 리드가 받아들일지 정한다.
- 행이 안 나오는 경우: 그날 정규장 분봉(`bars/…/tf=M1`)도 장후 분봉(`bars_ext`)도 없을 때다(`volume_basis.rs:702-720` `kr_kernel_day` → None).
  - 실행 로그의 날짜별 `unknown` 수가 곧 그 수다. dry run에서 먼저 본다.
- 정지일처럼 D1 봉이 없는 세션은 검사 대상이 아니다. kernel_volumes는 저장된 봉만 돈다.
- 설치 뒤 매일: 저녁 쓰기(`minute-kr-daily.cmd`, M1 적재 직후)와 아침 쓰기(`kr-morning-chain.cmd` 1b)가 이어 쓴다. 적재 + 15분부터 읽힌다.

**0-1. 첫 부팅 비용**
- rvol_tod 규칙 v2 때문에 regular_sessions 캐시를 다시 계산한다. restore가 13 s에서 **93 s**로 는다.
- 첫 부팅 메모리 정점은 **3.7 GB**다(SB-19 실측).
- 설치 전 물리 여유 ≥ 6.6 GB를 확인한다.

- **DB 세대 변경 없음** (확인): 어느 브랜치도 `rust/stock-domain/migrations`·`sqlite.rs`를 바꾸지 않는다. runtime 21, execution 8, human 3.
  - 그래서 step o 첫 부팅은 건너뛴다. SB-27 정지 대기도 없다.
- **lake 새 데이터셋 둘**: `regular_session_values.v1`(regvol), `volume_profiles.v1`(wp4a).
  - regvol의 백필은 설치 뒤 승인을 받고 작은 표본부터 한다.
  - 아침 체인 1b가 그것을 쓴다.
  - 표본이 비어 있는 동안 KR SETUPS는 `REGULAR_VOLUME_UNKNOWN`으로 판정하지 않는다. **설치 전 정민님·리드가 알아야 할 효과**다.
- **패키지**:
  - step o 기본 세트가 S03S 1.1.0을 포함한다(기준).
  - 리드 지시: KR 패키지 새 판은 KR 러너 세트에만 활성화한다. 세트 인자를 확인한다.
  - S03S lot이 열려 있으면 step o는 쓰기 전에 멈춘다(drain, 계약 v1.15 7).
- **운영 스크립트**:
  - `C:\stock\bin\*.cmd`(kr-morning-chain·minute-kr-daily)를 교체한다. 해당 작업이 돌지 않는 시각에만 한다. 실행 중인 .cmd 교체는 금지다.
  - 설치 뒤 `register-ops-tasks.ps1`를 다시 실행한다. 그래야 버튼 고정 사본이 4d67eaf1·4a9f8c19 판(F-2·D1)이 된다.
- **정규장 캐시 다시 계산**: wp5의 rvol_tod가 `REGULAR_SESSION_TOTALS_RULE`을 v2로 올린다. 설치 뒤 첫 러너 부팅이 regular_sessions 캐시를 한 번 새로 만든다.
  - SB-19 실측: 캐시 없는 restore는 93 s, 캐시가 있으면 13 s.
  - 첫 부팅이 그만큼 길어지고 메모리 정점도 높다(첫 부팅 3.7 GB).
  - 설치 전 메모리 여유 ≥ 6.6 GB 조건은 그대로 둔다.
- **SB-40**: 기준에 (a)(b)(c)가 있다. 설치 전 순서 행 1d(bdeadb98)를 따른다.
- **시험 수칙** (검수 F §3):
  - 모의 보유·미체결 0을 확인한 뒤 설치한다. 롤백도 같은 검사를 한다(4a9f8c19).
  - 설치 중에는 커밋하지 않는다(HEAD 고정).
- 확정할 것: 각 브랜치의 마무리 머리, 게이트 결과, 설치 시각(장 마감 뒤), step 목록(-Stamp), 롤백 아카이브.
