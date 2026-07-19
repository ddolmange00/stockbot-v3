# SYNC — 엔진 변경·무결성 프로토콜

> `aibrain/engine/`은 프로젝트의 고정 거버넌스 계층이다. 자율 루프가 직접 수정하지 않는다.

## 변경 조건

- 대표님의 명시적 지시가 있는 별도 거버넌스 작업에서만 변경한다.
- 변경 전 현재 파일, 사용처, 테스트, manifest 검증 방식을 확인한다.
- T0/T1 의미 변경은 변경 범위·rollback·독립 검토 결과를 기록한다.

## 적용 절차

1. 현재 `aibrain/engine/`과 `aibrain/ENGINE_VERSION` 확인
2. 변경의 tier와 안전 영향 분류
3. 관련 문서·검증기·훅을 함께 갱신
4. `aibrain/ENGINE_VERSION`을 semver 규칙에 맞게 갱신
5. `.venv/bin/python scripts/aibrain/manifest.py --generate`
6. `.venv/bin/python scripts/aibrain/manifest.py --verify`
7. `.venv/bin/python scripts/aibrain/validate_state.py`
8. 변경 근거와 rollback을 저널 또는 작업 보고에 기록

## 버전 규칙

- MAJOR: 승인 경계나 자율 권한 등 안전 의미의 비호환 변경
- MINOR: 새로운 가드·검증·현재 구조 지원 추가
- PATCH: 의미를 바꾸지 않는 문구·오타 수정

manifest 불일치는 우회하지 않는다. 누락 파일, 검증기 변경, 미재생성 중 어느 원인인지 확인해 해결한다.
