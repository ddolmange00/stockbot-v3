# APPROVAL — 인간 승인 경계 (엔진 불변)

> 자율 루프가 아래 영역에 **닿으면**: 자동 진행 금지 →
> backlog item `status: awaiting-approval`로 기록 → 대표님께 통보 → 다음 안전한 작업으로.
> 승인은 "이 변경, 이 범위, 이 만료조건"으로 명시적으로 받는다.

---

## ⛔ STOP — 반드시 사람 승인 (자율 진행 금지)

### 보안·시크릿
- 외부 API 연동 추가/변경, 엔드포인트·키·토큰 변경
- 시크릿/`.env` 값 변경, 인증/인가/권한 코드 수정
- 보안 문서 변경, 시크릿·로그의 외부 export

### 외부로 나가는 작용
- 외부 알림/메시지 발송(이메일·텔레그램·웹훅 등)을 새로 트리거
- 외부 서비스에 데이터 publish (한번 나가면 회수 불가)

### 파괴적·비가역
- 파일/디렉터리 삭제·덮어쓰기(생성하지 않은 것), data migration/delete
- production DB write, 되돌리기 어려운 인프라 변경

### 환경·자동화
- dependency 신규 설치/업그레이드/제거
- cron/스케줄러 **활성화**(자율 가동 자체를 켜는 것)
- 권위 파일(AUTHORITY가 가리키는 SSOT) 교체
- 엔진 sync overwrite(per-project engine을 master로 덮기)

### 도메인 위험 (CHARTER에서 추가 지정)
- 각 프로젝트가 CHARTER.md `forbidden`/`approval_required`에 도메인 위험을 추가한다.

---

## ⛔⛔ 영구 금지 (승인으로도 불가)
- 프로젝트 CHARTER가 "절대 금지"로 선언한 것 (예: CRYPTO의 실거래 발주).
  → 승인 요청조차 만들지 않는다. 제안 금지.

---

## ✅ 자율 허용 (승인 불필요, 단 POLICY + CHECKS 준수)
- 내부 로직 구현·버그 수정·리팩터
- 내부 테스트 추가/수정, 내부 문서 작성
- backlog/journal/memory/status 등 `state/` 기록
- 옵션 플래그 추가(default 값은 CHARTER 정책 따름)

조건: required checks 통과 + rollback plan 기록.
- `owner_approval_paths`(.env/시크릿) 접촉 → 자율 불가(대표님 승인).
- `high_risk_review_paths`(broker/risk/settings/data) 접촉 → 자율 가능하되 **독립 safety-auditor 검토 필수**
  (derived-impact 강제). 이 검토는 대표님 승인과 별개다.

---

## 승인 기록 양식 (승인 받으면 journal에 남김)
```
approval:
  item: <backlog id>
  what: <변경 요약>
  scope: <diff/command/영향 경로>
  approved_by: owner
  approved_at: <YYYY-MM-DD HH:MM>
  expires: <조건 또는 일시 — 1회성/이 사이클 한정 등>
```
승인 없는 경계 침범 = POLICY 자가점검 4번 위반 → PITFALLS 등록.
