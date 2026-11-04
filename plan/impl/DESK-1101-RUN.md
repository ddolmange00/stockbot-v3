# DESK-1101 실행 계획 — AI 최종 선정 파이프라인 · 데스크 PC/폰 재구성 · 최적화

> **For agentic workers (/goal 실행용):** 이 파일만 읽고 순서대로 실행한다. 체크박스(`- [ ]`)로 진행을 표시한다. **각 단계(P0·P1·P2·P3)를 시작할 때 그 단계 태스크의 코드 수준 세부(실제 코드·시험 코드·파일 줄 번호)를 코드를 읽은 뒤 이 파일 해당 태스크 아래 `#### 세부` 로 먼저 적고 구현한다** — 영역이 넷이라 지금 코드까지 적으면 착수 전에 낡는다(writing-plans Scope Check: 영역마다 계획 하나). 커밋은 정민님 10-06 지시대로 작업 단위마다 명시 경로로 한다(push 별도 승인).

**종류:** 구현계획 — 실행 로드맵 + 영역 사이 계약(Interfaces). 영역별 코드 세부는 착수 시 이 파일에 추가.
**Spec:** `plan/DESK-1101.md`(v3, 결정 전부 해소 2026-11-01)

**Goal:** 후보 파이프라인 ④단계에 Claude AI 최종 선정(최종 후보·관심·제외 + 시나리오 수치 조정)을 넣어 러너가 그날 최종 후보만 사게 하고, 그 결과·해석을 데스크 PC/폰 두 판에 보이며, 측정된 버그·지연·낭비를 없앤다.

**Architecture:** 코드가 만든 PIT 사실 묶음 → Rust 리포트 워커(`stock-host/src/report/`, 키는 워커만)가 Claude 호출·검사기 → 결과를 러너 입력 `ai_selection.v1`(시장·세션 단위)과 데스크 읽기 저장소에 기록 → 러너 계획 단계가 AI 최종 등급과 검증된 시나리오 판본을 읽어 진입을 정한다(AI 는 주문권 없음). 데스크는 저장본만 읽는다.

**Tech Stack:** Rust(stock-host · stock-strategy · stock-domain · stock-analysis · stock-surface), Svelte 5 + TS(ui/desk), Python data jobs(일정·래퍼만), SQLite(runtime·report_requests), lake Parquet, Anthropic Messages API(SSE 스트리밍, reqwest — 기존 `report/engine.rs`).

## Global Constraints

- 정민님 원문 2026-11-01: "1. 기본 필터 2. 검색식 3. 종목들 점수화(검색식 + 종목 데이터 전용) 4. s,a등급 종목들 최종 ai검수 … 종목 최종후보 오르면 그날 매매를 하는 방식"
- 정민님 원문 2026-11-01: "클라우드 모델은 장전에 후보들 최종 선택할 때 장전에 한번 자동호출되고 데스크에서 호출은 수동으로. ai의 그 종목 요약은 캐싱되어서 계속 남도록 분석 날짜와 함께 데스크에 표시 … 무효화되지 않는 이상 ai해석 계속 남아도 됨"
- 정민님 원문 2026-11-01: "외부로 보내는 범위는 a로 하자" — 공개 데이터 + 봇 셋업·시나리오 수치만. **계좌번호·키·주문·보유 수량·평단·손익은 Claude 로 보내지 않는다.**
- 정민님 원문 2026-11-01: "sonnet 이나 opus 사용하면 될거같아 5.5로 월 200달러 여유 … 하루에 … 총 10달러정도" — 상한 하루 국장+미장 $10, 월 $200. 선정·판독·인사이트 = `claude-opus-5-5`, 기업 리포트 = `claude-sonnet-5-5`(10-14 지정 유지).
- 정민님 원문 2026-11-01: "AI 늦으면 원래 규칙대로 S/A를 원래 수치로 매매하는데, 그럴일 없도록 진짜 잘 설계하자. 좀더 일찍한다던가"
- AI 는 **좁히고 다듬기만, 넓히지 않는다**: 종목 등급 S/A 밖 종목을 최종 후보로 못 넣고, 수치는 코드가 준 레벨 메뉴 id 로만 고르며, 검증기를 못 넘은 칸은 원래 수치. 주문 수량·가격 검사·킬·보호 청산·중복 주문 방지는 그대로(AGENTS §2).
- AI 출력의 숫자는 묶음에 있는 값만(검사기). 실패·지연·상한 도달을 정상·빈 결과로 둔갑시키지 않는다 — 사유 코드와 데스크 표식으로 남긴다(AGENTS §3).
- 화면은 백엔드 사실의 투영이다. 등급·판정·해석은 백엔드가 만들고 UI 는 그린다(AGENTS §3).
- 러너가 serving 중이면 Windows 에서 cargo 금지 — 빌드·시험은 맥(`bash /c/t/mac-slots/macrun.sh`), 최종 게이트는 설치 창(10-21·10-26 OOM 사고).
- 저장소 루트·`data/` 재귀 grep 금지, 테스트는 실제 `data/` 에 쓰지 않는 격리 경로. 다른 세션 미커밋 변경 보존, `git add -A` 금지.
- 화면 수정은 terdiendesign 공정: 레퍼런스 표 → 시안 → 정민님 선택 → 구현(단순 수정 제외).
- 대체한 옛 코드는 같은 커밋에서 삭제(10-28), 빈 칸은 만들거나 지움(10-21), 작동 설명·방법론 문구 금지(11-01).

## 운영 규칙 (모든 태스크 공통)

- **빌드·시험**: `bash /c/t/mac-slots/macrun.sh <job> <worktree> <branch> "cargo test -p <crate> <filter>" "cargo clippy -p <crate> --all-targets -- -D warnings" "UI:pnpm vitest run <path>"`. 맥 불통이면 러너가 내려간 설치 창에만 Windows `C:\t\mac-slots\winrun.sh`.
- **설치**: HEAD = 릴리스 커밋 → `C:\stock\state\ops\install-request.json`(`{"schema":"stock_install_request.v1","stamp":"<yyyymmdd><a-z>","commit":"<40hex>"}`, UTF-8 무 BOM) → `schtasks /run /tn "\STOCK\STOCK Ops install"` → `C:\stock\logs\deploy-<stamp>.log`. 보유가 있는 시장이 열려 있으면 c 단계가 거부(국장 평일 15:40–08:00·주말, 미장 16:30 ET 뒤 = 11-01 이후 06:30 KST). 설치 시작 ~ 끝 사이 커밋 금지(HEAD 고정).
- **데스크 실화면 검수**: `node scripts/ops/desk_shot.mjs <port> <outdir> <name> <w> <h> <mobile 0|1> <waitMs> <path> [maxH]`(U0 에서 저장소로 옮김), Edge 헤드리스 `--remote-debugging-port`, Git Bash 는 `MSYS_NO_PATHCONV=1`. 끝나면 띄운 Edge·임시 프로필 정리.
- **가동 중 조회**: 운영 DB 는 `?mode=ro`, 서비스엔 GET 만(safe-probe).
- **커밋**: 태스크 수락 기준을 통과하면 그 태스크 파일만 명시 경로로 커밋, 메시지 끝 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **보고**: 단계 끝마다 `aibrain/state/STATUS.md` 커서 4줄 갱신.

---

## 영역 사이 계약 (Interfaces) — 모든 단계가 이 이름·형태를 쓴다

### I-1. 종목 등급 = 후보 행의 칸 (runtime.sqlite `candidate_day`, 11-01 리드 결정으로 새 표 대신)
새 표 대신 `candidate_day` 에 칸 둘을 더한다 — 데스크 목록·AI 단계·측정이 같은 행을 읽고, `ADD COLUMN` 만이라 표 재구성·트리거 재파싱 함정(메모 runtime-sqlite-migration-pitfalls)이 없다. 세대 31 → 32(마이그레이션 단계 + `golden_migrate` 경로 시험 갱신, 설치 전 runtime.sqlite 사본 = 롤백).
```sql
ALTER TABLE candidate_day ADD COLUMN stock_grade TEXT
  CHECK (stock_grade IS NULL OR stock_grade IN ('S','A','B','C','UNGRADED'));
ALTER TABLE candidate_day ADD COLUMN stock_grade_json TEXT;  -- {"score_ppm","coverage_ppm","rule_id","used":[..],"missing":[{"id","cause"}],"record":"FILL|STORY_RUN"}
```
값의 출처 = `plan.rs` `entry_grade()`(관문이 쓰는 바로 그 판정 — 두 번째 계산 없음), `day_book.rs::note_of` 가 행을 만들 때 함께 싣는다. `NULL` = 세대 32 이전 행.

### I-2. 레벨 메뉴 `LevelMenu` (stock-strategy, 종목·셋업마다)
```rust
pub struct LevelMenuItem { pub id: String /* "L01".. */, pub kind: LevelKind, pub price: Decimal, pub band: Option<(Decimal, Decimal)>, pub evidence: String /* 묶음 근거 id */ }
pub enum LevelKind { SupportBand, ResistanceBand, SwingLow, SwingHigh, Ma20, Ma50, Ma120, AtrMultiple, SetupDefaultEntry, SetupDefaultInvalidation, SetupDefaultStop, SetupDefaultTarget }
pub struct LevelMenu { pub market: Market, pub symbol: String, pub setup_id: String, pub scenario_rev: u32, pub atr: Decimal, pub items: Vec<LevelMenuItem> }
```

### I-3. AI 출력 스키마 (모든 문장 = `{"text": "...", "evidence": ["<묶음 id>", ...]}`, evidence 1개 이상)
`CANDIDATE_REVIEW` (`ai_candidate_review.v1`):
```json
{
  "final_grade": "FINAL | WATCH | REJECT",
  "rank": "integer (FINAL 만, 1부터) | null",
  "confidence": "HIGH | MEDIUM | LOW",
  "bot_view": ["Sentence ≤3"],
  "thesis": ["Sentence 1..3"],
  "catalysts": ["Sentence ≤3"],
  "strengths": ["Sentence ≤3"],
  "bear_case": ["Sentence 1..3 (필수)"],
  "event_risk": [{"kind": "EARNINGS | DIVIDEND | RIGHTS | DISCLOSURE | OTHER", "days_to_event": "integer | null", "sentence": "Sentence"}],
  "invalidation": ["Sentence 1..3"],
  "horizon": "INTRADAY | SWING_SHORT | SWING | POSITION",
  "scenario_adjust": {"entry": "menu id | KEEP", "invalidation": "menu id | KEEP", "stop": "menu id | KEEP", "targets": ["menu id"] , "reason": "Sentence"},
  "agreement": "AGREE | PARTIAL | DISAGREE",
  "agreement_note": "Sentence",
  "one_line": "string ≤ 40자"
}
```
화면 이름: `FINAL` = 최종 후보 · `WATCH` = 관심 · `REJECT` = 제외. `targets` 가 `["KEEP"]` 이면 유지.
`MARKET_READ` (`ai_market_read.v1`): `regime: RISK_ON|NEUTRAL|RISK_OFF`, `direction`·`sentiment`·`risk_perception`·`flows`·`volatility_expectation`(각 Sentence 1..3), `favored_setups`·`disfavored_setups`(셋업 id 목록 + Sentence), `key_risks`(Sentence ≤3).
`PM_PASS` (`ai_pm_pass.v1`): `ranked: [{"symbol", "rank", "keep": bool, "reason": Sentence}]` — **FINAL → WATCH 강등만, 승격 불가**(검증기).
`INSIGHT` (`ai_insight.v1`, 데스크 수동): `verdict_now: BUY_NOW|WAIT|AVOID`, 관점별 `views: [{"horizon", "stance", "sentences"}]`, `scenario_proposal`(I-2 메뉴 id), `bear_case`, `watch_conditions`.
`TRADE_REVIEW` (`ai_trade_review.v1`, 장후): 건별 `what_worked`·`what_failed`(Sentence ≤3) — 보유 수량·평단 없이 시나리오 수치·체결가 비율만.

### I-4. 러너 입력 `ai_selection.v1`
**11-01 리드 결정(개정) — 시장·세션마다 파일 하나, 종목 등급 보완 기록(`grade_inputs`, 10-28)과 같은 방식**: `<data>/state/ai_selection/<M>-<YYYY-MM-DD>.json`(세션 = 후보 행의 세션, 시장 현지 날짜), 임시 파일 + 이름 바꾸기로 통째 쓰기. 러너는 `LakeInputs::refresh` 때 수정 시각이 바뀐 파일만 다시 읽는다(`refresh_grade_records` 와 같은 틀). **PIT 는 행마다**: 검수 행 `decided_at_ns`, 실패 행 `at_ns` — 판단 시각 이전 행만 읽고, 같은 (종목, 셋업)은 가장 늦은 검수 행, 검수 행이 뒤의 실패보다 앞선다. 파일은 세션의 모든 검수를 쌓는다(재검수 = 새 행, 옛 행 유지) — 실가동과 재생이 같은 판정을 읽는다. lake 대신 파일인 이유: 하루 150행 이하, 러너에 같은 틀의 읽기가 이미 있고(등급 기록), lake 스키마 등록·세대 관리가 이 크기에 이득이 없다. 형식·판정 = `stock_strategy::playbook::ai_selection`(`AiSelectionFile::parse`·`reading`·`admission`, 순수 함수 + 시험). 아래 JSON 은 논리 모양(정본은 그 모듈의 serde 타입).
```json
{
  "schema": "ai_selection.v1",
  "market": "KR | US",
  "session": 20261103,
  "produced_at_us": 0,
  "model": "claude-opus-5-5",
  "prompt_revision": "ai-selection.2026-11-xx.1",
  "status": "COMPLETE | PARTIAL",
  "rows": [{
    "symbol": "005930",
    "setup_id": "...",
    "scenario_rev": 3,
    "final_grade": "FINAL | WATCH | REJECT",
    "rank": 1,
    "confidence": "HIGH",
    "ai_scenario_rev": 4,
    "review_id": "<report_requests.sqlite 행 id>",
    "bundle_hash": "<sha256>"
  }],
  "missing": [{"symbol": "...", "cause": "AI_TIMEOUT | AI_CHECK_FAILED | AI_BUDGET_EXHAUSTED | AI_REFUSED | AI_API_ERROR"}]
}
```
러너 규칙: 패키지 관문(종목 등급 S/A) 통과 ∧ (`final_grade = FINAL` → 진입 허용, `WATCH`·`REJECT` → 신규 진입 없음 `GATE_AI_NOT_FINAL`) / 행이 없거나 `missing` 이거나 파일이 마감 시각까지 없으면 → **규칙대로 원래 시나리오로 진입 허용**(`AI_FALLBACK_RULE` 증거 태그). `ai_scenario_rev` 가 있으면 그 판본(검증기 통과분), 없으면 원래 판본.
**실제 칸(11-01 구현):** 파일 = `schema · market · session("YYYY-MM-DD") · run_id · produced_at_ns · model · prompt_revision · status(COMPLETE|PARTIAL) · rows[] · missing[]`, 행 = `symbol · setup(플레이북 코드 = candidate_day.setup) · strategies[] · final_grade · rank(FINAL 만) · confidence · decided_at_ns · review_id · bundle_hash`, 실패 행 = `symbol · setup · cause · detail · at_ns`. 매칭 키 = (종목, 셋업) — 같은 셋업의 전략 여럿은 검수 하나. **1단계(이번 설치) = 관문만**: AI 시나리오 조정은 검증기 판정과 함께 저장·표시하고 러너는 원래 시나리오로 진입한다. 2단계 = I-5 판본으로 적용(P1-3 검증기가 공장 규칙 — `H = X − cushion·ATR`·`X` 최소 1 ATR·폭 상한·주봉 손절 규칙·사다리 — 을 다시 지날 때만).

### I-5. 시나리오 판본 출처
시나리오 판본에 `source: RULE | AI` 와 `parent_rev` 를 단다. AI 판본은 원래 판본을 지우지 않는다.

---

## P0 — 버그·연결·등록 (결정과 무관, 먼저)

- [x] **P0-0 데스크 캡처 도구** — 세션 임시 폴더의 CDP 캡처 스크립트를 `scripts/ops/desk_shot.mjs` 로 옮긴다(모바일 에뮬레이션·`scrollWidth` 측정·`maxH`). P0-1·P0-9 수락 검증이 이걸 쓴다. 수락: 1707×950·390×844 두 캡처 + `sw == cw` 출력. — 982cf1b77, 11-01 08:14 pc-brief·m-map·pc-map 3장 `overflow:false`, Edge·임시 프로필 정리 확인.

- [x] **P0-1 시장 지도 '형식 불일치'** — Traces: DESK-1101 E1. Files 시작점: `ui/desk/src/lib/pages/atlas/`, `ui/desk/src/lib/data/protocol.ts`, `rust/stock-host/src/surface_http/` atlas 경로. 절차: root-cause-trace(서버 응답 스키마 vs 화면 파서, 판본 문자열) → 고침 → 계약 골든 시험. 수락: `/brief/map` 국장·미장 지도·흐름이 렌더(1707×950·390×844 캡처), 파서 시험 통과. — **수락 11-02**: 실데이터 캡처 `brief-map` 1707·1440·1280·390 렌더(국장 2,465 종목 지도), 파서 시험 vitest 1,414 통과.

  #### 세부 (11-01 원인 확정)
  | 단계 | file:line | 확인 | 결과 |
  |---|---|---|---|
  | 증상 | `ui/desk/src/lib/data/progress.ts:48-49` | `desk_shot` pc-map | 지도 칸 "형식 불일치"(파서 실패를 이 말로 보임) |
  | 소비자 | `ui/desk/src/lib/data/atlas.ts:2035` | 실응답을 `parseSectorGraph` 에 넣은 임시 시험 | KR `$.data.clusters[7].fields[2]: 분야 번호 기대, 숫자 19 받음` · US 통과 |
  | 응답 | `GET /api/v1/atlas/graph?market=KR` | `counts` vs 실제 길이 | 생산 = 분야 26 · 행 2,470 / 응답 = 분야 19(`fields_truncated`) · 행 1,849 · 섹터 9/12. US = 분야 43/202 · 행 1,156/5,384 · 섹터 3/12(파서는 통과하지만 지도 대부분 빠짐) |
  | 자르는 곳 | `rust/stock-host/src/surface_http/envelope.rs:355-416` `fit()` | 응답 1,045,855 B ≈ `MAX_BODY_BYTES` | 1 MB 넘는 문서의 모든 목록을 같은 비율로 자름 — 번호로 참조되는 사전(`fields`·`sectors`)도 잘라 참조가 깨짐 |
  | 넘친 까닭 | `rust/stock-host/src/surface_http/atlas/graph.rs:973,1028` | 키별 크기 | 지도 문서에 시장 전체 종목 간선 `edges` 가 실림(KR 724개 974 KB·US 3,425개 3.8 MB, 그중 절반이 간선마다 같은 빈 값 사유). 지도는 간선을 안 쓰고(`MapTab`·`TreemapView`), 관계망 전체 그림은 같은 발행사·연계 선만(`constellation.ts:204-215`), 공급·고객 선은 관계 포커스의 가운데 종목에 닿는 것만(`focusModel.ts:62-69`) 쓴다 |
  **근본**: 1 MB 맞춤이 참조 무결성을 모르고, 지도 문서가 지도에 안 쓰는 시장 전체 공급·고객 간선을 싣는다.
  **고침**
  1. `envelope.rs` `KEPT_WHOLE` 에 번호로 참조되는 사전 `fields` · `clusters` · `sectors` · `columns` · `reasons` · `row_windows` · `windows` · `edge_kinds` 를 더한다 — 어느 모델이든 이 이름의 최상위 목록은 자르지 않는다(넘치면 행 목록만 줄고 `*_truncated` 표지). 시험: 예산을 넘는 문서에서 `fields` 는 그대로, `rows` 만 잘림.
  2. `graph.rs` 지도 문서 `edges` = `instrument_edges` 중 `SAME_ISSUER` · `LINKED` 만(관계망 전체 그림용, 수십 개).
  3. `atlas.rs` `relations()`(종목 하나, `ui.relationship_graph.v1`) 에 `supply_edges` = 그 종목에 닿는 `SUPPLY_CHAIN` · `CUSTOMER` 간선(지도 문서 간선과 같은 모양). `instrument_edges` 는 한 번만 계산해 `issuers` 와 함께 쓴다.
  4. UI `atlas.ts`: 간선 파서를 `parseGraphEdge` 로 빼서 지도 문서 `edges` 와 관계 응답 `supply_edges`(필수) 가 같이 쓴다. `focusModel.ts` 공급사·고객 구역은 `rel.supply_edges` 에서.
  5. 시험: `tests/surface_atlas.rs` 공급 간선 시험을 "지도 문서엔 공급·고객 없음 + NVDA 관계 응답 `supply_edges` 2개"로, `focus.test.ts` 고정 자료를 `rel.supply_edges` 로.
  **수락**: 설치 뒤 KR·US 지도 응답 `*_truncated` 0 · `counts.fields == fields.length` · 1707×950·390×844 지도 렌더 캡처.
  **검증(작업 트리, 설치 전)**: 맥 `desk1101-p01` — 골든 재생성(관계 응답 7건 `"supply_edges": []` 한 줄씩), `surface_atlas` 17 통과, `--lib envelope` 13 통과, rustfmt·clippy 내 파일 0건. Windows 화면 시험 156 파일 1,355 통과, svelte-check 0 오류. 섹터 절 "섹터 상대강도·섹터 안 자리 — 형식 불일치"(정민님 "섹터 표시할 때 응답 없음")도 같은 지도 응답을 읽는다 → 같은 수정으로 해소 예정(설치 뒤 확인).

  #### 변종 전수 (variant-analysis)
  | 패턴 | 단계 | 일치 | 변종 | 아님 |
  |---|---|---|---|---|
  | 파서가 다른 목록을 번호로 가리키는 검사(`fail(…번호…)`, `>= x.length`) — `ui/desk/src/lib/data/*.ts` | 0→1 | 5(`atlas.ts` 293·301·1927·1935·2060) | 지도 문서 3(→ `fields`·`reasons` 보호), 시장 지도 `ui.market_map.v1` 2(`rows` → 최상위 `sectors` — 이번 보호에 포함) | 0 |
  | 가동 중 데스크 응답 36개 전부 GET, `*_truncated:true` 찾기(11-01 08:4x) | 런타임 | 6 응답 | **`runtime/auto` KR·US: `pnl.holdings` 8/13·3/17, `risk_budget.by_position` 8/13·3/17, `valuation.holding_rows` 8/13·3/17** — 10-23 보호가 최상위만 막아 하위 보유 행이 잘림 → `KEPT_WHOLE` 를 모든 깊이 + `holding_rows`·`by_position` 추가(같은 브랜치) | `events.items` 428/965 · `runtime/auto` `waiting` 275/446·275/2,057 · `observing` · `timeline` = 번호 참조 없는 목록이 잘림 표지와 함께 줄어든 것(크기 문제는 P0-9·P1-2 에서 쪽 나눔), `discover` `runner.rows` 200/572 = 서버 상한(봉투 아님) |
  **검색하지 않은 범위**: Python 데이터 작업 산출물(데스크 봉투를 거치지 않음), 웹소켓 증분(봉투와 같은 `Published` 를 쓰는지 미확인), 장중에만 커지는 응답(장 닫힌 일요일에 잼 — 장중 1회 다시 잰다).
- [ ] **P0-2 관계망 지연** — Traces: E2. 데스크 serve 로그 SLOW_PARTS 로 원인 부분 측정 → 장전 산출물 읽기 또는 종목 단위 읽기로. 수락: 처음 열기 < 2 s, 다시 열기 < 300 ms(serve 로그 실측).
  #### 세부·진행 (11-01, 합침 57fd54ec9)
  - 원인: 서버 계산이 느린 게 아니었다(가동 데스크 관계 응답 17–87 ms). KR 지도 문서가 P0-1 잘림으로 파서에서 실패하는데 `RelationFocus` 가 문서 없음을 늘 뼈대로 보여 관계망이 영원히 '불러오는 중'. `SectorPlace` 섹터 안 자리는 두 시장 문서가 필요한데 자기 시장 오류만 보여 미장 종목도 뼈대에 머묾. '섹터 표시 응답 없음'은 섹터 경로 1–232 ms 로 재현 안 됨.
  - 고침: 실패한 문서의 오류 + [다시](`focusPhase`) · 서버는 관계에 공통인 부분(`RelationParts`: edge_kinds 표·시장별 공급 주장·코드→주장 색인)을 색인 세대마다 한 번, 요청은 자기 종목 줄만 — 맥 데스크 규모 벤치 KR 24.9 ms → 0.18 ms, US 96.6 ms → 0.19 ms(디버그·합성, 비율로 읽음), 답 바이트 동일(골든 재생성 없음) · 관계·분야 읽기에 SLOW_PARTS.
  - 남은 것(설치 뒤): KR·US 그래프 답에 `*_truncated` 없음·`counts.fields == fields.length` · 관계망 1707×950·390×844 렌더 · curl 관계 수 ms · serve 로그에 relations/field SLOW_PARTS 없음 · 미장 종목 섹터 안 자리. US 그래프 문서 추정 ~931 KB(1 MiB 상한의 89 %) — 넘으면 행 계약 판단 필요. 첫 틱 문(`first_tick_gate`)이 관계 요청을 첫 틱 내내(11-01 = 88 s) 잡음 — 관계는 색인만 읽으므로 풀어도 됨(후속).
  #### 세부·진행 (11-03 밤, `wk/ovh-q`)
  - 측정(설치 20261103 뒤 데스크 pid 28228, 11-03 17:4x KST GET — 읽기 전용): 관계 `atlas/relations` KR 005930·000660, US NVDA·AAPL depth 1·2 첫 열기 16–163 ms · 다시 열기 7–23 ms(7–11 KB) · 그래프 KR 393 KB·US 643 KB(압축 112·164 KB) 2–11 ms · 섹터 흐름 1 ms · 시장 지도 KR 14 ms·US 50 ms · 섹터 트리 2 ms. **장중·평소엔 수락(< 2 s · < 300 ms) 충족** — serve 로그 11-01..11-03 에 relations/field SLOW_PARTS 0.
  - 남은 구멍 = 재시작 직후: 관계·분야 요청이 첫 틱 전체를 기다림(`route_models` 밖 → `IMPORTER_FIRST_TICK`). 11-03 첫 틱 184.6 s, 그래프 게시 181.6 s. 섹터 창(`SectorModal` = `sectorFlow` + `atlasMapKr/Us` 게시 모델)도 그 사이 '첫 적재 중' — 정민님 "섹터 표시할 때 응답 없음"의 유일한 재현 경로(평소 1–50 ms).
  - 고침: d55db217d — 관계·분야는 틱이 그래프 게시 직전에 쓰는 아틀라스 색인만 읽으므로 그 시장 그래프 모델이 게시되면 통과(그 전엔 '첫 적재 중'). b55236509(P3-2) 가 첫 틱의 `calendar_lists` 93 s 를 빼서 아틀라스가 ~25 s 에 시작 → 그래프 게시 추정 ~90 s(아틀라스 `atlas_lake` 첫 해독 51 s 가 남음 — P3-2). 시험: `a_route_of_published_models_answers_once_they_are_published`(KR 그래프만 게시 → KR 관계·분야 통과, US 대기, 아무것도 없으면 대기).
  - 남은 것: 설치 뒤 재시작 1회에 관계 첫 응답 시각(serve 로그 `IMPORTER_FIRST_TICK` 거절 끝) · 렌더 캡처 · US 그래프 문서 643 KB(11-03, 1 MiB 상한의 61 %).
- [x] **P0-3 러너 후보 종목당 한 줄** — Traces: P6. 서버 쪽 묶음(종목 키, 셋업 여러 개는 `setups[]`), `FocusZone` 은 한 줄 + 셋업 수. 수락: 같은 종목 두 줄 0(시험 + 캡처). — **수락 11-02**: 시험 `ledger_one_row_per_name…` 통과(stock-host lib 1,049) + 실데이터 후보 캡처 4폭.
- [x] **P0-4 체결 종목의 종목 등급 대조(읽기 전용)** — Traces: P4. 10-21 이후 자동 전략 체결 종목 × 그 세션 등급 증거 태그. 수락: 표(종목·날짜·패키지·등급·관문 결과) 를 이 파일에 기록. S/A 밖 체결이 있으면 원인 → 고침 태스크 추가.
  #### 결과 (11-01, 읽기 전용 — runtime.sqlite `execution_intents` · execution.sqlite `fills`/`orders` · `data/state/grade_inputs/*.records.json`)
  - 관문 가동: 2026-10-28 21:07:27 KST(packages revision 5, b4cc1255, `stock-grade.2026-10-28.1`), 10-29 18:44 `.2026-10-29.2`(UD 항목 제거).
  - **관문 뒤 S/A 밖 신규 진입 0건.** 관문 뒤 신규 진입 9건(체결 7·취소 2) 전부 관문 판본. 결정 시점 기록이 남은 건은 A, 나머지는 결정 시 등급이 저장되지 않아 재구성(EXEL A/B 경계, WOR 뒤 기록 B — 진입 뒤 규칙 변경·항목 채움으로 내려감).
  - **B·C 종목 매수의 정체 = 관문 이전 로트의 사다리 추가 매수(`pm:lot:`)**: US EXPO(C) 10-28 22:37 · US MMSI(B) 10-29 00:33 · KR 171090(C) 10-29 09:40 · US PNTG(B) 10-30 00:30 21주 + 10-31 04:31 170주. 추가 매수엔 등급 관문이 없다(`plan.rs` 에만 있고 `manage.rs`·`manage/` 에 `stock_grade` 0건, `profile.rs` "held lot is managed whatever its grade").
  - 결정 시점 등급이 어디에도 저장되지 않음(`report.plan_links` 만, 읽는 곳 없음) → P1-1.
  - 관문 빈 구간: S06@1.6.0(rev5–6, 10-29 18:44 까지)·S07/S08@1.3.0(10-29 07:38 까지) — 그 사이 진입 0건.
- [x] **P0-4b 사다리 추가 매수도 종목 등급 S/A 일 때만** — Traces: 정민님 11-01 "아직도 S,A등급만 매수를 하는게 아님". `manage` 의 추가 매수(사다리 다리·불타기)를 내기 전에 그 세션의 종목 등급(`plan::entry_grade` 와 같은 판정)이 패키지 `stock_grades` 안인지 확인, 밖이면 그 다리를 내지 않고 사유 `GATE_STOCK_GRADE_NOT_ADMITTED`(다리 단위). **보호 청산·손절·익절·기존 걸린 주문 취소는 막지 않는다**(AGENTS §2). 시험: B 종목 보유 로트의 다리 = 거부·손절 = 그대로 · S 종목 다리 = 그대로.
  #### 세부·진행 (11-01, 합침 ee4c88ff4)
  - 원인: 관문 표 g19c6 이 `class_entry AND NOT class_starter …` 로 신규 진입만 보고, `manage` 의 다리(`effect.rs` 다리·주 진입)·불타기·흡수 추가(`pyramid.rs`)는 등급을 읽지 않고 `emit_add` 로 감.
  - 고침: 관문 행 `g19c6a`(`class_add AND add_stock_grade_not_admitted` → `hold(NEW_RISK_BLOCKED)`, 코드 `GATE_STOCK_GRADE_NOT_ADMITTED`) — 주 진입·사다리 다리·불타기·흡수 추가. 등급 = 진입과 같은 순서(등급 보완 기록 → 스토리 → 없음, `score_supply::stock_grade_on`). 로트 판본에 `stock_grades` 가 없으면(10-28 이전 판 — PNTG·EXPO·MMSI·171090) **같은 전략의 가장 새 판의 등급**(리드 승인: 정민님 지적의 대상이 바로 이 로트들). 사람의 다리·사람 로트는 판단 안 함. 청산·손절 올림·취소·보호 매도는 이 행을 읽지 않음. 표 판본 `gate.2026-11-01.1`(AI 관문 g19c7 과 함께).
  - 시험(맥): 10-28 이전 로트의 B 종목 다리 = 보류 → 손절 이탈 때 111주 전량 매도 · 세션 중 A→B = 다음 다리 보류, 청산 222주 · B 주 진입 보류 · S/A 그대로 · 불타기 보류 중 손절 올림(1,502)과 이탈 매도(100) 그대로 · 매도·올림은 g19c6a 에 걸리지 않음. starter_ladder 54 · manage 229 · tables_gate 19 · stock-features 99 · composition 125.
  - 위험: 등급 없음도 보류(진입과 같음) — 스토리·등급 원천이 멈추면 시스템 추가 매수 전부 멈춤. 이미 증권사에 걸린 다리는 등급이 떨어져도 취소하지 않음(보낼 때 판단).

- [x] **P0-5 리포트 작성기 등록** — Traces: C2. — **수락 11-02**: 설치 20261102d 단계 l 등록 · 작업 Ready → 07:00 첫 실행(결과 코드 = 실행 중) · `report_requests.sqlite` worker 행 07:03 갱신(pid 35548, 엔진 UNKNOWN_YET = 아직 요청 없음, 모델 claude-sonnet-5-5) · 데스크 `GET /api/v1/instrument/report` worker `silent:false`·`blank_reason:null`(07:07). `scripts/ops/deploy/register-g4-tasks.ps1 -Apply -Only report_worker`, 그리고 등록 스크립트를 설치 단계(deploy `-Step` 목록)에 묶어 새 작업이 다시 빠지지 않게. 수락: `\STOCK\STOCK Desk report-worker` Ready, `report_requests.sqlite` worker 행 갱신, 데스크 "작성기 응답 없음" 0.

  #### 세부 (11-01)
  - 시험 실행(적용 없음) 결과: 유일한 거부 사유 = `C:\stock\bin\report-worker.cmd` 없음(런북 8-4 복사 목록 — 설치 단계가 복사하지 않음). 실행 파일 조건(`ENTRY_OPINION`)·설정 조건은 통과. 관리자 권한 불필요(RunLevel Limited).
  - **순서**: P0-6 이 들어간 설치 직후에 ① `scripts/ops/bin/report-worker.cmd` → `C:\stock\bin\` 복사 ② `-Apply -Only report_worker`. 지금 등록하면 고치기 전 진입 조언이 보유 행을 Claude 로 보낸다(범위 a 위반)라 설치 전엔 등록하지 않는다.
  - 재발 방지: 설치 스크립트가 `register-g4-tasks.ps1` 의 복사 목록 래퍼를 `C:\stock\bin` 에 함께 복사하도록(P0-5b — 설치 스크립트 수정은 이 태스크 안에서).
  - 11-02 설치 20261102d(06:50): 단계 l 이 `g4 tasks ok (report_worker, ai_select_kr, ai_select_kr_am, ai_select_us, ai_measure_kr, ai_measure_us)` · `STOCK Desk report-worker` Ready(Disabled 였던 것을 설치 단계가 켬, 8d4e9a450) · `C:\stock\bin\report-worker.cmd` 있음 · 첫 실행 07:00 예정. 남은 수락: worker 행 갱신 · 데스크 "작성기 응답 없음" 0.
- [x] **P0-6 진입 조언 범위 (a) + 검사기** — Traces: C5. `rust/stock-host/src/report/opinion.rs` `facts()` 에서 증권사 보유 행(평단·수량·손익·평가액) 제거, 근거 id 검사 적용. 시험: 묶음 직렬화에 금지 키(`avg_price`·`qty`·`pnl`·`eval_amount`·`account`) 0 — `bundle/mod.rs` 금지 키 검사 재사용. 수락: 시험 통과. — **수락 11-02**: 이 PC 시험 stock-host lib 1,049 통과(설치 20261102a).

  #### 세부 (11-01)
  - `facts()` 의 `holding`(증권사 보유 행) 블록 삭제, `plan.basis.account`(참조 계좌 설명) 삭제, 보내기 전 `out_of_scope_key` 검사(보유·계좌·평단·평가액·손익·현금 키가 어느 깊이에든 있으면 호출 없이 거부). 프롬프트에서 holding 설명 삭제, 판본 `entry-opinion-prompt.2026-11-01.1`(같은 묶음의 옛 답 재사용 차단).
  - 실응답 대조: 종목 계획 4건(KR 005930·000660·018670, US NVDA)을 키 검사 — 걸린 것은 `basis.account` 하나뿐 → 삭제 대상에 넣음.
  - `bundle::FORBIDDEN_KEYS` 는 `plan`·`candidate` 까지 막아 진입 조언(E15 승인 = 셋업·시나리오 수치)에 그대로 쓸 수 없어 계좌 전용 목록을 따로 둠.
  - 근거 id 검사는 진입 조언을 대신하는 AI 인사이트(P1-4 `INSIGHT`, 문장마다 근거 id)에서 — 지금 조언 스키마엔 근거 id 칸이 없다.
- [ ] **P0-7 데이터 작업 실패** — Traces: S9. `analysis_scores`(US 중복 component record id: KMX·AZZ·CMC·SCHL·IDT) · sec-10k `SEC_RATE_REFUSED` · sec-facts `cik_mismatch` 11 · DART 014 를 '문서 없음'으로 셈(`dart_business.rs`·`dart_risk.rs`·`dart_dilution.rs`) · `us_nport` 마이그레이션 · `ir_notices` 설치 뒤 결과 확인. 수락: `data-job-exits.log` 해당 작업 exit 0 이틀 연속, 결손은 사유 코드로.

  #### 세부·진행 (11-01)
  - `analysis_scores`: 원인 = 10-30 수정(b5d0cd617 "US earnings history: one record per announcement day") 전에 만든 미장 심층 문서 5건에 남은 중복 실적 기록 id. 조치 = `stock-analysis company-us --symbols-file … --mode dry-run`(5건 실패 0 확인) → `--mode commit`(AZZ·CMC·IDT·SCHL = 10-30 승인분, KMX = 같은 원인이라 함께) → `scores --markets US --symbols AZZ,CMC,IDT,SCHL,KMX --mode commit`(새로 씀 5·실패 0). **결과: 08:55 실행 exit 0 — 10-27 이후 처음.** 이틀 연속 확인 남음.
  - DART 014 · SEC 10-K 거부 · SEC facts `cik_mismatch`: 작업자 둘에 맡김(각자 worktree, 맥 검증).
    - DART: `read_archive` 의 013/014(문서 없음)가 `run.failed` 로 들어가 business/risk/dilution 이 exit 2 → 데이터 작업 exit 3. 고침 = 013/014 를 `no_document` 로 따로 세고 7일 표지(provider cache `nodoc_<접수번호>`), 진짜 실패만 exit 2(7b77eed81·7da396812, 합침 81b44f164).
    - SEC facts: 다른 CIK 를 말하는 답(JHI·JHS·PDT·BTO·HPI·HPF·HPS·HTD·HEQ·ETB·ZSTK 11건, 지도는 맞음)이 물은 기록 없이 매번 다시 물어 exit 2. 고침 = `cik_mismatch` 를 기록하고 30일 뒤나 새 보고서 때 다시(5d2a3a897, 합침 bbbc245ed). 첫 실행 로그에서 SEC 가 무엇을 답하는지 확인.
    - SEC 10-K: 새 코드 없음 — 9a85cceab 가 이미 고침(뉴욕 평일 19:30 에 오늘 일별 색인이 아직 없어 403 을 거부로 셈). 첫 실증 = KST 11-03 08:30(`SEC_INDEX_403 … body=` 줄, 호출 수 ≫ 1).
    - 맥 검증(desk1101-lead, 11-01): stock-filings `dart_` 32 통과 · `sec_` 23 · 실행 파일 2 · stock-analysis `sec_facts` 4 · clippy(-D warnings) 0.
    - 후속: `sec_company_tickers` 기준 행이 10-18 에서 멈춤 — 그대로면 12-02 무렵 미장 CIK 지도가 빔.
  - `us_nport`: `stock-filings nport-quarters migrate` 가 먼저 필요. 11-01 dry-run = 연도 파티션 14개 → 분기 파티션 6개, 2,983,689행, 날짜 없는 행 0(실행 시 연도별 전후 일치 검사). **보류 사유**: 옮긴 뒤 원본 연도 파티션을 `retire` 하기 전까지 관계 읽기가 양쪽을 다 읽는지 미확인이고, `retire` 는 GC 를 거쳐 데이터 삭제로 이어진다(승인 사항). 다음 실행 11-08 05:00 전에 ① 읽기 경로 확인 ② 정민님 확인 → migrate · retire.

  #### 세부 (11-03, `wk/ovh-s`)
  - 로그 판정(`C:\stock\logs\data-job-exits.log` · `data/state/logs/<job>/`): `analysis_scores` 11-01 08:55 ~ 11-03 17:15 매 회 exit 0(이틀 넘음 — 수락 충족). `business_reports US` 11-01·02·03 exit 0 — 11-03 08:31 sec-10k `calls 12 · written 6 · refusal null`, 함께 찍힌 `SEC_INDEX_403 …/form.20261102.idx` 는 그날 색인 미게시(9a85cceab 규칙, 거부 아님; 10-30 까지는 `stopped SEC_RATE_REFUSED` exit 2). `business_reports KR` 11-02 exit 0(dart-business `no_document 49 · no_document_held 4 · failed {}`; 11-01 exit 3 은 설치 전). `statements US` 11-02·03 exit 0(11-01 `cik_mismatch 11 · recorded 11` → 11-02 `held_cik_mismatch 11 · calls 12`). `ir_notices` 11-01 08:00 이후 매 회 exit 0(`added 117` → `added 14` → `to_read 0`). 남은 수락: `business_reports KR` 11-03 19:00 실행(이틀째).
  - `us_nport` 읽기 경로 확인: N-PORT 를 읽는 곳은 모두 `stock_analysis::nport::quarter_partitions`(분기 `period=YYYYqN` 만, retired 제외 — nport.rs·nport_models.rs·nport_sector.rs·`report/bundle/sources/business.rs`)를 지난다 → 연도 파티션은 원래 안 읽힌다. 운영 lake 에는 연도 파티션(2022–2026, 545 MB)만 있어 **지금 N-PORT 관계가 비어 있다**(분기 파티션 0개). migrate 는 분기 파티션을 더하기만 하므로 정민님 승인 사항(삭제)은 `retire` 뿐 → `open_data us_nport` 가 생산자 전에 `nport-quarters migrate` 를 돌림(fe1748c0a): 기록이 모든 연도를 덮으면 no-op, 날짜 없는 행·전후 불일치 = `NPORT_QUARTER_MIGRATION_FAILED` + 그 종료 코드(생산자 안 돌림), `retire` 는 하지 않음. 첫 실행 = 설치 뒤 11-08 05:00(일) — 그 전에 채우려면 리드가 `stock-filings nport-quarters migrate --dry-run --data-root data` → `migrate`. 용량 +≈545 MB(C: 여유 133 GB). 주의: 작업 시간 상한 `PT2H` 인데 잠금 대기 900 s + 생산자 7,200 s 가 이미 그보다 길고(기존), Rust 생산자는 운영에서 한 번도 끝까지 돈 적이 없다(10-25·11-01 거부) — 첫 일요일에 migrate(1회) + 최대 5분기 받기가 겹치면 2시간에 잘릴 수 있으니 설치 직후 리드가 migrate 를 한 번 손으로 돌려 두는 편이 안전. 시험: `test_open_data_nport_runs_the_rust_producer`(migrate → sec-nport 순서, 입증 실패 = 2 · 생산자 안 부름) 통과(이 PC venv-dev pytest, 무데이터).
  - 목록 밖, 관찰만(고치지 않음): `company_analysis` exit 2(11-02 06:58·07:11, 11-03 03:55·07:06·07:42) · `ownership US` exit 3(11-02 07:57) · `ownership KR` exit 3(11-01) · `mover_capture KR` exit 4(11-02 19:10) · `report_worker` exit -1(11-02·03) · `tag_edge` 10-31 이후 실행 줄 없음. sec-10k 403 본문이 gzip 원바이트로 찍힘(풀어서 찍기 안 함 — stock-filings 에 flate2 의존 추가가 필요). `sec_company_tickers` 10-18 정지(12-02 무렵 CIK 지도 빔) 그대로.
- [x] **P0-8 캘린더 표기** — Traces: E6. 경제지표 이름에 나라("미국 GDP"), 미장 실적 = 보유·후보·관심·대형주만 + 장전/장후 시각, 원천 없는 열(예상·모델 예측)은 원천 확인 전까지 제거. 수락: 캡처. — **수락 11-02**: 원천 없는 예상·모델 예측 열은 값 있는 행이 있을 때만(3af9e0331), 상세 제목에 지역 말, 캡처 `ui-p2/d/cal-all.png`·`m-cal-all.png`.

  #### 세부·진행 (11-01, c84a2ac0d)
  - 원인: 데스크 캘린더 기본 = '전체'(거르개 없음) → 미장 실적 40행 중 39행이 보유·후보·관심 밖 소형주. 서버는 이미 `lists=` 거르개를 지원(`calendar_lists.rs`).
  - 고침: 기본 거르개 '내 종목'(보유·후보·관심 + 시장 전체 지표 일정은 그대로), 실적 행은 지표용 6칸 대신 "실적 발표 · 시각 미정 · 예정일 근거 · 보고 마감" 한 칸, 팝업 제목에 나라("미국 GDP(국내총생산)"), 사전 GDP 이름 변경. 화면 시험 1,355 통과 · svelte-check 0.
  - 남은 것: 예상치(설문)·모델 예측 열의 원천 확인과 과거 꺾은선·상회/하회 해석은 P2-5(시안 대상).
- [ ] **P0-9 데스크 응답·명령 지연·"응답 없음"** — Traces: 결정 7, S2–S5. 측정 기준선(설치 직후 + 장중 1회: serve 로그 p50/p95 by endpoint, 명령 쓰기 지연) → 상위 원인부터(명령 쓰기 13–66 s, quick.read f4_feed, alert_feed filings, symbol_plan on_basis, 셋업 표 첫 적재). 수락: 명령 쓰기 p95 < 1 s, 목록 p95 < 500 ms, 차트 cold < 2 s, "응답 없음" 0(1707×950 캡처 10종목).
  #### 세부·진행 (11-01)
  - 포트폴리오(`portfolio.read`·`ui.runtime_portfolio.v1`): 원인 = 로트마다 `insert_rebase_notes` 가 그 로트의 보유 기록 전부를 훑음(기본키에 `reason` 없음, 행 0 이라 `LIMIT 20` 이 끝나지 않음 — KR 13 로트 21,392행·US 17 로트 12,218행 한 번 읽기에). 고침 = 답 하나에 한 번, DB 파일별로 본 행까지 기억하고 새 행만 읽음(표는 수정·삭제 금지 트리거라 꼬리 읽기가 안전, 저장 지점 행이 바뀌면 전부 다시). 맥 릴리스 벤치(13 로트·54,450행): 첫 읽기 56.5 → 20.2 ms, 이어 읽기 p50 40.7 → 9.1 ms · p95 50.0 → 15.4 ms. 합침 2766b4799. 남은 것: `portfolio_risk` 의 두 번째 계산, 답마다 여는 두 번째 runtime 연결, 설치 뒤 serve 로그 `rebase_read`·SLOW_PARTS(11-01 = 47건) 대조.
  - 종목 화면 재무 탭(`overview.read_with` 의 `selection` 6.7–12.5 s): 원인 = 세대가 바뀐 뒤 첫 요청(하루 두 번 08:18·09:22 + 재시작)마다 KR `scrin_select` 한 달 파티션 전체(2,107파일·217만 행)를 해석하고 전 종목 지도를 만듦. 고침 = 세대마다 manifest 파일 목록만 두고 요청 종목 행만 통계로 걸러 읽음(`read_files_where`, 파일 sha256 은 프로세스당 1회 검증, 격리된 파일 = 그 세대 전체 `UNREADABLE`). 합성 벤치(194만 행·1,881파일): 첫 읽기 976 → 222 ms, 세대 이동 뒤 996 → 240 ms, 같은 세대 새 종목 0.2 → 142–167 ms, 따뜻한 읽기 0.2 ms 그대로 — 답 지문 11회 전부 같음. 합침 6526fd921. 남은 것: 캐시 잠금 중 동시 요청 대기, `observed_tags` 시장 전체 읽기.
  - 포트폴리오 "응답 없음 · 받지 못함"(정민님 11-01 13:02, `wk/desk1101-noanswer`): 원인 = 보관된 답이 있는 러너 조회도 `min_age`(5 s)가 지나면 답하기 전에 러너 표지(`read::change_marks` — `candidate_record` 45,683행 `count`·`sum(row_version)` 전체 훑기 + `candidate_day` 두 번, 새 연결, 전역 잠금 하나, 1 s 재사용)를 먼저 읽고 기다렸다(`read_cache::get_lazy`). 평소 0.1–0.6 s(가동 데스크 실측: 혼자 119–224 ms, 일곱 키 동시 400–570 ms)인 이 대기가, 13:02–13:03 데스크 프로세스만 느려진 1분(틱 `runtime_read` 0.5 → 42 s·`publish` 13 s, 같은 때 러너 틱은 1.0–1.8 s 그대로)에 10 s 화면 제한을 넘은 것으로 본다(추정 — 표지 읽기 자체는 serve 로그에 줄이 없음, 같은 분 틱의 같은 DB 읽기가 42 s). 게다가 표지는 execd 가 몇 초마다 다시 쓰는 `paper_venue_status.json` 시각 때문에 일요일에도 6 s 마다 움직여(러너 DB 는 그대로) 기다린 끝에도 거의 늘 보관본을 stale 로 줬다 — "표지가 움직일 때만 다시 계산" 규칙이 사실상 서지 않음(매 조회 5 s 넘으면 뒤에서 다시 계산). 고침 = 보관본이 있고 소유자 기록이 그대로면 표지를 기다리지 않고 바로 stale(나이 포함)로 주고, 표지는 그 뒤 키마다 하나씩 따로 읽어 움직였거나 `max_age` 를 넘었으면 다시 계산 한 번(같은 비행 규칙), 그대로면 아무것도 안 함. 보관본 없음·소유자 기록 움직임은 그대로 기다림. 화면은 60 s 미만 stale 을 표시하지 않음(`served.ts` `STALE_SHOWN_MS`) — 보이는 변화 없음. 맥(4c3089b66): `--lib read_cache` 10 통과(새 2: 400 ms 표지 읽기에도 보관본 요청 < 100 ms·stale, 키당 표지 읽기 1번·움직이면 다시 계산 1번·그대로면 0번 / 표지 읽기 패닉 뒤 다시 검증) · `--lib surface_http::server` 13 통과 · clippy read_cache.rs 경고 0 · rustfmt 는 95daf982f 로 고친 뒤 통과(Windows rustfmt 1.9.0 단독). 커밋 4c3089b66 · 95daf982f(브랜치 `wk/desk1101-noanswer`, 합침 전). 남은 것: (1) 보관본 없는 첫 조회(재시작·키 48개 상한 밀림·새 계좌)는 여전히 계산을 기다림 — 같은 1분에 12–33 s(`portfolio_risk` 가 `portfolio_reading` 을 다시 계산, `paper_accounts` 32.6 s), (2) 표지 자체의 전체 훑기와 `paper_venue_status.json` 시각 표지(답이 그 파일을 읽지 않는 알림 피드 등에도 적용), (3) 그 1분의 데스크 단독 정지 원인 — 확정 못 함(사용 중 커밋 50.5/70 GB·데스크 private 6.7 GB 중 WS 0.9 GB·13:02:02 다른 작업자의 미리보기 서버 `serve.mjs :9131` 이 가동 데스크로 프록시), 설치 뒤 serve 로그에서 같은 페이지 묶음의 첫 GET 시간·stale 비율 실측.
  - Desk importer tick — `calendar_lists` · `runtime_read` · `gate` · `publish` (11-03, `wk/ovh-e`): measured = serve logs 11-01..11-03, 2,489 slow `importer.tick` lines (sum / p50 / p95): `runtime_read` 2,755 s / 534 / 1,894 ms · `calendar_lists` 2,645 s / 859 / 8,184 ms (978 builds, worst 190 s) · `publish` 2,166 s / 329 / 1,287 ms (worst 626 s) · `gate` 791 s / 106 / 1,633 ms; `IMPORTER_GATE` 11-02 = runtime read 18,577 · kept 678 (`pages` 23,146) — in session the change gate rarely keeps, so each tick reads the runner's store again. Causes (code): (1) `calendar_lists` built both markets' whole `runner_lists` (a mark per row — live quote, sweep, lake D1 —, day cards, arms, lots, the moves over a closed-since read) to keep two symbol sets, and its `SCENARIO_READY` and closed-since reads each scanned all of `candidate_record` — no index leads to a closed row, and `state = 'SCENARIO_READY'` does not imply the open partial index's `state <> 'CLOSED'` for SQLite's planner (EXPLAIN: `SCAN candidate_record`) — 4 whole-table scans a tick; (2) `runtime_facts` read the closed candidates twice (the timeline window with its documents through a sort, then the counts) — 2 more; (3) the data board's junk census (`alert_events_of` on `kind = JUNK_HEALTH`) is planned on `alert_event_by_market` and walks every arm instant of the window (~50,000 a market) to find one row a session; (4) `publish` compressed a changed model at brotli q10 on the tick (~0.3 s for hundreds of KB) and serialized char by char with a joined copy for the hash. Fixes: membership-only `runner_members` (same candidates, list rule and screen; members pinned equal to `runner_lists`' rows — watch and, over a real NYSE session, an arm in the session on the candidate list) read once for both markets; open lanes carry the index's term (same rows, same order); closed candidates kept per store and advanced by the closes since — `candidate_record` is never deleted, a closed row is final and no row reopens (`lifecycle.sql` triggers); whole read again on another schema cookie, a moved last row, an older snapshot or counts that do not add up (step test against a whole read); the census read by the kind that leads the key (`+market`); canonical writer copies runs, content id hashed in pieces (bytes and ids pinned to the old writer); q10 compression on a compressor thread (a request before it is done compresses or waits for that one); a traced tick notes `publish_ms` per model over 20 ms. Mac release benches (synthetic store 50,000 candidates, 5,000 open, 46 MB — the old lists path without lake marks, so the gain is understated): calendar lists 136.4 → 21.9 ms · `SCENARIO_READY` lane 20.2 → 15.0 ms · closed candidates 48.3 (two scans) → 29.9 (one pass) → 2.1 ms (kept, nothing closed since) · `runtime_facts` whole 19.3 ms · canonical + id of a 982 KB model 3.84 → 3.00 ms; answers equal old/new in each bench. Commits f3d70692c · 3e5417c3e · 41b6e79f0 (plan pins) · 6d270eb8a + its doc-comment fix (a traced tick notes `runtime_read_ms`: the runner read's steps — facts/restate, exec, fill_candidates, fill_ledger, purposes, realized, health — so the next measurement names what is left of `runtime_read`). Mac: `--lib surface_http` 546 passed · `surface_runtime` 23 · `surface_read_models` 22 · `surface_desk_projection` 5 · `surface_http` 13 · `surface_alert_feed` 4 · `surface_account_system` 11 · `surface_discover` 5; clippy on the touched files 0; rustfmt of the touched files OK except `runtime.rs` hunks that were unformatted before. Left: the request path's `read_cache::change_marks` still counts and sums `candidate_record` whole; `exec_facts` sorts all fills and orders; per-account ledger reads; `runtime_auto_*` model builds (843 s); `atlas_lake` (769 s); concurrent request reads of the runner store each read the closed rows whole (the kept state is taken out while one reads); a calendar whose day-record/arm/lot read fails no longer blanks its lists (the membership path does not read them). After install: serve log `calendar_lists` · `runtime_read` · `gate` · `publish` (+ `publish_ms`) p50/p95 and `OPEN_CENSUS` read bytes.
  - 요청 경로 남은 것 (11-03 밤, `wk/ovh-q`): 측정 = serve-2026-11-03.log 설치 뒤 창(07:35Z~08:45Z) + 하루 전체. **단서: SLOW_PARTS 는 1 s 이상 읽기만 적으므로 아래 p50·p95 는 '느린 읽기 중' 값**, 빠른 읽기는 로그에 없음.
    | 부분 | 측정(설치 뒤 / 하루) | 원인(코드) | 고침 | 시험·기대 |
    |---|---|---|---|---|
    | `alert_feed.read` `runner_rows`(요청 경로 합계 1위) | US n 42 p50 1,146 · p95 6,919 · 최대 77,944 ms / 하루 US n 921 p50 1,267 · p95 12,579, KR n 584 p50 1,853 · p95 12,983 | 읽을 때마다 ① 창의 arm 키 전부(US 383,939 · KR 149,876)를 나열해 비교 ② 후보를 `state = 'SCENARIO_READY' OR (CLOSED AND ended >= ?)` 로 나열 — 색인 없음 = `candidate_record` 전체 훑기(344 MB 저장소) ③ 두 시장이 각자 양쪽 31,540 후보를 다 파싱 | 882302305: 새 arm = 보관한 마지막 arm 보다 큰 rowid(그 행이 그 arm 일 때만, 아니면 창 전체 — 가지치기·rowid 재사용 대비) · 준비 후보 = 열린 행 부분 색인 · 창 안 종료 = `closed.rs` 의 보관 종료 상태(시장별 인스턴스) · 다른 시장 후보는 기록 안 읽음 · 단계별 ms 를 SLOW_PARTS 노트 `runner_ms` 로 | 맥 debug 합성(76,000 arm · 23,500 후보): 보관 읽기 292–339 → 153–155 ms, 첫 읽기 956 → 716 ms · 계획 시험(전체 훑기·시장 순간 색인 없음, 옛 질의는 훑기) · 보관=냉 단계 시험에 '보관한 arm 전부 가지치기 + rowid 재사용' 단계 추가 |
    | `read_cache` 표지(`change_marks`, 최대 1초 1회) | — (로그 줄 없음) | `candidate_record` 의 `count`·`sum(row_version)` + `candidate_day` 의 `max(updated_ns)`·`max(gate_at_ns)` = 가장 큰 두 표 전체 훑기 3회 | 7ed16c063: 후보 = 최대 rowid + 열린 행 수·버전 합(부분 색인 — 지움 없음·종료 불변·열린 행 쓰기 = 버전 +1 이라 모든 쓰기에 움직임), 일 기록 = 8일 전 세션부터(PK 범위) | 시험: 종료 1,500 + 옛 일 기록 1,500 위 SQLite 단계 수 < 600(옛 표지 > 10,000), 열린 행 재기록·종료 행 추가·최근 일 기록·관문 판정마다 움직이고 변화 없으면 그대로 |
    | `lists.read` `runner` | 하루 US n 85 p50 863 · p95 9,505 ms, KR n 6 p50 3,862 | 오늘 종료 후보를 `state = 'CLOSED' AND ended_at_ns >= ?` 로 — 전체 훑기 | 2957ff424 → 39164ca5a(시장별 인스턴스): 목록이 시장마다 따로 보관한 종료 상태(`read::closed_since`, `closed.rs` 의 `Closes`)의 rowid(같은 행·같은 순서) → rowid 로 한 행씩. 틱의 공유 상태와 만나지 않음(목록은 트랜잭션을 수백 ms 먼저 열어 틱이 1초마다 옮기는 상태보다 늘 오래됨 → 공유면 자주 전체 훑기). 공유 상태·`Closes` 모두 더 오래된 스냅숏 독자는 자기 몫만 전체 읽기, 보관은 되돌아가지 않음 | 시험: 네 창·새 종료 뒤·오래된 스냅숏에서 훑기와 같은 행 |
    | `exec_facts` · 계좌별 `realized` · `fill_ledger` | 설치 뒤 틱 노트 82개: exec p50 12 · p95 58, realized 34 · 144, fill_ledger 16 · 60, facts 100 · 369 ms | ovh-e 뒤 작음 | 안 함 | — |
    | `runtime_auto_us` | 짓기 p50 279 · p95 906, 게시 p50 250 · p95 870 ms | 모델 1,046,842 B(1 MiB 상한에 붙음, br 65 KB) 를 러너가 움직인 틱마다 다시 짓고 정규화 | 안 함 — 쪽 나눔(P1-2 계열)이 맞음 | — |
    | `atlas_lake` | 평소 p50 0 · p95 1.4 s, 첫 틱 50.9 s | 첫 틱에 두 시장 D1 406개월 전부 sha256 검증 해독 — 같은 시각 D1 월 색인(982 MB) 예열이 같은 달을 또 해독 | 안 함(P3-2) | — |
    | `poll` · `sweep` | poll p50 12 · p95 2.2 s, sweep p50 1 · p95 537 ms | 미조사 | 안 함 | — |
    | 명령 쓰기(`commands`, writes 풀) | 하루 SLOW 27, 19–94 s | 범위 밖(쓰기 경로) | 안 함 | — |
  - **긴 꼬리 = 프로세스 전체 페이징**: 11-02 20:00–20:10Z 데스크 working set 1.6 → 0.12 GB, OPEN_CENSUS 창 60 → 192 s 로 늘어남, 같은 몇 분에 `alert_feed` 661·702 s 와 `portfolio` 739 s 가 함께 끝남 — 경로가 아니라 프로세스 정지. 평소도 private 6.6 GB 중 working set 1.1–1.6 GB(나머지는 페이지 파일) — 쿼리 수정으로 이 꼬리는 안 없어짐, **P3-3 이 P0-9 꼬리의 선행 조건**.
  - 설치 뒤 확인: SLOW_PARTS `alert_feed.read` 의 `runner_ms`(kept_wait·open·exec·manage·candidates·moves·events), `lists.read` `runner`, OPEN_CENSUS `alert_feed.runner[].kept`(`records_read`·`record_bytes`·`closes` 새 칸).
  - 명령 쓰기 지연 (11-04, `wk/ovh-q2`): serve 로그 SLOW `commands`(writes 풀) = 명령 화면 GET(`availability`) — 11-01 10건 10–39 s · 11-03 27건 10–94 s; 명령 POST(`command_accept`·`command_peer`·`command_receipt`) SLOW 0. 데스크 명령 영수증(사유 기록 13건, 마지막 10-26): 요청→원장 접수 2.2–17.0 s, 접수→적용 10.9 s(10-22 RESUME 1건). 지금 GET 12–27 ms. **원인 = 페이징**: 10 s 넘는 명령 화면 GET 은 모두 데스크 working set 이 잘린 분과 겹침 — 11-03 08:30:54Z WS 0.11 GB(같은 분 `commands` 45.3 s · 임포터 틱 53 s · 알림 피드 12–40 s), 08:34:18Z 0.07 GB, 11-02 20:00–20:10Z 0.12 GB. 고친 것 = 명령 화면 읽기에 부분 표시(`commands.availability`: controls·reasons·recent, f235c024c). 수락(p95 < 1 s)은 P3-3(메모리)에 달림 — 명령 경로 자체는 고치지 않음.
  #### 세부 (11-04, `wk/ovh-q3`) — 임포터 틱 `poll` · `sweep` · `runtime_auto_*`
  측정 = serve 로그 11-02..11-03 의 추적 틱(1분 1회 `SLOW_PARTS importer.tick`) 중 틱 20 s 미만(페이징 창 제외), 부분별·분 안 위치별·시각별로 가름(읽기 전용 스크립트, 세션 scratchpad).
  | 부분 | 측정(전) | 원인(코드) | 고침 | 시험(고치기 전 실패) | 기대(후) |
  |---|---|---|---|---|---|
  | `poll` | 분 첫 5초(sec 00–04)에 돈 틱 p50 304 · p90 757 ms(n 138), sec 05–09 p50 14, 나머지 p50 10 ms. 지시의 '매 틱 legacy_import 재파싱'은 아님 — 원천 파일·SQLite 는 이미 길이·mtime·판본 표지가 움직일 때만 다시 읽음 | 분마다 다시 계산하는 `macro_release_analysis`(90일·45일 창이 시각과 움직임)가 계산마다 PIT 원장 전체를 두 번 접음(`latest` 창마다) — 11-03 원장 14,928 스냅숏 · 440 사건 · payload 8.4 MB | f70a54456: `macro_release::Folds` — 한 번 읽은 원장마다 접은 결과를 '컷오프가 가진 스냅숏 수'(정렬한 instant 의 `partition_point`)와 함께 보관, 두 창이 그 하나를 읽음. 접기는 컷오프를 `instant > as_of` 로만 읽어 같은 수 = 같은 스냅숏. 창·범위·해석은 매 분 그대로 | `the_kept_fold_is_the_fresh_fold_until_the_cutoff_takes_other_snapshots`(7개 컷오프에서 새로 접은 구획과 같음, 접기 수 1·1·1·1·2·2·3, 늦은 캡처의 정정값이 그 컷오프부터 보임) · 측정 `bench_macro_section_minute`(ignored) | 맥(debug, 원장 크기 합성 14,960 스냅숏·440 사건) `bench_macro_section_minute`: 한 번 접고 두 창 135.6 → 보관 접기 위 30.5 ms(접기 1회 ≈ 105 ms; 옛 길은 접기 2회 ≈ 240 ms) — 매 분 비용 ~1/8. sec 00–04 의 `poll` 이 다른 초 수준에 가까워짐(설치 뒤 serve 로그로 확인) |
  | `sweep` | 할 일 없으면 1 ms; 지은 틱(≥ 20 ms) p50 국장 장중·밤 45–93 ms, 미장 시간(17–23Z) 160–232 ms, 최대 1–3 s; 두 시장 닫힘에도 시간당 추적 틱 ~100개 중 10–16번 지음 | ① 30 s 마다 무조건 두 모델 다시 짓기(모델의 시각 의존은 상태 LIVE→STALE 뿐 — 같은 문서) ② 지을 때마다 저장소 전체 다시 읽기 — KR 업종지수 분 3일치 27,135행을 분 순 정렬로 읽고 하루만 남김 ③ US 주기마다 KR 까지 | ffe15b8b7: 짓는 때 = 처음 · 저장소 세대나 세션이 움직임 · 지었던 아틀라스 색인과 다른 색인(트리·두 그래프 동일성, 지은 색인은 보관 — 주소 재사용 없음; 30 s 가 대신 잡던 트리 변경) · 보관 스냅숏 위 상태가 바뀜(마지막 종목 주기 + `STALE_CYCLES`×주기) · 시계 역행. `read_snapshot_after`: 최신 종목·지수 주기와 지수 분 수·최신 분이 읽은 그대로인 시장은 읽은 행 그대로(그 시장 행은 그 시장 주기 트랜잭션에서만 바뀌고, 가지치기는 분 수를 바꿈). 최신 하루는 최신 분 26 h 전부터(하루 ≤ 25 h) — stock-stream `SweepReader::index_minutes_of` | `a_snapshot_after_another_reads_only_the_market_that_moved`(US 주기·KR 주기·가지치기 뒤 새 읽기와 같음, KR 주기 없이 바뀐 KR 행은 보관값 = 안 읽었다는 증거, 최신 하루만) · `the_intraday_models_are_built_when_what_they_read_moves`(30 s·120 s 뒤 안 지음, STALE 경계 +1 µs 에 지음, 주기·세션·색인·역행에 지음) | 장 닫힘 = 상태가 바뀔 때만(밤새 거의 0), 국장 장중 = KR 분 읽기 ~1/3, 미장 시간 = KR 저장소 안 읽음. 두 모델 짓기는 그대로(`store_generation` 칸이 같은 값이려면). 저장소 파일 시각만 바뀐 체크포인트는 같은 문서를 다시 게시하지 않음 |
  | `runtime_auto_us`·`_kr` | 모델 1,046,842 B(US)·1,046,714 B(KR) — 1 MiB 상한에 붙어 `waiting`·`observing`·`timeline` 잘림; 짓기 p50 279·p95 906, 게시 p50 250·p95 870 ms; US 대기 2,093행을 다 짓고 200행만 실음 | 화면(자동매매 › 후보 `MarketDesk` · 브리핑 O)은 목록에서 개수·가장 가까운 진입선(이름·`distance.entry`)·보유 수(`held`·id)만 읽음; 시나리오·기준가·판단·평가·논지·sidecar(로트당 8.4 KB)는 서랍(`ui.runtime_candidate.v1`·`ui.runtime_position.v1`)·레인·포트폴리오가 요청 때 이미 읽음 | 408a545c9: 목록 줄 = `AUTO_CANDIDATE_KEYS`(id·종목·시장·기호·이름·상태·진입 상태·거리 + 각 사유) · `AUTO_POSITION_KEYS`(id·계좌·로트·종목·기호·이름·수량·held·not_held_reason + 사유). 대기·관찰은 포커스 분할이 싣는 행만 지음(`focus::insert_built`, 같은 목록·`_focus`·자름). 화면 = `CandidateListRow`·`PositionListRow` 파서 — 읽는 칸이 같아 화면 같음. 골든 runtime_auto_kr/us 는 목록 키로 투영, US 서랍 골든 2개(runtime_candidate_us·runtime_position_us) 추가 | Rust: 목록 줄 키 = 목록 키 정확히(두 시장), 시나리오·기준가·로트 평가·논지는 서랍에서(`surface_runtime`·`surface_runtime_truth`), `a_list_judged_beforehand_builds_only_the_rows_it_carries`; UI: 목록 파서·골든, 기준가·평가·논지·사다리는 서랍 골든에서(`runtime`·`valuation`·`view` 시험) | 가동 데스크 GET(11-04 00:2x, 읽기 전용)을 목록 키로 투영: US 1,044,404 → 213,034 B(대기 243·관찰 43·보유 20행, 대기 행 평균 594 B — 거리 블록·사유가 대부분), KR 1,044,198 → 237,357 B(대기 326·보유 12). 상한에 안 잘리게 되어 포커스가 더 많은 행을 싣는 날은 그만큼 큼(행당 ~0.6 KB). 짓기는 실린 행만, 게시(직렬화·해시·압축)는 문서 크기만큼(~1/4–1/5) |
  - 맥 결과(11-04 04:2x–04:5x, `wk/ovh-q3` 00a8a44d6 까지): `--test surface_runtime` 23 · `surface_runtime_truth` 6 · `surface_desk_projection` 5(+1 ignored) · `surface_http` 저장본 시작 1 · `--lib` `runtime::focus` 4 · `materializer` 12(저장본 계약 2·sweep 1 포함) · `server` 14 · `legacy_import::desk_projection` 20 · `atlas::intraday` 6 통과; 골든 재생성 = runtime_auto_kr/us 바이트 동일(파이썬 투영과 같음), US 서랍 골든 2개 새로; clippy(내 파일) 경고 2 → 고침(00a8a44d6); rustfmt 통과; UI vitest 168파일 1,478 통과 · svelte-check 0/0.
  - 저장소를 못 읽는 동안: 세대 0 이 그대로면 다시 짓지 않음(전: 30 s 마다 같은 빈 답을 다시 읽음) — 읽히게 되면 세대가 움직여 지음.
  - 남은 것: `timeline`(KR 27 KB)은 화면이 읽지 않으나 그대로 둠(이번 범위 밖). 설치 뒤 확인 = `GET /api/v1/runtime/auto?market=US` 크기·`waiting_truncated` 없음, serve 로그 sec 00–04 `poll` 과 `sweep`(시각별), `publish_ms` 의 runtime_auto.
- [x] **P0-10 하루 대상 수 N 실측** — S/A ∩ 셋업 준비, 시장·세션별 최근 5세션(읽기 전용). 수락: 표 기록 → 비용 상한 확인.
  - 정의: 세션의 `candidate_day` 행 중 카드 A/B·강등 없음·시나리오 있음·개장 전 ACTIVE 패키지 종목(중복 제거) ∩ 그 세션 종목 등급 S/A(`grade_records.v1`). 결과: KR 10-29 22~25 · 10-30 12~24 · 11-02 10, US 10-28 8~57 · 10-29 5~64 · 10-30 31~125 · 11-02 58~85(범위 = 등급 기록 없는 종목 포함 상한). 하루 국장+미장 ≈ 20~150종목 → 정민님 실측 단가(종목당 ≈ $0.012)로 하루 $0.3~2, 상한 $10 안.
- [ ] **P0-12 당일 일봉 실시간** — 정민님 11-01: "일봉이 항상 다음날 갱신이 되어서 그날 장중에 일봉이 그대로 어제꺼 날짜만 뜨더라 … 당일봉도 실시간으로 보이게 하자 토스처럼". 원인: 차트 `D1` 은 커밋된(끝난) 세션만 내보낸다(`surface_http/analysis/chart.rs` 모듈 문서) — 오늘 일봉은 다음 날 일봉 작업이 커밋할 때까지 없다. 고침: 일봉 답(`D1`·`W1`·`MN1`·서랍 미니 차트)에 오늘 정규장 분봉(lake `bars` + `bars_rest` + 수집기 실시간 캐시, 분봉 답과 같은 읽기)으로 만든 당일 봉을 `forming_last` 로 붙인다 — 장중 + 장 마감 뒤 그날 일봉이 커밋되기 전까지. 시가 = 첫 분봉 시가, 고가·저가 = 분봉 최대·최소, 종가 = 마지막 분봉 종가, 거래량·거래대금 = 합. 오늘 분봉은 일봉 보기의 기준 가격과 같다(모듈 문서 "Price basis") — 기준이 갈리는 날(`EX_DATE_AFTER_DAILY_VIEW`·`UNKNOWN_BASIS`)은 당일 봉을 붙이지 않고 사유를 답에 남긴다. 진행 중 봉은 보이되 오버레이(이평·볼린저·피벗·존)에는 넣지 않는다(분봉의 규칙과 같음). 정규장만(일봉은 `ext` 무시). 수락: 시험(장중 분봉 → 당일 봉 값, 일봉 커밋 뒤 = 커밋 봉만, 기준 갈림 = 붙이지 않음+사유, W1·MN1 forming 포함), 설치 뒤 장중 캡처.
  - 11-01 후속: `read_extended` 가 `bars_rest`(정규장 REST 테이프) 분을 AFTER 로 적던 결함 고침(5bfe58183 — 세션 음영 · 세션 VWAP), 맥 surface_analysis 54 통과.
  #### 세부·진행 (11-01)
  - 서버(합침 1e913e18c): 일봉 첫 쪽 끝에 마지막 커밋 일봉 뒤의 가장 새 분봉 날(오늘까지, 최대 3일 살핌)을 정규장 분봉으로 묶은 봉 — lake `bars` → `bars_rest` → 수집기 캐시 REGULAR 순(같은 분은 앞 원천). 시가 첫 분 · 고가 최대 · 저가 최소 · 종가 마지막 · 거래량·대금 합(대금 빠진 분이 있으면 null). `forming_last` · `row_complete=false` · `forming_daily{state, reason, trade_date, minutes, …}`. 안 붙임 사유 = `EX_DATE_AFTER_DAILY_VIEW`(자름 위치 함께) · `UNREADABLE` · `INDEX_WARMING` · `MINUTES_UNREADABLE` · `NO_MINUTES` · `OLDER_PAGE` · `AGGREGATE_FAILED` · `NO_CLOCK`. 오버레이·셋업·edge 통계엔 안 들어감. W1·MN1 · 서랍 미니 차트 포함. 맥: 차트 시험 51·surface_analysis 54·골든 5파일(키 추가)·데스크 vitest 1,356·svelte-check 0.
  - 화면: 서버 봉을 "형성 중" 빈 봉으로, 새 분마다 서버 다시 조회(4bef70cf4). 정민님 "토스처럼" → 그 사이 같은 거래일 정규장 체결로 종가·고가·저가를 움직임, 시가·거래량은 서버 값(48646f799).
  - 남은 것: 미장 가격 자릿수(1센트 아래 체결이 있으면 주·월 묶음이 둘로 갈릴 수 있음 — 운영 US D1 `price_scale` 확인), `read_extended` 가 `bars_rest` 정규장 분을 `AFTER` 로 표시하는 기존 결함(분봉 세션 음영·세션 VWAP 영향), 일봉 요청마다 그날 분봉 읽기 비용(serve 로그 `forming_daily` 확인), 설치 뒤 장중 캡처.
  #### 세부 (11-03, `wk/ovh-s` da19e12ed)
  - 미장 가격 자릿수: lake 일봉은 행마다 네 가격(과 소수 있는 거래대금)을 정확히 담는 **최소 자릿수**로 적힌다(`python/stockbot_io/normalize/bars.py` `bars_ticks`) — 미장 한 주 안에 2·3·4 자릿수 행이 섞일 수 있다. `roll_up` 은 자릿수가 다르면 새 봉을 시작해 주봉·월봉이 갈렸다(진행 중 일봉의 분봉 합이 레인 자릿수에 정확히 안 맞을 때도). 고침 = 같은 기간이면 그 기간의 큰 자릿수로 모든 값을 정확히 올려 합침(`at_scale` 한 행), 올리다 넘치는 값만 따로 봉(반올림 없음). 시험 `a_week_of_two_price_scales_rolls_up_into_one_bar`(W1 2·4·2 → 한 봉, MN1, 넘침 = 둘) · 맥 `surface_http::analysis::chart` 54 통과. 운영 lake 의 자릿수 분포는 재지 않음(이 PC lake 읽기 금지) — 코드 근거.
  - `forming_daily` 비용(serve 로그 SLOW_PARTS — 느린 차트 응답만 찍힘): 11-02 n=35 p50 61 · p95 477 · 최대 690 ms, 11-03 n=42 p50 217 · p95 689 · 최대 1,961 ms(같은 응답 전체 p50 1.5–1.9 s) — 주된 몫 아님, 고치지 않음.
  - `read_extended` `AFTER` 표시 결함은 5bfe58183 으로 이미 고침. 남은 것: 설치 뒤 장중 캡처.
- [x] **P0-11 Ollama 기동 주체 확인(보고만)** — 포트 11434 클라이언트·부모 프로세스. 끄지 않는다(다른 프로젝트일 수 있음).
  - 11-01 09:1x: Ollama 프로세스 없음(05:4x 에 보인 pid 13888 은 그 뒤 종료), 11434 연결 0. 시작 프로그램에 `Ollama.lnk` 가 남아 다음 로그온에 다시 뜬다 — 10-30 "LLM 끔" 지시와 어긋나므로 정민님께 링크 제거 여부를 보고(설정 변경이라 직접 지우지 않음).

## P1 — 파이프라인 백엔드

- [x] **P1-1 종목 등급 일별 행** — Traces: DESK-1101 §3-1 ③, P5. I-1(후보 행 칸), 등급 채움 시점에 기록, 데스크 `/api/v1/lists`·후보 팝업·종목분석이 읽음. 수락: 시험(재정규화·UNGRADED 사유), 설치 뒤 S/A/B/C 분포 표. — **수락 11-02**: 설치 뒤 분포(candidate_day 11-02, 행 기준) KR S 0 · A 11 · B 28 · C 34 · 없음 14 / US S 6 · A 85 · B 65 · C 33 · 없음 47; 시험 통과.

  #### 세부 (11-01 설계)
  - 파일: `rust/stock-domain/migrations/`(세대 32 단계 SQL), `rust/stock-domain/src/sqlite/day_records.rs`(`CandidateDay` 에 `stock_grade: Option<String>` · `stock_grade_json: Option<String>`, 모양 검사), `rust/stock-host/src/composition/day_book.rs::note_of`(인자에 `&Graded` 추가), 호출부 `runner.rs` `refresh_list_previews`(→ `plan::entry_grade` 를 `pub(super)` 로), `golden_migrate` 경로 시험, `surface_http/runtime/lists.rs`(목록 행에 `stock_grade`).
  - 리허설: Python sqlite3 로 세대 31 DDL(git show) + 행 → 단계 SQL → 행 보존 확인(실DB 금지, 메모의 절차).
  - 시험: `note_of` 가 S/A/B/C/UNGRADED 와 근거 JSON 을 싣는다 · 같은 행 다시 쓰기 = Unchanged · 세대 31 파일 → 32 체인.
  - 진행(11-01, 합침 7ff2411a2): 세대 32 = `ALTER TABLE candidate_day ADD COLUMN` 두 개(`RUNTIME_31_TO_32`), 28→29 단계는 그때 판 DDL(`migrations/frozen/day_records_29.sql`)을 읽음. 값 = 관문의 `entry_grade` + 결정한 기록(`plan::EntryStockGrade`), 목록 예비·계획 두 길 모두. 등급이 바뀌면 행을 다시 씀(NULL → 값 포함 — 설치 뒤 기존 행이 채워짐), 근거만 바뀌면 그대로. `/api/v1/lists` 행에 `stock_grade`. 근거 JSON = score_ppm·coverage_ppm·rule_id·used·missing·record + cause·story_session·as_of_ns. 리허설(Python sqlite3, git show 사본): 행 보존·CHECK·quick_check. 맥: stock-domain 전부 · lib 15 · day_records 6 · 화면 vitest 714 · svelte-check 0. 설치 전 사본 = 배포 d 단계 백업(SQLite backup API + quick_check). `shadow_first_hour.ps1` 기대 세대 32(c4722e91b).
  - 남은 것: 등급 보완 기록이 세션 중에 오면 기다리는 행의 예비 키가 안 바뀌어 행 등급이 늦게 따라옴(진입 판단은 늘 새 등급 — AI 일괄 처리는 행보다 새 기록을 우선, db4044237), 후보 팝업 카드(`evidence.rs::day_card`) 표시는 P2, 설치 뒤 S/A/B/C 분포 표(수락 기준). 이미 낡은 스크립트: `package_requirements.py` `(29,)`·`session_brief_inputs.py` 가 30/31 을 거부(이 작업 전부터).
- [x] **P1-2 후보 장부 하나 + 이유 한 줄** — Traces: §3-1 FR-1·FR-2, P1·P3·P5. 시장·세션·종목 한 행, 단계 `OBSERVE → CANDIDATE → AI_SELECTED → ENTRY_WAIT → SIGNAL → ORDER → HELD`(+ `AI_WATCH`·`AI_REJECT`·`GATE_REFUSED`), 셋업 여러 개는 행 안 목록. 이유 한 줄 = 셋업 + 점수 카드 기여 상위 1–2 + 기다리는 조건(백엔드 문장, 레지스트리 경유). 브리핑·후보 표·종목 화면이 같은 행을 읽는다. 수락: 세 화면 숫자 일치 시험, 삼성전자류 P3 불일치 0. — **수락 11-02**: 후보 머리 = 오늘 탭과 같은 장부 `counts.stages`(8f2534ea5), 세 화면 한 정의 · 시험 통과 · 실데이터 캡처.
  #### 세부·진행 (11-01, 합침 ca59426bc)
  - 장부 = `surface_http/runtime/ledger.rs`, 답 = `ui.ai_selection.v1`(`GET /api/v1/ai/selection?market=[&session=][&symbol=][&stage=A,B][&offset=&snapshot=]`, 쪽 나눔·15 s 보관): 종목당 한 행(`origin` CARD/RUNNER/SCAN), 셋업 여럿은 `setups[]`(+ 스캔 행 `scan[]`), 단계 = 러너 사실 순서(닫힘·없음 → OBSERVE · ACTIVE → HELD · ORDER_PENDING → ORDER · TRIGGERED → SIGNAL · 시나리오·카드 행 없음 또는 종목 등급 S/A 밖 → OBSERVE · AI 제외/관심 → AI_REJECT/AI_WATCH · 관문 거부 → GATE_REFUSED · ARMED → ENTRY_WAIT · AI FINAL → AI_SELECTED · 그 밖 CANDIDATE), 대표 셋업 = 가장 나아간 단계 → AI 순위 → 카드 점수. 이유 한 줄 = 셋업 이름 + 카드 기여 상위 1–2(f×가중×카드 몫) + 기다리는 조건(기존 레지스트리 사유), 모르는 부분은 그렇다고 씀.
  - 읽는 곳: 후보 화면(전체, 상태 열 = 단계, 관찰 탭에 스캔만 걸린 종목·카드 행 없는 러너 후보가 사유와 함께 — P2-2 §5-10 복구) · 브리핑 러너 후보 영역(`stage=` 거름, 옛 묶음·`ui.lists.v1` 대체 경로 삭제) · 종목 화면 `LedgerBlock`(`symbol=`, 계획의 지금·기다리는 자리 줄이 장부에 자리를 내줌 → P3 불일치 0). 공용 보기 `pages/auto/candidateLedger.ts`. 시험: 세 읽기(전체·symbol·stage) 행 바이트 같음 · 13 단계 사례 · 이유 줄에 코드 낱말 없음 · null 마다 사유. 맥: 서버 52 · vitest 1,339 · svelte-check 0.
  - 남은 것: 브리핑 `AutoZone` 깔때기(레인 레코드 수) ↔ 장부(종목 수) 어긋남 → 오늘 A 작업자가 `counts.stages` 로(지시함) · 관문 거부된 신호가 '신호'로 보임(진입 사실 우선 — 러너가 보통 같은 틱에 풀어 드묾, 유지) · 규칙대로 매매하는 행(AI 시간 초과·파일 없음)이 관찰 묶음 · 셋업 이름 표 두 개(백엔드 '눌림 매수' vs 화면 용어집 '스윙 눌림 분할 진입') 통일 · 안 쓰는 `'setups'` 요청 종류·파서 삭제(P2-7) · 기본 후보 읽기가 셋업 화면(`kept_screen`)을 끌어옴 — 설치 뒤 SLOW_PARTS 확인.
- [x] **P1-3 레벨 메뉴 + 검증기** — Traces: §4-4. I-2 생성(존·level map·스윙·이평·ATR 배수·셋업 기본값). 검증기: 손절 < 무효 ≤ 진입 < 목표, 변동성 기반 최소 손절 거리(기존 정책 함수), 사다리 불변식(수량 비증가·가격 엄격 하강·rung 당 주문 하나), 손익비 하한 = 패키지 정책값, 기존 주문 검사. 시험: 칸마다 위반 사례 → 원래 수치 유지. — **수락 11-02**: 실가동 KR 35 · US 40 검수에서 메뉴 id 선택·검증기(adjust_check) 작동, 시험 통과.
  #### 세부·진행 (11-01)
  - 레벨 메뉴(`report/select/facts.rs` `level_menu`, `L01`… 가격 높은 순): 데스크 D1 차트 답의 지지·저항 구간(지지 = 위 끝, 저항 = 아래 끝, 상태·강도·닿은 횟수) · 스윙 저점·고점 · 20·60·120일선 · 종가 −1/1.5/2/3 ATR · 종가 +2/3/5 ATR · 진입가 −1/1.5/2 ATR · 셋업 기본 E·X·H·목표. 메뉴 항목도 근거로 등록돼 문장 숫자 검사를 받음.
  - 검증기(`report/select/adjust.rs`, 903633ad9): 고른 id → 가격, `ORDER`(H < X ≤ E < 목표) · `X_ROOM`(E − X ≥ 1 ATR, `X_MIN_ROOM_ATR_PPM`) · `STOP_DISTANCE`(E − H ≥ 1 ATR) · `STOP_WIDTH`(≤ 12 %, 패키지 중 가장 넓은 상한 — 패키지 자체 상한은 계획 단계 몫). 메뉴에 없는 id 는 정산 때 `KEEP`. 결과는 검수 기록 `adjust_check`(전·후·바뀐 칸·실패·손익비·위험 %). 맥 16 통과.
  - 1단계 = 저장·표시만(러너는 원래 수치). 남은 것(2단계, 적용 시): 사다리 불변식·패키지 손익비 하한·패키지 폭 상한을 공장 v2 를 다시 지나게 해서 검사, 시나리오 판본 출처(I-5).
- [x] **P1-4 AI 요청 종류·묶음·프롬프트·검사기** — Traces: §4-1–4-6. 리포트 워커에 `MARKET_READ`·`CANDIDATE_REVIEW`·`PM_PASS`·`INSIGHT`·`TRADE_REVIEW` 추가, 묶음 생성(근거 id, 범위 a 금지 키 검사), 시스템 프롬프트 파일(`config/ai_selection/` 판본 관리 — 트레이더 체크리스트·확신도 정의·숫자 금지 규칙·반대 논거 필수), 스키마 강제(I-3), 검사기 확장(메뉴 id·FINAL 만 rank·PM 승격 금지). 모델 `claude-opus-5-5`, effort high, 스트리밍, `fallbacks:"default"`. 시험: 고정 묶음 + 녹화 응답(네트워크 없음)으로 파서·검사기, 금지 키 0. — **수락 11-02**: 실가동 KR 35 COMPLETE(FINAL 6) · US 40 COMPLETE(FINAL 5), 검사기 다시 쓰기 4/35 · 10/40.
  #### 세부·진행 (11-01)
  - 큐 종류를 늘리지 않고 시장·세션 일괄 처리로 따로 둠(`stock-surface ai-select`, `report/select/`) — 데스크 요청 큐는 종목 하나씩, 선정은 수십 종목을 마감 안에. 엔진(`report/engine.rs` `Ask`)·사용량 장부(`usage`, 요청 id `aisel-…`)·키는 워커와 같은 것.
  - 묶음: 회사 리포트 빌더 근거(약 850개)를 후보용 약 150개로 줄임(`facts::public_evidence`) + 봇 셋업·카드·종목 등급·시나리오와 파생 수치(손절 %·손익비·종가→진입 %) + 데스크 D1 오버레이 + 레벨 메뉴 + 시장 판독 요지. 한 줄 형식(`id | 이름 | 값 | 등급 | 출처 | 시점`). 보내기 전 `out_of_scope_key`(계좌·보유·평단·손익 키 0).
  - 시장 판독 묶음: 데스크 모델 GET(`market-direction` · `sector-flow`) — 데스크가 답하지 않으면 그 입력을 '읽지 못함'으로 적음.
  - 검사기(`answer.rs`): 근거 id 등록·본문에 id 금지·원/달러/%/%p/bp/배/주 숫자는 인용 값과 일치(리포트의 숫자 읽기 재사용, 단위 없는 숫자 = 말로 봄) · FINAL+LOW → WATCH · 순위 정리 · 메뉴 id · 한 번 다시 쓰기 → 실패 문장 삭제 · 필수 목록 빔 = `AI_CHECK_FAILED`. PM 패스 = 강등·순위만(승격 불가).
  - 스키마 3종(구조화 출력, 모든 객체 닫힘 시험), 예산(하루 선정 $10 = 실사용 + 진행 중 예약, 월 $200 = 최악값), 마감(국장 08:25 · 미장 08:20 ET — 호출 시간 제한도 마감까지만, 11-01 검수), 과부하·속도 제한 1회 재시도, 실패 원인 → `AI_*` 코드.
  - `INSIGHT`(종목분석 수동)·`TRADE_REVIEW`(장후)는 아직 — `INSIGHT` 는 진입 조언(ENTRY_OPINION)을 대신하므로 데스크 화면(P2-3)과 같은 설치에서 바꾼다(답 모양이 바뀌어 지금 화면이 깨지므로).
  - 맥: 선정 모듈 16 · 격리 시험 통과 · 제 파일 clippy 0.
- [ ] **P1-5 러너 입력 `ai_selection.v1` + 관문 + AI 시나리오 판본 + fallback** — Traces: I-4·I-5, 결정 1·5. 워커가 배치 끝에 원자 쓰기, 러너 계획 단계가 읽어 `GATE_AI_NOT_FINAL` / `AI_FALLBACK_RULE`. 계약 개정 같은 커밋: AGENTS.md:25 · ARCHITECTURE.md:25·275·278 · PLAN.md:24 BP-8 · plan/UI.md A3 · STRATEGY.md 후보 선정 절 · COMPANY-REPORT.md:10 · FIX-1025 E15/O12 문구. 시험: FINAL/WATCH/REJECT/행 없음/파일 없음/마감 초과 6사례.
  #### 세부·진행 (11-01)
  - 공유 형식·판정 `stock_strategy::playbook::ai_selection`(a375bbf05, `file_path` = 쓰는 쪽·읽는 쪽 한 경로).
  - 일괄 처리 `stock-surface ai-select`(`stock-host/src/report/select/`, c280b0bef·85d98424e·22f436e81·22b5eb4a1): 후보(S/A) → 시장 판독 → 후보 검수 8개 병렬(재사용 = 같은 시나리오 id) → 검사기·재작성 1회 → PM 패스 → 파일(새로 바뀐 판정만 행 추가, 행 시각 = 파일 쓰는 순간 — 러너는 60 s 안에 읽음, 재생과의 차이는 그 탐침 간격뿐).
  - 러너 관문(합침 9859bd42a): `runner_inputs` 가 결정 세션의 파일을 수정 시각이 바뀔 때만 읽음(US 세션 = `session_of` 의 날짜, 장 마감 뒤엔 다음 거래일 — 날짜만 쓰면 틀림) → `Sources` → 카드 → `below_threshold` 에서 종목 등급 관문 바로 뒤 `g19c7` `GATE_AI_NOT_FINAL`. 진입한 카드는 `ai_final`·`ai_fallback_rule__<원인>` 증거. 보유 관리·청산 경로는 읽지 않음(호출부 확인: 진입 요청·대기 순위·스타터 크기만). 맥: plan 106 · runner_inputs 19 · report_isolation 1 · judge 표 · reasons 통과.
  - 대기 주문 자리(8e5bc10f2): 관심·제외 후보는 자리를 받지 않음(종목 등급 자리 거르개와 같은 이유 — 세션에 한 번 판단하므로 자리가 놀게 됨).
  - 계약 개정(f2c73be5f): AGENTS §3 · ARCHITECTURE §0·§7 · PLAN BP-8 · STRATEGY §3-3 · COMPANY-REPORT.
  - 운영 제약(러너 쪽 사실): 대기 주문 단계는 후보를 세션에 한 번만 판단(`PassSeen`) — 거부한 뒤 나중에 FINAL 이 와도 그날 주문 안 함, 규칙대로 걸린 DAY 지정가는 나중 REJECT 로 거두지 않음 → **AI 는 국장 08:30 · 미장 장전 일괄(개장 65분 전 = 08:25 ET) 전에 끝나야 함** → 미장 08:06 ET 시작(등급 보완 08:00 ET 뒤 — 07:58 이면 S/A 의 1/3–1/2 만 봄, 11-01 검수) · 08:20 ET 마감(22b5eb4a1 → 11-01 검수: 진행 중 호출이 240 s 까지 끌어 08:25 일괄과 겹치던 것 — 호출 제한을 마감까지로, 마감 08:20).
  - 남은 것: 데스크 용어 사전에 새 증거 이름(후보 화면 작업에서), 해제 표지는 종목 등급과 같은 `WATCH_GRADE_NOT_ADMITTED` 를 씀(따로 둘지 판단 보류), 카드 없는 초안(PB-EVT)은 AI 검수 대상이 아님(후보 행이 안 생김).
  - 11-03 확인(`wk/ovh-s`): 용어 사전 `ui/desk/src/lib/glossary.ts` 1251–1268 에 `plan.rs ai_selection_record` 가 내는 키가 모두 있다(`ai_final` · `ai_final_rank` · `ai_final_conf_{high,medium,low}` · `ai_not_final_{watch,reject}` · `ai_fallback_rule__` 9종 = `AI_NO_FILE` · `AI_NOT_REVIEWED` · `AiMissingCause` 7종) + 관문 `entry_ai_not_final`(2357) — 더할 키 없음, 파일 손대지 않음. PB-EVT 초안: 카드가 없어 `candidate_day` 행이 안 생기므로 `candidates::read` 에 들지 않는다 — 설계 그대로(코드 없음). `WATCH_GRADE_NOT_ADMITTED` 분리는 보류 그대로.
- [ ] **P1-6 일정 앞당김** — Traces: 결정 6, §3-2. (a) 국장 일봉 일치 검증: KIS KRX 단독 일봉(장 마감 뒤 18:30) vs 다음 날 KRX 공식 일봉 5세션 → 통과하면 국장 본 선정을 전날 저녁(목표 19:30 완료), 실패하면 지금 08:15 유지 + 병렬화로 08:25 전 완료. (b) 미장 체인을 KST 저녁 이른 시간(목표 20:00 완료). (c) 장전 갱신: 밤사이 중대 변화 종목만 재검수, 마감 국장 08:25 · 미장 08:20 ET. 예약 작업은 등록 스크립트로(P0-5 묶음). 수락: 5세션 일치 표, 사흘 연속 마감 전 COMPLETE. 국장 일치 검증은 영업일 5일이 필요해 빨라야 11-07 장 마감 뒤 판정 — 그 전까지 국장은 08:15 체인 + 병렬화로 08:25 전 완료가 임시 경로, 미장 앞당김은 바로.
  #### 세부 (11-03, `wk/ovh-s`)
  - **(a) 국장 일봉 일치 검증 도구**(02dba93ac · 4a5460cc4 · 33b1d290f): `scripts/ops/data_jobs/kr_daily_match.py` — 월–금 18:50(당일 18:10 KST 전이면 부르지 않음 — 시간외 단일가 16:00–18:00 전 값은 저녁 판정 값이 아님), 직전 KRX 공식 일봉 세션의 종목 전부(`stockcore.bars_day_refs`, `krx_openapi`)에 KIS `FHKST03010100` 한 번씩(`FID_COND_MRKT_DIV_CODE=J` KRX 단독 · `FID_ORG_ADJ_PRC=1` 원주가, 세션과 그 앞 14일을 한 답에) → `data/state/kr_daily_match/KIS-<세션>.parquet`(종목·날·`fetched_at_ns`·`state` OK/NO_ROW/FAILED·OHLCV·거래대금; 아무 종목에도 그날 행이 없으면 휴장으로 보고 그날 행을 안 씀) → `stock-analysis kr-daily-match --mode commit`(`stock_analysis::kr_daily_match`): 세션마다 **저녁 읽기**(그 세션 KST 날짜에 읽은 값 — 앞당김의 근거)와 **나중 읽기**(기준만 — 같은 KRX 단독 값인지)를 lake `krx_openapi` 최고 revision 행과 시가·고가·저가·종가·거래량(+둘 다 있으면 거래대금) 정확 일치로 대조 → `MATCH`(불일치 0 · 공식 종목의 95 % 이상 대조) / `MISMATCH`(필드별 수 + 예 20개) / `SHORT` / `PENDING`(공식 일봉 아직) / `NO_EVENING`; 가장 새 세션부터(앞의 PENDING 건너뜀) 연속 MATCH 5 = `pass` → `report.json`(`kr_daily_match.v1`) + 로그 세션당 한 줄. 일정은 옮기지 않는다(판정은 리드·정민님). 등록 = 설치 f 단계(`G4InstallKeys` + `register-g4-tasks.ps1` `kr_daily_match`). 시험: 맥 `--lib kr_daily_match` 2 · `--test kr_daily_match` 1(잡의 열 배치 Parquet + lake 공식 행: revision·다른 원천 제외·저녁/나중 구분·깨진 파일 이름) · clippy·rustfmt 깨끗 / Python `tests/unit/test_kr_daily_match.py` 3 통과(무네트워크). 첫 저녁 읽기 = 설치 뒤 첫 18:50(11-04 설치면 11-04) → 첫 판정 다음 날 저녁, 5세션 연속이면 빨라야 11-10 저녁 판정. 나중 읽기 열(지난 14일)은 첫 실행부터 KRX 단독 기준 일치 여부를 바로 보여 준다(시각 아닌 기준 검증).
  - **(b) 미장 체인 20:00 KST 완료 — 지금은 불가, 옮기지 않음**: 체인의 출발점 `STOCK Ingest D1 US final` 은 07:20 ET(EST 21:20 KST)이고, KIS 미장 일봉 provider 가 정규장 마감 + 15시간(다음 날 07:00 ET) 전에 받은 행을 `DEGRADED` 로 쓴다(`python/stockbot_io/providers/us/kis_daily.py` 모듈 문서 "확정 전 = 잠정 봉" — 러너는 그 행을 세션 봉으로 안 읽음). 근거 = DAT-23(10-07): 18:00 ET 무렵 첫 판은 애프터마켓 누적이라 S+2 에 5,604 중 5,514 정정. DESK-1101 §3-2 의 "전 세션 일봉은 06:00 KST 에 확정"은 **EST 정규장 마감 시각**이지 KIS 일봉 확정 시각이 아니다 — 두 문장이 어긋난다. 20:00 KST(06:00 ET) 완료는 확정 판을 ≈04:00 ET 전에 받아야 하는데, 20:00 ET(애프터마켓 끝) ~ 07:00 ET 사이 KIS 값이 언제 확정되는지는 잰 적이 없다. 옮길 수 있는 것 없음(등급 채움 08:00 ET → AI 08:06 ET 는 이미 확정 판·스토리 뒤에 붙어 있음). 다음 한 걸음(제안, 미구현): 국장 (a) 와 같은 방식의 미장 확정 시각 측정 — 02:00·04:00 ET 에 KIS 미장 일봉을 옆 파일로 받아 07:20 ET 확정 판과 대조, 일치가 이어지면 provider 확정 경계(+15 h)와 체인을 함께 앞당김.
  - **미장 요일 결함(코디네이터 11-03 지적, ad84df0a4)**: `grade_inputs_us`(21:00 → EST 22:00 KST) · `ai_select_us`(22:06 KST)가 `$TueSat` — 그 KST 시각은 **같은 날짜의** 07:00–08:06 ET 라 화–토 ET 아침에 돌았다: 월요일 세션은 등급 채움·AI 없음(`STOCK AI select US` DaysOfWeek=124, 마지막 실행 11-01 22:31, 11-02 없음; `data/state/ai_selection` US 는 일요일 실행의 `US-2026-11-02.json` PARTIAL 뿐), 토요일 실행은 세션 없음. 고침: 둘 다 `$MonFri`, 시각 = `EtAt '08:00'` / `EtAt '08:06'`(등록 시점의 뉴욕 오프셋으로 KST 자리 — EST 22:00 / 22:06, EDT 21:00 / 21:06; 자정을 넘는 ET 시각이면 등록 거부), `us_task_clock.py` 두 닻을 `MON_FRI` 로(안 바꾸면 시계가 "not matched" 로 그 작업을 옮기지 않음), `G4InstallKeys` 에 `grade_inputs_us` 추가 → 설치 f 단계가 둘 다 다시 등록(UPDATE: 트리거만 바뀜, Disabled 는 그대로). 휴장일: `ai-select US`(`--session` 없음)가 뉴욕 날짜가 주말·NYSE 휴장이면 `AI_NOT_A_SESSION_DAY` 로 exit 0, 호출 0(`UsRuleCalendar::nyse`, 시험 `a_us_run_on_a_day_new_york_does_not_trade_calls_nothing` — 11-07 토 · 11-26 추수감사절 = 건너뜀, 11-09 · 11-27 반일 = 진행) · `grade_inputs US` 배치도 `US_NOT_A_SESSION_DAY` exit 0, 아무것도 안 부름(`us_market_holidays`, pytest 통과). 국장 AI(`ai_select_kr_am`)의 국장 평일 휴장은 손대지 않음(다음 세션 후보를 하루 먼저 검수 → 다음 날 같은 키 재사용).
  - 요일·시각 감사(`register-g4-tasks.ps1` 전 항목 + `us_task_clock.py` 닻; KST = ET + 14 EST / + 13 EDT, 아래 시각이 모두 KST 같은 날짜에 떨어져 KST 요일 = ET 요일):

    | 작업 | KST 요일·시각 | 섬기는 세션·자료(ET/KST 날짜) | 맞음? | 바꿈 |
    |---|---|---|---|---|
    | grade_inputs_us | 화–토 22:00(EST) | 그날 ET 아침 08:00 → 화–토 ET 세션(월 없음, 토 세션 없음) | ✗ | 월–금 `EtAt 08:00` |
    | ai_select_us | 화–토 22:06 | 같음, 08:06 ET | ✗ | 월–금 `EtAt 08:06` |
    | ACC inputs US · D1 US final · screen_inputs · setup_facts · core_screen US(닻) | 화–토 20:30 · 21:20 · 21:45–21:55 | 전 ET 세션(월–금)의 확정 판과 그 연쇄 — 토요일 판이 월요일을 섬김(주말 사이 새 자료 없음) | ○ | 없음 |
    | company_analysis US(닻) | 매일 22:40 · 02:30 · 06:40 | ET 08:40 · 12:30 · 16:40, 세션 기준 | ○ | 없음 |
    | completeness US(닻) | 월–금 23:00 | 09:00 ET 개장 전, 그날 세션 | ○ | 없음 |
    | us_filings | 화–토 16:00 | 02:00/03:00 ET — 전 ET 날(월–금) 제출분 | ○ | 없음 |
    | us_treasury | 화–토 07:20 | 전 ET 날(월–금) 17:20/18:20 ET 게시 곡선 | ○ | 없음 |
    | sec_filings_us | 화–토 10:00 | 전 ET 날(월–금) 20:00/21:00 ET | ○ | 없음 |
    | statements_us · ownership_us · business_reports_us · us_macro · us_official | 매일 06:45 · 07:30 · 08:30 · 07:25 · 06:40 | 게시 기준(세션 무관), 주말엔 새 것 없음 | ○ | 없음 |
    | mover_capture_us · ai_measure_us | 매일 08:10 · 08:20 | 지난 정산 세션들 측정 — 마지막 세션은 07:00–07:15 KST 잠정 판(`DEGRADED` — `load_tape`·`stock_lake::d1_session` 모두 품질을 보지 않음)을 읽고 다음 날 실행이 통째 교체 | △ | 없음(측정 전용; 21:40 KST 확정 판 뒤로 옮길지는 리드 판단) |
    | us_13f · us_ftd | 일 12:00 · 14:30 | SEC 게시 주기 | ○ | 없음 |
    | finnhub | 매일 07:00(마감 08:25 KST) | 국장 세션 전 | ○ | 없음 |
    | open_gap_forecast | 월–금 07:40 | 그날 국장, 미장 전 ET 날 마감(월요일 = 금요일) | ○ | 없음 |
    | m1_kr_recheck · grade_inputs_kr · ai_select_kr_am | 월–금 09:35 · 07:40 · 08:33 | 그날 국장 세션 | ○ | 없음 |
    | credit_balance · kr_index_membership · kis_etf_holdings · kr_sector_indexes · kr_daily_match · statements_kr | 월–금 17:40 · 18:30 · 18:40 · 18:45 · 18:50 · 20:20 | 그날 국장 세션 뒤 | ○ | 없음 |
    | statements_kr_weekend | 토·일 20:20 | DART 몫(세션 무관) | ○ | 없음 |
    | ownership_kr · kis_consensus · business_reports_kr · mover_capture_kr · ai_measure_kr · kr_filings · ir_notices | 매일 18:20 · 18:10 · 19:00 · 19:10 · 19:20 · 19:55 · 08:00/19:00 | 게시·측정 기준(주말 실행은 새 것 없음) | ○ | 없음 |
    | report_worker | 상주 | — | ○ | 없음 |
    | ChangeTask 7개(analysis_scores · owner_requests · us_av_est · sem_calendar · us_daily_standing · dart_annual_backfill · dart_ds005) | 트리거는 이 스크립트가 안 바꿈(인수만) | — | 판정 밖 | 없음 |

- [ ] **P1-7 캐시·무효화** — Traces: §4-7. 키 (시장, 종목, 셋업 id, 시나리오 판본). 다시 부름 = 새 셋업·무효화(정민님 지시, 이 둘만 기본). 중대 공시·실적 때 다시 부르기는 💡 제안 — **기본 끔**, 정민님이 켜라고 할 때만 설정으로 켠다. 데스크는 저장본 + 분석 일시. 수락: 같은 키 두 번째 배치에서 호출 0(usage 행 수 시험).
  #### 세부 (11-03, `wk/ovh-s` afea150a2)
  - 이미 있던 것(코드 확인): `store::reusable` = 같은 (시장, 종목, 셋업, 시나리오 id) + 같은 모델·프롬프트 판본의 가장 새 검수 → 호출 없이 재사용(`review_one`), 11-02 추가 = 시장 판독 국면이 바뀌면 다시 검수(`same_regime`). "시나리오 판본" = **시나리오 id**: 무효화되면 후속 시나리오가 새 id 를 받고, 같은 시나리오의 revision(강화·약화·다음 지지)은 같은 키(정민님 "무효화되지 않는 이상 ai해석 계속 남아도 됨") — revision 을 키에 넣으면 날마다 다시 부르게 된다.
  - 수락 시험 `a_second_batch_of_the_same_key_makes_no_call`(가짜 Messages API, 같은 store·usage 파일, 배치마다 새 Ctx): 첫 배치 = 호출 1·usage 행 1 → 둘째 배치 같은 키(revision 2 포함) = `Reused`(첫 배치 검수 id·run id), usage 행 1 그대로·API 요청 1 그대로·묶음 생성도 0 → 새 시나리오 id · 새 셋업 = 다시 검수(행 3). 이를 위해 `review_one` 이 묶음 생성 함수를 받게 함(배치 = `facts::candidate`, 동작 같음). 맥 `--lib report::select` 40 통과 · clippy 깨끗.
  - 공시 재검수 설정 `reuse.rerun_on_material_disclosure`: 설정에 있고 기본 `false`(시험이 고정) — **배선은 없다**(어느 경로도 읽지 않음). 켜면 조용히 무시되지 않게 배치가 `AI_REUSE_DISCLOSURE_RERUN_NOT_WIRED` 를 남기고 키 규칙대로 감. 실제 배선(공시 시각 > 검수 시각이면 다시)은 정민님이 켤 때.
  - 데스크 "저장본 + 분석 일시"는 화면 작업(P2-3) 몫 — 이 작업에서 손대지 않음.
- [x] **P1-8 비용 상한·표시** — Traces: 결정 4. `config/company_report.v1.json` 예산에 일 상한 $10(국장+미장) 추가, 월 $200 유지, 상한 도달 → `AI_BUDGET_EXHAUSTED` → fallback. 시스템 › 상태에 일·월 사용액. 수락: 상한 시험. — **수락 11-02**: 상한 시험(ai_spend) 통과 + 실가동 11-01 US 65 `AI_BUDGET_EXHAUSTED` → 규칙 진입 확인.
  #### 세부·진행 (11-01, 합침 be5a4c63d)
  - 한도 판정 = `select::budget_check`(하루 = 선정 호출 `aisel-…` 의 KST 일 합계 + 진행 중 예약 + 이번 호출 예상, 월 = 모든 호출 + 최악값) + 시험. 일 사용액 조회는 `queue::spent_selection_on_day` 하나로 배치와 데스크가 같이 씀. 데스크 `GET /api/v1/ai/spend` → `ui.ai_spend.v1`(시장별 마지막 실행·3시간 넘은 실행 = stalled), 시스템 › 상태 `AiSpendLine`(5분마다). 맥: stock-host 5 · vitest 1,347 · svelte-check 0. 남은 것: 폰에서 `AiSpendLine` 이 PhoneHead 문법 밖 낱줄.
- [x] **P1-9 측정** — Traces: §4-9. 날마다 AI FINAL vs WATCH·REJECT(S/A) 3·5·10세션 초과수익·손절률·MFE, AI 시나리오 vs 원래 시나리오 반사실. 수락: 표 생성 시험 + 데스크 수익 탭 연결(P2-6). — **수락 11-02**: 표 생성 시험 통과, 수익 탭 `AiGateOutcome` 연결(P2-6), 예약 ai_measure KR·US 등록(g4 tasks ok).
  #### 세부·진행 (11-01, 합침 be5a4c63d)
  - 생산자 `stock-analysis ai-measure --market KR|US --data-root <repo>\data [--mode commit]`(기본 dry-run) → lake `analysis/ai_selection_outcome/market=<M>`(`ai_selection_outcome.v1`, 통째 교체, 같으면 새 세대 없음, HEAD 행 + 판정×기간×변형 행, 규칙판 `ai-measure.2026-11-01.1`). 입력 읽기만: 판정 파일 · `ai_selection.sqlite` 의 `adjust_check` 전/후 · D1(`tag_edge::load_tape`, `pit_available_at_ns ≤ as-of`).
  - 규약: 세션 정규 시가 시점에 유효한 판정만(PM 강등 반영), 시가 전 빠진 행 = 규칙대로(원인별 수), 시가 뒤 판정 = 제외하고 셈 · 기간 3·5·10세션(판정 세션 포함) · OPEN = S 시가 → 끝 세션 종가, 지수(KOSPI·SPY) 초과수익, MFE/MAE, **비용 전**(측정용 왕복 비용 `cost_pct` 옆에) · SCENARIO_BEFORE/AFTER = 시나리오 좌표 체결 모의(지정가/돌파, 갭 통과 = 진입 안 함, 같은 봉 손절·목표 = AMBIGUOUS 손절로), R = E−H, AFTER 는 조정이 바뀌고 검증 통과일 때만 · 상태 COMPLETE/PENDING/NO_SESSION/BAR_MISSING/PRICE_BREAK/NO_REVIEW/NO_SCENARIO(0 둔갑 없음) · n < 30 또는 5세션 미만 = SMALL, n 은 창이 겹치므로 독립 표본은 sessions·symbols.
  - 데스크 `GET /api/v1/ai/measure` → `ui.ai_measure.v1`, 수익 탭 `AiGateOutcome`(P2-6 새 수익 페이지에 붙임). 예약 `ai_measure_kr` 19:20 · `ai_measure_us` 08:20 — 설치 f 단계가 등록(`$G4InstallKeys`, 래퍼 `ai-measure.cmd` 복사). 맥: 분석 9+3 · 골든 13 · stock-host 46 · clippy 깨끗.
  - 남은 것: 실데이터 첫 dry-run(모든 D1 달 파티션에 `turnover` 칼럼 필요 — 없으면 시장 전체 실패) · 2단계(AI 조정 적용) 판정의 사전등록 기준 미정(§4-9) · X 종가 청산은 측정에서 재현 안 함.
  - 11-03(`wk/ovh-s` feba0418b): 실가동은 이미 돌았다 — `ai-measure-KR.log` 11-02 19:20 `files=1 verdicts=35 … generation 1 written`, `ai-measure-US.log` 11-03 08:20 `verdicts=40 … generation 2 written`(둘 다 exit 0). `turnover` 열은 `bars.v1`·`bars.v2` 계약 모두에 있고 lake 읽기가 계약과 다른 열 배치의 파일을 **격리**하므로, "열 없음"은 실제로는 그 달의 격리(검증 실패) → `load_tape` 이 시장 전체를 실패시키는 모양이다. 고침 = `load_tape_with(…, MonthFailure::Report)`(ai-measure 만): 격리·읽기 실패·커밋 없는 달은 `Tape::d1_months_short`(`YYYY-MM` → `QUARANTINED`/`UNREADABLE`/`NO_GENERATION: 사유`)로 빼고 나머지 달로 측정, 그 달을 지나는 창은 `BAR_MISSING`(빠진 세션을 건너뛰어 창을 늘이지 않음 — `Tape::spans_short_month`), HEAD 행 `d1_months_short`(없으면 칸 없음 — 기존 행 바이트 그대로), 로그 `d1 month … read short`. tag-edge 는 `Refuse` 그대로(한 달이 빠지면 모든 edge 가 치우침). 시험 `a_month_that_does_not_read_is_named_not_the_market_refused`(10월 파일 손상 → 이름·11월 측정 COMPLETE·HEAD 왕복·tag-edge 는 거부) · 맥 `--test ai_measure` 4 · `--lib ai_measure` 9 · `--test tag_edge_parity` 5 통과.
- [ ] **P1-10 설치 전 실제 규모 시험** — 10-20 지시. shadow_replay 1회 + AI 배치 실제 규모 1회(실제 API, 비용 기록). 수락: 마감 시각 안 완료, 메모리 기록. 그다음 설치.
  #### 세부·진행 (11-01)
  - **정민님 11-01 13:3x 승인: 설치 중 재부팅** — 순서 b·c(감시 끄고 스택 내림) → 재부팅 → a, d..l(10-29 와 같은 순서). 근거 = P3-6 측정: 커널 nonpaged 2.94 GB(부팅 직후 1.39 GB), 누수는 프로세스 생성 1회당 ~1 KB(대부분 에이전트 셸·git, 초당 22–26회) — 재부팅만 돌려놓음. 설치 시각을 다른 세션(claude-4d 등)에 미리 알린다.
  - 정민님 11-01: 맥은 빌드·시험만, 이 PC 작업자 수는 줄임(끝난 것부터 정리, 새로 띄우지 않음) · 이 세션의 rust-analyzer 플러그인 끔(`~/.claude/settings.json` `rust-analyzer-lsp` false — 작업자가 .rs 를 읽을 때마다 다시 떠 5 GB).

## P2 — 데스크 화면 (시안 → 선택 → 구현)

- [x] **P2-0 레퍼런스** — 페이지마다 같은 상황 레퍼런스 2–4곳 캡처 표(`.design/refs/`). 캡처 도구는 P0-0. — **수락 11-02**: `.design/refs/` 레퍼런스 캡처(시안 선택 P2-1 의 근거, 정민님 abbabb 선택 끝).
- [x] **P2-1 시안** — 후보(목록·팝업) → 종목분석(AI 인사이트) → 오늘 → 포트폴리오 → 수익, PC 1707×950 + 폰 390×844, 2–3안씩 아티팩트 → 정민님 선택 기록(`design-feedback.md`). **선택 전 해당 페이지 코드 수정 없음**(백엔드는 계속).
  #### 세부·진행 (11-01)
  - 후보 = A + 한 줄 탭(P2-2 기록), 종목분석 AI 인사이트 = A(근거 꼬리표 다듬기). 오늘·포트폴리오·수익 시안 https://claude.ai/artifact/HWpkBWnR8Xc87xQeEwGpmZ · 파생·전략·캘린더 상세 시안 https://claude.ai/artifact/5k9PhSzxBygbjLpa4YKAkK (PC 1707 + 폰 390, 11-01 저장본 숫자).
  - **정민님 선택 11-01 13:15 "abbabb"**: 오늘 A(판독 먼저) · 포트폴리오 B(목록 + 선택 종목 상세) · 수익 B(매매 일지형) · 파생 A(숫자 여섯 + 미결제 전폭) · 전략 B(목록 + 규칙 요약) · 캘린더 상세 B(목록 옆 상세). 디자인 원장 `design-feedback.md` §3 11-01 줄. 구현 = P2-4(오늘) · P2-5(파생·캘린더) · P2-6(포트폴리오·수익·전략), 작업자 브랜치 `wk/desk1101-{today,deriv,pf,pnl,strat}`.
  - 시안 만들며 찾은 것: 캘린더 NFP 이력에 NFP 가 아닌 행 — BLS 10:00 ET 발표(제목에 'employment situation' 이 든 다른 보도자료, 2025-03-20·2026-04-28)가 NFP 로 분류돼 그때의 NFP 값이 붙음 · 옛 FairEconomy 2026-09-02 08:15 ET(ADP) 행이 NFP 발표로 보임. 고침 = 브랜치 `wk/desk1101-nfp`(Python 분류 정확 일치 + 퇴역 원천 일정 행 제외, 저장 행은 고치지 않음).
  - 진행: 후보 화면 시안 선택 완료(A + 탭). 다음 시안 = 종목분석(AI 인사이트) → 오늘 → 포트폴리오 → 수익.
- [x] **P2-2 자동매매 › 후보**(셋업 개명) — DESK-1101 §5-4. 기본 열 종목·AI 최종 등급·셋업·상태·진입가·현재가, 팝업(시나리오 AI 전/후·근거·점수 카드·AI 해석·세 등급·[관심에 담기]), 묶음·페이지, 진행 단계 맨 위, 섹터-보유 제거(→ 포트폴리오). — **수락 11-02**: 구현·합침, 실데이터 4폭 캡처 통과(넘침·응답 없음·원코드 0), 규칙 진입 탭·시나리오 손절폭 줄(ca5249d6b).
  - **시안 선택(11-01)**: A(표 + 오른쪽 상세 패널) + 정민님 지적 "최종후보/관찰/제외 한 행에서 선택할 수 있게 해서 누르면 보이게" → 묶음은 한 줄 탭(최종 후보 · 관심 · 제외 · 관찰)으로 하나씩, 세로로 쌓지 않음. 폰 = 같은 탭 + 아래에서 올라오는 시트. 시안 https://claude.ai/artifact/F1soxNH2a8mUNZRmjmQZ86 (v2, 사본 `.design/audit-20261101/candidates-mock-v2.html`). 디자인 원장 기록(`database/domains/create/web/design-feedback.md` §3 2026-11-01).
  #### 세부·진행 (11-01, 합침 89a620490)
  - 서버 `ui.ai_selection.v1`(`surface_http/runtime/ai_selection.rs`, 읽기 전용, 선정 DB 를 만들지 않음): 목록 `GET /api/v1/ai/selection?market=&session=` — 머리(세션·실행 상태 COMPLETE/PARTIAL/RUNNING/NONE·멈춘 실행 3시간·마감·시장 판독 국면·요지와 근거), 묶음 수, 행(종목·셋업·카드 등급·종목 등급과 출처·묶음 FINAL/WATCH/REJECT/OBSERVE·AI 판정·관찰 사유·러너 상태·관문·진입가·현재가·진입까지 bp), 반복 사유는 `reason_dict` 로 한 번(90행 106 KB). 상세 `…/selection/detail` — 문장마다 인용 사실(이름·값·출처·시점, id 없음)·PM 줄·강등·읽지 못한 입력·시나리오 전/후(`adjust_check` 그대로)·종목 등급 근거·카드 항목 한국어 이름(`facts::MEASURE_NAMES`, 표 항목 전부 이름 있음 시험). 묶음은 러너의 `admission()` 으로(PM 강등 포함). 기본 세션 = 일괄 처리와 같은 `session_floor`(52541e895).
  - 화면(`/auto/candidates`, 옛 `/auto/setups`·`/discover` 등은 여기로): 위 한 줄(오늘 최종 후보 N · AI 분석 HH:MM · 시장 판독 요지) · 한 줄 탭 4개(수 포함) · 표(종목·AI 최종 등급·셋업·상태·진입가·현재가, 20행 쪽) · PC 오른쪽 상세 / 폰 아래 시트 · 상세 탭 AI 해석('근거 n')·시나리오(가격 축 하나, 검증 실패 = '적용 안 됨'+규칙)·근거(카드 항목·종목 등급 빈 항목·관문 문구·후보 기록 서랍) · [관심에 담기] = 기존 `INTEREST_ADD` · 진행 단계 맨 위 · 섹터-보유 → 포트폴리오. 대체된 `SetupsTab`·`setupsFlow`·`setupScreen`·`auto/ScenarioBoard` 삭제. 맥: 서버 9·선정 17·server 13 · vitest 1,334 · svelte-check 0.
  - 빠진 것(§5-10 '빠지는 구획 없음' 위반 — 다음 손질에서 관찰 탭으로): 검색식만 걸린 행(셋업만), 후보 행이 없는 감시 목록 행, 서버 거르개 넷, 막힌 이유·X·H 열(관문·레벨은 상세로 옮김 — 의도). 안 쓰게 된 `'setups'` 요청 종류·`data/setups.ts` 파서는 P2-7 에서 삭제. 실화면 캡처는 설치 뒤.
- [x] **P2-3 종목 › 종목분석** — §5-8. 탭 순서, AI 인사이트(진행 단계·흐르는 글·저장본 일시·[다시 분석]), 분석 리포트/AI 인사이트 경계, 방법론 문구 → 근거 접힘, 사업 부문 차트(+ P2-3a 부문 표 LLM 추출 `EXTRACT` + 합계 = 총매출 검사기), 표↔차트 짝, E3·E4·E5 제거. — **수락 11-02**: 구현·합침(AI 인사이트 598cab3cd), 시험 통과, 화면 검수 문구 정리.
  #### 세부·진행 (11-01, AI 부분 합침 598cab3cd)
  - AI 인사이트(시안 A)가 진입 조언을 대체: 어떤 종목이든 사실 묶음(후보면 거래 블록 포함), 스키마·검사기·정리, 같은 키 재사용(후보 = 시장·종목·셋업·시나리오 + 모델·`insight_revision`, 비후보 = `facts_hash` — 항목 날짜 포함이라 적어도 하루 단위로 바뀜), 저장 = `report_requests.sqlite` `insights`·`insight_asks`(옛 `entry_opinions` 는 남기되 아무도 안 읽음), `GET|POST /api/v1/instrument/insight`(`ui.ai_insight.v1`, 옛 opinion 경로 삭제). 화면: 판정 한 단어+확신도·요지 → 단타·스윙·중장기 표 → 시나리오 경로(레벨·사유·손익비·손절 폭·규칙 검사) · 옆에 반대 논거·일정·진입 전 확인·봇이 보는 것 · 폰 쌓기 · 문장마다 '근거 n' 접힘(id·모델명·영문 코드 없음). 탭 순서 §5-8. 사유 코드 `REPORT_CHECK_FAILED`·`REPORT_SCOPE_REFUSED`. 맥: 서버 72 · 작성기 시험 · 레지스트리 · vitest 1,342 · svelte-check 0.
  - [다시 분석] = 저장본이 지금 유효하거나 모를 때 새 호출, 무효화됐으면 같은 키 캐시가 답할 수 있음("무효화되지 않는 이상"). 비후보 인사이트는 나이로 낡지 않음 — 나이 규칙은 정민님 결정 사항. 흐르는 글 대신 단계·사실 수·경과 시간(구조화 출력은 JSON 이라 흘리면 코드가 보임). 남은 것: 실제 첫 호출 비용 미측정 · P2-3 나머지(분석 리포트 경계 문구·사업 부문 차트·EXTRACT·방법론 문구 제거).
  - **시안 선택(11-01)**: A(결론 한 줄 + 단타·스윙·중장기 비교표 + 시나리오 경로 + 반대 논거·진입 전 확인). 정민님 "멘트만 프롬프트 다듬으면 … 근거 같은 거" → 화면에 근거 id(F3…)를 쓰지 않고 '근거 n' 을 누르면 그 문장이 쓴 사실(이름·값·출처·시점) 목록, 문장 안에는 결정적 수치를 말로. 시안 https://claude.ai/artifact/WgjNDVmgJBzsPfs2vzrrmn
- [x] **P2-4 브리핑 › 오늘** — §5-2. 지수 타일 + 작은 차트, AI 시장 판독 + 방향 근거 격자(§4-2 지표, 원천 확인 지표는 확인 뒤), 수급 누적 꺾은선(시장 이름 강조), 전폭 시장 지도(섹터 강도·업종지수 합침), 오늘 후보(종목당 한 줄)·장중 급변 재배치. — **수락 11-02**: 시안 A 구현(da1480357), 실데이터 4폭 캡처 통과, 야간선물 장중 숨김.
  - **시안 선택(11-01)**: A '판독 먼저'(`desk-mocks.tpl.html` `todayA` · `todayPhone`). 브랜치 `wk/desk1101-today`.
  #### 세부 (11-01, 코드 읽은 뒤)
  - 서버 `ui.index_strip.v1`(`surface_http/models.rs` `index_strip` · `Item`): 항목마다 `spark`(최근 완료 세션 종가 `[{date, close}]`, 20점) + `spark_basis` + 없으면 `spark: null` + `spark_blank_reason`. 원천 — 코스피·코스닥 = 지수 이력 캐시 bars(`rules::index_close` 와 같은 파일 · 같은 null 봉 거르기, `rules::index_closes`), 원/달러 · VIX = lake 일봉(`LakeFeatures::macro_points` — 이미 `MACRO_SERIES` 21점), SPY · QQQ · DIA = lake 정본 D1(지도가 읽는 `AtlasIndex.tree.series["US"]` + `usable_closes`, 직전 틱 색인 — 11-01 실측: SPY · QQQ 731행, DIA 0행 → 사유), 야간선물 · perp · 야간 공탐 = 일별 이력 원천 없음(사유). 마지막 점은 늘 완료 종가 — 항목 값(`value`)이 장중 값이면 `spark_basis` 와 상태가 그 차이를 말한다. 시험: `surface_read_models` 골든 `index_strip_now_a/b`(이 시험 이름으로만 재생성) · `surface_market_context`(VIX · 원/달러 점) · 지수 이력 점 단위 시험 · 화면 파서(`contracts.ts` `parseIndexItem`).
  - 서버 `ui.ai_selection.v1` 머리 `market_read`(`runtime/ai_selection.rs` `market_read_json`): 저장된 답(`ai_market_read.v1`)의 `direction` · `sentiment` · `risk_perception` · `flows` · `volatility_expectation`(문장마다 인용 사실) · `favored_setups` · `disfavored_setups`(셋업 코드 · 이름 `facts::setup_name` · 문장)를 더 싣는다(같은 저장본 읽기만). 시험: 같은 파일 `market_read_row` · 화면 `aiSelection.test.ts` · 견본 `fixtures/aiSelection.ts`.
  - 화면(`ui/desk/src/lib/pages/brief/`): `TodayBoard` 띠 = ① 지수 타일 8(코스피 · 코스닥 · K200 야간선물 · 원/달러 · S&P500 · 나스닥100 · 다우 · VIX, 작은 차트 = 서버 `spark`) + 둘째 줄(시장 폭 · 장전 예상 · VKOSPI · K200 · 공탐 · 야간 심리 · perp — 옛 지수 띠의 나머지) → ② [AI 시장 판독(국면 · 요지 두 문장 · 다섯 항목 · 유리/불리 셋업, '근거 n' = 인용 사실) | 방향 근거 격자(값 · 1년 중 위치 · 판정) + K200 풋/콜 한 줄 → 파생 탭 · 야간·외부] → ③ 수급 누적 꺾은선(코스피 | 코스닥, 외국인 · 기관 · 개인, 그 아래 하루 막대 · 서버 해석 · 강도 한 줄) → ④ [시장 지도 9 | 업종 강도 3] → ⑤ [오늘 후보(머리 = 러너 깔때기 한 줄, 행 = AI 선정 행 · 없으면 러너 후보 목록) · 새 후보 · 관심 | 장중 급변] → ⑥ 공시 | 뉴스 | 핵심 이벤트 · 달력. 판독이 없으면 그 자리에 시장 방향 판정(`ui.market_direction.v1` 게이지 · 문장) + 서버 사유. 폰 = 같은 순서, 구획마다 `Zone` `body(brief)` 요약 + 시트.
  - 대체로 지우는 것(같은 커밋): `zones/TempZone`(→ 지수 타일) · `zones/SummaryZone` + 그것만 쓰던 `sessionBrief.ts` · `BriefBasis`(→ AI 판독, 다른 importer 확인 뒤) · `zones/OptionsZone`(→ 근거 격자의 풋/콜 한 줄 + 파생 탭; `K200OptionsBlock` 은 매크로 · 파생이 쓰므로 둔다) · `zones/FocusZone` · `zones/AutoZone`(→ 오늘 후보). `InterestDrawer`(셸 오버레이, 알림 서랍이 씀)는 범위 밖.
  #### 세부·진행 (11-01, 브랜치 `wk/desk1101-today`)
  - 서버: `index_strip(ctx, lake, us_d1)` — 항목마다 `spark{points[{date,value,kind CLOSE|LIVE}], source}`(20세션, 지금 값은 LIVE 상태이고 마지막 종가보다 늦을 때만 한 점, STALE 은 점 아님) 또는 `null` + `spark_blank_reason`. 원천 = `rules::index_closes`(지수 이력 · `index_close` 와 같은 봉 거르기) · `macro_points`(VIX · 원/달러) · 직전 틱 `AtlasIndex.tree.series["US"]`(SPY · QQQ · DIA — 11-01 실측 DIA 는 lake 일봉 0행 → 사유). `ui.ai_selection.v1` `market_read` += `direction` · `sentiment` · `risk_perception` · `flows` · `volatility_expectation` · `favored_setups` · `disfavored_setups`(이름 없는 코드 = null + 사유).
  - 화면: `TilesZone`(8칸 + `TileSpark` + 둘째 줄) · `ReadZone`(국면 · 요지 · 다섯 항목 · 셋업 칩, 없으면 `DirectionVerdict`) · `DirectionZone`(근거 격자 + 풋/콜 한 줄 + 서버 옵션 해석 한 줄 → `DERIV_TAB` `/brief/deriv`) · `FlowZone`(`FlowChart` 누적선 + 하루 막대 + 서버 해석, 강도 표 유지) · `CandZone`(후보 장부 행 그대로 — P1-2 합친 뒤 `stage=CANDIDATE..ORDER` 답의 행 · `briefRows` 순서 · `ledgerCells` 칸 + AI 최종 등급, 머리 줄 = 장부 `counts.stages`(러너 레인 레코드 수 대신 — §5-11) · 오늘 체결 · 켜진 제어, 보유 수는 뺌; 옛 `FocusZone` · `AutoZone` 지움) · 관심 PC 두 줄. 장부 답(단계 거름, 머리에 시장 판독)은 `TodayBoard` 가 1분마다 한 번 받아 판독 · 오늘 후보가 같이 씀. 계산 = `today.ts`(타일 순서 · 차트 좌표 · 누적 — 빈 날 이후 잇지 않음).
  - 맥(desk1101-today-v3, P1-2 합친 뒤 bbb091b44): 골든 `index_strip_now_a/b` 재생성(그 시험 이름으로만 — 더하기만 +167줄) · surface_read_models 22 · surface_market_context 13 · surface_http 13 · surface_desk_projection 5(+1 무시) · no_vague_blank 2 · lib ai_selection·index_close 15 통과 · clippy 제 파일 0(같은 파일 `ai_selection.rs:716` `code: *code` explicit_auto_deref 는 3a001e500c 장부 코드) · rustfmt 0 · vitest 전체 161파일 1,373 · svelte-check 0 오류 0 경고.
  - 고친 것(맥에서 잡음): 첫 틱(지도가 lake 를 읽기 전) ↔ 다음 틱(읽었으나 미장 일봉 없음)에 SPY · QQQ · DIA 차트 사유가 달라 지수 띠가 다시 게시되던 것(surface_http 압축 시험의 같은 etag) → 미장 일봉이 하나도 없으면 사유 하나.
  - 남은 것: 지수 타일의 당일 분봉선(§5-2 ④ — 지금은 20세션 종가 + 장중 값 한 점), 파생 탭 주소(`/brief/deriv` 가정 — 파생 작업과 합칠 때 맞춤), PC 상단 바 테이프 요약화(셸), `InterestDrawer` 제거(셸), 수급 누적을 서버 답으로 옮길지(지금은 화면이 서버 하루 행을 이어 그림), 실화면 4폭 캡처(합친 뒤).
- [x] **P2-5 브리핑 탭** — §5-3. 파생 신설(옵션·선물·VKOSPI), 매크로에서 옵션 제거, 캘린더 상세(과거 꺾은선·이전/예상/실제·상회/하회 해석 — 💡 AI 사전 해석 캐시), 시장 지도·관계망(P0-1·2 뒤). — **수락 11-02**: 파생 A · 캘린더 상세 B 구현(c18ef02db), 실데이터 4폭 캡처 통과.

  #### 세부 (11-01, 브랜치 `wk/desk1101-deriv`, 시안 파생 A · 캘린더 상세 B)
  - 파생 서버(`ui.macro_panel.v1` `k200_options`): 월물마다 `expiry_date`(KRX 규칙 = 그 달 둘째 목요일, 휴장이면 앞 개장일 — `stock_data::event_windows` 에 `kr_option_expiry` 를 pub 으로 두고 기존 규칙 창도 그것을 씀)와 `sessions_to_expiry`(오늘(KST) 다음 개장일부터 최종거래일까지 개장일 수, `trading_days_between`), 달력 = 배포 설정의 KR 거래일 달력(`outlook::shadow` → `market_calendar(KR)`, honey 와 같은 길), 모르면 null + 사유. `K200Options::block` 에서(단위 시험의 `summarize` 는 그대로), `macro_panel::Inputs` 에 달력 한 칸. `ui.market_direction.v1` `options_read` 에 `put_call_oi_rank_word`(문장의 `rank_words` 그대로 — 화면이 순위 말을 짓지 않게).
  - 파생 화면(`/brief/deriv`, `pages/brief/DerivTab.svelte`): 숫자 여섯 = K200(`k200_options.underlying`·`session`) · 야간선물(`market_direction.night` `K200_NIGHT_FUTURE` 등락·크기) · VKOSPI(`markets[KR].evidence` `KR_VKOSPI` 값·1년 중 위치·구간·지연) · 풋/콜 미결제 전 월물(`options_read` 값·순위 말) · 근월물 만기(새 칸) · 근월 콜/풋 최대 미결제 행사가 → 해석(`options_read.sentence` + `reading.lines` 서버 문장, 근거 목록 없는 문장이라 '근거 n' 없음) → 근월물 행사가별 미결제 전폭(`front_oi` 전 행사가, 제목에 저장 범위·개수) → IV 기간구조(IV 있는 월물만) · IV 스마일 · 만기별 표(+풋/콜 거래량 열, 만기일) · 풋/콜 거래량 20점 · VKOSPI 20점 · 출처. 그림은 `K200OptionsBlock` 에 `layout='deriv'` 를 더해 재사용(오늘 `OptionsZone` 이 같은 블록을 계속 씀 — 오늘 작업자가 뺌). 폰 = `Phone*` 문법.
  - 매크로: `MacroPanel` 에서 `K200OptionsBlock` 두 곳과 변동성 구획의 VKOSPI · K200 풋/콜 칸을 뺌(파생이 정본), VIX 는 매크로.
  - 캘린더 서버(`ui.calendar_reading.v1`): `calendar_lists::calendar` 가 압축 전 행을 (시장, 코드)로 묶어 지표 행마다 읽기 항목에 `history`(같은 코드의 실제치 있는 발표 `{id, date, released_at, actual, previous}` 날짜순 · 이번 행 표시 · 직전 발표 실제치) 와 `versus`(이전 = 원천 이전값, 없으면 직전 발표 실제치 — 기준 이름과 함께, 이전 대비 = 서버 계산)를 싣는다. 모든 지표 행이 읽기 항목을 가진다(지금은 해석·사유가 있는 행만). Python 분류는 건드리지 않고 행을 그대로 묶음(NFP 오분류는 `wk/desk1101-nfp`).
  - 캘린더 화면: `EventModal` 의 일정 갈래 → `CalendarDetail.svelte`(이름(나라) · 실제 · 이전 · 예상(원천 없으면 사유) · 이전 대비 → 해석 문장(AI 요약 · 경제 읽기, 없으면 사유) → 지난 발표 막대(이번 발표 강조) → 옛 구획 전부: 무엇을 재나 · 모델 예측 · 결정론 해석 · 경제 읽기·고용 구성 · 발표 뒤 반응 · 실적 일정 · 출처). 캘린더 탭 = 목록 옆 상세(PC) · 아래 시트(폰), 오늘 화면의 일정 열기(MonthZone · EventsTopZone · CalendarDayPopover)는 같은 모달 → 같은 `CalendarDetail`.

  #### 세부·진행 (11-01, `wk/desk1101-deriv` — 81bb01e65 서버 · c9e2f3787 / 60db6da24 화면)
  - 서버: `k200_options.expiries[]` 에 `expiry_date` · `sessions_to_expiry`(+ 사유), `options_read.put_call_oi_rank_word`, `ui.calendar_reading.v1` 에 `versus`(이전 = 원천 이전값 `SOURCE_PREVIOUS`, 없으면 직전 발표 실제치 `PRIOR_RELEASE` · 이전 대비 = 서버 뺄셈) · `history`(지표 하나에 한 벌 — `Readings::get` 이 붙임, 잘리기 전 행에서 만듦). 모든 지표 행이 읽기 경로에 답한다(실적 행은 해석이 있을 때만, 그 밖 404).
  - 화면: `/brief/deriv`(`DerivTab` · `derivView.ts`), `K200OptionsBlock` `layout='deriv'`(막대 제목 = 서버 행사가 범위·개수, 기간구조 = IV 있는 월물만 + 제목에 n/N, 표 + 최종거래일 · 풋/콜 거래량, 해를 넘는 이름표 = "26.11"), `MacroPanel` 에서 옵션 구획 · VKOSPI · K200 풋/콜 칸 · KRX 출처 줄 뺌(VIX 남음). 캘린더 = `CalendarDetail`(목록 옆 · 폰 시트 · P-06 모달 공용, `calendarDetail.ts` 네 칸 · 막대 배치), `EventModal` 의 일정 갈래 삭제(같은 커밋). 용어집 `whatChanged.BELOW_CONSENSUS = 예상 하회`(서버 코드인데 사전에 없어 영문이 보이던 것).
  - §5-10: 매크로 `K200OptionsBlock`(사실 줄 → 파생 숫자 여섯 · 막대 · IV 기간구조 · 스마일 · 월물 표 · 출처) → 파생 · 매크로 변동성 VKOSPI 칸(값 · 전 점 대비 · 20점) · 요약 줄 VKOSPI → 파생 숫자 · 추이 줄 · K200 풋/콜 칸 → 파생 추이 줄 · 오늘 `OptionsZone`(해석 줄 · 풋/콜 20점 · 블록) → 파생에 같은 것(오늘 쪽 정리는 오늘 작업자) · P-06 일정 갈래(머리줄 · 무엇을 재나 · 예상/모델/발표 · 결정론 해석 · 경제 읽기 · 반응 표 · AI 해석 · 실적 일정 · 출처) → `CalendarDetail`.
  - 맥: stock-data `golden_event_windows` 21 · clippy 0, stock-host lib `options_chain` 14(새 1) · `calendar_lists` 7(새 1) · `market_direction` 11 · `macro_panel` 4 · `report::select` 18 · `no_vague_blank` 2, 제 파일 clippy 경고 0, rustfmt(제 파일) 통과, 화면 vitest(brief · data · atlas/flow · shell) 795 · svelte-check 0.
  - 남은 것: 실화면 4폭 캡처(합친 뒤 리드), 선물 베이시스 · 외국인 선물 누적(원천 확인 전 — 칸을 두지 않음), 캘린더 AI 사전 해석 캐시(💡, 발표 전 1회 — 백엔드 작업), NFP 이력의 오분류 행(04-28 · 09-02 등)은 `wk/desk1101-nfp` 가 Python 에서 고치면 같은 묶음이 그대로 맞아짐.
- [x] **P2-6 자동매매 › 포트폴리오 · 수익 · 전략** — §5-5–5-7. 포트폴리오 PC 전폭·맨 위 한 줄(총평가·현금·평가손익·오늘 실현·위험 예산·배분/위험 도넛), 현금 하나, 상관 제거, 합산·주문·체결 → 수익. 수익 PC 재설계 + 전략·셋업별 성과 + AI 관문 성과(P1-9). 전략 탭 신설(패키지·판본·상태·허용 등급·최근 성과). — **수락 11-02**: 포트폴리오 B · 수익 B · 전략 B 구현·합침, 실데이터 4폭 캡처 통과, 보유 손절까지 칸.
  #### 정민님 캡처 피드백 · 위임 결정 (11-01 16:0x, 리드 = 데스크 관점)
  - 정민님: "모바일 박스 깨는거 · pc 옵션 막대 이상한거 실제 수치 아니라 그런건가" · "국장 장중에는 야간 세션 선물지수 필요 없음" · "정할 거도 헤지펀드 입장에서 판단해서 정해서 넣어놔".
  - 결정·반영: [다시 분석] = 늘 새 호출(첫 요청만 캐시) · 비후보 인사이트 = 쓴 세션 동안만 유효(지나면 '지난 세션 기준') · 만기까지 거래일 = 개장일 15:30 전이면 오늘 포함(최종거래일 1 → 마감 뒤 0) · 관문이 막은 신호 = 단계 GATE_REFUSED('관문 막힘') · 전략 탭 로트 없는 옛 판 접기 · 국장 주간 세션(시가 동시호가~종가 동시호가)엔 K200 야간선물을 타일 · 테이프 · 파생 숫자에서 뺌 · 오늘 후보 머리 보유 수는 계속 뺌(10-25 브리핑 보유 없음) · 장중 새 후보 AI 재검수는 두지 않음(러너가 나타나는 즉시 판정해 효과 없음 — 러너가 AI 를 기다리는 설계가 먼저).
  - 화면 원인: 폰 '박스 깨짐' = `desk_shot` 이 고정 하단 막대를 전체 페이지 캡처 가운데에 찍은 것(90ec2ba05 고침). 옵션 막대 = 견본은 행사가 5개, 실제는 346개(732.5–1,595) → 그림 = 기초 ±20 % + 콜 · 풋 최대 미결제 행사가(실제 148개, 범위 밖 198개 = 미결제 40.7 % 를 제목에, 453c6185f).
  #### 세부 — 포트폴리오(시안 B, `wk/desk1101-pf`, 11-01 코드 읽은 뒤)
  - 서버 변경 없음: `ui.runtime_portfolio.v1`(`surface_http/runtime/portfolio.rs`)이 이미 `pnl`(total_eval · unrealized · **realized_today** — 수익 머리 · 체결 합계와 같은 `account_pnl::block`) · `capital`(free_cash · addbuy_reserved · working_buys · `check.orderable_cash`) · `risk_budget`(at_stop_risk · `reference.heat_warning_bp` 표시용 · by_position) · `allocation`(원가 share_bp)을 싣는다. 화면 파서(`data/runtime.ts` Capital)만 `check.orderable_cash` · 그 사유 · `plan_cash_vs_orderable` 을 더 읽는다.
  - 맨 위 띠 = 같은 답 `d` 한 번 읽은 값: 총평가 · 현금(증권사 주문가능현금 하나 — 러너 판단 현금과 다르면 그 차이를 아래 줄에) · 평가손익 · 오늘 실현 · 위험 예산(손절 시 위험 % · 금액, 막대 + 경고선 — 표시용, 넘어도 색 바꾸지 않음) · 배분 도넛(원가 share_bp). 예수금 · 오늘 매수/매도/수수료 · 보유 종목 수 · 자금 칸(capCells) · 조회 시각 · 잠정 · 러너 원천 → [계좌 상세](PC 앵커 팝오버 · 폰 시트, 계좌 주제 `broker_book`).
  - 아래 PC 7:5 = 보유 목록(종목 · 수량 · 평단 · 현재가 · 평가금액 · 평가손익 · 수익률 · 비중, 이름 아래 코드 · 전략 한국어 이름표, 체결 전 로트는 진입까지) | 고른 종목 상세(새 `HoldingDetail.svelte`): 가격 축 하나(익절 · 현재가 · 평단 · 진입 E · 남은 사다리 다리 · 무효 X · 손절 H — 위치는 `view.ts ladder()` 와 같은 최소·최대 비율, E→X→H 간격 = `stopLadder()`), 위험(손절 시 손실 · 동결 1R · 걸린 주문 포함 = `risk_budget.by_position` · R 배수 · 비중 · 베타 · 오늘 · 지수/섹터 대비), 보유 기록(상태 · ThesisView compact · 진입일 · 본 세션 · 보유 중 고점 · 손절 상향 · 다음 주문 · 출처), [포지션 창](HoldingModal — 차트 · 걸린 주문) · [종목 분석]. 고를 때 추가 요청 없음(holdings · 포트 위험 · 시나리오 보드 LOT · risk_budget 을 잇는다, `holdings.ts`).
  - 그 아래 = 섹터 · 보유(SectorSeats — 부모가 읽은 포트 위험 답을 받아 두 번 읽지 않음, 평가액 열 추가 · 포트 위험의 섹터 도넛은 같은 사실이라 합침) · 포트 위험(기준 지수 오늘 · 포트 베타 · 베타 조정 노출 · 빠진 종목) · 위험 예산 · 배분(RiskBudgetBar 전체 + 슬리브 표) → 모의투자(PaperTab: 대회 · 확인 필요 주문 · 대사).
  - §5-10 이동: 두 시장 합산 칩 · 주문 · 체결 기록(PaperTab 의 LedgerBook) → 수익(`wk/desk1101-pnl` 이 붙임, LedgerBook.svelte 남김) · 배포된 전략 패키지 → 전략(`wk/desk1101-strat`) · 보유끼리 상관(격자 · 평균 상관) 제거(정민님) · 표의 상태 · 오늘 · 지수/섹터 대비 · 베타 · 손절 · 다음 주문 칸 → 오른쪽 상세.
  - 폰: 총평가 큰 숫자 + 평가손익 줄 + 현금 · 위험 예산 · 오늘 실현 칸 → [계좌 상세] 시트 → 보유 한 행씩(앞 5 + 더 보기) → 행 → 아래 시트(같은 상세) → 섹터 · 포트 위험 · 위험 예산 · 모의투자.
  - 모션: 행을 고르면 오른쪽 상세만 바뀐다(opacity + 6px, 200ms ease-out, 모션 줄이기 = 투명도만).
  #### 세부·진행 — 포트폴리오(11-01, `wk/desk1101-pf` ac628e9cb · 4ade59b74)
  - 한 일: `PortfolioTab` 재작성(띠 · 목록 | 상세 · 아래 줄 · 폰), 새 `HoldingDetail.svelte`(가격 축 · 위험 · 보유 기록 — PC 패널 · 폰 시트 같은 부품) · `AccountDetail.svelte`(계좌 상세 — PC 앵커 팝오버 · 폰 시트) · `portfolioBand.ts`(띠 칸 · 위험 막대 · 배분 조각), `holdings.ts` = 전략 이름표 · 로트 행/보드 로트 보관 · `axisLevels`/`labelSlots`/`riskFacts`/`recordFacts`(옛 `holdingFacts` 대체 · 삭제), `PortfolioRisk` = 상관 격자 · 평균 상관 · 섹터 도넛 뺌, `SectorSeats` = 부모 답을 받음 + 도넛 · 평가액 열, `PaperTab` = LedgerBook 구획과 그 장부 요청 뺌(대회 | 확인 필요 · 대사 한 줄), `PortfolioHost` = SectorSeats 를 PortfolioTab 안으로. 데이터 파서 `Capital` 에 `orderable_cash` · 사유 · `plan_cash_vs_orderable`(서버 `capital.check`). 서버 · Rust 변경 없음.
  - 이름 가름(§5-11 같은 이름 다른 값): 띠의 위험 칸 = '손절 시 위험'(후보 머리의 '위험 예산 사용' = 동결 1R 합과 다른 값), 배분 범례의 원가 장부 현금 = '장부 현금'(띠 '현금' = 증권사 주문가능현금). 총평가 · 현금 · 평가손익은 띠 한 곳(계좌 상세에 다시 두지 않음).
  - 검증(맥): `vitest run src/lib/pages/auto src/lib/data` 75 파일 715 통과 · `svelte-check --fail-on-warnings` 0/0(ac628e9cb), 전체 `vitest run` 156 파일 1,345 통과 · svelte-check 0/0(4ade59b74), 마지막 손질(3a5397059 — 증권사 잔고가 지금 값이 아니면 띠의 총평가 · 현금을 흐리게 + 까닭 한 줄) 뒤 auto · data · noVagueBlank 76 파일 717 통과 · svelte-check 0/0. 새 시험 = `portfolioBand.test.ts` 5 · `holdings.test.ts` 상세 6 · `capital.test.ts` 대조 칸 1. Rust 를 바꾸지 않아 cargo 시험 · clippy · rustfmt 해당 없음.
  - 남은 것: 실화면 4폭 캡처(리드 합친 뒤) · 전략 패키지 구획은 전략 탭(`wk/desk1101-strat`)이 합쳐져야 다시 보임 · §5-10 의 자동매매 스위치 정본 → 포트폴리오 맨 위와 TOSS 성장 곡선 → 수익은 이 브랜치에서 하지 않음(MarketDesk · TossAccount 주인 몫) · 서버 `ui.portfolio_risk.v1` 은 상관을 계속 계산함(화면만 뺌 — 계약에서 지우려면 별도 태스크).
  #### 세부 — 수익(시안 B 매매 일지형, `wk/desk1101-pnl`, 11-01 코드 읽은 결과)
  - 서버 = `ui.runtime_pnl.v1`(`surface_http/runtime/pnl.rs`). 매도 실현은 로트 원장을 체결 하나씩 다시 세운 `execution::realized_by_fill`(종목 단위 합) — 로트별 몫이 없다. → `FillRealized` 에 로트별 몫(`lots[]`: 로트 id · 핀의 전략 · 판본 · 시나리오 · 연 체결 · 실현 · 원가 · 수수료 정정)을 더한다(원장 산수 그대로, pnl.rs 에서 수량으로 나누지 않음).
  - 매도 1건 = 한 로트가 한 매도 주문(`sell_order_key`, 증권사 부분 체결 합침)으로 한 세션에 판 것 — 기존 `realized_sells`(주문 수)와 같은 셈. 승 = 수수료·세금 뺀 실현 > 0, 패 < 0, 0 = 본전(건수에만). 손익비 = 평균 이익 ÷ |평균 손실|(손실 없으면 빈칸 + 사유). 낙폭 = 기간 시작 값부터 일별 마감 곡선의 최고점 대비 최저(값 없는 세션은 세고 메우지 않음). 기간 = `periods` 와 같은 다섯(오늘·이번 주·이번 달·올해·개설 이후)과 같은 시작일.
  - 셋업 = 그 로트를 연 세션까지의 러너 후보 일지(`candidate_day`, 지워지지 않음 — `prune_before` 는 관문 표·알림만) 행의 `setup`(키 = 종목 · `전략@판본`). 사람 로트(HUMAN_MANUAL)·연 체결 날짜 없음·후보 행 없음은 각각 사유 코드 + 건수(새 `DESK_PNL_*`).
  - 화면 = `PnlTab` 재작성: 계좌·기간 선택 → 숫자 여섯(승률 · 손익비 · 평균 이익 · 평균 손실 · 최대 낙폭 · 실현 합계) → 계좌 곡선 | 날마다 실현 달력 → 전략·셋업별 표 → 판매수익(`SalesProfit` 유지) → 두 시장 합산(포트폴리오 `combined` 읽기를 부품으로) → 주문·체결(`LedgerBook` 재사용). AI 최종 선정 성과 = P1-9 부품이 아직 없어 구획 생략(리드가 합칠 때). 폰 = `pnlPhone`.
  #### 세부·진행 — 수익(11-01, `wk/desk1101-pnl`)
  - 서버: `execution::FillRealized.lots[]`(`LotRealized` — 로트별 실현 · 원가 · 수수료 정정 몫과 핀; 재생 전후 로트 표시를 빼서, Σ = 매도 합) · `pnl.rs` `trade_stats`(기간 다섯마다 매도 수 · 승 · 패 · 본전 · 승률 · 평균 손익 · 평균 이익/손실 · 손익비 · 실현 · 수익률 · 최대 낙폭, `by_strategy` · `by_setup`, `trades[]`), 새 사유 9개(`DESK_PNL_SETUP_*` 4 · `DESK_PNL_STATS_NO_*` 3 · `DESK_PNL_DRAWDOWN_*` 2), 토스 = 매도 통계 `TOSS_REALIZED_NOT_PUBLISHED` · 낙폭 `FLOWS_MIXED`. 모듈 문서에 정의(매도 1건 단위 · 승/패 · 손익비 · 낙폭 · 셋업 귀속).
  - 화면: `PnlTab`(B 배치 + 폰) · `PnlCurve`(옛 PnlTab 곡선 + 선 긋기, reduced-motion = 바로) · `PnlCalendar` · `PnlGroups` · `CombinedNav`(포트폴리오 합산 읽기) · `PnlLedger`(같은 계좌 장부 → `LedgerBook`) · `pnlView.ts`. 파서 `runtimePnl.ts` 에 `trade_stats` · `account_id` · `days[].realized_blank_reason`.
  - 맥 검증(pnl2 · pnl3): pnl 단위 16(손으로 센 표본 — 승률 40.00 · 손익비 1.33 · 평균 이익 200/손실 −150 · 낙폭 1,100→880 = −220/−20.00 %, 기간 집계 = 기간 실현; 셋업 조회를 candidate_day 에 실제로 — 연 세션의 카드, 뒤 세션 카드는 쓰지 않음), surface_runtime_pnl 7(골든 3 재생성 — KR 매도 3건 540 · 9,952 · 5,953 = 16,445 = 기간 실현), stock-reasons 전부 · no_vague_blank · lib runtime/execution 167, vitest(auto · data · fixtures · 사유) 716 · svelte-check 0 · clippy 내 파일 0 · rustfmt 세 파일 0.
  - 남은 것: 포트폴리오 쪽에서 [두 시장 합산] 칩(`PortfolioTab`)과 주문·체결(`PaperTab` `LedgerBook`)을 빼는 것은 pf 작업자 몫(합칠 때 중복 제거). AI 최종 선정 성과 구획(P1-9 부품). 실화면 캡처(합친 뒤).
  #### 세부 — 전략(시안 B 목록 + 규칙 요약, 브랜치 `wk/desk1101-strat`, 11-01 코드 읽은 결과)
  - 서버 `ui.strategies.v1` = `GET /api/v1/runtime/strategies?market=KR|US`(`surface_http/runtime/strategies.rs`, 요청 때 읽음 · `runtime_read_with` · `RUNTIME_PAGE_READS`). 패키지 집합 = 러너가 쓰는 활성 세트를 읽기 전용 연결로 다시 검증해 읽는다 — `scenario::active_set` 은 `load_active_rows`(옛 판 없음)라 이 모듈이 `load_active_held_rows` 로 따로 읽는다(새 진입 판 `members` + 옛 판 `held` NO_NEW, 각자의 IR). 규칙 문장 = 그 판의 `NormalizedStrategyIr`(+ `policy_params::position_policy_params`)에서 — 찾는 자리(`DiscoveryRule::of(..).pairs()` 셋업·타이밍, 셋업 이름은 화면 용어집 `setup`·`setupTiming` 으로 그림 — 셋업 40여 개 이름표를 서버에 또 두지 않음), 진입(타이밍·사다리 정책·가속 정정), 손절(공장 V1/V2 · X 종가 이탈 버퍼 · H = X − 쿠션×ATR · 폭 상한), 익절·관리(PM·청산 정책), 허용(패키지 `stock_grades` · 배포 `runner.entry_grades` = `analysis::bot::entry_grades` 재사용 · AI 최종 후보 관문 = 러너 규칙 `plan.rs below_threshold → GATE_AI_NOT_FINAL`, 출처를 그렇게 적음). 코드 경로가 확인되지 않은 정책·가드·타이밍은 문장을 짓지 않고 사유(`UNJUDGEABLE`). 상태: 새 진입 = `members` ∧ `ACTIVE` ∧ 발견 규칙·시나리오 공장이 있음(`scenario_packages` 와 같은 조건), 사람 주문(`can_arm = "false"`)·옛 판은 관리만.
  - 보유 = 같은 시장의 `portfolio::portfolio_reading` 답의 `holdings[]` 를 `strategy`·`package_version` 으로 묶음(포트폴리오와 같은 함수 · 같은 숫자). 전략 행 = 그 전략 전 판의 로트, 옛 판 행 = 그 판의 로트. 평가손익 합 = 로트의 `pnl_row.unrealized`(증권사 종목 행) 합 — 종목 행이 그 전략 밖 로트에 실려 나눌 수 없으면 합을 비우고 사유. 전략 이름 = 서버 표(Rust 쪽 정본 없음 — 이 모듈에 둠, 화면은 서버 `name` 을 씀).
  - 이번 달 실현·승률은 넣지 않음(수익 작업자 `wk/desk1101-pnl` 이 수익 답에 전략별 통계 — 리드가 합친 뒤 연결).
  - 화면: 자동매매 탭 '전략'(`strategy`, 수익 다음, `/auto/strategy`) · `StrategyTab.svelte`(PC 왼쪽 목록 · 오른쪽 규칙 요약 + 이 전략 보유, 옛 판 목록 아래) · 폰 = 목록 → 아래 시트 상세 · `data/strategies.ts` 파서 + 견본. §5-10 `PortfolioTab` 전략 패키지 구획(`pkgBody`·`pf-p5`)은 포트폴리오 작업자 파일이라 고치지 않고 리드 몫으로 보고.
  #### 세부·진행 — 전략 (11-01, `wk/desk1101-strat`)
  - 한 일: 서버 `surface_http/runtime/strategies.rs`(+`rules.rs` 문장 · `tests.rs`) — `GET /api/v1/runtime/strategies?market=`, 응답 `market · revision · card_grades · strategies[](지금 판) · held[](옛 판) · outside[](세트 밖 로트) · lots_blank_reason`, 행 = `key · strategy_id · name · version · role(MEMBER/HELD) · status(NEW_ENTRY/MANAGE_ONLY) · status_text · status_note · entry_word · setups[{code,timing}] · rules[5] · lots · waiting · unrealized · holdings[]`. 문장은 코드 경로를 따라 씀(패키지 주석과 다른 곳): V2 공장은 플레이북이 진입을 정함(타이밍 무관 — 눌림 · 리테스트 · 반전 = 장전 E 지정가, 돌파 = 피벗 − 1 ATR 베이스 안 지정가 → 돌파 마감 뒤 피벗), V1(S07·S08)은 타이밍 커널, `accel_*` 정정은 호출처가 없어 말하지 않음, 주봉 1.5 ATR 상한은 PULL·BRK·RET 만(REV·MOM·V1 아님), MOM 손절은 3분봉 ATR, S07·S08 은 카드 없음 → 카드 등급 · AI 관문 없음, V2 분할 진입(2:1:1)은 MOM 빼고 전부. 수치는 코드 상수에서 읽음(`X_MIN_ROOM_ATR_PPM` · `STOP_MAX_WEEKLY_ATR_PPM` · `tp1::*_WINDOW_PPM` · `profile::SWING_*` · `T4_BAND_BP` · `chase_cap_bp` 등, `PRE_BREAKOUT_OFFSET_ATR_PPM` 은 `stock-strategy` lifecycle 재수출 한 줄 추가). 화면 `StrategyTab.svelte` · `StrategyDetail.svelte` · `strategy.ts`, 탭 줄(nav · router 주석 · AutoPage), 파서 `data/strategies.ts`, 견본 = 생산자 골든 `tests/fixtures/runtime/golden/strategies_kr.json`.
  - 검증(맥): `cargo test -p stock-host --lib runtime::strategies` 6 통과 · `--test no_vague_blank` 2 통과 · clippy(내 파일 경고 0) · rustfmt · vitest 157 파일 1,345 통과 · svelte-check 0/0(strat-2). 첫 맥 실행이 bp → % 환산 오류(0.5% 를 0.005% 로)를 잡아 고침.
  - 남은 것: 포트폴리오 `PortfolioTab` 의 전략 패키지 구획(PC `pf-p5` · 폰 '전략 패키지' 칸) 삭제는 포트폴리오 작업자 · 리드 합칠 때. 전략별 이번 달 실현 · 승률은 수익 작업자 답이 나온 뒤 연결. 실화면 캡처는 합친 뒤.
- [x] **P2-7 공통 정리** — §5-0. 작동 설명·방법론 문구 제거(텍스트 검사), 부품 하나씩(구획 머리·행·시트), 폰 구성 페이지 단위로 모음, 미장착 코드 삭제(`PlanBlock`·`ScatterChart`·`ScenarioRequestView`, `RuleOutlook` 은 fallback 문장 후보로 판정 뒤), UI.md 를 새 구조로 고침. — **수락 11-02**: 미장착 부품 삭제(71375f1b8), 화면 문구 정리 3회(c2634d1b1 외), 시험 통과.
  #### 세부·진행 (11-01)
  - 지운 것(71375f1b8): 그리는 곳 없는 `PlanBlock`(+ 그 시험) · `ScatterChart`(+ `ScatterPoint`) · `RuleOutlook` · `ScenarioRequestView`. 남김: `scenarioRequest` 데이터 모듈(관심 · 꿀종목이 씀) · `'setups'` 요청 종류(장부가 `/api/v1/setups` 를 읽고 차트 · 셋업 초점이 같은 이름을 씀 — 정리 범위를 따로 판정). 화면 문구: 수익 답의 개설 기록 사유가 파일 이름(`paper_account_openings.jsonl`)을 띄우던 것 → 계좌 이름으로(16234ef86). UI.md 새 구조 반영 남음.
- 수락(P2 전체): DESK-1101 §5-11 — 4폭 실렌더 가로 넘침 0, PC 빈 절반 0, 금지 문구 0, 같은 사실 두 정본 0, 상태 7종 캡처.

## P3 — 최적화 (측정 → 수정 → 재측정, P1·P2 와 나란히)

- [ ] **P3-1 유휴 낭비(O1·O2)** — 데스크 초당 108 MB 읽기·러너 CPU 98 %: 변경 표지가 바뀔 때만 틱·읽기. 수락: 장 닫힘 30분 측정 CPU 각 < 5 %, 데스크 읽기 < 1 MB/s.
  #### 세부·진행 (11-01, 합침 2e9b3ec15)
  - 측정(11-01 serve 로그 01:00Z 뒤 141 틱): 틱 p50 2,177 ms · p95 4,770 ms. 비용 = runtime·execution DB 전체 훑기 524 ms · 달력 러너 목록 723 ms · runtime auto/account 모델 ~460 ms · 후보·발견 ~230 ms · data_health 96 ms · publish 313 ms. 2분 5초 간격 GET: safety·후보·발견·data_health 23/23 재발행 — 차이는 시계 칸뿐(`age_sec`·브로커 `as_of`·heartbeat).
  - 고침(`surface_http/change_gate.rs`): runner 저장소 = WAL 프레임 머리로 커밋된 페이지를 보고 heartbeat·lease 만이면 지난 읽기 유지(그것만 재읽기), 그 밖·로그 리셋·체크포인트 = 전체(다음 틱 한 번 더), 설정·개장 원장·세션 날짜 바뀜과 최소 5분마다 전체. 공급 모델 = `FedKey`(관문 세대·export/마스터/오버레이 변경 표지·이름 색인·표식 원천 파일 표지·브로커 장부 요약·D1 재적재 수·원/달러)가 바뀔 때만. **두 시장 모두 CLOSED 일 때만**: 브로커 장부 파일의 시각 칸만 바뀐 재기록은 입력 변화로 안 봄(관측이 최대 30 s 늦어 보일 수 있음, 앞서지는 않음) + 30 s 상한 시계 — 리드 수락(장중엔 매 틱 그대로). data_health 의 junk 집계 = 러너 읽기 또는 60 s 까지 보관. publish = 지은 모델만. 1분 한 줄 `IMPORTER_GATE`(틱 p50/p95/max·유지/읽기 수와 사유).
  - 설치 뒤 확인: 데스크 CPU·초당 읽기·목록 p95·'응답 없음' 수 · 어느 저장소가 관문을 여는지(execd 가 매초 non-lease 표를 쓰면 Execution 경로가 매 틱) · lake HOT S1 은 표지에 없음(닫힘일 때 최대 30 s 늦음). 러너 자체 CPU(77 %·execd 68 %)는 이 고침 밖 — P3-4 측정: 50 ms 간격에 ~570 ms 틱이 연달아 돌아 벽시계 89.7 % 가 `runner_tick`(쓴 틱 11/65,876) → 러너 틱 보폭 조절이 다음 몫.
  #### 러너·execd 보폭 조절 (11-02, 합침 34f80d447)
  - 유휴 = 계좌가 거래하는 모든 시장이 달력상 CLOSED(국장 08–20 KST NXT 포함 밖 · 미장 04–20 ET 밖, 판정 없음 = 열림) ∧ READY·DEGRADED·RECOVERING·비펜스 ∧ 마지막 무거운 실행 뒤 도착 없음(PING/PONG 아닌 프레임·연결 변화·사람/제어 명령) ∧ 처리 중 없음(대기 주문·미확인 프레임·대조 요청, 러너는 lot 의 working 매도·결정된 청산·재발행 대기·지연 체결 사실). 유휴면 러너 틱·readiness sweep·execd venue 단계를 10 s 에 한 번(`local.rs` `IDLE_HEAVY_INTERVAL_NS`), 아니면 지금처럼 매 루프. host step·명령·transport·health 문서는 매 루프 그대로.
  - 10 s = 리드 결정: 1 s 는 틱 ~300 ms + sweep ~39 ms 로 코어 ~34 %(추산), 10 s 는 ~3.4 %. 걸리는 간격 중 가장 짧은 것 = TP lease 30 s · 데스크 stale 30 s(데스크 러너 생존 = 매 루프 health 문서 15 s, 영향 없음).
  - **한계**: 평일은 국장 08–20 KST 와 미장 04–20 ET(겨울 18:00–10:00 KST)가 24시간을 덮어 조절이 주말(토 10:00–월 08:00 KST)·휴장일에만 걸림. 평일 밤 러너 CPU 는 틱 비용 자체(~300–570 ms 연속)를 줄여야 함 — 남은 일.
  - 시험: `--lib local::` 7 · `--test runner` 65 · `runner_seam` 36 · `process_service` 12 · clippy 0. 수락 측정 = 다음 주말 장 닫힘 30분.
  - 11-02 설치 뒤 실측(두 시장 닫힘, 60 s CPU): 06:56 execd 3.6 % · execd-live 3.8 % · 러너 36 %(SHADOW_SLOW_STEP runner_tick 1.3–5.4 s, 부팅 직후) · 데스크 76 % / 07:02 execd 4.6 % · execd-live 3.8 % · 러너 13.7 % · 데스크 46 %.
  - **데스크 읽기 미해결**: `OPEN_CENSUS` io read_bytes 분당 5.3–5.7 GB(~90 MB/s, 설치 전 03:1x 는 6.6–7.3 GB). `IMPORTER_GATE` runtime 분당 read 12–15 · kept 13–17, 사유 `pages` — 러너가 10 s 마다 runtime.sqlite 페이지를 커밋하면 데스크가 244 MB 저장소를 다시 읽음. 고칠 곳 = 데스크가 바뀐 표만 읽기(또는 러너가 유휴 틱에 바뀐 것 없으면 쓰지 않기). 데스크 importer 틱 p50 0.8–0.9 s · 첫 틱 369 s.
  #### 11-03 밤 (`wk/ovh-q`)
  - 측정(OPEN_CENSUS io read_bytes, 분당): 11-03 장중 2.8–10.9 GB(47–180 MB/s), 08:30Z(국장 닫힌 뒤·NXT) 0.1 GB, 설치 뒤 08:45Z 1.5 GB. SQLite 열기 분당 runtime 254 · live_view.v2 220 · live_sweep.v1 202 · execution 54. 저장소 크기 18:15 KST: runtime.sqlite 344 MB(11-02 244 MB) · execution.sqlite 269 MB.
  - 원인 후보 중 고친 것(전부 '읽을 때마다 큰 표 전체 훑기'): 요청 경로 변경 표지 3회 훑기(최대 1초 1회) → 7ed16c063, 알림 피드 후보 훑기(시장별 폴마다) → 882302305, 목록 오늘 종료 훑기(요청마다) → 2957ff424. 출처별 몫은 측정하지 못함(io 는 프로세스 합) — 설치 뒤 같은 줄로 전후 비교.
  - 남은 후보(안 함): 임포터 `WalWatch` 가 page 1 쓰기마다 다시 배움(`IMPORTER_GATE` `learned` 분당 31–39, 배울 때마다 heartbeat·lease·ipc·idempotency·alerts 표의 b-tree 전부를 dbstat 로 걸음 — 표 크기 미확인; f7f7c684d 가 같은 줄에 `learned_pages`(걸은 쪽 수) 를 더함 → 설치 뒤 ×4 KB 로 몫 확인) · live_view/live_sweep 초당 3–4회 새 연결.
- [ ] **P3-2 데스크 첫 적재(O4)** — 첫 화면 저장본 즉시, 첫 틱 < 20 s.
  - 11-02 설치 20261102d 실측: 데스크 기동 06:47 · 첫 importer 틱 369 s(`IMPORTER_GATE` tick_ms max 368,870) — **미달**. 그다음 분 p50 17.7–22 s, 07:0x p50 0.8–0.9 s. 원인 후보 = 첫 틱의 전체 읽기(runtime·execution 저장소 + D1 404개월 예열과 겹침) — 분해 필요.
  - 11-03 설치 첫 틱 184.6 s(stderr `first tick — <부분> done at`): poll 3.6 · lake 4.4 · discover_files 12.9 · runtime_read 13.5 · system 18.5 · **calendar_lists 111.6 s(93.0 s)** · 그 뒤 모델 전부 111.7–115.8 s 게시 · **atlas_lake 167.1 s(50.9 s)** · 아틀라스 나머지 181.7 s. 같은 시각 시작 예열: stage1 US 16.7 s · KR 화면 책 18.8 s · runtime 화면 읽기 61.7 s · US 화면 책(AAPL) 77.5 s. 이전 첫 틱: 88.5 · 75.1 · 76.5 · 87.2 · 369.1 · 166.2 · 164.5 s.
  - `calendar_lists` 93 s 원인: 목록의 1차 거르개(`observed_tags::junk_verdicts`)가 첫 호출에서 두 시장 모든 종목의 러너 lake 입력(관측 KR 3.77 M · US 2.29 M, 194 MB)을 처음 읽음 — `observed_tags` 전역 잠금 하나 아래, 화면 예열(같은 잠금)과 겹침. 평소는 60 s 마다 바뀐 것만(p50 161 ms).
  - 고침 b55236509(+ 첫 읽기가 패닉해도 '적재됨'으로 세워 다음 거르개가 제자리에서 읽음 — 영구 빈 목록 방지): 시장 입력을 한 번도 안 읽었으면 그 첫 읽기를 별도 스레드로 시작하고, 그 틱의 목록은 이유를 단 빈 값(`lists_blank` "1차 거르개의 lake 입력(KR·US) 첫 적재 중 · 적재되면 다음 틱에 채움", 보관 안 함 — 다음 틱에 다시) — 보유·열린 후보·관심 행은 그대로. 기대: calendar 앞뒤 모델(러너·안전·후보·발견·스크리너…) 게시 ~116 s → ~25 s(추정, 11-03 시각에서 93 s 뺌). 시험: 첫 읽기가 따로 돌고 끝나면 적재됨으로 말함.
  - `atlas_lake` 51 s 원인: 아틀라스 범위(`atlas/lake.rs`)가 첫 틱 116 s 에야 두 시장 D1 406개월을 sha256 검증해 해독(해독 2 스레드) — 같은 시각 D1 월 색인(`analysis::chart`, 982 MB)이 같은 달을 또 해독. 고침 db6b67ded: `prime()` 이 그 첫 해독을 프로세스 시작에 별도 스레드로 시작(`lake::Warming`), 아틀라스 부분은 그 결과(바뀜 여부 포함)를 받아 남은 몫만 기다림. 기대 첫 틱 = max(~25 s 앞 부분, ~51 s 해독) + 아틀라스 나머지 ~15 s ≈ 65–70 s(추정) — **수락(< 20 s) 미달**. 남은 것: 범위·최근 종가를 월 색인에서 파생(같은 행 규칙·수정판·격리 사유를 시험으로 고정해야 함 — 설계 변경)이면 두 번째 해독 자체가 없어짐.
  - '첫 화면 저장본 즉시' — 안 함: 게시 모델을 디스크에 두는 장치가 없음(`desk_sections.sqlite` 는 수집기 입력).
  - 시험의 한계: b55236509·db6b67ded 는 새 기제(따로 읽고 받아 오기)만 시험 — '첫 틱이 기다리지 않음' 자체는 시험 없음, 설치 뒤 stderr `first tick — <부분> done at` 으로 확인.
  - 저장본 첫 화면 (11-04, 18c2d3ed7 · c147f5624): 게시한 모델마다 저장 스레드가 `data/state/desk_models.sqlite` 에 둠(모델당 5분에 1번, 10 s 마다 기록, 대기열 256 넘으면 그 제안은 버림 — 다음 게시가 다시 제안). 같은 빌드(실행 파일 길이·수정 시각 + 모델 주제·스키마)의 다음 시작은 소켓이 답하기 전에 슬롯에 넣고, 첫 틱이 그 모델을 게시할 때까지 그것으로 답함 — `X-Stock-Served: stale` · 나이 · `저장본 · <시각> — 데스크 재시작 뒤 첫 적재 전…`(화면 `served.ts` 가 보관본 표시로 읽음). 모델 칸만 읽는 길만(검색·달력 판독·꿀종목 행·관계망·분야·계좌 지정 러너 모델은 첫 틱 문 그대로). **설치 뒤 첫 시작(다른 빌드)은 저장본을 쓰지 않음** — 빌드 표지가 실행 파일 수정 시각을 쓰므로 설치(복사)마다 다른 빌드, 매일 설치하는 지금 운영에선 거의 켜지지 않음; 같은 빌드 재시작(재부팅·스택 재기동)에서만 효과. 시작 경로 시험(a23c30548): 저장 파일을 심고 `restore_saved` 한 저장소를 데스크 라우터로 — 첫 틱 전 `/api/v1/safety` = 저장본 본문 그대로 + stale·나이·저장본, `/api/v1/briefing` = `IMPORTER_FIRST_TICK`, 검색 = 저장본으로 답하지 않음. 시험: 같은 빌드만 되돌려 줌(다른 빌드·스키마·형식 = 없음), 시작이 되돌린 뒤 게시하면 교체, 첫 틱 문 통과 + 저장본 표시, 제외 길 7개. 남은 것: 재시작 1회 실측(첫 GET 시각·표시).
  - F4 피드 (`quick.read` 48 s): 시작 예열의 첫 미장 종목(AAPL)이 SEC 버킷 64개를 처음 해독 — 10-31·11-01 16.8–19.9 s, 11-03 48.4 s(다른 예열과 겹침). 고침 a6a949ddd: 바뀐 버킷을 최대 8 스레드(가용 병렬도)로 해독, 버킷 순서대로. 기대 수 초(추정, CPU 몫) — 설치 뒤 `setups.mini_overlay` `f4_feed` 로 확인. 알림 피드의 SEC 버킷(`us_bucket`)은 버킷 전 이력(64 버킷 3.3 M행)을 지어 규칙 행(11-03 census US 155,534행)을 보관하고 읽을 때마다 버킷 행을 복사해 7일 창을 거름 → b5e467a20: 창 시작 전날(UTC)부터만 지어 (세대, 그날)로 보관 — 답은 같음, 시험 2effc1309(한 달 전 8-K 는 지어지지도 보관되지도 않음). 64 버킷 병렬화는 안 함.
  - 위험(낮음): 같은 경로에 행이 더 적은 파일이 놓이면(백업 복원) 보관 상태가 늘 '앞선' 것으로 보여 독자마다 자기 몫 전체 읽기 — 정확성은 유지, 재시작으로 풀림.
  #### 세부 (11-04, `wk/ovh-q3`) — 저장본 키 = 모델 계약
  - 측정(전): 저장본 키 = 실행 파일 길이·수정 시각(`build_id`) → 설치(매일)마다 다른 빌드 → 설치 뒤 첫 시작에 저장본 0개(효과는 같은 빌드 재시작에서만). 11-03 설치 첫 틱 184.6 s 동안 모델 길 전부 '첫 적재 중'.
  - 고침 8676f0787: 모델마다 계약 = 스키마 + 그 문서를 고정하는 것의 FNV-1a 지문(`saved::contract`) — 그 모델 시험이 붙잡는 생산자 골든(34개 중 31; 후보 두 화면은 골든이 러너 행 결합을 안 잡아 `discover.rs` 원문도 함께), 골든이 없는 셋(아틀라스 장중 둘 · 매크로 패널 · 시장 방향)은 빌더 원문. 줄끝 CR 은 빼고 셈(체크아웃 줄끝은 계약 아님). 실행 파일은 키가 아님 → 골든이 그대로인 모델은 설치 뒤 첫 시작에도 저장본(`저장본 · 시각`)으로 답하고, 문서가 바뀐 모델은 골든도 바뀌어(시험이 재생성을 강제) 안 씀. 봉투(최상위·`source` 키) 모양이 이 실행 파일과 다르면 안 씀. 파일 형식 2 — 옛 실행 파일 키 행은 비움.
  - 한계: 골든 픽스처가 지나지 않는 가지에서만 문서 모양이 바뀌면 같은 계약으로 옛 모양이 나감 → 화면 파서가 거부하면 그 주제만 첫 틱이 그 모델을 게시할 때까지 '형식 불일치'(worker.ts 는 오류 상태에서도 snapshot id 가 다른 무효화에 다시 읽음 — 코드 확인). 빌더 원문 키 셋은 다른 파일의 도우미 변경을 못 봄.
  - 거절 길 7개 검토: 검색(유니버스 — 첫 틱 ~4 s 에 사전과 함께 씀) · 달력 판독(판독 — 달력 게시 직전) · 꿀종목 행(행 — 스크리너 게시 직전) · 관계망 · 분야 구성원(아틀라스 색인 — 그래프 게시 직전)은 저장하지 않는 첫 틱 값에 기대므로 그대로. 계좌 지정 `runtime/auto` · `runtime/account` 둘은 모델을 읽지 않고 러너 저장소를 이름으로 읽음 → 이름이 서면(`page_read`, `RUNTIME_PAGE_READS` 와 같은 규칙) 답함(전: 그 시장 모델 게시까지 대기, 저장본과 무관).
  - 시험(고치기 전 실패 — 계약·`load_with`·`names_an_account` 없음): `saved::a_saved_snapshot_is_served_to_the_next_install_while_its_contract_stands`(같은 계약 = 다음 설치가 씀 · 한 모델 계약만 바뀜 = 그것만 안 씀 · 옛 실행 파일 키·다른 봉투·다른 스키마·다른 형식 = 안 씀) · `a_contract_is_what_pins_the_document`(두 시장 다름·줄끝 무관·경계 셈) · 서버 `a_route_of_published_models_answers_once_they_are_published`(계좌 지정: page_read 면 통과, 전엔 대기; 지정 없음: 모델 대기) · 라우터 시작 시험 `a_start_answers_from_the_saved_snapshot_before_the_first_tick`. 기대: 다음 설치 뒤 첫 시작부터 골든이 안 바뀐 모델은 소켓 직후 저장본(이번 설치는 runtime_auto 둘의 골든이 408a545c9 로 바뀌어 그 둘만 제외). 남은 확인 = 설치 뒤 첫 시작 stderr `saved models restored N` · 첫 GET 의 `X-Stock-Served: stale`.
  #### 세부 (11-04, `wk/ovh-q3`) — `atlas_lake` 를 D1 월 색인에서: 설계만, 구현 안 함
  - 지금: 아틀라스 `atlas/lake.rs` 가 `read_committed_bars`(원본 커밋 행 — d1_session 규칙 전)로 두 시장 406개월을 sha256 검증 해독 → 종목별 첫·끝 날짜·세션 수(모든 판본 행의 날짜 집합), 최근 16개월은 모든 판본 종가(PIT·품질·revision), 격리 파일은 사유. D1 월 색인(`analysis::chart` `Month`)은 같은 세대를 규칙(`d1_session::normalize`) 뒤 라벨당 최고 판본 한 행으로, 낮은 판본은 `PlanRows` 가 답하는 달(세션 분할 0)에만, 격리 목록은 보관.
  - 같은 답이 되는 조건(이걸 지키면 동등): 그 달 세대 = 지금 CURRENT · 규칙이 그 종목을 하나도 안 자름(`PlanRows` 의 답 조건 — `split_sessions`·`rows_dropped` 0, 무거래·대체 공백·미상 목록 밖) · 최근 16개월은 낮은 판본까지 있음(`PlanRows` 있음). 범위(첫·끝·세션 수)는 날짜 집합만 써서 최고 판본 행의 라벨 = 모든 판본의 라벨. 조건 밖 달·종목은 지금처럼 해독.
  - 안 한 까닭: 두 독자의 원천 규칙이 다름(원본 vs 규칙 뒤) — 규칙이 자르는 달·종목(10-30 실측 2024-09..2026-10 은 분할 0, 그 이전 380여 달은 미측정)에서 범위·세션 수가 달라질 수 있어, 게시 모델(지도·그래프·섹터 트리) 동등성을 lake 픽스처로 먼저 고정해야 함(`tests/lake_daily.rs` 월 색인 픽스처 + 규칙이 자르는 달 하나). 이번 맥 시간은 위 네 항목 검증이 먼저. 기대(구현하면): 첫 틱 `atlas_lake` 51 s(11-03) → 월 색인 예열이 끝날 때까지의 대기만(같은 달 두 번 해독 없음, 해독 메모리도 한 벌).
- [ ] **P3-3 메모리(O5)** — 데스크 private < 2 GB(분해 → 큰 것부터), 러너 예산 근거 재검토.
  #### 세부 (11-02 04:5x, 코드 변경 없음)
  - D1 월 색인 = 데스크 6.7 GB 중 ~1 GB(현재 세대 D1 20.7 M 행 × `Packed` 48 B; 최근 24개월 208 MB · 그 이전 787 MB). 월 LRU 는 `assemble_daily`·`warm`·`d1_whole` 이 매번 모든 월을 요구해(일봉 차트·분봉 가격기준·setups·symbol_plan) 적중 0 · 절감 ≤ ~0.2 GB → 하지 않음.
  - 나머지 ~5.7 GB 의 분해가 먼저: 이번 설치에 들어가는 `OPEN_CENSUS`(held rows·row_bytes·plan_bytes)로 설치 뒤 측정 → 큰 것부터.
  - 11-02 07:0x 실측: 데스크 private 6.15–6.21 GB · census held = d1_index 하나(404개월 20,313,096행 row_bytes 982 MB · plan 14.5 MB). 나머지 ~5.2 GB 는 census 에 항목이 없음 → census 에 다른 보관물(관측 파일·alert_feed·GateBook·runtime 읽기 사본 등)을 더해야 분해 가능. D1 색인 자체를 줄이려면 설계 변경(종목별 읽기+LRU · 옛 월 압축 · mmap) 중 택일.
  #### 11-03 밤 (`wk/ovh-q`)
  - 측정(OPEN_CENSUS, 설치 16:35 뒤): 시작 4분 뒤 heap 5.05–5.14 GB · private 6.59–6.60 GB · working set 1.08–1.24 GB(나머지는 페이지 파일 — P0-9 긴 꼬리). census 가 이름 붙인 것 ≈ 2.0 GB: d1_index 982 MB(406개월 20,319,092행) · stage1 713 MB(2026-11-02 KR 138 · US 575) · observed_tags 관측 194 MB(+ feature series 61만 개, 바이트 미집계) · deep 33 MB · alert_feed 목록·뉴스·SEC ~25 MB · 게시 모델 14 MB · 러너 답 6 MB. **이름 없는 ≈ 3.1 GB.**
  - 고친 것: 알림 피드 시장별 보관이 양쪽 시장 후보 31,540 개를 각자 파싱(KR·US 두 벌) → 자기 시장만(882302305, census 에 `records_read`·`record_bytes`·`closes`). 크기는 설치 뒤 census 로.
  - 분해 장치(79b4498e0): 첫 틱이 부분마다 heap 을 stderr 와 SLOW_PARTS 노트 `heap_mb_after` 로 남김 — heap 대부분이 첫 몇 분에 차므로 다음 재시작 한 번으로 이름 없는 3.1 GB 를 부분별로 가름(예열 스레드 할당이 섞임 — 단서).
  - 남은 것: 큰 것부터 — 설치 뒤 `heap_mb_after` 로 분해 → stage1 US 575 MB(한 날짜 6,242종목, `stock_analysis` 크레이트) · d1_index 982 MB(설계 변경 필요, 위 11-02 노트) 판단.
  #### 11-04 (`wk/ovh-q2`) — 큰 것부터
  | 보관물 | 측정 | 원인 | 고침 | 기대 |
  |---|---|---|---|---|
  | stage1 기간 행(US·KR) | parquet 바닥글: US `fundamental_periods` gen 19 = 121,942행 · 비압축 416.4 MB(그중 `flow_receipt` 389.0 MB), KR gen 33 = 105,982행 · 47.9 MB(`cash_flow_derivation` 32.5) — stage1 713 MB 의 대부분 | 스냅숏이 기간 묶음 전체를 Arrow 로 보관 | f235c024c: 로드 때 한 번 해독·검사하고 종목별 행 수와 세대 파일만 보관, 문서 만들 때 그 종목 행만 lake 에서(`read_files_where` — 파일이 종목순 정렬 + 페이지 색인, sha256 프로세스당 1회). 피어(같은 업종 전 종목 문서)는 시총 가까운 순으로 8개까지만. 한 화면이 같은 종목 문서를 여러 번 만듦(개요 1 · 빠른 서랍 1 · 리포트 자기 종목 1 + 피어 ≤8) → 최근 16종목 행을 스냅숏이 보관(a23c30548). 세대 파일이 바뀌지 않는 한 행 수 불일치는 없음 — 생기면 그 종목 문서가 오류로 드러남 | stage1 713 → ~250 MB(추정: 유니버스·평가 묶음) |
  | D1 월 색인 행 | 20.3 M행 × 48 B(`Packed`) = 982 MB | 행마다 고정폭 | cb0a25c4f: 일봉 달은 앞 행 대비 차이를 zigzag varint 로, 32행마다 기준점; 종목 읽기는 한 번에 풀기 | 실데이터 달(읽기 전용 Python 추정기 = `code_row` 와 같은 셈): US 2026-10 31.9 B/행(그중 가용 시각 표 8 B/행 — 12.3만 개가 거의 행마다 달라, 옛 `Packed` 는 u16 표를 넘는 5.9만 행을 72+48 B 로 보관), KR 2026-10 19.5, US 2015-06 16.1 B/행; 맥 합성 달 20.0 B/행, 한 종목 406개월 읽기 2.06 ms(debug, 평문 0.24) → 982 → ~400 MB(추정, 옛 달이 대부분) + 12d00f0b0 달마다 종목 키 공유(~1.6 M `Box<str>` → 공유 `Arc<str>`). 가용 시각을 표 대신 '가용 − 봉 시각' 차이로 코딩하면 최근 US 달만 10.0 → 6.1 B/행(KR 1.25 · 옛 US 1.0–1.4 는 표가 나음) — 달마다 택일 이득 ~0.5 MB/달이라 안 함 |
  | 아틀라스 lake 범위 요약 | 406개월 × 종목(약 1.7 M 항목, 추정) × ~200 B(id·날짜 2개 String) | 달마다 종목 → 문자열 날짜 | c7073c647: 달 요약 = (공유 `Arc<str>` id, YYYYMMDD 첫·끝, 세션) 28 B | ~300 MB 절감(추정) |
  | 알림 피드 arm | US 383,939 · KR 149,876 arm, 문자열 3개씩 따로 | 같은 후보 수천 개를 반복 | 2d5b15aad: arm 문자열 공유(`Names`, 65,536 넘으면 재구성) | ~75 MB(추정) |
  | 알림 피드 후보 파싱 | 두 시장이 각자 31,540 후보 | 다른 시장 후보도 파싱 | 882302305(어제) | 절반 |
  - 합계 기대 ~1.2–1.4 GB(추정) → private ~5.2–5.4 GB. **수락 < 2 GB 미달** — 이름 없는 ~3 GB 는 79b4498e0 의 첫 틱 `heap_mb_after`(설치 뒤 재시작 1회)로 가름. 다음 후보(측정 전): `observed_tags` lake 입력(관측 6.06 M × 32 B + Vec 여유 + 계열 61만 개 — 러너 코드 `LakeInputs`), 셋업 표 보관(`setup_screen` KEPT 8개 Value), D1 월 색인 키(달마다 `Box<str>` 약 1.6 M), 런타임 모델 1 MB 재생성.
- [ ] **P3-4 러너(O6)** — 부팅 < 120 s(intraday_seed·daily_backfill), HOST_STEP 예산 안(holds_clone).

  #### 세부 (wk/ovh-r4, 11-04) — `OVERHAUL-1103.md` §8 R4
  - 오늘 재생(`today_seed`)이 수신 시각마다 보드 전체 신선도 순회 → 움직인 레인 + 레인별 마감 색인이 지난 레인만(부과는 같은 시각에 같게), host step 의 readiness 도 같은 추적 순회, 설정 해시 1회. 결과 같음: 상태 digest(`decision_fingerprint`) 시험 · 장후 부팅 두 방식 비교 시험 · 옛 코드 대비 뷰 195,108개·readiness 22,785개 digest 동일. 맥 하네스 새 시각 순회 23.9 s → 0.24 s. **120 s 목표는 아직** — 남은 drain 65.6 s(러너 쪽 관찰·파생·발행)는 `SHADOW_SEED_DONE` 의 새 `drain_parts_ms` 로 설치 뒤 첫 장중·장후 부팅에서 가른다.

  #### 세부 (wk/desk1101-boot, 11-01 측정)
  - 부팅 11-01 00:46 (`stack.20261101-081219.log` SHADOW_BOOT_STAGE, process 187.6 s): daily_backfill 63.2 · intraday_seed 77.1 · restore.lake_inputs 18.7 · restore.price_basis 13.5 · derivation 6.4 · restore.regime_basis 3.2 · sources 1.7 · restore.references 1.7 · 나머지 < 1 s. 10-30·31 부팅 5회도 backfill 62–87 s · seed 75–107 s.
  - 고친 것(같은 결과, 순서만): ① lake 만 읽는 restore 책 4개(references·price_basis·lake_inputs·regime_basis)를 history·backfill 앞에서 별도 스레드로 읽고 원래 자리에서 같은 순서로 받음(`runner.rs` `RestoreBooks`). ② intraday seed: 첫 세션들 동시 디코드(최대 3), 512 종목씩 roll-up·offer 를 최대 8 스레드, 저장·truth·보고는 호출 스레드에서 1-스레드 순서(`lake_intraday.rs` `seed_intraday_lanes_on`; 시험 `a_seed_on_many_threads_is_the_seed_on_one` 1 vs 2·3·4·8). ③ daily backfill: 저장소가 비어 있고 시장 종목이 겹치지 않으면 KR·US 동시, 시장 순서로 흡수(`lake_daily::warm_markets`·`BarStore::absorb`; 시험 `the_markets_warmed_at_once_are_the_markets_warmed_one_after_another`).
  - 틱의 불변 재계산: `tick.commit.rows` ~130 ms(45,683 후보 중 CLOSED 42,480 을 매 틱 wire 변환·비교) → 확정된 CLOSED 는 건너뜀(`changed_candidates`); `tick.plan.holds_clone` ~84 ms(레지스트리 통째 복사) → Arc 공유, 다음 변경 때만 복사(`ScanRuntime::shared_candidates`).
  - HOST_STEP(sla `loop.host_step` p95 46 ms, 예산 10 ms)은 holds_clone 이 아니라 `host.step` → `RuntimeComposition::readiness` → 전체 `tick`(보드 전체 lane freshness sweep)이 매 루프. 미수정 — 제안: freshness 마감 색인으로 다음 판정 변화 시각 전엔 sweep 생략(정확성 검증 필요, P3-1 과 함께).
  - 유휴 CPU: 루프 `interval(50 ms)` 를 ~570 ms 틱이 매번 넘겨 틱이 쉼 없이 연속(11.7 h 65,876 틱, 벽시계 90 % 가 runner_tick, 커밋 쓰기 11회). 틱 비용을 줄여도 CPU % 는 그대로(틱만 잦아짐) — 장 닫힘·입력 없음일 때 틱 간격은 P3-1 결정.
  - 남은 확인: 실부팅 단계 시간(목표 < 120 s), 부팅 메모리 정점(동시 디코드 +~0.5 GB 추정).
  - 11-02 01:01 부팅(140 s SERVING): daily_backfill 56.4 · intraday_seed 31.5 · derivation 6.7 · 첫 runner_tick 30.8(그중 `truth.derive` ~23.6) · 첫 display 4.5. backfill 실측(release, 실제 lake): KR 14.5 s · US 45.7 s — US 적재 32.3 s 는 규칙 달력(`UsRuleCalendar`)이 날짜마다 그해 휴장·조기폐장 집합을 새로 계산한 탓.
  - 고친 것(합침 e111cde20): 미장 규칙 달력이 1900–2200 각 해의 집합을 프로세스당 한 번만(9fc15dd22, 시험 1898-12–2202-01 매일 규칙과 같음) · 16,384행 이상 월은 최대 6 스레드로 행 순서대로 변환·합침(38f575102, 시험 2·3·4·8·64 조각 = 1 조각). 실제 lake store_digest 전후 같음, KR+US 60.2 → 31.2 s. 기대 SERVING ~100–105 s(설치 뒤 `SHADOW_BOOT_STAGE daily_backfill`·`SERVING after` 로 확인).
  - 남은 것: intraday_seed 31.5 s(백필 중 미리 읽기) · 첫 틱 derive 30.8 s(종목별 분할) · US 월 읽기 4.2 s.
- [ ] **P3-5 로그(O7)** — 상태 기록은 바뀔 때만, `stack.log` < 1 MB/h(장 닫힘).

  #### 세부 (wk/desk1101-boot)
  - 11-01 08:12–12:28 `stack.log` 25.1 MB/4.3 h = 5.86 MB/h, 97.6 % 가 PAPER/LIVE_VENUE_STATUS. PAPER 3,454 줄 중 3,421 이 `broker_cash.reads.*`·`balance.orders_read.as_of_ns` 시각만, LIVE 5,789 중 ~5,770 이 `caps.usd_krw_at_ns` 시각만 다름(FIX-1025 B1(a) 뒤에 붙은 필드).
  - 고친 것: PAPER `log_identity` 가 그 시각을 지움(읽힘 여부·`ok` 는 남김), LIVE 줄은 `logged`(= `steady` + 환율·그 시각 지움)로 판정. 상태 파일 갱신 주기는 그대로(PAPER 매 읽기, LIVE 는 예전 `steady` 변화 + 30 s 심장박동 — `step_with_file`). 실로그 재생 시 venue 줄 9,586 → 52, 0.18 MB/h.
- [x] **P3-6 커널 누수(O8)** — lake 파일 열기 수 데이터셋별 계측 → 원인 수정 또는 정기 재부팅 창 제안. — **수락 11-02**: 계측(open_census 가동) · 원인 측정(프로세스 생성당 ~1 KB, 스톡 코드 아님) · 재부팅 창 제안(주 1회 토요일 오전, 드라이버 갱신 시험) — 실행은 정민님 결정.
  #### 세부·진행 (11-01 측정, 일요일 장 닫힘)
  - 측정 방법(읽기 전용·관리자 없음·설치 없음, `scripts/ops/kernel_pool_probe.py`): 커널 합계 `GetPerformanceInfo`(= `\Memory\Pool Nonpaged Bytes`, 이 세션은 PowerShell 이 막혀 `Get-Counter` 대신), 풀 꼬리표 `NtQuerySystemInformation(22)`, 객체 종류별 개수 `NtQueryObject(3)`, stock-* 핸들·I/O(psutil). `Proc` 꼬리표 할당 수 = 프로세스 생성 수(실험 cmd.exe 500회 = +1,000 + 배경으로 맞음).
  - 크기: 부팅 10-30 05:42 → 11-01 12:30(54.8 h) nonpaged 2,900 MB·paged 3,304 MB(부팅 직후 1.39·0.63 GB) = 부팅 이래 평균 +27.6 MB/h·+48.8 MB/h. 30초 간격 25.5분(12:32–12:58) nonpaged 2,905.9 → 최소 2,867.8·최대 2,965.5 → 2,873.4 MB — 이 창은 속도로 못 씀: `File` 증감이 캐시 제어 영역 `MmCa` 와 기울기 1.05·R² 0.98 로 움직이고 물리 여유가 9.75 → 2.52 GB 로 흔들려 캐시가 비워졌다. 판정은 꼬리표 개수로 한다.
  - 원인(측정): **프로세스 하나가 생길 때마다 커널이 받은 버퍼·파일 개체를 누가 반납하지 않는다.** `D2d `(ntoskrnl 의 `IoVolumeDeviceToDosName` 반환 버퍼) = 생성당 2.00 — 부팅 이래 1,599,497/799,952, 25분 51구간 회귀 1.997(R² 1.00), 직접 실험 두 번 2.00. 캐시 몫을 뺀 `File` 개체 = 생성당 2.35–2.45(실험, 같은 길이 대조 2.53–2.61), 부팅 이래 `File` 1.72 M 개체에 핸들 1.1 만. nonpaged 로는 생성당 ≈1–1.2 KB(File 400 B × ~2.4 + `SQSF` storqosflt 문맥, 추산).
  - 파일 조작은 새지 않음(20초 가라앉힌 뒤 캐시 몫·배경 생성 몫 뺀 초과, 창마다 잡음 ±1.9 k): 열기/닫기 5만 +107(≤0.002/회), mmap 1만 +660(≤0.07), SQLite WAL 읽기 전용 열기 1만 +1,153(≤0.12, 같은 대조 +693), 임시 쓰기+rename 5천 −671, DLL 적재 5천 −771. 25분 회귀에서도 캐시 뺀 `File` 과 스톡 프로세스 other-ops 는 무관(계수 −0.0016).
  - 생성 출처(120 s, 22.4/s, 1,524개 이름 확인): claude→bash 225·bash→bash 280·bash→conhost 192·claude→git 104·git→conhost 88·bash→python 76·command-center→git 19·Orca→git 14 — 에이전트 셸이 거의 전부. 스톡 스택은 예약 작업 → stock-launch → cmd → python/stock-surface 15개(~1 %). 스톡 프로세스 핸들 25분 평탄(데스크 112–126·러너 140–142·execd 338–346·execd-live 261–267·stockctl 93–95·stream 218), 프로세스별 nonpaged 6–133 KB, `rust/**/src` 에 mmap·디렉터리 감시 없음 → **스톡 코드에 닫히지 않는 핸들 없음, 고칠 것 없음.** S10 의 '장중 ~80 MB/h' 는 장보다 생성률(에이전트 작업량)로 설명된다 — 평일 장중 `OPEN_CENSUS` 로 둘을 가른다.
  - 범인 드라이버(가설): 가동 드라이버 226개 중 프로세스/이미지 알림 루틴과 DOS 이름 변환을 둘 다 임포트 = `amdkmdag.sys`(AMD iGPU `amduw23g`, `IoVolumeDeviceToDosName` 자체 + 프로세스·이미지 알림, 유일한 비MS — 10-08 결론과 같음) · `WdFilter.sys`(Defender) · `ahcache.sys`. 확정은 관리자 손: AMD 그래픽 드라이버 갱신(하이브리드 노트북이라 iGPU 끄기는 내장 화면 위험) 뒤 `kernel_pool_probe.py snap` 두 번 사이 `D2d`/생성 = 0 이면 확정.
  - paged 도 샘(별건, 원인 미상): `Toke` 321 MB — 토큰 개체 15.5 만 vs 핸들 2.3 천, +3.7 만/h, 배경 생성당 0.34(R² 0.72)인데 cmd.exe 직접 생성은 0.1 → 생성 자체가 아니라 에이전트 프로세스가 하는 일. `FMfn` 1.07 GB 는 캐시와 같이 오르내림(`File` 대비 6.6, R² 0.97).
  - 계측(코드): `stock_lake::opens` — `CURRENT`·manifest·데이터 파일·전체 digest 열기를 `<zone>/<dataset>[/market=][/tf=]` 별로 셈. `stock_host::open_census` — 데스크(serve 로그)·러너(stderr 로그)가 1분마다 `OPEN_CENSUS` 한 줄: lake 데이터셋별 열기, SQLite DB 파일별 연결 수(auto-extension 하나가 프로세스의 모든 연결을 셈 — 열기 지점 수정 없음), 자기 핸들·read/other ops, 커널 nonpaged/paged·핸들·프로세스·스레드. 읽기 실패는 이유, 0 아님. lake 열기 수는 P3-1(유휴 낭비)의 입력.
  - **제안(승인 대기, 실행 안 함)**: ① 재부팅 창 — 3.45 GB(S10 문턱)까지 남은 ≈0.55 GB 는 부팅 이래 평균 27.6 MB/h 로 ≈20 h, 에이전트가 몰릴 때(생성 20–26/s ≈ 80–115 MB/h) 5–7 h. 오늘 밤 설치처럼 이미 멈추는 때 재부팅을 끼우고, 정기로는 두 시장이 모두 닫힌 토요일 오전(KST) 주 1회. 재부팅 뒤 러너 기동 순서는 기존 절차. ② 장중 거래 PC 의 동시 에이전트 세션 수·git 폴링 줄이기(생성률 = 누수 속도). ③ ①·② 전에 드라이버 갱신 시험(위 확정 절차).

## 설치 전 최종 검수 (11-01 17:25–17:45, 정민님 "마지막 검수 — 고칠 건 바로 고치고 추가할 건 바로 추가")
읽기 전용 검수자 9(매매 경로 안전 · AI·종목 선정 · 브리핑 · 코드 결함 · 설치·운영 · 화면 페이지별 · 데이터 수집 · 검색식·셋업·시나리오 · 최적화) — 공통 지침 `scratchpad/aisel/audit-brief.md`. P0 막힘(KR) 없음. 고친 것(커밋):
- **US 일손실 유령 hold**(규칙 엔진 검수 P0): US-PAPER-1 10-30 러너 마감 117,619.94 vs 증권사 마감(account_day) 91,211.65 — 러너 현금이 마감 뒤 증권사 값으로 정정됐는데 마감 기록은 그대로라 하루 −22 % → 11-01 09:21 부터 US 신규·추매·대기 매수 전부 막힘(17 lot kill). 일손실 기준 = 러너 마감과 증권사 마감 중 낮은 값(정민님 10-25 증권사 = 정답, KR 10-30 은 반대로 러너가 6 % 낮아 증권사 값만 쓰면 KR 이 거짓 hold) → 15bbe2da6. 남은 것: 이미 OffKill 로 걸린 사다리 재무장 18 lot(설계상 kill 뒤 재무장 없음 — 판 바꾸면 열린 lot 재판본 거부라 설치 뒤 정민님 결정).
- **AI 마감**(안전·AI·설치 검수 P1): 진행 중 호출이 마감 뒤 240 s 까지 → 호출 시간 제한을 마감까지(b08da2876), 미장 마감 08:20 ET(러너 60 s 파일 읽기 + 08:25 일괄). **미장 실행 08:06 ET**(등급 보완 08:00 뒤 — 07:58 이면 S/A 의 1/3–1/2 만 봄, 8cc1be5a1).
- **러너 카드 캐시**(안전 P1): 대기 주문 자리 순위 카드 키에 등급 기록·AI 판정이 없어 AI 파일 전 판정으로 자리 배정 → 키에 (등급 as-of, AI 최신 행) 추가(15bbe2da6).
- **AI 프롬프트**(AI 검수 P1, 첫 실호출 전): 없는 '패키지 손익비 하한' 삭제(시나리오 목표 전부 null — 추적 청산), 주문 방식 명시(FINAL = E 지정가 → "E 에 오면 사겠나"), S/A 는 이름 붙은 결격 사유가 있을 때만 내림, 이 데스크 KR 측정(10-26: 상승추세·과열 아님 눌림만 확실 +, 수급 순매수·RS 역방향 → 가점 아님, 미장 중립), 입력 설명 = 실제 줄 형식. PM 은 같은 이야기 겹침만 내림(31156627b).
- **설치 막힘**(설치 검수 P0): 상주 작성기가 f 등록 뒤 정각에 떠 o 가 "runner/desk process is up" 으로 거부 → 작성기 b 끔 · c 종료 · j 복구, AI 작업 등록을 l 로(8cc1be5a1). 재부팅 뒤 로그온 자동시작이 옛 러너를 띄움 → **재부팅 뒤 요청 = `b,c,a,d,e,f,g,p,o,v,h,i,j,k,m,n,l`**(b·c 다시).
- **아침 사슬 재실행**(최적화·데이터 검수 P1): 08:15 성공 뒤 09:20 재시도가 장중 전 단계·universe seed 재계산 + 등급 기록 덮어씀 → 그날 깨끗이 끝나면 표지, 재시도는 바로 끝(f86e59961).
- 진행 중(작업자): 시장 판독 묶음에 밤사이 미장·환율·금리·일정·만기, VKOSPI 최신값, 옵션 이름표·근월 비율, 야간선물 세션 상태, 미장 일정, 종목 등급 근거, 검사기 부호·지수 수준 대조(`wk/` 작업자 1) · 화면 검수 UI 수정(용어집 1차 익절선 매도, 수급 꺾은선, 체결 8묶음, 실적 최신 분기, 후보 수 한 정의, 문구)(작업자 2).
- 설치 뒤 정민님 결정: 사다리 재무장 18 lot(**11-02 처리**: 잠금 고침 001953c8a + 설치 20261102d 뒤 `judge_view` ladder.rearm On 18 · OffKill 0) · 시장별 동시 보유 상한/교체(현금 80 % 가 13–17종목에 흩어짐, US 10-30 2,833/2,835 거절) · TP1 창 하단 2 ATR(10-28 재생 근거) · 장중 새 후보 AI · 일 예산 $10 과 미장 규모(S/A 47–75) · 미장 CIK 지도 10-18 정지(12-02 전) · FINRA 계정 · venue rollover 20–75 s 정지(14:00 KST 국장 장중)·15분봉 경계 15–20 s 틱(설치 뒤 계측부터).

## 설치 뒤 첫 실가동 (11-01 밤, 설치 20261101b → c → d)
- 설치 20261101b(재부팅 없이, 정민님) OK 21:05 · SERVING 140 s · 세대 32 · AI 예약 작업 6 등록 · US 일손실 유령 hold 해소(lot kill CLEAR) · 실데이터 4폭 캡처 36장 넘침·응답 없음·원코드 0.
- **첫 실제 AI 호출(21:30 KR): 후보 10 전부 HTTP 400 "compiled grammar is too large"**(P1-10 미실시의 위험 그대로) → 후보 검수 스키마의 문장 객체를 `$defs` 한 번 + 문법 거부 시 형식 없이 다시 부르는 대체 경로(cde6545a0) → 설치 20261101d(22:22 OK) → KR 10 검수: FINAL 3 · REJECT 7, $4.22(건당 $0.42 — 다시 쓰기 10/10: NUMBER_MISMATCH 53 · LIST_LONG 23 · UNSOURCED 17) → 프롬프트 숫자·목록 규칙(5f81c9afb) → US 16 검수 FINAL 1 · WATCH 4 · REJECT 11, 건당 $0.29(다시 쓰기 12/16), 65 AI_BUDGET_EXHAUSTED.
- 판정은 타당(시장 판독 RISK_OFF: KR 지지 띠 선매수·US 돌파형을 불리 셋업으로 → 하락 추세 선매수·돌파 추격 제외, 데스크 측정과 같은 방향).
- 남은 문제: ① **예산 소진 뒤 하위 후보는 검수 없이 규칙 진입** — 상위는 AI 가 걸렀는데 같은 셋업의 하위가 들어감(일 $10 vs US 첫날 S/A 81). ② 다시 쓰기 대부분이 검사기 한계: 밴드 근거는 대표값 하나만 맞는 숫자로 봄(라벨의 양끝 값 불인정), MR- 문장 숫자는 확인 불가 → 검사기가 밴드 양끝을 인정하도록(다음 설치). ③ US 묶음 건당 19 s(KR 5 s). ④ 비용 추정(dry-run $1.64)이 실제($4.22)의 0.4배 — 사고·다시 쓰기 미반영.
- 종목 등급 관문 재측정(정민님 "함봐봐"): 10-23~28 셋업 후보 안, 현재 표(G1)로 재등급 — KR 1세션 S/A −0.05 · B −0.01 · C +0.03 %, 3세션(2일) +0.67 / −0.15 / −0.39; US 1세션 −0.28 / +0.08 / +0.06, 3세션 +0.10 / +0.32 / −0.13 → S/A 우위 증거 없음, B ≈ S/A. 정민님 결정 대기: 관문 S/A/B 로 넓힘(2주 뒤 사전등록 기준으로 되돌림 여부) · AI 일 예산 $25.

## 마지막 설치 20261102a (11-02 01:06) — 오늘 수정 한 번에
- 정민님 "작업 다 끝나고 설치 · 수정사항 다 반영": 23:47 설치 f 를 a 단계에서 멈추고 남은 것 모두 넣어 한 번 설치(2948ccaf9). 이 PC 시험(스택 내린 채): stock-host lib 1,049 · 통합 14 묶음 · stock-strategy 61 · clippy 0 · vitest 1,414 · svelte-check 0.
- 담은 것: 국장 등급 관문 S·A·B(신규 g19c6 · 보유 추가 g19c6a · AI 검수 대상 · 데스크 표시, a01c4bf1b) · AI 검사기 밴드 양끝 인정 · 프롬프트 숫자·목록·MR 숫자 규칙 · AI 사용량 장부 읽기 전용 · 미장 CIK 지도 매일 갱신 · 화면 문구 7(c2634d1b1) · 규칙 진입 탭·시나리오 손절폭 줄·보유 손절까지(ca5249d6b) · 마감 전 AI 파일 없음은 'AI 선정 전'(2948ccaf9) · 11-02 AI 일 예산 $20(11-03 $10 으로).
- 결과: 국장 S·A·B 35 검수 COMPLETE — FINAL 6(A 3 · B 3, 전부 반전 확인 셋업, 판독 RISK_OFF) · $8.50 · 다시 쓰기 4/35(전 10/10).

## 11-03 새벽 — 수익 레버 (정민님 11-03 00:1x "다 권장대로 · 공시 경로도 후보 열고 모의매매 바로 적용 · C/D 점수 내역")
근거 = 11-02 국장 급등주 퍼널(+10 % 이상 49종목 중 후보 포착 22 %, 모멘텀 장중 포착 29/49 진입 0) · 손절 측정(올린 손절에 잘린 20/44, 확인 가능 16 중 10 회복) · 실시간 칸(시세 키 2개 = 웹소켓 2 × 40 = 80칸, 국장 종목당 3칸 ≈ 26종목, 11-02 장중 진입선 근처 요청 거절 243종목). 설치는 국장 08:00 전(모의 보유 → c 단계 15:40–08:00).

### R-1. 국장 모멘텀이 REST 1분봉을 읽음 — 커밋 158f4766d
#### 세부
- 증상: 11-02 국장 모멘텀 후보 257 전부 발화 없이 마감 종료 — `MOM_SESSION_ENDED:last_wait=MOM_M1_NOT_FROM_OPEN` 148(장중에 받은 웹소켓 칸부터 시작한 레인) · `NO_M1_LANE` 109(칸 없음). 같은 날 `bars_rest/market=KR/tf=M1/date=2026-11-02` 는 406종목을 09:00부터 보유(모멘텀 표본 30/30 포함).
- 원인: SB-65 (a) REST 앞붙이기가 미장 전용 — `runner.rs` `rest_minutes` 가 KRX 코드를 건너뜀, `discovery.rs` `momentum_session` 이 KR 레인을 그대로 돌려줌, `compose_momentum` 은 레인이 없으면 REST 가 있어도 대기.
- 고침: `rest_minutes` = KR·US 각 시장 날짜, 버킷 파티션당 한 번 읽기 · `momentum_session` = 시장 무관 앞붙이기, VWAP 은 `rest_vwap_use`(KR 읽음 — REST `FID_COND_MRKT_DIV_CODE=J` 와 소켓 `H0STCNT0` 가 같은 KRX 테이프; US 는 거래소 단독 거래량이라 `MOM_VWAP_DEGRADED` 유지) · `compose_momentum` = 레인 없고 REST 있으면 REST 세션만, 마지막 가격은 세션 마지막 봉 · 무효선 없음 종료 코드는 VWAP 미사용일 때만 `MOM_VWAP_DEGRADED`.
- 시험: `discovery::tests::a_kr_name_without_a_lane_from_the_open_reads_the_rest_minutes`(레인 없음·중간 레인·VWAP 되찾기 발화), 기존 US 시험에서 "KR 그대로" 단언 삭제.
- 설치 뒤 확인: 11-03 국장 모멘텀 `m1_prefix=REST` 메모가 붙은 시나리오 수, `MOM_SESSION_ENDED` 사유 분포, `wall.tick.decision_inputs.momentum` 시간.

### R-2. 008930 — 이름 붙은 체결 + 대조 체결 섞인 사다리 다리, 거짓 자본행위 의심 — 커밋 efa7ab9c9
#### 세부
- 증상: 10-30 사다리 다리 161주 체결 중 22주만 이름 붙은 체결, 139주는 13:01 일별 주문 대조로만 옴 → 로트 37주(starter 15 + 22) vs 증권사 176주. 부팅 뒤 `BROKER_HOLDING_EXTERNAL` 139(MANUAL_EXTERNAL), 장부 재진술 176→37(`execution_restatements` 726) — 증권사 정답을 봇 장부가 덮음(10-25 규칙 반대), 139주는 어떤 손절에도 안 걸림. 10-30 13:01 ~ 11-02 장중 `CORPORATE_ACTION_SUSPECTED` 2,672줄 — 손절·TP1·마감 보호 규칙 전부 `NOT price_suspected` 로 멈춤(같은 시각 의심 로트는 008930 하나).
- 원인: `manage.rs` `blended_avg` 가 다리의 이전 22주 원가를 '앞선 대조가 기록한 원가'에서만 찾음 → 이름 붙은 체결로 온 22주는 원가 없음 → 답 거부(`reconcile_stuck`). `suspicion` 의 증권사 보유 분기 = 항 1,000 이하 아무 비율(176:37 통과), 가격·원장 확인·시한 없음.
- 고침 A: 앞선 대조 원가가 없으면 그 주문의 적용된 매수 체결 Σ수량×가격(수량이 정확히 이전 주식 수일 때만). 설치 뒤 부팅 `restate_stuck` 가 최근 답을 다시 적용 → 176주 기대(평단 ⌈7,156,300/176⌉ = 40,662 추정).
- 고침 B: 증권사 보유 분기 = 분할 모양(`holding_shape`: floor(보유 × num / den) = 증권사, 분할 모양 목록, 가격 변화 20 % 이상)이면서 가격이 그 분할과 모순되지 않을 때만(`price_contradicts`: 전일 종가보다 분할 반영가에 더 가까움). 그 밖 불일치 = 로트 장부 문제, 손절은 판단.
- 하지 않음(C): `exit.toml` 보호 규칙의 `NOT price_suspected` 제거 — 판정표 지문이 바뀌어 패키지 재판본 필요, 열린 로트가 있어 설치 o 단계가 거부.
- 시험: `starter_ladder::a_leg_part_named_part_answered_takes_the_whole_answer`(이름 22 + 답 40 → 151주·평단), `manage::a_broker_holding_ratio_since_the_session_holds_the_lots_decisions`(4:3 + 가격 이동 → 보류), `manage::a_holding_mismatch_no_split_explains_never_holds_the_stop`(476/100, 200/100 −7 % → 손절 매도).
- 설치 뒤 확인(미검증): 008930 로트 수량 176·`reconcile_stuck` 해제·37→176 재진술 기록·`CORPORATE_ACTION_SUSPECTED` 0.

### R-3. 발견된 모멘텀 후보가 REST 테이프를 요청 — 커밋 4919b1900
#### 세부
- 증상: 11-02 국장 모멘텀 257 중 134 가 DISCOVERED 에 중앙값 461분(93 은 하루 종일 테이프에 없음, 96 은 16:52 부팅 때 OBSERVING), 다른 요청이 이미 잡던 123 은 2.7분. 10-30 도 같은 모양(127 1.3분 vs 174 552분).
- 원인: DISCOVERED → OBSERVING 은 '다음 뷰'에 넘어가는데(판정표 `o1`, 데이터 조건 없음), DISCOVERED 후보는 HOT 요청이 없어(`hot_set.rs`) 순위 목록 종목은 요청될 때까지 장중 뷰가 없음 — 다음 일봉 뷰는 장 마감 뒤.
- 고침: `candidate_reason` — 장중 모멘텀 범위의 DISCOVERED 후보는 관찰 단계와 같은 요청(ENTRY_NEAR_CANDIDATE, 관찰 등급, 진입선 없음 → REST 전용, 소켓 아님). 판정표·패키지 판본 무변경. 셋업 후보는 그대로.
- 시험: `hot_set::tests::a_discovered_momentum_candidate_claims_the_tape`; 맥 stock-host lib 1,055 통과(실패 1 = `supervisor::config` Windows 경로 시험, 이 변경과 무관), runner 66 · boot_discovery 4 통과.
- 설치 뒤 확인: 모멘텀 후보 생성→OBSERVING 지연 분포, 테이프 대상 수(406 → +약 130), 테이프 한 바퀴 시간.
- 정정(정민님께 보고): 앞서 '결함 3(현대글로비스·성광벤드 후속 후보 없음) = 손절폭 상한 부작용'은 틀림 — 10-29 판 교체 345 범위 중 324 는 후속 후보가 생겼고, 이 21 은 손절폭 거부 기록도 없이 새 판에서 감지 자체가 없었음.

### R-4. 공시 촉매 → 장중 모멘텀 후보 — 브랜치 wk/disc-seed 51db00709
#### 세부
- 근거: 11-02 국장 +10 % 이상 49 중 15 가 장 전 공시. 공시로 후보를 여는 경로 없음.
- 모양: 공시는 S11 모멘텀 후보를 '씨앗'으로만 염(같은 범위·같은 판정·같은 진입 규칙) — DISCOVERED → REST 테이프(R-3) → OBSERVING → 모멘텀 방아쇠(장 시작 구간 고점 돌파·VWAP 되찾기)가 발화해야 진입. 종목군 하한·종목 등급·자금 관문 그대로. AI 관문은 이 경로에 해당 없음(모멘텀 후보는 시나리오가 생길 때 AI 검수 대상이 아님 — 규칙 진입).
- 읽기: `LakeInputs::kr_filings_since` — DART 목록 폴(`events source=dart_list_poll`, 07:00–19:00 5분마다)에서 직전 정규장 마감 뒤 처음 본 공시, 최신 판, 종목코드 포함. 오늘 장 완료 전까지만(`seed_since`).
- 고르기: `catalyst_title` — 잠정(실적)·공급계약체결·투자판단관련주요경영사항·품목허가·자기주식취득결정·무상증자결정; 정정·취소·해지·철회·자회사·연장·유무상 제외; 커널 심각도 −40 이하(유상증자·CB/BW·감사의견 등) 제외. 종목당 가장 이른 공시 하나.
- 기록: 씨앗마다 한 번 `CATALYST_SEED` 로그(종목·접수번호·제목·처음 본 시각) — 측정 기준.
- 시험: 제목 판정, 종목당 한 씨앗, 씨앗 창.
- 저녁 공시(d8123ed22): 09:00 전 첫 폴이 하루 한 번 직전 평일까지의 날짜 목록도 읽음(월요일 = 금·토·일) — 19:00 뒤 접수분이 처음 보임 시각 = 그 아침. 표지 `disclosure_poll/KR_<날짜>.prior.json` 은 events 커밋 뒤에만. 그 날짜들의 목록 영수증은 쓰지 않음. 처음 본 시각 = 가장 이른 판의 시각(다시 읽어 바뀐 행이 옛 공시를 새 공시로 만들지 않음).
- 시험(맥): discovery 6 · runner 66 · boot_discovery 4 · runner_inputs 19(+kr_filings_since) · us_sec_disclosure 3 · liquidity_floor 9, 파이썬 폴 12.
- 남은 것: 미장 = 시장 전체 장전 공시 수집 없음 → 없음. 패키지 판본(S11 1.7.0)은 올리지 않음 — 씨앗은 러너 쪽 입력, 측정은 `CATALYST_SEED` 로.

### R-5. 카드 점수 내역 전부(A–D) — 분석 lake `card_day.v1` (작업자, 커밋 0b49c40ab..51695dbd4 → a9fa4d25b)
#### 세부
- 정민님 11-03 "C/D 점수 내역 저장 필요해?" → 필요(급등주가 왜 C/D 였는지 항목별로 봐야 카드 개선 가능), 운영 DB 말고 날짜별 파일.
- 데이터셋 `card_day` / `card_day.v1`, 분석 lake `market=<M>/date=<세션>`, 카드 × 항목 한 행(등급·점수·P/S/W·적용률·체제·종목 등급 + 항목 가중치·원값·f·상태·원인 코드).
- 기록 지점: 미리보기 카드(`refresh_list_previews`)·계획 카드(planner/starter), `note_of` 가 C/D 를 거르기 전. 후보 × 출처마다 처음 본 때와 등급·셋업·점수가 바뀐 때만.
- 커밋: 별도 스레드, 최대 15분마다(+종료 시), 틱 SQLite 거래 밖, 실패는 `CARD_DAY_COMMIT_REFUSED` 로그만(틱 무영향). 분석 lake 없으면 `CARD_DAY_OFF` 한 번.
- 자기 데이터셋의 대체된 세대만 15분 뒤 정리(현재 세대는 그대로) — 세대 누적(하루 ~48)을 막는 lake 표준 정리.
- 실가동 러너에서만 켜짐(준비 점검·배포 리허설 러너는 꺼짐 — 실 lake 오염 방지).
- 시험(맥): card_tape 6 · day_book 6 · plan 107 · runner_setups 2 · stock-lake schema·golden_manifest 13.

### R-6. 조건 무효화 C1–C4 — 기록 비교(사전 등록, 11-12 측정)
#### 세부
- 정민님 11-02 "무효화는 셋업 조건(거래량·대금·지표 변화율) 미달로, 가격은 손절선만" → 권장 = X 옆에 기록만 하고 같은 로트에서 비교. 정민님 11-03 "다 권장대로".
- 러너 판정표 행(x10 같은 `record(...)`)으로 넣지 않음: 판정표 지문이 바뀌어 패키지 재판본 필요, 열린 로트가 있어 설치 o 단계 거부. 네 규칙 모두 확정 일봉·주봉만 읽으므로 각 세션 마감 시점 기준으로 사후 계산해도 미래 정보가 섞이지 않음 → lake 일봉·지수·runtime 시나리오 사실로 계산하는 측정 스크립트로 비교.
- 규칙(고정):
  - C1 거래량·대금 — 돌파 셋업: 종가 < 피벗 이고 세션 거래량 < 20일 평균 × 1.0 이 2세션 연속이면 무효. 눌림 셋업: 종가 < 지지 밴드 하단 이고 거래량 ≥ 20일 평균 × 1.5(매도 쏠림)일 때만 무효(거래량 없는 이탈은 H 까지 허용).
  - C2 주봉 구조: 셋업을 만든 주봉 스윙 저점 아래에서 주봉 마감 → 무효(주봉 마감에만 판정).
  - C3 추세 변화율: 20일 이평 5세션 기울기 < 0 이고 종가 < 20일 이평 이 3세션 연속 → 무효.
  - C4 상대강도: 20세션 지수 대비 순위가 상위 30 % 에서 중앙값 아래로, 3세션 연속 → 무효.
  - 보유 시간 청산 없음(10-06 지시).
- 채택 기준(결과 전 고정): 10-29 새 배치(H = X − 1 ATR) 뒤 진입해 닫힌 로트에서, 비용 뺀 결과가 X 청산보다 나을 것, 각 규칙 n ≥ 20. 못 넘으면 X 유지.
- 남길 것: H 장중 터치 보호 매도와 우선순위, 진입 전 H 터치 시 후보 종료, 수량 = 1R ÷ (E − H), 킬·보호 기한.
- 측정일: 11-12(새 배치 로트 n 확인 뒤), 올린 손절(R-2 이전 측정 44 중 20) 재측정과 같은 날.

### R-7. AI 입력 묶음·지시문 저장 → Opus vs 로컬 모델 같은 입력 비교 — 커밋 c8c7120f2
#### 세부
- 정민님 11-03 "Opus 가 선정한 주식과 Ollama 가 선정한 주식 관점 비슷한지 · 어제 기록 그대로 넣으면 되지 않아?" → 저장소에 판정·이유(answer_json)는 있으나 입력 묶음은 해시(facts_hash)만, 묶음은 만드는 시점 시각을 읽음 → 어제 입력 재현 불가(다시 만들면 Opus 가 못 본 11-02 종가 등이 섞임).
- 고침: `ai_selection.sqlite` 에 `bundles`(facts_hash PK·종류·시장·세션·종목·셋업·저장 시각·원문, 묶음을 만든 직후 — 예산으로 못 부른 후보 포함)·`prompt_texts`(prompt_revision PK·지시문 JSON, 실행 시작 때). 추가 표만, 스키마 값 그대로. 쓰기 실패는 `AI_BUNDLE_NOT_KEPT`/`AI_PROMPTS_NOT_KEPT` 로그만.
- 시험(맥): report::select 35(+`a_bundle_and_the_prompts_are_kept_once`), clippy·fmt 깨끗.
- 비교(11-03 국장 마감 뒤): 08:14 묶음 → 로컬 모델(GPU RTX 5070 Ti 12GB; qwen3.5 9b 6.6GB 우선) 같은 지시문 → 판정 일치율·엇갈린 종목 이유·그날 주가 대조. 로컬 LLM 은 10-05 지시로 꺼져 있음 → 비교 동안만 켜고 끔.

### R-8. AI 선정 = Opus medium · 국장 장전 한 번 — 커밋 2855fb2fd
#### 세부
- 정민님 11-03 02:5x "오늘은 opus medium 으로 하고 예산 그대로 · 새벽에 국장 하지 말고 장전에 한 번, 미장도 장전에 한 번".
- 비용 근거(실측): Opus high 후보 1건 $0.24(11-02 검수 호출 83회 평균 입력 ~19k·출력 ~6.3k 토큰, 다시 쓰기 22 %) → medium 추정 $0.17~0.20(출력 30~50 % 감소 가정, 오늘 실측으로 확인).
- 설정: effort 시장 판독·후보 검수·PM = medium, insight(데스크 수동) high 유지, 하루 $10 그대로 — 저장소 설정이라 08:14 실행부터 바로 적용.
- 일정: 'STOCK AI select KR'(매일 21:30) 퇴역 — register-g4-tasks 의 퇴역 목록이 사용 안 함으로(XML 백업, 삭제 아님), 작업이 Administrators 소유라 06:31 설치 단계 l(관리자)이 처리. 설치 키 목록에서 ai_select_kr 제거. 국장 = 08:14 한 번(마감 08:25), 미장 = 22:06 KST(08:06 ET) 한 번 그대로.
- 위험: 아침 실행 하나가 실패하면 그날 국장 전부 규칙 진입(밤 실행 받침 없음). 11-02 아침 실행 45건 3분.
- 시험: 맥 report:: 80 통과(저장소 설정의 세 종류 = medium 단언), register 모의 실행 SAME 5 · "-Apply would disable it".

### R-9. 장전 지정가 자리 = 진입가 1.5 ATR 안 먼저 — 커밋 9b59675a7·b5d41f330
#### 세부
- 증상: 자리(시장당 5)를 standing order(등급·섹터·점수)로만 배정 → 11-02 화면의 −10.00 %·−8.32 % 같은 먼 진입가가 자리를 잡고 하루 종일 미체결.
- 고침: `resting_rank` 가 최근 완료 D1 종가에서 E 까지 1.5 ATR 안(`hot_set::atr_milli` ≤ 1,500)을 앞에, 나머지를 뒤에(각각 standing order, 안정 정렬). 거리 모름 = 뒤쪽 = 예전 순서. 거절·추가 없음.
- 시험: `an_entry_within_one_and_a_half_atr_is_within_reach`; 맥 runner 66 · runner_seam 36 · runner_setups 25 · starter_ladder 55 · plan 108.

### R-10. 종목 등급 = 정기 배치 기록만 관문에 — 커밋 13aa1be44
#### 세부
- 원인(L-6 복기): 11-01 이후 등급 변경 4건 전부 news_tone(단어 목록 헤드라인 점수, 표 1/6 · 미장 아는 항목 기준 23 %), 가격 0건. 팔란티어 A→B = 11-02 12:21 ET 데스크 종목분석 요청 재채점을 러너가 최신 기록으로 채택 → 미장 S·A 관문 밖. 날짜 파일이 이름당 최신 기록 하나라 요청이 배치 기록을 덮음.
- 고침: `grade_inputs::TRIGGER_BATCH`; `write_records` 는 같은 날 배치 기록을 요청이 못 덮음(배치 없는 이름의 요청은 기록); 러너 `grade_record`·AI 후보 `grade_records` 는 배치 기록만.
- 시험: grade_inputs 4(배치 유지·다른 이름 요청 기록 단언) · junk_story 6 · report 80 · runner_inputs 19 · runner 66 · plan 108.
- 남은 결정(D2): 뉴스 톤 비중(미장 23 %)·AI 묶음에 같은 뉴스 넣기.

### R-11. 미장 등급 뉴스 비중 ↓ · 미장 AI 묶음에 등급 뉴스(GN-) — 작업자 b3aad5a6a..27cf15c69 → 8144b074a..da06a7d91 (L-7, 아침 설치에 합침)
#### 세부
- 미장 전용 등급표 `GRADE_US`(ppm): 실적 성장 242,424 · 서프라이즈 181,818 · 촉매 181,818 · 테마 181,818 · 순매수 121,212 · 뉴스 90,910 — 옛 표의 뉴스만 절반(2/9:1/6:1/6:1/6:1/9:1/12). 미장은 아는 항목 4개라 뉴스 비중 23.1 % → 13.0 %. 국장 표 그대로.
- 판본 `stock-grade.2026-11-03.1` · `grade-inputs.2026-11-03.1`; `grade_story` 가 시장을 받음(러너 카드·보유 로트·등급 채움 모두 같은 표). `record_is_current` = 기록의 표가 시장의 현재 표일 때만 판정 → 미장 옛 기록은 설치 뒤 판정 안 함, 20:45 스토리 실행·22:00 등급 채움부터 새 표.
- 패키지 지문·설치 관문에 등급 규칙 없음(fingerprint/abi/freeze/lower 미참조) → 재판본 없음.
- AI 묶음 `GN-`(FACTS_REVISION ai-facts.2026-11-03.1): 미장 = 등급이 읽는 Finnhub 행으로 3일 호재·악재·중립 수 + 최근 제목 15개(날짜·어조·출처·URL), 없으면 이유(NEWS_NOT_COLLECTED·READ_STALE·GRADE_NEWS_UNREADABLE). 지시문 한 줄(prompt_revision 바뀜 — 어제 저녁 지시문 변경으로 어차피 거의 전부 재검수라 추가 비용 거의 없음).
- 시험(맥 합친 머리 da06a7d91): stock-host lib 1,067(실패 1 = 맥 전용 supervisor) · plan 108 · runner_inputs 19 · manage 230 · starter_ladder 55 · runner 66 · runner_setups 25 · runner_seam 36 · invalidation_model 51 · setup_discovery 13 · boot_discovery 4 · scan 49 · strategy/features/reasons/lake 956 · analysis 364.
- 묶음 빈칸 조사(Part C): 미장 consensus 14/40 · news 7(이제 GN-) · shorting 7 · disclosures 6; 국장 segments 15/35 · news 12(약관상 불가) · consensus 8. 소음: 묶음이 담지 않는 칸(nport·dividends·relations)의 빠짐 줄이 모델에 감 → 다음 정리.

### R-12. 국장 뉴스(네이버 파생) AI 입력 제외 — 약관 K1 2.3
#### 세부
- 국장 저장 분석의 뉴스 어조 수(NEWS-TONE-*)가 AI 선정·데스크 해설 묶음에 들어가고 있었음 — 네이버 검색 API 약관 2.3 '데이터(가공·파생물 포함)를 AI 에 입력' 금지.
- 고침: `report/bundle/sections/risks.rs` — KR 은 어조 행·뉴스 제목 행 없음, news 칸 = NOT_AN_AI_INPUT(사유). 미장(Finnhub) 그대로.

### R-13. AI 문장에 셋업 코드 금지 — 저장 전 이름으로 (리드 11-03 저녁)
#### 세부
- 증상: 국장 11-03 시장 판독 "돌파 추격(PB_BRK)은 피하고 지지 띠 분할 매수(PB_PULL)와 이탈 실패 회복(PB_REV)만…" — 지시문이 영어 코드를 막는데도 괄호로 붙임.
- 고침: 시장 판독 · 후보 검수 · 데스크 해설의 정리 단계(`settle_*`)가 저장 전에 코드만 든 괄호는 빼고(앞 말이 이미 이름), 맨 코드는 `SETUP_NAMES` 의 짧은 이름으로(`PB_PULL` → 눌림 매수). 코드 = A–Z·0–9·_ 한 덩이 전체라 `PB_BRK_PB` 안의 `PB_BRK` 를 잘못 바꾸지 않음. `favored_setups[].setup` 칸은 코드 그대로. 메모 `SETUP_CODES_NAMED`. 시장 판독 지시문에 한 줄(prompt_revision 바뀜). 검사기 `ai-selection-checker.2026-11-04.1`.

### R-14. D8 — 조정 무효인 조건부 최종 = 관심 (정민님 11-03 "권장대로", OVERHAUL-1103 O-14 (a))
#### 세부
- 사례: 039200 S10 스프링 — AI 가 '진입 36,000 으로 낮춤' 조건으로 최종, 검사기가 무효선 여유 0.42 ATR 로 거부 → 원래 E 로 매수(X 아래 2.4 % 체결).
- 고침: `adjust::demotion` — 최종이고 조정이 매매 가격(E · X · H)을 움직였고 그 조정이 원래 시나리오(`adjust::own`, KEEP 검사)에 없던 실패를 새로 만들면 러너 파일에 `WATCH`(사유 `AI_ADJUST_INVALID`, 계약 상수 `ai_selection.rs`, 레지스트리 gate.toml). 목표만 고른 조정 · 시나리오 자체가 이미 가진 실패(오늘 ATR 로 E−X < 1 ATR)는 강등 안 함.
- 영향 실측(운영 저장소 11-02~03 검수, 읽기 전용): 넓은 규칙(조정 무효면 모두)이면 국장 11-03 최종 54 중 20, 그중 6 은 AI 가 E·X 를 안 움직였는데 시나리오 자체 X 여유 미달(029460 · 499790 등)이거나 목표만 고름 → 좁힌 규칙: 국장 11-03 54 중 14(26 %) · 국장 11-02 9 중 1 · 미장 11-02 7 중 1, 전부 E 를 낮춰 X 여유 1 ATR 을 깸(039200 포함). 저장소는 AI 판정(FINAL) 그대로 + `answer.demotion{from,to,cause,failures}` + 검사 메모. 파일에 쓰는 판정은 `verdict_grade`(새 검수·재사용 모두). 좁히기만.
- P1-9 측정: 머리 `demoted{AI_ADJUST_INVALID: n}`(저장소 `demotion.cause`), 관찰은 러너가 받은 WATCH 로 잼. 데스크 `ui.ai_measure.v1` 머리에 `demoted`.
- 남는 것(다른 작업자 파일): 데스크 AI 탭 `runtime/ai_selection.rs` 는 저장 FINAL·파일 WATCH 를 'PM 강등'(`demoted_by_pm`)으로 보임 → `answer.demotion.cause` 를 읽어 '조정 무효로 관심'으로 표시해야 함. 측정 화면(pages/auto)의 `demoted` 표시도.

### L-6 결과 — B등급 복기(11-03 05시)
- 닫힌 로트 48: B 11건 3승 −1.27 % · S·A 12건 1승 −4.41 % · B+C 21건 8승 −0.50 %. 후보 1세션 초과수익 등급별 ±0.6 %p(구분 없음), 3세션 카드 A/B 안 S·A − B ≈ +1.8 %p(세션 2~3·t 1.6~1.8, 유의 아님). 카드 등급 단독 구분 없음. 조합만 신호(종목 S·A × 카드 A/B +, × 카드 C/D −; 칸 n 9~46). 국장 등급 없음 일관 −.
- 권장(D1): 합친 등급은 관문 말고 측정으로 사전 등록 — 주지표 x3(비용 0.33 % 차감), 합친 S·A − 합친 B ≥ +1 %p, 그룹당 ≈150·진입 세션 ≥20·세션 부호 15/20 → 국장 약 12-01 판정. 그 전 국장 S·A·B 관문 그대로.
- 11-02 국장 카드 B·종목 B 43종목 시가→종가 +4.15 %(전부 상승, 시장 대비 +1.02 %p) — 국장 B 신규 진입 0건(어제 고친 B 자리·멈춘 신호).

## 11-03 새벽 정민님 결정 — 목록·등급·장중 AI (설치 20261103a 뒤 진행, 권장대로)
정민님 03:4x "권장대로 하자 · 내 판단이 틀릴 수도 있으니 항상 비판적으로, 더 좋은 방향 제시". 각 태스크는 시작 때 `#### 세부`(코드 읽은 뒤)를 먼저 적는다.

### L-1. 후보 / 워치리스트 (서버가 정함, 화면은 투영)
- 워치리스트 = 자동매매 대상(합친 등급 S·A·B, L-2)이고 셋업이 무효화 전인 종목. 후보 = 워치리스트 중 진입가 1.5 ATR 안(매 틱 계산, 장중 포함, 경계 0.2 ATR 여유) + 오늘 AI 최종.
- 실시간 감시 칸(지금 1 ATR)·장전 지정가 자리·AI 검수 순서 = 같은 기준. 자리 순서 = AI 최종 → 규칙 → 카드 점수.
- 관찰 목록(자동매매 대상 밖) 화면에서 없앰. 관심종목 = 정민님 수동, 워치리스트 = 봇.
#### 세부
- 원천 = 후보 장부 `ui.ai_selection.v1`(`surface_http/runtime/ai_selection.rs`) 행마다 `list` · `entry_distance_atr_milli` · `atr`(·`atr_day`) · `ai_verdict`, `counts.lists {candidate, watchlist}`. 화면은 고르기만.
- 워치리스트 `WATCHLIST` = 행의 대표 셋업 단계가 `OBSERVE` 가 아님 — 그 판정이 이미 러너 규칙 그대로: 종목 등급 관문(`candidates::reviewed_grades` = 국장 S·A·B, 미장 S·A — 러너 자리 `seat_admits_stock_grade` 와 같은 집합), 이 세션 A/B 카드 행 + 시나리오, 러너 후보가 열려 있음(CLOSED = 무효화·만료·구조 상실 등 종결 전부 빠짐). 등급 기준을 새로 쓰지 않음. L-2 합친 등급은 '통과 전엔 표시만'이라 관문에 넣지 않음.
- 후보 `CANDIDATE` = 워치리스트 중 |현재가 − E| ≤ 1.5 ATR(`RESTING_REACH_ATR_MILLI` = 러너 장전 자리 기준을 그대로 import). 0.2 ATR 여유 = 러너가 이미 자리를 준 이름(진입 `TRIGGERED` = 지정가 계획됨 · `ORDER_PENDING`)만 1.7 까지 후보 유지 — 서버는 상태를 들지 않으므로 '직전에 후보였나'가 아니라 러너 상태로 판정. 요청마다 계산(장중 포함, 1분 박자).
- 거리 = (현재가 − E) ÷ ATR × 1000, 부호 있음(+ = 현재가가 E 위; 기존 `entry_distance_bp` 는 (E − 현재가) ÷ 현재가 라 부호 반대 — 화면 %는 ATR 칸과 같은 방향으로 뒤집어 씀). 반올림 = 러너 `hot_set::atr_milli`. 현재가 = 데스크 시세(실시간 → 스윕 → 보유 체결 → 직전 완료 일봉 종가). 러너 자리 판정은 직전 완료 일봉 종가 기준이라 장중엔 값이 다를 수 있음(화면은 매 틱, 러너 자리는 장전 일괄).
- ATR = 러너 `FEATURE.atr_14` 와 같은 계산(`wilder_atr(D1, 14)` → 사실 값 왕복, `scenario::feature_atr`)을 lake 완료 일봉 최근 120개(데스크 월 색인)로 다시 계산(`Book::d1_atr`). 차이: 러너는 분할·역분할 구간이 있는 레인을 가격 기준 뷰(역조정)로 읽음 — 그런 레인만 다를 수 있음, 시작점 영향 (13/14)^105 < 0.05 %. ATR 없음(일봉 부족·월 색인 데우는 중) = 워치리스트 + 사유, 절대 후보 아님. ATR 은 워치리스트 행만 읽음.
- AI 판정 = 열(`ai_verdict` FINAL·WATCH·REJECT·RULE·NONE), 목록이 아님 — 진입가에서 먼 최종 후보는 워치리스트(정민님 확인). 보유(`HELD`)·주문·신호·관문 거절 행도 단계가 OBSERVE 가 아니므로 목록에 남음(상태 칸이 말함).
- 순서(각 목록 안) = AI 최종(순위) → 규칙 진입 → 나머지, 같으면 카드 점수 높은 순 → 종목 등급 → 키.
- 목록 밖(`list` null + `list_blank_reason` = '자동매매 대상 밖 — 대표 셋업이 기다리는 것')은 답에 남김: 브리핑 오늘 후보·종목 화면 후보 칸이 같은 행을 읽음.
- 검색식만 걸린 행(origin SCAN, 11-03 관찰 650 의 대부분)은 장부에서 뺌 — 셋업 화면(`/discover/setups`)이 보여 줌. 미장 장부가 여러 쪽(1MB 봉투)으로 나뉘던 원인 제거, 장부가 셋업 화면 계산을 매 분 다시 부르지 않음. `scan` 칸은 SKIPPED + 사유로 남김(파서 호환).
- 시험(맥): 분류 순수 함수(1.4 ATR 후보 · −2.0 워치 · 1.5/1.6 경계 · 자리 받은 1.7 · ATR 없음 워치 · OBSERVE 는 거리와 무관하게 null), 등급 C → null, 종결(CLOSED) → null, ATR 없음 → 워치리스트 + 사유, 순서(규칙 → AI 관심 → 카드 점수).

### L-2. 합친 등급 = 종목 등급 × 셋업(카드) 등급 → S/A/B 만 자동매매
- 정의(행렬 또는 점수 합)는 B등급 복기(진행 중) 결과로 제안 → 과거 후보 1/3/5세션 성과로 검증 → 사전 등록 기준 통과 시 관문 교체. 통과 전엔 표시만.
- 비판 메모: 10-23~28 재측정·닫힌 로트 모두 종목 등급 S/A 가 B 보다 낫다는 증거 없음(로트 S+A 승 1/10 −3.64 % vs B+C 승 8/19 +0.08 %). 약한 신호 둘을 합친다고 강해지지 않음 → 검증 먼저.

### L-3. 꿀종목 = 매일 종목 등급 S 누적 + 그 종목의 셋업 등급 표시
- 종목 등급 + 셋업 등급(있으면 셋업 이름·진입까지 거리, 없으면 '셋업 없음')을 같이 → 살 만한 자리인지 판단용. 데스크에 안 뜨는 원인 확인·복구.
#### 세부
- 정민님 원문(11-03 03:4x): "지금 보면 꿀종목도 데스크에 안뜨거든? 매일 장에서 나온 S등급 애들 거따 쌓아가면 … 꿀종목은 종목 자체의 등급으로 판단 … 자동매매할 때는 종목 자체등급 + 셋업 등급 … 셋업등급도 표시는 해줘야할듯".
- 원인 1(주원인, 뜻이 다름): 지금 꿀종목 = 스토리 런의 **회사 등급** S(`scrin_honey`, `honey.2026-10-27.2`, HONEY 표: 이익 성장·현금 품질·공시 촉매·내부자·악재 없음). 자동매매·후보 화면의 **종목 등급**(`stock-grade.*`, GRADE/GRADE_US 표: 이익 성장·서프라이즈·촉매·테마·순매수·뉴스)과 다른 등급. 실측(11-03 18시): 배치 종목 등급 S 국장 4종목 중 036570·259960, 미장 7종목 중 BRK.B·CDNA·CHYM·CLOV·COLM·EL 이 꿀종목에 없음.
- 원인 2(빈 화면·깜빡임): 행 경로(`/api/v1/screener/rows`)가 빌드 시각으로 이름 붙인 마지막 빌드만 줌. 틱이 화면 빌드 직후 행을 바꾸고 주제는 틱 끝에 게시 → 주제가 이름 댄 빌드를 행 경로가 이미 버림 → 화면 `allRows` null → 골격. 실측: 데스크 서버(9120) GET 으로 주제가 바뀔 때마다 바로 행을 받아 보니 20번 중 3번 불일치(15 %), 주제는 행보다 7초 이상 늦게 게시. 같은 행도 러너 틱마다 새 이름이라 주제가 바뀔 때마다 행을 다시 받으며 골격이 깜빡임.
- 고침 1(경합, 이번 커밋): 빌드 이름 = 행 내용 SHA-256 앞 8바이트(`screener-<hex>`, 같은 행 = 같은 이름) · 서버가 최근 빌드 3개 보관(`KeptScreener`) · 요청 `snapshot` 이 보관 중이면 그 빌드, 아니면 최신. 화면은 그대로. 시험 `the_rows_route_serves_the_build_a_topic_names`.
- 고침 2(원천 교체): 목록 = `data/state/grade_inputs/<M>-<날짜>.records.json` 배치 기록(관문이 읽는 그날 종목 등급, R-10) 중 한 번이라도 S 였던 이름 누적. 행 = 지금 종목 등급(최신 배치 기록의 등급·점수·근거 범위·표 GRADE/GRADE_US·날짜) · S 첫날·마지막 날·S 였던 날 수 · 셋업(러너 최근 세션 `candidate_day`: A/B = 등급·점수·셋업·전략, C/D = 글자만 — `candidate_day` 에 C/D 점수 없음, `card_day` 는 연구 파일) · 진입까지 거리(러너 HOT 문서 `hot_demand.v1` 의 후보 줄 `distance_atr_milli` 최솟값 = |최신 완료 종가 − 진입선| ÷ ATR, 문서를 쓸 때마다 다시 계산, 그 전략) · 셋업이 없으면 '셋업 없음'. 회사 항목 열·꼬리표·가격 위치는 회사 등급 전용이라 뺌.
- 판단 메모: 배치 기록은 그날 A/B 카드가 있던 이름만 매김 → 처음 쌓일 땐 늘 셋업이 있고, 셋업이 꺼진 뒤에도 목록에 남아 '셋업 없음'으로 보임(누적의 뜻). 카드 등급에 S 는 없음(러너 글자 A~D 그대로, "S~D" 는 종목 등급 쪽). 미장 11-03 이전 기록은 옛 표(GRADE, 뉴스 1/6) — 행에 표 코드를 싣고 넣음(빼면 미장은 오늘 22:00 까지 빈 목록). 국장·미장 모두 L-6 대로 S 의 우위는 아직 증거 없음 — 목록은 판단 보조이지 매매 신호 아님.
- 남는 것(리드 판단): 회사 등급 생산자(스토리 런 `scrin_honey`)는 데스크 목록에서 빠지면 읽는 곳이 종목분석 쪽만 남는지 확인 뒤 정리 여부 결정.

### L-4. 장중 AI 짧은 판정 — 정민님 11-03 04:3x 보류: 장중 진입은 규칙만, 2주 기록 뒤 사용 여부 결정 (권장 ① = 판정만 기록, 매매 영향 0, 승인)
- 워치리스트 → 후보로 올라오는 순간(그날 AI 판정 없거나 관심): 짧은 상황 묶음(현재가·진입가 거리·당일 거래량·지수·당일 공시)으로 허락/대기 + 한 줄. 늦거나 답 없으면 규칙(AI_FALLBACK_RULE). 진입만, 보호 청산 무관. AGENTS §3 AI 역할에 '장중 진입 확인(좁히기만)' 추가(정민님 지시).
- 모델 결정 전 가벼운 비교: Sonnet 5.5 high vs 로컬 모델 1개 — 같은 묶음(R-7 저장분)으로 비용·시간·판정 타당성(그날 주가 대조).
- 조건 메뉴(AI 가 조건을 골라 코드로 실행)는 만들지 않음 — 정민님 "모든 걸 다 할 필요 없다".

### L-5. 데스크 화면 (디자인 절차: 레퍼런스 → 시안)
- 목록: 탭 후보/워치리스트, 열 = AI 판정(최종·관심·반려·규칙·없음) · 종목 등급 · 셋업 등급(S~D + 점수) · 진입까지 거리(ATR). 우측 패널 → 종목분석 버튼.
- 종목분석: 시나리오 블록 위로, 같은 진입·무효·손절 줄 합치기(전략 꼬리표; 원인 = 같은 셋업을 전략 3개가 각각 그림), 막힌 이유 표시(예: 팔란티어 AI 최종 · 등급 A→B 로 진입 안 함), 원천 없는 '오늘 수급' 박스 삭제, 봇 셋업 위·그 밖 셋업 접기, 셋업 상세는 차트 깃발 팝업(폰 = 시트).
#### 세부
- 이번 범위 = 자동매매 › 후보 목록 화면(`CandidatesTab.svelte` · `candidates.ts` · 파서 `aiSelection.ts`) + 오른쪽 패널의 [종목분석] 단추. 종목분석 화면 항목(시나리오 위로·줄 합치기·막힌 이유·오늘 수급 삭제·셋업 접기·깃발 팝업)은 이 작업 밖 — 따로.
- 탭 = 후보 N · 워치리스트 M(서버 `counts.lists`), 옛 탭(최종 후보·규칙 진입·AI 관심·제외·관찰) 없앰. 주소 `?g=cand|watch`, 옛 값(final·rule·watch·reject·observe)은 cand 로.
- 열 = 종목 · AI 판정(최종 N위·관심·반려·규칙·없음 — 서버 `ai_verdict`) · 종목 등급 · 셋업 등급(S~D + 점수) · 진입까지(ATR, 옆에 작은 %) · 진입가 · 현재가 · 상태. 폰 = 같은 두 탭, PhoneRow(이름 · 코드 | 거리 ATR, 작은 줄 = AI 판정 · 종목 등급 · 셋업 등급).
- 맨 위 한 줄 = "후보 N · 워치리스트 M · AI 분석 시각 · 시장 판독 요지". 새 시각 양식 없음(기존 표·폰 문법).
- '반려' = 화면 말(용어집 새 키) — 브리핑·종목 화면이 쓰는 `aiGrade`(제외) 는 그대로.

### L-7. 미장 뉴스 비중 ↓ · AI 가 뉴스 포함 최대한 많은 정보로 (정민님 11-03 04:3x, 저녁 설치)
- 미장 종목 등급: news_tone 비중을 낮춤(지금 아는 4항목 중 23 %) — 규칙 판본 올림(`stock-grade.2026-11-03.x`), 그날부터 합친 등급 측정 기준선.
- AI 입력: 뉴스가 '저장된 종목 분석 문서'에서만 와서 대부분 NEWS_EMPTY → 등급이 쓰는 뉴스 행을 그대로 묶음에. 묶음에서 자주 비는 칸 전수 점검·보강(범위 a: 공개 자료·봇 셋업만).
- 설치: 국장 마감(15:40) 뒤 · 미장 등급 갱신(22:00 KST) 전.
#### 세부
- 확인(11-03 18시): 본체는 R-11(8144b074a..da06a7d91)로 이미 구현돼 오늘 설치본(deploy-20261103b, release c6103908f)에 가동 중 — 미장 `GRADE_US` 뉴스 90,910 ppm(1/12, 아는 4항목 기준 23.1 % → 13.0 %) · `stock-grade.2026-11-03.1` · 묶음 `GN-`. 다시 올리지 않음(판본을 또 올리면 오늘 밤 22:00 첫 새 표 기록부터 `record_is_current` 가 어긋남). 등급 규칙은 패키지 지문·설치 관문 밖(R-11, `packages.rs`·fingerprint 에 `stock-grade.` 없음 재확인).
- 비중 측정: 보류. 방법 = 배치 등급 기록(`grade_inputs/<M>-<날짜>.records.json`)의 news_tone 상태·등급 변동 × 다음 1/3 세션 초과수익(D1). 현재 표본 = 미장 배치 4일(10-28~31, 기록 572·S 7), 새 표 기록 0 → 유의 판단 불가. 새 표 2주(≈10 세션) 뒤 맥에서 측정. 그 전엔 1/12 유지(근거 = L-6 복기의 등급 변경 4건 전부 뉴스 단독 사유, 가격 0건).
- 소음 정리(이번 커밋): 묶음이 아예 싣지 않는 보고서 입력(dividends · nport · ownership · peers · relations · valuation_history — `keep` 이 항목을 하나도 받지 않음)의 빠짐 줄을 `missing` 에서 뺌(`NOT_CARRIED`, statements 는 financials_* 가 실려 남김). FACTS_REVISION `ai-facts.2026-11-04.1`. 시험 `an_input_the_facts_never_carry_states_no_missing_line`.
- 빈칸 실측(11-03 19시, 운영 `ai_selection.sqlite` 검수 행의 `missing_inputs` 읽기 전용 — 국장 104 · 미장 56, 11-02~03): 싣지 않는 입력의 소음 = 국장 dividends 100 · relations 78 · peers 3, 미장 nport 56 · dividends 28 · relations 27(이번 커밋으로 뺌) · 미장 dilution `DILUTION_LEDGER_NOT_PRODUCED` 56/56(국장 전용 원장 — 구조상 해당 없음, `NOT_APPLICABLE_CAUSES` 로 뺌). 실제 빈칸: 국장 dilution `DILUTION_NOT_FETCHED` 77/104(희석 원장이 관심·리포트 종목만 수집) · segments 56/104(대부분 `SEGMENTS_UNTAGGED` — 사업보고서 부문 주석에 XBRL 태그 없음) · consensus 21/104 · news 24(11-02 실행 — R-12 뒤 약관상 NOT_AN_AI_INPUT) · risk_factors 13; 미장 consensus 19/56 · shorting 11/56 · disclosures 9/56 · news 10(R-11 GN- 로 대체) · relations·segments·risk_factors 각 5(550일 안 10-K 없음).
- 보강 판단: consensus(국장 KIS 추정실적 · 미장 Alpha Vantage 7일 순환 — 생산 범위 밖 이름)·dilution(국장 수집 범위)·segments(원천에 태그 없음)는 서버가 가진 자료로 못 채움 = 수집 범위를 후보 이름까지 넓히는 수집 작업 몫. 미장 shorting · disclosures 는 깊은 분석 문서가 없는 이름이 빈 것 — 같은 생산기(`company_us::short` 의 us_shint · SEC 목록)를 묶음 시점에 직접 읽으면 채울 수 있음(다음 태스크로 제안: 묶음 3개 동시 · 후보 60개에 lake 읽기 비용 측정 먼저). 싣지 않는 입력 중 실을 후보(ownership · peers · dividends)는 토큰 비용 결정이라 리드 판단.
- 미장 채움(리드 11-03 저녁 승인, wk/ovh-p2): AI 묶음(`bundle::build_assembling` — 후보 검수 · 데스크 해설)만, 저장 깊은 분석이 없는 미장 이름은 그 시점에 같은 생산기(`stock_analysis::company_us::assemble`, `stock-analysis company-us` 가 저장하는 문서)로 문서를 조립해 읽음(저장 안 함, 조립 실패 = 예전처럼 문서 없음). 공매도 잔고 · 공시 목록 · 뉴스 등 그 생산기의 절이 채워짐. 데스크 요청 경로 · 리포트 작업자는 그대로. FACTS_REVISION `ai-facts.2026-11-04.2`. 조립 비용은 맥에 lake 가 없어 미측정 — 내일 22:06 미장 실행 로그의 묶음 시간으로 확인.
- 조립 예산(리드 11-03 밤, wk/ovh-p3): 이름당 3 s · 실행당 120 s(`AssembleBudget::run`, 이름이 몫을 먼저 잡고 남은 만큼 돌려줌 — 동시 실행도 합계를 못 넘음). 조립기(`company_us::assemble_until`)는 D1 읽기 전과 절마다 시계를 읽고 넘으면 그 자리에서 `None` 으로 돌아옴 — 넘친 일이 호출 뒤에 남지 않음(초과는 최대 절 하나 읽는 시간). 넘거나 예산을 다 쓴 이름 = 문서 없이 읽음 + 빠짐 줄 `deep_document: AI_FACTS_ASSEMBLE_TIMEOUT …`(실패는 `AI_FACTS_ASSEMBLE_FAILED`), 묶음은 그대로 만듦. 이름마다 `AI_FACTS_ASSEMBLE {symbol, outcome, ms, budget_left_ms}` 로그 — 22:06 실행이 측정값.

### L-8. 카드(셋업) 점수 개선 — 측정부터 (정민님 11-03 "권장대로")
- 근거(11-02 급등주 C/D 복기): 200일선 줄 국장 81 % 가 0 · 공시 촉매 97 % 0 · 투매 거래량 A/B 반전 카드 73 % 0 — 구분력 없는 줄이 모두를 깎음. D3·E4(하락 추세 지지)를 상승추세 눌림 표로 채점. 같은 날 A/B 1.7 % · C 1.8 % · D 2.2 %.
- 할 것(card_day 로, 사전 등록 뒤 적용): ① 200일선 줄 시장 대비 상대값 ② D3·E4 자기 표 ③ 거의 상수인 줄 제거 ④ 장중 모멘텀(S11) 카드도 card_day 에 ⑤ +10 % 종목별 막힌 관문 깔때기 표.
- P(셋업 부합)만 재측정(11-03 05시): 구분 없음이나 C/D 행의 P 부재(잘림)·S 와의 충돌 편향으로 판단 불가 → card_day 로 재측정.

### L-6. 복기 (11-03 새벽, 완료 — 결과는 R-10·L-6 결과·D1~D4)
- B등급 성과(닫힌 로트·후보 1/3/5세션, 종목 × 카드 행렬) · AI 검수 뒤 종목 등급이 바뀌는 이유(팔란티어 A→B, 전수) · 11-02 급등주 중 카드 C/D 9종목의 원인(무엇이 끌어내렸나). C/D 카드 내역 파일(card_day)은 유지.

## 의존 순서
P0(전부 독립, 병렬 가능하나 cargo 는 맥 1개씩) → P1-1 → P1-2 → P1-3 → P1-4 → P1-5 → P1-6·P1-7·P1-8 → P1-9 → P1-10(설치). P2-0·P2-1 은 P0 와 나란히 시작, P2-2 는 P1-2·P1-5 뒤, P2-3 은 P1-4 뒤. P3 는 P0-9 기준선 뒤 아무 때나.

## Verification
| 무엇 | 명령 | 기대 |
|---|---|---|
| Rust 시험·clippy | `bash /c/t/mac-slots/macrun.sh desk1101-<task> <worktree> <branch> "cargo test -p stock-host <filter>" "cargo clippy -p stock-host --all-targets -- -D warnings"` | `EXIT 0` 두 줄, 실패 시험 0 |
| UI 시험 | `bash /c/t/mac-slots/macrun.sh desk1101-ui <worktree> <branch> "UI:pnpm vitest run"` | `EXIT 0` |
| 범위 (a) | `cargo test -p stock-host report_bundle_forbidden_keys` (시험 이름은 P0-6 에서 만듦) | 금지 키 0 |
| AI 관문 | `cargo test -p stock-host ai_selection_gate` (시험 이름은 P1-5 에서 만듦) | 6사례 통과 |
| 데스크 실화면 | `MSYS_NO_PATHCONV=1 node scripts/ops/desk_shot.mjs 9333 <out> <name> 1707 950 0 30000 /auto` 외 4폭 | `sw == cw`(가로 넘침 0), 금지 문구 0 |
| 데스크 응답 | `data/state/logs/desk/serve-<date>.log` SLOW 집계 | P0-9 수락 수치 |
| 설치 | `C:\stock\logs\deploy-<stamp>.log` 끝 | `ok = true`, `done exit 0` |
| 장전 AI 배치 | `ai_selection.v1` 국장·미장 | 사흘 연속 `status = COMPLETE`, 마감 전 `produced_at_us` |
| 비용 | `report_requests.sqlite` usage(읽기 전용) | 일 합계 ≤ $10 |

## Self-Review
**Coverage (스펙 → 태스크)**
| DESK-1101 | 태스크 |
|---|---|
| §1 결정 1–7 | P1-5 · P1-6 · P1-7 · P1-8 · P0-9 |
| §2-1 P1–P7 | P1-2 · P0-4 · P1-1 · P0-3 · P1-9 |
| §2-2 C1–C5 | P1-4 · P0-5 · P2-4 · P2-3 · P0-6 |
| §2-3 E1–E8 | P0-1 · P0-2 · P0-9 · P2-7 · P2-3 · P0-8 · P2-5 · P2-3a |
| §2-4 U1–U5 | P2-7 · P2-6 · P2-5 |
| §2-5 S1–S11 | P3-1–P3-6 · P0-7 · P0-11 |
| §3 파이프라인 | P1-1 – P1-6 |
| §4 AI | P1-3 – P1-9 |
| §5 화면 | P2-0 – P2-7 |
| §6 0단계 | P0-0 – P0-11 |
| §7 최적화 | P3 |
빈칸 0.
**플레이스홀더**: `TBD`·`TODO`·`나중에` 0건(`grep -nE "TBD|TODO|나중에" plan/impl/DESK-1101-RUN.md` 0). 코드 수준 세부는 착수 시 태스크 아래 `#### 세부` 로 추가한다는 규칙이 이 계획의 구조다.
**이름 일치**: `FINAL/WATCH/REJECT` · `ai_selection.v1` · `GATE_AI_NOT_FINAL` · `AI_FALLBACK_RULE` · `stock_grade_day` · `LevelMenu` 는 I-1–I-5 와 태스크에서 같은 철자.
