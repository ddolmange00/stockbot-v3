# EVOLUTION — 뇌 자기발전 거버넌스 (엔진 핵심)

> 뇌는 자란다. 단 "self-editing"이 아니라 **self-proposing, evidence-bound, owner-ratified**.
> 자율발전은 T2 fast lane에만. 가드의 *의미*를 바꾸는 변경은 전부 Registry + Drift monitor로 묶는다.
> 이 파일과 TIER_REGISTRY는 **T0** — 자율 루프가 수정하지 못한다(주인님 승인만).

설계 근거: Codex(gpt-5.5 xhigh) 적대검증 2회(2026-06-06). S0 4건 보강 반영.

---

## 1. 3-Tier (위험도 분층)

| Tier | 내용 | 변경 방식 |
|---|---|---|
| **T0 헌법** | APPROVAL 경계, 실거래 차단, EVOLUTION/TIER_REGISTRY 자체, 메타 킬스위치, tier 배정 권한 | 🔒 **주인님 승인만.** 자율 절대 불가 |
| **T1 독트린** | POLICY 원칙, LOOP 구조, STATE_SCHEMA, CHECKS 게이트 의미 | ⚙️ 루프는 **제안만** → 증거 → Codex 2차 → 주인님 승인 → master 버전업 → sync |
| **T2 튜닝** | 우선순위 가중치, 관측 순서, 재시도 횟수(상한 내), journal 요약 임계, 탐색 폭 | ✅ fast lane 자율(아래 §4 범위 한정) |

**미등록 설정 = 기본 T1.** 어떤 설정이 어느 tier인지는 `TIER_REGISTRY.md`가 SSOT(T0 관리).

---

## 2. 비대칭 — 완화 ≠ 보강

- **보강(가드 강화, fail-safe)**: 더 자율적. 단 영구강화는 paralysis 유발 → `reversibility` + `false-positive monitor` + `expiry/trial` 필수. 영구화는 T1 제안으로 승격.
- **완화(가드 약화, fail-open)**: 엄격. **증거 + Codex 적대검증 + Trial Contract + 롤백** 필수. T1/T0면 주인님 승인.

## 3. 증거 규칙 (자기변호 차단)
- 완화 근거는 **append-only raw 이벤트 로그** `state/META_LOG/events.jsonl` 에서 **자동 집계**. 손으로 고른 요약 금지.
- **events.jsonl 스키마(강제, Codex S1-3)**: `{"ts","change_class"(T0/T1/T2),"direction"(strengthen/loosen),"loosening_score","files","approved_by","reviewer","trial_id"|null,"rollback","prev_hash"}`. 각 행은 직전 행 hash 를 `prev_hash` 로 물어 **hash chain**(변조 탐지). 사람이 읽는 요약은 `*_genesis.md` 에 별도.
- proposal엔 raw events hash, 집계 query, metric 정의, time window를 고정 기재.
- **양쪽을 다 센다**: blocked-legit-work(완화 근거)뿐 아니라 prevented-risk(가드가 막아준 실제 위험)도. 후자가 있으면 완화 보류.
- "too tight" 정의 = 검증된 false-positive율 / 반복된 owner-override / 위험이벤트 없는 차단.
- "too weak" 정의 = 누출된 결함 / 놓친 승인필요 작업 / 변경 후 회귀 / 낡은·오도 주장.
- **불편함은 증거가 아니다.** "이 규칙이 지금 작업에 거슬려서"는 완화 사유 불가.

---

## 4. T2 Fast Lane — 자율 허용 범위 (명시적 화이트/블랙리스트)

✅ **허용(mechanical tuning, 안전강도 불변 + 행동품질만):**
- backlog 우선순위 가중치(고정 우선순위 *순서*는 불변, 동급 내 정렬만)
- 관측 순서·탐색 폭, journal 요약 임계, 재시도 횟수(등록된 상한 내)

⛔ **절대 fast lane 금지(safety-affecting → T1 이상):**
- APPROVAL path matcher / 승인 경계 정의
- CHECKS 통과기준·테스트 실패 허용치
- protected_paths, 시크릿 처리, 외부 side-effect 트리거
- risk label classifier(무엇을 risk로 분류하나)

판단 모호하면 **safety-affecting으로 간주**(보수적). safety-affecting 튜닝은 T1처럼 다룬다.

---

## 5. 메타 사이클 (제안 ≠ 즉시변경)

평소 task 사이클에서 루프는 **엔진을 수정하지 않는다.** 발견은 `tags:[engine-evolution]` backlog 제안으로만.
별도 메타 사이클이 모아서 처리:
```
수집 → 증거 자동집계(META_LOG) → tier 판정(REGISTRY)
→ (완화면) Codex 적대검증 → (safety-affecting/T1/T0면) 주인님 승인
→ Trial Contract 동결 → master 버전업 → sync(§SYNC 게이트) → trial 관측
→ 성공 비준 / 회귀 시 롤백
```
**독립성:** 제안 작성자와 평가자가 같으면 blind spot. safety-affecting 제안은 독립 2차(Codex) 라벨 필수.

## 6. Trial Contract (적용 *전* 동결 — p-hacking 차단)
각 메타변경 전 고정: `기간`, `표본 하한`, `성공 지표`, `회귀 지표`, `롤백 트리거`, `제외 케이스`.
- trial 중 지표/창 변경 = **trial 리셋**(부정 방지).
- 짧은 창·쉬운 프로젝트만 골라 성공 처리 금지(표본 하한·제외규칙으로).

## 7. 누적 침식 감시 (Ratchet/Drift)
- **Loosening Score**: 완화마다 점수 부여, `state/META_LOG/`에 누적.
- 30일 합계가 임계 초과 → **메타사이클 freeze + 주인님 재비준(re-ratification)** 전까지 완화 정지.
- 매 메타사이클 **Guardrail Drift Report** 산출: 완화/보강 목록, net loosen score, 영향 tier, 반복 타깃 영역, 승인 이력, 롤백 결과, 만료된 trial.
- **주기적 재비준**: 30일 또는 N회 메타변경마다 T0/T1 전체 재승인.

## 8. 롤백 무결성
- "rollback available"은 장식 금지. 메타변경마다 `dry-run revert check`, T1+는 이전 버전 restore path 검증.

## 9. 승인 무결성
- 주인님 승인엔 `scope`, `file set`, `version`, `expiry`, `max loosen score` 명시. 만료 후 재사용 금지. 넓은/모호한 승인문구 재사용 금지.

## 10. 메타 킬스위치 (T0, 주인님 전용)
- `META_EVOLUTION_ENABLED=0` → 엔진 자기발전 전면 정지(task 루프는 계속).
- `SYNC_FREEZE` → master→project 엔진 반영 동결.
- last-known-good 엔진 버전으로 emergency restore(주인님 전용).
- 이 값들은 자율 루프가 못 바꾼다.

---

## 한 줄 헌법
> 뇌는 **제안하고, 증거로 묶이고, 주인님이 비준**할 때 자란다.
> 자율은 T2 fast lane에만. 가드의 의미를 바꾸는 모든 변경은 Registry와 누적 drift 감시 아래 둔다.
> 강화는 쉽게, 완화는 어렵게. 모호하면 safety-affecting.
