# S5 — 관리·학습 재설계 (결과)

> 2026-07-11 완료. 커밋: `1691d14`(센서+벌크 이주)·`123ad31`(fill SSOT+hard gate)·`3455d9e`(큐 원장 D1~D3).
> coder STOP 1회(트리거 권위 이원화 적발) → lead 판정 D1~D3 후 재투입. 검증 = 최종 **9821 passed/0 failed**.

## 산출
① **체결 plant 센서 수리**(CROSS_REVIEW F1~F3): arrival≠fill 분리 기록(IS 잔차 산출 가능)·tick 정렬·LIMIT
플래그·size-aware fill(사이징과 단일 primitive) ② **fill SSOT**(PaperBroker — 3원화→2원화·byte-equal 실증)
③ **큐 = 권위 구동 진입 상태 원장**(mark_triggered·fire-after-save·재발주 차단·boot reconcile — 결정불변 증명)
④ **prior-write hard gate**(F4 — n≥50∧disjoint≥2∧top<30%·identity 정직 라벨·순서 함정 docstring lock)
⑤ engine/ 잔여 115파일 이주(signals·ranking·thesis·measurement → trade/ — engine은 candidate_brief만 잔류).

## 잔여 — 귀속
| 위험 | 해소 | 귀속 |
|---|---|---|
| shadow↔live 관리 tick 오케스트레이션 이원(결정핵은 공유 확인) | 드리프트 가드 pin 테스트 + 완전 수렴은 별도 트랙(측정 자산 보존 red line) | S6+/별도 |
| mark_triggered 상태기계 변경·shadow gate 정확화·leg2 fire 기록 | 점화 전 Grok 재검(기등재)·S6+ | 점화/S6+ |
| ADV plumb(√항 상시 활성)·IS decomposition 배선 | shadow 데이터 배선 후속 | S6+/shadow |
| live 잔차 캘리브(소액 실주문) | **owner 승인 게이트** — 그 전 환류 닫기 금지(hard gate+docstring lock) | owner |
