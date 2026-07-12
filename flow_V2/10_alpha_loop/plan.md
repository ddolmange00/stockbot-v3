# 알파 구체화 루프 — 백로그·계약 (캠페인 S0~S7 완주 후속 · owner 2026-07-11)

> 조사 2트랙(2026-07-12): 내부 지형 = researcher(전략 커버리지 file:line) · 외부 = Grok research
> (SEPA/CANSLIM 수치·네이버 테마·JFE overnight·ignition 실무컷·추세선 실코드 3종 — 신뢰도 등급 포함,
> 원문 = 세션 로그). 요지만 박제. 원칙 = prior-first(이론값 즉시 배선·shadow 재보정)·측정축은 cohort
> (family={}·trade-inert)·실매매 금지 불변.

## 슬라이스 백로그 (난이도·게이트 순)

| # | 항목 | 내용 | 게이트 | 상태 |
|---|---|---|---|---|
| A1 | **THEME_LEADER 배선** | detect_theme_clusters(완성·caller 0) orchestration 배선 + 클러스터 내 리더 판정(turnover/RS rank) + SCREENER_THEME_LEADER cohort + MPL 대장주 게이트 v1(RS_LEADER∧theme) + stale docstring 정정 | 없음(뉴스 표제 가용) | ✅ 2026-07-12 |
| A2 | **DAY_SCALP_VOLATILITY daily-proxy** | rvol≥2·turnover floor·atr14 상위·CLOSE_STRENGTH — screener_design.md:47 집행 | 없음 | ✅ 〃 |
| A3 | **LIMIT_UP_IMMINENT daily-proxy** | VOLUME_MONEY_SURGE∧CLOSE_STRENGTH∧OVERHEAD_SUPPLY∧LIMIT_UP_NEAR·MID∧시총 게이트 신설 — screener_design.md:46 | 없음(intraday 완성은 B2) | ✅ 〃 |
| B1 | **TRENDLINE producer** | trade/levels/trendline.py 신설(detect_swings 재사용·≥3터치∧무관통·score·as-of 투영·look-ahead 테스트) + level_map 배선(weight 1.5 prior) + TRENDLINE_WAIT 가산 refine(SUPPORT_WAIT→정밀화만·flip 금지·회귀 0) + 시나리오 자연 연결. 사다리 인접 = build_tranche_plan 불변식 독립 강제 lead 확인(plan_stop<전 leg·strict 내림·1R) | 없음 | ✅ 2026-07-12 |
| B2 | LIMIT_UP_IMMINENT·DAY_SCALP intraday 완성 | KIS 체결강도(raw)·OBI·분봉 rvol·전일고 돌파 — Grok 실무컷(체결강도≥150 3분·거래대금 50~100억) prior | **평일 probe** | ◻ |
| B3 | **CLOSE_BET 종가배팅** | 측정분 ✅(2026-07-12): SCREENER_CLOSE_BET_WHIPLASH cohort(4조건·honest-skip·turnover 50억 prior·matrix seed IMMEDIATE·RECLAIM) + velocity `<= now` 상한 이월수정. 세션 모델(15:20-15:30 동시호가) 실재 확인 — **집행 배선·overnight 수익 분해 = 평일 probe 후속** | 잔여 게이트 = 평일 probe | ✅측정 ◻집행 |
| C1 | **entry_strategy→집행 차별화** | C1a ✅(2026-07-12): 시나리오-우선 트리거(라벨+좌표=집행 SSOT·정합 게이트[라벨≡playbook 아키타입]·RETEST=pullback 정정·파리티 byte-보존). 검수 = safety-auditor MERGE-OK + **Grok 교차 실소환**(MAJOR-1 정합 게이트로 근본수정·반증 3건 실패=건전). C1b **✅구현 2026-07-12**(owner 승인 대안: C등급 사이징 0.5x 유지+IMMEDIATE만 금지 — 강등-only 순수 함수·order/observe 단일 소스·intent_demoted_by provenance·safety-audit MERGE-OK S0/S1 0·replay 표본 n≈5 불가 → 분기표 41건+통합 probe 대체[design_C1.md §C1b 정직 기록]·분포/net-R = forward shadow). 잔여 = C1c(RETEST 2-phase)·3축 상류 통일 | design_C1.md | ✅a ✅b ◻c |
| C2 | chandelier live 파리티 | ✅(2026-07-12): EntryDecision carrier 2필드 + decide/사다리 leg1 스탬프(shadow와 동일 소스·finite>0 가드) + position_store 영속(safety-audit **FIX-FIRST** 적발 — 미영속이면 재시작 시 파리티 침묵 소실 → 즉시 수정+roundtrip 테스트). raise-only 구조 증명(max+raise_only). 잔여: crash-window(OpenBuyIntent 미탑재 = 안전 방향 폴백)·risk_cut_done 미영속(pre-existing 형제) → 하단 등재 | safety-auditor(Grok = 점화 직전 예약 의견) | ✅ |
| C3 | Allocator(AB-0008) 배선 | **✅구현 2026-07-12**: allocator_cap_for_entry 어댑터(부호 변환 -pct/100·수식 SSOT=allocate_portfolio) → live 단일진입(size_long 직후 qty 축소·경계 1주 margin)+사다리 budget cap + shadow 동형 미러(_open_risk_committed_krw 추출 공유·read-only inputs). budget=heat 6% 단일 소스·Allocator=배분(resize)·heat=차단 backstop 층 분리. 기존 heat 차단 4테스트 = "축소 진입+총합≤예산 불변식"으로 계약 갱신(owner 비대칭 공격 정합·감사 렌즈6 = 완화 아님 판정). 검수 = safety-auditor **FIX-FIRST→해소**(S2: live base=예산→실현 risk 1줄 수정+파리티 pin — notional-cap binding 시 live 과축소 파리티 위반 적발). ADV liquidity = v1 미적용(정직 소스 부재 — N일 평균 turnover producer 후속) | ✅owner 2026-07-12 | ✅ |
| C4 | 3rd tranche 배선 | substrate 지원·실배선 2-leg | **✅owner 사다리 정책 확인 2026-07-12**(3차 leg 배선 승인) → 오프라인 검증 후 배선 | ◻ 승인(구현대기) |
| — | backlog 재동기화 | AB-0009 = 구현 완료 실측(stale) 반영 | — | ✅ 〃 |

## 외부 조사 요지 (Grok — 신뢰도 태그)

- **THEME_LEADER prior**(중): 클러스터 size≥3 ∧ 리더 = 클러스터 내 turnover rank ≤2 ∨ RS_LEADER ∧
  turnover floor(50~100억 prior) ∧ NOT LIMIT_UP_NEAR(과열 분리 측정). 네이버 테마 페이지는 비공식
  스크래핑이라 배제 — 자체 뉴스 클러스터 + 업종맵 축.
- **ignition 실무컷**(중하·과최적화 주의): 체결강도≥100 기본/≥150 3분 유지·당일 거래대금 50~300억·
  분당 10억(단일출처)·전일고 돌파. KIS raw 체결강도 ≠ V3 70/30 proxy(정직 표기).
- **종가배팅**(문헌 높음·KR 적용 중): JFE 2019 overnight alpha +3.47%/월(US·포트폴리오 평균) —
  KR 재현은 shadow cohort 필수. Whiplash 3조건 = 단일 블로그 prior.
- **추세선**(방법 높음): pivot 분리 0.2×range·터치 오차 0.06×range·돌파 0.08×range(pytrendline)·
  회귀 residual pivot + 무관통 기울기 최적화(neurotrader·파라미터 1개=윈도우).
- SEPA 8조건·VCP 스톱 7~8%(높음) = 기존 SEPA_STAGE2와 정합 — pivot-entry 시나리오 강화만 후보.

## 검수 기록 (A1~A3 — quant-reviewer MERGE-OK·S0~S2 0)
S3 5건 중 3건 즉시 수정(전원 결측 turnover 클러스터의 알파벳 리더 차단+회귀 테스트·mcap 결측
honest-skip 가드·docstring parity 오기), 2건 귀속: ①theme CMH 한계(within-day 공동움직임은 층화로
제거 불가 — 승격 probation 게이트가 흡수·tag_edge_report 자체 caveat 정직) ②리더 선택성(rank≤2 =
size-3에서 67% — shadow forward로 튜닝, 아래 표 B2와 병행). velocity 상한 미정렬(pre-existing)은
별도: compute_news_velocity에 `<= now` 상한 추가 검토(replay 미래표제 계상 잠재) → 다음 슬라이스.

## 잔여 위험 귀속 (C2 추가)
- crash-window 앵커 유실(OpenBuyIntent 미탑재): submit~fill 사이 크래시 재구성만 해당·fixed-R 폴백 =
  안전 방향(스톱 하락 없음). 닫힘 = OpenBuyIntent threading 후속 판정(점화 게이트 전 재검).
- risk_cut_done 미영속(pre-existing·이 diff 무관): 재시작 시 risk-cut 재적격화. 기본 OFF·1회 한정.
  닫힘 = position_store 형제 필드 추가 후속(C2와 동일 패턴 1줄).
- C2 Grok 교차 = 점화 직전 예약(safety-auditor 의견 채택 — raise-only가 구조 자명·비용 규율).
- **C1b Grok 교차 = 점화 직전 예약**(safety-auditor MERGE-OK 의견 채택 — 강등-only 기계증명·기존
  게이트 경로 재사용이라 diff 한정 자체 스택 충분. 점화 체크리스트에서 C2 와 함께 일괄 교차).
- C1b 분포·강등 빈도·net-R = forward shadow 측정(평일 재가동 후 intent 분포 diff —
  EntryEvalRow.intent_demoted_by 로 C1b 강등만 분리 계수). prior 조정(§G)은 그 후.

## 잔여 위험 귀속 (C3 추가 — safety-audit 2026-07-12)
- **S3(low/uncertain) 사다리 budget 경계**: 사다리 cap 은 1주 margin 미적용(build_tranche_plan per-leg
  floor 슬랙 의존) — 예산이 leg risk 합과 정확히 나누어떨어지는 degenerate 경계에서 armed leg 가 heat
  backstop(>=)에 걸릴 가능성. 닫힘 = **라이브 점화 전 사다리 leg1 arm→heat 경로 replay probe 1건**(점화
  체크리스트 등재).
- **pyramid add 미배선(설계 인정)**: add 경로는 allocator 미적용·heat backstop 전담(예산 초과 add 는
  게이트가 hard-block — 감사 렌즈3 확인). 닫힘 = add 경로 allocator 확장 여부는 forward 관측 후 판정.
- **ADV liquidity cap v1 미적용**: CandidateItem 에 평균 거래대금 소스 부재(당일 proxy = 부정직).
  닫힘 = N일 평균 turnover producer 신설 후 liquidity_stats 활성화(후속 슬라이스 — B2 probe 와 병행 후보).
- **latent(§3-J)**: ①liquidity v2 활성화 시 base 단위 혼재 재발 주의(S2 fix 로 원천 제거됨 — 파리티 pin
  테스트가 회귀 차단) ②capped_by="allocator_budget" 가 max_position 라벨 덮어씀(로깅 전용·cohort 측정
  시 분리 필요).
- **C3 Grok 교차 = 점화 직전 예약**(C1b·C2 와 일괄 — order-path 사이징 변경이므로 점화 체크리스트에서
  cross-model 필수).
- C3 throttle·resize 의 실효(축소 빈도·net-R 영향) = forward shadow 측정(평일 재가동 후).

## 잔여 위험 귀속 (B1 추가)
- trendline weight 1.5·touch_tol 0.25×ATR·penetration 0.1 = prior — shadow forward 보정(평일).
- TRENDLINE_WAIT refine 발동률·기존 SUPPORT_WAIT 대비 forward edge = shadow cohort 측정.

## 잔여 위험 귀속
- day-clustering: 테마 cohort 측정은 day-stratified 필수(기존 CMH 규율 승계) — A1 측정 소비자에 명시.
- B2·B3 probe = 평일 게이트(점화 게이트 4항과 병행). C3 = 정책급(사이징) — §7-8⑤ 오프라인 검증 선행.
