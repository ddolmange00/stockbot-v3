---
description: Codex에게 금융/퀀트 로직 독립검증을 위임한다(수식 정확성·과적합·look-ahead). 인자=대상 지표/로직
---

너는 Codex MCP 에이전트(`mcp__codex__codex`)를 **퀀트 로직 검증관**으로 소환한다. 설계는 `v3-quant-design` 스킬이 담당하고, 이 커맨드는 **구현된 수식을 독립 2차 모델로 검증**하는 단계다.

## 대상
$ARGUMENTS
(예: `engine/shared/indicators/daily_indicators.py`의 Wilder ATR, `kis_indicator_feed.py`의 세션정규화 RVOL, `risk_sizer.py`의 R-기반 사이징, family score 집계 등)

## 실행
`mcp__codex__codex` 호출: `cwd=/Users/ljm/STOCKBOT_V3`, `sandbox=read-only`, `approval-policy=never`.
프롬프트에 대상 파일을 직접 읽고 다음을 검증하라고 지시:
1. **수식 정확성** — 표준 정의와 일치하는가 (Wilder ATR=SMA seed→RMA, RVOL=당일/기준, R-multiple=리스크예산/주당리스크). 잘못된 공식은 표준 레퍼런스를 들어 지적.
2. **과적합 위험** — 매직넘버/curve-fit 임계값, 표본 적은 곳에 끼워맞춘 파라미터, 종목·일자별 특수화. 이 프로젝트는 고정임계값을 금하고 동적임계값(rolling-percentile)을 쓴다 — 이 규율을 어긴 곳을 찾아라.
3. **look-ahead / 미래누설** — 미완성 봉(오늘 부분봉) 혼입, reject_time 이후 데이터로 과거 판정 등.
4. **division-by-zero / NaN / 비유한** 경계 — honest-None을 지키는가, 아니면 0이나 가짜값으로 때우는가.
5. **세션·시간대** — KR 거래일/장시간(09:00–15:20/15:30) 계산 오류, UTC 혼용.
출력: `[심각도] 파일:라인 — 무엇이 틀렸나 — 올바른 정의/근거 — 권고`. 발견만.

## 검증 후 (원칙 A/G)
Codex 지적을 실제 코드와 표준 정의로 직접 대조 → 진짜 오류만 채택. **백테스트 결과로 파라미터를 바꾸자는 제안은 원칙 G로 보류**(봇 로직과 일치 확인 전 변경 금지). 대표님 보고 후 결정.
