# 교차검수 findings — 체결 plant·학습 폐회로 (2026-07-11)

> **출처:** aibrain 스킬개발 세션의 **모델-독립 적대검수**(Grok red-team + Claude researcher가 실제 `trade/`·`engine/`·실저널을 읽고 판정). `premise_audit` 렌즈(설계·전제 수준).
> **성격:** **candidate findings** — 코드/문서/실저널 read 기반이며 **런타임 검증 전**. 각 항목에 repro를 붙였으니 이 세션이 실측으로 확정/기각하라. file:line은 검수 에이전트 인용치 → 열어서 재확인 필요.
> **왜 지금 중요:** 아래 **순서 함정**이 진행 중인 S4/환류 작업과 직접 충돌한다.

---

## 🔴 최우선 — 순서 함정 (읽고 시작)

**cohort → prior 자동 환류를 닫기 *전에* 체결 plant 센서 수리 + live 잔차 캘리브레이션을 먼저 하라.**

- 현재 체결 plant는 낙관 편향(아래 F1)이고, 그 위에서 shadow net-R을 뽑는다.
- 그 net-R로 prior/승격을 자동 보정하는 루프(계획됨, `flow/10` 물리 단절 상태)를 **지금 닫으면** → 편향된 plant 위에서 F1의 오염 루프를 **완성**시킨다(환상 fill에 최적화된 전략으로 선택압).
- 매매=비가역 → 이건 novel-but-wrong. **센서 수리 → live 잔차 캘리브 → 그다음 환류.**

---

## 발견 (premise_audit — 설계 전제가 틀린 지점)

### F1 — 체결 plant 낙관 + 센서 off  〔severity: HIGH〕
**틀린 전제:** "관측가 즉시 전량체결 + 고정/half-spread slip = 실체결의 무편향 대리."
**실제:** 얇은 국내 소형주에서 낙관 편향. 그리고 **자기 낙관을 볼 센서가 꺼져 있다.**
- always-fill·부분체결/거부/큐/지연 0 — 결정틱=전량체결 가정 (`shadow_lifecycle.py:981` `entry_fill=arrival*(1+slip)`)
- size-impact 고의 제외 — Bouchaud √(Q/ADV) 항을 ADV 부재로 0 처리 (`:1049-1058` 주석)
- **arrival:=fill** → Perold IS 잔차를 구조적으로 0으로 만들어 **fill 품질을 측정할 수 없음** (`:2990` `entry_arrival_price_krw=pos.entry_price`; 실저널 arrival==fill 12/12, non_integer_fill=12 = 시장에 없는 가격으로 손익계산)
- LIMIT 터치 = 전량체결·slip 0 → adverse selection(본인 research §3 Lehalle-Mounjid 인용) PnL 미반영
- ⚠️ 정정: "고정 5bps"는 fallback/paper 표상일 뿐(`cost_model.py:43`), 호가 있으면 half-spread+1bp taker 씀(`:1049-1058`). **낙관의 본체 = always-fill + size=0 + arrival=fill**, 5bps 아님.

**왜 문제(2차효과):** 엣지가 스프레드·임팩트 경계 근처인 셋업(돌파 chase·얇은 이벤트주)을 shadow가 과대평가 → 그 net-R이 (owner 수동 보정·소액 go/no-go 게이트로) 의사결정에 유입 → 라이브 전환 시 그 파라미터가 먼저 깨짐.
**repro:** 동일 결정핵 소액 live 주문 N건 → `(fill−arrival)/mid` 분포를 심볼 ADV 분위별로. median residual이 half-spread+1bp 밖이면 plant misspec 확정.
**fix:** ① `entry_arrival`을 **결정시점 mid/last로 별도 기록**(=fill 금지 → 잔차 센서 켜기) ② MARKET fill에 tick 반올림 + size term ③ LIMIT adverse 플래그.

### F2 — net-R "규모 독립(scale-invariant)" 전제  〔severity: HIGH〕
**틀린 전제:** `flow/10` plan "net-R은 qty-독립이라 랭킹 키가 공정."
**실제:** 소형주 비용은 scale-variant(temporary impact ∝ σ√(Q/ADV)). 확신↑→size↑→실현 net-R↓ 가능 → **랭커가 "작을 때만 좋은 셋업"을 고른다.** 단일 AI 운영자가 레버리지 키울수록 악화(개루프 이득 모델로 폐회로 평가하는 것과 동형).
**코드 증거:** `size_aware_slippage_bps`(√impact 포함)가 **allocator 사이징 cap엔 쓰이는데 fill엔 안 쓰임**(`slippage.py`, fill 호출자 0) = 계약 불일치.
**repro:** 동일 신호를 qty×{0.25,1,4}로 shadow + size-aware 사후적용 → cohort 순위 역전 여부. / live 100건 `(fill−arrival)/mid` vs √(Q/ADV) 회귀 기울기>0이면 scale-invariance 기각.

### F3 — 시장을 open-loop 외생 테이프로 취급  〔severity: MED〕
**틀린 전제:** shadow가 시장을 exogenous tape로 봄(내 주문이 book을 안 바꾼다).
**실제:** 실체결은 closed-loop(내 주문 u가 mid·스프레드·잔량을 바꿈). 폐회로 운전 중 외생-only 모델로 파라미터 맞추면 biased. (F1의 arrival=fill·LIMIT adverse가 이 센서를 끔.)
**repro:** LIMIT 체결 이후 1~5분 mid 방향(adverse selection 부호) 측정.

### F4 — 교환가능/에르고딕 shrinkage 전제  〔severity: MED〕
**틀린 전제:** `expectancy_r_shrunk = n/(n+k)·mean + k/(n+k)·global`이 trade i.i.d.·exchangeable 가정.
**실제:** day-clustering·스캐너 선정편향·**비에르고딕 단일경로**(ensemble E[R]>0이어도 파산경로 가능 — Kelly/Ole Peters, 매매 비가역과 직결). 현재 `n_eligible≈2`, 승률 100%, `shrinkage_k=10` → shrinkage가 **identity**(expectancy_r==expectancy_r_shrunk)로 작동 안 하는데 "shrunk" 라벨·"prior 보정" 언어만 남음(가짜 안전장치).
**fix:** ① n≈2에서 "학습 폐회로/prior 보정" 언어 **동결**(측정 substrate는 유지) ② prior-write 전 **hard gate 코드 강제**: `n_closed≥50 ∧ ≥2 disjoint cohort ∧ top-trade<30%`(research §5) ③ day-stratified/blocked bootstrap로 mean(R) CI가 0 덮는지.

---

## ❌ 기각된 candidate (이 세션이 쫓지 말 것)
**"append-only 저널을 replay 소스로 쓰고 기존 마이크로구조 모델을 얹으면 historical 백테 없이 재현성+무편향 캘리브를 동시에"** → **novelty-theater(기각).**
- 저널 replay는 **결정경로(앱 상태) 재현**이지 **시장 plant 재현 아님**(L2 잔량·큐·ADV·타 참가자 플로우 없음, arrival=fill 자기참조).
- shadow fill에 μ구조 얹기 = 환상 fill에 모델 맞추는 curve-fitting.
- **살아남는 좁은 참:** 저널 = **control-path 회귀테스트용 SSOT**로 유효(같은 입력→같은 arm/exit). 단 **무편향 fill 캘리브는 live 잔차로만** 닫힌다. **둘을 한 파이프에 섞지 말 것.**

---

## 정통 처방 요약 (새 이론 아님 — Perold IS 실무)
1. **저널 = 결정 replay 전용 SSOT** / **fill 캘리브 = live 소액주문 잔차 전용 스트림** — 분리.
2. **환류 닫기 전에 plant 센서 수리**(F1 fix).
3. **prior-write hard gate**(F4 fix) — 현재 "측정만 하는 반쪽" 고착 방지.
4. n≈2에서 보정 서술 동결.

## 미검증/한계 (정직)
- 전부 코드/문서/실저널 **read 기반**, 런타임 미검증. file:line은 검수 에이전트 인용 → 열어 재확인.
- cohort→prior 자동 환류는 **현재 물리 단절**(소비 0) — "자동 자기강화 루프"는 아직 반쯤 열림. 오염 경로는 owner 수동 보정·go/no-go 게이트를 통해 성립.
- `size_aware_slippage_bps` 호출자 0 / probe 스크립트(orderbook·microstructure·tick)는 2026-06-08자 데이터수집용, fill 미배선 — 재확인 요망.

---

## lead 판정 (Fable 2026-07-11 — 캠페인 귀속)

| # | 판정 | 귀속 |
|---|---|---|
| 순서 함정 | **채택·로드맵 구속**: S5(관리·학습 재설계) 계약에 "plant 센서 수리 → live 잔차 캘리브 → 그다음 환류" 순서 명문. cohort→prior 자동 환류 닫기는 F1 fix + live 잔차 파이프 가동 전 금지 | S5 계약 §제약 |
| F1 | 채택 — **S5 첫 슬라이스**: ①entry_arrival = 결정시점 mid/last 별도 기록(잔차 센서 켜기) ②MARKET fill tick 반올림+size term ③LIMIT adverse 플래그. shadow_lifecycle↔order_tick 수렴(S4에서 이월)과 원자 설계 | S5-1 |
| F2 | 채택 — size_aware_slippage_bps를 fill 경로에 배선(사이징·fill 계약 일치) + qty 배수 shadow probe | S5 |
| F3 | 채택(측정 배선) — LIMIT 체결 후 1~5분 adverse selection 부호 스탬프(관측축) | S5 |
| F4 | 채택 — prior-write hard gate 코드 강제(n_closed≥50 ∧ disjoint cohort≥2 ∧ top-trade<30%) + n소표본 구간 "보정" 언어 동결(측정 substrate는 유지 — prior-first와 모순 아님: prior-first는 *이론값 채우기*지 *소표본 실측 승격*이 아니다) | S5 |
| 기각 candidate | 동의 — 저널=결정경로 회귀 SSOT / fill 캘리브=live 잔차 전용. 파이프 분리 원칙을 S5 DESIGN에 등재 | S5 |
| 재검증 계약 | 전 findings는 read 기반 candidate — S5 research에서 file:line 실재 재확인(원칙 A) 후 구현. live 잔차 캘리브는 **소액 실주문 필요 = owner 승인 게이트**(실매매 금지 불변과의 경계: 캘리브 전용 최소 수량도 실거래이므로 owner 명시 승인 전 금지 — 그 전까지는 센서만 켜두고 잔차 수집은 라이브 점화 후) | S5·owner |
