# 지지/저항 "선 → 구간(zone)" 설계 SSOT

> 대표님 지시(2026-06-13): 지지선/저항선을 단일 가격 '선'이 아니라 '구간(zone/band)'으로 구현해 진입에 반영.
> 산출: Codex GPT Pro 심층 도메인 조사 + research+design 워크플로(14 에이전트: 코드매핑→설계패널→적대검증).
> 적대검증 4렌즈가 설계결함 다수 적발 → **실코드 재현 검증 후** 수정한 게 아래 "확정 설계"다(원칙 A).

## 핵심 통찰

**단일 지지선 = `lo==hi`인 degenerate zone.** zone 승격은 alpha가 아니라 **리스크 기하 형상화**
(체결가 위치 + stop 깊이 + respect band). `level_confluence.py`가 이미 ATR-cluster zone(lo/hi/center/count)을
만들지만 **trade-inert**(측정 cohort뿐)였다 → 이를 진입 기하 좌표로 승격한다. measure-first(원칙 G): 선=폭0 zone의
환원이므로 zone-vs-line은 깨끗한 cohort split. family_scores/랭킹 무접촉.

## 도메인 조사 요약 (Codex GPT Pro xhigh)

- **Zone 정의**: 확정 swing-low 클러스터 + ATR 정규화 폭 + KRX 호가단위 outward 라운딩이 가장 방어적(자동화 친화).
  보조 confluence(독립 family count): MA20/50/200 spread·전일/전주 HLC+pivot/CPR·Fibonacci·라운드넘버. **hard gate 금지, 측정 feature.**
  Volume Profile(POC/Value Area)=KIS 분봉 volume-at-price 확보 종목만, Supply/Demand order block=실험 태그.
- **폭(width)**: cluster-spread(데이터가 만든 폭) 기본 → 얇으면 ATR noise floor → 최소 tick. 퍼센트 고정폭 최악.
- **진입**: first-touch 시장가 위험(KRX 급락주는 zone 관통). **touch=ARM, 진입=zone 내 resting-LIMIT.** V3는 이미 L1/L2
  resting-LIMIT(PULLBACK_LIMIT)을 쓰므로 zone이 그 LIMIT에 원칙 있는 위치를 줌.
- **Stop**: `zone_lo − 버퍼(ATR/tick)`, **수량은 실제 entry→stop 거리로 산정**(zone 상단 진입=R 큼→수량 작게).
- **KR 미시구조**: 호가단위 가격대별 상이·zone outward·매수LIMIT floor·stop sell-side floor·±30% 상한 밖이면 fail-loud.
- **측정**: 같은 symbol-date-anchor에서 line vs zone matched-pair forward·confluence-count 단조성·zone_width/ATR 분위.

## 확정 설계 — "Zone-as-generalized-line, geometry-only, additive-optional"

### 데이터 모델 (Slice W ✅ 완료 `a167cbf`)
`KeyLevels`에 optional 3종 추가: `support_zone_lo/hi: float|None`, `support_zone_count: int|None`. scalar `.support` **미변경**.
`_opt_zone` 검증: finite>0 · `lo<=hi`(lo==hi 합법=단일선) · all-or-nothing 트리플 · count int>=2.

**적대검증이 적발해 의도적으로 제외한 규칙(실코드 재현 검증):**
- ❌ `lo<=support<=hi` — **자가-DoS**. zone은 `.support`(min-merge)보다 넓은 좌표 집합을 클러스터링하므로 `.support`가
  nearest zone 밖인 건 정상. 재현: coords=[100,99,150,151]·price=160 → nearest_zone=(150,151)·.support=100 →
  `150<=100<=151`=False → 파일 전건 reject. **드롭 + 회귀 핀 테스트.**
- ❌ `±30%` zone sanity bound — category error. KR ±30%는 전일종가 대비 일일 가격제한이지 한 후보 내 두 정적 지지 간 간격
  제한이 아님. zone과 .support는 독립 계산이라 >30% 격차 정상. **드롭.**

### 생산 (Slice W ✅)
`candidate_ranker`가 이미 손에 든 `nearest_support_zone`(count>=2)의 lo/hi/count를 **flat** `key_levels`에 stamp.
zone은 여러 thesis의 support 좌표 집계라 per-playbook 아닌 flat(=candidate-level). `LEVEL_CONFLUENCE_n` 태그 유지.

### 소비 (order-path — Slice L1·L2, /codex-safety 게이트)
- **L1 (watcher + carry)**: `WatchResult +support_floor: float|None`. `watcher._pullback`: zone 있으면 **target=zone_hi**
  (first-touch·least-adverse·"풀백을 지지 구간으로 매수")·`support_floor=zone_lo` 운반, zone 부재 시 단일선 verbatim 폴백.
  **band 메커니즘은 미변경**(pct band를 trigger_ref=zone_hi에 그대로) → `observe_scheduler.compute_proximity`가
  trigger_ref+pct로 자동 lockstep(적대검증 proximity 발산 MAJOR 해소). zone은 flat이므로 paired>flat 우선순위는 anchor에만.
  `order_loop`가 `support_floor=watch.support_floor` 스레딩.
- **L2 (sizer — THE critical)**: `risk_sizer.size_long(+support_floor)`. `stop = min(atr_stop, support_floor − atr*0.5)`
  lowering-only(절대 안 올림→stop<entry 구조보장→naked-block 자동충족). **`per_share_risk = entry − stop` 재계산**
  (현 `risk_sizer.py:198`은 stop_distance=atr_mult*atr만 → zone-floored 깊은 stop이 주문엔 박히나 qty 미축소·예산초과
  =실측 확인 버그·`entry_decider.py:180 realized_risk`도 의존). raw_qty 재산출·post-min `0<stop<entry` 재검·아니면 _no_entry.

### 후속
- **L3 (DEFER)**: `LevelRespect` zone band(conditions.py + signals_assembler) — L1/L2 검증 후.
- **Slice 0 (BLOCKED)**: KR 호가단위 round-to-tick + ±30% clamp를 `kis_order_client` 단일 송신점에. **KRX/KIS 권위 호가단위
  테이블 1차출처 확보 전 구현 금지**(원칙 A)·owner+probe. zone과 독립(단일선 limit도 현 int() 절삭).
- **Slice M (데이터 누적 후)**: zone-vs-line·zone_width/ATR(percentile 버킷, 매직 경계 회피)·confluence_count forward edge
  DSR/PBO. ⚠️**정직**: 현 `tag_verdict`(prior-close→high)는 entry-price 독립이라 zone ENTRY 경제성(fill/MAE/R)은 측정 못 함
  → per-trade 추적 신설 필요. confluence_count→bounce(candidate-level)는 현 substrate로 측정 가능.

## 대표님 결정 (제 판단·근거)

1. **limit = zone_hi** (채택). 가격이 위에서 지지 구간으로 dip하며 체결="풀백을 지지에 매수"·정상 풀백서 안정 도달·least-adverse.
   현 동작(limit=cluster MIN=최저 지지선)은 비현실적 깊은 dip을 기다려 미체결=대표님이 지적한 "좋은 가격 도달해도 못 산다"의 원인.
   zone_hi는 지지 구간 도달 시 체결=대표님 의도 정합. (zone_lo=거의 무효화·미체결, center=정당화 무 → 기각.)
2. **측정 전 출하(원칙 G)**: zone STOP(L2)은 순수 리스크 기하=무조건 G-정합(+실버그 수정). zone ENTRY(L1, target=zone_hi)는
   진입 행동변경이나 ⓐ섀도우 모드 ⓑ대표님 명시 공격적 탐색 지침 ⓒ대표님 의도(지지 구간 매수) 정합 ⓓRANKING alpha
   미추가(confluence 가중은 Slice M 게이트) → **섀도우 출하 채택**, entry 경제성은 Slice M서 측정. 거짓 "측정됨" 주장 안 함.
3. **stop 버퍼 0.5×ATR** = ConfluenceParams 동일 스케일 재사용(신규 literal 아님). `SizingParams` env 노출 권장·paper 재보정.
