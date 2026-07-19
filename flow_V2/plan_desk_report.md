# 데스크 리포트 트랙 — 해석·캘린더·봇 소비 설계·증권사 갭 분석 (owner 2026-07-19)

> **북극성**: "봇이 실제 증권사 데스크처럼 정보를 수집→해석→판단→집행하고, 대시보드는 그 사고를
> 인과(A를 받아 C이기 때문에 B를 했다)로 투영한다." 거울 원칙(feedback-dashboard-mirror-only) 전제:
> 화면의 모든 해석은 봇(코어)이 생성 — 표시측 발명 0.

## §1. 해석 브리핑 (✅ 구현 2026-07-19)

- producer = `trade/observe/market_context/interpretation_brief.py`: 입력 = **surface_snapshot 자신**
  (봇 산출 사실만 — 거울 정합·화면에 없는 사실 참조 불가), 로컬 Ollama(기본 qwen2.5:7b·env
  INTERPRETATION_MODEL)로 국면 해석·미장→국장 함의·뉴스별 왜/영향 생성. **스키마 검증 + 환각 뉴스
  차단**(입력 헤드라인 매칭 실패 = 드롭)·illegal = 전체 폐기(부분 신뢰 금지). fingerprint 캐시(스캔/
  미장 갱신 시에만 재생성·비용 0). 러너 `_InterpretationScheduler` 데몬(60s 폴·fail-soft).
- 표시 = "데스크 해석 리포트" 패널 + 미장 뉴스별 왜/국장 함의 인라인 조인. 정직 라벨: "AI 해석
  (모델명) — 입력 = 봇 산출 사실만 · 집행 게이트 아님(Advisor)".
- **한계(정직)**: 7B 로컬 한국어 품질 — 표시 참고용. 품질 부족 관측 시 모델 승격(qwen2.5:14b 등)이
  1순위 노브(env 한 줄).

## §2. 해석의 봇 소비 설계 — ✅ owner 승인(2026-07-19 /loop) · D-1→D-2→D-3 순차 구현

**원칙**: LLM = Advisor(architecture.md 불변 — 최종 BUY/SELL·hard SL·Risk override 금지). 소비는
전부 **기존 margin-tiebreaker 채널**로 흘린다(신규 결정 경로 발명 금지·상황인지 컨텍스트 §0 동형).

| 단계 | 소비 지점 | 배선 | 안전 계약 |
|---|---|---|---|
| D-1 ✅(2026-07-19) | **뉴스 severity 보조 신호**: news_notes.kr_impact 방향/강도(스키마에 `severity: -1~+1` 필드 추가) → 기존 velocity catalyst 채널의 **보조 입력**(OR=max 합류·≥0 only 유지) | interpretation_brief 스키마 확장 + `_catalyst_bias` 입력 1개 | catalyst 계약 전승(EXIT 불생성·min_axes 불가·cap 불변) — LLM 이 천장을 못 올림 |
| D-2 ✅(2026-07-19) | **ADD_PARTIAL veto**(architecture 명시 허용 역할): 불타기 제안 시 당일 해석의 caveats/위험 신호가 강하면 ADD 1회 보류(veto-only·진입 불생성) | pyramid 게이트에 advisor veto 훅 | demote-only(위험 감소)·veto 무시 가능 로그 |
| D-3 ✅(2026-07-19) | **아침 세션 성격 프라이밍**: us_impact_on_kr 의 섹터 방향(스키마에 `kr_sector_hints: [{sector, direction}]`)을 개장 첫 N분 chase-demote 보조축으로(약방향 섹터 = 추격 억제 1항 추가) | watcher OR-체인 7번째 축(soft·강등 only) | 슬라이스 B 동형(격상 불가·opt-out env) |
| 게이트 | 각 단계 = 오프라인 검증(스키마·분기표) + safety-audit + **shadow 관측 후 유지/폐기** — LLM 신호는 결정론 신호보다 신뢰 낮음(7B) → severity cap 을 velocity(10)보다 낮게 시작(prior 5) | | owner 승인 후 착수 |

## §3. 실적·경제 캘린더 — 조사 확정(2026-07-19·공식 문서 1차 출처 전수)

| 소스 | 대상 | 판정 | 핵심 근거 |
|---|---|---|---|
| Finnhub /calendar/earnings | 미장 실적 | **가용(무료)** — ✅ 배선(2026-07-19) | OpenAPI spec freeTier 명시·amc/bmo(장전/장후) 필드 = "오늘 밤 발표→내일 국장 갭" 직결·기존 클라이언트 재사용 |
| FRED releases/dates | 미 경제지표 일정 | **가용(무료)** — ✅ 배선(2026-07-19 R5 `d4fd6e0`·키 존재 owner 확인) | include_release_dates_with_no_data=true = 미래 발표일 반환. **기존 data_apis.md §0 "무료 부재" 판정 정정**(당시 조사 스코프가 보유 키 5종뿐이라 FRED 누락). release_name 부분매칭 화이트리스트로 배선. 기능 검증 = 월요일 자연 fetch(주말 캐시 = R5 이전 것이라 econ 0 정상) |
| Finnhub /calendar/economic | 미 경제지표 | 불가(Premium 명시) | spec premium 필드 |
| AV EARNINGS_CALENDAR | 미장 실적(장기) | 가용(무료·폴백) | CSV·25req/일 공유 한도라 주소비 부적합 |
| DART | 국장 실적 예정 | **불가(예정일 API 부재 — 사후 공시만)** | 개발가이드 6그룹 전수 확인. 정직한 대안 = 법정기한 역산 윈도우(분기말+45일 등) |
| KIND IR일정 | 국장 실적 예정 | **채택 — 스크래핑 진행(owner 2026-07-19 "스크래핑하면 좋겠다")** | 아래 KR-EC 슬라이스 |
| BOK ECOS | 한국 지표 일정 | 불가(캘린더 API 부재) | 금통위 = 연간 고정 공표 → 연 1회 수동 갱신으로 충분 |

권장 조합 = Finnhub earnings(일 1콜·✅) + FRED releases(일 1콜·✅ R5). 잔여 probe(CSV 실헤더·
free horizon·KIND 구조)는 각 배선 시점에.

### §3-1. KR-EC — 국장 실적 캘린더 슬라이스 (owner 채택 2026-07-19 · **L3+L4 구현 ✅ 같은 날**)

> **구현 상태(2026-07-19)**: `trade/observe/providers/kr_earnings_calendar.py` — L3 패턴 역산(DART
> list.json 2년·연차/분기 버킷 분리 중앙값·기한 클램프) + L4 법정기한 폴백 = 코어 가동. 러너 일 배치
> (최신 후보 심볼 상한 60·same-day 0콜·fail-soft 구캐시) → export "kr_earnings"(미러 가드 등재) →
> 대시보드 추정 라벨 칩 → `load_kr_earnings_soon`(pattern 만·오늘/내일) = 불타기 보류 채널 OR 합류
> (양 루프·R5 동형). **잔여**: L1 KIND 스크래핑 = 엔드포인트 probe(robots 명시 금지 없음 확인·IR일정
> .do 404 — 구조 탐색 별도 소슬라이스) · L2 DART IR개최 = 본문 파싱 필요(표제에 예정일 없음 실확인).
> 상위 층 배선 시 rows 병합 자리에 플러그인.

> owner 질문 "토스증권 같은 곳은 실적발표를 어떻게 미리 수집하나" — 업계 표준 경로는 단일 소스가
> 아니라 **합성**: ①데이터 벤더 컨센서스 DB(에프앤가이드 등 — 유료·수작업+공시 수집) ②KIND IR일정·
> DART 기업설명회(IR) 개최 공시 ③**과거 발표일 패턴 역산**(직전 4~8분기 실제 발표일의 분기내 오프셋
> 중앙값 — 상장사 발표일은 관성이 강함) ④법정기한 폴백. 벤더 구독 없이 ②③④로 실용 커버리지 도달이
> 목표(무료 스택 정합).

- **층위(신뢰 우선순위)**: L1 KIND IR일정 스크래핑(명시 예정일·자율등록이라 부분 커버리지) →
  L2 DART "기업설명회(IR) 개최" 공시(기존 DART 클라이언트 재사용·추가 키 0) → L3 과거 발표일
  패턴 역산(DART 사후 공시 이력 → 분기내 오프셋 중앙값·"추정" 라벨 정직 표기) → L4 법정기한
  역산(분기말+45/90일 윈도우·최후 폴백). 상위 층이 있으면 하위 층 미표시(이원화 금지 — 산출은
  단일 calendar dict).
- **소비**: us brief 캘린더와 동형 — export "kr_earnings" → 대시보드 칩 + 보유/후보 종목 D-day
  근접 시 이벤트일 인지 채널(R5 `load_us_event_soon` 동형·demote-only) 합류. 스캔 시간표 변경 = defer.
- **가드**: 스크래핑 = KIND robots/약관 확인 선행·실패 = fail-soft 구캐시·일 1회 배치(장외 시간).
  L3 추정치는 `estimated: true` 필드로 확정일과 구분(날조 금지 — 원칙 A).
- **검증**: 층위 폴백 분기표 테스트 + 실스크랩 1회 표본 대조(KIND 게시 vs 산출) + export 왕복.

## §4. 증권사 데스크 vs 현 봇 — 갭 분석 (researcher 전수 매핑 2026-07-19 기반)

**이미 동적인 것(생각보다 많음)**: RVOL 밴드·chase R:R 실시간·사이징 vol-targeting+레짐+RSI 과열 배수·
ATR 스탑·conviction 5축·구조 트레일·winner lean 변조·sector/catalyst/velocity/regime(trend×vol) bias.

**정적으로 남은 급소(우선순위순 — "증권사라면 상황 따라 조절하는 것")**:
1. **리스크 한도 전부 고정%**(daily 2%·DD 8%·heat 6% — 코드 주석부터 "regime 무관 고정"): 데스크는
   변동성/드로다운 국면에서 한도를 줄인다. → 레짐×변동성 반응 한도(축소 방향만 동적 = 비대칭 안전).
2. **chase 밴드 고정 %**(3%/1.5%/1%): 패닉 ATR 7.8% 장에서 3% 밴드는 의미가 다르다 → ATR 정규화.
3. **레짐 사이징 배수가 BREAKOUT playbook 에만** 적용 — 비-BREAKOUT 후보는 레짐 무반응.
4. **TP/트레일 사다리 고정 R**(tp1=1R·tp2=2R): lean 변조는 있으나 기본 사다리가 변동성 무반응.
5. **시간 구조 고정**(스캔 슬롯·EOD 15:19·점심창): 데스크는 이벤트일(FOMC·옵션만기)에 시간표를 바꾼다
   — §3 캘린더가 붙으면 "이벤트일 인지" 입력이 생긴다.
6. **산출되나 미소비 신호 전수**(researcher 확정): breadth_state·kr_flow_state(외인/기관 수급!)·
   composite_regime·posture·theme 태그·미장 brief·SectorAlignment(placeholder). — 각각 "소비 배선
   또는 의도적 미소비 문서화" 판정 대상. 특히 **kr_flow_state 미소비**는 데스크와의 최대 괴리
   (수급을 매일 산출하면서 어떤 결정도 안 봄).
7. **틱 주기 명목 2s vs 실효 28~76s**(신선도 감사) — 코드 정적/실측 동적 열화. F-5 트랙 소관.

**로드맵(owner 2026-07-19 /loop: R1부터 순차 진행 승인)**:
- **R1 ✅ shadow 측정 전환(2026-07-19 구현)**: ShadowBook capital_halt_mode="record"(기본·env
  SHADOW_CAPITAL_HALT_MODE) — daily/DD breach = 차단 대신 would-have-halted 에피소드(kind·value·
  limit·at) D7 영속 + 로그. gross/heat/max_positions = 구조 제약이라 모드 무관 enforce 유지. live
  등급화(통계적 극단 한도·1차 신규진입만 중단)는 **shadow 분포 축적 후 캘리브레이션**(후속 등재).
- **R1 재프레임(owner 의견 + 철학 합의 2026-07-19)**: 일손실 한도의 의미 = (사람) 틸트 규율 →
  (봇) **이상 감지 서킷브레이커**. 감정 근거는 소멸하나 봇 고유 틸트(버그 기계 반복 — 실사례
  us_shadow 재진입 10회 -$4,837 · 모델 전제 붕괴일 감지 · 동일일 상관 붕괴)가 남는다. 구현:
  ①shadow = 발동 없이 측정(would-have-halted 마커·일손실 분포 수집) ②live = 타이트 고정%(-2%) 폐기
  → shadow 실측 분포의 통계적 극단(예: 예상 최악일 x3·3σ)에서만 발동 + 등급화(1차 = 신규 진입만
  중단+알람 · 극단 = 전체 중단). 포지션 단위 1R/스탑/anti-martingale 불변.
- **R2 ✅ chase ATR 정규화(2026-07-19)**: watcher._atr_normalized_cap — eff_cap = 전략별 base %
  x clamp(atr_pct/ref 3.0, 0.5, 2.0). ATR 소스 = candidate.atr_at_scan(스캔일 완료봉·look-ahead-safe·
  부재 = 고정 % byte-identical). 스케일 상한 2.0 = 위험 증가 bound(강등 축은 그 위 그대로). 눌림
  resting band 는 별개 시맨틱(무접촉). env ATR_CHASE_*(NORM_ENABLED/REF_PCT/SCALE_MIN/MAX).
- **R3 ✅ kr_flow 수급 배선(2026-07-19)**: 별도 bias 축이 아니라 **effective_manage_regime 3번째
  입력**(quant must-fix #4 공선성 회피 — 단일 레짐 축의 정제): bull ∧ foreign_distrib → sideways
  (+여유 중립화·demote-only·bear 불변·None fail-open). 소스 = surface_snapshot kr_flow_state 직독
  (load_board_flow_state·mtime 캐시·일 EOD 데이터라 스냅샷 투영이 정직). + **live 파리티 봉합**:
  supervised 팩토리가 interpretation_path 미전달 → live 에서 D-1~D-3 전부 inert 였던 갭을 build
  자가 유도(state 루트)로 봉합.
- **R4 ✅ 레짐 배수 전 playbook 확대(2026-07-19)**: 비-BREAKOUT(RECLAIM/PULLBACK) = 완만 감쇠
  (bear 0.8·sideways 0.9 — breakout 0.6/0.8 의 절반 감쇠·지지 기반 = 레짐 민감도 하위 구조 근거).
  구 1.0(문헌 부재) 폐기. 감쇠만·상향 없음 = 순수 위험 감소. playbook 미상 = 1.0(정직 중립).
  env REGIME_MULT_BEAR_OTHER/SIDEWAYS_OTHER·shadow 보정.
- **R5 ✅ 이벤트일 인지 v1(2026-07-19)**: FRED releases/dates 클라이언트(release_name 화이트리스트
  — ID 매핑 날조 회피·future dates = include_release_dates_with_no_data) → us brief 합류(일 1콜·
  FRED_API_KEY·키 부재 = [] fail-soft) → 카드 표시 + `load_us_event_soon`(오늘/내일 KST 주요 지표)
  → **불타기 보류 채널 OR 합류**(결정론 신호·demote-only·게이트 = interpretation_add_veto_enabled
  공유). **defer**: 스캔 슬롯/시간표 자체 변경(무거움·별도 정책)·FRED 이름 세트 probe 보정(첫 라이브
  응답)·KR 지표(금통위 연간 일정 수동).
  각 = 설계→조사→구현→검수 풀 사이클(/loop 자율·간격 최소).

## §5. 인과 서사 (A→C→B) — 대시보드 투영

- **manage(가능 — 데이터 있음)**: forecast_trace(실소비 bias)를 문장으로: "카카오 HOLD — 구조+0.5·
  촉매+0.13(호재)·섹터−0.2(약섹터) = 종합 +0.9, 불타기 문턱(1.2) 미달". ✅ 구현(사고과정 컬럼 문장화).
- **entry(부분 — reason 미보존)**: watcher 강등이 *어느 축* 때문인지 WatchResult 가 reason 을 안
  남긴다(QUEUE 만 반환) → **WatchResult.demote_reasons 스레딩**(다음 슬라이스 E1) 후 "돌파 대기 —
  VI 직후+약섹터라 추격 억제" 문장 가능. 그 전까지 화면은 라벨·좌표만(발명 금지).
- **리스크 거부**: deny 원장(W5-L2 기구현)이 이미 사유 보존 — 표면 투영만 추가(E2).

## §6. 잔여·귀속
- §2 D-1~D-3 = owner 승인 대기(정책급·LLM 신호 소비) · §3 = 조사 결과 대기 · §4 R1~R5 = owner
  우선순위 대기 · §5 E1(reason 스레딩)·E2 = 다음 슬라이스 · 7B 해석 품질 = 평일 관측 후 모델 승격 판단.
