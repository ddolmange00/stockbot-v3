"""스캐너 펀넬 파이프라인 — 후보 처리 오케스트레이션 단계.

engine_router(라우팅)·specialist_runner(specialist 실행)·candidate_type_classifier(분류)·
family_score_aggregator(점수 통합)·candidate_ranker(랭킹)·candidate_writer(후보 파일 쓰기)·
scan_orchestrator(펀넬 조립). 2026-06-14 역할별 그룹화(대표님 지시). 동작 불변.
⚠️ engine_registry(엔진 토글 SSOT)·scan_profile·activation_policy는 config/policy라 scanner/ 잔류.
"""
