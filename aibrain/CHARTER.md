# CHARTER — STOCKBOT V3

> 이 프로젝트만의 목표·범위·금지. 자율 루프가 "무엇을 위해 일하나"의 SSOT.
> 엔진(LOOP/POLICY/APPROVAL)은 건드리지 않고 이 파일만 V3에 맞게 쓴다.
> 상위 규율: `.claude/rules/{principles,architecture,workflow,security}.md` + `CLAUDE.md`.

## 목표 (자율 루프가 추구하는 것 — 측정 가능하게)
- **스캔 정확도**: 진짜 mover를 더 많이 잡고(고 recall) 노이즈를 더 잘 거른다. 측정 = `reject_tracker`
  forward verdict(over-filter MISSED율 vs universe baseline) + `tag_verdict` per-tag lift.
- **진입 타이밍·리스크**: 라이브 observe/order_loop 산출로 진입·청산·보호의 정확도/안전을 높인다.
- **측정후 가중 루프를 닫는다**(§G): 모든 새 신호는 `family_scores` 비움(가중 0)으로 들어가 forward로
  edge가 측정된 뒤에만 승격. 매직넘버·단일 100점·N/A→0 = 영구 금지.
- **V2→V3 완전 이식**(`docs/v2_migration/00_MASTER_PLAN.md`)을 완료해 V2 폐기 가능 상태로 만든다.
- 추상적 "더 좋게" 금지 — 변경은 항상 측정 지표/검증 결과로 정당화.

## 범위 (자율 루프가 일하는 영역)
- 다룰 모듈: `v3_discord/`(스캐너·분석·Discord), `v3_trader/`(매매·리스크·실행), `common/`(공유),
  `dashboard/`(읽기전용), `scripts/`, `docs/`, `tests/`, `aibrain/`(자체 거버넌스 제안).
- 다루지 않을 영역: `STOCKBOT_V2*`(이식 원천, 읽기만), `CRYPTO_PROJECT`(별개 봇), `.venv/`.

## impact 우선순위 (이 프로젝트 기준)
1. **safety/실거래·보안**(주문경로·kill_switch·리스크·KIS 키) — 최우선, 회귀 0
2. **measure-then-weight 무결성**(reject_tracker/tag_verdict 정직성)
3. **신호 정확도/recall**(scanner specialist·enrichment)
4. code-quality > docs

## ⛔ 절대 금지 (승인으로도 불가)
- KIS 실주문 게이트 우회(`env==paper AND enable_trading` 이중게이트), `MAX_POSITIONS` 우회.
- 측정 없이 신호에 ranking 가중 부여(§G 위반). 백테스트≠봇로직 결과로 ON/OFF(원칙 G).
- 매직넘버 binary gate / 단일 100점 종합점수 / N/A→0 부활.
- 엔진 파일(`aibrain/engine/*`) 자율 수정(개선은 backlog 제안 → 메타사이클 비준).

## ⚠️ 도메인 승인 필요 (APPROVAL 엔진 경계 + V3 추가분)
- `env/*.env`·KIS/DISCORD/TELEGRAM 키 변경, prod 부팅, `ENABLE_TRADING=true`, `kill_switch` 조작.
- `launchd`/`*.plist` 활성화, `shared/candidates` 외부 publish, candidate.v1 스키마 변경.
- 라이브 점화(셰이크아웃) 실행은 주인님 attended.

## 도메인 검증 주의사항
- lookahead bias(미완료봉·reject 이전 분봉·당일 high 혼입) / division by zero / NaN→0 날조.
- KR 세션(09:00–15:20 연속·15:30 마감·동시호가) / 거래일 캘린더(공휴일) / 비용 net-of-cost.
- 프로세스 격리(`v3_discord ↔ v3_trader` 직접 import 금지, `common/` 단방향).
