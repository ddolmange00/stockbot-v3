# SYNC — master ↔ project 엔진 동기화 프로토콜 (엔진 불변)

> 패키지 매니저 없이 `~/aibrain/`(master)와 `<project>/aibrain/engine`(copy)이
> 시간이 지나며 표류(divergence)하는 것을 통제한다.

---

## 원칙
- **단방향**: 개선은 master(`~/aibrain/`)에서만 한다. project 쪽 engine은 read-only 복사본.
- project engine에 로컬 수정이 생기면 그것은 "customization"이 아니라 **"upstream divergence"**다 → drift로 표시, 승인 없이 덮지 않는다.
- engine 변경은 `~/aibrain/VERSION`을 semver로 올린다.

## 동기화 절차 (project로 새 엔진 반영)
```
1. dry-run     : master engine vs project engine diff 산출
2. drift report: project 쪽에 로컬 변경(divergence)이 있나 검사
3. risk class  : 이 diff가 T1/T0(POLICY/APPROVAL/EVOLUTION/TIER_REGISTRY) 의미를 건드리나 분류
4. approval    : overwrite 또는 T1/T0 변경이면 → 주인님 승인 (sync가 메타변경 우회로 안 되게)
5. copy        : engine/ 복사, ENGINE_VERSION 갱신
6. verify      : MANIFEST 해시 일치 + dry-run revert check
7. journal     : SYNC 결과 + risk class + changelog 를 state/JOURNAL/ + state/META_LOG/ 에 기록
```
**SYNC_FREEZE(T0)** 가 켜져 있으면 sync 전면 동결.

## 무결성
- master는 `engine/MANIFEST.sha256`(각 엔진 파일 해시)를 유지(릴리스 시 생성).
- project는 `ENGINE_VERSION` + 설치 시점 manifest로 자기 엔진이 변조됐는지 검사 가능.

## 버전 정책 (semver)
- MAJOR: LOOP/POLICY/APPROVAL의 의미가 바뀜 (모든 프로젝트 재검토 필요)
- MINOR: 가드레일·스키마 추가 (하위호환)
- PATCH: 문구·오타·명료화

## 표류 발견 시
project engine이 master와 다른데 그 차이가 의미 있으면 → master에 backlog로 올려
master에서 정식 반영 후 다시 sync. project에서 직접 고치고 끝내지 않는다(P7 엔진 불변).
