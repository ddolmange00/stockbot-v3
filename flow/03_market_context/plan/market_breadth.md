# 구현계획 — market_context/market_breadth (← scanner/market_breadth)

> Stage 4. market-wide breadth regime 컴퓨테이션 byte-identical 이동.
> 자료조사: 기존 설계 research `flow/03_market_context/research/market_breadth.md`(substrate 트랙·twitter+Codex) +
> 코드분석(이동은 mechanical·새 설계 아님이라 별도 reloc research 생략·기존 설계 보존).

## 대상
`market_breadth.py`(184줄·자기완결, scanner/engine import 0): MarketBreadthParams·BreadthMember·MarketBreadthSnapshot·
compute_market_breadth·_classify_health. scan-level breadth(adv/dec·시총 집중)→4단계 health. 임계 동결(원칙 G).

## 방식
1. `git mv v3_discord/scanner/market_breadth.py engine/market_context/market_breadth.py`.
2. import 재배선 `v3_discord.scanner.market_breadth` → `engine.market_context.market_breadth`(dot+패키지+슬래시·소비처 7).
3. 로직 변경 0. ✅ engine/market_context/breadth.py 과도기 ref(MarketBreadthSnapshot) → engine→engine 해소.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·div0[adv/dec·concentration 분모]·None).

## 완료 (Stage 4 · 커밋 예정)
- 이동: market_breadth.py `git mv` → engine/market_context(R100 SHA-identical). 재배선 소비처 7. 로직 변경 0.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean. ✅ breadth.py 과도기 ref(MarketBreadthSnapshot) engine→engine 해소.
- Codex 적대검수: **clean** — R100·잔여 0·소비처 재배선·div0/None 가드(dec==0·cap None·empty/min-members·_classify_health None).
