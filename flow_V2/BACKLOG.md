# flow_V2 — 열린 백로그 (알파 구체화 루프 후속·평일 게이트)

> 완료된 슬라이스(A1~A3·B1·B3측정·C1a/b·C2·C3)의 **설계·구현 내용은 각 계층 README로 흡수**됐다([../flow_V2/README.md](README.md)).
> 이 파일은 **아직 열린 작업**만 추적한다 — 각 항목 = 무엇·게이트·귀속 계층. 완료 시 계층 README로 이관하고 여기서 제거.
> (구 `10_alpha_loop/plan.md`의 열린 항목 승계. 완료분 이력은 git 이력 + 각 커밋 메시지.)

## 열린 슬라이스

| # | 항목 | 내용 | 게이트 | 귀속 계층 |
|---|---|---|---|---|
| **B2** | LIMIT_UP_IMMINENT·DAY_SCALP intraday 완성 | KIS 체결강도(raw)·OBI·분봉 rvol·전일고 돌파 — Grok 실무컷(체결강도≥150 3분·거래대금 50~100억) prior | **평일 probe**(장중 KIS 분봉·호가) | [observe](observe/README.md)·[strategy](strategy/README.md) |
| **B3-집행** | 종가배팅 집행 배선 | 측정 cohort는 ✅(SCREENER_CLOSE_BET_WHIPLASH). 종가 단일가(15:20-15:30) 매수·익일 시가 청산 **집행 배선** + overnight 수익 분해 측정 | **평일 probe**(종가 세션 실체결) | [entry](entry/README.md)·[learn](learn/README.md) |
| **C1c** | RETEST 2-phase | 돌파 관측 → 리테스트 limit 재무장 상태머신(현 v1 = pullback 근사) | 설계 선행(lead)·order-path 검수 | [entry](entry/README.md) |
| **C1-3축** | 라벨↔playbook↔candidate_types 정합 상류 통일 | 현재는 집행측 정합 게이트가 방어 — 랭커/매트릭스에서 라벨 부여 시 playbook 아키타입 검증 | 설계(lead) | [strategy](strategy/README.md)·[entry](entry/README.md) |
| **C4** | 3rd tranche 배선 | 2-leg → 3차 leg(구조-only·anti-martingale·1R cap 유지). **owner 승인 2026-07-12** — 구현 진행 중(C4a) | 오프라인 검증(사다리 replay) → safety-auditor | [entry](entry/README.md) |

## 잔여 위험 (해소 메커니즘·귀속)

- **C1b 분포·강등 빈도·net-R** — forward shadow 측정(평일 재가동 후 intent 분포 diff·`EntryEvalRow.intent_demoted_by`로 C1b 강등만 분리 계수). prior 조정(§G)은 그 후. → [entry](entry/README.md).
- **C2 crash-window 앵커 유실** — submit~fill 사이 크래시 재구성(OpenBuyIntent 미탑재)만 해당·fixed-R 폴백 = 안전 방향. 닫힘 = OpenBuyIntent threading 후속(점화 전 재검). → [manage](manage/README.md).
- **risk_cut_done 미영속**(pre-existing) — 재시작 시 risk-cut 재적격화. 기본 OFF·1회 한정. 닫힘 = position_store 형제 필드 1줄. → [manage](manage/README.md).
- **C3 ADV liquidity cap v1 미적용** — CandidateItem에 평균 거래대금 소스 부재(당일 proxy = 부정직). 닫힘 = N일 평균 turnover producer 신설(B2와 병행 후보). → [risk](risk/README.md)·[observe](observe/README.md).
- **C3 throttle·resize 실효** — 축소 빈도·net-R 영향 = forward shadow 측정(평일). → [risk](risk/README.md).
- **B1 trendline prior**(weight 1.5·touch_tol 0.25×ATR·penetration 0.1) — shadow forward 보정. TRENDLINE_WAIT 발동률·SUPPORT_WAIT 대비 edge 측정. → [levels](levels/README.md)·[strategy](strategy/README.md).
- **theme cohort day-clustering** — within-day 상관은 CMH 층화로 제거 안 됨 → 승격 probation 게이트가 흡수. → [strategy](strategy/README.md)·[learn](learn/README.md).
- **점화 게이트**(라이브 전) — order-path 사이징·트리거 변경분(C1b·C2·C3)은 **Grok 교차 실소환** + 장중 실관측 + TR_ID/264봉/rate probe 필수. self-reviewed 상시 잔여(no cross-model)를 흡수하는 귀속처.

## 문서 재편 중 표면화된 아키텍처 결함 (계층 미러 작성 부산물 — 별도 판정)

- **shared → 코어 역의존 6건**(기저층 규칙 위반): `contracts/{candidate_schema:17,grant_reconstruction:33}`→trade.strategy·`{scanner_models:10,quant/market_regime:17}`·`utils/{time_utils:7-13,log_partition:19}`→trade.observe. 각 파일이 자체 주석으로 사유 명시(리터럴 재선언 방지 등) — "의도된 예외 승인" vs "market_data를 shared로 재승격" 판정 필요. → [shared](shared/README.md) §7.
- **execute 미배선 모듈 2종**: `protective_order_manager`·`kis_order_view` 프로덕션 import 0건(라이브는 order_loop `_detect_naked` synthetic-stop·잔고 paper 뷰로 대체). "미완 배선" vs "의도된 대체" 판정 필요. → [execute](execute/README.md).
- **levels 이중 클러스터**: `level_map`·`level_confluence`가 `cluster.py` 프리미티브를 각자 다른 투영으로 소비 — 재통합 필요 여부는 S3 소비 배선 재확인 시. → [levels](levels/README.md).
