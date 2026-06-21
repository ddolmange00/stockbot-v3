# 자료조사 — signals/fundamentals (← scanner/{piotroski,sue_pead,dart_disclosure})

> Stage 3. 펀더멘털 신호 3모듈을 engine/signals/fundamentals로 이동.

## 1. 대상
| 모듈 | 줄 | 역할 |
|---|---|---|
| piotroski | 138 | Piotroski(2000) F-Score 9항목 회계품질 soft 신호 |
| sue_pead | 140 | SUE-PEAD 표준화 어닝 서프라이즈 모멘텀 |
| dart_disclosure | 190 | DART 공시 severity 분류(부정공시 hard-risk 차단) |

## 2. 분석 (relocation·measure-gate/표 동결)
- piotroski·sue_pead = 펀더멘털 soft 신호. dart_disclosure = 공시 severity 분류기(hard-block 산출=scanner-side·소비처가 게이트).
- F-Score 9 임계·SUE z-score 파라미터·severity 매핑표 = 측정-게이트/데이터 표 → 이동 시 동결. byte-identical.
- ⚠️ 검수 중점: ①lookahead — 펀더멘털은 분기 공시 지연(SUE는 어닝 발표일 as-of, F-Score는 직전 회계연도) → 시점 정합
  ②div0(SUE std·F-Score 분모·비율) ③None(결측 재무항목).
- 자기완결(scanner import 0 — 과도기 ref 없음).

## 3. 이동 충격
- 소비처 ~10: engine/discovery/{orchestration/live_providers,providers/dart_client,providers/kis_fundamentals}(이동완료·engine→engine)
  + scanner/signal_enrichment/fundamentals(미이동·과도기) + 테스트(piotroski·sue_pead·dart_disclosure·disclosure_enrichment·kis_fundamentals·scan_orchestrator·scan_runner).
- 재배선: `v3_discord.scanner.{piotroski,sue_pead,dart_disclosure}` → `engine.signals.fundamentals.{…}`.

## 4. 검수
- Codex 적대: 이동 순수성 + lookahead(분기 공시 as-of)/div0/None 배치 스캔.
