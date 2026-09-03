"""스캐너 데이터소스 — KIS/KRX/Naver/DART 외부 API fetcher·provider.

엔진(신호/게이트)과 데이터배관을 분리(2026-06-14 역할별 그룹화, 대표님 지시). kis_*(한국투자증권
REST)·krx_*(KRX Open API 키 방식·로컬 봉 아카이브 — MDC 로그인 경로는 DK-18 S8 에서 삭제)·
naver_news·dart_client. ⚠️ 신호 수식(broker_flow·news_velocity·
dart_disclosure 등)은 scanner/에 남김(provider만 이동). 동작 불변. 방화벽: scanner 내부.
"""
