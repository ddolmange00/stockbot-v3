# S0 — 뼈대 확정 (계약)

> research = [../00_MASTER_PLAN.md](../00_MASTER_PLAN.md) §1 (조사 3트랙 확정 사실이 S0의 research를 겸함 — 별도 research.md 생략).
> D1 방화벽 재정의 ✅owner 승인(2026-07-11).

1. **목표 결과**: ①`trade/` 트리 실재(폴더 10개 + 각 DESIGN.md 골격 + trade/README.md 이주 규율) ②이주 지도
   전수 매핑표(`migration_map.md` — engine/·v3_*·out_*·dashboard·shared 데이터·tests 전 파일 → 새 위치·처분·귀속
   스테이지) ③러너·env 재설계 문서(`runner_env_design.md` — 단일 프로세스 데몬 구성·env 통합·shadow→live 전환
   단순화·boot guard 재설계). **코드 이동·수정 0** (문서·빈 골격만).
2. **검증**: 매핑표 전수성 = `git ls-files` 카운트 대비 누락 0 확인(스크립트 대조) · DESIGN.md가 master plan
   §2-A와 모순 0 · 러너 설계가 §3 불변식 위반 0 (lead 직접 대조).
3. **제약**: 기존 코드·테스트·env 파일 무접촉. `flow/`·`us_flow/` 무수정.
4. **경계**: 쓰기 허용 = `trade/`(신설 문서만)·`flow_V2/01_S0_skeleton/`. 그 외 전부 읽기 전용.
5. **반복 전략**: opus 서브 3기 병렬(매핑/트리·DESIGN/러너·env) → Fable ground-truth 대조 → 보완 → result.md.
6. **완료 조건**: 1의 ①②③ 실재 + 2의 검증 출력 인용 + result.md 박제 + 커밋.
7. **일시정지 조건**: 매핑 중 소유권 모호 모듈(두 폴더에 걸침) 발견 시 lead 판정(작업 중단 아님·판정 기록).
8. **증거 기록**: result.md에 검증 출력·미해결 판정 목록.
