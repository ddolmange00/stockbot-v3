# Research Coverage Matrix v0

목적: 기존 US Scanner와 외부 Research/GPT의 역할 중복을 막는다.

| 정보축 | 기존 Scanner | 외부 structured data | GPT 역할 | Gate 사용 |
|---|---|---|---|---|
| liquidity / ADV / price floor | FULL | 불필요 | 없음 | 금지 |
| RVOL / volume activity | FULL | 불필요 | 없음 | 금지 |
| 12-1 momentum / completed return | FULL | 불필요 | 없음 | 금지 |
| 52w-high proximity / key levels | FULL | 불필요 | 맥락 설명만 | 금지 |
| ATR / low-vol risk | FULL | 불필요 | 없음 | 금지 |
| sector relative strength | FULL | 보조 가능 | 산업 맥락 | 기술점수 재사용 금지 |
| residual / counter-trend momentum | FULL | 불필요 | 해석만 | 금지 |
| swing / breakout / gap-follow | FULL | 불필요 | 해석만 | 금지 |
| playbook score | PARTIAL | 불필요 | 없음 | 라우팅 근거로 직접 사용 금지 |
| 8-K existence / item type | PARTIAL: 관측축, weight=0 | 가능 | 방향/중요도 해석 | INFORMATION_EVENT |
| earnings actual / estimate / surprise | MISSING | MCP/API | 질·지속성 해석 | INFORMATION_EVENT |
| forward estimate revision | MISSING | MCP/API | 변화 이유 해석 | INFORMATION_EVENT |
| analyst target/recommendation revision | MISSING | MCP/API | dispersion/변화 해석 | INFORMATION_EVENT |
| financial trend: sales/margin/FCF/debt | MISSING | MCP/API | quality/thesis 해석 | THESIS_POTENTIAL |
| guidance change | MISSING | filing/transcript/news | 방향·신뢰도 해석 | EVENT / CONTRADICTION |
| news catalyst / narrative | MISSING | news source | 원인·중요도·지속성 | EVENT / CONTRADICTION |
| price-vs-fundamental contradiction | MISSING | 결합 데이터 | 모순 설명 | CONTRADICTION |
| persistent honey-stock thesis | MISSING | 누적 research store | thesis/update | HONEY / UPDATE |

## Routing contract

- Gate는 후보 탈락기가 아니다. 839개 trading universe를 변경하지 않는다.
- `NO_RESEARCH`: 기존 데이터만 사용.
- `LIGHT_RESEARCH`: structured 외부 데이터만 보강.
- `DEEP_RESEARCH`: GPT가 공시/실적/뉴스/모순을 심층 해석.
- `HONEY_STOCK_RESEARCH`: 장기 누적 thesis 생성/갱신.
- `WATCHLIST_UPDATE`: 기존 관심종목의 thesis 변화만 갱신.

## Failure contract

- MCP/GPT timeout, null, rate-limit, parse error => `research_status=UNAVAILABLE`.
- UNAVAILABLE은 0점/악재/탈락으로 변환하지 않는다.
- 기존 context/rank/setup/entry/sizing을 AI 실패 때문에 변경하지 않는다.
- 기존 Scanner/Rule Engine이 main path이며 Research는 optional enrichment다.
- Research 결과가 없더라도 기존 자동매매는 정상 진행한다.

## Shadow-v0 검증 질문

1. Gate가 몇 종목을 각 research lane으로 라우팅하는가?
2. 기존 scanner feature와 새 trigger의 중복률은 얼마인가?
3. deep research가 실제 downstream 정보/상태를 얼마나 바꾸는가?
4. 꿀종목 후보를 얼마나 안정적으로 누적하는가?
5. MCP/GPT 장애 시 baseline 결과가 byte/decision 수준에서 유지되는가?
