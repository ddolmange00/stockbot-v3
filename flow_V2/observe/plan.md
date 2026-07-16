---
component: observe
updated: 2026-07-17
---

# observe — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음.

## 참고

- [goal.md](goal.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W3 — observe 소유분 (lead 승인 2026-07-17)

> 3-part 검수 완료(iter-4·opus). 핵심: key_levels 생산자 전수표 확보 — premarket_low=구조적 MISSING(분봉 fetch 09:00~라 항상 None)·premarket_high=생산자 전무·분봉 필드(orb/vwap/intraday_swing_low)는 INTRADAY 프로파일+top20 게이팅. B-5 정정: rvol 생산자는 shadow 실재(KisIndicatorFeed 자동 조립) — 진짜 갭=transient None fail-open 정책(원인 계측+hold 승격 판단=W1 연계).

| 슬라이스 | 내용 | 상태 |
|---|---|---|
| W3-4 | 접근성격 raw-fact 스탬프 — 기존 primitive 조합(get_rvol·obi_vote·execution_strength_vote·overhead_supply bucket)을 후보 fact로. 판정 라벨 금지(라우팅은 strategy 소유 — 이원화 경계) | [x] `ApproachFacts`(candidate_schema, additive-optional·byte-동일)={rvol(일봉 numeric)·buy_strength_pct(intraday_measurement raw_factors 재사용·게이팅→대개 None)·nearest_level_dist_atr(plain support/resistance·atr_at_scan 소스)}. **obi 방향·overhead bucket 은 engine_votes 에 이미 실려 재스탬프 안 함(이원화 금지 준수)**. candidate_writer `_build_approach_facts`(재fetch 0)·scan_complete 로그에 fact별 non-None 커버리지 카운터(평일 shadow 자동 계측). +30 TDD(분기표·round-trip·byte-parity). trade-inert |
| W3-1(공동) | premarket_low honest de-declare(strategy_spec trigger_chain·matrix 주석 정합) + 분봉 08:00 확장은 평일 KIS probe 게이트 | [x] S07 trigger_chain=("support",)·라이브 byte-identical(premarket_low 구조적 None)·재도입=KIS 프리 probe·matrix.py 는 premarket_low 주석 부재라 무변경 |

W3-7(분봉 closed-bar 버퍼)은 W1-C6로 이관 병합(entry 소유·swing_low fetch 패턴 재사용·rate-limit 1콜 공유). 미확인 잔여: 그룹A 조건부 필드 라이브 발화율 = 평일 shadow 커버리지 카운터(W3-4 동반).
