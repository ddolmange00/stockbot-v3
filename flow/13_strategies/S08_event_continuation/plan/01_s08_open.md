# S08 — EVENT_CONTINUATION 개방 + catalyst 인프라 (2026-07-06)

> 백로그 해소(13 plan §2 표 S08 "이중 반죽음" + AB-0004). **S03d(2026-07-06) 선례 계열** — 사문 전략
> 개방. 다만 emit 이 단일 엔진 vote 가 아니라 **cross-vote 복합 자격**이라 부여 지점·firewall 이 S03d 와
> 다르다(§2 근거·§5 deviation). 근거 = `../../S07_gap_fill/research/01_manage_priors.md` §1(유형 분기 prior).

## 1. 문제 (실측 — 2026-07-05 조사)

S08(`S08_event_continuation`, playbook `EVENT_CONTINUATION`)은 레지스트리 선언만 존재했고 **이중 반죽음**:
- **생산자 0**: `gap_up_continuation_engine`(형상 디텍터)은 의도적 vote-only(allowed_playbooks=[]) —
  V2 원본이 갭봉 종가 continuation 이라 SWING_BREAKOUT 로 달면 "전고 돌파"로 thesis 가 변질됨(어댑터
  docstring). 후보가 EVENT_CONTINUATION 을 받을 경로가 없었다.
- **catalyst_confirm dead gate**: activation `catalyst_confirm` 의 신호 키 `catalyst_age_sec` 생산자
  부재(activation_policy `_SIGNAL_DEPENDENT_CONDITIONS` — 영구 NA 로 자동 탈락). news_velocity 는
  vote-only·timestamp 미탑재였다.
- **DART = catalyst 원천 불가(확정·정직)**: 파이프라인 수집 필드 `rcept_dt` = YYYYMMDD 일 단위(시분초
  없음) → 세션-윈도우 초 단위 신선도 산출 구조적 불가. DART 역할 = 부정공시 block_entry 質 필터
  (§2-b 자격에 반영). **Naver 뉴스 pub_date(초 단위) = 유일 실현 원천**(2026-07-06 조사 확정).

## 2. 설계 — catalyst 인프라 + cross-vote 복합 자격 게이트

### (a) catalyst_age_sec 생산 (3점 배선)
1. `news_velocity.NewsVelocitySignal` 에 `latest_pub_date`/`latest_title` 노출(window 내 최신 기사).
   `NewsArticleRow.title` 신설 + `naver_news.parse_news_articles` 가 API 표제 추출(기존 폐기 → 소비).
2. `enrich/news.news_velocity_vote(signal, now)` 가 **surge 자격과 분리**해 stamp — fresh 기사만 있어도
   `key_levels["catalyst_age_sec"] = now - latest_pub_date`(look-ahead 방지: age<0 미스탬프·now=스캔 시계).
3. 계약 관통: `KeyLevels.catalyst_age_sec`(non-negative 파서) → writer 전파 → `signals_assembler` OMIT
   해제(kl 소싱) → activation `catalyst_confirm` 부활(신선 catalyst 스탬프 후보만 — dead gate 해제).

### (b) EVENT_CONTINUATION 승격 자격 게이트 (cross-vote·랭커-부여)
형상 디텍터는 후보별 vote 라 news surge/catalyst 를 **못 본다** → 자격을 vote 합류 지점
(`candidate_ranker._tag_event_continuation`, `_merge_specialist_votes` 직후)으로 이관. 복합 자격(전부):

```
형상(GAP_UP_CONTINUATION_DETECTED vote)
∧ 뉴스 급증(NEWS_VELOCITY_SURGE vote)
∧ catalyst 신선(0 < catalyst_age_sec ≤ _EVENT_CATALYST_MAX_AGE_SEC[23400s ≈ KR 6.5h 세션])
∧ 돌파 레벨 유효(merged resistance|prior_high, 또는 writer 백필 bar.prior_high)
∧ 부정공시 hard-block 아님(disclosure_block)
→ allowed_playbooks += EVENT_CONTINUATION (canonical 재정렬)
```

- look-ahead 무결: 전 입력이 스캔 시점 자기완결(catalyst age 는 now 기준·형상/레벨은 완료봉).
- manage/stop 값 **무주입**(strategy_spec S08=None 유지) — 유형 분기(어닝 보유 vs 수주 익일 익절 vs
  정치테마 배제)가 정반대 방향이라 중도 보간 기각(S07 research §1). 유형별 shadow cohort 측정 후 확정.

### (c) catalyst 유형 조분류 (측정 전용·랭킹 무영향)
`classify_catalyst_type(title)` = `theme_cluster.tokenize_title` 재사용(dormant 소비자 부여) + S07
research §1 prior 근거 KR 키워드 세트(earnings/order_win/political, 미매칭=other, 표제 부재=None honest).
`enrich/news` 가 `CATALYST_*` vote 태그로 스탬프(cohort provenance — 진입/랭킹 무영향, family_scores={}).

## 3. 변경점 (동커밋)

| 파일 | 변경 |
|---|---|
| `signals/event/news_velocity.py` | NewsArticleRow.title·Signal.latest_pub_date/title·classify_catalyst_type |
| `discovery/providers/naver_news.py` | 표제 추출(기존 폐기값 소비) |
| `signals/enrich/news.py` | catalyst_age_sec stamp(surge 분리)·CATALYST_* 태그·KEY_CATALYST_AGE_SEC |
| `shared/contracts/candidate_schema.py` | KeyLevels.catalyst_age_sec(_opt_age non-negative 파서) |
| `boundary/candidate_writer.py` | catalyst_age_sec 전파 |
| `entry/assembly/signals_assembler.py` | catalyst_age_sec OMIT 해제(8/12 소싱) |
| `ranking/candidate_ranker.py` | `_tag_event_continuation` 복합 게이트·`_RANKER_GRANTED_PLAYBOOKS`·sort 헬퍼 추출 |
| `strategy/strategy_spec.py` | S08 주석 현행화(값 무접촉) |
| tests | news_velocity·ranking_honesty(게이트 9)·firewall(랭커-부여 핀)·engine_registry(F10)·loop_helpers |

무접촉: strategy_spec S08 manage/stop 값·order-path·order_loop·shadow_lifecycle·intraday_signals·position.

## 4. 검증

- [x] TDD: 게이트 분기 9케이스(자격 충족·surge/shape/level/신선/catalyst 부재·stale·disclosure_block·
      형상만 vote-only) red→green. catalyst 인프라 관통(파서·stamp·소싱) 테스트.
- [x] `pytest tests/ -q` = 6055 passed / 2 skipped(baseline 6026 → +29·신규 실패 0)·ruff clean·import smoke.
- [x] catalyst 유형/age 저널 동결(2026-07-06 통합검수 퀀트-F1·82625af) — ENTRY_SNAPSHOT provenance 에
      catalyst_type/catalyst_age_sec 각인 = 유형별 cohort 4단 계보 관통(첫 표본 전 폐쇄).
- [ ] shadow: EVENT_CONTINUATION 첫 후보/진입 등장 확인(현재 실후보 희소) → CATALYST_* cohort 유형별
      net-R 측정 → manage 값 후속 슬라이스(유형 분기 프로파일 확정).

## 5. deviation·잔여 위험 (공지-only 금지 — 귀속)

**deviation(과업 지시 대비)**: 과업 step 4 는 "registry emits(engine_registry) + firewall 핀"(S03d 동형)을
지시했으나, EVENT_CONTINUATION 은 단일 엔진 emits_playbooks 가 아니라 **랭커 cross-vote 복합**으로만 부여
가능하다(형상 디텍터는 cross-vote 불가). 엔진에 emits 를 선언하면 어댑터 실출력(allowed_playbooks=[])과
어긋나는 거짓 계약이 된다(firewall SCOPE (i) 잔여). → engine_registry emits 무변경, firewall 은
`_RANKER_GRANTED_PLAYBOOKS` 를 별도 핀(test_entry_authority_firewall)해 랭커-부여 표면을 diff 가시화.

| 위험 | 해소 메커니즘 | 귀속 |
|---|---|---|
| catalyst 키워드 세트가 큐레이션 휴리스틱(원칙 A 근접) | trade-inert(측정 태그·family={}·진입/랭킹 무영향)라 오분류 무해 + shadow CATALYST_* cohort 로 calibration | 본 문서 §2-c·§4 마지막 |
| _EVENT_CATALYST_MAX_AGE_SEC 23400s prior 미검증 — **실바인딩 = NewsVelocityParams.window_hours 3h**(stamp 가 윈도우 내 기사에만 발생 → age ≤ 10800s 항상 성립·23400s 는 이중 상한. 캘리브레이션 시 두 값 종속 인지 — 검수 MINOR-3) | shadow S08 cohort net-R + 캘리브레이션 리포트 | 11 plan §④ 폐회로 |
| _RANKER_GRANTED_PLAYBOOKS 핀 = 선언-only(append 가 상수 미참조 — 검수 MINOR-2) | grant 지점에 멤버십 강제(집행화) 후속 커밋 | 본 문서(Wave-2b 후 정리 커밋) |
| catalyst_age_sec = scan-time static(트레이더 평가 시점 실나이 아님) | activation_policy 정적 신호 계약과 정합(설계상 lower bound) — 유형/신선 세밀화는 라이브 분봉 피드 슬라이스 | 데이터 계층 백로그(웹소켓/분봉) |
| Naver 키 부재 시 무발동 | provider None → get_articles 없음 → stamp 없음 → 자격 미충족(honest 무발동). boot/스캔 로그 = 기존 news provider 미주입 경로 | 운영(env 배선) |
| manage/stop 값 None(글로벌 기본) | 유형별 cohort 표본 후 값 채움 슬라이스 | 본 문서 §4 마지막 항목 |
