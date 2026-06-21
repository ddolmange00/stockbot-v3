# 구현계획 — discovery/providers (← scanner/datasources)

> Stage 2. 20 provider 모듈 폴더 rename 이동(byte-identical·I/O 배관).

## 방식
1. `git mv v3_discord/scanner/datasources engine/discovery/providers`(20파일·history 보존, datasources/__init__ 동반).
2. import 재배선 41참조: `v3_discord.scanner.datasources` → `engine.discovery.providers`(내부 cross-ref 5 포함).
3. 로직 변경 0(점수/임계 없음). 잔여 `scanner.datasources` 0 검증.

## 검증
- pytest 4324 회귀 0 + ruff clean + import smoke.
- Codex 적대검수: 이동 순수성 + **20 parser 횡단 None/div0/lookahead 배치 스캔**(발견 시 보완).

## 완료 (Stage 2 · 이동 커밋 예정)
- **이동**: `git mv scanner/datasources engine/discovery/providers`(20+__init__·R100/R98 history 보존) + import 재배선
  41참조. 로직 변경 0. 잔여 `scanner.datasources` 0. **gates/universe_filter 과도기 ref(krx_universe) 해소**(engine→engine).
- **검증**: import smoke OK · pytest 4324 회귀 0 · ruff clean(28 isort).
- **Codex 적대검수**(gpt-5.5 xhigh): A)이동 순수성 **clean**(R100/R98·import만·41 재배선 완전).
  B)parser 배치 스캔 = **3 MAJOR 잠재결함 적출**(이동 무관·pre-existing, 부분시장 빈응답을 정상 둔갑·계약 위반):
  ① `krx_bar_provider`(KOSDAQ 빈응답→KOSPI-only universe 통과) ② `krx_breadth_provider:103`(**검증완료**: `_build`이
  ALL-empty만 검사→partial-empty 시 KOSPI-only breadth) ③ `live_providers`(sector RS partial-empty→KOSPI-only benchmark).
  krx_ohlcv/universe/fundamentals/quote/factor/rs div0·None·lookahead = clean.

## 보완 (다음 iteration 우선 — 데이터무결성 > mechanical)
3건 전부 "한 submarket이라도 빈응답이면 None"(docstring 계약) 미집행 → per-submarket non-empty 가드 + 회귀테스트.
#2 verified, #1·#3 차기 검증+수정. MIGRATION §5 backlog.
