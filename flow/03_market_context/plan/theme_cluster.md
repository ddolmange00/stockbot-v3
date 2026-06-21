# 구현계획 — market_context/theme_cluster (← scanner/theme_cluster)

> Stage 4. cross-symbol theme/event 클러스터링(P8-2·measure-first substrate) byte-identical 이동.
> 자료조사: 코드분석(이동 mechanical). ⚠️ theme_cluster = **measure-first substrate**(dangling by design·미배선·
> `test_measure_first_substrate_present.py`가 삭제 방지 보호 — 제거 금지, 경로만 갱신).

## 대상
`theme_cluster.py`(141줄·자기완결, 내부 import 0): _canon·ThemeClusterParams·ThemeCluster·tokenize_title·
detect_theme_clusters. 뉴스 타이틀 토큰화 → ≥2 심볼 공유 키워드 클러스터. family={} 미배선(원칙 G). 임계 동결.

## 방식
1. `git mv v3_discord/scanner/theme_cluster.py engine/market_context/theme_cluster.py`.
2. import 재배선 `v3_discord.scanner.theme_cluster` → `engine.market_context.theme_cluster`(dot+슬래시).
   소비처 2 test: test_theme_cluster(import) + **test_measure_first_substrate_present.py:50**(substrate inventory
   modpath 문자열 — 경로 갱신, count 불변[size pin 유지]).
3. 로직 변경 0. substrate 보호 불변식 유지(여전히 importable·count 동일).

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·substrate inventory 갱신 정합·div0/None).

## 완료 (Stage 4 · 커밋 예정)
- 이동: theme_cluster.py `git mv` → engine/market_context(R100 similarity 100%). 재배선 소비처 2 test. 로직 변경 0.
- substrate 보호: inventory modpath "engine.market_context.theme_cluster" 갱신·count pin 불변·여전히 importable.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean. Codex 적대검수 **코드 clean** — R100·런타임 잔여 0·
  div0/None 가드(빈 index→[]·title or ""·_canon→min_keyword_len drop·<2 symbols 가드). 문서 slash-path 잔여=기각(migration-end 일괄).
