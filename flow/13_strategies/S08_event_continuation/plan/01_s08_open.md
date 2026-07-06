# S08 — EVENT_CONTINUATION 개방 (catalyst 인프라 + producer 승격 · 2026-07-06)

> 이중 반죽음 해소: ①catalyst_age_sec 생산자 부재(= catalyst_confirm dead gate, NA never passes)
> ②EVENT_CONTINUATION playbook emit 생산자 0(gap_up_continuation = 의도적 vote-only).
> 조사 = 2026-07-06 내부 실측(researcher — 이 문서 §근거) + `S07_gap_fill/research/01_manage_priors.md`.
> AB-0004 귀속. prior-first·자격 게이트만·manage 값 무주입(아래 §3 근거).

## 1. 확정 사실 (실측)

- catalyst_confirm 소비 2경로 모두 기배선: 스캔측 `activation_policy._SIGNAL_DEPENDENT_CONDITIONS`
  (`catalyst_age_sec` 이 available_levels 에 없으면 조건 자체 드롭)·트레이더측 `CatalystConfirm.evaluate`
  (signals map 부재 → NA → 영구 PENDING). **key_levels 에 catalyst_age_sec 이 실리는 순간 양측이
  자동 부활**하도록 설계돼 있음(activation_policy.py:79-81 주석의 예언 경로).
- **DART = catalyst 원천 불가(데이터 게이트·정직)**: 수집 필드 `rcept_dt` = YYYYMMDD 일 단위(시분초
  없음) → 세션-윈도우(기본 6.5h) 초 단위 신선도 산출 불가. DART 의 역할 = 부정공시 block_entry
  hard-filter(기존 `DisclosureAssessment.block_entry` 재사용 — 質 필터).
- **Naver 뉴스 pub_date = 초 단위 실존(유일 원천)**: `news_velocity` 엔진·provider·enrich 배선 기존재 —
  확장만 필요. 재탕/재배포 왜곡(Tetlock — S07 research) → age 단독 자격 금지·surge 복합.
- gap_up_continuation 디텍터·vote 는 살아있음(`GAP_UP_CONTINUATION_DETECTED`) — 승격만 절단된 상태.
- EVENT_DRIVEN candidate_type = 순수 RVOL 라벨(catalyst 실재 증거 아님) — S08 자격축으로 쓰면 오탐.

## 2. 변경점 (한 슬라이스·동커밋)

1. **catalyst_age_sec 생산**: `news_velocity` 시그널에 `latest_pub_date` 노출 → `enrich_news` 가
   `catalyst_age_sec = (news_now − latest_pub_date).seconds` 를 **key_levels 로 stamp**(surge
   qualifies 와 분리 — fresh 기사만 있어도 stamp·측정/게이트 겸용). 트레이더측 `signals_assembler`
   가 후보 kl 에서 이 값을 signals map 으로 소싱(현 명시 OMIT 해제).
2. **EVENT_CONTINUATION 승격 자격 게이트**(`gap_up_continuation_engine` 어댑터):
   `갭업 continuation 형상(기존 디텍터 판정) ∧ NEWS_VELOCITY_SURGE 실재(재탕 왜곡 방어·복합 자격)
   ∧ catalyst_age_sec ≤ 세션 윈도우 ∧ prior_high/resistance 유효(트리거 체인 도달성) ∧ 부정공시
   block_entry 아님(質 필터)` → `allowed_playbooks=["EVENT_CONTINUATION"]` + 관련 kl. registry
   emits·firewall 핀 동커밋(S02/S05/S03d 선례 4번째).
3. **catalyst 유형 스탬프(측정축·값 아님)**: 공시표제/뉴스 기반 조분류(earnings/order_win/political/
   other)를 provenance 측정 스탬프로 — shadow cohort 가 유형별 net-R 분리(§3 의 후속 값 판단 입력).
   분류 불가 = None(honest).

## 3. manage 값 = 무주입 유지 (이론 근거 — "중도 보간 기각")

S07 research 실증 축이 **반대 방향**: 어닝 PEAD = drift 지속 → **보유**(러너 보존) ↔ KR 수주공시
(n=6,072) = 익일 반전 → **빠른 익절**. 정치테마 = 배제. 한 중도값으로 뭉개면 두 유형 다 훼손 —
"대충 짐작 수치 금지"(owner 2026-07-06). → v1 = 글로벌 기본 manage + §2-3 유형 스탬프로 shadow
유형별 cohort 축적 → 유형 분기 manage(또는 전략 분할)는 표본 후 후속 슬라이스.

## 4. 검증·귀속

- [ ] TDD: ①kl 스탬프 생산(fresh only·surge 무관)·②assembler 소싱→CatalystConfirm PASS/FAIL 실평가
  부활·③승격 게이트 분기표(형상/surge/age/트리거레벨/block_entry 각 축 음성 케이스)·④firewall 핀.
- [ ] 검수 v3-quant-verifier(look-ahead·dead-open·EVENT_DRIVEN 오탐 경로·재탕 방어 REFUTE).
- 잔여 위험 귀속: Naver 키 부재 = S08 전면 침묵(provider 가용성 커플링) → boot 로그 1줄 명시 +
  본 문서 lock · 재탕 pub_date 왜곡 → surge 복합 자격(§2-2) + shadow 유형 cohort 관찰 ·
  유형 분기 값 = §3 후속 슬라이스(표본 게이트).
