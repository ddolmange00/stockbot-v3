# 구현계획 — market_context/sector_rs (← scanner/sector_rs)

> Stage 4. sector relative-strength map byte-identical 이동.
> 자료조사: 기존 설계 research `flow/03_market_context/research/sector_rotation.md`(substrate 트랙) + 코드분석
> (이동 mechanical·새 설계 아님 → 별도 reloc research 생략·기존 설계 보존).

## 대상
`sector_rs.py`(172줄·자기완결, v3_discord/engine/common import 0): SectorRsParams·SectorMemberReturn·SectorRsSignal·
compute_sector_rs_map·SectorRsLookup(+_finite·_cap_weighted_return). 섹터별 cap-weighted return → cross-sector RS 랭킹.
임계 동결(원칙 G).

## 방식
1. `git mv v3_discord/scanner/sector_rs.py engine/market_context/sector_rs.py`.
2. import 재배선 `v3_discord.scanner.sector_rs` → `engine.market_context.sector_rs`(dot+패키지+슬래시·소비처 3+test:
   discovery/orchestration/live_providers·discovery/providers/krx_sector·signals/enrich/momentum).
3. 로직 변경 0. 소비처 cross-stage(signals/enrich/momentum이 market_context.sector_rs 소비) = engine→engine forward dep, 정상.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·div0[_cap_weighted_return 분모·총 시총 0]·None·finite 가드).

## 완료 (Stage 4 · 커밋 예정)
- 이동: sector_rs.py `git mv` → engine/market_context(R100 SHA256 동일). 재배선 소비처 3+test. 로직 변경 0.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(3 import-order 자동수정). 순환 0(stdlib만·__init__ 빈).
- Codex 적대검수: **런타임/로직 clean** — R100·코드 잔여 0·소비처 재배선·div0/None 가드(_cap_weighted_return total_w≤0→None·
  market None→{}·빈 섹터→{}). 문서 slash-path 잔여(module_map·CLAUDE) 지적=기각(migration-end 일괄 정책).
