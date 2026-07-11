# S2 — 워치리스트 1급 큐레이션 SSOT (계약)

> research = [research.md](research.md) (판정 Q1~Q8). 해소 통점 = MASTER §0 (a)(b)(c). 신설이므로 이주 없음.

1. **목표 결과**: ①`trade/shared/paths.py`(경로 SSOT — data/ 4계층 루트+watchlist 상수) ②`trade/strategy/
   watchlist.py`(스키마·스토어·등록/제거 규칙 — Q1~Q7) ③scan_orchestrator 프로덕션 경로에 워치리스트 갱신
   훅(durable/on-demand 무관 기록 — 통점 a 해소) ④universe seed 역배선(filter_universe 직후 union·honest-skip
   — 통점 b 해소) ⑤등록/제거 기준이 코드+env로 존재(통점 c 해소).
2. **검증**: 신규 pytest(스토어 CRUD·idempotency·손상 fail-loud·버전 / 등록 게이트 분기표[원칙 H — cohort·
   태그·score컷 off 기본] / 제거 3경로[block-risk·stale 자동만·수동] / **seed 실증: 필터 탈락 종목이 seed로
   universe 합류** / 측정 스캔 미적용 격리) + 전체 pytest 실패집합 ⊆ 33(주말 네트워크) + ruff 0.
3. **제약**: trade-inert(랭킹·진입·사이징 무영향 — 워치리스트는 감시 대상 확대만). 측정 코호트 오염 금지(Q6).
   look-ahead 무관 영역이나 등록은 완료 스캔 산출만 입력. order-path 무접촉.
4. **경계**: 쓰기 = trade/strategy/watchlist.py(신설)·trade/shared/paths.py(신설)·trade/observe/orchestration/
   scan_orchestrator.py(훅+seed 최소 diff)·tests/. 금지 = thesis_store/tracker 수정(존치)·candidate_schema
   수정(2단 라벨은 S3)·dashboard/discord(S6)·engine/entry·risk·position·runtime.
5. **반복 전략**: opus coder 1기(슬라이스 a코어→b규칙→c seed 순차·슬라이스별 테스트) → lead 검증 → quant-reviewer
   검수 → result.md.
6. **완료 조건**: 1의 ①~⑤ + 2 검증 출력 인용 + 검수 verdict + 커밋.
7. **일시정지**: seed union이 reject_tracker/측정 스탬프의 모집단 정의를 바꾸는 부작용 발견 시 STOP(측정
   무결 — lead 판정).
8. **증거**: result.md.
