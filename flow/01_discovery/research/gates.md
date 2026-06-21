# 자료조사 — discovery/gates (← v3_discord/scanner/gates)

> Stage 2. 펀넬 초기 hard 필터 + cheap scout 4종을 engine/discovery/gates로 이동.
> 무기고 동원 결론: 이 4종은 **이미 증거 기반**(V2 검증표·라이브 probe·SSOT 임계)이라 외부 재조사 한계효용 낮음 →
> 코드-분석 기반 검토 + 측정-게이트 보완항 식별에 집중.

## 1. 대상 모듈 (4 + __init__)

| 모듈 | 역할 | 알고리즘 | 외부 의존 |
|---|---|---|---|
| `data_quality_gate.py` | STALE/CORRUPT 탐지(DataQuality) | CORRUPT>STALE 우선·NaN/inf+OHLC 불변식·exact stale(주말/공휴일-safe) | engine.shared.contracts.candidate_schema · scanner.models |
| `stock_status.py` | KR 거래상태 hard 필터(관리/정지/경고·위험/정리매매) | iscd 코드표 OR 전용 Y/N 플래그(union=고recall)·fail-open unknown | 순수(dataclasses만) |
| `universe_filter.py` | 시총·거래대금·가격 필터 | `passes_kr_universe` SSOT 재사용·turnover 공식값 우선 fallback | scanner.datasources.krx_universe · scanner.models |
| `cheap_scout_runner.py` | RVOL+레벨근접 scout | rvol_score(cap 10x)·level_proximity(0.5ATR=100,2ATR=0)·0.5/0.5 가중 | scanner.models |

## 2. 알고리즘 검토 (꼼꼼·스킵 금지)

- **data_quality_gate**: `_is_corrupt`가 9개 numeric finite + 12개 OHLC 불변식(high<low·high<open 등) 전수 검사.
  exact-stale가 미래일자/partial leak도 anomaly 처리. **결함 없음**(기존 Codex MINOR/MAJOR-3 반영 흔적).
- **stock_status**: iscd 신용코드(55/57)가 관리·정지를 마스킹하는 라이브 실측 footgun을 전용 플래그(temp_stop_yn·
  mang_issu_cls_code) union으로 포착. unknown=fail-open(고recall·가시화). **정직 한계**: 'Y'=block은 정상 전수 'N'
  패턴+명명 규약 추론(양성 케이스 미관측) — 라이브 데이터 게이트(웹 조사로 해소 불가). **결함 없음**.
- **universe_filter**: 임계·predicate를 `krx_universe`(SSOT)에서 재사용 → pre/post-indicator 정의 단일화. turnover
  공식값(Σ체결가×수량) 우선·closexvolume fallback로 50억 경계 오판정 제거. **결함 없음**.
- **cheap_scout_runner**: RVOL/레벨근접 0.5/0.5 가중·min_rvol=1.5·min_score=40. docstring "Quant Researcher review
  pending". ⚠️ **이 가중·임계 튜닝 = 측정 없는 가중(원칙 G 위반)**. forward edge 측정 전 변경 금지 → **이동 시 동결**.

## 3. 보완 판정

- **로직 보완 = 없음(올바름)**: 4종 전부 증거 기반·결함 0. 유일 튜닝 후보(scout 가중/임계)는 forward 측정 게이트라
  지금 변경하면 과적합(원칙 G). → **byte-identical 이동(경로만)**이 정확한 동작.
- **측정-후 보완 항목(기록)**: ①scout 0.5/0.5 가중·cap 10x·min_rvol/score 임계 = forward edge로 재보정 ②stock_status
  'Y'=block 양성 케이스 라이브 확증 ③data_quality expected_bar_date 항상 주입 여부 점검(legacy heuristic 잔존).

## 4. 이동 충격 (사전 측정)

- `scanner.gates` 참조 = **7 파일**(scan_runner·kis_stock_status_provider·scan_orchestrator + 테스트 4).
- 재배선: `v3_discord.scanner.gates` → `engine.discovery.gates`.
- ⚠️ 과도기 cross-ref: gates가 `scanner.models`·`scanner.datasources.krx_universe`(미이동)를 import →
  engine.discovery.gates → v3_discord.scanner.* 일시 의존. models→shared·datasources→discovery/providers 이동 시 해소.
