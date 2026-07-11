# S4 — 진입·집행 직결 (결과)

> 2026-07-11 완료. 커밋 8: `ef28dab`(1~3 이주)·`ab818c0`(큐+역의존)·`393d36f`+`7ba27dc`(runtime 이주)·
> `5df8e2f`(enqueue)·`4b7c242`(큐 경계 컷오버)·`3f4c02b`(E2+러너)·`7f9e7dc`(검수 fix 7).
> 검수 = **v3-safety MERGE-OK(S0/S1 0) + Grok 교차(게이트 우회 반증 실패=건전·MAJOR 4→수정)** —
> verdict: `self-reviewed + cross-model (grok-4.5)`.

## 산출 (plan §1 대비)
① entry/risk/execute/manage/infra 실코드 완비(러너 포함·E1 편입분까지) ② candidate 파일 프로세스 경계 소멸
(동등성 2단 증명·표시 export 유지) ③ 시나리오 큐 영속(R4·fire-after-save·abort금지·loader/WatchQueue 폐기)
④ 단일 러너 `trade.infra.runner`(TRADE_MODE=shadow|live·스캔 in-process·supervise 편입) ⑤ 모드 2개(KIS 모의
제출 폐기·**live는 ENABLE_TRADING=false로 잠김**·RunMode.LIVE 파티션 분리) ⑥ env/trade.env.example(2줄 flip)
+ restart_bot 단일 spawn. 미이행: 무키 표면 가드(→S6)·launchd plist 정리(흡수 실확인 선결)·shadow_lifecycle
수렴(→S5 명시 이월)·export/sink 스레드(→S6).

## 검증
최종 **9790 passed / 2 skipped / 0 failed** · ruff clean · E2 8조합 probe(유일 허용 prod∧enable∧confirm) ·
발주 유일 지점 1곳·shadow 경로 order client 0 · risk/kill byte-identity(AST) · 컷오버 동등성(entry_evals
완전 동일·사문 아님) · 부팅 스모크(shadow dry·주문 0).

## 잔여 — 귀속
| 위험 | 해소 | 귀속 |
|---|---|---|
| 점화 게이트 4항(TR_ID side probe·live 파티션 clean·verdict 병합·지표피드 env 게이팅) | plan.md §점화 게이트 — 라이브 전환 전 필수 | 점화(owner 입회) |
| shadow_lifecycle↔order_tick 관리 이원 + record_fire/advance_all 소비자 배선 + candidate_view 축소 | S5 관리·학습 재설계(체결 plant 센서 수리와 원자 — CROSS_REVIEW 순서 함정) | S5 |
| 무키 표면 가드·export/sink 스레드·discord on-demand env 정합 | S6 표면 분리 | S6 |
| launchd plist 폐기(EOD 잡 흡수 매핑 실확인)·env 4키 문서화·docstring 구경로 잔재 | S7 청산 | S7 |
| validate_state PATH_IMPACT 구경로(S1 이월) | owner 승인 대기(엔진 보호) | 승인 대기 |
