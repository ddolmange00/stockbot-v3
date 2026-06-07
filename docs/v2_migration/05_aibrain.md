# 05 — aibrain 자가발전 + 데이터베이스 시스템 매핑 → STOCKBOT_V3 적응안

> 작성 2026-06-07. 대상: `/Users/ljm/aibrain`(master SSOT) + `/Users/ljm/CRYPTO_PROJECT/aibrain`(설치본) + `scripts/aibrain_*.py`.
> 목적: 대표님 목표 "완벽한 자가발전 및 데이터베이스 시스템"을 위해 aibrain의 **self-improvement 루프 + DB(영속)** 를
> V3에 **복사가 아니라 적응**해 이식. 읽기 전용 감사 + 본 문서 1개만 작성.
> Codex(gpt-5.5, high, read-only) 교차검증 1회 완료 — 검증/채택/기각 §7.

---

## 0. 한 줄 결론

aibrain은 **SQLite가 없는 "파일이 곧 DB"인 거버넌스 OODA 뇌**다. DB = ①YAML-frontmatter backlog item, ②append-only
JSONL 원장(특히 hash-chain META_LOG), ③per-cycle JOURNAL, ④재검증 메타 달린 MEMORY 캐시, ⑤Obsidian Dataview로
쿼리되는 knowledge/ideas 노트. 자가발전은 **세션이 기동될 때 돌아가는 에이전트 OODA 사이클**(cron 아님)이며, 핵심 안전
장치는 `aibrain_validate_state.py`라는 **기계 강제 검증기**가 매 boot/commit에 불변식을 깨뜨려 "선언≠집행" 갭을 닫는 것.

**V3 권고**: SQLite를 control-plane(뇌)에 도입하지 **말 것**. 파일+JSONL+frontmatter 모델을 그대로 채택하되,
**측정 게이트를 V3의 원칙 G/reject_tracker에 직접 묶고**, validate_state의 derived-impact·done-evidence를 **V3 경로
(scanner/trader/risk/common)로 재배선** + **forward-verdict 표본 하한·실로직 일치 검사**를 추가한다. SQLite는 별도
"측정 원천/캐시"(대용량 분봉·체결·scan 결과)로만 정당화될 수 있고 뇌 SSOT는 파일로 둔다.

---

## 1. aibrain이란 무엇인가

### 1.1 정체성
> "Claude Code를 하나의 뇌처럼 — 스스로 관측·계획·실행·검증·반성하며 프로젝트를 지속 발전시키는 자율 루프. 어느 프로젝트에든 복사해 쓴다." (`~/aibrain/README.md:3-4`)

- **이식 가능한 키트**: master = `~/aibrain/`(SSOT, 버전 주체), 각 프로젝트에 `<project>/aibrain/`로 **복사**되어 설치.
- 3-구획 구조: `engine/`(불변 코어, 프로젝트가 직접 수정 X) / `templates/`(설치 시 1회 채움) / `state/`(프로젝트별 장기기억).
- 현재 엔진 버전 **0.7.0** (standalone VERSION == crypto ENGINE_VERSION, state schema VERSION=1).
- **검증**: standalone과 crypto의 `engine/{LOOP,POLICY,EVOLUTION,STATE_SCHEMA}.md` 및 `aibrain_validate_state.py`는 **바이트 동일**(diff 결과 IDENTICAL). → engine은 진짜로 단방향 복사본으로 유지되고 있음(SYNC 규율이 지켜짐).

### 1.2 누가 기동하나 (트리거)
- **cron 아님. 에이전트 세션이 트리거.** `~/aibrain/README.md:56`: "자율 cron 미가동. 수동 /loop 검증 단계."
- `CRYPTO_PROJECT/AGENTS.md:11` + `CLAUDE.md:7-13`: **"새 세션은 먼저 `aibrain/`을 읽는다"** = Session Bootstrap.
  순서: `CHARTER.md`(목표·금지) → `MISSION.md`(상시 사명) → `AUTHORITY.md`(권위맵) → `state/STATUS.md`(커서) → 최근 `state/JOURNAL/`.
- 즉 트리거 = **수동 `/loop`(또는 `/goal`) 슬래시 + 세션 부트스트랩 프로토콜**. launchd plist 부재 확인(`~/Library/LaunchAgents`에 crypto/aibrain 항목 없음). cron 활성화 자체가 APPROVAL 경계(`engine/APPROVAL.md:25`).

### 1.3 루프 (OODA, `engine/LOOP.md`)
한 기동 = 한 사이클 = **backlog 1건** 처리("욕심내지 않는다", LOOP §사이클 1건 원칙).

```
세션 깨어남 → LOOP.md 읽음
  ① BOOT pre-flight (강제):
     python3 scripts/aibrain_validate_state.py   # 불변식 검증, 위반 시 exit≠0
     python3 scripts/aibrain_manifest.py --verify # 엔진 무결성(sync 표류 탐지)
     위반 발견 → reconcile 먼저(stale in-progress → backlog 복원), 그 다음에야 새 ACT
  ① CHARTER/MISSION/AUTHORITY/PROFILE/POLICY/APPROVAL/STATUS/PITFALLS 읽기 (추정 금지)
  ── 쓰기 사이클이면 state/locks/project.lock 배타 획득 ──
  ② OBSERVE  : 결과/저널/테스트/도메인관측 — "뭐 바뀜/깨짐/미검증"만 (해석 X)
  ③ ORIENT   : 신호 추출(failing test·회귀·미달지표·blocker·pitfall), 가설은 가설로 표기
  ④ DECIDE   : 고정 우선순위로 1건 선정(모델 직관 아님):
               1 owner-pinned > 2 safety/실거래·보안 > 3 failing checks > 4 blocker > 5 impact backlog
               APPROVAL 경계 닿으면 → status: awaiting-approval + 통보, 다음 안전 item으로
  ⑤ ACT      : pre-flight 베이스라인 green 확인 → item 1개만 → single change = rollback plan
               2-tier 보호: owner_approval_paths(.env) = 주인님 승인 / high_risk_review_paths = codex review
               엔진 파일 절대 수정 X(개선은 backlog 제안). 3-strike: 3회 실패 → 멈추고 handoff
  ⑥ VERIFY   : CHECKS.md impact class별 required checks 실제 실행 + cleanliness grep(print/TODO/dead)
               안전·위험 영역이면 독립 2차(Codex) S0/S1 게이트
  ⑦ RECORD   : backlog status 갱신 → JOURNAL append → STATUS 커서 → MEMORY(재검증 메타) → git commit+push
               (트랜잭션 순서 고정: VERIFY통과→status→JOURNAL→lock해제→STATUS재생성)
  ⑧ REFLECT  : claimed==shipped 대조(선언≠배송 차단) + 자가점검 4문항 → YES면 PITFALLS 등록
  ── lock 해제, STATUS에 next_seed 1줄, 표준 브리핑 양식으로 통보 ──
```

---

## 2. 데이터베이스 / 영속 — "파일이 곧 DB"

**SQLite·.db·sqlalchemy 전무**(CRYPTO_PROJECT 전역 grep 0건). DB는 5개 파일 종(種)으로 구성된 구조화 파일시스템:

| # | 저장소 | 형식 | 역할 | 스키마 핵심 |
|---|---|---|---|---|
| 1 | `state/backlog/AB-####.md` | YAML frontmatter + 본문 | **작업 큐 = 기계판독 SSOT**. 1파일=1 item, 단조증가 ID | `id,title,status,priority,impact_scope,tags,claimed_by,lease_until,depends_on,touched_paths,approval_required,verification_required,rollback,evidence_links,created_at,updated_at` |
| 2 | `state/META_LOG/events.jsonl` | append-only JSONL + **hash-chain** | **거버넌스 원장**. 가드 변경(완화/보강)의 변조불가 증거 | `{ts,change_class(T0/T1/T2),direction(strengthen/loosen),loosening_score,files,approved_by,reviewer,trial_id,rollback,prev_hash}`. 각 행이 직전 행 sha256[:16]을 `prev_hash`로 물음 |
| 3 | `state/JOURNAL/<UTC>_<session>.md` | append-only md (사이클 1회=1파일, 과거 수정 X) | **증거 무결성 로그**. done evidence 원천 | `item / observed / decided / acted / verified(PASS·FAIL+수치) / approval / reflect / next_seed` |
| 4 | `state/MEMORY/<slug>.md` | frontmatter md | **권위 아님 = 캐시**. 재검증 메타 필수 | `slug,scope,source,created_at,last_verified_at,expires_at,superseded_by` + 사실 1개 |
| 5 | `knowledge/ideas/IMP-###.md` (+ `_maps/*.md`) | frontmatter md + Obsidian Dataview | **지식/아이디어 베이스**. 1노트=1아이디어(306개), Dataview 쿼리가 인덱스 실시간 생성 | `imp,title,status,phase,impact,tags,source,depends_on` |

보조: `state/STATUS.md`(사람이 읽는 커서 — **backlog에서 생성된 view**, 수동 SSOT 금지, `--fix-status`로 재생성),
`state/locks/project.lock`(배타락: `session_id,acquired_at,lease_until,holder`), `state/ACTIVATION.md`(observe→enforce 순차
활성화 추적), `state/data_inventory.json`(housekeeping이 만든 **봇 data/ 인벤토리 스냅샷** — aibrain 자체 DB 아님).

핵심: **이 "DB"는 곧 메모리(기억) + 작업큐 + 거버넌스 원장이 하나로 묶인 control-plane**이다. git diff 가능·Obsidian 조회
가능·append-only 감사 가능이 SQLite보다 에이전트/단일오너 운영에 유리(Codex 동의, §7-D).

---

## 3. 자가발전 메커니즘 — 어떻게 변경을 제안·검증하고, 노이즈에 안 속나

### 3.1 3-Tier 거버넌스 (`engine/EVOLUTION.md`, `TIER_REGISTRY.md` — 둘 다 T0)
"뇌는 자라되 **self-editing이 아니라 self-proposing · evidence-bound · owner-ratified**."

| Tier | 내용 | 변경 방식 |
|---|---|---|
| **T0 헌법** | APPROVAL 경계, 실거래 차단, EVOLUTION/TIER_REGISTRY 자체, 메타 킬스위치, tier 배정권 | 🔒 주인님 승인만. 자율 절대 불가 |
| **T1 독트린** | POLICY 원칙, LOOP 구조·고정우선순위 순서, STATE_SCHEMA 필수필드, CHECKS 게이트 의미 | ⚙️ 루프는 **제안만** → 증거 → Codex 2차 → 주인님 승인 → master 버전업 → sync |
| **T2 튜닝** | 동급내 정렬 가중치, 관측순서·탐색폭, journal 요약임계, 재시도횟수(상한 내) | ✅ fast lane 자율(화이트리스트 한정) |

- **미등록 설정 = 기본 T1**(안전측). **판단 모호 = safety-affecting으로 간주**.
- **비대칭(완화 ≠ 보강)**: 보강(fail-safe)은 자율적, 완화(fail-open)는 **증거+Codex 적대검증+Trial Contract+롤백** 필수.
- **자기변호 차단**: 완화 근거는 손으로 고른 요약 금지 → `META_LOG/events.jsonl`에서 **자동 집계**. 양쪽을 다 셈
  (blocked-legit-work 완화근거 ∧ prevented-risk 가드효용). **"불편함은 증거가 아니다."**
- **메타 사이클**: 평소 task 사이클은 엔진 미수정, 발견은 `tags:[engine-evolution]` 제안만. 별도 메타 사이클이 모아 처리.
- **Trial Contract**(p-hacking 차단): 적용 *전* 기간·표본하한·성공지표·회귀지표·롤백트리거·제외케이스 동결. trial 중 지표/창 변경 = trial 리셋.
- **누적 침식 감시**: Loosening Score 누적, 30일 합계 임계 초과 → 메타사이클 freeze + 재비준. Guardrail Drift Report.
- **메타 킬스위치**(T0): `META_EVOLUTION_ENABLED=0`(자기발전 정지), `SYNC_FREEZE`(엔진반영 동결), last-known-good restore.

### 3.2 기계 강제 = `aibrain_validate_state.py` (이 시스템의 키스톤)
> "선언이 아니라 기계가 강제한다. LOOP boot pre-flight + commit 전 실행. 위반 시 exit≠0." (파일 docstring)

실제로 강제하는 6대 불변식(코드 직접 확인):
1. **backlog 스키마 + 허용값**: REQUIRED 필드, status/priority/impact/check 허용집합(`:34-38, :227-245`).
2. **lock-claim + liveness**: in-progress인데 claimed_by/lease_until 없음, 또는 live lock의 session_id 불일치 → reconcile(`:246-250`).
3. **verification = max-risk(자가태그 우회 차단)**: 검증 class를 `declared impact ∪ touched_paths/tags 파생 impact`로 산출
   (`_derived_impacts`, `:104-114, :251-258`). 즉 risk 경로(`engine/risk`·`binance_virtual`·`data/`·`aibrain/engine`)를
   건드리면 **frontmatter에서 impact를 낮춰 적어도** derived가 floor를 올려 risk/safety 검증을 강제.
4. **STATUS drift**: STATUS 표의 (id,status,priority) 전체 블록이 backlog 실제와 불일치하면 위반(`:286-288`).
5. **META_LOG 거버넌스**: schema + **hash-chain 연속성** + `direction==loosen → reviewer ∧ trial_id ∧ loosening_score>0` +
   `T1/T0 → approved_by==owner`(`:192-224`).
6. **done evidence(증거 제조 차단)**: status==done이면 evidence_links 경로 실존 + (non-docs면) **journal/results 파일이
   "AB-id" + "verified" 문자열을 실제로 포함**(`_journal_verified`, `:178-189, :277-285`). + APPROVAL 경계 touch인데
   approval_required=false면 우회 위반(`:259-276`).

보조 검증기 `aibrain_manifest.py`: engine `*.md` **+ 검증기 자신(validate_state.py·manifest.py)** 의 sha256을 MANIFEST에
박아, **검증기를 약화시키면 무결성 위반으로 탐지**(`:27-34`). `aibrain_housekeeping.py`: 봇 data/ 무한증식 차단(NEVER_TOUCH
SSOT/학습입력 절대 미접촉, 가역 gzip 우선, dry-run 기본).

### 3.3 ⚠️ 선언만이고 아직 기계강제가 아닌 갭 (Codex 지적, 코드로 확인)
- **30일 loosening-score 합산·freeze·재비준, Trial Contract 기간/표본/지표 변경 감지·trial 리셋, Drift Report** 는
  `EVOLUTION.md §6/§7`에 **문서화만** 돼 있고 validate_state는 *per-event* 거버넌스(reviewer/trial_id/score>0/owner)만 검사.
  30일 누적 합산·freeze 로직 부재(grep: `30`·`drift`·`freeze`·`ratification` 0건).
- **done-evidence는 문자열 존재 검사**일 뿐, validate_state가 **pytest를 실행하거나 git diff를 touched_paths와 대조하지
  않음**(grep: `pytest`·`subprocess`·`git diff` 0건). 즉 "verified"라는 단어가 저널에 있으면 통과 — 실제 테스트가
  돌았는지·실제 변경이 선언과 일치하는지의 **attestation은 운영규율(LOOP ⑥/⑧)에 의존**. → V3 이식 시 보강 1순위(§6).

---

## 4. 재사용 가능(도메인 무관) vs 크립토 특정 / 과설계

| 구획 | 분류 | 근거 |
|---|---|---|
| `engine/LOOP.md`(OODA·1건·lock·rollback·verify-before-done) | ✅ **도메인 무관 — 그대로** | 작업단위·재개성·트랜잭션 순서는 도메인 무관 |
| `engine/POLICY.md`(P1~P10: 추정금지·근본원인·검증된완료·rollback·격리·기억은캐시) | ✅ **도메인 무관 — 그대로** | V3 `.claude/rules/principles.md` A~I와 거의 1:1 사상 |
| `engine/EVOLUTION.md` + `TIER_REGISTRY.md`(3-tier·완화비대칭·메타킬스위치) | ✅ **도메인 무관 — 그대로** | 가드 변경 거버넌스는 도메인 무관 |
| `engine/STATE_SCHEMA.md`(backlog/lock/journal/memory 스키마) | ✅ **도메인 무관 — 그대로** | 무상태 세션 재개의 일반 해법 |
| `engine/APPROVAL.md`(STOP 목록) | ⚙️ **무관 골격 + V3 도메인 추가** | 외부API/시크릿/cron/deps/destructive는 무관. 실거래/계좌 STOP은 V3 CHARTER로 |
| `engine/SYNC.md` + `MANIFEST.sha256` + `aibrain_manifest.py` | ✅ **도메인 무관 — 그대로** | 단일오너에 SYNC는 약간 과하나, manifest 무결성은 검증기 보호로 유지 가치 |
| `aibrain_validate_state.py` | ⚙️ **골격 채택 + 경로/임팩트 재배선 필수** | PATH_IMPACT·APPROVAL_PATH가 crypto 경로(`binance_virtual`·`engine/risk`) 하드코딩 → V3 경로로 |
| `aibrain_housekeeping.py` | ⚙️ **패턴 채택 + V3 파일종 교체** | NEVER_TOUCH/ACTIVE_LOG가 crypto 산출물 이름. V3 shared/·data/ 종으로 |
| `CHARTER.md`/`PROFILE.yaml`/`CHECKS.md`/`MISSION.md`/`AUTHORITY.md` | 🔴 **크립토 특정 — 재작성** | Binance/testnet/symbols/funding 등. V3는 KRX/KIS/실계좌/장운영/세금으로 |
| `state/ACTIVATION.md`(observe→enforce 순차 + crypto 게이트 D1~D8) | ⚙️ **패턴 채택 + V3 게이트 교체** | "순차 enforce·동시 귀속불가" 사상은 V3 reject_tracker/forward-verdict와 정합. 내용은 crypto |
| crypto "검증된 알고리즘 default-ON" 원칙(CHARTER §default-OFF 금지) | 🔴 **재고/수정** | crypto는 paper/testnet 전제라 성립. **V3는 실계좌 가능 → default=observe/shadow, live는 별도 forward-evidence + 승인**(Codex 동의) |
| `knowledge/ideas` + Obsidian Dataview | ✅ **무관 — 단 Obsidian 의존은 선택** | frontmatter-노트+쿼리 모델은 무관. V3는 이미 `memory/`(md+index) 보유 → 그 위에 얹음 |
| SQLite/DB | ➖ **control-plane에는 불도입** | §5 참조 |

---

## 5. V3 적합성 — 프로세스 격리 아키텍처에 어떻게 끼우나

### 5.1 V3 현실 (이미 가진 것 / 없는 것)
- **있음**: `memory/`(markdown 사실 + 인덱스), `reject_tracker`(forward-verdict 측정), `.claude/rules`(principles/architecture/workflow/security), `PHASES.md`(마스터 플랜), Codex/GPT 교차호출 의무, `shared/` 파일 경계.
- **없음**(sibling 에이전트 확인): **backtest 엔진 없음, SQLite 없음.** V3 측정 = forward-only(reject_tracker EOD verdict + tag_verdict lift), 백테스트가 아니다.
- **제약**: `v3_discord ↔ v3_trader` 직접 import 금지, `common/` 단방향 base, `shared/candidates/*.json` 파일경계만 공유.

### 5.2 뇌가 사는 위치 — `STOCKBOT_V3/aibrain/` (프로세스 밖 control-plane)
aibrain은 **봇 런타임이 아니라 에이전트(Claude) 작업 거버넌스**다. v3_discord/v3_trader 어느 프로세스에도 속하지 않으므로
프로세스 격리를 위반하지 않는다 — 양쪽 위에 있는 메타 레이어. 배치:

```
STOCKBOT_V3/
├── aibrain/                       ← 신규. 에이전트 control-plane (런타임 import 0)
│   ├── engine/                    ← ~/aibrain v0.7.0 그대로 복사 (LOOP/POLICY/EVOLUTION/
│   │                                 TIER_REGISTRY/STATE_SCHEMA/SYNC/APPROVAL + MANIFEST)
│   ├── CHARTER.md                 ← V3 재작성: 목표(원칙 G 측정후가중·고recall 스캐너) + 금지
│   │                                 (KIS 실주문 우회·MAX_POSITIONS 우회·prod 점화 무승인)
│   ├── MISSION.md                 ← V3 상시 사명(스캔정확도·진입타이밍·리스크·측정루프 닫기)
│   ├── PROFILE.yaml               ← V3 경로(scanner_roots/trader_roots/common), checks=pytest+ruff
│   ├── CHECKS.md                  ← V3 impact→검증 매트릭스(signal/quant→codex-quant, risk→codex-safety)
│   ├── AUTHORITY.md               ← V3 권위맵: PHASES.md·CLAUDE.md·.claude/rules·memory/MEMORY.md
│   └── state/                     ← backlog/ JOURNAL/ MEMORY/ META_LOG/ locks/ STATUS.md
├── scripts/aibrain/               ← validate_state.py·manifest.py·housekeeping.py (V3 경로 재배선)
└── memory/                        ← 기존 유지. aibrain MEMORY는 이걸 흡수하거나 AUTHORITY로 가리킴
```

- **CLAUDE.md/AGENTS.md 부트스트랩 연결**: V3 CLAUDE.md "현재 단계" 위에 "세션은 `aibrain/`을 먼저 읽는다" 한 줄 추가
  (crypto AGENTS.md:11 패턴). 단 V3 CLAUDE.md의 ⛔"세션 시작 시 추정 브리핑 금지·지시 전까지 대기"와 충돌하지 않게:
  **`/loop`·`/goal`이 명시 호출될 때만** OODA 진입, 평소엔 부트스트랩 읽기만(대기).
- **memory/ 통합**: V3 `memory/MEMORY.md` 인덱스 = 이미 aibrain MEMORY 사상. 중복 SSOT 금지 → aibrain은 신규 MEMORY를
  새로 만들지 말고 AUTHORITY.md가 기존 `memory/`를 가리키게(crypto AUTHORITY가 PHASE_STATUS·REGISTRY를 가리킨 패턴).

### 5.3 무엇을 측정 대상으로 삼나 (원칙 G 준수 — 가장 중요)
crypto의 self-improvement는 paper/testnet 체결 cohort로 측정한다. **V3는 백테스트가 없고 forward-only**이므로 측정 원천을
V3가 이미 가진 정직한 신호에 **반드시** 묶는다:
- **scanner 변경**: `reject_tracker` EOD forward verdict(over-filter MISSED율 vs universe baseline) + `tag_verdict` per-tag
  lift. **family_scores 비움 = 측정후가중** 규율 유지(새 신호는 가중 0으로 들어가 forward로 edge 측정 후에만 승격).
- **trader/진입·청산 변경**: observe/order_loop 라이브 산출 + shakeout cohort. **백테스트 결과로 ON/OFF 금지**(원칙 G).
- **표본 하한 + 캘리브레이션 게이트**: trial-contract 사상으로 "n≥X + forward 통과 전 가중 0/observe" 동결. n 극소 시
  판정 보류(현재 tag_verdict CLOSE_STRONG lift 2.5도 n 극소 → 며칠 누적 후 판정 주석과 동일 규율).
- **ACTIVATION.md 사상**: "동시 enforce = 귀속불가 → 한 번에 하나"를 V3 게이트 승격에 그대로 적용.

### 5.4 가드레일 (V3 매핑)
- T0(주인님만): KIS 실주문 게이트·MAX_POSITIONS·kill_switch·`ENABLE_TRADING`·prod 부팅·실거래 차단. EVOLUTION/TIER_REGISTRY 자체.
- T1(제안→증거→Codex→승인): principles/architecture rules 의미, candidate.v1 스키마, family score 가중치 *정책*, activation 게이트 의미.
- T2(자율): backlog 동급정렬, 관측순서, journal 임계, 재시도(상한 내).
- **APPROVAL 경계 V3 추가**: `env/*.env`·KIS 키·DISCORD/TELEGRAM 토큰·launchd plist 활성화·shared/candidates 외부 publish·prod 점화.
- **default-ON 정책 정정**: crypto의 "검증 즉시 ON"을 V3에 그대로 옮기지 말 것 → **default=observe/측정후가중**, live 승격은
  forward-verdict 통과 + (실주문 영향 시) 주인님 승인. V3 ⛔ "측정후" 주석과 정합.

---

## 6. 구체적 V3 자가발전 + DB 서브시스템 제안 (구현 지향)

### 6.1 채택 그대로 (verbatim, 경로만 무관)
1. `aibrain/engine/` v0.7.0 7파일 복사 + `MANIFEST.sha256` 재생성. SYNC 단방향 규율 유지.
2. STATE_SCHEMA 5종 파일-DB(backlog·META_LOG hash-chain·JOURNAL·MEMORY·STATUS+lock) 그대로.
3. OODA LOOP + 고정 우선순위 + 트랜잭션 순서 + 3-strike + cleanliness grep 그대로.

### 6.2 재배선 (validate_state.py — V3화, ⚠️ 이식 1순위)
crypto 하드코딩을 V3 경로로 교체:
- `PATH_IMPACT`: `binance_virtual|engine/risk|kill_switch|liquidation|data/` → **`v3_trader/(risk|runtime|execution)|kis_order_client|kill_switch|order_loop|shared/state|shared/candidates`** = safety;
  `attribution|self_evolution|learning` → **`reject_tracker|tag_verdict|signal_enrichment|activation_policy|sector_rs`** = learning; `aibrain/engine` 유지; `config/settings|.env` → **`env/|common/utils/env_loader`** = infra.
- `APPROVAL_PATH`: `.env`·secret·deps·`aibrain/AUTHORITY`·`ENGINE_VERSION`·scheduler/webhook 유지 + **`launchd|\.plist|KIS_|DISCORD_TOKEN|TELEGRAM_`** 추가.
- `VALID_*` 집합·`IMPACT_ACCEPTABLE`은 V3 CHECKS class로 정렬(signal/quant→codex-quant, risk/safety→codex-safety, learning-loop→codex-review+quant).

### 6.3 보강 (선언→기계강제 갭 닫기, §3.3 — V3가 crypto보다 나아질 지점)
crypto가 미구현한 부분을 V3에서 **원칙 G/B(경고만 금지)에 맞춰 실제 강제**:
- **done-evidence attestation 강화**: validate_state가 (a) `touched_paths`를 `git diff --name-only`와 대조해 선언≠배송 차단,
  (b) verification_required에 unit이 있으면 저널에 **pytest 결과 라인(passed/failed 수치)** 존재 강제(문자열 "verified"만으로 불충분).
- **forward-evidence 게이트**: learning/signal impact done item은 **reject_tracker/tag_verdict 산출 파일 경로 + n(표본) 하한**을
  evidence로 요구(백테스트 cohort 없는 V3에서 원칙 G의 기계화). 측정 없는 가중 승격 차단.
- **30일 loosening-score 합산 + freeze**: META_LOG에서 30일 윈도 누적 → 임계 초과 시 새 loosen 차단(validate_state에 추가).
- **Trial Contract 파일화**: `state/trials/<id>.json`(기간/표본/지표/롤백 동결) + validate_state가 trial 중 지표·창 변경 감지 → 리셋.

### 6.4 SQLite — control-plane 불도입, 측정/캐시에 한정 (Codex 동의)
- **뇌 SSOT는 파일 유지**(git diff·감사·사람가독). SQLite를 backlog/거버넌스에 쓰면 이점 상실.
- SQLite/DuckDB 정당화 영역(별도, 뇌 밖): **대용량 분봉·체결·scan 결과·forward-verdict 시계열 통계**가 JSONL append로 무한
  증식하거나 cross-cut 쿼리가 무거워질 때만. 그 경우도 **측정 원천/캐시**로만, 뇌는 그 DB를 evidence로 *가리키기*만.
- 즉 대표님 "데이터베이스 시스템" = **(뇌)구조화 파일-DB + (필요시)측정용 SQLite** 이원 구조 권고. 지금은 파일-DB로 충분,
  reject_tracker 시계열이 무거워지면 그때 SQLite 측정-원천 도입(원칙 D: 소비자 없는 선제 DB = dangling 금지).

### 6.5 housekeeping V3화
`NEVER_TOUCH`/`ACTIVE_LOG`를 V3 종으로: NEVER_TOUCH = `shared/candidates/*.json`·`shared/state/*.json`(position_store·kill_switch)·`*.lock`;
REGENERABLE/ARCHIVABLE = `shared/reject_records/*.jsonl`·`shared/verdict_reports/*`(gitignore된 측정산출물 가역 gzip).

---

## 7. Codex 교차검증 (gpt-5.5, high, read-only) — 채택/기각

호출: aibrain engine 6파일 + validate_state.py + 프로젝트 config를 Codex가 직접 read. 4개 질문(이해 정확성·이식대상·최대위험·SQLite).

| Codex 지적 | 사실검증(실코드 대조) | V3 적합성 판단 | 처리 |
|---|---|---|---|
| aibrain = SQLite 아닌 파일 brain, 내 OODA/validator 이해 정확 | ✅ grep 0건 + diff IDENTICAL로 확인 | — | **채택** — 본 문서 §1~3 근거 |
| trial/30일 loosening freeze/drift monitor는 EVOLUTION.md 문서화만, validate_state 미구현 | ✅ grep(`30`/`drift`/`freeze`) 0건, per-event 거버넌스만(:192-224) | V3는 이 갭을 §6.3에서 실제 강제 = 개선 | **채택** — §3.3·§6.3 |
| done-evidence는 문자열 존재 검사, pytest/git-diff attestation 없음 | ✅ grep(`pytest`/`subprocess`/`git diff`) 0건 | 원칙 B(경고만 금지)/G에 정면 위배 소지 → V3 보강 1순위 | **채택** — §6.3 (a)(b) |
| SQLite를 control-plane에 도입 말 것, 파일+JSONL+frontmatter가 단일오너/에이전트에 우월 | 구조적 판단(코드무관) — git/Obsidian/append 감사 이점 타당 | V3 memory/+reject_tracker가 이미 파일모델 → 정합 | **채택** — §6.4. 단 측정용 SQLite는 조건부 여지 남김(원칙 D) |
| crypto "검증 즉시 default-ON"을 stock에 그대로 옮기지 말 것 — 실계좌면 default=observe/shadow | CHARTER §default-OFF 금지 = paper/testnet 전제 명시(`CHARTER.md:26-31`) | V3는 실주문 영향 큼 → observe/측정후가중이 옳음 | **채택** — §5.4 |
| Codex/Quant mandatory review를 docs/cleanup까지 물리면 loop 느려짐 → order/risk/learning만 | V3 workflow.md가 이미 trivial 면제 규정 보유 | V3와 이미 정합 | **채택(이미 반영)** — CHECKS impact class로 차등 |
| validate_state PATH_IMPACT를 stock 경로로 재배선 필요 | ✅ crypto 경로 하드코딩 확인(:58-64) | 이식 필수 작업 | **채택** — §6.2 |
| (Codex 자체 검증) validate_state·manifest --verify 모두 exit0 통과 | 미재현(read-only 감사 범위) | — | **참고** — V3 이식 후 동일 게이트 구성 |

기각·보류: 없음(모든 지적이 사실검증 통과 + V3 방향 정합). Codex가 본 작업에 환각·오탐 0.

---

## 8. 요약 — 대표님께

aibrain은 **파일이 곧 DB인 거버넌스 OODA 뇌**다. 핵심 가치는 화려한 ML이 아니라 **`validate_state.py`가 매 boot/commit에
불변식을 기계로 깨뜨려 "말로만 했다"를 차단**하는 것. V3 이식 권고:
1. **`STOCKBOT_V3/aibrain/` 신설**(런타임 밖 control-plane, 프로세스 격리 무위반) + engine v0.7.0 그대로 + CHARTER/PROFILE/CHECKS만 V3 재작성.
2. **SQLite는 뇌에 불도입** — 파일+JSONL+frontmatter 유지. SQLite는 측정 원천이 무거워질 때만 별도(원칙 D).
3. **측정 게이트를 원칙 G에 직결** — 자가발전의 evidence = reject_tracker forward verdict + tag_verdict lift(백테스트 아님), default=observe/측정후가중, n 하한 전 판정 보류.
4. **crypto의 미구현 갭을 V3에서 진짜 강제** — done-evidence를 pytest결과·git diff·forward-evidence·표본하한으로 attestation(crypto보다 한 단계 위).
