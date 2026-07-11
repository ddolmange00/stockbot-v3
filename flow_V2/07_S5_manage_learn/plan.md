# S5 — 관리·학습 재설계 (계약 — 얇게)

> research = 조사 세션 산출(2026-07-11 /loop #9 직후) + CROSS_REVIEW lead 판정. 순서 구속 = **F1/F2 센서
> 수리 → (수렴·큐 소비) → F4 hard gate. 환류 닫기는 게이트+live 잔차 파이프(owner 승인) 후 금지.**

판정: ①F1은 데이터 스레딩 fix(arrival 스키마 기분리·:941 진짜 arrival을 :2989로 관통) ②수렴(S5-3)은
F1/F2와 원자화하지 않음(별개 세션·Grok 의무) ③벌크 이주 = engine/ 잔여 전체(signals 75·ranking 9·thesis 2·
measurement 29·EOD scripts — S3 재작성은 완료 상태라 물리 이주+재배선만) ④측정 자산 보존 red line =
native setup_archetype·feature_snapshot·counterfactual 저널·Gen2 회계.

| 슬라이스 | 내용 | 게이트 |
|---|---|---|
| S5-1+2 | plant 센서: arrival 관통·kr_tick 반올림·LIMIT adverse 플래그·size_aware√항 fill 배선(사이징과 단일 계약) | 오프라인 replay에서 arrival≠fill 분포 실증·quant-reviewer |
| S5-5 | 벌크 이주(byte-identical): signals→trade/strategy/signals·ranking→trade/strategy/ranking·thesis 2→learn·measurement 29→learn/measurement·EOD scripts 재배선 | 전체 pytest·측정 무결 |
| S5-3 | shadow_lifecycle↔order_tick 수렴(브로커 어댑터 단일 경로·fill 3원화 해소) | 별개 세션·safety-auditor+Grok |
| S5-4 | 큐 소비자 배선(advance_all·record_fire·handoff·reconcile — 큐=진입상태 SSOT) | S5-3 직후 |
| S5-6 | F4 prior-write hard gate(n≥50∧disjoint≥2∧top<30% 코드 강제)+소표본 언어 동결 | S5-5 후 |

검증: 전체 pytest 0 failed 유지·ruff·경계=trade/·engine/(이주)·tests/. 실매매 금지·발주 경로 무접촉.
