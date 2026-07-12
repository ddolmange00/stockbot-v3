# trade/strategy — 신호·랭킹·워치리스트 SSOT·전략 부착 결정핵 (흐름 3)

> **📖 각 엔진·전략의 작동원리를 한눈에 보려면 → [flow_V2/strategy/README.md](../../flow_V2/strategy/README.md)**
> (스캔 전략 10·탐지 엔진 57·진입 전략 10·매트릭스). 이 DESIGN.md는 폴더의 **아키텍처·역할**, 그쪽은
> **개별 엔진의 원리**(설계·조사 이력은 flow_V2 계층 미러에 배치 — owner 2026-07-12).
>
> S0 골격. D2(워치리스트)·D3(전략 부착) 결정핵의 상세 설계는 S2·S3에서 채운다. 이 폴더가 재설계의 심장 —
> owner 통점 (c)(등록/제거 기준 부재)·(d)(전략 억지 끼워넣기)·(e상류)(시나리오 빈칸)의 해소처.

## 역할
관측된 후보에 신호를 생산(specialist·factor·flow 엔진) → 랭킹(질·타이밍 결합) → **워치리스트 큐레이션
SSOT** 관리 → **전략(playbook) 부착 + 시나리오 산출**을 단일 결정핵으로 통일. "무엇이 좋은 후보인가"와
"거기에 어떤 전략을 붙여 어떤 시나리오로 진입/손절/타깃을 세우나"를 소유.

## 입력 → 출력
- 입력: observe의 후보 원료 + 시장맥락, levels의 LevelMap.
- 출력: 랭킹된 후보 + 부착된 전략 + 산출된 시나리오(1·2차 진입/손절/타깃) → **entry/**(시나리오 큐 enqueue).
  워치리스트 SSOT(`data/state/watchlist.json`) → observe universe seed(역배선) + 운영표면 직독 소스.
- 인접 계약: 상위 N 후보는 반드시 전략·시나리오 보유(MASTER D3) → entry가 빈칸 후보를 받지 않음.

## 이주 소스 (engine/ 현 위치)
- `engine/signals/` (~82) — specialists·factors·flow_signals·event·enrich·route·indicator_feed.
- `engine/ranking/` (~11) — candidate_ranker·family_score_aggregator·swing_score·screeners·activation_policy
  · thesis_classifier · **thesis_store·thesis_tracker**(현 자동 파생 측정 저널 — D2에서 역할 분리, 저널은
  learn/ 귀속·감시 SSOT는 신설 워치리스트로).
- **신설**: 워치리스트 큐레이션 SSOT(D2) + 전략 부착 테이블 결정핵(D3).
- `engine/strategy/{strategy_spec,trade_plan}.py` — 시나리오 산출부(level_map은 levels/로 분리).
- 대략 ~93파일 + 신설.

## 불변식 / red line
- **상위 후보 시나리오 보장(D3)**: 상위 랭킹 후보는 전략·시나리오 non-None(빈칸 상류 해소).
- **lookahead 금지**: 신호·랭킹은 look-ahead-safe 계약 보존(당일 미래 봉 사용 금지).
- 좌표는 levels/ LevelMap 참조(재계산 금지). regime = 소프트 prior(가중치, hard-veto 아님).
- 전략 부착은 "표시는 전부, 진입은 게이트"(739d304 구조 시나리오 승계) — 시나리오 산출 ≠ 매수 신호.

## 귀속 스테이지
S2(D2 워치리스트 SSOT), S3(D3 전략 결정핵·시나리오 보장). 신호·랭킹 base 이주는 S3에서.

---

## D2. 워치리스트 = 1급 큐레이션 SSOT (S2 골격)

- **역할 분리**: 신설 워치리스트(감시 SSOT) ≠ 기존 thesis_store(자동 파생 측정 저널). thesis_store는
  learn/ 측정 저널로 존치, 워치리스트는 "매일 감시할 종목"의 큐레이션 원장.
- **등록 기준**: ①자동 = 질 게이트 통과(grade + screener quality cohort 예: SWING_QUALITY) ②수동 = owner
  discord 명령(현재 grep 0건 = 신설 대상).
- **제거 기준**: ①thesis invalidation(무효화 veto 발화) ②stale(N일 미갱신 — 현 thesis_tracker 5일 RETIRED
  파생 참조하되 큐레이션 정책으로 재정의) ③수동 remove(owner 명령).
- **universe 강제 seed(역배선)**: 등록 종목은 매일 observe universe에 강제 합류 → 스크리닝 탈락과 무관하게
  후보군·감시·시나리오·표시(통점 b 해소). 현재 candidate→thesis 단방향 stamp만 존재, thesis→universe 경로
  부재(thesis_tracker.py grep 0건)가 근본원인.
- **영속**: `data/state/watchlist.json`(crash-only 4계층 D5).
- **직독 소스**: 대시보드·discord가 loop 스냅샷이 아니라 이 파일을 직독(봇 off·EOD·후보 0에도 표시 — 통점
  a·e 해소).

## D3. 전략 부착 결정핵 (S3 골격) — ★owner 상세 지시 반영(2026-07-11 #2)

- **현 결함**: playbook이 엔진별 하드코딩 태그(chart_patterns 등) + 대부분 엔진 vote-only `[]` → 상위 랭킹
  후보와 전략 부착 후보가 어긋남(통점 d). 스크리너 cohort는 trade-inert 측정축이라 전략 생산과 이원화.
- **2단 전략 라벨(owner 지시 — 후보 표시의 1차 계약)**: 모든 후보는 종목명 다음에
  ①**스캔 전략(1차)** = 어떤 검색식/엔진 조합이 이 후보를 뽑았나(SWING_QUALITY·MEGA_MULTIDAY·SEPA_STAGE2·
  CRR 저점매수·돌파 임박 등 — provenance 라벨) ②**유력 진입 전략(2차)** = 장중 진입의 현재 대기 상태
  (지지선 터치 대기 / 추세선(빗각) 터치 대기 / 돌파 트리거 대기 / 되돌림 리테스트 대기 / 반등 확인 대기 등)
  를 갖는다. 두 라벨 모두 대시보드·discord 표시 계약(infra export 스키마 포함).
- **스캔→진입 정합 매트릭스(owner 지시 — 일률 적용 금지)**: 진입 전략·레벨 타임프레임·대기 방식은
  **스캔 전략에 조건부**로 결정한다. 예: "4시간봉 지지선 근처" 스캔 후보 → 4시간봉 지지선 터치 체크가 맞고,
  돌파 임박/반등 유력 스캔 후보를 4시간봉 지지선 대기로 보내는 것은 오배선. 매트릭스 =
  `스캔 전략 → {허용 진입 전략 집합, 레벨 타임프레임(일봉/4h/1h), 대기 방식, 무효화 조건}` (원칙 H 분기표 —
  경우의 수 전수 열거 후 테이블 기반 구현). 엔진별 하드코딩 `allowed_playbooks` 태그는 이 매트릭스로 대체·폐기.
- **시나리오 보장**: 상위 N 후보는 부착된 전략에서 시나리오(1·2차 진입/손절/타깃) 산출 non-None. levels
  LevelMap을 앵커로 사용(재계산 금지) — 단 **참조 타임프레임은 매트릭스가 지정**.
- **cohort 승격 배선**: trade-inert 스크리너 cohort(SWING_QUALITY·MEGA_MULTIDAY·SEPA 등)를 측정축으로
  존치하되, 전략 부착 입력(=1차 스캔 전략 라벨)으로 승격 배선(측정↔생산 이원화 해소).

## 미해결 설계 질문
- D2: 자동 질 게이트의 등록 임계(grade 컷·어느 screener cohort)와 stale 일수 재정의 → S2 research.md에서
  이론 prior + owner 큐레이션 정책으로 확정(임의 확정 금지).
- D3: archetype 분류 축(현 candidate_type_classifier 유형 재사용 vs 신설)과 부착 테이블 셀 정의 → S3에서
  분기표 전수 열거 후 확정.
- thesis_store(측정)와 워치리스트(큐레이션)의 데이터 소스 이원화 방지 — 두 저장소가 같은 thesis를 다른
  키로 갖지 않게 SSOT 경계 확정(R6) → S2.
