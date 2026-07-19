---
type: code-map
status: migrated
updated: 2026-07-12
tags: [v3, trade, architecture, single-pipeline, ssot, S0, S7-complete]
---

# trade/ — 단일 매매 파이프라인 (재설계 목표 트리)

> **이 트리의 규칙 하나:** 폴더 순서 = 매매 흐름 순서. 관측 → 레벨 → 전략/시나리오 → 진입 → 리스크 → 집행
> → 관리 → 학습이 **한 트리·한 프로세스·주문 단일경로**로 흐르고, 각 폴더를 열면 그 단계의 설계(무엇을
> 입력받아 → 어떤 결정으로 → 무엇을 내놓나)가 `DESIGN.md`와 파일 구조로 보인다.
>
> **현행 아키텍처 규칙 = `.claude/rules/architecture.md`.** 이 README는 trade/ 트리의 구현 현황과
> 경계를 설명한다. 현재 계획은 `flow_V2/PLAN.md`, 완료·폐기 이력은 `docs/phases_archive.md`다.
> 구 설계 = `flow/`(아카이브·보존·수정 금지). 미장 = `us_flow/`(무접촉).

## 흐름 조감도 (MASTER §2-A — 단일 매매 파이프라인)

```
shared/     계약·quant·utils·indicators — market-agnostic 커널 (모든 폴더의 base, 상위 비의존)
observe/    유니버스·데이터 수집·시장맥락 → 관측 스냅샷 (데이터 품질 게이트)          = 흐름 1
levels/     가격 좌표 SSOT: 소스 병합 → 지지/저항/피보/VP (소비처 재계산 금지)        = 흐름 2
strategy/   신호·랭킹·워치리스트 SSOT·전략 부착 결정핵 → 랭킹된 후보+시나리오          = 흐름 3
entry/      시나리오 큐·진입 결정 (zone 도달 전 발주 금지·candidate 계약 정신 승계)   = 흐름 4
risk/       evaluate_order = 발주 직전 유일 chokepoint · kill_switch (fail-SAFE)     = 흐름 5
execute/    브로커 발주 = 유일 발주 지점 (ENABLE_TRADING+CONFIRM 이중 게이트)         = 흐름 6
manage/     포지션 관리: SL/TP·트레일·승격·부분청산 (SL no-retreat)                  = 흐름 7
learn/      측정·귀인·환류: net-R SSOT → attribution → prior 되먹임                  = 흐름 8
infra/      러너·supervisor·크래시-온리 영속·notify sink·운영표면 export             = 횡단
```

안전코어(kill_switch·발주 이중게이트·risk chokepoint)는 **개선 대상이 아니라 제약**(byte-identical 이주만).
운영표면(discord/ · telegram/ · dashboard/)은 이 트리 밖 — trade/infra가 export한 스냅샷·이벤트만 소비(코어 import 0·KIS 키 0).

## 서브패키지 계약

- 각 서브패키지는 `DESIGN.md`(living 설계)를 갖는다 — **역할 · 입력→출력(인접 폴더 계약) · 이주 소스 ·
  불변식/red line · 귀속 스테이지 · 미해결 설계 질문**. S0에서는 골격만; 상세 설계(입력→알고리즘→출력 표·
  파라미터 근거)는 각 폴더의 귀속 스테이지(S1~S6)에서 채운다(직관 하드코딩 금지·문헌/실측 근거).
- 가격 좌표는 `levels/`에서만 생산(소비처 로컬 재계산 금지). net-R은 `learn/`에서만.
- 불변식 SSOT = MASTER §3(실거래 차단·kill_switch fail-SAFE·주문 단일경로·SL no-retreat·lookahead 금지·
  regime 소프트 prior·비밀값 로깅 금지·shadow|live 2모드).

## 이주 규율 (flow_V2/README §캠페인 규율 요약 — 상세는 그 파일)

1. **전면 교체 도리 (전역 §9② = 크립토 도리 B)**: 한 컴포넌트가 trade/로 오면 **같은 슬라이스에서 구
   engine/ 경로 삭제** — 이중 거주 0, 이행 플래그 0, record-only/shadow 병행 이행 금지.
2. **검증은 교체 전 오프라인 완료**: pytest·REFUTE·replay를 교체 **전**에 끝내고 갈아엎는다(관측-병행 금지).
3. **안전 불변식은 교체의 제약**(교체 대상 아님): risk·kill_switch·execute 발주경로는 byte-identical 이주만.
4. **3파일 규율**: 스테이지별 `flow_V2/NN_<stage>/{research,plan,result}.md`. 별도 계획 파일 금지.
5. **세션 단위 = 스테이지(또는 슬라이스) 1개** 완결.

## 이주 지도 (현황 SSOT — 슬라이스 완료마다 갱신)

> **✅ 이주 완료 (S1~S7·2026-07-12).** 라이브 시스템은 전부 `trade/`로 이주됐고 구 `engine/`·`v3_trader/`는
> **소멸**(파일시스템 확인 = 없음). 각 폴더에 실코드·상세 DESIGN이 채워졌으며 재기준선 = pytest 9976
> passed(캠페인 완주 시점 9875). 잔여의 현행 우선순위·검증 게이트는 `flow_V2/PLAN.md`와
> 해당 계층 plan에서 관리한다.

| trade/ | 이주 원천 (구 engine/ 위치 — 소멸 완료) | 대략 파일 수 | 귀속 | 상태 |
|---|---|---|---|---|
| `shared/`   | `engine/shared/{contracts,indicators,quant,utils,market_data}` (kis 제외) | ~42 | S1 | ✅ |
| `observe/`  | `engine/discovery/` + `engine/market_context/` | ~44 | S1 | ✅ |
| `levels/`   | `engine/strategy/level_map.py` (+ 소비처 재계산 흡수) | ~1+ | S1 | ✅ |
| `strategy/` | `engine/signals/` + `engine/ranking/` + 신설 워치리스트 SSOT | ~93+ | S2·S3 | ✅ |
| `entry/`    | `engine/entry/` + `engine/activation/` | ~39 | S4 | ✅ |
| `risk/`     | `engine/risk/` [byte-identical] | ~10 | S4 | ✅ |
| `execute/`  | `engine/shared/kis/` + `engine/entry/execution/` KIS 스택 (v3_trader shim 청산) | ~8+ | S4 | ✅ |
| `manage/`   | `engine/position/` | ~12 | S5 | ✅ |
| `learn/`    | `engine/measurement/` + `engine/exit_attribution/` | ~35 | S5 | ✅ |
| `infra/`    | `engine/orchestration/runtime/` + `engine/boundary/` | ~17 | S4·S6 | ✅ |

> 파일 수는 현 `find engine/<dir> -name '*.py'` 근사치(S0 조사 시점). 정확한 파일 단위 전수 매핑표는 S0
> 이주 지도 산출물에서 확정한다(MASTER §5 S0).
