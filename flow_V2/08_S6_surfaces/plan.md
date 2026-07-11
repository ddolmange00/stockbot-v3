# S6 — 운영표면 분리 (계약 — 얇게)

> D4 집행. 근거 = 착수 조사(크립토 crypto_dashboard_state 패턴·dashboard reader 9종·ops.py /watchlist)·
> S2/S4 이월(수동 워치 명령·무키 가드·export/sink 스레드·discord on-demand env·candidate_brief 귀속).

목표: ①trade 러너가 주기 JSON 스냅샷 export(data/observe/ — durable 소스[워치리스트·시나리오 큐·포지션·
성과·후보]에서 생성·honest-blank vs broken-blank 구분 필드) ②dashboard = export 직독 재소싱(봇 off에도
표시 — 통점 e 완결·loop 스냅샷 의존 제거) ③discord 무키(KIS_* 부재 강제 가드)+수동 워치리스트 등록/제거
명령(S2 코어 API 소비)+brief 경로 정리(candidate_brief → discord/ 귀속) ④telegram 표면 코드 분리(코어 sink
계약 유지) ⑤export/sink 스레드 러너 편입(S4-D 이월).

제약: 코어 import 0(표면은 파일만)·비밀값 export 금지·실매매 무접촉. 검증: 전체 pytest 0 failed·표면이
export만으로 렌더(코어 미기동 상태 테스트)·무키 가드 테스트.
슬라이스: A(export 생산자+스키마+러너 스레드) → B1(dashboard 재소싱)·B2(discord·telegram) 병렬.
