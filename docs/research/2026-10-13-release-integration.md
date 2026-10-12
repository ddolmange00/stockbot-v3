# 통합 릴리스 2026-10-13 — 브랜치 지도·병합 순서·예상 충돌 (33)

> 리드 46 지시(10-13 04:xx): 33이 통합 릴리스를 맡는다. 할 일은 통합 브랜치, 충돌 정리, 게이트(빌드·시험 1회), 설치 체크리스트다.
> 실제 병합과 게이트는 각 담당의 '마무리' 신호가 모이면 한 번에 한다. 설치는 오늘 밤 장 마감 뒤가 목표다.
> 이 문서는 지도 단계다. 측정 방법:
> - `git merge-tree --write-tree`로 작업 트리를 건드리지 않고 병합을 시뮬레이션했다(참조 없는 개체만 생김).
> - 스크립트는 scratch `33-release/conflict_map.py`.
> - 머리는 측정 시각(05:0x, 기준 be68f8c0로 다시 돌림) 기준이다. 결과는 같다(af-wp4a 8b6a9add, 같은 4파일). 브랜치는 계속 움직이므로 마무리 신호 뒤 다시 돌린다.

## 1. 대상과 머리

| 담당 | 브랜치 | 머리 | 기준(123f7407+본선) 밖 고유 파일 | 비고 |
|---|---|---|---|---|
| 기준 | `c2-wp3` @ **be68f8c0** | be68f8c0 | — | c2-hot·c2-c3-int·02 confirm·intraday_levels·2a order_price·점수 커널·WP2/WP3·**SB-40 (a)(b)(c)**·V2 공장 기록·discovery.rs 중복 import 고침·**V2 fit 고침 cb01b4f0**(없으면 V2 패키지 전부 FACTORY_RULE_MISMATCH)·**str32-wp5 b1a7cdf3**(c2가 병합: intraday_momentum·S11·점수 생산자 7·rvol_tod). 리드 지정(05:0x). c2가 계속 올리므로 병합 직전에 다시 확인 |
| 33 | `wk/33-kr-regvol` | **c0fd7618** | 29 | 정규장 거래량. 04:3x에 WIP 커밋(미빌드, 09:00 슬롯에서 빌드·시험) |
| 33 | `wk/33-kisq2` | e4a39054 | 5 | SB-42 두 번째 시세 키(WIP, 미빌드) |
| 2a | `wk/2a-sb50` | 97ecb40f | 5 | SB-50 position |
| af | `wk/af-sb31` | d366af18 | 5 | SB-31/32 |
| af | `wk/af-sb43` | 03d5e6d9 | 5 | SB-43b 파이썬 |
| af | `wk/af-wp4a` | 8b6a9add | 28 | level_engine·volume_profile·CONFLUENCE 생산자, volume_profiles (a) |
| ec | `wk/ec-reviewC` | 67b1c6d5 | 10 | C1·C2·C3, 진행 중(다리 철회·X1·X2·X6·X10) |
| 5a | `worktree-agent-a6d30fa7e1375b66a` | eeb14c02 | 12 | G-01 데스크 계획·시나리오(골든 7개는 스크립트로 수정) |
| 5a | `wk/5a-brief` | 8bed7b09 | 158 | UI |

**넣지 않는 것**
- `str32-wp5`: b1a7cdf3까지 기준(be68f8c0)에 들어 있다. 따로 병합하지 않는다.
- `c2-sb40` 1dcaeca9: 옛 WIP다. 같은 내용이 기준에 0bcf7dfd·123f7407로 다시 들어 있다.
- `wk/2a-paper-one-name`: 모의 도구, 별도 빌드(리드).

## 2. 병합 순서와 예상 충돌

| 순서 | 병합 | 결과 | 정리 |
|---|---|---|---|
| 0 | be68f8c0 ← s2a-stockbot | **깨끗함** | 운영 버튼은 본선 판 그대로 남는다(opsbuttons 전체 blob 일치 확인). 기준 쪽 변경 둘은 정당하다: deploy 기본 패키지 세트와 shadow_first_hour 기대값이 S03S 1.1.0(b2c4ff89). str32-wp5가 가져온 opsbuttons 사본은 본선의 조상이라 본선 판이 이긴다 |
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
- `composition/runner.rs`: 기준(wp5 포함)·regvol·wp4a·ec·5a-brief가 고쳤다.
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
6. pytest(전체 `tests/unit`, 그 휠로). stock-py가 `CandidateTerminalReason::ALL`을 내보내므로(ec X1), maturin 휠 재빌드와 Python 계약 시험은 꼭 들어간다.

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

- **DB 세대 변경 있음 — runtime.sqlite 21 → 22** (리드 05:1x)
  - 원인: ec X1(lot이 끝나면 후보를 `LOT_CLOSED`로 닫음)이 올린다. 04:5x 지도 시점의 브랜치에는 없었고, ec 마무리 커밋으로 들어온다. 해시는 ec가 보낸다.
  - execution 8, human 3은 그대로다(마무리 머리에서 다시 확인).
  - **설치 전 라이브 runtime.sqlite 사본을 뜬다.** 되돌리기는 이 사본으로만 된다. 21 바이너리는 22 DB를 열지 못한다.
    - 배포 step d(백업)가 그 사본이다. 롤백(`-Rollback`)은 그 백업을 되돌리고, 모의 보유 검사를 먼저 한다(4a9f8c19).
  - **step o 첫 부팅 경로를 탄다**(세대가 다르면 첫 부팅이 이관한다).
    - 어제(10-12) 정지가 걸렸던 곳이다. execd가 broker 진술을 기다리며 120 s 뒤 FAILED, 240 s 뒤 강제 종료됐다(SB-27).
    - `Stop-FirstBoot`(d5c2d843)가 최대 300 s 기다린 뒤 끝을 기록한다.
    - **확인 항목**: 첫 부팅 이관 21 → 22, Stop-FirstBoot 결과(stockctl 스스로 내려감, 또는 execd 강제 종료 뒤 다음 부팅 `dirty_restart`), 그 뒤 step o가 패키지 세트까지 간다.
  - **설치 뒤 좀비 ACTIVE 후보 수를 읽기 전용으로 센다**. lot이 끝났는데 ACTIVE로 남은 후보다. 0이 아니면 1회성으로 닫는다(리드 승인).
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
