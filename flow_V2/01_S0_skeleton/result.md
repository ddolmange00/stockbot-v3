# S0 — 뼈대 확정 (결과)

> 2026-07-11 완료. 체제 = Fable(lead 설계·판정·검증) + opus coder ×3(병렬: 이주지도/트리·DESIGN/러너·env).
> 코드 이동·수정 **0** (문서·골격만). self-reviewed, no cross-model (설계 문서 — order-path 코드 무접촉).

## 산출물 (계약 §1 ①②③ 전부 충족)

| # | 산출물 | 내용 |
|---|---|---|
| ① | `trade/README.md` + `trade/{shared,observe,levels,strategy,entry,risk,execute,manage,learn,infra}/DESIGN.md` (11파일) | 폴더=매매흐름 순서·입출력 계약·불변식·이주 소스·귀속 스테이지. strategy는 D2/D3 상세 골격 포함 |
| ② | [`migration_map.md`](migration_map.md) | 범위 353파일 전수 매핑(누락 0) + scripts 34·tests 311. 처분: MOVE 176·MOVE-BI 26·REWRITE 33·RETIRE 12·tests KEEP ~206/REWRITE ~92. shim 5종 실열람 판별 |
| ③ | [`runner_env_design.md`](runner_env_design.md) | 단일 trade 프로세스 데몬 구성표·env 통합(`env/trade.env`)·**shadow→live = ENABLE_TRADING+CONFIRM 2줄 flip**·guard 폐기/승계/신설표·launchd 9→축소 |

## lead 판정 (전건 확정 — 등재 위치: migration_map §2-b)

- **U1·U2** 주문머신 8종+view 2종 → `trade/execute/` (entry=결정만, 집행=execute — §3-J 사전 분리)
- **U3** thesis_store·tracker → `trade/learn/`(측정 저널), thesis_classifier → strategy (D2 역할분리=R6 집행)
- **U4** strategy_catalog → `trade/strategy/` (D3 결정핵 집중)
- **U5** candidate_schema 잠정 MOVE + S4 REWRITE 재검
- **U6·U7** KIS 라이브 피드·시세 read 피드 4종 → `trade/observe/feed/`, **KIS read 1차요소 → `trade/shared/kis/`**(observe·execute 공용, 상호 의존 0 — MASTER §2-A 동기 수정 완료)
- **U8** orchestrator·scan_profile → observe / engine_registry → strategy (S1/S3 착수 시 실파일 재확인 조건부)
- **U9** tests 분할 S4/S7 확정 · **U10** telegram 분할 경계 원칙 확정(sink 인터페이스=trade, HTTP·포맷=telegram/), S6 집행

**러너 설계 질문 판정**: Q1 = order_loop/observe_loop 2모듈을 단일 trade-tick 루프+모드 게이트로 통합(S4 핵심 재작성) ·
Q2 = **기결정 승계**(owner 2026-07-08 feedback-two-trading-modes: 모드는 shadow|live 2개, KIS 모의 제출 폐기 → live=실계좌
제출, S4 반영) · Q3 = KIS_QUOTE_* rate-budget 실측 probe(S1 착수 항목) · Q4 = discord 무키 유지, 실시간 수요는 export
주기/on-demand export로(S6) · Q5 = launchd KeepAlive 정책(S4) · Q6 = 분석 키(DART·BOK·Naver)는 trade.env 병합, 표면
무키 원칙 유지(S6).

## 검증 (계약 §2)

- 전수성: `git ls-files engine/ v3_discord/ v3_trader/ out_discord/ out_telegram/ dashboard/ shared/ | wc -l` → **353 = 매핑 커버 353, 누락 0** (engine 309 하위 합산 재검 일치)
- 산출 실재: `trade/` 폴더 10 + DESIGN.md 11 + S0 문서 3 (`wc -l` 총 946줄)
- 코드 무접촉: `git status --short` = flow_V2·trade 문서 신설/수정만
- 비밀값 0: runner_env_design 작성 에이전트가 grep 스캔 통과(키 이름만 기재)
- MASTER §2-A 모순: U7 판정에 따른 §2-A 1건 수정으로 정합화(문서 동기 완료), 그 외 모순 0

## 잔여위험 (귀속)

- U8 조건부 판정(파일 미정독) → S1/S3 착수 시 실파일 재확인 후 최종 (해당 스테이지 plan에 게이트로 포함)
- 처분 카운트는 그룹 행 합산 추정 → 각 스테이지 착수 시 파일 단위 재집계 (migration_map §5 M4)
- launchd 축소 후보의 plist 실작업 내용은 파일명 기반 추론 → S5에서 각 plist 정독 재확인
- risk·execute "byte-identical 이주" 선언의 실증(AST/byte diff)은 S4 order-path 검수에서 집행(+Grok 교차)
