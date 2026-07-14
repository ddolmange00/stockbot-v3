# STATUS — STOCKBOT V3 aibrain 커서

> 사람이 읽는 대시보드. backlog 표는 SSOT 아님 = `aibrain_validate_state.py --fix-status`로 생성된 view.
> 손으로 status 적지 말 것.


현재: **[2026-07-14 (loop·opus 세션7) — ★S-phase 스탑 뼈대 착수: S-U1 진입TF swing-low producer 완료 (owner 로드맵 "지금 당장 S1/S4/E2 → … → L+Grok")]**
**자율 루프 신 로드맵(owner PLAN.md §8).** owner가 flow_V2 감사 후 통일 작업 큐 확정: Phase S(시나리오 뼈대)→E(진입 판정)→M(측정)→A(알파)→P(관리)→L(점화). **iteration11 = S1 자료조사(3 병렬 researcher) + S-U1 구현.**
**★G1 판정 = 경로 SPLIT(3 researcher 실측)**: 스탑 배치가 이원화 — **표시 경로**(build_trade_plan `prefer_stop_source=False` 기본)는 stop_source 미소비(support_floor-0.4ATR만), **실행 경로**(order_loop:3341·observe_loop:1387→`resolve_stop_source_level`→size_long structure_stop)는 stop_source 실소비. 실제 리스크 스탑이 daily-TF 레벨(support/resistance -16~-37%)을 써서 owner 지적 -44%가 발생. `resolve_stop_source_level`(strategy_spec.py:388)=두 실행경로 공유 단일 floor 해석기=S-U2/S-U3 SSOT 삽입점.
**★S-U1 완료(`4775db5`)**: `compute_intraday_swing_low`(정규세션 분봉 detect_swings→현재가 아래 최근접 confirmed swing-low·look-ahead-safe·honest-None) + intraday_vote stamp(추가 fetch 0) + KeyLevels.intraday_swing_low(weekly/fib/trendline 동형 네임스페이스 격리 additive) + candidate_writer 전파 + 8 TDD. **trade-inert**(소비 없음). 전체 pytest exit0·ruff clean.
**★S-U2/S-U3 완료(`6f19150`·iteration12)**: `resolve_stop_source_level`이 단타 전략(eod_flatten=True)×daily-scale stop_source(support/prior_high 등)일 때 `intraday_swing_low` 우선 → **S03d/S05만** 타깃(orb_low/vwap=진입TF-native 제외·§3-K·스윙 무변경). S-U3=기존 min-floor(1xATR)가 이미 "너무 타이트" 방어 → 별도 산식 불요(§7-6). **safety-auditor 적대검수: No S0·live order-safety blocker 없음**(실행 스탑 bounded·raise-only/1R 무접촉·look-ahead-safe). accepted 4건 처리: **F1(S2·근본수정)** consider_arm_limit:1260 structure_lo raw 저장 가드 부재(형제:1072·live:3471 미러) → `structure_stop<anchor else None` 가드+2 회귀TDD / Claim1/2(S3) docstring 정직화 / **F2(S2·추적등록)** scenario_stop(표시·daily)↔실행(intraday) 이원화 = manage_resim EV 하네스 오모델(귀속 M-harness·plan §7) / 코호트 shift 재-baseline(귀속 M-manage). 10513 passed·ruff clean·+8 TDD.
**★S1 스탑 뼈대 핵심 완결**: S-U1(producer)·S-U2(실행 배선)·S-U3(판정) 완료. 잔여=S-U4(봉구조 타이트 대안·optional)·S-U5(arm-time fetch·probe gated)·S-U6(MAE 캘리브레이션·shadow gated).
**★S4 완료(`1aa6f82`·iteration13)**: `scenario_intake_summary`(구 `_skipped`) 매 스캔 항상 방출(구 `if skipped:` 게이트 폐지 — clean 스캔 적재율 100%도 관측). 신규 필드 intake_rate(기회비용 수치)·intake_by_playbook(playbook별 converted/skipped). trade-inert·+3 TDD·safety 불요. B1 관측성 닫힘.
**★E2 완료(`8f0f788`·iteration14)**: watcher `_chase_demoted` 5번째 데모션 사유 = `price > do_not_chase_above` → IMMEDIATE→QUEUE(리테스트) 강등(R:R·상한가·VI·lunch 형제). FLOW_MAP G8 해소(필드 stamp 완료였으나 entry 소비 0이던 갭). **demote-only**(유일 호출부=IMMEDIATE 게이트·구조적 safety 회귀 불가·fail-open·경계 price==cap 허용)라 full safety-auditor 불요(feedback-deep-review-scale). +4 TDD·10520 passed.
**★owner "지금 당장" 3종(S1·S4·E2) 전부 완결.** S1 스탑 뼈대(S-U1/U2/U3)·S4 관측·E2 do_not_chase. 4 iteration·7 커밋·safety-audit 1회 통과.
**★iteration15 = "그 다음" tier scoping(2 잠재 버그 사전 차단)**: ①**S3 = PROBE-GATED**(실측): 분봉 provider `_SESSION_OPEN_HHMMSS="090000"`(kis_intraday_provider.py:39)라 프리마켓(08:xx) 미fetch → premarket_low 생산 = fetch 08:00 확장 + KIS UN 이 NXT 프리 분봉 반환하는지 **평일 probe** 필요. 미확인 데이터 생산자 날조 금지(원칙 A) → plan §S3 gated 등록. ②**S5(G5) 정밀 설계 확정**: watcher `_scenario_evaluate:353`에 **이미 C1a 정합 게이트**(label≠playbook archetype→scenario-first 폴백=오기하 안전차단) 존재. 분열 실피해=표시 오도+scenario-first 정밀경로 상실. **급소 2개 발견(§3-J)**: (a)정렬은 watcher와 **동일한 select_primary_playbook(style)**로 해야(그냥 [0]=SWING 후보 재분열) → **candidate_writer**(style 확정 후·ranker 아님)에서 배선 (b)ranker 의 trendline 정밀화 재적용 필요. → plan §S5 구현 스펙 완비. **entry 거동변경(scenario-first 활성)이라 테스트+검수 필요한 정식 슬라이스**.
**다음(iteration16) = S5 구현**(candidate_writer entry_strategy 정렬·SCREENER×언더레이·style-aware·trendline 보존·+테스트·entry-path 검수). 이어서 E1(YES/WATCH/DISCARD)·M-harness. verdict=self-reviewed, no cross-model.
─────────────────────────────────────────
현재: **[2026-07-14 (loop·opus 세션6) — ★검증된 21결정 커버리지 맵(owner task#1 완료) + S0 replay 드라이버 완성 (owner "루프로 국장 파이프라인 전과정 동적화·정교·고수익 알파·간격 최소·그록 활용")]**
**자율 루프 iteration1.** ①**owner task#1 = 21결정 커버리지 맵 verified**(3 병렬 researcher·각 결정 file:line 실측): **국장 = 0/19 DYNAMIC**
— 배선된 관리결정 전부 정적 임계, 나머지 미구현. **관통 발견(3 researcher 수렴·CONFIRMED)**: conviction 엔진 `exit_forecast.py:205
compute_exit_forecast` = 완성·safety-audit 됐으나 **dead code**(trade/ 호출 0). 입력축(rvol/rsi/vwap/day_h/l/regime)은
live(`order_loop.py:1519`)·shadow(`shadow_lifecycle.py:2569`) **양 caller 가 이미 ManageContext 주입**하나 `manage()`(position_manager.py:88-296)가
last_price/data_ok/bars_held 만 읽고 축 무시 → **엔진 진입점 1줄만 없어 dark**. owner 2갭 코드확정: **#11 불타기 conviction 게이트無**
(순수 `price>high_water ∧ mfe≥1R ∧ count<3`)·**#12t FILL leg 메타 저널 소실**(TradeFill 스키마 leg 필드 부재→`closed_trade_builder.py:89
from_dict` 가 ad-hoc payload 폐기). 맵+슬라이스재정렬 = `flow_V2/manage/plan.md §11-7/§11-8`. ②**S0 replay 드라이버 완성**
(`trade/learn/measurement/manage_resim_replay.py`·10 TDD·SSOT 재사용 이원화0·extract_stop_map+assemble(honest-skip)+run+ablation+CLI).
end-to-end 스모크 무크래시. **S1 실측 = 2게이트 차단**: (a)KRX auth=attended 전용(자율루프 credentials 미로드) (b)scenario_stop×forward
성숙(06-10=0/10 필드 前·06-30~=대부분 有지만 forward_days=20 미경과) → attended 재가동+forward_days=10 로 해소. 커밋 `6254304`.
**iteration2 = M1 #12t traceability 복구 완료**(`5bc2a66`·TradeFill 1급 필드 tranche_id/is_pyramid/pyramid_count·구 ad-hoc 폴백·
생산자 emit 전환·회귀테스트로 결함 재현→해소·전체 pytest exit0). **iteration3 = 파이프라인 알파 로드맵**(researcher audit·plan §11-9):
manage 밖 top5 — **unblocked 2건**: **P1 sector_rs→1급 랭킹 prior 승격**(🟢PRIOR-FIRST·O'Neil 선도주·momentum family_scores={} 희석
해소·U3c 선례)·**P2 섹터/클러스터 집중 측정 stamp**(🟢PURE-INFRA·거동0·P5 EV데이터 생산) · attended 3건(P3 chase_cap·P4 regime랭킹·
P5 집중cap=order/사이징 거동변경→KR replay). 코어 manage 동적화(M2 S1측정→M3 S2변형→M4 배선)=KRX auth attended 게이트(오프라인
캐시 부재 실측). **iteration4 = #12 실발화 검증 완료**(`6e536fa`·`cohort_report.summarize_leg_firing` = M1 leg 메타 소비자·원칙 D·build_cohort_report
"leg_firing" 배선·신규파일0). ★**실데이터 검증**: KR shadow 원장(data/ledger/counterfactual·12 trades·7 closed·22 fills) →
**불타기 0·2차진입 0 실발화**(레버 배선됐으나 12-trade 샘플에 승자추세·풀백 조건 부재라 미발화·버그 아님·§G honest). = owner #12
(태깅 M1 + 실발화 계수) 완결. **P1/P2 ground-truth 재판정(원칙 A)**: researcher "unblocked" 라벨 반증 — P1(sector_rs 랭킹 reweight)=
owner D1 anti-curve-fit 충돌 + owner 의도는 sector_rs→**불타기 conviction**(강섹터×승자·#11·KRX-gated)이지 랭킹가중 아님 / P2=KR 후보에
sector 필드 부재(candidate 실측 0)→KR sector plumbing 선결(KRX-gated). **결론: 코어 KR 동적화 전부 KRX auth attended 게이트로 수렴.**
**다음(gated)**: (owner) attended 에서 S1 baseline 측정 열어주면 M2→M3→M4(#11 불타기 conviction 배선·Grok 점화직전) 즉시 진행 —
`manage_resim_replay --dates ... --forward-days 5 --attribution`.
**iteration5 = 정적 manage 거동 특성화 완료**(`89b85dd`·`tests/unit/test_manage_resim_archetypes.py` 6테스트·plan §11-10). ★structural
발견: 강한 상승추세서 **불타기 전혀 미발화** — TP1(1.0R)·pyramid_arm_r(1.0R) 동일 임계라 TP1 이 브랜치 우선순위로 선점. ablation:
TP off 시 불타기 3발화·net-R +1.90→+3.71R = **iter4 shadow 0-발화의 샘플부족 위 structural 원인**(§11-3 발견1 실증·S2 crux 승격).
4/5 sane(arm=-1R→BE·gap 정직·time_stop·v-recovery 생존). caveat: 단일 favorable 추세선·"TP 제거" 결론금지·순효과=S2 replay(KRX).
**★iter6 = S1 실측 돌파 + DART taxonomy 확장.** ①**S1 UNBLOCKED(KRX creds 불요)**: replay OHLCV=pykrx naver 익명 동작 —
내 "KRX 게이트" 오귀속 정정. owner S1 실패는 forward_days=10 과길어 forward-incomplete 였던 것뿐. **S1 1차 실측(116 camp·
07-01~07-07·5봉): mean_net_R=-0.40·win17.2%·74 open_marked. ablation: TP 사다리가 이 choppy cohort서 HELP(Δ-0.04)=iter5
synthetic(TP=drag)과 정반대 → §11-2 regime 의존성·measure-first 정당화**. caveat: 표본소·호라이즌단·단일 약세주간=미확정
(표본확대+호라이즌 성숙이 M3 선결). ②**키 검증**: openDART `a779…`=✅유효(status 000·2596공시). KRX OpenAPI `E3C5…`=401
(포털 API 구독 필요·급하지않음). 보안 훅이 env 쓰기 차단 → owner 가 `env/discord.env` 에 `DART_API_KEY=a779…` 추가 필요·
**두 키 채팅노출→재발급 권고**. ③**owner 신지시(대형)**: DART 공시+미장섹터→국장 scan/entry/manage 전과정 정교화·"모든 경우의
수". researcher 2기 감사 완료→plan §12 로드맵(D1~D4·S-cross·M-conv). **D1 완료(`2974fe9`)**: DART taxonomy +4(CB/BW·불성실공시·
조회공시·소송·실 report_nm probe 검증) + malaise 편입(dilutive_bond·unfaithful=warn 즉시청산·§3-K). 전체 pytest exit0.
**★owner 대형지시(2026-07-14)**: "모든 데이터(DART+KRX OpenAPI 전서비스+미장섹터)를 scan/entry/manage 각 flow에 제대로·풍부하게
설계+구현." **KRX OpenAPI 전서비스 구독 실작동**(E3C5키·지수/주식/파생/수급/채권/ESG·2010~). **3 flow-design researcher 종합→마스터
설계 §14**(배치원리: manage A소프트청산4축동결/B비대칭레버·scan D1·entry soft-gate). **수렴 우선순위 I1~I6**.
**I1 완료(`f441606`)**: DART 호재 배선 — `best_positive` 필드+negation 가드(해지/처분 latent 오탐 해결·실 report_nm 검증)+
호재 태그 3종(BUYBACK/CONTRACT/BONUS·family={} D1정합). 전체 pytest exit0·테스트+12.
**★I2 probe 정정(원칙A)**: KRX SECT_TP_NM 유가 0/945(코스닥만) → **K1 sector 소스=기존 pykrx krx_sector**(KRX OpenAPI 아님).
KRX OpenAPI 실가치=지수(regime·코스피 7475.94)·파생·수급.
**I3a 완료(`a7f20dd`)**: 강섹터×승자 conviction 축 — grade_entry 5번째 sector 축(LEADING=+1/LAGGING=−1·docstring 이 애초 "5축"인데
4축만 있던 설계 복원·신규producer 0·Asness-Moskowitz-Pedersen prior). 강섹터 grade↑→사이징↑(shadow 우선). §3-J SectorAlignment(inert)
실배선 시 이중계상→soft 강등 예정. pytest exit0·테스트+2.
**I5 완료(`4f4bdb6`)**: 확신도×과열도 — context_multipliers overheat_mult(RSI>70 사이징 축소·floor 0.6·선형)+get_rsi 진입 배선
(사이징+soft_code 관측·주석275 stale 정정). 자료조사 발견: risk_score→사이징 폐기됨(entry_decider:147)→과열은 context_multipliers 신규
배수로. extension(위치)vs 과열(모멘텀) §3-J 분리. env 3(RSI_OVERHEAT_*·OVERHEAT_MULT_FLOOR). 전체 pytest exit0·테스트+3.
**세션 구현분: I1(DART 호재)·I3a(강섹터×승자)·I5(확신도×과열도) — entry/scan flow 3슬라이스.**
**I2 완료(`ab7e043`)**: KRX OpenAPI client greenfield(`krx_openapi_client.py`·순수 parse+fetch 주입·지수/일별매매·헤더 AUTH_KEY·
env KRX_OPENAPI_KEY[owner]). 실 smoke: 지수 51 bars(코스피 close OK)·종목 945→DailyBar 945/945·시총 전부. 파생/ESG=via-negativa.
**세션 구현: I1(DART호재)·I3a(강섹터×승자)·I5(확신도×과열도)·I2(KRX client) — 4슬라이스.**
**★I4 source 재판정(원칙A probe·§14)**: pykrx get_index_ohlcv=KRX MDC login(KRX_ID/PW) 필요·미설정 실패 / KRX OpenAPI idx=**단일일**
(range param 0행)→264봉 warmup=264콜 / KIS ~100봉. → **I4 설계**: KRX OpenAPI client(I2)로 264거래일 백필+**디스크캐시(time-series)+증분**
(첫 264콜 1회·이후 1콜/일)→compute_kospi_regime→기존 소비(context_multipliers regime_mult·exit_forecast 레짐축). = substantial backfill build(fresh 컨텍스트).
**I4a core 완료(`c2fa692`)**: KOSPI 지수 history 백필+regime core(krx_index_history.py·index_bar_to_ohlc/pick_index_close/refresh_cache
[증분·비거래일 마커]/cache_to_bars/regime_state_from_cache·classify_kospi_state 단일소스). TDD 7·**264봉 uptrend regime 활성 실증**·
실 smoke 라이브 코스피 9봉 OHLC. **세션 구현 5슬라이스: I1·I3a·I5·I2·I4a.**
**I4b-1 완료(`c4f0855`)**: regime index 캐시 영속(load/save_cache·버전 envelope·None 마커 보존)+live fetch_one 빌더(get_json→KRX
OpenAPI 지수·fail-soft). TDD +4(누적 I4a+I4b-1=11). **세션 구현 5.5슬라이스: I1·I3a·I5·I2·I4a·I4b-1.** STATUS 오래된 07-13 블록 trim(25.5k→15k).
**I4b-2a 완료(`7a3165f`)**: KospiRegimeFeed bar-source seam(client XOR bar_source·정확히 하나·_fetch_bars 추출·KIS 경로 byte-identical
18기존테스트 통과·신규 3 seam/XOR/fail-soft). 판정=feed 리팩터(source 주입) 채택(신규 feed 아님·최소변경). **세션 구현 6.5슬라이스:
I1·I3a·I5·I2·I4a·I4b-1·I4b-2a.**
**I4b-2b 완료(`f651334`)**: regime bar_source 어댑터(build_regime_bar_source·load_cache→refresh→save→bars·콜드 warmup/웜 증분·
fail-soft). **★I4 코드 완결**: 전 reusable 조각 빌드+테스트(I4a backfill+regime·I4b-1 cache+live builder·I4b-2a feed seam·I4b-2b
adapter·12 TDD). **세션 구현 7슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b.**
**★I4b-2c(런타임 배선) = GATED**: ①owner env `KRX_OPENAPI_KEY` 추가 필요(훅차단·미설정 시 fail-soft regime None=기존거동) ②order-path
인접·사이징 behavior change → safety-auditor 검수 필수 ③out-of-band warmup(264콜 tick 블록 회피 설계). = 3게이트라 attended/owner 소관.
**★owner 두 키 env 설정 완료(2026-07-14·discord/trade env)** → DART 자동 라이브(build_disclosure_provider·다음 스캔부터 호재/malaise
데이터 흐름)·KRX regime 데이터 게이트 해제. **I4b-2c provider 완료(`c85ba39`)**: `build_krx_regime_bar_source`(env KRX_OPENAPI_KEY·
httpx AUTH_KEY·fail-soft). **세션 구현 8슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b·I4b-2c-provider.** S1 표본-cap 확인(116·시간게이트).
**I4b-2c de-risk 완료(`5a70b68`)**: refresh_cache/bar_source max_fetch 상한 — 런타임 tick-블록 방지(콜드캐시=오늘봉 몇개만·regime
None=inert 유지)·bulk warmup 은 out-of-band. **위험 유계화 완료**(fail-soft KIS 폴백·bounded·콜드=기존거동)라 최종 wiring 저위험.
**I4b-2c 운영도구 완료(`23ebee5`)**: paths.index_history_cache_path 리졸버 + scripts/warmup_regime_index.py(out-of-band bulk warmup).
**세션 구현 10슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b·I4b-2c-provider·derisk·운영도구.** cache_path·warmup·provider·seam·adapter 전부 완성.
**★I4 완결(`c128ceb`·shadow regime 활성)**: build_observe_runtime regime feed 주입 param + observe main 에서 build_krx_regime_feeds 배선
(KRX 264봉 백필→LABEL 활성·KIS ~100봉 inert 해소). **code-reviewer 적대검수**: #4 라이브 order-path 누출 CLEAN·fail-soft CLEAN·look-ahead
CLEAN. **★S2 CONFIRMED 수정**: build_regime_bar_source 가 오늘(td) 캐시하던 오염(None=2주내 stale-inert/partial=settled 오인 MA왜곡)을
"완료봉(<td)만 백필"로 원천차단(회귀테스트 2). 라이브 order_loop 무접촉(shadow-only·실발주 없음)·fail-soft(키/warmup 부재→KIS/inert).
**세션 구현 11슬라이스: I1·I3a·I5·I2·I4a~I4b-2c 완결.**
**★키 소스 오귀속 §3-K 클래스 정정 + 라이브 데이터 실검증(2026-07-14·owner 지적 "왜 discord env? trade관련")**: 근본원인=모든 tooling
(warmup·probe·docstring)이 KRX/DART 키를 discord 표면 env 에서 찾았으나, **런타임(observe/scan_runner)은 trade 러너 env**(restart_bot.sh:44
trade_runner=TRADE_ENV) 를 로드 → owner 가 두 키를 trade.env 에 올바로 넣었는데 tooling 만 엉뚱한 파일. 3 인스턴스 전수정: warmup(`5a2df2e`)·
DART docstring+probe(`8b09271`). **실검증**: ①regime warmup 실행 → KOSPI/KOSDAQ 각 **268 완료봉·regime LABEL 활성**(state=sideways·span
2025-06-09~2026-07-10·오늘 제외 S2 정상) → **regime shadow 실활성**(다음 러너 기동부터 소비) ②DART probe status 000·corpCode 3977·
list.json **66건 실공시**(자기주식처분·대량보유) = **DART 라이브 실작동 확인**. 두 데이터 원 모두 owner 키로 실가동 개통.
**★iteration7 = I6 keystone 측정 판정(배선 보류) + fetch 근본버그 수정(plan §11-11)**: owner "진행하자" → I6 게이트인 S1/S2 replay
EV 측정 실행. **fetch 근본버그 발견·수정**: `manage_resim_replay` 의 sequential 경로가 socket timeout 無 → pykrx 한 stall 종목이
전체 5h hang(실측 CPU 0.93s/5h). per-call ThreadPool timeout 주입으로 해소(build_signal_paths fail-soft continue skip·라이브 무접촉·
scratchpad only). **실측**(15 look-ahead-safe 파일·2026-06-03~07-09·H5/H10 × regime): **①synthetic 반증** — §11-10 "TP off→불타기
+1.81R"은 hand-built artifact, 실코호트선 **TP off 전 regime·전 horizon net-R 악화**(−0.015~−0.042R)·TP 사다리=유일 net-positive 레버.
**②불타기 죽은 레버** — baseline 발화~0·TP 꺼 해방해도 157중 4건(2.5%)·net-R 무기여 → I6(exit_forecast→불타기 conviction)=작동표면 無·
알파≈0. **③1차 병목=entry/stop, not manage** — 승률 10~21%·평균 −0.4R·레버 Δ가 bleed 에 압도([[feedback-manage-edge-is-winners-not-exit-20260713]]
실증). **★I6 판정=배선 보류**(synthetic 근거 배선했으면 시스템 악화·−0.062R measure-first 게이트 집행). 재개조건=narrower 구조stop 승자생성
(strategy 선결)→발화율 유의미화 후 재측정. caveat: 표본 day-clustered(약신호)·신뢰=버킷/horizon 일관성·절대R 근사. verdict=self-reviewed,no cross-model.
**★iteration8 = entry/stop 재설계 measure-first(owner "바로 진입해") + iter7 stop 오류 정정(plan §11-12)**: researcher 감사로
**iter7 이 틀린 stop 을 썼음 발견**(scenario_stop=−22~43%=사이징 미사용; 라이브는 RiskSizer ATR14×tier). production primitive 재사용해
재계측(신규로직0). **①iter7 결론 SURVIVE**: production atr_tier stop(H5 386·H10 230)에서도 −0.37R·TP off 악화·불타기 near-dead → 방향
옳았음(production stop 도 ~18-19% 넓음). **②stop-method ablation**: 타이트닝 REFUTED(atr_1.0×/1.5× 더 나쁨·whipsaw·median −1.0R)·
**구조 stop(swinglo10=최근10봉 저가−0.4ATR) 최선**(Δ+0.05R·owner 철학 검증·기제=논리적 배치)·**전부 여전히 음수**(stop=2차 레버).
**③1차 병목=entry 선택, not stop** — 어떤 stop 도 이 진입 흑자化 실패·UP regime 최악(체이싱). **★측정한계**: 하네스가 "전 후보 enter-at-open"
가정→실 shadow 의 activation/watch 선별진입을 우회→"universe 나쁨 vs naive entry 나쁨" 구분불가. entry 알파=watcher replay/실 shadow book
분석 필요(별도 harness). **다음(entry-selection 트랙)**: ①실 shadow book 실진입 분석(ground-truth) ②extension 필터(do_not_chase_above) 검증
③watcher/activation replay harness. stop 결론=swinglo10 채택후보(배선은 entry 트랙 후·measure-first).
**다음(잔여 gated/deferred)**: ①라이브 order_loop regime 패리티=calendar+ENABLE_TRADING+safety-auditor(gated) ②I3b sector 필드=deferred
③**I6=측정 배선보류(§11-11)** ④코어 manage M2-M4=S1 표본 시간-gated. **★재방향(iter8 확정)**: 최고 레버리지=stop 도 manage 도 아닌
**entry 선택 품질**(어느 후보·언제) — 측정엔 watcher/activation replay harness 선결. red line 불변·env 훅차단(owner). Grok=라이브 점화 직전.
**★iteration9 = 스캔 전략 강화로 전환(owner "스캔 전략 수립·prior-first·검증 12시간 그만")**: owner 지적 = 시스템 토대는 스캔전략인데
검증에 매달림. researcher 실측 매핑: **목표 5 스캔전략 중 4 배선됨**(RS선도주·거래량돌파·눌림목·강섹터 = 랭킹 소비), **갭 1 = DART 호재
공시촉매**(태그 생산만·랭킹 미소비). 미활용 데이터=DART호재·theme_cluster·news velocity(전부 cohort/게이트만). **★구현: DART 호재→swing
ranking 배선(prior-first·`candidate_ranker.py` event family)**: 자사주/공급계약/무상증자 태그→event family ordinal(present=100·absent 무벌점·
equal-weight available-mean·PEAD 문헌 prior→shadow 보정). 태그 inert 해소(owner "prior-first 미룸 그만"). code-reading 검증(look-ahead-safe·
double-count 0·contract 보존)+2 behavior test+전체 pytest exit0·ruff clean. verdict=self-reviewed,no cross-model.
**★iteration10 = 미활용 데이터 2종 추가 랭킹 배선(owner "방향 맞아 그렇게 해")**: 동일 prior-first 패턴으로 —
**①news velocity(NEWS_VELOCITY_SURGE)→event family**(disclosure 와 같은 촉매 축·종전 EVENT_CONTINUATION grant 만·랭킹 미소비 해소)
**②theme 대장주(THEME_LEADER_CANDIDATE)→momentum family**(강테마 선도주·종전 SCREENER cohort trade-inert 만·리더만 가점·available-mean).
`candidate_ranker.py` 3 ORD 맵+event 2factor/momentum 5factor. 4 behavior test·전체 pytest exit0·ruff clean·look-ahead(news age>=0 producer 가드)·
double-count 0(grant≠score·cohort≠score). verdict=self-reviewed,no cross-model. **다음**: ③호재×거래량 검색식=트레이드-inert 라 선택력 이미
event+RVOL 랭킹으로 달성(선택 목적 redundant) → 명명 스캔전략 surfacing 필요시만. 그다음 shadow 커토버로 event/theme/news prior 보정(백테 게이트 없이).
─────────────────────────────────────────
현재: **[2026-07-14 (attended·opus) — ★관리 완성기준=코인봇 21결정 + S0 하네스 코어 완성 + 미장 shadow 파탄 진단·데이터 wipe (owner "5개는 §3-K 예시·큰틀은 21결정"·"미장 개판·데이터 지우고 국장부터")]**
**긴 세션 다중 트랙. ①국장 관리 완성기준 확정**: owner가 코인봇 `CRYPTO_PROJECT/flow_V2/06_manage/POSITION_MGMT_REDESIGN.md §8`
**"관리 21결정 전수 동적화"**를 SSOT로 지정 — 내 5레버(불타기·조기익절·조기손절·2차진입·손절끌어올리기)는 그 §3-K 부분집합.
국장 1차 매핑(plan.md §11 확장): ~19결정 관련(#15청산가·#18펀딩비=현물 N/A)·**대부분 "배선 O·정적(conviction 미소비)"**·발견=#11
불타기 conviction게이트無·#12 2차진입 실발화 미추적(FILL에 leg_index/tranche/pyramid 메타 0=미장 holding_seconds와 동류
traceability 결함). 코인봇 방법론(slice별 replay +EV→2-lens→배선, slice1=결정3·4·9·17 +0.0864R)=내 S0 하네스와 동형.
**3차진입 정정**: STATUS 구 승인됨 "C4 미구현"은 stale — BACKLOG 진실=C4a 3-leg **구현완료(2026-07-12·28테스트)**. 단 실발화는
점화게이트 귀속(미검증). **②S0 manage-resim 하네스 코어 완성**(`trade/learn/measurement/manage_resim.py`·순수 resim·12 TDD·
실 manage+Position기하+D2비용 재사용·규약 adverse-first/gap=bar.open/bar당 불타기1회). 커밋 `792c8fd`. **③미장 대시보드 매매
패널 신설**(coder·`us_shadow_perf_reader.py`·경계준수·offline-honest·커밋 792c8fd) + 구 대시보드 2인스턴스(py3.9 stray) 정리·
3.11 단일 재기동(9101). **④미장 shadow 파탄 진단**: PLSM 1종목 10회 판박이 재진입(진입$7.67·−47%스탑·−1R ×10 = −$4837 적자
거의 전부). 근본=**us_trade가 국장 프로세스를 재구현(이원화)해 안전장치 누락** — us_shadow_book이 PositionManager.manage 미사용
(grep 0)·재진입 가드無·평단 동결(capture_price 재사용)·보유시간 null·스탑 −47%(KR §0 스탑병 동형). **owner 원칙=[[feedback-shared-trading-process-20260714]]**
(매매프로세스 시장무관 공유·데이터만 차이). **미장 러너 OFF·data/us/ 전부 wipe(휴지통)·통합fix=국장 마무리 후 backlog.**
**검증**: 전체 pytest 실패 0·ruff clean·경계 PASS·KR 무변경. verdict=`self-reviewed, no cross-model`.
**다음(국장 우선·fresh 세션)**: **국장 21결정 검증 커버리지 맵**(각 결정 file:line·정적/동적 판정 verified) → ❌/⚠️ gap을 conviction
엔진으로 동적화(S0 하네스 slice별 replay +EV 검증 선행·2-lens·§7-9②전면교체) → #11 conviction게이트·#12 leg 메타 태깅+실발화 검증 우선.
**운영 정리 필요**: 봇 ad-hoc detached 금지·전부 restart_bot.sh PID관리(off-스위치 `--stop`/`sweep`). 도는 봇=66999 KR러너·58353 discord·77659 대시보드.
## backlog 요약
> generated by `aibrain_validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | T4 KR 미시구조/수급 신호 (체결강도·OFI·dual-bu | backlog | P2 |
| AB-0003 | T5 청산/리스크 거버너 (chandelier·time-sto | backlog | P1 |
| AB-0004 | T6 DART 펀더멘털 + BOK 매크로 (Piotroski  | backlog | P2 |
| AB-0005 | T7 운영 표면 (Discord ops 커맨드·예약 브리핑·d | backlog | P3 |
| AB-0006 | §6.3 aibrain 자가강제 강화 (pytest attes | backlog | P2 |
| AB-0007 | T-env Discord 채널 ID 이관 (GUILD/SCAN | backlog | P3 |
| AB-0008 | PM portfolio-level Allocator 배선 (w | backlog | P1 |
| AB-0009 | 확신도×과열도 진입 매트릭스 배선 + 단타/스윙 차별화 (th | backlog | P1 |

> done: AB-0001

## 다음 시드
- 고정 우선순위(LOOP ④): owner-pinned > safety/실거래 > failing checks > blocker > impact backlog.
- 현 우선순위: `flow_V2/BACKLOG.md`(국장 열린 항목 — B2·B3집행·C1c·C1-3축 + 평일 실관측) + **`us_flow/` 미장 구축**(U0 probe → 뼈대). 구 flow/ 로드맵 §12 = 2026-07-12 삭제(git 이력·R1~R3 잔여는 BACKLOG 로 승계된 항목만 유효).
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. prior-first: 이론값으로 채워 shadow 가동·조정([[feedback-kill-measure-first-20260702]]). 실자본만 shadow 성과 후.

## 승인됨 (owner 2026-07-12 — 구현 대기, 각 §7-8⑤ 오프라인 검증 선행)
- ✅ **C1b intent 게이트** — 대안 후보 채택(C등급 사이징 0.5×+IMMEDIATE만 금지·지정가 진입 허용). shadow replay 오프라인 검증 → 배선. design_C1.md §C1b 잠금.
- ✅ **validate_state 경로 현행화** — PATH_IMPACT 구경로(engine/·v3_trader/·shared/) → trade/·data/ 갱신 + evidence whitelist shared/→data/. 엔진 보호 게이트라 승인 하에 수정.
- ✅ **C3 Allocator 배선** — allocate_portfolio 호출 0 → 배선. 사이징=정책급, 오프라인 검증 선행.
- ✅ **C4 3rd tranche 배선** — 현 2-leg → 3차 leg 추가. anti-martingale·1R 불변식 유지.

## 승인 대기
- (없음 — 2026-07-12 4건 전부 owner 승인)
