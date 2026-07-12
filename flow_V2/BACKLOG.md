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
| ~~**C4**~~ | ~~3rd tranche 배선~~ | ✅ **구현 완료(2026-07-12 C4a)** — 2-leg → 3-leg 전 경로: placement leg3(구조-only·ATR 폴백 없음)·조립 2종 공유 헬퍼(불성립=2-leg 폴백·스톱 재도출)·shadow pending 순회 일반화(중간 leg 침묵 누락 해소)·live LadderTrigger leg3+rearm·boot 크래시-윈도우 rearm(감사 S3 즉시 해소). safety-auditor MERGE-OK. 오프라인 검증 = 분기표 28 테스트(사다리 경계 replay 표본은 점화 게이트 귀속) | 잔여 = 점화 게이트 + C4a 잔여 위험 3건(아래) | [entry](entry/README.md) |

## 잔여 위험 (해소 메커니즘·귀속)

- **C1b 분포·강등 빈도·net-R** — forward shadow 측정(평일 재가동 후 intent 분포 diff·`EntryEvalRow.intent_demoted_by`로 C1b 강등만 분리 계수). prior 조정(§G)은 그 후. → [entry](entry/README.md).
- **C2 crash-window 앵커 유실** — submit~fill 사이 크래시 재구성(OpenBuyIntent 미탑재)만 해당·fixed-R 폴백 = 안전 방향. 닫힘 = OpenBuyIntent threading 후속(점화 전 재검). → [manage](manage/README.md).
- **risk_cut_done 미영속**(pre-existing) — 재시작 시 risk-cut 재적격화. 기본 OFF·1회 한정. 닫힘 = position_store 형제 필드 1줄. → [manage](manage/README.md).
- **C3 ADV liquidity cap v1 미적용** — CandidateItem에 평균 거래대금 소스 부재(당일 proxy = 부정직). 닫힘 = N일 평균 turnover producer 신설(B2와 병행 후보). → [risk](risk/README.md)·[observe](observe/README.md).
- **C3 throttle·resize 실효** — 축소 빈도·net-R 영향 = forward shadow 측정(평일). → [risk](risk/README.md).
- **B1 trendline prior**(weight 1.5·touch_tol 0.25×ATR·penetration 0.1) — shadow forward 보정. TRENDLINE_WAIT 발동률·SUPPORT_WAIT 대비 edge 측정. → [levels](levels/README.md)·[strategy](strategy/README.md).
- **theme cohort day-clustering** — within-day 상관은 CMH 층화로 제거 안 됨 → 승격 probation 게이트가 흡수. → [strategy](strategy/README.md)·[learn](learn/README.md).
- **랭킹 주입 잔여**(quant 검수 latent·2026-07-12 "전부 주입") — ①momentum family 내 rs/residual/dynamic 3-rating 고상관 시 한 construct 의 family-내 삼중 실효 가중(~75% vs sector ~25% — cross-family 인플레는 family-mean 이 구조적 차단·계산 무결) → shadow 에서 rating 상관 실측 후 de-dup/축소 판정 ②단방향 flow 태그(supply/credit/broker) = 100 또는 absent(감점 불가 coarse-binary) — 발생률 높으면 비변별 → flow_cohort per-tag forward edge 로 검증·연속값(streak 일수·cover_drop) 스케일링 승격은 그 후. → [strategy](strategy/README.md).
- **배치2 전략 신설 잔여**(quant 검수 latent·2026-07-12) — ①wyckoff `support`(레인지 저점) 전역 min-병합이 타 셋업의 support_break veto/arming 임계와 상호작용할 여지(momentum_pullback 승인 관행 상속·현재 무해) → forward shadow 에서 support 병합 분포 관측 ②S10 manage(tp2 1.5R vs 이론 "레인지 상단")·검색식 5종 prior → shadow forward 보정(원칙 G) ③검색식/S10 발화율·edge = per-tag forward 측정 자동 커버(day-cluster 축은 CMH 층화 해석). → [strategy](strategy/README.md)·[entry](entry/README.md).
- **C4a 3-leg 잔여 3건**(감사 latent·2026-07-12) — ①weights 3-tuple 직접 주입 시 2-leg 폴백이 len 불일치로 전체 무산(현재 도달 불가 — 3-leg 전용 배분 env 신설 시 `_three_leg_weights`/폴백 경로 동시 확장으로 닫힘·설계 lock) ②leg3 앞당김의 침투 게이트가 leg1 존 기준이라 3차 rung 에선 사실상 상시 충족(shadow-live 파리티 보존 — 실효는 forward shadow 앞당김 빈도 관측 후 leg별 게이트 도입 판정) ③조기체결 leg2 축소분 대비 leg3 계획 qty 초과 가능(leg별 1R 예산 보존 = 기존 2-leg 조기체결과 동형 — forward 관측만). → [entry](entry/README.md).
- **KR 경계 가드 AST 홀**(US U1 검수 발견 2026-07-12) — `test_layer_boundary.py` extractor가 `from trade.shared.utils import kr_tick`류 부모-모듈 import를 미수집(house style은 전부 leaf import라 실사용 evasion 0·저위험). 닫힘 = US 가드(`test_us_layer_boundary.py._imported_modules` — from-parent도 수집) 동형 하드닝 1함수 이식. → shared 가드 정비 커밋.
- **점화 게이트**(라이브 전) — order-path 사이징·트리거 변경분(C1b·C2·C3·**C4a**)은 **Grok 교차 실소환** + 장중 실관측 + TR_ID/264봉/rate probe 필수(+C4a: 사다리 경계 replay probe·크래시-윈도우 leg3 rearm 실확인). self-reviewed 상시 잔여(no cross-model)를 흡수하는 귀속처.

## 문서 재편 중 표면화된 아키텍처 결함 — 해소·판정 완료 (2026-07-12)

- **shared → 코어 역의존 6건 → ✅ 해소(2026-07-12)**: 뿌리 = 순수 어휘 모듈 3개(`strategy_catalog`·`daily_bar`·`market_session`, import 0)가 코어 층에 잘못 거주. `strategy_catalog`·`daily_bar` → `trade/shared/contracts/`, `market_session` → `trade/shared/` 루트로 `git mv`(이력 보존). 6개 import 전부 shared 내부화. 재발 방지 = `tests/unit/test_layer_boundary.py::test_shared_never_imports_core`(AST 기계 강제). → [shared](shared/README.md) §7.
- **execute 미배선 모듈 2종 → ✅ 청산(2026-07-12)**: `protective_order_manager`·`kis_order_view` 프로덕션 import 0 확인 후 테스트 동반 `git rm`(판정 = "의도된 대체" — 라이브는 order_loop `_detect_naked` synthetic-stop·잔고 paper 뷰가 전담). → [execute](execute/README.md).
- **levels 이중 클러스터 → ✅ 판정 "의도된 분리(결함 아님)"(2026-07-12·lead)**: `level_confluence`=측정 cohort(count 투영)·`level_map`=집행 좌표(강도 투영)이고 프리미티브 `cluster.py`는 이미 SSOT. 병합하면 측정 튜닝(confluence tolerance 0.5)이 집행 좌표(map tolerance 0.5)에 파급되는 결합 발생 — 두 tolerance 노브는 용도 상이(측정 vs 집행)라 독립 튜닝이 정당. 재통합 불요. → [levels](levels/README.md).
