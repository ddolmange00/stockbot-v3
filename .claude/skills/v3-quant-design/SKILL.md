---
name: v3-quant-design
description: >-
  STOCKBOT V3 스캐너·트레이딩 로직 설계 시 V3의 제약·데이터맵·반과적합 규율을 자동으로
  적용한다. 스캔 엔진/신호/스코어링/랭킹/archetype/activation gate를 설계·평가하거나,
  새 지표·데이터소스·외부 API를 후보 품질에 넣을지 판단하거나, family score 가중치·
  진입 조건·필터 임계값을 정할 때 반드시 이 스킬을 먼저 참고하라. "스캔 엔진 설계",
  "이 신호/지표 넣을까", "스코어링 방식", "이 데이터 쓸 수 있나", "V2의 X를 V3에 포팅",
  "후보 품질 개선", "퀀트 로직", "트레이딩 전략 설계" 같은 맥락이면 명시적 언급이 없어도
  발동하라. KR 주식(STOCKBOT V3) 한정. 단순 버그수정·테스트작성·문서편집엔 발동 불필요.
---

# V3 퀀트 설계 가이드

STOCKBOT V3(`/Users/ljm/STOCKBOT_V3`)의 스캐너·신호·트레이딩 로직을 설계할 때 적용하는
**제약·데이터맵·검증 규율**이다. V3는 V2(`/Users/ljm/STOCKBOT_V2`)의 재설계 후속이며,
V2의 풍부한 신호를 **선별 채택**하되 V2의 과적합·매직넘버·프로세스혼합 안티패턴은 버린다.

설계 산출물을 내기 전에 아래 불변식을 **전부** 통과시켜라. 위반이 보이면 설계를 고치거나,
못 고치면 "왜 위반이 불가피한지" 명시하라(조용히 넘기지 말 것 — 원칙 B).

---

## 1. 핵심 불변식 (왜 그런지까지 이해하고 적용)

### ① 책임경계 A — 스캐너는 고recall, 정밀도는 trader
스캐너의 목표는 **"좋은 후보를 놓치지 않는 것"**이지 "완벽한 진입을 고르는 것"이 아니다.
정밀 진입 판단(체결강도·호가·뉴스지속·VWAP/돌파유지·risk/fee)은 **trader의 activation/entry**가 한다.
→ 스캐너 엔진은 **버릴 건 버리고 나머지는 태그·점수만** 단다. 과도한 정밀도 추구 = 좋은 후보를
일찍 죽이는 over-filter. 이게 V3가 측정하려는 핵심 실패(reject_tracker).

### ② hard filter ↔ soft score 칼분리
- **hard(0/1 제외)** = **객관적 거래 불가만**: 관리종목·투자위험·거래정지·유동성 하한·스프레드 과대·
  시총·가격밴드·STALE/CORRUPT 데이터. "이 종목은 살 수가 없다"만 hard.
- **soft(태그·랭킹)** = 그 외 전부: 품질·모멘텀·수급·뉴스·섹터·레짐·펀더멘털. **gate가 아니라 점수**.
- 왜: 매력도를 hard로 막으면 좋은 후보가 임의 컷에 죽는다. 매력도는 랭킹으로 표현하고 최종은 상대 top_n.
- 의심되면 물어라: "이게 *거래 불가*인가, 아니면 *덜 매력적*인가?" 후자면 soft.

### ③ 매직넘버·단일100점·하드threshold 폐기
V2의 `calculate_score`(단일 글로벌 100점, F≥7 binary, ±5pt 고정 bonus, curve-fit 가중치)는
**답습 금지**. 대신:
- family별 **독립** 계산(평균 금지, max/대표값) → 8 family(liquidity/volume/trend/level/event/regime/risk/playbook).
- 절대 임계 floor 금지 → **상대 percentile / top_n**.
- 임계값이 필요하면 **config로 주입**(코드 상수 금지), 출발점은 V2값이되 **calibration은 측정 기반**.
- 왜: 매직넘버는 특정 기간에 curve-fit된 과적합. 시장/기간 바뀌면 깨진다.

### ④ archetype별 top-N quota
한 archetype(BREAKOUT/PULLBACK/VWAP_RECLAIM/EVENT_GAP/SWING_BASE/SMALLCAP_MOMENTUM/
OVERSOLD_REVERSAL)이 후보를 독식하지 않게 **종류별 정원**. ARMED 좁게/WATCH 넓게.
왜: 단일 점수 정렬은 그날 잘 나가는 한 유형이 리스트를 다 먹어 다양성·견고성을 죽인다.

### ⑤ 반과적합 — 신규 신호는 reject_tracker 검증 후 본채택
새 신호/지표/데이터소스를 넣기 전에 **"이걸 켰으면 놓친 종목을 실제로 회수했나"**를
`v3_discord/scanner/reject_tracker/`로 측정하라. 측정 통과분만 본채택. 직관·V2주장만으로 추가 금지.
왜: 데이터·신호 추가는 거의 항상 "그럴듯"하지만 대부분 노이즈. 측정이 유일한 방어선(원칙 G).
V2의 alpha 수치는 **V2 주장**이지 V3 검증값이 아니다.

### ⑥ data-honest — 부재는 None/omit, 날조 금지
지표·데이터가 없으면 **None 반환 또는 신호 omit**. 0으로 채우거나 근사로 메우지 마라.
N/A와 "정말 0"을 구분하라(N/A flag 분리, 결손 많으면 confidence 하향).
왜: V2 VWAP 필드명 불일치(vwap_dev_pct vs vwap_chg) → 체이스 신호 100% 불발 사고. 추정 배선이 침묵 실패를 만든다(원칙 A).

### ⑦ LLM = advisor only
뉴스/카탈리스트 해석에 Ollama(로컬) 사용 가능하나 **최종 후보 채택·점수 override·진입 결정 금지**.
illegal output은 무시+로그. 왜: LLM은 환각·비결정. 자동매매 권한을 주면 사고.

### ⑧ 프로세스 분리 (env 설계 시)
v3_discord(스캔)와 v3_trader(주문)는 **서로 import 안 하고 키도 분리**. discord는 데이터 읽기 키
(DART/BOK/Naver/Discord) + **KIS 읽기전용**(계좌번호 미주입=구조적 주문불가)만. **KIS 주문키·
ENABLE_TRADING은 discord 금지**(boot guard). 왜: V2가 둘을 한 프로세스에 섞어 사고난 것이 V3 재설계의 출발점.

---

## 2. 데이터 가용성 맵 (설계 시 "이 데이터 쓸 수 있나" 즉답)

| 데이터 | 키/접근 | 쓸 수 있는 신호 | 주의 |
|---|---|---|---|
| pykrx / FDR / KRX | 🟢 keyless 무료 | universe·수급(외국인/기관)·공매도/대차·관리종목 지정·VKOSPI·섹터ETF·OHLCV | KR 코어. 1순위. |
| KIS (읽기) | 🟡 V2키 승계 | 실시세·호가·업종지수·프로그램매매·(재무 endpoint?) | 계좌번호 미주입=주문불가. 일부 필드 **월요일 probe 실측 필요**. |
| DART | 📄 V2키(`DART_API_KEY`) 승계 | Piotroski·SUE·CANSLIM·분기재무·부정공시·카탈리스트 | `dart_cache`(SQLite) 패턴 재사용(rate-limit). consensus EPS 없음→YoY proxy. |
| BOK ECOS | 🏦 V2키(`BOK_API_KEY`) 승계 | KR 매크로(기준금리·CPI) 레짐 | 보조 신호. |
| Naver 검색 API | 📰 무료등록 | **한국어 뉴스 헤드라인만** | ⚠️ **증권/시세/재무 API 없음**. 텍스트 검색뿐. 가격은 KIS/pykrx. |
| 분봉(intraday) | ⏳ probe 게이트 | ORB·VWAP reclaim·program accel | **월요일 KIS probe 전엔 설계만, 구현 보류**. 필드명 추정 금지(원칙 A). |
| US 데이터(Finnhub/Polygon/yfinance/FRED) | 보유하나 US중심 | US→KR 전이 보조만 | KR 종목 커버리지 약함. KR 코어에 쓰지 말 것. |

원칙: **돈 더 안 써도 KR은 무료 스택으로 거의 완비.** ₩10k/월로 살 KR 알파 데이터 없음
(컨센서스·기관 펀더멘털은 기관 가격대). 새 유료 소스 제안 전 "무료로 안 되나" 먼저 따져라.

---

## 3. 설계 워크플로우 (스캔 엔진/신호를 설계·평가할 때)

1. **분류 먼저**: 이 엔진은 어느 레이어인가? L1 hard filter / L2 scout / L3 classifier /
   L4 specialist(차트·펀더·수급·컨텍스트·뉴스) / L5 score&rank. (전체 로스터 → `docs/v3_scan_engine_design.md`)
2. **hard/soft 판정**: 거래 불가만 hard, 나머지 soft(불변식 ②).
3. **데이터 확인**: 입력 데이터가 위 맵에서 실제 가능한가? 분봉이면 probe 게이트. 부재 필드는 None(⑥).
4. **archetype 매핑**: 어느 archetype을 판정/보강하나? quota 단위와 일치시켜라(④).
5. **V2 선례 확인**: V2에 검증 로직 있나? 있으면 포팅+재검증(백지 설계보다 우선). 단 임계값은 출발점일 뿐.
   (V2 기능별 채택평가 → `docs/v2_analysis_feature_catalog.md`)
6. **과적합 게이트**: 임계값이 매직넘버인가? config화 + reject_tracker 측정 계획을 같이 제시(⑤).
7. **경우의 수 분기표**: 입력·시간·상태·데이터가용성별 기대동작을 표로(원칙 H). 그 뒤 구현.

설계 제안 시 항상 명시할 것: **(레이어, hard/soft, 데이터소스+가용성, archetype, 현 상태[built/stub/new],
임계값 calibration 계획, 측정 방법)**.

---

## 4. V2에서 답습 금지 안티패턴 (가드레일)

V2의 신호 엔진은 풍부하나 스코어링은 과적합. 발견 즉시 V3식으로 교정:
1. 매직넘버 binary gate(F≥7, 고정 bonus) → soft decile/percentile.
2. 단일 100점 종합점수(축 상충 은폐) → family 독립 계산.
3. hard/soft 혼동(품질 gate + bonus 혼용) → 거래불가만 hard.
4. N/A→0 동일화 → N/A flag 분리 + confidence 하향.
5. 과넓은 parameter grid(PBO/과최적화) → grid 크기 vs train/test 점검, 측정 검증.
6. 폐기권장 신호 채택(예: V2 Pullback MA20은 Sharpe 음수 → 금지).

---

## 5. 참조 문서 (필요시 읽어라)

- `docs/v3_scan_engine_design.md` — V3 스캔 엔진 **전체 로스터 + 우선순위 + 미결 결정** (설계 SSOT).
- `docs/v2_analysis_feature_catalog.md` — V2 분석기능 **전수 카탈로그 + V3 채택 평가 + 데이터 가용성**.
- `.claude/rules/architecture.md` — 프로세스 분리·펀넬 구조·포지션 관리·LLM 역할.
- `.claude/rules/principles.md` — 추정금지(A)·책임회피금지(B)·임시방편금지(C)·경우의수 선행(H)·버그 4요소(I).
- `CLAUDE.md` — 현재 단계·모듈 현황(무엇이 built/stub인지).

설계 전 최소한 `v3_scan_engine_design.md`의 해당 레이어 + 이 SKILL의 불변식을 맞춰보라.

---

## 6. 자가 점검 (설계 산출 전 통과)

```
□ 책임경계 A — 스캐너 over-filter 안 만드나(고recall 유지)?
□ hard는 거래불가만인가? 매력도를 hard로 막지 않았나?
□ 매직넘버/단일100점/절대 floor 없나? family 독립·상대 percentile인가?
□ archetype quota 고려했나?
□ 데이터가 실제 가용한가(맵 확인)? 분봉이면 probe 게이트 명시?
□ 부재=None/omit인가(날조·근사 없나)?
□ 신규 신호면 reject_tracker 측정 계획 있나?
□ V2 선례 확인했나? 임계값은 calibration 대상으로 뒀나?
□ LLM에 최종결정권 안 줬나?
□ (env설계면) discord/trader 키 분리·주문키 차단 지켰나?
```

하나라도 미통과 → 설계를 고치거나 불가피성을 명시하고 진행.
